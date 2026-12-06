//! Electron desktop application builder.
//!
//! Detects Electron projects from `package.json`, runs the project's build
//! script using the detected package manager (`pnpm`, `npm`, `yarn`, or `bun`)
//! to produce an unpacked application directory (or `.app` bundle on macOS),
//! and hands that unpacked output directly to Fastforge's native desktop
//! packagers (DMG/PKG/ZIP on macOS, EXE/MSIX/ZIP on Windows,
//! AppImage/DEB/RPM/Flatpak/ZIP on Linux).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use fastforge_core::{BuildConfig, BuildError, BuildResult, Platform};
use serde_json::{Map, Value};

use crate::builder::desktop_staging::{
    DesktopAppMeta, bool_flag, is_desktop_supported_on_current_platform, normalized_architecture,
};
use crate::builder::xcode::helpers::{extract_optional_str, run};

// ─── PackageManager ──────────────────────────────────────────────────────────

/// Node.js package manager used to invoke project scripts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    Pnpm,
    Npm,
    Yarn,
    Bun,
}

impl PackageManager {
    /// Parses a package manager name (such as `"pnpm"`, `"npm"`, `"yarn"`,
    /// `"bun"`, or a Corepack `packageManager` field like `"pnpm@9.1.0"`).
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let name = trimmed.split('@').next().unwrap_or(trimmed).trim();
        match name.to_ascii_lowercase().as_str() {
            "pnpm" => Some(Self::Pnpm),
            "npm" => Some(Self::Npm),
            "yarn" => Some(Self::Yarn),
            "bun" => Some(Self::Bun),
            _ => None,
        }
    }

    /// Canonical lowercase name.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pnpm => "pnpm",
            Self::Npm => "npm",
            Self::Yarn => "yarn",
            Self::Bun => "bun",
        }
    }

    /// Executable name for spawning on the current host OS.
    pub fn program(&self) -> &'static str {
        #[cfg(target_os = "windows")]
        {
            match self {
                Self::Pnpm => "pnpm.cmd",
                Self::Npm => "npm.cmd",
                Self::Yarn => "yarn.cmd",
                Self::Bun => "bun",
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.as_str()
        }
    }

    /// Detects the package manager from an optional explicit override, the
    /// `packageManager` field in `package.json`, and lockfiles in
    /// `project_dir`. Falls back to `Npm`.
    pub fn detect(
        explicit: Option<&str>,
        package_manager_field: Option<&str>,
        project_dir: &Path,
    ) -> Result<Self, BuildError> {
        if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
            return Self::parse(raw).ok_or_else(|| {
                BuildError::InvalidArgument(format!(
                    "Unsupported `package-manager` value `{raw}`: expected pnpm, npm, yarn, or bun"
                ))
            });
        }

        if let Some(field) = package_manager_field
            && let Some(pm) = Self::parse(field)
        {
            return Ok(pm);
        }

        if project_dir.join("pnpm-lock.yaml").is_file() {
            return Ok(Self::Pnpm);
        }
        if project_dir.join("yarn.lock").is_file() {
            return Ok(Self::Yarn);
        }
        if project_dir.join("bun.lock").is_file() || project_dir.join("bun.lockb").is_file() {
            return Ok(Self::Bun);
        }
        if project_dir.join("package-lock.json").is_file() {
            return Ok(Self::Npm);
        }

        Ok(Self::Npm)
    }

    /// Builds the CLI argument vector to run `script` with optional
    /// `extra_flags`.
    pub fn run_script_args(&self, script: &str, extra_flags: &[String]) -> Vec<String> {
        let mut args = vec!["run".to_string(), script.to_string()];
        if !extra_flags.is_empty() {
            if matches!(self, Self::Npm) {
                args.push("--".to_string());
            }
            args.extend(extra_flags.iter().cloned());
        }
        args
    }
}

// ─── ElectronProject ─────────────────────────────────────────────────────────

/// Metadata of an Electron project resolved from `package.json` and optional
/// build arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElectronProject {
    pub package_json: PathBuf,
    pub project_dir: PathBuf,
    pub name: String,
    pub product_name: String,
    pub binary_name: String,
    pub version: String,
    pub package_manager: PackageManager,
    pub scripts: HashMap<String, String>,
}

