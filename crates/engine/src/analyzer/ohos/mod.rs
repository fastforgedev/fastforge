pub mod app;
pub mod hap;

pub use app::OhosAppAnalyzer;
pub use hap::OhosHapAnalyzer;

use crate::analyzer::json_util;
use serde_json::{Map, Value};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// OpenHarmony HAP/APP v2/v3 signing block magic (`"HAP Sig Block 42"`).
const HAP_SIG_BLOCK_MAGIC: &[u8; 16] = b"HAP Sig Block 42";
/// Maximum bytes scanned from the tail of a `.hap`/`.app` file for the signing block.
const MAX_SIG_SCAN_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Default, Debug, Clone)]
pub(crate) struct HapMetadata {
    pub bundle_name: Option<String>,
    pub module_name: Option<String>,
    pub module_type: Option<String>,
    pub version_name: Option<String>,
    pub version_code: Option<u64>,
    pub vendor: Option<String>,
    pub min_api_version: Option<u64>,
    pub target_api_version: Option<u64>,
    pub api_release_type: Option<String>,
    pub compile_sdk_version: Option<String>,
    pub compile_sdk_type: Option<String>,
    pub debug: Option<bool>,
    pub main_element: Option<String>,
    pub device_types: Vec<String>,
    pub permissions: Vec<String>,
    pub abilities: Vec<String>,
}

