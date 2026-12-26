//! Native CMake and Qt desktop applications built with `cmake` (`--build`,
//! optional `--install`, and optional `macdeployqt` / `windeployqt` /
//! `linuxdeployqt`).
//!
//! Detects `CMakeLists.txt`, parses `project(<Name> VERSION <x.y.z>)` and Qt
//! usage, runs CMake configure/build/(optional install), optionally deploys Qt
//! runtime libraries, and stages the result via [`crate::builder::desktop_staging`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use fastforge_core::{BuildConfig, BuildError, BuildResult, Platform, ProjectSettings};
use serde_json::{Map, Value};

use crate::builder::desktop_staging::{
    DesktopAppMeta, bool_flag, is_desktop_supported_on_current_platform, normalized_architecture,
    sign_macos_bundle_if_configured, stage_desktop_binary_without_signing,
    stage_desktop_directory_without_signing,
};
use crate::builder::xcode::helpers::{extract_optional_str, run};

/// Returns `true` when `dir` contains a root `CMakeLists.txt`.
pub fn is_cmake_project(dir: &Path) -> bool {
    dir.join("CMakeLists.txt").is_file()
}

/// Metadata parsed from `CMakeLists.txt` and optional build arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CMakeProject {
    pub source_dir: PathBuf,
    pub cmake_lists: PathBuf,
    pub app_name: String,
    pub binary_name: String,
    pub version: String,
    pub uses_qt: bool,
    pub has_install_rules: bool,
}

impl CMakeProject {
    /// Resolves the CMake project from `source-dir` / `cmake-lists` build
    /// arguments (defaulting to `./CMakeLists.txt`).
    pub fn from_config(config: &BuildConfig) -> Result<Self, BuildError> {
        let cmake_lists = if let Some(explicit) = extract_optional_str(config, "cmake-lists") {
            PathBuf::from(explicit)
        } else if let Some(source_dir) = extract_optional_str(config, "source-dir") {
            PathBuf::from(source_dir).join("CMakeLists.txt")
        } else {
            PathBuf::from("CMakeLists.txt")
        };
        Self::load(&cmake_lists, config)
    }

    pub fn load(cmake_lists: &Path, config: &BuildConfig) -> Result<Self, BuildError> {
        let content = std::fs::read_to_string(cmake_lists).map_err(|e| {
            BuildError::ArtifactNotFound(format!("Failed to read {}: {e}", cmake_lists.display()))
        })?;
        let source_dir = cmake_lists
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();

        let (parsed_name, parsed_version) = parse_cmake_project_decl(&content);
        let fallback_name = source_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty() && n != ".")
            .unwrap_or_else(|| "app".to_string());

        let app_name = extract_optional_str(config, "app-name")
            .map(ToOwned::to_owned)
            .or(parsed_name)
            .unwrap_or(fallback_name);
        let binary_name = extract_optional_str(config, "bin")
            .or_else(|| extract_optional_str(config, "target"))
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| app_name.clone());
        let version = extract_optional_str(config, "version")
            .map(|v| v.trim().strip_prefix('v').unwrap_or(v.trim()).to_string())
            .or(parsed_version)
            .unwrap_or_else(|| "0.1.0".to_string());

        let uses_qt = detect_qt_usage(&content);
        let has_install_rules = detect_install_rules(&content);

        Ok(Self {
            source_dir,
            cmake_lists: cmake_lists.to_path_buf(),
            app_name,
            binary_name,
            version,
            uses_qt,
            has_install_rules,
        })
    }

    pub fn desktop_meta(&self) -> DesktopAppMeta {
        DesktopAppMeta {
            app_name: self.app_name.clone(),
            binary_name: self.binary_name.clone(),
            version: self.version.clone(),
        }
    }
}

