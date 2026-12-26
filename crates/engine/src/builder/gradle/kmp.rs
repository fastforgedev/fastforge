//! Kotlin Multiplatform (KMP / Compose Multiplatform) project detection,
//! metadata extraction, and build/staging orchestration.
//!
//! Bridges the Gradle KMP builders (`GradleKmpAndroidApkBuilder`,
//! `GradleKmpAndroidAabBuilder`, `GradleKmpDesktopBuilder`, and
//! `GradleKmpIosFrameworkBuilder`) with `fastforge package` and the
//! `fastforgedev/actions/package` workflow action.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use fastforge_core::{BuildConfig, BuildError, BuildResult, Platform};
use serde_json::{Map, Value};

use crate::builder::desktop_staging::{
    DesktopAppMeta, bool_flag, is_desktop_supported_on_current_platform,
};
use crate::builder::gradle::{
    GradleAppBuilder, collect_gradle_extra_args, module_fs_path, resolve_gradle_task,
};
use crate::builder::xcode::helpers::extract_optional_str;

const KMP_PLUGIN_MARKERS: &[&str] = &[
    "kotlin(\"multiplatform\")",
    "kotlin('multiplatform')",
    "org.jetbrains.kotlin.multiplatform",
    "libs.plugins.kotlinMultiplatform",
    "libs.plugins.kotlin.multiplatform",
    "org.jetbrains.compose",
    "libs.plugins.composeMultiplatform",
    "libs.plugins.jetbrainsCompose",
];

const ANDROID_APP_MARKERS: &[&str] = &[
    "com.android.application",
    "libs.plugins.androidApplication",
    "libs.plugins.android.application",
    "androidTarget(",
    "android {",
];

const DESKTOP_MARKERS: &[&str] = &[
    "compose.desktop",
    "jvm(\"desktop\")",
    "jvm('desktop')",
    "jvm()",
    "nativeDistributions",
];

const IOS_MARKERS: &[&str] = &[
    "iosArm64",
    "iosSimulatorArm64",
    "iosX64",
    "XCFramework",
    "framework {",
];

/// Android metadata extracted from a KMP module's `build.gradle[.kts]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KmpAndroidMetadata {
    pub application_id: String,
    pub version_name: String,
    pub version_code: String,
}

/// Detected Kotlin Multiplatform / Compose Multiplatform project layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KmpProject {
    pub project_dir: PathBuf,
    pub root_name: String,
    pub modules: Vec<String>,
    pub android_module: Option<String>,
    pub desktop_module: Option<String>,
    pub ios_module: Option<String>,
    pub ios_app_dir: Option<PathBuf>,
    pub has_android: bool,
    pub has_desktop: bool,
    pub has_ios: bool,
}

/// Returns `true` when `project_dir` looks like a Kotlin Multiplatform or
/// Compose Multiplatform Gradle project (and not a plain single-platform
/// Android project).
pub fn is_kmp_project(project_dir: &Path) -> bool {
    if !has_gradle_root(project_dir) {
        return false;
    }

    // Standard JetBrains Compose Multiplatform wizard module directory.
    if has_gradle_script(&project_dir.join("composeApp")) {
        return true;
    }

    // Root build script or version catalog declaring KMP / Compose plugins.
    if let Some(root_script) = read_gradle_script(project_dir)
        && contains_any(&root_script, KMP_PLUGIN_MARKERS)
    {
        return true;
    }
    if let Ok(toml) = std::fs::read_to_string(project_dir.join("gradle/libs.versions.toml"))
        && (toml.contains("org.jetbrains.kotlin.multiplatform")
            || toml.contains("org.jetbrains.compose"))
    {
        return true;
    }

    // Inspect included modules (from settings.gradle[.kts]) and common KMP
    // module directories (`shared`, `desktopApp`, `androidApp`).
    for module in discover_modules(project_dir) {
        if let Some(content) = read_gradle_script(&project_dir.join(&module))
            && contains_any(&content, KMP_PLUGIN_MARKERS)
        {
            return true;
        }
    }

    false
}

