use anyhow::{Result, anyhow};
use clap::{Args, Subcommand, ValueEnum};
use fastforge_core::signing::Redacted;
use fastforge_engine::signing::storage::SigningStorage;
use fastforge_engine::signing::storage::git::{GitStorage, GitStorageConfig};
use fastforge_engine::signing::storage::s3::{S3Storage, S3StorageConfig};
use fastforge_engine::signing::vault::{CertType, ProfileType};
use fastforge_engine::signing::{
    self, SyncFilter, SyncOptions, delete_asset, list_assets, push_certificate, push_profile,
};
use std::path::PathBuf;
use std::str::FromStr;

use crate::config::{Config, VaultConfig};

const ENV_VAULT_PASSPHRASE: &str = "FASTFORGE_VAULT_PASSPHRASE";
const ENV_P12_PASSWORD: &str = "FASTFORGE_P12_PASSWORD";

#[derive(Args, Debug)]
pub struct VaultArgs {
    #[command(subcommand)]
    pub command: VaultCommands,
}

#[derive(Subcommand, Debug)]
pub enum VaultCommands {
    /// Pull, decrypt, and install (or export) Apple signing assets from a Git or S3 vault.
    Sync(VaultSyncArgs),
    /// Encrypt and push a local Apple .p12 certificate or provisioning profile to the vault.
    Push(VaultPushArgs),
    /// List encrypted Apple signing assets stored in the vault.
    List(VaultListArgs),
    /// Delete an encrypted signing asset from the vault.
    Delete(VaultDeleteArgs),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum StorageKind {
    Git,
    S3,
}

/// Shared storage & encryption flags for all `fastforge vault` subcommands.
#[derive(Args, Debug, Clone)]
pub struct VaultStorageArgs {
    /// Storage backend (`git` or `s3`). Defaults to `.fastforge/config.yaml` or inferred from URL/bucket.
    #[arg(long = "storage", value_enum)]
    pub storage: Option<StorageKind>,
    /// Git repository URL for `git` storage (e.g. git@github.com:org/apple-certs.git).
    #[arg(long = "git-url")]
    pub git_url: Option<String>,
    /// Git branch for `git` storage (default: main).
    #[arg(long = "git-branch")]
    pub git_branch: Option<String>,
    /// S3 bucket name for `s3` storage (env: S3_BUCKET).
    #[arg(long = "s3-bucket")]
    pub s3_bucket: Option<String>,
    /// S3 region for `s3` storage (env: S3_REGION / AWS_REGION, default: us-east-1).
    #[arg(long = "s3-region")]
    pub s3_region: Option<String>,
    /// Custom S3-compatible endpoint URL (Cloudflare R2, MinIO, OSS, etc.; env: S3_ENDPOINT).
    #[arg(long = "s3-endpoint")]
    pub s3_endpoint: Option<String>,
    /// Key prefix inside the S3 bucket (env: S3_KEY_PREFIX).
    #[arg(long = "s3-prefix")]
    pub s3_prefix: Option<String>,
    /// Use path-style S3 URLs (env: S3_FORCE_PATH_STYLE).
    #[arg(long = "s3-force-path-style", default_value_t = false)]
    pub s3_force_path_style: bool,
    /// Passphrase used to encrypt/decrypt vault assets (env: FASTFORGE_VAULT_PASSPHRASE).
    #[arg(long = "passphrase")]
    pub passphrase: Option<String>,
}

#[derive(Args, Debug)]
pub struct VaultSyncArgs {
    #[command(flatten)]
    pub vault: VaultStorageArgs,
    /// Filter by profile/distribution type (`all`, `development`, `adhoc`, `appstore`, `enterprise`, `developer_id`).
    #[arg(short = 't', long = "type", default_value = "all")]
    pub sync_type: String,
    /// Password used when importing `.p12` certificates into Keychain (env: FASTFORGE_P12_PASSWORD).
    #[arg(long = "p12-password")]
    pub p12_password: Option<String>,
    /// Target macOS Keychain path (defaults to the user's default keychain).
    #[arg(long = "keychain")]
    pub keychain: Option<PathBuf>,
    /// Override provisioning profile installation directory (defaults to ~/Library/MobileDevice/Provisioning Profiles).
    #[arg(long = "profiles-dir")]
    pub profiles_dir: Option<PathBuf>,
    /// Export decrypted assets to a local directory instead of installing into macOS Keychain / Provisioning Profiles.
    #[arg(short = 'o', long = "output-dir")]
    pub output_dir: Option<PathBuf>,
    /// Open vault in readonly mode (prevents any remote modifications).
    #[arg(long = "readonly", default_value_t = true)]
    pub readonly: bool,
    /// List assets that would be synced without decrypting or installing them.
    #[arg(long = "dry-run", default_value_t = false)]
    pub dry_run: bool,
    /// Output JSON summary.
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct VaultPushArgs {
    #[command(flatten)]
    pub vault: VaultStorageArgs,
    /// Local `.p12` certificate file to encrypt and upload.
    #[arg(long = "cert")]
    pub cert: Option<PathBuf>,
    /// Certificate category (`development`, `distribution`, `developer_id`). Required when `--cert` is set.
    #[arg(long = "cert-type")]
    pub cert_type: Option<String>,
    /// Local `.mobileprovision` or `.provisionprofile` file to encrypt and upload.
    #[arg(long = "profile")]
    pub profile: Option<PathBuf>,
    /// Profile category (`development`, `adhoc`, `appstore`, `enterprise`, `developer_id`). Inferred from plist if omitted.
    #[arg(long = "profile-type")]
    pub profile_type: Option<String>,
    /// Optional custom asset name in the vault (defaults to the local filename).
    #[arg(long = "name")]
    pub name: Option<String>,
    /// Optional Git commit message.
    #[arg(short = 'm', long = "message")]
    pub message: Option<String>,
}

#[derive(Args, Debug)]
pub struct VaultListArgs {
    #[command(flatten)]
    pub vault: VaultStorageArgs,
    /// Decrypt provisioning profiles in memory to display Name, UUID, Team ID, and expiration date.
    #[arg(long = "inspect", default_value_t = false)]
    pub inspect: bool,
    /// Output JSON.
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct VaultDeleteArgs {
    /// Vault key to delete (e.g. `certs/distribution/team.p12.enc`).
    pub key: String,
    #[command(flatten)]
    pub vault: VaultStorageArgs,
    /// Optional Git commit message.
    #[arg(short = 'm', long = "message")]
    pub message: Option<String>,
}

pub async fn execute(args: &VaultArgs) -> Result<()> {
    let config = Config::load().unwrap_or_default();
    let cfg_vault = config.vault.as_ref();

    match &args.command {
        VaultCommands::Sync(cmd) => execute_sync(cmd, cfg_vault),
        VaultCommands::Push(cmd) => execute_push(cmd, cfg_vault),
        VaultCommands::List(cmd) => execute_list(cmd, cfg_vault),
        VaultCommands::Delete(cmd) => execute_delete(cmd, cfg_vault),
    }
}

fn execute_sync(args: &VaultSyncArgs, cfg: Option<&VaultConfig>) -> Result<()> {
    let storage = open_storage(&args.vault, cfg, args.readonly)?;
    let passphrase = if args.dry_run {
        resolve_optional_passphrase(&args.vault, cfg)
            .unwrap_or_else(|| Redacted::new(String::new()))
    } else {
        resolve_required_passphrase(&args.vault, cfg)?
    };

    let filter = parse_sync_filter(&args.sync_type)?;
    let p12_password = args
        .p12_password
        .clone()
        .or_else(|| cfg.and_then(|c| c.p12_password.clone()))
        .or_else(|| non_empty_env(ENV_P12_PASSWORD))
        .map(Redacted::new);

    let report = signing::sync(
        storage.as_ref(),
        &SyncOptions {
            passphrase,
            p12_password,
            filter,
            keychain: args.keychain.clone(),
            profiles_dir: args.profiles_dir.clone(),
            output_dir: args.output_dir.clone(),
            dry_run: args.dry_run,
        },
    )
    .map_err(|e| anyhow!("{e}"))?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if report.assets.is_empty() {
        println!("No matching Apple signing assets found in vault.");
        return Ok(());
    }

    for asset in &report.assets {
        let dest = asset
            .destination
            .as_deref()
            .map(|d| format!(" -> {d}"))
            .unwrap_or_default();
        println!("  [{}] {}{}", asset.action, asset.key, dest);
        if let Some(meta) = &asset.profile_meta {
            let name = meta.name.as_deref().unwrap_or("-");
            let uuid = meta.uuid.as_deref().unwrap_or("-");
            let exp = meta.expiration_date.as_deref().unwrap_or("-");
            let expired_tag = if meta.expired == Some(true) {
                " [EXPIRED]"
            } else {
                ""
            };
            println!("      profile: {name} (UUID: {uuid}, expires: {exp}){expired_tag}");
        }
    }
    println!("Synced {} asset(s).", report.assets.len());
    Ok(())
}

fn execute_push(args: &VaultPushArgs, cfg: Option<&VaultConfig>) -> Result<()> {
    if args.cert.is_none() && args.profile.is_none() {
        return Err(anyhow!(
            "Specify at least one of `--cert <PATH>` or `--profile <PATH>` to push."
        ));
    }

    let passphrase = resolve_required_passphrase(&args.vault, cfg)?;
    let storage = open_storage(&args.vault, cfg, false)?;

    if let Some(cert_path) = &args.cert {
        let raw_type = args
            .cert_type
            .as_deref()
            .ok_or_else(|| anyhow!("`--cert-type` is required when pushing a certificate"))?;
        let cert_type = CertType::from_str(raw_type).map_err(|e| anyhow!("{e}"))?;
        let key = push_certificate(
            storage.as_ref(),
            cert_path,
            cert_type,
            args.name.as_deref(),
            &passphrase,
            args.message.as_deref(),
        )
        .map_err(|e| anyhow!("{e}"))?;
        println!("Encrypted and pushed certificate: {key}");
    }

    if let Some(profile_path) = &args.profile {
        let profile_type = match args.profile_type.as_deref() {
            Some(raw) => Some(ProfileType::from_str(raw).map_err(|e| anyhow!("{e}"))?),
            None => None,
        };
        let (key, meta) = push_profile(
            storage.as_ref(),
            profile_path,
            profile_type,
            args.name.as_deref(),
            &passphrase,
            args.message.as_deref(),
        )
        .map_err(|e| anyhow!("{e}"))?;
        println!("Encrypted and pushed profile: {key}");
        if let Some(meta) = meta
            && let Some(uuid) = meta.uuid
        {
            println!(
                "  name: {}, uuid: {}",
                meta.name.as_deref().unwrap_or("-"),
                uuid
            );
        }
    }

    Ok(())
}

fn execute_list(args: &VaultListArgs, cfg: Option<&VaultConfig>) -> Result<()> {
    let storage = open_storage(&args.vault, cfg, true)?;
    let passphrase = if args.inspect {
        Some(resolve_required_passphrase(&args.vault, cfg)?)
    } else {
        None
    };

    let assets = list_assets(storage.as_ref(), passphrase.as_ref(), args.inspect)
        .map_err(|e| anyhow!("{e}"))?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&assets)?);
        return Ok(());
    }

