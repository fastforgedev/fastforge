use anyhow::{Result, anyhow};
use clap::{Args, Subcommand, ValueEnum};
use fastforge_core::signing::apple::keychain::{
    CertificateFormat, CertificateImport, DEFAULT_KEYCHAIN_NAME, KeychainDeleteOptions,
    KeychainDeleteResult, KeychainImportOptions, KeychainInitOptions, KeychainManager,
    default_partition_list, default_trusted_apps,
};
use fastforge_core::signing::{Redacted, SecretInput};
use serde::Serialize;
use std::path::PathBuf;

const KEYCHAIN_PASSWORD_ENV: &str = "FASTFORGE_KEYCHAIN_PASSWORD";
const CERTIFICATE_PASSWORD_ENVS: &[&str] = &[
    "FASTFORGE_CERTIFICATE_PASSWORD",
    "APPLE_CERTIFICATE_PASSWORD",
    "P12_PASSWORD",
];

/// Manage code signing keychains, certificates, and credentials.
#[derive(Args, Debug)]
pub struct SigningArgs {
    #[command(subcommand)]
    pub command: SigningCommand,
}

#[derive(Subcommand, Debug)]
pub enum SigningCommand {
    /// Manage temporary macOS keychains for headless CI code signing
    Keychain(KeychainArgs),
}

#[derive(Args, Debug)]
pub struct KeychainArgs {
    #[command(subcommand)]
    pub command: KeychainCommand,
}

#[derive(Subcommand, Debug)]
pub enum KeychainCommand {
    /// Create and configure a temporary macOS keychain (optionally importing certificates)
    Init(KeychainInitArgs),
    /// Import certificate(s) into a macOS keychain and apply the key partition list
    #[command(visible_alias = "add-certificate")]
    Import(KeychainImportArgs),
    /// Show the default keychain, search list, managed keychains, and code signing identities
    #[command(visible_alias = "identities")]
    List(KeychainListArgs),
    /// Delete temporary macOS keychain(s) and restore the previous default keychain/search list
    #[command(visible_alias = "cleanup")]
    Delete(KeychainDeleteArgs),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum CertificateFormatArg {
    #[default]
    Auto,
    Pkcs12,
    X509,
}

impl From<CertificateFormatArg> for CertificateFormat {
    fn from(value: CertificateFormatArg) -> Self {
        match value {
            CertificateFormatArg::Auto => CertificateFormat::Auto,
            CertificateFormatArg::Pkcs12 => CertificateFormat::Pkcs12,
            CertificateFormatArg::X509 => CertificateFormat::X509,
        }
    }
}

#[derive(Args, Debug)]
pub struct KeychainInitArgs {
    /// Keychain name placed under ~/Library/Keychains/ (default: fastforge-build.keychain-db).
    #[arg(long = "name", value_name = "NAME", conflicts_with = "path")]
    pub name: Option<String>,

    /// Explicit filesystem path for the temporary keychain file.
    #[arg(long = "path", value_name = "PATH", conflicts_with = "name")]
    pub path: Option<PathBuf>,

    /// Password for the temporary keychain (falls back to FASTFORGE_KEYCHAIN_PASSWORD; auto-generated if omitted).
    #[arg(long = "password", value_name = "PASSWORD")]
    pub password: Option<String>,

    /// Path to a .p12 or .cer certificate file to import immediately (repeatable).
    #[arg(long = "certificate", value_name = "FILE")]
    pub certificates: Vec<PathBuf>,

    /// Base64-encoded .p12 certificate payload to import immediately (repeatable).
    #[arg(long = "certificate-base64", value_name = "BASE64")]
    pub certificates_base64: Vec<String>,

    /// Password for imported .p12 certificate(s) (repeatable; falls back to FASTFORGE_CERTIFICATE_PASSWORD, APPLE_CERTIFICATE_PASSWORD, or P12_PASSWORD).
    #[arg(long = "certificate-password", value_name = "PASSWORD")]
    pub certificate_passwords: Vec<String>,

    /// Certificate format (auto, pkcs12, or x509).
    #[arg(long = "format", value_enum, default_value_t = CertificateFormatArg::Auto)]
    pub format: CertificateFormatArg,