impl KmpProject {
    /// Inspects `project_dir` to resolve modules, target platforms, and root
    /// project metadata.
    pub fn detect(project_dir: &Path) -> Result<Self, BuildError> {
        if !has_gradle_root(project_dir) {
            return Err(BuildError::ArtifactNotFound(format!(
                "No Gradle build files found in {}",
                project_dir.display()
            )));
        }

        let settings = read_settings_gradle(project_dir).unwrap_or_default();
        let root_name = parse_root_project_name(&settings).unwrap_or_else(|| {
            project_dir
                .canonicalize()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .or_else(|| {
                    project_dir
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                })
                .filter(|s| !s.is_empty() && s != ".")
                .unwrap_or_else(|| "kmp-app".to_string())
        });

        let modules = discover_modules(project_dir);

        let mut android_module: Option<String> = None;
        let mut desktop_module: Option<String> = None;
        let mut ios_module: Option<String> = None;

        for module in &modules {
            let Some(content) = read_gradle_script(&project_dir.join(module)) else {
                continue;
            };
            if android_module.is_none() && contains_any(&content, ANDROID_APP_MARKERS) {
                android_module = Some(module.clone());
            }
            if desktop_module.is_none() && contains_any(&content, DESKTOP_MARKERS) {
                desktop_module = Some(module.clone());
            }
            if ios_module.is_none() && contains_any(&content, IOS_MARKERS) {
                ios_module = Some(module.clone());
            }
        }

        // Fallbacks for standard directory names when plugin declarations live
        // in convention plugins or buildSrc.
        if android_module.is_none() {
            for candidate in ["composeApp", "androidApp", "app"] {
                if modules.iter().any(|m| m == candidate) {
                    android_module = Some(candidate.to_string());
                    break;
                }
            }
        }
        if desktop_module.is_none() {
            for candidate in ["composeApp", "desktopApp", "desktop"] {
                if modules.iter().any(|m| m == candidate) {
                    desktop_module = Some(candidate.to_string());
                    break;
                }
            }
        }
        if ios_module.is_none() {
            for candidate in ["composeApp", "shared"] {
                if modules.iter().any(|m| m == candidate) {
                    ios_module = Some(candidate.to_string());
                    break;
                }
            }
        }

        let ios_app_dir = find_ios_app_dir(project_dir);
        let has_android = android_module.is_some();
        let has_desktop = desktop_module.is_some();
        let has_ios = ios_module.is_some() || ios_app_dir.is_some();

        Ok(Self {
            project_dir: project_dir.to_path_buf(),
            root_name,
            modules,
            android_module,
            desktop_module,
            ios_module,
            ios_app_dir,
            has_android,
            has_desktop,
            has_ios,
        })
    }

    pub fn resolve_android_module(&self, config: &BuildConfig) -> String {
        explicit_module(config)
            .or_else(|| self.android_module.clone())
            .unwrap_or_else(|| "composeApp".to_string())
    }

    pub fn resolve_desktop_module(&self, config: &BuildConfig) -> String {
        explicit_module(config)
            .or_else(|| self.desktop_module.clone())
            .unwrap_or_else(|| "composeApp".to_string())
    }

    pub fn resolve_ios_module(&self, config: &BuildConfig) -> String {
        explicit_module(config)
            .or_else(|| self.ios_module.clone())
            .unwrap_or_else(|| "shared".to_string())
    }

    /// Reads Android `applicationId`, `versionName`, and `versionCode` from
    /// `<module>/build.gradle[.kts]`, applying optional `build-name` /
    /// `build-number` overrides from `config`.
    pub fn read_android_metadata(&self, module: &str, config: &BuildConfig) -> KmpAndroidMetadata {
        let module_dir = module_fs_path(module).unwrap_or_else(|| module.to_string());
        let content = read_gradle_script(&self.project_dir.join(&module_dir)).unwrap_or_default();
        let mut meta = parse_kmp_android_metadata(&content, &self.root_name);
        if let Some(name) = extract_optional_str(config, "build-name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            meta.version_name = name.to_string();
        }
        if let Some(number) = extract_optional_str(config, "build-number")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            meta.version_code = number.to_string();
        }
        meta
    }

    /// Reads Compose Desktop `packageName` and `packageVersion` from
    /// `<module>/build.gradle[.kts]` (or root `build.gradle[.kts]`), applying
    /// `build-name` / `build-number` / `version` / `bin` overrides from `config`.
    pub fn read_desktop_metadata(&self, module: &str, config: &BuildConfig) -> DesktopAppMeta {
        let module_dir = module_fs_path(module).unwrap_or_else(|| module.to_string());
        let module_content =
            read_gradle_script(&self.project_dir.join(&module_dir)).unwrap_or_default();
        let root_content = read_gradle_script(&self.project_dir).unwrap_or_default();

        let app_name = parse_gradle_string_prop(&module_content, "packageName")
            .unwrap_or_else(|| self.root_name.clone());
        let binary_name = extract_optional_str(config, "bin")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| app_name.clone());

        let base_version = extract_optional_str(config, "build-name")
            .or_else(|| extract_optional_str(config, "version"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|v| v.strip_prefix('v').unwrap_or(v).to_string())
            .or_else(|| parse_gradle_string_prop(&module_content, "packageVersion"))
            .or_else(|| parse_gradle_string_prop(&module_content, "version"))
            .or_else(|| parse_gradle_string_prop(&root_content, "version"))
            .unwrap_or_else(|| "1.0.0".to_string());

        let version = match extract_optional_str(config, "build-number")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(num) if !base_version.contains('+') => format!("{base_version}+{num}"),
            _ => base_version,
        };

        DesktopAppMeta {
            app_name,
            binary_name,
            version,
        }
    }
}

