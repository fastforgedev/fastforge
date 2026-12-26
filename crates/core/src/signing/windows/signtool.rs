//! Windows Authenticode signing (`signtool.exe`), Azure Trusted Signing, and
//! custom `sign-command` hook execution shared across Windows packagers (EXE,
//! MSIX, and future MSI/NSIS targets).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::Builder;
use thiserror::Error;

use crate::packager::PackageError;
use crate::path_expansion::path_expansion;
use crate::signing::{Redacted, SecretError, SecretInput, TempSecretFile};

/// Default digest algorithm for Authenticode signing and RFC3161 timestamps.
pub const DEFAULT_DIGEST_ALGORITHM: &str = "SHA256";

/// Default RFC3161 timestamp server used for Windows Authenticode EXE signing.
pub const DEFAULT_AUTHENTICODE_TIMESTAMP_URL: &str = "http://timestamp.digicert.com";

/// Default RFC3161 timestamp server required by Microsoft Azure Trusted Signing.
pub const AZURE_TRUSTED_SIGNING_DEFAULT_TIMESTAMP_URL: &str = "http://timestamp.acs.microsoft.com";

/// Default filename of the Azure Trusted Signing client dlib.
pub const AZURE_SIGNING_DLIB_FILENAME: &str = "Azure.CodeSigning.Dlib.dll";

/// Environment variable set to the target artifact path when invoking custom
/// `sign-command` hooks.
pub const FASTFORGE_SIGN_FILE_ENV: &str = "FASTFORGE_SIGN_FILE";

/// Errors returned while resolving Windows SDK tools or executing Windows code
/// signing backends.
#[derive(Debug, Error)]
pub enum SignToolError {
    #[error("missing tool: {0}")]
    MissingTool(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("invalid Windows signing configuration: {0}")]
    InvalidConfig(String),

    #[error("command '{command}' failed: {stderr}")]
    CommandFailed { command: String, stderr: String },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("secret error: {0}")]
    Secret(#[from] SecretError),
}

impl From<SignToolError> for PackageError {
    fn from(value: SignToolError) -> Self {
        match value {
            SignToolError::MissingTool(msg) => PackageError::MissingTool(msg),
            SignToolError::NotFound(msg) => PackageError::NotFound(msg),
            SignToolError::InvalidConfig(msg) => PackageError::General(msg),
            SignToolError::CommandFailed { command, stderr } => {
                PackageError::CommandFailed { command, stderr }
            }
            SignToolError::Io(err) => PackageError::Io(err),
            SignToolError::Secret(err) => PackageError::General(err.to_string()),
        }
    }
}

/// Captured output from executing `signtool` or a custom signing hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Abstraction over external process execution so all signing backends can be
/// tested deterministically on Windows, Linux, and macOS.
pub trait CommandRunner {
    fn run(
        &self,
        program: &OsStr,
        args: &[OsString],
        env: &HashMap<String, String>,
    ) -> Result<CommandOutput, SignToolError>;

    /// Executes a shell command string (`cmd.exe /S /C "<command>"` via
    /// `raw_arg` on Windows so inner quotes are preserved verbatim, or
    /// `sh -c <command>` on Unix).
    fn run_shell(
        &self,
        command: &str,
        env: &HashMap<String, String>,
    ) -> Result<CommandOutput, SignToolError> {
        #[cfg(windows)]
        {
            self.run(
                OsStr::new("cmd.exe"),
                &[
                    OsString::from("/S"),
                    OsString::from("/C"),
                    OsString::from(command),
                ],
                env,
            )
        }
        #[cfg(not(windows))]
        {
            self.run(
                OsStr::new("sh"),
                &[OsString::from("-c"), OsString::from(command)],
                env,
            )
        }
    }
}

/// Production [`CommandRunner`] executing child processes directly.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCommandRunner;

impl CommandRunner for SystemCommandRunner {
    fn run(
        &self,
        program: &OsStr,
        args: &[OsString],
        env: &HashMap<String, String>,
    ) -> Result<CommandOutput, SignToolError> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        cmd.envs(env);
        let output = cmd.output().map_err(|err| {
            SignToolError::MissingTool(format!("{}: {err}", program.to_string_lossy()))
        })?;
        Ok(CommandOutput {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn run_shell(
        &self,
        command: &str,
        env: &HashMap<String, String>,
    ) -> Result<CommandOutput, SignToolError> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;

            // Use `raw_arg` with `/S /C "<command>"` so Rust's CRT argument
            // quoting does not escape inner `"` into `\"` (which `cmd.exe` does
            // not unescape).
            let mut cmd = Command::new("cmd.exe");
            cmd.args(["/S", "/C"])
                .raw_arg(format!("\"{command}\""))
                .envs(env);
            let output = cmd
                .output()
                .map_err(|err| SignToolError::MissingTool(format!("cmd.exe: {err}")))?;
            Ok(CommandOutput {
                success: output.status.success(),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            })
        }

        #[cfg(not(windows))]
        {
            self.run(
                OsStr::new("sh"),
                &[OsString::from("-c"), OsString::from(command)],
                env,
            )
        }
    }
}

/// Local or Base64 `.pfx`/`.p12` certificate signing configuration.
#[derive(Debug, Clone)]
pub struct PfxSigningConfig {
    pub certificate: SecretInput,
    pub password: Option<Redacted<String>>,
    pub digest_algorithm: String,
    pub timestamp_url: Option<String>,
    pub description: Option<String>,
    pub description_url: Option<String>,
}

impl PfxSigningConfig {
    /// Creates a PFX configuration using SHA-256 and no timestamp server by default.
    pub fn new(certificate: SecretInput, password: Option<Redacted<String>>) -> Self {
        Self {
            certificate,
            password,
            digest_algorithm: DEFAULT_DIGEST_ALGORITHM.to_string(),
            timestamp_url: None,
            description: None,
            description_url: None,
        }
    }
}

/// Microsoft Azure Trusted Signing configuration (formerly Azure Code Signing).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AzureTrustedSigningConfig {
    /// Regional Trusted Signing endpoint URL (e.g. `https://eus.codesigning.azure.net/`).
    pub endpoint: String,
    /// Trusted Signing account name.
    pub code_signing_account_name: String,
    /// Certificate profile name inside the Trusted Signing account.
    pub certificate_profile_name: String,
    /// Optional explicit path to `Azure.CodeSigning.Dlib.dll`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dlib_path: Option<PathBuf>,
    /// RFC3161 timestamp server URL (defaults to `http://timestamp.acs.microsoft.com`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_url: Option<String>,
    /// Digest algorithm (defaults to `SHA256`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest_algorithm: Option<String>,
    /// Optional correlation ID recorded in `metadata.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    /// Optional Azure Identity credential types to exclude (e.g. `ManagedIdentityCredential`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_credentials: Option<Vec<String>>,
}

