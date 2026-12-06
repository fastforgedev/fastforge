pub mod apple_install;
pub mod crypto;
pub mod storage;
pub mod vault;

use apple_install::{default_profiles_dir, install_p12_certificate, install_provisioning_profile};
use fastforge_core::signing::Redacted;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use storage::SigningStorage;
use vault::{
    AssetKind, CertType, ProfileMetadata, ProfileType, VaultAsset, cert_vault_key,
    extract_profile_metadata, parse_vault_key, profile_vault_key,
};

#[derive(Debug)]
pub enum SigningError {
    Config(String),
    Crypto(crypto::CryptoError),
    Storage(String),
    Io(String),
    CommandFailed(String),
    UnsupportedPlatform(String),
    NotFound(String),
    Readonly,
}

impl fmt::Display for SigningError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(msg) => write!(f, "{msg}"),
            Self::Crypto(err) => write!(f, "{err}"),
            Self::Storage(msg) => write!(f, "{msg}"),
            Self::Io(msg) => write!(f, "{msg}"),
            Self::CommandFailed(msg) => write!(f, "{msg}"),
            Self::UnsupportedPlatform(msg) => write!(f, "{msg}"),
            Self::NotFound(key) => write!(f, "signing asset not found: {key}"),
            Self::Readonly => write!(f, "signing vault is opened in readonly mode"),
        }
    }
}

impl std::error::Error for SigningError {}

impl From<crypto::CryptoError> for SigningError {
    fn from(value: crypto::CryptoError) -> Self {
        Self::Crypto(value)
    }
}

/// Filter selecting which asset categories to sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncFilter {
    All,
    Profile(ProfileType),
}

/// Options for syncing (pulling, decrypting, and installing/exporting) Apple signing assets.
#[derive(Debug, Clone)]
pub struct SyncOptions {
    pub passphrase: Redacted<String>,
    pub p12_password: Option<Redacted<String>>,
    pub filter: SyncFilter,
    pub keychain: Option<PathBuf>,
    pub profiles_dir: Option<PathBuf>,
    /// If set, decrypted assets are written under this directory instead of being
    /// installed into macOS Keychain / Provisioning Profiles.
    pub output_dir: Option<PathBuf>,
    pub dry_run: bool,
}

/// Result of syncing one asset.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncedAsset {
    pub key: String,
    pub kind: AssetKind,
    pub category: String,
    pub filename: String,
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_meta: Option<ProfileMetadata>,
}

/// Summary report returned by [`sync`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncReport {
    pub dry_run: bool,
    pub assets: Vec<SyncedAsset>,
}

/// Lists Apple signing assets stored in `storage`. When `inspect` is true, profiles
/// are decrypted in memory using `passphrase` to extract non-sensitive metadata.
pub fn list_assets(
    storage: &dyn SigningStorage,
    passphrase: Option<&Redacted<String>>,
    inspect: bool,
) -> Result<Vec<VaultAsset>, SigningError> {
    let keys = storage.list("")?;
    let mut assets = Vec::new();
    for key in keys {
        let Some(mut asset) = parse_vault_key(&key) else {
            continue;
        };
        if inspect
            && asset.kind == AssetKind::Profile
            && let Some(pass) = passphrase
        {
            let encrypted = storage.get(&asset.key)?;
            let plain = crypto::decrypt(&encrypted, pass)?;
            asset.profile_meta = extract_profile_metadata(&plain);
        }
        assets.push(asset);
    }
    Ok(assets)
}

/// Encrypts and pushes a local `.p12` certificate into `storage`.
pub fn push_certificate(
    storage: &dyn SigningStorage,
    cert_path: &Path,
    cert_type: CertType,
    custom_name: Option<&str>,
    passphrase: &Redacted<String>,
    commit_message: Option<&str>,
) -> Result<String, SigningError> {
    let plain = std::fs::read(cert_path).map_err(|e| {
        SigningError::Io(format!(
            "failed to read certificate {}: {e}",
            cert_path.display()
        ))
    })?;
    let stem = custom_name
        .map(ToString::to_string)
        .or_else(|| {
            cert_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
        })
        .ok_or_else(|| SigningError::Config("unable to determine certificate filename".into()))?;

    let key = cert_vault_key(cert_type, &stem);
    let encrypted = crypto::encrypt(&plain, passphrase)?;
    storage.put(&key, &encrypted)?;
    let msg = commit_message
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("chore(signing): update {key}"));
    storage.commit(&msg)?;
    Ok(key)
}