/// High-level KMP builder bridging Compose Multiplatform desktop, Android, and
/// iOS Gradle builds with Fastforge's platform packagers.
#[derive(Default)]
pub struct KmpAppBuilder;

impl KmpAppBuilder {
    /// Builds a KMP Android artifact (`apk` or `aab`) via `GradleAppBuilder`.
    pub fn build_android(
        &self,
        target: &str,
        mut arguments: Map<String, Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<(BuildResult, KmpProject, KmpAndroidMetadata), BuildError> {
        let kmp_target = match target {
            "apk" => "android-apk",
            "aab" => "android-aab",
            other => {
                return Err(BuildError::UnsupportedBuilder(format!(
                    "KMP Android builder only supports 'apk' and 'aab', got '{other}'"
                )));
            }
        };

        let project = KmpProject::detect(Path::new("."))?;
        let pre_config = BuildConfig::new(arguments.clone());
        let module = project.resolve_android_module(&pre_config);
        arguments.insert("module".to_string(), Value::String(module.clone()));

        let build = GradleAppBuilder::default().build(
            "gradle-kmp",
            Some(kmp_target),
            arguments,
            environment,
        )?;
        let meta = project.read_android_metadata(&module, &build.config);
        Ok((build, project, meta))
    }

    /// Builds a KMP Compose Desktop app-image (`createDistributable` by
    /// default, overridable via `task`) and prepares the output layout expected
    /// by Fastforge's macOS / Windows / Linux packagers.
    pub fn build_desktop(
        &self,
        platform: Platform,
        mut arguments: Map<String, Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<(BuildResult, DesktopAppMeta), BuildError> {
        if !matches!(
            platform,
            Platform::MacOS | Platform::Windows | Platform::Linux
        ) {
            return Err(BuildError::UnsupportedPlatform(format!(
                "KMP desktop builder supports macos, windows, and linux (got `{}`)",
                platform.as_str()
            )));
        }
        if !is_desktop_supported_on_current_platform(platform) {
            return Err(BuildError::UnsupportedPlatform(format!(
                "gradle-kmp desktop for `{}` is not supported on the current platform",
                platform.as_str()
            )));
        }

        let project = KmpProject::detect(Path::new("."))?;
        let pre_config = BuildConfig::new(arguments.clone());
        let module = project.resolve_desktop_module(&pre_config);
        arguments.insert("module".to_string(), Value::String(module.clone()));

        let config = BuildConfig::new(arguments);
        let skip_build = bool_flag(&config, "skip-build", false)?;
        let task = resolve_gradle_task(
            "gradle-kmp",
            Some("desktop"),
            &config,
            "createDistributable",
        );
        let extra_args = collect_gradle_extra_args(&config);

        let start = Instant::now();
        if !skip_build {
            let exit_code = GradleAppBuilder::run_gradle(&task, &extra_args, environment.as_ref())?;
            if exit_code != 0 {
                return Err(BuildError::CommandFailed(format!(
                    "Gradle task '{}' failed with exit code {}",
                    task, exit_code
                )));
            }
        }

        let mut meta = project.read_desktop_metadata(&module, &config);
        let (output_directory, output_files) = locate_and_stage_desktop_output(
            &project.project_dir,
            &module,
            platform,
            &config,
            &mut meta,
        )?;

        let result = BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms: start.elapsed().as_millis(),
            platform,
            target: Some("desktop".to_string()),
        };
        Ok((result, meta))
    }

    /// Assembles the KMP iOS XCFramework via `GradleKmpIosFrameworkBuilder`.
    pub fn build_ios_framework(
        &self,
        mut arguments: Map<String, Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<(BuildResult, KmpProject), BuildError> {
        let project = KmpProject::detect(Path::new("."))?;
        let pre_config = BuildConfig::new(arguments.clone());
        let module = project.resolve_ios_module(&pre_config);
        arguments.insert("module".to_string(), Value::String(module));

        let build = GradleAppBuilder::default().build(
            "gradle-kmp",
            Some("ios-framework"),
            arguments,
            environment,
        )?;
        Ok((build, project))
    }
}

/// Locates the Compose Desktop `createDistributable` app-image under
/// `<project_dir>/<module>/build/compose/binaries/` (or an explicit
/// `app-image-dir` / `output-dir` argument) and adapts it for Fastforge's
/// platform packagers:
/// - **macOS**: returns `(parent_dir, vec![AppName.app])`.
/// - **Windows**: returns `(app_image_dir, vec![])` (containing `<bin>.exe`).
/// - **Linux**: if the jpackage layout has `bin/<exe>` without a root `<exe>`,
///   stages a clean bundle with a root POSIX launcher delegating to `bin/<exe>`
///   so all Linux packagers (`deb`, `rpm`, `pacman`, `appimage`, `flatpak`,
///   `nix`, `zip`, `tar.gz`, `direct`) work seamlessly.
pub fn locate_and_stage_desktop_output(
    project_dir: &Path,
    module: &str,
    platform: Platform,
    config: &BuildConfig,
    meta: &mut DesktopAppMeta,
) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
    let explicit_bin = extract_optional_str(config, "bin")
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let search_dirs: Vec<PathBuf> = if let Some(explicit) =
        extract_optional_str(config, "app-image-dir")
            .or_else(|| extract_optional_str(config, "output-dir"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let p = PathBuf::from(explicit);
        vec![if p.is_absolute() {
            p
        } else {
            project_dir.join(p)
        }]
    } else {
        let module_dir = module_fs_path(module).unwrap_or_else(|| module.to_string());
        let base = project_dir.join(&module_dir).join("build/compose/binaries");
        vec![base.join("main-release/app"), base.join("main/app")]
    };

    match platform {
        Platform::MacOS => {
            for dir in &search_dirs {
                if dir.extension().is_some_and(|e| e == "app") && dir.is_dir() {
                    let parent = dir.parent().unwrap_or(project_dir).to_path_buf();
                    if explicit_bin.is_none()
                        && let Some(stem) = dir.file_stem().and_then(|s| s.to_str())
                    {
                        meta.app_name = stem.to_string();
                        meta.binary_name = stem.to_string();
                    }
                    return Ok((parent, vec![dir.clone()]));
                }
                if let Some(app_bundle) = find_app_bundle_in(dir) {
                    if explicit_bin.is_none()
                        && let Some(stem) = app_bundle.file_stem().and_then(|s| s.to_str())
                    {
                        meta.app_name = stem.to_string();
                        meta.binary_name = stem.to_string();
                    }
                    return Ok((dir.clone(), vec![app_bundle]));
                }
            }
            Err(desktop_artifact_not_found(platform, &search_dirs))
        }
        Platform::Windows => {
            for dir in &search_dirs {
                if !dir.is_dir() {
                    continue;
                }
                if let Some(exe_stem) = find_windows_exe_in(dir, &meta.binary_name) {
                    if explicit_bin.is_none() {
                        meta.binary_name = exe_stem;
                    }
                    return Ok((dir.clone(), Vec::new()));
                }
                if let Some((app_dir, exe_stem)) = find_child_dir_with_exe(dir, &meta.binary_name) {
                    if explicit_bin.is_none() {
                        meta.binary_name = exe_stem;
                    }
                    return Ok((app_dir, Vec::new()));
                }
            }
            Err(desktop_artifact_not_found(platform, &search_dirs))
        }
        Platform::Linux => {
            for dir in &search_dirs {
                if !dir.is_dir() {
                    continue;
                }
                if let Some(app_dir) = resolve_linux_app_dir(dir, &meta.binary_name) {
                    return prepare_linux_desktop_bundle(
                        project_dir,
                        module,
                        &app_dir,
                        explicit_bin.is_none(),
                        meta,
                    );
                }
            }
            Err(desktop_artifact_not_found(platform, &search_dirs))
        }
        _ => Err(BuildError::UnsupportedPlatform(
            platform.as_str().to_string(),
        )),
    }
}

fn prepare_linux_desktop_bundle(
    project_dir: &Path,
    module: &str,
    app_dir: &Path,
    detect_bin: bool,
    meta: &mut DesktopAppMeta,
) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
    // Already has a root executable matching binary_name (flat bundle).
    if app_dir.join(&meta.binary_name).is_file() {
        return Ok((app_dir.to_path_buf(), Vec::new()));
    }

    // Standard Compose/jpackage Linux app-image: `<AppName>/bin/<exe>` + `lib/`.
    let bin_dir = app_dir.join("bin");
    if bin_dir.is_dir()
        && let Some(exe_name) = find_first_executable_name(&bin_dir, &meta.binary_name)
    {
        if detect_bin {
            meta.binary_name = exe_name.clone();
        }
        let module_dir = module_fs_path(module).unwrap_or_else(|| module.to_string());
        let staging = project_dir
            .join(&module_dir)
            .join("build/fastforge/linux-bundle");
        if staging.exists() {
            std::fs::remove_dir_all(&staging).map_err(|e| {
                BuildError::Io(format!(
                    "Failed to clean Linux KMP staging dir {}: {e}",
                    staging.display()
                ))
            })?;
        }
        copy_tree(app_dir, &staging)?;

        let launcher_path = staging.join(&meta.binary_name);
        if !launcher_path.exists() {
            let quoted_exe = exe_name.replace('\'', "'\\''");
            let launcher = format!(
                "#!/bin/sh\nSELF=\"$(readlink -f \"$0\" 2>/dev/null || printf '%s' \"$0\")\"\nDIR=\"$(CDPATH= cd -- \"$(dirname -- \"$SELF\")\" && pwd)\"\nexec \"$DIR/bin/{quoted_exe}\" \"$@\"\n"
            );
            std::fs::write(&launcher_path, launcher).map_err(|e| {
                BuildError::Io(format!(
                    "Failed to write Linux KMP launcher {}: {e}",
                    launcher_path.display()
                ))
            })?;
            make_file_executable(&launcher_path)?;
        }
        return Ok((staging, Vec::new()));
    }

    Ok((app_dir.to_path_buf(), Vec::new()))
}

// ─── Detection & parsing helpers ─────────────────────────────────────────────

fn has_gradle_root(dir: &Path) -> bool {
    [
        "settings.gradle.kts",
        "settings.gradle",
        "build.gradle.kts",
        "build.gradle",
        "gradlew",
        "gradlew.bat",
    ]
    .iter()
    .any(|name| dir.join(name).is_file())
}

fn has_gradle_script(dir: &Path) -> bool {
    dir.join("build.gradle.kts").is_file() || dir.join("build.gradle").is_file()
}

fn read_gradle_script(dir: &Path) -> Option<String> {
    ["build.gradle.kts", "build.gradle"]
        .iter()
        .map(|name| dir.join(name))
        .find_map(|path| std::fs::read_to_string(path).ok())
}

fn read_settings_gradle(dir: &Path) -> Option<String> {
    ["settings.gradle.kts", "settings.gradle"]
        .iter()
        .map(|name| dir.join(name))
        .find_map(|path| std::fs::read_to_string(path).ok())
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn explicit_module(config: &BuildConfig) -> Option<String> {
    extract_optional_str(config, "module").and_then(module_fs_path)
}

/// Discovers Gradle sub-modules declared via `include(...)` in
/// `settings.gradle[.kts]`, plus standard KMP directories present on disk.
fn discover_modules(project_dir: &Path) -> Vec<String> {
    let mut modules = Vec::new();
    if let Some(settings) = read_settings_gradle(project_dir) {
        for module in parse_included_modules(&settings) {
            if !modules.contains(&module) {
                modules.push(module);
            }
        }
    }
    for fallback in ["composeApp", "desktopApp", "androidApp", "shared", "app"] {
        if has_gradle_script(&project_dir.join(fallback)) && !modules.iter().any(|m| m == fallback)
        {
            modules.push(fallback.to_string());
        }
    }
    modules
}

fn parse_included_modules(settings: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in settings.lines() {
        let line = strip_gradle_comment(raw_line).trim();
        if !line.starts_with("include") {
            continue;
        }
        let rest = &line["include".len()..];
        if !rest.starts_with(['(', ' ', '\t']) {
            continue;
        }
        for quoted in extract_quoted_strings(rest) {
            let trimmed = quoted.trim().trim_start_matches(':').replace(':', "/");
            if !trimmed.is_empty() && !out.contains(&trimmed) {
                out.push(trimmed);
            }
        }
    }
    out
}

fn parse_root_project_name(settings: &str) -> Option<String> {
    for raw_line in settings.lines() {
        let line = strip_gradle_comment(raw_line).trim();
        if let Some(rest) = line.strip_prefix("rootProject.name") {
            let rest = rest.trim();
            if let Some(val) = rest.strip_prefix('=')
                && let Some(name) = extract_quoted_strings(val).into_iter().next()
                && !name.trim().is_empty()
            {
                return Some(name.trim().to_string());
            }
        }
    }
    None
}

fn parse_kmp_android_metadata(content: &str, fallback_name: &str) -> KmpAndroidMetadata {
    let application_id = parse_gradle_string_prop(content, "applicationId")
        .or_else(|| parse_gradle_string_prop(content, "namespace"))
        .unwrap_or_else(|| fallback_name.to_string());
    let version_name =
        parse_gradle_string_prop(content, "versionName").unwrap_or_else(|| "1.0.0".to_string());
    let version_code =
        parse_gradle_scalar_prop(content, "versionCode").unwrap_or_else(|| "1".to_string());
    KmpAndroidMetadata {
        application_id,
        version_name,
        version_code,
    }
}

/// Parses `key = "value"` (Kotlin DSL) or `key "value"` / `key 'value'` (Groovy).
fn parse_gradle_string_prop(content: &str, key: &str) -> Option<String> {
    for raw_line in content.lines() {
        let line = strip_gradle_comment(raw_line).trim();
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        if !rest.starts_with([' ', '\t', '=']) {
            continue;
        }
        let rest = rest.trim_start();
        let rhs = rest.strip_prefix('=').unwrap_or(rest).trim();
        if let Some(value) = extract_quoted_strings(rhs).into_iter().next()
            && !value.trim().is_empty()
        {
            return Some(value.trim().to_string());
        }
    }
    None
}

/// Parses an unquoted or quoted scalar property such as `versionCode = 42` or
/// `versionCode 42`.
fn parse_gradle_scalar_prop(content: &str, key: &str) -> Option<String> {
    for raw_line in content.lines() {
        let line = strip_gradle_comment(raw_line).trim();
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        if !rest.starts_with([' ', '\t', '=']) {
            continue;
        }
        let rest = rest.trim_start();
        let rhs = rest.strip_prefix('=').unwrap_or(rest).trim();
        let token = rhs
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(|c| matches!(c, '"' | '\'' | ',' | ';'));
        if !token.is_empty() && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
            return Some(token.to_string());
        }
    }
    None
}

fn strip_gradle_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' if !in_single => in_double = !in_double,
            b'\'' if !in_double => in_single = !in_single,
            b'/' if !in_double && !in_single && i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                return &line[..i];
            }
            _ => {}
        }
        i += 1;
    }
    line
}

