use fastforge_core::signing::apple::provisioning::{
    ExportMethod, ExportOptionsRequest, ProvisioningError, default_provisioning_profiles_dirs,
    discover_bundle_ids_from_xcodeproj, generate_export_options,
    installed_code_signing_identity_sha1s, scan_provisioning_profiles,
};
use fastforge_core::{AppBuilder, BuildConfig, BuildError, BuildResult, Platform, android_apk_abi};
use glob::{MatchOptions, glob_with};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tempfile::NamedTempFile;

pub mod command;
pub mod flutter_version;
pub mod pubspec_info;

pub use flutter_version::FlutterVersion;
pub use pubspec_info::PubspecInfo;

pub struct AndroidApkBuilder;
pub struct AndroidAabBuilder;
pub struct IOSBuilder;
pub struct MacOSBuilder;
pub struct WindowsBuilder;
pub struct LinuxBuilder;
pub struct WebBuilder;
pub struct OhosHapBuilder;
pub struct OhosAppBuilder;

fn sentence_case(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn resolve_glob(pattern: &str) -> Result<Vec<PathBuf>, BuildError> {
    // Dart's `Glob` is case-insensitive on Windows.
    let options = MatchOptions {
        case_sensitive: !cfg!(windows),
        ..MatchOptions::new()
    };
    let mut output: Vec<PathBuf> = glob_with(pattern, options)
        .map_err(|e| BuildError::Parse(format!("Invalid glob pattern '{}': {}", pattern, e)))?
        .filter_map(Result::ok)
        .collect();
    output.sort();
    Ok(output)
}

fn current_platform() -> Option<Platform> {
    Platform::current()
}

/// Linux bundle arch segment, from `uname -m` at runtime like Dart
/// (`aarch64`/`arm64` → `arm64`, anything else → `x64`).
fn linux_arch() -> &'static str {
    let machine = std::process::Command::new("uname")
        .arg("-m")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_else(|| std::env::consts::ARCH.to_string());
    if machine == "aarch64" || machine == "arm64" {
        "arm64"
    } else {
        "x64"
    }
}

/// Keeps the APKs of the current build: the output directory keeps APKs from
/// earlier builds, so take the split APKs only when the build splits them,
/// else the universal one. If a project enables Gradle ABI splits without
/// passing `--split-per-abi`, only ABI-named APKs exist; fall back to keeping
/// them rather than returning an empty list.
fn select_apks(files: Vec<PathBuf>, split_per_abi: bool) -> Vec<PathBuf> {
    let filtered: Vec<PathBuf> = files
        .iter()
        .filter(|file| android_apk_abi(file).is_some() == split_per_abi)
        .cloned()
        .collect();
    if filtered.is_empty() && !split_per_abi {
        files
    } else {
        filtered
    }
}

fn resolve_ohos_output_files(
    output_directory: &Path,
    flavor: &str,
    extension: &str,
    config: &BuildConfig,
) -> Result<Vec<PathBuf>, BuildError> {
    // Packagers use the first output file. Prefer signed artifacts unless signing
    // was explicitly disabled, and fall back to unsigned builds when necessary.
    let no_codesign = matches!(
        config.arguments.get("no-codesign"),
        Some(value) if !matches!(value, serde_json::Value::Bool(false))
    );
    let signing_states: &[&str] = if no_codesign {
        &["unsigned"]
    } else {
        &["signed", "unsigned"]
    };
    for signing_state in signing_states {
        let pattern = format!(
            "{}/**/*-{}-{}.{}",
            output_directory.display(),
            flavor,
            signing_state,
            extension
        );
        let files = resolve_glob(&pattern)?;
        if !files.is_empty() {
            return Ok(files);
        }
    }
    Ok(Vec::new())
}

