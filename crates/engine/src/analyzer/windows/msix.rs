use crate::analyzer::archive::{self, Archive};
use crate::analyzer::{artifact_fields, der_util, json_util, xml_util};
use fastforge_core::{AnalyzeConfig, AnalyzeError, AnalyzeResult, AppAnalyzer};
use serde_json::{Map, Value, json};
use std::path::Path;

pub struct WindowsMsixAnalyzer;

impl AppAnalyzer for WindowsMsixAnalyzer {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        "windows-msix"
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_analyze(&self, config: &AnalyzeConfig) -> Result<AnalyzeResult, AnalyzeError> {
        let msix_path = Path::new(&config.path);
        if !msix_path.is_file() {
            return Err(AnalyzeError::NotFound(format!(
                "MSIX package not found: {}",
                config.path
            )));
        }

        let mut archive = Archive::open_with_label(msix_path, "MSIX package")?;
        let manifest_entry = archive
            .entries()
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case("AppxManifest.xml"))
            .map(|entry| entry.name.clone())
            .ok_or_else(|| {
                AnalyzeError::Parse("Missing AppxManifest.xml in MSIX package".to_string())
            })?;

        let manifest_xml = archive.read_text(&manifest_entry).ok_or_else(|| {
            AnalyzeError::Parse("Unable to read AppxManifest.xml as UTF-8".to_string())
        })?;
        let root = xml_util::parse(&manifest_xml)
            .ok_or_else(|| AnalyzeError::Parse("Failed to parse AppxManifest.xml".to_string()))?;

        let identity = root.find_first("Identity").ok_or_else(|| {
            AnalyzeError::Parse("Missing <Identity> element in AppxManifest.xml".to_string())
        })?;

