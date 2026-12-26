//! Apple platform signing utilities (macOS temporary Keychain management, etc.).

pub mod keychain;

pub use keychain::{
    CertificateFormat, CertificateImport, CodeSigningIdentity, DEFAULT_KEYCHAIN_NAME,
    DEFAULT_PARTITION_LIST, DEFAULT_TRUSTED_APPS, KeychainDeleteOptions, KeychainDeleteResult,
    KeychainError, KeychainImportOptions, KeychainImportResult, KeychainInitOptions,
    KeychainInitResult, KeychainManager, KeychainMetadata, KeychainStatus, SecurityCommandOutput,
    SecurityRunner, SystemSecurityRunner,
};
