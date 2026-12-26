//! Scoop publisher: generates a Scoop app manifest (`.json`) with SHA-256
//! checksums and updates a Scoop Bucket repository via the GitHub Contents /
//! Pull Request API or `git` CLI.

use crate::publisher::common::{
    argument, argument_or_env, artifact_path, file_name, http_client, resolve_app_version,
};
use crate::publisher::git_repo::{
    DEFAULT_GITHUB_API_BASE, GitCliDelivery, GitHubDelivery, RepoFile, csv_arg,
    infer_github_repo_url, normalize_hex_sha256, parse_commit_author, publish_files_via_git,
    publish_files_via_github_api, sanitize_git_ref_segment, sanitize_repo_directory, scratch_dir,
    sha256_file_hex, trimmed_arg, validate_http_url, validate_single_line,
};
use crate::publisher::github::{flag, is_valid_repository};
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use serde_json::{Map, Value, json};
use std::fs::File;
use std::path::{Path, PathBuf};

pub struct ScoopPublisher;

const PUBLISHER_NAME: &str = "scoop";
const DEFAULT_BUCKET_DIRECTORY: &str = "bucket";

const ENV_SCOOP_BUCKET_REPO: &str = "SCOOP_BUCKET_REPO";
const ENV_SCOOP_UPSTREAM_REPO: &str = "SCOOP_BUCKET_UPSTREAM_REPO";
const ENV_SCOOP_GITHUB_TOKEN: &str = "SCOOP_BUCKET_GITHUB_TOKEN";
const ENV_GITHUB_TOKEN: &str = "GITHUB_TOKEN";
const ENV_SCOOP_BRANCH: &str = "SCOOP_BUCKET_BRANCH";
const ENV_SCOOP_GIT_URL: &str = "SCOOP_BUCKET_GIT_URL";
const ENV_SCOOP_API_BASE: &str = "SCOOP_BUCKET_API_BASE";

