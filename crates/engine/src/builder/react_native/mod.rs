//! React Native mobile application builder.
//!
//! Detects React Native projects from `package.json`, and encapsulates:
//! - **Android (`apk`, `aab`)**: Gradle builds inside `android/` (`./gradlew`
//!   or `gradlew.bat`), collecting APK/AAB outputs and Gradle metadata.
//! - **iOS (`ipa`)**: Xcode archive + export builds inside `ios/`,
//!   auto-discovering `.xcworkspace` (CocoaPods) or `.xcodeproj` and scheme.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use fastforge_core::{BuildConfig, BuildError, BuildResult, Platform};
use glob::glob;
use serde_json::{Map, Value};

use crate::builder::electron::package_json_has_dependency;
use crate::builder::xcode::helpers::{extract_optional_str, run};

// ─── ReactNativeProject ──────────────────────────────────────────────────────

/// Metadata and native project paths of a React Native application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactNativeProject {
    pub package_json: PathBuf,
    pub project_dir: PathBuf,
    pub name: String,
    pub display_name: String,
    pub version: String,
    pub android_dir: PathBuf,
    pub ios_dir: PathBuf,
}

/// Android metadata extracted from `android/<module>/build.gradle[.kts]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AndroidGradleMetadata {
    pub application_id: String,
    pub version_name: String,
    pub version_code: String,
}

/// Xcode project or workspace container discovered for iOS builds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XcodeContainer {
    Workspace(PathBuf),
    Project(PathBuf),
}

impl XcodeContainer {
    pub fn flag(&self) -> &'static str {
        match self {
            Self::Workspace(_) => "-workspace",
            Self::Project(_) => "-project",
        }
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::Workspace(p) | Self::Project(p) => p,
        }
    }

    pub fn stem(&self) -> Option<&str> {
        self.path().file_stem().and_then(|s| s.to_str())
    }
}

/// Returns `true` when `project_dir/package.json` declares a `react-native`
/// dependency.
pub fn is_react_native_project(project_dir: &Path) -> bool {
    let manifest_path = project_dir.join("package.json");
    let Ok(content) = std::fs::read_to_string(&manifest_path) else {
        return false;
    };
    let Ok(json) = serde_json::from_str::<Value>(&content) else {
        return false;
    };
    package_json_has_dependency(&json, "react-native")
        || json
            .get("peerDependencies")
            .and_then(Value::as_object)
            .is_some_and(|map| map.contains_key("react-native"))
}

impl ReactNativeProject {
    /// Resolves the React Native project from `package.json` (or
    /// `package-json` build arg) and optional `app.json`.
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
        let pkg_json: Value = serde_json::from_str(&content).map_err(|e| {
            BuildError::Parse(format!("Failed to parse {}: {e}", package_json.display()))
        })?;

        let project_dir = package_json
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();

