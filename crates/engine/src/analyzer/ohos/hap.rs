use crate::analyzer::archive::{self, Archive};
use crate::analyzer::ohos::{
    HapMetadata, detect_tech_stack, inspect_signature, native_abis, parse_config_json,
    parse_module_json,
};
use crate::analyzer::{artifact_fields, json_util};
use fastforge_core::{AnalyzeConfig, AnalyzeError, AnalyzeResult, AppAnalyzer};
use serde_json::{Map, Value};
use std::path::Path;

pub struct OhosHapAnalyzer;

impl AppAnalyzer for OhosHapAnalyzer {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        "ohos-hap"
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_analyze(&self, config: &AnalyzeConfig) -> Result<AnalyzeResult, AnalyzeError> {
        let hap_path = Path::new(&config.path);
        if !hap_path.is_file() {
            return Err(AnalyzeError::NotFound(format!(
                "OpenHarmony HAP package not found: {}",
                config.path
            )));
        }

        let mut archive = Archive::open_with_label(hap_path, "OpenHarmony HAP package")?;
        let meta = read_hap_metadata(&mut archive)?;

        let identifier = meta.bundle_name.clone().ok_or_else(|| {
            AnalyzeError::Parse("Missing bundleName in HAP module.json/config.json".to_string())
        })?;
        let name = meta
            .module_name
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| identifier.clone());

        let entry_names: Vec<&str> = archive.entries().iter().map(|e| e.name.as_str()).collect();
        let abis = native_abis(entry_names.iter().copied());
        let tech_stack = detect_tech_stack(entry_names.iter().copied());

        let mut manifest = Map::new();
        json_util::insert_text(&mut manifest, "vendor", meta.vendor);
        json_util::insert_number(&mut manifest, "minAPIVersion", meta.min_api_version);
        json_util::insert_number(&mut manifest, "targetAPIVersion", meta.target_api_version);
        json_util::insert_text(&mut manifest, "apiReleaseType", meta.api_release_type);
        json_util::insert_text(&mut manifest, "compileSdkVersion", meta.compile_sdk_version);
        json_util::insert_text(&mut manifest, "compileSdkType", meta.compile_sdk_type);
        json_util::insert_flag(&mut manifest, "debug", meta.debug);
        json_util::insert_text(&mut manifest, "moduleName", meta.module_name);
        json_util::insert_text(&mut manifest, "moduleType", meta.module_type);
        json_util::insert_text(&mut manifest, "mainElement", meta.main_element);
        json_util::insert_text_array(&mut manifest, "permissions", Some(meta.permissions));
        json_util::insert_text_array(&mut manifest, "abilities", Some(meta.abilities));

        let mut data = Map::new();
        data.insert("platform".to_string(), Value::String("ohos".to_string()));
        data.insert("format".to_string(), Value::String("hap".to_string()));
        data.insert("identifier".to_string(), Value::String(identifier));
        data.insert("name".to_string(), Value::String(name));
        json_util::insert_text(&mut data, "version", meta.version_name);
        json_util::insert_number(&mut data, "buildNumber", meta.version_code);
        data.append(&mut artifact_fields(hap_path));
        json_util::insert_text_array(&mut data, "abis", Some(abis));
        json_util::insert_text_array(&mut data, "deviceFamilies", Some(meta.device_types));
        json_util::insert_object(&mut data, "manifest", manifest);
        json_util::insert_object(&mut data, "techStack", tech_stack);
        json_util::insert_object(
            &mut data,
            "contents",
            archive::contents_summary(archive.entries(), ""),
        );
        json_util::insert_object(&mut data, "codeSignature", inspect_signature(hap_path));

        log::info!("OpenHarmony HAP analysis completed for {}", config.path);
        Ok(AnalyzeResult::new(true, Value::Object(data)))
    }
}

