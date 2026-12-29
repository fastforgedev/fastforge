//! Homebrew Cask publisher: generates a macOS Cask `.rb` definition with
//! SHA-256 checksums and updates a Homebrew Tap repository via the GitHub
//! Contents / Pull Request API or `git` CLI.

use crate::publisher::common::{
    argument, argument_or_env, artifact_path, file_name, http_client, resolve_app_version,
    to_publish_error,
};
use crate::publisher::github::{encode_uri_component, flag, is_valid_repository};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use reqwest::StatusCode;
use reqwest::blocking::{Client, RequestBuilder};
use reqwest::header::{ACCEPT, AUTHORIZATION, USER_AGENT};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct HomebrewCaskPublisher;

const PUBLISHER_NAME: &str = "homebrew-cask";
const ENV_TAP_REPO: &str = "HOMEBREW_TAP_REPO";
const ENV_TAP_GITHUB_TOKEN: &str = "HOMEBREW_TAP_GITHUB_TOKEN";
const ENV_GITHUB_TOKEN: &str = "GITHUB_TOKEN";
const ENV_TAP_BRANCH: &str = "HOMEBREW_TAP_BRANCH";
const ENV_TAP_GIT_URL: &str = "HOMEBREW_TAP_GIT_URL";
const ENV_TAP_API_BASE: &str = "HOMEBREW_TAP_API_BASE";

const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
const DEFAULT_CASK_DIRECTORY: &str = "Casks";
const GITHUB_ACCEPT: &str = "application/vnd.github+json";
const GITHUB_API_VERSION: &str = "2022-11-28";

const SUPPORTED_EXTENSIONS: &[&str] = &[".dmg", ".zip", ".pkg", ".tar.gz", ".tgz"];

