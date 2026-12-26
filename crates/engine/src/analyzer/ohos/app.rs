use crate::analyzer::archive::{self, Archive};
use crate::analyzer::ohos::{
    HapMetadata, detect_tech_stack, inspect_signature, native_abis, parse_config_json,
    parse_module_json, string_array,
};
use crate::analyzer::{artifact_fields, json_util};
use fastforge_core::{AnalyzeConfig, AnalyzeError, AnalyzeResult, AppAnalyzer};
use serde_json::{Map, Value, json};
use std::io::{Cursor, Read};
use std::path::Path;
use zip::ZipArchive;

/// Upper bound when reading an embedded `.hap`/`.hsp` inside an OpenHarmony `.app`
/// archive to inspect its `module.json` and file list.
const MAX_EMBEDDED_HAP_BYTES: u64 = 128 * 1024 * 1024;
const MAX_EMBEDDED_JSON_BYTES: u64 = 2 * 1024 * 1024;

pub struct OhosAppAnalyzer;

impl AppAnalyzer for OhosAppAnalyzer {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        "ohos-app"
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_analyze(&self, config: &AnalyzeConfig) -> Result<AnalyzeResult, AnalyzeError> {
        let app_path = Path::new(&config.path);
        if !app_path.is_file() {
            return Err(AnalyzeError::NotFound(format!(
                "OpenHarmony App Pack not found: {}",
                config.path
            )));
        }

        let mut archive = Archive::open_with_label(app_path, "OpenHarmony App Pack")?;
        let pack_info = archive
            .read_text("pack.info")
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());

        let embedded_paths: Vec<(String, u64)> = archive
            .entries()
            .iter()
            .filter(|entry| {
                let lower = entry.name.to_ascii_lowercase();
                lower.ends_with(".hap") || lower.ends_with(".hsp")
            })
            .map(|entry| (entry.name.clone(), entry.size_bytes))
            .collect();

        let mut modules_json = Vec::new();
        let mut all_abis: Vec<String> = Vec::new();
        let mut all_device_types: Vec<String> = Vec::new();
        let mut all_permissions: Vec<String> = Vec::new();
        let mut all_inner_entry_names: Vec<String> = Vec::new();
        let mut fallback_meta: Option<HapMetadata> = None;

        for (entry_name, size_bytes) in &embedded_paths {
            let mut module_obj = Map::new();
            module_obj.insert("fileName".to_string(), Value::String(entry_name.clone()));
            module_obj.insert("sizeBytes".to_string(), json!(size_bytes));

            if *size_bytes <= MAX_EMBEDDED_HAP_BYTES
                && let Some(bytes) = archive.read_bytes_capped(entry_name, MAX_EMBEDDED_HAP_BYTES)
                && let Some(inner) = inspect_embedded_hap(&bytes)
            {
                if fallback_meta.is_none() {
                    fallback_meta = inner.meta.clone();
                }
                for abi in &inner.abis {
                    push_unique(&mut all_abis, abi);
                }
                for name in inner.entry_names {
                    all_inner_entry_names.push(name);
                }
                if let Some(meta) = inner.meta {
                    json_util::insert_text(&mut module_obj, "name", meta.module_name);
                    json_util::insert_text(&mut module_obj, "type", meta.module_type);
                    json_util::insert_text(&mut module_obj, "mainElement", meta.main_element);
                    for dt in &meta.device_types {
                        push_unique(&mut all_device_types, dt);
                    }
                    for perm in &meta.permissions {
                        push_unique(&mut all_permissions, perm);
                    }
                    json_util::insert_text_array(
                        &mut module_obj,
                        "deviceTypes",
                        Some(meta.device_types),
                    );
                    json_util::insert_text_array(
                        &mut module_obj,
                        "permissions",
                        Some(meta.permissions),
                    );
                }
                json_util::insert_text_array(&mut module_obj, "abis", Some(inner.abis));
            }
            modules_json.push(Value::Object(module_obj));
        }

        let summary_app = pack_info
            .as_ref()
            .and_then(|v| v.get("summary"))
            .and_then(|v| v.get("app"));