    if assets.is_empty() {
        println!("Vault is empty.");
        return Ok(());
    }

    for asset in &assets {
        println!("  {}", asset.key);
        if let Some(meta) = &asset.profile_meta {
            let name = meta.name.as_deref().unwrap_or("-");
            let uuid = meta.uuid.as_deref().unwrap_or("-");
            let team = meta.team_id.as_deref().unwrap_or("-");
            let exp = meta.expiration_date.as_deref().unwrap_or("-");
            let expired_tag = if meta.expired == Some(true) {
                " [EXPIRED]"
            } else {
                ""
            };
            println!(
                "      name: {name} | team: {team} | uuid: {uuid} | expires: {exp}{expired_tag}"
            );
        }
    }
    Ok(())
}

fn execute_delete(args: &VaultDeleteArgs, cfg: Option<&VaultConfig>) -> Result<()> {
    let storage = open_storage(&args.vault, cfg, false)?;
    delete_asset(storage.as_ref(), &args.key, args.message.as_deref())
        .map_err(|e| anyhow!("{e}"))?;
    println!("Deleted vault asset: {}", args.key);
    Ok(())
}

fn parse_sync_filter(raw: &str) -> Result<SyncFilter> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty() || normalized == "all" {
        Ok(SyncFilter::All)
    } else {
        let profile_type = ProfileType::from_str(&normalized).map_err(|e| anyhow!("{e}"))?;
        Ok(SyncFilter::Profile(profile_type))
    }
}

