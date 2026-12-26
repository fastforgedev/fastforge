//! Temporary macOS Keychain lifecycle management for headless CI code signing.
//!
//! Wraps macOS `/usr/bin/security` so CI workflows can reliably create, unlock,
//! configure, populate, inspect, and clean up ephemeral keychains without
//! triggering interactive `codesign` authorization dialogs or corrupting the
//! runner's login keychain.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

use crate::path_expansion::path_expansion;
use crate::signing::{Redacted, SecretError, SecretInput, TempSecretFile};

/// Default filename used for Fastforge-managed temporary CI keychains.
pub const DEFAULT_KEYCHAIN_NAME: &str = "fastforge-build.keychain-db";

/// Default key partition list passed to `security set-key-partition-list` so
/// `codesign`, `productsign`, and Xcode tools can access signing keys without
/// prompting in headless macOS CI sessions.
pub const DEFAULT_PARTITION_LIST: &[&str] = &["apple-tool:", "apple:", "codesign:"];

/// Default trusted macOS signing binaries passed via `-T` to `security import`.
pub const DEFAULT_TRUSTED_APPS: &[&str] = &[
    "/usr/bin/codesign",
    "/usr/bin/security",
    "/usr/bin/productbuild",
    "/usr/bin/productsign",
    "/usr/bin/pkgbuild",
];

/// Environment variable overriding where non-secret keychain metadata is stored.
pub const KEYCHAIN_STATE_DIR_ENV: &str = "FASTFORGE_KEYCHAIN_STATE_DIR";

const PROTECTED_KEYCHAIN_NAMES: &[&str] = &[
    "login.keychain",
    "login.keychain-db",
    "system.keychain",
    "systemrootcertificates.keychain",
    "x509anchors",
];

/// Errors returned while managing temporary macOS keychains.
///
/// None of the variants contain plaintext passwords, private keys, or Base64
/// payloads so error chains remain safe to log.
#[derive(Debug, Error)]
pub enum KeychainError {
    #[error("macOS Keychain management is only supported on macOS hosts")]
    UnsupportedPlatform,

    #[error("invalid keychain name `{name}`: {reason}")]
    InvalidKeychainName { name: String, reason: String },

    #[error("refusing to modify or delete protected system/login keychain `{path}`")]
    ProtectedKeychain { path: PathBuf },

    #[error("keychain `{path}` already exists (pass `--force` to recreate it or delete it first)")]
    AlreadyExists { path: PathBuf },

    #[error("keychain `{path}` was not found")]
    NotFound { path: PathBuf },

    #[error(
        "keychain password is required to configure the key partition list (pass `--password` or set `FASTFORGE_KEYCHAIN_PASSWORD`)"
    )]
    MissingKeychainPassword,

    #[error("no certificates were specified to import")]
    NoCertificates,

    #[error("unable to determine user home directory for keychain storage")]
    MissingHomeDirectory,

    #[error("failed to generate random keychain password: {0}")]
    RandomGeneration(String),

    #[error("secret error: {0}")]
    Secret(#[from] SecretError),

    #[error("failed to execute `security {subcommand}`: {message}")]
    CommandSpawn { subcommand: String, message: String },

    #[error("`security {command}` failed (exit {exit_code:?}): {stderr}")]
    CommandFailed {
        command: String,
        exit_code: Option<i32>,
        stderr: String,
    },

    #[error("I/O error at `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to serialize or deserialize keychain state: {0}")]
    StateFormat(#[from] serde_json::Error),
}

/// Captured stdout, stderr, and exit status from a `security` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityCommandOutput {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Abstraction over macOS `/usr/bin/security` execution for cross-platform
/// testing and dependency injection.
pub trait SecurityRunner {
    fn run(&self, args: &[OsString]) -> Result<SecurityCommandOutput, KeychainError>;
}

/// Production [`SecurityRunner`] backed by macOS `security`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemSecurityRunner;

impl SecurityRunner for SystemSecurityRunner {
    fn run(&self, args: &[OsString]) -> Result<SecurityCommandOutput, KeychainError> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = args;
            Err(KeychainError::UnsupportedPlatform)
        }

        #[cfg(target_os = "macos")]
        {
            use std::process::Command;

            let subcommand = args
                .first()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();

            let output = Command::new("security")
                .args(args)
                .env("LC_ALL", "C")
                .output()
                .map_err(|err| KeychainError::CommandSpawn {
                    subcommand,
                    message: err.to_string(),
                })?;

            Ok(SecurityCommandOutput {
                success: output.status.success(),
                exit_code: output.status.code(),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            })
        }
    }
}

/// Format of a certificate imported into a macOS Keychain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CertificateFormat {
    /// Detect format from the file extension (`.p12`/`.pfx` -> `Pkcs12`,
    /// `.cer`/`.crt`/`.der`/`.pem` -> `X509`); defaults to `Pkcs12` for
    /// Base64/inline inputs.
    #[default]
    Auto,
    /// PKCS#12 archive containing certificate(s) and private key (`.p12` / `.pfx`).
    Pkcs12,
    /// Public X.509 certificate (`.cer` / `.crt` / `.der` / `.pem`).
    X509,
}

impl CertificateFormat {
    /// Resolves `Auto` into a concrete format based on the input source.
    pub fn resolve(self, input: &SecretInput) -> Self {
        match self {
            Self::Pkcs12 => Self::Pkcs12,
            Self::X509 => Self::X509,
            Self::Auto => match input {
                SecretInput::Path(path) => {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_lowercase());
                    match ext.as_deref() {
                        Some("cer" | "crt" | "der" | "pem") => Self::X509,
                        _ => Self::Pkcs12,
                    }
                }
                SecretInput::Base64(_) | SecretInput::Inline(_) => Self::Pkcs12,
            },
        }
    }

    fn temp_suffix(self) -> &'static str {
        match self {
            Self::X509 => ".cer",
            Self::Auto | Self::Pkcs12 => ".p12",
        }
    }

    fn is_pkcs12(self) -> bool {
        matches!(self, Self::Pkcs12)
    }
}

/// A certificate (`.p12` or `.cer`) to import into a macOS Keychain.
#[derive(Debug, Clone)]
pub struct CertificateImport {
    pub input: SecretInput,
    pub password: Option<Redacted<String>>,
    pub format: CertificateFormat,
    pub trusted_apps: Vec<String>,
    pub allow_any_application: bool,
}

impl CertificateImport {
    /// Creates a PKCS#12/auto certificate import with CI-safe defaults.
    pub fn new(input: SecretInput, password: Option<Redacted<String>>) -> Self {
        Self {
            input,
            password,
            format: CertificateFormat::Auto,
            trusted_apps: default_trusted_apps(),
            allow_any_application: true,
        }
    }
}

/// Configuration for [`KeychainManager::init`].
#[derive(Debug, Clone)]
pub struct KeychainInitOptions {
    /// Target keychain file path.
    pub keychain_path: PathBuf,
    /// Explicit keychain password; if `None`, a random CSPRNG password is generated in memory.
    pub password: Option<Redacted<String>>,
    /// Optional auto-lock timeout in seconds. `None` disables timeout auto-lock.
    pub timeout_seconds: Option<u32>,
    /// Whether to lock the keychain on system sleep (`-l`). Defaults to `false`.
    pub lock_on_sleep: bool,
    /// Whether to set this keychain as the user's default keychain. Defaults to `true`.
    pub set_default: bool,
    /// Delete and recreate the keychain if it already exists.
    pub recreate: bool,
    /// Optional certificates to import immediately after creation.
    pub certificates: Vec<CertificateImport>,
    /// Partition list passed to `security set-key-partition-list`.
    pub partition_list: Vec<String>,
}

impl KeychainInitOptions {
    /// Creates CI-ready defaults targeting `keychain_path`.
    pub fn new(keychain_path: PathBuf) -> Self {
        Self {
            keychain_path,
            password: None,
            timeout_seconds: None,
            lock_on_sleep: false,
            set_default: true,
            recreate: false,
            certificates: Vec::new(),
            partition_list: default_partition_list(),
        }
    }
}

/// Configuration for [`KeychainManager::import`].
#[derive(Debug, Clone)]
pub struct KeychainImportOptions {
    pub keychain_path: PathBuf,
    pub keychain_password: Option<Redacted<String>>,
    pub certificates: Vec<CertificateImport>,
    pub partition_list: Vec<String>,
    pub skip_partition_list: bool,
}

