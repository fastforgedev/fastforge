//! Code signing primitives and secure credential handling shared across
//! `fastforge_engine` and store clients.

pub mod secret;

pub use secret::{Redacted, SecretError, SecretInput, TempSecretFile};