const SUPPORTED_EXTENSIONS: &[&str] = &[".zip", ".exe", ".msi", ".msix", ".7z", ".tar.gz", ".tgz"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct ScoopArchEntry {
    /// Scoop architecture key: `"64bit"`, `"32bit"`, or `"arm64"`.
    arch_key: String,
    url: String,
    hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ScoopSource {
    Single { url: String, hash: String },
    MultiArch(Vec<ScoopArchEntry>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ScoopManifestSpec {
    name: String,
    version: String,
    description: Option<String>,
    homepage: String,
    license: Option<String>,
    license_url: Option<String>,
    source: ScoopSource,
    innosetup: bool,
    extract_dir: Option<String>,
    bin: Vec<String>,
    shortcuts: Vec<Vec<String>>,
    persist: Vec<String>,
    notes: Option<String>,
    checkver: Option<String>,
    autoupdate_url: Option<String>,
    autoupdate_arch: Vec<(String, String)>,
    template_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DeliveryTarget {
    GitHubApi(GitHubDelivery),
    GitCli(GitCliDelivery),
    LocalOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ScoopConfig {
    spec: ScoopManifestSpec,
    directory: String,
    output_path: Option<PathBuf>,
    delivery: DeliveryTarget,
}

impl ScoopConfig {
    fn parse(config: &PublishConfig) -> Result<Self, PublishError> {
        let primary_artifact = PathBuf::from(artifact_path(config)?);
        ensure_supported_artifact(&primary_artifact)?;
        let primary_file = file_name(&primary_artifact.display().to_string())?;

        let version = resolve_version(config)?;
        validate_single_line("version", &version)?;

        let name = match trimmed_arg(config, &["name", "app", "package"]) {
            Some(n) => n,
            None => derive_manifest_name(&primary_file),
        };
        if !is_valid_scoop_name(&name) {
            return Err(PublishError::General(format!(
                "Invalid Scoop manifest name `{name}`. Use lowercase ASCII letters, digits, hyphens, or underscores (e.g., `my-app`)."
            )));
        }

        let source = parse_scoop_source(config, &primary_artifact)?;
        let first_url = match &source {
            ScoopSource::Single { url, .. } => url.as_str(),
            ScoopSource::MultiArch(entries) => entries[0].url.as_str(),
        };

        let description = trimmed_arg(config, &["description", "desc"]);
        if let Some(ref d) = description {
            validate_single_line("description", d)?;
        }

        let homepage = match trimmed_arg(config, &["homepage"]) {
            Some(url) => {
                validate_http_url("homepage", &url)?;
                url
            }
            None => infer_github_repo_url(first_url).ok_or_else(|| {
                PublishError::General(
                    "`homepage` is required for Scoop manifests (could not be inferred from the download URL)."
                        .to_string(),
                )
            })?,
        };

        let license = trimmed_arg(config, &["license"]);
        if let Some(ref l) = license {
            validate_single_line("license", l)?;
        }
        let license_url = match trimmed_arg(config, &["license-url"]) {
            Some(url) => {
                validate_http_url("license-url", &url)?;
                Some(url)
            }
            None => None,
        };
        if license_url.is_some() && license.is_none() {
            return Err(PublishError::General(
                "`license` is required when `license-url` is provided.".to_string(),
            ));
        }

        let innosetup = flag(config, &["innosetup"]);
        let extract_dir = trimmed_arg(config, &["extract-dir"]);
        if let Some(ref dir) = extract_dir {
            validate_single_line("extract-dir", dir)?;
        }

        let mut bin = csv_arg(config, &["bin"]);
        if bin.is_empty()
            && primary_file.to_ascii_lowercase().ends_with(".zip")
            && let Some(detected) = detect_exe_in_zip(&primary_artifact)
        {
            bin.push(detected);
        }
        for b in &bin {
            validate_single_line("bin", b)?;
        }

        let shortcuts = parse_shortcuts(config)?;
        let persist = csv_arg(config, &["persist"]);
        for p in &persist {
            validate_single_line("persist", p)?;
        }

        let notes = argument(config, &["notes"])
            .filter(|v| !v.trim().is_empty())
            .map(|v| v.trim().to_string());
        let checkver = trimmed_arg(config, &["checkver"]);
        if let Some(ref c) = checkver {
            validate_single_line("checkver", c)?;
        }
        let autoupdate_url = trimmed_arg(config, &["autoupdate-url"]);
        if let Some(ref u) = autoupdate_url {
            validate_http_url("autoupdate-url", u)?;
        }
        let mut autoupdate_arch = Vec::new();
        for (arch_key, keys) in [
            ("64bit", &["autoupdate-x64-url", "autoupdate-64bit-url"][..]),
            ("arm64", &["autoupdate-arm64-url"][..]),
            ("32bit", &["autoupdate-x86-url", "autoupdate-32bit-url"][..]),
        ] {
            if let Some(u) = trimmed_arg(config, keys) {
                validate_http_url(&format!("autoupdate-{arch_key}-url"), &u)?;
                autoupdate_arch.push((arch_key.to_string(), u));
            }
        }

        let template_path = trimmed_arg(config, &["template"]).map(PathBuf::from);
        if let Some(ref template) = template_path
            && !template.is_file()
        {
            return Err(PublishError::General(format!(
                "Scoop template file does not exist: {}",
                template.display()
            )));
        }

        let directory = sanitize_repo_directory(
            trimmed_arg(config, &["directory"])
                .as_deref()
                .unwrap_or(DEFAULT_BUCKET_DIRECTORY),
        )?;
        let output_path = trimmed_arg(config, &["output-path"]).map(PathBuf::from);

        let commit_message = trimmed_arg(config, &["commit-message"])
            .unwrap_or_else(|| format!("Update {name} to {version}"));
        let (author_name, author_email) = parse_commit_author(config)?;

        let push = !argument(config, &["push"]).is_some_and(|v| v == "false" || v == "0");
        let dry_run = flag(config, &["dry-run"]);
        let git_url = argument_or_env(config, &["git-url"], &[ENV_SCOOP_GIT_URL])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let branch = argument_or_env(config, &["branch", "bucket-branch"], &[ENV_SCOOP_BRANCH])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let delivery = if dry_run {
            DeliveryTarget::LocalOnly
        } else if let Some(git_url) = git_url {
            DeliveryTarget::GitCli(GitCliDelivery {
                git_url,
                branch,
                push,
                commit_message,
                author_name,
                author_email,
            })
        } else if !push {
            DeliveryTarget::LocalOnly
        } else {
            let repo = argument_or_env(
                config,
                &["bucket", "bucket-repo", "repo"],
                &[ENV_SCOOP_BUCKET_REPO],
            )
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                PublishError::General(format!(
                    "Scoop Bucket repository is required. Provide `bucket` (e.g., `owner/scoop-bucket`), `{ENV_SCOOP_BUCKET_REPO}`, or `git-url`."
                ))
            })?;
            if !is_valid_repository(&repo) {
                return Err(PublishError::General(format!(
                    "Invalid Scoop Bucket repository format. Expected `owner/repo` (e.g., `owner/scoop-bucket`). Current value: `{repo}`"
                )));
            }

            let upstream_repo = argument_or_env(
                config,
                &["upstream-repo", "pr-base-repo"],
                &[ENV_SCOOP_UPSTREAM_REPO],
            )
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
            if let Some(ref upstream) = upstream_repo
                && !is_valid_repository(upstream)
            {
                return Err(PublishError::General(format!(
                    "Invalid Scoop upstream repository format. Expected `owner/repo`. Current value: `{upstream}`"
                )));
            }

            let token = argument_or_env(
                config,
                &["bucket-token", "github-token"],
                &[ENV_SCOOP_GITHUB_TOKEN, ENV_GITHUB_TOKEN],
            )
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                PublishError::General(format!(
                    "Missing `{ENV_SCOOP_GITHUB_TOKEN}` or `{ENV_GITHUB_TOKEN}` environment variable."
                ))
            })?;

            let api_base = argument_or_env(config, &["api-base"], &[ENV_SCOOP_API_BASE])
                .map(|v| v.trim().trim_end_matches('/').to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| DEFAULT_GITHUB_API_BASE.to_string());
            validate_http_url("api-base", &api_base)?;

            DeliveryTarget::GitHubApi(GitHubDelivery {
                repo,
                upstream_repo,
                token,
                api_base,
                branch,
                create_pr: flag(config, &["create-pr", "pull-request", "pr"]),
                pr_branch: trimmed_arg(config, &["pr-branch"]),
                pr_title: trimmed_arg(config, &["pr-title"]),
                pr_body: argument(config, &["pr-body"]).filter(|v| !v.trim().is_empty()),
                commit_message,
                author_name,
                author_email,
            })
        };

        Ok(Self {
            spec: ScoopManifestSpec {
                name,
                version,
                description,
                homepage,
                license,
                license_url,
                source,
                innosetup,
                extract_dir,
                bin,
                shortcuts,
                persist,
                notes,
                checkver,
                autoupdate_url,
                autoupdate_arch,
                template_path,
            },
            directory,
            output_path,
            delivery,
        })
    }

    fn manifest_repo_path(&self) -> String {
        if self.directory.is_empty() {
            format!("{}.json", self.spec.name)
        } else {
            format!("{}/{}.json", self.directory, self.spec.name)
        }
    }
}

impl AppPublisher for ScoopPublisher {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        PUBLISHER_NAME
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_publish(
        &self,
        config: &PublishConfig,
        _on_progress: Option<&PublishProgressCallback>,
    ) -> Result<PublishResult, PublishError> {
        let parsed = ScoopConfig::parse(config)?;
        let rendered = render_manifest(&parsed.spec)?;

        if let Some(ref output_path) = parsed.output_path {
            if let Some(parent) = output_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(output_path, &rendered)?;
        }

        let files = vec![RepoFile {
            path: parsed.manifest_repo_path(),
            content: rendered.clone(),
        }];
        let default_pr_branch = format!(
            "fastforge/scoop-{}-{}",
            sanitize_git_ref_segment(&parsed.spec.name),
            sanitize_git_ref_segment(&parsed.spec.version)
        );
        let default_pr_body = build_pr_body(&parsed.spec);

        let message = match &parsed.delivery {
            DeliveryTarget::LocalOnly => {
                if let Some(ref output_path) = parsed.output_path {
                    output_path.display().to_string()
                } else {
                    let dir = scratch_dir("scoop")?;
                    let file_path = dir.join(format!("{}.json", parsed.spec.name));
                    std::fs::write(&file_path, &rendered)?;
                    file_path.display().to_string()
                }
            }
            DeliveryTarget::GitCli(cli) => {
                publish_files_via_git(cli, &files, &parsed.spec.name, "scoop")?
            }
            DeliveryTarget::GitHubApi(gh) => {
                let client = http_client()?;
                publish_files_via_github_api(
                    &client,
                    gh,
                    &files,
                    &parsed.spec.name,
                    &default_pr_branch,
                    &default_pr_body,
                )?
            }
        };

        Ok(PublishResult {
            success: true,
            message,
        })
    }
}

// ── Parsing Helpers ───────────────────────────────────────────────────────────

fn ensure_supported_artifact(path: &Path) -> Result<(), PublishError> {
    if !path.is_file() {
        return Err(PublishError::General(format!(
            "The provided path \"{}\" is not a valid file.",
            path.display()
        )));
    }
    let name = file_name(&path.display().to_string())?;
    let lower = name.to_ascii_lowercase();
    if !SUPPORTED_EXTENSIONS.iter().any(|ext| lower.ends_with(ext)) {
        return Err(PublishError::General(format!(
            "scoop publishes Windows archives/installers (.zip, .exe, .msi, .msix, .7z, .tar.gz, .tgz), not `{name}`"
        )));
    }
    Ok(())
}

fn resolve_version(config: &PublishConfig) -> Result<String, PublishError> {
    if let Some(explicit) = trimmed_arg(config, &["version"]) {
        return Ok(explicit);
    }
    match resolve_app_version(config)? {
        Some(v) => Ok(v.text),
        None => Err(PublishError::General(
            "App version is required for scoop. Provide `--app-version` or `--publish-arg version=<version>`."
                .to_string(),
        )),
    }
}

fn is_valid_scoop_name(name: &str) -> bool {
    let Some(first) = name.bytes().next() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    name.bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn derive_manifest_name(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    let stem = SUPPORTED_EXTENSIONS
        .iter()
        .find_map(|ext| {
            lower
                .ends_with(ext)
                .then(|| &file_name[..file_name.len() - ext.len()])
        })
        .unwrap_or(file_name);
    let mut out = String::new();
    let mut prev_hyphen = false;
    for ch in stem.chars() {
        let lower_ch = ch.to_ascii_lowercase();
        if lower_ch.is_ascii_lowercase() || lower_ch.is_ascii_digit() || lower_ch == '_' {
            out.push(lower_ch);
            prev_hyphen = false;
        } else if !prev_hyphen && !out.is_empty() {
            out.push('-');
            prev_hyphen = true;
        }
    }
    out.trim_matches('-').to_string()
}

struct ScoopArchSpec {
    arch_key: &'static str,
    url_keys: &'static [&'static str],
    path_keys: &'static [&'static str],
    sha_keys: &'static [&'static str],
}

