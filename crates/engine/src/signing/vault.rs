use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Certificate categories stored under `certs/<category>/` in the vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertType {
    Development,
    Distribution,
    DeveloperId,
}

impl CertType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Distribution => "distribution",
            Self::DeveloperId => "developer_id",
        }
    }
}

impl fmt::Display for CertType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CertType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "development" | "dev" => Ok(Self::Development),
            "distribution" | "dist" | "appstore" | "adhoc" | "ad-hoc" | "enterprise" => {
                Ok(Self::Distribution)
            }
            "developer_id" | "developer-id" | "developerid" => Ok(Self::DeveloperId),
            other => Err(format!(
                "unsupported cert type '{other}' (expected: development, distribution, developer_id)"
            )),
        }
    }
}

/// Provisioning profile categories stored under `profiles/<category>/` in the vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileType {
    Development,
    Adhoc,
    Appstore,
    Enterprise,
    DeveloperId,
}

impl ProfileType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Adhoc => "adhoc",
            Self::Appstore => "appstore",
            Self::Enterprise => "enterprise",
            Self::DeveloperId => "developer_id",
        }
    }

    /// Corresponding certificate category needed to sign with this profile.
    pub fn cert_type(&self) -> CertType {
        match self {
            Self::Development => CertType::Development,
            Self::Adhoc | Self::Appstore | Self::Enterprise => CertType::Distribution,
            Self::DeveloperId => CertType::DeveloperId,
        }
    }
}

impl fmt::Display for ProfileType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProfileType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "development" | "dev" => Ok(Self::Development),
            "adhoc" | "ad-hoc" | "ad_hoc" => Ok(Self::Adhoc),
            "appstore" | "app-store" | "app_store" => Ok(Self::Appstore),
            "enterprise" => Ok(Self::Enterprise),
            "developer_id" | "developer-id" | "developerid" => Ok(Self::DeveloperId),
            other => Err(format!(
                "unsupported profile type '{other}' (expected: development, adhoc, appstore, enterprise, developer_id)"
            )),
        }
    }
}

/// Kind of Apple signing asset in the encrypted vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Certificate,
    Profile,
}

/// Logical descriptor of an encrypted asset in the vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultAsset {
    /// Vault key (e.g. `certs/distribution/my_team.p12.enc`).
    pub key: String,
    pub kind: AssetKind,
    /// Category folder (`development`, `distribution`, `appstore`, ...).
    pub category: String,
    /// Plaintext filename without the `.enc` suffix.
    pub filename: String,
    /// Optional decrypted provisioning profile metadata (only populated on inspect/sync).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_meta: Option<ProfileMetadata>,
}

/// Non-sensitive metadata extracted from a decrypted Apple provisioning profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distribution_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expiration_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expired: Option<bool>,
}

/// Builds the vault key for an encrypted `.p12` certificate.
pub fn cert_vault_key(cert_type: CertType, stem: &str) -> String {
    let clean = sanitize_asset_stem(stem);
    let filename = if clean.ends_with(".p12") {
        format!("{clean}.enc")
    } else {
        format!("{clean}.p12.enc")
    };
    format!("certs/{}/{filename}", cert_type.as_str())
}

/// Builds the vault key for an encrypted provisioning profile.
pub fn profile_vault_key(profile_type: ProfileType, stem: &str, extension: &str) -> String {
    let clean = sanitize_asset_stem(stem);
    let ext = extension.trim_start_matches('.');
    let ext = if ext.is_empty() {
        "mobileprovision"
    } else {
        ext
    };
    let filename = if clean.ends_with(&format!(".{ext}")) {
        format!("{clean}.enc")
    } else {
        format!("{clean}.{ext}.enc")
    };
    format!("profiles/{}/{filename}", profile_type.as_str())
}

/// Parses a vault key into a [`VaultAsset`] if it follows the vault layout.
pub fn parse_vault_key(key: &str) -> Option<VaultAsset> {
    let normalized = key.trim_start_matches('/');
    let plain = normalized.strip_suffix(".enc")?;
    let mut parts = plain.split('/');
    let root = parts.next()?;
    let category = parts.next()?;
    let filename = parts.next()?;
    if parts.next().is_some() || category.is_empty() || filename.is_empty() {
        return None;
    }

    let kind = match root {
        "certs" if filename.ends_with(".p12") || filename.ends_with(".cer") => {
            AssetKind::Certificate
        }
        "profiles"
            if filename.ends_with(".mobileprovision")
                || filename.ends_with(".provisionprofile") =>
        {
            AssetKind::Profile
        }
        _ => return None,
    };

    Some(VaultAsset {
        key: normalized.to_string(),
        kind,
        category: category.to_string(),
        filename: filename.to_string(),
        profile_meta: None,
    })
}

/// Extracts [`ProfileMetadata`] from decrypted provisioning profile bytes.
pub fn extract_profile_metadata(bytes: &[u8]) -> Option<ProfileMetadata> {
    let val = crate::analyzer::provisioning::parse(bytes)?;
    let obj = val.as_object()?;
    let str_field = |k: &str| obj.get(k).and_then(|v| v.as_str()).map(ToString::to_string);
    Some(ProfileMetadata {
        name: str_field("name"),
        uuid: str_field("uuid"),
        team_id: str_field("teamIdentifier"),
        team_name: str_field("teamName"),
        distribution_type: str_field("distributionType"),
        expiration_date: str_field("expirationDate"),
        expired: obj.get("expired").and_then(|v| v.as_bool()),
    })
}

fn sanitize_asset_stem(raw: &str) -> String {
    raw.trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_parses_vault_keys() {
        let cert_key = cert_vault_key(CertType::Distribution, "team_dist");
        assert_eq!(cert_key, "certs/distribution/team_dist.p12.enc");
        let parsed = parse_vault_key(&cert_key).unwrap();
        assert_eq!(parsed.kind, AssetKind::Certificate);
        assert_eq!(parsed.category, "distribution");
        assert_eq!(parsed.filename, "team_dist.p12");

        let prof_key =
            profile_vault_key(ProfileType::Appstore, "com.example.app", "mobileprovision");
        assert_eq!(
            prof_key,
            "profiles/appstore/com.example.app.mobileprovision.enc"
        );
        let parsed_prof = parse_vault_key(&prof_key).unwrap();
        assert_eq!(parsed_prof.kind, AssetKind::Profile);
        assert_eq!(parsed_prof.category, "appstore");
        assert_eq!(parsed_prof.filename, "com.example.app.mobileprovision");
    }

    #[test]
    fn ignores_non_asset_keys() {
        assert!(parse_vault_key("README.md").is_none());
        assert!(parse_vault_key("certs/distribution/plain.p12").is_none());
        assert!(parse_vault_key("other/a/b.p12.enc").is_none());
    }
}