    /// Auto-lock timeout in seconds (omit to disable auto-lock during CI builds).
    #[arg(long = "timeout", value_name = "SECONDS")]
    pub timeout: Option<u32>,

    /// Lock the keychain when the system sleeps.
    #[arg(long = "lock-on-sleep", default_value_t = false)]
    pub lock_on_sleep: bool,

    /// Do not set the temporary keychain as the user default keychain.
    #[arg(long = "no-default", default_value_t = false)]
    pub no_default: bool,

    /// Delete and recreate the keychain if it already exists.
    #[arg(long = "force", alias = "recreate", default_value_t = false)]
    pub force: bool,

    /// Comma-separated key partition list passed to `security set-key-partition-list`.
    #[arg(long = "partition-list", value_delimiter = ',')]
    pub partition_list: Vec<String>,

    /// Trusted macOS application path passed via `-T` to `security import` (repeatable).
    #[arg(long = "trusted-app", value_name = "APP_PATH")]
    pub trusted_apps: Vec<String>,

    /// Do not pass `-A` to `security import` (restrict access to `--trusted-app` entries only).
    #[arg(long = "no-allow-any-application", default_value_t = false)]
    pub no_allow_any_application: bool,

    /// Emit machine-readable JSON to stdout (diagnostics go to stderr).
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct KeychainImportArgs {
    /// Keychain name under ~/Library/Keychains/ (default: fastforge-build.keychain-db).
    #[arg(long = "name", value_name = "NAME", conflicts_with = "path")]
    pub name: Option<String>,

    /// Explicit filesystem path to the target keychain file.
    #[arg(long = "path", value_name = "PATH", conflicts_with = "name")]
    pub path: Option<PathBuf>,

    /// Keychain password for unlocking and `set-key-partition-list` (falls back to FASTFORGE_KEYCHAIN_PASSWORD).
    #[arg(long = "password", value_name = "PASSWORD")]
    pub password: Option<String>,

    /// Path to a .p12 or .cer certificate file to import (repeatable).
    #[arg(long = "certificate", value_name = "FILE")]
    pub certificates: Vec<PathBuf>,

    /// Base64-encoded .p12 certificate payload to import (repeatable).
    #[arg(long = "certificate-base64", value_name = "BASE64")]
    pub certificates_base64: Vec<String>,

    /// Password for imported .p12 certificate(s) (repeatable; falls back to FASTFORGE_CERTIFICATE_PASSWORD, APPLE_CERTIFICATE_PASSWORD, or P12_PASSWORD).
    #[arg(long = "certificate-password", value_name = "PASSWORD")]
    pub certificate_passwords: Vec<String>,

    /// Certificate format (auto, pkcs12, or x509).
    #[arg(long = "format", value_enum, default_value_t = CertificateFormatArg::Auto)]
    pub format: CertificateFormatArg,

    /// Comma-separated key partition list passed to `security set-key-partition-list`.
    #[arg(long = "partition-list", value_delimiter = ',')]
    pub partition_list: Vec<String>,

    /// Trusted macOS application path passed via `-T` to `security import` (repeatable).
    #[arg(long = "trusted-app", value_name = "APP_PATH")]
    pub trusted_apps: Vec<String>,

    /// Do not pass `-A` to `security import` (restrict access to `--trusted-app` entries only).
    #[arg(long = "no-allow-any-application", default_value_t = false)]
    pub no_allow_any_application: bool,

    /// Skip calling `security set-key-partition-list` after import.
    #[arg(long = "skip-partition-list", default_value_t = false)]
    pub skip_partition_list: bool,

    /// Emit machine-readable JSON to stdout (diagnostics go to stderr).
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct KeychainListArgs {
    /// Limit code signing identity lookup to a named keychain under ~/Library/Keychains/.
    #[arg(long = "name", value_name = "NAME", conflicts_with = "path")]
    pub name: Option<String>,

    /// Limit code signing identity lookup to a specific keychain path.
    #[arg(long = "path", value_name = "PATH", conflicts_with = "name")]
    pub path: Option<PathBuf>,

    /// Emit machine-readable JSON to stdout (diagnostics go to stderr).
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct KeychainDeleteArgs {
    /// Keychain name under ~/Library/Keychains/ (default: fastforge-build.keychain-db).
    #[arg(
        long = "name",
        value_name = "NAME",
        conflicts_with = "path",
        conflicts_with = "all"
    )]
    pub name: Option<String>,

    /// Explicit filesystem path to the temporary keychain file.
    #[arg(
        long = "path",
        value_name = "PATH",
        conflicts_with = "name",
        conflicts_with = "all"
    )]
    pub path: Option<PathBuf>,