fn parse_scoop_source(
    config: &PublishConfig,
    primary_artifact: &Path,
) -> Result<ScoopSource, PublishError> {
    const ARCH_SPECS: &[ScoopArchSpec] = &[
        ScoopArchSpec {
            arch_key: "64bit",
            url_keys: &["x64-url", "64bit-url", "amd64-url"],
            path_keys: &["x64-path", "64bit-path", "amd64-path"],
            sha_keys: &[
                "x64-sha256",
                "64bit-sha256",
                "amd64-sha256",
                "x64-hash",
                "64bit-hash",
            ],
        },
        ScoopArchSpec {
            arch_key: "arm64",
            url_keys: &["arm64-url"],
            path_keys: &["arm64-path"],
            sha_keys: &["arm64-sha256", "arm64-hash"],
        },
        ScoopArchSpec {
            arch_key: "32bit",
            url_keys: &["x86-url", "32bit-url"],
            path_keys: &["x86-path", "32bit-path"],
            sha_keys: &["x86-sha256", "32bit-sha256", "x86-hash", "32bit-hash"],
        },
    ];

    let present: Vec<_> = ARCH_SPECS
        .iter()
        .filter_map(|spec| trimmed_arg(config, spec.url_keys).map(|url| (spec, url)))
        .collect();

    if !present.is_empty() {
        let missing_explicit_count = present
            .iter()
            .filter(|(spec, _)| {
                trimmed_arg(config, spec.path_keys).is_none()
                    && trimmed_arg(config, spec.sha_keys).is_none()
            })
            .count();

        let mut entries = Vec::with_capacity(present.len());
        for (spec, url) in present {
            let arch_key = spec.arch_key;
            validate_http_url(&format!("{arch_key}-url"), &url)?;
            let explicit_path = trimmed_arg(config, spec.path_keys).map(PathBuf::from);
            let hash = if let Some(explicit_sha) = trimmed_arg(config, spec.sha_keys) {
                normalize_hex_sha256(&format!("{arch_key}-sha256"), &explicit_sha, false)?
            } else if let Some(ref p) = explicit_path {
                ensure_supported_artifact(p)?;
                sha256_file_hex(p)?
            } else if missing_explicit_count == 1 {
                sha256_file_hex(primary_artifact)?
            } else {
                return Err(PublishError::General(format!(
                    "Multi-architecture Scoop mode requires a path or sha256 for `{arch_key}`."
                )));
            };

            entries.push(ScoopArchEntry {
                arch_key: arch_key.to_string(),
                url,
                hash,
            });
        }
        return Ok(ScoopSource::MultiArch(entries));
    }

    let url = trimmed_arg(config, &["download-url", "url", "source-url"]).ok_or_else(|| {
        PublishError::General(
            "`download-url` (or `url` / `source-url`) is required: the public URL Scoop downloads this artifact from."
                .to_string(),
        )
    })?;
    validate_http_url("download-url", &url)?;

    let hash = match trimmed_arg(config, &["sha256", "hash"]) {
        Some(explicit) => normalize_hex_sha256("sha256", &explicit, false)?,
        None => sha256_file_hex(primary_artifact)?,
    };

    Ok(ScoopSource::Single { url, hash })
}