/// Parses `project(<Name> ... VERSION <ver> ...)` from `CMakeLists.txt`.
pub fn parse_cmake_project_decl(content: &str) -> (Option<String>, Option<String>) {
    let stripped = strip_cmake_comments(content);
    let lower = stripped.to_ascii_lowercase();
    let mut offset = 0usize;
    while let Some(rel) = lower[offset..].find("project") {
        let pos = offset + rel;
        let boundary_before = pos == 0
            || !stripped.as_bytes()[pos - 1].is_ascii_alphanumeric()
                && stripped.as_bytes()[pos - 1] != b'_';
        let after_kw = &stripped[pos + "project".len()..];
        let trimmed = after_kw.trim_start();
        if boundary_before
            && let Some(inner_start) = trimmed.strip_prefix('(')
            && let Some(close) = inner_start.find(')')
        {
            let args = tokenize_cmake_args(&inner_start[..close]);
            let name = args
                .first()
                .cloned()
                .filter(|s| !s.is_empty() && !s.starts_with("${"));
            let version = args
                .windows(2)
                .find(|pair| pair[0].eq_ignore_ascii_case("VERSION"))
                .map(|pair| pair[1].clone())
                .filter(|s| !s.is_empty() && !s.starts_with("${"));
            return (name, version);
        }
        offset = pos + "project".len();
    }
    (None, None)
}

fn detect_qt_usage(content: &str) -> bool {
    let lower = strip_cmake_comments(content).to_ascii_lowercase();
    lower.contains("find_package(qt6")
        || lower.contains("find_package(qt5")
        || lower.contains("find_package(qt ")
        || lower.contains("qt_add_executable")
        || lower.contains("qt6_add_executable")
        || lower.contains("qt5_add_executable")
        || lower.contains("qt::widgets")
        || lower.contains("qt6::widgets")
        || lower.contains("qt5::widgets")
        || lower.contains("qt::quick")
        || lower.contains("qt6::quick")
}

fn detect_install_rules(content: &str) -> bool {
    let lower = strip_cmake_comments(content).to_ascii_lowercase();
    lower.lines().any(|line| {
        let t = line.trim_start();
        t.starts_with("install(") || t.starts_with("install (")
    })
}

