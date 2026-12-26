use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Process-wide toggle indicating whether structured JSON output mode is active.
///
/// When enabled, internal builders, packagers, publishers, and hook runners
/// route human-readable logs and child-process stdout to `stderr` so `stdout`
/// contains only valid JSON.
static JSON_OUTPUT_ENABLED: AtomicBool = AtomicBool::new(false);

/// Returns `true` when structured JSON output mode is currently enabled.
pub fn is_json_output_enabled() -> bool {
    JSON_OUTPUT_ENABLED.load(Ordering::Relaxed)
}

/// Enables or disables structured JSON output mode for the current process.
pub fn set_json_output_enabled(enabled: bool) {
    JSON_OUTPUT_ENABLED.store(enabled, Ordering::Relaxed);
}

/// Output format supported by top-level CLI commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CliOutputFormat {
    #[default]
    Text,
    Json,
}

/// Structured artifact metadata emitted in [`CliJsonResponse::artifacts`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliArtifact {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

impl CliArtifact {
    /// Computes size and SHA-256 digest for a packaged file or bundle directory.
    ///
    /// For regular files, `size` is the byte length and `sha256` is the
    /// lowercase hex SHA-256 digest of the file contents. For directories
    /// (such as macOS `.app` bundles or `direct` outputs), files are hashed in
    /// deterministic sorted relative-path order and `size` is the sum of file
    /// sizes.
    pub fn from_path(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let meta = fs::metadata(path)?;
        let (size, sha256) = if meta.is_dir() {
            hash_directory(path)?
        } else {
            hash_file(path)?
        };
        Ok(Self {
            path: path.to_string_lossy().to_string(),
            size,
            sha256,
        })
    }

    /// Best-effort variant of [`Self::from_path`] that falls back to zero size
    /// and an empty digest if the path cannot be inspected.
    pub fn from_path_lossy(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        Self::from_path(path).unwrap_or_else(|_| Self {
            path: path.to_string_lossy().to_string(),
            size: 0,
            sha256: String::new(),
        })
    }
}

/// Structured publish result emitted in [`CliJsonResponse::published`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliPublished {
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub message: String,
}

impl CliPublished {
    /// Creates a publish entry and automatically extracts an HTTP(S) URL from
    /// `message` when present.
    pub fn new(target: impl Into<String>, message: impl Into<String>) -> Self {
        let message = message.into();
        let url = extract_http_url(&message);
        Self {
            target: target.into(),
            url,
            message,
        }
    }
}

/// Structured error payload emitted in [`CliJsonResponse::error`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl CliError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
}

/// Unified JSON envelope returned by `fastforge build`, `package`, `publish`,
/// and `workflow` when `--json` or `--output-format json` is enabled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliJsonResponse {
    pub ok: bool,
    pub command: String,
    pub duration_ms: u64,
    pub artifacts: Vec<CliArtifact>,
    pub published: Vec<CliPublished>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<CliError>,
}

impl CliJsonResponse {
    pub fn success(command: impl Into<String>, duration_ms: u64) -> Self {
        Self {
            ok: true,
            command: command.into(),
            duration_ms,
            artifacts: Vec::new(),
            published: Vec::new(),
            data: None,
            error: None,
        }
    }

    pub fn failure(
        command: impl Into<String>,
        duration_ms: u64,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            ok: false,
            command: command.into(),
            duration_ms,
            artifacts: Vec::new(),
            published: Vec::new(),
            data: None,
            error: Some(CliError::new(code, message)),
        }
    }

    pub fn with_artifacts(mut self, artifacts: Vec<CliArtifact>) -> Self {
        self.artifacts = artifacts;
        self
    }

    pub fn with_published(mut self, published: Vec<CliPublished>) -> Self {
        self.published = published;
        self
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    pub fn with_error(mut self, error: CliError) -> Self {
        self.ok = false;
        self.error = Some(error);
        self
    }

    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

fn hash_file(path: &Path) -> io::Result<(u64, String)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        total += read as u64;
    }
    Ok((total, hex_lower(&hasher.finalize())))
}