fn read_hap_metadata(archive: &mut Archive) -> Result<HapMetadata, AnalyzeError> {
    if let Some(text) = archive.read_text("module.json")
        && let Some(meta) = parse_module_json(&text)
    {
        return Ok(meta);
    }
    if let Some(text) = archive.read_text("config.json")
        && let Some(meta) = parse_config_json(&text)
    {
        return Ok(meta);
    }
    Err(AnalyzeError::Parse(
        "Missing readable module.json or config.json in HAP package".to_string(),
    ))
}

#[cfg(test)]
pub(crate) mod test_helpers {
    use crate::analyzer::ohos::test_helpers::inject_hap_sig_block;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    pub fn build_synthetic_hap(signed: bool, module_name: &str, module_type: &str) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();

        let module_json = serde_json::json!({
            "app": {
                "bundleName": "com.example.ohosdemo",
                "vendor": "example",
                "versionCode": 10002,
                "versionName": "1.2.0",
                "minAPIVersion": 12,
                "targetAPIVersion": 14,
                "apiReleaseType": "Release",
                "debug": false
            },
            "module": {
                "name": module_name,
                "type": module_type,
                "mainElement": "EntryAbility",
                "deviceTypes": ["phone", "tablet"],
                "requestPermissions": [
                    { "name": "ohos.permission.INTERNET" },
                    { "name": "ohos.permission.CAMERA" }
                ],
                "abilities": [
                    { "name": "EntryAbility" }
                ]
            }
        });

        writer.start_file("module.json", options).unwrap();
        writer
            .write_all(module_json.to_string().as_bytes())
            .unwrap();
        writer.start_file("ets/modules.abc", options).unwrap();
        writer.write_all(b"PANDA\x00\x00\x00").unwrap();
        writer
            .start_file("libs/arm64-v8a/libflutter.so", options)
            .unwrap();
        writer.write_all(&[0u8; 64]).unwrap();

        let zip_bytes = writer.finish().unwrap().into_inner();
        if signed {
            let profile = serde_json::json!({
                "type": "release",
                "issuer": "HarmonyOS Application CA",
                "app-distribution-type": "app_gallery",
                "bundle-info": {
                    "bundle-name": "com.example.ohosdemo",
                    "developer-id": "DEV12345"
                }
            })
            .to_string();
            inject_hap_sig_block(&zip_bytes, Some(&profile))
        } else {
            zip_bytes
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn analyzes_signed_stage_model_hap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("entry-default-signed.hap");
        std::fs::write(
            &path,
            test_helpers::build_synthetic_hap(true, "entry", "entry"),
        )
        .unwrap();

        let result = OhosHapAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        let data = &result.data;

        assert_eq!(data["platform"], "ohos");
        assert_eq!(data["format"], "hap");
        assert_eq!(data["identifier"], "com.example.ohosdemo");
        assert_eq!(data["name"], "entry");
        assert_eq!(data["version"], "1.2.0");
        assert_eq!(data["buildNumber"], 10002);
        assert_eq!(data["abis"], json!(["arm64-v8a"]));
        assert_eq!(data["deviceFamilies"], json!(["phone", "tablet"]));
        assert_eq!(data["manifest"]["minAPIVersion"], 12);
        assert_eq!(
            data["manifest"]["permissions"],
            json!(["ohos.permission.INTERNET", "ohos.permission.CAMERA"])
        );
        assert_eq!(data["techStack"]["runtime"], "flutter");
        assert_eq!(data["codeSignature"]["signed"], true);
        assert_eq!(data["codeSignature"]["format"], "hap-sig-block");
        assert_eq!(data["codeSignature"]["signingType"], "release");
        assert_eq!(
            data["codeSignature"]["profile"]["distributionType"],
            "app_gallery"
        );
    }

    #[test]
    fn analyzes_unsigned_hap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("entry-unsigned.hap");
        std::fs::write(
            &path,
            test_helpers::build_synthetic_hap(false, "entry", "entry"),
        )
        .unwrap();

        let result = OhosHapAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        assert_eq!(result.data["codeSignature"]["signed"], false);
    }
}
