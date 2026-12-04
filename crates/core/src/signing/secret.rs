use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tempfile::Builder;
use thiserror::Error;

use crate::path_expansion::path_expansion;

const REDACTED_PLACEHOLDER: &str = "[REDACTED]";

/// Errors returned while loading, decoding, or materializing signing secrets.
///
/// None of the variants include plaintext secret values, passwords, or raw
/// Base64 payloads so error chains remain safe to log.
#[derive(Debug, Error)]
pub enum SecretError {
    #[error("secret input is empty")]
    EmptyInput,

    #[error("environment variable `{name}` is not set or is empty")]
    EnvVarMissing { name: String },

    #[error("failed to decode base64 secret input")]
    InvalidBase64,

    #[error("secret input is not valid UTF-8")]
    InvalidUtf8,

    #[error("failed to read secret file `{path}`")]
    ReadFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to create temporary secret file")]
    CreateTempFile {
        #[source]
        source: std::io::Error,
    },

    #[error("failed to write temporary secret file")]
    WriteTempFile {
        #[source]
        source: std::io::Error,
    },

    #[error("failed to set restrictive permissions on temporary secret file")]
    SetPermissions {
        #[source]
        source: std::io::Error,
    },

    #[error("failed to persist temporary secret file handle")]
    PersistTempFile {
        #[source]
        source: std::io::Error,
    },
}

/// Wrapper for sensitive values (passwords, private keys, Base64 credentials)
/// that always redacts its contents in `Debug`, `Display`, and `Serialize`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Redacted<T = String>(T);

impl<T> Redacted<T> {
    /// Wraps a sensitive value.
    pub fn new(value: T) -> Self {
        Self(value)
    }

    /// Explicitly borrows the underlying sensitive value.
    pub fn expose(&self) -> &T {
        &self.0
    }

    /// Consumes the wrapper and returns the underlying sensitive value.
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl Redacted<String> {
    /// Explicitly borrows the underlying sensitive string slice.
    pub fn expose_str(&self) -> &str {
        self.0.as_str()
    }

    /// Returns `true` if the underlying string is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns the byte length of the underlying string.
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl Redacted<Vec<u8>> {
    /// Explicitly borrows the underlying sensitive byte slice.
    pub fn expose_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }

    /// Returns `true` if the underlying byte buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns the length of the underlying byte buffer.
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_PLACEHOLDER)
    }
}

impl<T> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_PLACEHOLDER)
    }
}

impl<T> Serialize for Redacted<T> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(REDACTED_PLACEHOLDER)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Redacted<T> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        T::deserialize(deserializer).map(Self)
    }
}

impl From<String> for Redacted<String> {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for Redacted<String> {
    fn from(value: &str) -> Self {
        Self::new(value.to_owned())
    }
}

impl From<Vec<u8>> for Redacted<Vec<u8>> {
    fn from(value: Vec<u8>) -> Self {
        Self::new(value)
    }
}

impl From<&[u8]> for Redacted<Vec<u8>> {
    fn from(value: &[u8]) -> Self {
        Self::new(value.to_vec())
    }
}

/// Unified representation of a signing credential loaded from a local file,
/// inline text, or a Base64-encoded payload (e.g. `.p12`, `.jks`, `.pfx`, `.p8`).
#[derive(Clone, PartialEq, Eq)]
pub enum SecretInput {
    /// Local filesystem path (tilde expansion is supported).
    Path(PathBuf),
    /// Raw inline UTF-8 text (e.g. PEM/PKCS8 `.p8` key contents).
    Inline(Redacted<String>),
    /// Base64-encoded binary or text payload (commonly supplied via CI env vars).
    Base64(Redacted<String>),
}

impl SecretInput {
    /// Creates a `SecretInput` referencing a local file path.
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        Self::Path(path.into())
    }

    /// Creates a `SecretInput` from inline plaintext.
    pub fn from_inline(text: impl Into<String>) -> Self {
        Self::Inline(Redacted::new(text.into()))
    }

    /// Creates a `SecretInput` from a Base64-encoded string.
    pub fn from_base64(encoded: impl Into<String>) -> Self {
        Self::Base64(Redacted::new(encoded.into()))
    }