fn parse_shortcuts(config: &PublishConfig) -> Result<Vec<Vec<String>>, PublishError> {
    let raw = csv_arg(config, &["shortcuts", "shortcut"]);
    let mut shortcuts = Vec::new();
    for item in raw {
        let parts: Vec<String> = item.split(':').map(|p| p.trim().to_string()).collect();
        if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
            return Err(PublishError::General(format!(
                "Invalid Scoop shortcut `{item}`: expected `target.exe:Display Name` (or `target.exe:Display Name:Args`)."
            )));
        }
        for p in &parts {
            validate_single_line("shortcuts", p)?;
        }
        shortcuts.push(parts);
    }
    Ok(shortcuts)
}

fn detect_exe_in_zip(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).ok()?;
        let Ok(entry_name) = entry.name() else {
            continue;
        };
        let trimmed = entry_name.trim_start_matches("./");
        if trimmed.to_ascii_lowercase().ends_with(".exe") && !trimmed.ends_with('/') {
            return Some(trimmed.to_string());
        }
    }
    None
}

// ── Manifest Rendering ────────────────────────────────────────────────────────

fn render_manifest(spec: &ScoopManifestSpec) -> Result<String, PublishError> {
    if let Some(ref template_path) = spec.template_path {
        return render_from_template(spec, template_path);
    }

    let mut root = Map::new();
    root.insert("version".to_string(), Value::String(spec.version.clone()));
    if let Some(ref desc) = spec.description {
        root.insert("description".to_string(), Value::String(desc.clone()));
    }
    root.insert("homepage".to_string(), Value::String(spec.homepage.clone()));
    if let Some(ref license) = spec.license {
        let license_val = match &spec.license_url {
            Some(url) => json!({
                "identifier": license,
                "url": url,
            }),
            None => Value::String(license.clone()),
        };
        root.insert("license".to_string(), license_val);
    }

    match &spec.source {
        ScoopSource::Single { url, hash } => {
            root.insert("url".to_string(), Value::String(url.clone()));
            root.insert("hash".to_string(), Value::String(hash.clone()));
        }
        ScoopSource::MultiArch(entries) => {
            let mut arch_map = Map::new();
            for entry in entries {
                arch_map.insert(
                    entry.arch_key.clone(),
                    json!({
                        "url": entry.url,
                        "hash": entry.hash,
                    }),
                );
            }
            root.insert("architecture".to_string(), Value::Object(arch_map));
        }
    }

    if spec.innosetup {
        root.insert("innosetup".to_string(), Value::Bool(true));
    }
    if let Some(ref extract_dir) = spec.extract_dir {
        root.insert(
            "extract_dir".to_string(),
            Value::String(extract_dir.clone()),
        );
    }
    if spec.bin.len() == 1 {
        root.insert("bin".to_string(), Value::String(spec.bin[0].clone()));
    } else if spec.bin.len() > 1 {
        root.insert(
            "bin".to_string(),
            Value::Array(spec.bin.iter().cloned().map(Value::String).collect()),
        );
    }
    if !spec.shortcuts.is_empty() {
        root.insert(
            "shortcuts".to_string(),
            Value::Array(
                spec.shortcuts
                    .iter()
                    .map(|entry| Value::Array(entry.iter().cloned().map(Value::String).collect()))
                    .collect(),
            ),
        );
    }
    if !spec.persist.is_empty() {
        root.insert(
            "persist".to_string(),
            Value::Array(spec.persist.iter().cloned().map(Value::String).collect()),
        );
    }
    if let Some(ref notes) = spec.notes {
        root.insert("notes".to_string(), Value::String(notes.clone()));
    }
    if let Some(ref checkver) = spec.checkver {
        root.insert("checkver".to_string(), Value::String(checkver.clone()));
    }
    if let Some(ref autoupdate_url) = spec.autoupdate_url {
        root.insert("autoupdate".to_string(), json!({ "url": autoupdate_url }));
    } else if !spec.autoupdate_arch.is_empty() {
        let mut arch_map = Map::new();
        for (arch_key, url) in &spec.autoupdate_arch {
            arch_map.insert(arch_key.clone(), json!({ "url": url }));
        }
        root.insert(
            "autoupdate".to_string(),
            json!({ "architecture": Value::Object(arch_map) }),
        );
    }

    let rendered = serde_json::to_string_pretty(&Value::Object(root))
        .map_err(|e| PublishError::General(format!("Failed to serialize Scoop manifest: {e}")))?;
    Ok(rendered + "\n")
}

