//! Apple provisioning profile parsing (`.mobileprovision` / `.provisionprofile`)
//! and automatic `ExportOptions.plist` generation for iOS and macOS signing.
//!
//! Shared between `fastforge_engine::analyzer` (static bundle analysis) and
//! `fastforge_engine::builder` (Flutter and Xcode IPA export).

use crate::model::Platform;
use plist::{Dictionary, Value as PlistValue};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::SystemTime;
use tempfile::{Builder, NamedTempFile};
use thiserror::Error;

/// Optional environment variable overriding the directory scanned for installed
/// Apple provisioning profiles (useful for CI and tests).
pub const PROVISIONING_PROFILES_DIR_ENV: &str = "FASTFORGE_PROVISIONING_PROFILES_DIR";

/// Errors returned while scanning profiles, validating signing readiness, or
/// generating `ExportOptions.plist`.
#[derive(Debug, Error)]
pub enum ProvisioningError {
    #[error("no bundle identifiers were discovered for ExportOptions.plist generation")]
    NoBundleIds,

    #[error(
        "unsupported export method `{0}` (expected app-store-connect, release-testing, enterprise, debugging, or developer-id)"
    )]
    InvalidExportMethod(String),

    #[error(
        "no matching provisioning profile found for bundle ID `{bundle_id}`{method_hint}{dirs_hint}"
    )]
    NoMatchingProfile {
        bundle_id: String,
        method_hint: String,
        dirs_hint: String,
    },

    #[error(
        "provisioning profile `{profile_name}` ({profile_uuid}) for bundle ID `{bundle_id}` expired on {expiration_date}; install a renewed profile before building"
    )]
    ExpiredProfile {
        bundle_id: String,
        profile_name: String,
        profile_uuid: String,
        expiration_date: String,
    },

    #[error(
        "provisioning profile `{profile_name}` ({profile_uuid}) for bundle ID `{bundle_id}` has no matching signing identity with a private key in the local macOS Keychain (expected certificate SHA-1: {expected_sha1s}); import the corresponding .p12 certificate before building"
    )]
    MissingPrivateKey {
        bundle_id: String,
        profile_name: String,
        profile_uuid: String,
        expected_sha1s: String,
    },

    #[error(
        "provisioning profile `{profile_name}` for bundle ID `{bundle_id}` belongs to team `{actual_team}`, which does not match expected team `{expected_team}`"
    )]
    ConflictingTeamIds {
        bundle_id: String,
        profile_name: String,
        expected_team: String,
        actual_team: String,
    },

    #[error("provisioning profile `{profile_name}` ({profile_uuid}) is missing TeamIdentifier")]
    MissingTeamId {
        profile_name: String,
        profile_uuid: String,
    },

    #[error("failed to serialize ExportOptions.plist: {0}")]
    Plist(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// How an Apple provisioning profile permits distribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DistributionType {
    AppStore,
    AdHoc,
    Enterprise,
    Development,
    DeveloperId,
}

impl DistributionType {
    /// Canonical string emitted by `fastforge analyze` reports.
    pub fn as_analyzer_str(self) -> &'static str {
        match self {
            Self::AppStore => "app-store",
            Self::AdHoc => "ad-hoc",
            Self::Enterprise => "enterprise",
            Self::Development => "development",
            Self::DeveloperId => "developer-id",
        }
    }

    /// Corresponding modern Xcode `ExportOptions.plist` `method` value.
    pub fn to_export_method(self) -> ExportMethod {
        match self {
            Self::AppStore => ExportMethod::AppStoreConnect,
            Self::AdHoc => ExportMethod::ReleaseTesting,
            Self::Enterprise => ExportMethod::Enterprise,
            Self::Development => ExportMethod::Debugging,
            Self::DeveloperId => ExportMethod::DeveloperId,
        }
    }
}

impl fmt::Display for DistributionType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_analyzer_str())
    }
}

/// Xcode `ExportOptions.plist` export `method`.
///
/// Supports both Xcode 15.3+ canonical names (`app-store-connect`,
/// `release-testing`, `enterprise`, `debugging`, `developer-id`) and legacy
/// aliases (`app-store`, `ad-hoc`, `development`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportMethod {
    AppStoreConnect,
    ReleaseTesting,
    Enterprise,
    Debugging,
    DeveloperId,
}

impl ExportMethod {
    /// Value written under `<key>method</key>` in `ExportOptions.plist`.
    pub fn as_plist_value(self) -> &'static str {
        match self {
            Self::AppStoreConnect => "app-store-connect",
            Self::ReleaseTesting => "release-testing",
            Self::Enterprise => "enterprise",
            Self::Debugging => "debugging",
            Self::DeveloperId => "developer-id",
        }
    }

    /// Returns `true` when `dist` matches this export method.
    pub fn matches_distribution(self, dist: DistributionType) -> bool {
        dist.to_export_method() == self
    }

    /// Priority used when inferring an export method from multiple valid
    /// installed profiles (higher wins: App Store Connect > Release Testing >
    /// Enterprise > Developer ID > Debugging).
    fn inference_priority(self) -> u8 {
        match self {
            Self::AppStoreConnect => 5,
            Self::ReleaseTesting => 4,
            Self::Enterprise => 3,
            Self::DeveloperId => 2,
            Self::Debugging => 1,
        }
    }
}

impl fmt::Display for ExportMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_plist_value())
    }
}

impl FromStr for ExportMethod {
    type Err = ProvisioningError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "app-store-connect" | "app-store" | "appstore" => Ok(Self::AppStoreConnect),
            "release-testing" | "ad-hoc" | "adhoc" => Ok(Self::ReleaseTesting),
            "enterprise" => Ok(Self::Enterprise),
            "debugging" | "development" => Ok(Self::Debugging),
            "developer-id" | "developerid" => Ok(Self::DeveloperId),
            other => Err(ProvisioningError::InvalidExportMethod(other.to_string())),
        }
    }
}

/// How specifically a provisioning profile's App ID pattern matches a target
/// Bundle ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BundleMatchKind {
    /// Wildcard match (`*` or `com.example.*`); longer prefix is more specific.
    Wildcard { prefix_len: usize },
    /// Exact Bundle ID match (`com.example.app`).
    Exact,
}

/// Parsed Apple provisioning profile (`.mobileprovision` or `.provisionprofile`).
#[derive(Debug, Clone)]
pub struct ProvisioningProfile {
    pub path: Option<PathBuf>,
    pub name: String,
    pub uuid: String,
    pub team_name: Option<String>,
    pub team_identifier: Option<String>,
    pub application_identifier_prefix: Option<String>,
    pub app_id_name: Option<String>,
    pub application_identifier: Option<String>,
    pub bundle_id_pattern: Option<String>,
    pub distribution_type: DistributionType,
    pub creation_date: Option<String>,
    pub creation_timestamp: Option<SystemTime>,
    pub expiration_date: Option<String>,
    pub expiration_timestamp: Option<SystemTime>,
    pub platforms: Vec<String>,
    pub provisioned_device_count: Option<usize>,
    pub xcode_managed: Option<bool>,
    pub developer_certificate_sha1s: Vec<String>,
    pub entitlements: Option<PlistValue>,
}

impl ProvisioningProfile {
    /// Reads and parses a provisioning profile from disk.
    pub fn read(path: &Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let mut parsed = Self::parse(&bytes)?;
        parsed.path = Some(path.to_path_buf());
        Some(parsed)
    }

