//! Cross-platform generic `latest.json` update manifest generator with
//! SHA-256 checksums, file sizes, optional Ed25519 signatures, and incremental
//! multi-platform merging.

use crate::publisher::feed::sparkle::sign_ed25519_bytes;
use crate::publisher::feed::{sha256_and_size, validate_http_url};
use chrono::Utc;
use fastforge_core::PublishError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlatformRelease {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LatestManifest {
    pub version: String,
    pub pub_date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_notes_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    pub platforms: BTreeMap<String, PlatformRelease>,
}

#[derive(Debug, Clone)]
pub struct PlatformArtifactInput {
    /// Platform key, e.g. `darwin-aarch64`, `darwin-x86_64`, `windows-x86_64`, `linux-x86_64`.
    pub platform: String,
    pub artifact_path: PathBuf,
    pub download_url: String,
}

#[derive(Debug, Clone)]
pub struct LatestJsonOptions {
    pub version: String,
    pub pub_date: Option<String>,
    pub notes: Option<String>,
    pub release_notes_url: Option<String>,
    pub channel: Option<String>,
    pub artifacts: Vec<PlatformArtifactInput>,
    /// Optional Ed25519 private key to compute a `signature` per artifact.
    pub ed_private_key: Option<String>,
    /// Existing `latest.json` content to merge platform entries from (when `version` matches).
    pub existing_json: Option<String>,
}

/// Generates (or incrementally merges) a cross-platform `latest.json` document.
pub fn generate_latest_json(options: &LatestJsonOptions) -> Result<String, PublishError> {
    if options.version.trim().is_empty() {
        return Err(PublishError::General(
            "Manifest `version` cannot be empty.".to_string(),
        ));
    }
    if options.artifacts.is_empty() {
        return Err(PublishError::General(
            "At least one artifact must be provided to generate `latest.json`.".to_string(),
        ));
    }
    if let Some(ref url) = options.release_notes_url {
        validate_http_url("release-notes-url", url)?;
    }

    let mut existing_matching: Option<LatestManifest> = None;
    if let Some(ref raw) = options.existing_json {
        let parsed: LatestManifest = serde_json::from_str(raw).map_err(|e| {
            PublishError::General(format!("Failed to parse existing latest.json: {e}"))
        })?;
        if parsed.version == options.version.trim() {
            existing_matching = Some(parsed);
        }
    }

    let mut platforms = existing_matching
        .as_ref()
        .map(|m| m.platforms.clone())
        .unwrap_or_default();

    for input in &options.artifacts {
        let key = input.platform.trim();
        if key.is_empty() {
            return Err(PublishError::General(
                "Platform key cannot be empty.".to_string(),
            ));
        }
        validate_http_url(&format!("download-url ({key})"), &input.download_url)?;
        let (sha256, size) = sha256_and_size(&input.artifact_path)?;
        let signature = match &options.ed_private_key {
            Some(pk) => {
                let bytes = std::fs::read(&input.artifact_path)?;
                Some(sign_ed25519_bytes(&bytes, pk)?.0)
            }
            None => None,
        };
        platforms.insert(
            key.to_string(),
            PlatformRelease {
                url: input.download_url.trim().to_string(),
                sha256,
                size,
                signature,
            },
        );
    }

    let manifest = LatestManifest {
        version: options.version.trim().to_string(),
        pub_date: options
            .pub_date
            .clone()
            .or_else(|| existing_matching.as_ref().map(|m| m.pub_date.clone()))
            .unwrap_or_else(|| Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        notes: options
            .notes
            .clone()
            .or_else(|| existing_matching.as_ref().and_then(|m| m.notes.clone())),
        release_notes_url: options.release_notes_url.clone().or_else(|| {
            existing_matching
                .as_ref()
                .and_then(|m| m.release_notes_url.clone())
        }),
        channel: options
            .channel
            .clone()
            .or_else(|| existing_matching.as_ref().and_then(|m| m.channel.clone())),
        platforms,
    };

    let rendered = serde_json::to_string_pretty(&manifest)
        .map_err(|e| PublishError::General(format!("Failed to serialize latest.json: {e}")))?;
    Ok(rendered + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::publisher::feed::sparkle::{generate_sparkle_keypair, verify_ed25519_bytes};
    use tempfile::tempdir;

    #[test]
    fn generates_and_incrementally_merges_latest_json_across_platforms() {
        let dir = tempdir().unwrap();
        let mac = dir.path().join("MyApp-arm64.dmg");
        let win = dir.path().join("MyApp-x64.exe");
        std::fs::write(&mac, b"macos dmg").unwrap();
        std::fs::write(&win, b"windows exe").unwrap();
        let kp = generate_sparkle_keypair().unwrap();

        let first = generate_latest_json(&LatestJsonOptions {
            version: "1.2.3".to_string(),
            pub_date: Some("2026-12-26T12:00:00Z".to_string()),
            notes: Some("Initial 1.2.3 release".to_string()),
            release_notes_url: Some("https://github.com/acme/app/releases/tag/v1.2.3".to_string()),
            channel: Some("stable".to_string()),
            artifacts: vec![PlatformArtifactInput {
                platform: "darwin-aarch64".to_string(),
                artifact_path: mac,
                download_url: "https://example.com/MyApp-arm64.dmg".to_string(),
            }],
            ed_private_key: Some(kp.private_key_base64.clone()),
            existing_json: None,
        })
        .unwrap();

        // Merge Windows artifact for the same version 1.2.3.
        let merged = generate_latest_json(&LatestJsonOptions {
            version: "1.2.3".to_string(),
            pub_date: None,
            notes: None,
            release_notes_url: None,
            channel: None,
            artifacts: vec![PlatformArtifactInput {
                platform: "windows-x86_64".to_string(),
                artifact_path: win,
                download_url: "https://example.com/MyApp-x64.exe".to_string(),
            }],
            ed_private_key: Some(kp.private_key_base64),
            existing_json: Some(first),
        })
        .unwrap();

        let parsed: LatestManifest = serde_json::from_str(&merged).unwrap();
        assert_eq!(parsed.version, "1.2.3");
        assert_eq!(parsed.notes.as_deref(), Some("Initial 1.2.3 release"));
        assert_eq!(parsed.platforms.len(), 2);
        assert_eq!(parsed.platforms["darwin-aarch64"].size, 9);
        assert_eq!(parsed.platforms["windows-x86_64"].size, 11);
        verify_ed25519_bytes(
            b"windows exe",
            parsed.platforms["windows-x86_64"]
                .signature
                .as_deref()
                .unwrap(),
            &kp.public_key_base64,
        )
        .unwrap();

        // New version starts a fresh platforms map.
        let next_file = dir.path().join("MyApp-1.3.0.AppImage");
        std::fs::write(&next_file, b"linux appimage").unwrap();
        let v13 = generate_latest_json(&LatestJsonOptions {
            version: "1.3.0".to_string(),
            pub_date: Some("2026-12-27T00:00:00Z".to_string()),
            notes: Some("1.3.0".to_string()),
            release_notes_url: None,
            channel: None,
            artifacts: vec![PlatformArtifactInput {
                platform: "linux-x86_64".to_string(),
                artifact_path: next_file,
                download_url: "https://example.com/MyApp-1.3.0.AppImage".to_string(),
            }],
            ed_private_key: None,
            existing_json: Some(merged),
        })
        .unwrap();
        let parsed13: LatestManifest = serde_json::from_str(&v13).unwrap();
        assert_eq!(parsed13.version, "1.3.0");
        assert_eq!(parsed13.platforms.len(), 1);
        assert!(parsed13.platforms.contains_key("linux-x86_64"));
    }
}