fn render_from_template(spec: &ScoopManifestSpec, path: &Path) -> Result<String, PublishError> {
    let template = std::fs::read_to_string(path)?;
    let (single_url, single_hash) = match &spec.source {
        ScoopSource::Single { url, hash } => (url.as_str(), hash.as_str()),
        ScoopSource::MultiArch(entries) => (entries[0].url.as_str(), entries[0].hash.as_str()),
    };
    let find_arch = |key: &str| -> (&str, &str) {
        if let ScoopSource::MultiArch(entries) = &spec.source
            && let Some(e) = entries.iter().find(|e| e.arch_key == key)
        {
            return (e.url.as_str(), e.hash.as_str());
        }
        ("", "")
    };
    let (x64_url, x64_hash) = find_arch("64bit");
    let (arm64_url, arm64_hash) = find_arch("arm64");
    let (x86_url, x86_hash) = find_arch("32bit");

    let mut rendered = template
        .replace("{{name}}", &spec.name)
        .replace("{{version}}", &spec.version)
        .replace("{{url}}", single_url)
        .replace("{{hash}}", single_hash)
        .replace("{{sha256}}", single_hash)
        .replace("{{x64_url}}", x64_url)
        .replace("{{x64_hash}}", x64_hash)
        .replace("{{arm64_url}}", arm64_url)
        .replace("{{arm64_hash}}", arm64_hash)
        .replace("{{x86_url}}", x86_url)
        .replace("{{x86_hash}}", x86_hash)
        .replace("{{description}}", spec.description.as_deref().unwrap_or(""))
        .replace("{{homepage}}", &spec.homepage)
        .replace("{{license}}", spec.license.as_deref().unwrap_or(""));

    if !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    Ok(rendered)
}