impl KeychainImportOptions {
    pub fn new(keychain_path: PathBuf, certificates: Vec<CertificateImport>) -> Self {
        Self {
            keychain_path,
            keychain_password: None,
            certificates,
            partition_list: default_partition_list(),
            skip_partition_list: false,
        }
    }
}

/// Configuration for [`KeychainManager::delete`].
#[derive(Debug, Clone)]
pub struct KeychainDeleteOptions {
    pub keychain_path: PathBuf,
    pub ignore_missing: bool,
}

/// A valid code signing identity reported by `security find-identity -v -p codesigning`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeSigningIdentity {
    pub sha1: String,
    pub name: String,
}

/// Non-secret metadata persisted locally for a Fastforge-managed temporary keychain.
///
/// Passwords and certificate contents are intentionally never written here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeychainMetadata {
    pub name: String,
    pub path: PathBuf,
    pub set_default: bool,
    pub previous_default_keychain: Option<PathBuf>,
    pub created_at_unix: u64,
}

/// Result returned by [`KeychainManager::init`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeychainInitResult {
    pub name: String,
    pub path: PathBuf,
    pub set_default: bool,
    pub previous_default_keychain: Option<PathBuf>,
    pub imported_certificates: usize,
    pub partition_list_applied: bool,
    pub identities: Vec<CodeSigningIdentity>,
}

/// Result returned by [`KeychainManager::import`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeychainImportResult {
    pub path: PathBuf,
    pub imported_certificates: usize,
    pub partition_list_applied: bool,
    pub identities: Vec<CodeSigningIdentity>,
}

/// Result returned by [`KeychainManager::delete`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeychainDeleteResult {
    pub path: PathBuf,
    pub deleted: bool,
    pub restored_default_keychain: Option<PathBuf>,
}

/// Snapshot returned by [`KeychainManager::list`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeychainStatus {
    pub default_keychain: Option<PathBuf>,
    pub search_list: Vec<PathBuf>,
    pub managed_keychains: Vec<KeychainMetadata>,
    pub identities: Vec<CodeSigningIdentity>,
}

/// Manages temporary macOS keychains for CI code signing.
#[derive(Debug, Clone)]
pub struct KeychainManager<R: SecurityRunner = SystemSecurityRunner> {
    runner: R,
    keychains_dir: PathBuf,
    state_dir: PathBuf,
}

impl KeychainManager<SystemSecurityRunner> {
    /// Creates a manager using the system `security` binary, `~/Library/Keychains`,
    /// and `~/.fastforge/signing/keychains` (or `FASTFORGE_KEYCHAIN_STATE_DIR`).
    pub fn new() -> Result<Self, KeychainError> {
        let home = user_home_dir().ok_or(KeychainError::MissingHomeDirectory)?;
        let keychains_dir = home.join("Library").join("Keychains");
        let state_dir = match std::env::var(KEYCHAIN_STATE_DIR_ENV) {
            Ok(value) if !value.trim().is_empty() => PathBuf::from(value),
            _ => home.join(".fastforge").join("signing").join("keychains"),
        };
        Ok(Self {
            runner: SystemSecurityRunner,
            keychains_dir,
            state_dir,
        })
    }
}

impl<R: SecurityRunner> KeychainManager<R> {
    /// Creates a manager with an injected [`SecurityRunner`] and explicit
    /// directories (useful for cross-platform testing).
    pub fn with_runner_and_dirs(runner: R, keychains_dir: PathBuf, state_dir: PathBuf) -> Self {
        Self {
            runner,
            keychains_dir,
            state_dir,
        }
    }

    /// Returns the underlying runner reference.
    pub fn runner(&self) -> &R {
        &self.runner
    }

    /// Resolves a keychain path from either an explicit `--path` or a `--name`
    /// placed under `~/Library/Keychains/`.
    pub fn resolve_keychain_path(
        &self,
        name: Option<&str>,
        explicit_path: Option<&Path>,
    ) -> Result<PathBuf, KeychainError> {
        if let Some(path) = explicit_path {
            let expanded = expand_path(path);
            if expanded.as_os_str().is_empty() {
                return Err(KeychainError::InvalidKeychainName {
                    name: String::new(),
                    reason: "keychain path must not be empty".into(),
                });
            }
            if expanded.is_absolute() {
                return Ok(expanded);
            }
            let cwd = std::env::current_dir().map_err(|source| KeychainError::Io {
                path: expanded.clone(),
                source,
            })?;
            return Ok(cwd.join(expanded));
        }

        let raw_name = name.unwrap_or(DEFAULT_KEYCHAIN_NAME).trim();
        let filename = normalize_keychain_name(raw_name)?;
        Ok(self.keychains_dir.join(filename))
    }

