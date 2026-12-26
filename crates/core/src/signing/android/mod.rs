//! Android Keystore configuration (`key.properties`), inspection (`keytool`),
//! and artifact signing/verification (`zipalign`, `apksigner`, `jarsigner`).
//!
//! All sensitive credential payloads (keystore passwords, key passwords, and
//! Base64 keystores) are wrapped in [`crate::signing::Redacted`] /
//! [`crate::signing::SecretInput`] and passed to child tools exclusively via
//! environment variables (`-storepass:env`, `--ks-pass env:`) so secrets never
//! appear in process argument lists, logs, or error messages.

pub mod artifact;
pub mod keystore;
pub mod properties;
pub mod tools;

use std::path::PathBuf;
use thiserror::Error;

use crate::signing::SecretError;

pub use artifact::{
    AabSignatureVerification, AndroidArtifactFormat, AndroidSignOptions, AndroidSignResult,
    AndroidVerifyOptions, AndroidVerifyResult, ApkSignatureVerification, ApkSignerCert,
    SigningSchemeConfig, sign_artifact, verify_artifact,
};
pub use keystore::{
    KeystoreEntry, KeystoreFingerprints, KeystoreInfo, KeystoreInspectOptions,
    KeystoreSetupOptions, KeystoreSetupResult, clean_keystore_files, inspect_keystore,
    parse_keytool_output, setup_keystore,
};
pub use properties::{KeyProperties, escape_property_value, unescape_property_value};
pub use tools::AndroidTools;

/// Errors returned by Android keystore setup, inspection, signing, or
/// artifact verification.
///
/// None of the variants contain plaintext passwords or decoded secret bytes.
#[derive(Debug, Error)]
pub enum AndroidSigningError {
    #[error(transparent)]
    Secret(#[from] SecretError),

    #[error("required Android/JDK tool `{tool}` was not found ({hint})")]
    ToolNotFound { tool: &'static str, hint: String },

    #[error("failed to execute `{tool}`: {source}")]
    ToolSpawn {
        tool: &'static str,
        #[source]
        source: std::io::Error,
    },

    #[error("`{tool}` exited with status {code}: {message}")]
    ToolFailed {
        tool: &'static str,
        code: i32,
        message: String,
    },

    #[error("keystore file not found: `{0}`")]
    KeystoreNotFound(PathBuf),

    #[error("artifact file not found: `{0}`")]
    ArtifactNotFound(PathBuf),

    #[error("file already exists: `{0}` (pass --force to overwrite)")]
    FileExists(PathBuf),

    #[error("missing required signing credential: {0}")]
    MissingCredential(&'static str),

    #[error("cannot determine Android artifact format for `{0}` (expected .apk or .aab)")]
    UnknownArtifactFormat(PathBuf),

    #[error("key alias `{alias}` was not found in keystore (available: {available})")]
    AliasNotFound { alias: String, available: String },

    #[error(
        "key alias is required to sign an AAB, and keystore contains {count} private key entries (available: {available})"
    )]
    AmbiguousAlias { count: usize, available: String },

    #[error("keystore certificate for alias `{alias}` is expired ({valid_until})")]
    CertificateExpired { alias: String, valid_until: String },

    #[error(
        "keystore certificate for alias `{alias}` expires in {days_remaining} day(s) ({valid_until}), below the required minimum of {min_days} day(s)"
    )]
    CertificateExpiringSoon {
        alias: String,
        days_remaining: i64,
        min_days: i64,
        valid_until: String,
    },

    #[error("invalid key.properties file `{path}`: {message}")]
    InvalidKeyProperties { path: PathBuf, message: String },

    #[error("artifact signature verification failed for `{path}`: {reason}")]
    VerificationFailed { path: PathBuf, reason: String },

    #[error("I/O error for `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}