fn build_pr_body(spec: &ScoopManifestSpec) -> String {
    let mut lines = vec![
        format!(
            "Automated Scoop manifest update for `{}` to version `{}`.",
            spec.name, spec.version
        ),
        String::new(),
    ];
    match &spec.source {
        ScoopSource::Single { url, hash } => {
            lines.push(format!("- **URL**: {url}"));
            lines.push(format!("- **SHA-256**: `{hash}`"));
        }
        ScoopSource::MultiArch(entries) => {
            for e in entries {
                lines.push(format!("- **{}**: {} (`{}`)", e.arch_key, e.url, e.hash));
            }
        }
    }
    lines.join("\n")
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::publisher::git_repo::test_support::spawn_mock_server;
    use crate::publisher::git_repo::{git_in, run_cmd};
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
    use std::collections::HashMap;
    use std::io::Write;
    use std::process::Command;
    use tempfile::tempdir;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn make_config(
        artifact: &Path,
        version: Option<&str>,
        args: &[(&str, &str)],
        env: &[(&str, &str)],
    ) -> PublishConfig {
        PublishConfig {
            app_version: version.map(ToOwned::to_owned),
            artifact_path: Some(artifact.display().to_string()),
            publish_arguments: Some(
                args.iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect::<HashMap<_, _>>(),
            ),
            environment: env
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect::<HashMap<_, _>>(),
        }
    }

    #[test]
    fn renders_single_zip_scoop_manifest_with_auto_bin_and_inferred_homepage() {
        let dir = tempdir().unwrap();
        let zip_path = dir.path().join("MyApp-1.2.3-windows-x64.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut zip = ZipWriter::new(file);
            zip.start_file("MyApp.exe", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"windows exe").unwrap();
            zip.finish().unwrap();
        }
        let expected_hash = sha256_file_hex(&zip_path).unwrap();

        let cfg = make_config(
            &zip_path,
            Some("1.2.3"),
            &[
                ("name", "my-app"),
                ("description", "Fast Windows desktop app"),
                ("license", "MIT"),
                (
                    "license-url",
                    "https://github.com/acme/my-app/blob/main/LICENSE",
                ),
                (
                    "download-url",
                    "https://github.com/acme/my-app/releases/download/v1.2.3/MyApp-1.2.3-windows-x64.zip",
                ),
                ("shortcuts", "MyApp.exe:My App"),
                ("persist", "config, data"),
                ("checkver", "github"),
                (
                    "autoupdate-url",
                    "https://github.com/acme/my-app/releases/download/v$version/MyApp-$version-windows-x64.zip",
                ),
                ("push", "false"),
            ],
            &[],
        );

        let parsed = ScoopConfig::parse(&cfg).unwrap();
        assert_eq!(parsed.manifest_repo_path(), "bucket/my-app.json");
        let rendered = render_manifest(&parsed.spec).unwrap();
        let val: Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(val["version"], "1.2.3");
        assert_eq!(val["homepage"], "https://github.com/acme/my-app");
        assert_eq!(val["license"]["identifier"], "MIT");
        assert_eq!(
            val["license"]["url"],
            "https://github.com/acme/my-app/blob/main/LICENSE"
        );
        assert_eq!(val["hash"], expected_hash);
        assert_eq!(val["bin"], "MyApp.exe");
        assert_eq!(val["shortcuts"][0][0], "MyApp.exe");
        assert_eq!(val["shortcuts"][0][1], "My App");
        assert_eq!(val["persist"][0], "config");
        assert_eq!(val["persist"][1], "data");
        assert_eq!(val["checkver"], "github");
        assert_eq!(
            val["autoupdate"]["url"],
            "https://github.com/acme/my-app/releases/download/v$version/MyApp-$version-windows-x64.zip"
        );
    }

    #[test]
    fn renders_multi_arch_scoop_manifest_with_primary_path_fallback() {
        let dir = tempdir().unwrap();
        let x64_zip = dir.path().join("Tool-x64.zip");
        std::fs::write(&x64_zip, b"x64 zip payload").unwrap();
        let x64_hash = sha256_file_hex(&x64_zip).unwrap();
        let arm64_hash = "c".repeat(64);

        let cfg = make_config(
            &x64_zip,
            Some("2.1.0"),
            &[
                ("name", "my-tool"),
                ("homepage", "https://tool.example.com"),
                (
                    "x64-url",
                    "https://downloads.example.com/Tool-2.1.0-x64.zip",
                ),
                (
                    "arm64-url",
                    "https://downloads.example.com/Tool-2.1.0-arm64.zip",
                ),
                ("arm64-sha256", &arm64_hash),
                ("bin", "my-tool.exe, helper.exe"),
                ("push", "false"),
            ],
            &[],
        );

        let parsed = ScoopConfig::parse(&cfg).unwrap();
        let rendered = render_manifest(&parsed.spec).unwrap();
        let val: Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(val["architecture"]["64bit"]["hash"], x64_hash);
        assert_eq!(val["architecture"]["arm64"]["hash"], arm64_hash);
        assert_eq!(val["bin"][0], "my-tool.exe");
        assert_eq!(val["bin"][1], "helper.exe");
    }

    #[test]
    fn validates_scoop_inputs() {
        let dir = tempdir().unwrap();
        let dmg = dir.path().join("app.dmg");
        std::fs::write(&dmg, b"dmg").unwrap();
        let err = ScoopConfig::parse(&make_config(
            &dmg,
            Some("1.0.0"),
            &[
                ("name", "my-app"),
                ("download-url", "https://example.com/app.dmg"),
                ("homepage", "https://example.com"),
                ("push", "false"),
            ],
            &[],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("Windows archives"));

        let zip = dir.path().join("app.zip");
        std::fs::write(&zip, b"zip").unwrap();
        let err = ScoopConfig::parse(&make_config(
            &zip,
            Some("1.0.0"),
            &[
                ("name", "../Evil"),
                ("download-url", "https://example.com/app.zip"),
                ("homepage", "https://example.com"),
                ("push", "false"),
            ],
            &[],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("Invalid Scoop manifest name"));

        let err = ScoopConfig::parse(&make_config(
            &zip,
            Some("1.0.0"),
            &[
                ("name", "my-app"),
                ("download-url", "https://example.com/app.zip"),
                ("homepage", "https://example.com"),
                ("shortcuts", "missing-colon"),
                ("push", "false"),
            ],
            &[],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("Invalid Scoop shortcut"));
    }

    #[test]
    fn dry_run_writes_scoop_manifest_to_output_path() {
        let dir = tempdir().unwrap();
        let exe = dir.path().join("Setup.exe");
        std::fs::write(&exe, b"inno bytes").unwrap();
        let out = dir.path().join("bucket").join("my-app.json");
        let out_str = out.display().to_string();

        let cfg = make_config(
            &exe,
            Some("1.0.0"),
            &[
                ("name", "my-app"),
                ("innosetup", "true"),
                (
                    "download-url",
                    "https://github.com/acme/my-app/releases/download/v1.0.0/Setup.exe",
                ),
                ("output-path", &out_str),
                ("dry-run", "true"),
            ],
            &[],
        );

        let result = ScoopPublisher::new().publish(cfg, None).unwrap();
        assert!(result.success);
        assert_eq!(result.message, out_str);
        let val: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(val["innosetup"], true);
    }

    #[test]
    fn publishes_scoop_manifest_via_git_cli_and_skips_unchanged() {
        let dir = tempdir().unwrap();
        let bare = dir.path().join("scoop-bucket.git");
        let seed = dir.path().join("seed");

        run_cmd(
            Command::new("git").args([
                "init",
                "--bare",
                "--initial-branch=main",
                &bare.display().to_string(),
            ]),
            "git init --bare",
        )
        .unwrap();
        run_cmd(
            Command::new("git").args([
                "clone",
                &bare.display().to_string(),
                &seed.display().to_string(),
            ]),
            "git clone seed",
        )
        .unwrap();
        std::fs::write(seed.join("README.md"), "# scoop bucket\n").unwrap();
        run_cmd(git_in(&seed).args(["add", "README.md"]), "git add").unwrap();
        run_cmd(
            git_in(&seed)
                .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
                .args(["commit", "-m", "Initial"]),
            "git commit",
        )
        .unwrap();
        run_cmd(
            git_in(&seed).args(["push", "origin", "HEAD:main"]),
            "git push",
        )
        .unwrap();

        let zip = dir.path().join("Demo-1.0.0.zip");
        std::fs::write(&zip, b"zip payload").unwrap();
        let bare_str = bare.display().to_string();

        let cfg = make_config(
            &zip,
            Some("1.0.0"),
            &[
                ("name", "demo"),
                (
                    "download-url",
                    "https://github.com/acme/demo/releases/download/v1.0.0/Demo-1.0.0.zip",
                ),
                ("git-url", &bare_str),
                ("branch", "main"),
            ],
            &[],
        );

        let first = ScoopPublisher::new().publish(cfg.clone(), None).unwrap();
        assert!(first.success);
        let pushed = run_cmd(
            git_in(&bare).args(["show", "main:bucket/demo.json"]),
            "git show",
        )
        .unwrap();
        let val: Value = serde_json::from_str(&pushed).unwrap();
        assert_eq!(val["version"], "1.0.0");

        let second = ScoopPublisher::new().publish(cfg, None).unwrap();
        assert_eq!(second.message, "demo is already up to date");
    }

    #[test]
    fn github_api_creates_scoop_manifest_and_pr_with_bearer_auth() {
        let dir = tempdir().unwrap();
        let zip = dir.path().join("MyApp-1.3.0.zip");
        std::fs::write(&zip, b"scoop zip").unwrap();

        // Direct update test
        let (base_url, recorded, handle) = spawn_mock_server(vec![
            (404, r#"{"message":"Not Found"}"#.to_string()),
            (
                201,
                r#"{"content":{"html_url":"https://github.com/acme/scoop-bucket/blob/main/bucket/my-app.json"}}"#
                    .to_string(),
            ),
        ]);

        let cfg = make_config(
            &zip,
            Some("1.3.0"),
            &[
                ("bucket", "acme/scoop-bucket"),
                ("name", "my-app"),
                (
                    "download-url",
                    "https://github.com/acme/my-app/releases/download/v1.3.0/MyApp-1.3.0.zip",
                ),
                ("branch", "main"),
                ("api-base", &base_url),
            ],
            &[("SCOOP_BUCKET_GITHUB_TOKEN", "scoop-secret")],
        );

        let result = ScoopPublisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();
        assert_eq!(
            result.message,
            "https://github.com/acme/scoop-bucket/blob/main/bucket/my-app.json"
        );
        let reqs = recorded.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        for req in reqs.iter() {
            assert_eq!(req.authorization.as_deref(), Some("Bearer scoop-secret"));
        }
        let put_json: Value = serde_json::from_str(&reqs[1].body).unwrap();
        let decoded = String::from_utf8(
            BASE64_STANDARD
                .decode(put_json["content"].as_str().unwrap())
                .unwrap(),
        )
        .unwrap();
        let manifest: Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(manifest["version"], "1.3.0");

        // PR mode test
        let (base_url2, recorded2, handle2) = spawn_mock_server(vec![
            (200, r#"{"default_branch":"main"}"#.to_string()),
            (404, r#"{"message":"Not Found"}"#.to_string()),
            (200, r#"{"object":{"sha":"main-sha"}}"#.to_string()),
            (201, r#"{"ref":"refs/heads/fastforge/scoop-my-app-1.3.0"}"#.to_string()),
            (404, r#"{"message":"Not Found"}"#.to_string()),
            (201, r#"{"content":{"html_url":"https://github.com/acme/scoop-bucket/blob/b/bucket/my-app.json"}}"#.to_string()),
            (201, r#"{"html_url":"https://github.com/acme/scoop-bucket/pull/7"}"#.to_string()),
        ]);

        let cfg2 = make_config(
            &zip,
            Some("1.3.0"),
            &[
                ("bucket", "acme/scoop-bucket"),
                ("name", "my-app"),
                (
                    "download-url",
                    "https://github.com/acme/my-app/releases/download/v1.3.0/MyApp-1.3.0.zip",
                ),
                ("create-pr", "true"),
                ("api-base", &base_url2),
            ],
            &[("GITHUB_TOKEN", "gh-secret")],
        );

        let pr_res = ScoopPublisher::new().publish(cfg2, None).unwrap();
        handle2.join().unwrap();
        assert_eq!(
            pr_res.message,
            "https://github.com/acme/scoop-bucket/pull/7"
        );
        let reqs2 = recorded2.lock().unwrap();
        assert_eq!(reqs2.len(), 7);
        for req in reqs2.iter() {
            assert_eq!(req.authorization.as_deref(), Some("Bearer gh-secret"));
        }
    }
}
