//! Apple platform signing utilities (provisioning profiles, `ExportOptions.plist`
//! generation, etc.).

pub mod provisioning;

pub use provisioning::{
    BundleMatchKind, DistributionType, ExportMethod, ExportOptionsRequest, GeneratedExportOptions,
    MatchedProfile, PROVISIONING_PROFILES_DIR_ENV, ProvisioningError, ProvisioningProfile,
    default_provisioning_profiles_dirs, discover_bundle_ids_from_xcarchive,
    discover_bundle_ids_from_xcodeproj, extract_embedded_plist, generate_export_options,
    installed_code_signing_identity_sha1s, parse_find_identity_sha1s, scan_provisioning_profiles,
};