/// Parses `PRODUCT_NAME` from a macOS `AppInfo.xcconfig` file.
fn read_product_name_from_xcconfig(path: &str) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    for line in content.lines() {
        let line = line.trim();
        // Skip comments and empty lines
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if let Some(value) = line.strip_prefix("PRODUCT_NAME")
            && let Some(equals) = value.trim_start().strip_prefix('=')
        {
            let name = equals.trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    None
}

impl AppBuilder for AndroidApkBuilder {
    fn name(&self) -> &str {
        "android"
    }
    fn platform(&self) -> Platform {
        Platform::Android
    }
    fn matches(&self, platform: &Platform, target: Option<&str>) -> bool {
        platform == &Platform::Android && target == Some("apk")
    }
    fn is_supported_on_current_platform(&self) -> bool {
        true
    }
    fn build_subcommand(&self) -> &str {
        "apk"
    }
    fn resolve_output_files(
        &self,
        config: &BuildConfig,
        _environment: Option<&HashMap<String, String>>,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        let output_directory = PathBuf::from("build/app/outputs/flutter-apk");
        let pattern = if let Some(flavor) = config.flavor() {
            format!(
                "{}/**/*-{}-{}.apk",
                output_directory.display(),
                flavor.to_lowercase(),
                config.mode().as_str()
            )
        } else {
            format!(
                "{}/**/*-{}.apk",
                output_directory.display(),
                config.mode().as_str()
            )
        };
        let split_per_abi = config.arguments.contains_key("split-per-abi");
        Ok((
            output_directory,
            select_apks(resolve_glob(&pattern)?, split_per_abi),
        ))
    }
    fn build_result(
        &self,
        config: BuildConfig,
        output_directory: PathBuf,
        output_files: Vec<PathBuf>,
        duration_ms: u128,
    ) -> BuildResult {
        BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms,
            platform: Platform::Android,
            target: Some("apk".to_string()),
        }
    }
}

impl AppBuilder for AndroidAabBuilder {
    fn name(&self) -> &str {
        "android"
    }
    fn platform(&self) -> Platform {
        Platform::Android
    }
    fn matches(&self, platform: &Platform, target: Option<&str>) -> bool {
        platform == &Platform::Android && target == Some("aab")
    }
    fn is_supported_on_current_platform(&self) -> bool {
        true
    }
    fn build_subcommand(&self) -> &str {
        "appbundle"
    }
    fn resolve_output_files(
        &self,
        config: &BuildConfig,
        _environment: Option<&HashMap<String, String>>,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        let mut build_mode = config.mode().as_str().to_string();
        let output_directory = if let Some(flavor) = config.flavor() {
            build_mode = sentence_case(&build_mode);
            PathBuf::from(format!("build/app/outputs/bundle/{}{}", flavor, build_mode))
        } else {
            PathBuf::from(format!("build/app/outputs/bundle/{}", build_mode))
        };
        let pattern = if let Some(flavor) = config.flavor() {
            format!(
                "{}/**/*-{}-{}.aab",
                output_directory.display(),
                flavor,
                config.mode().as_str()
            )
        } else {
            format!(
                "{}/**/*-{}.aab",
                output_directory.display(),
                config.mode().as_str()
            )
        };
        Ok((output_directory, resolve_glob(&pattern)?))
    }
    fn build_result(
        &self,
        config: BuildConfig,
        output_directory: PathBuf,
        output_files: Vec<PathBuf>,
        duration_ms: u128,
    ) -> BuildResult {
        BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms,
            platform: Platform::Android,
            target: Some("aab".to_string()),
        }
    }
}

/// Auto-generates a temporary `ExportOptions.plist` for Flutter iOS builds when
/// neither `--export-options-plist` nor `--no-codesign` was supplied.
///
/// Scans installed provisioning profiles for `ios/Runner.xcodeproj`'s main App
/// and App Extension Bundle IDs, validates expiration and local Keychain
/// private keys before invoking `flutter build ipa`, and injects
/// `export-options-plist` into `arguments` (removing `export-method` because
/// `flutter build ipa` rejects passing both flags together).
pub(crate) fn prepare_ios_export_options(
    arguments: &mut Map<String, Value>,
) -> Result<Option<NamedTempFile>, BuildError> {
    let dirs = default_provisioning_profiles_dirs();
    let identities = installed_code_signing_identity_sha1s();
    prepare_ios_export_options_with(
        arguments,
        Path::new("ios/Runner.xcodeproj"),
        &dirs,
        identities.as_deref(),
        SystemTime::now(),
    )
}

pub(crate) fn prepare_ios_export_options_with(
    arguments: &mut Map<String, Value>,
    xcodeproj: &Path,
    profiles_dirs: &[PathBuf],
    available_identities: Option<&[String]>,
    now: SystemTime,
) -> Result<Option<NamedTempFile>, BuildError> {
    if arguments.contains_key("no-codesign") || arguments.contains_key("export-options-plist") {
        return Ok(None);
    }

    let raw_method = arguments
        .get("export-method")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let parsed_method = raw_method
        .as_deref()
        .map(|m| {
            m.parse::<ExportMethod>()
                .map_err(|e| BuildError::InvalidArgument(e.to_string()))
        })
        .transpose()?;

    let flavor = arguments
        .get("flavor")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let bundle_ids = discover_bundle_ids_from_xcodeproj(xcodeproj, flavor);
    if bundle_ids.is_empty() {
        return Ok(None);
    }

    let profiles = scan_provisioning_profiles(profiles_dirs);
    let mut request = ExportOptionsRequest::new(Platform::IOS, bundle_ids);
    request.export_method = parsed_method;
    request.searched_dirs = profiles_dirs.to_vec();
    request.now = now;

    match generate_export_options(&request, &profiles, available_identities) {
        Ok(generated) => {
            let temp = generated.write_temp_file().map_err(|e| {
                BuildError::Io(format!(
                    "Failed to write temporary ExportOptions.plist: {e}"
                ))
            })?;
            eprintln!(
                "[fastforge] Generated temporary ExportOptions.plist (method={}, teamID={}, profiles={})",
                generated.method,
                generated.team_id,
                generated.provisioning_profiles.len()
            );
            arguments.remove("export-method");
            arguments.insert(
                "export-options-plist".to_string(),
                Value::String(temp.path().to_string_lossy().into_owned()),
            );
            Ok(Some(temp))
        }
        Err(ProvisioningError::NoMatchingProfile { .. }) if parsed_method.is_some() => Ok(None),
        Err(ProvisioningError::NoMatchingProfile { .. }) if profiles.is_empty() => Ok(None),
        Err(err) => Err(BuildError::InvalidArgument(err.to_string())),
    }
}