/// Encrypts and pushes a local `.mobileprovision` / `.provisionprofile` into `storage`.
/// If `profile_type` is `None`, attempts to infer it from the profile's embedded plist.
pub fn push_profile(
    storage: &dyn SigningStorage,
    profile_path: &Path,
    profile_type: Option<ProfileType>,
    custom_name: Option<&str>,
    passphrase: &Redacted<String>,
    commit_message: Option<&str>,
) -> Result<(String, Option<ProfileMetadata>), SigningError> {
    let plain = std::fs::read(profile_path).map_err(|e| {
        SigningError::Io(format!(
            "failed to read profile {}: {e}",
            profile_path.display()
        ))
    })?;
    let meta = extract_profile_metadata(&plain);

    let resolved_type = match profile_type {
        Some(t) => t,
        None => meta
            .as_ref()
            .and_then(|m| m.distribution_type.as_deref())
            .and_then(|s| s.parse::<ProfileType>().ok())
            .ok_or_else(|| {
                SigningError::Config(
                    "could not infer profile type from plist; pass --profile-type explicitly"
                        .into(),
                )
            })?,
    };

    let ext = profile_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mobileprovision");
    let stem = custom_name
        .map(ToString::to_string)
        .or_else(|| {
            profile_path
                .file_stem()
                .map(|n| n.to_string_lossy().to_string())
        })
        .ok_or_else(|| SigningError::Config("unable to determine profile filename".into()))?;

    let key = profile_vault_key(resolved_type, &stem, ext);
    let encrypted = crypto::encrypt(&plain, passphrase)?;
    storage.put(&key, &encrypted)?;
    let msg = commit_message
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("chore(signing): update {key}"));
    storage.commit(&msg)?;
    Ok((key, meta))
}

/// Deletes an encrypted asset by vault key from `storage`.
pub fn delete_asset(
    storage: &dyn SigningStorage,
    key: &str,
    commit_message: Option<&str>,
) -> Result<(), SigningError> {
    storage.delete(key)?;
    let msg = commit_message
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("chore(signing): delete {key}"));
    storage.commit(&msg)?;
    Ok(())
}

/// Pulls, decrypts, and installs (or exports to `output_dir`) matching Apple signing assets.
pub fn sync(
    storage: &dyn SigningStorage,
    options: &SyncOptions,
) -> Result<SyncReport, SigningError> {
    let all_assets = list_assets(storage, None, false)?;
    let matched: Vec<VaultAsset> = all_assets
        .into_iter()
        .filter(|asset| matches_filter(asset, options.filter))
        .collect();

    let mut synced = Vec::new();
    for asset in matched {
        if options.dry_run {
            synced.push(SyncedAsset {
                key: asset.key,
                kind: asset.kind,
                category: asset.category,
                filename: asset.filename,
                action: "would-sync".to_string(),
                destination: None,
                profile_meta: None,
            });
            continue;
        }

        let encrypted = storage.get(&asset.key)?;
        let plaintext = crypto::decrypt(&encrypted, &options.passphrase)?;

        if let Some(ref output_dir) = options.output_dir {
            let sub = match asset.kind {
                AssetKind::Certificate => "certs",
                AssetKind::Profile => "profiles",
            };
            let dest_dir = output_dir.join(sub).join(&asset.category);
            std::fs::create_dir_all(&dest_dir).map_err(|e| {
                SigningError::Io(format!(
                    "failed to create output directory {}: {e}",
                    dest_dir.display()
                ))
            })?;
            let dest = dest_dir.join(&asset.filename);
            std::fs::write(&dest, &plaintext).map_err(|e| {
                SigningError::Io(format!("failed to write {}: {e}", dest.display()))
            })?;
            let meta = if asset.kind == AssetKind::Profile {
                extract_profile_metadata(&plaintext)
            } else {
                None
            };
            synced.push(SyncedAsset {
                key: asset.key,
                kind: asset.kind,
                category: asset.category,
                filename: asset.filename,
                action: "exported".to_string(),
                destination: Some(dest.display().to_string()),
                profile_meta: meta,
            });
            continue;
        }

        match asset.kind {
            AssetKind::Certificate => {
                if asset.filename.ends_with(".p12") {
                    install_p12_certificate(
                        &plaintext,
                        options.p12_password.as_ref(),
                        options.keychain.as_deref(),
                    )?;
                    synced.push(SyncedAsset {
                        key: asset.key,
                        kind: asset.kind,
                        category: asset.category,
                        filename: asset.filename,
                        action: "imported-keychain".to_string(),
                        destination: options
                            .keychain
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .or_else(|| Some("default-keychain".to_string())),
                        profile_meta: None,
                    });
                }
            }
            AssetKind::Profile => {
                let profiles_dir = match &options.profiles_dir {
                    Some(dir) => dir.clone(),
                    None => default_profiles_dir()?,
                };
                let (dest, meta) =
                    install_provisioning_profile(&plaintext, &asset.filename, &profiles_dir)?;
                synced.push(SyncedAsset {
                    key: asset.key,
                    kind: asset.kind,
                    category: asset.category,
                    filename: asset.filename,
                    action: "installed-profile".to_string(),
                    destination: Some(dest.display().to_string()),
                    profile_meta: meta,
                });
            }
        }
    }

    Ok(SyncReport {
        dry_run: options.dry_run,
        assets: synced,
    })
}