fn extract_quoted_strings(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch == '"' || ch == '\'' {
            let mut buf = String::new();
            for next in chars.by_ref() {
                if next == ch {
                    out.push(buf);
                    break;
                }
                buf.push(next);
            }
        }
    }
    out
}

fn find_ios_app_dir(project_dir: &Path) -> Option<PathBuf> {
    for candidate in ["iosApp", "ios"] {
        let dir = project_dir.join(candidate);
        if dir.is_dir() && has_xcode_container(&dir) {
            return Some(dir);
        }
    }
    None
}

fn has_xcode_container(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("xcworkspace") || ext.eq_ignore_ascii_case("xcodeproj")
                })
        })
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

fn find_windows_exe_in(dir: &Path, preferred: &str) -> Option<String> {
    if dir.join(format!("{preferred}.exe")).is_file() {
        return Some(preferred.to_string());
    }
    let mut exes: Vec<String> = std::fs::read_dir(dir)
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
        .collect();
    exes.sort();
    exes.into_iter().next()
}

fn find_child_dir_with_exe(dir: &Path, preferred: &str) -> Option<(PathBuf, String)> {
    let mut children: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    children.sort();
    for child in children {
        if let Some(stem) = find_windows_exe_in(&child, preferred) {
            return Some((child, stem));
        }
    }
    None
}