/// JSON payload written to `/dmdf <metadata.json>` for `Azure.CodeSigning.Dlib.dll`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AzureTrustedSigningMetadata {
    pub endpoint: String,
    pub code_signing_account_name: String,
    pub certificate_profile_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclude_credentials: Option<Vec<String>>,
}

impl AzureTrustedSigningConfig {
    /// Validates required Azure Trusted Signing settings.
    pub fn validate(&self) -> Result<(), SignToolError> {
        if self.endpoint.trim().is_empty() {
            return Err(SignToolError::InvalidConfig(
                "Azure Trusted Signing requires `AZURE_TRUSTED_SIGNING_ENDPOINT` (or `azure_trusted_signing.endpoint`)."
                    .into(),
            ));
        }
        if self.code_signing_account_name.trim().is_empty() {
            return Err(SignToolError::InvalidConfig(
                "Azure Trusted Signing requires `AZURE_TRUSTED_SIGNING_ACCOUNT_NAME` (or `azure_trusted_signing.account_name`)."
                    .into(),
            ));
        }
        if self.certificate_profile_name.trim().is_empty() {
            return Err(SignToolError::InvalidConfig(
                "Azure Trusted Signing requires `AZURE_TRUSTED_SIGNING_CERTIFICATE_PROFILE_NAME` (or `azure_trusted_signing.certificate_profile_name`)."
                    .into(),
            ));
        }
        Ok(())
    }

    /// Builds the `metadata.json` document consumed by `Azure.CodeSigning.Dlib.dll`.
    pub fn to_metadata(&self) -> AzureTrustedSigningMetadata {
        AzureTrustedSigningMetadata {
            endpoint: self.endpoint.trim().to_string(),
            code_signing_account_name: self.code_signing_account_name.trim().to_string(),
            certificate_profile_name: self.certificate_profile_name.trim().to_string(),
            correlation_id: self
                .correlation_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
            exclude_credentials: self
                .exclude_credentials
                .as_ref()
                .filter(|list| !list.is_empty())
                .cloned(),
        }
    }
}

/// Concrete Windows Authenticode signing backend.
#[derive(Debug, Clone)]
pub enum WindowsSignBackend {
    /// Local or Base64 `.pfx` certificate signed with `signtool.exe`.
    Pfx(PfxSigningConfig),
    /// Raw `signtool sign` options (preserving legacy `signtool_options`).
    SignToolOptions { options: String },
    /// Microsoft Azure Trusted Signing via `signtool.exe /dlib ... /dmdf ...`.
    AzureTrustedSigning(AzureTrustedSigningConfig),
    /// Custom external signing command template supporting `{file}` placeholder
    /// (DigiCert KeyLocker, SignPath, AWS KMS, JSign, etc.).
    CustomCommand { command: String },
}

/// Declarative inputs gathered from packager config and environment to resolve
/// a [`WindowsSignBackend`] consistently across EXE, MSIX, MSI, and NSIS.
#[derive(Debug, Default, Clone)]
pub struct WindowsSigningLookup {
    /// Explicit packager-level override for PFX certificate path.
    pub explicit_certificate_path: Option<String>,
    /// Explicit packager-level override for PFX certificate password.
    pub explicit_certificate_password: Option<String>,
    /// Format-specific `make_config.yaml` values.
    pub config_certificate_path: Option<String>,
    pub config_certificate_password: Option<String>,
    pub config_signtool_options: Option<String>,
    pub config_sign_command: Option<String>,
    pub config_timestamp_url: Option<String>,
    pub config_azure: Option<AzureTrustedSigningConfig>,
    /// Default timestamp URL used for PFX signing when no explicit timestamp is
    /// configured (`Some(DEFAULT_AUTHENTICODE_TIMESTAMP_URL)` for EXE; `None`
    /// for MSIX to preserve backwards-compatible local dev signing).
    pub default_timestamp_url: Option<String>,
    /// Optional Authenticode `/d` description for PFX signing.
    pub description: Option<String>,
    /// Optional Authenticode `/du` description URL for PFX signing.
    pub description_url: Option<String>,
}