/// Returns `true` when `project_dir/package.json` declares an `electron`
/// dependency in `dependencies`, `devDependencies`, or `optionalDependencies`.
pub fn is_electron_project(project_dir: &Path) -> bool {
    let manifest_path = project_dir.join("package.json");
    let Ok(content) = std::fs::read_to_string(&manifest_path) else {
        return false;
    };
    let Ok(json) = serde_json::from_str::<Value>(&content) else {
        return false;
    };
    package_json_has_dependency(&json, "electron")
}

/// Checks whether a parsed `package.json` object lists `dep` in
/// `dependencies`, `devDependencies`, or `optionalDependencies`.
pub fn package_json_has_dependency(json: &Value, dep: &str) -> bool {
    ["dependencies", "devDependencies", "optionalDependencies"]
        .iter()
        .any(|section| {
            json.get(*section)
                .and_then(Value::as_object)
                .is_some_and(|map| map.contains_key(dep))
        })
}

impl ElectronProject {
    /// Resolves the Electron project from `package.json` (or `package-json`
    /// build argument) and `config`.
    pub fn from_config(config: &BuildConfig) -> Result<Self, BuildError> {
        let package_json = extract_optional_str(config, "package-json")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("package.json"));
        Self::load(&package_json, config)
    }

    pub fn load(package_json: &Path, config: &BuildConfig) -> Result<Self, BuildError> {
        let content = std::fs::read_to_string(package_json).map_err(|e| {
            BuildError::ArtifactNotFound(format!("Failed to read {}: {e}", package_json.display()))
        })?;
        let json: Value = serde_json::from_str(&content).map_err(|e| {
            BuildError::Parse(format!("Failed to parse {}: {e}", package_json.display()))
        })?;

        let project_dir = package_json
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();

        let raw_name = json
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("electron-app");
        let name = strip_npm_scope(raw_name).to_string();

        let product_name = json
            .get("productName")
            .and_then(Value::as_str)
            .or_else(|| {
                json.get("build")
                    .and_then(|b| b.get("productName"))
                    .and_then(Value::as_str)
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| name.clone());

        let binary_name = extract_optional_str(config, "bin")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| name.clone());

        let version = extract_optional_str(config, "version")
            .or_else(|| extract_optional_str(config, "build-name"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|v| v.strip_prefix('v').unwrap_or(v).to_string())
            .or_else(|| {
                json.get("version")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| "0.1.0".to_string());

        let pm_field = json.get("packageManager").and_then(Value::as_str);
        let package_manager = PackageManager::detect(
            extract_optional_str(config, "package-manager"),
            pm_field,
            &project_dir,
        )?;

        let mut scripts = HashMap::new();
        if let Some(obj) = json.get("scripts").and_then(Value::as_object) {
            for (k, v) in obj {
                if let Some(cmd) = v.as_str() {
                    scripts.insert(k.clone(), cmd.to_string());
                }
            }
        }

        Ok(Self {
            package_json: package_json.to_path_buf(),
            project_dir,
            name,
            product_name,
            binary_name,
            version,
            package_manager,
            scripts,
        })
    }

    pub fn desktop_meta(&self) -> DesktopAppMeta {
        DesktopAppMeta {
            app_name: self.name.clone(),
            binary_name: self.binary_name.clone(),
            version: self.version.clone(),
        }
    }

    /// Selects the `package.json` script to invoke for `platform`.
    pub fn resolve_build_script(
        &self,
        platform: Platform,
        config: &BuildConfig,
    ) -> Result<String, BuildError> {
        if let Some(explicit) = extract_optional_str(config, "script")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !self.scripts.is_empty() && !self.scripts.contains_key(explicit) {
                return Err(BuildError::InvalidArgument(format!(
                    "Script `{explicit}` not found in {}",
                    self.package_json.display()
                )));
            }
            return Ok(explicit.to_string());
        }

        let platform_candidates: &[&str] = match platform {
            Platform::MacOS => &[
                "package:mac",
                "package:macos",
                "build:mac",
                "build:macos",
                "dist:mac",
                "dist:macos",
            ],
            Platform::Windows => &[
                "package:win",
                "package:windows",
                "build:win",
                "build:windows",
                "dist:win",
                "dist:windows",
            ],
            Platform::Linux => &["package:linux", "build:linux", "dist:linux"],
            _ => &[],
        };

        for candidate in platform_candidates {
            if self.scripts.contains_key(*candidate) {
                return Ok((*candidate).to_string());
            }
        }

        const GENERIC_CANDIDATES: &[&str] = &[
            "package",
            "pack",
            "dist:dir",
            "build:unpacked",
            "build:dir",
            "build",
        ];
        for candidate in GENERIC_CANDIDATES {
            if self.scripts.contains_key(*candidate) {
                return Ok((*candidate).to_string());
            }
        }

        Err(BuildError::InvalidArgument(format!(
            "No Electron build script found in {}. Add a `package` or `build` script or pass `script=<name>`.",
            self.package_json.display()
        )))
    }
}

