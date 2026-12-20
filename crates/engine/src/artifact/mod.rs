//! S3-backed artifact upload and download orchestration aligned with
//! `actions/upload-artifact@v4` and `actions/download-artifact@v4`.

pub mod archive;
pub mod collector;

use glob::Pattern;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

use crate::s3::{S3Client, S3Error, compose_object_key};

pub const ENV_ARTIFACT_SCOPE: &str = "FASTFORGE_ARTIFACT_SCOPE";
pub const ENV_GITHUB_REPOSITORY: &str = "GITHUB_REPOSITORY";
pub const ENV_GITHUB_RUN_ID: &str = "GITHUB_RUN_ID";

pub const META_SHA256_KEY: &str = "fastforge-sha256";
pub const META_RETENTION_DAYS_KEY: &str = "retention-days";

const FORBIDDEN_ARTIFACT_NAME_CHARS: &[char] =
    &['/', '\\', '"', ':', '<', '>', '|', '*', '?', '\r', '\n'];

#[derive(Debug)]
pub enum ArtifactError {
    InvalidInput(String),
    AlreadyExists { name: String, key: String },
    NotFound { name: String, key: String },
    NoFilesFound(String),
    DigestMismatch { expected: String, actual: String },
    ZipSlip(String),
    Archive(String),
    S3(S3Error),
    Io(io::Error),
    General(String),
}