    /// Reads a local file path from the named environment variable.
    pub fn from_env_path(var: &str) -> Result<Self, SecretError> {
        let value = read_non_empty_env(var)?;
        Ok(Self::from_path(value))
    }

    /// Reads inline secret text from the named environment variable.
    pub fn from_env_inline(var: &str) -> Result<Self, SecretError> {
        let value = read_non_empty_env(var)?;
        Ok(Self::from_inline(value))
    }

    /// Reads a Base64-encoded secret payload from the named environment variable.
    pub fn from_env_base64(var: &str) -> Result<Self, SecretError> {
        let value = read_non_empty_env(var)?;
        Ok(Self::from_base64(value))
    }

    /// Loads and decodes the secret into raw bytes wrapped in [`Redacted`].
    pub fn load_bytes(&self) -> Result<Redacted<Vec<u8>>, SecretError> {
        match self {
            Self::Path(path) => {
                let expanded = expand_path(path);
                let bytes = fs::read(&expanded).map_err(|source| SecretError::ReadFile {
                    path: expanded,
                    source,
                })?;
                if bytes.is_empty() {
                    return Err(SecretError::EmptyInput);
                }
                Ok(Redacted::new(bytes))
            }
            Self::Inline(text) => {
                let raw = text.expose_str();
                if raw.is_empty() {
                    return Err(SecretError::EmptyInput);
                }
                Ok(Redacted::new(raw.as_bytes().to_vec()))
            }
            Self::Base64(encoded) => {
                let compact: String = encoded
                    .expose_str()
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                if compact.is_empty() {
                    return Err(SecretError::EmptyInput);
                }
                let bytes = STANDARD
                    .decode(&compact)
                    .or_else(|_| STANDARD_NO_PAD.decode(&compact))
                    .map_err(|_| SecretError::InvalidBase64)?;
                if bytes.is_empty() {
                    return Err(SecretError::EmptyInput);
                }
                Ok(Redacted::new(bytes))
            }
        }
    }

    /// Loads and decodes the secret as a UTF-8 string wrapped in [`Redacted`].
    pub fn load_string(&self) -> Result<Redacted<String>, SecretError> {
        let bytes = self.load_bytes()?.into_inner();
        let text = String::from_utf8(bytes).map_err(|_| SecretError::InvalidUtf8)?;
        Ok(Redacted::new(text))
    }

    /// Materializes the secret into a [`TempSecretFile`] with restrictive
    /// permissions (`0600` on Unix) and automatic cleanup on drop.
    pub fn materialize(&self, suffix: Option<&str>) -> Result<TempSecretFile, SecretError> {
        let bytes = self.load_bytes()?;
        TempSecretFile::from_bytes(bytes.expose_bytes(), suffix)
    }
}

impl fmt::Debug for SecretInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(path) => f.debug_tuple("SecretInput::Path").field(path).finish(),
            Self::Inline(_) => f
                .debug_tuple("SecretInput::Inline")
                .field(&REDACTED_PLACEHOLDER)
                .finish(),
            Self::Base64(_) => f
                .debug_tuple("SecretInput::Base64")
                .field(&REDACTED_PLACEHOLDER)
                .finish(),
        }
    }
}

impl fmt::Display for SecretInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(path) => write!(f, "path({})", path.display()),
            Self::Inline(_) => write!(f, "inline({REDACTED_PLACEHOLDER})"),
            Self::Base64(_) => write!(f, "base64({REDACTED_PLACEHOLDER})"),
        }
    }
}

/// RAII temporary file storing sensitive credential material.
///
/// On Unix platforms the file permissions are enforced to `0600` before
/// writing any secret bytes. When dropped, the file contents are overwritten
/// with zeroes on a best-effort basis and the file is removed from disk.
pub struct TempSecretFile {
    path: PathBuf,
    len: u64,
}

