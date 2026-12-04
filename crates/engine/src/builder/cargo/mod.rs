//! Native Cargo / Rust desktop applications (including GPUI, iced, slint,
//! egui, etc.) built with `cargo build`.
//!
//! Runs `cargo build`, locates the compiled binary via `cargo metadata`, and
//! delegates desktop bundle/directory staging to [`crate::builder::desktop_staging`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use fastforge_core::{BuildConfig, BuildError, BuildResult, Platform, ProjectSettings};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::builder::desktop_staging::{
    DesktopAppMeta, bool_flag, is_desktop_supported_on_current_platform, normalized_architecture,
    stage_desktop_binary,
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

        let settings = ProjectSettings::load()
            .unwrap_or_default()
            .with_cargo_manifest(&project.manifest_path);
        let staging_dir = Self::staging_directory(&project, platform, &config);
        let meta = project.desktop_meta();

        let output_files = stage_desktop_binary(
            platform,
            &meta,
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
}