        let app_json = std::fs::read_to_string(project_dir.join("app.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());

        let app_json_name = app_json.as_ref().and_then(|v| {
            v.get("name").and_then(Value::as_str).or_else(|| {
                v.get("expo")
                    .and_then(|e| e.get("name"))
                    .and_then(Value::as_str)
            })
        });
        let pkg_name = pkg_json.get("name").and_then(Value::as_str);

        let name = app_json_name
            .or(pkg_name)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("ReactNativeApp")
            .to_string();

        let display_name = app_json
            .as_ref()
            .and_then(|v| v.get("displayName").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| name.clone());

        let version = extract_optional_str(config, "build-name")
            .or_else(|| extract_optional_str(config, "version"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|v| v.strip_prefix('v').unwrap_or(v).to_string())
            .or_else(|| {
                pkg_json
                    .get("version")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| "0.1.0".to_string());

        let android_dir = extract_optional_str(config, "android-dir")
            .map(|p| resolve_project_path(&project_dir, Path::new(p)))
            .unwrap_or_else(|| project_dir.join("android"));
        let ios_dir = extract_optional_str(config, "ios-dir")
            .map(|p| resolve_project_path(&project_dir, Path::new(p)))
            .unwrap_or_else(|| project_dir.join("ios"));

        Ok(Self {
            package_json: package_json.to_path_buf(),
            project_dir,
            name,
            display_name,
            version,
            android_dir,
            ios_dir,
        })
    }

    /// Reads Android `applicationId`, `versionName`, and `versionCode` from
    /// `android/<module>/build.gradle` or `build.gradle.kts`, falling back to
    /// `package.json` metadata when absent.
    pub fn read_android_metadata(&self, module: &str) -> AndroidGradleMetadata {
        let module_dir = self.android_dir.join(module);
        let content = ["build.gradle.kts", "build.gradle"]
            .iter()
            .map(|file| module_dir.join(file))
            .find_map(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default();

        parse_android_gradle_metadata(&content, &self.name, &self.version)
    }

    /// Resolves the iOS `.xcworkspace` or `.xcodeproj` container from `config`
    /// or by scanning `ios_dir`.
    pub fn resolve_ios_container(
        &self,
        config: &BuildConfig,
    ) -> Result<XcodeContainer, BuildError> {
        if let Some(ws) = extract_optional_str(config, "workspace")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(XcodeContainer::Workspace(resolve_project_path(
                &self.project_dir,
                Path::new(ws),
            )));
        }
        if let Some(proj) = extract_optional_str(config, "project")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let path = resolve_project_path(&self.project_dir, Path::new(proj));
            if path.extension().is_some_and(|e| e == "xcworkspace") {
                return Ok(XcodeContainer::Workspace(path));
            }
            return Ok(XcodeContainer::Project(path));
        }

        if !self.ios_dir.is_dir() {
            return Err(BuildError::ArtifactNotFound(format!(
                "React Native iOS directory not found at {}",
                self.ios_dir.display()
            )));
        }

        let mut workspaces = Vec::new();
        let mut projects = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.ios_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let file_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                if path.extension().is_some_and(|e| e == "xcworkspace") {
                    workspaces.push(path);
                } else if path.extension().is_some_and(|e| e == "xcodeproj")
                    && !file_name.eq_ignore_ascii_case("Pods.xcodeproj")
                {
                    projects.push(path);
                }
            }
        }
        workspaces.sort();
        projects.sort();

        if let Some(ws) = workspaces.into_iter().next() {
            return Ok(XcodeContainer::Workspace(ws));
        }
        if let Some(proj) = projects.into_iter().next() {
            return Ok(XcodeContainer::Project(proj));
        }

        Err(BuildError::ArtifactNotFound(format!(
            "No `.xcworkspace` or `.xcodeproj` found in {}. Pass `workspace=<path>` or `project=<path>`.",
            self.ios_dir.display()
        )))
    }

    /// Resolves the Xcode scheme name from `config`, the container stem, or
    /// `self.name`.
    pub fn resolve_ios_scheme(&self, container: &XcodeContainer, config: &BuildConfig) -> String {
        extract_optional_str(config, "scheme")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| container.stem().map(ToOwned::to_owned))
            .unwrap_or_else(|| self.name.clone())
    }
}

// ─── ReactNativeAppBuilder ───────────────────────────────────────────────────

/// Builds React Native applications for Android (`apk`, `aab`) via Gradle and
/// iOS (`ipa`) via `xcodebuild`.
#[derive(Default)]
pub struct ReactNativeAppBuilder;

impl ReactNativeAppBuilder {
    /// Whether `platform` can be built on this host.
    pub fn is_supported_on_current_platform(platform: Platform) -> bool {
        match platform {
            Platform::Android => true,
            Platform::IOS => Platform::current() == Some(Platform::MacOS),
            _ => false,
        }
    }