    /// Parses a CMS-signed or raw plist provisioning profile payload.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let plist_bytes = extract_embedded_plist(bytes)?;
        let dict = PlistValue::from_reader(Cursor::new(&plist_bytes))
            .ok()?
            .into_dictionary()?;

        let name = plist_text(&dict, "Name").unwrap_or_default();
        let uuid = plist_text(&dict, "UUID").unwrap_or_default();
        let team_name = plist_text(&dict, "TeamName");
        let team_ids = plist_text_array(&dict, "TeamIdentifier").unwrap_or_default();
        let app_id_prefixes =
            plist_text_array(&dict, "ApplicationIdentifierPrefix").unwrap_or_default();
        let application_identifier_prefix = app_id_prefixes.first().cloned();
        let team_identifier = team_ids
            .first()
            .cloned()
            .or_else(|| application_identifier_prefix.clone());
        let app_id_name = plist_text(&dict, "AppIDName");

        let entitlements = dict.get("Entitlements").cloned();
        let entitlements_dict = entitlements.as_ref().and_then(PlistValue::as_dictionary);
        let application_identifier = entitlements_dict.and_then(|ent| {
            plist_text(ent, "application-identifier")
                .or_else(|| plist_text(ent, "com.apple.application-identifier"))
        });

        let bundle_id_pattern = application_identifier.as_deref().map(|app_id| {
            strip_app_id_prefix(
                app_id,
                application_identifier_prefix
                    .as_deref()
                    .or(team_identifier.as_deref()),
            )
        });

        let distribution_type = classify_distribution(&dict);
        let creation_date = plist_text(&dict, "CreationDate");
        let creation_timestamp = dict
            .get("CreationDate")
            .and_then(PlistValue::as_date)
            .map(SystemTime::from);
        let expiration_date = plist_text(&dict, "ExpirationDate");
        let expiration_timestamp = dict
            .get("ExpirationDate")
            .and_then(PlistValue::as_date)
            .map(SystemTime::from);
        let platforms = plist_text_array(&dict, "Platform").unwrap_or_default();
        let provisioned_device_count = dict
            .get("ProvisionedDevices")
            .and_then(PlistValue::as_array)
            .map(Vec::len);
        let xcode_managed = plist_flag(&dict, "IsXcodeManaged");

        let developer_certificate_sha1s = dict
            .get("DeveloperCertificates")
            .and_then(PlistValue::as_array)
            .map(|certs| {
                certs
                    .iter()
                    .filter_map(PlistValue::as_data)
                    .map(sha1_uppercase_hex)
                    .collect()
            })
            .unwrap_or_default();

        Some(Self {
            path: None,
            name,
            uuid,
            team_name,
            team_identifier,
            application_identifier_prefix,
            app_id_name,
            application_identifier,
            bundle_id_pattern,
            distribution_type,
            creation_date,
            creation_timestamp,
            expiration_date,
            expiration_timestamp,
            platforms,
            provisioned_device_count,
            xcode_managed,
            developer_certificate_sha1s,
            entitlements,
        })
    }

    /// Returns `true` if the profile's `ExpirationDate` is at or before `now`.
    pub fn is_expired_at(&self, now: SystemTime) -> bool {
        self.expiration_timestamp
            .is_some_and(|expires_at| expires_at <= now)
    }

    /// Returns `true` if the profile is expired relative to [`SystemTime::now`].
    pub fn is_expired(&self) -> bool {
        self.is_expired_at(SystemTime::now())
    }

    /// Checks whether this profile's App ID matches `bundle_id`.
    pub fn matches_bundle_id(&self, bundle_id: &str) -> Option<BundleMatchKind> {
        let pattern = self.bundle_id_pattern.as_deref()?.trim();
        let target = bundle_id.trim();
        if pattern.is_empty() || target.is_empty() {
            return None;
        }
        if pattern == target {
            return Some(BundleMatchKind::Exact);
        }
        if pattern == "*" {
            return Some(BundleMatchKind::Wildcard { prefix_len: 0 });
        }
        if let Some(prefix) = pattern.strip_suffix('*')
            && target.starts_with(prefix)
        {
            return Some(BundleMatchKind::Wildcard {
                prefix_len: prefix.len(),
            });
        }
        None
    }

    /// Returns `true` if the profile targets `platform`.
    pub fn matches_platform(&self, platform: Platform) -> bool {
        if self.platforms.is_empty() {
            return matches!(platform, Platform::IOS | Platform::MacOS);
        }
        match platform {
            Platform::IOS => self.platforms.iter().any(|p| {
                p.eq_ignore_ascii_case("iOS")
                    || p.eq_ignore_ascii_case("Universal")
                    || p.eq_ignore_ascii_case("XR")
            }),
            Platform::MacOS => self.platforms.iter().any(|p| {
                p.eq_ignore_ascii_case("OSX")
                    || p.eq_ignore_ascii_case("macOS")
                    || p.eq_ignore_ascii_case("Universal")
            }),
            _ => false,
        }
    }

    /// Returns `true` when at least one certificate in `DeveloperCertificates`
    /// matches one of `available_sha1s` (case-insensitive).
    pub fn has_matching_identity(&self, available_sha1s: &[String]) -> bool {
        if self.developer_certificate_sha1s.is_empty() {
            return true;
        }
        self.developer_certificate_sha1s.iter().any(|expected| {
            available_sha1s
                .iter()
                .any(|avail| avail.eq_ignore_ascii_case(expected))
        })
    }
}

/// Pulls the plist out of a container that wraps it — a CMS-signed profile, or
/// an entitlement blob with its 8-byte magic header.
pub fn extract_embedded_plist(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.starts_with(b"bplist00") {
        return Some(bytes.to_vec());
    }
    let start = find_subslice(bytes, b"<?xml")?;
    let end = find_subslice(&bytes[start..], b"</plist>").map(|offset| start + offset + 8)?;
    Some(bytes[start..end].to_vec())
}

/// Default directories scanned for installed Apple provisioning profiles.
///
/// Honors `FASTFORGE_PROVISIONING_PROFILES_DIR` when set; otherwise checks both
/// Xcode 16+ (`~/Library/Developer/Xcode/UserData/Provisioning Profiles`) and
/// Xcode <= 15 (`~/Library/MobileDevice/Provisioning Profiles`).
pub fn default_provisioning_profiles_dirs() -> Vec<PathBuf> {
    if let Ok(override_dir) = std::env::var(PROVISIONING_PROFILES_DIR_ENV)
        && !override_dir.trim().is_empty()
    {
        return vec![PathBuf::from(override_dir)];
    }

    let Some(home) = user_home_dir() else {
        return Vec::new();
    };
    vec![
        home.join("Library")
            .join("Developer")
            .join("Xcode")
            .join("UserData")
            .join("Provisioning Profiles"),
        home.join("Library")
            .join("MobileDevice")
            .join("Provisioning Profiles"),
    ]
}

/// Scans `dirs` for `.mobileprovision` and `.provisionprofile` files, returning
/// parsed profiles deduplicated by UUID (keeping the newest expiration date).
pub fn scan_provisioning_profiles(dirs: &[PathBuf]) -> Vec<ProvisioningProfile> {
    let mut by_uuid: HashMap<String, ProvisioningProfile> = HashMap::new();
    let mut without_uuid: Vec<ProvisioningProfile> = Vec::new();

    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let is_profile = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("mobileprovision")
                        || ext.eq_ignore_ascii_case("provisionprofile")
                });
            if !is_profile {
                continue;
            }
            let Some(profile) = ProvisioningProfile::read(&path) else {
                continue;
            };
            if profile.uuid.is_empty() {
                without_uuid.push(profile);
            } else {
                match by_uuid.get(&profile.uuid) {
                    Some(existing)
                        if existing.expiration_timestamp >= profile.expiration_timestamp => {}
                    _ => {
                        by_uuid.insert(profile.uuid.clone(), profile);
                    }
                }
            }
        }
    }

    let mut all: Vec<ProvisioningProfile> = by_uuid.into_values().collect();
    all.extend(without_uuid);
    all.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.uuid.cmp(&b.uuid)));
    all
}

