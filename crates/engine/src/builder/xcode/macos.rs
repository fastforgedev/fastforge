use fastforge_core::{AppBuilder, BuildConfig, BuildError, BuildResult, Platform};
use glob::glob;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::helpers::{extract_optional_str, extract_str, run};

// ─── MacOSXcodeBuilder ─────────────────────────────────────────────────────────

/// A builder for native macOS Xcode projects.
///
/// Unlike the Flutter `MacOSBuilder`, this runs `xcodebuild` directly and
/// resolves the `.app` bundle from the Xcode build products directory.
///
/// # Minimum viable invocation
///
/// ```text
/// platform = "macos"
/// target   = "macos-xcode"  (distinct from Flutter's "macos")
/// arguments = {
///   "project":     "macos/Runner.xcodeproj",   // path to .xcodeproj
///   "scheme":      "Runner",                    // Xcode scheme name
///   "configuration": "Release",                 // Debug / Release / Profile
///   "derived-data-path": "macos/build",         // optional, defaults to Xcode default
///   "product-name": "ownCal",                   // the .app name (from AppInfo.xcconfig)
///   "xcconfig-override": "Runner/Configs/Release.xcconfig", // optional
/// }
/// ```
pub struct MacOSXcodeBuilder;

impl MacOSXcodeBuilder {
    /// Builds the `xcodebuild` argument list for `config`.
    pub fn xcodebuild_arguments(&self, config: &BuildConfig) -> Result<Vec<String>, BuildError> {
        let project = extract_str(config, "project")?;
        let scheme = extract_str(config, "scheme")?;
        let configuration = extract_optional_str(config, "configuration").unwrap_or("Release");

        let mut args = vec![
            "-project".to_string(),
            project.to_string(),
            "-scheme".to_string(),
            scheme.to_string(),
            "-configuration".to_string(),
            configuration.to_string(),
        ];

        if let Some(sdk) = extract_optional_str(config, "sdk") {
            args.extend(["-sdk".to_string(), sdk.to_string()]);
        }

        if let Some(ddp) = extract_optional_str(config, "derived-data-path") {
            args.extend(["-derivedDataPath".to_string(), ddp.to_string()]);
        }

        if let Some(xc) = extract_optional_str(config, "xcconfig-override") {
            args.extend(["-xcconfig".to_string(), xc.to_string()]);
        }

        if let Some(arch) = extract_optional_str(config, "arch") {
            args.push(format!("ARCHS={arch}"));
            args.push("ONLY_ACTIVE_ARCH=NO".to_string());
        }

        let mut has_marketing_version = false;
        let mut has_project_version = false;
        if let Some(settings) = config.arguments.get("build-settings") {
            let Some(map) = settings.as_object() else {
                return Err(BuildError::InvalidArgument(
                    "`build-settings` must be an object of KEY to VALUE pairs".to_string(),
                ));
            };
            for (key, value) in map {
                if key == "MARKETING_VERSION" {
                    has_marketing_version = true;
                } else if key == "CURRENT_PROJECT_VERSION" {
                    has_project_version = true;
                }
                let val = match value {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                args.push(format!("{key}={val}"));
            }
        }

        if !has_marketing_version
            && let Some(build_name) = extract_optional_str(config, "build-name")
        {
            args.push(format!("MARKETING_VERSION={build_name}"));
        }
        if !has_project_version
            && let Some(build_number) = extract_optional_str(config, "build-number")
        {
            args.push(format!("CURRENT_PROJECT_VERSION={build_number}"));
        }

        if let Some(flags) = config
            .arguments
            .get("extra-flags")
            .and_then(|v| v.as_array())
        {
            for flag in flags {
                if let Some(f) = flag.as_str() {
                    args.push(f.to_string());
                }
            }
        }

        Ok(args)
    }
}

// ─── AppBuilder impl ──────────────────────────────────────────────────────────

impl AppBuilder for MacOSXcodeBuilder {
    fn name(&self) -> &str {
        "macos-xcode"
    }

    fn platform(&self) -> Platform {
        Platform::MacOS
    }