    /// Computes the Android Gradle task (e.g. `:app:assembleRelease` or
    /// `:app:bundleProdRelease`) for `target` (`"apk"` or `"aab"`).
    pub fn android_gradle_task(
        target: &str,
        config: &BuildConfig,
    ) -> Result<(String, String), BuildError> {
        let verb = match target {
            "apk" => "assemble",
            "aab" => "bundle",
            other => {
                return Err(BuildError::UnsupportedBuilder(format!(
                    "React Native Android builder only supports `apk` and `aab`, got `{other}`"
                )));
            }
        };
        let module = extract_optional_str(config, "module")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("app")
            .to_string();
        let build_type = capitalise(android_build_mode(config));
        let variant = if let Some(flavor) = config.flavor() {
            format!("{}{}", capitalise(flavor), build_type)
        } else {
            build_type
        };
        Ok((module.clone(), format!(":{module}:{verb}{variant}")))
    }

    /// Computes the expected output directory and glob pattern for an Android
    /// React Native build.
    pub fn android_output_pattern(
        android_dir: &Path,
        module: &str,
        target: &str,
        config: &BuildConfig,
    ) -> (PathBuf, String) {
        let mode = android_build_mode(config);
        let outputs_dir = android_dir.join(module).join("build").join("outputs");
        if target == "aab" {
            let dir = if let Some(flavor) = config.flavor() {
                outputs_dir.join("bundle").join(format!(
                    "{}{}",
                    flavor.to_lowercase(),
                    capitalise(mode)
                ))
            } else {
                outputs_dir.join("bundle").join(mode)
            };
            let pattern = format!("{}/*.aab", glob_path(&dir));
            (dir, pattern)
        } else {
            let dir = outputs_dir.join("apk");
            let pattern = if let Some(flavor) = config.flavor() {
                format!(
                    "{}/{}/{}/*.apk",
                    glob_path(&dir),
                    flavor.to_lowercase(),
                    mode
                )
            } else {
                format!("{}/{}/*.apk", glob_path(&dir), mode)
            };
            (dir, pattern)
        }
    }

    /// Computes the `xcodebuild archive` arguments for a React Native iOS build.
    pub fn ios_archive_arguments(
        container: &XcodeContainer,
        scheme: &str,
        archive_path: &Path,
        config: &BuildConfig,
    ) -> Result<Vec<String>, BuildError> {
        let configuration = extract_optional_str(config, "configuration").unwrap_or("Release");
        let mut args = vec![
            "archive".to_string(),
            container.flag().to_string(),
            container.path().to_string_lossy().to_string(),
            "-scheme".to_string(),
            scheme.to_string(),
            "-configuration".to_string(),
            configuration.to_string(),
            "-archivePath".to_string(),
            archive_path.to_string_lossy().to_string(),
        ];

        if let Some(ddp) = extract_optional_str(config, "derived-data-path") {
            args.extend(["-derivedDataPath".to_string(), ddp.to_string()]);
        }
        if let Some(xcconfig) = extract_optional_str(config, "xcconfig-override") {
            args.extend(["-xcconfig".to_string(), xcconfig.to_string()]);
        }

        let mut has_marketing_version = false;
        let mut has_project_version = false;
        if let Some(settings) = config.arguments.get("build-settings") {
            let map = settings.as_object().ok_or_else(|| {
                BuildError::InvalidArgument(
                    "`build-settings` must be an object of KEY to VALUE pairs".to_string(),
                )
            })?;
            for (key, value) in map {
                if key == "MARKETING_VERSION" {
                    has_marketing_version = true;
                } else if key == "CURRENT_PROJECT_VERSION" {
                    has_project_version = true;
                }
                let val = value
                    .as_str()
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| value.to_string());
                args.push(format!("{key}={val}"));
            }
        }