/// Parses 40-character uppercase SHA-1 fingerprints from
/// `security find-identity -v -p codesigning` output.
pub fn parse_find_identity_sha1s(stdout: &str) -> Vec<String> {
    let mut sha1s = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some((idx, rest)) = trimmed.split_once(')') else {
            continue;
        };
        if idx.is_empty() || !idx.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Some(token) = rest.split_whitespace().next() else {
            continue;
        };
        if token.len() == 40 && token.chars().all(|c| c.is_ascii_hexdigit()) {
            let upper = token.to_ascii_uppercase();
            if !sha1s.contains(&upper) {
                sha1s.push(upper);
            }
        }
    }
    sha1s
}

/// Queries the local macOS Keychain for valid code signing identity SHA-1
/// fingerprints (`security find-identity -v -p codesigning`).
///
/// Returns `None` on non-macOS hosts or if `security` cannot be invoked.
pub fn installed_code_signing_identity_sha1s() -> Option<Vec<String>> {
    #[cfg(not(target_os = "macos"))]
    {
        None
    }

    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("security")
            .args(["find-identity", "-v", "-p", "codesigning"])
            .env("LC_ALL", "C")
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Some(parse_find_identity_sha1s(&String::from_utf8_lossy(
            &output.stdout,
        )))
    }
}

/// Inputs for [`generate_export_options`].
#[derive(Debug, Clone)]
pub struct ExportOptionsRequest {
    pub platform: Platform,
    /// Target Bundle IDs to match (main app first, followed by App Extensions).
    pub bundle_ids: Vec<String>,
    /// Desired export method (`None` infers from matched main app profile).
    pub export_method: Option<ExportMethod>,
    /// Optional Team ID filter (otherwise inferred from the main app profile).
    pub team_id: Option<String>,
    /// Optional directories searched (used only for actionable error hints).
    pub searched_dirs: Vec<PathBuf>,
    /// Current wall-clock time used for expiration checks.
    pub now: SystemTime,
}

impl ExportOptionsRequest {
    pub fn new(platform: Platform, bundle_ids: Vec<String>) -> Self {
        Self {
            platform,
            bundle_ids,
            export_method: None,
            team_id: None,
            searched_dirs: Vec::new(),
            now: SystemTime::now(),
        }
    }
}

/// Summary of one matched `(bundle_id -> provisioning profile)` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchedProfile {
    pub bundle_id: String,
    pub profile_name: String,
    pub profile_uuid: String,
    pub team_id: String,
    pub distribution_type: DistributionType,
    pub expiration_date: Option<String>,
}

/// Generated `ExportOptions.plist` configuration ready to render or write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneratedExportOptions {
    pub method: ExportMethod,
    pub team_id: String,
    pub signing_style: String,
    pub provisioning_profiles: BTreeMap<String, String>,
    pub matched_profiles: Vec<MatchedProfile>,
}

impl GeneratedExportOptions {
    /// Renders an Apple XML `ExportOptions.plist` string.
    pub fn render_plist(&self) -> Result<String, ProvisioningError> {
        let mut root = Dictionary::new();
        root.insert(
            "method".to_string(),
            PlistValue::String(self.method.as_plist_value().to_string()),
        );
        root.insert(
            "signingStyle".to_string(),
            PlistValue::String(self.signing_style.clone()),
        );
        root.insert(
            "teamID".to_string(),
            PlistValue::String(self.team_id.clone()),
        );

        let mut profiles_dict = Dictionary::new();
        for (bundle_id, profile_name) in &self.provisioning_profiles {
            profiles_dict.insert(bundle_id.clone(), PlistValue::String(profile_name.clone()));
        }
        root.insert(
            "provisioningProfiles".to_string(),
            PlistValue::Dictionary(profiles_dict),
        );

        let mut buf = Vec::new();
        plist::to_writer_xml(&mut buf, &PlistValue::Dictionary(root))
            .map_err(|e| ProvisioningError::Plist(e.to_string()))?;
        String::from_utf8(buf).map_err(|e| ProvisioningError::Plist(e.to_string()))
    }

    /// Writes the generated `ExportOptions.plist` into an auto-cleaned
    /// temporary file (`.plist`).
    pub fn write_temp_file(&self) -> Result<NamedTempFile, ProvisioningError> {
        let xml = self.render_plist()?;
        let mut file = Builder::new()
            .prefix("fastforge-export-options-")
            .suffix(".plist")
            .tempfile()?;
        file.write_all(xml.as_bytes())?;
        file.flush()?;
        Ok(file)
    }
}