#[derive(Debug, Clone, PartialEq, Eq)]
enum CaskSource {
    Single {
        url: String,
        sha256: String,
    },
    DualArch {
        arm_url: String,
        arm_sha256: String,
        intel_url: String,
        intel_sha256: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct UninstallSpec {
    quit: Vec<String>,
    pkgutil: Vec<String>,
    delete: Vec<String>,
}

impl UninstallSpec {
    fn is_empty(&self) -> bool {
        self.quit.is_empty() && self.pkgutil.is_empty() && self.delete.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CaskSpec {
    token: String,
    version: String,
    source: CaskSource,
    url_verified: Option<String>,
    name: String,
    desc: Option<String>,
    homepage: String,
    auto_updates: bool,
    depends_on_macos: Option<String>,
    apps: Vec<String>,
    pkgs: Vec<String>,
    binaries: Vec<String>,
    uninstall: UninstallSpec,
    zap_trash: Vec<String>,
    caveats: Option<String>,
    template_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DeliveryTarget {
    GitHubApi {
        tap_repo: String,
        token: String,
        api_base: String,
        branch: Option<String>,
        create_pr: bool,
        pr_branch: Option<String>,
        pr_title: Option<String>,
        pr_body: Option<String>,
    },
    GitCli {
        git_url: String,
        branch: Option<String>,
        push: bool,
    },
    LocalOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HomebrewCaskConfig {
    cask: CaskSpec,
    directory: String,
    commit_message: String,
    commit_author_name: Option<String>,
    commit_author_email: Option<String>,
    output_path: Option<PathBuf>,
    delivery: DeliveryTarget,
}

impl HomebrewCaskConfig {
    fn parse(config: &PublishConfig) -> Result<Self, PublishError> {
        let primary_artifact = PathBuf::from(artifact_path(config)?);
        ensure_supported_artifact(&primary_artifact)?;
        let primary_file = file_name(&primary_artifact.display().to_string())?;

        let version = resolve_cask_version(config)?;
        validate_single_line("version", &version)?;

        let source = parse_cask_source(config, &primary_artifact)?;
        let url_verified = trimmed_arg(config, &["url-verified", "verified"]);
        if let Some(ref verified) = url_verified {
            validate_single_line("url-verified", verified)?;
        }

        let explicit_name = trimmed_arg(config, &["name", "app-name"]);
        let token = match trimmed_arg(config, &["token", "cask", "cask-name", "package"]) {
            Some(token) => token,
            None => derive_token(explicit_name.as_deref(), &primary_file),
        };
        if !is_valid_cask_token(&token) {
            return Err(PublishError::General(format!(
                "Invalid Homebrew Cask token `{token}`. Use lowercase ASCII letters, digits, hyphens, or `@` (e.g., `my-app`)."
            )));
        }

        let name = explicit_name.unwrap_or_else(|| token.clone());
        validate_single_line("name", &name)?;

        let desc = trimmed_arg(config, &["desc", "description"]);
        if let Some(ref d) = desc {
            validate_single_line("desc", d)?;
        }

        let homepage = match trimmed_arg(config, &["homepage"]) {
            Some(homepage) => {
                validate_http_url("homepage", &homepage)?;
                homepage
            }
            None => infer_github_homepage(&source).ok_or_else(|| {
                PublishError::General(
                    "`homepage` is required (could not be inferred from the download URL)."
                        .to_string(),
                )
            })?,
        };

        let auto_updates = flag(config, &["auto-updates"]);
        let depends_on_macos = trimmed_arg(config, &["depends-on-macos"]);
        if let Some(ref macos) = depends_on_macos {
            validate_single_line("depends-on-macos", macos)?;
        }

        let mut apps = csv_arg(config, &["app"]);
        let mut pkgs = csv_arg(config, &["pkg"]);
        let binaries = csv_arg(config, &["binary"]);

        if apps.is_empty() && pkgs.is_empty() && binaries.is_empty() {
            if primary_file.to_ascii_lowercase().ends_with(".pkg") {
                pkgs.push(primary_file.clone());
            } else if primary_file.to_ascii_lowercase().ends_with(".zip") {
                if let Some(detected) = detect_app_in_zip(&primary_artifact) {
                    apps.push(detected);
                } else {
                    apps.push(default_app_bundle_name(&name));
                }
            } else {
                apps.push(default_app_bundle_name(&name));
            }
        }

        for app in &apps {
            validate_single_line("app", app)?;
        }
        for pkg in &pkgs {
            validate_single_line("pkg", pkg)?;
        }
        for bin in &binaries {
            validate_single_line("binary", bin)?;
        }

        let uninstall = UninstallSpec {
            quit: csv_arg(config, &["uninstall-quit"]),
            pkgutil: csv_arg(config, &["uninstall-pkgutil"]),
            delete: csv_arg(config, &["uninstall-delete"]),
        };
        for item in uninstall
            .quit
            .iter()
            .chain(uninstall.pkgutil.iter())
            .chain(uninstall.delete.iter())
        {
            validate_single_line("uninstall", item)?;
        }

        let zap_trash = csv_arg(config, &["zap-trash"]);
        for item in &zap_trash {
            validate_single_line("zap-trash", item)?;
        }

        let caveats = argument(config, &["caveats"]).filter(|v| !v.trim().is_empty());
        let template_path = trimmed_arg(config, &["template"]).map(PathBuf::from);
        if let Some(ref template) = template_path
            && !template.is_file()
        {
            return Err(PublishError::General(format!(
                "Cask template file does not exist: {}",
                template.display()
            )));
        }

        let directory = sanitize_repo_directory(
            trimmed_arg(config, &["directory"])
                .as_deref()
                .unwrap_or(DEFAULT_CASK_DIRECTORY),
        )?;

        let commit_message = trimmed_arg(config, &["commit-message"])
            .unwrap_or_else(|| format!("Update {token} to {version}"));
        let commit_author_name = trimmed_arg(config, &["commit-author-name"]);
        let commit_author_email = trimmed_arg(config, &["commit-author-email"]);
        if commit_author_name.is_some() ^ commit_author_email.is_some() {
            return Err(PublishError::General(
                "Both `commit-author-name` and `commit-author-email` must be provided together."
                    .to_string(),
            ));
        }

        let output_path = trimmed_arg(config, &["output-path"]).map(PathBuf::from);

        let push = !argument(config, &["push"]).is_some_and(|v| v == "false" || v == "0");
        let dry_run = flag(config, &["dry-run"]);
        let git_url = argument_or_env(config, &["git-url"], &[ENV_TAP_GIT_URL])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let branch = argument_or_env(config, &["branch", "tap-branch"], &[ENV_TAP_BRANCH])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let delivery = if dry_run {
            DeliveryTarget::LocalOnly
        } else if let Some(git_url) = git_url {
            DeliveryTarget::GitCli {
                git_url,
                branch,
                push,
            }
        } else if !push {
            DeliveryTarget::LocalOnly
        } else {
            let tap_repo =
                argument_or_env(config, &["tap", "tap-repo", "repo"], &[ENV_TAP_REPO])
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| {
                        PublishError::General(format!(
                            "Homebrew Tap repository is required. Provide `tap` (e.g., `owner/homebrew-tap`), `{ENV_TAP_REPO}`, or `git-url`."
                        ))
                    })?;
            if !is_valid_repository(&tap_repo) {
                return Err(PublishError::General(format!(
                    "Invalid Homebrew Tap repository format. Expected `owner/repo` (e.g., `owner/homebrew-tap`). Current value: `{tap_repo}`"
                )));
            }
            let github_token = argument_or_env(
                config,
                &["tap-token", "github-token"],
                &[ENV_TAP_GITHUB_TOKEN, ENV_GITHUB_TOKEN],
            )
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                PublishError::General(format!(
                    "Missing `{ENV_TAP_GITHUB_TOKEN}` or `{ENV_GITHUB_TOKEN}` environment variable."
                ))
            })?;
            let api_base = argument_or_env(config, &["api-base"], &[ENV_TAP_API_BASE])
                .map(|v| v.trim().trim_end_matches('/').to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| DEFAULT_GITHUB_API_BASE.to_string());
            validate_http_url("api-base", &api_base)?;

            DeliveryTarget::GitHubApi {
                tap_repo,
                token: github_token,
                api_base,
                branch,
                create_pr: flag(config, &["create-pr", "pull-request", "pr"]),
                pr_branch: trimmed_arg(config, &["pr-branch"]),
                pr_title: trimmed_arg(config, &["pr-title"]),
                pr_body: argument(config, &["pr-body"]).filter(|v| !v.trim().is_empty()),
            }
        };

        Ok(Self {
            cask: CaskSpec {
                token,
                version,
                source,
                url_verified,
                name,
                desc,
                homepage,
                auto_updates,
                depends_on_macos,
                apps,
                pkgs,
                binaries,
                uninstall,
                zap_trash,
                caveats,
                template_path,
            },
            directory,
            commit_message,
            commit_author_name,
            commit_author_email,
            output_path,
            delivery,
        })
    }

    fn cask_repo_path(&self) -> String {
        if self.directory.is_empty() {
            format!("{}.rb", self.cask.token)
        } else {
            format!("{}/{}.rb", self.directory, self.cask.token)
        }
    }
}

impl AppPublisher for HomebrewCaskPublisher {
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
        let parsed = HomebrewCaskConfig::parse(config)?;
        let rendered = render_cask(&parsed.cask)?;

        if let Some(ref output_path) = parsed.output_path {
            if let Some(parent) = output_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(output_path, &rendered)?;
        }

        let message = match &parsed.delivery {
            DeliveryTarget::LocalOnly => {
                if let Some(ref output_path) = parsed.output_path {
                    output_path.display().to_string()
                } else {
                    let dir = scratch_dir()?;
                    let file_path = dir.join(format!("{}.rb", parsed.cask.token));
                    std::fs::write(&file_path, &rendered)?;
                    file_path.display().to_string()
                }
            }
            DeliveryTarget::GitCli {
                git_url,
                branch,
                push,
            } => publish_via_git(&parsed, &rendered, git_url, branch.as_deref(), *push)?,
            DeliveryTarget::GitHubApi {
                tap_repo,
                token,
                api_base,
                branch,
                create_pr,
                pr_branch,
                pr_title,
                pr_body,
            } => {
                let client = http_client()?;
                publish_via_github_api(
                    &client,
                    &parsed,
                    &rendered,
                    tap_repo,
                    token,
                    api_base,
                    branch.as_deref(),
                    *create_pr,
                    pr_branch.as_deref(),
                    pr_title.as_deref(),
                    pr_body.as_deref(),
                )?
            }
        };

        Ok(PublishResult {
            success: true,
            message,
        })
    }
}

// ── Parsing & Validation Helpers ──────────────────────────────────────────────

fn trimmed_arg(config: &PublishConfig, keys: &[&str]) -> Option<String> {
    argument(config, keys)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn csv_arg(config: &PublishConfig, keys: &[&str]) -> Vec<String> {
    argument(config, keys)
        .map(|v| {
            v.split(',')
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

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
            "homebrew-cask publishes macOS artifacts (.dmg, .zip, .pkg, .tar.gz, .tgz), not `{name}`"
        )));
    }
    Ok(())
}

fn resolve_cask_version(config: &PublishConfig) -> Result<String, PublishError> {
    if let Some(explicit) = trimmed_arg(config, &["version"]) {
        return Ok(explicit);
    }
    match resolve_app_version(config)? {
        Some(version) => Ok(version.text),
        None => Err(PublishError::General(
            "App version is required for homebrew-cask. Provide `--app-version` or `--publish-arg version=<version>`."
                .to_string(),
        )),
    }
}

fn parse_cask_source(
    config: &PublishConfig,
    primary_artifact: &Path,
) -> Result<CaskSource, PublishError> {
    let arm_url = trimmed_arg(config, &["arm-url", "arm64-url"]);
    let intel_url = trimmed_arg(config, &["intel-url", "x86_64-url", "x64-url"]);

    match (arm_url, intel_url) {
        (Some(arm_url), Some(intel_url)) => {
            validate_http_url("arm-url", &arm_url)?;
            validate_http_url("intel-url", &intel_url)?;

            let arm_path = trimmed_arg(config, &["arm-path", "arm64-path"]).map(PathBuf::from);
            let intel_path =
                trimmed_arg(config, &["intel-path", "x86_64-path", "x64-path"]).map(PathBuf::from);
            let arm_has_explicit = arm_path.is_some()
                || trimmed_arg(config, &["arm-sha256", "arm64-sha256"]).is_some();
            let intel_has_explicit = intel_path.is_some()
                || trimmed_arg(config, &["intel-sha256", "x86_64-sha256", "x64-sha256"]).is_some();

            let arm_sha256 = resolve_arch_sha256(
                config,
                &["arm-sha256", "arm64-sha256"],
                arm_path.as_deref(),
                (!arm_has_explicit && intel_has_explicit).then_some(primary_artifact),
                "arm",
            )?;
            let intel_sha256 = resolve_arch_sha256(
                config,
                &["intel-sha256", "x86_64-sha256", "x64-sha256"],
                intel_path.as_deref(),
                (!intel_has_explicit && arm_has_explicit).then_some(primary_artifact),
                "intel",
            )?;

            Ok(CaskSource::DualArch {
                arm_url,
                arm_sha256,
                intel_url,
                intel_sha256,
            })
        }
        (Some(_), None) | (None, Some(_)) => Err(PublishError::General(
            "Dual-architecture mode requires both `arm-url` and `intel-url`. For a single or universal artifact, use `download-url`."
                .to_string(),
        )),
        (None, None) => {
            let url = trimmed_arg(config, &["download-url", "url", "source-url"]).ok_or_else(
                || {
                    PublishError::General(
                        "`download-url` (or `url` / `source-url`) is required: the public URL Homebrew downloads this artifact from, such as its GitHub release asset."
                            .to_string(),
                    )
                },
            )?;
            validate_http_url("download-url", &url)?;

            let sha256 = match trimmed_arg(config, &["sha256"]) {
                Some(explicit) => normalize_sha256("sha256", &explicit)?,
                None => sha256_file(primary_artifact)?,
            };

            Ok(CaskSource::Single { url, sha256 })
        }
    }
}

fn resolve_arch_sha256(
    config: &PublishConfig,
    sha_keys: &[&str],
    explicit_path: Option<&Path>,
    fallback_path: Option<&Path>,
    arch_label: &str,
) -> Result<String, PublishError> {
    if let Some(explicit_sha) = trimmed_arg(config, sha_keys) {
        return normalize_sha256(&format!("{arch_label}-sha256"), &explicit_sha);
    }
    if let Some(path) = explicit_path {
        ensure_supported_artifact(path)?;
        return sha256_file(path);
    }
    if let Some(path) = fallback_path {
        return sha256_file(path);
    }
    Err(PublishError::General(format!(
        "Dual-architecture mode requires `{arch_label}-path` or `{arch_label}-sha256`."
    )))
}

fn normalize_sha256(field: &str, value: &str) -> Result<String, PublishError> {
    let trimmed = value.trim();
    if trimmed == "no_check" || trimmed == ":no_check" {
        return Ok("no_check".to_string());
    }
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(trimmed.to_ascii_lowercase());
    }
    Err(PublishError::General(format!(
        "Invalid `{field}` value `{trimmed}`: expected 64 hexadecimal characters or `no_check`."
    )))
}