    /// Delete all Fastforge-managed temporary keychains recorded in local state.
    #[arg(
        long = "all",
        default_value_t = false,
        conflicts_with = "name",
        conflicts_with = "path"
    )]
    pub all: bool,

    /// Succeed even if the target keychain does not exist (recommended for CI `if: always()` cleanup).
    #[arg(long = "ignore-missing", default_value_t = false)]
    pub ignore_missing: bool,

    /// Emit machine-readable JSON to stdout (diagnostics go to stderr).
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
}

#[derive(Serialize)]
struct KeychainDeleteAllOutput {
    results: Vec<KeychainDeleteResult>,
}

pub async fn execute(args: &SigningArgs) -> Result<()> {
    match &args.command {
        SigningCommand::Keychain(keychain_args) => execute_keychain(keychain_args),
    }
}

fn execute_keychain(args: &KeychainArgs) -> Result<()> {
    match &args.command {
        KeychainCommand::Init(init_args) => execute_keychain_init(init_args),
        KeychainCommand::Import(import_args) => execute_keychain_import(import_args),
        KeychainCommand::List(list_args) => execute_keychain_list(list_args),
        KeychainCommand::Delete(delete_args) => execute_keychain_delete(delete_args),
    }
}

fn execute_keychain_init(args: &KeychainInitArgs) -> Result<()> {
    let manager = KeychainManager::new()?;
    let keychain_path = manager.resolve_keychain_path(
        args.name.as_deref().or(Some(DEFAULT_KEYCHAIN_NAME)),
        args.path.as_deref(),
    )?;

    let certificates = build_certificate_imports(
        &args.certificates,
        &args.certificates_base64,
        &args.certificate_passwords,
        args.format.into(),
        &args.trusted_apps,
        !args.no_allow_any_application,
    )?;

    let mut options = KeychainInitOptions::new(keychain_path);
    options.password = resolve_keychain_password(args.password.as_deref());
    options.timeout_seconds = args.timeout.filter(|&secs| secs > 0);
    options.lock_on_sleep = args.lock_on_sleep;
    options.set_default = !args.no_default;
    options.recreate = args.force;
    options.certificates = certificates;
    options.partition_list = resolve_partition_list(&args.partition_list);

    let result = manager.init(&options)?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        println!("Initialized temporary keychain `{}`", result.path.display());
        println!(
            "  default: {}",
            if result.set_default { "yes" } else { "no" }
        );
        if let Some(ref prev) = result.previous_default_keychain {
            println!("  previous default: {}", prev.display());
        }
        println!("  imported certificates: {}", result.imported_certificates);
        println!(
            "  key partition list applied: {}",
            if result.partition_list_applied {
                "yes"
            } else {
                "no"
            }
        );
        if result.identities.is_empty() {
            println!("  code signing identities: none");
        } else {
            println!("  code signing identities ({}):", result.identities.len());
            for id in &result.identities {
                println!("    - {} {}", id.sha1, id.name);
            }
        }
    }

    Ok(())
}

fn execute_keychain_import(args: &KeychainImportArgs) -> Result<()> {
    let certificates = build_certificate_imports(
        &args.certificates,
        &args.certificates_base64,
        &args.certificate_passwords,
        args.format.into(),
        &args.trusted_apps,
        !args.no_allow_any_application,
    )?;

    if certificates.is_empty() {
        return Err(anyhow!(
            "At least one `--certificate` or `--certificate-base64` must be provided."
        ));
    }

    let manager = KeychainManager::new()?;
    let keychain_path = manager.resolve_keychain_path(
        args.name.as_deref().or(Some(DEFAULT_KEYCHAIN_NAME)),
        args.path.as_deref(),
    )?;

    let mut options = KeychainImportOptions::new(keychain_path, certificates);
    options.keychain_password = resolve_keychain_password(args.password.as_deref());
    options.partition_list = resolve_partition_list(&args.partition_list);
    options.skip_partition_list = args.skip_partition_list;

    let result = manager.import(&options)?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        println!(
            "Imported {} certificate(s) into `{}`",
            result.imported_certificates,
            result.path.display()
        );
        println!(
            "  key partition list applied: {}",
            if result.partition_list_applied {
                "yes"
            } else {
                "no"
            }
        );
        if result.identities.is_empty() {
            println!("  code signing identities: none");
        } else {
            println!("  code signing identities ({}):", result.identities.len());
            for id in &result.identities {
                println!("    - {} {}", id.sha1, id.name);
            }
        }
    }

    Ok(())
}

