//! Code signing primitives and secure credential handling shared across
//! `fastforge_engine` and store clients.

pub mod apple;
mod codesign;
pub mod secret;

pub use apple::{
    DistributionType, ExportMethod, ExportOptionsRequest, GeneratedExportOptions, MatchedProfile,
    ProvisioningError, ProvisioningProfile,
};
pub use codesign::codesign;
pub use secret::{Redacted, SecretError, SecretInput, TempSecretFile};