/// Strips a leading `@scope/` from an npm package name.
fn strip_npm_scope(name: &str) -> &str {
    name.strip_prefix('@')
        .and_then(|rest| rest.split_once('/').map(|(_, pkg)| pkg))
        .filter(|s| !s.is_empty())
        .unwrap_or(name)
}

// ─── ElectronAppBuilder ──────────────────────────────────────────────────────

/// Builds an Electron application by running its project build script and
/// locating the unpacked output directory (or macOS `.app` bundle) for
/// `fastforge_engine::packager`.
#[derive(Default)]
pub struct ElectronAppBuilder;

impl ElectronAppBuilder {
    /// Whether `platform` can be built natively on this host.
    pub fn is_supported_on_current_platform(platform: Platform) -> bool {
        is_desktop_supported_on_current_platform(platform)
    }

    /// Architecture segment (`arm64` or `x64`) used when selecting unpacked
    /// output directories.
    pub fn architecture(config: &BuildConfig) -> &'static str {
        normalized_architecture(extract_optional_str(config, "arch"))
    }

    /// Locates the unpacked Electron output for `(platform, arch)` under
    /// `project.project_dir` (or the explicit `unpacked-dir` / `output-dir`
    /// argument).
    ///
    /// Returns `(output_directory, output_files)`:
    /// - On macOS: `(parent_dir, vec![app_bundle_path])`.
    /// - On Windows / Linux: `(unpacked_dir, vec![])` (directory-style output).
    pub fn locate_unpacked_output(
        project: &ElectronProject,
        platform: Platform,
        config: &BuildConfig,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        if let Some(explicit) = extract_optional_str(config, "unpacked-dir")
            .or_else(|| extract_optional_str(config, "output-dir"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let path = resolve_project_path(&project.project_dir, Path::new(explicit));
            return finalize_located_output(platform, &path);
        }

        let arch = Self::architecture(config);
        let candidates = candidate_unpacked_dirs(&project.project_dir, platform, arch);

        for dir in &candidates {
            if !dir.is_dir() {
                continue;
            }
            if platform == Platform::MacOS {
                if let Some(app_bundle) = find_app_bundle_in(dir) {
                    return Ok((dir.clone(), vec![app_bundle]));
                }
            } else if is_non_empty_dir(dir) {
                return Ok((dir.clone(), Vec::new()));
            }
        }

        let searched = candidates
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        Err(BuildError::ArtifactNotFound(format!(
            "Could not find unpacked Electron output for {} ({arch}). Searched: {searched}. \
             Pass `unpacked-dir=<path>` to specify it explicitly.",
            platform.as_str()
        )))
    }

    /// Builds the Electron project for `platform` and returns the
    /// `(BuildResult, ElectronProject)` pair ready for desktop packaging.
    pub fn build(
        &self,
        platform: Platform,
        arguments: Map<String, Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<(BuildResult, ElectronProject), BuildError> {
        if !matches!(
            platform,
            Platform::MacOS | Platform::Windows | Platform::Linux
        ) {
            return Err(BuildError::UnsupportedPlatform(format!(
                "Electron builder supports macos, windows, and linux (got `{}`)",
                platform.as_str()
            )));
        }

        if !Self::is_supported_on_current_platform(platform) {
            return Err(BuildError::UnsupportedPlatform(format!(
                "electron-{} is not supported on the current platform",
                platform.as_str()
            )));
        }

        let config = BuildConfig::new(arguments);
        let mut project = ElectronProject::from_config(&config)?;
        let skip_build = bool_flag(&config, "skip-build", false)?;

        let start = Instant::now();
        if !skip_build {
            let script = project.resolve_build_script(platform, &config)?;
            let extra_flags = extract_extra_flags(&config);
            let cli_args = project
                .package_manager
                .run_script_args(&script, &extra_flags);

            let mut cmd = Command::new(project.package_manager.program());
            cmd.args(&cli_args).current_dir(&project.project_dir);
            if let Some(env) = &environment {
                cmd.envs(env);
            }
            run(&mut cmd)?;
        }

        let (output_directory, output_files) =
            Self::locate_unpacked_output(&project, platform, &config)?;

        // If `bin` was not explicitly overridden, refine binary_name from the
        // actual unpacked output so downstream packagers (especially Windows
        // EXE/MSIX and Linux DEB/RPM/AppImage) locate the right executable.
        if extract_optional_str(&config, "bin")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none()
            && let Some(detected_bin) =
                detect_binary_name(platform, &project, &output_directory, &output_files)
        {
            project.binary_name = detected_bin;
        }

        if platform == Platform::MacOS
            && let Some(app_bundle) = output_files.first()
        {
            maybe_codesign_macos_bundle(app_bundle, &config, environment.as_ref())?;
        }

        let result = BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms: start.elapsed().as_millis(),
            platform,
            target: Some(format!("{}-electron", platform.as_str())),
        };
        Ok((result, project))
    }
}