impl AppBuilder for IOSBuilder {
    fn name(&self) -> &str {
        "ios"
    }
    fn platform(&self) -> Platform {
        Platform::IOS
    }
    fn matches(&self, platform: &Platform, target: Option<&str>) -> bool {
        platform == &Platform::IOS && target.is_none_or(|t| matches!(t, "ipa" | "custom"))
    }
    fn is_supported_on_current_platform(&self) -> bool {
        current_platform() == Some(Platform::MacOS)
    }
    fn build_subcommand(&self) -> &str {
        "ipa"
    }
    fn validate_arguments(&self, config: &BuildConfig) -> Result<(), BuildError> {
        if !config.arguments.contains_key("no-codesign")
            && !config.arguments.contains_key("export-options-plist")
            && !config.arguments.contains_key("export-method")
        {
            return Err(BuildError::InvalidArgument(
                "Missing `export-options-plist` or `export-method` build argument.".to_string(),
            ));
        }
        Ok(())
    }
    fn resolve_output_files(
        &self,
        config: &BuildConfig,
        _environment: Option<&HashMap<String, String>>,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        // With `--no-codesign`, `flutter build ipa` stops after the archive,
        // so the output is the unsigned `.app` the ipa packager wraps.
        let (output_directory, pattern) = if config.arguments.contains_key("no-codesign") {
            (
                PathBuf::from("build/ios/archive"),
                "*.xcarchive/Products/Applications/*.app",
            )
        } else {
            (PathBuf::from("build/ios/ipa"), "**/*.ipa")
        };
        let mut files = resolve_glob(&format!("{}/{}", output_directory.display(), pattern))?;
        files.sort_by(|a, b| {
            let am = a.metadata().and_then(|m| m.modified()).ok();
            let bm = b.metadata().and_then(|m| m.modified()).ok();
            bm.cmp(&am)
        });
        if let Some(first) = files.first().cloned() {
            Ok((output_directory, vec![first]))
        } else {
            Ok((output_directory, vec![]))
        }
    }
    fn build_result(
        &self,
        config: BuildConfig,
        output_directory: PathBuf,
        output_files: Vec<PathBuf>,
        duration_ms: u128,
    ) -> BuildResult {
        BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms,
            platform: Platform::IOS,
            target: Some("ipa".to_string()),
        }
    }
}

impl AppBuilder for MacOSBuilder {
    fn name(&self) -> &str {
        "macos"
    }
    fn platform(&self) -> Platform {
        Platform::MacOS
    }
    fn matches(&self, platform: &Platform, _target: Option<&str>) -> bool {
        platform == &Platform::MacOS
    }
    fn is_supported_on_current_platform(&self) -> bool {
        current_platform() == Some(Platform::MacOS)
    }
    fn build_subcommand(&self) -> &str {
        "macos"
    }
    fn resolve_output_files(
        &self,
        config: &BuildConfig,
        _environment: Option<&HashMap<String, String>>,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        let build_mode = sentence_case(config.mode().as_str());
        let output_directory = if let Some(flavor) = config.flavor() {
            PathBuf::from(format!(
                "build/macos/Build/Products/{}-{}",
                build_mode, flavor
            ))
        } else {
            PathBuf::from(format!("build/macos/Build/Products/{}", build_mode))
        };

        // Read PRODUCT_NAME from AppInfo.xcconfig to target the exact .app bundle.
        // Falls back to a wildcard if the file is missing or unparseable.
        // Falls back to any `.app` (Dart's `*.app`) when the named bundle is
        // not there, e.g. a flavor renames the product or the value uses
        // `$(VAR)` substitutions.
        let mut files =
            match read_product_name_from_xcconfig("macos/Runner/Configs/AppInfo.xcconfig") {
                Some(product_name) => resolve_glob(&format!(
                    "{}/{}.app",
                    output_directory.display(),
                    glob::Pattern::escape(&product_name)
                ))?,
                None => Vec::new(),
            };
        if files.is_empty() {
            files = resolve_glob(&format!("{}/*.app", output_directory.display()))?;
        }
        Ok((output_directory, files))
    }
    fn build_result(
        &self,
        config: BuildConfig,
        output_directory: PathBuf,
        output_files: Vec<PathBuf>,
        duration_ms: u128,
    ) -> BuildResult {
        BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms,
            platform: Platform::MacOS,
            target: None,
        }
    }
}