    /// Creates and configures a temporary macOS keychain, optionally importing
    /// certificates and setting the key partition list.
    ///
    /// If any step fails after creating the keychain, best-effort rollback
    /// restores the previous default keychain/search list and deletes the
    /// partially created keychain.
    pub fn init(&self, options: &KeychainInitOptions) -> Result<KeychainInitResult, KeychainError> {
        let keychain_path = options.keychain_path.clone();
        ensure_not_protected(&keychain_path)?;

        let password = match &options.password {
            Some(pw) => pw.clone(),
            None => generate_random_password()?,
        };
        let mut secrets_to_scrub: Vec<&str> = vec![password.expose_str()];
        for cert in &options.certificates {
            if let Some(ref cpw) = cert.password {
                secrets_to_scrub.push(cpw.expose_str());
            }
        }

        // Capture existing state before mutating anything so we can both record
        // it in metadata and restore it on rollback.
        let previous_default = self.get_default_keychain_best_effort()?;
        let previous_search_list = self.get_search_list_best_effort()?;

        if options.recreate {
            // Delete any stale keychain before recreating. Ignore "not found"
            // because `--force` should be idempotent on fresh runners.
            let _ = self.run_security_allowing_not_found(
                &[
                    OsString::from("delete-keychain"),
                    keychain_path.as_os_str().to_owned(),
                ],
                &secrets_to_scrub,
            )?;
        }

        // Ensure parent directory exists when targeting a custom directory on macOS
        // (and in tests using a tempdir).
        if let Some(parent) = keychain_path.parent()
            && !parent.as_os_str().is_empty()
            && cfg!(target_os = "macos")
        {
            fs::create_dir_all(parent).map_err(|source| KeychainError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        // 1. Create keychain.
        let create_args = vec![
            OsString::from("create-keychain"),
            OsString::from("-p"),
            OsString::from(password.expose_str()),
            keychain_path.as_os_str().to_owned(),
        ];
        match self.run_security(&create_args, &secrets_to_scrub) {
            Ok(_) => {}
            Err(KeychainError::CommandFailed { stderr, .. })
                if is_already_exists_error(&stderr) =>
            {
                return Err(KeychainError::AlreadyExists {
                    path: keychain_path,
                });
            }
            Err(err) => return Err(err),
        }

        // From this point on, any failure triggers best-effort rollback.
        let mut search_list_modified = false;
        let mut default_modified = false;

        let setup_result: Result<(usize, bool, Vec<CodeSigningIdentity>), KeychainError> = (|| {
            // 2. Configure keychain lock settings so long CI builds never trigger GUI lock prompts.
            let settings_args = build_keychain_settings_args(
                &keychain_path,
                options.timeout_seconds,
                options.lock_on_sleep,
            );
            self.run_security(&settings_args, &secrets_to_scrub)?;

            // 3. Unlock keychain non-interactively.
            self.run_security(
                &[
                    OsString::from("unlock-keychain"),
                    OsString::from("-p"),
                    OsString::from(password.expose_str()),
                    keychain_path.as_os_str().to_owned(),
                ],
                &secrets_to_scrub,
            )?;

            // 4. Prepend to user keychain search list without losing login.keychain-db.
            let updated_search_list =
                prepend_keychain_to_search_list(&previous_search_list, &keychain_path);
            let mut list_args = vec![
                OsString::from("list-keychains"),
                OsString::from("-d"),
                OsString::from("user"),
                OsString::from("-s"),
            ];
            for entry in &updated_search_list {
                list_args.push(entry.as_os_str().to_owned());
            }
            self.run_security(&list_args, &secrets_to_scrub)?;
            search_list_modified = true;

            // 5. Optionally set as user default keychain.
            if options.set_default {
                self.run_security(
                    &[
                        OsString::from("default-keychain"),
                        OsString::from("-d"),
                        OsString::from("user"),
                        OsString::from("-s"),
                        keychain_path.as_os_str().to_owned(),
                    ],
                    &secrets_to_scrub,
                )?;
                default_modified = true;
            }

            // 6. Import any requested certificates and configure the key partition list.
            let (imported_count, needs_partition_list) = self.import_certificates_inner(
                &keychain_path,
                &options.certificates,
                &secrets_to_scrub,
            )?;

            let mut partition_list_applied = false;
            if needs_partition_list {
                self.apply_partition_list(
                    &keychain_path,
                    &password,
                    &options.partition_list,
                    &secrets_to_scrub,
                )?;
                partition_list_applied = true;
            }

            // 7. Query valid code signing identities in the new keychain.
            let identities = self.find_identities(Some(&keychain_path), &secrets_to_scrub)?;

            Ok((imported_count, partition_list_applied, identities))
        })(
        );

        match setup_result {
            Ok((imported_certificates, partition_list_applied, identities)) => {
                let name = keychain_display_name(&keychain_path);
                let metadata = KeychainMetadata {
                    name: name.clone(),
                    path: keychain_path.clone(),
                    set_default: options.set_default,
                    previous_default_keychain: previous_default.clone(),
                    created_at_unix: now_unix_secs(),
                };
                self.save_metadata(&metadata)?;

                Ok(KeychainInitResult {
                    name,
                    path: keychain_path,
                    set_default: options.set_default,
                    previous_default_keychain: previous_default,
                    imported_certificates,
                    partition_list_applied,
                    identities,
                })
            }
            Err(err) => {
                self.rollback_init(
                    &keychain_path,
                    default_modified,
                    previous_default.as_deref(),
                    search_list_modified,
                    &previous_search_list,
                    &secrets_to_scrub,
                );
                Err(err)
            }
        }
    }

    /// Imports one or more certificates into an existing macOS keychain and
    /// applies `security set-key-partition-list` for PKCS#12 signing keys.
    pub fn import(
        &self,
        options: &KeychainImportOptions,
    ) -> Result<KeychainImportResult, KeychainError> {
        if options.certificates.is_empty() {
            return Err(KeychainError::NoCertificates);
        }

        let needs_partition_list = !options.skip_partition_list
            && options
                .certificates
                .iter()
                .any(|c| c.format.resolve(&c.input).is_pkcs12());

        if needs_partition_list && options.keychain_password.is_none() {
            return Err(KeychainError::MissingKeychainPassword);
        }

        let mut secrets_to_scrub: Vec<&str> = Vec::new();
        if let Some(ref pw) = options.keychain_password {
            secrets_to_scrub.push(pw.expose_str());
        }
        for cert in &options.certificates {
            if let Some(ref cpw) = cert.password {
                secrets_to_scrub.push(cpw.expose_str());
            }
        }

        // Unlock first when a password is supplied so import and partition-list
        // never hang waiting for GUI interaction.
        if let Some(ref pw) = options.keychain_password {
            self.run_security(
                &[
                    OsString::from("unlock-keychain"),
                    OsString::from("-p"),
                    OsString::from(pw.expose_str()),
                    options.keychain_path.as_os_str().to_owned(),
                ],
                &secrets_to_scrub,
            )?;
        }

        let (imported_certificates, imported_pkcs12) = self.import_certificates_inner(
            &options.keychain_path,
            &options.certificates,
            &secrets_to_scrub,
        )?;

        let mut partition_list_applied = false;
        if !options.skip_partition_list && imported_pkcs12 {
            let pw = options
                .keychain_password
                .as_ref()
                .ok_or(KeychainError::MissingKeychainPassword)?;
            self.apply_partition_list(
                &options.keychain_path,
                pw,
                &options.partition_list,
                &secrets_to_scrub,
            )?;
            partition_list_applied = true;
        }

        let identities = self.find_identities(Some(&options.keychain_path), &secrets_to_scrub)?;

        Ok(KeychainImportResult {
            path: options.keychain_path.clone(),
            imported_certificates,
            partition_list_applied,
            identities,
        })
    }

    /// Inspects the current default keychain, search list, Fastforge-managed
    /// temporary keychains, and valid code signing identities.
    pub fn list(&self, keychain_path: Option<&Path>) -> Result<KeychainStatus, KeychainError> {
        let default_keychain = self.get_default_keychain_best_effort()?;
        let search_list = self.get_search_list_best_effort()?;
        let managed_keychains = self.load_all_metadata()?;
        let identities = self.find_identities(keychain_path, &[])?;

        Ok(KeychainStatus {
            default_keychain,
            search_list,
            managed_keychains,
            identities,
        })
    }

    /// Deletes a temporary macOS keychain, removes it from the user search list,
    /// restores the previous default keychain if needed, and removes its metadata.
    pub fn delete(
        &self,
        options: &KeychainDeleteOptions,
    ) -> Result<KeychainDeleteResult, KeychainError> {
        let keychain_path = &options.keychain_path;
        ensure_not_protected(keychain_path)?;

        let metadata = self.load_metadata_for_path(keychain_path)?;
        let current_default = self.get_default_keychain_best_effort()?;
        let current_search_list = self.get_search_list_best_effort()?;

        let remaining_search_list: Vec<PathBuf> = current_search_list
            .iter()
            .filter(|entry| !paths_equivalent(entry, keychain_path))
            .cloned()
            .collect();

        // Restore the default keychain BEFORE deleting so `default-keychain` is
        // never left pointing at a removed file.
        let mut restored_default = None;
        if current_default
            .as_deref()
            .is_some_and(|def| paths_equivalent(def, keychain_path))
            && let Some(target) = choose_restore_default_keychain(
                metadata
                    .as_ref()
                    .and_then(|m| m.previous_default_keychain.as_deref()),
                &remaining_search_list,
                keychain_path,
            )
        {
            self.run_security(
                &[
                    OsString::from("default-keychain"),
                    OsString::from("-d"),
                    OsString::from("user"),
                    OsString::from("-s"),
                    target.as_os_str().to_owned(),
                ],
                &[],
            )?;
            restored_default = Some(target);
        }

        // Remove from user search list if it was listed.
        if remaining_search_list.len() < current_search_list.len()
            && !remaining_search_list.is_empty()
        {
            let mut list_args = vec![
                OsString::from("list-keychains"),
                OsString::from("-d"),
                OsString::from("user"),
                OsString::from("-s"),
            ];
            for entry in &remaining_search_list {
                list_args.push(entry.as_os_str().to_owned());
            }
            self.run_security(&list_args, &[])?;
        }

        // Delete the keychain itself.
        let deleted = match self.run_security(
            &[
                OsString::from("delete-keychain"),
                keychain_path.as_os_str().to_owned(),
            ],
            &[],
        ) {
            Ok(_) => true,
            Err(KeychainError::CommandFailed { stderr, .. }) if is_not_found_error(&stderr) => {
                if options.ignore_missing {
                    false
                } else {
                    return Err(KeychainError::NotFound {
                        path: keychain_path.clone(),
                    });
                }
            }
            Err(err) => return Err(err),
        };

        self.remove_metadata_for_path(keychain_path)?;

        Ok(KeychainDeleteResult {
            path: keychain_path.clone(),
            deleted,
            restored_default_keychain: restored_default,
        })
    }

    /// Deletes all Fastforge-managed temporary keychains recorded in local state.
    pub fn delete_all(
        &self,
        ignore_missing: bool,
    ) -> Result<Vec<KeychainDeleteResult>, KeychainError> {
        // Probe the runner first so non-macOS hosts consistently report
        // `UnsupportedPlatform` even when no local metadata records exist yet.
        let _ = self.get_search_list_best_effort()?;
        let records = self.load_all_metadata()?;
        let mut results = Vec::with_capacity(records.len());
        for record in records {
            let res = self.delete(&KeychainDeleteOptions {
                keychain_path: record.path,
                ignore_missing,
            })?;
            results.push(res);
        }
        Ok(results)
    }

    fn import_certificates_inner(
        &self,
        keychain_path: &Path,
        certificates: &[CertificateImport],
        secrets_to_scrub: &[&str],
    ) -> Result<(usize, bool), KeychainError> {
        let mut imported = 0usize;
        let mut has_pkcs12 = false;

        for cert in certificates {
            let resolved_format = cert.format.resolve(&cert.input);
            let _temp_guard: Option<TempSecretFile>;
            let import_path: PathBuf = match &cert.input {
                SecretInput::Path(path) => {
                    let expanded = expand_path(path);
                    // Validate readability via SecretInput so empty/missing files fail consistently.
                    let _ = SecretInput::from_path(&expanded).load_bytes()?;
                    _temp_guard = None;
                    expanded
                }
                SecretInput::Base64(_) | SecretInput::Inline(_) => {
                    let temp = cert
                        .input
                        .materialize(Some(resolved_format.temp_suffix()))?;
                    let path = temp.path().to_path_buf();
                    _temp_guard = Some(temp);
                    path
                }
            };

            let mut args = vec![
                OsString::from("import"),
                import_path.as_os_str().to_owned(),
                OsString::from("-k"),
                keychain_path.as_os_str().to_owned(),
            ];

            if resolved_format.is_pkcs12() {
                args.push(OsString::from("-f"));
                args.push(OsString::from("pkcs12"));
                args.push(OsString::from("-P"));
                args.push(OsString::from(
                    cert.password
                        .as_ref()
                        .map(Redacted::expose_str)
                        .unwrap_or(""),
                ));
                has_pkcs12 = true;
            }

            if cert.allow_any_application {
                args.push(OsString::from("-A"));
            }

            for app in &cert.trusted_apps {
                if !app.trim().is_empty() {
                    args.push(OsString::from("-T"));
                    args.push(OsString::from(app));
                }
            }

            self.run_security(&args, secrets_to_scrub)?;
            imported += 1;
        }

        Ok((imported, has_pkcs12))
    }

    fn apply_partition_list(
        &self,
        keychain_path: &Path,
        keychain_password: &Redacted<String>,
        partition_list: &[String],
        secrets_to_scrub: &[&str],
    ) -> Result<(), KeychainError> {
        let effective = if partition_list.is_empty() {
            default_partition_list()
        } else {
            partition_list.to_vec()
        };
        let joined = effective.join(",");

        self.run_security(
            &[
                OsString::from("set-key-partition-list"),
                OsString::from("-S"),
                OsString::from(joined),
                OsString::from("-s"),
                OsString::from("-k"),
                OsString::from(keychain_password.expose_str()),
                keychain_path.as_os_str().to_owned(),
            ],
            secrets_to_scrub,
        )?;
        Ok(())
    }

    fn find_identities(
        &self,
        keychain_path: Option<&Path>,
        secrets_to_scrub: &[&str],
    ) -> Result<Vec<CodeSigningIdentity>, KeychainError> {
        let mut args = vec![
            OsString::from("find-identity"),
            OsString::from("-v"),
            OsString::from("-p"),
            OsString::from("codesigning"),
        ];
        if let Some(path) = keychain_path {
            args.push(path.as_os_str().to_owned());
        }
        let output = self.run_security(&args, secrets_to_scrub)?;
        Ok(parse_find_identity_output(&output.stdout))
    }

    fn get_default_keychain_best_effort(&self) -> Result<Option<PathBuf>, KeychainError> {
        let args = [
            OsString::from("default-keychain"),
            OsString::from("-d"),
            OsString::from("user"),
        ];
        let output = self.runner.run(&args)?;
        if !output.success {
            return Ok(None);
        }
        Ok(parse_keychain_list(&output.stdout).into_iter().next())
    }

    fn get_search_list_best_effort(&self) -> Result<Vec<PathBuf>, KeychainError> {
        let args = [
            OsString::from("list-keychains"),
            OsString::from("-d"),
            OsString::from("user"),
        ];
        let output = self.runner.run(&args)?;
        if !output.success {
            return Ok(Vec::new());
        }
        Ok(parse_keychain_list(&output.stdout))
    }

    fn rollback_init(
        &self,
        keychain_path: &Path,
        default_modified: bool,
        previous_default: Option<&Path>,
        search_list_modified: bool,
        previous_search_list: &[PathBuf],
        secrets_to_scrub: &[&str],
    ) {
        if default_modified && let Some(prev) = previous_default {
            let _ = self.run_security(
                &[
                    OsString::from("default-keychain"),
                    OsString::from("-d"),
                    OsString::from("user"),
                    OsString::from("-s"),
                    prev.as_os_str().to_owned(),
                ],
                secrets_to_scrub,
            );
        }

        if search_list_modified && !previous_search_list.is_empty() {
            let mut list_args = vec![
                OsString::from("list-keychains"),
                OsString::from("-d"),
                OsString::from("user"),
                OsString::from("-s"),
            ];
            for entry in previous_search_list {
                list_args.push(entry.as_os_str().to_owned());
            }
            let _ = self.run_security(&list_args, secrets_to_scrub);
        }

        let _ = self.run_security(
            &[
                OsString::from("delete-keychain"),
                keychain_path.as_os_str().to_owned(),
            ],
            secrets_to_scrub,
        );
    }

    fn run_security(
        &self,
        args: &[OsString],
        secrets_to_scrub: &[&str],
    ) -> Result<SecurityCommandOutput, KeychainError> {
        let output = self.runner.run(args)?;
        if output.success {
            return Ok(output);
        }

        let redacted_command = redact_security_args(args).join(" ");
        let raw_msg = if output.stderr.trim().is_empty() {
            output.stdout.trim()
        } else {
            output.stderr.trim()
        };
        let safe_stderr = scrub_secrets(raw_msg, secrets_to_scrub);

        Err(KeychainError::CommandFailed {
            command: redacted_command,
            exit_code: output.exit_code,
            stderr: safe_stderr,
        })
    }

    fn run_security_allowing_not_found(
        &self,
        args: &[OsString],
        secrets_to_scrub: &[&str],
    ) -> Result<bool, KeychainError> {
        match self.run_security(args, secrets_to_scrub) {
            Ok(_) => Ok(true),
            Err(KeychainError::CommandFailed { stderr, .. }) if is_not_found_error(&stderr) => {
                Ok(false)
            }
            Err(err) => Err(err),
        }
    }

    fn metadata_file_path(&self, keychain_path: &Path) -> PathBuf {
        let file_id = sanitize_state_filename(keychain_path);
        self.state_dir.join(format!("{file_id}.json"))
    }

    fn save_metadata(&self, metadata: &KeychainMetadata) -> Result<(), KeychainError> {
        fs::create_dir_all(&self.state_dir).map_err(|source| KeychainError::Io {
            path: self.state_dir.clone(),
            source,
        })?;
        let file_path = self.metadata_file_path(&metadata.path);
        let serialized = serde_json::to_string_pretty(metadata)?;
        fs::write(&file_path, serialized).map_err(|source| KeychainError::Io {
            path: file_path,
            source,
        })?;
        Ok(())
    }

    fn load_metadata_for_path(
        &self,
        keychain_path: &Path,
    ) -> Result<Option<KeychainMetadata>, KeychainError> {
        let direct = self.metadata_file_path(keychain_path);
        if direct.exists() {
            let content = fs::read_to_string(&direct).map_err(|source| KeychainError::Io {
                path: direct,
                source,
            })?;
            let meta: KeychainMetadata = serde_json::from_str(&content)?;
            return Ok(Some(meta));
        }

        // Fallback scan in case the path differed only by symlinks/normalization.
        for record in self.load_all_metadata()? {
            if paths_equivalent(&record.path, keychain_path) {
                return Ok(Some(record));
            }
        }
        Ok(None)
    }

    fn remove_metadata_for_path(&self, keychain_path: &Path) -> Result<(), KeychainError> {
        let direct = self.metadata_file_path(keychain_path);
        if direct.exists() {
            fs::remove_file(&direct).map_err(|source| KeychainError::Io {
                path: direct,
                source,
            })?;
            return Ok(());
        }

        if !self.state_dir.exists() {
            return Ok(());
        }
        for entry in fs::read_dir(&self.state_dir).map_err(|source| KeychainError::Io {
            path: self.state_dir.clone(),
            source,
        })? {
            let entry = entry.map_err(|source| KeychainError::Io {
                path: self.state_dir.clone(),
                source,
            })?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(content) = fs::read_to_string(&path)
                && let Ok(meta) = serde_json::from_str::<KeychainMetadata>(&content)
                && paths_equivalent(&meta.path, keychain_path)
            {
                let _ = fs::remove_file(&path);
            }
        }
        Ok(())
    }

    fn load_all_metadata(&self) -> Result<Vec<KeychainMetadata>, KeychainError> {
        if !self.state_dir.exists() {
            return Ok(Vec::new());
        }
        let mut records = Vec::new();
        for entry in fs::read_dir(&self.state_dir).map_err(|source| KeychainError::Io {
            path: self.state_dir.clone(),
            source,
        })? {
            let entry = entry.map_err(|source| KeychainError::Io {
                path: self.state_dir.clone(),
                source,
            })?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let content = fs::read_to_string(&path).map_err(|source| KeychainError::Io {
                path: path.clone(),
                source,
            })?;
            if let Ok(meta) = serde_json::from_str::<KeychainMetadata>(&content) {
                records.push(meta);
            }
        }
        records.sort_by(|a, b| {
            a.created_at_unix
                .cmp(&b.created_at_unix)
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(records)
    }
}

/// Returns the default key partition list (`apple-tool:`, `apple:`, `codesign:`).
pub fn default_partition_list() -> Vec<String> {
    DEFAULT_PARTITION_LIST
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

/// Returns the default trusted applications list for `security import -T`.
pub fn default_trusted_apps() -> Vec<String> {
    DEFAULT_TRUSTED_APPS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

/// Generates a 256-bit cryptographically random URL-safe password wrapped in [`Redacted`].
pub fn generate_random_password() -> Result<Redacted<String>, KeychainError> {
    let mut buf = [0u8; 32];
    getrandom::fill(&mut buf).map_err(|err| KeychainError::RandomGeneration(err.to_string()))?;
    Ok(Redacted::new(URL_SAFE_NO_PAD.encode(buf)))
}

/// Validates and normalizes a bare keychain name (appending `.keychain-db` when
/// no `.keychain` or `.keychain-db` suffix is present).
pub fn normalize_keychain_name(raw_name: &str) -> Result<String, KeychainError> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return Err(KeychainError::InvalidKeychainName {
            name: raw_name.to_string(),
            reason: "name must not be empty".into(),
        });
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
        return Err(KeychainError::InvalidKeychainName {
            name: raw_name.to_string(),
            reason:
                "name must not contain path separators or `..` (use `--path` for explicit paths)"
                    .into(),
        });
    }
    if trimmed.ends_with(".keychain-db") || trimmed.ends_with(".keychain") {
        Ok(trimmed.to_string())
    } else {
        Ok(format!("{trimmed}.keychain-db"))
    }
}

/// Returns `true` if the path refers to a protected macOS system or login keychain.
pub fn is_protected_keychain(path: &Path) -> bool {
    let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let lower = file_name.to_ascii_lowercase();
    PROTECTED_KEYCHAIN_NAMES
        .iter()
        .any(|protected| lower == *protected)
}

fn ensure_not_protected(path: &Path) -> Result<(), KeychainError> {
    if is_protected_keychain(path) {
        return Err(KeychainError::ProtectedKeychain {
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

/// Parses quoted paths emitted by `security list-keychains` or `security default-keychain`.
pub fn parse_keychain_list(stdout: &str) -> Vec<PathBuf> {
    stdout
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let unquoted = trimmed
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(trimmed);
            if unquoted.is_empty() {
                None
            } else {
                Some(PathBuf::from(unquoted))
            }
        })
        .collect()
}

/// Parses valid code signing identities from `security find-identity -v -p codesigning`.
pub fn parse_find_identity_output(stdout: &str) -> Vec<CodeSigningIdentity> {
    let mut identities = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some((index_part, rest)) = trimmed.split_once(')') else {
            continue;
        };
        if index_part.is_empty() || !index_part.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let rest = rest.trim_start();
        let mut parts = rest.splitn(2, char::is_whitespace);
        let Some(sha1) = parts.next() else {
            continue;
        };
        let Some(remainder) = parts.next() else {
            continue;
        };
        if sha1.len() != 40 || !sha1.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let remainder = remainder.trim();
        if let Some(after_open) = remainder.strip_prefix('"')
            && let Some(end_quote) = after_open.rfind('"')
        {
            let name = after_open[..end_quote].to_string();
            identities.push(CodeSigningIdentity {
                sha1: sha1.to_ascii_uppercase(),
                name,
            });
        }
    }
    identities
}

/// Produces a redacted human-readable representation of `security` arguments so
/// passwords passed via `-p`, `-P`, or `set-key-partition-list -k` are never
/// exposed in error messages or logs.
pub fn redact_security_args(args: &[OsString]) -> Vec<String> {
    let subcommand = args.first().and_then(|s| s.to_str()).unwrap_or_default();
    let mut out = Vec::with_capacity(args.len());
    let mut redact_next = false;

    for arg in args {
        let rendered = arg.to_string_lossy();
        if redact_next {
            out.push("[REDACTED]".to_string());
            redact_next = false;
            continue;
        }

        let flag = rendered.as_ref();
        let is_secret_flag = match subcommand {
            "create-keychain" | "unlock-keychain" => flag == "-p",
            "import" => flag == "-P",
            "set-key-partition-list" => flag == "-k",
            _ => flag == "-p" || flag == "-P",
        };
        if is_secret_flag {
            redact_next = true;
        }
        out.push(rendered.into_owned());
    }

    out
}

fn scrub_secrets(text: &str, secrets: &[&str]) -> String {
    let mut scrubbed = text.to_string();
    for secret in secrets {
        if !secret.is_empty() && scrubbed.contains(secret) {
            scrubbed = scrubbed.replace(secret, "[REDACTED]");
        }
    }
    scrubbed
}

fn build_keychain_settings_args(
    keychain_path: &Path,
    timeout_seconds: Option<u32>,
    lock_on_sleep: bool,
) -> Vec<OsString> {
    let mut args = vec![OsString::from("set-keychain-settings")];
    if lock_on_sleep {
        args.push(OsString::from("-l"));
    }
    if let Some(secs) = timeout_seconds {
        args.push(OsString::from("-u"));
        args.push(OsString::from("-t"));
        args.push(OsString::from(secs.to_string()));
    }
    args.push(keychain_path.as_os_str().to_owned());
    args
}

fn prepend_keychain_to_search_list(existing: &[PathBuf], new_keychain: &Path) -> Vec<PathBuf> {
    let mut updated = Vec::with_capacity(existing.len() + 1);
    updated.push(new_keychain.to_path_buf());
    for entry in existing {
        if !paths_equivalent(entry, new_keychain)
            && !updated.iter().any(|seen| paths_equivalent(seen, entry))
        {
            updated.push(entry.clone());
        }
    }
    updated
}

fn choose_restore_default_keychain(
    previous_default: Option<&Path>,
    remaining_search_list: &[PathBuf],
    deleted_keychain: &Path,
) -> Option<PathBuf> {
    if let Some(prev) = previous_default
        && !paths_equivalent(prev, deleted_keychain)
    {
        return Some(prev.to_path_buf());
    }

    if let Some(login) = remaining_search_list.iter().find(|entry| {
        entry
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| {
                name.eq_ignore_ascii_case("login.keychain-db")
                    || name.eq_ignore_ascii_case("login.keychain")
            })
    }) {
        return Some(login.clone());
    }

    remaining_search_list.first().cloned()
}

fn paths_equivalent(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let norm_a = normalize_macos_prefix(a);
    let norm_b = normalize_macos_prefix(b);
    if norm_a == norm_b {
        return true;
    }
    if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return ca == cb;
    }
    false
}

fn normalize_macos_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix("/private/var/") {
        return PathBuf::from(format!("/var/{rest}"));
    }
    if let Some(rest) = raw.strip_prefix("/private/tmp/") {
        return PathBuf::from(format!("/tmp/{rest}"));
    }
    path.to_path_buf()
}

fn is_already_exists_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("already exists") || lower.contains("errsecduplicatekeychain")
}

fn is_not_found_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("could not be found")
        || lower.contains("does not exist")
        || lower.contains("errsecnosuchkeychain")
}