/// Parses Stage-model `module.json`.
pub(crate) fn parse_module_json(text: &str) -> Option<HapMetadata> {
    let root: Value = serde_json::from_str(text).ok()?;
    let app = root.get("app");
    let module = root.get("module");

    let bundle_name = app
        .and_then(|v| v.get("bundleName"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let version_name = app
        .and_then(|v| v.get("versionName"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let version_code = app
        .and_then(|v| v.get("versionCode"))
        .and_then(Value::as_u64);
    let vendor = app
        .and_then(|v| v.get("vendor"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let min_api_version = app
        .and_then(|v| v.get("minAPIVersion"))
        .and_then(Value::as_u64);
    let target_api_version = app
        .and_then(|v| v.get("targetAPIVersion"))
        .and_then(Value::as_u64);
    let api_release_type = app
        .and_then(|v| v.get("apiReleaseType"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let compile_sdk_version = app.and_then(|v| v.get("compileSdkVersion")).and_then(|v| {
        v.as_str()
            .map(str::to_string)
            .or_else(|| v.as_u64().map(|n| n.to_string()))
    });
    let compile_sdk_type = app
        .and_then(|v| v.get("compileSdkType"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let debug = app.and_then(|v| v.get("debug")).and_then(Value::as_bool);

    let module_name = module
        .and_then(|v| v.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let module_type = module
        .and_then(|v| v.get("type"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let main_element = module
        .and_then(|v| v.get("mainElement"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let device_types = string_array(module.and_then(|v| v.get("deviceTypes")));
    let permissions = module
        .and_then(|v| v.get("requestPermissions"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let abilities = module
        .and_then(|v| v.get("abilities"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    Some(HapMetadata {
        bundle_name,
        module_name,
        module_type,
        version_name,
        version_code,
        vendor,
        min_api_version,
        target_api_version,
        api_release_type,
        compile_sdk_version,
        compile_sdk_type,
        debug,
        main_element,
        device_types,
        permissions,
        abilities,
    })
}

/// Parses FA-model `config.json` as a fallback for older OpenHarmony packages.
pub(crate) fn parse_config_json(text: &str) -> Option<HapMetadata> {
    let root: Value = serde_json::from_str(text).ok()?;
    let app = root.get("app");
    let module = root.get("module");

    let bundle_name = app
        .and_then(|v| v.get("bundleName"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let vendor = app
        .and_then(|v| v.get("vendor"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let version_name = app
        .and_then(|v| v.get("version"))
        .and_then(|v| v.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let version_code = app
        .and_then(|v| v.get("version"))
        .and_then(|v| v.get("code"))
        .and_then(Value::as_u64);
    let min_api_version = app
        .and_then(|v| v.get("apiVersion"))
        .and_then(|v| v.get("compatible"))
        .and_then(Value::as_u64);
    let target_api_version = app
        .and_then(|v| v.get("apiVersion"))
        .and_then(|v| v.get("target"))
        .and_then(Value::as_u64);
    let api_release_type = app
        .and_then(|v| v.get("apiVersion"))
        .and_then(|v| v.get("releaseType"))
        .and_then(Value::as_str)
        .map(str::to_string);

    let module_name = module
        .and_then(|v| v.get("distro"))
        .and_then(|v| v.get("moduleName"))
        .and_then(Value::as_str)
        .or_else(|| module.and_then(|v| v.get("name")).and_then(Value::as_str))
        .map(str::to_string);
    let module_type = module
        .and_then(|v| v.get("distro"))
        .and_then(|v| v.get("moduleType"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let main_element = module
        .and_then(|v| v.get("mainAbility"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let device_types = string_array(module.and_then(|v| v.get("deviceType")));
    let permissions = module
        .and_then(|v| v.get("reqPermissions"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let abilities = module
        .and_then(|v| v.get("abilities"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    Some(HapMetadata {
        bundle_name,
        module_name,
        module_type,
        version_name,
        version_code,
        vendor,
        min_api_version,
        target_api_version,
        api_release_type,
        compile_sdk_version: None,
        compile_sdk_type: None,
        debug: None,
        main_element,
        device_types,
        permissions,
        abilities,
    })
}

pub(crate) fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Extracts native ABIs from `libs/<abi>/...` archive entries.
pub(crate) fn native_abis<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut abis = Vec::new();
    for name in names {
        if let Some(rest) = name.strip_prefix("libs/")
            && let Some((abi, _)) = rest.split_once('/')
            && !abi.is_empty()
            && !abis.iter().any(|existing| existing == abi)
        {
            abis.push(abi.to_string());
        }
    }
    abis.sort();
    abis
}

/// Infers an OpenHarmony tech stack from archive entry names.
pub(crate) fn detect_tech_stack<'a>(
    names: impl IntoIterator<Item = &'a str>,
) -> Map<String, Value> {
    let mut is_flutter = false;
    let mut is_arkts = false;
    let mut native_libs: Vec<String> = Vec::new();

    for name in names {
        let lower = name.to_ascii_lowercase();
        let file_name = name.rsplit('/').next().unwrap_or(name);
        let lower_name = file_name.to_ascii_lowercase();

        if lower_name == "libflutter.so" || lower_name == "libapp.so" && lower.starts_with("libs/")
        {
            is_flutter = true;
        }
        if lower.ends_with(".abc") {
            is_arkts = true;
        }
        if lower_name.ends_with(".so") && !native_libs.iter().any(|existing| existing == file_name)
        {
            native_libs.push(file_name.to_string());
        }
    }

    native_libs.sort();

    let runtime = if is_flutter {
        "flutter"
    } else if is_arkts {
        "arkts"
    } else {
        "native"
    };

    let mut languages = Vec::new();
    if is_flutter {
        languages.push("Dart".to_string());
    }
    if is_arkts {
        languages.push("ArkTS".to_string());
    }
    if !native_libs.is_empty() {
        languages.push("C/C++".to_string());
    }

    let mut stack = Map::new();
    stack.insert("runtime".to_string(), Value::String(runtime.to_string()));
    json_util::insert_text_array(&mut stack, "languages", Some(languages));
    json_util::insert_text_array(&mut stack, "nativeLibraries", Some(native_libs));
    stack
}

/// Inspects a `.hap` or `.app` file for an OpenHarmony HAP Signing Block
/// (`"HAP Sig Block 42"`) and optional embedded provisioning profile JSON.
pub(crate) fn inspect_signature(path: &Path) -> Map<String, Value> {
    let mut sig = Map::new();
    let Ok(mut file) = File::open(path) else {
        sig.insert("signed".to_string(), Value::Bool(false));
        return sig;
    };
    let Ok(file_len) = file.metadata().map(|m| m.len()) else {
        sig.insert("signed".to_string(), Value::Bool(false));
        return sig;
    };

    let scan_len = file_len.min(MAX_SIG_SCAN_BYTES);
    let scan_start = file_len - scan_len;
    if file.seek(SeekFrom::Start(scan_start)).is_err() {
        sig.insert("signed".to_string(), Value::Bool(false));
        return sig;
    }
    let mut tail = vec![0u8; scan_len as usize];
    if file.read_exact(&mut tail).is_err() {
        sig.insert("signed".to_string(), Value::Bool(false));
        return sig;
    }

    let Some(magic_pos) = tail
        .windows(HAP_SIG_BLOCK_MAGIC.len())
        .rposition(|w| w == HAP_SIG_BLOCK_MAGIC)
    else {
        sig.insert("signed".to_string(), Value::Bool(false));
        return sig;
    };

    sig.insert("signed".to_string(), Value::Bool(true));
    sig.insert(
        "format".to_string(),
        Value::String("hap-sig-block".to_string()),
    );

    // Search preceding bytes in the signing block for an embedded HarmonyOS
    // provisioning profile JSON (`"bundle-info"`).
    if let Some(profile) = extract_embedded_profile(&tail[..magic_pos]) {
        if let Some(profile_type) = profile.get("type").and_then(Value::as_str) {
            sig.insert(
                "signingType".to_string(),
                Value::String(profile_type.to_string()),
            );
        }
        let mut prof_out = Map::new();
        json_util::insert_text(
            &mut prof_out,
            "type",
            profile
                .get("type")
                .and_then(Value::as_str)
                .map(str::to_string),
        );
        json_util::insert_text(
            &mut prof_out,
            "issuer",
            profile
                .get("issuer")
                .and_then(Value::as_str)
                .map(str::to_string),
        );
        json_util::insert_text(
            &mut prof_out,
            "distributionType",
            profile
                .get("app-distribution-type")
                .and_then(Value::as_str)
                .map(str::to_string),
        );
        if let Some(bundle_info) = profile.get("bundle-info") {
            json_util::insert_text(
                &mut prof_out,
                "bundleName",
                bundle_info
                    .get("bundle-name")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            );
            json_util::insert_text(
                &mut prof_out,
                "developerId",
                bundle_info
                    .get("developer-id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            );
        }
        json_util::insert_object(&mut sig, "profile", prof_out);
    }

    sig
}

fn extract_embedded_profile(slice: &[u8]) -> Option<Value> {
    const MARKER: &[u8] = b"\"bundle-info\"";
    let marker_pos = slice.windows(MARKER.len()).rposition(|w| w == MARKER)?;
    // Walk backward to the opening '{' of the enclosing JSON object.
    let mut start = marker_pos;
    while start > 0 {
        start -= 1;
        if slice[start] == b'{'
            && let Some(json_val) = parse_balanced_json(&slice[start..])
            && json_val.get("bundle-info").is_some()
        {
            return Some(json_val);
        }
    }
    None
}

fn parse_balanced_json(slice: &[u8]) -> Option<Value> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, &b) in slice.iter().take(64 * 1024).enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    let text = std::str::from_utf8(&slice[..=idx]).ok()?;
                    return serde_json::from_str::<Value>(text).ok();
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
pub(crate) mod test_helpers {
    use super::*;

    /// Appends a synthetic OpenHarmony HAP Signing Block (with an optional
    /// embedded provisioning profile JSON) right before the ZIP Central Directory
    /// so the file remains a valid ZIP archive while carrying the HAP Sig Block.
    pub fn inject_hap_sig_block(zip_bytes: &[u8], profile_json: Option<&str>) -> Vec<u8> {
        // Locate EOCD signature `PK\x05\x06` from the end of the ZIP archive.
        let eocd_pos = zip_bytes
            .windows(4)
            .rposition(|w| w == [0x50, 0x4B, 0x05, 0x06])
            .expect("valid zip EOCD");
        let cd_offset = u32::from_le_bytes([
            zip_bytes[eocd_pos + 16],
            zip_bytes[eocd_pos + 17],
            zip_bytes[eocd_pos + 18],
            zip_bytes[eocd_pos + 19],
        ]) as usize;

        let mut block = Vec::new();
        if let Some(profile) = profile_json {
            block.extend_from_slice(profile.as_bytes());
        }
        // 32-byte signing block header: block_count(4) + block_size(8) + magic(16) + version(4)
        let block_size = (block.len() + 32) as u64;
        block.extend_from_slice(&1u32.to_le_bytes());
        block.extend_from_slice(&block_size.to_le_bytes());
        block.extend_from_slice(HAP_SIG_BLOCK_MAGIC);
        block.extend_from_slice(&3u32.to_le_bytes());

        let mut out = Vec::with_capacity(zip_bytes.len() + block.len());
        out.extend_from_slice(&zip_bytes[..cd_offset]);
        out.extend_from_slice(&block);
        out.extend_from_slice(&zip_bytes[cd_offset..]);

        // Patch EOCD central directory offset by +block.len().
        let new_eocd = eocd_pos + block.len();
        let new_cd_offset = (cd_offset + block.len()) as u32;
        out[new_eocd + 16..new_eocd + 20].copy_from_slice(&new_cd_offset.to_le_bytes());
        out
    }
}