        if !has_marketing_version
            && let Some(build_name) = extract_optional_str(config, "build-name")
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            args.push(format!("MARKETING_VERSION={build_name}"));
        }
        if !has_project_version
            && let Some(build_number) = extract_optional_str(config, "build-number")
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            args.push(format!("CURRENT_PROJECT_VERSION={build_number}"));
        }

        if let Some(flags) = config
            .arguments
            .get("extra-flags")
            .and_then(Value::as_array)
        {
            args.extend(
                flags
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned),
            );
        }

        Ok(args)
    }

    /// Builds a React Native Android artifact (`apk` or `aab`).
    pub fn build_android(
        &self,
        target: &str,
        arguments: Map<String, Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<(BuildResult, ReactNativeProject, AndroidGradleMetadata), BuildError> {
        let config = BuildConfig::new(arguments);
        let project = ReactNativeProject::from_config(&config)?;

        if !project.android_dir.is_dir() {
            return Err(BuildError::ArtifactNotFound(format!(
                "React Native Android directory not found at {}",
                project.android_dir.display()
            )));
        }

        let (module, task) = Self::android_gradle_task(target, &config)?;
        let extra_args = collect_gradle_extra_args(&config);
        let wrapper = resolve_gradle_wrapper(&project.android_dir);

        let start = Instant::now();
        let mut cmd = Command::new(&wrapper);
        cmd.arg(&task)
            .args(&extra_args)
            .current_dir(&project.android_dir);
        if let Some(env) = &environment {
            cmd.envs(env);
        }
        run(&mut cmd)?;

        let (output_directory, pattern) =
            Self::android_output_pattern(&project.android_dir, &module, target, &config);
        let output_files = resolve_glob(&pattern)?;
        if output_files.is_empty() {
            return Err(BuildError::ArtifactNotFound(format!(
                "No React Native Android artifacts found matching `{pattern}`"
            )));
        }

        let metadata = project.read_android_metadata(&module);
        let result = BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms: start.elapsed().as_millis(),
            platform: Platform::Android,
            target: Some(target.to_string()),
        };
        Ok((result, project, metadata))
    }

    /// Builds a React Native iOS artifact (`ipa`).
    pub fn build_ios(
        &self,
        arguments: Map<String, Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<(BuildResult, ReactNativeProject), BuildError> {
        if !Self::is_supported_on_current_platform(Platform::IOS) {
            return Err(BuildError::UnsupportedPlatform(
                "React Native iOS builds require a macOS host".to_string(),
            ));
        }

        let config = BuildConfig::new(arguments);
        let project = ReactNativeProject::from_config(&config)?;
        let container = project.resolve_ios_container(&config)?;
        let scheme = project.resolve_ios_scheme(&container, &config);

        let archive_path = extract_optional_str(&config, "archive-path")
            .map(|p| resolve_project_path(&project.project_dir, Path::new(p)))
            .unwrap_or_else(|| project.ios_dir.join(format!("build/{scheme}.xcarchive")));
        let export_path = extract_optional_str(&config, "export-path")
            .map(|p| resolve_project_path(&project.project_dir, Path::new(p)))
            .unwrap_or_else(|| project.ios_dir.join("build/ipa"));

        if let Some(parent) = archive_path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::create_dir_all(&export_path).ok();

        let archive_args =
            Self::ios_archive_arguments(&container, &scheme, &archive_path, &config)?;

        let start = Instant::now();
        let mut archive_cmd = Command::new("xcodebuild");
        archive_cmd.args(&archive_args);
        if let Some(env) = &environment {
            archive_cmd.envs(env);
        }
        run(&mut archive_cmd)?;

        let export_plist = resolve_ios_export_options_plist(&project, &config)?;
        let mut export_cmd = Command::new("xcodebuild");
        export_cmd.args([
            "-exportArchive",
            "-archivePath",
            &archive_path.to_string_lossy(),
            "-exportPath",
            &export_path.to_string_lossy(),
            "-exportOptionsPlist",
            &export_plist.to_string_lossy(),
        ]);
        if let Some(env) = &environment {
            export_cmd.envs(env);
        }
        run(&mut export_cmd)?;

        let mut ipas = resolve_glob(&format!("{}/*.ipa", export_path.display()))?;
        ipas.sort_by(|a, b| {
            let am = a.metadata().and_then(|m| m.modified()).ok();
            let bm = b.metadata().and_then(|m| m.modified()).ok();
            bm.cmp(&am)
        });
        let output_files: Vec<PathBuf> = ipas.into_iter().take(1).collect();
        if output_files.is_empty() {
            return Err(BuildError::ArtifactNotFound(format!(
                "No .ipa found in '{}'. Check your archive/export configuration.",
                export_path.display()
            )));
        }

        let result = BuildResult {
            config,
            output_directory: export_path,
            output_files,
            duration_ms: start.elapsed().as_millis(),
            platform: Platform::IOS,
            target: Some("ipa".to_string()),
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

fn android_build_mode(config: &BuildConfig) -> &'static str {
    let is_debug = match config.arguments.get("debug") {
        Some(Value::Bool(true)) | Some(Value::Null) => true,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true"),
        _ => false,
    };
    if is_debug {
        "debug"
    } else {
        config.mode().as_str()
    }
}

fn capitalise(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn resolve_gradle_wrapper(android_dir: &Path) -> PathBuf {
    let wrapper_name = if cfg!(target_os = "windows") {
        "gradlew.bat"
    } else {
        "gradlew"
    };
    let candidate = android_dir.join(wrapper_name);
    if candidate.is_file() {
        candidate
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from(format!("./{wrapper_name}")))
    } else {
        PathBuf::from("gradle")
    }
}

fn collect_gradle_extra_args(config: &BuildConfig) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(Value::Object(props)) = config.arguments.get("gradle-property") {
        for (k, v) in props {
            let val = v
                .as_str()
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| v.to_string());
            args.push(format!("-P{k}={val}"));
        }
    }
    if let Some(Value::Object(props)) = config.arguments.get("system-property") {
        for (k, v) in props {
            let val = v
                .as_str()
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| v.to_string());
            args.push(format!("-D{k}={val}"));
        }
    }
    if let Some(flags) = config
        .arguments
        .get("extra-flags")
        .and_then(Value::as_array)
    {
        args.extend(
            flags
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned),
        );
    }
    args
}