fn resolve_linux_app_dir(dir: &Path, preferred_bin: &str) -> Option<PathBuf> {
    if dir.join(preferred_bin).is_file() || dir.join("bin").is_dir() {
        return Some(dir.to_path_buf());
    }
    let mut children: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    children.sort();
    children
        .into_iter()
        .find(|child| child.join(preferred_bin).is_file() || child.join("bin").is_dir())
}

fn find_first_executable_name(bin_dir: &Path, preferred: &str) -> Option<String> {
    if bin_dir.join(preferred).is_file() {
        return Some(preferred.to_string());
    }
    let mut files: Vec<String> = std::fs::read_dir(bin_dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    files.into_iter().next()
}

fn desktop_artifact_not_found(platform: Platform, searched: &[PathBuf]) -> BuildError {
    let list = searched
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    BuildError::ArtifactNotFound(format!(
        "Could not find Compose Multiplatform desktop app-image for {}. Searched: {list}. \
         Ensure `compose.desktop` is configured or pass `app-image-dir=<path>` / `task=<gradleTask>`.",
        platform.as_str()
    ))
}

fn copy_tree(src: &Path, dst: &Path) -> Result<(), BuildError> {
    std::fs::create_dir_all(dst)
        .map_err(|e| BuildError::Io(format!("Failed to create {}: {e}", dst.display())))?;
    for entry in std::fs::read_dir(src)
        .map_err(|e| BuildError::Io(format!("Failed to read {}: {e}", src.display())))?
    {
        let entry = entry.map_err(|e| BuildError::Io(e.to_string()))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|e| BuildError::Io(e.to_string()))?;
        #[cfg(unix)]
        if file_type.is_symlink() {
            let target = std::fs::read_link(&from)
                .map_err(|e| BuildError::Io(format!("read_link {}: {e}", from.display())))?;
            std::os::unix::fs::symlink(target, &to)
                .map_err(|e| BuildError::Io(format!("symlink {}: {e}", to.display())))?;
            continue;
        }
        if file_type.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            std::fs::copy(&from, &to).map_err(|e| {
                BuildError::Io(format!(
                    "Failed to copy {} to {}: {e}",
                    from.display(),
                    to.display()
                ))
            })?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn make_file_executable(path: &Path) -> Result<(), BuildError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| BuildError::Io(format!("chmod {}: {e}", path.display())))
}

