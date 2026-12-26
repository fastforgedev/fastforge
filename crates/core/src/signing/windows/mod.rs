//! Windows Authenticode code signing utilities (`signtool.exe`, Azure Trusted
//! Signing, and custom `sign-command` hooks).

pub mod signtool;

pub use signtool::{
    AZURE_TRUSTED_SIGNING_DEFAULT_TIMESTAMP_URL, AzureTrustedSigningConfig,
    AzureTrustedSigningMetadata, CommandOutput, CommandRunner, DEFAULT_AUTHENTICODE_TIMESTAMP_URL,
    DEFAULT_DIGEST_ALGORITHM, PfxSigningConfig, SignToolError, SystemCommandRunner,
    WindowsSignBackend, WindowsSigner, WindowsSigningLookup, default_dlib_filename,
    extract_signtool_pfx, find_azure_signing_dlib, find_windows_sdk_tool, read_pfx_subject,
    render_sign_command, resolve_windows_sdk_tool, resolve_windows_sdk_tool_with,
    resolve_windows_signing_backend, split_signing_options, windows_kits_roots,
    windows_kits_roots_from,
};