// ─── Helpers ─────────────────────────────────────────────────────────────────

fn resolve_project_path(project_dir: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        project_dir.join(path)
    }
}

fn finalize_located_output(
    platform: Platform,
    path: &Path,
) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
    if !path.exists() {
        return Err(BuildError::ArtifactNotFound(format!(
            "Configured Electron unpacked output not found: {}",
            path.display()
        )));
    }

    if platform == Platform::MacOS {
        if path.extension().is_some_and(|e| e == "app") && path.is_dir() {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf();
            return Ok((parent, vec![path.to_path_buf()]));
        }
        if let Some(app_bundle) = find_app_bundle_in(path) {
            return Ok((path.to_path_buf(), vec![app_bundle]));
        }
        return Err(BuildError::ArtifactNotFound(format!(
            "No `.app` bundle found inside {}",
            path.display()
        )));
    }

    if !path.is_dir() {
        return Err(BuildError::ArtifactNotFound(format!(
            "Expected unpacked Electron directory at {}",
            path.display()
        )));
    }
    Ok((path.to_path_buf(), Vec::new()))
}

fn candidate_unpacked_dirs(project_dir: &Path, platform: Platform, arch: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let other_arch = if arch == "arm64" { "x64" } else { "arm64" };

    match platform {
        Platform::MacOS => {
            for root in ["dist", "release", "build"] {
                let base = project_dir.join(root);
                dirs.push(base.join(format!("mac-{arch}")));
                dirs.push(base.join("mac-universal"));
                dirs.push(base.join("mac"));
                dirs.push(base.join(format!("mac-{other_arch}")));
            }
            append_out_subdirectories(
                project_dir,
                &[
                    format!("-darwin-{arch}"),
                    "-darwin-universal".to_string(),
                    format!("-darwin-{other_arch}"),
                ],
                &mut dirs,
            );
        }
        Platform::Windows => {
            for root in ["dist", "release", "build"] {
                let base = project_dir.join(root);
                if arch == "arm64" {
                    dirs.push(base.join("win-arm64-unpacked"));
                    dirs.push(base.join("win-unpacked"));
                } else {
                    dirs.push(base.join("win-unpacked"));
                    dirs.push(base.join("win-x64-unpacked"));
                    dirs.push(base.join("win-arm64-unpacked"));
                }
                dirs.push(base.join("win-ia32-unpacked"));
            }
            append_out_subdirectories(
                project_dir,
                &[
                    format!("-win32-{arch}"),
                    format!("-win32-{other_arch}"),
                    "-win32-ia32".to_string(),
                ],
                &mut dirs,
            );
        }
        Platform::Linux => {
            for root in ["dist", "release", "build"] {
                let base = project_dir.join(root);
                if arch == "arm64" {
                    dirs.push(base.join("linux-arm64-unpacked"));
                    dirs.push(base.join("linux-unpacked"));
                } else {
                    dirs.push(base.join("linux-unpacked"));
                    dirs.push(base.join("linux-x64-unpacked"));
                    dirs.push(base.join("linux-arm64-unpacked"));
                }
            }
            append_out_subdirectories(
                project_dir,
                &[format!("-linux-{arch}"), format!("-linux-{other_arch}")],
                &mut dirs,
            );
        }
        _ => {}
    }

    dirs
}

