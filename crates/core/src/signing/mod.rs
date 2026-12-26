//! Code signing primitives and secure credential handling shared across
//! `fastforge_engine` and store clients.

mod codesign;
pub mod secret;
pub mod windows;

pub use codesign::codesign;
pub use secret::{Redacted, SecretError, SecretInput, TempSecretFile};
pub use windows::{
    AzureTrustedSigningConfig, PfxSigningConfig, SignToolError, WindowsSignBackend, WindowsSigner,
};
