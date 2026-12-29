use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use fastforge_core::{AppPackager, PackageConfig, PackageError, PackageResult, Platform};
use serde::{Deserialize, Deserializer};

use super::appxmanifest::{AppxManifest, ManifestIdentity, xml_escape};
use super::common::{RawPackaging, architecture, find_executable};

/// Builds MSIX packages with the Windows SDK, from a staged application.
/// Raw AppxManifest.xml and file overlays live in `.fastforge/packaging/windows`.
/// Legacy make_config.yaml and pubspec msix_config remain readable, regardless
/// of whether the Flutter project depends on the Dart msix package.
#[derive(Default)]
pub struct WindowsMsixPackager {
    /// Optional path to a PFX certificate for signing (overrides make_config).
    pub certificate_path: Option<String>,
    /// Optional PFX certificate password (overrides make_config).
    pub certificate_password: Option<String>,
    /// Publisher distinguished name used in AppxManifest (overrides
    /// make_config), e.g. `"CN=My Company, O=My Company, C=US"`.
    pub publisher: Option<String>,
    /// A project's `Package.appxmanifest` (native .NET projects). It supplies
    /// the identity defaults and, without a raw
    /// `.fastforge/packaging/windows/msix/AppxManifest.xml`, is adapted into
    /// the packaged manifest.
    pub manifest_source: Option<PathBuf>,
}

/// Accepts strings as well as natural YAML scalars (`true`, `1`) for the
/// string-typed msix options.
fn opt_scalar<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let value: Option<serde_yaml::Value> = Option::deserialize(deserializer)?;
    Ok(value.and_then(|value| match value {
        serde_yaml::Value::Null => None,
        serde_yaml::Value::String(s) => Some(s),
        serde_yaml::Value::Bool(b) => Some(b.to_string()),
        serde_yaml::Value::Number(n) => Some(n.to_string()),
        other => serde_yaml::to_string(&other)
            .ok()
            .map(|s| s.trim().to_string()),
    }))
}