/// Resolves the active [`WindowsSignBackend`] for a Windows packaging format
/// (`format_prefix` e.g. `"EXE"`, `"MSIX"`, `"MSI"`, `"NSIS"`).
///
/// Lookup function `get_var` resolves a variable name from project/package
/// overrides followed by process environment.
///
/// Precedence:
/// 1. Custom `sign-command` (`<FORMAT>_SIGN_COMMAND`, `WINDOWS_SIGN_COMMAND`, or config `sign_command`)
/// 2. Raw `signtool_options` (`<FORMAT>_SIGNTOOL_OPTIONS`, `WINDOWS_SIGNTOOL_OPTIONS`, or config `signtool_options`)
/// 3. Explicit / env / config PFX certificate (path or Base64)
/// 4. Azure Trusted Signing (`AZURE_TRUSTED_SIGNING_*` or config `azure_trusted_signing`)
pub fn resolve_windows_signing_backend<F>(
    format_prefix: &str,
    lookup: &WindowsSigningLookup,
    get_var: F,
) -> Result<Option<WindowsSignBackend>, SignToolError>
where
    F: Fn(&str) -> Option<String>,
{
    let non_empty = |val: Option<String>| val.filter(|s| !s.trim().is_empty());
    let format_var = |suffix: &str| {
        non_empty(get_var(&format!("{format_prefix}_{suffix}")))
            .or_else(|| non_empty(get_var(&format!("WINDOWS_{suffix}"))))
    };

    // 1. Custom sign-command hook
    if let Some(command) =
        format_var("SIGN_COMMAND").or_else(|| non_empty(lookup.config_sign_command.clone()))
    {
        return Ok(Some(WindowsSignBackend::CustomCommand { command }));
    }

    // 2. Raw signtool_options
    if let Some(options) =
        format_var("SIGNTOOL_OPTIONS").or_else(|| non_empty(lookup.config_signtool_options.clone()))
    {
        return Ok(Some(WindowsSignBackend::SignToolOptions { options }));
    }

    // Resolve optional timestamp URL (empty string or "none" explicitly disables default timestamping).
    let raw_timestamp = format_var("TIMESTAMP_URL")
        .or_else(|| non_empty(get_var("SIGNING_TIMESTAMP_URL")))
        .or_else(|| lookup.config_timestamp_url.clone());
    let resolved_timestamp = match raw_timestamp {
        Some(ts) => {
            let trimmed = ts.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        None => lookup.default_timestamp_url.clone(),
    };

    // 3. PFX certificate (explicit path > env path > config path > env base64)
    let cert_password = non_empty(lookup.explicit_certificate_password.clone())
        .or_else(|| format_var("CERTIFICATE_PASSWORD"))
        .or_else(|| lookup.config_certificate_password.clone())
        .map(Redacted::new);

    let cert_input = non_empty(lookup.explicit_certificate_path.clone())
        .or_else(|| format_var("CERTIFICATE_PATH"))
        .or_else(|| non_empty(lookup.config_certificate_path.clone()))
        .map(SecretInput::from_path)
        .or_else(|| format_var("CERTIFICATE_BASE64").map(SecretInput::from_base64));

    if let Some(certificate) = cert_input {
        let mut pfx = PfxSigningConfig::new(certificate, cert_password);
        pfx.timestamp_url = resolved_timestamp;
        pfx.description = lookup.description.clone();
        pfx.description_url = lookup.description_url.clone();
        return Ok(Some(WindowsSignBackend::Pfx(pfx)));
    }

    // 4. Azure Trusted Signing
    let env_endpoint = non_empty(get_var("AZURE_TRUSTED_SIGNING_ENDPOINT"));
    let env_account = non_empty(get_var("AZURE_TRUSTED_SIGNING_ACCOUNT_NAME"))
        .or_else(|| non_empty(get_var("AZURE_TRUSTED_SIGNING_ACCOUNT")));
    let env_profile = non_empty(get_var("AZURE_TRUSTED_SIGNING_CERTIFICATE_PROFILE_NAME"))
        .or_else(|| non_empty(get_var("AZURE_TRUSTED_SIGNING_PROFILE_NAME")))
        .or_else(|| non_empty(get_var("AZURE_TRUSTED_SIGNING_CERTIFICATE_PROFILE")));
    let env_dlib = non_empty(get_var("AZURE_TRUSTED_SIGNING_DLIB_PATH")).map(PathBuf::from);
    let env_ts_url = non_empty(get_var("AZURE_TRUSTED_SIGNING_TIMESTAMP_URL"));
    let env_corr = non_empty(get_var("AZURE_TRUSTED_SIGNING_CORRELATION_ID"));
    let env_exclude = non_empty(get_var("AZURE_TRUSTED_SIGNING_EXCLUDE_CREDENTIALS")).map(|raw| {
        raw.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect::<Vec<_>>()
    });

    let any_azure_env = env_endpoint.is_some()
        || env_account.is_some()
        || env_profile.is_some()
        || env_dlib.is_some()
        || env_ts_url.is_some()
        || env_corr.is_some()
        || env_exclude.is_some();

    if any_azure_env || lookup.config_azure.is_some() {
        let cfg = lookup.config_azure.clone().unwrap_or_default();
        let merged = AzureTrustedSigningConfig {
            endpoint: env_endpoint.unwrap_or(cfg.endpoint),
            code_signing_account_name: env_account.unwrap_or(cfg.code_signing_account_name),
            certificate_profile_name: env_profile.unwrap_or(cfg.certificate_profile_name),
            dlib_path: env_dlib.or(cfg.dlib_path),
            timestamp_url: env_ts_url
                .or(cfg.timestamp_url)
                .or(resolved_timestamp)
                .or_else(|| Some(AZURE_TRUSTED_SIGNING_DEFAULT_TIMESTAMP_URL.to_string())),
            digest_algorithm: cfg.digest_algorithm,
            correlation_id: env_corr.or(cfg.correlation_id),
            exclude_credentials: env_exclude.or(cfg.exclude_credentials),
        };
        merged.validate()?;
        return Ok(Some(WindowsSignBackend::AzureTrustedSigning(merged)));
    }

    Ok(None)
}

/// Executes Windows Authenticode signing and verification.
#[derive(Debug, Default, Clone)]
pub struct WindowsSigner<R: CommandRunner = SystemCommandRunner> {
    runner: R,
}

impl WindowsSigner<SystemCommandRunner> {
    pub fn new() -> Self {
        Self {
            runner: SystemCommandRunner,
        }
    }
}

impl<R: CommandRunner> WindowsSigner<R> {
    pub fn with_runner(runner: R) -> Self {
        Self { runner }
    }

    pub fn runner(&self) -> &R {
        &self.runner
    }

    /// Signs `target_file` using `backend`, passing `env` to the signing tool.
    pub fn sign(
        &self,
        target_file: &Path,
        backend: &WindowsSignBackend,
        env: &HashMap<String, String>,
    ) -> Result<(), SignToolError> {
        match backend {
            WindowsSignBackend::Pfx(pfx) => self.sign_with_pfx(target_file, pfx, env),
            WindowsSignBackend::SignToolOptions { options } => {
                self.sign_with_options(target_file, options, env)
            }
            WindowsSignBackend::AzureTrustedSigning(azure) => {
                self.sign_with_azure(target_file, azure, env)
            }
            WindowsSignBackend::CustomCommand { command } => {
                self.sign_with_custom_command(target_file, command, env)
            }
        }
    }

    /// Verifies an Authenticode signature on `target_file` via `signtool verify /pa`.
    pub fn verify(
        &self,
        target_file: &Path,
        env: &HashMap<String, String>,
    ) -> Result<(), SignToolError> {
        let signtool = resolve_windows_sdk_tool("signtool", env);
        let args = vec![
            OsString::from("verify"),
            OsString::from("/pa"),
            target_file.as_os_str().to_owned(),
        ];
        self.run_checked(signtool.as_os_str(), &args, env, &[])
    }

    fn sign_with_pfx(
        &self,
        target_file: &Path,
        pfx: &PfxSigningConfig,
        env: &HashMap<String, String>,
    ) -> Result<(), SignToolError> {
        let _temp_guard: Option<TempSecretFile>;
        let cert_path: PathBuf = match &pfx.certificate {
            SecretInput::Path(path) => {
                let expanded = expand_path(path, env);
                if !expanded.is_file() {
                    return Err(SignToolError::NotFound(format!(
                        "The file certificate not found in: {}",
                        path.display()
                    )));
                }
                _temp_guard = None;
                expanded
            }
            SecretInput::Base64(_) | SecretInput::Inline(_) => {
                let temp = pfx.certificate.materialize(Some(".pfx"))?;
                let path = temp.path().to_path_buf();
                _temp_guard = Some(temp);
                path
            }
        };

        let digest = if pfx.digest_algorithm.trim().is_empty() {
            DEFAULT_DIGEST_ALGORITHM
        } else {
            pfx.digest_algorithm.trim()
        };

        let mut args: Vec<OsString> = vec![
            OsString::from("sign"),
            OsString::from("/fd"),
            OsString::from(digest),
        ];

        if let Some(ts) = pfx
            .timestamp_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            args.push(OsString::from("/tr"));
            args.push(OsString::from(ts));
            args.push(OsString::from("/td"));
            args.push(OsString::from(digest));
        }

        if let Some(desc) = pfx
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            args.push(OsString::from("/d"));
            args.push(OsString::from(desc));
        }

        if let Some(du) = pfx
            .description_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            args.push(OsString::from("/du"));
            args.push(OsString::from(du));
        }

        args.push(OsString::from("/a"));
        args.push(OsString::from("/f"));
        args.push(cert_path.as_os_str().to_owned());

        let mut secrets: Vec<&str> = Vec::new();
        if let Some(ref pwd) = pfx.password {
            args.push(OsString::from("/p"));
            args.push(OsString::from(pwd.expose_str()));
            secrets.push(pwd.expose_str());
        }

        args.push(target_file.as_os_str().to_owned());

        let signtool = resolve_windows_sdk_tool("signtool", env);
        self.run_checked(signtool.as_os_str(), &args, env, &secrets)
    }

    fn sign_with_options(
        &self,
        target_file: &Path,
        options: &str,
        env: &HashMap<String, String>,
    ) -> Result<(), SignToolError> {
        let parsed = split_signing_options(options)?;
        let extracted_pwd = extract_signtool_pfx(options)?.and_then(|(_, pwd)| pwd);
        let mut args: Vec<OsString> = Vec::with_capacity(parsed.len() + 2);
        args.push(OsString::from("sign"));
        args.extend(parsed.into_iter().map(OsString::from));
        args.push(target_file.as_os_str().to_owned());

        let signtool = resolve_windows_sdk_tool("signtool", env);
        let secrets: Vec<&str> = extracted_pwd.as_deref().into_iter().collect();
        self.run_checked(signtool.as_os_str(), &args, env, &secrets)
    }

    fn sign_with_azure(
        &self,
        target_file: &Path,
        azure: &AzureTrustedSigningConfig,
        env: &HashMap<String, String>,
    ) -> Result<(), SignToolError> {
        azure.validate()?;

        let dlib_path = resolve_azure_dlib_path(azure.dlib_path.as_deref(), env)?;

        let metadata_json = serde_json::to_string_pretty(&azure.to_metadata()).map_err(|e| {
            SignToolError::InvalidConfig(format!(
                "failed to serialize Azure Trusted Signing metadata.json: {e}"
            ))
        })?;

        let mut temp_metadata = Builder::new()
            .prefix("fastforge-azure-ts-")
            .suffix(".json")
            .tempfile()?;
        temp_metadata.write_all(metadata_json.as_bytes())?;
        temp_metadata.flush()?;
        // Close file handle before invoking signtool on Windows so sharing locks
        // cannot block `Azure.CodeSigning.Dlib.dll` from reading metadata.json.
        let metadata_temp_path = temp_metadata.into_temp_path();

        let digest = azure
            .digest_algorithm
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_DIGEST_ALGORITHM);
        let timestamp_url = azure
            .timestamp_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(AZURE_TRUSTED_SIGNING_DEFAULT_TIMESTAMP_URL);

        let args = vec![
            OsString::from("sign"),
            OsString::from("/fd"),
            OsString::from(digest),
            OsString::from("/tr"),
            OsString::from(timestamp_url),
            OsString::from("/td"),
            OsString::from(digest),
            OsString::from("/dlib"),
            dlib_path.as_os_str().to_owned(),
            OsString::from("/dmdf"),
            metadata_temp_path.as_os_str().to_owned(),
            target_file.as_os_str().to_owned(),
        ];

        let signtool = resolve_windows_sdk_tool("signtool", env);
        let result = self.run_checked(signtool.as_os_str(), &args, env, &[]);
        drop(metadata_temp_path);
        result
    }

    fn sign_with_custom_command(
        &self,
        target_file: &Path,
        template: &str,
        env: &HashMap<String, String>,
    ) -> Result<(), SignToolError> {
        let rendered = render_sign_command(template, target_file)?;
        let mut command_env = env.clone();
        command_env.insert(
            FASTFORGE_SIGN_FILE_ENV.to_string(),
            target_file.display().to_string(),
        );

        let output = self.runner.run_shell(&rendered, &command_env)?;
        if output.success {
            return Ok(());
        }
        let shell_name = if cfg!(windows) { "cmd.exe" } else { "sh" };
        Err(SignToolError::CommandFailed {
            command: shell_name.to_string(),
            stderr: format!("{}{}", output.stdout, output.stderr),
        })
    }

    fn run_checked(
        &self,
        program: &OsStr,
        args: &[OsString],
        env: &HashMap<String, String>,
        secrets_to_scrub: &[&str],
    ) -> Result<(), SignToolError> {
        let output = self.runner.run(program, args, env)?;
        if output.success {
            return Ok(());
        }
        let combined = format!("{}{}", output.stdout, output.stderr);
        let safe_stderr = scrub_secrets(&combined, secrets_to_scrub);
        Err(SignToolError::CommandFailed {
            command: program.to_string_lossy().into_owned(),
            stderr: safe_stderr,
        })
    }
}

