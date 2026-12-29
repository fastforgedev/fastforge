//! Updates a Flathub manifest repository (version, download URL, and SHA-256)
//! and opens a pull request against the target Flathub repository on GitHub.

use std::path::{Component, Path, PathBuf};
use std::process::Command;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::Utc;
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use reqwest::blocking::{Client, RequestBuilder};
use reqwest::header::{ACCEPT, AUTHORIZATION, USER_AGENT};
use serde::Deserialize;
use serde_json::{Value as JsonValue, json};
use sha2::{Digest, Sha256};

use crate::publisher::common::{
    argument, argument_or_env, http_client, resolve_app_version, to_publish_error,
};
use crate::publisher::github::is_valid_repository;

pub struct FlathubPublisher;

const PUBLISHER_NAME: &str = "flathub";
const ENV_GITHUB_TOKEN: &str = "GITHUB_TOKEN";
const ENV_FLATHUB_TOKEN: &str = "FLATHUB_GITHUB_TOKEN";
const ENV_FLATHUB_REPO: &str = "FLATHUB_REPO";
const ENV_FLATHUB_APP_ID: &str = "FLATHUB_APP_ID";
const ENV_FLATHUB_SOURCE_URL: &str = "FLATHUB_SOURCE_URL";
const ENV_FLATHUB_FORK_REPO: &str = "FLATHUB_FORK_REPO";
const ENV_FLATHUB_API_BASE: &str = "FLATHUB_GITHUB_API_BASE";
const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
const GITHUB_ACCEPT: &str = "application/vnd.github+json";
const GITHUB_API_VERSION: &str = "2022-11-28";

#[derive(Debug, Clone)]
struct FlathubConfig {
    repo: String,
    app_id: Option<String>,
    source_url: String,
    sha256: String,
    artifact_size: Option<u64>,
    version: Option<String>,
    manifest: Option<String>,
    module: Option<String>,
    source_type: Option<String>,
    arch: Option<String>,
    base_branch: Option<String>,
    branch: String,
    fork_repo: Option<String>,
    git_url: Option<String>,
    commit_message: String,
    pr_title: String,
    pr_body: String,
    draft: bool,
    push: bool,
    update_metainfo: bool,
    git_user_name: Option<String>,
    git_user_email: Option<String>,
    token: Option<String>,
    api_base: String,
}

#[derive(Debug, Clone)]
struct ManifestUpdate<'a> {
    source_url: &'a str,
    sha256: &'a str,
    artifact_size: Option<u64>,
    module: Option<&'a str>,
    source_type: Option<&'a str>,
    arch: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
struct RepoInfo {
    default_branch: String,
}

#[derive(Debug, Deserialize)]
struct PullRequestResponse {
    html_url: String,
}

impl FlathubConfig {
    fn parse(config: &PublishConfig) -> Result<Self, PublishError> {
        let repo = argument_or_env(config, &["repo", "flathub-repo"], &[ENV_FLATHUB_REPO])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                PublishError::General(format!(
                    "Flathub repository is required. Pass `--publish-arg repo=flathub/<app-id>` or set `{ENV_FLATHUB_REPO}`."
                ))
            })?;
        if !is_valid_repository(&repo) {
            return Err(PublishError::General(format!(
                "Invalid Flathub repository `{repo}`. Expected `owner/repo` (e.g. `flathub/com.example.App`)."
            )));
        }

        let app_id = argument_or_env(config, &["app-id"], &[ENV_FLATHUB_APP_ID])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| infer_app_id_from_repo(&repo));

        let source_url = argument_or_env(
            config,
            &["source-url", "url"],
            &[ENV_FLATHUB_SOURCE_URL],
        )
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            PublishError::General(format!(
                "`source-url` is required: the public download URL to write into the Flathub manifest (pass `--publish-arg source-url=https://...` or `{ENV_FLATHUB_SOURCE_URL}`)."
            ))
        })?;
        if !source_url.starts_with("https://") && !source_url.starts_with("http://") {
            return Err(PublishError::General(format!(
                "Invalid `source-url` `{source_url}`: expected an `https://` or `http://` URL."
            )));
        }

        let artifact_size = config
            .artifact_path
            .as_deref()
            .filter(|p| Path::new(p).is_file())
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len());

        let sha256 = match argument(config, &["sha256"])
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty())
        {
            Some(explicit) => {
                validate_sha256(&explicit)?;
                explicit
            }
            None => {
                let path = config.artifact_path.as_deref().ok_or_else(|| {
                    PublishError::General(
                        "Either `--path <artifact>` or `--publish-arg sha256=<64-hex>` is required."
                            .into(),
                    )
                })?;
                if !Path::new(path).is_file() {
                    return Err(PublishError::General(format!(
                        "Artifact file not found for SHA-256 computation: `{path}`"
                    )));
                }
                compute_sha256(Path::new(path))?
            }
        };

        let version = argument(config, &["version"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| resolve_app_version(config).ok().flatten().map(|v| v.core));

        let fork_repo = argument_or_env(config, &["fork-repo", "fork"], &[ENV_FLATHUB_FORK_REPO])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        if let Some(ref fork) = fork_repo
            && !is_valid_repository(fork)
        {
            return Err(PublishError::General(format!(
                "Invalid `fork-repo` `{fork}`. Expected `owner/repo`."
            )));
        }

        let push = argument(config, &["push"]).is_none_or(|v| {
            !matches!(v.trim().to_ascii_lowercase().as_str(), "false" | "0" | "no")
        });
        let draft = argument(config, &["draft"]).is_some_and(|v| {
            matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
        });
        let update_metainfo = argument(config, &["update-metainfo"]).is_some_and(|v| {
            matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
        });

        let token = config
            .env_var(ENV_FLATHUB_TOKEN)
            .or_else(|| config.env_var(ENV_GITHUB_TOKEN))
            .filter(|v| !v.trim().is_empty());
        if push && token.is_none() {
            return Err(PublishError::General(format!(
                "Missing `{ENV_GITHUB_TOKEN}` (or `{ENV_FLATHUB_TOKEN}`) environment variable required to push and open a Flathub pull request."
            )));
        }

        let default_label = version
            .as_deref()
            .map(|v| format!("Update to {v}"))
            .unwrap_or_else(|| "Update manifest".to_string());
        let branch = argument(config, &["branch"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| match &version {
                Some(v) => format!("update-{}", sanitize_git_branch_segment(v)),
                None => "update-manifest".to_string(),
            });
        validate_branch_name(&branch)?;

        let commit_message = argument(config, &["commit-message"])
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| default_label.clone());
        let pr_title = argument(config, &["pr-title"])
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| default_label.clone());
        let pr_body = argument(config, &["pr-body"])
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| {
                let mut lines =
                    vec!["Automated Flathub manifest update via Fastforge.".to_string()];
                if let Some(ref v) = version {
                    lines.push(format!("- **Version**: `{v}`"));
                }
                lines.push(format!("- **Source URL**: {source_url}"));
                lines.push(format!("- **SHA-256**: `{sha256}`"));
                lines.join("\n")
            });

        let api_base = config
            .env_var(ENV_FLATHUB_API_BASE)
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_GITHUB_API_BASE.to_string())
            .trim_end_matches('/')
            .to_string();

        Ok(Self {
            repo,
            app_id,
            source_url,
            sha256,
            artifact_size,
            version,
            manifest: argument(config, &["manifest", "manifest-path"]),
            module: argument(config, &["module"]),
            source_type: argument(config, &["source-type"]),
            arch: argument(config, &["arch"]),
            base_branch: argument(config, &["base-branch", "base"]),
            branch,
            fork_repo,
            git_url: argument(config, &["git-url"]),
            commit_message,
            pr_title,
            pr_body,
            draft,
            push,
            update_metainfo,
            git_user_name: argument(config, &["git-user-name"]),
            git_user_email: argument(config, &["git-user-email"]),
            token,
            api_base,
        })
    }
}