impl TempSecretFile {
    /// Creates a temporary file containing `bytes` with an optional filename
    /// suffix (for example `Some(".p12")`, `Some(".jks")`, or `Some(".p8")`).
    pub fn from_bytes(bytes: &[u8], suffix: Option<&str>) -> Result<Self, SecretError> {
        let mut builder = Builder::new();
        builder.prefix("fastforge-secret-");
        if let Some(suffix) = suffix {
            builder.suffix(suffix);
        }

        let mut named = builder
            .tempfile()
            .map_err(|source| SecretError::CreateTempFile { source })?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = fs::Permissions::from_mode(0o600);
            named
                .as_file()
                .set_permissions(perms)
                .map_err(|source| SecretError::SetPermissions { source })?;
        }

        named
            .as_file_mut()
            .write_all(bytes)
            .and_then(|()| named.as_file_mut().flush())
            .map_err(|source| SecretError::WriteTempFile { source })?;

        // Close the open file descriptor while keeping the file on disk so
        // external signing tools (especially on Windows) can read it without
        // sharing violations; `Drop` handles wiping and deleting it.
        let path = named
            .into_temp_path()
            .keep()
            .map_err(|err| SecretError::PersistTempFile { source: err.error })?;

        Ok(Self {
            path,
            len: bytes.len() as u64,
        })
    }

    /// Returns the filesystem path to the temporary secret file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for TempSecretFile {
    fn as_ref(&self) -> &Path {
        self.path()
    }
}

impl fmt::Debug for TempSecretFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TempSecretFile")
            .field("path", &self.path)
            .finish()
    }
}

impl Drop for TempSecretFile {
    fn drop(&mut self) {
        if self.len > 0
            && let Ok(mut file) = OpenOptions::new().write(true).open(&self.path)
        {
            let _ = file.seek(SeekFrom::Start(0));
            let zeros = [0u8; 4096];
            let mut remaining = self.len;
            while remaining > 0 {
                let chunk = remaining.min(zeros.len() as u64) as usize;
                if file.write_all(&zeros[..chunk]).is_err() {
                    break;
                }
                remaining -= chunk as u64;
            }
            let _ = file.flush();
        }
        let _ = fs::remove_file(&self.path);
    }
}