/// Renders a custom `sign-command` template by substituting `{file}` with
/// `target_file`.
///
/// - If `{file}` appears inside quotes (`"{file}"` or `'{file}'`), it is
///   replaced verbatim with the file path so double quoting is avoided.
/// - If `{file}` appears unquoted and the path contains whitespace, the path is
///   wrapped in double quotes.
/// - If the template does not contain `{file}`, the path (quoted when it
///   contains whitespace) is appended as the final argument.
pub fn render_sign_command(template: &str, target_file: &Path) -> Result<String, SignToolError> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Err(SignToolError::InvalidConfig(
            "`sign-command` must not be empty".into(),
        ));
    }

    let raw_path = target_file.display().to_string();
    let quoted_if_needed = if raw_path.chars().any(char::is_whitespace) {
        format!("\"{raw_path}\"")
    } else {
        raw_path.clone()
    };

    if !trimmed.contains("{file}") {
        return Ok(format!("{trimmed} {quoted_if_needed}"));
    }

    let mut out = String::with_capacity(trimmed.len() + raw_path.len());
    let mut rest = trimmed;
    while let Some(pos) = rest.find("{file}") {
        out.push_str(&rest[..pos]);
        let preceded_by_quote = out.ends_with('"') || out.ends_with('\'');
        let after = &rest[pos + "{file}".len()..];
        let followed_by_quote = after.starts_with('"') || after.starts_with('\'');
        if preceded_by_quote && followed_by_quote {
            out.push_str(&raw_path);
        } else {
            out.push_str(&quoted_if_needed);
        }
        rest = after;
    }
    out.push_str(rest);
    Ok(out)
}

/// Returns the default filename of the Azure Trusted Signing client library.
pub fn default_dlib_filename() -> &'static str {
    AZURE_SIGNING_DLIB_FILENAME
}

fn resolve_azure_dlib_path(
    explicit: Option<&Path>,
    env: &HashMap<String, String>,
) -> Result<PathBuf, SignToolError> {
    if let Some(path) = explicit
        && !path.as_os_str().is_empty()
    {
        let expanded = expand_path(path, env);
        if !expanded.is_file() {
            return Err(SignToolError::NotFound(format!(
                "Azure Trusted Signing dlib not found at `{}`",
                expanded.display()
            )));
        }
        return Ok(expanded);
    }

    Ok(find_azure_signing_dlib(env).unwrap_or_else(|| PathBuf::from(AZURE_SIGNING_DLIB_FILENAME)))
}