fn infer_app_id_from_repo(repo: &str) -> Option<String> {
    let (_, name) = repo.split_once('/')?;
    if name.split('.').count() >= 3 {
        Some(name.to_string())
    } else {
        None
    }
}

fn validate_sha256(value: &str) -> Result<(), PublishError> {
    if value.len() == 64 && value.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(PublishError::General(format!(
            "Invalid `sha256` `{value}`: expected a 64-character hexadecimal SHA-256 digest."
        )))
    }
}

fn compute_sha256(path: &Path) -> Result<String, PublishError> {
    let mut hasher = Sha256::new();
    let mut file = std::fs::File::open(path)?;
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

fn sanitize_git_branch_segment(version: &str) -> String {
    let mut out = String::new();
    for ch in version.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches(['-', '.']);
    if trimmed.is_empty() {
        "release".to_string()
    } else {
        trimmed.to_string()
    }
}

fn validate_branch_name(branch: &str) -> Result<(), PublishError> {
    if branch.is_empty()
        || branch.starts_with('-')
        || branch.contains("..")
        || branch.contains(char::is_whitespace)
        || branch.ends_with('/')
    {
        return Err(PublishError::General(format!(
            "Invalid git branch name `{branch}`."
        )));
    }
    Ok(())
}

/// Validates a relative path inside the repository (no absolute paths or `..`).
fn resolve_repo_relative_path(repo_dir: &Path, relative: &str) -> Result<PathBuf, PublishError> {
    let rel = Path::new(relative);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(PublishError::General(format!(
            "Invalid manifest path `{relative}`: must be a relative path inside the repository."
        )));
    }
    Ok(repo_dir.join(rel))
}