    fn matches(&self, platform: &Platform, target: Option<&str>) -> bool {
        platform == &Platform::MacOS && target == Some("macos-xcode")
    }

    fn is_supported_on_current_platform(&self) -> bool {
        Platform::current() == Some(Platform::MacOS)
    }

    fn build_subcommand(&self) -> &str {
        "macos-xcode"
    }

    fn validate_arguments(&self, config: &BuildConfig) -> Result<(), BuildError> {
        extract_str(config, "project")?;
        extract_str(config, "scheme")?;
        Ok(())
    }

    fn resolve_output_files(
        &self,
        config: &BuildConfig,
        _environment: Option<&HashMap<String, String>>,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        let project = extract_str(config, "project")?;
        let _scheme = extract_str(config, "scheme")?;
        let configuration = extract_optional_str(config, "configuration").unwrap_or("Release");
        let product_name = extract_optional_str(config, "product-name");
        let derived_data_path = extract_optional_str(config, "derived-data-path");

        // Determine the build products directory. When `-derivedDataPath` is
        // passed to `xcodebuild`, it places build products under
        // `<derivedDataPath>/Build/Products/<configuration>/`, not directly
        // under `<derivedDataPath>/<configuration>/`.
        let products_dir: PathBuf = if let Some(ddp) = derived_data_path {
            PathBuf::from(ddp)
                .join("Build")
                .join("Products")
                .join(configuration)
        } else {
            let project_dir = std::path::Path::new(project)
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."));
            project_dir.join("build").join(configuration)
        };

        let app_pattern = if let Some(name) = product_name {
            format!("{}/{}.app", products_dir.display(), name)
        } else {
            format!("{}/*.app", products_dir.display())
        };

        let mut files: Vec<PathBuf> = glob(&app_pattern)
            .map_err(|e| BuildError::Parse(format!("Invalid glob pattern: {}", e)))?
            .filter_map(Result::ok)
            .collect();
        files.sort();
        files.dedup();

        Ok((products_dir, files))
    }

    fn build_result(
        &self,
        config: BuildConfig,
        output_directory: PathBuf,
        output_files: Vec<PathBuf>,
        duration_ms: u128,
    ) -> BuildResult {
        let target = config
            .arguments
            .get("target")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);

        BuildResult {
            config,
            output_directory,
            output_files,
            duration_ms,
            platform: Platform::MacOS,
            target,
        }
    }
}

// ─── MacOSXcodeAppBuilder ────────────────────────────────────────────────────

/// High-level runner for native macOS Xcode projects.
///
/// Usage:
///
/// ```rust,ignore
/// let result = MacOSXcodeAppBuilder::default().build(
///     "macos",
///     Some("macos-xcode"),
///     args_map,
///     None,
/// )?;
/// ```
pub struct MacOSXcodeAppBuilder {
    builder: MacOSXcodeBuilder,
}

impl Default for MacOSXcodeAppBuilder {
    fn default() -> Self {
        Self {
            builder: MacOSXcodeBuilder,
        }
    }
}

