//! Shared desktop staging and macOS `.app` bundle assembly for builders that
//! compile standalone native binaries (such as `CargoAppBuilder` and
//! `GoAppBuilder`).
//!
//! - **macOS**: assembles `<DisplayName>.app` (`Contents/MacOS/<bin>`,
//!   `Contents/Info.plist`, optional `Contents/Resources/AppIcon.icns`,
//!   resources, and optional `codesign`).
//! - **Windows / Linux**: copies `<bin>[.exe]` and optional `resources` into a
//!   clean staging directory.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use fastforge_core::{
    BuildConfig, BuildError, Platform, ProjectSettings, Variables, render_variables,
};
use serde_json::Value;

use crate::builder::xcode::helpers::{extract_optional_str, run};

/// Metadata of a standalone desktop application needed for staging and
/// downstream `PackageConfig` construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopAppMeta {
    pub app_name: String,
    pub binary_name: String,
    pub version: String,
}

/// Whether `platform` is a desktop platform that can be built natively on this
/// host.
pub fn is_desktop_supported_on_current_platform(platform: Platform) -> bool {
    matches!(
        (platform, Platform::current()),
        (Platform::MacOS, Some(Platform::MacOS))
            | (Platform::Windows, Some(Platform::Windows))
            | (Platform::Linux, Some(Platform::Linux))
    )
}

/// Normalizes an architecture string (e.g. a Rust target triple, Go `GOARCH`,
/// or `std::env::consts::ARCH`) to `arm64` or `x64`.
pub fn normalized_architecture(hint: Option<&str>) -> &'static str {
    if let Some(raw) = hint {
        let lower = raw.to_ascii_lowercase();
        if lower == "arm64"
            || lower == "aarch64"
            || lower.starts_with("aarch64-")
            || lower.starts_with("arm64-")
        {
            return "arm64";
        }
        if lower == "amd64"
            || lower == "x64"
            || lower == "x86_64"
            || lower.starts_with("x86_64-")
            || lower.starts_with("amd64-")
        {
            return "x64";
        }
    }
    if std::env::consts::ARCH == "aarch64" {
        "arm64"
    } else {
        "x64"
    }
}

/// Parses an optional boolean flag from `config.arguments`.
pub fn bool_flag(config: &BuildConfig, key: &str, default: bool) -> Result<bool, BuildError> {
    match config.arguments.get(key) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::Null) => Ok(true),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("true") => Ok(true),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("false") => Ok(false),
        Some(other) => Err(BuildError::InvalidArgument(format!(
            "`{key}` must be true or false, got {other}"
        ))),
    }
}

/// Stages a compiled desktop binary into `staging_dir` for `platform`:
/// - On macOS, assembles `<DisplayName>.app` and returns `vec![app_bundle]`.
/// - On Windows/Linux, copies `<bin>[.exe]` and configured `resources` into
///   `staging_dir` and returns an empty `Vec` (directory-style output).
pub fn stage_desktop_binary(
    platform: Platform,
    meta: &DesktopAppMeta,
    binary_path: &Path,
    staging_dir: &Path,
    config: &BuildConfig,
    settings: &ProjectSettings,
    environment: Option<&HashMap<String, String>>,
) -> Result<Vec<PathBuf>, BuildError> {
    if staging_dir.exists() {
        std::fs::remove_dir_all(staging_dir).map_err(|e| {
            BuildError::Io(format!(
                "Failed to clean staging directory {}: {e}",
                staging_dir.display()
            ))
        })?;
    }
    std::fs::create_dir_all(staging_dir).map_err(|e| {
        BuildError::Io(format!(
            "Failed to create staging directory {}: {e}",
            staging_dir.display()
        ))
    })?;

    let resources = extract_resources(config)?;

    match platform {
        Platform::MacOS => {
            let app_bundle = assemble_macos_app_bundle(
                meta,
                binary_path,
                staging_dir,
                config,
                settings,
                &resources,
                environment,
            )?;
            Ok(vec![app_bundle])
        }
        Platform::Windows | Platform::Linux => {
            let dest_name = if platform == Platform::Windows {
                format!("{}.exe", meta.binary_name)
            } else {
                meta.binary_name.clone()
            };
            let dest = staging_dir.join(dest_name);
            std::fs::copy(binary_path, &dest).map_err(|e| {
                BuildError::Io(format!(
                    "Failed to copy {} to {}: {e}",
                    binary_path.display(),
                    dest.display()
                ))
            })?;
            ensure_executable(&dest)?;
            copy_resources(&resources, staging_dir)?;
            Ok(Vec::new())
        }
        _ => Err(BuildError::UnsupportedPlatform(
            platform.as_str().to_string(),
        )),
    }
}

