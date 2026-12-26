use crate::analyzer::{json_util, plist_util};
use fastforge_core::signing::apple::provisioning::{
    ProvisioningProfile, extract_embedded_plist as core_extract_embedded_plist,
};
use serde_json::{Map, Value, json};
use std::path::Path;

/// Parses a provisioning profile — `embedded.provisionprofile` in a macOS
/// bundle, `embedded.mobileprovision` in an iOS app. Both are the same
/// CMS-signed property list.
pub fn read(path: &Path) -> Option<Value> {
    parse(&std::fs::read(path).ok()?)
}

pub fn parse(bytes: &[u8]) -> Option<Value> {
    let parsed = ProvisioningProfile::parse(bytes)?;

    let mut profile = Map::new();
    json_util::insert_text(
        &mut profile,
        "name",
        (!parsed.name.is_empty()).then_some(parsed.name.clone()),
    );
    json_util::insert_text(&mut profile, "teamName", parsed.team_name.clone());
    json_util::insert_text(
        &mut profile,
        "teamIdentifier",
        parsed.team_identifier.clone(),
    );
    json_util::insert_text(&mut profile, "appIdName", parsed.app_id_name.clone());
    json_util::insert_text(
        &mut profile,
        "uuid",
        (!parsed.uuid.is_empty()).then_some(parsed.uuid.clone()),
    );
    json_util::insert_text(
        &mut profile,
        "distributionType",
        Some(parsed.distribution_type.as_analyzer_str().to_string()),
    );
    json_util::insert_text(&mut profile, "creationDate", parsed.creation_date.clone());
    json_util::insert_text(
        &mut profile,
        "expirationDate",
        parsed.expiration_date.clone(),
    );
    if parsed.expiration_timestamp.is_some() {
        profile.insert("expired".to_string(), Value::Bool(parsed.is_expired()));
    }
    json_util::insert_text_array(
        &mut profile,
        "platforms",
        (!parsed.platforms.is_empty()).then_some(parsed.platforms),
    );
    if let Some(count) = parsed.provisioned_device_count {
        profile.insert("provisionedDeviceCount".to_string(), json!(count));
    }
    json_util::insert_flag(&mut profile, "xcodeManaged", parsed.xcode_managed);
    if let Some(entitlements) = parsed.entitlements.as_ref() {
        profile.insert(
            "entitlements".to_string(),
            plist_util::to_json(entitlements),
        );
    }

    Some(Value::Object(profile))
}

/// Pulls the plist out of a container that wraps it — a CMS-signed profile, or
/// an entitlement blob with its 8-byte magic header.
pub fn extract_embedded_plist(bytes: &[u8]) -> Option<Vec<u8>> {
    core_extract_embedded_plist(bytes)
}
