//! Windows MSIX `.appinstaller` XML generator reusing
//! `crate::packager::windows::appxmanifest::AppxManifest`.

use crate::packager::windows::appxmanifest::{AppxManifest, xml_escape};
use crate::publisher::feed::validate_http_url;
use fastforge_core::PublishError;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

const APPINSTALLER_XMLNS: &str = "http://schemas.microsoft.com/appx/appinstaller/2018";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateSettings {
    /// `0..=255` hours between update checks on launch (`0` = check every launch).
    pub hours_between_update_checks: u8,
    pub show_prompt: Option<bool>,
    pub update_blocks_activation: Option<bool>,
    pub automatic_background_task: bool,
    pub force_update_from_any_version: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            hours_between_update_checks: 0,
            show_prompt: None,
            update_blocks_activation: None,
            automatic_background_task: true,
            force_update_from_any_version: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppInstallerOptions {
    /// Optional `.msix`, `.appx`, `.msixbundle`, `.appxbundle`, or `AppxManifest.xml` file to read identity metadata from.
    pub artifact_path: Option<PathBuf>,
    /// Public URL where this `.appinstaller` file itself will be hosted (`AppInstaller/@Uri`).
    pub appinstaller_uri: String,
    /// Public URL where the `.msix` / `.msixbundle` package will be hosted (`MainPackage/@Uri` or `MainBundle/@Uri`).
    pub package_uri: String,
    /// Optional override for `Identity/@Name`.
    pub identity_name: Option<String>,
    /// Optional override for `Identity/@Publisher`.
    pub publisher: Option<String>,
    /// Optional override for 4-part version (e.g. `1.2.3.0`; 3-part `1.2.3` is normalized to `1.2.3.0`).
    pub version: Option<String>,
    /// Optional override for `ProcessorArchitecture` (only for single-package `.msix`/`.appx`).
    pub processor_architecture: Option<String>,
    /// Explicitly emit `<MainBundle>` instead of `<MainPackage>` (auto-detected for `.msixbundle`/`.appxbundle`).
    pub is_bundle: Option<bool>,
    pub update_settings: UpdateSettings,
}

#[derive(Debug, Default)]
struct ExtractedIdentity {
    name: Option<String>,
    publisher: Option<String>,
    version: Option<String>,
    processor_architecture: Option<String>,
    is_bundle: bool,
}

/// Generates a Windows MSIX `.appinstaller` XML document.
pub fn generate_appinstaller(options: &AppInstallerOptions) -> Result<String, PublishError> {
    validate_http_url("uri", &options.appinstaller_uri)?;
    validate_http_url("package-uri", &options.package_uri)?;

    let extracted = match &options.artifact_path {
        Some(path) => extract_identity(path)?,
        None => ExtractedIdentity {
            is_bundle: is_bundle_name(&options.package_uri),
            ..Default::default()
        },
    };

    let name = options
        .identity_name
        .clone()
        .or(extracted.name)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            PublishError::General(
                "MSIX identity `name` is required (pass `--path <package.msix>` or `--name`)."
                    .to_string(),
            )
        })?;
    let publisher = options
        .publisher
        .clone()
        .or(extracted.publisher)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            PublishError::General(
                "MSIX `publisher` is required (pass `--path <package.msix>` or `--publisher`)."
                    .to_string(),
            )
        })?;
    let raw_version = options
        .version
        .clone()
        .or(extracted.version)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            PublishError::General(
                "MSIX `version` is required (pass `--path <package.msix>` or `--version`)."
                    .to_string(),
            )
        })?;
    let version = normalize_msix_version(&raw_version)?;
    let is_bundle = options.is_bundle.unwrap_or(extracted.is_bundle);
    let arch = options
        .processor_architecture
        .clone()
        .or(extracted.processor_architecture)
        .unwrap_or_else(|| "x64".to_string());

    let mut lines = vec![
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>".to_string(),
        "<AppInstaller".to_string(),
        format!(
            "    Uri=\"{}\"",
            xml_escape(options.appinstaller_uri.trim())
        ),
        format!("    Version=\"{}\"", xml_escape(&version)),
        format!("    xmlns=\"{APPINSTALLER_XMLNS}\">"),
    ];

    if is_bundle {
        lines.push("  <MainBundle".to_string());
        lines.push(format!("      Name=\"{}\"", xml_escape(name.trim())));
        lines.push(format!(
            "      Publisher=\"{}\"",
            xml_escape(publisher.trim())
        ));
        lines.push(format!("      Version=\"{}\"", xml_escape(&version)));
        lines.push(format!(
            "      Uri=\"{}\" />",
            xml_escape(options.package_uri.trim())
        ));
    } else {
        lines.push("  <MainPackage".to_string());
        lines.push(format!("      Name=\"{}\"", xml_escape(name.trim())));
        lines.push(format!(
            "      Publisher=\"{}\"",
            xml_escape(publisher.trim())
        ));
        lines.push(format!("      Version=\"{}\"", xml_escape(&version)));
        lines.push(format!(
            "      ProcessorArchitecture=\"{}\"",
            xml_escape(arch.trim())
        ));
        lines.push(format!(
            "      Uri=\"{}\" />",
            xml_escape(options.package_uri.trim())
        ));
    }

    lines.push("  <UpdateSettings>".to_string());
    let mut on_launch_attrs = vec![format!(
        "HoursBetweenUpdateChecks=\"{}\"",
        options.update_settings.hours_between_update_checks
    )];
    if let Some(show_prompt) = options.update_settings.show_prompt {
        on_launch_attrs.push(format!("ShowPrompt=\"{show_prompt}\""));
    }
    if let Some(blocks) = options.update_settings.update_blocks_activation {
        on_launch_attrs.push(format!("UpdateBlocksActivation=\"{blocks}\""));
    }
    lines.push(format!("    <OnLaunch {} />", on_launch_attrs.join(" ")));
    if options.update_settings.automatic_background_task {
        lines.push("    <AutomaticBackgroundTask />".to_string());
    }
    if options.update_settings.force_update_from_any_version {
        lines.push("    <ForceUpdateFromAnyVersion>true</ForceUpdateFromAnyVersion>".to_string());
    }
    lines.push("  </UpdateSettings>".to_string());
    lines.push("</AppInstaller>".to_string());

    Ok(lines.join("\n") + "\n")
}