fn glob_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn resolve_glob(pattern: &str) -> Result<Vec<PathBuf>, BuildError> {
    let mut output: Vec<PathBuf> = glob(pattern)
        .map_err(|e| BuildError::Parse(format!("Invalid glob pattern '{pattern}': {e}")))?
        .filter_map(Result::ok)
        .collect();
    output.sort();
    Ok(output)
}

fn resolve_ios_export_options_plist(
    project: &ReactNativeProject,
    config: &BuildConfig,
) -> Result<PathBuf, BuildError> {
    if let Some(plist) = extract_optional_str(config, "export-options-plist")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(resolve_project_path(&project.project_dir, Path::new(plist)));
    }

    let default_plist = project.ios_dir.join("ExportOptions.plist");
    if default_plist.is_file() && extract_optional_str(config, "export-method").is_none() {
        return Ok(default_plist);
    }

    let method = extract_optional_str(config, "export-method")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("app-store-connect");

    let tmp_plist = std::env::temp_dir().join("fastforge_rn_export_options.plist");
    let plist_content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>method</key>
    <string>{method}</string>
    <key>signingStyle</key>
    <string>automatic</string>
</dict>
</plist>
"#
    );
    std::fs::write(&tmp_plist, plist_content)
        .map_err(|e| BuildError::Io(format!("Failed to write export options plist: {e}")))?;
    Ok(tmp_plist)
}