/// Locates the Flatpak manifest inside a cloned Flathub repository.
fn locate_manifest(
    repo_dir: &Path,
    app_id: Option<&str>,
    explicit_manifest: Option<&str>,
) -> Result<PathBuf, PublishError> {
    if let Some(explicit) = explicit_manifest {
        let path = resolve_repo_relative_path(repo_dir, explicit)?;
        if !path.is_file() {
            return Err(PublishError::General(format!(
                "Configured Flathub manifest `{explicit}` not found in repository."
            )));
        }
        return Ok(path);
    }

    if let Some(id) = app_id {
        for ext in ["yml", "yaml", "json"] {
            let candidate = repo_dir.join(format!("{id}.{ext}"));
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    let mut candidates = Vec::new();
    for entry in std::fs::read_dir(repo_dir)? {
        let path = entry?.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !matches!(ext.to_ascii_lowercase().as_str(), "yml" | "yaml" | "json") {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        if looks_like_flatpak_manifest(&content, ext.eq_ignore_ascii_case("json")) {
            candidates.push(path);
        }
    }
    candidates.sort();
    match candidates.len() {
        1 => Ok(candidates.into_iter().next().unwrap()),
        0 => Err(PublishError::General(
            "Could not locate a Flatpak manifest in the repository. Pass `--publish-arg manifest=<path>`."
                .into(),
        )),
        _ => Err(PublishError::General(format!(
            "Multiple Flatpak manifests found ({}); pass `--publish-arg manifest=<path>`.",
            candidates
                .iter()
                .filter_map(|p| p.file_name().and_then(|n| n.to_str()))
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

fn looks_like_flatpak_manifest(content: &str, is_json: bool) -> bool {
    if is_json {
        serde_json::from_str::<JsonValue>(content)
            .ok()
            .is_some_and(|v| {
                v.get("modules").and_then(JsonValue::as_array).is_some()
                    && (v.get("id").is_some() || v.get("app-id").is_some())
            })
    } else {
        serde_yaml::from_str::<serde_yaml::Value>(content)
            .ok()
            .is_some_and(|v| {
                v.get("modules")
                    .and_then(serde_yaml::Value::as_sequence)
                    .is_some()
                    && (v.get("id").is_some() || v.get("app-id").is_some())
            })
    }
}

fn is_url_source_type(ty: &str) -> bool {
    matches!(ty, "archive" | "file" | "extra-data")
}

fn matches_source_filters(
    source_type: &str,
    only_arches: Option<&[String]>,
    update: &ManifestUpdate<'_>,
) -> bool {
    if let Some(expected_type) = update.source_type {
        if !source_type.eq_ignore_ascii_case(expected_type) {
            return false;
        }
    } else if !is_url_source_type(source_type) {
        return false;
    }

    if let Some(expected_arch) = update.arch {
        match only_arches {
            Some(arches) => arches.iter().any(|a| a.eq_ignore_ascii_case(expected_arch)),
            None => false,
        }
    } else {
        true
    }
}

/// Updates a JSON or YAML Flathub manifest with the new `url` and `sha256`
/// (and `size` for `extra-data` sources when available).
fn update_manifest_content(
    content: &str,
    is_json: bool,
    update: &ManifestUpdate<'_>,
) -> Result<String, PublishError> {
    if is_json {
        update_json_manifest(content, update)
    } else {
        update_yaml_manifest(content, update)
    }
}

fn update_json_manifest(
    content: &str,
    update: &ManifestUpdate<'_>,
) -> Result<String, PublishError> {
    let mut doc: JsonValue = serde_json::from_str(content).map_err(|e| {
        PublishError::General(format!("Failed to parse JSON Flatpak manifest: {e}"))
    })?;

    let modules = doc
        .get_mut("modules")
        .and_then(JsonValue::as_array_mut)
        .ok_or_else(|| PublishError::General("Manifest has no `modules` array.".into()))?;

    let module_indices: Vec<usize> = if let Some(target_mod) = update.module {
        modules
            .iter()
            .enumerate()
            .filter_map(|(idx, m)| {
                (m.get("name").and_then(JsonValue::as_str) == Some(target_mod)).then_some(idx)
            })
            .collect()
    } else {
        // In Flathub manifests the application module is conventionally last.
        (0..modules.len()).rev().collect()
    };

    for idx in module_indices {
        let Some(sources) = modules[idx]
            .get_mut("sources")
            .and_then(JsonValue::as_array_mut)
        else {
            continue;
        };
        for src in sources.iter_mut() {
            let Some(obj) = src.as_object_mut() else {
                continue;
            };
            let Some(ty) = obj
                .get("type")
                .and_then(JsonValue::as_str)
                .map(ToOwned::to_owned)
            else {
                continue;
            };
            if !obj.contains_key("url") {
                continue;
            }
            let only_arches: Option<Vec<String>> = obj
                .get("only-arches")
                .and_then(JsonValue::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(JsonValue::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                });
            if !matches_source_filters(&ty, only_arches.as_deref(), update) {
                continue;
            }

            obj.insert(
                "url".into(),
                JsonValue::String(update.source_url.to_string()),
            );
            obj.insert(
                "sha256".into(),
                JsonValue::String(update.sha256.to_string()),
            );
            if ty == "extra-data"
                && let Some(size) = update.artifact_size
            {
                obj.insert("size".into(), json!(size));
            }
            let mut rendered = serde_json::to_string_pretty(&doc).map_err(to_publish_error)?;
            rendered.push('\n');
            return Ok(rendered);
        }
    }

    Err(PublishError::General(
        "No matching `archive`/`file`/`extra-data` source with a `url` field found in JSON manifest."
            .into(),
    ))
}

#[derive(Debug)]
struct YamlTargetSource {
    module_index: usize,
    source_index: usize,
    old_url: String,
    old_sha256: Option<String>,
    source_type: String,
}

/// Inspects a parsed YAML manifest to find the exact `(module_index, source_index)`
/// to update.
fn find_yaml_target_source(
    doc: &serde_yaml::Value,
    update: &ManifestUpdate<'_>,
) -> Result<YamlTargetSource, PublishError> {
    let modules = doc
        .get("modules")
        .and_then(serde_yaml::Value::as_sequence)
        .ok_or_else(|| PublishError::General("Manifest has no `modules` sequence.".into()))?;

    let module_indices: Vec<usize> = if let Some(target_mod) = update.module {
        modules
            .iter()
            .enumerate()
            .filter_map(|(idx, m)| {
                (m.get("name").and_then(serde_yaml::Value::as_str) == Some(target_mod))
                    .then_some(idx)
            })
            .collect()
    } else {
        (0..modules.len()).rev().collect()
    };

    for m_idx in module_indices {
        let Some(sources) = modules[m_idx]
            .get("sources")
            .and_then(serde_yaml::Value::as_sequence)
        else {
            continue;
        };
        for (s_idx, src) in sources.iter().enumerate() {
            let Some(ty) = src.get("type").and_then(serde_yaml::Value::as_str) else {
                continue;
            };
            let Some(old_url) = src.get("url").and_then(serde_yaml::Value::as_str) else {
                continue;
            };
            let only_arches: Option<Vec<String>> = src
                .get("only-arches")
                .and_then(serde_yaml::Value::as_sequence)
                .map(|arr| {
                    arr.iter()
                        .filter_map(serde_yaml::Value::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                });
            if !matches_source_filters(ty, only_arches.as_deref(), update) {
                continue;
            }
            let old_sha256 = src
                .get("sha256")
                .and_then(serde_yaml::Value::as_str)
                .map(ToOwned::to_owned);
            return Ok(YamlTargetSource {
                module_index: m_idx,
                source_index: s_idx,
                old_url: old_url.to_string(),
                old_sha256,
                source_type: ty.to_string(),
            });
        }
    }

    Err(PublishError::General(
        "No matching `archive`/`file`/`extra-data` source with a `url` field found in YAML manifest."
            .into(),
    ))
}

/// Replaces the scalar value in a single YAML key-value line (e.g.
/// `        url: "https://..." # comment`), preserving indentation, quote style,
/// and inline comments.
fn replace_yaml_scalar_line(line: &str, key: &str, new_value: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let leading_len = line.len() - trimmed.len();
    let prefix = &line[..leading_len];

    // Allow either `key: value` or `- key: value`.
    let (item_prefix, after_dash) = if let Some(rest) = trimmed.strip_prefix("- ") {
        ("- ", rest)
    } else {
        ("", trimmed)
    };
    let rest = after_dash.strip_prefix(key)?;
    let rest = rest.strip_prefix(':')?;
    let ws_len = rest.len() - rest.trim_start().len();
    let after_colon_ws = &rest[..ws_len];
    let val_and_comment = &rest[ws_len..];

    let (quote_char, comment) = if let Some(inner) = val_and_comment.strip_prefix('"') {
        let end = inner.find('"')?;
        (Some('"'), &inner[end + 1..])
    } else if let Some(inner) = val_and_comment.strip_prefix('\'') {
        let end = inner.find('\'')?;
        (Some('\''), &inner[end + 1..])
    } else if let Some(hash) = val_and_comment.find(" #") {
        (None, &val_and_comment[hash..])
    } else {
        (None, "")
    };

    let formatted = match quote_char {
        Some('"') => format!(
            "\"{}\"",
            new_value.replace('\\', "\\\\").replace('"', "\\\"")
        ),
        Some('\'') => format!("'{}'", new_value.replace('\'', "''")),
        None => new_value.to_string(),
        _ => new_value.to_string(),
    };
    let sep = if after_colon_ws.is_empty() {
        " "
    } else {
        after_colon_ws
    };
    Some(format!(
        "{prefix}{item_prefix}{key}:{sep}{formatted}{comment}"
    ))
}

/// Surgically updates `url`, `sha256` (and `size` for `extra-data`) inside the
/// matched YAML module/source while preserving comments and formatting.
fn update_yaml_manifest(
    content: &str,
    update: &ManifestUpdate<'_>,
) -> Result<String, PublishError> {
    let parsed: serde_yaml::Value = serde_yaml::from_str(content).map_err(|e| {
        PublishError::General(format!("Failed to parse YAML Flatpak manifest: {e}"))
    })?;
    let target = find_yaml_target_source(&parsed, update)?;

    let eol = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let trailing_newline = content.ends_with('\n');
    let mut lines: Vec<String> = content
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect();
    if trailing_newline && lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }

    // Locate the target source block by tracking `modules:` -> item index -> `sources:` -> item index.
    let mut in_modules = false;
    let mut modules_indent: Option<usize> = None;
    let mut module_item_indent: Option<usize> = None;
    let mut cur_module: Option<usize> = None;

    let mut in_sources = false;
    let mut sources_indent: Option<usize> = None;
    let mut source_item_indent: Option<usize> = None;
    let mut cur_source: Option<usize> = None;

    let mut url_line_idx: Option<usize> = None;
    let mut sha_line_idx: Option<usize> = None;
    let mut size_line_idx: Option<usize> = None;
    let mut last_target_source_line: Option<usize> = None;

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();

        if !in_modules {
            if trimmed == "modules:" || trimmed.starts_with("modules: ") {
                in_modules = true;
                modules_indent = Some(indent);
            }
            continue;
        }

        if let Some(m_ind) = modules_indent
            && indent <= m_ind
            && !trimmed.starts_with('-')
        {
            break;
        }

        let is_dash = trimmed == "-" || trimmed.starts_with("- ");
        if is_dash && (module_item_indent.is_none() || Some(indent) == module_item_indent) {
            module_item_indent = Some(indent);
            cur_module = Some(cur_module.map_or(0, |n| n + 1));
            in_sources = false;
            sources_indent = None;
            source_item_indent = None;
            cur_source = None;
            continue;
        }

        if cur_module != Some(target.module_index) {
            continue;
        }

        if !in_sources {
            if trimmed == "sources:" || trimmed.starts_with("sources: ") {
                in_sources = true;
                sources_indent = Some(indent);
            }
            continue;
        }

        if let Some(s_ind) = sources_indent
            && indent <= s_ind
            && !is_dash
        {
            in_sources = false;
            continue;
        }

        if is_dash && (source_item_indent.is_none() || Some(indent) == source_item_indent) {
            source_item_indent = Some(indent);
            cur_source = Some(cur_source.map_or(0, |n| n + 1));
        }

        if cur_source == Some(target.source_index) {
            last_target_source_line = Some(idx);
            let check = trimmed.strip_prefix("- ").unwrap_or(trimmed);
            if check.starts_with("url:") {
                url_line_idx = Some(idx);
            } else if check.starts_with("sha256:") {
                sha_line_idx = Some(idx);
            } else if check.starts_with("size:") {
                size_line_idx = Some(idx);
            }
        }
    }

    let url_idx = url_line_idx.ok_or_else(|| {
        PublishError::General(format!(
            "Could not locate `url:` line for `{}` in YAML manifest.",
            target.old_url
        ))
    })?;
    if let Some(updated) = replace_yaml_scalar_line(&lines[url_idx], "url", update.source_url) {
        lines[url_idx] = updated;
    }

    if let Some(sha_idx) = sha_line_idx {
        if let Some(updated) = replace_yaml_scalar_line(&lines[sha_idx], "sha256", update.sha256) {
            lines[sha_idx] = updated;
        }
    } else if target.old_sha256.is_none() {
        // Insert `sha256:` right after `url:` using the same field indentation.
        let url_line = &lines[url_idx];
        let trimmed = url_line.trim_start();
        let base_indent = url_line.len() - trimmed.len();
        let field_indent = if trimmed.starts_with("- ") {
            base_indent + 2
        } else {
            base_indent
        };
        let insert_at = last_target_source_line.unwrap_or(url_idx) + 1;
        lines.insert(
            insert_at,
            format!("{}sha256: {}", " ".repeat(field_indent), update.sha256),
        );
    }

    if target.source_type == "extra-data"
        && let (Some(size_idx), Some(size)) = (size_line_idx, update.artifact_size)
        && let Some(updated) = replace_yaml_scalar_line(&lines[size_idx], "size", &size.to_string())
    {
        lines[size_idx] = updated;
    }

    let mut result = lines.join(eol);
    if trailing_newline {
        result.push_str(eol);
    }

    // Verify the updated YAML parses cleanly and carries the exact expected values.
    let verified: serde_yaml::Value = serde_yaml::from_str(&result).map_err(|e| {
        PublishError::General(format!("Updated YAML manifest failed validation: {e}"))
    })?;
    let verified_src = &verified["modules"][target.module_index]["sources"][target.source_index];
    if verified_src["url"].as_str() != Some(update.source_url)
        || verified_src["sha256"].as_str() != Some(update.sha256)
    {
        return Err(PublishError::General(
            "Updated YAML manifest verification mismatch; refusing to commit.".into(),
        ));
    }

    Ok(result)
}

/// Inserts a `<release version="..." date="YYYY-MM-DD"/>` entry into an
/// AppStream metainfo XML file if `<releases>` exists and the version is absent.
fn update_metainfo_releases(xml: &str, version: &str, date: &str) -> Option<String> {
    if xml.contains(&format!("version=\"{version}\""))
        || xml.contains(&format!("version='{version}'"))
    {
        return None;
    }
    let tag_pos = xml.find("<releases>")?;
    let insert_pos = tag_pos + "<releases>".len();
    let line_start = xml[..tag_pos].rfind('\n').map_or(0, |i| i + 1);
    let indent: String = xml[line_start..tag_pos]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let eol = if xml.contains("\r\n") { "\r\n" } else { "\n" };
    let entry = format!("{eol}{indent}  <release version=\"{version}\" date=\"{date}\"/>");
    let mut updated = String::with_capacity(xml.len() + entry.len());
    updated.push_str(&xml[..insert_pos]);
    updated.push_str(&entry);
    updated.push_str(&xml[insert_pos..]);
    Some(updated)
}

fn scratch_dir() -> Result<PathBuf, PublishError> {
    let dir = std::env::temp_dir().join(format!(
        "fastforge-flathub-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Configures `git` with GitHub HTTPS basic-auth passed strictly through
/// `GIT_CONFIG_*` env vars so tokens never appear in argv or `.git/config`.
fn git_cmd(dir: Option<&Path>, token: Option<&str>) -> Command {
    let mut cmd = Command::new("git");
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    if let Some(tok) = token {
        let encoded = BASE64.encode(format!("x-access-token:{tok}"));
        cmd.env("GIT_CONFIG_COUNT", "1");
        cmd.env("GIT_CONFIG_KEY_0", "http.https://github.com/.extraheader");
        cmd.env(
            "GIT_CONFIG_VALUE_0",
            format!("AUTHORIZATION: basic {encoded}"),
        );
    }
    cmd
}

fn run_git(cmd: &mut Command, what: &str) -> Result<String, PublishError> {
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

fn ensure_git_identity(
    repo_dir: &Path,
    name: Option<&str>,
    email: Option<&str>,
) -> Result<(), PublishError> {
    if let Some(n) = name {
        run_git(
            git_cmd(Some(repo_dir), None).args(["config", "user.name", n]),
            "git config user.name",
        )?;
    } else if git_cmd(Some(repo_dir), None)
        .args(["config", "user.name"])
        .output()
        .is_ok_and(|o| !o.status.success() || o.stdout.is_empty())
    {
        run_git(
            git_cmd(Some(repo_dir), None).args(["config", "user.name", "Fastforge Bot"]),
            "git config user.name",
        )?;
    }

    if let Some(e) = email {
        run_git(
            git_cmd(Some(repo_dir), None).args(["config", "user.email", e]),
            "git config user.email",
        )?;
    } else if git_cmd(Some(repo_dir), None)
        .args(["config", "user.email"])
        .output()
        .is_ok_and(|o| !o.status.success() || o.stdout.is_empty())
    {
        run_git(
            git_cmd(Some(repo_dir), None).args(["config", "user.email", "bot@fastforge.dev"]),
            "git config user.email",
        )?;
    }
    Ok(())
}

fn github_request(builder: RequestBuilder, token: &str) -> RequestBuilder {
    builder
        .header(AUTHORIZATION, format!("Bearer {token}"))
        .header(ACCEPT, GITHUB_ACCEPT)
        .header("X-GitHub-Api-Version", GITHUB_API_VERSION)
        .header(USER_AGENT, "fastforge")
}

fn resolve_base_branch(client: &Client, cfg: &FlathubConfig) -> Result<String, PublishError> {
    if let Some(ref explicit) = cfg.base_branch {
        return Ok(explicit.clone());
    }
    if !cfg.push || cfg.git_url.is_some() {
        return Ok("master".to_string());
    }
    let Some(ref token) = cfg.token else {
        return Ok("master".to_string());
    };
    let url = format!("{}/repos/{}", cfg.api_base, cfg.repo);
    let resp = github_request(client.get(&url), token)
        .send()
        .map_err(to_publish_error)?;
    if resp.status().is_success()
        && let Ok(info) = resp.json::<RepoInfo>()
        && !info.default_branch.trim().is_empty()
    {
        return Ok(info.default_branch);
    }
    Ok("master".to_string())
}

fn open_or_find_pull_request(
    client: &Client,
    cfg: &FlathubConfig,
    base_branch: &str,
) -> Result<String, PublishError> {
    let token = cfg.token.as_deref().ok_or_else(|| {
        PublishError::General(format!(
            "Missing `{ENV_GITHUB_TOKEN}` for opening pull request."
        ))
    })?;
    let head = match &cfg.fork_repo {
        Some(fork) => {
            let owner = fork.split('/').next().unwrap_or(fork);
            format!("{owner}:{}", cfg.branch)
        }
        None => cfg.branch.clone(),
    };
    let url = format!("{}/repos/{}/pulls", cfg.api_base, cfg.repo);
    let body = json!({
        "title": cfg.pr_title,
        "head": head,
        "base": base_branch,
        "body": cfg.pr_body,
        "draft": cfg.draft,
    });
    let resp = github_request(client.post(&url), token)
        .json(&body)
        .send()
        .map_err(to_publish_error)?;
    let status = resp.status();
    if status.is_success() {
        let pr: PullRequestResponse = resp.json().map_err(to_publish_error)?;
        return Ok(pr.html_url);
    }
    let text = resp.text().unwrap_or_default();
    if status.as_u16() == 422 && text.to_ascii_lowercase().contains("already exists") {
        let head_query = if head.contains(':') {
            head
        } else {
            let owner = cfg.repo.split('/').next().unwrap_or_default();
            format!("{owner}:{head}")
        };
        let list_resp = github_request(client.get(&url), token)
            .query(&[
                ("head", head_query.as_str()),
                ("base", base_branch),
                ("state", "open"),
            ])
            .send()
            .map_err(to_publish_error)?;
        if list_resp.status().is_success()
            && let Ok(prs) = list_resp.json::<Vec<PullRequestResponse>>()
            && let Some(existing) = prs.into_iter().next()
        {
            return Ok(existing.html_url);
        }
    }
    Err(PublishError::HttpError(format!(
        "Failed to open Flathub pull request ({status}): {text}"
    )))
}

impl AppPublisher for FlathubPublisher {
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
        let cfg = FlathubConfig::parse(config)?;
        let client = http_client()?;
        let base_branch = resolve_base_branch(&client, &cfg)?;

        let clone_url = cfg
            .git_url
            .clone()
            .unwrap_or_else(|| format!("https://github.com/{}.git", cfg.repo));
        let scratch = scratch_dir()?;
        let checkout = scratch.join("repo");

        let work = (|| -> Result<PublishResult, PublishError> {
            let mut clone_cmd = git_cmd(None, cfg.token.as_deref());
            clone_cmd.args(["clone", "--depth", "1"]);
            if cfg.base_branch.is_some() || cfg.git_url.is_none() {
                clone_cmd.args(["--branch", &base_branch]);
            }
            clone_cmd.arg(&clone_url).arg(&checkout);
            run_git(&mut clone_cmd, "git clone")?;

            run_git(
                git_cmd(Some(&checkout), None).args(["checkout", "-b", &cfg.branch]),
                "git checkout -b",
            )?;

            let manifest_path =
                locate_manifest(&checkout, cfg.app_id.as_deref(), cfg.manifest.as_deref())?;
            let is_json = manifest_path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"));
            let original = std::fs::read_to_string(&manifest_path)?;
            let updated = update_manifest_content(
                &original,
                is_json,
                &ManifestUpdate {
                    source_url: &cfg.source_url,
                    sha256: &cfg.sha256,
                    artifact_size: cfg.artifact_size,
                    module: cfg.module.as_deref(),
                    source_type: cfg.source_type.as_deref(),
                    arch: cfg.arch.as_deref(),
                },
            )?;
            std::fs::write(&manifest_path, updated)?;

            if cfg.update_metainfo
                && let (Some(app_id), Some(version)) = (&cfg.app_id, &cfg.version)
            {
                let today = Utc::now().format("%Y-%m-%d").to_string();
                for suffix in ["metainfo.xml", "appdata.xml"] {
                    let meta_path = checkout.join(format!("{app_id}.{suffix}"));
                    if meta_path.is_file() {
                        let xml = std::fs::read_to_string(&meta_path)?;
                        if let Some(new_xml) = update_metainfo_releases(&xml, version, &today) {
                            std::fs::write(&meta_path, new_xml)?;
                        }
                        break;
                    }
                }
            }

            let status = run_git(
                git_cmd(Some(&checkout), None).args(["status", "--porcelain"]),
                "git status",
            )?;
            if status.trim().is_empty() {
                return Ok(PublishResult {
                    success: true,
                    message: format!("No manifest changes required for {}", cfg.repo),
                });
            }

            ensure_git_identity(
                &checkout,
                cfg.git_user_name.as_deref(),
                cfg.git_user_email.as_deref(),
            )?;
            run_git(
                git_cmd(Some(&checkout), None).args(["add", "-A"]),
                "git add",
            )?;
            run_git(
                git_cmd(Some(&checkout), None).args(["commit", "-m", &cfg.commit_message]),
                "git commit",
            )?;

            if !cfg.push {
                return Ok(PublishResult {
                    success: true,
                    message: format!(
                        "Committed Flathub update on branch `{}` in {} (push disabled)",
                        cfg.branch,
                        checkout.display()
                    ),
                });
            }

            let push_target = match &cfg.fork_repo {
                Some(fork) => format!("https://github.com/{fork}.git"),
                None => clone_url.clone(),
            };
            run_git(
                git_cmd(Some(&checkout), cfg.token.as_deref()).args([
                    "push",
                    &push_target,
                    &format!("HEAD:refs/heads/{}", cfg.branch),
                ]),
                "git push",
            )?;

            let pr_url = open_or_find_pull_request(&client, &cfg, &base_branch)?;
            Ok(PublishResult {
                success: true,
                message: pr_url,
            })
        })();

        if cfg.push || work.is_err() {
            std::fs::remove_dir_all(&scratch).ok();
        }
        work
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const SAMPLE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const NEW_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn updates_json_flathub_manifest_preserving_order_and_other_modules() {
        let json_manifest = format!(
            r#"{{
  "app-id": "com.example.App",
  "runtime": "org.gnome.Platform",
  "modules": [
    {{
      "name": "helper-lib",
      "sources": [
        {{
          "type": "archive",
          "url": "https://example.com/helper-0.1.tar.gz",
          "sha256": "{SAMPLE_SHA}"
        }}
      ]
    }},
    {{
      "name": "my-app",
      "sources": [
        {{
          "type": "archive",
          "url": "https://github.com/org/app/releases/download/v1.0.0/app-1.0.0.tar.gz",
          "sha256": "{SAMPLE_SHA}"
        }}
      ]
    }}
  ]
}}
"#
        );

        let updated = update_manifest_content(
            &json_manifest,
            true,
            &ManifestUpdate {
                source_url: "https://github.com/org/app/releases/download/v1.2.0/app-1.2.0.tar.gz",
                sha256: NEW_SHA,
                artifact_size: None,
                module: None,
                source_type: None,
                arch: None,
            },
        )
        .unwrap();

        let parsed: JsonValue = serde_json::from_str(&updated).unwrap();
        // Earlier dependency module must stay untouched.
        assert_eq!(
            parsed["modules"][0]["sources"][0]["url"],
            "https://example.com/helper-0.1.tar.gz"
        );
        assert_eq!(parsed["modules"][0]["sources"][0]["sha256"], SAMPLE_SHA);
        // App module (last) must be updated.
        assert_eq!(
            parsed["modules"][1]["sources"][0]["url"],
            "https://github.com/org/app/releases/download/v1.2.0/app-1.2.0.tar.gz"
        );
        assert_eq!(parsed["modules"][1]["sources"][0]["sha256"], NEW_SHA);
    }

    #[test]
    fn updates_yaml_flathub_manifest_preserving_comments_and_selecting_arch() {
        let yaml_manifest = format!(
            r#"# Flathub manifest for Demo App
id: com.example.Demo
runtime: org.gnome.Platform
modules:
  - name: dep-lib
    sources:
      - type: archive
        url: https://example.com/dep-1.0.tar.gz
        sha256: {SAMPLE_SHA}
  - name: demo-app
    sources:
      # x86_64 release archive
      - type: archive
        only-arches:
          - x86_64
        url: "https://example.com/demo-1.0-x86_64.tar.gz" # keep comment
        sha256: "{SAMPLE_SHA}"
      - type: archive
        only-arches:
          - aarch64
        url: "https://example.com/demo-1.0-aarch64.tar.gz"
        sha256: "{SAMPLE_SHA}"
"#
        );

        let updated = update_manifest_content(
            &yaml_manifest,
            false,
            &ManifestUpdate {
                source_url: "https://example.com/demo-2.0-aarch64.tar.gz",
                sha256: NEW_SHA,
                artifact_size: None,
                module: None,
                source_type: None,
                arch: Some("aarch64"),
            },
        )
        .unwrap();

        // Comments must be preserved verbatim.
        assert!(updated.contains("# Flathub manifest for Demo App"));
        assert!(updated.contains("# keep comment"));

        let parsed: serde_yaml::Value = serde_yaml::from_str(&updated).unwrap();
        // dep-lib and x86_64 source stay unchanged.
        assert_eq!(
            parsed["modules"][0]["sources"][0]["url"],
            "https://example.com/dep-1.0.tar.gz"
        );
        assert_eq!(
            parsed["modules"][1]["sources"][0]["url"],
            "https://example.com/demo-1.0-x86_64.tar.gz"
        );
        // aarch64 source updated.
        assert_eq!(
            parsed["modules"][1]["sources"][1]["url"],
            "https://example.com/demo-2.0-aarch64.tar.gz"
        );
        assert_eq!(parsed["modules"][1]["sources"][1]["sha256"], NEW_SHA);
    }

    #[test]
    fn updates_appstream_metainfo_idempotently() {
        let xml = r#"<component type="desktop-application">
  <id>com.example.Demo</id>
  <releases>
    <release version="1.0.0" date="2025-01-01"/>
  </releases>
</component>
"#;
        let once = update_metainfo_releases(xml, "1.1.0", "2026-05-01").unwrap();
        assert!(once.contains(r#"<release version="1.1.0" date="2026-05-01"/>"#));
        // Running again for the same version returns None.
        assert!(update_metainfo_releases(&once, "1.1.0", "2026-05-01").is_none());
    }

    #[test]
    fn locates_manifest_by_app_id_and_rejects_path_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = tmp.path().join("com.example.Demo.yml");
        std::fs::write(&manifest, "id: com.example.Demo\nmodules: []\n").unwrap();

        let found = locate_manifest(tmp.path(), Some("com.example.Demo"), None).unwrap();
        assert_eq!(found, manifest);

        assert!(locate_manifest(tmp.path(), None, Some("../outside.yml")).is_err());
    }

    #[test]
    fn end_to_end_local_git_repo_update_without_push() {
        // Requires git on PATH.
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }

        let tmp = tempfile::tempdir().unwrap();
        let origin_dir = tmp.path().join("origin");
        std::fs::create_dir_all(&origin_dir).unwrap();

        run_git(
            git_cmd(Some(&origin_dir), None).args(["init", "-b", "master"]),
            "git init",
        )
        .unwrap();
        ensure_git_identity(&origin_dir, Some("Test User"), Some("test@example.com")).unwrap();

        let manifest_path = origin_dir.join("com.example.Demo.yml");
        std::fs::write(
            &manifest_path,
            format!(
                "id: com.example.Demo\nruntime: org.gnome.Platform\nmodules:\n  - name: demo\n    sources:\n      - type: archive\n        url: https://example.com/demo-1.0.0.tar.gz\n        sha256: {SAMPLE_SHA}\n"
            ),
        )
        .unwrap();
        run_git(
            git_cmd(Some(&origin_dir), None).args(["add", "."]),
            "git add",
        )
        .unwrap();
        run_git(
            git_cmd(Some(&origin_dir), None).args(["commit", "-m", "initial"]),
            "git commit",
        )
        .unwrap();

        let artifact = tmp.path().join("demo-1.2.0.tar.gz");
        std::fs::write(&artifact, b"release-archive-bytes").unwrap();
        let expected_sha = compute_sha256(&artifact).unwrap();

        let mut args = HashMap::new();
        args.insert("repo".into(), "flathub/com.example.Demo".into());
        args.insert(
            "source-url".into(),
            "https://example.com/demo-1.2.0.tar.gz".into(),
        );
        args.insert("git-url".into(), origin_dir.display().to_string());
        args.insert("push".into(), "false".into());
        args.insert("git-user-name".into(), "Fastforge Test".into());
        args.insert("git-user-email".into(), "test@fastforge.dev".into());

        let config = PublishConfig {
            app_version: Some("1.2.0+5".into()),
            artifact_path: Some(artifact.display().to_string()),
            publish_arguments: Some(args),
            environment: HashMap::new(),
        };

        let result = FlathubPublisher::new().publish(config, None).unwrap();
        assert!(result.success);
        assert!(result.message.contains("update-1.2.0"));

        // Extract checkout path from message and verify the committed manifest.
        let prefix = "Committed Flathub update on branch `update-1.2.0` in ";
        let suffix = " (push disabled)";
        let checkout = result
            .message
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
            .map(PathBuf::from)
            .unwrap();
        let updated_manifest =
            std::fs::read_to_string(checkout.join("com.example.Demo.yml")).unwrap();
        assert!(updated_manifest.contains("https://example.com/demo-1.2.0.tar.gz"));
        assert!(updated_manifest.contains(&expected_sha));

        // Clean up the kept local scratch checkout.
        if let Some(parent) = checkout.parent() {
            std::fs::remove_dir_all(parent).ok();
        }
    }
}