impl fmt::Display for ArtifactError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArtifactError::InvalidInput(msg) => write!(f, "{msg}"),
            ArtifactError::AlreadyExists { name, key } => write!(
                f,
                "Artifact `{name}` already exists at `{key}`. Pass --overwrite to replace it."
            ),
            ArtifactError::NotFound { name, key } => {
                write!(f, "Artifact `{name}` not found at `{key}`.")
            }
            ArtifactError::NoFilesFound(msg) => write!(f, "{msg}"),
            ArtifactError::DigestMismatch { expected, actual } => write!(
                f,
                "Artifact SHA-256 digest mismatch: expected `{expected}`, got `{actual}`."
            ),
            ArtifactError::ZipSlip(entry) => {
                write!(f, "Refusing to extract unsafe zip entry path: `{entry}`")
            }
            ArtifactError::Archive(msg) => write!(f, "Zip archive error: {msg}"),
            ArtifactError::S3(err) => write!(f, "{err}"),
            ArtifactError::Io(err) => write!(f, "I/O error: {err}"),
            ArtifactError::General(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for ArtifactError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ArtifactError::S3(err) => Some(err),
            ArtifactError::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for ArtifactError {
    fn from(err: io::Error) -> Self {
        ArtifactError::Io(err)
    }
}

impl From<S3Error> for ArtifactError {
    fn from(err: S3Error) -> Self {
        ArtifactError::S3(err)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IfNoFilesFound {
    #[default]
    Warn,
    Error,
    Ignore,
}

#[derive(Debug, Clone)]
pub struct UploadOptions {
    pub name: String,
    pub paths: Vec<String>,
    pub if_no_files_found: IfNoFilesFound,
    pub compression_level: u8,
    pub overwrite: bool,
    pub include_hidden_files: bool,
    pub retention_days: Option<u32>,
    pub scope: String,
    pub base_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UploadResult {
    pub uploaded: bool,
    pub name: String,
    pub key: String,
    pub id: String,
    pub url: String,
    pub digest: String,
    pub size: u64,
    pub file_count: usize,
}

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub name: Option<String>,
    pub path: PathBuf,
    pub pattern: Option<String>,
    pub merge_multiple: bool,
    pub scope: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadedArtifact {
    pub name: String,
    pub key: String,
    pub path: String,
    pub digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadResult {
    pub download_path: String,
    pub artifacts: Vec<DownloadedArtifact>,
}

/// Validate an artifact name against GitHub Actions v4 restrictions and path traversal.
pub fn validate_artifact_name(name: &str) -> Result<(), ArtifactError> {
    if name.trim().is_empty() {
        return Err(ArtifactError::InvalidInput(
            "Artifact name must not be empty.".to_string(),
        ));
    }
    if name == "." || name == ".." {
        return Err(ArtifactError::InvalidInput(format!(
            "Invalid artifact name `{name}`: `.` and `..` are not allowed."
        )));
    }
    if let Some(bad) = name
        .chars()
        .find(|c| FORBIDDEN_ARTIFACT_NAME_CHARS.contains(c))
    {
        return Err(ArtifactError::InvalidInput(format!(
            "Invalid artifact name `{name}`: character `{}` is not allowed.",
            bad.escape_default()
        )));
    }
    Ok(())
}

/// Validate and normalize an artifact scope (e.g. `owner/repo/123456`).
pub fn validate_scope(scope: &str) -> Result<String, ArtifactError> {
    let trimmed = scope.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Err(ArtifactError::InvalidInput(
            "Artifact scope must not be empty.".to_string(),
        ));
    }
    if trimmed.contains('\\') || trimmed.contains('\r') || trimmed.contains('\n') {
        return Err(ArtifactError::InvalidInput(format!(
            "Invalid artifact scope `{scope}`: contains forbidden characters."
        )));
    }
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(ArtifactError::InvalidInput(format!(
                "Invalid artifact scope `{scope}`: contains invalid path segment `{segment}`."
            )));
        }
    }
    Ok(trimmed.to_string())
}

/// Resolve artifact scope from explicit CLI args and process environment variables:
/// 1. `--scope` or `FASTFORGE_ARTIFACT_SCOPE`
/// 2. `<repository>/<run_id>` from `--repository`/`GITHUB_REPOSITORY` and `--run-id`/`GITHUB_RUN_ID`
pub fn resolve_scope(
    scope: Option<&str>,
    repository: Option<&str>,
    run_id: Option<&str>,
) -> Result<String, ArtifactError> {
    resolve_scope_with(scope, repository, run_id, |k| std::env::var(k).ok())
}

/// Resolve artifact scope using a custom environment lookup function.
pub fn resolve_scope_with<F>(
    scope: Option<&str>,
    repository: Option<&str>,
    run_id: Option<&str>,
    lookup: F,
) -> Result<String, ArtifactError>
where
    F: Fn(&str) -> Option<String>,
{
    let non_blank = |opt: Option<&str>| -> Option<String> {
        opt.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    };
    let env_non_blank = |key: &str| -> Option<String> {
        lookup(key)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    if let Some(explicit_scope) = non_blank(scope).or_else(|| env_non_blank(ENV_ARTIFACT_SCOPE)) {
        return validate_scope(&explicit_scope);
    }

    let repo = non_blank(repository).or_else(|| env_non_blank(ENV_GITHUB_REPOSITORY));
    let run = non_blank(run_id).or_else(|| env_non_blank(ENV_GITHUB_RUN_ID));

    match (repo, run) {
        (Some(repo), Some(run)) => validate_scope(&format!("{repo}/{run}")),
        _ => Err(ArtifactError::InvalidInput(format!(
            "Unable to determine artifact scope. Provide `--scope` (or `{ENV_ARTIFACT_SCOPE}`), \
             or provide both `--repository` (`{ENV_GITHUB_REPOSITORY}`) and `--run-id` (`{ENV_GITHUB_RUN_ID}`)."
        ))),
    }
}

/// Compose the S3 object key `[<key_prefix>/]<scope>/<artifact_name>.zip`.
pub fn compose_artifact_key(prefix: Option<&str>, scope: &str, artifact_name: &str) -> String {
    let relative = format!("{}/{artifact_name}.zip", scope.trim_matches('/'));
    compose_object_key(prefix, &relative)
}

/// Compose the S3 listing prefix `[<key_prefix>/]<scope>/`.
pub fn compose_scope_prefix(prefix: Option<&str>, scope: &str) -> String {
    let relative = format!("{}/", scope.trim_matches('/'));
    compose_object_key(prefix, &relative)
}

/// Collect files, package them into a `.zip`, compute SHA-256, and upload to S3.
pub fn upload_artifact(
    client: &S3Client,
    options: &UploadOptions,
) -> Result<UploadResult, ArtifactError> {
    validate_artifact_name(&options.name)?;
    let scope = validate_scope(&options.scope)?;
    if options.compression_level > 9 {
        return Err(ArtifactError::InvalidInput(format!(
            "Invalid compression level {}: must be between 0 and 9.",
            options.compression_level
        )));
    }

    let base_dir = match &options.base_dir {
        Some(dir) => dir.clone(),
        None => std::env::current_dir()?,
    };

    let collected =
        collector::collect_files(&base_dir, &options.paths, options.include_hidden_files)?;

    if collected.files.is_empty() {
        let msg = "No files were found with the provided path. No artifacts will be uploaded.";
        match options.if_no_files_found {
            IfNoFilesFound::Error => return Err(ArtifactError::NoFilesFound(msg.to_string())),
            IfNoFilesFound::Warn => {
                eprintln!("Warning: {msg}");
                return Ok(empty_upload_result(&options.name));
            }
            IfNoFilesFound::Ignore => {
                return Ok(empty_upload_result(&options.name));
            }
        }
    }

    let key = compose_artifact_key(client.config().key_prefix.as_deref(), &scope, &options.name);

    if !options.overwrite && client.head_object(&key)?.is_some() {
        return Err(ArtifactError::AlreadyExists {
            name: options.name.clone(),
            key,
        });
    }

    let temp_zip = NamedTempFile::new()?;
    let created =
        archive::create_zip_archive(temp_zip.path(), &collected.files, options.compression_level)?;

    let mut metadata = BTreeMap::new();
    metadata.insert(META_SHA256_KEY.to_string(), created.sha256_hex.clone());
    if let Some(days) = options.retention_days {
        metadata.insert(META_RETENTION_DAYS_KEY.to_string(), days.to_string());
        eprintln!(
            "Note: retention-days={days} recorded as object metadata (`x-amz-meta-{META_RETENTION_DAYS_KEY}`); \
             configure an S3 bucket lifecycle rule for automatic expiration."
        );
    }

    let put_res = client.put_object_file(&key, temp_zip.path(), &metadata)?;

    Ok(UploadResult {
        uploaded: true,
        name: options.name.clone(),
        key: key.clone(),
        id: key,
        url: put_res.url,
        digest: format!("sha256:{}", created.sha256_hex),
        size: created.size,
        file_count: created.file_count,
    })
}

/// Download and extract one or more artifacts from S3.
pub fn download_artifact(
    client: &S3Client,
    options: &DownloadOptions,
) -> Result<DownloadResult, ArtifactError> {
    let scope = validate_scope(&options.scope)?;
    let name = options
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let pattern = options
        .pattern
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if name.is_some() && pattern.is_some() {
        return Err(ArtifactError::InvalidInput(
            "Cannot specify both `--name` and `--pattern`.".to_string(),
        ));
    }

    fs::create_dir_all(&options.path)?;
    let dest_abs = absolute_dir_path(&options.path)?;
    let download_path = dest_abs.to_string_lossy().into_owned();

    if let Some(artifact_name) = name {
        validate_artifact_name(artifact_name)?;
        let key =
            compose_artifact_key(client.config().key_prefix.as_deref(), &scope, artifact_name);
        let temp_zip = NamedTempFile::new()?;
        let get_res = match client.get_object_to_file(&key, temp_zip.path()) {
            Ok(res) => res,
            Err(S3Error::NotFound(_)) => {
                return Err(ArtifactError::NotFound {
                    name: artifact_name.to_string(),
                    key,
                });
            }
            Err(err) => return Err(ArtifactError::S3(err)),
        };

        let expected_sha = get_res.metadata.get(META_SHA256_KEY).map(String::as_str);
        let actual_hex = archive::extract_zip_archive(temp_zip.path(), &dest_abs, expected_sha)?;

        return Ok(DownloadResult {
            download_path: download_path.clone(),
            artifacts: vec![DownloadedArtifact {
                name: artifact_name.to_string(),
                key,
                path: download_path,
                digest: format!("sha256:{actual_hex}"),
            }],
        });
    }

    let glob_filter = match pattern {
        Some(pat) => Some(Pattern::new(pat).map_err(|e| {
            ArtifactError::InvalidInput(format!("Invalid artifact pattern `{pat}`: {e}"))
        })?),
        None => None,
    };

    let scope_prefix = compose_scope_prefix(client.config().key_prefix.as_deref(), &scope);
    let objects = client.list_objects_v2(&scope_prefix)?;

    let mut matched: Vec<(String, String)> = Vec::new();
    for obj in objects {
        let Some(rest) = obj.key.strip_prefix(&scope_prefix) else {
            continue;
        };
        if rest.contains('/') {
            continue;
        }
        let Some(artifact_name) = rest.strip_suffix(".zip") else {
            continue;
        };
        if artifact_name.is_empty() {
            continue;
        }
        if let Some(ref filter) = glob_filter
            && !filter.matches(artifact_name)
        {
            continue;
        }
        matched.push((artifact_name.to_string(), obj.key));
    }
    matched.sort_by(|a, b| a.0.cmp(&b.0));

    if matched.is_empty() {
        if let Some(pat) = pattern {
            eprintln!("Warning: No artifacts matched pattern `{pat}` under `{scope_prefix}`.");
        } else {
            eprintln!("Warning: No artifacts found under `{scope_prefix}`.");
        }
        return Ok(DownloadResult {
            download_path,
            artifacts: Vec::new(),
        });
    }

    let mut downloaded = Vec::with_capacity(matched.len());
    for (artifact_name, key) in matched {
        validate_artifact_name(&artifact_name)?;
        let target_dir = if options.merge_multiple {
            dest_abs.clone()
        } else {
            dest_abs.join(&artifact_name)
        };
        fs::create_dir_all(&target_dir)?;

        let temp_zip = NamedTempFile::new()?;
        let get_res = client.get_object_to_file(&key, temp_zip.path())?;
        let expected_sha = get_res.metadata.get(META_SHA256_KEY).map(String::as_str);
        let actual_hex = archive::extract_zip_archive(temp_zip.path(), &target_dir, expected_sha)?;

        downloaded.push(DownloadedArtifact {
            name: artifact_name,
            key,
            path: target_dir.to_string_lossy().into_owned(),
            digest: format!("sha256:{actual_hex}"),
        });
    }

    Ok(DownloadResult {
        download_path,
        artifacts: downloaded,
    })
}

fn empty_upload_result(name: &str) -> UploadResult {
    UploadResult {
        uploaded: false,
        name: name.to_string(),
        key: String::new(),
        id: String::new(),
        url: String::new(),
        digest: String::new(),
        size: 0,
        file_count: 0,
    }
}

fn absolute_dir_path(path: &Path) -> Result<PathBuf, ArtifactError> {
    if let Ok(canon) = fs::canonicalize(path) {
        return Ok(canon);
    }
    if path.is_absolute() {
        Ok(collector::normalize_path(path))
    } else {
        Ok(collector::normalize_path(
            &std::env::current_dir()?.join(path),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn validate_artifact_name_accepts_valid_and_rejects_invalid() {
        assert!(validate_artifact_name("macos-dmg").is_ok());
        assert!(validate_artifact_name("build_1.2.3+rc1").is_ok());
        assert!(validate_artifact_name("my artifact").is_ok());

        for bad in [
            "", "   ", ".", "..", "a/b", "a\\b", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b",
            "a\nb", "a\rb",
        ] {
            assert!(
                validate_artifact_name(bad).is_err(),
                "expected `{bad:?}` to be rejected"
            );
        }
    }

    #[test]
    fn validate_scope_normalizes_and_rejects_traversal() {
        assert_eq!(
            validate_scope("/fastforgedev/fastforge/12345/").unwrap(),
            "fastforgedev/fastforge/12345"
        );
        assert!(validate_scope("").is_err());
        assert!(validate_scope("/").is_err());
        assert!(validate_scope("owner/../evil").is_err());
        assert!(validate_scope("owner/./repo").is_err());
        assert!(validate_scope("owner//repo").is_err());
        assert!(validate_scope("owner\\repo").is_err());
    }

    #[test]
    fn resolve_scope_follows_precedence() {
        let mut env = HashMap::new();
        env.insert(ENV_GITHUB_REPOSITORY, "fastforgedev/fastforge");
        env.insert(ENV_GITHUB_RUN_ID, "999");

        // Fallback to GITHUB_REPOSITORY/GITHUB_RUN_ID
        let scope =
            resolve_scope_with(None, None, None, |k| env.get(k).map(|v| (*v).to_string())).unwrap();
        assert_eq!(scope, "fastforgedev/fastforge/999");

        // Explicit --repository and --run-id override env
        let scope = resolve_scope_with(None, Some("other/repo"), Some("42"), |k| {
            env.get(k).map(|v| (*v).to_string())
        })
        .unwrap();
        assert_eq!(scope, "other/repo/42");

        // FASTFORGE_ARTIFACT_SCOPE overrides repo/run_id
        env.insert(ENV_ARTIFACT_SCOPE, "custom/scope");
        let scope =
            resolve_scope_with(None, None, None, |k| env.get(k).map(|v| (*v).to_string())).unwrap();
        assert_eq!(scope, "custom/scope");

        // Explicit --scope overrides everything
        let scope = resolve_scope_with(Some("cli/scope"), None, None, |k| {
            env.get(k).map(|v| (*v).to_string())
        })
        .unwrap();
        assert_eq!(scope, "cli/scope");

        // Missing everything returns error
        assert!(resolve_scope_with(None, None, None, |_| None).is_err());
    }

    #[test]
    fn compose_keys_with_and_without_prefix() {
        assert_eq!(
            compose_artifact_key(Some("artifacts"), "owner/repo/123", "macos-dmg"),
            "artifacts/owner/repo/123/macos-dmg.zip"
        );
        assert_eq!(
            compose_artifact_key(None, "owner/repo/123", "macos-dmg"),
            "owner/repo/123/macos-dmg.zip"
        );
        assert_eq!(
            compose_scope_prefix(Some("artifacts"), "owner/repo/123"),
            "artifacts/owner/repo/123/"
        );
        assert_eq!(
            compose_scope_prefix(None, "owner/repo/123"),
            "owner/repo/123/"
        );
    }
}