fn matches_filter(asset: &VaultAsset, filter: SyncFilter) -> bool {
    match filter {
        SyncFilter::All => true,
        SyncFilter::Profile(profile_type) => match asset.kind {
            AssetKind::Profile => asset.category == profile_type.as_str(),
            AssetKind::Certificate => asset.category == profile_type.cert_type().as_str(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use storage::git::{GitStorage, GitStorageConfig};

    fn fake_profile_bytes(uuid: &str, name: &str) -> Vec<u8> {
        format!(
            r#"FAKECMS<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Name</key><string>{name}</string>
    <key>UUID</key><string>{uuid}</string>
    <key>TeamIdentifier</key><array><string>TEAM123456</string></array>
    <key>TeamName</key><string>Example Corp</string>
</dict>
</plist>TRAILER"#
        )
        .into_bytes()
    }

    #[test]
    fn git_vault_end_to_end_push_list_sync_delete() {
        let bare = tempfile::tempdir().unwrap();
        let init_status = Command::new("git")
            .args(["init", "--bare"])
            .current_dir(bare.path())
            .status()
            .expect("git must be installed");
        assert!(init_status.success());

        let repo_url = bare.path().display().to_string();
        let passphrase = Redacted::new("team-vault-secret".to_string());

        // Prepare fake local .p12 and .mobileprovision files.
        let src = tempfile::tempdir().unwrap();
        let cert_file = src.path().join("dist.p12");
        let prof_file = src.path().join("com.example.app.mobileprovision");
        std::fs::write(&cert_file, b"FAKE-P12-BYTES").unwrap();
        let profile_bytes = fake_profile_bytes("11111111-2222-3333-4444-555555555555", "AppStore");
        std::fs::write(&prof_file, &profile_bytes).unwrap();

        // 1. Push cert and profile to the bare Git vault.
        let writer = GitStorage::open(GitStorageConfig {
            url: repo_url.clone(),
            branch: "main".into(),
            readonly: false,
        })
        .unwrap();

        let cert_key = push_certificate(
            &writer,
            &cert_file,
            CertType::Distribution,
            None,
            &passphrase,
            None,
        )
        .unwrap();
        assert_eq!(cert_key, "certs/distribution/dist.p12.enc");

        let (prof_key, meta) = push_profile(
            &writer,
            &prof_file,
            None, // inferred as appstore from fake plist (no ProvisionedDevices)
            None,
            &passphrase,
            None,
        )
        .unwrap();
        assert_eq!(
            prof_key,
            "profiles/appstore/com.example.app.mobileprovision.enc"
        );
        assert_eq!(
            meta.as_ref().and_then(|m| m.uuid.as_deref()),
            Some("11111111-2222-3333-4444-555555555555")
        );

        // 2. Open a fresh readonly clone and list + inspect.
        let reader = GitStorage::open(GitStorageConfig {
            url: repo_url.clone(),
            branch: "main".into(),
            readonly: true,
        })
        .unwrap();

        let listed = list_assets(&reader, Some(&passphrase), true).unwrap();
        assert_eq!(listed.len(), 2);
        let prof_asset = listed
            .iter()
            .find(|a| a.kind == AssetKind::Profile)
            .expect("profile asset");
        assert_eq!(
            prof_asset
                .profile_meta
                .as_ref()
                .and_then(|m| m.name.as_deref()),
            Some("AppStore")
        );

        // 3. Sync to --output-dir and verify decrypted bytes match originals.
        let export_dir = tempfile::tempdir().unwrap();
        let report = sync(
            &reader,
            &SyncOptions {
                passphrase: passphrase.clone(),
                p12_password: None,
                filter: SyncFilter::Profile(ProfileType::Appstore),
                keychain: None,
                profiles_dir: None,
                output_dir: Some(export_dir.path().to_path_buf()),
                dry_run: false,
            },
        )
        .unwrap();
        assert_eq!(report.assets.len(), 2);
        assert_eq!(
            std::fs::read(export_dir.path().join("certs/distribution/dist.p12")).unwrap(),
            b"FAKE-P12-BYTES"
        );
        assert_eq!(
            std::fs::read(
                export_dir
                    .path()
                    .join("profiles/appstore/com.example.app.mobileprovision")
            )
            .unwrap(),
            profile_bytes
        );

        // 4. Delete an asset from a writable clone and confirm removal.
        let deleter = GitStorage::open(GitStorageConfig {
            url: repo_url.clone(),
            branch: "main".into(),
            readonly: false,
        })
        .unwrap();
        delete_asset(&deleter, &cert_key, None).unwrap();

        let verify = GitStorage::open(GitStorageConfig {
            url: repo_url,
            branch: "main".into(),
            readonly: true,
        })
        .unwrap();
        let remaining = list_assets(&verify, None, false).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].key, prof_key);
    }
}
