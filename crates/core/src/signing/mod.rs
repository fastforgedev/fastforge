//! Code signing primitives and secure credential handling shared across
//! `fastforge_engine` and store clients.

pub mod android;
mod codesign;
pub mod secret;

pub use codesign::codesign;
pub use secret::{Redacted, SecretError, SecretInput, TempSecretFile};
