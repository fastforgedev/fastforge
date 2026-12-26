//! WinGet publisher: generates multi-file WinGet manifests (version,
//! installer, and defaultLocale YAML files) with uppercase SHA-256 checksums
//! and pushes them to a WinGet repository or opens a (same-repo or fork)
//! Pull Request against `microsoft/winget-pkgs`.

use crate::publisher::common::{
    argument, argument_or_env, artifact_path, file_name, http_client, resolve_app_version,
};
use crate::publisher::git_repo::{
    DEFAULT_GITHUB_API_BASE, GitCliDelivery, GitHubDelivery, RepoFile, csv_arg,
    infer_github_release_notes_url, infer_github_repo_url, normalize_hex_sha256,
    parse_commit_author, publish_files_via_git, publish_files_via_github_api,
    sanitize_git_ref_segment, sanitize_repo_directory, scratch_dir, sha256_file_hex, trimmed_arg,
    validate_http_url, validate_single_line,
};
use crate::publisher::github::{flag, is_valid_repository};
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use std::fs::File;
use std::path::{Path, PathBuf};

pub struct WingetPublisher;

const PUBLISHER_NAME: &str = "winget";
const MANIFEST_VERSION: &str = "1.6.0";
const DEFAULT_DIRECTORY: &str = "manifests";
const DEFAULT_LOCALE: &str = "en-US";

const ENV_WINGET_REPO: &str = "WINGET_REPO";
const ENV_WINGET_UPSTREAM_REPO: &str = "WINGET_UPSTREAM_REPO";
const ENV_WINGET_GITHUB_TOKEN: &str = "WINGET_GITHUB_TOKEN";
const ENV_GITHUB_TOKEN: &str = "GITHUB_TOKEN";
const ENV_WINGET_BRANCH: &str = "WINGET_BRANCH";
const ENV_WINGET_GIT_URL: &str = "WINGET_GIT_URL";
const ENV_WINGET_API_BASE: &str = "WINGET_API_BASE";

const SUPPORTED_EXTENSIONS: &[&str] = &[
    ".exe",
    ".msi",
    ".msix",
    ".msixbundle",
    ".appx",
    ".appxbundle",
    ".zip",
];