fn sha256_file(path: &Path) -> Result<String, PublishError> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)?;
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

fn validate_http_url(field: &str, url: &str) -> Result<(), PublishError> {
    let valid_scheme = url.starts_with("https://") || url.starts_with("http://");
    let scheme_len = if url.starts_with("https://") { 8 } else { 7 };
    if !valid_scheme || url.len() <= scheme_len || url.chars().any(char::is_whitespace) {
        return Err(PublishError::General(format!(
            "Invalid `{field}` URL `{url}`: expected an `https://` or `http://` URL without whitespace."
        )));
    }
    validate_single_line(field, url)
}

fn validate_single_line(field: &str, value: &str) -> Result<(), PublishError> {
    if value.chars().any(|c| c == '\n' || c == '\r' || c == '\0') {
        return Err(PublishError::General(format!(
            "Invalid `{field}` value: control characters and newlines are not allowed."
        )));
    }
    Ok(())
}

fn is_valid_cask_token(token: &str) -> bool {
    let Some(first) = token.bytes().next() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    token
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'@')
}

fn derive_token(name: Option<&str>, file_name: &str) -> String {
    let raw = match name {
        Some(n) => n.to_string(),
        None => strip_artifact_extension(file_name).to_string(),
    };
    let mut out = String::new();
    let mut prev_hyphen = false;
    for ch in raw.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() || lower == '@' {
            out.push(lower);
            prev_hyphen = false;
        } else if !prev_hyphen && !out.is_empty() {
            out.push('-');
            prev_hyphen = true;
        }
    }
    out.trim_matches('-').to_string()
}

fn strip_artifact_extension(file_name: &str) -> &str {
    let lower = file_name.to_ascii_lowercase();
    for ext in SUPPORTED_EXTENSIONS {
        if lower.ends_with(ext) {
            return &file_name[..file_name.len() - ext.len()];
        }
    }
    file_name
}

fn default_app_bundle_name(name: &str) -> String {
    if name.to_ascii_lowercase().ends_with(".app") {
        name.to_string()
    } else {
        format!("{name}.app")
    }
}

fn detect_app_in_zip(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).ok()?;
        let Ok(entry_name) = entry.name() else {
            continue;
        };
        let trimmed = entry_name.trim_start_matches("./");
        if trimmed.starts_with("__MACOSX/") {
            continue;
        }
        if let Some(top_level) = trimmed.split('/').next()
            && top_level.ends_with(".app")
            && !top_level.is_empty()
        {
            return Some(top_level.to_string());
        }
    }
    None
}

fn infer_github_homepage(source: &CaskSource) -> Option<String> {
    let url = match source {
        CaskSource::Single { url, .. } => url.as_str(),
        CaskSource::DualArch { arm_url, .. } => arm_url.as_str(),
    };
    let rest = url.strip_prefix("https://github.com/")?;
    let mut parts = rest.split('/');
    let owner = parts.next().filter(|s| !s.is_empty())?;
    let repo = parts.next().filter(|s| !s.is_empty())?;
    let section = parts.next()?;
    if matches!(section, "releases" | "archive" | "raw") {
        Some(format!("https://github.com/{owner}/{repo}"))
    } else {
        None
    }
}

fn sanitize_repo_directory(raw: &str) -> Result<String, PublishError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "." {
        return Ok(String::new());
    }
    if trimmed.starts_with('/') || trimmed.contains('\\') {
        return Err(PublishError::General(format!(
            "Invalid `directory` value `{trimmed}`: must be a relative POSIX path inside the Tap repository."
        )));
    }
    let mut segments = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(PublishError::General(format!(
                "Invalid `directory` value `{trimmed}`: path traversal (`..`) is not allowed."
            )));
        }
        segments.push(segment);
    }
    Ok(segments.join("/"))
}

// ── Cask Rendering ────────────────────────────────────────────────────────────

fn ruby_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => escaped.push_str(r"\\"),
            '"' => escaped.push_str(r#"\""#),
            '#' if matches!(chars.peek(), Some('{')) => escaped.push_str(r"\#"),
            _ => escaped.push(ch),
        }
    }
    escaped.push('"');
    escaped
}

fn format_sha256_stanza(indent: &str, sha256: &str) -> String {
    if sha256 == "no_check" {
        format!("{indent}sha256 :no_check")
    } else {
        format!("{indent}sha256 {}", ruby_string(sha256))
    }
}

fn format_url_stanza(indent: &str, url: &str, verified: Option<&str>) -> String {
    match verified {
        Some(v) => format!(
            "{indent}url {},\n{indent}    verified: {}",
            ruby_string(url),
            ruby_string(v)
        ),
        None => format!("{indent}url {}", ruby_string(url)),
    }
}

fn format_ruby_value_or_array(items: &[String], array_indent: &str) -> String {
    if items.len() == 1 {
        ruby_string(&items[0])
    } else {
        let mut out = String::from("[\n");
        for item in items {
            out.push_str(&format!("{array_indent}  {},\n", ruby_string(item)));
        }
        out.push_str(&format!("{array_indent}]"));
        out
    }
}

fn render_cask(spec: &CaskSpec) -> Result<String, PublishError> {
    if let Some(ref template_path) = spec.template_path {
        return render_from_template(spec, template_path);
    }

    let mut lines = Vec::new();
    lines.push(format!("cask {} do", ruby_string(&spec.token)));
    lines.push(format!("  version {}", ruby_string(&spec.version)));

    match &spec.source {
        CaskSource::Single { url, sha256 } => {
            lines.push(format_sha256_stanza("  ", sha256));
            lines.push(String::new());
            lines.push(format_url_stanza("  ", url, spec.url_verified.as_deref()));
        }
        CaskSource::DualArch {
            arm_url,
            arm_sha256,
            intel_url,
            intel_sha256,
        } => {
            lines.push(String::new());
            lines.push("  on_arm do".to_string());
            lines.push(format_sha256_stanza("    ", arm_sha256));
            lines.push(format_url_stanza(
                "    ",
                arm_url,
                spec.url_verified.as_deref(),
            ));
            lines.push("  end".to_string());
            lines.push("  on_intel do".to_string());
            lines.push(format_sha256_stanza("    ", intel_sha256));
            lines.push(format_url_stanza(
                "    ",
                intel_url,
                spec.url_verified.as_deref(),
            ));
            lines.push("  end".to_string());
            lines.push(String::new());
        }
    }

    lines.push(format!("  name {}", ruby_string(&spec.name)));
    if let Some(ref desc) = spec.desc {
        lines.push(format!("  desc {}", ruby_string(desc)));
    }
    lines.push(format!("  homepage {}", ruby_string(&spec.homepage)));

    if spec.auto_updates || spec.depends_on_macos.is_some() {
        lines.push(String::new());
        if spec.auto_updates {
            lines.push("  auto_updates true".to_string());
        }
        if let Some(ref macos) = spec.depends_on_macos {
            lines.push(format!("  depends_on macos: {}", ruby_string(macos)));
        }
    }

    lines.push(String::new());
    for app in &spec.apps {
        lines.push(format!("  app {}", ruby_string(app)));
    }
    for pkg in &spec.pkgs {
        lines.push(format!("  pkg {}", ruby_string(pkg)));
    }
    for binary in &spec.binaries {
        lines.push(format!("  binary {}", ruby_string(binary)));
    }

    if !spec.uninstall.is_empty() {
        lines.push(String::new());
        let mut entries: Vec<(&str, &[String])> = Vec::new();
        if !spec.uninstall.quit.is_empty() {
            entries.push(("quit", &spec.uninstall.quit));
        }
        if !spec.uninstall.pkgutil.is_empty() {
            entries.push(("pkgutil", &spec.uninstall.pkgutil));
        }
        if !spec.uninstall.delete.is_empty() {
            entries.push(("delete", &spec.uninstall.delete));
        }

        let max_key_len = entries.iter().map(|(k, _)| k.len()).max().unwrap_or(0);
        for (idx, (key, values)) in entries.iter().enumerate() {
            let prefix = if idx == 0 {
                "  uninstall "
            } else {
                "            "
            };
            let pad = " ".repeat(max_key_len - key.len());
            let trailing = if idx + 1 < entries.len() { "," } else { "" };
            let formatted = format_ruby_value_or_array(values, "            ");
            lines.push(format!("{prefix}{key}:{pad} {formatted}{trailing}"));
        }
    }

    if !spec.zap_trash.is_empty() {
        lines.push(String::new());
        let formatted = format_ruby_value_or_array(&spec.zap_trash, "  ");
        lines.push(format!("  zap trash: {formatted}"));
    }

    if let Some(ref caveats) = spec.caveats {
        lines.push(String::new());
        let delimiter = choose_heredoc_delimiter(caveats);
        lines.push(format!("  caveats <<~{delimiter}"));
        for caveat_line in caveats.lines() {
            if caveat_line.is_empty() {
                lines.push(String::new());
            } else {
                lines.push(format!("    {caveat_line}"));
            }
        }
        lines.push(format!("  {delimiter}"));
    }

    lines.push("end".to_string());
    Ok(lines.join("\n") + "\n")
}

