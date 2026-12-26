//! Code signing primitives and secure credential handling shared across
//! `fastforge_engine` and store clients.

pub mod apple;
mod codesign;
pub mod secret;

pub use apple::keychain::{
    CertificateFormat, CertificateImport, CodeSigningIdentity, DEFAULT_KEYCHAIN_NAME,
    DEFAULT_PARTITION_LIST, DEFAULT_TRUSTED_APPS, KeychainDeleteOptions, KeychainDeleteResult,
    KeychainError, KeychainImportOptions, KeychainImportResult, KeychainInitOptions,
    KeychainInitResult, KeychainManager, KeychainMetadata, KeychainStatus,
};
pub use codesign::codesign;
pub use secret::{Redacted, SecretError, SecretInput, TempSecretFile};