const VALID_ARCHITECTURES: &[&str] = &["x64", "x86", "arm64", "arm", "neutral"];
const VALID_INSTALLER_TYPES: &[&str] = &[
    "inno", "nullsoft", "wix", "burn", "msi", "msix", "exe", "zip", "portable", "appx",
];
const VALID_SCOPES: &[&str] = &["user", "machine"];
const VALID_UPGRADE_BEHAVIORS: &[&str] = &["install", "uninstallPrevious"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct WingetInstallerEntry {
    architecture: String,
    installer_url: String,
    installer_sha256: String,
    nested_installer_type: Option<String>,
    nested_installer_file: Option<String>,
    portable_command_alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WingetManifestSpec {
    package_identifier: String,
    package_version: String,
    default_locale: String,
    publisher: String,
    publisher_url: Option<String>,
    publisher_support_url: Option<String>,
    author: Option<String>,
    package_name: String,
    package_url: Option<String>,
    license: String,
    license_url: Option<String>,
    copyright: Option<String>,
    short_description: String,
    description: Option<String>,
    moniker: Option<String>,
    tags: Vec<String>,
    release_notes: Option<String>,
    release_notes_url: Option<String>,
    installer_type: String,
    scope: Option<String>,
    minimum_os_version: Option<String>,
    install_modes: Vec<String>,
    silent_switch: Option<String>,
    silent_with_progress_switch: Option<String>,
    custom_switch: Option<String>,
    upgrade_behavior: Option<String>,
    package_family_name: Option<String>,
    installers: Vec<WingetInstallerEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DeliveryTarget {
    GitHubApi(GitHubDelivery),
    GitCli(GitCliDelivery),
    LocalOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WingetConfig {
    spec: WingetManifestSpec,
    directory: String,
    output_dir: Option<PathBuf>,
    delivery: DeliveryTarget,
}

impl WingetConfig {
    fn parse(config: &PublishConfig) -> Result<Self, PublishError> {
        let primary_artifact = PathBuf::from(artifact_path(config)?);
        ensure_supported_artifact(&primary_artifact)?;
        let primary_file = file_name(&primary_artifact.display().to_string())?;

        let package_identifier = trimmed_arg(config, &["package-identifier", "package-id", "id"])
            .ok_or_else(|| {
            PublishError::General(
                "`package-identifier` (or `id`) is required (e.g., `Contoso.MyApp`).".to_string(),
            )
        })?;
        validate_package_identifier(&package_identifier)?;

        let package_version = resolve_version(config)?;
        validate_single_line("version", &package_version)?;
        if package_version.contains('/')
            || package_version.contains('\\')
            || package_version.contains("..")
        {
            return Err(PublishError::General(format!(
                "Invalid WinGet `version` `{package_version}`: path separators and `..` are not allowed."
            )));
        }

        let default_locale = trimmed_arg(config, &["default-locale", "locale"])
            .unwrap_or_else(|| DEFAULT_LOCALE.to_string());
        validate_locale(&default_locale)?;

        let id_segments: Vec<&str> = package_identifier.split('.').collect();
        let publisher =
            trimmed_arg(config, &["publisher"]).unwrap_or_else(|| id_segments[0].to_string());
        validate_single_line("publisher", &publisher)?;

        let package_name = trimmed_arg(config, &["package-name", "name"])
            .unwrap_or_else(|| (*id_segments.last().unwrap_or(&"App")).to_string());
        validate_single_line("package-name", &package_name)?;

        let license = trimmed_arg(config, &["license"]).ok_or_else(|| {
            PublishError::General(
                "`license` is required for WinGet manifests (e.g., `MIT`, `Apache-2.0`, `Proprietary`)."
                    .to_string(),
            )
        })?;
        validate_single_line("license", &license)?;

        let short_description = trimmed_arg(config, &["short-description", "desc", "description"])
            .ok_or_else(|| {
                PublishError::General(
                    "`short-description` (or `desc`) is required for WinGet manifests.".to_string(),
                )
            })?;
        validate_single_line("short-description", &short_description)?;

        let description = argument(config, &["long-description"])
            .filter(|v| !v.trim().is_empty())
            .map(|v| v.trim().to_string());

        let installer_type = match trimmed_arg(config, &["installer-type"]) {
            Some(kind) => {
                let lower = kind.to_ascii_lowercase();
                if !VALID_INSTALLER_TYPES.contains(&lower.as_str()) {
                    return Err(PublishError::General(format!(
                        "Unsupported WinGet `installer-type` `{kind}`. Supported: {}",
                        VALID_INSTALLER_TYPES.join(", ")
                    )));
                }
                lower
            }
            None => infer_installer_type(&primary_file).to_string(),
        };

        let scope = match trimmed_arg(config, &["scope"]) {
            Some(s) => {
                let lower = s.to_ascii_lowercase();
                if !VALID_SCOPES.contains(&lower.as_str()) {
                    return Err(PublishError::General(format!(
                        "Invalid WinGet `scope` `{s}`. Expected `user` or `machine`."
                    )));
                }
                Some(lower)
            }
            None => None,
        };

        let upgrade_behavior = match trimmed_arg(config, &["upgrade-behavior"]) {
            Some(b) => {
                if !VALID_UPGRADE_BEHAVIORS.contains(&b.as_str()) {
                    return Err(PublishError::General(format!(
                        "Invalid WinGet `upgrade-behavior` `{b}`. Expected `install` or `uninstallPrevious`."
                    )));
                }
                Some(b)
            }
            None => None,
        };

        let nested_installer_type = if installer_type == "zip" {
            Some(
                trimmed_arg(config, &["nested-installer-type"])
                    .map(|v| v.to_ascii_lowercase())
                    .unwrap_or_else(|| "portable".to_string()),
            )
        } else {
            trimmed_arg(config, &["nested-installer-type"]).map(|v| v.to_ascii_lowercase())
        };
        let nested_installer_file = trimmed_arg(config, &["nested-installer-file"]);
        if let Some(ref nif) = nested_installer_file {
            validate_single_line("nested-installer-file", nif)?;
        }
        let portable_command_alias = trimmed_arg(config, &["command-alias", "portable-alias"]);
        if let Some(ref alias) = portable_command_alias {
            validate_single_line("command-alias", alias)?;
        }

        let installers = parse_installers(
            config,
            &primary_artifact,
            &primary_file,
            &installer_type,
            nested_installer_type.as_deref(),
            nested_installer_file.as_deref(),
            portable_command_alias.as_deref(),
        )?;

        let first_url = &installers[0].installer_url;
        let package_url = match trimmed_arg(config, &["package-url", "homepage"]) {
            Some(url) => {
                validate_http_url("package-url", &url)?;
                Some(url)
            }
            None => infer_github_repo_url(first_url),
        };
        let publisher_url = match trimmed_arg(config, &["publisher-url"]) {
            Some(url) => {
                validate_http_url("publisher-url", &url)?;
                Some(url)
            }
            None => None,
        };
        let publisher_support_url = match trimmed_arg(config, &["publisher-support-url"]) {
            Some(url) => {
                validate_http_url("publisher-support-url", &url)?;
                Some(url)
            }
            None => None,
        };
        let license_url = match trimmed_arg(config, &["license-url"]) {
            Some(url) => {
                validate_http_url("license-url", &url)?;
                Some(url)
            }
            None => None,
        };
        let release_notes_url = match trimmed_arg(config, &["release-notes-url"]) {
            Some(url) => {
                validate_http_url("release-notes-url", &url)?;
                Some(url)
            }
            None => infer_github_release_notes_url(first_url),
        };

        let author = trimmed_arg(config, &["author"]);
        if let Some(ref a) = author {
            validate_single_line("author", a)?;
        }
        let copyright = trimmed_arg(config, &["copyright"]);
        if let Some(ref c) = copyright {
            validate_single_line("copyright", c)?;
        }
        let moniker = trimmed_arg(config, &["moniker"]);
        if let Some(ref m) = moniker {
            validate_single_line("moniker", m)?;
        }
        let tags = csv_arg(config, &["tags"]);
        for tag in &tags {
            validate_single_line("tags", tag)?;
        }
        let release_notes = argument(config, &["release-notes"])
            .filter(|v| !v.trim().is_empty())
            .map(|v| v.trim().to_string());
        let minimum_os_version = trimmed_arg(config, &["minimum-os-version"]);
        if let Some(ref min_os) = minimum_os_version {
            validate_single_line("minimum-os-version", min_os)?;
        }
        let install_modes = csv_arg(config, &["install-modes"]);
        let silent_switch = trimmed_arg(config, &["silent-switch"]);
        let silent_with_progress_switch = trimmed_arg(config, &["silent-with-progress-switch"]);
        let custom_switch = trimmed_arg(config, &["custom-switch"]);
        let package_family_name = trimmed_arg(config, &["package-family-name"]);

        let directory = sanitize_repo_directory(
            trimmed_arg(config, &["directory"])
                .as_deref()
                .unwrap_or(DEFAULT_DIRECTORY),
        )?;
        let output_dir = trimmed_arg(config, &["output-dir"]).map(PathBuf::from);

        let commit_message = trimmed_arg(config, &["commit-message"]).unwrap_or_else(|| {
            format!("New version: {package_identifier} version {package_version}")
        });
        let (author_name, author_email) = parse_commit_author(config)?;

        let push = !argument(config, &["push"]).is_some_and(|v| v == "false" || v == "0");
        let dry_run = flag(config, &["dry-run"]);
        let git_url = argument_or_env(config, &["git-url"], &[ENV_WINGET_GIT_URL])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let branch = argument_or_env(config, &["branch"], &[ENV_WINGET_BRANCH])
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
                &["repo", "winget-repo", "repository"],
                &[ENV_WINGET_REPO],
            )
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                PublishError::General(format!(
                    "WinGet target repository is required. Provide `repo` (e.g., `owner/winget-pkgs`), `{ENV_WINGET_REPO}`, or `git-url`."
                ))
            })?;
            if !is_valid_repository(&repo) {
                return Err(PublishError::General(format!(
                    "Invalid WinGet repository format. Expected `owner/repo`. Current value: `{repo}`"
                )));
            }

            let upstream_repo = argument_or_env(
                config,
                &["upstream-repo", "pr-base-repo"],
                &[ENV_WINGET_UPSTREAM_REPO],
            )
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
            if let Some(ref upstream) = upstream_repo
                && !is_valid_repository(upstream)
            {
                return Err(PublishError::General(format!(
                    "Invalid WinGet upstream repository format. Expected `owner/repo` (e.g., `microsoft/winget-pkgs`). Current value: `{upstream}`"
                )));
            }

            let token = argument_or_env(
                config,
                &["winget-token", "github-token"],
                &[ENV_WINGET_GITHUB_TOKEN, ENV_GITHUB_TOKEN],
            )
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                PublishError::General(format!(
                    "Missing `{ENV_WINGET_GITHUB_TOKEN}` or `{ENV_GITHUB_TOKEN}` environment variable."
                ))
            })?;

            let api_base = argument_or_env(config, &["api-base"], &[ENV_WINGET_API_BASE])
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
            spec: WingetManifestSpec {
                package_identifier,
                package_version,
                default_locale,
                publisher,
                publisher_url,
                publisher_support_url,
                author,
                package_name,
                package_url,
                license,
                license_url,
                copyright,
                short_description,
                description,
                moniker,
                tags,
                release_notes,
                release_notes_url,
                installer_type,
                scope,
                minimum_os_version,
                install_modes,
                silent_switch,
                silent_with_progress_switch,
                custom_switch,
                upgrade_behavior,
                package_family_name,
                installers,
            },
            directory,
            output_dir,
            delivery,
        })
    }

    fn manifest_dir_rel(&self) -> String {
        let first_char = self
            .spec
            .package_identifier
            .chars()
            .next()
            .unwrap_or('a')
            .to_ascii_lowercase();
        let pkg_path = self.spec.package_identifier.replace('.', "/");
        let subpath = format!("{first_char}/{pkg_path}/{}", self.spec.package_version);
        if self.directory.is_empty() {
            subpath
        } else {
            format!("{}/{subpath}", self.directory)
        }
    }

    fn render_files(&self) -> Vec<RepoFile> {
        let dir = self.manifest_dir_rel();
        let id = &self.spec.package_identifier;
        let locale = &self.spec.default_locale;
        vec![
            RepoFile {
                path: format!("{dir}/{id}.yaml"),
                content: render_version_manifest(&self.spec),
            },
            RepoFile {
                path: format!("{dir}/{id}.installer.yaml"),
                content: render_installer_manifest(&self.spec),
            },
            RepoFile {
                path: format!("{dir}/{id}.locale.{locale}.yaml"),
                content: render_default_locale_manifest(&self.spec),
            },
        ]
    }
}