impl AppBuilder for WindowsBuilder {
    fn name(&self) -> &str {
        "windows"
    }
    fn platform(&self) -> Platform {
        Platform::Windows
    }
    fn matches(&self, platform: &Platform, _target: Option<&str>) -> bool {
        platform == &Platform::Windows
    }
    fn is_supported_on_current_platform(&self) -> bool {
        current_platform() == Some(Platform::Windows)
    }
    fn build_subcommand(&self) -> &str {
        "windows"
    }
    fn outputs_directory(&self) -> bool {
        true
    }
    fn resolve_output_files(
        &self,
        config: &BuildConfig,
        environment: Option<&HashMap<String, String>>,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        let build_mode = sentence_case(config.mode().as_str());
        let processor_architecture = environment
            .and_then(|env| env.get("PROCESSOR_ARCHITECTURE").cloned())
            .or_else(|| std::env::var("PROCESSOR_ARCHITECTURE").ok())
            .unwrap_or_default();
        let arch = if processor_architecture.eq_ignore_ascii_case("ARM64") {
            "arm64"
        } else {
            "x64"
        };

        let output_directory = if let Some(flavor) = config.flavor() {
            // Flutter 3.47+ isolates Windows flavor builds under
            // `build/windows/<arch>/<flavor>/runner/<Mode>`.
            PathBuf::from(format!(
                "build/windows/{}/{}/runner/{}",
                arch, flavor, build_mode
            ))
        } else {
            // Flutter < 3.15 had no arch segment in the Windows output path.
            let legacy_layout = current_platform() == Some(Platform::Windows)
                && command::FlutterCommand::new(environment)
                    .version()
                    .is_ok_and(|version| {
                        version.flutter_version.is_some() && !version.is_greater_or_equal("3.15.0")
                    });
            if legacy_layout {
                PathBuf::from(format!("build/windows/runner/{}", build_mode))
            } else {
                PathBuf::from(format!("build/windows/{}/runner/{}", arch, build_mode))
            }
        };
        Ok((output_directory, Vec::new()))
    }
    fn build_result(
        &self,
        config: BuildConfig,
        output_directory: PathBuf,
        output_files: Vec<PathBuf>,
        duration_ms: u128,
    ) -> BuildResult {
        BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms,
            platform: Platform::Windows,
            target: None,
        }
    }
}

impl AppBuilder for LinuxBuilder {
    fn name(&self) -> &str {
        "linux"
    }
    fn platform(&self) -> Platform {
        Platform::Linux
    }
    fn matches(&self, platform: &Platform, _target: Option<&str>) -> bool {
        platform == &Platform::Linux
    }
    fn is_supported_on_current_platform(&self) -> bool {
        current_platform() == Some(Platform::Linux)
    }
    fn build_subcommand(&self) -> &str {
        "linux"
    }
    fn outputs_directory(&self) -> bool {
        true
    }
    fn resolve_output_files(
        &self,
        config: &BuildConfig,
        _environment: Option<&HashMap<String, String>>,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        let output_directory = if let Some(flavor) = config.flavor() {
            PathBuf::from(format!(
                "build/linux/{}/{}/{}/bundle",
                linux_arch(),
                flavor,
                config.mode().as_str()
            ))
        } else {
            PathBuf::from(format!(
                "build/linux/{}/{}/bundle",
                linux_arch(),
                config.mode().as_str()
            ))
        };
        Ok((output_directory, Vec::new()))
    }
    fn build_result(
        &self,
        config: BuildConfig,
        output_directory: PathBuf,
        output_files: Vec<PathBuf>,
        duration_ms: u128,
    ) -> BuildResult {
        BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms,
            platform: Platform::Linux,
            target: None,
        }
    }
}

