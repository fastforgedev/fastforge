//! Native Cargo / Rust desktop applications (including GPUI, iced, slint,
//! egui, etc.) built with `cargo build`.
//!
//! Runs `cargo build`, locates the compiled binary via `cargo metadata`, and
//! stages it into a clean platform layout that `fastforge_app_packager` can
//! package directly:
//! - **macOS**: assembles `<DisplayName>.app` (`Contents/MacOS/<bin>`,
//!   `Contents/Info.plist`, optional `Contents/Resources/AppIcon.icns`,
//!   resources, and optional `codesign`).
//! - **Windows / Linux**: copies `<bin>[.exe]` and optional `resources` into a
//!   clean staging directory under `<target_dir>/fastforge/<platform>/<arch>/`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use fastforge_core::{
    BuildConfig, BuildError, BuildResult, Platform, ProjectSettings, Variables, render_variables,
};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::xcode::helpers::{extract_optional_str, run};

// ─── CargoProject ─────────────────────────────────────────────────────────────

/// Metadata of the selected binary target in a Cargo project or workspace,
/// resolved via `cargo metadata --no-deps --format-version 1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoProject {
    pub manifest_path: PathBuf,
    pub target_directory: PathBuf,
    pub package_name: String,
    pub binary_name: String,
    pub version: String,
    pub description: Option<String>,
    pub homepage: Option<String>,
    pub license: Option<String>,
    pub authors: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct CargoMetadata {
    packages: Vec<CargoMetadataPackage>,
    workspace_members: Vec<String>,
    #[serde(default)]
    workspace_default_members: Vec<String>,
    target_directory: PathBuf,
}

#[derive(Debug, Deserialize)]
struct CargoMetadataPackage {
    id: String,
    name: String,
    version: String,
    manifest_path: PathBuf,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    homepage: Option<String>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    default_run: Option<String>,
    #[serde(default)]
    targets: Vec<CargoMetadataTarget>,
}

#[derive(Debug, Deserialize)]
struct CargoMetadataTarget {
    name: String,
    #[serde(default)]
    kind: Vec<String>,
}

impl CargoProject {
    /// Resolves the target Cargo package and binary from `cargo metadata`.
    pub fn from_config(
        config: &BuildConfig,
        environment: Option<&HashMap<String, String>>,
    ) -> Result<Self, BuildError> {
        let manifest_path = extract_optional_str(config, "manifest-path");
        let package = extract_optional_str(config, "package");
        let bin = extract_optional_str(config, "bin");

        let mut cmd = Command::new("cargo");
        cmd.args(["metadata", "--no-deps", "--format-version", "1"]);
        if let Some(manifest) = manifest_path {
            cmd.args(["--manifest-path", manifest]);
        }
        if let Some(env) = environment {
            cmd.envs(env);
        }

        let out = cmd
            .output()
            .map_err(|e| BuildError::Io(format!("cargo metadata: {e}")))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(BuildError::CommandFailed(if stderr.is_empty() {
                format!(
                    "cargo metadata failed with exit code {}",
                    out.status.code().unwrap_or(-1)
                )
            } else {
                stderr
            }));
        }

        let json = String::from_utf8(out.stdout)
            .map_err(|e| BuildError::Parse(format!("cargo metadata output is not UTF-8: {e}")))?;
        Self::from_metadata_json(&json, package, bin)
    }

    /// Parses the JSON output of `cargo metadata --no-deps --format-version 1`.
    pub fn from_metadata_json(
        json: &str,
        requested_package: Option<&str>,
        requested_bin: Option<&str>,
    ) -> Result<Self, BuildError> {
        let metadata: CargoMetadata = serde_json::from_str(json)
            .map_err(|e| BuildError::Parse(format!("Failed to parse cargo metadata: {e}")))?;

        let members: Vec<&CargoMetadataPackage> = metadata
            .packages
            .iter()
            .filter(|p| metadata.workspace_members.contains(&p.id))
            .collect();

        if members.is_empty() {
            return Err(BuildError::ArtifactNotFound(
                "No workspace member packages found in Cargo metadata".into(),
            ));
        }

        let pkg = select_package(&metadata, &members, requested_package, requested_bin)?;
        let binary_name = select_binary(pkg, requested_bin)?;

        Ok(Self {
            manifest_path: pkg.manifest_path.clone(),
            target_directory: metadata.target_directory,
            package_name: pkg.name.clone(),
            binary_name,
            version: pkg.version.clone(),
            description: non_empty(pkg.description.as_deref()),
            homepage: non_empty(pkg.homepage.as_deref()),
            license: non_empty(pkg.license.as_deref()),
            authors: pkg.authors.clone(),
        })
    }
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn bin_targets(pkg: &CargoMetadataPackage) -> Vec<&str> {
    pkg.targets
        .iter()
        .filter(|t| t.kind.iter().any(|k| k == "bin"))
        .map(|t| t.name.as_str())
        .collect()
}