fn is_bundle_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".msixbundle") || lower.ends_with(".appxbundle")
}

fn extract_identity(path: &Path) -> Result<ExtractedIdentity, PublishError> {
    if !path.is_file() {
        return Err(PublishError::General(format!(
            "MSIX package or manifest file does not exist: {}",
            path.display()
        )));
    }
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if lower.ends_with(".xml") || lower.ends_with(".appxmanifest") {
        let manifest = AppxManifest::load(path)
            .map_err(|e| PublishError::General(format!("Failed to parse AppxManifest: {e}")))?;
        let processor_architecture = extract_identity_attr(&manifest.text, "ProcessorArchitecture");
        return Ok(ExtractedIdentity {
            name: manifest.identity_name,
            publisher: manifest.publisher,
            version: manifest.version,
            processor_architecture,
            is_bundle: false,
        });
    }

    let is_bundle = is_bundle_name(&lower);
    let file = File::open(path)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| {
        PublishError::General(format!(
            "Failed to open MSIX archive {}: {e}",
            path.display()
        ))
    })?;

    let target_entries: &[&str] = if is_bundle {
        &["AppxMetadata/AppxBundleManifest.xml", "AppxManifest.xml"]
    } else {
        &["AppxManifest.xml", "AppxMetadata/AppxBundleManifest.xml"]
    };

    for entry_name in target_entries {
        if let Ok(mut entry) = archive.by_name(entry_name) {
            let mut xml = String::new();
            entry.read_to_string(&mut xml)?;
            let manifest = AppxManifest::parse(&xml)
                .map_err(|e| PublishError::General(format!("Failed to parse {entry_name}: {e}")))?;
            let processor_architecture =
                extract_identity_attr(&manifest.text, "ProcessorArchitecture");
            return Ok(ExtractedIdentity {
                name: manifest.identity_name,
                publisher: manifest.publisher,
                version: manifest.version,
                processor_architecture,
                is_bundle,
            });
        }
    }

    Err(PublishError::General(format!(
        "No AppxManifest.xml or AppxBundleManifest.xml found inside {}",
        path.display()
    )))
}

fn extract_identity_attr(xml: &str, attr_name: &str) -> Option<String> {
    let start = xml.find("<Identity")?;
    let end = xml[start..].find('>')?;
    let tag = &xml[start..start + end];
    let needle = format!("{attr_name}=\"");
    let attr_start = tag.find(&needle)? + needle.len();
    let attr_end = tag[attr_start..].find('"')?;
    let val = tag[attr_start..attr_start + attr_end].trim();
    (!val.is_empty()).then(|| val.to_string())
}