fn strip_cmake_comments(content: &str) -> String {
    content
        .lines()
        .map(|line| line.split('#').next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

fn tokenize_cmake_args(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in raw.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Builds a CMake / Qt desktop application and stages its output for
/// `fastforge_engine::packager`.
#[derive(Default)]
pub struct CMakeAppBuilder;

impl CMakeAppBuilder {
    pub fn is_supported_on_current_platform(platform: Platform) -> bool {
        is_desktop_supported_on_current_platform(platform)
    }

    pub fn architecture(config: &BuildConfig) -> &'static str {
        normalized_architecture(extract_optional_str(config, "arch"))
    }

    pub fn build_directory(platform: Platform, config: &BuildConfig) -> PathBuf {
        if let Some(dir) = extract_optional_str(config, "build-dir") {
            return PathBuf::from(dir);
        }
        PathBuf::from("build").join("cmake").join(format!(
            "{}-{}",
            platform.as_str(),
            Self::architecture(config)
        ))
    }

    pub fn staging_directory(platform: Platform, config: &BuildConfig) -> PathBuf {
        PathBuf::from("build")
            .join("fastforge")
            .join(platform.as_str())
            .join(Self::architecture(config))
    }

    /// Computes the `cmake` configure CLI arguments.
    pub fn configure_arguments(
        project: &CMakeProject,
        build_dir: &Path,
        config: &BuildConfig,
    ) -> Result<Vec<String>, BuildError> {
        let mut args = Vec::new();
        let build_type = build_type_from(config);

        if let Some(preset) = extract_optional_str(config, "preset") {
            args.extend(["--preset".to_string(), preset.to_string()]);
        } else {
            args.extend([
                "-S".to_string(),
                project.source_dir.display().to_string(),
                "-B".to_string(),
                build_dir.display().to_string(),
            ]);
            if let Some(generator) = extract_optional_str(config, "generator") {
                args.extend(["-G".to_string(), generator.to_string()]);
            }
            args.push(format!("-DCMAKE_BUILD_TYPE={build_type}"));
        }

        if let Some(defines) = config.arguments.get("defines") {
            match defines {
                Value::Object(map) => {
                    let mut keys: Vec<&String> = map.keys().collect();
                    keys.sort();
                    for key in keys {
                        let val = match &map[key] {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        };
                        args.push(format!("-D{key}={val}"));
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        let Some(entry) = item.as_str().map(str::trim).filter(|s| !s.is_empty())
                        else {
                            return Err(BuildError::InvalidArgument(format!(
                                "`defines` entries must be non-empty strings, got {item}"
                            )));
                        };
                        if entry.starts_with("-D") {
                            args.push(entry.to_string());
                        } else {
                            args.push(format!("-D{entry}"));
                        }
                    }
                }
                Value::Null => {}
                other => {
                    return Err(BuildError::InvalidArgument(format!(
                        "`defines` must be an object or array of strings, got {other}"
                    )));
                }
            }
        }

        if let Some(extra) = extract_string_array(config, "configure-args")? {
            args.extend(extra);
        }

        Ok(args)
    }

    /// Computes the `cmake --build` CLI arguments.
    pub fn build_arguments(
        build_dir: &Path,
        config: &BuildConfig,
    ) -> Result<Vec<String>, BuildError> {
        let mut args = vec!["--build".to_string()];
        let build_type = build_type_from(config);

        if let Some(preset) = extract_optional_str(config, "build-preset")
            .or_else(|| extract_optional_str(config, "preset"))
        {
            args.extend(["--preset".to_string(), preset.to_string()]);
        } else {
            args.push(build_dir.display().to_string());
            args.extend(["--config".to_string(), build_type]);
        }

        if let Some(target) = extract_optional_str(config, "target") {
            args.extend(["--target".to_string(), target.to_string()]);
        }

        if bool_flag(config, "parallel", true)? {
            args.push("--parallel".to_string());
        }

        if let Some(extra) = extract_string_array(config, "build-args")? {
            args.extend(extra);
        }
        if let Some(extra) = extract_string_array(config, "extra-flags")? {
            args.extend(extra);
        }

        Ok(args)
    }

    /// Computes the `cmake --install` CLI arguments.
    pub fn install_arguments(
        build_dir: &Path,
        install_prefix: &Path,
        config: &BuildConfig,
    ) -> Vec<String> {
        vec![
            "--install".to_string(),
            build_dir.display().to_string(),
            "--config".to_string(),
            build_type_from(config),
            "--prefix".to_string(),
            install_prefix.display().to_string(),
        ]
    }

    /// Builds the CMake / Qt project for `platform` and stages its output for
    /// `fastforge_engine::packager`.
    pub fn build(
        &self,
        platform: Platform,
        arguments: Map<String, Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<(BuildResult, CMakeProject), BuildError> {
        if !Self::is_supported_on_current_platform(platform) {
            return Err(BuildError::UnsupportedPlatform(format!(
                "CMake desktop build for '{}' is not supported on this host",
                platform.as_str()
            )));
        }

        let config = BuildConfig::new(arguments);
        let project = CMakeProject::from_config(&config)?;
        let build_dir = Self::build_directory(platform, &config);
        let staging_dir = Self::staging_directory(platform, &config);
        let cmake_bin = extract_optional_str(&config, "cmake")
            .unwrap_or("cmake")
            .to_string();

        let start = Instant::now();

        // 1. Configure
        let configure_args = Self::configure_arguments(&project, &build_dir, &config)?;
        let mut cfg_cmd = Command::new(&cmake_bin);
        cfg_cmd.args(&configure_args);
        if let Some(env) = &environment {
            cfg_cmd.envs(env);
        }
        run(&mut cfg_cmd)?;

        // 2. Build
        let build_args = Self::build_arguments(&build_dir, &config)?;
        let mut bld_cmd = Command::new(&cmake_bin);
        bld_cmd.args(&build_args);
        if let Some(env) = &environment {
            bld_cmd.envs(env);
        }
        run(&mut bld_cmd)?;

        // 3. Optional `cmake --install`
        let run_install = bool_flag(&config, "install", project.has_install_rules)?;
        let install_prefix = build_dir.join("_fastforge_install");
        let installed_root = if run_install {
            if install_prefix.exists() {
                std::fs::remove_dir_all(&install_prefix).ok();
            }
            let install_args = Self::install_arguments(&build_dir, &install_prefix, &config);
            let mut inst_cmd = Command::new(&cmake_bin);
            inst_cmd.args(&install_args);
            if let Some(env) = &environment {
                inst_cmd.envs(env);
            }
            run(&mut inst_cmd)?;
            Some(install_prefix.clone())
        } else {
            None
        };

        // 4. Stage into standard desktop staging layout
        let settings = ProjectSettings::load().map_err(|e| {
            BuildError::Parse(format!("Failed to load .fastforge/config.yaml: {e}"))
        })?;
        let meta = project.desktop_meta();

        let output_files = stage_cmake_output(
            platform,
            &project,
            &meta,
            &build_dir,
            installed_root.as_deref(),
            &staging_dir,
            &config,
            &settings,
            environment.as_ref(),
        )?;

        // 5. Optional Qt runtime deployment (`macdeployqt` / `windeployqt` / `linuxdeployqt`)
        let qt_deploy_explicit = config.arguments.contains_key("qt-deploy");
        let want_qt_deploy = bool_flag(&config, "qt-deploy", project.uses_qt)?;
        if want_qt_deploy {
            let target_path = if platform == Platform::MacOS {
                output_files
                    .first()
                    .cloned()
                    .unwrap_or_else(|| staging_dir.clone())
            } else {
                let bin = if platform == Platform::Windows {
                    format!("{}.exe", project.binary_name)
                } else {
                    project.binary_name.clone()
                };
                staging_dir.join(bin)
            };
            run_qt_deploy(
                platform,
                &target_path,
                &config,
                qt_deploy_explicit,
                environment.as_ref(),
            )?;
        }

        // 6. Sign the staged macOS `.app` bundle AFTER `macdeployqt` completes
        //    so framework copying and `install_name_tool` rpath rewrites never
        //    invalidate the code signature.
        if platform == Platform::MacOS
            && let Some(app_bundle) = output_files.first()
        {
            sign_macos_bundle_if_configured(app_bundle, &config, environment.as_ref())?;
        }

        let duration_ms = start.elapsed().as_millis();
        Ok((
            BuildResult {
                config,
                platform,
                target: None,
                output_directory: staging_dir,
                output_files,
                duration_ms,
            },
            project,
        ))
    }
}

#[allow(clippy::too_many_arguments)]
fn stage_cmake_output(
    platform: Platform,
    project: &CMakeProject,
    meta: &DesktopAppMeta,
    build_dir: &Path,
    install_prefix: Option<&Path>,
    staging_dir: &Path,
    config: &BuildConfig,
    settings: &ProjectSettings,
    environment: Option<&HashMap<String, String>>,
) -> Result<Vec<PathBuf>, BuildError> {
    let build_type = build_type_from(config);

    // Check for an already-assembled macOS `.app` bundle first.
    if platform == Platform::MacOS
        && let Some(app_bundle) =
            find_macos_app_bundle(&project.binary_name, build_dir, &build_type, install_prefix)
    {
        return stage_desktop_directory_without_signing(
            platform,
            meta,
            &app_bundle,
            staging_dir,
            config,
            settings,
            environment,
        );
    }

    // If `cmake --install` produced a directory tree, flatten `bin/` if the
    // main executable lives under `<prefix>/bin/`, otherwise stage `<prefix>`.
    if let Some(prefix) = install_prefix
        && prefix.is_dir()
    {
        let bin_name = if platform == Platform::Windows {
            format!("{}.exe", project.binary_name)
        } else {
            project.binary_name.clone()
        };
        let source_dir = if prefix.join(&bin_name).is_file() {
            prefix.to_path_buf()
        } else if prefix.join("bin").join(&bin_name).is_file() {
            prefix.join("bin")
        } else {
            prefix.to_path_buf()
        };
        return stage_desktop_directory_without_signing(
            platform,
            meta,
            &source_dir,
            staging_dir,
            config,
            settings,
            environment,
        );
    }

    let binary = locate_cmake_binary(platform, &project.binary_name, build_dir, &build_type)?;
    stage_desktop_binary_without_signing(
        platform,
        meta,
        &binary,
        staging_dir,
        config,
        settings,
        environment,
    )
}

fn find_macos_app_bundle(
    binary_name: &str,
    build_dir: &Path,
    build_type: &str,
    install_prefix: Option<&Path>,
) -> Option<PathBuf> {
    let app_name = format!("{binary_name}.app");
    let mut candidates = Vec::new();
    if let Some(prefix) = install_prefix {
        candidates.push(prefix.join(&app_name));
        candidates.push(prefix.join("bin").join(&app_name));
    }
    candidates.push(build_dir.join(&app_name));
    candidates.push(build_dir.join(build_type).join(&app_name));
    candidates.push(build_dir.join("bin").join(&app_name));
    candidates.into_iter().find(|p| p.is_dir())
}

fn locate_cmake_binary(
    platform: Platform,
    binary_name: &str,
    build_dir: &Path,
    build_type: &str,
) -> Result<PathBuf, BuildError> {
    let file_name = if platform == Platform::Windows {
        format!("{binary_name}.exe")
    } else {
        binary_name.to_string()
    };
    let candidates = [
        build_dir.join(&file_name),
        build_dir.join(build_type).join(&file_name),
        build_dir.join("bin").join(&file_name),
        build_dir.join("bin").join(build_type).join(&file_name),
    ];
    for candidate in &candidates {
        if candidate.is_file() {
            return Ok(candidate.clone());
        }
    }
    Err(BuildError::ArtifactNotFound(format!(
        "Built CMake executable `{file_name}` not found under {} (checked root, {build_type}/, and bin/)",
        build_dir.display()
    )))
}

fn run_qt_deploy(
    platform: Platform,
    target_path: &Path,
    config: &BuildConfig,
    required: bool,
    environment: Option<&HashMap<String, String>>,
) -> Result<(), BuildError> {
    let default_tool = match platform {
        Platform::MacOS => "macdeployqt",
        Platform::Windows => "windeployqt",
        Platform::Linux => "linuxdeployqt",
        _ => return Ok(()),
    };
    let tool = extract_optional_str(config, "qt-deploy-tool").unwrap_or(default_tool);
    let extra = extract_string_array(config, "qt-deploy-args")?.unwrap_or_default();

    let mut cmd = Command::new(tool);
    cmd.arg(target_path);
    if platform == Platform::Windows && !extra.iter().any(|a| a == "--release" || a == "--debug") {
        let mode = if build_type_from(config).eq_ignore_ascii_case("Debug") {
            "--debug"
        } else {
            "--release"
        };
        cmd.arg(mode);
    }
    cmd.args(&extra);
    if let Some(env) = environment {
        cmd.envs(env);
    }

    match cmd.output() {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(BuildError::CommandFailed(format!(
            "{tool} failed: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !required => {
            log::warn!(
                "Qt project detected but `{tool}` was not found in PATH; skipping Qt runtime deployment"
            );
            Ok(())
        }
        Err(e) => Err(BuildError::Io(format!(
            "Failed to run Qt deploy tool `{tool}`: {e}"
        ))),
    }
}

fn build_type_from(config: &BuildConfig) -> String {
    extract_optional_str(config, "build-type")
        .or_else(|| extract_optional_str(config, "config"))
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "Release".to_string())
}

fn extract_string_array(
    config: &BuildConfig,
    key: &str,
) -> Result<Option<Vec<String>>, BuildError> {
    match config.arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Some(s) = item.as_str() else {
                    return Err(BuildError::InvalidArgument(format!(
                        "`{key}` entries must be strings, got {item}"
                    )));
                };
                out.push(s.to_string());
            }
            Ok(Some(out))
        }
        Some(other) => Err(BuildError::InvalidArgument(format!(
            "`{key}` must be an array of strings, got {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_multiline_cmake_project_qt_and_install_rules() {
        let cmake = r#"
cmake_minimum_required(VERSION 3.22)
# project(CommentedOut VERSION 9.9.9)
project(
  QtStudio
  VERSION 2.4.1
  LANGUAGES CXX
)
find_package(Qt6 REQUIRED COMPONENTS Widgets)
qt_add_executable(QtStudio main.cpp)
install(TARGETS QtStudio RUNTIME DESTINATION bin)
"#;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("CMakeLists.txt");
        std::fs::write(&path, cmake).unwrap();

        let project = CMakeProject::load(&path, &BuildConfig::new(Map::new())).unwrap();
        assert_eq!(project.app_name, "QtStudio");
        assert_eq!(project.binary_name, "QtStudio");
        assert_eq!(project.version, "2.4.1");
        assert!(project.uses_qt);
        assert!(project.has_install_rules);
    }

    #[test]
    fn builds_configure_and_build_arguments_with_defines_and_presets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("CMakeLists.txt");
        std::fs::write(&path, "project(Demo VERSION 1.0.0)\n").unwrap();

        let mut args = Map::new();
        args.insert("generator".into(), json!("Ninja"));
        args.insert("build-type".into(), json!("RelWithDebInfo"));
        args.insert("target".into(), json!("demo_gui"));
        args.insert(
            "defines".into(),
            json!({ "CMAKE_PREFIX_PATH": "/opt/qt6", "BUILD_TESTING": "OFF" }),
        );
        args.insert("configure-args".into(), json!(["--fresh"]));
        let config = BuildConfig::new(args);
        let project = CMakeProject::load(&path, &config).unwrap();

        let build_dir = PathBuf::from("build/cmake/linux-x64");
        let cfg_args = CMakeAppBuilder::configure_arguments(&project, &build_dir, &config).unwrap();
        assert!(cfg_args.contains(&"-G".to_string()));
        assert!(cfg_args.contains(&"Ninja".to_string()));
        assert!(cfg_args.contains(&"-DCMAKE_BUILD_TYPE=RelWithDebInfo".to_string()));
        assert!(cfg_args.contains(&"-DBUILD_TESTING=OFF".to_string()));
        assert!(cfg_args.contains(&"-DCMAKE_PREFIX_PATH=/opt/qt6".to_string()));
        assert!(cfg_args.contains(&"--fresh".to_string()));

        let bld_args = CMakeAppBuilder::build_arguments(&build_dir, &config).unwrap();
        assert_eq!(
            bld_args,
            vec![
                "--build",
                "build/cmake/linux-x64",
                "--config",
                "RelWithDebInfo",
                "--target",
                "demo_gui",
                "--parallel"
            ]
        );
    }

    #[test]
    fn rejects_invalid_defines_argument() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("CMakeLists.txt");
        std::fs::write(&path, "project(Demo VERSION 1.0.0)\n").unwrap();

        let mut args = Map::new();
        args.insert("defines".into(), json!(123));
        let config = BuildConfig::new(args);
        let project = CMakeProject::load(&path, &config).unwrap();

        let err = CMakeAppBuilder::configure_arguments(&project, Path::new("build"), &config)
            .unwrap_err();
        assert!(err.to_string().contains("defines"));
    }

    #[test]
    fn stage_cmake_output_defers_macos_signing_until_after_qt_deploy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("CMakeLists.txt");
        std::fs::write(&path, "project(Demo VERSION 1.0.0)\n").unwrap();

        let build_dir = dir.path().join("build");
        let app_src = build_dir.join("Demo.app/Contents/MacOS");
        std::fs::create_dir_all(&app_src).unwrap();
        std::fs::write(app_src.join("Demo"), b"binary").unwrap();

        // Configure a bogus `sign-identity`; if `stage_cmake_output` ran
        // `codesign` eagerly before `macdeployqt`, this call would fail.
        let mut args = Map::new();
        args.insert(
            "sign-identity".into(),
            json!("Developer ID Application: Nonexistent Test Identity"),
        );
        let config = BuildConfig::new(args);
        let project = CMakeProject::load(&path, &config).unwrap();
        let meta = project.desktop_meta();
        let staging_dir = dir.path().join("staging");

        let outputs = stage_cmake_output(
            Platform::MacOS,
            &project,
            &meta,
            &build_dir,
            None,
            &staging_dir,
            &config,
            &ProjectSettings::default(),
            None,
        )
        .unwrap();

        assert_eq!(outputs, vec![staging_dir.join("Demo.app")]);
        assert!(staging_dir.join("Demo.app/Contents/MacOS/Demo").is_file());
    }
}