fn select_package<'a>(
    metadata: &CargoMetadata,
    members: &[&'a CargoMetadataPackage],
    requested_package: Option<&str>,
    requested_bin: Option<&str>,
) -> Result<&'a CargoMetadataPackage, BuildError> {
    if let Some(name) = requested_package {
        return members
            .iter()
            .copied()
            .find(|p| p.name == name)
            .ok_or_else(|| {
                let available: Vec<&str> = members.iter().map(|p| p.name.as_str()).collect();
                BuildError::InvalidArgument(format!(
                    "Cargo package `{name}` not found in workspace (available: {})",
                    available.join(", ")
                ))
            });
    }

    if let Some(bin_name) = requested_bin {
        let matching: Vec<&CargoMetadataPackage> = members
            .iter()
            .copied()
            .filter(|p| bin_targets(p).contains(&bin_name))
            .collect();
        if matching.len() == 1 {
            return Ok(matching[0]);
        }
    }

    if members.len() == 1 {
        return Ok(members[0]);
    }

    // Prefer workspace default members that have binary targets.
    let default_bins: Vec<&CargoMetadataPackage> = members
        .iter()
        .copied()
        .filter(|p| {
            metadata.workspace_default_members.contains(&p.id) && !bin_targets(p).is_empty()
        })
        .collect();
    if default_bins.len() == 1 {
        return Ok(default_bins[0]);
    }

    // Otherwise fall back to the sole workspace member with a binary target.
    let all_bins: Vec<&CargoMetadataPackage> = members
        .iter()
        .copied()
        .filter(|p| !bin_targets(p).is_empty())
        .collect();
    if all_bins.len() == 1 {
        return Ok(all_bins[0]);
    }

    let names: Vec<&str> = all_bins.iter().map(|p| p.name.as_str()).collect();
    if names.is_empty() {
        Err(BuildError::ArtifactNotFound(
            "No binary targets found in this Cargo workspace".into(),
        ))
    } else {
        Err(BuildError::InvalidArgument(format!(
            "Multiple binary Cargo packages found ({}). Pass `package` to select one.",
            names.join(", ")
        )))
    }
}

fn select_binary(
    pkg: &CargoMetadataPackage,
    requested_bin: Option<&str>,
) -> Result<String, BuildError> {
    let bins = bin_targets(pkg);
    if bins.is_empty() {
        return Err(BuildError::ArtifactNotFound(format!(
            "Cargo package `{}` has no binary targets",
            pkg.name
        )));
    }

    if let Some(name) = requested_bin {
        return if bins.contains(&name) {
            Ok(name.to_string())
        } else {
            Err(BuildError::InvalidArgument(format!(
                "Binary `{name}` not found in package `{}` (available: {})",
                pkg.name,
                bins.join(", ")
            )))
        };
    }

    if let Some(default_run) = pkg.default_run.as_deref()
        && bins.contains(&default_run)
    {
        return Ok(default_run.to_string());
    }

    if bins.len() == 1 {
        return Ok(bins[0].to_string());
    }

    if bins.contains(&pkg.name.as_str()) {
        return Ok(pkg.name.clone());
    }

    Err(BuildError::InvalidArgument(format!(
        "Cargo package `{}` has multiple binaries ({}). Pass `bin` or set `default-run` in Cargo.toml.",
        pkg.name,
        bins.join(", ")
    )))
}

// ─── CargoAppBuilder ──────────────────────────────────────────────────────────

/// Builds a native Cargo / Rust desktop application (such as a GPUI app) and
/// stages its output for `fastforge_app_packager`.
#[derive(Default)]
pub struct CargoAppBuilder;

impl CargoAppBuilder {
    /// Whether `platform` can be built natively with `cargo build` on this host.
    pub fn is_supported_on_current_platform(platform: Platform) -> bool {
        matches!(
            (platform, Platform::current()),
            (Platform::MacOS, Some(Platform::MacOS))
                | (Platform::Windows, Some(Platform::Windows))
                | (Platform::Linux, Some(Platform::Linux))
        )
    }

