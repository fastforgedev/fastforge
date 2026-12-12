use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PagedResponse<T> {
    #[serde(default)]
    pub value: Vec<T>,
    #[serde(rename = "@nextLink", default)]
    pub next_link: Option<String>,
    #[serde(rename = "totalCount", default)]
    pub total_count: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionRef {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub resource_location: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Application {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub primary_name: Option<String>,
    #[serde(default)]
    pub package_family_name: Option<String>,
    #[serde(default)]
    pub package_identity_name: Option<String>,
    #[serde(default)]
    pub publisher_name: Option<String>,
    #[serde(default)]
    pub first_published_date: Option<String>,
    #[serde(default)]
    pub pending_application_submission: Option<SubmissionRef>,
    #[serde(default)]
    pub last_published_application_submission: Option<SubmissionRef>,
    #[serde(default)]
    pub has_advanced_listing_permission: Option<bool>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSubmission {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_details: Option<StatusDetails>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_upload_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friendly_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_publish_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_publish_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_for_certification: Option<String>,
    #[serde(default)]
    pub application_packages: Vec<ApplicationPackage>,
    #[serde(default)]
    pub listings: BTreeMap<String, ListingResource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_delivery_options: Option<PackageDeliveryOptions>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationPackage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub file_status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_direct_x_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_system_ram: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_device_families: Option<Vec<String>>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl ApplicationPackage {
    pub fn pending_upload(file_name: impl Into<String>) -> Self {
        Self {
            id: None,
            file_name: file_name.into(),
            file_status: "PendingUpload".to_string(),
            version: None,
            architecture: None,
            languages: None,
            capabilities: None,
            minimum_direct_x_version: Some("None".to_string()),
            minimum_system_ram: Some("None".to_string()),
            target_device_families: None,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageDeliveryOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_rollout: Option<PackageRollout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_mandatory_update: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mandatory_update_effective_date: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageRollout {
    #[serde(default)]
    pub is_package_rollout: bool,
    #[serde(default)]
    pub package_rollout_percentage: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_rollout_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_submission_id: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListingResource {
    #[serde(default)]
    pub base_listing: BaseListing,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub platform_overrides: BTreeMap<String, Value>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseListing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dev_studio: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_notes: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommended_hardware: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub minimum_hardware: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copyright_and_trademark_info: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_terms: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy_policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_contact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ListingImage>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListingImage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub file_status: String,
    #[serde(default)]
    pub image_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusDetails {
    #[serde(default)]
    pub errors: Vec<StatusMessage>,
    #[serde(default)]
    pub warnings: Vec<StatusMessage>,
    #[serde(default)]
    pub certification_reports: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certification_status: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusMessage {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub details: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionStatusResponse {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub status_details: Option<StatusDetails>,
    #[serde(default)]
    pub percentage_complete: Option<f64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl SubmissionStatusResponse {
    /// Returns true if the submission has reached a terminal state (either
    /// successfully published or failed/canceled).
    pub fn is_terminal(&self) -> bool {
        self.is_success() || self.is_failure()
    }

    pub fn is_success(&self) -> bool {
        matches!(self.status.as_str(), "Published")
    }

    pub fn is_failure(&self) -> bool {
        matches!(
            self.status.as_str(),
            "CommitFailed"
                | "PreProcessingFailed"
                | "CertificationFailed"
                | "ReleaseFailed"
                | "Canceled"
                | "Cancelled"
                | "Deleted"
        )
    }

    pub fn error_summary(&self) -> String {
        let Some(details) = &self.status_details else {
            return self.status.clone();
        };
        if details.errors.is_empty() {
            return self.status.clone();
        }
        let messages = details
            .errors
            .iter()
            .map(|item| {
                if item.code.is_empty() {
                    item.details.clone()
                } else if item.details.is_empty() {
                    item.code.clone()
                } else {
                    format!("{}: {}", item.code, item.details)
                }
            })
            .collect::<Vec<_>>()
            .join("; ");
        format!("{} ({messages})", self.status)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Flight {
    #[serde(default)]
    pub flight_id: String,
    #[serde(default)]
    pub friendly_name: String,
    #[serde(default)]
    pub last_published_flight_submission: Option<SubmissionRef>,
    #[serde(default)]
    pub pending_flight_submission: Option<SubmissionRef>,
    #[serde(default)]
    pub group_ids: Vec<String>,
    #[serde(default)]
    pub rank_higher_than: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateFlightRequest {
    pub friendly_name: String,
    pub group_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank_higher_than: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightSubmission {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_details: Option<StatusDetails>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_upload_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friendly_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_publish_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_publish_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_for_certification: Option<String>,
    #[serde(default)]
    pub flight_packages: Vec<ApplicationPackage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_delivery_options: Option<PackageDeliveryOptions>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Parses human-friendly durations such as `"30m"`, `"90s"`, `"1h"`, or bare
/// seconds (`"600"`).
pub fn parse_timeout(raw: &str) -> Result<Duration> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("timeout cannot be empty"));
    }
    if let Some(hours) = trimmed.strip_suffix('h') {
        let value: u64 = hours
            .trim()
            .parse()
            .map_err(|_| anyhow!("invalid timeout `{raw}`"))?;
        return Ok(Duration::from_secs(value.saturating_mul(3600)));
    }
    if let Some(mins) = trimmed.strip_suffix('m') {
        let value: u64 = mins
            .trim()
            .parse()
            .map_err(|_| anyhow!("invalid timeout `{raw}`"))?;
        return Ok(Duration::from_secs(value.saturating_mul(60)));
    }
    if let Some(secs) = trimmed.strip_suffix('s') {
        let value: u64 = secs
            .trim()
            .parse()
            .map_err(|_| anyhow!("invalid timeout `{raw}`"))?;
        return Ok(Duration::from_secs(value));
    }
    let secs: u64 = trimmed
        .parse()
        .map_err(|_| anyhow!("invalid timeout `{raw}`; expected e.g. 30m, 120s, or 1h"))?;
    Ok(Duration::from_secs(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_unknown_fields_on_submission_roundtrip() {
        let raw = r#"{
            "id": "1152921504621243680",
            "status": "PendingCommit",
            "fileUploadUrl": "https://blob.example/upload?sig=abc",
            "applicationPackages": [
                {
                    "fileName": "old.msix",
                    "fileStatus": "Uploaded",
                    "version": "1.0.0.0",
                    "architecture": "x64",
                    "customPartnerCenterProp": true
                }
            ],
            "listings": {
                "en-us": {
                    "baseListing": {
                        "title": "Demo App",
                        "description": "Original description",
                        "extraListingField": 42
                    },
                    "platformOverrides": {
                        "Windows.Xbox": {"title": "Xbox Demo"}
                    }
                }
            },
            "pricing": {"trialPeriod": "NoFreeTrial", "priceId": "Free"},
            "allowTargetFutureDeviceFamilies": {"Desktop": true, "Mobile": false}
        }"#;

        let mut submission: AppSubmission = serde_json::from_str(raw).unwrap();
        submission.application_packages[0].file_status = "PendingDelete".to_string();
        submission
            .application_packages
            .push(ApplicationPackage::pending_upload("new.msix"));

        let serialized = serde_json::to_value(&submission).unwrap();
        assert_eq!(serialized["pricing"]["priceId"], "Free");
        assert_eq!(
            serialized["allowTargetFutureDeviceFamilies"]["Desktop"],
            true
        );
        assert_eq!(
            serialized["applicationPackages"][0]["customPartnerCenterProp"],
            true
        );
        assert_eq!(
            serialized["applicationPackages"][0]["fileStatus"],
            "PendingDelete"
        );
        assert_eq!(serialized["applicationPackages"][1]["fileName"], "new.msix");
        assert_eq!(
            serialized["applicationPackages"][1]["fileStatus"],
            "PendingUpload"
        );
        assert_eq!(
            serialized["listings"]["en-us"]["baseListing"]["extraListingField"],
            42
        );
        assert_eq!(
            serialized["listings"]["en-us"]["platformOverrides"]["Windows.Xbox"]["title"],
            "Xbox Demo"
        );
    }

    #[test]
    fn submission_status_classifies_terminal_states() {
        let published = SubmissionStatusResponse {
            status: "Published".to_string(),
            ..Default::default()
        };
        assert!(published.is_terminal());
        assert!(published.is_success());
        assert!(!published.is_failure());

        let failed = SubmissionStatusResponse {
            status: "CertificationFailed".to_string(),
            status_details: Some(StatusDetails {
                errors: vec![StatusMessage {
                    code: "InvalidPackage".to_string(),
                    details: "Version must be higher".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(failed.is_terminal());
        assert!(failed.is_failure());
        assert_eq!(
            failed.error_summary(),
            "CertificationFailed (InvalidPackage: Version must be higher)"
        );

        let running = SubmissionStatusResponse {
            status: "PreProcessing".to_string(),
            ..Default::default()
        };
        assert!(!running.is_terminal());
    }

    #[test]
    fn parses_timeouts() {
        assert_eq!(parse_timeout("30m").unwrap(), Duration::from_secs(1800));
        assert_eq!(parse_timeout("45s").unwrap(), Duration::from_secs(45));
        assert_eq!(parse_timeout("2h").unwrap(), Duration::from_secs(7200));
        assert_eq!(parse_timeout("90").unwrap(), Duration::from_secs(90));
        assert!(parse_timeout("").is_err());
        assert!(parse_timeout("abc").is_err());
    }
}