fn choose_heredoc_delimiter(body: &str) -> String {
    let mut candidate = "EOS".to_string();
    let mut suffix = 1usize;
    while body.lines().any(|line| line.trim() == candidate) {
        candidate = format!("EOS_{suffix}");
        suffix += 1;
    }
    candidate
}

fn render_from_template(spec: &CaskSpec, path: &Path) -> Result<String, PublishError> {
    let template = std::fs::read_to_string(path)?;
    let (single_url, single_sha, arm_url, arm_sha, intel_url, intel_sha) = match &spec.source {
        CaskSource::Single { url, sha256 } => (url.as_str(), sha256.as_str(), "", "", "", ""),
        CaskSource::DualArch {
            arm_url,
            arm_sha256,
            intel_url,
            intel_sha256,
        } => (
            arm_url.as_str(),
            arm_sha256.as_str(),
            arm_url.as_str(),
            arm_sha256.as_str(),
            intel_url.as_str(),
            intel_sha256.as_str(),
        ),
    };

    let mut rendered = template
        .replace("{{token}}", &spec.token)
        .replace("{{version}}", &spec.version)
        .replace("{{url}}", single_url)
        .replace("{{sha256}}", single_sha)
        .replace("{{arm_url}}", arm_url)
        .replace("{{arm_sha256}}", arm_sha)
        .replace("{{intel_url}}", intel_url)
        .replace("{{intel_sha256}}", intel_sha)
        .replace("{{name}}", &spec.name)
        .replace("{{desc}}", spec.desc.as_deref().unwrap_or(""))
        .replace("{{homepage}}", &spec.homepage)
        .replace(
            "{{url_verified}}",
            spec.url_verified.as_deref().unwrap_or(""),
        )
        .replace(
            "{{app}}",
            spec.apps.first().map(String::as_str).unwrap_or(""),
        )
        .replace(
            "{{pkg}}",
            spec.pkgs.first().map(String::as_str).unwrap_or(""),
        )
        .replace(
            "{{binary}}",
            spec.binaries.first().map(String::as_str).unwrap_or(""),
        );

    if !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    Ok(rendered)
}

// ── GitHub API Delivery ───────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct RepoInfoResponse {
    default_branch: String,
}

#[derive(Debug, Deserialize)]
struct ContentGetResponse {
    sha: String,
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ContentPutResponse {
    content: Option<ContentPutFile>,
}

#[derive(Debug, Deserialize)]
struct ContentPutFile {
    html_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitRefResponse {
    object: GitRefObject,
}

#[derive(Debug, Deserialize)]
struct GitRefObject {
    sha: String,
}

#[derive(Debug, Deserialize)]
struct PullRequestResponse {
    html_url: String,
}

fn github_request(builder: RequestBuilder, token: &str) -> RequestBuilder {
    builder
        .header(AUTHORIZATION, format!("Bearer {token}"))
        .header(ACCEPT, GITHUB_ACCEPT)
        .header("X-GitHub-Api-Version", GITHUB_API_VERSION)
        .header(USER_AGENT, "fastforge")
}

fn encode_repo_path(path: &str) -> String {
    path.split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/")
}

#[allow(clippy::too_many_arguments)]
fn publish_via_github_api(
    client: &Client,
    config: &HomebrewCaskConfig,
    cask_content: &str,
    tap_repo: &str,
    token: &str,
    api_base: &str,
    branch: Option<&str>,
    create_pr: bool,
    pr_branch: Option<&str>,
    pr_title: Option<&str>,
    pr_body: Option<&str>,
) -> Result<String, PublishError> {
    let repo_path = config.cask_repo_path();

    if create_pr {
        let base_branch = match branch {
            Some(b) => b.to_string(),
            None => get_default_branch(client, api_base, tap_repo, token)?,
        };

        if let Some(existing) = get_file_content(
            client,
            api_base,
            tap_repo,
            &repo_path,
            Some(&base_branch),
            token,
        )? && existing.decoded_content.as_deref() == Some(cask_content)
        {
            return Ok(format!("{} is already up to date", config.cask.token));
        }

        let head_branch = pr_branch
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| default_pr_branch(&config.cask.token, &config.cask.version));

        let base_sha = get_branch_sha(client, api_base, tap_repo, &base_branch, token)?;
        ensure_branch_exists(client, api_base, tap_repo, &head_branch, &base_sha, token)?;

        let existing_on_head = get_file_content(
            client,
            api_base,
            tap_repo,
            &repo_path,
            Some(&head_branch),
            token,
        )?;
        let already_updated_on_head = existing_on_head
            .as_ref()
            .and_then(|e| e.decoded_content.as_deref())
            == Some(cask_content);

        if !already_updated_on_head {
            put_file_content(
                client,
                api_base,
                tap_repo,
                &repo_path,
                cask_content,
                &config.commit_message,
                Some(&head_branch),
                existing_on_head.as_ref().map(|e| e.sha.as_str()),
                config.commit_author_name.as_deref(),
                config.commit_author_email.as_deref(),
                token,
            )?;
        }

        let title = pr_title.unwrap_or(&config.commit_message);
        let default_body = default_pr_body(&config.cask);
        let body = pr_body.unwrap_or(&default_body);

        create_or_find_pr(
            client,
            api_base,
            tap_repo,
            title,
            &head_branch,
            &base_branch,
            body,
            token,
        )
    } else {
        let existing = get_file_content(client, api_base, tap_repo, &repo_path, branch, token)?;
        if let Some(ref file) = existing
            && file.decoded_content.as_deref() == Some(cask_content)
        {
            return Ok(format!("{} is already up to date", config.cask.token));
        }

        let html_url = put_file_content(
            client,
            api_base,
            tap_repo,
            &repo_path,
            cask_content,
            &config.commit_message,
            branch,
            existing.as_ref().map(|e| e.sha.as_str()),
            config.commit_author_name.as_deref(),
            config.commit_author_email.as_deref(),
            token,
        )?;
        Ok(html_url.unwrap_or_else(|| {
            let target_ref = branch.unwrap_or("HEAD");
            format!("https://github.com/{tap_repo}/blob/{target_ref}/{repo_path}")
        }))
    }
}

struct ExistingGitHubFile {
    sha: String,
    decoded_content: Option<String>,
}

fn get_default_branch(
    client: &Client,
    api_base: &str,
    tap_repo: &str,
    token: &str,
) -> Result<String, PublishError> {
    let url = format!("{api_base}/repos/{tap_repo}");
    let response = github_request(client.get(&url), token)
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Failed to fetch Tap repository `{tap_repo}` ({status}): {text}"
        )));
    }
    let repo: RepoInfoResponse = response.json().map_err(to_publish_error)?;
    Ok(repo.default_branch)
}

fn get_file_content(
    client: &Client,
    api_base: &str,
    tap_repo: &str,
    repo_path: &str,
    branch: Option<&str>,
    token: &str,
) -> Result<Option<ExistingGitHubFile>, PublishError> {
    let encoded_path = encode_repo_path(repo_path);
    let url = match branch {
        Some(b) => format!(
            "{api_base}/repos/{tap_repo}/contents/{encoded_path}?ref={}",
            encode_uri_component(b)
        ),
        None => format!("{api_base}/repos/{tap_repo}/contents/{encoded_path}"),
    };
    let response = github_request(client.get(&url), token)
        .send()
        .map_err(to_publish_error)?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Failed to read `{repo_path}` in `{tap_repo}` ({status}): {text}"
        )));
    }
    let parsed: ContentGetResponse = response.json().map_err(to_publish_error)?;
    let decoded_content = parsed.content.and_then(|encoded| {
        let cleaned: String = encoded
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        BASE64_STANDARD
            .decode(cleaned)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
    });
    Ok(Some(ExistingGitHubFile {
        sha: parsed.sha,
        decoded_content,
    }))
}