impl AppBuilder for WebBuilder {
    fn name(&self) -> &str {
        "web"
    }
    fn platform(&self) -> Platform {
        Platform::Web
    }
    fn matches(&self, platform: &Platform, _target: Option<&str>) -> bool {
        platform == &Platform::Web
    }
    fn is_supported_on_current_platform(&self) -> bool {
        true
    }
    fn build_subcommand(&self) -> &str {
        "web"
    }
    fn outputs_directory(&self) -> bool {
        true
    }
    fn resolve_output_files(
        &self,
        _config: &BuildConfig,
        _environment: Option<&HashMap<String, String>>,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        Ok((PathBuf::from("build/web"), Vec::new()))
    }
    fn build_result(
        &self,
        config: BuildConfig,
        output_directory: PathBuf,
        output_files: Vec<PathBuf>,
        duration_ms: u128,
    ) -> BuildResult {
        BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms,
            platform: Platform::Web,
            target: None,
        }
    }
}

impl AppBuilder for OhosHapBuilder {
    fn name(&self) -> &str {
        "ohos"
    }
    fn platform(&self) -> Platform {
        Platform::Ohos
    }
    fn matches(&self, platform: &Platform, target: Option<&str>) -> bool {
        platform == &Platform::Ohos && target == Some("hap")
    }
    fn is_supported_on_current_platform(&self) -> bool {
        true
    }
    fn build_subcommand(&self) -> &str {
        "hap"
    }
    fn resolve_output_files(
        &self,
        config: &BuildConfig,
        _environment: Option<&HashMap<String, String>>,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        let flavor = config.flavor().unwrap_or("default");
        let output_directory = PathBuf::from(format!("ohos/entry/build/{0}/outputs/{0}", flavor));
        let files = resolve_ohos_output_files(&output_directory, flavor, "hap", config)?;
        Ok((output_directory, files))
    }
    fn build_result(
        &self,
        config: BuildConfig,
        output_directory: PathBuf,
        output_files: Vec<PathBuf>,
        duration_ms: u128,
    ) -> BuildResult {
        BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms,
            platform: Platform::Ohos,
            target: Some("hap".to_string()),
        }
    }
}