/// Matches installed provisioning profiles against the main App and all App
/// Extension Bundle IDs, validates expiration and local Keychain private keys,
/// and builds a [`GeneratedExportOptions`] ready for `xcodebuild` / `flutter`.
pub fn generate_export_options(
    request: &ExportOptionsRequest,
    profiles: &[ProvisioningProfile],
    available_identity_sha1s: Option<&[String]>,
) -> Result<GeneratedExportOptions, ProvisioningError> {
    let mut bundle_ids: Vec<String> = Vec::new();
    for raw in &request.bundle_ids {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !bundle_ids.iter().any(|b| b == trimmed) {
            bundle_ids.push(trimmed.to_string());
        }
    }
    if bundle_ids.is_empty() {
        return Err(ProvisioningError::NoBundleIds);
    }

    let dirs_hint = if request.searched_dirs.is_empty() {
        String::new()
    } else {
        let list = request
            .searched_dirs
            .iter()
            .map(|d| d.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        format!(" (searched: {list})")
    };

    let mut active_method = request.export_method;
    let mut active_team = request
        .team_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let mut provisioning_profiles = BTreeMap::new();
    let mut matched_profiles = Vec::with_capacity(bundle_ids.len());

    for bundle_id in &bundle_ids {
        let method_hint = active_method
            .map(|m| format!(" with export method `{m}`"))
            .unwrap_or_default();

        // Collect all profiles matching platform + bundle_id (+ method if locked).
        let mut candidates: Vec<(&ProvisioningProfile, BundleMatchKind)> = profiles
            .iter()
            .filter(|p| p.matches_platform(request.platform))
            .filter(|p| active_method.is_none_or(|m| m.matches_distribution(p.distribution_type)))
            .filter_map(|p| p.matches_bundle_id(bundle_id).map(|kind| (p, kind)))
            .collect();

        if candidates.is_empty() {
            return Err(ProvisioningError::NoMatchingProfile {
                bundle_id: bundle_id.clone(),
                method_hint,
                dirs_hint,
            });
        }

        // If a team ID is already locked, prefer profiles from that team; if
        // none belong to that team, report a clear team-mismatch error instead
        // of silently mixing teams.
        if let Some(ref expected_team) = active_team {
            let team_matches: Vec<_> = candidates
                .iter()
                .copied()
                .filter(|(p, _)| p.team_identifier.as_deref() == Some(expected_team.as_str()))
                .collect();
            if team_matches.is_empty() {
                let first = candidates[0].0;
                return Err(ProvisioningError::ConflictingTeamIds {
                    bundle_id: bundle_id.clone(),
                    profile_name: first.name.clone(),
                    expected_team: expected_team.clone(),
                    actual_team: first
                        .team_identifier
                        .clone()
                        .unwrap_or_else(|| "<unknown>".to_string()),
                });
            }
            candidates = team_matches;
        }

        // Partition into non-expired vs expired profiles so expired matches
        // produce a targeted actionable error before building.
        let (valid, mut expired): (Vec<_>, Vec<_>) = candidates
            .into_iter()
            .partition(|(p, _)| !p.is_expired_at(request.now));

        if valid.is_empty() {
            expired.sort_by(|(pa, ka), (pb, kb)| {
                kb.cmp(ka)
                    .then_with(|| pb.expiration_timestamp.cmp(&pa.expiration_timestamp))
            });
            let best_expired = expired[0].0;
            return Err(ProvisioningError::ExpiredProfile {
                bundle_id: bundle_id.clone(),
                profile_name: best_expired.name.clone(),
                profile_uuid: best_expired.uuid.clone(),
                expiration_date: best_expired
                    .expiration_date
                    .clone()
                    .unwrap_or_else(|| "<unknown>".to_string()),
            });
        }

        // Rank valid candidates:
        // 1. Exact bundle match > longer wildcard > `*`
        // 2. Has matching local private key (when keychain identities are known)
        // 3. Export method inference priority (when export_method wasn't specified)
        // 4. Manually installed profile preferred over Xcode-managed profile
        // 5. Latest expiration date
        let mut ranked = valid;
        ranked.sort_by(|(pa, ka), (pb, kb)| {
            let key_a = available_identity_sha1s.is_none_or(|ids| pa.has_matching_identity(ids));
            let key_b = available_identity_sha1s.is_none_or(|ids| pb.has_matching_identity(ids));
            let method_prio_a = if active_method.is_none() {
                pa.distribution_type.to_export_method().inference_priority()
            } else {
                0
            };
            let method_prio_b = if active_method.is_none() {
                pb.distribution_type.to_export_method().inference_priority()
            } else {
                0
            };
            let manual_a = pa.xcode_managed != Some(true);
            let manual_b = pb.xcode_managed != Some(true);

            kb.cmp(ka)
                .then_with(|| key_b.cmp(&key_a))
                .then_with(|| method_prio_b.cmp(&method_prio_a))
                .then_with(|| manual_b.cmp(&manual_a))
                .then_with(|| pb.expiration_timestamp.cmp(&pa.expiration_timestamp))
                .then_with(|| pa.name.cmp(&pb.name))
        });

        let selected = ranked[0].0;

        // Verify local Keychain has a private key matching at least one
        // certificate embedded in the selected profile.
        if let Some(identities) = available_identity_sha1s
            && !selected.has_matching_identity(identities)
        {
            return Err(ProvisioningError::MissingPrivateKey {
                bundle_id: bundle_id.clone(),
                profile_name: selected.name.clone(),
                profile_uuid: selected.uuid.clone(),
                expected_sha1s: selected.developer_certificate_sha1s.join(", "),
            });
        }

        let team_id = selected
            .team_identifier
            .clone()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| ProvisioningError::MissingTeamId {
                profile_name: selected.name.clone(),
                profile_uuid: selected.uuid.clone(),
            })?;

        if active_method.is_none() {
            active_method = Some(selected.distribution_type.to_export_method());
        }
        if active_team.is_none() {
            active_team = Some(team_id.clone());
        }

        provisioning_profiles.insert(bundle_id.clone(), selected.name.clone());
        matched_profiles.push(MatchedProfile {
            bundle_id: bundle_id.clone(),
            profile_name: selected.name.clone(),
            profile_uuid: selected.uuid.clone(),
            team_id,
            distribution_type: selected.distribution_type,
            expiration_date: selected.expiration_date.clone(),
        });
    }

    Ok(GeneratedExportOptions {
        method: active_method.unwrap_or(ExportMethod::AppStoreConnect),
        team_id: active_team.unwrap_or_default(),
        signing_style: "manual".to_string(),
        provisioning_profiles,
        matched_profiles,
    })
}

/// Discovers the main App and App Extension Bundle IDs from an `.xcarchive`
/// bundle (`Products/Applications/*.app` and nested `PlugIns/*.appex` /
/// `Watch/*.app`).
pub fn discover_bundle_ids_from_xcarchive(archive_path: &Path) -> Vec<String> {
    let mut bundle_ids = Vec::new();
    let apps_dir = archive_path.join("Products").join("Applications");
    let Ok(entries) = std::fs::read_dir(&apps_dir) else {
        return bundle_ids;
    };

    let mut apps: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        })
        .collect();
    apps.sort();

    for app in apps {
        collect_bundle_ids_from_app_bundle(&app, &mut bundle_ids);
    }
    bundle_ids
}

fn collect_bundle_ids_from_app_bundle(bundle_dir: &Path, out: &mut Vec<String>) {
    // Check both iOS (`Info.plist`) and macOS (`Contents/Info.plist`) layouts.
    for candidate in [
        bundle_dir.join("Info.plist"),
        bundle_dir.join("Contents").join("Info.plist"),
    ] {
        if let Some(id) = read_cf_bundle_identifier(&candidate) {
            push_unique(out, id);
            break;
        }
    }

    // Collect nested App Extensions (`PlugIns/*.appex` and `Contents/PlugIns/*.appex`).
    for plugins_dir in [
        bundle_dir.join("PlugIns"),
        bundle_dir.join("Contents").join("PlugIns"),
    ] {
        if let Ok(entries) = std::fs::read_dir(&plugins_dir) {
            let mut appexes: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && p.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
                            ext.eq_ignore_ascii_case("appex") || ext.eq_ignore_ascii_case("xpc")
                        })
                })
                .collect();
            appexes.sort();
            for appex in appexes {
                collect_bundle_ids_from_app_bundle(&appex, out);
            }
        }
    }

    // Collect embedded watchOS apps (`Watch/*.app`).
    let watch_dir = bundle_dir.join("Watch");
    if let Ok(entries) = std::fs::read_dir(&watch_dir) {
        let mut watches: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
            })
            .collect();
        watches.sort();
        for watch_app in watches {
            collect_bundle_ids_from_app_bundle(&watch_app, out);
        }
    }
}