macro_rules! msix_make_config {
    ($($(#[$doc:meta])* $field:ident),* $(,)?) => {
        /// Schema of `windows/packaging/msix/make_config.yaml` (and of
        /// `pubspec.yaml`'s `msix_config:`), mirroring Dart's
        /// `MakeMsixConfig`. Values may be written as strings or natural YAML
        /// scalars.
        #[derive(Debug, Default, Clone, Deserialize)]
        pub struct MsixMakeConfig {
            $(
                $(#[$doc])*
                #[serde(default, deserialize_with = "opt_scalar")]
                pub $field: Option<String>,
            )*
        }

        impl MsixMakeConfig {
            /// Field-wise merge: values in `self` win, `fallback` fills the
            /// gaps (make_config overrides `pubspec.yaml`'s `msix_config`).
            pub fn or(self, fallback: MsixMakeConfig) -> MsixMakeConfig {
                MsixMakeConfig {
                    $($field: self.$field.or(fallback.$field),)*
                }
            }
        }
    };
}

msix_make_config! {
    display_name,
    publisher_display_name,
    identity_name,
    msix_version,
    logo_path,
    /// Trim transparent borders before resizing generated assets (default true).
    trim_logo,
    /// Comma-separated capability list, e.g. `"internetClient,microphone"`.
    capabilities,
    /// Comma-separated language list, e.g. `"en-us, zh-cn"`.
    languages,
    /// Comma-separated file extensions the app registers to open.
    file_extension,
    /// Protocol activation scheme(s), comma-separated.
    protocol_activation,
    /// Dart's key: `true` derives the alias from the app name, any other
    /// value except `false` is used as the alias.
    add_execution_alias,
    /// The msix package's own key for the execution alias.
    execution_alias,
    enable_at_startup,
    store,
    debug,
    output_path,
    output_name,
    architecture,
    build_windows,
    certificate_path,
    certificate_password,
    publisher,
    /// Extra options passed verbatim to `signtool sign`.
    signtool_options,
    /// If `"false"`, don't sign the msix file.
    sign_msix,
    install_certificate,
}

impl MsixMakeConfig {
    fn load() -> Result<Self, PackageError> {
        let path = Path::new("windows/packaging/msix/make_config.yaml");
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = std::fs::read_to_string(path).map_err(|e| {
            PackageError::General(format!("Failed to read {}: {}", path.display(), e))
        })?;
        serde_yaml::from_str::<Option<Self>>(&content)
            .map(Option::unwrap_or_default)
            .map_err(|e| {
                PackageError::General(format!("Failed to parse {}: {}", path.display(), e))
            })
    }

    /// The execution alias, from `execution_alias` or Dart's
    /// `add_execution_alias` (`true` → app name without underscores,
    /// lowercased).
    fn resolved_execution_alias(&self, app_name: &str) -> Option<String> {
        if let Some(alias) = self.execution_alias.as_deref().filter(|a| !a.is_empty()) {
            return Some(alias.to_string());
        }
        let alias = self
            .add_execution_alias
            .as_deref()
            .filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case("false"))?;
        if alias.eq_ignore_ascii_case("true") {
            Some(app_name.replace('_', "").to_lowercase())
        } else {
            Some(alias.to_string())
        }
    }
}

/// The parts of `pubspec.yaml` the msix packager cares about.
#[derive(Debug, Default)]
struct PubspecMsix {
    msix_config: MsixMakeConfig,
}

impl PubspecMsix {
    fn load() -> Self {
        std::fs::read_to_string("pubspec.yaml")
            .ok()
            .and_then(|content| serde_yaml::from_str::<serde_yaml::Value>(&content).ok())
            .map(|value| Self::from_value(&value))
            .unwrap_or_default()
    }

    fn from_value(pubspec: &serde_yaml::Value) -> Self {
        Self {
            msix_config: pubspec
                .get("msix_config")
                .cloned()
                .and_then(|v| serde_yaml::from_value(v).ok())
                .unwrap_or_default(),
        }
    }
}

fn is_false(value: &Option<String>) -> bool {
    value
        .as_deref()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("false"))
}

fn is_true(value: &Option<String>) -> bool {
    value
        .as_deref()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
}

fn split_list(value: &Option<String>) -> Vec<String> {
    value
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// Derives an `a.b.c.d` MSIX version from the app version (e.g. `1.2.3+4`
/// becomes `1.2.3.0`), mirroring the msix pub package's default.
fn msix_version_from(app_version: &str) -> String {
    let base = app_version.split('+').next().unwrap_or(app_version);
    let numeric: Vec<String> = base
        .split('.')
        .map(|part| {
            part.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
        })
        .map(|p| if p.is_empty() { "0".to_string() } else { p })
        .collect();
    let mut parts = numeric;
    parts.resize(3, "0".to_string());
    format!("{}.{}.{}.0", parts[0], parts[1], parts[2])
}

/// Detects the target architecture from the build output directory path
/// (mirrors Dart's `_detectArchitecture`): Flutter 3.22+ uses
/// `build/windows/{x64,arm64}/runner/Release`.
fn detect_architecture(build_output_dir: &Path) -> &'static str {
    architecture(build_output_dir)
}

/// Namespaces follow the Windows manifest schema. Device declarations must
/// follow every Capability declaration, regardless of the input list order.
fn render_capabilities(names: &[String]) -> Result<String, PackageError> {
    let mut regular = vec!["    <rescap:Capability Name=\"runFullTrust\"/>".to_string()];
    let mut devices = Vec::new();
    let mut seen = std::collections::HashSet::from(["runFullTrust"]);
    for name in names {
        if !seen.insert(name.as_str()) {
            continue;
        }
        let element = match name.as_str() {
            "internetClient"
            | "internetClientServer"
            | "privateNetworkClientServer"
            | "allJoyn"
            | "codeGeneration" => "Capability",
            "documentsLibrary"
            | "picturesLibrary"
            | "videosLibrary"
            | "musicLibrary"
            | "enterpriseAuthentication"
            | "sharedUserCertificates"
            | "userAccountInformation"
            | "removableStorage"
            | "appointments"
            | "contacts"
            | "phoneCall"
            | "blockedChatMessages"
            | "objects3D"
            | "voipCall"
            | "chat" => "uap:Capability",
            "phoneCallHistoryPublic" | "spatialPerception" => "uap2:Capability",
            "backgroundMediaPlayback" | "userNotificationListener" | "remoteSystem" => {
                "uap3:Capability"
            }
            "recordedCallsFolder" => "mobile:Capability",
            "lowLevelDevices" | "systemManagement" => "iot:Capability",
            "runFullTrust"
            | "broadFileSystemAccess"
            | "appCapture"
            | "extendedExecutionUnconstrained"
            | "extendedBackgroundTaskTime"
            | "packageManagement"
            | "deviceManagement"
            | "networkingVpnProvider"
            | "inputInjectionBrokered" => "rescap:Capability",
            "microphone" | "webcam" | "location" | "bluetooth" | "proximity" | "radios"
            | "lowLevel" | "pointOfService" => "DeviceCapability",
            _ => {
                return Err(PackageError::General(format!(
                    "Unsupported MSIX capability `{name}`. Use .fastforge/packaging/windows/msix/AppxManifest.xml for additional namespaces, custom capabilities, or devices requiring child elements."
                )));
            }
        };
        let line = format!("    <{element} Name=\"{}\"/>", xml_escape(name));
        if element == "DeviceCapability" {
            devices.push(line);
        } else {
            regular.push(line);
        }
    }
    regular.extend(devices);
    Ok(regular.join("\n"))
}

/// Preserve fully transparent images; otherwise remove only alpha-zero borders.
fn trim_transparent_border(image: image::DynamicImage) -> image::DynamicImage {
    let rgba = image.to_rgba8();
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for (x, y, pixel) in rgba.enumerate_pixels() {
        if pixel[3] != 0 {
            bounds = Some(match bounds {
                None => (x, y, x, y),
                Some((left, top, right, bottom)) => {
                    (left.min(x), top.min(y), right.max(x), bottom.max(y))
                }
            });
        }
    }
    match bounds {
        Some((left, top, right, bottom)) => {
            image.crop_imm(left, top, right - left + 1, bottom - top + 1)
        }
        None => image,
    }
}

/// Fully resolved manifest values for the native packager, with the msix
/// pub package's defaults applied.
#[derive(Debug, Clone, PartialEq)]
struct MsixManifest {
    identity_name: String,
    publisher: String,
    version: String,
    architecture: String,
    display_name: String,
    publisher_display_name: String,
    description: String,
    executable: String,
    languages: Vec<String>,
    capabilities: Vec<String>,
    file_extensions: Vec<String>,
    protocols: Vec<String>,
    execution_alias: Option<String>,
    enable_at_startup: bool,
}

/// Assets written into the package and referenced by the generated manifest.
const LOGO_ASSETS: [&str; 4] = [
    "StoreLogo.png",
    "Square150x150Logo.png",
    "Square44x44Logo.png",
    "SplashScreen.png",
];

/// The size of a generated asset: the Windows tile sizes by name, else
/// `<width>x<height>` from the name, else the medium tile size.
fn asset_size(file_name: &str) -> (u32, u32) {
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    match stem {
        "StoreLogo" => (50, 50),
        "Square150x150Logo" | "MedTile" => (150, 150),
        "Square44x44Logo" => (44, 44),
        "SplashScreen" => (620, 300),
        "Wide310x150Logo" | "WideTile" => (310, 150),
        "Square71x71Logo" | "SmallTile" => (71, 71),
        "Square310x310Logo" | "LargeTile" => (310, 310),
        "LockScreenLogo" | "BadgeLogo" => (24, 24),
        _ => stem
            .split(|c: char| !c.is_ascii_digit() && c != 'x')
            .find_map(|part| {
                let (w, h) = part.split_once('x')?;
                Some((w.parse().ok()?, h.parse().ok()?))
            })
            .filter(|(w, h)| *w > 0 && *h > 0)
            .unwrap_or((150, 150)),
    }
}

/// PNG files under `Assets` referenced by a manifest (`Assets\Name.png` or
/// `Assets/Name.png`), as `/`-separated paths relative to `Assets`.
fn referenced_assets(xml: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for prefix in ["Assets\\", "Assets/"] {
        let mut rest = xml;
        while let Some(pos) = rest.find(prefix) {
            let tail = &rest[pos + prefix.len()..];
            let end = tail.find(['"', '\'', '<']).unwrap_or(tail.len());
            let name = tail[..end].replace('\\', "/");
            if name.to_ascii_lowercase().ends_with(".png") && !names.contains(&name) {
                names.push(name);
            }
            rest = &tail[end..];
        }
    }
    names
}

/// Copies the best scale-qualified variant of an asset shipped by the bundle
/// (`Name.scale-200.png`) to the unqualified name the manifest references.
fn copy_qualified_variant(assets: &Path, name: &str) -> Result<bool, PackageError> {
    let target = assets.join(name);
    let Some(parent) = target.parent() else {
        return Ok(false);
    };
    let stem = target
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let prefix = format!("{stem}.");
    let mut variants: Vec<(u32, PathBuf)> = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path.file_name().is_some_and(|f| {
                    let f = f.to_string_lossy();
                    f.starts_with(&prefix) && f.to_ascii_lowercase().ends_with(".png")
                })
        })
        .map(|path| {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let scale = name
                .split('.')
                .find_map(|q| q.strip_prefix("scale-"))
                .and_then(|s| s.split('_').next())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            (scale, path)
        })
        .collect();
    variants.sort();
    match variants.pop() {
        Some((_, variant)) => {
            std::fs::copy(&variant, &target)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

impl MsixManifest {
    /// Applies the msix package's defaults (`validateConfigValues`):
    /// display name = app name without `_`, identity =
    /// `com.flutter.<name>`, publisher display name = identity, version from
    /// pubspec (`a.b.c.0`), description from pubspec, `en-us` language.
    fn resolve(
        mc: &MsixMakeConfig,
        config: &PackageConfig,
        publisher: String,
        description: Option<String>,
        executable: String,
    ) -> Self {
        let clean_app_name = config.app_name.replace('_', "");
        let identity_name = mc
            .identity_name
            .clone()
            .unwrap_or_else(|| format!("com.flutter.{}", clean_app_name));
        let languages = {
            let list = split_list(&mc.languages);
            if list.is_empty() {
                vec!["en-us".to_string()]
            } else {
                list
            }
        };
        let protocols = split_list(&mc.protocol_activation)
            .into_iter()
            .map(|p| {
                p.to_lowercase()
                    .replace("://", "")
                    .replace(":/", "")
                    .replace(':', "")
            })
            .filter(|p| !p.is_empty())
            .collect();
        Self {
            publisher_display_name: mc
                .publisher_display_name
                .clone()
                .unwrap_or_else(|| identity_name.clone()),
            identity_name,
            publisher,
            version: mc
                .msix_version
                .clone()
                .unwrap_or_else(|| msix_version_from(&config.app_version)),
            architecture: mc
                .architecture
                .clone()
                .unwrap_or_else(|| detect_architecture(&config.build_output_dir).to_string()),
            display_name: mc.display_name.clone().unwrap_or(clean_app_name),
            description: description.unwrap_or_else(|| config.app_name.clone()),
            executable,
            languages,
            capabilities: split_list(&mc.capabilities),
            file_extensions: split_list(&mc.file_extension)
                .into_iter()
                .map(|e| e.trim_start_matches('.').to_string())
                .collect(),
            protocols,
            execution_alias: mc.resolved_execution_alias(&config.app_name),
            enable_at_startup: is_true(&mc.enable_at_startup),
        }
    }

    /// Renders AppxManifest.xml. Every image it references is one of
    /// [`LOGO_ASSETS`] under `Assets\`.
    fn render(&self) -> Result<String, PackageError> {
        let languages = self
            .languages
            .iter()
            .map(|l| format!("    <Resource Language=\"{}\"/>", xml_escape(l)))
            .collect::<Vec<_>>()
            .join("\n");

        let capabilities = render_capabilities(&self.capabilities)?;

        let exe = xml_escape(&self.executable);
        let mut extensions = Vec::new();
        if !self.file_extensions.is_empty() {
            let types = self
                .file_extensions
                .iter()
                .map(|ext| {
                    format!(
                        "              <uap:FileType>.{}</uap:FileType>",
                        xml_escape(ext)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            extensions.push(format!(
                "        <uap:Extension Category=\"windows.fileTypeAssociation\">\n          <uap:FileTypeAssociation Name=\"fileassociations\">\n            <uap:SupportedFileTypes>\n{}\n            </uap:SupportedFileTypes>\n          </uap:FileTypeAssociation>\n        </uap:Extension>",
                types
            ));
        }
        for protocol in &self.protocols {
            extensions.push(format!(
                "        <uap:Extension Category=\"windows.protocol\">\n          <uap:Protocol Name=\"{}\"/>\n        </uap:Extension>",
                xml_escape(protocol)
            ));
        }
        if let Some(alias) = &self.execution_alias {
            extensions.push(format!(
                "        <uap3:Extension Category=\"windows.appExecutionAlias\" Executable=\"{exe}\" EntryPoint=\"Windows.FullTrustApplication\">\n          <uap3:AppExecutionAlias>\n            <desktop:ExecutionAlias Alias=\"{alias}.exe\"/>\n          </uap3:AppExecutionAlias>\n        </uap3:Extension>",
                alias = xml_escape(alias.trim_end_matches(".exe")),
            ));
        }
        if self.enable_at_startup {
            extensions.push(format!(
                "        <desktop:Extension Category=\"windows.startupTask\" Executable=\"{exe}\" EntryPoint=\"Windows.FullTrustApplication\">\n          <desktop:StartupTask TaskId=\"startupTask\" Enabled=\"true\" DisplayName=\"{name}\"/>\n        </desktop:Extension>",
                name = xml_escape(&self.display_name),
            ));
        }
        let extensions_block = if extensions.is_empty() {
            String::new()
        } else {
            format!(
                "\n      <Extensions>\n{}\n      </Extensions>",
                extensions.join("\n")
            )
        };

        Ok(format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
         xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
         xmlns:uap2="http://schemas.microsoft.com/appx/manifest/uap/windows10/2"
         xmlns:uap3="http://schemas.microsoft.com/appx/manifest/uap/windows10/3"
         xmlns:mobile="http://schemas.microsoft.com/appx/manifest/mobile/windows10"
         xmlns:iot="http://schemas.microsoft.com/appx/manifest/iot/windows10"
         xmlns:desktop="http://schemas.microsoft.com/appx/manifest/desktop/windows10"
         xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
         IgnorableNamespaces="uap uap2 uap3 mobile iot desktop rescap">
  <Identity Name="{identity}" Publisher="{publisher}" Version="{version}" ProcessorArchitecture="{arch}"/>
  <Properties>
    <DisplayName>{display_name}</DisplayName>
    <PublisherDisplayName>{publisher_display_name}</PublisherDisplayName>
    <Logo>Assets\StoreLogo.png</Logo>
    <Description>{description}</Description>
  </Properties>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Universal" MinVersion="10.0.17763.0" MaxVersionTested="10.0.22000.0"/>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.17763.0" MaxVersionTested="10.0.22000.0"/>
  </Dependencies>
  <Resources>
{languages}
  </Resources>
  <Applications>
    <Application Id="App" Executable="{exe}" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="{display_name}" Description="{description}" BackgroundColor="transparent" Square150x150Logo="Assets\Square150x150Logo.png" Square44x44Logo="Assets\Square44x44Logo.png">
        <uap:DefaultTile/>
        <uap:SplashScreen Image="Assets\SplashScreen.png"/>
      </uap:VisualElements>{extensions}
    </Application>
  </Applications>
  <Capabilities>
{capabilities}
  </Capabilities>
</Package>
"#,
            identity = xml_escape(&self.identity_name),
            publisher = xml_escape(&self.publisher),
            version = xml_escape(&self.version),
            arch = xml_escape(&self.architecture),
            display_name = xml_escape(&self.display_name),
            publisher_display_name = xml_escape(&self.publisher_display_name),
            description = xml_escape(&self.description),
            languages = languages,
            exe = exe,
            extensions = extensions_block,
            capabilities = capabilities,
        ))
    }
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Returns the largest PNG-encoded image embedded in an `.ico` file.
fn png_from_ico(data: &[u8]) -> Option<Vec<u8>> {
    let u16le = |at: usize| Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?));
    let u32le = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    if u16le(0)? != 0 || u16le(2)? != 1 {
        return None;
    }
    let count = u16le(4)? as usize;
    let mut best: Option<(u32, &[u8])> = None;
    for i in 0..count {
        let entry = 6 + i * 16;
        let width = match *data.get(entry)? {
            0 => 256,
            w => u32::from(w),
        };
        let size = u32le(entry + 8)? as usize;
        let offset = u32le(entry + 12)? as usize;
        let Some(image) = data.get(offset..offset.checked_add(size)?) else {
            continue;
        };
        if image.starts_with(PNG_SIGNATURE) && best.is_none_or(|(w, _)| width > w) {
            best = Some((width, image));
        }
    }
    best.map(|(_, image)| image.to_vec())
}

/// Encodes a solid-color square RGBA PNG (used as a placeholder logo).
fn solid_png(size: u32, rgba: [u8; 4]) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(kind);
        hasher.update(data);
        out.extend_from_slice(&hasher.finalize().to_be_bytes());
    }
    // Each scanline: filter byte 0 (none) followed by `size` RGBA pixels.
    let mut row = vec![0u8];
    row.extend(rgba.repeat(size as usize));
    let raw = row.repeat(size as usize);
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(&raw)
        .expect("writing to an in-memory buffer cannot fail");
    let compressed = encoder
        .finish()
        .expect("writing to an in-memory buffer cannot fail");

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&size.to_be_bytes());
    ihdr.extend_from_slice(&size.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA, no interlace

    let mut png = PNG_SIGNATURE.to_vec();
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &compressed);
    chunk(&mut png, b"IEND", &[]);
    png
}