impl MacOSXcodeAppBuilder {
    pub fn build(
        &self,
        platform: &str,
        _target: Option<&str>,
        arguments: serde_json::Map<String, serde_json::Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<BuildResult, BuildError> {
        if platform != "macos" {
            return Err(BuildError::UnsupportedBuilder(format!(
                "MacOSXcodeAppBuilder only handles platform=\"macos\", got \"{}\"",
                platform
            )));
        }

        let config = BuildConfig::new(arguments);
        self.builder.validate_arguments(&config)?;

        let xcode_args = self.builder.xcodebuild_arguments(&config)?;
        let mut cmd = Command::new("xcodebuild");
        cmd.args(&xcode_args);

        eprintln!(
            "$ {} {}",
            cmd.get_program().to_string_lossy(),
            cmd.get_args()
                .map(|a| a.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        );

        let start = std::time::Instant::now();

        if let Some(env) = &environment {
            cmd.envs(env);
        }
        run(&mut cmd)?;

        let duration = start.elapsed().as_millis();

        let (output_directory, output_files) = self
            .builder
            .resolve_output_files(&config, environment.as_ref())?;

        if output_files.is_empty() {
            return Err(BuildError::ArtifactNotFound(format!(
                "No .app bundle found in '{}'. \
                 Check your `project`, `scheme`, and `product-name` arguments.",
                output_directory.display()
            )));
        }

        if let Some(sign_identity) = extract_optional_str(&config, "sign-identity") {
            let app_path = &output_files[0];
            sign_macos_app_bundle(app_path, sign_identity, &config)?;
        } else if extract_optional_str(&config, "provisioning-profile").is_some() {
            return Err(BuildError::InvalidArgument(
                "`provisioning-profile` requires `sign-identity` to sign the macOS app bundle."
                    .to_string(),
            ));
        }

        Ok(self
            .builder
            .build_result(config, output_directory, output_files, duration))
    }
}

fn parse_optional_bool(config: &BuildConfig, key: &str, default: bool) -> bool {
    match config.arguments.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) if s.eq_ignore_ascii_case("true") => true,
        Some(Value::String(s)) if s.eq_ignore_ascii_case("false") => false,
        _ => default,
    }
}

fn codesign_base_args(sign_identity: &str, timestamp: bool, hardened_runtime: bool) -> Vec<String> {
    let mut args = vec![
        "--force".to_string(),
        "--sign".to_string(),
        sign_identity.to_string(),
        if timestamp {
            "--timestamp".to_string()
        } else {
            "--timestamp=none".to_string()
        },
    ];
    if hardened_runtime {
        args.extend(["--options".to_string(), "runtime".to_string()]);
    }
    args
}