/// Assembles a standard macOS `.app` bundle inside `staging_dir` so
/// `MacOSDmgPackager`, `MacOSPkgPackager`, and `MacOSZipPackager` can package
/// it directly.
#[allow(clippy::too_many_arguments)]
fn assemble_macos_app_bundle(
    meta: &DesktopAppMeta,
    binary_path: &Path,
    staging_dir: &Path,
    config: &BuildConfig,
    settings: &ProjectSettings,
    resources: &[PathBuf],
    environment: Option<&HashMap<String, String>>,
) -> Result<PathBuf, BuildError> {
    let display_name = settings
        .display_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&meta.app_name);
    let app_bundle = staging_dir.join(format!("{display_name}.app"));
    let contents_dir = app_bundle.join("Contents");
    let macos_dir = contents_dir.join("MacOS");
    let resources_dir = contents_dir.join("Resources");

    std::fs::create_dir_all(&macos_dir)
        .map_err(|e| BuildError::Io(format!("Failed to create {}: {e}", macos_dir.display())))?;
    std::fs::create_dir_all(&resources_dir).map_err(|e| {
        BuildError::Io(format!("Failed to create {}: {e}", resources_dir.display()))
    })?;

    let dest_bin = macos_dir.join(&meta.binary_name);
    std::fs::copy(binary_path, &dest_bin).map_err(|e| {
        BuildError::Io(format!(
            "Failed to copy {} to {}: {e}",
            binary_path.display(),
            dest_bin.display()
        ))
    })?;
    ensure_executable(&dest_bin)?;

    copy_resources(resources, &resources_dir)?;

    let icon_file = install_macos_icon(settings.icon.as_deref(), &resources_dir)?;

    let plist_content =
        render_macos_info_plist(meta, display_name, config, settings, icon_file.as_deref())?;
    std::fs::write(contents_dir.join("Info.plist"), plist_content)
        .map_err(|e| BuildError::Io(format!("Failed to write Info.plist: {e}")))?;

    let sign_identity = extract_optional_str(config, "sign-identity")
        .map(ToOwned::to_owned)
        .or_else(|| {
            environment
                .and_then(|env| env.get("CODESIGN_IDENTITY"))
                .cloned()
        })
        .or_else(|| std::env::var("CODESIGN_IDENTITY").ok())
        .filter(|s| !s.trim().is_empty());

    if let Some(identity) = sign_identity {
        let mut cmd = Command::new("codesign");
        cmd.args([
            "--force",
            "--deep",
            "--options",
            "runtime",
            "--timestamp",
            "--sign",
            &identity,
        ])
        .arg(&app_bundle);
        run(&mut cmd)?;
    }

    Ok(app_bundle)
}

fn install_macos_icon(
    icon: Option<&str>,
    resources_dir: &Path,
) -> Result<Option<String>, BuildError> {
    let Some(icon_str) = icon.filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    let icon_path = Path::new(icon_str);
    if !icon_path.is_file() {
        return Err(BuildError::ArtifactNotFound(format!(
            "Configured project.icon not found: {}",
            icon_path.display()
        )));
    }

    let ext = icon_path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let dest = resources_dir.join("AppIcon.icns");

    match ext.as_deref() {
        Some("icns") => {
            std::fs::copy(icon_path, &dest)
                .map_err(|e| BuildError::Io(format!("Failed to copy icon: {e}")))?;
            Ok(Some("AppIcon".to_string()))
        }
        Some("png") => {
            convert_png_to_icns(icon_path, &dest)?;
            Ok(Some("AppIcon".to_string()))
        }
        _ => Ok(None),
    }
}