fn hash_directory(root: &Path) -> io::Result<(u64, String)> {
    let mut files = Vec::new();
    collect_files(root, root, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut buf = [0u8; 64 * 1024];
    for (rel, full_path) in files {
        hasher.update(rel.as_bytes());
        hasher.update([0u8]);
        let mut file = File::open(&full_path)?;
        loop {
            let read = file.read(&mut buf)?;
            if read == 0 {
                break;
            }
            hasher.update(&buf[..read]);
            total += read as u64;
        }
    }
    Ok((total, hex_lower(&hasher.finalize())))
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_files(root, &path, out)?;
        } else if file_type.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
    Ok(())
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn extract_http_url(message: &str) -> Option<String> {
    let trimmed = message.trim();
    if (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
        && !trimmed.contains(char::is_whitespace)
    {
        return Some(trimmed.to_string());
    }
    for token in trimmed.split_whitespace() {
        let candidate =
            token.trim_matches(|c| matches!(c, '(' | ')' | '[' | ']' | ',' | ';' | '"'));
        if candidate.starts_with("https://") || candidate.starts_with("http://") {
            return Some(candidate.trim_end_matches('.').to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cli_artifact_computes_size_and_sha256_for_file() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("demo.zip");
        fs::write(&file_path, b"hello fastforge").unwrap();

        let artifact = CliArtifact::from_path(&file_path).unwrap();
        assert_eq!(artifact.path, file_path.to_string_lossy());
        assert_eq!(artifact.size, 15);
        assert_eq!(artifact.sha256.len(), 64);
        // SHA-256("hello fastforge")
        let mut expected = Sha256::new();
        expected.update(b"hello fastforge");
        assert_eq!(artifact.sha256, hex_lower(&expected.finalize()));
    }

    #[test]
    fn cli_artifact_computes_deterministic_digest_for_directory() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("a.txt"), b"abc").unwrap();
        fs::write(dir.path().join("sub/b.txt"), b"12345").unwrap();

        let first = CliArtifact::from_path(dir.path()).unwrap();
        let second = CliArtifact::from_path(dir.path()).unwrap();
        assert_eq!(first.size, 8);
        assert_eq!(first.sha256.len(), 64);
        assert_eq!(first.sha256, second.sha256);
    }

    #[test]
    fn cli_published_extracts_http_urls() {
        let direct = CliPublished::new("github", "https://github.com/org/repo/releases/tag/v1");
        assert_eq!(
            direct.url.as_deref(),
            Some("https://github.com/org/repo/releases/tag/v1")
        );

        let embedded = CliPublished::new("s3", "Uploaded to https://cdn.example.com/app.zip.");
        assert_eq!(
            embedded.url.as_deref(),
            Some("https://cdn.example.com/app.zip")
        );

        let plain = CliPublished::new("appstore", "Uploaded build 42");
        assert_eq!(plain.url, None);
    }

    #[test]
    fn cli_json_response_serializes_expected_camel_case_schema() {
        let resp = CliJsonResponse::success("package", 1234)
            .with_artifacts(vec![CliArtifact {
                path: "dist/app.zip".to_string(),
                size: 1024,
                sha256: "a".repeat(64),
            }])
            .with_published(vec![CliPublished::new(
                "github",
                "https://github.com/o/r/releases/1",
            )])
            .with_data(json!({ "platform": "linux" }));

        let parsed: Value = serde_json::from_str(&resp.to_json_pretty().unwrap()).unwrap();
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["command"], "package");
        assert_eq!(parsed["durationMs"], 1234);
        assert_eq!(parsed["artifacts"][0]["path"], "dist/app.zip");
        assert_eq!(parsed["artifacts"][0]["size"], 1024);
        assert_eq!(parsed["published"][0]["target"], "github");
        assert_eq!(
            parsed["published"][0]["url"],
            "https://github.com/o/r/releases/1"
        );
        assert_eq!(parsed["data"]["platform"], "linux");
        assert!(parsed.get("error").is_none());
    }

    #[test]
    fn cli_json_response_failure_contains_error_object() {
        let resp = CliJsonResponse::failure("publish", 42, "publish_failed", "missing token");
        let parsed: Value = serde_json::from_str(&resp.to_json_pretty().unwrap()).unwrap();
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["command"], "publish");
        assert_eq!(parsed["durationMs"], 42);
        assert_eq!(parsed["artifacts"], json!([]));
        assert_eq!(parsed["published"], json!([]));
        assert_eq!(parsed["error"]["code"], "publish_failed");
        assert_eq!(parsed["error"]["message"], "missing token");
    }
}