fn keychain_display_name(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn sanitize_state_filename(path: &Path) -> String {
    // Include a short stable FNV-1a hash of the full path so two keychains with
    // the same filename in different directories do not collide in state_dir.
    let raw = normalize_macos_prefix(path).to_string_lossy().into_owned();
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in raw.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let stem: String = keychain_display_name(path)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{stem}-{hash:016x}")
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

fn user_home_dir() -> Option<PathBuf> {
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Some(PathBuf::from(home));
    }
    if let Ok(profile) = std::env::var("USERPROFILE")
        && !profile.trim().is_empty()
    {
        return Some(PathBuf::from(profile));
    }
    None
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD;
    use std::cell::RefCell;

    type MockHandler = Box<dyn Fn(&[String]) -> Result<SecurityCommandOutput, KeychainError>>;

    struct MockSecurityRunner {
        calls: RefCell<Vec<Vec<String>>>,
        handler: MockHandler,
    }

    impl MockSecurityRunner {
        fn new(
            handler: impl Fn(&[String]) -> Result<SecurityCommandOutput, KeychainError> + 'static,
        ) -> Self {
            Self {
                calls: RefCell::new(Vec::new()),
                handler: Box::new(handler),
            }
        }

        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.borrow().clone()
        }
    }

    impl SecurityRunner for MockSecurityRunner {
        fn run(&self, args: &[OsString]) -> Result<SecurityCommandOutput, KeychainError> {
            let strings: Vec<String> = args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            self.calls.borrow_mut().push(strings.clone());
            (self.handler)(&strings)
        }
    }

    fn ok_output(stdout: &str) -> Result<SecurityCommandOutput, KeychainError> {
        Ok(SecurityCommandOutput {
            success: true,
            exit_code: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
        })
    }

    fn err_output(exit_code: i32, stderr: &str) -> Result<SecurityCommandOutput, KeychainError> {
        Ok(SecurityCommandOutput {
            success: false,
            exit_code: Some(exit_code),
            stdout: String::new(),
            stderr: stderr.to_string(),
        })
    }

    #[test]
    fn normalize_keychain_name_appends_suffix_and_rejects_traversal() {
        assert_eq!(
            normalize_keychain_name("fastforge-build").unwrap(),
            "fastforge-build.keychain-db"
        );
        assert_eq!(
            normalize_keychain_name("ci.keychain-db").unwrap(),
            "ci.keychain-db"
        );
        assert_eq!(
            normalize_keychain_name("legacy.keychain").unwrap(),
            "legacy.keychain"
        );

        assert!(matches!(
            normalize_keychain_name(""),
            Err(KeychainError::InvalidKeychainName { .. })
        ));
        assert!(matches!(
            normalize_keychain_name("../evil"),
            Err(KeychainError::InvalidKeychainName { .. })
        ));
        assert!(matches!(
            normalize_keychain_name("dir/name"),
            Err(KeychainError::InvalidKeychainName { .. })
        ));
        assert!(matches!(
            normalize_keychain_name(r"dir\name"),
            Err(KeychainError::InvalidKeychainName { .. })
        ));
    }

    #[test]
    fn protected_keychains_are_detected_case_insensitively() {
        assert!(is_protected_keychain(Path::new(
            "/Users/runner/Library/Keychains/login.keychain-db"
        )));
        assert!(is_protected_keychain(Path::new(
            "/Users/runner/Library/Keychains/Login.keychain"
        )));
        assert!(is_protected_keychain(Path::new(
            "/Library/Keychains/System.keychain"
        )));
        assert!(!is_protected_keychain(Path::new(
            "/Users/runner/Library/Keychains/fastforge-build.keychain-db"
        )));
    }

    #[test]
    fn parse_keychain_list_handles_spaces_and_quotes() {
        let output = r#"
    "/Users/Jane Doe/Library/Keychains/login.keychain-db"
    "/Library/Keychains/System.keychain"
"#;
        assert_eq!(
            parse_keychain_list(output),
            vec![
                PathBuf::from("/Users/Jane Doe/Library/Keychains/login.keychain-db"),
                PathBuf::from("/Library/Keychains/System.keychain"),
            ]
        );
    }

    #[test]
    fn parse_find_identity_output_extracts_valid_identities() {
        let output = r#"
  1) 0123456789abcdef0123456789abcdef01234567 "Developer ID Application: Acme Inc (TEAM123456)"
  2) FEDCBA9876543210FEDCBA9876543210FEDCBA98 "Apple Distribution: Acme Inc (TEAM123456)"
     2 valid identities found