fn plistbuddy_read(plist_path: &Path, key: &str) -> Result<String, BuildError> {
    let out = Command::new("/usr/libexec/PlistBuddy")
        .args([
            "-c",
            &format!("Print :{key}"),
            &plist_path.to_string_lossy(),
        ])
        .output()
        .map_err(|e| BuildError::Io(format!("PlistBuddy failed: {e}")))?;
    if !out.status.success() {
        return Err(BuildError::CommandFailed(format!(
            "PlistBuddy failed (exit {}): {}",
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn plistbuddy_set_string(plist_path: &Path, key: &str, value: &str) -> Result<(), BuildError> {
    let set_status = Command::new("/usr/libexec/PlistBuddy")
        .args([
            "-c",
            &format!("Set :{key} {value}"),
            &plist_path.to_string_lossy(),
        ])
        .output()
        .map_err(|e| BuildError::Io(format!("PlistBuddy failed: {e}")))?;
    if set_status.status.success() {
        return Ok(());
    }
    let add_out = Command::new("/usr/libexec/PlistBuddy")
        .args([
            "-c",
            &format!("Add :{key} string {value}"),
            &plist_path.to_string_lossy(),
        ])
        .output()
        .map_err(|e| BuildError::Io(format!("PlistBuddy failed: {e}")))?;
    if !add_out.status.success() {
        return Err(BuildError::CommandFailed(format!(
            "PlistBuddy failed (exit {}): {}",
            add_out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&add_out.stderr).trim()
        )));
    }
    Ok(())
}

/// Embeds an optional Mac App Store provisioning profile, merges App Store
/// entitlements, signs embedded dynamic libraries / signed resource bundles
/// and the `.app` itself, and verifies the signature with `codesign --verify`.
fn sign_macos_app_bundle(
    app_path: &Path,
    sign_identity: &str,
    config: &BuildConfig,
) -> Result<(), BuildError> {
    let contents = app_path.join("Contents");
    let frameworks = contents.join("Frameworks");
    let resources = contents.join("Resources");
    let profile_path = extract_optional_str(config, "provisioning-profile").map(PathBuf::from);
    let base_entitlements = extract_optional_str(config, "entitlements").map(PathBuf::from);
    let default_timestamp = profile_path.is_some() || sign_identity != "-";
    let timestamp = parse_optional_bool(config, "timestamp", default_timestamp);
    let hardened_runtime = parse_optional_bool(config, "hardened-runtime", false);
    let base_args = codesign_base_args(sign_identity, timestamp, hardened_runtime);

    let sign = |item: &Path, entitlements: Option<&Path>| {
        let mut args: Vec<std::ffi::OsString> = base_args.iter().map(Into::into).collect();
        if let Some(ent) = entitlements {
            args.push("--entitlements".into());
            args.push(ent.into());
        }
        args.push(item.into());
        fastforge_core::signing::codesign(args).map_err(BuildError::CommandFailed)
    };

    // 1. Sign embedded dylibs under Contents/Frameworks/.
    if frameworks.is_dir() {
        let mut dylibs: Vec<PathBuf> = std::fs::read_dir(&frameworks)
            .map_err(|e| BuildError::Io(format!("Failed to read {}: {e}", frameworks.display())))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "dylib"))
            .collect();
        dylibs.sort();
        for dylib in dylibs {
            sign(&dylib, None)?;
        }
    }

    // 2. Re-sign any nested resource bundles that already carry a signature.
    if resources.is_dir() {
        let mut bundles: Vec<PathBuf> = std::fs::read_dir(&resources)
            .map_err(|e| BuildError::Io(format!("Failed to read {}: {e}", resources.display())))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|ext| ext == "bundle")
                    && p.join("Contents/_CodeSignature").is_dir()
            })
            .collect();
        bundles.sort();
        for bundle in bundles {
            sign(&bundle, None)?;
        }
    }

    // 3. Embed provisioning profile (if provided) and prepare entitlements.
    let temp_dir = tempfile::Builder::new()
        .prefix("ff-sign-")
        .tempdir()
        .map_err(|e| BuildError::Io(format!("Failed to create signing temp dir: {e}")))?;

    let effective_entitlements: Option<PathBuf> = if let Some(profile) = profile_path {
        if !profile.is_file() {
            return Err(BuildError::InvalidArgument(format!(
                "Provisioning profile not found: {}",
                profile.display()
            )));
        }
        std::fs::copy(&profile, contents.join("embedded.provisionprofile"))
            .map_err(|e| BuildError::Io(format!("Failed to embed provisioning profile: {e}")))?;

        let decoded_plist = temp_dir.path().join("profile.plist");
        let cms_out = Command::new("security")
            .args(["cms", "-D", "-i", &profile.to_string_lossy()])
            .output()
            .map_err(|e| BuildError::Io(format!("Failed to run security cms: {e}")))?;
        if !cms_out.status.success() {
            return Err(BuildError::CommandFailed(format!(
                "security cms failed (exit {}): {}",
                cms_out.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&cms_out.stderr).trim()
            )));
        }
        std::fs::write(&decoded_plist, &cms_out.stdout)
            .map_err(|e| BuildError::Io(format!("Failed to write decoded profile plist: {e}")))?;

        let team_id = plistbuddy_read(&decoded_plist, "TeamIdentifier:0")?;
        let app_id = plistbuddy_read(
            &decoded_plist,
            "Entitlements:com.apple.application-identifier",
        )?;
        let bundle_id = plistbuddy_read(&contents.join("Info.plist"), "CFBundleIdentifier")?;
        let expected_app_id = format!("{team_id}.{bundle_id}");
        if app_id != expected_app_id {
            return Err(BuildError::InvalidArgument(format!(
                "Provisioning profile is for `{app_id}`, expected `{expected_app_id}`."
            )));
        }

        let merged = temp_dir.path().join("AppStore.entitlements");
        if let Some(base) = base_entitlements {
            std::fs::copy(&base, &merged).map_err(|e| {
                BuildError::Io(format!(
                    "Failed to copy base entitlements {}: {e}",
                    base.display()
                ))
            })?;
        } else {
            std::fs::write(
                &merged,
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
                 \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
                 <plist version=\"1.0\"><dict/></plist>\n",
            )
            .map_err(|e| BuildError::Io(format!("Failed to create entitlements plist: {e}")))?;
        }
        plistbuddy_set_string(&merged, "com.apple.application-identifier", &app_id)?;
        plistbuddy_set_string(&merged, "com.apple.developer.team-identifier", &team_id)?;
        Some(merged)
    } else {
        base_entitlements
    };

    // 4. Sign and verify the `.app` bundle.
    sign(app_path, effective_entitlements.as_deref())?;

    let mut verify_cmd = Command::new("codesign");
    verify_cmd
        .args(["--verify", "--strict", "--deep"])
        .arg(app_path);
    run(&mut verify_cmd)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validate_accepts_minimal_valid_config() {
        let mut args = serde_json::Map::new();
        args.insert("project".to_string(), json!("macos/Runner.xcodeproj"));
        args.insert("scheme".to_string(), json!("Runner"));
        let config = BuildConfig::new(args);
        assert!(MacOSXcodeBuilder.validate_arguments(&config).is_ok());
    }

    #[test]
    fn validate_rejects_missing_project() {
        let mut args = serde_json::Map::new();
        args.insert("scheme".to_string(), json!("Runner"));
        let config = BuildConfig::new(args);
        assert!(MacOSXcodeBuilder.validate_arguments(&config).is_err());
    }

    #[test]
    fn validate_rejects_missing_scheme() {
        let mut args = serde_json::Map::new();
        args.insert("project".to_string(), json!("macos/Runner.xcodeproj"));
        let config = BuildConfig::new(args);
        assert!(MacOSXcodeBuilder.validate_arguments(&config).is_err());
    }

    #[test]
    fn matches_target() {
        assert!(MacOSXcodeBuilder.matches(&Platform::MacOS, Some("macos-xcode")));
        assert!(!MacOSXcodeBuilder.matches(&Platform::MacOS, Some("macos")));
        assert!(!MacOSXcodeBuilder.matches(&Platform::MacOS, None));
        assert!(!MacOSXcodeBuilder.matches(&Platform::IOS, Some("macos-xcode")));
    }

    #[test]
    fn xcodebuild_arguments_support_build_name_number_arch_and_settings() {
        let mut args = serde_json::Map::new();
        args.insert("project".to_string(), json!("App.xcodeproj"));
        args.insert("scheme".to_string(), json!("App"));
        args.insert("arch".to_string(), json!("arm64"));
        args.insert("build-name".to_string(), json!("2.1.0"));
        args.insert("build-number".to_string(), json!("42"));
        args.insert(
            "build-settings".to_string(),
            json!({"CODE_SIGNING_ALLOWED": "NO", "MARKETING_VERSION": "2.2.0"}),
        );
        let config = BuildConfig::new(args);
        let built = MacOSXcodeBuilder.xcodebuild_arguments(&config).unwrap();
        assert!(built.contains(&"ARCHS=arm64".to_string()));
        assert!(built.contains(&"ONLY_ACTIVE_ARCH=NO".to_string()));
        assert!(built.contains(&"CODE_SIGNING_ALLOWED=NO".to_string()));
        // Explicit build-settings MARKETING_VERSION wins over build-name.
        assert!(built.contains(&"MARKETING_VERSION=2.2.0".to_string()));
        assert!(!built.contains(&"MARKETING_VERSION=2.1.0".to_string()));
        assert!(built.contains(&"CURRENT_PROJECT_VERSION=42".to_string()));
    }

    #[test]
    fn codesign_base_args_formats_timestamp_and_hardened_runtime() {
        let app_store = codesign_base_args("ABC123", true, false);
        assert_eq!(
            app_store,
            vec!["--force", "--sign", "ABC123", "--timestamp"]
        );
        let dev_id = codesign_base_args("Developer ID", true, true);
        assert_eq!(
            dev_id,
            vec![
                "--force",
                "--sign",
                "Developer ID",
                "--timestamp",
                "--options",
                "runtime"
            ]
        );
        let adhoc = codesign_base_args("-", false, false);
        assert_eq!(adhoc, vec!["--force", "--sign", "-", "--timestamp=none"]);
    }
}
