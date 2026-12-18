//! Native Cargo / Rust desktop applications (including Rune, GPUI, iced,
//! slint, egui, etc.) built with `cargo build`.
//!
//! Runs `cargo build`, locates the compiled binary via `cargo metadata`, and
//! delegates desktop bundle/directory staging to [`crate::builder::desktop_staging`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use fastforge_core::{
    BuildConfig, BuildError, BuildResult, Platform, ProjectSettings, RuneBundleConfig,
    is_rune_crate_name,
};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::builder::desktop_staging::{
    DesktopAppMeta, DesktopStagingDefaults, ResourceEntry, bool_flag,
    is_desktop_supported_on_current_platform, normalized_architecture,
    stage_desktop_binary_with_defaults,
};
use crate::builder::xcode::helpers::{extract_optional_str, run};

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
    /// Whether the selected package directly depends on `rune` or `rune-ui`
    /// according to `cargo metadata`.
    pub is_rune: bool,
}

impl CargoProject {
    pub fn desktop_meta(&self) -> DesktopAppMeta {
        DesktopAppMeta {
            app_name: self.package_name.clone(),
            binary_name: self.binary_name.clone(),
            version: self.version.clone(),
        }
    }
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
    #[serde(default)]
    dependencies: Vec<CargoMetadataDependency>,
}

#[derive(Debug, Deserialize)]
struct CargoMetadataDependency {
    name: String,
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
        let is_rune = pkg
            .dependencies
            .iter()
            .any(|dep| is_rune_crate_name(&dep.name));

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
            is_rune,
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
/// stages its output for `fastforge_engine::packager`.
#[derive(Default)]
pub struct CargoAppBuilder;

impl CargoAppBuilder {
    /// Whether `platform` can be built natively with `cargo build` on this host.
    pub fn is_supported_on_current_platform(platform: Platform) -> bool {
        is_desktop_supported_on_current_platform(platform)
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

        if bool_flag(config, "all-features", false)? {
            args.push("--all-features".to_string());
        }
        if bool_flag(config, "no-default-features", false)? {
            args.push("--no-default-features".to_string());
        }
        if bool_flag(config, "locked", false)? {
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

    /// Architecture segment (`arm64` or `x64`) used in the staging path.
    pub fn architecture(config: &BuildConfig) -> &'static str {
        normalized_architecture(extract_optional_str(config, "target"))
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

    /// Resolves `ProjectSettings` and `DesktopStagingDefaults` for `project`,
    /// applying precedence:
    /// `Cargo.toml [package]` < `[package.metadata.rune.bundle]` < `rune.toml [bundle]` < `.fastforge/config.yaml`.
    pub fn resolve_settings_and_staging_defaults(
        project: &CargoProject,
        workspace_root: &Path,
    ) -> (ProjectSettings, DesktopStagingDefaults) {
        let mut settings = ProjectSettings::load_from(
            &workspace_root.join(ProjectSettings::PATH),
            &workspace_root.join("pubspec.yaml"),
        )
        .unwrap_or_default();

        let pkg_cargo = project.manifest_path.as_path();
        let root_cargo = workspace_root.join("Cargo.toml");
        let sibling_rune = pkg_cargo.parent().map(|d| d.join("rune.toml"));
        let root_rune = workspace_root.join("rune.toml");

        let has_sibling_rune = sibling_rune.as_deref().is_some_and(Path::is_file);
        let has_distinct_root_rune = root_rune.is_file()
            && !sibling_rune
                .as_deref()
                .is_some_and(|sib| paths_match(sib, &root_rune));
        let has_distinct_root_cargo = root_cargo.is_file() && !paths_match(pkg_cargo, &root_cargo);

        if let Some(sib) = sibling_rune.as_deref().filter(|_| has_sibling_rune) {
            settings = settings.with_rune_config(sib);
        }
        if has_distinct_root_rune {
            settings = settings.with_rune_config(&root_rune);
        }
        settings = settings.with_cargo_manifest(pkg_cargo);
        if has_distinct_root_cargo {
            settings = settings.with_cargo_manifest(&root_cargo);
        }
        settings = settings.with_linux_application_id(&workspace_root.join("linux/CMakeLists.txt"));

        let mut is_rune = project.is_rune;
        let mut rune_bundle = RuneBundleConfig::default();

        if let Some(sib) = sibling_rune.as_deref().filter(|_| has_sibling_rune) {
            is_rune = true;
            rune_bundle = rune_bundle.merge_over(RuneBundleConfig::from_rune_toml_file(sib));
        }
        if has_distinct_root_rune {
            is_rune = true;
            rune_bundle = rune_bundle.merge_over(RuneBundleConfig::from_rune_toml_file(&root_rune));
        }
        let (pkg_is_rune, pkg_bundle) = RuneBundleConfig::inspect_cargo_manifest_file(pkg_cargo);
        is_rune |= pkg_is_rune;
        rune_bundle = rune_bundle.merge_over(pkg_bundle);
        if has_distinct_root_cargo {
            let (root_is_rune, root_bundle) =
                RuneBundleConfig::inspect_cargo_manifest_file(&root_cargo);
            is_rune |= root_is_rune;
            rune_bundle = rune_bundle.merge_over(root_bundle);
        }

        let display_name = settings
            .display_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&project.package_name);
        let minimum_system_version = rune_bundle
            .min_macos
            .clone()
            .or_else(|| is_rune.then(|| RuneBundleConfig::DEFAULT_MIN_MACOS.to_string()));
        let resources = rune_bundle
            .resources
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|r| ResourceEntry {
                src: r.src,
                dst: r.dst,
            })
            .collect();
        let info_plist_strings = rune_bundle.macos_info_plist_entries(display_name);

        let defaults = DesktopStagingDefaults {
            minimum_system_version,
            resources,
            info_plist_strings,
        };
        (settings, defaults)
    }