impl AppPublisher for WingetPublisher {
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
        let parsed = WingetConfig::parse(config)?;
        let files = parsed.render_files();

        if let Some(ref out_dir) = parsed.output_dir {
            write_files_to_dir(out_dir, &files)?;
        }

        let label = format!(
            "{} {}",
            parsed.spec.package_identifier, parsed.spec.package_version
        );
        let default_pr_branch = format!(
            "fastforge/winget-{}-{}",
            sanitize_git_ref_segment(&parsed.spec.package_identifier.to_ascii_lowercase()),
            sanitize_git_ref_segment(&parsed.spec.package_version)
        );
        let default_pr_body = build_pr_body(&parsed.spec);

        let message = match &parsed.delivery {
            DeliveryTarget::LocalOnly => {
                if let Some(ref out_dir) = parsed.output_dir {
                    out_dir
                        .join(parsed.manifest_dir_rel())
                        .display()
                        .to_string()
                } else {
                    let dir = scratch_dir("winget")?;
                    write_files_to_dir(&dir, &files)?;
                    dir.join(parsed.manifest_dir_rel()).display().to_string()
                }
            }
            DeliveryTarget::GitCli(cli) => publish_files_via_git(cli, &files, &label, "winget")?,
            DeliveryTarget::GitHubApi(gh) => {
                let client = http_client()?;
                publish_files_via_github_api(
                    &client,
                    gh,
                    &files,
                    &label,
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

fn write_files_to_dir(root: &Path, files: &[RepoFile]) -> Result<(), PublishError> {
    for file in files {
        let full = root.join(&file.path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(full, &file.content)?;
    }
    Ok(())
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
            "winget publishes Windows artifacts (.exe, .msi, .msix, .msixbundle, .appx, .appxbundle, .zip), not `{name}`"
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
            "App version is required for winget. Provide `--app-version` or `--publish-arg version=<version>`."
                .to_string(),
        )),
    }
}

fn validate_package_identifier(id: &str) -> Result<(), PublishError> {
    let segments: Vec<&str> = id.split('.').collect();
    if segments.len() < 2 || segments.len() > 8 {
        return Err(PublishError::General(format!(
            "Invalid WinGet `package-identifier` `{id}`: expected `Publisher.PackageName` (2 to 8 dot-separated segments)."
        )));
    }
    for segment in &segments {
        if segment.is_empty()
            || segment.len() > 32
            || !segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(PublishError::General(format!(
                "Invalid WinGet `package-identifier` `{id}`: each segment must be 1-32 ASCII alphanumeric, `-`, or `_` characters."
            )));
        }
    }
    Ok(())
}

fn validate_locale(locale: &str) -> Result<(), PublishError> {
    if locale.is_empty()
        || !locale
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(PublishError::General(format!(
            "Invalid WinGet locale `{locale}` (expected BCP-47 tag like `en-US`)."
        )));
    }
    Ok(())
}