/// Attempts to locate `Azure.CodeSigning.Dlib.dll` from `PATH`,
/// `%LOCALAPPDATA%\Microsoft\MicrosoftArtifactSigningClientTools`, or the NuGet
/// global package cache (`%USERPROFILE%\.nuget\packages\microsoft.trusted.signing.client`).
pub fn find_azure_signing_dlib(env: &HashMap<String, String>) -> Option<PathBuf> {
    let lookup_env = |name: &str| {
        env.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| OsString::from(v))
            .or_else(|| std::env::var_os(name))
    };

    if let Some(path_env) = lookup_env("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let candidate = dir.join(AZURE_SIGNING_DLIB_FILENAME);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(local_app_data) = lookup_env("LOCALAPPDATA") {
        let candidate = PathBuf::from(local_app_data)
            .join("Microsoft")
            .join("MicrosoftArtifactSigningClientTools")
            .join(AZURE_SIGNING_DLIB_FILENAME);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    let nuget_root = lookup_env("NUGET_PACKAGES").map(PathBuf::from).or_else(|| {
        lookup_env("USERPROFILE")
            .or_else(|| lookup_env("HOME"))
            .map(|home| PathBuf::from(home).join(".nuget").join("packages"))
    });

    if let Some(root) = nuget_root {
        let pkg_dir = root.join("microsoft.trusted.signing.client");
        if let Some(found) = find_dlib_in_nuget_package(&pkg_dir, std::env::consts::ARCH) {
            return Some(found);
        }
    }

    None
}

fn find_dlib_in_nuget_package(pkg_dir: &Path, host_arch: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(pkg_dir).ok()?;
    let arches = preferred_sdk_arches(host_arch);
    let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let numeric_part = name.split('-').next().unwrap_or(&name);
            let parsed = parse_sdk_version(numeric_part)?;
            Some((parsed, e.path()))
        })
        .collect();
    versions.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    for (_, ver_dir) in versions {
        for arch in arches {
            let candidate = ver_dir
                .join("bin")
                .join(arch)
                .join(AZURE_SIGNING_DLIB_FILENAME);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Windows-style quoted arguments, without invoking a shell or expanding
/// environment variables. Backslashes are literal unless before a quote.
pub fn split_signing_options(input: &str) -> Result<Vec<String>, SignToolError> {
    let mut chars = input.chars().peekable();
    let mut args = Vec::new();
    while chars.peek().is_some() {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            break;
        }
        let mut arg = String::new();
        let mut quoted = false;
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() && !quoted {
                break;
            }
            if c == '\\' {
                let mut count = 0;
                while chars.peek() == Some(&'\\') {
                    count += 1;
                    chars.next();
                }
                if chars.peek() == Some(&'"') {
                    arg.extend(std::iter::repeat_n('\\', count / 2));
                    chars.next();
                    if count % 2 == 0 {
                        quoted = !quoted;
                    } else {
                        arg.push('"');
                    }
                } else {
                    arg.extend(std::iter::repeat_n('\\', count));
                }
            } else if c == '"' {
                chars.next();
                quoted = !quoted;
            } else {
                arg.push(c);
                chars.next();
            }
        }
        if quoted {
            return Err(SignToolError::InvalidConfig(
                "Unclosed quote in signtool_options".into(),
            ));
        }
        args.push(arg);
    }
    Ok(args)
}

/// Extracts `/f <certificate>` and optional `/p <password>` from custom
/// `signtool_options` (matching `/f`, `-f`, `/p`, `-p` case-insensitively).
pub fn extract_signtool_pfx(
    options: &str,
) -> Result<Option<(String, Option<String>)>, SignToolError> {
    let args = split_signing_options(options)?;
    let mut cert: Option<String> = None;
    let mut password: Option<String> = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg.eq_ignore_ascii_case("/f") || arg.eq_ignore_ascii_case("-f") {
            if let Some(value) = iter.next()
                && !value.trim().is_empty()
            {
                cert = Some(value.clone());
            }
        } else if (arg.eq_ignore_ascii_case("/p") || arg.eq_ignore_ascii_case("-p"))
            && let Some(value) = iter.next()
        {
            password = Some(value.clone());
        }
    }
    Ok(cert.map(|c| (c, password)))
}