#[allow(clippy::too_many_arguments)]
fn put_file_content(
    client: &Client,
    api_base: &str,
    tap_repo: &str,
    repo_path: &str,
    cask_content: &str,
    commit_message: &str,
    branch: Option<&str>,
    existing_sha: Option<&str>,
    author_name: Option<&str>,
    author_email: Option<&str>,
    token: &str,
) -> Result<Option<String>, PublishError> {
    let encoded_path = encode_repo_path(repo_path);
    let url = format!("{api_base}/repos/{tap_repo}/contents/{encoded_path}");
    let mut payload = json!({
        "message": commit_message,
        "content": BASE64_STANDARD.encode(cask_content.as_bytes()),
    });
    if let Some(obj) = payload.as_object_mut() {
        if let Some(b) = branch {
            obj.insert("branch".to_string(), Value::String(b.to_string()));
        }
        if let Some(sha) = existing_sha {
            obj.insert("sha".to_string(), Value::String(sha.to_string()));
        }
        if let (Some(name), Some(email)) = (author_name, author_email) {
            let person = json!({ "name": name, "email": email });
            obj.insert("committer".to_string(), person.clone());
            obj.insert("author".to_string(), person);
        }
    }

    let response = github_request(client.put(&url), token)
        .json(&payload)
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Failed to update `{repo_path}` in `{tap_repo}` ({status}): {text}"
        )));
    }
    let parsed: ContentPutResponse = response.json().map_err(to_publish_error)?;
    Ok(parsed.content.and_then(|c| c.html_url))
}

fn get_branch_sha(
    client: &Client,
    api_base: &str,
    tap_repo: &str,
    branch: &str,
    token: &str,
) -> Result<String, PublishError> {
    let encoded_branch = encode_repo_path(branch);
    let url = format!("{api_base}/repos/{tap_repo}/git/ref/heads/{encoded_branch}");
    let response = github_request(client.get(&url), token)
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Failed to resolve base branch `{branch}` in `{tap_repo}` ({status}): {text}"
        )));
    }
    let parsed: GitRefResponse = response.json().map_err(to_publish_error)?;
    Ok(parsed.object.sha)
}

fn ensure_branch_exists(
    client: &Client,
    api_base: &str,
    tap_repo: &str,
    branch: &str,
    base_sha: &str,
    token: &str,
) -> Result<(), PublishError> {
    let url = format!("{api_base}/repos/{tap_repo}/git/refs");
    let body = json!({
        "ref": format!("refs/heads/{branch}"),
        "sha": base_sha,
    });
    let response = github_request(client.post(&url), token)
        .json(&body)
        .send()
        .map_err(to_publish_error)?;
    if response.status().is_success() || response.status() == StatusCode::UNPROCESSABLE_ENTITY {
        return Ok(());
    }
    let status = response.status();
    let text = response.text().unwrap_or_default();
    Err(PublishError::HttpError(format!(
        "Failed to create branch `{branch}` in `{tap_repo}` ({status}): {text}"
    )))
}

#[allow(clippy::too_many_arguments)]
fn create_or_find_pr(
    client: &Client,
    api_base: &str,
    tap_repo: &str,
    title: &str,
    head_branch: &str,
    base_branch: &str,
    body: &str,
    token: &str,
) -> Result<String, PublishError> {
    let url = format!("{api_base}/repos/{tap_repo}/pulls");
    let payload = json!({
        "title": title,
        "head": head_branch,
        "base": base_branch,
        "body": body,
    });
    let response = github_request(client.post(&url), token)
        .json(&payload)
        .send()
        .map_err(to_publish_error)?;

    if response.status().is_success() {
        let pr: PullRequestResponse = response.json().map_err(to_publish_error)?;
        return Ok(pr.html_url);
    }

    let status = response.status();
    let text = response.text().unwrap_or_default();
    if status == StatusCode::UNPROCESSABLE_ENTITY
        && let Some(owner) = tap_repo.split('/').next()
    {
        let query_url = format!(
            "{api_base}/repos/{tap_repo}/pulls?state=open&head={}&base={}",
            encode_uri_component(&format!("{owner}:{head_branch}")),
            encode_uri_component(base_branch)
        );
        let list_response = github_request(client.get(&query_url), token)
            .send()
            .map_err(to_publish_error)?;
        if list_response.status().is_success() {
            let prs: Vec<PullRequestResponse> = list_response.json().map_err(to_publish_error)?;
            if let Some(existing) = prs.into_iter().next() {
                return Ok(existing.html_url);
            }
        }
    }

    Err(PublishError::HttpError(format!(
        "Failed to create pull request in `{tap_repo}` ({status}): {text}"
    )))
}

fn default_pr_branch(token: &str, version: &str) -> String {
    let sanitized_version: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let sanitized_version = sanitized_version
        .replace("..", "-")
        .trim_matches(['-', '.'])
        .to_string();
    format!("fastforge/cask-{token}-{sanitized_version}")
}

fn default_pr_body(spec: &CaskSpec) -> String {
    let mut lines = vec![
        format!(
            "Automated Homebrew Cask update for `{}` to version `{}`.",
            spec.token, spec.version
        ),
        String::new(),
    ];
    match &spec.source {
        CaskSource::Single { url, sha256 } => {
            lines.push(format!("- **URL**: {url}"));
            lines.push(format!("- **SHA-256**: `{sha256}`"));
        }
        CaskSource::DualArch {
            arm_url,
            arm_sha256,
            intel_url,
            intel_sha256,
        } => {
            lines.push(format!("- **ARM64 URL**: {arm_url}"));
            lines.push(format!("- **ARM64 SHA-256**: `{arm_sha256}`"));
            lines.push(format!("- **Intel URL**: {intel_url}"));
            lines.push(format!("- **Intel SHA-256**: `{intel_sha256}`"));
        }
    }
    lines.join("\n")
}

// ── Git CLI Delivery ──────────────────────────────────────────────────────────