fn execute_keychain_list(args: &KeychainListArgs) -> Result<()> {
    let manager = KeychainManager::new()?;
    let target_keychain = if args.name.is_some() || args.path.is_some() {
        Some(manager.resolve_keychain_path(args.name.as_deref(), args.path.as_deref())?)
    } else {
        None
    };

    let status = manager.list(target_keychain.as_deref())?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&status)?);
    } else {
        match &status.default_keychain {
            Some(default_kc) => println!("Default keychain: {}", default_kc.display()),
            None => println!("Default keychain: (none)"),
        }

        if status.search_list.is_empty() {
            println!("Search list: (empty)");
        } else {
            println!("Search list ({}):", status.search_list.len());
            for kc in &status.search_list {
                println!("  - {}", kc.display());
            }
        }

        if status.managed_keychains.is_empty() {
            println!("Managed temporary keychains: none");
        } else {
            println!(
                "Managed temporary keychains ({}):",
                status.managed_keychains.len()
            );
            for kc in &status.managed_keychains {
                println!("  - {} ({})", kc.name, kc.path.display());
            }
        }

        if status.identities.is_empty() {
            println!("Valid code signing identities: none");
        } else {
            println!(
                "Valid code signing identities ({}):",
                status.identities.len()
            );
            for id in &status.identities {
                println!("  - {} {}", id.sha1, id.name);
            }
        }
    }

    Ok(())
}

fn execute_keychain_delete(args: &KeychainDeleteArgs) -> Result<()> {
    let manager = KeychainManager::new()?;

    if args.all {
        let results = manager.delete_all(args.ignore_missing)?;
        if args.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&KeychainDeleteAllOutput { results })?
            );
        } else if results.is_empty() {
            eprintln!("No Fastforge-managed temporary keychains found.");
        } else {
            for res in &results {
                print_delete_result(res);
            }
        }
        return Ok(());
    }

    let keychain_path = manager.resolve_keychain_path(
        args.name.as_deref().or(Some(DEFAULT_KEYCHAIN_NAME)),
        args.path.as_deref(),
    )?;

    let result = manager.delete(&KeychainDeleteOptions {
        keychain_path,
        ignore_missing: args.ignore_missing,
    })?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        print_delete_result(&result);
    }

    Ok(())
}

fn print_delete_result(result: &KeychainDeleteResult) {
    if result.deleted {
        println!("Deleted temporary keychain `{}`", result.path.display());
    } else {
        eprintln!(
            "Temporary keychain `{}` was already absent.",
            result.path.display()
        );
    }
    if let Some(ref restored) = result.restored_default_keychain {
        println!("  restored default keychain: {}", restored.display());
    }
}

fn resolve_keychain_password(explicit: Option<&str>) -> Option<Redacted<String>> {
    if let Some(pw) = explicit {
        return Some(Redacted::new(pw.to_string()));
    }
    if let Ok(env_pw) = std::env::var(KEYCHAIN_PASSWORD_ENV)
        && !env_pw.is_empty()
    {
        return Some(Redacted::new(env_pw));
    }
    None
}

fn resolve_env_certificate_password() -> Option<Redacted<String>> {
    for var in CERTIFICATE_PASSWORD_ENVS {
        if let Ok(val) = std::env::var(var)
            && !val.is_empty()
        {
            return Some(Redacted::new(val));
        }
    }
    None
}