    /// Computes the `cargo build` CLI arguments for `project` and `config`.
    pub fn build_arguments(
        project: &CargoProject,
        config: &BuildConfig,
    ) -> Result<Vec<String>, BuildError> {
        let mut args = vec!["build".to_string()];

        if let Some(manifest) = extract_optional_str(config, "manifest-path") {
            args.extend(["--manifest-path".to_string(), manifest.to_string()]);
        }

        args.extend(["--package".to_string(), project.package_name.clone()]);
        args.extend(["--bin".to_string(), project.binary_name.clone()]);

        let profile = Self::profile_name(config);
        if profile == "release" {
            args.push("--release".to_string());
        } else {
            args.extend(["--profile".to_string(), profile.to_string()]);
        }

        if let Some(target_triple) = extract_optional_str(config, "target") {
            args.extend(["--target".to_string(), target_triple.to_string()]);
        }

        if let Some(features) = config.arguments.get("features") {
            match features {
                Value::String(s) if !s.trim().is_empty() => {
                    args.extend(["--features".to_string(), s.trim().to_string()]);
                }
                Value::Array(items) => {
                    let joined: Vec<&str> = items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !joined.is_empty() {
                        args.extend(["--features".to_string(), joined.join(",")]);
                    }
                }
                Value::Null => {}
                other => {
                    return Err(BuildError::InvalidArgument(format!(
                        "`features` must be a string or array of strings, got {other}"
                    )));
                }
            }
        }

        if bool_flag(config, "all-features")? {
            args.push("--all-features".to_string());
        }
        if bool_flag(config, "no-default-features")? {
            args.push("--no-default-features".to_string());
        }
        if bool_flag(config, "locked")? {
            args.push("--locked".to_string());
        }

        if let Some(flags) = config
            .arguments
            .get("extra-flags")
            .and_then(Value::as_array)
        {
            args.extend(flags.iter().filter_map(Value::as_str).map(String::from));
        }

        Ok(args)
    }

    /// The Cargo profile name (`release` by default).
    pub fn profile_name(config: &BuildConfig) -> &str {
        extract_optional_str(config, "profile")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("release")
    }

    /// Architecture segment (`arm64` or `x64`) used in the staging path so
    /// downstream packagers can detect `PACKAGE_ARCH`.
    pub fn architecture(config: &BuildConfig) -> &'static str {
        if let Some(triple) = extract_optional_str(config, "target") {
            let lower = triple.to_ascii_lowercase();
            if lower.starts_with("aarch64-") || lower.starts_with("arm64-") {
                return "arm64";
            }
            if lower.starts_with("x86_64-") || lower.starts_with("amd64-") {
                return "x64";
            }
        }
        if std::env::consts::ARCH == "aarch64" {
            "arm64"
        } else {
            "x64"
        }
    }

    /// Expected path to the compiled binary produced by `cargo build`.
    pub fn compiled_binary_path(
        project: &CargoProject,
        platform: Platform,
        config: &BuildConfig,
    ) -> PathBuf {
        let mut dir = project.target_directory.clone();
        if let Some(triple) = extract_optional_str(config, "target") {
            dir.push(triple);
        }
        let profile = Self::profile_name(config);
        dir.push(match profile {
            "dev" => "debug",
            other => other,
        });
        let filename = if platform == Platform::Windows {
            format!("{}.exe", project.binary_name)
        } else {
            project.binary_name.clone()
        };
        dir.join(filename)
    }

    /// Staging directory under `<target_directory>/fastforge/<platform>/<arch>`.
    pub fn staging_directory(
        project: &CargoProject,
        platform: Platform,
        config: &BuildConfig,
    ) -> PathBuf {
        project
            .target_directory
            .join("fastforge")
            .join(platform.as_str())
            .join(Self::architecture(config))
    }

    /// Builds the Cargo project for `platform` and stages its output for
    /// `fastforge_app_packager`.
    pub fn build(
        &self,
        platform: Platform,
        arguments: Map<String, Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<(BuildResult, CargoProject), BuildError> {
        if !matches!(
            platform,
            Platform::MacOS | Platform::Windows | Platform::Linux
        ) {
            return Err(BuildError::UnsupportedPlatform(format!(
                "Cargo builder currently supports macos, windows, and linux (got `{}`)",
                platform.as_str()
            )));
        }

        if !Self::is_supported_on_current_platform(platform) {
            return Err(BuildError::UnsupportedPlatform(format!(
                "cargo-{} is not supported on the current platform",
                platform.as_str()
            )));
        }

        let config = BuildConfig::new(arguments);
        let project = CargoProject::from_config(&config, environment.as_ref())?;
        let cargo_args = Self::build_arguments(&project, &config)?;

        let start = Instant::now();
        let mut cmd = Command::new("cargo");
        cmd.args(&cargo_args);
        if let Some(env) = &environment {
            cmd.envs(env);
        }
        run(&mut cmd)?;

        let binary_path = Self::compiled_binary_path(&project, platform, &config);
        if !binary_path.is_file() {
            return Err(BuildError::ArtifactNotFound(format!(
                "Compiled Cargo binary not found at {}",
                binary_path.display()
            )));
        }

        let settings = ProjectSettings::load()
            .unwrap_or_default()
            .with_cargo_manifest(&project.manifest_path);
        let staging_dir = Self::staging_directory(&project, platform, &config);

        let output_files = stage_output(
            platform,
            &project,
            &binary_path,
            &staging_dir,
            &config,
            &settings,
            environment.as_ref(),
        )?;

        let result = BuildResult {
            config,
            output_directory: staging_dir,
            output_files,
            duration_ms: start.elapsed().as_millis(),
            platform,
            target: Some(format!("{}-cargo", platform.as_str())),
        };
        Ok((result, project))
    }
}