/// Extracts `applicationId`, `versionName`, and `versionCode` from either
/// Groovy (`build.gradle`) or Kotlin DSL (`build.gradle.kts`).
pub fn parse_android_gradle_metadata(
    content: &str,
    default_name: &str,
    default_version: &str,
) -> AndroidGradleMetadata {
    let application_id =
        extract_gradle_string_prop(content, "applicationId").unwrap_or_else(|| default_name.into());
    let version_name = extract_gradle_string_prop(content, "versionName")
        .unwrap_or_else(|| default_version.into());
    let version_code =
        extract_gradle_number_prop(content, "versionCode").unwrap_or_else(|| "1".into());

    AndroidGradleMetadata {
        application_id,
        version_name,
        version_code,
    }
}

fn extract_gradle_string_prop(content: &str, key: &str) -> Option<String> {
    for raw_line in content.lines() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        if !rest.starts_with(|c: char| c.is_whitespace() || c == '=') {
            continue;
        }
        let rhs = rest.trim().strip_prefix('=').unwrap_or(rest).trim();
        let unquoted = rhs.trim_matches('"').trim_matches('\'').trim();
        if !unquoted.is_empty() {
            return Some(unquoted.to_string());
        }
    }
    None
}

fn extract_gradle_number_prop(content: &str, key: &str) -> Option<String> {
    for raw_line in content.lines() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        if !rest.starts_with(|c: char| c.is_whitespace() || c == '=') {
            continue;
        }
        let rhs = rest.trim().strip_prefix('=').unwrap_or(rest).trim();
        let digits: String = rhs.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }
    None
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detects_react_native_project_and_loads_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"name":"rn-demo","version":"1.4.2","dependencies":{"react":"19.0.0","react-native":"0.79.0"}}"#,
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("app.json"),
            r#"{"name":"RnDemo","displayName":"RN Demo"}"#,
        )
        .unwrap();

        assert!(is_react_native_project(tmp.path()));
        let cfg = BuildConfig::new(Map::new());
        let project = ReactNativeProject::load(&tmp.path().join("package.json"), &cfg).unwrap();
        assert_eq!(project.name, "RnDemo");
        assert_eq!(project.display_name, "RN Demo");
        assert_eq!(project.version, "1.4.2");
        assert_eq!(project.android_dir, tmp.path().join("android"));
        assert_eq!(project.ios_dir, tmp.path().join("ios"));
    }

    #[test]
    fn computes_android_gradle_tasks_and_output_patterns() {
        let cfg = BuildConfig::new(Map::new());
        assert_eq!(
            ReactNativeAppBuilder::android_gradle_task("apk", &cfg).unwrap(),
            ("app".into(), ":app:assembleRelease".into())
        );
        assert_eq!(
            ReactNativeAppBuilder::android_gradle_task("aab", &cfg).unwrap(),
            ("app".into(), ":app:bundleRelease".into())
        );

        let mut args = Map::new();
        args.insert("flavor".into(), json!("prod"));
        args.insert("debug".into(), json!(true));
        let flavored = BuildConfig::new(args);
        assert_eq!(
            ReactNativeAppBuilder::android_gradle_task("aab", &flavored).unwrap(),
            ("app".into(), ":app:bundleProdDebug".into())
        );

        let (dir, pat) = ReactNativeAppBuilder::android_output_pattern(
            Path::new("android"),
            "app",
            "apk",
            &flavored,
        );
        assert_eq!(dir, PathBuf::from("android/app/build/outputs/apk"));
        assert_eq!(pat, "android/app/build/outputs/apk/prod/debug/*.apk");

        let tmp = tempfile::tempdir().unwrap();
        let android_dir = tmp.path().join("android");
        let apk_file = android_dir
            .join("app")
            .join("build")
            .join("outputs")
            .join("apk")
            .join("prod")
            .join("debug")
            .join("app-prod-debug.apk");
        std::fs::create_dir_all(apk_file.parent().unwrap()).unwrap();
        std::fs::write(&apk_file, b"apk").unwrap();

        let (_, real_pat) =
            ReactNativeAppBuilder::android_output_pattern(&android_dir, "app", "apk", &flavored);
        assert_eq!(resolve_glob(&real_pat).unwrap(), vec![apk_file]);

        let aab_file = android_dir
            .join("app")
            .join("build")
            .join("outputs")
            .join("bundle")
            .join("prodDebug")
            .join("app-prod-debug.aab");
        std::fs::create_dir_all(aab_file.parent().unwrap()).unwrap();
        std::fs::write(&aab_file, b"aab").unwrap();

        let (aab_dir, aab_pat) =
            ReactNativeAppBuilder::android_output_pattern(&android_dir, "app", "aab", &flavored);
        assert_eq!(
            aab_dir,
            android_dir
                .join("app")
                .join("build")
                .join("outputs")
                .join("bundle")
                .join("prodDebug")
        );
        assert_eq!(resolve_glob(&aab_pat).unwrap(), vec![aab_file]);
    }

    #[test]
    fn parses_groovy_and_kotlin_gradle_metadata() {
        let groovy = r#"
android {
    defaultConfig {
        applicationId "com.example.rndemo"
        versionCode 42
        versionName "2.3.1"
    }
}
"#;
        let meta = parse_android_gradle_metadata(groovy, "fallback", "0.1.0");
        assert_eq!(meta.application_id, "com.example.rndemo");
        assert_eq!(meta.version_name, "2.3.1");
        assert_eq!(meta.version_code, "42");

        let kotlin = r#"
android {
    defaultConfig {
        applicationId = "com.example.kts"
        versionCode = 7
        versionName = "1.0.5"
    }
}
"#;
        let meta = parse_android_gradle_metadata(kotlin, "fallback", "0.1.0");
        assert_eq!(meta.application_id, "com.example.kts");
        assert_eq!(meta.version_name, "1.0.5");
        assert_eq!(meta.version_code, "7");
    }

    #[test]
    fn prefers_xcworkspace_over_xcodeproj_and_builds_archive_args() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"name":"rn-demo","version":"1.0.0","dependencies":{"react-native":"0.79.0"}}"#,
        )
        .unwrap();
        let ios = tmp.path().join("ios");
        std::fs::create_dir_all(ios.join("RnDemo.xcworkspace")).unwrap();
        std::fs::create_dir_all(ios.join("RnDemo.xcodeproj")).unwrap();
        std::fs::create_dir_all(ios.join("Pods.xcodeproj")).unwrap();

        let mut args = Map::new();
        args.insert("build-name".into(), json!("1.2.3"));
        args.insert("build-number".into(), json!("9"));
        args.insert(
            "build-settings".into(),
            json!({"CODE_SIGNING_ALLOWED": "NO"}),
        );
        let cfg = BuildConfig::new(args);
        let project = ReactNativeProject::load(&tmp.path().join("package.json"), &cfg).unwrap();

        let container = project.resolve_ios_container(&cfg).unwrap();
        assert_eq!(
            container,
            XcodeContainer::Workspace(ios.join("RnDemo.xcworkspace"))
        );
        let scheme = project.resolve_ios_scheme(&container, &cfg);
        assert_eq!(scheme, "RnDemo");

        let archive_args = ReactNativeAppBuilder::ios_archive_arguments(
            &container,
            &scheme,
            &ios.join("build/RnDemo.xcarchive"),
            &cfg,
        )
        .unwrap();
        assert!(archive_args.contains(&"-workspace".to_string()));
        assert!(archive_args.contains(&"-scheme".to_string()));
        assert!(archive_args.contains(&"RnDemo".to_string()));
        assert!(archive_args.contains(&"MARKETING_VERSION=1.2.3".to_string()));
        assert!(archive_args.contains(&"CURRENT_PROJECT_VERSION=9".to_string()));
        assert!(archive_args.contains(&"CODE_SIGNING_ALLOWED=NO".to_string()));
    }
}