impl AppBuilder for OhosAppBuilder {
    fn name(&self) -> &str {
        "ohos"
    }
    fn platform(&self) -> Platform {
        Platform::Ohos
    }
    fn matches(&self, platform: &Platform, target: Option<&str>) -> bool {
        platform == &Platform::Ohos && target == Some("app")
    }
    fn is_supported_on_current_platform(&self) -> bool {
        true
    }
    fn build_subcommand(&self) -> &str {
        "app"
    }
    fn resolve_output_files(
        &self,
        config: &BuildConfig,
        _environment: Option<&HashMap<String, String>>,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        let flavor = config.flavor().unwrap_or("default");
        let output_directory = PathBuf::from(format!("ohos/build/outputs/{}", flavor));
        let files = resolve_ohos_output_files(&output_directory, flavor, "app", config)?;
        Ok((output_directory, files))
    }
    fn build_result(
        &self,
        config: BuildConfig,
        output_directory: PathBuf,
        output_files: Vec<PathBuf>,
        duration_ms: u128,
    ) -> BuildResult {
        BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms,
            platform: Platform::Ohos,
            target: Some("app".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::FlutterAppBuilder;
    use serde_json::{Map, Value};
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn android_apk_selection_follows_split_per_abi() {
        let files = || {
            [
                "build/app/outputs/flutter-apk/app-arm64-v8a-release.apk",
                "build/app/outputs/flutter-apk/app-armeabi-v7a-release.apk",
                "build/app/outputs/flutter-apk/app-release.apk",
                "build/app/outputs/flutter-apk/app-x86_64-release.apk",
            ]
            .map(PathBuf::from)
            .to_vec()
        };
        let names = |files: Vec<PathBuf>| {
            files
                .iter()
                .map(|f| f.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(select_apks(files(), false)), ["app-release.apk"]);
        assert_eq!(
            names(select_apks(files(), true)),
            [
                "app-arm64-v8a-release.apk",
                "app-armeabi-v7a-release.apk",
                "app-x86_64-release.apk",
            ]
        );
    }

    #[test]
    fn android_apk_selection_falls_back_when_only_abi_splits_exist() {
        let split_only = [
            "build/app/outputs/flutter-apk/app-arm64-v8a-release.apk",
            "build/app/outputs/flutter-apk/app-armeabi-v7a-release.apk",
            "build/app/outputs/flutter-apk/app-x86_64-release.apk",
            "build/app/outputs/flutter-apk/app-x86-release.apk",
        ]
        .map(PathBuf::from)
        .to_vec();
        let names = |files: Vec<PathBuf>| {
            files
                .iter()
                .map(|f| f.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };

        // Gradle `splits { abi { enable true } }` without `--split-per-abi`:
        // filtering out ABI APKs yields empty, so fall back to keeping them.
        assert_eq!(
            names(select_apks(split_only, false)),
            [
                "app-arm64-v8a-release.apk",
                "app-armeabi-v7a-release.apk",
                "app-x86_64-release.apk",
                "app-x86-release.apk",
            ]
        );

        // Empty input stays empty.
        assert!(select_apks(Vec::new(), false).is_empty());

        // When `--split-per-abi` is explicitly requested, do not fall back to universal APK.
        let universal_only = vec![PathBuf::from(
            "build/app/outputs/flutter-apk/app-release.apk",
        )];
        assert!(select_apks(universal_only, true).is_empty());
    }

    #[test]
    fn android_apk_path_resolution() {
        let mut args = Map::new();
        args.insert("flavor".to_string(), Value::String("dev".to_string()));
        let config = BuildConfig::new(args);
        let (dir, _) = AndroidApkBuilder
            .resolve_output_files(&config, None)
            .expect("resolve should work");
        assert_eq!(dir.to_string_lossy(), "build/app/outputs/flutter-apk");
    }

    #[test]
    fn ios_matches_ipa_custom_and_none() {
        assert!(IOSBuilder.matches(&Platform::IOS, None));
        assert!(IOSBuilder.matches(&Platform::IOS, Some("ipa")));
        assert!(IOSBuilder.matches(&Platform::IOS, Some("custom")));
        assert!(!IOSBuilder.matches(&Platform::IOS, Some("apk")));
        assert!(!IOSBuilder.matches(&Platform::Android, Some("custom")));

        let app_builder = FlutterAppBuilder::default();
        assert!(
            app_builder
                .is_supported_on_current_platform(&Platform::IOS, Some("custom"))
                .is_some()
        );
    }

    #[test]
    fn ios_argument_validation() {
        let config = BuildConfig::new(Map::new());
        let err = IOSBuilder
            .validate_arguments(&config)
            .expect_err("must fail");
        assert!(
            err.to_string()
                .contains("Missing `export-options-plist` or `export-method`")
        );
    }

    #[test]
    fn ios_no_codesign_needs_no_export_options() {
        let mut args = Map::new();
        args.insert("no-codesign".to_string(), Value::Bool(true));
        assert!(
            IOSBuilder
                .validate_arguments(&BuildConfig::new(args))
                .is_ok()
        );
    }

    #[test]
    fn flutter_ios_auto_generates_export_options_plist_for_app_and_extension() {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;
        use sha1::{Digest, Sha1};
        use std::time::{Duration, UNIX_EPOCH};

        let tmp = tempdir().unwrap();
        let xcodeproj = tmp.path().join("ios/Runner.xcodeproj");
        let profiles_dir = tmp.path().join("profiles");
        fs::create_dir_all(&xcodeproj).unwrap();
        fs::create_dir_all(&profiles_dir).unwrap();

        fs::write(
            xcodeproj.join("project.pbxproj"),
            r#"// !$*UTF8*$!
{
/* Begin PBXNativeTarget section */
		1111 /* Runner */ = {
			isa = PBXNativeTarget;
			buildConfigurationList = 2222;
			productType = "com.apple.product-type.application";
		};
		3333 /* ShareExt */ = {
			isa = PBXNativeTarget;
			buildConfigurationList = 4444;
			productType = "com.apple.product-type.app-extension";
		};
/* End PBXNativeTarget section */
/* Begin XCBuildConfiguration section */
		2223 /* Release */ = {
			isa = XCBuildConfiguration;
			buildSettings = { PRODUCT_BUNDLE_IDENTIFIER = com.acme.flutterapp; };
			name = Release;
		};
		4445 /* Release */ = {
			isa = XCBuildConfiguration;
			buildSettings = { PRODUCT_BUNDLE_IDENTIFIER = com.acme.flutterapp.share; };
			name = Release;
		};
/* End XCBuildConfiguration section */
/* Begin XCConfigurationList section */
		2222 = { isa = XCConfigurationList; buildConfigurations = (2223,); };
		4444 = { isa = XCConfigurationList; buildConfigurations = (4445,); };
/* End XCConfigurationList section */
}
"#,
        )
        .unwrap();

        let cert_der = b"flutter-dist-cert";
        let cert_sha1 = {
            let mut hex = String::new();
            for b in Sha1::digest(cert_der) {
                hex.push_str(&format!("{b:02X}"));
            }
            hex
        };
        let cert_b64 = STANDARD.encode(cert_der);

        let write_profile = |file: &str, name: &str, uuid: &str, app_id: &str| {
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>Name</key><string>{name}</string>
  <key>UUID</key><string>{uuid}</string>
  <key>TeamIdentifier</key><array><string>TEAM000001</string></array>
  <key>ApplicationIdentifierPrefix</key><array><string>TEAM000001</string></array>
  <key>Platform</key><array><string>iOS</string></array>
  <key>ExpirationDate</key><date>2027-06-01T00:00:00Z</date>
  <key>DeveloperCertificates</key><array><data>{cert_b64}</data></array>
  <key>Entitlements</key><dict>
    <key>application-identifier</key><string>{app_id}</string>
    <key>get-task-allow</key><false/>
  </dict>
</dict></plist>"#
            );
            fs::write(profiles_dir.join(file), xml).unwrap();
        };

        write_profile(
            "main.mobileprovision",
            "Acme Main AppStore",
            "UUID-M",
            "TEAM000001.com.acme.flutterapp",
        );
        write_profile(
            "ext.mobileprovision",
            "Acme Share AppStore",
            "UUID-E",
            "TEAM000001.com.acme.flutterapp.share",
        );

        let now = UNIX_EPOCH + Duration::from_secs(1_780_272_000);

        // No export-options-plist AND no export-method -> auto-generates!
        let mut args = Map::new();
        let guard = prepare_ios_export_options_with(
            &mut args,
            &xcodeproj,
            std::slice::from_ref(&profiles_dir),
            Some(std::slice::from_ref(&cert_sha1)),
            now,
        )
        .unwrap()
        .expect("should generate temporary ExportOptions.plist");

        let plist_path = args
            .get("export-options-plist")
            .and_then(Value::as_str)
            .expect("export-options-plist injected");
        assert!(!args.contains_key("export-method"));
        let content = fs::read_to_string(plist_path).unwrap();
        assert!(content.contains("app-store-connect"), "{content}");
        assert!(content.contains("TEAM000001"), "{content}");
        assert!(content.contains("Acme Main AppStore"), "{content}");
        assert!(content.contains("Acme Share AppStore"), "{content}");
        assert!(
            IOSBuilder
                .validate_arguments(&BuildConfig::new(args))
                .is_ok()
        );
        drop(guard);

        // Missing local private key fails fast before build.
        let mut missing_key_args = Map::new();
        let err = prepare_ios_export_options_with(
            &mut missing_key_args,
            &xcodeproj,
            std::slice::from_ref(&profiles_dir),
            Some(&["0000000000000000000000000000000000000000".to_string()]),
            now,
        )
        .unwrap_err();
        assert!(err.to_string().contains("private key"), "{err}");
    }

    #[test]
    fn windows_path_for_new_flutter_version() {
        let config = BuildConfig::new(Map::new());
        let (path, _) = WindowsBuilder
            .resolve_output_files(&config, None)
            .expect("resolve path");
        assert_eq!(path.to_string_lossy(), "build/windows/x64/runner/Release");
    }

    #[test]
    fn windows_flavor_path_resolution() {
        let mut args = Map::new();
        args.insert("flavor".to_string(), Value::String("Staging".to_string()));
        let (path, _) = WindowsBuilder
            .resolve_output_files(&BuildConfig::new(args.clone()), None)
            .expect("resolve release flavor path");
        assert_eq!(
            path.to_string_lossy(),
            "build/windows/x64/Staging/runner/Release"
        );

        let mut env = HashMap::new();
        env.insert("PROCESSOR_ARCHITECTURE".to_string(), "ARM64".to_string());
        args.insert("profile".to_string(), Value::Bool(true));
        let (arm_path, _) = WindowsBuilder
            .resolve_output_files(&BuildConfig::new(args), Some(&env))
            .expect("resolve arm64 profile flavor path");
        assert_eq!(
            arm_path.to_string_lossy(),
            "build/windows/arm64/Staging/runner/Profile"
        );

        let mut blank_args = Map::new();
        blank_args.insert("flavor".to_string(), Value::String(String::new()));
        let (blank_path, _) = WindowsBuilder
            .resolve_output_files(&BuildConfig::new(blank_args), None)
            .expect("resolve blank flavor path");
        assert_eq!(
            blank_path.to_string_lossy(),
            "build/windows/x64/runner/Release"
        );
    }

    #[test]
    fn linux_flavor_path_resolution() {
        let arch = linux_arch();

        let (plain, _) = LinuxBuilder
            .resolve_output_files(&BuildConfig::new(Map::new()), None)
            .expect("resolve plain path");
        assert_eq!(
            plain.to_string_lossy(),
            format!("build/linux/{arch}/release/bundle")
        );

        let mut args = Map::new();
        args.insert("flavor".to_string(), Value::String("Staging".to_string()));
        let (flavored, _) = LinuxBuilder
            .resolve_output_files(&BuildConfig::new(args.clone()), None)
            .expect("resolve flavored release path");
        assert_eq!(
            flavored.to_string_lossy(),
            format!("build/linux/{arch}/Staging/release/bundle")
        );

        args.insert("profile".to_string(), Value::Bool(true));
        let (profile, _) = LinuxBuilder
            .resolve_output_files(&BuildConfig::new(args), None)
            .expect("resolve flavored profile path");
        assert_eq!(
            profile.to_string_lossy(),
            format!("build/linux/{arch}/Staging/profile/bundle")
        );

        let mut blank_args = Map::new();
        blank_args.insert("flavor".to_string(), Value::String("  ".to_string()));
        let (blank, _) = LinuxBuilder
            .resolve_output_files(&BuildConfig::new(blank_args), None)
            .expect("resolve blank flavor path");
        assert_eq!(
            blank.to_string_lossy(),
            format!("build/linux/{arch}/release/bundle")
        );
    }

    #[test]
    fn ohos_default_flavor() {
        let config = BuildConfig::new(Map::new());
        let (path, _) = OhosHapBuilder
            .resolve_output_files(&config, None)
            .expect("resolve path");
        assert_eq!(
            path.to_string_lossy(),
            "ohos/entry/build/default/outputs/default"
        );
        let (app_path, _) = OhosAppBuilder
            .resolve_output_files(&config, None)
            .expect("resolve app path");
        assert_eq!(app_path.to_string_lossy(), "ohos/build/outputs/default");
    }

    #[test]
    fn ohos_prefers_signed_and_falls_back_to_unsigned() {
        for ext in ["hap", "app"] {
            let dir = tempdir().expect("tempdir");
            let signed = dir.path().join(format!("entry-default-signed.{ext}"));
            let unsigned = dir.path().join(format!("entry-default-unsigned.{ext}"));
            fs::write(&unsigned, b"unsigned").expect("write unsigned");

            // Only unsigned exists -> falls back to unsigned.
            let default_cfg = BuildConfig::new(Map::new());
            let found = resolve_ohos_output_files(dir.path(), "default", ext, &default_cfg)
                .expect("resolve unsigned fallback");
            assert_eq!(found, vec![unsigned.clone()]);

            // Both signed and unsigned exist -> prefers signed by default.
            fs::write(&signed, b"signed").expect("write signed");
            let found = resolve_ohos_output_files(dir.path(), "default", ext, &default_cfg)
                .expect("resolve signed preferred");
            assert_eq!(found, vec![signed.clone()]);

            // Explicitly falsy `no-codesign: false` still prefers signed.
            let mut falsy_args = Map::new();
            falsy_args.insert("no-codesign".to_string(), Value::Bool(false));
            let found = resolve_ohos_output_files(
                dir.path(),
                "default",
                ext,
                &BuildConfig::new(falsy_args),
            )
            .expect("resolve with falsy no-codesign");
            assert_eq!(found, vec![signed.clone()]);

            // With `no-codesign` present (true / null / empty string) -> selects unsigned only.
            for flag_value in [Value::Bool(true), Value::Null, Value::String(String::new())] {
                let mut args = Map::new();
                args.insert("no-codesign".to_string(), flag_value);
                let found =
                    resolve_ohos_output_files(dir.path(), "default", ext, &BuildConfig::new(args))
                        .expect("resolve with no-codesign");
                assert_eq!(found, vec![unsigned.clone()]);
            }

            // With `no-codesign` present and only signed artifact existing -> returns empty.
            fs::remove_file(&unsigned).expect("remove unsigned");
            let mut args = Map::new();
            args.insert("no-codesign".to_string(), Value::Bool(true));
            let found =
                resolve_ohos_output_files(dir.path(), "default", ext, &BuildConfig::new(args))
                    .expect("resolve no-codesign missing unsigned");
            assert!(found.is_empty());
        }
    }

    #[test]
    fn macos_profile_mode_path() {
        let mut args = Map::new();
        args.insert("profile".to_string(), Value::Bool(true));
        let config = BuildConfig::new(args);
        let (path, _) = MacOSBuilder
            .resolve_output_files(&config, None)
            .expect("resolve path");
        assert_eq!(path.to_string_lossy(), "build/macos/Build/Products/Profile");
    }

    #[test]
    fn android_aab_flavor_path() {
        let mut args = Map::new();
        args.insert("flavor".to_string(), Value::String("dev".to_string()));
        let config = BuildConfig::new(args);
        let (path, _) = AndroidAabBuilder
            .resolve_output_files(&config, None)
            .expect("resolve path");
        assert_eq!(
            path.to_string_lossy(),
            "build/app/outputs/bundle/devRelease"
        );
    }
}