"#;
        let ids = parse_find_identity_output(output);
        assert_eq!(
            ids,
            vec![
                CodeSigningIdentity {
                    sha1: "0123456789ABCDEF0123456789ABCDEF01234567".into(),
                    name: "Developer ID Application: Acme Inc (TEAM123456)".into(),
                },
                CodeSigningIdentity {
                    sha1: "FEDCBA9876543210FEDCBA9876543210FEDCBA98".into(),
                    name: "Apple Distribution: Acme Inc (TEAM123456)".into(),
                },
            ]
        );
        assert!(parse_find_identity_output("     0 valid identities found\n").is_empty());
    }

    #[test]
    fn redact_security_args_masks_all_password_flags() {
        let create = redact_security_args(&[
            "create-keychain".into(),
            "-p".into(),
            "kc-secret".into(),
            "/tmp/ci.keychain-db".into(),
        ]);
        assert_eq!(
            create,
            vec!["create-keychain", "-p", "[REDACTED]", "/tmp/ci.keychain-db"]
        );

        let import = redact_security_args(&[
            "import".into(),
            "/tmp/cert.p12".into(),
            "-k".into(),
            "/tmp/ci.keychain-db".into(),
            "-P".into(),
            "p12-secret".into(),
        ]);
        assert_eq!(
            import,
            vec![
                "import",
                "/tmp/cert.p12",
                "-k",
                "/tmp/ci.keychain-db",
                "-P",
                "[REDACTED]",
            ]
        );

        let partition = redact_security_args(&[
            "set-key-partition-list".into(),
            "-S".into(),
            "apple-tool:,apple:,codesign:".into(),
            "-s".into(),
            "-k".into(),
            "kc-secret".into(),
            "/tmp/ci.keychain-db".into(),
        ]);
        assert_eq!(
            partition,
            vec![
                "set-key-partition-list",
                "-S",
                "apple-tool:,apple:,codesign:",
                "-s",
                "-k",
                "[REDACTED]",
                "/tmp/ci.keychain-db",
            ]
        );
    }

    #[test]
    fn generate_random_password_produces_distinct_redacted_values() {
        let a = generate_random_password().unwrap();
        let b = generate_random_password().unwrap();
        assert_eq!(format!("{a:?}"), "[REDACTED]");
        assert_eq!(format!("{a}"), "[REDACTED]");
        assert!(a.len() >= 32);
        assert_ne!(a.expose_str(), b.expose_str());
    }

    #[test]
    fn init_with_base64_p12_executes_full_ci_sequence_and_persists_non_secret_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let keychains_dir = tmp.path().join("Keychains");
        let state_dir = tmp.path().join("state");
        let kc_path = keychains_dir.join("fastforge-build.keychain-db");
        let kc_str = kc_path.to_string_lossy().into_owned();
        let login_kc = "/Users/runner/Library/Keychains/login.keychain-db";

        let observed_temp_p12: std::rc::Rc<RefCell<Option<PathBuf>>> =
            std::rc::Rc::new(RefCell::new(None));
        let observed_clone = std::rc::Rc::clone(&observed_temp_p12);

        let runner = MockSecurityRunner::new(move |args| match args[0].as_str() {
            "default-keychain" if !args.iter().any(|a| a == "-s") => {
                ok_output(&format!("    \"{login_kc}\"\n"))
            }
            "list-keychains" if !args.iter().any(|a| a == "-s") => ok_output(&format!(
                "    \"{login_kc}\"\n    \"/Library/Keychains/System.keychain\"\n"
            )),
            "import" => {
                let p12 = PathBuf::from(&args[1]);
                assert!(
                    p12.exists(),
                    "temporary .p12 file must exist during security import"
                );
                assert_eq!(fs::read(&p12).unwrap(), b"fake-p12-bytes");
                *observed_clone.borrow_mut() = Some(p12);
                ok_output("1 identity imported.\n")
            }
            "find-identity" => ok_output(
                "  1) AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA \"Developer ID Application: Test (TEAM01)\"\n     1 valid identities found\n",
            ),
            _ => ok_output(""),
        });

        let manager =
            KeychainManager::with_runner_and_dirs(runner, keychains_dir, state_dir.clone());
        let mut opts = KeychainInitOptions::new(kc_path.clone());
        opts.password = Some(Redacted::new("super-kc-password".into()));
        opts.certificates.push(CertificateImport::new(
            SecretInput::from_base64(STANDARD.encode(b"fake-p12-bytes")),
            Some(Redacted::new("super-p12-password".into())),
        ));

        let result = manager.init(&opts).unwrap();
        assert_eq!(result.name, "fastforge-build.keychain-db");
        assert_eq!(result.path, kc_path);
        assert!(result.set_default);
        assert_eq!(
            result.previous_default_keychain,
            Some(PathBuf::from(login_kc))
        );
        assert_eq!(result.imported_certificates, 1);
        assert!(result.partition_list_applied);
        assert_eq!(result.identities.len(), 1);
        assert_eq!(
            result.identities[0].name,
            "Developer ID Application: Test (TEAM01)"
        );

        // Verify temporary .p12 file was cleaned up immediately after import.
        let temp_p12_path = observed_temp_p12.borrow().clone().unwrap();
        assert!(
            !temp_p12_path.exists(),
            "TempSecretFile must be wiped and deleted after security import"
        );

        // Verify exact security invocation sequence.
        let calls = manager.runner().calls();
        assert_eq!(calls[0], vec!["default-keychain", "-d", "user"]);
        assert_eq!(calls[1], vec!["list-keychains", "-d", "user"]);
        assert_eq!(
            calls[2],
            vec!["create-keychain", "-p", "super-kc-password", &kc_str]
        );
        assert_eq!(calls[3], vec!["set-keychain-settings", &kc_str]);
        assert_eq!(
            calls[4],
            vec!["unlock-keychain", "-p", "super-kc-password", &kc_str]
        );
        assert_eq!(
            calls[5],
            vec![
                "list-keychains",
                "-d",
                "user",
                "-s",
                &kc_str,
                login_kc,
                "/Library/Keychains/System.keychain"
            ]
        );
        assert_eq!(
            calls[6],
            vec!["default-keychain", "-d", "user", "-s", &kc_str]
        );
        assert_eq!(calls[7][0], "import");
        assert!(calls[7].contains(&"-f".to_string()));
        assert!(calls[7].contains(&"pkcs12".to_string()));
        assert!(calls[7].contains(&"-P".to_string()));
        assert!(calls[7].contains(&"super-p12-password".to_string()));
        assert!(calls[7].contains(&"-A".to_string()));
        assert!(calls[7].contains(&"/usr/bin/codesign".to_string()));
        assert_eq!(
            calls[8],
            vec![
                "set-key-partition-list",
                "-S",
                "apple-tool:,apple:,codesign:",
                "-s",
                "-k",
                "super-kc-password",
                &kc_str,
            ]
        );
        assert_eq!(
            calls[9],
            vec!["find-identity", "-v", "-p", "codesigning", &kc_str]
        );

        // Verify persisted metadata NEVER contains any passwords.
        let state_files: Vec<_> = fs::read_dir(&state_dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(state_files.len(), 1);
        let raw_meta = fs::read_to_string(&state_files[0]).unwrap();
        assert!(!raw_meta.contains("super-kc-password"));
        assert!(!raw_meta.contains("super-p12-password"));
        assert!(!raw_meta.contains("fake-p12-bytes"));
    }

    #[test]
    fn init_with_timeout_lock_on_sleep_no_default_and_recreate() {
        let tmp = tempfile::tempdir().unwrap();
        let kc_path = tmp.path().join("Keychains/custom.keychain-db");
        let kc_str = kc_path.to_string_lossy().into_owned();

        let runner = MockSecurityRunner::new(|args| match args[0].as_str() {
            "delete-keychain" => err_output(
                50,
                "security: SecKeychainDelete: The specified keychain could not be found.",
            ),
            "default-keychain" => {
                ok_output("    \"/Users/runner/Library/Keychains/login.keychain-db\"\n")
            }
            "list-keychains" if !args.iter().any(|a| a == "-s") => {
                ok_output("    \"/Users/runner/Library/Keychains/login.keychain-db\"\n")
            }
            "find-identity" => ok_output("     0 valid identities found\n"),
            _ => ok_output(""),
        });

        let manager = KeychainManager::with_runner_and_dirs(
            runner,
            tmp.path().join("Keychains"),
            tmp.path().join("state"),
        );
        let mut opts = KeychainInitOptions::new(kc_path);
        opts.timeout_seconds = Some(3600);
        opts.lock_on_sleep = true;
        opts.set_default = false;
        opts.recreate = true;

        let res = manager.init(&opts).unwrap();
        assert!(!res.set_default);
        assert_eq!(res.imported_certificates, 0);
        assert!(!res.partition_list_applied);

        let calls = manager.runner().calls();
        assert_eq!(calls[2], vec!["delete-keychain", &kc_str]);
        assert_eq!(calls[3][0], "create-keychain");
        assert_eq!(
            calls[4],
            vec!["set-keychain-settings", "-l", "-u", "-t", "3600", &kc_str]
        );
        assert!(
            !calls
                .iter()
                .any(|c| c[0] == "default-keychain" && c.iter().any(|a| a == "-s"))
        );
        assert!(!calls.iter().any(|c| c[0] == "set-key-partition-list"));
    }

    #[test]
    fn init_reports_already_exists_without_recreate() {
        let tmp = tempfile::tempdir().unwrap();
        let kc_path = tmp.path().join("Keychains/existing.keychain-db");
        let runner = MockSecurityRunner::new(|args| match args[0].as_str() {
            "create-keychain" => err_output(
                48,
                "security: SecKeychainCreate: A keychain with the same name already exists.",
            ),
            _ => ok_output(""),
        });
        let manager = KeychainManager::with_runner_and_dirs(
            runner,
            tmp.path().join("Keychains"),
            tmp.path().join("state"),
        );
        let opts = KeychainInitOptions::new(kc_path.clone());
        let err = manager.init(&opts).unwrap_err();
        assert!(matches!(err, KeychainError::AlreadyExists { path } if path == kc_path));
    }

    #[test]
    fn init_rolls_back_and_redacts_secrets_when_import_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let kc_path = tmp.path().join("Keychains/rollback.keychain-db");
        let state_dir = tmp.path().join("state");
        let login_kc = "/Users/runner/Library/Keychains/login.keychain-db";

        let runner = MockSecurityRunner::new(move |args| match args[0].as_str() {
            "default-keychain" if !args.iter().any(|a| a == "-s") => {
                ok_output(&format!("    \"{login_kc}\"\n"))
            }
            "list-keychains" if !args.iter().any(|a| a == "-s") => {
                ok_output(&format!("    \"{login_kc}\"\n"))
            }
            "import" => err_output(
                1,
                "security: SecKeychainItemImport: MAC verification failed during PKCS12 import (wrong password: TOP_SECRET_P12_PASS)",
            ),
            _ => ok_output(""),
        });

        let manager = KeychainManager::with_runner_and_dirs(
            runner,
            tmp.path().join("Keychains"),
            state_dir.clone(),
        );
        let mut opts = KeychainInitOptions::new(kc_path.clone());
        opts.password = Some(Redacted::new("TOP_SECRET_KC_PASS".into()));
        opts.certificates.push(CertificateImport::new(
            SecretInput::from_base64(STANDARD.encode(b"p12")),
            Some(Redacted::new("TOP_SECRET_P12_PASS".into())),
        ));

        let err = manager.init(&opts).unwrap_err();
        let rendered = format!("{err} | {err:?}");
        assert!(!rendered.contains("TOP_SECRET_KC_PASS"));
        assert!(!rendered.contains("TOP_SECRET_P12_PASS"));
        assert!(rendered.contains("[REDACTED]"));

        // Verify rollback restored default keychain, search list, and deleted temp keychain.
        let calls = manager.runner().calls();
        let kc_str = kc_path.to_string_lossy().into_owned();
        assert!(calls.contains(&vec![
            "default-keychain".into(),
            "-d".into(),
            "user".into(),
            "-s".into(),
            login_kc.into(),
        ]));
        assert!(calls.contains(&vec![
            "list-keychains".into(),
            "-d".into(),
            "user".into(),
            "-s".into(),
            login_kc.into(),
        ]));
        assert!(calls.contains(&vec!["delete-keychain".into(), kc_str]));
        assert!(!state_dir.exists() || fs::read_dir(&state_dir).unwrap().next().is_none());
    }

    #[test]
    fn import_requires_keychain_password_for_pkcs12_unless_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let kc_path = tmp.path().join("Keychains/ci.keychain-db");
        let runner = MockSecurityRunner::new(|args| match args[0].as_str() {
            "find-identity" => ok_output("     0 valid identities found\n"),
            _ => ok_output(""),
        });
        let manager = KeychainManager::with_runner_and_dirs(
            runner,
            tmp.path().join("Keychains"),
            tmp.path().join("state"),
        );

        let cert = CertificateImport::new(
            SecretInput::from_base64(STANDARD.encode(b"p12-data")),
            Some(Redacted::new("p12-pass".into())),
        );
        let opts = KeychainImportOptions::new(kc_path.clone(), vec![cert.clone()]);
        assert!(matches!(
            manager.import(&opts),
            Err(KeychainError::MissingKeychainPassword)
        ));

        // With password supplied, unlock + import + set-key-partition-list run.
        let mut opts_with_pw = KeychainImportOptions::new(kc_path.clone(), vec![cert.clone()]);
        opts_with_pw.keychain_password = Some(Redacted::new("kc-pass".into()));
        let res = manager.import(&opts_with_pw).unwrap();
        assert_eq!(res.imported_certificates, 1);
        assert!(res.partition_list_applied);

        // X.509 .cer file does not require a keychain password or partition list.
        let cer_path = tmp.path().join("wwdr.cer");
        fs::write(&cer_path, b"der-bytes").unwrap();
        let cer_import = CertificateImport::new(SecretInput::from_path(&cer_path), None);
        let cer_opts = KeychainImportOptions::new(kc_path, vec![cer_import]);
        let cer_res = manager.import(&cer_opts).unwrap();
        assert_eq!(cer_res.imported_certificates, 1);
        assert!(!cer_res.partition_list_applied);
    }

    #[test]
    fn delete_restores_previous_default_updates_search_list_and_cleans_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let keychains_dir = tmp.path().join("Keychains");
        let state_dir = tmp.path().join("state");
        let kc_path = keychains_dir.join("fastforge-build.keychain-db");
        let kc_str = kc_path.to_string_lossy().into_owned();
        let login_kc = "/Users/runner/Library/Keychains/login.keychain-db";

        let kc_for_mock = kc_str.clone();
        let runner = MockSecurityRunner::new(move |args| match args[0].as_str() {
            "default-keychain" if !args.iter().any(|a| a == "-s") => {
                ok_output(&format!("    \"{kc_for_mock}\"\n"))
            }
            "list-keychains" if !args.iter().any(|a| a == "-s") => {
                ok_output(&format!("    \"{kc_for_mock}\"\n    \"{login_kc}\"\n"))
            }
            _ => ok_output(""),
        });

        let manager =
            KeychainManager::with_runner_and_dirs(runner, keychains_dir, state_dir.clone());
        manager
            .save_metadata(&KeychainMetadata {
                name: "fastforge-build.keychain-db".into(),
                path: kc_path.clone(),
                set_default: true,
                previous_default_keychain: Some(PathBuf::from(login_kc)),
                created_at_unix: 1_700_000_000,
            })
            .unwrap();

        let result = manager
            .delete(&KeychainDeleteOptions {
                keychain_path: kc_path,
                ignore_missing: false,
            })
            .unwrap();

        assert!(result.deleted);
        assert_eq!(
            result.restored_default_keychain,
            Some(PathBuf::from(login_kc))
        );

        let calls = manager.runner().calls();
        assert!(calls.contains(&vec![
            "default-keychain".into(),
            "-d".into(),
            "user".into(),
            "-s".into(),
            login_kc.into(),
        ]));
        assert!(calls.contains(&vec![
            "list-keychains".into(),
            "-d".into(),
            "user".into(),
            "-s".into(),
            login_kc.into(),
        ]));
        assert!(calls.contains(&vec!["delete-keychain".into(), kc_str]));
        assert!(manager.load_all_metadata().unwrap().is_empty());
    }

    #[test]
    fn delete_ignore_missing_and_protected_keychain_guards() {
        let tmp = tempfile::tempdir().unwrap();
        let runner = MockSecurityRunner::new(|args| match args[0].as_str() {
            "delete-keychain" => err_output(
                50,
                "security: SecKeychainDelete: The specified keychain could not be found.",
            ),
            _ => ok_output(""),
        });
        let manager = KeychainManager::with_runner_and_dirs(
            runner,
            tmp.path().join("Keychains"),
            tmp.path().join("state"),
        );

        // Protected login keychain must always be rejected.
        let protected = manager.delete(&KeychainDeleteOptions {
            keychain_path: PathBuf::from("/Users/runner/Library/Keychains/login.keychain-db"),
            ignore_missing: true,
        });
        assert!(matches!(
            protected,
            Err(KeychainError::ProtectedKeychain { .. })
        ));

        // Missing keychain fails by default.
        let missing = manager.delete(&KeychainDeleteOptions {
            keychain_path: tmp.path().join("Keychains/absent.keychain-db"),
            ignore_missing: false,
        });
        assert!(matches!(missing, Err(KeychainError::NotFound { .. })));

        // Missing keychain succeeds when ignore_missing is true.
        let ignored = manager
            .delete(&KeychainDeleteOptions {
                keychain_path: tmp.path().join("Keychains/absent.keychain-db"),
                ignore_missing: true,
            })
            .unwrap();
        assert!(!ignored.deleted);
    }

    #[test]
    fn list_and_delete_all_manage_multiple_keychains() {
        let tmp = tempfile::tempdir().unwrap();
        let keychains_dir = tmp.path().join("Keychains");
        let state_dir = tmp.path().join("state");
        let kc1 = keychains_dir.join("ci-1.keychain-db");
        let kc2 = keychains_dir.join("ci-2.keychain-db");

        let runner = MockSecurityRunner::new(|args| match args[0].as_str() {
            "default-keychain" if !args.iter().any(|a| a == "-s") => {
                ok_output("    \"/Users/runner/Library/Keychains/login.keychain-db\"\n")
            }
            "list-keychains" if !args.iter().any(|a| a == "-s") => {
                ok_output("    \"/Users/runner/Library/Keychains/login.keychain-db\"\n")
            }
            "find-identity" => ok_output(
                "  1) 1111111111111111111111111111111111111111 \"Apple Development: Dev (TEAM1)\"\n     1 valid identities found\n",
            ),
            _ => ok_output(""),
        });
        let manager = KeychainManager::with_runner_and_dirs(runner, keychains_dir, state_dir);
        manager
            .save_metadata(&KeychainMetadata {
                name: "ci-1.keychain-db".into(),
                path: kc1,
                set_default: false,
                previous_default_keychain: None,
                created_at_unix: 100,
            })
            .unwrap();
        manager
            .save_metadata(&KeychainMetadata {
                name: "ci-2.keychain-db".into(),
                path: kc2,
                set_default: false,
                previous_default_keychain: None,
                created_at_unix: 200,
            })
            .unwrap();

        let status = manager.list(None).unwrap();
        assert_eq!(status.managed_keychains.len(), 2);
        assert_eq!(status.identities.len(), 1);

        let deleted = manager.delete_all(true).unwrap();
        assert_eq!(deleted.len(), 2);
        assert!(deleted.iter().all(|r| r.deleted));
        assert!(manager.list(None).unwrap().managed_keychains.is_empty());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn system_security_runner_reports_unsupported_platform_outside_macos() {
        let runner = SystemSecurityRunner;
        let err = runner.run(&[OsString::from("list-keychains")]).unwrap_err();
        assert!(matches!(err, KeychainError::UnsupportedPlatform));
    }
}