/// Resolves the logo PNG for the native packager: `logo_path` (must exist),
/// else the PNG embedded in the Flutter runner icon
/// (`windows/runner/resources/app_icon.ico`), else a generated placeholder.
fn resolve_logo(logo_path: Option<&str>, runner_icon: &Path) -> Result<Vec<u8>, PackageError> {
    if let Some(logo_path) = logo_path {
        let logo = Path::new(logo_path);
        if !logo.is_file() {
            return Err(PackageError::NotFound(format!(
                "Logo file not found at {}",
                logo_path
            )));
        }
        return Ok(std::fs::read(logo)?);
    }
    if let Some(png) = std::fs::read(runner_icon).ok().and_then(|data| {
        png_from_ico(&data).or_else(|| image::load_from_memory(&data).ok().map(|_| data))
    }) {
        return Ok(png);
    }
    eprintln!(
        "[fastforge] msix: no logo_path configured and no PNG image found in {}; using a placeholder logo.",
        runner_icon.display()
    );
    Ok(solid_png(256, [0x02, 0x56, 0x9B, 0xFF]))
}

/// Windows-style quoted arguments, without invoking a shell or expanding
/// environment variables. Backslashes are literal unless before a quote.
fn split_signing_options(input: &str) -> Result<Vec<String>, PackageError> {
    let mut chars = input.chars().peekable();
    let mut args = Vec::new();
    while chars.peek().is_some() {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            break;
        }
        let mut arg = String::new();
        let mut quoted = false;
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() && !quoted {
                break;
            }
            if c == '\\' {
                let mut count = 0;
                while chars.peek() == Some(&'\\') {
                    count += 1;
                    chars.next();
                }
                if chars.peek() == Some(&'"') {
                    arg.extend(std::iter::repeat_n('\\', count / 2));
                    chars.next();
                    if count % 2 == 0 {
                        quoted = !quoted;
                    } else {
                        arg.push('"');
                    }
                } else {
                    arg.extend(std::iter::repeat_n('\\', count));
                }
            } else if c == '"' {
                chars.next();
                quoted = !quoted;
            } else {
                arg.push(c);
                chars.next();
            }
        }
        if quoted {
            return Err(PackageError::General(
                "Unclosed quote in signtool_options".into(),
            ));
        }
        args.push(arg);
    }
    Ok(args)
}

/// Preferred Windows Kits architecture subdirectories for the host CPU.
fn preferred_sdk_arches(host_arch: &str) -> [&'static str; 3] {
    match host_arch {
        "aarch64" => ["arm64", "x64", "x86"],
        "x86" => ["x86", "x64", "arm64"],
        _ => ["x64", "x86", "arm64"],
    }
}

/// Parses a dotted numeric Windows SDK directory name such as `10.0.26100.0`
/// so revisions sort numerically (`10.0.26100.0` > `10.0.19041.0` > `10.0.9999.0`).
fn parse_sdk_version(name: &str) -> Option<Vec<u32>> {
    let mut parts = Vec::new();
    for segment in name.split('.') {
        parts.push(segment.parse::<u32>().ok()?);
    }
    if parts.is_empty() { None } else { Some(parts) }
}