fn resolve_optional_passphrase(
    args: &VaultStorageArgs,
    cfg: Option<&VaultConfig>,
) -> Option<Redacted<String>> {
    args.passphrase
        .clone()
        .filter(|v| !v.is_empty())
        .or_else(|| {
            cfg.and_then(|c| c.passphrase.clone())
                .filter(|v| !v.is_empty())
        })
        .or_else(|| non_empty_env(ENV_VAULT_PASSPHRASE))
        .map(Redacted::new)
}

fn resolve_required_passphrase(
    args: &VaultStorageArgs,
    cfg: Option<&VaultConfig>,
) -> Result<Redacted<String>> {
    resolve_optional_passphrase(args, cfg).ok_or_else(|| {
        anyhow!(
            "Vault passphrase is required. Pass `--passphrase`, set `{ENV_VAULT_PASSPHRASE}`, or configure `vault.passphrase` in `.fastforge/config.yaml`."
        )
    })
}

fn open_storage(
    args: &VaultStorageArgs,
    cfg: Option<&VaultConfig>,
    readonly: bool,
) -> Result<Box<dyn SigningStorage>> {
    let git_url = args
        .git_url
        .clone()
        .or_else(|| cfg.and_then(|c| c.git_url.clone()));
    let s3_bucket = args
        .s3_bucket
        .clone()
        .or_else(|| cfg.and_then(|c| c.s3_bucket.clone()))
        .or_else(|| non_empty_env("S3_BUCKET"));

    let kind = match args.storage {
        Some(k) => k,
        None => match cfg.and_then(|c| c.storage.as_deref()) {
            Some("git") => StorageKind::Git,
            Some("s3") => StorageKind::S3,
            Some(other) => {
                return Err(anyhow!(
                    "Unsupported vault storage '{}' in .fastforge/config.yaml (expected: git, s3)",
                    other
                ));
            }
            None => {
                if git_url.is_some() {
                    StorageKind::Git
                } else if s3_bucket.is_some() {
                    StorageKind::S3
                } else {
                    return Err(anyhow!(
                        "No vault storage configured. Pass `--git-url <URL>` or `--s3-bucket <BUCKET>`, or configure `vault` in `.fastforge/config.yaml`."
                    ));
                }
            }
        },
    };

    match kind {
        StorageKind::Git => {
            let url = git_url.ok_or_else(|| {
                anyhow!("`--git-url` (or `vault.git_url` in `.fastforge/config.yaml`) is required for Git storage")
            })?;
            let branch = args
                .git_branch
                .clone()
                .or_else(|| cfg.and_then(|c| c.git_branch.clone()))
                .unwrap_or_else(|| "main".to_string());
            let storage = GitStorage::open(GitStorageConfig {
                url,
                branch,
                readonly,
            })
            .map_err(|e| anyhow!("{e}"))?;
            Ok(Box::new(storage))
        }
        StorageKind::S3 => {
            let bucket = s3_bucket.ok_or_else(|| {
                anyhow!(
                    "`--s3-bucket` (or `S3_BUCKET` / `vault.s3_bucket`) is required for S3 storage"
                )
            })?;
            let region = args
                .s3_region
                .clone()
                .or_else(|| cfg.and_then(|c| c.s3_region.clone()))
                .or_else(|| non_empty_env("S3_REGION"))
                .or_else(|| non_empty_env("AWS_REGION"))
                .unwrap_or_else(|| "us-east-1".to_string());
            let endpoint = args
                .s3_endpoint
                .clone()
                .or_else(|| cfg.and_then(|c| c.s3_endpoint.clone()))
                .or_else(|| non_empty_env("S3_ENDPOINT"));
            let prefix = args
                .s3_prefix
                .clone()
                .or_else(|| cfg.and_then(|c| c.s3_prefix.clone()))
                .or_else(|| non_empty_env("S3_KEY_PREFIX"))
                .unwrap_or_default();
            let access_key = non_empty_env("S3_ACCESS_KEY")
                .or_else(|| non_empty_env("AWS_ACCESS_KEY_ID"))
                .unwrap_or_default();
            let secret_key = non_empty_env("S3_SECRET_KEY")
                .or_else(|| non_empty_env("AWS_SECRET_ACCESS_KEY"))
                .unwrap_or_default();
            let session_token = non_empty_env("AWS_SESSION_TOKEN").map(Redacted::new);
            let force_path_style = args.s3_force_path_style
                || cfg.is_some_and(|c| c.s3_force_path_style)
                || non_empty_env("S3_FORCE_PATH_STYLE")
                    .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "TRUE"));

            let storage = S3Storage::new(S3StorageConfig {
                bucket,
                region,
                endpoint,
                prefix,
                access_key: Redacted::new(access_key),
                secret_key: Redacted::new(secret_key),
                session_token,
                force_path_style,
                readonly,
            })
            .map_err(|e| anyhow!("{e}"))?;
            Ok(Box::new(storage))
        }
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        vault: VaultArgs,
    }

    #[test]
    fn parses_vault_sync_and_push_flags() {
        let sync_cli = TestCli::parse_from([
            "vault",
            "sync",
            "--storage",
            "git",
            "--git-url",
            "git@github.com:org/certs.git",
            "--type",
            "appstore",
            "--output-dir",
            "/tmp/out",
            "--dry-run",
            "--json",
        ]);
        match sync_cli.vault.command {
            VaultCommands::Sync(s) => {
                assert_eq!(s.vault.storage, Some(StorageKind::Git));
                assert_eq!(
                    s.vault.git_url.as_deref(),
                    Some("git@github.com:org/certs.git")
                );
                assert_eq!(s.sync_type, "appstore");
                assert!(s.dry_run);
                assert!(s.json);
            }
            _ => panic!("expected sync"),
        }

        let push_cli = TestCli::parse_from([
            "vault",
            "push",
            "--storage",
            "s3",
            "--s3-bucket",
            "my-certs",
            "--cert",
            "dist.p12",
            "--cert-type",
            "distribution",
        ]);
        match push_cli.vault.command {
            VaultCommands::Push(p) => {
                assert_eq!(p.vault.storage, Some(StorageKind::S3));
                assert_eq!(p.vault.s3_bucket.as_deref(), Some("my-certs"));
                assert_eq!(p.cert_type.as_deref(), Some("distribution"));
            }
            _ => panic!("expected push"),
        }
    }
}