// ─── Staging & macOS .app bundle assembly ────────────────────────────────────

fn stage_output(
    platform: Platform,
    project: &CargoProject,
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
                project,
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
            let dest_name = binary_path
                .file_name()
                .ok_or_else(|| BuildError::Io("Compiled binary path has no filename".into()))?;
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
    project: &CargoProject,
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
        .unwrap_or(&project.package_name);
    let app_bundle = staging_dir.join(format!("{display_name}.app"));
    let contents_dir = app_bundle.join("Contents");
    let macos_dir = contents_dir.join("MacOS");
    let resources_dir = contents_dir.join("Resources");

    std::fs::create_dir_all(&macos_dir)
        .map_err(|e| BuildError::Io(format!("Failed to create {}: {e}", macos_dir.display())))?;
    std::fs::create_dir_all(&resources_dir).map_err(|e| {
        BuildError::Io(format!("Failed to create {}: {e}", resources_dir.display()))
    })?;

    let dest_bin = macos_dir.join(&project.binary_name);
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

    let plist_content = render_macos_info_plist(
        project,
        display_name,
        config,
        settings,
        icon_file.as_deref(),
    )?;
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
    project: &CargoProject,
    display_name: &str,
    config: &BuildConfig,
    settings: &ProjectSettings,
    icon_file: Option<&str>,
) -> Result<String, BuildError> {
    let app_id = settings
        .app_id
        .clone()
        .unwrap_or_else(|| default_bundle_identifier(&project.package_name));
    let min_os = extract_optional_str(config, "minimum-system-version").unwrap_or("11.0");
    let mut version_parts = project.version.splitn(2, '+');
    let build_name = version_parts.next().unwrap_or(&project.version);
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
        vars.insert("APP_NAME".into(), project.package_name.clone());
        vars.insert("APP_BINARY_NAME".into(), project.binary_name.clone());
        vars.insert("APP_DISPLAY_NAME".into(), display_name.to_string());
        vars.insert("APP_ID".into(), app_id);
        vars.insert("APP_VERSION".into(), project.version.clone());
        vars.insert("BUILD_NAME".into(), build_name.to_string());
        vars.insert("BUILD_NUMBER".into(), build_number.to_string());
        return Ok(render_variables(&raw, &vars));
    }

    let mut entries = vec![
        ("CFBundleDevelopmentRegion", "en".to_string()),
        ("CFBundleDisplayName", display_name.to_string()),
        ("CFBundleExecutable", project.binary_name.clone()),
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

fn default_bundle_identifier(package_name: &str) -> String {
    let sanitized: String = package_name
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

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn bool_flag(config: &BuildConfig, key: &str) -> Result<bool, BuildError> {
    match config.arguments.get(key) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::Null) => Ok(true),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("true") => Ok(true),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("false") => Ok(false),
        Some(other) => Err(BuildError::InvalidArgument(format!(
            "`{key}` must be true or false, got {other}"
        ))),
    }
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

// ─── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SINGLE_PACKAGE_METADATA: &str = r#"{
        "packages": [
            {
                "id": "path+file:///repo#gpui-notes@0.3.1",
                "name": "gpui-notes",
                "version": "0.3.1",
                "manifest_path": "/repo/Cargo.toml",
                "description": "Fast notes built with GPUI",
                "homepage": "https://notes.example.com",
                "license": "MIT",
                "authors": ["Alice <alice@example.com>"],
                "targets": [
                    { "name": "gpui_notes", "kind": ["lib"] },
                    { "name": "gpui-notes", "kind": ["bin"] }
                ]
            }
        ],
        "workspace_members": ["path+file:///repo#gpui-notes@0.3.1"],
        "workspace_default_members": ["path+file:///repo#gpui-notes@0.3.1"],
        "target_directory": "/repo/target"
    }"#;

    const WORKSPACE_METADATA: &str = r#"{
        "packages": [
            {
                "id": "path+file:///ws/crates/core#app_core@0.1.0",
                "name": "app_core",
                "version": "0.1.0",
                "manifest_path": "/ws/crates/core/Cargo.toml",
                "targets": [{ "name": "app_core", "kind": ["lib"] }]
            },
            {
                "id": "path+file:///ws/apps/desktop#my_gpui_app@1.2.0",
                "name": "my_gpui_app",
                "version": "1.2.0",
                "manifest_path": "/ws/apps/desktop/Cargo.toml",
                "default_run": "my-app",
                "targets": [
                    { "name": "my-app", "kind": ["bin"] },
                    { "name": "helper-cli", "kind": ["bin"] }
                ]
            }
        ],
        "workspace_members": [
            "path+file:///ws/crates/core#app_core@0.1.0",
            "path+file:///ws/apps/desktop#my_gpui_app@1.2.0"
        ],
        "workspace_default_members": [
            "path+file:///ws/crates/core#app_core@0.1.0",
            "path+file:///ws/apps/desktop#my_gpui_app@1.2.0"
        ],
        "target_directory": "/ws/target"
    }"#;

    #[test]
    fn parses_single_package_metadata() {
        let project = CargoProject::from_metadata_json(SINGLE_PACKAGE_METADATA, None, None)
            .expect("single package should resolve");
        assert_eq!(project.package_name, "gpui-notes");
        assert_eq!(project.binary_name, "gpui-notes");
        assert_eq!(project.version, "0.3.1");
        assert_eq!(
            project.description.as_deref(),
            Some("Fast notes built with GPUI")
        );
        assert_eq!(project.target_directory, PathBuf::from("/repo/target"));
    }

    #[test]
    fn resolves_workspace_with_sole_binary_crate_and_default_run() {
        let project = CargoProject::from_metadata_json(WORKSPACE_METADATA, None, None)
            .expect("workspace with one bin crate should resolve");
        assert_eq!(project.package_name, "my_gpui_app");
        assert_eq!(project.binary_name, "my-app");
        assert_eq!(project.version, "1.2.0");

        let explicit =
            CargoProject::from_metadata_json(WORKSPACE_METADATA, None, Some("helper-cli"))
                .expect("explicit bin should resolve");
        assert_eq!(explicit.binary_name, "helper-cli");
    }

    #[test]
    fn builds_cargo_arguments_from_config() {
        let project =
            CargoProject::from_metadata_json(SINGLE_PACKAGE_METADATA, None, None).unwrap();
        let mut args = Map::new();
        args.insert("target".into(), json!("aarch64-apple-darwin"));
        args.insert("features".into(), json!(["metal", "bundled-fonts"]));
        args.insert("locked".into(), json!(true));
        args.insert("extra-flags".into(), json!(["--verbose"]));

        let config = BuildConfig::new(args);
        let cli = CargoAppBuilder::build_arguments(&project, &config).unwrap();
        assert_eq!(
            cli,
            vec![
                "build",
                "--package",
                "gpui-notes",
                "--bin",
                "gpui-notes",
                "--release",
                "--target",
                "aarch64-apple-darwin",
                "--features",
                "metal,bundled-fonts",
                "--locked",
                "--verbose",
            ]
        );
        assert_eq!(
            CargoAppBuilder::compiled_binary_path(&project, Platform::MacOS, &config),
            PathBuf::from("/repo/target/aarch64-apple-darwin/release/gpui-notes")
        );
        assert_eq!(CargoAppBuilder::architecture(&config), "arm64");
    }

    #[test]
    fn assembles_macos_app_bundle_and_info_plist() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("gpui-notes");
        std::fs::write(&bin, b"#!/bin/sh\necho hi\n").unwrap();
        let res_file = tmp.path().join("theme.json");
        std::fs::write(&res_file, b"{}").unwrap();
        let staging = tmp.path().join("staging");

        let project =
            CargoProject::from_metadata_json(SINGLE_PACKAGE_METADATA, None, None).unwrap();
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

        let files = stage_output(
            Platform::MacOS,
            &project,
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
    fn stages_linux_and_windows_binaries_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("gpui-notes.exe");
        std::fs::write(&bin, b"MZ").unwrap();
        let staging = tmp.path().join("win-stage");
        let project =
            CargoProject::from_metadata_json(SINGLE_PACKAGE_METADATA, None, None).unwrap();
        let config = BuildConfig::new(Map::new());
        let settings = ProjectSettings::default();

        let files = stage_output(
            Platform::Windows,
            &project,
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
}