fn infer_installer_type(file_name: &str) -> &'static str {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".msi") {
        "msi"
    } else if lower.ends_with(".msix")
        || lower.ends_with(".msixbundle")
        || lower.ends_with(".appx")
        || lower.ends_with(".appxbundle")
    {
        "msix"
    } else if lower.ends_with(".zip") {
        "zip"
    } else {
        "inno"
    }
}

fn infer_architecture(file_name: &str) -> &'static str {
    let lower = file_name.to_ascii_lowercase();
    if lower.contains("arm64") || lower.contains("aarch64") {
        "arm64"
    } else if lower.contains("x86")
        || lower.contains("ia32")
        || lower.contains("win32")
        || lower.contains("32bit")
    {
        "x86"
    } else {
        "x64"
    }
}

struct ArchSpec {
    arch: &'static str,
    url_keys: &'static [&'static str],
    path_keys: &'static [&'static str],
    sha_keys: &'static [&'static str],
}

fn parse_installers(
    config: &PublishConfig,
    primary_artifact: &Path,
    primary_file: &str,
    installer_type: &str,
    nested_installer_type: Option<&str>,
    nested_installer_file: Option<&str>,
    portable_command_alias: Option<&str>,
) -> Result<Vec<WingetInstallerEntry>, PublishError> {
    const ARCH_SPECS: &[ArchSpec] = &[
        ArchSpec {
            arch: "x64",
            url_keys: &["x64-url", "amd64-url"],
            path_keys: &["x64-path", "amd64-path"],
            sha_keys: &["x64-sha256", "amd64-sha256"],
        },
        ArchSpec {
            arch: "arm64",
            url_keys: &["arm64-url"],
            path_keys: &["arm64-path"],
            sha_keys: &["arm64-sha256"],
        },
        ArchSpec {
            arch: "x86",
            url_keys: &["x86-url"],
            path_keys: &["x86-path"],
            sha_keys: &["x86-sha256"],
        },
    ];

    let present_arches: Vec<_> = ARCH_SPECS
        .iter()
        .filter_map(|spec| trimmed_arg(config, spec.url_keys).map(|url| (spec, url)))
        .collect();

    if !present_arches.is_empty() {
        let missing_explicit_count = present_arches
            .iter()
            .filter(|(spec, _)| {
                trimmed_arg(config, spec.path_keys).is_none()
                    && trimmed_arg(config, spec.sha_keys).is_none()
            })
            .count();

        let mut entries = Vec::with_capacity(present_arches.len());
        for (spec, url) in present_arches {
            let arch = spec.arch;
            validate_http_url(&format!("{arch}-url"), &url)?;
            let explicit_path = trimmed_arg(config, spec.path_keys).map(PathBuf::from);
            let artifact_for_arch = if let Some(ref p) = explicit_path {
                ensure_supported_artifact(p)?;
                Some(p.as_path())
            } else if trimmed_arg(config, spec.sha_keys).is_none() && missing_explicit_count == 1 {
                Some(primary_artifact)
            } else {
                None
            };

            let sha256 = if let Some(explicit_sha) = trimmed_arg(config, spec.sha_keys) {
                normalize_hex_sha256(&format!("{arch}-sha256"), &explicit_sha, true)?
            } else if let Some(path) = artifact_for_arch {
                sha256_file_hex(path)?.to_ascii_uppercase()
            } else {
                return Err(PublishError::General(format!(
                    "Multi-architecture WinGet mode requires `{arch}-path` or `{arch}-sha256`."
                )));
            };

            let detected_nested = if installer_type == "zip" && nested_installer_file.is_none() {
                artifact_for_arch.and_then(detect_exe_in_zip)
            } else {
                None
            };

            entries.push(WingetInstallerEntry {
                architecture: arch.to_string(),
                installer_url: url,
                installer_sha256: sha256,
                nested_installer_type: nested_installer_type.map(ToOwned::to_owned),
                nested_installer_file: nested_installer_file
                    .map(ToOwned::to_owned)
                    .or(detected_nested),
                portable_command_alias: portable_command_alias.map(ToOwned::to_owned),
            });
        }
        return Ok(entries);
    }

    let url = trimmed_arg(config, &["download-url", "url", "source-url"]).ok_or_else(|| {
        PublishError::General(
            "`download-url` (or `url` / `source-url`) is required: the public URL WinGet downloads this installer from."
                .to_string(),
        )
    })?;
    validate_http_url("download-url", &url)?;

    let arch = match trimmed_arg(config, &["arch", "architecture"]) {
        Some(a) => {
            let lower = a.to_ascii_lowercase();
            if !VALID_ARCHITECTURES.contains(&lower.as_str()) {
                return Err(PublishError::General(format!(
                    "Invalid WinGet architecture `{a}`. Supported: {}",
                    VALID_ARCHITECTURES.join(", ")
                )));
            }
            lower
        }
        None => infer_architecture(primary_file).to_string(),
    };

    let sha256 = match trimmed_arg(config, &["sha256"]) {
        Some(explicit) => normalize_hex_sha256("sha256", &explicit, true)?,
        None => sha256_file_hex(primary_artifact)?.to_ascii_uppercase(),
    };

    let detected_nested = if installer_type == "zip" && nested_installer_file.is_none() {
        detect_exe_in_zip(primary_artifact)
    } else {
        None
    };

    Ok(vec![WingetInstallerEntry {
        architecture: arch,
        installer_url: url,
        installer_sha256: sha256,
        nested_installer_type: nested_installer_type.map(ToOwned::to_owned),
        nested_installer_file: nested_installer_file
            .map(ToOwned::to_owned)
            .or(detected_nested),
        portable_command_alias: portable_command_alias.map(ToOwned::to_owned),
    }])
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
        let lower = trimmed.to_ascii_lowercase();
        if (lower.ends_with(".exe") || lower.ends_with(".msi")) && !trimmed.ends_with('/') {
            return Some(trimmed.to_string());
        }
    }
    None
}