fn read_cf_bundle_identifier(info_plist: &Path) -> Option<String> {
    let dict = PlistValue::from_file(info_plist).ok()?.into_dictionary()?;
    let id = plist_text(&dict, "CFBundleIdentifier")?;
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.contains("$(") {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Discovers the main App and App Extension `PRODUCT_BUNDLE_IDENTIFIER` values
/// from an Xcode project (`<path>/project.pbxproj`), excluding unit/UI test
/// targets and ordering main applications ahead of extensions.
pub fn discover_bundle_ids_from_xcodeproj(
    xcodeproj: &Path,
    configuration: Option<&str>,
) -> Vec<String> {
    let pbxproj_path = if xcodeproj
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "project.pbxproj")
    {
        xcodeproj.to_path_buf()
    } else {
        xcodeproj.join("project.pbxproj")
    };
    let Ok(content) = std::fs::read_to_string(&pbxproj_path) else {
        return Vec::new();
    };
    parse_pbxproj_bundle_ids(&content, configuration)
}

#[derive(Debug)]
struct PbxNativeTarget {
    is_main_app: bool,
    config_list_id: String,
}

#[derive(Debug)]
struct PbxBuildConfig {
    name: String,
    bundle_id: Option<String>,
}

fn parse_pbxproj_bundle_ids(content: &str, preferred_config: Option<&str>) -> Vec<String> {
    let targets = parse_pbx_native_targets(content);
    let config_lists = parse_pbx_config_lists(content);
    let build_configs = parse_pbx_build_configs(content);

    let mut main_ids = Vec::new();
    let mut extension_ids = Vec::new();

    for target in targets {
        let Some(cfg_ids) = config_lists.get(&target.config_list_id) else {
            continue;
        };
        let resolved: Vec<&PbxBuildConfig> = cfg_ids
            .iter()
            .filter_map(|id| build_configs.get(id))
            .collect();
        if resolved.is_empty() {
            continue;
        }
        let chosen = choose_build_config(&resolved, preferred_config);
        if let Some(bundle_id) = chosen.and_then(|c| c.bundle_id.as_deref()) {
            if target.is_main_app {
                push_unique(&mut main_ids, bundle_id.to_string());
            } else {
                push_unique(&mut extension_ids, bundle_id.to_string());
            }
        }
    }

    let mut combined = main_ids;
    for ext in extension_ids {
        push_unique(&mut combined, ext);
    }
    combined
}

fn choose_build_config<'a>(
    configs: &[&'a PbxBuildConfig],
    preferred: Option<&str>,
) -> Option<&'a PbxBuildConfig> {
    if let Some(pref) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(exact) = configs
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(pref) && c.bundle_id.is_some())
        {
            return Some(exact);
        }
        let release_flavor = format!("Release-{pref}");
        if let Some(flavored) = configs
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(&release_flavor) && c.bundle_id.is_some())
        {
            return Some(flavored);
        }
    }
    if let Some(release) = configs
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("Release") && c.bundle_id.is_some())
    {
        return Some(release);
    }
    if let Some(release_any) = configs
        .iter()
        .find(|c| c.name.to_ascii_lowercase().starts_with("release") && c.bundle_id.is_some())
    {
        return Some(release_any);
    }
    configs.iter().find(|c| c.bundle_id.is_some()).copied()
}

fn extract_pbx_section<'a>(content: &'a str, section: &str) -> Option<&'a str> {
    let start_marker = format!("/* Begin {section} section */");
    let end_marker = format!("/* End {section} section */");
    let start = content.find(&start_marker)? + start_marker.len();
    let end = content[start..].find(&end_marker)? + start;
    Some(&content[start..end])
}

/// Splits top-level `<ID> /* ... */ = { ... };` entries inside a pbxproj section.
fn iter_pbx_entries(section_body: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let bytes = section_body.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Skip whitespace and comments
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            if let Some(end) = section_body[i + 2..].find("*/") {
                i += 2 + end + 2;
                continue;
            } else {
                break;
            }
        }
        // Read object ID token
        let id_start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
        {
            i += 1;
        }
        let id = section_body[id_start..i].trim().to_string();
        if id.is_empty() {
            i += 1;
            continue;
        }

        // Find opening `{` after `=`
        let Some(eq_rel) = section_body[i..].find('=') else {
            break;
        };
        i += eq_rel + 1;
        let Some(brace_rel) = section_body[i..].find('{') else {
            break;
        };
        let block_start = i + brace_rel;

        // Walk matching braces while respecting quoted strings and comments
        let mut depth = 0usize;
        let mut in_quotes = false;
        let mut j = block_start;
        while j < bytes.len() {
            let b = bytes[j];
            if in_quotes {
                if b == b'\\' {
                    j += 2;
                    continue;
                }
                if b == b'"' {
                    in_quotes = false;
                }
                j += 1;
                continue;
            }
            if b == b'"' {
                in_quotes = true;
                j += 1;
                continue;
            }
            if j + 1 < bytes.len() && b == b'/' && bytes[j + 1] == b'*' {
                if let Some(end) = section_body[j + 2..].find("*/") {
                    j += 2 + end + 2;
                    continue;
                } else {
                    break;
                }
            }
            if b == b'{' {
                depth += 1;
            } else if b == b'}' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let body = section_body[block_start + 1..j].to_string();
                    entries.push((id, body));
                    i = j + 1;
                    // Skip trailing `;`
                    if let Some(semi_rel) = section_body[i..].find(';') {
                        i += semi_rel + 1;
                    }
                    break;
                }
            }
            j += 1;
        }
        if depth != 0 {
            break;
        }
    }

    entries
}

fn parse_pbx_native_targets(content: &str) -> Vec<PbxNativeTarget> {
    let Some(section) = extract_pbx_section(content, "PBXNativeTarget") else {
        return Vec::new();
    };
    let mut targets = Vec::new();
    for (_id, body) in iter_pbx_entries(section) {
        let Some(product_type) = extract_pbx_scalar(&body, "productType") else {
            continue;
        };
        let is_main_app = product_type == "com.apple.product-type.application";
        let is_extension = matches!(
            product_type.as_str(),
            "com.apple.product-type.app-extension"
                | "com.apple.product-type.watchkit2-extension"
                | "com.apple.product-type.application.watchapp2"
                | "com.apple.product-type.xpc-service"
        );
        if !is_main_app && !is_extension {
            continue;
        }
        if let Some(config_list_id) = extract_pbx_object_ref(&body, "buildConfigurationList") {
            targets.push(PbxNativeTarget {
                is_main_app,
                config_list_id,
            });
        }
    }
    targets
}

fn parse_pbx_config_lists(content: &str) -> HashMap<String, Vec<String>> {
    let Some(section) = extract_pbx_section(content, "XCConfigurationList") else {
        return HashMap::new();
    };
    let mut lists = HashMap::new();
    for (id, body) in iter_pbx_entries(section) {
        if let Some(start) = body.find("buildConfigurations")
            && let Some(open) = body[start..].find('(')
            && let Some(close) = body[start + open..].find(')')
        {
            let inner = &body[start + open + 1..start + open + close];
            let refs: Vec<String> = inner
                .split(',')
                .filter_map(|item| {
                    let clean = strip_block_comments(item);
                    let token = clean.trim().trim_matches('"');
                    (!token.is_empty()).then(|| token.to_string())
                })
                .collect();
            lists.insert(id, refs);
        }
    }
    lists
}

fn parse_pbx_build_configs(content: &str) -> HashMap<String, PbxBuildConfig> {
    let Some(section) = extract_pbx_section(content, "XCBuildConfiguration") else {
        return HashMap::new();
    };
    let mut configs = HashMap::new();
    for (id, body) in iter_pbx_entries(section) {
        let name = extract_pbx_scalar(&body, "name").unwrap_or_default();
        let raw_bundle_id = extract_pbx_scalar(&body, "PRODUCT_BUNDLE_IDENTIFIER");
        let bundle_id = raw_bundle_id.and_then(|val| {
            let trimmed = val.trim();
            if trimmed.is_empty() || trimmed.contains("$(") || trimmed.contains("${") {
                None
            } else {
                Some(trimmed.to_string())
            }
        });
        configs.insert(id, PbxBuildConfig { name, bundle_id });
    }
    configs
}

