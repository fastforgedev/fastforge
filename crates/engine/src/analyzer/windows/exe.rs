use crate::analyzer::windows::pe;
use crate::analyzer::{artifact_fields, json_util};
use fastforge_core::{AnalyzeConfig, AnalyzeError, AnalyzeResult, AppAnalyzer};
use serde_json::{Map, Value, json};
use std::path::Path;

pub struct WindowsExeAnalyzer;

impl AppAnalyzer for WindowsExeAnalyzer {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        "windows-exe"
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_analyze(&self, config: &AnalyzeConfig) -> Result<AnalyzeResult, AnalyzeError> {
        let exe_path = Path::new(&config.path);
        if !exe_path.is_file() {
            return Err(AnalyzeError::NotFound(format!(
                "Windows executable not found: {}",
                config.path
            )));
        }

        let pe = pe::parse(exe_path).map_err(AnalyzeError::Parse)?;
        let stem = exe_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned());

        let str_field = |key: &str| pe.version_strings.get(key).cloned();
        let fixed_version = pe
            .fixed_product_version
            .or(pe.fixed_file_version)
            .map(|(a, b, c, d)| format!("{}.{}.{}.{}", a, b, c, d));

        let identifier = str_field("InternalName")
            .or_else(|| str_field("OriginalFilename"))
            .or_else(|| stem.clone());
        let name = str_field("ProductName")
            .or_else(|| str_field("FileDescription"))
            .or(stem);
        let version = str_field("ProductVersion")
            .or_else(|| str_field("FileVersion"))
            .or(fixed_version);
        let build_number = pe
            .fixed_file_version
            .or(pe.fixed_product_version)
            .filter(|&(_, _, _, d)| d > 0)
            .map(|(_, _, _, d)| d as u64);

        let mut pe_meta = Map::new();
        pe_meta.insert("format".to_string(), Value::String(pe.format.to_string()));
        pe_meta.insert(
            "machine".to_string(),
            Value::String(format!("0x{:04x}", pe.machine)),
        );
        pe_meta.insert(
            "subsystem".to_string(),
            Value::String(pe.subsystem.to_string()),
        );
        pe_meta.insert("sectionCount".to_string(), json!(pe.section_count));
        json_util::insert_number(&mut pe_meta, "timestamp", pe.timestamp);
        json_util::insert_text(
            &mut pe_meta,
            "installerType",
            pe.installer_type.map(str::to_string),
        );
        if let Some((a, b, c, d)) = pe.fixed_file_version {
            pe_meta.insert(
                "fixedFileVersion".to_string(),
                Value::String(format!("{}.{}.{}.{}", a, b, c, d)),
            );
        }
        if let Some((a, b, c, d)) = pe.fixed_product_version {
            pe_meta.insert(
                "fixedProductVersion".to_string(),
                Value::String(format!("{}.{}.{}.{}", a, b, c, d)),
            );
        }
        if !pe.version_strings.is_empty() {
            let version_info: Map<String, Value> = pe
                .version_strings
                .into_iter()
                .map(|(k, v)| (k, Value::String(v)))
                .collect();
            pe_meta.insert("versionInfo".to_string(), Value::Object(version_info));
        }

        let mut code_signature = Map::new();
        if let Some(auth) = pe.authenticode {
            code_signature.insert("signed".to_string(), Value::Bool(true));
            code_signature.insert(
                "format".to_string(),
                Value::String("authenticode".to_string()),
            );
            code_signature.insert("certificateSizeBytes".to_string(), json!(auth.size_bytes));
            code_signature.insert(
                "revision".to_string(),
                Value::String(format!("0x{:04x}", auth.revision)),
            );
            code_signature.insert(
                "certificateType".to_string(),
                Value::String(format!("0x{:04x}", auth.certificate_type)),
            );
            json_util::insert_text_array(
                &mut code_signature,
                "authorities",
                Some(auth.authorities),
            );
            super::verify_authenticode(exe_path, &mut code_signature);
        } else {
            code_signature.insert("signed".to_string(), Value::Bool(false));
        }

        let mut data = Map::new();
        data.insert("platform".to_string(), Value::String("windows".to_string()));
        data.insert("format".to_string(), Value::String("exe".to_string()));
        json_util::insert_text(&mut data, "identifier", identifier);
        json_util::insert_text(&mut data, "name", name);
        json_util::insert_text(&mut data, "version", version);
        json_util::insert_number(&mut data, "buildNumber", build_number);
        data.append(&mut artifact_fields(exe_path));
        json_util::insert_text_array(&mut data, "architectures", Some(vec![pe.architecture]));
        json_util::insert_object(&mut data, "pe", pe_meta);
        json_util::insert_object(&mut data, "codeSignature", code_signature);

        log::info!("Windows EXE analysis completed for {}", config.path);
        Ok(AnalyzeResult::new(true, Value::Object(data)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyzer::windows::pe::test_helpers::build_synthetic_pe;

    #[test]
    fn analyzes_signed_pe_with_version_resources_and_installer_marker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("demo-setup.exe");
        let bytes = build_synthetic_pe(
            0x8664, // x64
            (3, 2, 1, 42),
            &[
                ("ProductName", "Demo Setup"),
                ("ProductVersion", "3.2.1"),
                ("FileDescription", "Demo Application Installer"),
                ("CompanyName", "Example Corp"),
                ("InternalName", "demo_setup"),
                ("OriginalFilename", "demo-setup.exe"),
            ],
            Some("Example Code Signing"),
            Some(b"Inno Setup Setup Data (6.2.0)"),
        );
        std::fs::write(&path, bytes).unwrap();

        let result = WindowsExeAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        let data = &result.data;

        assert_eq!(data["platform"], "windows");
        assert_eq!(data["format"], "exe");
        assert_eq!(data["identifier"], "demo_setup");
        assert_eq!(data["name"], "Demo Setup");
        assert_eq!(data["version"], "3.2.1");
        assert_eq!(data["buildNumber"], 42);
        assert_eq!(data["architectures"], json!(["x64"]));
        assert_eq!(data["pe"]["format"], "PE32+");
        assert_eq!(data["pe"]["subsystem"], "windows-gui");
        assert_eq!(data["pe"]["installerType"], "inno-setup");
        assert_eq!(data["pe"]["versionInfo"]["CompanyName"], "Example Corp");
        assert_eq!(data["codeSignature"]["signed"], true);
        assert_eq!(data["codeSignature"]["format"], "authenticode");
        assert_eq!(
            data["codeSignature"]["authorities"],
            json!(["Example Code Signing"])
        );
    }

    #[test]
    fn rejects_non_pe_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.exe");
        std::fs::write(&path, b"not a windows executable at all...").unwrap();

        let err = WindowsExeAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap_err();
        assert!(err.to_string().contains("too small") || err.to_string().contains("MZ"));
    }
}