        let identifier = identity
            .attr("Name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                AnalyzeError::Parse("Missing Identity Name in AppxManifest.xml".to_string())
            })?;
        let version = identity
            .attr("Version")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let publisher = identity
            .attr("Publisher")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let architecture = identity
            .attr("ProcessorArchitecture")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let properties = root.find_first("Properties");
        let display_name = properties
            .and_then(|node| node.child_text("DisplayName"))
            .or_else(|| {
                root.find_first("VisualElements")
                    .and_then(|node| node.attr("DisplayName"))
                    .map(str::to_string)
            })
            .unwrap_or_else(|| identifier.clone());
        let publisher_display_name =
            properties.and_then(|node| node.child_text("PublisherDisplayName"));
        let description = properties
            .and_then(|node| node.child_text("Description"))
            .or_else(|| {
                root.find_first("VisualElements")
                    .and_then(|node| node.attr("Description"))
                    .map(str::to_string)
            });

        let mut target_families = Vec::new();
        let mut min_os_version = None;
        let mut family_nodes = Vec::new();
        root.find_all("TargetDeviceFamily", &mut family_nodes);
        for node in family_nodes {
            let mut item = Map::new();
            json_util::insert_text(&mut item, "name", node.attr("Name").map(str::to_string));
            let min_ver = node.attr("MinVersion").map(str::to_string);
            if min_os_version.is_none() {
                min_os_version = min_ver.clone();
            }
            json_util::insert_text(&mut item, "minVersion", min_ver);
            json_util::insert_text(
                &mut item,
                "maxVersionTested",
                node.attr("MaxVersionTested").map(str::to_string),
            );
            if !item.is_empty() {
                target_families.push(Value::Object(item));
            }
        }

        let mut applications = Vec::new();
        let mut app_nodes = Vec::new();
        root.find_all("Application", &mut app_nodes);
        for app_node in app_nodes {
            let mut item = Map::new();
            json_util::insert_text(&mut item, "id", app_node.attr("Id").map(str::to_string));
            json_util::insert_text(
                &mut item,
                "executable",
                app_node.attr("Executable").map(str::to_string),
            );
            json_util::insert_text(
                &mut item,
                "entryPoint",
                app_node.attr("EntryPoint").map(str::to_string),
            );
            if let Some(visual) = app_node.find_first("VisualElements") {
                json_util::insert_text(
                    &mut item,
                    "displayName",
                    visual.attr("DisplayName").map(str::to_string),
                );
            }
            if !item.is_empty() {
                applications.push(Value::Object(item));
            }
        }

        let mut capabilities = Vec::new();
        let mut cap_nodes = Vec::new();
        root.find_all("Capability", &mut cap_nodes);
        for node in cap_nodes {
            if let Some(cap) = node.attr("Name").filter(|s| !s.is_empty())
                && !capabilities.iter().any(|existing| existing == cap)
            {
                capabilities.push(cap.to_string());
            }
        }

        let mut device_capabilities = Vec::new();
        let mut dev_cap_nodes = Vec::new();
        root.find_all("DeviceCapability", &mut dev_cap_nodes);
        for node in dev_cap_nodes {
            if let Some(cap) = node.attr("Name").filter(|s| !s.is_empty())
                && !device_capabilities.iter().any(|existing| existing == cap)
            {
                device_capabilities.push(cap.to_string());
            }
        }

        let mut manifest = Map::new();
        json_util::insert_text(&mut manifest, "publisher", publisher);
        json_util::insert_text(
            &mut manifest,
            "publisherDisplayName",
            publisher_display_name,
        );
        json_util::insert_text(&mut manifest, "description", description);
        json_util::insert_array(&mut manifest, "targetDeviceFamilies", target_families);
        json_util::insert_array(&mut manifest, "applications", applications);
        json_util::insert_text_array(&mut manifest, "capabilities", Some(capabilities));
        json_util::insert_text_array(
            &mut manifest,
            "deviceCapabilities",
            Some(device_capabilities),
        );

        let mut data = Map::new();
        data.insert("platform".to_string(), Value::String("windows".to_string()));
        data.insert("format".to_string(), Value::String("msix".to_string()));
        data.insert("identifier".to_string(), Value::String(identifier));
        data.insert("name".to_string(), Value::String(display_name));
        json_util::insert_text(&mut data, "version", version);
        data.append(&mut artifact_fields(msix_path));
        json_util::insert_text(&mut data, "minOSVersion", min_os_version);
        if let Some(arch) = architecture {
            json_util::insert_text_array(&mut data, "architectures", Some(vec![arch]));
        }
        json_util::insert_object(&mut data, "manifest", manifest);
        json_util::insert_object(&mut data, "techStack", detect_tech_stack(&archive));
        json_util::insert_object(
            &mut data,
            "contents",
            archive::contents_summary(archive.entries(), ""),
        );
        json_util::insert_object(
            &mut data,
            "codeSignature",
            inspect_signature(msix_path, &mut archive),
        );

        log::info!("MSIX analysis completed for {}", config.path);
        Ok(AnalyzeResult::new(true, Value::Object(data)))
    }
}

fn inspect_signature(msix_path: &Path, archive: &mut Archive) -> Map<String, Value> {
    let p7x_name = archive
        .entries()
        .iter()
        .find(|entry| entry.name.eq_ignore_ascii_case("AppxSignature.p7x"))
        .map(|entry| entry.name.clone());

    let mut sig = Map::new();
    let Some(p7x_name) = p7x_name else {
        sig.insert("signed".to_string(), Value::Bool(false));
        return sig;
    };

    sig.insert("signed".to_string(), Value::Bool(true));
    sig.insert(
        "format".to_string(),
        Value::String("authenticode-p7x".to_string()),
    );
    if let Some(bytes) = archive.read_bytes(&p7x_name) {
        sig.insert("signatureSizeBytes".to_string(), json!(bytes.len()));
        let authorities = der_util::extract_common_names(&bytes);
        json_util::insert_text_array(&mut sig, "authorities", Some(authorities));
    }
    super::verify_authenticode(msix_path, &mut sig);
    sig
}