fn extract_pbx_scalar(body: &str, key: &str) -> Option<String> {
    let mut search_from = 0;
    while let Some(pos) = body[search_from..].find(key) {
        let abs = search_from + pos;
        let before_ok = abs == 0 || {
            let prev = body.as_bytes()[abs - 1];
            prev.is_ascii_whitespace() || prev == b';' || prev == b'{' || prev == b'"'
        };
        let after_key = abs + key.len();
        let rest = &body[after_key..];
        let rest_trimmed = rest.trim_start_matches('"').trim_start();
        if before_ok
            && let Some(after_eq) = rest_trimmed.strip_prefix('=')
            && let Some(semi) = after_eq.find(';')
        {
            let raw = strip_block_comments(&after_eq[..semi]);
            let val = raw.trim().trim_matches('"').trim();
            return Some(val.to_string());
        }
        search_from = after_key;
    }
    None
}

fn extract_pbx_object_ref(body: &str, key: &str) -> Option<String> {
    let raw = extract_pbx_scalar(body, key)?;
    let token = raw.split_whitespace().next()?;
    (!token.is_empty()).then(|| token.to_string())
}

fn strip_block_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn strip_app_id_prefix(app_id: &str, prefix: Option<&str>) -> String {
    if let Some(prefix) = prefix.filter(|p| !p.is_empty())
        && let Some(rest) = app_id.strip_prefix(&format!("{prefix}."))
    {
        return rest.to_string();
    }
    // Fallback: strip leading 10-character Apple Team/App ID prefix if present.
    if let Some((first, rest)) = app_id.split_once('.')
        && first.len() == 10
        && first.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return rest.to_string();
    }
    app_id.to_string()
}

fn classify_distribution(profile: &Dictionary) -> DistributionType {
    let entitlements = profile
        .get("Entitlements")
        .and_then(PlistValue::as_dictionary);
    let debuggable = entitlements
        .and_then(|ent| {
            plist_flag(ent, "get-task-allow")
                .or_else(|| plist_flag(ent, "com.apple.security.get-task-allow"))
        })
        .unwrap_or(false);

    let macos = plist_text_array(profile, "Platform").is_some_and(|platforms| {
        platforms
            .iter()
            .any(|p| p.eq_ignore_ascii_case("osx") || p.eq_ignore_ascii_case("macos"))
    });

    if profile.contains_key("ProvisionedDevices") {
        if debuggable {
            DistributionType::Development
        } else {
            DistributionType::AdHoc
        }
    } else if plist_flag(profile, "ProvisionsAllDevices").unwrap_or(false) {
        if macos {
            DistributionType::DeveloperId
        } else {
            DistributionType::Enterprise
        }
    } else {
        DistributionType::AppStore
    }
}

fn plist_text(dict: &Dictionary, key: &str) -> Option<String> {
    match dict.get(key)? {
        PlistValue::String(value) => Some(value.clone()),
        PlistValue::Integer(value) => Some(value.to_string()),
        PlistValue::Real(value) => Some(value.to_string()),
        PlistValue::Boolean(value) => Some(value.to_string()),
        PlistValue::Date(value) => Some(value.to_xml_format()),
        _ => None,
    }
}