/// Scans `out/` (Electron Forge / `@electron/packager` convention) for
/// subdirectories matching any of `suffixes`, preserving suffix priority order.
fn append_out_subdirectories(project_dir: &Path, suffixes: &[String], out: &mut Vec<PathBuf>) {
    let out_dir = project_dir.join("out");
    let Ok(entries) = std::fs::read_dir(&out_dir) else {
        return;
    };
    let mut subdirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();

    for suffix in suffixes {
        for dir in &subdirs {
            if let Some(name) = dir.file_name().and_then(|n| n.to_str())
                && name.to_ascii_lowercase().ends_with(suffix)
                && !out.contains(dir)
            {
                out.push(dir.clone());
            }
        }
    }
}

fn find_app_bundle_in(dir: &Path) -> Option<PathBuf> {
    let mut bundles: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.extension().is_some_and(|e| e == "app"))
        .collect();
    bundles.sort();
    bundles.into_iter().next()
}

fn is_non_empty_dir(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .ok()
        .and_then(|mut it| it.next())
        .is_some()
}

fn extract_extra_flags(config: &BuildConfig) -> Vec<String> {
    config
        .arguments
        .get("extra-flags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn detect_binary_name(
    platform: Platform,
    project: &ElectronProject,
    output_dir: &Path,
    output_files: &[PathBuf],
) -> Option<String> {
    match platform {
        Platform::MacOS => {
            let app_bundle = output_files.first()?;
            app_bundle
                .file_stem()
                .and_then(|s| s.to_str())
                .map(ToOwned::to_owned)
        }
        Platform::Windows => {
            // Prefer exact match with product_name or package name.
            for preferred in [&project.product_name, &project.name] {
                let candidate = output_dir.join(format!("{preferred}.exe"));
                if candidate.is_file() {
                    return Some(preferred.clone());
                }
            }
            let mut exes: Vec<String> = std::fs::read_dir(output_dir)
                .ok()?
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                })
                .filter_map(|p| {
                    p.file_stem()
                        .and_then(|s| s.to_str())
                        .map(ToOwned::to_owned)
                })
                .filter(|stem| {
                    let lower = stem.to_ascii_lowercase();
                    !lower.starts_with("uninstall")
                        && lower != "squirrel"
                        && lower != "elevate"
                        && lower != "update"
                })
                .collect();
            exes.sort();
            exes.into_iter().next()
        }
        Platform::Linux => {
            for preferred in [&project.name, &project.product_name] {
                if output_dir.join(preferred).is_file() {
                    return Some(preferred.clone());
                }
            }
            None
        }
        _ => None,
    }
}