fn detect_tech_stack(archive: &Archive) -> Map<String, Value> {
    let runtime = if archive.any(|name| name.to_ascii_lowercase().ends_with("flutter_windows.dll"))
    {
        "flutter"
    } else if archive.any(|name| name.to_ascii_lowercase().ends_with("app.asar")) {
        "electron"
    } else if archive.any(|name| {
        let lower = name.to_ascii_lowercase();
        lower.ends_with("qt5core.dll") || lower.ends_with("qt6core.dll")
    }) {
        "qt"
    } else if archive.any(|name| name.to_ascii_lowercase().ends_with("unityplayer.dll")) {
        "unity"
    } else if archive.any(|name| {
        let lower = name.to_ascii_lowercase();
        lower.ends_with("clrjit.dll") || lower.ends_with(".deps.json")
    }) {
        "dotnet"
    } else {
        "native"
    };

    let mut native_libs: Vec<String> = archive
        .entries()
        .iter()
        .filter(|entry| entry.name.to_ascii_lowercase().ends_with(".dll"))
        .filter_map(|entry| entry.name.rsplit('/').next().map(str::to_string))
        .collect();
    native_libs.sort();
    native_libs.dedup();

    let mut stack = Map::new();
    stack.insert("runtime".to_string(), Value::String(runtime.to_string()));
    json_util::insert_text_array(&mut stack, "nativeLibraries", Some(native_libs));
    stack
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn write_synthetic_msix(path: &Path, signed: bool) {
        let file = std::fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default();

        let manifest = r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
         xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
         xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities">
  <Identity Name="com.example.DemoApp"
            Publisher="CN=Example Corp"
            Version="2.1.0.4"
            ProcessorArchitecture="x64" />
  <Properties>
    <DisplayName>Demo App</DisplayName>
    <PublisherDisplayName>Example Corp</PublisherDisplayName>
    <Description>Synthetic MSIX package</Description>
  </Properties>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.17763.0" MaxVersionTested="10.0.22621.0" />
  </Dependencies>
  <Applications>
    <Application Id="App" Executable="demo_app.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="Demo App" Description="Synthetic MSIX package" />
    </Application>
  </Applications>
  <Capabilities>
    <Capability Name="internetClient" />
    <rescap:Capability Name="runFullTrust" />
    <DeviceCapability Name="webcam" />
  </Capabilities>
</Package>"#;

        writer.start_file("AppxManifest.xml", options).unwrap();
        writer.write_all(manifest.as_bytes()).unwrap();

        writer.start_file("demo_app.exe", options).unwrap();
        writer.write_all(&[0u8; 128]).unwrap();

        writer.start_file("flutter_windows.dll", options).unwrap();
        writer.write_all(&[1u8; 64]).unwrap();

        if signed {
            let mut p7x = b"PKCX".to_vec();
            p7x.extend_from_slice(&[0x06, 0x03, 0x55, 0x04, 0x03, 0x0C, 0x0C]);
            p7x.extend_from_slice(b"Example Corp");
            writer.start_file("AppxSignature.p7x", options).unwrap();
            writer.write_all(&p7x).unwrap();
        }

        writer.finish().unwrap();
    }

    #[test]
    fn analyzes_signed_msix_manifest_capabilities_and_signature() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("demo.msix");
        write_synthetic_msix(&path, true);

        let result = WindowsMsixAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        let data = &result.data;

        assert_eq!(data["platform"], "windows");
        assert_eq!(data["format"], "msix");
        assert_eq!(data["identifier"], "com.example.DemoApp");
        assert_eq!(data["name"], "Demo App");
        assert_eq!(data["version"], "2.1.0.4");
        assert_eq!(data["minOSVersion"], "10.0.17763.0");
        assert_eq!(data["architectures"], json!(["x64"]));
        assert_eq!(data["manifest"]["publisher"], "CN=Example Corp");
        assert_eq!(
            data["manifest"]["capabilities"],
            json!(["internetClient", "runFullTrust"])
        );
        assert_eq!(data["manifest"]["deviceCapabilities"], json!(["webcam"]));
        assert_eq!(data["techStack"]["runtime"], "flutter");
        assert_eq!(data["contents"]["entryCount"], 4);
        assert_eq!(data["codeSignature"]["signed"], true);
        assert_eq!(data["codeSignature"]["format"], "authenticode-p7x");
        assert_eq!(
            data["codeSignature"]["authorities"],
            json!(["Example Corp"])
        );
    }

    #[test]
    fn analyzes_unsigned_msix_package() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unsigned.msix");
        write_synthetic_msix(&path, false);

        let result = WindowsMsixAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();

        assert_eq!(result.data["codeSignature"]["signed"], false);
    }
}