/// Looks up `<tool>.exe` (and bare `<tool>` on non-Windows) in a `PATH` string.
fn find_tool_in_path(tool: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let path_env = path_env?;
    let exe_name = format!("{tool}.exe");
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate_exe = dir.join(&exe_name);
        if candidate_exe.is_file() {
            return Some(candidate_exe);
        }
        #[cfg(not(windows))]
        {
            let candidate = dir.join(tool);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Probes a Windows Kits root (e.g. `C:\Program Files (x86)\Windows Kits\10`)
/// for `<tool>.exe`, preferring the highest numeric SDK version under `bin/`
/// and the host CPU architecture, falling back to other architectures and the
/// legacy unversioned `bin/<arch>/` layout.
fn find_tool_in_kits_root(tool: &str, kits_root: &Path, host_arch: &str) -> Option<PathBuf> {
    let bin_dir = kits_root.join("bin");
    let entries = std::fs::read_dir(&bin_dir).ok()?;
    let exe_name = format!("{tool}.exe");
    let arches = preferred_sdk_arches(host_arch);

    let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| {
            let version = parse_sdk_version(&entry.file_name().to_string_lossy())?;
            Some((version, entry.path()))
        })
        .collect();
    versions.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    for (_, version_dir) in versions {
        for arch in arches {
            let candidate = version_dir.join(arch).join(&exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    for arch in arches {
        let candidate = bin_dir.join(arch).join(&exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    None
}

/// Candidate Windows Kits 10 roots derived from `ProgramFiles(x86)`,
/// `ProgramFiles`, and the default `C:\Program Files (x86)` location.
fn windows_kits_roots_from(
    program_files_x86: Option<&OsStr>,
    program_files: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for base in [program_files_x86, program_files]
        .into_iter()
        .flatten()
        .filter(|v| !v.is_empty())
    {
        let root = PathBuf::from(base).join("Windows Kits").join("10");
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    let default = Path::new(r"C:\Program Files (x86)")
        .join("Windows Kits")
        .join("10");
    if !roots.contains(&default) {
        roots.push(default);
    }
    roots
}

fn windows_kits_roots() -> Vec<PathBuf> {
    windows_kits_roots_from(
        std::env::var_os("ProgramFiles(x86)").as_deref(),
        std::env::var_os("ProgramFiles").as_deref(),
    )
}

pub(crate) fn find_windows_sdk_tool(tool: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(found) = find_tool_in_path(tool, path_env) {
        return Some(found);
    }
    for kits_root in windows_kits_roots() {
        if let Some(found) = find_tool_in_kits_root(tool, &kits_root, std::env::consts::ARCH) {
            return Some(found);
        }
    }
    None
}

fn resolve_windows_sdk_tool_with(
    tool: &str,
    path_env: Option<&OsStr>,
    kits_roots: &[PathBuf],
    host_arch: &str,
) -> PathBuf {
    if let Some(found) = find_tool_in_path(tool, path_env) {
        return found;
    }
    for kits_root in kits_roots {
        if let Some(found) = find_tool_in_kits_root(tool, kits_root, host_arch) {
            return found;
        }
    }
    PathBuf::from(tool)
}

/// Resolves a Windows SDK tool (`makeappx`, `signtool`):
/// 1. `PATH` (so explicit user overrides / developer prompts win)
/// 2. Installed Windows Kits 10 (`<kits_root>\bin\<highest-version>\<arch>\<tool>.exe`)
/// 3. Bare `<tool>` name
fn resolve_windows_sdk_tool(tool: &str, config: &PackageConfig) -> PathBuf {
    let path = config
        .environment
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| std::ffi::OsString::from(v))
        .or_else(|| std::env::var_os("PATH"));
    resolve_windows_sdk_tool_with(
        tool,
        path.as_deref(),
        &windows_kits_roots(),
        std::env::consts::ARCH,
    )
}

fn run(cmd: &mut Command) -> Result<(), PackageError> {
    let out = cmd.output().map_err(|e| {
        PackageError::MissingTool(format!("{}: {}", cmd.get_program().to_string_lossy(), e))
    })?;
    if !out.status.success() {
        return Err(PackageError::CommandFailed {
            command: cmd.get_program().to_string_lossy().into(),
            stderr: format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        });
    }
    Ok(())
}

/// Extracts `/f <certificate>` and optional `/p <password>` from custom
/// `signtool_options` (matching `/f`, `-f`, `/p`, `-p` case-insensitively).
fn extract_signtool_pfx(options: &str) -> Result<Option<(String, Option<String>)>, PackageError> {
    let args = split_signing_options(options)?;
    let mut cert: Option<String> = None;
    let mut password: Option<String> = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg.eq_ignore_ascii_case("/f") || arg.eq_ignore_ascii_case("-f") {
            if let Some(value) = iter.next()
                && !value.trim().is_empty()
            {
                cert = Some(value.clone());
            }
        } else if (arg.eq_ignore_ascii_case("/p") || arg.eq_ignore_ascii_case("-p"))
            && let Some(value) = iter.next()
        {
            password = Some(value.clone());
        }
    }
    Ok(cert.map(|c| (c, password)))
}

/// Resolves the PFX certificate path and password that will be used to sign
/// the MSIX package, returning `None` when signing is disabled (`store: true`
/// or `sign_msix: false`) or no PFX file is configured.
fn resolve_signing_pfx(
    packager: Option<&WindowsMsixPackager>,
    mc: &MsixMakeConfig,
    config: &PackageConfig,
    raw: &RawPackaging,
) -> Result<Option<(String, Option<String>)>, PackageError> {
    if is_true(&mc.store) || is_false(&mc.sign_msix) {
        return Ok(None);
    }
    if let Some(signtool_options) = mc
        .signtool_options
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        return extract_signtool_pfx(signtool_options);
    }
    let cert = packager
        .and_then(|p| p.certificate_path.clone())
        .or_else(|| raw.value("MSIX_CERTIFICATE_PATH"))
        .or_else(|| config.env_var("MSIX_CERTIFICATE_PATH"))
        .or_else(|| mc.certificate_path.clone())
        .filter(|s| !s.trim().is_empty());
    let password = packager
        .and_then(|p| p.certificate_password.clone())
        .or_else(|| raw.value("MSIX_CERTIFICATE_PASSWORD"))
        .or_else(|| config.env_var("MSIX_CERTIFICATE_PASSWORD"))
        .or_else(|| mc.certificate_password.clone());
    Ok(cert.map(|c| (c, password)))
}

/// Reads the signing certificate's `Subject` Distinguished Name from a PFX
/// file on Windows using .NET's `X509Certificate2Collection`.
///
/// Paths and passwords are passed through environment variables to avoid
/// PowerShell quoting or injection issues.
#[cfg(windows)]
fn read_pfx_subject(cert_path: &str, password: Option<&str>) -> Option<String> {
    if !Path::new(cert_path).is_file() {
        return None;
    }
    const SCRIPT: &str = concat!(
        "$ErrorActionPreference = 'Stop'; ",
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; ",
        "$col = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2Collection; ",
        "$col.Import($env:FASTFORGE_MSIX_CERT_PATH, $env:FASTFORGE_MSIX_CERT_PASSWORD, ",
        "[System.Security.Cryptography.X509Certificates.X509KeyStorageFlags]::DefaultKeySet); ",
        "$cert = $col | Where-Object { $_.HasPrivateKey } | Select-Object -First 1; ",
        "if (-not $cert) { $cert = $col | Select-Object -First 1 }; ",
        "if ($cert) { Write-Output $cert.Subject }"
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("FASTFORGE_MSIX_CERT_PATH", cert_path)
        .env("FASTFORGE_MSIX_CERT_PASSWORD", password.unwrap_or_default())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let subject = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if subject.is_empty() {
        None
    } else {
        Some(subject)
    }
}

#[cfg(not(windows))]
fn read_pfx_subject(_cert_path: &str, _password: Option<&str>) -> Option<String> {
    None
}

fn resolve_publisher_with<F>(
    raw: &RawPackaging,
    config: &PackageConfig,
    mc: &MsixMakeConfig,
    read_cert_subject: F,
) -> String
where
    F: FnOnce() -> Option<String>,
{
    raw.value("MSIX_PUBLISHER")
        .or_else(|| config.env_var("MSIX_PUBLISHER"))
        .or_else(|| mc.publisher.clone())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| read_cert_subject().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| "CN=Publisher".into())
}

fn is_publisher_mismatch_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("0x8007000b") || lower.contains("-2147024885")
}

fn annotate_signtool_error(
    error: PackageError,
    manifest_publisher: Option<&str>,
    cert_subject: Option<&str>,
) -> PackageError {
    match error {
        PackageError::CommandFailed { command, stderr } if is_publisher_mismatch_error(&stderr) => {
            let mut hint = String::from(
                "\nHint: SignTool error 0x8007000b (-2147024885) usually means the \
                 <Identity Publisher=\"...\"/> in AppxManifest.xml does not match the \
                 signing certificate's Subject DN.",
            );
            if let Some(publisher) = manifest_publisher {
                hint.push_str(&format!("\n  - AppxManifest Publisher : {publisher}"));
            }
            if let Some(subject) = cert_subject {
                hint.push_str(&format!("\n  - Certificate Subject    : {subject}"));
            }
            hint.push_str(
                "\n  - For Microsoft Store uploads: set `store: true` (or `sign_msix: false`) \
                 so local signing is skipped (Microsoft Store signs the package).\n  \
                 - For local/sideloaded installs: set `publisher` / `MSIX_PUBLISHER` to the \
                 exact certificate Subject (check via `(Get-PfxCertificate <cert.pfx>).Subject` \
                 in PowerShell), or omit `publisher` so Fastforge reads it from the PFX.",
            );
            PackageError::CommandFailed {
                command,
                stderr: format!("{stderr}{hint}"),
            }
        }
        other => other,
    }
}

/// Stage the bundle and resolve the native metadata before invoking SDK tools.
/// `project` is a native project's `Package.appxmanifest`: it supplies the
/// identity defaults below legacy settings and, without a raw manifest, the
/// packaged manifest itself.
fn prepare_package(
    mc: &MsixMakeConfig,
    config: &PackageConfig,
    raw: &mut RawPackaging,
    root: &Path,
    project: Option<&AppxManifest>,
) -> Result<(), PackageError> {
    let mut mc = mc.clone();
    if let Some(project) = project {
        mc.identity_name = mc.identity_name.or_else(|| project.identity_name.clone());
        mc.msix_version = mc.msix_version.or_else(|| project.version.clone());
        mc.display_name = mc.display_name.or_else(|| project.display_name.clone());
        mc.publisher_display_name = mc
            .publisher_display_name
            .or_else(|| project.publisher_display_name.clone());
        mc.publisher = mc.publisher.or_else(|| project.publisher.clone());
    }
    mc.display_name = mc
        .display_name
        .or_else(|| raw.settings.display_name.clone());
    mc.identity_name = mc.identity_name.or_else(|| raw.settings.app_id.clone());
    let publisher = resolve_publisher_with(raw, config, &mc, || {
        resolve_signing_pfx(None, &mc, config, raw)
            .ok()
            .flatten()
            .and_then(|(cert, pwd)| read_pfx_subject(&cert, pwd.as_deref()))
    });
    let manifest = MsixManifest::resolve(
        &mc,
        config,
        publisher,
        raw.settings.description.clone(),
        find_executable(&config.build_output_dir, &config.app_binary_name),
    );
    for (key, value) in [
        ("APP_ID", &manifest.identity_name),
        ("APP_DISPLAY_NAME", &manifest.display_name),
        ("PACKAGE_VERSION", &manifest.version),
        ("PACKAGE_ARCH", &manifest.architecture),
        ("EXECUTABLE_NAME", &manifest.executable),
        ("MSIX_PUBLISHER", &manifest.publisher),
    ] {
        raw.variables.insert(key.into(), value.clone());
    }
    raw.stage(config, root)?;
    let manifest_path = root.join("AppxManifest.xml");
    if let Some(template) = raw.template(&["AppxManifest.xml"])? {
        // Escape substitutions, preserving XML markup and namespace syntax.
        let variables = raw
            .variables
            .iter()
            .map(|(k, v)| (k.clone(), xml_escape(v)))
            .collect();
        let text = std::fs::read_to_string(template)?;
        std::fs::write(
            &manifest_path,
            fastforge_core::render_variables(&text, &variables),
        )?;
    } else if manifest_path.is_file() {
        // The bundle or an overlay supplied the manifest.
    } else if let Some(project) = project {
        std::fs::write(
            &manifest_path,
            project.render(&ManifestIdentity {
                name: &manifest.identity_name,
                publisher: &manifest.publisher,
                version: &manifest.version,
                architecture: &manifest.architecture,
                executable: &manifest.executable,
            }),
        )?;
    } else {
        std::fs::write(&manifest_path, manifest.render()?)?;
    }
    let xml = std::fs::read_to_string(&manifest_path)?;
    ensure_assets(
        &xml,
        &root.join("Assets"),
        mc.logo_path.as_deref().or(raw.settings.icon.as_deref()),
        !is_false(&mc.trim_logo),
    )
}

/// Every asset the manifest references (plus the generated manifest's
/// standard set) exists after this: supplied files are kept, scale-qualified
/// variants are copied to the unqualified name, and the rest is generated
/// from the logo.
fn ensure_assets(
    xml: &str,
    assets: &Path,
    logo_path: Option<&str>,
    trim: bool,
) -> Result<(), PackageError> {
    let mut names: Vec<String> = LOGO_ASSETS.iter().map(|s| s.to_string()).collect();
    for name in referenced_assets(xml) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let mut missing = Vec::new();
    for name in names {
        if assets.join(&name).is_file() || copy_qualified_variant(assets, &name)? {
            continue;
        }
        missing.push(name);
    }
    if missing.is_empty() {
        return Ok(());
    }
    let logo = resolve_logo(
        logo_path,
        Path::new("windows/runner/resources/app_icon.ico"),
    )?;
    install_logo_assets(&logo, assets, trim, &missing)
}

/// Generate the named assets from the logo. Resize without stretching and
/// center the image on a transparent canvas.
fn install_logo_assets(
    logo: &[u8],
    assets: &Path,
    trim: bool,
    names: &[String],
) -> Result<(), PackageError> {
    let image = image::load_from_memory(logo)
        .map_err(|e| PackageError::General(format!("MSIX logo must be a valid PNG or ICO: {e}")))?;
    let image = if trim {
        trim_transparent_border(image)
    } else {
        image
    };
    for name in names {
        let path = assets.join(name);
        if path.is_file() {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let (width, height) = asset_size(
            &path
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        let resized = image.resize(width, height, image::imageops::FilterType::Lanczos3);
        let mut canvas = image::RgbaImage::new(width, height);
        image::imageops::overlay(
            &mut canvas,
            &resized.to_rgba8(),
            i64::from((width - resized.width()) / 2),
            i64::from((height - resized.height()) / 2),
        );
        canvas
            .save_with_format(&path, image::ImageFormat::Png)
            .map_err(|e| {
                PackageError::General(format!("Failed to write {}: {e}", path.display()))
            })?;
    }
    Ok(())
}

impl WindowsMsixPackager {
    fn create_natively(
        &self,
        mc: MsixMakeConfig,
        config: &PackageConfig,
        output_file: &Path,
        project: Option<&AppxManifest>,
    ) -> Result<(), PackageError> {
        let pkg_dir = config.packaging_dir()?;
        let mut raw = RawPackaging::load(config, &pkg_dir)?;
        if let Some(publisher) = &self.publisher {
            raw.variables
                .insert("MSIX_PUBLISHER".into(), publisher.clone());
        }
        let result = (|| {
            prepare_package(&mc, config, &mut raw, &pkg_dir, project)?;
            let mut command = Command::new(resolve_windows_sdk_tool("makeappx", config));
            command.args([
                "pack".as_ref(),
                "/d".as_ref(),
                pkg_dir.as_os_str(),
                "/p".as_ref(),
                output_file.as_os_str(),
                "/o".as_ref(),
            ]);
            raw.apply_env(&mut command, config);
            run(&mut command)?;
            self.sign_natively(&mc, config, &raw, &pkg_dir, output_file)
        })();
        if result.is_ok() {
            std::fs::remove_dir_all(&pkg_dir).ok();
        }
        result
    }

    fn sign_natively(
        &self,
        mc: &MsixMakeConfig,
        config: &PackageConfig,
        raw: &RawPackaging,
        pkg_dir: &Path,
        output_file: &Path,
    ) -> Result<(), PackageError> {
        if is_true(&mc.store) {
            // Like the msix package: Store submissions are signed by the
            // Microsoft Store.
            return Ok(());
        }
        if is_false(&mc.sign_msix) {
            eprintln!(
                "[fastforge] warning: msix package left unsigned (sign_msix: false): {}",
                output_file.display()
            );
            return Ok(());
        }
        let certificate_path = self
            .certificate_path
            .clone()
            .or_else(|| raw.value("MSIX_CERTIFICATE_PATH"))
            .or_else(|| config.env_var("MSIX_CERTIFICATE_PATH"))
            .or_else(|| mc.certificate_path.clone());
        let certificate_password = self
            .certificate_password
            .clone()
            .or_else(|| raw.value("MSIX_CERTIFICATE_PASSWORD"))
            .or_else(|| config.env_var("MSIX_CERTIFICATE_PASSWORD"))
            .or_else(|| mc.certificate_password.clone());

        let sign_result = if let Some(signtool_options) = &mc.signtool_options {
            let mut args: Vec<String> = vec!["sign".to_string()];
            args.extend(split_signing_options(signtool_options)?);
            args.push(output_file.display().to_string());
            let mut command = Command::new(resolve_windows_sdk_tool("signtool", config));
            command.args(&args);
            raw.apply_env(&mut command, config);
            run(&mut command)
        } else if let Some(cert) = &certificate_path {
            if !Path::new(cert).is_file() {
                return Err(PackageError::NotFound(format!(
                    "The file certificate not found in: {}",
                    cert
                )));
            }
            let mut args = vec![
                "sign".to_string(),
                "/fd".to_string(),
                "SHA256".to_string(),
                "/a".to_string(),
                "/f".to_string(),
                cert.clone(),
            ];
            if let Some(pwd) = &certificate_password {
                args.push("/p".to_string());
                args.push(pwd.clone());
            }
            args.push(output_file.display().to_string());
            let mut command = Command::new(resolve_windows_sdk_tool("signtool", config));
            command.args(&args);
            raw.apply_env(&mut command, config);
            run(&mut command)
        } else {
            eprintln!(
                "[fastforge] warning: msix package left UNSIGNED: {}\n  \
                 Windows will refuse to install it until it is signed. Configure \
                 `certificate_path`/`certificate_password` (or `signtool_options`) in \
                 windows/packaging/msix/make_config.yaml, or set MSIX_CERTIFICATE_PATH \
                 and MSIX_CERTIFICATE_PASSWORD in the environment.",
                output_file.display()
            );
            return Ok(());
        };

        sign_result.map_err(|err| {
            let manifest_publisher = AppxManifest::load(&pkg_dir.join("AppxManifest.xml"))
                .ok()
                .and_then(|m| m.publisher)
                .or_else(|| raw.variables.get("MSIX_PUBLISHER").cloned());
            let cert_subject = resolve_signing_pfx(Some(self), mc, config, raw)
                .ok()
                .flatten()
                .and_then(|(cert, pwd)| read_pfx_subject(&cert, pwd.as_deref()));
            annotate_signtool_error(err, manifest_publisher.as_deref(), cert_subject.as_deref())
        })
    }
}

impl AppPackager for WindowsMsixPackager {
    fn name(&self) -> &str {
        "msix"
    }

    fn platform(&self) -> Platform {
        Platform::Windows
    }

    fn package_format(&self) -> &str {
        "msix"
    }

    #[cfg(not(target_os = "windows"))]
    fn is_supported_on_current_platform(&self) -> bool {
        false
    }

    fn package(&self, config: &PackageConfig) -> Result<PackageResult, PackageError> {
        let mut make_config = MsixMakeConfig::load()?;
        // Explicit packager settings override make_config.yaml.
        if self.certificate_path.is_some() {
            make_config.certificate_path = self.certificate_path.clone();
        }
        if self.certificate_password.is_some() {
            make_config.certificate_password = self.certificate_password.clone();
        }
        if self.publisher.is_some() {
            make_config.publisher = self.publisher.clone();
        }

        let pubspec = PubspecMsix::load();
        let make_config = make_config.or(pubspec.msix_config);
        if is_true(&make_config.install_certificate) || is_true(&make_config.debug) {
            eprintln!(
                "[fastforge] msix: debug/install_certificate are Dart-only options; install certificates separately for native packaging."
            );
        }
        let output_file = config.output_file()?;
        let project = self
            .manifest_source
            .as_deref()
            .map(AppxManifest::load)
            .transpose()?;
        self.create_natively(make_config, config, &output_file, project.as_ref())?;
        config.resolve_result(output_file)
    }
}

#[cfg(test)]
mod tests {
    use super::super::common::tests::{config, write};
    use super::*;
    use fastforge_core::ProjectSettings;
    use std::path::PathBuf;

    #[test]
    fn capabilities_use_schema_namespaces_and_order_independent_of_input() {
        let names = [
            "microphone",
            "picturesLibrary",
            "internetClient",
            "broadFileSystemAccess",
            "spatialPerception",
            "backgroundMediaPlayback",
            "runFullTrust",
            "microphone",
        ]
        .map(String::from);
        let xml = render_capabilities(&names).unwrap();
        for element in [
            "uap:Capability Name=\"picturesLibrary\"",
            "Capability Name=\"internetClient\"",
            "rescap:Capability Name=\"broadFileSystemAccess\"",
            "uap2:Capability Name=\"spatialPerception\"",
            "uap3:Capability Name=\"backgroundMediaPlayback\"",
        ] {
            assert!(xml.contains(element), "{xml}");
            assert!(xml.find(element).unwrap() < xml.find("<DeviceCapability").unwrap());
        }
        assert_eq!(xml.matches("Name=\"runFullTrust\"").count(), 1);
        assert_eq!(xml.matches("Name=\"microphone\"").count(), 1);
        for unsupported in ["typo", "usb", "bluetooth.rfcomm"] {
            let error = render_capabilities(&[unsupported.into()])
                .unwrap_err()
                .to_string();
            assert!(error.contains("AppxManifest.xml"), "{error}");
        }
    }

    #[test]
    fn logo_trimming_removes_transparent_padding_before_resizing() {
        let mut logo = image::RgbaImage::new(10, 10);
        for y in 3..7 {
            for x in 3..7 {
                logo.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
            }
        }
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(logo)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        for trim in [true, false] {
            let dir = tmp.path().join(trim.to_string());
            install_logo_assets(bytes.get_ref(), &dir, trim, &LOGO_ASSETS.map(String::from))
                .unwrap();
            let image = image::open(dir.join(LOGO_ASSETS[1])).unwrap().to_rgba8();
            assert_eq!(image.dimensions(), (150, 150));
            assert_eq!(image.get_pixel(0, 0)[3] != 0, trim);
            assert!(image.get_pixel(75, 75)[3] > 200);
        }
        let transparent = image::DynamicImage::ImageRgba8(image::RgbaImage::new(10, 6));
        assert_eq!(trim_transparent_border(transparent).width(), 10);
    }

    #[test]
    fn raw_manifest_escapes_values_and_preserves_supplied_assets() {
        let tmp = tempfile::tempdir().unwrap();
        let config = config(tmp.path(), "msix");
        write(&config.build_output_dir.join("runner.exe"), "runner");
        let dir = tmp.path().join("packaging/msix");
        write(
            &dir.join("AppxManifest.xml"),
            "<Package><Identity Name=\"${APP_ID}\" Version=\"${PACKAGE_VERSION}\" ProcessorArchitecture=\"${PACKAGE_ARCH}\" Publisher=\"${MSIX_PUBLISHER}\"/><Name>${APP_DISPLAY_NAME}</Name><Exe>${EXECUTABLE_NAME}</Exe></Package>",
        );
        write(
            &dir.parent()
                .unwrap()
                .join("shared/files/Assets/StoreLogo.png"),
            b"shared\0",
        );
        write(&dir.join("files/Assets/StoreLogo.png"), b"own\0");
        let root = tmp.path().join("stage");
        let mut raw = RawPackaging::new(
            dir,
            ProjectSettings {
                app_id: Some("dev.example.demo".into()),
                display_name: Some("Demo & Friends".into()),
                ..Default::default()
            },
            &config,
            &root,
        )
        .unwrap();
        let mc = MsixMakeConfig {
            publisher: Some("CN=Demo & Co".into()),
            ..Default::default()
        };
        // Keep this rendering test independent of the caller's signing env.
        raw.variables
            .insert("MSIX_PUBLISHER".into(), "CN=Demo & Co".into());
        prepare_package(&mc, &config, &mut raw, &root, None).unwrap();
        let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).unwrap();
        assert!(xml.contains(
            "Name=\"dev.example.demo\" Version=\"1.2.3.0\" ProcessorArchitecture=\"arm64\""
        ));
        assert!(xml.contains("Publisher=\"CN=Demo &amp; Co\""));
        assert!(xml.contains("<Name>Demo &amp; Friends</Name><Exe>runner.exe</Exe>"));
        assert_eq!(
            std::fs::read(root.join("Assets/StoreLogo.png")).unwrap(),
            b"own\0"
        );
        for (name, width, height) in [
            (LOGO_ASSETS[1], 150, 150),
            (LOGO_ASSETS[2], 44, 44),
            (LOGO_ASSETS[3], 620, 300),
        ] {
            let image = image::open(root.join("Assets").join(name)).unwrap();
            assert_eq!((image.width(), image.height()), (width, height));
        }
    }

    #[test]
    fn generated_manifest_uses_project_metadata_and_legacy_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let config = config(tmp.path(), "msix");
        write(&config.build_output_dir.join("runner.exe"), "runner");
        let root = tmp.path().join("stage");
        let mut raw = RawPackaging::new(
            tmp.path().join("msix"),
            ProjectSettings {
                app_id: Some("dev.example.demo".into()),
                display_name: Some("Project Name".into()),
                description: Some("Project description".into()),
                ..Default::default()
            },
            &config,
            &root,
        )
        .unwrap();
        prepare_package(&MsixMakeConfig::default(), &config, &mut raw, &root, None).unwrap();
        let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).unwrap();
        assert!(xml.contains("<DisplayName>Project Name</DisplayName>"));
        assert!(xml.contains("<Description>Project description</Description>"));
        assert!(xml.contains("Name=\"dev.example.demo\""));
        std::fs::remove_dir_all(&root).unwrap();
        let mc = MsixMakeConfig {
            display_name: Some("Legacy Name".into()),
            identity_name: Some("dev.legacy.demo".into()),
            ..Default::default()
        };
        prepare_package(&mc, &config, &mut raw, &root, None).unwrap();
        let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).unwrap();
        assert!(xml.contains("<DisplayName>Legacy Name</DisplayName>"));
        assert!(xml.contains("Name=\"dev.legacy.demo\""));
    }

    const PROJECT_MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
  xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
  IgnorableNamespaces="uap rescap">
  <Identity Name="DazzLabs.DazzCal" Publisher="CN=Dazz Labs" Version="1.2.3.4" />
  <Properties>
    <DisplayName>DazzCal</DisplayName>
    <PublisherDisplayName>Dazz Labs</PublisherDisplayName>
    <Logo>Assets\StoreLogo.png</Logo>
  </Properties>
  <Resources>
    <Resource Language="x-generate"/>
  </Resources>
  <Applications>
    <Application Id="App" Executable="$targetnametoken$.exe" EntryPoint="$targetentrypoint$">
      <uap:VisualElements DisplayName="DazzCal" Description="Calendar" BackgroundColor="transparent" Square150x150Logo="Assets\Square150x150Logo.png" Square44x44Logo="Assets\Square44x44Logo.png">
        <uap:DefaultTile Wide310x150Logo="Assets\Wide310x150Logo.png" />
        <uap:SplashScreen Image="Assets\SplashScreen.png" />
      </uap:VisualElements>
    </Application>
  </Applications>
  <Capabilities>
    <rescap:Capability Name="runFullTrust" />
    <DeviceCapability Name="microphone" />
  </Capabilities>
</Package>
"#;

    #[test]
    fn project_manifest_supplies_identity_and_is_adapted_for_the_package() {
        let tmp = tempfile::tempdir().unwrap();
        let mut config = config(tmp.path(), "msix");
        config.app_name = "DazzCal".into();
        config.app_binary_name = "DazzCal".into();
        config.app_version = "1.2.3+4".into();
        config.build_output_dir = tmp.path().join("publish");
        write(
            &config.build_output_dir.join("DazzCal.exe"),
            super::super::common::tests::pe_image(0xAA64),
        );
        write(&config.build_output_dir.join("DazzCal.dll"), "lib");
        // The bundle ships only scale-qualified variants of two assets.
        let scaled = |size: u32| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                size,
                size,
                image::Rgba([0, 0, 255, 255]),
            ))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
            bytes.into_inner()
        };
        write(
            &config
                .build_output_dir
                .join("Assets/StoreLogo.scale-100.png"),
            scaled(50),
        );
        write(
            &config
                .build_output_dir
                .join("Assets/StoreLogo.scale-200.png"),
            scaled(100),
        );
        write(
            &config
                .build_output_dir
                .join("Assets/Square44x44Logo.targetsize-24_altform-unplated.png"),
            scaled(24),
        );
        let project = AppxManifest::parse(PROJECT_MANIFEST).unwrap();
        let root = tmp.path().join("stage");
        let mut raw = RawPackaging::new(
            tmp.path().join("msix"),
            ProjectSettings {
                app_id: Some("dev.example.ignored".into()),
                display_name: Some("Config Name".into()),
                ..Default::default()
            },
            &config,
            &root,
        )
        .unwrap();
        raw.variables
            .insert("MSIX_PUBLISHER".into(), "CN=Fastforge CI".into());
        prepare_package(
            &MsixMakeConfig::default(),
            &config,
            &mut raw,
            &root,
            Some(&project),
        )
        .unwrap();

        // Identity, version and display name come from the project manifest;
        // the publisher follows MSIX_PUBLISHER and the architecture the
        // executable.
        assert_eq!(raw.value("APP_ID").as_deref(), Some("DazzLabs.DazzCal"));
        assert_eq!(raw.value("PACKAGE_VERSION").as_deref(), Some("1.2.3.4"));
        assert_eq!(raw.value("APP_DISPLAY_NAME").as_deref(), Some("DazzCal"));
        assert_eq!(raw.value("PACKAGE_ARCH").as_deref(), Some("arm64"));
        assert_eq!(raw.value("EXECUTABLE_NAME").as_deref(), Some("DazzCal.exe"));
        let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).unwrap();
        assert!(xml.contains(
            r#"<Identity Name="DazzLabs.DazzCal" Publisher="CN=Fastforge CI" Version="1.2.3.4" ProcessorArchitecture="arm64"/>"#
        ), "{xml}");
        assert!(xml.contains(
            r#"<Application Id="App" Executable="DazzCal.exe" EntryPoint="Windows.FullTrustApplication">"#
        ));
        assert!(xml.contains(r#"<Resource Language="en-us"/>"#));
        assert!(xml.contains(r#"<DeviceCapability Name="microphone" />"#));
        assert!(root.join("DazzCal.dll").is_file());

        // Assets: the highest scale variant is copied, other referenced
        // assets are generated at their tile size, variants are kept.
        let assets = root.join("Assets");
        let size = |name: &str| {
            let image = image::open(assets.join(name)).unwrap();
            (image.width(), image.height())
        };
        assert_eq!(size("StoreLogo.png"), (100, 100));
        assert_eq!(size("Square44x44Logo.png"), (24, 24));
        assert_eq!(size("Wide310x150Logo.png"), (310, 150));
        assert_eq!(size("Square150x150Logo.png"), (150, 150));
        assert_eq!(size("SplashScreen.png"), (620, 300));
        assert!(assets.join("StoreLogo.scale-200.png").is_file());

        // Legacy settings still override the project manifest; a raw
        // manifest replaces it entirely.
        std::fs::remove_dir_all(&root).unwrap();
        let mc = MsixMakeConfig {
            msix_version: Some("9.0.0.0".into()),
            identity_name: Some("dev.legacy.demo".into()),
            ..Default::default()
        };
        prepare_package(&mc, &config, &mut raw, &root, Some(&project)).unwrap();
        let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).unwrap();
        assert!(
            xml.contains(r#"Name="dev.legacy.demo" Publisher="CN=Fastforge CI" Version="9.0.0.0""#),
            "{xml}"
        );
        std::fs::remove_dir_all(&root).unwrap();
        write(
            &tmp.path().join("msix/AppxManifest.xml"),
            "<Package><Identity Name=\"${APP_ID}\" Version=\"${PACKAGE_VERSION}\"/><Logo>Assets/Custom24x24.png</Logo></Package>",
        );
        prepare_package(
            &MsixMakeConfig::default(),
            &config,
            &mut raw,
            &root,
            Some(&project),
        )
        .unwrap();
        let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).unwrap();
        assert_eq!(
            xml,
            "<Package><Identity Name=\"DazzLabs.DazzCal\" Version=\"1.2.3.4\"/><Logo>Assets/Custom24x24.png</Logo></Package>"
        );
        assert_eq!(size("Custom24x24.png"), (24, 24));
    }

    #[test]
    fn referenced_assets_and_sizes() {
        let xml = r#"<Logo>Assets\StoreLogo.png</Logo><a x="Assets\Sub\Wide310x150Logo.png" y='Assets/StoreLogo.png' z="Assets\readme.txt"/>"#;
        assert_eq!(
            referenced_assets(xml),
            ["StoreLogo.png", "Sub/Wide310x150Logo.png"]
        );
        assert_eq!(asset_size("Wide310x150Logo.png"), (310, 150));
        assert_eq!(asset_size("LargeTile.png"), (310, 310));
        assert_eq!(asset_size("MyLogo-64x32.png"), (64, 32));
        assert_eq!(asset_size("Unknown.png"), (150, 150));
    }

    #[test]
    fn signing_options_preserve_quoted_paths_and_backslashes() {
        assert_eq!(
            split_signing_options(r#"/fd SHA256 /f "C:\My Certs\app.pfx" /p "pass word""#).unwrap(),
            [
                "/fd",
                "SHA256",
                "/f",
                r"C:\My Certs\app.pfx",
                "/p",
                "pass word"
            ]
        );
        assert!(split_signing_options("/f \"unclosed").is_err());
    }

    fn test_config() -> PackageConfig {
        PackageConfig {
            app_name: "hola_amigos".into(),
            app_binary_name: "hola_amigos".into(),
            app_version: "1.2.3+4".into(),
            build_mode: "release".into(),
            platform: Platform::Windows,
            flavor: None,
            channel: None,
            layout: None,
            artifact_name: None,
            package_format: "msix".into(),
            is_installer: false,
            build_output_dir: PathBuf::from("build/windows/x64/runner/Release"),
            build_output_files: vec![],
            output_dir: PathBuf::new(),
            packaging_root: None,
            environment: Default::default(),
        }
    }

    fn full_make_config() -> MsixMakeConfig {
        serde_yaml::from_str(
            r#"
display_name: Hola Amigos
publisher_display_name: ACME Corp
identity_name: com.acme.hola
msix_version: 2.0.1.0
logo_path: assets/logo.png
trim_logo: false
languages: "en-us, zh-cn"
capabilities: "internetClient,microphone"
file_extension: ".txt,.md"
protocol_activation: "holaamigos://"
add_execution_alias: hola
enable_at_startup: true
store: false
debug: "true"
architecture: arm64
certificate_path: C:\certs\cert.pfx
certificate_password: 1234
publisher: CN=ACME
signtool_options: /v /fd SHA256
sign_msix: true
install_certificate: false
"#,
        )
        .unwrap()
    }

    #[test]
    fn msix_version_derivation() {
        assert_eq!(msix_version_from("1.2.3+4"), "1.2.3.0");
        assert_eq!(msix_version_from("1.2.3"), "1.2.3.0");
        assert_eq!(msix_version_from("2.0.0-beta.1+7"), "2.0.0.0");
        assert_eq!(msix_version_from("1.2"), "1.2.0.0");
    }

    #[test]
    fn architecture_detection() {
        assert_eq!(
            detect_architecture(Path::new("build/windows/arm64/runner/Release")),
            "arm64"
        );
        assert_eq!(
            detect_architecture(Path::new("build/windows/x64/runner/Release")),
            "x64"
        );
        assert_eq!(
            detect_architecture(Path::new("build/windows/runner")),
            "x64"
        );
    }

    #[test]
    fn natural_yaml_scalars_are_accepted() {
        let mc = full_make_config();
        assert_eq!(mc.enable_at_startup.as_deref(), Some("true"));
        assert_eq!(mc.trim_logo.as_deref(), Some("false"));
        assert_eq!(mc.certificate_password.as_deref(), Some("1234"));
        assert_eq!(mc.msix_version.as_deref(), Some("2.0.1.0"));
    }

    #[test]
    fn execution_alias_resolution() {
        let alias = |yaml: &str| {
            serde_yaml::from_str::<MsixMakeConfig>(yaml)
                .unwrap()
                .resolved_execution_alias("hola_amigos")
        };
        assert_eq!(
            alias("add_execution_alias: true"),
            Some("holaamigos".into())
        );
        assert_eq!(alias("add_execution_alias: false"), None);
        assert_eq!(alias("add_execution_alias: hola"), Some("hola".into()));
        assert_eq!(
            alias("execution_alias: hi\nadd_execution_alias: true"),
            Some("hi".into())
        );
        assert_eq!(alias("{}"), None);
    }

    #[test]
    fn pubspec_detection_and_merge() {
        let pubspec: serde_yaml::Value = serde_yaml::from_str(
            r#"
name: hola_amigos
description: A friendly app
dev_dependencies:
  msix: ^3.16.6
msix_config:
  display_name: From Pubspec
  publisher: CN=Pubspec
  store: true
"#,
        )
        .unwrap();
        let info = PubspecMsix::from_value(&pubspec);
        let make_config: MsixMakeConfig =
            serde_yaml::from_str("display_name: From MakeConfig\n").unwrap();
        let merged = make_config.or(info.msix_config);
        assert_eq!(merged.display_name.as_deref(), Some("From MakeConfig"));
        assert_eq!(merged.publisher.as_deref(), Some("CN=Pubspec"));
        assert_eq!(merged.store.as_deref(), Some("true"));
    }

    #[test]
    fn manifest_with_full_config() {
        let manifest = MsixManifest::resolve(
            &full_make_config(),
            &test_config(),
            "CN=ACME".into(),
            Some("Desc".into()),
            "hola_amigos.exe".into(),
        )
        .render()
        .unwrap();
        assert!(manifest.contains(
            r#"<Identity Name="com.acme.hola" Publisher="CN=ACME" Version="2.0.1.0" ProcessorArchitecture="arm64"/>"#
        ));
        assert!(manifest.contains("<DisplayName>Hola Amigos</DisplayName>"));
        assert!(manifest.contains("<PublisherDisplayName>ACME Corp</PublisherDisplayName>"));
        assert!(manifest.contains("<Description>Desc</Description>"));
        assert!(manifest.contains(r#"<Resource Language="en-us"/>"#));
        assert!(manifest.contains(r#"<Resource Language="zh-cn"/>"#));
        assert!(manifest.contains(r#"<Capability Name="internetClient"/>"#));
        assert!(manifest.contains(r#"<DeviceCapability Name="microphone"/>"#));
        assert!(manifest.contains(r#"<rescap:Capability Name="runFullTrust"/>"#));
        assert!(manifest.contains("<uap:FileType>.txt</uap:FileType>"));
        assert!(manifest.contains("<uap:FileType>.md</uap:FileType>"));
        assert!(manifest.contains(r#"<uap:Protocol Name="holaamigos"/>"#));
        assert!(manifest.contains(r#"<desktop:ExecutionAlias Alias="hola.exe"/>"#));
        assert!(manifest.contains("windows.startupTask"));
        assert!(manifest.contains(r#"Executable="hola_amigos.exe""#));
    }

    #[test]
    fn manifest_defaults_follow_msix_package() {
        let manifest = MsixManifest::resolve(
            &MsixMakeConfig::default(),
            &test_config(),
            "CN=Publisher".into(),
            None,
            "hola_amigos.exe".into(),
        );
        assert_eq!(manifest.display_name, "holaamigos");
        assert_eq!(manifest.identity_name, "com.flutter.holaamigos");
        assert_eq!(manifest.publisher_display_name, "com.flutter.holaamigos");
        assert_eq!(manifest.version, "1.2.3.0");
        assert_eq!(manifest.architecture, "x64");
        assert_eq!(manifest.description, "hola_amigos");
        let xml = manifest.render().unwrap();
        assert!(xml.contains(r#"<Resource Language="en-us"/>"#));
        assert!(!xml.contains("<Extensions>"));
    }

    #[test]
    fn manifest_only_references_written_assets() {
        let xml = MsixManifest::resolve(
            &MsixMakeConfig::default(),
            &test_config(),
            "CN=Publisher".into(),
            None,
            "a.exe".into(),
        )
        .render()
        .unwrap();
        let mut rest = xml.as_str();
        let mut referenced = Vec::new();
        while let Some(pos) = rest.find("Assets\\") {
            let tail = &rest[pos + "Assets\\".len()..];
            let end = tail.find(['"', '<']).unwrap();
            referenced.push(tail[..end].to_string());
            rest = &tail[end..];
        }
        assert!(!referenced.is_empty());
        for asset in referenced {
            assert!(LOGO_ASSETS.contains(&asset.as_str()), "{asset}");
        }
    }

    #[test]
    fn placeholder_png_is_valid() {
        let png = solid_png(4, [1, 2, 3, 255]);
        assert!(png.starts_with(PNG_SIGNATURE));
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 4);
        // IHDR CRC
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&png[12..29]);
        assert_eq!(png[29..33], hasher.finalize().to_be_bytes());
        // IDAT decompresses to 4 rows of (1 + 4 * 4) bytes.
        let idat_len = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
        assert_eq!(&png[37..41], b"IDAT");
        let mut decoder = flate2::read::ZlibDecoder::new(&png[41..41 + idat_len]);
        let mut raw = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut raw).unwrap();
        assert_eq!(raw.len(), 4 * 17);
        assert!(png.ends_with(&[0xAE, 0x42, 0x60, 0x82])); // IEND CRC
    }

    #[test]
    fn extracts_largest_png_from_ico() {
        let small = solid_png(16, [0, 0, 0, 255]);
        let large = solid_png(32, [255, 0, 0, 255]);
        let bmp = vec![0u8; 40];
        let mut ico = vec![0, 0, 1, 0, 3, 0];
        let header_len = 6 + 3 * 16;
        let mut offset = header_len;
        let mut body = Vec::new();
        for (width, data) in [(16u8, &small), (0u8, &bmp), (32u8, &large)] {
            ico.extend_from_slice(&[width, width, 0, 0, 1, 0, 32, 0]);
            ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
            ico.extend_from_slice(&(offset as u32).to_le_bytes());
            offset += data.len();
            body.extend_from_slice(data);
        }
        ico.extend_from_slice(&body);
        assert_eq!(png_from_ico(&ico), Some(large));
        assert_eq!(png_from_ico(b"not an icon"), None);
    }

    #[test]
    fn logo_resolution_fallbacks() {
        let tmp = tempfile::tempdir().unwrap();
        let err = resolve_logo(Some("/nonexistent/logo.png"), tmp.path()).unwrap_err();
        assert!(err.to_string().contains("Logo file not found"));

        let logo = tmp.path().join("logo.png");
        std::fs::write(&logo, b"png-bytes").unwrap();
        assert_eq!(
            resolve_logo(Some(&logo.display().to_string()), tmp.path()).unwrap(),
            b"png-bytes"
        );
        // No logo and no runner icon: placeholder PNG.
        let placeholder = resolve_logo(None, &tmp.path().join("missing.ico")).unwrap();
        assert!(placeholder.starts_with(PNG_SIGNATURE));
    }

    #[test]
    fn executable_detection() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(find_executable(tmp.path(), "hola"), "hola.exe");
        std::fs::write(tmp.path().join("runner.exe"), b"").unwrap();
        assert_eq!(find_executable(tmp.path(), "hola"), "runner.exe");
        std::fs::write(tmp.path().join("hola.exe"), b"").unwrap();
        assert_eq!(find_executable(tmp.path(), "hola"), "hola.exe");
    }

    #[test]
    fn sdk_tool_resolution_prefers_path_over_windows_kits() {
        let tmp = tempfile::tempdir().unwrap();
        let path_dir = tmp.path().join("custom-path");
        let path_makeappx = path_dir.join("makeappx.exe");
        write(&path_makeappx, b"");

        let kits_root = tmp.path().join("Windows Kits/10");
        write(&kits_root.join("bin/10.0.26100.0/x64/makeappx.exe"), b"");
        let kits_signtool = kits_root.join("bin/10.0.26100.0/x64/signtool.exe");
        write(&kits_signtool, b"");

        let path_env = std::env::join_paths([&path_dir]).unwrap();
        assert_eq!(
            resolve_windows_sdk_tool_with(
                "makeappx",
                Some(path_env.as_os_str()),
                std::slice::from_ref(&kits_root),
                "x86_64"
            ),
            path_makeappx
        );
        // Tool not in PATH falls through to Windows Kits.
        assert_eq!(
            resolve_windows_sdk_tool_with(
                "signtool",
                Some(path_env.as_os_str()),
                std::slice::from_ref(&kits_root),
                "x86_64"
            ),
            kits_signtool
        );
    }

    #[test]
    fn sdk_tool_resolution_picks_highest_version_numerically() {
        let tmp = tempfile::tempdir().unwrap();
        let kits_root = tmp.path().join("Windows Kits/10");
        write(&kits_root.join("bin/10.0.9999.0/x64/makeappx.exe"), b"");
        write(&kits_root.join("bin/10.0.19041.0/x64/makeappx.exe"), b"");
        let newest = kits_root.join("bin/10.0.26100.0/x64/makeappx.exe");
        write(&newest, b"");
        write(&kits_root.join("bin/non-version/x64/makeappx.exe"), b"");
        write(&kits_root.join("bin/README.txt"), b"");

        assert_eq!(
            resolve_windows_sdk_tool_with(
                "makeappx",
                None,
                std::slice::from_ref(&kits_root),
                "x86_64"
            ),
            newest
        );
    }

    #[test]
    fn sdk_tool_resolution_prefers_host_arch_and_falls_back() {
        let tmp = tempfile::tempdir().unwrap();
        let kits_root = tmp.path().join("Windows Kits/10");
        let arm64 = kits_root.join("bin/10.0.26100.0/arm64/signtool.exe");
        let x64 = kits_root.join("bin/10.0.26100.0/x64/signtool.exe");
        let x86 = kits_root.join("bin/10.0.26100.0/x86/signtool.exe");
        write(&arm64, b"");
        write(&x64, b"");
        write(&x86, b"");

        assert_eq!(
            resolve_windows_sdk_tool_with(
                "signtool",
                None,
                std::slice::from_ref(&kits_root),
                "x86_64"
            ),
            x64
        );
        assert_eq!(
            resolve_windows_sdk_tool_with(
                "signtool",
                None,
                std::slice::from_ref(&kits_root),
                "aarch64"
            ),
            arm64
        );
        assert_eq!(
            resolve_windows_sdk_tool_with(
                "signtool",
                None,
                std::slice::from_ref(&kits_root),
                "x86"
            ),
            x86
        );

        // Removing preferred host arch falls back to remaining available arches.
        std::fs::remove_file(&arm64).unwrap();
        assert_eq!(
            resolve_windows_sdk_tool_with(
                "signtool",
                None,
                std::slice::from_ref(&kits_root),
                "aarch64"
            ),
            x64
        );
        std::fs::remove_file(&x64).unwrap();
        assert_eq!(
            resolve_windows_sdk_tool_with(
                "signtool",
                None,
                std::slice::from_ref(&kits_root),
                "x86_64"
            ),
            x86
        );
    }

    #[test]
    fn windows_kits_roots_honors_program_files_env_and_default() {
        let default = Path::new(r"C:\Program Files (x86)")
            .join("Windows Kits")
            .join("10");
        assert_eq!(windows_kits_roots_from(None, None), vec![default.clone()]);
        assert_eq!(
            windows_kits_roots_from(Some(OsStr::new("")), Some(OsStr::new(""))),
            vec![default.clone()]
        );
        assert_eq!(
            windows_kits_roots_from(Some(OsStr::new(r"D:\PF86")), Some(OsStr::new(r"D:\PF"))),
            vec![
                Path::new(r"D:\PF86").join("Windows Kits").join("10"),
                Path::new(r"D:\PF").join("Windows Kits").join("10"),
                default.clone(),
            ]
        );
        // Deduplicates when ProgramFiles(x86) already matches the default.
        assert_eq!(
            windows_kits_roots_from(Some(OsStr::new(r"C:\Program Files (x86)")), None),
            vec![default]
        );
    }

    #[test]
    fn sdk_tool_resolution_falls_back_across_versions_roots_legacy_and_bare_name() {
        let tmp = tempfile::tempdir().unwrap();
        let primary = tmp.path().join("Program Files (x86)/Windows Kits/10");
        let secondary = tmp.path().join("Program Files/Windows Kits/10");

        // Newest version lacks makeappx.exe, so an older version in the same root wins.
        write(&primary.join("bin/10.0.26100.0/x64/signtool.exe"), b"");
        let older_makeappx = primary.join("bin/10.0.19041.0/x64/makeappx.exe");
        write(&older_makeappx, b"");
        assert_eq!(
            resolve_windows_sdk_tool_with(
                "makeappx",
                None,
                &[primary.clone(), secondary.clone()],
                "x86_64"
            ),
            older_makeappx
        );

        // Removing it from primary falls back to legacy unversioned layout in secondary.
        std::fs::remove_file(&older_makeappx).unwrap();
        let legacy_makeappx = secondary.join("bin/x64/makeappx.exe");
        write(&legacy_makeappx, b"");
        assert_eq!(
            resolve_windows_sdk_tool_with(
                "makeappx",
                None,
                &[primary.clone(), secondary.clone()],
                "x86_64"
            ),
            legacy_makeappx
        );

        // Missing everywhere falls back to the bare tool name.
        assert_eq!(
            resolve_windows_sdk_tool_with("missingtool", None, &[primary, secondary], "x86_64"),
            PathBuf::from("missingtool")
        );
    }

    #[test]
    fn extract_signtool_pfx_parses_quoted_paths_and_passwords() {
        assert_eq!(
            extract_signtool_pfx(r#"/fd SHA256 /F "C:\my certs\dev.pfx" /P "s3cr3t pass""#)
                .unwrap(),
            Some((
                r"C:\my certs\dev.pfx".to_string(),
                Some("s3cr3t pass".to_string()),
            ))
        );
        assert_eq!(
            extract_signtool_pfx("-f cert.pfx").unwrap(),
            Some(("cert.pfx".to_string(), None))
        );
        assert_eq!(
            extract_signtool_pfx("/fd SHA256 /sha1 deadbeef").unwrap(),
            None
        );
    }

    #[test]
    fn resolve_signing_pfx_skips_store_and_unsigned_and_respects_precedence() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = config(tmp.path(), "msix");
        let root = tmp.path().join("stage");
        let raw = RawPackaging::new(
            tmp.path().join("packaging/msix"),
            ProjectSettings::default(),
            &cfg,
            &root,
        )
        .unwrap();

        let store_mc = MsixMakeConfig {
            store: Some("true".into()),
            certificate_path: Some("cert.pfx".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_signing_pfx(None, &store_mc, &cfg, &raw).unwrap(),
            None
        );

        let unsigned_mc = MsixMakeConfig {
            sign_msix: Some("false".into()),
            certificate_path: Some("cert.pfx".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_signing_pfx(None, &unsigned_mc, &cfg, &raw).unwrap(),
            None
        );

        let mc = MsixMakeConfig {
            certificate_path: Some("from-yaml.pfx".into()),
            certificate_password: Some("yaml-pwd".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_signing_pfx(None, &mc, &cfg, &raw).unwrap(),
            Some(("from-yaml.pfx".into(), Some("yaml-pwd".into())))
        );

        cfg.environment
            .insert("MSIX_CERTIFICATE_PATH".into(), "from-env.pfx".into());
        assert_eq!(
            resolve_signing_pfx(None, &mc, &cfg, &raw).unwrap(),
            Some(("from-env.pfx".into(), Some("yaml-pwd".into())))
        );

        let packager = WindowsMsixPackager {
            certificate_path: Some("from-packager.pfx".into()),
            certificate_password: Some("packager-pwd".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_signing_pfx(Some(&packager), &mc, &cfg, &raw).unwrap(),
            Some(("from-packager.pfx".into(), Some("packager-pwd".into())))
        );
    }

    #[test]
    fn resolve_publisher_falls_back_to_pfx_subject_then_default() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = config(tmp.path(), "msix");
        let root = tmp.path().join("stage");
        let raw = RawPackaging::new(
            tmp.path().join("packaging/msix"),
            ProjectSettings::default(),
            &cfg,
            &root,
        )
        .unwrap();

        // Explicit make_config publisher wins over certificate Subject.
        let explicit_mc = MsixMakeConfig {
            publisher: Some("CN=Explicit".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_publisher_with(&raw, &cfg, &explicit_mc, || Some("CN=FromPfx".into())),
            "CN=Explicit"
        );

        // Blank or omitted publisher uses the PFX certificate Subject.
        let blank_mc = MsixMakeConfig {
            publisher: Some("   ".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_publisher_with(&raw, &cfg, &blank_mc, || {
                Some("CN=My Company, O=My Company, C=CN".into())
            }),
            "CN=My Company, O=My Company, C=CN"
        );

        // Without any publisher or PFX Subject, fall back to CN=Publisher.
        assert_eq!(
            resolve_publisher_with(&raw, &cfg, &MsixMakeConfig::default(), || None),
            "CN=Publisher"
        );
    }

    #[test]
    fn annotate_signtool_error_adds_hint_for_0x8007000b_only() {
        let mismatch = PackageError::CommandFailed {
            command: "signtool.exe".into(),
            stderr: "Error information: \"Error: SignerSign() failed.\" (-2147024885/0x8007000b)"
                .into(),
        };
        let annotated = annotate_signtool_error(
            mismatch,
            Some("CN=Publisher"),
            Some("CN=Acme Corp, O=Acme Corp, C=US"),
        );
        let msg = annotated.to_string();
        assert!(msg.contains("0x8007000b"), "{msg}");
        assert!(msg.contains("CN=Publisher"), "{msg}");
        assert!(msg.contains("CN=Acme Corp, O=Acme Corp, C=US"), "{msg}");
        assert!(msg.contains("store: true"), "{msg}");

        let other = PackageError::CommandFailed {
            command: "signtool.exe".into(),
            stderr: "SignTool Error: File not found".into(),
        };
        let unchanged = annotate_signtool_error(other, Some("CN=Publisher"), None);
        assert!(!unchanged.to_string().contains("Hint:"));
    }
}