    /// Builds the Cargo project for `platform` and stages its output for
    /// `fastforge_engine::packager`.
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

        let workspace_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let (settings, staging_defaults) =
            Self::resolve_settings_and_staging_defaults(&project, &workspace_root);
        let staging_dir = Self::staging_directory(&project, platform, &config);
        let meta = project.desktop_meta();

        let output_files = stage_desktop_binary_with_defaults(
            platform,
            &meta,
            &binary_path,
            &staging_dir,
            &config,
            &settings,
            &staging_defaults,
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

fn paths_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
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
    fn resolves_rune_defaults_precedence_and_min_macos_13() {
        let dir = tempfile::tempdir().unwrap();
        let manifest_path = dir.path().join("Cargo.toml");
        std::fs::write(
            &manifest_path,
            r#"
[package]
name = "rune-notes"
version = "0.2.0"

[dependencies]
rune = "0.1"

[package.metadata.rune.bundle]
name = "From Cargo"
id = "com.example.from-cargo"
icon = "assets/cargo.png"
mic = true
camera = true
resources = ["assets/default.txt"]

[package.metadata.rune.bundle.usage_descriptions]
NSCameraUsageDescription = "Scan receipts"
"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("rune.toml"),
            r#"
[bundle]
name = "From rune.toml"
id = "com.example.from-rune"
resources = [{ src = "assets/theme.json", dst = "themes/default.json" }]
copyright = "Copyright 2026 Example"
"#,
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join(".fastforge")).unwrap();
        std::fs::write(
            dir.path().join(".fastforge/config.yaml"),
            "project:\n  display_name: From Fastforge\n",
        )
        .unwrap();

        let project = CargoProject {
            manifest_path,
            target_directory: dir.path().join("target"),
            package_name: "rune-notes".into(),
            binary_name: "rune-notes".into(),
            version: "0.2.0".into(),
            description: None,
            homepage: None,
            license: None,
            authors: Vec::new(),
            is_rune: true,
        };

        let (settings, defaults) =
            CargoAppBuilder::resolve_settings_and_staging_defaults(&project, dir.path());

        // Precedence: .fastforge/config.yaml > rune.toml > [package.metadata.rune.bundle]
        assert_eq!(settings.display_name.as_deref(), Some("From Fastforge"));
        assert_eq!(settings.app_id.as_deref(), Some("com.example.from-rune"));
        assert_eq!(
            settings.icon.as_deref(),
            Some(
                dir.path()
                    .join("assets/cargo.png")
                    .to_string_lossy()
                    .as_ref()
            )
        );

        // No min_macos configured -> Rune default 13.0
        assert_eq!(defaults.minimum_system_version.as_deref(), Some("13.0"));
        // rune.toml resources override Cargo.toml resources
        assert_eq!(
            defaults.resources,
            vec![ResourceEntry {
                src: dir.path().join("assets/theme.json"),
                dst: Some(PathBuf::from("themes/default.json")),
            }]
        );
        // Explicit usage_description wins over camera = true default; mic = true gets default with display_name
        assert_eq!(
            defaults
                .info_plist_strings
                .get("NSCameraUsageDescription")
                .map(String::as_str),
            Some("Scan receipts")
        );
        assert!(
            defaults
                .info_plist_strings
                .get("NSMicrophoneUsageDescription")
                .is_some_and(|v| v.contains("From Fastforge"))
        );
        assert_eq!(
            defaults
                .info_plist_strings
                .get("NSHumanReadableCopyright")
                .map(String::as_str),
            Some("Copyright 2026 Example")
        );
    }

    #[test]
    fn non_rune_cargo_project_keeps_default_min_macos_unset() {
        let dir = tempfile::tempdir().unwrap();
        let manifest_path = dir.path().join("Cargo.toml");
        std::fs::write(
            &manifest_path,
            "[package]\nname = \"plain-app\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        let project = CargoProject {
            manifest_path,
            target_directory: dir.path().join("target"),
            package_name: "plain-app".into(),
            binary_name: "plain-app".into(),
            version: "0.1.0".into(),
            description: None,
            homepage: None,
            license: None,
            authors: Vec::new(),
            is_rune: false,
        };

        let (_, defaults) =
            CargoAppBuilder::resolve_settings_and_staging_defaults(&project, dir.path());
        assert_eq!(defaults.minimum_system_version, None);
        assert!(defaults.resources.is_empty());
        assert!(defaults.info_plist_strings.is_empty());
    }

    #[test]
    fn detects_rune_dependency_from_cargo_metadata_json() {
        let json = r#"{
            "packages": [
                {
                    "id": "path+file:///repo#rune-app@0.1.0",
                    "name": "rune-app",
                    "version": "0.1.0",
                    "manifest_path": "/repo/Cargo.toml",
                    "dependencies": [
                        { "name": "rune-ui" }
                    ],
                    "targets": [
                        { "name": "rune-app", "kind": ["bin"] }
                    ]
                }
            ],
            "workspace_members": ["path+file:///repo#rune-app@0.1.0"],
            "workspace_default_members": ["path+file:///repo#rune-app@0.1.0"],
            "target_directory": "/repo/target"
        }"#;
        let project = CargoProject::from_metadata_json(json, None, None).unwrap();
        assert!(project.is_rune);
    }
}