/// Normalizes `1.2.3`, `1.2.3+45`, or `1.2.3.4` into the 4-part numeric MSIX
/// version (`major.minor.build.revision`, each `0..=65535`).
pub fn normalize_msix_version(raw: &str) -> Result<String, PublishError> {
    let trimmed = raw.trim();
    let (core, build) = match trimmed.split_once('+') {
        Some((c, b)) => (c, Some(b)),
        None => (trimmed, None),
    };
    let core_no_pre = core.split('-').next().unwrap_or(core);
    let mut parts: Vec<u16> = core_no_pre
        .split('.')
        .map(|seg| {
            seg.parse::<u16>().map_err(|_| {
                PublishError::General(format!(
                    "Invalid MSIX version `{raw}`: expected numeric parts in 0..=65535 (e.g. `1.2.3.0`)."
                ))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    if let Some(b) = build {
        let rev = b.parse::<u16>().map_err(|_| {
            PublishError::General(format!(
                "Invalid MSIX build revision `{b}` in `{raw}`: expected integer 0..=65535."
            ))
        })?;
        while parts.len() < 3 {
            parts.push(0);
        }
        if parts.len() == 3 {
            parts.push(rev);
        } else {
            parts[3] = rev;
        }
    }

    if parts.is_empty() || parts.len() > 4 {
        return Err(PublishError::General(format!(
            "Invalid MSIX version `{raw}`: expected 1 to 4 numeric segments."
        )));
    }
    while parts.len() < 4 {
        parts.push(0);
    }

    Ok(format!(
        "{}.{}.{}.{}",
        parts[0], parts[1], parts[2], parts[3]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    #[test]
    fn generates_appinstaller_from_msix_archive_metadata() {
        let dir = tempdir().unwrap();
        let msix_path = dir.path().join("MyApp-1.2.3-x64.msix");
        {
            let file = File::create(&msix_path).unwrap();
            let mut zip = ZipWriter::new(file);
            zip.start_file("AppxManifest.xml", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10">
  <Identity Name="Contoso.MyApp" Publisher="CN=Contoso &amp; Co" Version="1.2.3.4" ProcessorArchitecture="arm64" />
  <Properties>
    <DisplayName>My App</DisplayName>
    <PublisherDisplayName>Contoso</PublisherDisplayName>
  </Properties>
</Package>"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }

        let xml = generate_appinstaller(&AppInstallerOptions {
            artifact_path: Some(msix_path),
            appinstaller_uri: "https://example.com/MyApp.appinstaller".to_string(),
            package_uri: "https://example.com/MyApp-1.2.3-arm64.msix".to_string(),
            identity_name: None,
            publisher: None,
            version: None,
            processor_architecture: None,
            is_bundle: None,
            update_settings: UpdateSettings {
                hours_between_update_checks: 24,
                show_prompt: Some(true),
                update_blocks_activation: Some(false),
                automatic_background_task: true,
                force_update_from_any_version: true,
            },
        })
        .unwrap();

        assert!(xml.contains("Uri=\"https://example.com/MyApp.appinstaller\""));
        assert!(xml.contains("Version=\"1.2.3.4\""));
        assert!(xml.contains("<MainPackage"));
        assert!(xml.contains("Name=\"Contoso.MyApp\""));
        assert!(xml.contains("Publisher=\"CN=Contoso &amp; Co\""));
        assert!(xml.contains("ProcessorArchitecture=\"arm64\""));
        assert!(xml.contains(
            "<OnLaunch HoursBetweenUpdateChecks=\"24\" ShowPrompt=\"true\" UpdateBlocksActivation=\"false\" />"
        ));
        assert!(xml.contains("<AutomaticBackgroundTask />"));
        assert!(xml.contains("<ForceUpdateFromAnyVersion>true</ForceUpdateFromAnyVersion>"));
    }

    #[test]
    fn generates_main_bundle_and_normalizes_semver_version() {
        let xml = generate_appinstaller(&AppInstallerOptions {
            artifact_path: None,
            appinstaller_uri: "https://example.com/MyApp.appinstaller".to_string(),
            package_uri: "https://example.com/MyApp.msixbundle".to_string(),
            identity_name: Some("Contoso.MyApp".to_string()),
            publisher: Some("CN=Contoso".to_string()),
            version: Some("2.1.0+12".to_string()),
            processor_architecture: None,
            is_bundle: None,
            update_settings: UpdateSettings::default(),
        })
        .unwrap();

        assert!(xml.contains("<MainBundle"));
        assert!(xml.contains("Version=\"2.1.0.12\""));
        assert!(!xml.contains("ProcessorArchitecture"));
    }
}