/// Reads the signing certificate's `Subject` Distinguished Name from a PFX
/// file on Windows using .NET's `X509Certificate2Collection`.
///
/// Paths and passwords are passed through environment variables to avoid
/// PowerShell quoting or injection issues.
#[cfg(windows)]
pub fn read_pfx_subject(cert_path: &str, password: Option<&str>) -> Option<String> {
    if !Path::new(cert_path).is_file() {
        return None;
    }
    const SCRIPT: &str = concat!(
        "$ErrorActionPreference = 'Stop'; ",
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; ",
        "$col = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2Collection; ",
        "$col.Import($env:FASTFORGE_MSIX_CERT_PATH, $env:FASTFORGE_MSIX_CERT_PASSWORD, ",
        "[System.Security.Cryptography.X509Certificates.X509KeyStorageFlags]::DefaultKeySet); ",
        "$cert = $col | Where-Object { $_.HasPrivateKey } | Select-Object -First 1; ",
        "if (-not $cert) { $cert = $col | Select-Object -First 1 }; ",
        "if ($cert) { Write-Output $cert.Subject }"
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("FASTFORGE_MSIX_CERT_PATH", cert_path)
        .env("FASTFORGE_MSIX_CERT_PASSWORD", password.unwrap_or_default())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let subject = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if subject.is_empty() {
        None
    } else {
        Some(subject)
    }
}

#[cfg(not(windows))]
pub fn read_pfx_subject(_cert_path: &str, _password: Option<&str>) -> Option<String> {
    None
}

/// Preferred Windows Kits architecture subdirectories for the host CPU.
fn preferred_sdk_arches(host_arch: &str) -> [&'static str; 3] {
    match host_arch {
        "aarch64" => ["arm64", "x64", "x86"],
        "x86" => ["x86", "x64", "arm64"],
        _ => ["x64", "x86", "arm64"],
    }
}

/// Parses a dotted numeric Windows SDK directory name such as `10.0.26100.0`
/// so revisions sort numerically (`10.0.26100.0` > `10.0.19041.0` > `10.0.9999.0`).
fn parse_sdk_version(name: &str) -> Option<Vec<u32>> {
    let mut parts = Vec::new();
    for segment in name.split('.') {
        parts.push(segment.parse::<u32>().ok()?);
    }
    if parts.is_empty() { None } else { Some(parts) }
}

/// Looks up `<tool>.exe` (and bare `<tool>` on non-Windows) in a `PATH` string.
fn find_tool_in_path(tool: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let path_env = path_env?;
    let exe_name = format!("{tool}.exe");
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate_exe = dir.join(&exe_name);
        if candidate_exe.is_file() {
            return Some(candidate_exe);
        }
        #[cfg(not(windows))]
        {
            let candidate = dir.join(tool);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Probes a Windows Kits root (e.g. `C:\Program Files (x86)\Windows Kits\10`)
/// for `<tool>.exe`, preferring the highest numeric SDK version under `bin/`
/// and the host CPU architecture, falling back to other architectures and the
/// legacy unversioned `bin/<arch>/` layout.
fn find_tool_in_kits_root(tool: &str, kits_root: &Path, host_arch: &str) -> Option<PathBuf> {
    let bin_dir = kits_root.join("bin");
    let entries = std::fs::read_dir(&bin_dir).ok()?;
    let exe_name = format!("{tool}.exe");
    let arches = preferred_sdk_arches(host_arch);

    let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| {
            let version = parse_sdk_version(&entry.file_name().to_string_lossy())?;
            Some((version, entry.path()))
        })
        .collect();
    versions.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    for (_, version_dir) in versions {
        for arch in arches {
            let candidate = version_dir.join(arch).join(&exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    for arch in arches {
        let candidate = bin_dir.join(arch).join(&exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    None
}

/// Candidate Windows Kits 10 roots derived from `ProgramFiles(x86)`,
/// `ProgramFiles`, and the default `C:\Program Files (x86)` location.
pub fn windows_kits_roots_from(
    program_files_x86: Option<&OsStr>,
    program_files: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for base in [program_files_x86, program_files]
        .into_iter()
        .flatten()
        .filter(|v| !v.is_empty())
    {
        let root = PathBuf::from(base).join("Windows Kits").join("10");
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    let default = Path::new(r"C:\Program Files (x86)")
        .join("Windows Kits")
        .join("10");
    if !roots.contains(&default) {
        roots.push(default);
    }
    roots
}

/// Candidate Windows Kits 10 roots from the current process environment.
pub fn windows_kits_roots() -> Vec<PathBuf> {
    windows_kits_roots_from(
        std::env::var_os("ProgramFiles(x86)").as_deref(),
        std::env::var_os("ProgramFiles").as_deref(),
    )
}

/// Finds a Windows SDK tool (`makeappx`, `signtool`) in `PATH` or installed
/// Windows Kits 10 directories.
pub fn find_windows_sdk_tool(tool: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(found) = find_tool_in_path(tool, path_env) {
        return Some(found);
    }
    for kits_root in windows_kits_roots() {
        if let Some(found) = find_tool_in_kits_root(tool, &kits_root, std::env::consts::ARCH) {
            return Some(found);
        }
    }
    None
}

/// Resolves a Windows SDK tool against explicit `PATH`, Windows Kits roots, and
/// host CPU architecture, falling back to the bare tool name.
pub fn resolve_windows_sdk_tool_with(
    tool: &str,
    path_env: Option<&OsStr>,
    kits_roots: &[PathBuf],
    host_arch: &str,
) -> PathBuf {
    if let Some(found) = find_tool_in_path(tool, path_env) {
        return found;
    }
    for kits_root in kits_roots {
        if let Some(found) = find_tool_in_kits_root(tool, kits_root, host_arch) {
            return found;
        }
    }
    PathBuf::from(tool)
}

/// Resolves a Windows SDK tool (`makeappx`, `signtool`):
/// 1. `PATH` from `env` or process environment
/// 2. Installed Windows Kits 10 (`<kits_root>\bin\<highest-version>\<arch>\<tool>.exe`)
/// 3. Bare `<tool>` name
pub fn resolve_windows_sdk_tool(tool: &str, env: &HashMap<String, String>) -> PathBuf {
    let path = env
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| OsString::from(v))
        .or_else(|| std::env::var_os("PATH"));
    resolve_windows_sdk_tool_with(
        tool,
        path.as_deref(),
        &windows_kits_roots(),
        std::env::consts::ARCH,
    )
}

fn expand_path(path: &Path, extra_env: &HashMap<String, String>) -> PathBuf {
    match path.to_str() {
        Some(raw) => {
            let mut merged: HashMap<String, String> = std::env::vars().collect();
            for (k, v) in extra_env {
                merged.insert(k.clone(), v.clone());
            }
            PathBuf::from(path_expansion(raw, &merged))
        }
        None => path.to_path_buf(),
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use std::cell::RefCell;

    #[derive(Debug, Clone)]
    struct RecordedCall {
        program: String,
        args: Vec<String>,
        env: HashMap<String, String>,
    }

    type MockHandler = Box<dyn Fn(&RecordedCall) -> Result<CommandOutput, SignToolError>>;

    struct MockRunner {
        calls: RefCell<Vec<RecordedCall>>,
        handler: MockHandler,
    }

    impl MockRunner {
        fn new(
            handler: impl Fn(&RecordedCall) -> Result<CommandOutput, SignToolError> + 'static,
        ) -> Self {
            Self {
                calls: RefCell::new(Vec::new()),
                handler: Box::new(handler),
            }
        }

        fn calls(&self) -> Vec<RecordedCall> {
            self.calls.borrow().clone()
        }
    }

    impl CommandRunner for MockRunner {
        fn run(
            &self,
            program: &OsStr,
            args: &[OsString],
            env: &HashMap<String, String>,
        ) -> Result<CommandOutput, SignToolError> {
            let call = RecordedCall {
                program: program.to_string_lossy().into_owned(),
                args: args
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect(),
                env: env.clone(),
            };
            self.calls.borrow_mut().push(call.clone());
            (self.handler)(&call)
        }
    }

    fn ok() -> Result<CommandOutput, SignToolError> {
        Ok(CommandOutput {
            success: true,
            stdout: String::new(),
            stderr: String::new(),
        })
    }

    #[test]
    fn pfx_signing_builds_sha256_and_rfc3161_timestamp_args_and_cleans_base64_temp() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("demo-setup.exe");
        std::fs::write(&target, b"exe").unwrap();

        let observed_pfx: std::rc::Rc<RefCell<Option<PathBuf>>> =
            std::rc::Rc::new(RefCell::new(None));
        let observed_clone = std::rc::Rc::clone(&observed_pfx);

        let runner = MockRunner::new(move |call| {
            let f_idx = call.args.iter().position(|a| a == "/f").unwrap();
            let pfx_path = PathBuf::from(&call.args[f_idx + 1]);
            assert!(pfx_path.is_file());
            assert_eq!(std::fs::read(&pfx_path).unwrap(), b"fake-pfx-bytes");
            *observed_clone.borrow_mut() = Some(pfx_path);
            ok()
        });

        let signer = WindowsSigner::with_runner(runner);
        let mut pfx = PfxSigningConfig::new(
            SecretInput::from_base64(STANDARD.encode(b"fake-pfx-bytes")),
            Some(Redacted::new("pfx-secret".into())),
        );
        pfx.timestamp_url = Some(DEFAULT_AUTHENTICODE_TIMESTAMP_URL.into());

        signer
            .sign(&target, &WindowsSignBackend::Pfx(pfx), &HashMap::new())
            .unwrap();

        let calls = signer.runner().calls();
        assert_eq!(calls.len(), 1);
        let args = &calls[0].args;
        assert_eq!(args[0], "sign");
        assert_eq!(args[1], "/fd");
        assert_eq!(args[2], "SHA256");
        assert_eq!(args[3], "/tr");
        assert_eq!(args[4], DEFAULT_AUTHENTICODE_TIMESTAMP_URL);
        assert_eq!(args[5], "/td");
        assert_eq!(args[6], "SHA256");
        assert_eq!(args[7], "/a");
        assert_eq!(args[8], "/f");
        assert_eq!(args[10], "/p");
        assert_eq!(args[11], "pfx-secret");
        assert_eq!(args[12], target.display().to_string());

        let temp_pfx = observed_pfx.borrow().clone().unwrap();
        assert!(
            !temp_pfx.exists(),
            "temp .pfx must be deleted after signing"
        );
    }

    #[test]
    fn pfx_signing_failure_scrubs_password_from_error() {
        let tmp = tempfile::tempdir().unwrap();
        let cert = tmp.path().join("cert.pfx");
        let target = tmp.path().join("app.exe");
        std::fs::write(&cert, b"pfx").unwrap();
        std::fs::write(&target, b"exe").unwrap();

        let runner = MockRunner::new(|_| {
            Ok(CommandOutput {
                success: false,
                stdout: String::new(),
                stderr: "SignTool Error: bad password TOP_SECRET_PFX_PWD".into(),
            })
        });
        let signer = WindowsSigner::with_runner(runner);
        let pfx = PfxSigningConfig::new(
            SecretInput::from_path(&cert),
            Some(Redacted::new("TOP_SECRET_PFX_PWD".into())),
        );
        let err = signer
            .sign(&target, &WindowsSignBackend::Pfx(pfx), &HashMap::new())
            .unwrap_err()
            .to_string();
        assert!(!err.contains("TOP_SECRET_PFX_PWD"));
        assert!(err.contains("[REDACTED]"));
    }

    #[test]
    fn azure_trusted_signing_generates_metadata_json_and_invokes_dlib_dmdf() {
        let tmp = tempfile::tempdir().unwrap();
        let dlib = tmp.path().join(AZURE_SIGNING_DLIB_FILENAME);
        let target = tmp.path().join("my-app.msix");
        std::fs::write(&dlib, b"dll").unwrap();
        std::fs::write(&target, b"msix").unwrap();

        let observed_metadata_path: std::rc::Rc<RefCell<Option<PathBuf>>> =
            std::rc::Rc::new(RefCell::new(None));
        let observed_metadata_json: std::rc::Rc<RefCell<Option<AzureTrustedSigningMetadata>>> =
            std::rc::Rc::new(RefCell::new(None));
        let path_clone = std::rc::Rc::clone(&observed_metadata_path);
        let json_clone = std::rc::Rc::clone(&observed_metadata_json);

        let runner = MockRunner::new(move |call| {
            let dmdf_idx = call.args.iter().position(|a| a == "/dmdf").unwrap();
            let meta_path = PathBuf::from(&call.args[dmdf_idx + 1]);
            let content = std::fs::read_to_string(&meta_path).unwrap();
            let parsed: AzureTrustedSigningMetadata = serde_json::from_str(&content).unwrap();
            *path_clone.borrow_mut() = Some(meta_path);
            *json_clone.borrow_mut() = Some(parsed);
            ok()
        });

        let signer = WindowsSigner::with_runner(runner);
        let azure = AzureTrustedSigningConfig {
            endpoint: "https://eus.codesigning.azure.net/".into(),
            code_signing_account_name: "acme-signing".into(),
            certificate_profile_name: "acme-public-trust".into(),
            dlib_path: Some(dlib.clone()),
            timestamp_url: None,
            digest_algorithm: None,
            correlation_id: Some("ci-run-42".into()),
            exclude_credentials: Some(vec!["ManagedIdentityCredential".into()]),
        };

        signer
            .sign(
                &target,
                &WindowsSignBackend::AzureTrustedSigning(azure),
                &HashMap::new(),
            )
            .unwrap();

        let calls = signer.runner().calls();
        assert_eq!(calls.len(), 1);
        let args = &calls[0].args;
        assert_eq!(args[0], "sign");
        assert_eq!(args[1], "/fd");
        assert_eq!(args[2], "SHA256");
        assert_eq!(args[3], "/tr");
        assert_eq!(args[4], AZURE_TRUSTED_SIGNING_DEFAULT_TIMESTAMP_URL);
        assert_eq!(args[5], "/td");
        assert_eq!(args[6], "SHA256");
        assert_eq!(args[7], "/dlib");
        assert_eq!(args[8], dlib.display().to_string());
        assert_eq!(args[9], "/dmdf");
        assert_eq!(args[11], target.display().to_string());

        let meta = observed_metadata_json.borrow().clone().unwrap();
        assert_eq!(meta.endpoint, "https://eus.codesigning.azure.net/");
        assert_eq!(meta.code_signing_account_name, "acme-signing");
        assert_eq!(meta.certificate_profile_name, "acme-public-trust");
        assert_eq!(meta.correlation_id.as_deref(), Some("ci-run-42"));
        assert_eq!(
            meta.exclude_credentials,
            Some(vec!["ManagedIdentityCredential".into()])
        );

        let meta_path = observed_metadata_path.borrow().clone().unwrap();
        assert!(
            !meta_path.exists(),
            "temporary Azure metadata.json must be cleaned up after signing"
        );
    }

    #[test]
    fn render_sign_command_handles_placeholders_quotes_and_spaces() {
        let plain = Path::new(r"C:\dist\app.exe");
        let spaced = Path::new(r"C:\my dist\my app.exe");

        assert_eq!(
            render_sign_command("smctl sign --input {file}", plain).unwrap(),
            r"smctl sign --input C:\dist\app.exe"
        );
        assert_eq!(
            render_sign_command("smctl sign --input {file}", spaced).unwrap(),
            r#"smctl sign --input "C:\my dist\my app.exe""#
        );
        // Preserves existing quotes around {file} without double-quoting.
        assert_eq!(
            render_sign_command(r#"smctl sign --input "{file}""#, spaced).unwrap(),
            r#"smctl sign --input "C:\my dist\my app.exe""#
        );
        // Appends file path when {file} placeholder is omitted.
        assert_eq!(
            render_sign_command("sign-wrapper.cmd", spaced).unwrap(),
            r#"sign-wrapper.cmd "C:\my dist\my app.exe""#
        );
        assert!(render_sign_command("   ", plain).is_err());
    }

    #[test]
    fn custom_sign_command_sets_env_and_invokes_platform_shell() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("my app.exe");
        std::fs::write(&target, b"exe").unwrap();

        let runner = MockRunner::new(|_| ok());
        let signer = WindowsSigner::with_runner(runner);
        signer
            .sign(
                &target,
                &WindowsSignBackend::CustomCommand {
                    command: "my-cloud-signer sign --file {file}".into(),
                },
                &HashMap::from([("KEYLOCKER_TOKEN".into(), "tok".into())]),
            )
            .unwrap();

        let calls = signer.runner().calls();
        assert_eq!(calls.len(), 1);
        #[cfg(windows)]
        assert_eq!(calls[0].program, "cmd.exe");
        #[cfg(not(windows))]
        assert_eq!(calls[0].program, "sh");
        assert_eq!(
            calls[0]
                .env
                .get(FASTFORGE_SIGN_FILE_ENV)
                .map(String::as_str),
            Some(target.display().to_string().as_str())
        );
        assert_eq!(
            calls[0].env.get("KEYLOCKER_TOKEN").map(String::as_str),
            Some("tok")
        );
        let cmd_str = calls[0].args.last().unwrap();
        assert!(cmd_str.contains(&format!("\"{}\"", target.display())));
    }

    #[cfg(windows)]
    #[test]
    fn windows_custom_sign_command_preserves_quotes_and_spaces_end_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        let spaced_dir = tmp.path().join("my dist dir");
        std::fs::create_dir_all(&spaced_dir).unwrap();
        let target = spaced_dir.join("my demo app.exe");
        let log_file = spaced_dir.join("recorded arg.txt");
        let script = spaced_dir.join("fake signer.cmd");
        std::fs::write(&target, b"exe").unwrap();
        std::fs::write(
            &script,
            "@echo off\r\n>\"%~1\" echo %~2^|%FASTFORGE_SIGN_FILE%\r\n",
        )
        .unwrap();

        let signer = WindowsSigner::new();
        let expected_line = format!("{}|{}", target.display(), target.display());

        // Test quoted `"{file}"` template with spaces in script, output, and target paths.
        let quoted_cmd = format!(
            "\"{}\" \"{}\" \"{{file}}\"",
            script.display(),
            log_file.display()
        );
        signer
            .sign(
                &target,
                &WindowsSignBackend::CustomCommand {
                    command: quoted_cmd,
                },
                &HashMap::new(),
            )
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(&log_file).unwrap().trim(),
            expected_line
        );

        // Test unquoted `{file}` template with spaces in target path.
        let unquoted_cmd = format!(
            "\"{}\" \"{}\" {{file}}",
            script.display(),
            log_file.display()
        );
        signer
            .sign(
                &target,
                &WindowsSignBackend::CustomCommand {
                    command: unquoted_cmd,
                },
                &HashMap::new(),
            )
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(&log_file).unwrap().trim(),
            expected_line
        );
    }

    #[test]
    fn resolve_backend_precedence_and_partial_azure_validation() {
        // Custom sign-command beats PFX and Azure.
        let mut vars: HashMap<String, String> = HashMap::from([
            ("WINDOWS_SIGN_COMMAND".into(), "smctl sign {file}".into()),
            ("WINDOWS_CERTIFICATE_PATH".into(), "cert.pfx".into()),
            (
                "AZURE_TRUSTED_SIGNING_ENDPOINT".into(),
                "https://eus.codesigning.azure.net/".into(),
            ),
        ]);
        let backend =
            resolve_windows_signing_backend("EXE", &WindowsSigningLookup::default(), |k| {
                vars.get(k).cloned()
            })
            .unwrap();
        assert!(matches!(
            backend,
            Some(WindowsSignBackend::CustomCommand { .. })
        ));

        // Removing sign-command selects PFX with default EXE timestamp URL.
        vars.remove("WINDOWS_SIGN_COMMAND");
        let lookup = WindowsSigningLookup {
            default_timestamp_url: Some(DEFAULT_AUTHENTICODE_TIMESTAMP_URL.into()),
            ..Default::default()
        };
        let backend =
            resolve_windows_signing_backend("EXE", &lookup, |k| vars.get(k).cloned()).unwrap();
        match backend {
            Some(WindowsSignBackend::Pfx(pfx)) => {
                assert_eq!(
                    pfx.timestamp_url.as_deref(),
                    Some(DEFAULT_AUTHENTICODE_TIMESTAMP_URL)
                );
            }
            other => panic!("expected Pfx backend, got {other:?}"),
        }

        // Partial Azure config fails clearly instead of silently skipping signing.
        vars.remove("WINDOWS_CERTIFICATE_PATH");
        let err = resolve_windows_signing_backend("EXE", &lookup, |k| vars.get(k).cloned())
            .unwrap_err()
            .to_string();
        assert!(err.contains("AZURE_TRUSTED_SIGNING_ACCOUNT_NAME"));

        // Complete Azure config resolves cleanly.
        vars.insert("AZURE_TRUSTED_SIGNING_ACCOUNT_NAME".into(), "acct".into());
        vars.insert(
            "AZURE_TRUSTED_SIGNING_CERTIFICATE_PROFILE_NAME".into(),
            "prof".into(),
        );
        let backend =
            resolve_windows_signing_backend("EXE", &lookup, |k| vars.get(k).cloned()).unwrap();
        assert!(matches!(
            backend,
            Some(WindowsSignBackend::AzureTrustedSigning(_))
        ));
    }

    #[test]
    fn find_dlib_in_nuget_package_picks_highest_version_and_host_arch() {
        let tmp = tempfile::tempdir().unwrap();
        let pkg = tmp.path().join("microsoft.trusted.signing.client");
        let old = pkg.join("1.0.50/bin/x64").join(AZURE_SIGNING_DLIB_FILENAME);
        let newest = pkg
            .join("1.0.60-beta/bin/x64")
            .join(AZURE_SIGNING_DLIB_FILENAME);
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::create_dir_all(newest.parent().unwrap()).unwrap();
        std::fs::write(&old, b"").unwrap();
        std::fs::write(&newest, b"").unwrap();

        assert_eq!(find_dlib_in_nuget_package(&pkg, "x86_64"), Some(newest));
    }

    #[test]
    fn verify_invokes_signtool_verify_pa() {
        let runner = MockRunner::new(|_| ok());
        let signer = WindowsSigner::with_runner(runner);
        signer
            .verify(Path::new(r"C:\dist\app-setup.exe"), &HashMap::new())
            .unwrap();
        let calls = signer.runner().calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].program.to_ascii_lowercase().contains("signtool"));
        assert_eq!(
            calls[0].args,
            vec!["verify", "/pa", r"C:\dist\app-setup.exe"]
        );
    }
}