// ── YAML Rendering ────────────────────────────────────────────────────────────

fn yaml_scalar(value: &str) -> String {
    let needs_quotes = value.is_empty()
        || value.starts_with(' ')
        || value.ends_with(' ')
        || matches!(
            value.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "~"
        )
        || value.bytes().next().is_some_and(|b| {
            matches!(
                b,
                b'-' | b'?'
                    | b':'
                    | b','
                    | b'['
                    | b']'
                    | b'{'
                    | b'}'
                    | b'#'
                    | b'&'
                    | b'*'
                    | b'!'
                    | b'|'
                    | b'>'
                    | b'\''
                    | b'"'
                    | b'%'
                    | b'@'
                    | b'`'
            )
        })
        || value.contains(": ")
        || value.contains(" #")
        || value.contains('"')
        || value.contains('\\')
        || value.contains('\n');

    if !needs_quotes {
        return value.to_string();
    }
    let escaped = value
        .replace('\\', r"\\")
        .replace('"', r#"\""#)
        .replace('\n', r"\n");
    format!("\"{escaped}\"")
}

fn push_yaml_multiline(lines: &mut Vec<String>, key: &str, value: &str) {
    if value.contains('\n') {
        lines.push(format!("{key}: |-"));
        for line in value.lines() {
            if line.is_empty() {
                lines.push(String::new());
            } else {
                lines.push(format!("  {line}"));
            }
        }
    } else {
        lines.push(format!("{key}: {}", yaml_scalar(value)));
    }
}

fn render_version_manifest(spec: &WingetManifestSpec) -> String {
    let lines = [
        format!(
            "# yaml-language-server: $schema=https://aka.ms/winget-manifest.version.{MANIFEST_VERSION}.schema.json"
        ),
        String::new(),
        format!(
            "PackageIdentifier: {}",
            yaml_scalar(&spec.package_identifier)
        ),
        format!("PackageVersion: {}", yaml_scalar(&spec.package_version)),
        format!("DefaultLocale: {}", yaml_scalar(&spec.default_locale)),
        "ManifestType: version".to_string(),
        format!("ManifestVersion: {MANIFEST_VERSION}"),
    ];
    lines.join("\n") + "\n"
}

fn render_installer_manifest(spec: &WingetManifestSpec) -> String {
    let mut lines = vec![
        format!(
            "# yaml-language-server: $schema=https://aka.ms/winget-manifest.installer.{MANIFEST_VERSION}.schema.json"
        ),
        String::new(),
        format!(
            "PackageIdentifier: {}",
            yaml_scalar(&spec.package_identifier)
        ),
        format!("PackageVersion: {}", yaml_scalar(&spec.package_version)),
        "Platform:".to_string(),
        "  - Windows.Desktop".to_string(),
    ];

    if let Some(ref min_os) = spec.minimum_os_version {
        lines.push(format!("MinimumOSVersion: {}", yaml_scalar(min_os)));
    }
    lines.push(format!(
        "InstallerType: {}",
        yaml_scalar(&spec.installer_type)
    ));
    if let Some(ref scope) = spec.scope {
        lines.push(format!("Scope: {}", yaml_scalar(scope)));
    }
    if !spec.install_modes.is_empty() {
        lines.push("InstallModes:".to_string());
        for mode in &spec.install_modes {
            lines.push(format!("  - {}", yaml_scalar(mode)));
        }
    }
    if spec.silent_switch.is_some()
        || spec.silent_with_progress_switch.is_some()
        || spec.custom_switch.is_some()
    {
        lines.push("InstallerSwitches:".to_string());
        if let Some(ref s) = spec.silent_switch {
            lines.push(format!("  Silent: {}", yaml_scalar(s)));
        }
        if let Some(ref s) = spec.silent_with_progress_switch {
            lines.push(format!("  SilentWithProgress: {}", yaml_scalar(s)));
        }
        if let Some(ref s) = spec.custom_switch {
            lines.push(format!("  Custom: {}", yaml_scalar(s)));
        }
    }
    if let Some(ref upgrade) = spec.upgrade_behavior {
        lines.push(format!("UpgradeBehavior: {}", yaml_scalar(upgrade)));
    }
    if let Some(ref pfn) = spec.package_family_name {
        lines.push(format!("PackageFamilyName: {}", yaml_scalar(pfn)));
    }

    lines.push("Installers:".to_string());
    for installer in &spec.installers {
        lines.push(format!(
            "  - Architecture: {}",
            yaml_scalar(&installer.architecture)
        ));
        lines.push(format!(
            "    InstallerUrl: {}",
            yaml_scalar(&installer.installer_url)
        ));
        lines.push(format!(
            "    InstallerSha256: {}",
            installer.installer_sha256
        ));
        if spec.installer_type == "zip" {
            if let Some(ref nested_type) = installer.nested_installer_type {
                lines.push(format!(
                    "    NestedInstallerType: {}",
                    yaml_scalar(nested_type)
                ));
            }
            if let Some(ref nested_file) = installer.nested_installer_file {
                lines.push("    NestedInstallerFiles:".to_string());
                lines.push(format!(
                    "      - RelativeFilePath: {}",
                    yaml_scalar(nested_file)
                ));
                if let Some(ref alias) = installer.portable_command_alias {
                    lines.push(format!(
                        "        PortableCommandAlias: {}",
                        yaml_scalar(alias)
                    ));
                }
            }
        }
    }

    lines.push("ManifestType: installer".to_string());
    lines.push(format!("ManifestVersion: {MANIFEST_VERSION}"));
    lines.join("\n") + "\n"
}

fn render_default_locale_manifest(spec: &WingetManifestSpec) -> String {
    let mut lines = vec![
        format!(
            "# yaml-language-server: $schema=https://aka.ms/winget-manifest.defaultLocale.{MANIFEST_VERSION}.schema.json"
        ),
        String::new(),
        format!(
            "PackageIdentifier: {}",
            yaml_scalar(&spec.package_identifier)
        ),
        format!("PackageVersion: {}", yaml_scalar(&spec.package_version)),
        format!("PackageLocale: {}", yaml_scalar(&spec.default_locale)),
        format!("Publisher: {}", yaml_scalar(&spec.publisher)),
    ];

    if let Some(ref url) = spec.publisher_url {
        lines.push(format!("PublisherUrl: {}", yaml_scalar(url)));
    }
    if let Some(ref url) = spec.publisher_support_url {
        lines.push(format!("PublisherSupportUrl: {}", yaml_scalar(url)));
    }
    if let Some(ref author) = spec.author {
        lines.push(format!("Author: {}", yaml_scalar(author)));
    }
    lines.push(format!("PackageName: {}", yaml_scalar(&spec.package_name)));
    if let Some(ref url) = spec.package_url {
        lines.push(format!("PackageUrl: {}", yaml_scalar(url)));
    }
    lines.push(format!("License: {}", yaml_scalar(&spec.license)));
    if let Some(ref url) = spec.license_url {
        lines.push(format!("LicenseUrl: {}", yaml_scalar(url)));
    }
    if let Some(ref copyright) = spec.copyright {
        lines.push(format!("Copyright: {}", yaml_scalar(copyright)));
    }
    lines.push(format!(
        "ShortDescription: {}",
        yaml_scalar(&spec.short_description)
    ));
    if let Some(ref desc) = spec.description {
        push_yaml_multiline(&mut lines, "Description", desc);
    }
    if let Some(ref moniker) = spec.moniker {
        lines.push(format!("Moniker: {}", yaml_scalar(moniker)));
    }
    if !spec.tags.is_empty() {
        lines.push("Tags:".to_string());
        for tag in &spec.tags {
            lines.push(format!("  - {}", yaml_scalar(tag)));
        }
    }
    if let Some(ref notes) = spec.release_notes {
        push_yaml_multiline(&mut lines, "ReleaseNotes", notes);
    }
    if let Some(ref url) = spec.release_notes_url {
        lines.push(format!("ReleaseNotesUrl: {}", yaml_scalar(url)));
    }
    lines.push("ManifestType: defaultLocale".to_string());
    lines.push(format!("ManifestVersion: {MANIFEST_VERSION}"));
    lines.join("\n") + "\n"
}

fn build_pr_body(spec: &WingetManifestSpec) -> String {
    let mut lines = vec![
        format!(
            "Automated WinGet manifest submission for `{}` version `{}`.",
            spec.package_identifier, spec.package_version
        ),
        String::new(),
    ];
    for installer in &spec.installers {
        lines.push(format!(
            "- **{}**: {} (`{}`)",
            installer.architecture, installer.installer_url, installer.installer_sha256
        ));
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
    use serde_json::Value;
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
    fn renders_three_valid_yaml_manifests_with_uppercase_sha256() {
        let dir = tempdir().unwrap();
        let exe = dir.path().join("MyApp-1.2.3-x64-setup.exe");
        std::fs::write(&exe, b"fake inno setup installer").unwrap();
        let expected_sha = sha256_file_hex(&exe).unwrap().to_ascii_uppercase();

        let cfg = make_config(
            &exe,
            Some("1.2.3"),
            &[
                ("package-identifier", "Contoso.MyApp"),
                ("publisher", "Contoso Inc."),
                ("package-name", "My App"),
                ("license", "MIT"),
                ("short-description", "Fast desktop app: cross-platform"),
                ("tags", "desktop, flutter"),
                ("scope", "user"),
                ("silent-switch", "/VERYSILENT"),
                ("upgrade-behavior", "install"),
                (
                    "download-url",
                    "https://github.com/contoso/myapp/releases/download/v1.2.3/MyApp-1.2.3-x64-setup.exe",
                ),
                ("push", "false"),
            ],
            &[],
        );

        let parsed = WingetConfig::parse(&cfg).unwrap();
        assert_eq!(parsed.manifest_dir_rel(), "manifests/c/Contoso/MyApp/1.2.3");
        let files = parsed.render_files();
        assert_eq!(files.len(), 3);
        assert_eq!(
            files[0].path,
            "manifests/c/Contoso/MyApp/1.2.3/Contoso.MyApp.yaml"
        );
        assert_eq!(
            files[1].path,
            "manifests/c/Contoso/MyApp/1.2.3/Contoso.MyApp.installer.yaml"
        );
        assert_eq!(
            files[2].path,
            "manifests/c/Contoso/MyApp/1.2.3/Contoso.MyApp.locale.en-US.yaml"
        );

        // Verify all 3 files are valid YAML and contain expected values.
        for file in &files {
            let parsed_yaml: serde_yaml::Value = serde_yaml::from_str(&file.content)
                .unwrap_or_else(|e| panic!("invalid YAML in {}: {e}\n{}", file.path, file.content));
            assert_eq!(parsed_yaml["PackageIdentifier"], "Contoso.MyApp");
            assert_eq!(parsed_yaml["PackageVersion"], "1.2.3");
            assert_eq!(parsed_yaml["ManifestVersion"], "1.6.0");
        }

        let installer_yaml: serde_yaml::Value = serde_yaml::from_str(&files[1].content).unwrap();
        assert_eq!(installer_yaml["InstallerType"], "inno");
        assert_eq!(installer_yaml["Scope"], "user");
        assert_eq!(installer_yaml["InstallerSwitches"]["Silent"], "/VERYSILENT");
        assert_eq!(installer_yaml["Installers"][0]["Architecture"], "x64");
        assert_eq!(
            installer_yaml["Installers"][0]["InstallerSha256"],
            expected_sha
        );

        let locale_yaml: serde_yaml::Value = serde_yaml::from_str(&files[2].content).unwrap();
        assert_eq!(
            locale_yaml["PackageUrl"],
            "https://github.com/contoso/myapp"
        );
        assert_eq!(
            locale_yaml["ReleaseNotesUrl"],
            "https://github.com/contoso/myapp/releases/tag/v1.2.3"
        );
        assert_eq!(
            locale_yaml["ShortDescription"],
            "Fast desktop app: cross-platform"
        );
    }

    #[test]
    fn supports_multi_arch_and_zip_nested_exe_detection() {
        let dir = tempdir().unwrap();
        let x64_zip = dir.path().join("MyApp-x64.zip");
        {
            let f = File::create(&x64_zip).unwrap();
            let mut zip = ZipWriter::new(f);
            zip.start_file("bin/myapp.exe", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"exe bytes").unwrap();
            zip.finish().unwrap();
        }
        let x64_sha = sha256_file_hex(&x64_zip).unwrap().to_ascii_uppercase();
        let arm64_sha = "f".repeat(64);

        let cfg = make_config(
            &x64_zip,
            Some("2.0.0"),
            &[
                ("id", "Acme.Tool"),
                ("license", "Apache-2.0"),
                ("desc", "Portable CLI"),
                ("command-alias", "mytool"),
                (
                    "x64-url",
                    "https://github.com/acme/tool/releases/download/v2.0.0/MyApp-x64.zip",
                ),
                (
                    "arm64-url",
                    "https://github.com/acme/tool/releases/download/v2.0.0/MyApp-arm64.zip",
                ),
                ("arm64-sha256", &arm64_sha),
                ("push", "false"),
            ],
            &[],
        );

        let parsed = WingetConfig::parse(&cfg).unwrap();
        let files = parsed.render_files();
        let installer_yaml: serde_yaml::Value = serde_yaml::from_str(&files[1].content).unwrap();
        assert_eq!(installer_yaml["InstallerType"], "zip");
        assert_eq!(installer_yaml["Installers"][0]["Architecture"], "x64");
        assert_eq!(installer_yaml["Installers"][0]["InstallerSha256"], x64_sha);
        assert_eq!(
            installer_yaml["Installers"][0]["NestedInstallerType"],
            "portable"
        );
        assert_eq!(
            installer_yaml["Installers"][0]["NestedInstallerFiles"][0]["RelativeFilePath"],
            "bin/myapp.exe"
        );
        assert_eq!(
            installer_yaml["Installers"][0]["NestedInstallerFiles"][0]["PortableCommandAlias"],
            "mytool"
        );
        assert_eq!(installer_yaml["Installers"][1]["Architecture"], "arm64");
        assert_eq!(
            installer_yaml["Installers"][1]["InstallerSha256"],
            arm64_sha.to_ascii_uppercase()
        );
    }

    #[test]
    fn validates_winget_inputs() {
        let dir = tempdir().unwrap();
        let dmg = dir.path().join("app.dmg");
        std::fs::write(&dmg, b"dmg").unwrap();
        let err = WingetConfig::parse(&make_config(
            &dmg,
            Some("1.0.0"),
            &[
                ("id", "Contoso.App"),
                ("license", "MIT"),
                ("desc", "demo"),
                ("download-url", "https://example.com/app.dmg"),
                ("push", "false"),
            ],
            &[],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("Windows artifacts"));

        let exe = dir.path().join("app.exe");
        std::fs::write(&exe, b"exe").unwrap();
        let err = WingetConfig::parse(&make_config(
            &exe,
            Some("1.0.0"),
            &[
                ("id", "NoDot"),
                ("license", "MIT"),
                ("desc", "demo"),
                ("download-url", "https://example.com/app.exe"),
                ("push", "false"),
            ],
            &[],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("Publisher.PackageName"));

        let err = WingetConfig::parse(&make_config(
            &exe,
            Some("1.0.0"),
            &[
                ("id", "Contoso.App"),
                ("license", "MIT"),
                ("desc", "demo"),
                ("download-url", "https://example.com/app.exe"),
                ("directory", "../escape"),
                ("push", "false"),
            ],
            &[],
        ))
        .unwrap_err();
        assert!(err.to_string().contains("path traversal"));
    }

    #[test]
    fn dry_run_writes_three_manifest_files_to_output_dir() {
        let dir = tempdir().unwrap();
        let msix = dir.path().join("App-1.0.0-x64.msix");
        std::fs::write(&msix, b"msix data").unwrap();
        let out_dir = dir.path().join("out");
        let out_str = out_dir.display().to_string();

        let cfg = make_config(
            &msix,
            Some("1.0.0"),
            &[
                ("id", "Contoso.MyApp"),
                ("license", "MIT"),
                ("desc", "Demo MSIX"),
                (
                    "download-url",
                    "https://github.com/contoso/myapp/releases/download/v1.0.0/App-1.0.0-x64.msix",
                ),
                ("output-dir", &out_str),
                ("dry-run", "true"),
            ],
            &[],
        );

        let result = WingetPublisher::new().publish(cfg, None).unwrap();
        assert!(result.success);
        let manifest_dir = out_dir.join("manifests/c/Contoso/MyApp/1.0.0");
        assert!(manifest_dir.join("Contoso.MyApp.yaml").is_file());
        assert!(manifest_dir.join("Contoso.MyApp.installer.yaml").is_file());
        assert!(
            manifest_dir
                .join("Contoso.MyApp.locale.en-US.yaml")
                .is_file()
        );
    }

    #[test]
    fn publishes_via_git_cli_and_skips_unchanged() {
        let dir = tempdir().unwrap();
        let bare = dir.path().join("winget-pkgs.git");
        let seed = dir.path().join("seed");

        run_cmd(
            Command::new("git").args([
                "init",
                "--bare",
                "--initial-branch=master",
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
        std::fs::write(seed.join("README.md"), "# winget-pkgs\n").unwrap();
        run_cmd(git_in(&seed).args(["add", "README.md"]), "git add").unwrap();
        run_cmd(
            git_in(&seed)
                .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
                .args(["commit", "-m", "Initial"]),
            "git commit",
        )
        .unwrap();
        run_cmd(
            git_in(&seed).args(["push", "origin", "HEAD:master"]),
            "git push",
        )
        .unwrap();

        let exe = dir.path().join("Demo-1.0.0-x64.exe");
        std::fs::write(&exe, b"installer").unwrap();
        let bare_str = bare.display().to_string();

        let cfg = make_config(
            &exe,
            Some("1.0.0"),
            &[
                ("id", "Acme.Demo"),
                ("license", "MIT"),
                ("desc", "Demo app"),
                (
                    "download-url",
                    "https://github.com/acme/demo/releases/download/v1.0.0/Demo-1.0.0-x64.exe",
                ),
                ("git-url", &bare_str),
                ("branch", "master"),
            ],
            &[],
        );

        let first = WingetPublisher::new().publish(cfg.clone(), None).unwrap();
        assert!(first.success);
        let version_file = run_cmd(
            git_in(&bare).args(["show", "master:manifests/a/Acme/Demo/1.0.0/Acme.Demo.yaml"]),
            "git show version",
        )
        .unwrap();
        assert!(version_file.contains("PackageIdentifier: Acme.Demo"));

        let second = WingetPublisher::new().publish(cfg, None).unwrap();
        assert_eq!(second.message, "Acme.Demo 1.0.0 is already up to date");
    }

    #[test]
    fn github_api_opens_cross_repo_fork_pr_with_all_three_manifests() {
        let dir = tempdir().unwrap();
        let exe = dir.path().join("MyApp-1.2.3-x64.exe");
        std::fs::write(&exe, b"exe bytes").unwrap();

        let (base_url, recorded, handle) = spawn_mock_server(vec![
            // 1. GET /repos/microsoft/winget-pkgs (default_branch)
            (200, r#"{"default_branch":"master"}"#.to_string()),
            // 2. GET version manifest on upstream -> 404 (not yet present -> breaks base check loop)
            (404, r#"{"message":"Not Found"}"#.to_string()),
            // 3. GET /repos/myuser/winget-pkgs/git/ref/heads/master
            (200, r#"{"object":{"sha":"fork-master-sha"}}"#.to_string()),
            // 4. POST /repos/myuser/winget-pkgs/git/refs
            (
                201,
                r#"{"ref":"refs/heads/fastforge/winget-contoso.myapp-1.2.3"}"#.to_string(),
            ),
            // 5-6. GET + PUT version manifest on fork branch
            (404, r#"{"message":"Not Found"}"#.to_string()),
            (
                201,
                r#"{"content":{"html_url":"https://github.com/myuser/winget-pkgs/blob/b/v.yaml"}}"#
                    .to_string(),
            ),
            // 7-8. GET + PUT installer manifest on fork branch
            (404, r#"{"message":"Not Found"}"#.to_string()),
            (
                201,
                r#"{"content":{"html_url":"https://github.com/myuser/winget-pkgs/blob/b/i.yaml"}}"#
                    .to_string(),
            ),
            // 9-10. GET + PUT locale manifest on fork branch
            (404, r#"{"message":"Not Found"}"#.to_string()),
            (
                201,
                r#"{"content":{"html_url":"https://github.com/myuser/winget-pkgs/blob/b/l.yaml"}}"#
                    .to_string(),
            ),
            // 11. POST /repos/microsoft/winget-pkgs/pulls
            (
                201,
                r#"{"html_url":"https://github.com/microsoft/winget-pkgs/pull/9999"}"#.to_string(),
            ),
        ]);

        let cfg = make_config(
            &exe,
            Some("1.2.3"),
            &[
                ("id", "Contoso.MyApp"),
                ("license", "MIT"),
                ("desc", "My App"),
                (
                    "download-url",
                    "https://github.com/contoso/myapp/releases/download/v1.2.3/MyApp-1.2.3-x64.exe",
                ),
                ("repo", "myuser/winget-pkgs"),
                ("upstream-repo", "microsoft/winget-pkgs"),
                ("api-base", &base_url),
            ],
            &[("WINGET_GITHUB_TOKEN", "winget-secret")],
        );

        let result = WingetPublisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();

        assert!(result.success);
        assert_eq!(
            result.message,
            "https://github.com/microsoft/winget-pkgs/pull/9999"
        );

        let reqs = recorded.lock().unwrap();
        assert_eq!(reqs.len(), 11);
        for req in reqs.iter() {
            assert_eq!(req.authorization.as_deref(), Some("Bearer winget-secret"));
        }

        // Verify PR opened against upstream with cross-repo head `myuser:<branch>`.
        assert_eq!(reqs[10].method, "POST");
        assert_eq!(reqs[10].target, "/repos/microsoft/winget-pkgs/pulls");
        let pr_json: Value = serde_json::from_str(&reqs[10].body).unwrap();
        assert_eq!(
            pr_json["head"],
            "myuser:fastforge/winget-contoso.myapp-1.2.3"
        );
        assert_eq!(pr_json["base"], "master");
        assert_eq!(pr_json["title"], "New version: Contoso.MyApp version 1.2.3");

        // Verify installer manifest payload decoded cleanly.
        let put_installer: Value = serde_json::from_str(&reqs[7].body).unwrap();
        let decoded = String::from_utf8(
            BASE64_STANDARD
                .decode(put_installer["content"].as_str().unwrap())
                .unwrap(),
        )
        .unwrap();
        assert!(decoded.contains("ManifestType: installer"));
    }
}
