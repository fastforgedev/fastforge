//! Desktop auto-update manifest generation:
//! - Sparkle 2 `appcast.xml` (with pure-Rust Ed25519/EdDSA signing and history merge)
//! - Windows MSIX `.appinstaller` (reusing `AppxManifest` metadata)
//! - Cross-platform generic `latest.json` (with multi-platform incremental merge)

pub mod appinstaller;
pub mod latest_json;
pub mod sparkle;

pub use appinstaller::{AppInstallerOptions, UpdateSettings, generate_appinstaller};
pub use latest_json::{
    LatestJsonOptions, LatestManifest, PlatformArtifactInput, PlatformRelease, generate_latest_json,
};
pub use sparkle::{
    SparkleAppcastOptions, SparkleKeypair, generate_sparkle_appcast, generate_sparkle_keypair,
    sign_ed25519_bytes, verify_ed25519_bytes,
};

use fastforge_core::PublishError;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::path::Path;

pub(crate) fn sha256_and_size(path: &Path) -> Result<(String, u64), PublishError> {
    if !path.is_file() {
        return Err(PublishError::General(format!(
            "Artifact file does not exist: {}",
            path.display()
        )));
    }
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok((hex::encode(hasher.finalize()), size))
}

pub(crate) fn validate_http_url(field: &str, url: &str) -> Result<(), PublishError> {
    let trimmed = url.trim();
    let ok_scheme = trimmed.starts_with("https://") || trimmed.starts_with("http://");
    let min_len = if trimmed.starts_with("https://") {
        8
    } else {
        7
    };
    if !ok_scheme || trimmed.len() <= min_len || trimmed.chars().any(char::is_whitespace) {
        return Err(PublishError::General(format!(
            "Invalid `{field}` URL `{url}`: expected an `https://` or `http://` URL without whitespace."
        )));
    }
    Ok(())
}