        let identifier = summary_app
            .and_then(|v| v.get("bundleName"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| fallback_meta.as_ref().and_then(|m| m.bundle_name.clone()))
            .ok_or_else(|| {
                AnalyzeError::Parse(
                    "Missing bundleName in OpenHarmony .app pack.info or embedded .hap".to_string(),
                )
            })?;
        let version_name = summary_app
            .and_then(|v| v.get("version"))
            .and_then(|v| v.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| fallback_meta.as_ref().and_then(|m| m.version_name.clone()));
        let version_code = summary_app
            .and_then(|v| v.get("version"))
            .and_then(|v| v.get("code"))
            .and_then(Value::as_u64)
            .or_else(|| fallback_meta.as_ref().and_then(|m| m.version_code));
        let bundle_type = summary_app
            .and_then(|v| v.get("bundleType"))
            .and_then(Value::as_str)
            .map(str::to_string);

        // Also harvest deviceType / apiVersion from pack.info summary.modules when present.
        let mut min_api = fallback_meta.as_ref().and_then(|m| m.min_api_version);
        let mut target_api = fallback_meta.as_ref().and_then(|m| m.target_api_version);
        if let Some(summary_modules) = pack_info
            .as_ref()
            .and_then(|v| v.get("summary"))
            .and_then(|v| v.get("modules"))
            .and_then(Value::as_array)
        {
            for module in summary_modules {
                for dt in string_array(module.get("deviceType")) {
                    push_unique(&mut all_device_types, &dt);
                }
                if min_api.is_none() {
                    min_api = module
                        .get("apiVersion")
                        .and_then(|v| v.get("compatible"))
                        .and_then(Value::as_u64);
                }
                if target_api.is_none() {
                    target_api = module
                        .get("apiVersion")
                        .and_then(|v| v.get("target"))
                        .and_then(Value::as_u64);
                }
            }
        }

        all_abis.sort();

        let mut manifest = Map::new();
        json_util::insert_text(&mut manifest, "bundleType", bundle_type);
        json_util::insert_number(&mut manifest, "minAPIVersion", min_api);
        json_util::insert_number(&mut manifest, "targetAPIVersion", target_api);
        json_util::insert_text_array(&mut manifest, "permissions", Some(all_permissions));

        let tech_stack = if all_inner_entry_names.is_empty() {
            Map::new()
        } else {
            let refs: Vec<&str> = all_inner_entry_names.iter().map(String::as_str).collect();
            detect_tech_stack(refs)
        };

        let mut data = Map::new();
        data.insert("platform".to_string(), Value::String("ohos".to_string()));
        data.insert("format".to_string(), Value::String("app".to_string()));
        data.insert("identifier".to_string(), Value::String(identifier.clone()));
        data.insert("name".to_string(), Value::String(identifier));
        json_util::insert_text(&mut data, "version", version_name);
        json_util::insert_number(&mut data, "buildNumber", version_code);
        data.append(&mut artifact_fields(app_path));
        json_util::insert_text_array(&mut data, "abis", Some(all_abis));
        json_util::insert_text_array(&mut data, "deviceFamilies", Some(all_device_types));
        json_util::insert_object(&mut data, "manifest", manifest);
        json_util::insert_array(&mut data, "modules", modules_json);
        json_util::insert_object(&mut data, "techStack", tech_stack);
        json_util::insert_object(
            &mut data,
            "contents",
            archive::contents_summary(archive.entries(), ""),
        );
        json_util::insert_object(&mut data, "codeSignature", inspect_signature(app_path));

        log::info!("OpenHarmony APP analysis completed for {}", config.path);
        Ok(AnalyzeResult::new(true, Value::Object(data)))
    }
}

struct EmbeddedHapInfo {
    meta: Option<HapMetadata>,
    abis: Vec<String>,
    entry_names: Vec<String>,
}

fn inspect_embedded_hap(bytes: &[u8]) -> Option<EmbeddedHapInfo> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut entry_names = Vec::new();
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index_raw(i)
            && entry.is_file()
            && let Ok(name) = entry.name()
        {
            entry_names.push(name.into_owned());
        }
    }

    let meta = read_zip_text(&mut zip, "module.json")
        .and_then(|text| parse_module_json(&text))
        .or_else(|| {
            read_zip_text(&mut zip, "config.json").and_then(|text| parse_config_json(&text))
        });
    let abis = native_abis(entry_names.iter().map(String::as_str));

    Some(EmbeddedHapInfo {
        meta,
        abis,
        entry_names,
    })
}

fn read_zip_text(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<String> {
    let mut entry = zip.by_name(name).ok()?;
    let mut buf = Vec::new();
    entry
        .by_ref()
        .take(MAX_EMBEDDED_JSON_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    String::from_utf8(buf).ok()
}

fn push_unique(list: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !list.iter().any(|existing| existing == value) {
        list.push(value.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyzer::ohos::hap::test_helpers::build_synthetic_hap;
    use crate::analyzer::ohos::test_helpers::inject_hap_sig_block;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn analyzes_signed_ohos_app_pack_with_embedded_haps() {
        let entry_hap = build_synthetic_hap(false, "entry", "entry");
        let feature_hap = build_synthetic_hap(false, "pay", "feature");
        let pack_info = json!({
            "summary": {
                "app": {
                    "bundleName": "com.example.ohosdemo",
                    "bundleType": "app",
                    "version": { "code": 10002, "name": "1.2.0" }
                },
                "modules": [
                    {
                        "deviceType": ["phone", "tablet"],
                        "apiVersion": { "compatible": 12, "target": 14 }
                    }
                ]
            },
            "packages": [
                { "name": "entry-default.hap", "moduleName": "entry", "moduleType": "entry" },
                { "name": "pay-default.hap", "moduleName": "pay", "moduleType": "feature" }
            ]
        });

        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        writer.start_file("pack.info", options).unwrap();
        writer.write_all(pack_info.to_string().as_bytes()).unwrap();
        writer.start_file("entry-default.hap", options).unwrap();
        writer.write_all(&entry_hap).unwrap();
        writer.start_file("pay-default.hap", options).unwrap();
        writer.write_all(&feature_hap).unwrap();
        let raw_zip = writer.finish().unwrap().into_inner();
        let signed_app = inject_hap_sig_block(&raw_zip, None);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("demo-release.app");
        std::fs::write(&path, signed_app).unwrap();

        let result = OhosAppAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        let data = &result.data;

        assert_eq!(data["platform"], "ohos");
        assert_eq!(data["format"], "app");
        assert_eq!(data["identifier"], "com.example.ohosdemo");
        assert_eq!(data["version"], "1.2.0");
        assert_eq!(data["buildNumber"], 10002);
        assert_eq!(data["abis"], json!(["arm64-v8a"]));
        assert_eq!(data["deviceFamilies"], json!(["phone", "tablet"]));
        assert_eq!(data["manifest"]["bundleType"], "app");
        assert_eq!(data["modules"].as_array().unwrap().len(), 2);
        assert_eq!(data["modules"][0]["name"], "entry");
        assert_eq!(data["modules"][1]["name"], "pay");
        assert_eq!(data["techStack"]["runtime"], "flutter");
        assert_eq!(data["codeSignature"]["signed"], true);
    }
}