fn plist_flag(dict: &Dictionary, key: &str) -> Option<bool> {
    match dict.get(key)? {
        PlistValue::Boolean(value) => Some(*value),
        PlistValue::Integer(value) => Some(value.as_signed().unwrap_or(0) != 0),
        PlistValue::String(value) => match value.to_ascii_lowercase().as_str() {
            "yes" | "true" | "1" => Some(true),
            "no" | "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn plist_text_array(dict: &Dictionary, key: &str) -> Option<Vec<String>> {
    let array = dict.get(key)?.as_array()?;
    let values: Vec<String> = array
        .iter()
        .filter_map(|value| value.as_string().map(str::to_string))
        .collect();
    (!values.is_empty()).then_some(values)
}

fn sha1_uppercase_hex(bytes: &[u8]) -> String {
    let digest = Sha1::digest(bytes);
    let mut hex = String::with_capacity(40);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02X}");
    }
    hex
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn push_unique(out: &mut Vec<String>, item: String) {
    if !out.iter().any(|existing| existing == &item) {
        out.push(item);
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

/// Returns `true` when `ids` contains any duplicate entries — helper kept
/// internal to verify uniqueness invariants in tests.
#[cfg(test)]
fn has_duplicates(items: &[String]) -> bool {
    let set: std::collections::HashSet<&str> = items.iter().map(String::as_str).collect();
    set.len() != items.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[allow(clippy::too_many_arguments)]
    fn fake_cms_profile(
        name: &str,
        uuid: &str,
        team_id: &str,
        app_id: &str,
        dist: DistributionType,
        platform: &str,
        expiration_iso: &str,
        cert_der: &[u8],
        xcode_managed: bool,
    ) -> Vec<u8> {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;

        let cert_b64 = STANDARD.encode(cert_der);
        let extra = match dist {
            DistributionType::AppStore => String::new(),
            DistributionType::AdHoc => {
                "<key>ProvisionedDevices</key><array><string>00008110-1234</string></array>"
                    .to_string()
            }
            DistributionType::Development => {
                "<key>ProvisionedDevices</key><array><string>00008110-1234</string></array>"
                    .to_string()
            }
            DistributionType::Enterprise | DistributionType::DeveloperId => {
                "<key>ProvisionsAllDevices</key><true/>".to_string()
            }
        };
        let get_task_allow = if dist == DistributionType::Development {
            "<true/>"
        } else {
            "<false/>"
        };
        let app_id_key = if platform == "OSX" {
            "com.apple.application-identifier"
        } else {
            "application-identifier"
        };
        let managed = if xcode_managed { "<true/>" } else { "<false/>" };

        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>AppIDName</key><string>{name}</string>
  <key>ApplicationIdentifierPrefix</key><array><string>{team_id}</string></array>
  <key>CreationDate</key><date>2026-01-01T00:00:00Z</date>
  <key>DeveloperCertificates</key><array><data>{cert_b64}</data></array>
  <key>Entitlements</key>
  <dict>
    <key>{app_id_key}</key><string>{app_id}</string>
    <key>get-task-allow</key>{get_task_allow}
  </dict>
  <key>ExpirationDate</key><date>{expiration_iso}</date>
  <key>IsXcodeManaged</key>{managed}
  <key>Name</key><string>{name}</string>
  <key>Platform</key><array><string>{platform}</string></array>
  <key>TeamIdentifier</key><array><string>{team_id}</string></array>
  <key>TeamName</key><string>Acme Corp</string>
  <key>UUID</key><string>{uuid}</string>
  {extra}
</dict>
</plist>"#
        );

        // Wrap in synthetic CMS DER prefix/suffix to mirror real .mobileprovision files.
        let mut cms = vec![0x30, 0x82, 0x05, 0x00, 0x06, 0x09];
        cms.extend_from_slice(xml.as_bytes());
        cms.extend_from_slice(b"\x31\x00SIGTRAILER");
        cms
    }

    fn fixed_now() -> SystemTime {
        // 2026-06-01T00:00:00Z
        UNIX_EPOCH + Duration::from_secs(1_780_272_000)
    }

    #[test]
    fn parses_cms_mobileprovision_and_extracts_cert_sha1_and_bundle_id() {
        let cert_der = b"synthetic-der-certificate-bytes";
        let bytes = fake_cms_profile(
            "Acme App Store",
            "11111111-2222-3333-4444-555555555555",
            "ABCDE12345",
            "ABCDE12345.com.acme.demo",
            DistributionType::AppStore,
            "iOS",
            "2027-01-01T00:00:00Z",
            cert_der,
            false,
        );
        let profile = ProvisioningProfile::parse(&bytes).expect("parse profile");
        assert_eq!(profile.name, "Acme App Store");
        assert_eq!(profile.uuid, "11111111-2222-3333-4444-555555555555");
        assert_eq!(profile.team_identifier.as_deref(), Some("ABCDE12345"));
        assert_eq!(profile.bundle_id_pattern.as_deref(), Some("com.acme.demo"));
        assert_eq!(profile.distribution_type, DistributionType::AppStore);
        assert_eq!(
            profile.developer_certificate_sha1s,
            vec![sha1_uppercase_hex(cert_der)]
        );
        assert!(!profile.is_expired_at(fixed_now()));
        assert_eq!(
            profile.matches_bundle_id("com.acme.demo"),
            Some(BundleMatchKind::Exact)
        );
        assert_eq!(profile.matches_bundle_id("com.acme.other"), None);
    }

    #[test]
    fn single_target_generates_export_options_for_all_four_ios_methods() {
        let cert = b"dist-cert";
        let cert_sha1 = sha1_uppercase_hex(cert);

        for (dist, method) in [
            (DistributionType::AppStore, ExportMethod::AppStoreConnect),
            (DistributionType::AdHoc, ExportMethod::ReleaseTesting),
            (DistributionType::Enterprise, ExportMethod::Enterprise),
            (DistributionType::Development, ExportMethod::Debugging),
        ] {
            let profile = ProvisioningProfile::parse(&fake_cms_profile(
                &format!("Profile {method}"),
                "UUID-1",
                "TEAM999999",
                "TEAM999999.com.example.app",
                dist,
                "iOS",
                "2027-06-01T00:00:00Z",
                cert,
                false,
            ))
            .unwrap();

            let mut req =
                ExportOptionsRequest::new(Platform::IOS, vec!["com.example.app".to_string()]);
            req.export_method = Some(method);
            req.now = fixed_now();

            let generated =
                generate_export_options(&req, &[profile], Some(std::slice::from_ref(&cert_sha1)))
                    .unwrap();
            assert_eq!(generated.method, method);
            assert_eq!(generated.team_id, "TEAM999999");
            assert_eq!(generated.signing_style, "manual");
            assert_eq!(
                generated
                    .provisioning_profiles
                    .get("com.example.app")
                    .map(String::as_str),
                Some(format!("Profile {method}").as_str())
            );

            // Round-trip the rendered XML plist to guarantee valid Apple XML.
            let xml = generated.render_plist().unwrap();
            let parsed = PlistValue::from_reader(Cursor::new(xml.as_bytes()))
                .unwrap()
                .into_dictionary()
                .unwrap();
            assert_eq!(
                parsed.get("method").and_then(PlistValue::as_string),
                Some(method.as_plist_value())
            );
            assert_eq!(
                parsed.get("teamID").and_then(PlistValue::as_string),
                Some("TEAM999999")
            );
            assert_eq!(
                parsed.get("signingStyle").and_then(PlistValue::as_string),
                Some("manual")
            );
        }
    }

    #[test]
    fn multi_target_matches_main_app_and_app_extensions_preferring_exact_and_freshest() {
        let cert = b"shared-dist-cert";
        let cert_sha1 = sha1_uppercase_hex(cert);

        let profiles = vec![
            // Older exact profile for main app
            ProvisioningProfile::parse(&fake_cms_profile(
                "Main App Old",
                "UUID-MAIN-OLD",
                "TEAM123456",
                "TEAM123456.com.example.app",
                DistributionType::AppStore,
                "iOS",
                "2026-09-01T00:00:00Z",
                cert,
                false,
            ))
            .unwrap(),
            // Newer exact profile for main app (should win over older & wildcard)
            ProvisioningProfile::parse(&fake_cms_profile(
                "Main App Current",
                "UUID-MAIN-NEW",
                "TEAM123456",
                "TEAM123456.com.example.app",
                DistributionType::AppStore,
                "iOS",
                "2027-09-01T00:00:00Z",
                cert,
                false,
            ))
            .unwrap(),
            // Broad wildcard profile
            ProvisioningProfile::parse(&fake_cms_profile(
                "Wildcard All",
                "UUID-WILD-ALL",
                "TEAM123456",
                "TEAM123456.*",
                DistributionType::AppStore,
                "iOS",
                "2028-01-01T00:00:00Z",
                cert,
                false,
            ))
            .unwrap(),
            // Narrower wildcard for app extensions
            ProvisioningProfile::parse(&fake_cms_profile(
                "Extensions Wildcard",
                "UUID-WILD-EXT",
                "TEAM123456",
                "TEAM123456.com.example.app.*",
                DistributionType::AppStore,
                "iOS",
                "2027-06-01T00:00:00Z",
                cert,
                false,
            ))
            .unwrap(),
            // Exact profile for NotificationService extension
            ProvisioningProfile::parse(&fake_cms_profile(
                "NotificationService AppStore",
                "UUID-NOTIF",
                "TEAM123456",
                "TEAM123456.com.example.app.NotificationService",
                DistributionType::AppStore,
                "iOS",
                "2027-03-01T00:00:00Z",
                cert,
                false,
            ))
            .unwrap(),
        ];

        let mut req = ExportOptionsRequest::new(
            Platform::IOS,
            vec![
                "com.example.app".into(),
                "com.example.app.NotificationService".into(),
                "com.example.app.WidgetExtension".into(),
            ],
        );
        req.now = fixed_now();

        let generated =
            generate_export_options(&req, &profiles, Some(std::slice::from_ref(&cert_sha1)))
                .unwrap();

        assert_eq!(generated.method, ExportMethod::AppStoreConnect);
        assert_eq!(generated.team_id, "TEAM123456");
        assert_eq!(generated.provisioning_profiles.len(), 3);
        assert_eq!(
            generated.provisioning_profiles["com.example.app"],
            "Main App Current"
        );
        assert_eq!(
            generated.provisioning_profiles["com.example.app.NotificationService"],
            "NotificationService AppStore"
        );
        // WidgetExtension has no exact match -> picks narrower `com.example.app.*` over `*`.
        assert_eq!(
            generated.provisioning_profiles["com.example.app.WidgetExtension"],
            "Extensions Wildcard"
        );
    }

    #[test]
    fn rejects_expired_profile_and_missing_local_private_key_before_build() {
        let cert = b"missing-key-cert";
        let expired = ProvisioningProfile::parse(&fake_cms_profile(
            "Expired AppStore",
            "UUID-EXP",
            "TEAM123456",
            "TEAM123456.com.example.app",
            DistributionType::AppStore,
            "iOS",
            "2026-01-15T00:00:00Z",
            cert,
            false,
        ))
        .unwrap();

        let mut req = ExportOptionsRequest::new(Platform::IOS, vec!["com.example.app".into()]);
        req.now = fixed_now();

        let err = generate_export_options(&req, &[expired], None).unwrap_err();
        assert!(matches!(err, ProvisioningError::ExpiredProfile { .. }));
        assert!(err.to_string().contains("expired"));

        let valid = ProvisioningProfile::parse(&fake_cms_profile(
            "Valid AppStore",
            "UUID-VALID",
            "TEAM123456",
            "TEAM123456.com.example.app",
            DistributionType::AppStore,
            "iOS",
            "2027-06-01T00:00:00Z",
            cert,
            false,
        ))
        .unwrap();

        let other_sha1 = sha1_uppercase_hex(b"unrelated-keychain-cert");
        let err = generate_export_options(&req, &[valid], Some(&[other_sha1])).unwrap_err();
        assert!(matches!(err, ProvisioningError::MissingPrivateKey { .. }));
        assert!(err.to_string().contains("private key"));
    }

    #[test]
    fn discovers_main_app_and_extensions_from_xcodeproj_excluding_tests() {
        let pbxproj = r#"// !$*UTF8*$!
{
/* Begin PBXNativeTarget section */
		97C146ED1CF9000F007C117D /* Runner */ = {
			isa = PBXNativeTarget;
			buildConfigurationList = 97C147051CF9000F007C117D /* Build configuration list for PBXNativeTarget "Runner" */;
			name = Runner;
			productType = "com.apple.product-type.application";
		};
		AA1122334455667788990001 /* WidgetExtension */ = {
			isa = PBXNativeTarget;
			buildConfigurationList = AA1122334455667788990002 /* Build configuration list for PBXNativeTarget "WidgetExtension" */;
			name = WidgetExtension;
			productType = "com.apple.product-type.app-extension";
		};
		BB1122334455667788990001 /* RunnerTests */ = {
			isa = PBXNativeTarget;
			buildConfigurationList = BB1122334455667788990002 /* Build configuration list for PBXNativeTarget "RunnerTests" */;
			name = RunnerTests;
			productType = "com.apple.product-type.bundle.unit-test";
		};
/* End PBXNativeTarget section */
/* Begin XCBuildConfiguration section */
		97C147061CF9000F007C117D /* Debug */ = {
			isa = XCBuildConfiguration;
			buildSettings = {
				PRODUCT_BUNDLE_IDENTIFIER = com.example.app.debug;
			};
			name = Debug;
		};
		97C147071CF9000F007C117D /* Release */ = {
			isa = XCBuildConfiguration;
			buildSettings = {
				PRODUCT_BUNDLE_IDENTIFIER = com.example.app;
			};
			name = Release;
		};
		97C147081CF9000F007C117D /* Release-prod */ = {
			isa = XCBuildConfiguration;
			buildSettings = {
				PRODUCT_BUNDLE_IDENTIFIER = com.example.app.prod;
			};
			name = "Release-prod";
		};
		AA1122334455667788990003 /* Release */ = {
			isa = XCBuildConfiguration;
			buildSettings = {
				PRODUCT_BUNDLE_IDENTIFIER = "com.example.app.widget";
			};
			name = Release;
		};
		BB1122334455667788990003 /* Release */ = {
			isa = XCBuildConfiguration;
			buildSettings = {
				PRODUCT_BUNDLE_IDENTIFIER = com.example.app.tests;
			};
			name = Release;
		};
/* End XCBuildConfiguration section */
/* Begin XCConfigurationList section */
		97C147051CF9000F007C117D /* Build configuration list for PBXNativeTarget "Runner" */ = {
			isa = XCConfigurationList;
			buildConfigurations = (
				97C147061CF9000F007C117D /* Debug */,
				97C147071CF9000F007C117D /* Release */,
				97C147081CF9000F007C117D /* Release-prod */,
			);
		};
		AA1122334455667788990002 /* Build configuration list for PBXNativeTarget "WidgetExtension" */ = {
			isa = XCConfigurationList;
			buildConfigurations = (
				AA1122334455667788990003 /* Release */,
			);
		};
		BB1122334455667788990002 /* Build configuration list for PBXNativeTarget "RunnerTests" */ = {
			isa = XCConfigurationList;
			buildConfigurations = (
				BB1122334455667788990003 /* Release */,
			);
		};
/* End XCConfigurationList section */
}
"#;

        let default_ids = parse_pbxproj_bundle_ids(pbxproj, None);
        assert_eq!(
            default_ids,
            vec!["com.example.app", "com.example.app.widget"]
        );
        assert!(!has_duplicates(&default_ids));

        let prod_ids = parse_pbxproj_bundle_ids(pbxproj, Some("prod"));
        assert_eq!(
            prod_ids,
            vec!["com.example.app.prod", "com.example.app.widget"]
        );
    }

    #[test]
    fn discovers_bundle_ids_from_xcarchive_with_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("Products/Applications/Runner.app");
        let ext = app.join("PlugIns/ShareExtension.appex");
        std::fs::create_dir_all(&ext).unwrap();

        let write_info = |path: PathBuf, id: &str| {
            let mut dict = Dictionary::new();
            dict.insert("CFBundleIdentifier".into(), PlistValue::String(id.into()));
            PlistValue::Dictionary(dict).to_file_xml(path).unwrap();
        };
        write_info(app.join("Info.plist"), "com.example.app");
        write_info(ext.join("Info.plist"), "com.example.app.ShareExtension");

        assert_eq!(
            discover_bundle_ids_from_xcarchive(tmp.path()),
            vec!["com.example.app", "com.example.app.ShareExtension"]
        );
    }

    #[test]
    fn scan_provisioning_profiles_deduplicates_by_uuid() {
        let tmp = tempfile::tempdir().unwrap();
        let dir1 = tmp.path().join("xcode16");
        let dir2 = tmp.path().join("legacy");
        std::fs::create_dir_all(&dir1).unwrap();
        std::fs::create_dir_all(&dir2).unwrap();

        let cert = b"cert";
        std::fs::write(
            dir1.join("a.mobileprovision"),
            fake_cms_profile(
                "App Store",
                "SAME-UUID",
                "TEAM123456",
                "TEAM123456.com.example.app",
                DistributionType::AppStore,
                "iOS",
                "2027-01-01T00:00:00Z",
                cert,
                false,
            ),
        )
        .unwrap();
        std::fs::write(
            dir2.join("b.mobileprovision"),
            fake_cms_profile(
                "App Store",
                "SAME-UUID",
                "TEAM123456",
                "TEAM123456.com.example.app",
                DistributionType::AppStore,
                "iOS",
                "2026-06-01T00:00:00Z",
                cert,
                false,
            ),
        )
        .unwrap();

        let scanned = scan_provisioning_profiles(&[dir1, dir2]);
        assert_eq!(scanned.len(), 1);
        assert_eq!(
            scanned[0].expiration_date.as_deref(),
            Some("2027-01-01T00:00:00Z")
        );
    }

    #[test]
    fn parse_find_identity_sha1s_and_export_method_aliases() {
        let output = r#"
  1) 0123456789abcdef0123456789abcdef01234567 "Apple Distribution: Acme (TEAM1)"
  2) FEDCBA9876543210FEDCBA9876543210FEDCBA98 "Apple Development: Dev (TEAM1)"
     2 valid identities found
"#;
        assert_eq!(
            parse_find_identity_sha1s(output),
            vec![
                "0123456789ABCDEF0123456789ABCDEF01234567",
                "FEDCBA9876543210FEDCBA9876543210FEDCBA98",
            ]
        );
        assert_eq!(
            "app-store".parse::<ExportMethod>().unwrap(),
            ExportMethod::AppStoreConnect
        );
        assert_eq!(
            "ad-hoc".parse::<ExportMethod>().unwrap(),
            ExportMethod::ReleaseTesting
        );
        assert_eq!(
            "development".parse::<ExportMethod>().unwrap(),
            ExportMethod::Debugging
        );
        assert_eq!(
            "enterprise".parse::<ExportMethod>().unwrap(),
            ExportMethod::Enterprise
        );
        assert!("invalid-method".parse::<ExportMethod>().is_err());
    }
}