fn resolve_partition_list(raw: &[String]) -> Vec<String> {
    let cleaned: Vec<String> = raw
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    if cleaned.is_empty() {
        default_partition_list()
    } else {
        cleaned
    }
}

fn build_certificate_imports(
    paths: &[PathBuf],
    base64_payloads: &[String],
    passwords: &[String],
    format: CertificateFormat,
    trusted_apps: &[String],
    allow_any_application: bool,
) -> Result<Vec<CertificateImport>> {
    let mut inputs: Vec<SecretInput> = Vec::with_capacity(paths.len() + base64_payloads.len());
    for path in paths {
        inputs.push(SecretInput::from_path(path));
    }
    for payload in base64_payloads {
        inputs.push(SecretInput::from_base64(payload.clone()));
    }

    if inputs.is_empty() {
        if !passwords.is_empty() {
            return Err(anyhow!(
                "`--certificate-password` was provided without any `--certificate` or `--certificate-base64`."
            ));
        }
        return Ok(Vec::new());
    }

    let resolved_passwords: Vec<Option<Redacted<String>>> = if passwords.is_empty() {
        let env_pw = resolve_env_certificate_password();
        vec![env_pw; inputs.len()]
    } else if passwords.len() == 1 {
        let shared = Some(Redacted::new(passwords[0].clone()));
        vec![shared; inputs.len()]
    } else if passwords.len() == inputs.len() {
        passwords
            .iter()
            .map(|p| Some(Redacted::new(p.clone())))
            .collect()
    } else {
        return Err(anyhow!(
            "Received {} `--certificate-password` value(s) for {} certificate(s); provide either 1 shared password or 1 password per certificate.",
            passwords.len(),
            inputs.len()
        ));
    };

    let apps = if trusted_apps.is_empty() {
        default_trusted_apps()
    } else {
        trusted_apps.to_vec()
    };

    Ok(inputs
        .into_iter()
        .zip(resolved_passwords)
        .map(|(input, password)| CertificateImport {
            input,
            password,
            format,
            trusted_apps: apps.clone(),
            allow_any_application,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_certificate_imports_pairs_shared_and_individual_passwords() {
        let paths = vec![PathBuf::from("app.p12"), PathBuf::from("installer.p12")];

        let shared = build_certificate_imports(
            &paths,
            &[],
            &["shared-secret".to_string()],
            CertificateFormat::Auto,
            &[],
            true,
        )
        .unwrap();
        assert_eq!(shared.len(), 2);
        assert_eq!(
            shared[0].password.as_ref().unwrap().expose_str(),
            "shared-secret"
        );
        assert_eq!(
            shared[1].password.as_ref().unwrap().expose_str(),
            "shared-secret"
        );

        let paired = build_certificate_imports(
            &paths,
            &[],
            &["pw1".to_string(), "pw2".to_string()],
            CertificateFormat::Pkcs12,
            &["/usr/bin/codesign".to_string()],
            false,
        )
        .unwrap();
        assert_eq!(paired[0].password.as_ref().unwrap().expose_str(), "pw1");
        assert_eq!(paired[1].password.as_ref().unwrap().expose_str(), "pw2");
        assert!(!paired[0].allow_any_application);
        assert_eq!(paired[0].trusted_apps, vec!["/usr/bin/codesign"]);
    }

    #[test]
    fn build_certificate_imports_rejects_mismatched_password_counts() {
        let err = build_certificate_imports(
            &[
                PathBuf::from("a.p12"),
                PathBuf::from("b.p12"),
                PathBuf::from("c.p12"),
            ],
            &[],
            &["pw1".to_string(), "pw2".to_string()],
            CertificateFormat::Auto,
            &[],
            true,
        )
        .unwrap_err();
        assert!(err.to_string().contains("2 `--certificate-password`"));
        assert!(!err.to_string().contains("pw1"));
        assert!(!err.to_string().contains("pw2"));
    }

    #[test]
    fn build_certificate_imports_rejects_password_without_certificate() {
        let err = build_certificate_imports(
            &[],
            &[],
            &["orphan-pw".to_string()],
            CertificateFormat::Auto,
            &[],
            true,
        )
        .unwrap_err();
        assert!(err.to_string().contains("--certificate-password"));
        assert!(!err.to_string().contains("orphan-pw"));
    }
}