/// Converts a PNG image into a macOS `.icns` file using `sips` and `iconutil`.
fn convert_png_to_icns(png_path: &Path, dest_icns: &Path) -> Result<(), BuildError> {
    let iconset_dir = dest_icns.with_extension("iconset");
    if iconset_dir.exists() {
        std::fs::remove_dir_all(&iconset_dir).ok();
    }
    std::fs::create_dir_all(&iconset_dir)
        .map_err(|e| BuildError::Io(format!("Failed to create iconset dir: {e}")))?;

    const SIZES: [(&str, u32); 10] = [
        ("icon_16x16.png", 16),
        ("icon_16x16@2x.png", 32),
        ("icon_32x32.png", 32),
        ("icon_32x32@2x.png", 64),
        ("icon_128x128.png", 128),
        ("icon_128x128@2x.png", 256),
        ("icon_256x256.png", 256),
        ("icon_256x256@2x.png", 512),
        ("icon_512x512.png", 512),
        ("icon_512x512@2x.png", 1024),
    ];

    let result = (|| {
        for (name, size) in SIZES {
            let out_png = iconset_dir.join(name);
            let status = Command::new("sips")
                .args(["-z", &size.to_string(), &size.to_string()])
                .arg(png_path)
                .args(["--out"])
                .arg(&out_png)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map_err(|e| BuildError::Io(format!("sips: {e}")))?;
            if !status.success() {
                return Err(BuildError::CommandFailed(format!(
                    "sips failed while resizing {} to {size}x{size}",
                    png_path.display()
                )));
            }
        }

        let out = Command::new("iconutil")
            .args(["-c", "icns"])
            .arg(&iconset_dir)
            .arg("-o")
            .arg(dest_icns)
            .output()
            .map_err(|e| BuildError::Io(format!("iconutil: {e}")))?;
        if !out.status.success() {
            return Err(BuildError::CommandFailed(format!(
                "iconutil failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(())
    })();

    std::fs::remove_dir_all(&iconset_dir).ok();
    result
}

fn render_macos_info_plist(
    meta: &DesktopAppMeta,
    display_name: &str,
    config: &BuildConfig,
    settings: &ProjectSettings,
    icon_file: Option<&str>,
) -> Result<String, BuildError> {
    let app_id = settings
        .app_id
        .clone()
        .unwrap_or_else(|| default_bundle_identifier(&meta.app_name));
    let min_os = extract_optional_str(config, "minimum-system-version").unwrap_or("11.0");
    let mut version_parts = meta.version.splitn(2, '+');
    let build_name = version_parts.next().unwrap_or(&meta.version);
    let build_number = version_parts.next().unwrap_or(build_name);

    let custom_template = extract_optional_str(config, "info-plist")
        .map(PathBuf::from)
        .or_else(|| {
            let candidate = PathBuf::from(".fastforge/packaging/macos/Info.plist");
            candidate.is_file().then_some(candidate)
        });

    if let Some(template_path) = custom_template {
        let raw = std::fs::read_to_string(&template_path).map_err(|e| {
            BuildError::Io(format!("Failed to read {}: {e}", template_path.display()))
        })?;
        let mut vars = Variables::new();
        vars.insert("APP_NAME".into(), meta.app_name.clone());
        vars.insert("APP_BINARY_NAME".into(), meta.binary_name.clone());
        vars.insert("APP_DISPLAY_NAME".into(), display_name.to_string());
        vars.insert("APP_ID".into(), app_id);
        vars.insert("APP_VERSION".into(), meta.version.clone());
        vars.insert("BUILD_NAME".into(), build_name.to_string());
        vars.insert("BUILD_NUMBER".into(), build_number.to_string());
        return Ok(render_variables(&raw, &vars));
    }

    let mut entries = vec![
        ("CFBundleDevelopmentRegion", "en".to_string()),
        ("CFBundleDisplayName", display_name.to_string()),
        ("CFBundleExecutable", meta.binary_name.clone()),
        ("CFBundleIdentifier", app_id),
        ("CFBundleInfoDictionaryVersion", "6.0".to_string()),
        ("CFBundleName", display_name.to_string()),
        ("CFBundlePackageType", "APPL".to_string()),
        ("CFBundleShortVersionString", build_name.to_string()),
        ("CFBundleVersion", build_number.to_string()),
        ("LSMinimumSystemVersion", min_os.to_string()),
    ];
    if let Some(icon) = icon_file {
        entries.push(("CFBundleIconFile", icon.to_string()));
    }

    let mut plist = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n",
    );
    for (key, value) in entries {
        plist.push_str(&format!(
            "    <key>{}</key>\n    <string>{}</string>\n",
            xml_escape(key),
            xml_escape(&value)
        ));
    }
    plist.push_str(
        "    <key>NSHighResolutionCapable</key>\n    <true/>\n\
         </dict>\n\
         </plist>\n",
    );
    Ok(plist)
}

fn default_bundle_identifier(app_name: &str) -> String {
    let sanitized: String = app_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = sanitized.trim_matches('-');
    let slug = if trimmed.is_empty() { "app" } else { trimmed };
    format!("com.example.{slug}")
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn extract_resources(config: &BuildConfig) -> Result<Vec<PathBuf>, BuildError> {
    match config.arguments.get("resources") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str().map(PathBuf::from).ok_or_else(|| {
                    BuildError::InvalidArgument(format!(
                        "`resources` entries must be path strings, got {item}"
                    ))
                })
            })
            .collect(),
        Some(other) => Err(BuildError::InvalidArgument(format!(
            "`resources` must be an array of paths, got {other}"
        ))),
    }
}

fn copy_resources(resources: &[PathBuf], dest_root: &Path) -> Result<(), BuildError> {
    for src in resources {
        if !src.exists() {
            return Err(BuildError::ArtifactNotFound(format!(
                "Configured resource not found: {}",
                src.display()
            )));
        }
        let name = src.file_name().ok_or_else(|| {
            BuildError::InvalidArgument(format!(
                "Resource path has no file name: {}",
                src.display()
            ))
        })?;
        let dest = dest_root.join(name);
        if src.is_dir() {
            copy_dir_recursive(src, &dest)?;
        } else {
            std::fs::copy(src, &dest).map_err(|e| {
                BuildError::Io(format!(
                    "Failed to copy resource {} to {}: {e}",
                    src.display(),
                    dest.display()
                ))
            })?;
        }
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dest: &Path) -> Result<(), BuildError> {
    std::fs::create_dir_all(dest)
        .map_err(|e| BuildError::Io(format!("Failed to create {}: {e}", dest.display())))?;
    for entry in std::fs::read_dir(src)
        .map_err(|e| BuildError::Io(format!("Failed to read {}: {e}", src.display())))?
    {
        let entry = entry.map_err(|e| BuildError::Io(e.to_string()))?;
        let src_path = entry.path();
        let dest_path = dest.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dest_path)?;
        } else {
            std::fs::copy(&src_path, &dest_path).map_err(|e| {
                BuildError::Io(format!(
                    "Failed to copy {} to {}: {e}",
                    src_path.display(),
                    dest_path.display()
                ))
            })?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn ensure_executable(path: &Path) -> Result<(), BuildError> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path)
        .map_err(|e| BuildError::Io(format!("metadata {}: {e}", path.display())))?
        .permissions();
    perms.set_mode(perms.mode() | 0o755);
    std::fs::set_permissions(path, perms)
        .map_err(|e| BuildError::Io(format!("chmod {}: {e}", path.display())))
}

#[cfg(not(unix))]
fn ensure_executable(_path: &Path) -> Result<(), BuildError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, json};

    fn sample_meta() -> DesktopAppMeta {
        DesktopAppMeta {
            app_name: "gpui-notes".into(),
            binary_name: "gpui-notes".into(),
            version: "0.3.1".into(),
        }
    }

    #[test]
    fn assembles_macos_app_bundle_and_info_plist() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("gpui-notes");
        std::fs::write(&bin, b"#!/bin/sh\necho hi\n").unwrap();
        let res_file = tmp.path().join("theme.json");
        std::fs::write(&res_file, b"{}").unwrap();
        let staging = tmp.path().join("staging");

        let mut args = Map::new();
        args.insert(
            "resources".into(),
            json!([res_file.to_string_lossy().to_string()]),
        );
        let config = BuildConfig::new(args);
        let settings = ProjectSettings {
            display_name: Some("GPUI Notes".into()),
            app_id: Some("dev.fastforge.gpui-notes".into()),
            ..Default::default()
        };

        let files = stage_desktop_binary(
            Platform::MacOS,
            &sample_meta(),
            &bin,
            &staging,
            &config,
            &settings,
            None,
        )
        .unwrap();

        let app = staging.join("GPUI Notes.app");
        assert_eq!(files, vec![app.clone()]);
        assert!(app.join("Contents/MacOS/gpui-notes").is_file());
        assert!(app.join("Contents/Resources/theme.json").is_file());

        let plist = std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
        assert!(plist.contains("<string>gpui-notes</string>"));
        assert!(plist.contains("<string>dev.fastforge.gpui-notes</string>"));
        assert!(plist.contains("<string>GPUI Notes</string>"));
        assert!(plist.contains("<string>0.3.1</string>"));
        assert!(plist.contains("<key>NSHighResolutionCapable</key>"));
    }

    #[test]
    fn stages_windows_and_linux_binaries_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("gpui-notes.exe");
        std::fs::write(&bin, b"MZ").unwrap();
        let staging = tmp.path().join("win-stage");
        let config = BuildConfig::new(Map::new());
        let settings = ProjectSettings::default();

        let files = stage_desktop_binary(
            Platform::Windows,
            &sample_meta(),
            &bin,
            &staging,
            &config,
            &settings,
            None,
        )
        .unwrap();
        assert!(files.is_empty());
        assert!(staging.join("gpui-notes.exe").is_file());
    }

    #[test]
    fn normalizes_common_architecture_hints() {
        assert_eq!(
            normalized_architecture(Some("aarch64-apple-darwin")),
            "arm64"
        );
        assert_eq!(normalized_architecture(Some("arm64")), "arm64");
        assert_eq!(normalized_architecture(Some("amd64")), "x64");
        assert_eq!(
            normalized_architecture(Some("x86_64-pc-windows-msvc")),
            "x64"
        );
    }
}