fn maybe_codesign_macos_bundle(
    app_bundle: &Path,
    config: &BuildConfig,
    environment: Option<&HashMap<String, String>>,
) -> Result<(), BuildError> {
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
        .arg(app_bundle);
        run(&mut cmd)?;
    }

    Ok(())
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detects_package_manager_priority() {
        let tmp = tempfile::tempdir().unwrap();
        // Default fallback is npm.
        assert_eq!(
            PackageManager::detect(None, None, tmp.path()).unwrap(),
            PackageManager::Npm
        );
        // Lockfile detection.
        std::fs::write(tmp.path().join("pnpm-lock.yaml"), "").unwrap();
        assert_eq!(
            PackageManager::detect(None, None, tmp.path()).unwrap(),
            PackageManager::Pnpm
        );
        // packageManager field takes precedence over lockfile.
        assert_eq!(
            PackageManager::detect(None, Some("bun@1.1.0"), tmp.path()).unwrap(),
            PackageManager::Bun
        );
        // Explicit override takes highest precedence.
        assert_eq!(
            PackageManager::detect(Some("yarn"), Some("bun@1.1.0"), tmp.path()).unwrap(),
            PackageManager::Yarn
        );
    }

    #[test]
    fn formats_run_script_args_per_package_manager() {
        let extra = vec!["--dir".to_string(), "--arm64".to_string()];
        assert_eq!(
            PackageManager::Npm.run_script_args("package", &extra),
            vec!["run", "package", "--", "--dir", "--arm64"]
        );
        assert_eq!(
            PackageManager::Pnpm.run_script_args("package", &extra),
            vec!["run", "package", "--dir", "--arm64"]
        );
        assert_eq!(
            PackageManager::Yarn.run_script_args("package", &[]),
            vec!["run", "package"]
        );
        assert_eq!(
            PackageManager::Bun.run_script_args("package", &extra),
            vec!["run", "package", "--dir", "--arm64"]
        );
    }

    #[test]
    fn detects_electron_dependency_in_package_json() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"name":"@acme/notes","version":"1.2.3","devDependencies":{"electron":"^35.0.0"}}"#,
        )
        .unwrap();
        assert!(is_electron_project(tmp.path()));

        let non_electron = tempfile::tempdir().unwrap();
        std::fs::write(
            non_electron.path().join("package.json"),
            r#"{"name":"web-app","dependencies":{"react":"^19.0.0"}}"#,
        )
        .unwrap();
        assert!(!is_electron_project(non_electron.path()));
    }

    #[test]
    fn loads_project_metadata_and_resolves_scripts() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("pnpm-lock.yaml"), "").unwrap();
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{
  "name": "@acme/my-desktop",
  "productName": "My Desktop",
  "version": "2.1.0",
  "devDependencies": { "electron": "^35.0.0" },
  "scripts": {
    "package": "electron-builder --dir",
    "package:mac": "electron-builder --mac --dir"
  }
}"#,
        )
        .unwrap();

        let config = BuildConfig::new(Map::new());
        let project = ElectronProject::load(&tmp.path().join("package.json"), &config).unwrap();
        assert_eq!(project.name, "my-desktop");
        assert_eq!(project.product_name, "My Desktop");
        assert_eq!(project.version, "2.1.0");
        assert_eq!(project.package_manager, PackageManager::Pnpm);
        assert_eq!(
            project
                .resolve_build_script(Platform::MacOS, &config)
                .unwrap(),
            "package:mac"
        );
        assert_eq!(
            project
                .resolve_build_script(Platform::Linux, &config)
                .unwrap(),
            "package"
        );
    }

    #[test]
    fn locates_unpacked_outputs_across_platforms() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"name":"demo-electron","productName":"Demo Electron","version":"1.0.0","devDependencies":{"electron":"^35.0.0"}}"#,
        )
        .unwrap();

        // macOS .app bundle under dist/mac-arm64/
        let mac_app = tmp.path().join("dist/mac-arm64/Demo Electron.app");
        std::fs::create_dir_all(mac_app.join("Contents/MacOS")).unwrap();

        // Windows unpacked dir under dist/win-unpacked/
        let win_dir = tmp.path().join("dist/win-unpacked");
        std::fs::create_dir_all(&win_dir).unwrap();
        std::fs::write(win_dir.join("Demo Electron.exe"), b"MZ").unwrap();

        // Linux unpacked dir under out/demo-electron-linux-x64/
        let linux_dir = tmp.path().join("out/demo-electron-linux-x64");
        std::fs::create_dir_all(&linux_dir).unwrap();
        std::fs::write(linux_dir.join("demo-electron"), b"\x7fELF").unwrap();

        let mut mac_args = Map::new();
        mac_args.insert("arch".into(), json!("arm64"));
        let mac_cfg = BuildConfig::new(mac_args);
        let project = ElectronProject::load(&tmp.path().join("package.json"), &mac_cfg).unwrap();

        let (dir, files) =
            ElectronAppBuilder::locate_unpacked_output(&project, Platform::MacOS, &mac_cfg)
                .unwrap();
        assert_eq!(dir, tmp.path().join("dist/mac-arm64"));
        assert_eq!(files, vec![mac_app]);

        let mut x64_args = Map::new();
        x64_args.insert("arch".into(), json!("x64"));
        let x64_cfg = BuildConfig::new(x64_args);
        let (dir, files) =
            ElectronAppBuilder::locate_unpacked_output(&project, Platform::Windows, &x64_cfg)
                .unwrap();
        assert_eq!(dir, win_dir);
        assert!(files.is_empty());
        assert_eq!(
            detect_binary_name(Platform::Windows, &project, &dir, &files).as_deref(),
            Some("Demo Electron")
        );

        let (dir, files) =
            ElectronAppBuilder::locate_unpacked_output(&project, Platform::Linux, &x64_cfg)
                .unwrap();
        assert_eq!(dir, linux_dir);
        assert!(files.is_empty());
        assert_eq!(
            detect_binary_name(Platform::Linux, &project, &dir, &files).as_deref(),
            Some("demo-electron")
        );
    }
}