fn read_non_empty_env(var: &str) -> Result<String, SecretError> {
    match std::env::var(var) {
        Ok(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(SecretError::EnvVarMissing {
            name: var.to_owned(),
        }),
    }
}

fn expand_path(path: &Path) -> PathBuf {
    match path.to_str() {
        Some(raw) => {
            let env: HashMap<String, String> = std::env::vars().collect();
            PathBuf::from(path_expansion(raw, &env))
        }
        None => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error;

    #[test]
    fn redacted_hides_value_in_debug_display_and_json() {
        let secret = Redacted::new("super-secret-password-123".to_string());

        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(format!("{secret}"), "[REDACTED]");
        assert_eq!(serde_json::to_string(&secret).unwrap(), "\"[REDACTED]\"");
        assert_eq!(secret.expose_str(), "super-secret-password-123");
        assert_eq!(secret.len(), "super-secret-password-123".len());
        assert!(!secret.is_empty());
        assert_eq!(secret.into_inner(), "super-secret-password-123");
    }

    #[test]
    fn redacted_deserializes_from_string() {
        let secret: Redacted<String> = serde_json::from_str("\"token-value\"").unwrap();
        assert_eq!(secret.expose_str(), "token-value");
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
    }

    #[test]
    fn secret_input_debug_and_display_redact_sensitive_variants() {
        let inline_secret =
            "-----BEGIN PRIVATE KEY-----\nTOP_SECRET_KEY\n-----END PRIVATE KEY-----";
        let base64_secret = "c3VwZXItc2VjcmV0LXAxMi1wYXlsb2Fk";

        let inline = SecretInput::from_inline(inline_secret);
        let b64 = SecretInput::from_base64(base64_secret);
        let path = SecretInput::from_path("/tmp/cert.p12");

        for rendered in [format!("{inline:?}"), format!("{inline}")] {
            assert!(!rendered.contains("TOP_SECRET_KEY"));
            assert!(rendered.contains("[REDACTED]"));
        }

        for rendered in [format!("{b64:?}"), format!("{b64}")] {
            assert!(!rendered.contains(base64_secret));
            assert!(rendered.contains("[REDACTED]"));
        }

        assert!(format!("{path:?}").contains("/tmp/cert.p12"));
        assert!(format!("{path}").contains("/tmp/cert.p12"));
    }

    #[test]
    fn secret_input_loads_base64_with_whitespace_and_no_padding() {
        let payload = b"\x30\x82\x01\x0a\x02\x82hello-p12-binary";
        let standard = STANDARD.encode(payload);
        let wrapped = format!("  {}\n{}\r\n  ", &standard[..8], &standard[8..]);

        let decoded = SecretInput::from_base64(wrapped).load_bytes().unwrap();
        assert_eq!(decoded.expose_bytes(), payload);

        let unpadded = STANDARD_NO_PAD.encode(payload);
        let decoded_unpadded = SecretInput::from_base64(unpadded).load_bytes().unwrap();
        assert_eq!(decoded_unpadded.expose_bytes(), payload);
    }

    #[test]
    fn secret_input_invalid_base64_error_does_not_leak_payload() {
        let bad_secret = "not-valid-base64-!!!-MY_SECRET_TOKEN";
        let err = SecretInput::from_base64(bad_secret)
            .load_bytes()
            .unwrap_err();

        let display = err.to_string();
        let debug = format!("{err:?}");
        assert!(!display.contains("MY_SECRET_TOKEN"));
        assert!(!debug.contains("MY_SECRET_TOKEN"));
        assert!(err.source().is_none());
    }

    #[test]
    fn secret_input_invalid_utf8_error_does_not_leak_payload() {
        let encoded = STANDARD.encode([0xff, 0xfe, b'S', b'E', b'C', b'R', b'E', b'T']);
        let err = SecretInput::from_base64(encoded).load_string().unwrap_err();

        assert!(!err.to_string().contains("SECRET"));
        assert!(!format!("{err:?}").contains("SECRET"));
    }

    #[test]
    fn secret_input_loads_inline_and_path() {
        let inline = SecretInput::from_inline("p8-key-body");
        assert_eq!(inline.load_string().unwrap().expose_str(), "p8-key-body");

        let err = SecretInput::from_inline("").load_bytes().unwrap_err();
        assert!(matches!(err, SecretError::EmptyInput));

        let temp = TempSecretFile::from_bytes(b"keystore-bytes", Some(".jks")).unwrap();
        let from_path = SecretInput::from_path(temp.path());
        assert_eq!(
            from_path.load_bytes().unwrap().expose_bytes(),
            b"keystore-bytes"
        );
    }

    #[test]
    fn secret_input_from_env_missing_reports_only_var_name() {
        let var = "FASTFORGE_TEST_MISSING_SECRET_VAR_392";
        let err = SecretInput::from_env_base64(var).unwrap_err();
        assert!(matches!(err, SecretError::EnvVarMissing { ref name } if name == var));
        assert!(err.to_string().contains(var));
    }

    #[test]
    fn temp_secret_file_enforces_permissions_and_cleans_up_on_drop() {
        let payload = b"sensitive-p12-contents";
        let path = {
            let temp = TempSecretFile::from_bytes(payload, Some(".p12")).unwrap();
            let path = temp.path().to_path_buf();

            assert!(path.exists());
            assert_eq!(path.extension().and_then(|s| s.to_str()), Some("p12"));
            assert_eq!(fs::read(&path).unwrap(), payload);

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }

            path
        };

        assert!(!path.exists(), "TempSecretFile must be deleted on drop");
    }

    #[test]
    fn secret_input_materialize_writes_decoded_bytes_and_cleans_up() {
        let raw = b"materialized-secret-data";
        let input = SecretInput::from_base64(STANDARD.encode(raw));

        let path = {
            let temp = input.materialize(Some(".p8")).unwrap();
            assert_eq!(fs::read(temp.path()).unwrap(), raw);
            assert_eq!(temp.path().extension().and_then(|s| s.to_str()), Some("p8"));
            temp.path().to_path_buf()
        };

        assert!(!path.exists());
    }
}