fn run_cmd(cmd: &mut Command, what: &str) -> Result<String, PublishError> {
    let output = cmd
        .output()
        .map_err(|e| PublishError::CommandFailed(format!("{what}: {e}")))?;
    if !output.status.success() {
        return Err(PublishError::CommandFailed(format!(
            "{what} failed: {}{}",
            String::from_utf8_lossy(&output.stderr).trim(),
            String::from_utf8_lossy(&output.stdout).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_in(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir);
    cmd
}

fn scratch_dir() -> Result<PathBuf, PublishError> {
    let dir = std::env::temp_dir().join(format!(
        "fastforge-homebrew-cask-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn publish_via_git(
    config: &HomebrewCaskConfig,
    cask_content: &str,
    git_url: &str,
    branch: Option<&str>,
    push: bool,
) -> Result<String, PublishError> {
    let work = scratch_dir()?;
    let checkout = work.join("tap");
    let repo_path = config.cask_repo_path();

    let result: Result<String, PublishError> = (|| {
        let mut clone_cmd = Command::new("git");
        clone_cmd.args(["clone", "--depth", "1"]);
        if let Some(b) = branch {
            clone_cmd.args(["--branch", b]);
        }
        clone_cmd.arg(git_url).arg(&checkout);
        run_cmd(&mut clone_cmd, "git clone")?;

        let target_file = checkout.join(&repo_path);
        if let Some(parent) = target_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target_file, cask_content)?;

        run_cmd(git_in(&checkout).args(["add", "--", &repo_path]), "git add")?;
        let changed = !git_in(&checkout)
            .args(["diff", "--cached", "--quiet"])
            .status()?
            .success();
        if !changed {
            return Ok(format!("{} is already up to date", config.cask.token));
        }

        let author_name = config.commit_author_name.as_deref().unwrap_or("fastforge");
        let author_email = config
            .commit_author_email
            .as_deref()
            .unwrap_or("fastforge@localhost");
        run_cmd(
            git_in(&checkout)
                .args([
                    "-c",
                    &format!("user.name={author_name}"),
                    "-c",
                    &format!("user.email={author_email}"),
                ])
                .args(["commit", "-m", &config.commit_message]),
            "git commit",
        )?;

        if !push {
            return Ok(checkout.display().to_string());
        }

        let mut push_cmd = git_in(&checkout);
        if let Some(b) = branch {
            push_cmd.args(["push", "origin", &format!("HEAD:{b}")]);
        } else {
            push_cmd.args(["push", "origin", "HEAD"]);
        }
        run_cmd(&mut push_cmd, "git push")?;

        Ok(format!("{git_url} ({repo_path})"))
    })();

    if push {
        let _ = std::fs::remove_dir_all(&work);
    }

    result
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;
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
    fn renders_single_dmg_cask_with_inferred_homepage_and_sha256() {
        let dir = tempdir().unwrap();
        let dmg = dir.path().join("MyApp-1.2.3.dmg");
        std::fs::write(&dmg, b"fake dmg bytes").unwrap();
        let expected_sha = sha256_file(&dmg).unwrap();

        let cfg = make_config(
            &dmg,
            Some("1.2.3"),
            &[
                ("token", "my-app"),
                ("name", "My App"),
                ("desc", "Fast cross-platform \"tool\" #{safe}"),
                (
                    "download-url",
                    "https://github.com/acme/my-app/releases/download/v1.2.3/MyApp-1.2.3.dmg",
                ),
                ("auto-updates", "true"),
                ("depends-on-macos", ">= :monterey"),
                (
                    "zap-trash",
                    "~/Library/Application Support/My App, ~/Library/Preferences/com.acme.myapp.plist",
                ),
                ("push", "false"),
            ],
            &[],
        );

        let parsed = HomebrewCaskConfig::parse(&cfg).unwrap();
        assert_eq!(parsed.cask.homepage, "https://github.com/acme/my-app");
        assert_eq!(parsed.cask_repo_path(), "Casks/my-app.rb");

        let rendered = render_cask(&parsed.cask).unwrap();
        let expected = format!(
            r#"cask "my-app" do
  version "1.2.3"
  sha256 "{expected_sha}"

  url "https://github.com/acme/my-app/releases/download/v1.2.3/MyApp-1.2.3.dmg"
  name "My App"
  desc "Fast cross-platform \"tool\" \#{{safe}}"
  homepage "https://github.com/acme/my-app"

  auto_updates true
  depends_on macos: ">= :monterey"

  app "My App.app"

  zap trash: [
    "~/Library/Application Support/My App",
    "~/Library/Preferences/com.acme.myapp.plist",
  ]
end
"#
        );
        assert_eq!(rendered, expected);
    }

    #[test]
    fn renders_dual_arch_cask_computing_both_checksums() {
        let dir = tempdir().unwrap();
        let arm_dmg = dir.path().join("MyApp-arm64.dmg");
        let intel_dmg = dir.path().join("MyApp-x86_64.dmg");
        std::fs::write(&arm_dmg, b"arm64 binary").unwrap();
        std::fs::write(&intel_dmg, b"x86_64 binary").unwrap();

        let arm_sha = sha256_file(&arm_dmg).unwrap();
        let intel_sha = sha256_file(&intel_dmg).unwrap();
        let intel_path = intel_dmg.display().to_string();

        let cfg = make_config(
            &arm_dmg,
            Some("2.0.0-beta.1"),
            &[
                ("token", "my-app"),
                ("name", "My App"),
                ("homepage", "https://myapp.example.com"),
                ("url-verified", "github.com/acme/my-app/"),
                (
                    "arm-url",
                    "https://github.com/acme/my-app/releases/download/v2.0.0-beta.1/MyApp-arm64.dmg",
                ),
                ("intel-path", &intel_path),
                (
                    "intel-url",
                    "https://github.com/acme/my-app/releases/download/v2.0.0-beta.1/MyApp-x86_64.dmg",
                ),
                ("app", "MyApp.app"),
                ("push", "false"),
            ],
            &[],
        );

        let parsed = HomebrewCaskConfig::parse(&cfg).unwrap();
        let rendered = render_cask(&parsed.cask).unwrap();
        assert!(rendered.contains("  on_arm do\n"));
        assert!(rendered.contains(&format!("    sha256 \"{arm_sha}\"\n")));
        assert!(rendered.contains("    url \"https://github.com/acme/my-app/releases/download/v2.0.0-beta.1/MyApp-arm64.dmg\",\n        verified: \"github.com/acme/my-app/\"\n"));
        assert!(rendered.contains("  on_intel do\n"));
        assert!(rendered.contains(&format!("    sha256 \"{intel_sha}\"\n")));
        assert!(rendered.contains("  app \"MyApp.app\"\n"));
    }

    #[test]
    fn renders_pkg_cask_with_uninstall_and_caveats() {
        let dir = tempdir().unwrap();
        let pkg = dir.path().join("DemoApp-1.0.0.pkg");
        std::fs::write(&pkg, b"pkg bytes").unwrap();

        let cfg = make_config(
            &pkg,
            Some("1.0.0"),
            &[
                ("name", "Demo App"),
                (
                    "download-url",
                    "https://downloads.example.com/DemoApp-1.0.0.pkg",
                ),
                ("homepage", "https://example.com"),
                ("sha256", "no_check"),
                ("uninstall-quit", "com.example.demo"),
                (
                    "uninstall-pkgutil",
                    "com.example.demo,com.example.demo.helper",
                ),
                ("caveats", "Requires reboot.\nEOS\nDone."),
                ("push", "false"),
            ],
            &[],
        );

        let parsed = HomebrewCaskConfig::parse(&cfg).unwrap();
        assert_eq!(parsed.cask.token, "demo-app");
        let rendered = render_cask(&parsed.cask).unwrap();
        assert!(rendered.contains("  sha256 :no_check\n"));
        assert!(rendered.contains("  pkg \"DemoApp-1.0.0.pkg\"\n"));
        assert!(rendered.contains("  uninstall quit:    \"com.example.demo\",\n"));
        assert!(rendered.contains("            pkgutil: [\n              \"com.example.demo\",\n              \"com.example.demo.helper\",\n            ]\n"));
        assert!(
            rendered.contains(
                "  caveats <<~EOS_1\n    Requires reboot.\n    EOS\n    Done.\n  EOS_1\n"
            )
        );
    }

    #[test]
    fn auto_detects_app_bundle_inside_zip_artifact() {
        let dir = tempdir().unwrap();
        let zip_path = dir.path().join("release-macos.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let options = SimpleFileOptions::default();
            zip.start_file("__MACOSX/._Ignored.app", options).unwrap();
            zip.write_all(b"meta").unwrap();
            zip.start_file("Cool Editor.app/Contents/Info.plist", options)
                .unwrap();
            zip.write_all(b"<plist/>").unwrap();
            zip.finish().unwrap();
        }

        let cfg = make_config(
            &zip_path,
            Some("1.4.0"),
            &[
                ("token", "cool-editor"),
                (
                    "download-url",
                    "https://github.com/acme/cool-editor/releases/download/v1.4.0/release-macos.zip",
                ),
                ("push", "false"),
            ],
            &[],
        );

        let parsed = HomebrewCaskConfig::parse(&cfg).unwrap();
        assert_eq!(parsed.cask.apps, vec!["Cool Editor.app".to_string()]);
    }

    #[test]
    fn renders_custom_template_file() {
        let dir = tempdir().unwrap();
        let dmg = dir.path().join("App.dmg");
        std::fs::write(&dmg, b"template test").unwrap();
        let sha = sha256_file(&dmg).unwrap();

        let tpl = dir.path().join("cask.rb.tpl");
        std::fs::write(
            &tpl,
            "cask \"{{token}}\" do\n  version \"{{version}}\"\n  sha256 \"{{sha256}}\"\n  url \"{{url}}\"\n  app \"{{app}}\"\nend",
        )
        .unwrap();

        let tpl_str = tpl.display().to_string();
        let cfg = make_config(
            &dmg,
            Some("3.1.4"),
            &[
                ("token", "custom-app"),
                ("download-url", "https://example.com/App.dmg"),
                ("homepage", "https://example.com"),
                ("app", "Custom.app"),
                ("template", &tpl_str),
                ("push", "false"),
            ],
            &[],
        );

        let parsed = HomebrewCaskConfig::parse(&cfg).unwrap();
        let rendered = render_cask(&parsed.cask).unwrap();
        assert_eq!(
            rendered,
            format!(
                "cask \"custom-app\" do\n  version \"3.1.4\"\n  sha256 \"{sha}\"\n  url \"https://example.com/App.dmg\"\n  app \"Custom.app\"\nend\n"
            )
        );
    }

    #[test]
    fn validates_inputs_and_rejects_invalid_values() {
        let dir = tempdir().unwrap();
        let apk = dir.path().join("app.apk");
        std::fs::write(&apk, b"apk").unwrap();
        let err = HomebrewCaskConfig::parse(&make_config(
            &apk,
            Some("1.0.0"),
            &[
                ("download-url", "https://example.com/app.apk"),
                ("homepage", "https://example.com"),
                ("push", "false"),
            ],
            &[],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("macOS artifacts"));

        let dmg = dir.path().join("app.dmg");
        std::fs::write(&dmg, b"dmg").unwrap();

        // Invalid token (path traversal / uppercase)
        let err = HomebrewCaskConfig::parse(&make_config(
            &dmg,
            Some("1.0.0"),
            &[
                ("token", "../Evil"),
                ("download-url", "https://example.com/app.dmg"),
                ("homepage", "https://example.com"),
                ("push", "false"),
            ],
            &[],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("Invalid Homebrew Cask token"));

        // Invalid directory traversal
        let err = HomebrewCaskConfig::parse(&make_config(
            &dmg,
            Some("1.0.0"),
            &[
                ("token", "my-app"),
                ("directory", "../escape"),
                ("download-url", "https://example.com/app.dmg"),
                ("homepage", "https://example.com"),
                ("push", "false"),
            ],
            &[],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("path traversal"));

        // Partial dual-arch
        let err = HomebrewCaskConfig::parse(&make_config(
            &dmg,
            Some("1.0.0"),
            &[
                ("token", "my-app"),
                ("arm-url", "https://example.com/arm.dmg"),
                ("homepage", "https://example.com"),
                ("push", "false"),
            ],
            &[],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("both `arm-url` and `intel-url`"));

        // Bad sha256
        let err = HomebrewCaskConfig::parse(&make_config(
            &dmg,
            Some("1.0.0"),
            &[
                ("token", "my-app"),
                ("download-url", "https://example.com/app.dmg"),
                ("homepage", "https://example.com"),
                ("sha256", "not-a-sha"),
                ("push", "false"),
            ],
            &[],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("64 hexadecimal"));

        // Invalid tap repo
        let err = HomebrewCaskConfig::parse(&make_config(
            &dmg,
            Some("1.0.0"),
            &[
                ("token", "my-app"),
                ("download-url", "https://example.com/app.dmg"),
                ("homepage", "https://example.com"),
                ("tap", "invalid-repo"),
            ],
            &[("GITHUB_TOKEN", "tok")],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("Invalid Homebrew Tap repository"));
    }

    #[test]
    fn dry_run_writes_cask_to_output_path_without_token() {
        let dir = tempdir().unwrap();
        let dmg = dir.path().join("MyApp.dmg");
        std::fs::write(&dmg, b"dmg content").unwrap();
        let out = dir.path().join("out").join("my-app.rb");
        let out_str = out.display().to_string();

        let cfg = make_config(
            &dmg,
            Some("1.0.0"),
            &[
                ("token", "my-app"),
                (
                    "download-url",
                    "https://github.com/acme/my-app/releases/download/v1.0.0/MyApp.dmg",
                ),
                ("output-path", &out_str),
                ("dry-run", "true"),
            ],
            &[],
        );

        let result = HomebrewCaskPublisher::new().publish(cfg, None).unwrap();
        assert!(result.success);
        assert_eq!(result.message, out_str);
        let written = std::fs::read_to_string(&out).unwrap();
        assert!(written.starts_with("cask \"my-app\" do\n"));
    }

    #[test]
    fn publishes_via_git_cli_to_local_bare_repo_and_skips_unchanged() {
        let dir = tempdir().unwrap();
        let bare = dir.path().join("homebrew-tap.git");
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
        std::fs::write(seed.join("README.md"), "# Tap\n").unwrap();
        run_cmd(git_in(&seed).args(["add", "README.md"]), "git add").unwrap();
        run_cmd(
            git_in(&seed)
                .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
                .args(["commit", "-m", "Initial commit"]),
            "git commit",
        )
        .unwrap();
        run_cmd(
            git_in(&seed).args(["push", "origin", "HEAD:main"]),
            "git push",
        )
        .unwrap();

        let dmg = dir.path().join("Hello-1.0.0.dmg");
        std::fs::write(&dmg, b"hello dmg").unwrap();
        let bare_str = bare.display().to_string();

        let cfg = make_config(
            &dmg,
            Some("1.0.0"),
            &[
                ("token", "hello"),
                ("name", "Hello"),
                (
                    "download-url",
                    "https://github.com/acme/hello/releases/download/v1.0.0/Hello-1.0.0.dmg",
                ),
                ("git-url", &bare_str),
                ("branch", "main"),
            ],
            &[],
        );

        let first = HomebrewCaskPublisher::new()
            .publish(cfg.clone(), None)
            .unwrap();
        assert!(first.success);
        assert!(first.message.contains("Casks/hello.rb"));

        // Verify pushed file exists on main in the bare repo.
        let pushed_content = run_cmd(
            git_in(&bare).args(["show", "main:Casks/hello.rb"]),
            "git show",
        )
        .unwrap();
        assert!(pushed_content.contains("cask \"hello\" do"));
        assert!(pushed_content.contains("version \"1.0.0\""));

        // Publishing the identical cask again should report already up to date.
        let second = HomebrewCaskPublisher::new().publish(cfg, None).unwrap();
        assert_eq!(second.message, "hello is already up to date");
    }

    // ── Lightweight local HTTP mock server for GitHub API tests ───────────────

    #[derive(Debug, Clone)]
    struct RecordedRequest {
        method: String,
        target: String,
        authorization: Option<String>,
        body: String,
    }

    fn spawn_mock_server(
        responses: Vec<(u16, String)>,
    ) -> (
        String,
        Arc<Mutex<Vec<RecordedRequest>>>,
        thread::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let recorded_clone = Arc::clone(&recorded);

        let handle = thread::spawn(move || {
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let target = parts.next().unwrap_or("").to_string();

                let mut content_length = 0usize;
                let mut authorization = None;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            content_length = v.trim().parse().unwrap_or(0);
                        } else if k.eq_ignore_ascii_case("authorization") {
                            authorization = Some(v.trim().to_string());
                        }
                    }
                }
                let mut req_body = vec![0u8; content_length];
                if content_length > 0 {
                    reader.read_exact(&mut req_body).unwrap();
                }

                recorded_clone.lock().unwrap().push(RecordedRequest {
                    method,
                    target,
                    authorization,
                    body: String::from_utf8_lossy(&req_body).into_owned(),
                });

                let reason = match status {
                    200 => "OK",
                    201 => "Created",
                    404 => "Not Found",
                    422 => "Unprocessable Entity",
                    _ => "Error",
                };
                let resp = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });

        (format!("http://{addr}"), recorded, handle)
    }

    #[test]
    fn github_api_creates_new_cask_file_directly() {
        let dir = tempdir().unwrap();
        let dmg = dir.path().join("MyApp.dmg");
        std::fs::write(&dmg, b"release payload").unwrap();

        let (base_url, recorded, handle) = spawn_mock_server(vec![
            (404, r#"{"message":"Not Found"}"#.to_string()),
            (
                201,
                r#"{"content":{"html_url":"https://github.com/acme/homebrew-tap/blob/main/Casks/my-app.rb"}}"#
                    .to_string(),
            ),
        ]);

        let cfg = make_config(
            &dmg,
            Some("1.2.3"),
            &[
                ("tap", "acme/homebrew-tap"),
                ("token", "my-app"),
                ("name", "My App"),
                (
                    "download-url",
                    "https://github.com/acme/my-app/releases/download/v1.2.3/MyApp.dmg",
                ),
                ("branch", "main"),
                ("api-base", &base_url),
                ("commit-author-name", "Release Bot"),
                ("commit-author-email", "bot@example.com"),
            ],
            &[("HOMEBREW_TAP_GITHUB_TOKEN", "secret-token")],
        );

        let result = HomebrewCaskPublisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();

        assert!(result.success);
        assert_eq!(
            result.message,
            "https://github.com/acme/homebrew-tap/blob/main/Casks/my-app.rb"
        );

        let reqs = recorded.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        for req in reqs.iter() {
            assert_eq!(req.authorization.as_deref(), Some("Bearer secret-token"));
        }
        assert_eq!(reqs[0].method, "GET");
        assert_eq!(
            reqs[0].target,
            "/repos/acme/homebrew-tap/contents/Casks/my-app.rb?ref=main"
        );
        assert_eq!(reqs[1].method, "PUT");
        assert_eq!(
            reqs[1].target,
            "/repos/acme/homebrew-tap/contents/Casks/my-app.rb"
        );
        let put_json: Value = serde_json::from_str(&reqs[1].body).unwrap();
        assert_eq!(put_json["message"], "Update my-app to 1.2.3");
        assert_eq!(put_json["branch"], "main");
        assert!(put_json.get("sha").is_none());
        assert_eq!(put_json["committer"]["name"], "Release Bot");
        let decoded = String::from_utf8(
            BASE64_STANDARD
                .decode(put_json["content"].as_str().unwrap())
                .unwrap(),
        )
        .unwrap();
        assert!(decoded.contains("cask \"my-app\" do"));
    }

    #[test]
    fn github_api_updates_existing_cask_with_sha_and_skips_if_unchanged() {
        let dir = tempdir().unwrap();
        let dmg = dir.path().join("MyApp.dmg");
        std::fs::write(&dmg, b"v2 payload").unwrap();

        // First: existing content differs -> PUT includes sha.
        let old_b64 = BASE64_STANDARD.encode("cask \"my-app\" do\n  version \"1.0.0\"\nend\n");
        let (base_url, recorded, handle) = spawn_mock_server(vec![
            (
                200,
                json!({ "sha": "old-blob-sha", "content": old_b64 }).to_string(),
            ),
            (
                200,
                r#"{"content":{"html_url":"https://github.com/acme/homebrew-tap/blob/main/Casks/my-app.rb"}}"#
                    .to_string(),
            ),
        ]);

        let cfg = make_config(
            &dmg,
            Some("2.0.0"),
            &[
                ("tap", "acme/homebrew-tap"),
                ("token", "my-app"),
                ("name", "My App"),
                (
                    "download-url",
                    "https://github.com/acme/my-app/releases/download/v2.0.0/MyApp.dmg",
                ),
                ("api-base", &base_url),
            ],
            &[("GITHUB_TOKEN", "secret-token")],
        );

        let parsed = HomebrewCaskConfig::parse(&cfg).unwrap();
        let expected_content = render_cask(&parsed.cask).unwrap();

        let result = HomebrewCaskPublisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();
        assert!(result.success);

        let reqs = recorded.lock().unwrap();
        for req in reqs.iter() {
            assert_eq!(req.authorization.as_deref(), Some("Bearer secret-token"));
        }
        let put_json: Value = serde_json::from_str(&reqs[1].body).unwrap();
        assert_eq!(put_json["sha"], "old-blob-sha");

        // Second: existing content matches (with GitHub's wrapped base64 newlines) -> no PUT!
        let wrapped_b64 = BASE64_STANDARD
            .encode(&expected_content)
            .as_bytes()
            .chunks(60)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        let (base_url2, recorded2, handle2) = spawn_mock_server(vec![(
            200,
            json!({ "sha": "same-sha", "content": wrapped_b64 }).to_string(),
        )]);

        let cfg2 = make_config(
            &dmg,
            Some("2.0.0"),
            &[
                ("tap", "acme/homebrew-tap"),
                ("token", "my-app"),
                ("name", "My App"),
                (
                    "download-url",
                    "https://github.com/acme/my-app/releases/download/v2.0.0/MyApp.dmg",
                ),
                ("api-base", &base_url2),
            ],
            &[("GITHUB_TOKEN", "secret-token")],
        );

        let result2 = HomebrewCaskPublisher::new().publish(cfg2, None).unwrap();
        handle2.join().unwrap();
        assert_eq!(result2.message, "my-app is already up to date");
        assert_eq!(recorded2.lock().unwrap().len(), 1);
    }

    #[test]
    fn github_api_creates_branch_and_pull_request() {
        let dir = tempdir().unwrap();
        let dmg = dir.path().join("MyApp.dmg");
        std::fs::write(&dmg, b"pr payload").unwrap();

        let (base_url, recorded, handle) = spawn_mock_server(vec![
            // 1. GET /repos/acme/homebrew-tap (resolve default_branch)
            (200, r#"{"default_branch":"main"}"#.to_string()),
            // 2. GET /repos/acme/homebrew-tap/contents/Casks/my-app.rb?ref=main
            (404, r#"{"message":"Not Found"}"#.to_string()),
            // 3. GET /repos/acme/homebrew-tap/git/ref/heads/main
            (200, r#"{"object":{"sha":"base-commit-sha"}}"#.to_string()),
            // 4. POST /repos/acme/homebrew-tap/git/refs
            (201, r#"{"ref":"refs/heads/fastforge/cask-my-app-1.5.0"}"#.to_string()),
            // 5. GET /repos/acme/homebrew-tap/contents/Casks/my-app.rb?ref=fastforge/cask-my-app-1.5.0
            (404, r#"{"message":"Not Found"}"#.to_string()),
            // 6. PUT /repos/acme/homebrew-tap/contents/Casks/my-app.rb
            (
                201,
                r#"{"content":{"html_url":"https://github.com/acme/homebrew-tap/blob/fastforge/cask-my-app-1.5.0/Casks/my-app.rb"}}"#
                    .to_string(),
            ),
            // 7. POST /repos/acme/homebrew-tap/pulls
            (
                201,
                r#"{"html_url":"https://github.com/acme/homebrew-tap/pull/42"}"#.to_string(),
            ),
        ]);

        let cfg = make_config(
            &dmg,
            Some("1.5.0"),
            &[
                ("tap", "acme/homebrew-tap"),
                ("token", "my-app"),
                ("name", "My App"),
                (
                    "download-url",
                    "https://github.com/acme/my-app/releases/download/v1.5.0/MyApp.dmg",
                ),
                ("create-pr", "true"),
                ("api-base", &base_url),
            ],
            &[("HOMEBREW_TAP_GITHUB_TOKEN", "secret-token")],
        );

        let result = HomebrewCaskPublisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();

        assert!(result.success);
        assert_eq!(
            result.message,
            "https://github.com/acme/homebrew-tap/pull/42"
        );

        let reqs = recorded.lock().unwrap();
        assert_eq!(reqs.len(), 7);
        for req in reqs.iter() {
            assert_eq!(req.authorization.as_deref(), Some("Bearer secret-token"));
        }
        assert_eq!(reqs[3].method, "POST");
        assert_eq!(reqs[3].target, "/repos/acme/homebrew-tap/git/refs");
        let ref_json: Value = serde_json::from_str(&reqs[3].body).unwrap();
        assert_eq!(ref_json["ref"], "refs/heads/fastforge/cask-my-app-1.5.0");
        assert_eq!(ref_json["sha"], "base-commit-sha");

        assert_eq!(reqs[6].method, "POST");
        assert_eq!(reqs[6].target, "/repos/acme/homebrew-tap/pulls");
        let pr_json: Value = serde_json::from_str(&reqs[6].body).unwrap();
        assert_eq!(pr_json["head"], "fastforge/cask-my-app-1.5.0");
        assert_eq!(pr_json["base"], "main");
        assert_eq!(pr_json["title"], "Update my-app to 1.5.0");
    }

    #[test]
    fn dual_arch_falls_back_to_primary_path_when_opposite_side_uses_explicit_sha256() {
        let dir = tempdir().unwrap();
        let arm_dmg = dir.path().join("App-arm64.dmg");
        std::fs::write(&arm_dmg, b"arm dmg payload").unwrap();
        let arm_sha = sha256_file(&arm_dmg).unwrap();
        let explicit_intel_sha = "a".repeat(64);

        let cfg_arm_primary = make_config(
            &arm_dmg,
            Some("1.0.0"),
            &[
                ("token", "my-app"),
                (
                    "arm-url",
                    "https://github.com/acme/my-app/releases/download/v1.0.0/App-arm64.dmg",
                ),
                (
                    "intel-url",
                    "https://github.com/acme/my-app/releases/download/v1.0.0/App-x86_64.dmg",
                ),
                ("intel-sha256", &explicit_intel_sha),
                ("push", "false"),
            ],
            &[],
        );
        let parsed = HomebrewCaskConfig::parse(&cfg_arm_primary).unwrap();
        assert_eq!(
            parsed.cask.source,
            CaskSource::DualArch {
                arm_url: "https://github.com/acme/my-app/releases/download/v1.0.0/App-arm64.dmg"
                    .to_string(),
                arm_sha256: arm_sha.clone(),
                intel_url: "https://github.com/acme/my-app/releases/download/v1.0.0/App-x86_64.dmg"
                    .to_string(),
                intel_sha256: explicit_intel_sha,
            }
        );

        let explicit_arm_sha = "b".repeat(64);
        let cfg_intel_primary = make_config(
            &arm_dmg,
            Some("1.0.0"),
            &[
                ("token", "my-app"),
                (
                    "arm-url",
                    "https://github.com/acme/my-app/releases/download/v1.0.0/App-arm64.dmg",
                ),
                ("arm-sha256", &explicit_arm_sha),
                (
                    "intel-url",
                    "https://github.com/acme/my-app/releases/download/v1.0.0/App-x86_64.dmg",
                ),
                ("push", "false"),
            ],
            &[],
        );
        let parsed2 = HomebrewCaskConfig::parse(&cfg_intel_primary).unwrap();
        assert_eq!(
            parsed2.cask.source,
            CaskSource::DualArch {
                arm_url: "https://github.com/acme/my-app/releases/download/v1.0.0/App-arm64.dmg"
                    .to_string(),
                arm_sha256: explicit_arm_sha,
                intel_url: "https://github.com/acme/my-app/releases/download/v1.0.0/App-x86_64.dmg"
                    .to_string(),
                intel_sha256: arm_sha,
            }
        );
    }
}