#[cfg(not(unix))]
fn make_file_executable(_path: &Path) -> Result<(), BuildError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn sample_kmp_project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("settings.gradle.kts"),
            "rootProject.name = \"DemoKmp\"\ninclude(\":composeApp\")\n",
        );
        write(
            &dir.path().join("composeApp/build.gradle.kts"),
            r#"
plugins {
    kotlin("multiplatform")
    id("org.jetbrains.compose")
    id("com.android.application")
}

kotlin {
    androidTarget()
    jvm("desktop")
    iosArm64()
    iosSimulatorArm64()
}

android {
    namespace = "dev.fastforge.demo_kmp"
    defaultConfig {
        applicationId = "dev.fastforge.demo_kmp"
        versionCode = 7
        versionName = "2.1.0"
    }
}

compose.desktop {
    application {
        mainClass = "MainKt"
        nativeDistributions {
            packageName = "DemoKmp"
            packageVersion = "2.1.0"
        }
    }
}
"#,
        );
        dir
    }

    #[test]
    fn detects_kmp_and_excludes_plain_native_android() {
        let kmp = sample_kmp_project();
        assert!(is_kmp_project(kmp.path()));

        let plain_android = tempfile::tempdir().unwrap();
        write(
            &plain_android.path().join("settings.gradle.kts"),
            "rootProject.name = \"plain\"\ninclude(\":app\")\n",
        );
        write(
            &plain_android.path().join("app/build.gradle.kts"),
            "plugins {\n  id(\"com.android.application\")\n  id(\"org.jetbrains.kotlin.android\")\n}\n",
        );
        assert!(!is_kmp_project(plain_android.path()));

        // Version-catalog only KMP project (custom module name).
        let catalog = tempfile::tempdir().unwrap();
        write(
            &catalog.path().join("settings.gradle.kts"),
            "rootProject.name = \"cat\"\ninclude(\":myModule\")\n",
        );
        write(
            &catalog.path().join("gradle/libs.versions.toml"),
            "[plugins]\nkotlinMultiplatform = { id = \"org.jetbrains.kotlin.multiplatform\", version = \"2.1.0\" }\n",
        );
        assert!(is_kmp_project(catalog.path()));
    }

    #[test]
    fn detects_modules_platforms_and_metadata() {
        let dir = sample_kmp_project();
        std::fs::create_dir_all(dir.path().join("iosApp/iosApp.xcodeproj")).unwrap();

        let project = KmpProject::detect(dir.path()).unwrap();
        assert_eq!(project.root_name, "DemoKmp");
        assert_eq!(project.android_module.as_deref(), Some("composeApp"));
        assert_eq!(project.desktop_module.as_deref(), Some("composeApp"));
        assert_eq!(project.ios_module.as_deref(), Some("composeApp"));
        assert!(project.has_android && project.has_desktop && project.has_ios);
        assert_eq!(
            project.ios_app_dir.as_deref(),
            Some(dir.path().join("iosApp").as_path())
        );

        let empty_cfg = BuildConfig::new(Map::new());
        let android = project.read_android_metadata("composeApp", &empty_cfg);
        assert_eq!(android.application_id, "dev.fastforge.demo_kmp");
        assert_eq!(android.version_name, "2.1.0");
        assert_eq!(android.version_code, "7");

        let desktop = project.read_desktop_metadata("composeApp", &empty_cfg);
        assert_eq!(desktop.app_name, "DemoKmp");
        assert_eq!(desktop.binary_name, "DemoKmp");
        assert_eq!(desktop.version, "2.1.0");

        let mut override_args = Map::new();
        override_args.insert("build-name".into(), Value::String("3.0.0".into()));
        override_args.insert("build-number".into(), Value::String("42".into()));
        override_args.insert("bin".into(), Value::String("custom-bin".into()));
        let override_cfg = BuildConfig::new(override_args);
        let desktop_override = project.read_desktop_metadata("composeApp", &override_cfg);
        assert_eq!(desktop_override.binary_name, "custom-bin");
        assert_eq!(desktop_override.version, "3.0.0+42");
    }

    #[test]
    fn locates_and_stages_desktop_app_images_for_all_desktop_platforms() {
        let dir = sample_kmp_project();
        let app_root = dir
            .path()
            .join("composeApp/build/compose/binaries/main/app");
        let cfg = BuildConfig::new(Map::new());

        // macOS: `.app` bundle inside `app/`.
        let mac_app = app_root.join("DemoKmp.app");
        write(&mac_app.join("Contents/MacOS/DemoKmp"), "bin");
        let mut meta = DesktopAppMeta {
            app_name: "DemoKmp".into(),
            binary_name: "DemoKmp".into(),
            version: "2.1.0".into(),
        };
        let (out_dir, out_files) = locate_and_stage_desktop_output(
            dir.path(),
            "composeApp",
            Platform::MacOS,
            &cfg,
            &mut meta,
        )
        .unwrap();
        assert_eq!(out_dir, app_root);
        assert_eq!(out_files, vec![mac_app]);

        // Windows: `<AppName>/<AppName>.exe`.
        let win_app = app_root.join("DemoKmp");
        write(&win_app.join("DemoKmp.exe"), "MZ");
        let (out_dir, out_files) = locate_and_stage_desktop_output(
            dir.path(),
            "composeApp",
            Platform::Windows,
            &cfg,
            &mut meta,
        )
        .unwrap();
        assert_eq!(out_dir, win_app);
        assert!(out_files.is_empty());

        // Linux: jpackage `<AppName>/bin/<exe>` + `lib/` gets staged with root launcher.
        let linux_dir = tempfile::tempdir().unwrap();
        let linux_app = linux_dir
            .path()
            .join("composeApp/build/compose/binaries/main/app/DemoKmp");
        write(&linux_app.join("bin/DemoKmp"), "ELF");
        write(&linux_app.join("lib/app/demo.jar"), "jar");
        let mut linux_meta = DesktopAppMeta {
            app_name: "DemoKmp".into(),
            binary_name: "DemoKmp".into(),
            version: "2.1.0".into(),
        };
        let (staged_dir, out_files) = locate_and_stage_desktop_output(
            linux_dir.path(),
            "composeApp",
            Platform::Linux,
            &cfg,
            &mut linux_meta,
        )
        .unwrap();
        assert!(out_files.is_empty());
        assert!(staged_dir.join("DemoKmp").is_file());
        assert!(staged_dir.join("bin/DemoKmp").is_file());
        assert!(staged_dir.join("lib/app/demo.jar").is_file());
        let launcher = std::fs::read_to_string(staged_dir.join("DemoKmp")).unwrap();
        assert!(
            launcher.contains("exec \"$DIR/bin/DemoKmp\" \"$@\""),
            "{launcher}"
        );
    }

    #[test]
    fn detects_repository_kmp_fixture_and_extracts_metadata() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/kmp_app");
        assert!(
            fixture.is_dir(),
            "expected fixture directory at {}",
            fixture.display()
        );
        assert!(is_kmp_project(&fixture));

        let project = KmpProject::detect(&fixture).unwrap();
        assert_eq!(project.root_name, "kmp_app");
        assert_eq!(project.android_module.as_deref(), Some("composeApp"));
        assert_eq!(project.desktop_module.as_deref(), Some("composeApp"));
        assert_eq!(project.ios_module.as_deref(), Some("composeApp"));
        assert!(project.has_android && project.has_desktop && project.has_ios);

        let cfg = BuildConfig::new(Map::new());
        let android = project.read_android_metadata("composeApp", &cfg);
        assert_eq!(android.application_id, "dev.fastforge.kmp_app");
        assert_eq!(android.version_name, "1.0.0");
        assert_eq!(android.version_code, "1");

        let desktop = project.read_desktop_metadata("composeApp", &cfg);
        assert_eq!(desktop.app_name, "KmpApp");
        assert_eq!(desktop.binary_name, "KmpApp");
        assert_eq!(desktop.version, "1.0.0");

        // Leading colon in explicit `module` resolves cleanly to filesystem path.
        let mut colon_args = Map::new();
        colon_args.insert("module".into(), Value::String(":composeApp".into()));
        let colon_cfg = BuildConfig::new(colon_args);
        assert_eq!(project.resolve_android_module(&colon_cfg), "composeApp");
        assert_eq!(
            project
                .read_android_metadata(":composeApp", &colon_cfg)
                .application_id,
            "dev.fastforge.kmp_app"
        );
    }

    #[test]
    fn nested_colon_module_locates_desktop_app_image() {
        let dir = tempfile::tempdir().unwrap();
        let app_dir = dir
            .path()
            .join("apps/composeApp/build/compose/binaries/main/app/NestedApp");
        write(&app_dir.join("NestedApp.exe"), "MZ");

        let cfg = BuildConfig::new(Map::new());
        let mut meta = DesktopAppMeta {
            app_name: "NestedApp".into(),
            binary_name: "NestedApp".into(),
            version: "1.0.0".into(),
        };
        let (out_dir, out_files) = locate_and_stage_desktop_output(
            dir.path(),
            ":apps:composeApp",
            Platform::Windows,
            &cfg,
            &mut meta,
        )
        .unwrap();
        assert_eq!(out_dir, app_dir);
        assert!(out_files.is_empty());
    }
}
