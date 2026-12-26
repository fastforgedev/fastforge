use fastforge_core::signing::apple::provisioning::{
    ExportMethod, ExportOptionsRequest, ProvisioningError, default_provisioning_profiles_dirs,
    discover_bundle_ids_from_xcarchive, discover_bundle_ids_from_xcodeproj,
    generate_export_options, installed_code_signing_identity_sha1s, scan_provisioning_profiles,
};
use fastforge_core::{AppBuilder, BuildConfig, BuildError, BuildResult, Platform};
use glob::glob;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;
use tempfile::NamedTempFile;

use super::helpers::{extract_optional_str, extract_str, run};

// ─── IOSXcodeBuilder ───────────────────────────────────────────────────────────

/// A builder for native iOS Xcode projects.
///
/// Unlike the Flutter `IOSBuilder`, this runs `xcodebuild` directly:
/// 1. `xcodebuild archive` – builds and archives the `.app` into an `.xcarchive`.
/// 2. `xcodebuild -exportArchive` – exports the `.ipa` from the archive.
///
/// # Minimum viable invocation
///
/// ```text
/// platform = "ios"
/// target   = "ios-xcode"
/// arguments = {
///   "project":            "ios/Runner.xcodeproj",
///   "scheme":             "Runner",
///   "configuration":      "Release",
///   "export-method":      "app-store-connect",   // app-store-connect / ad-hoc / development / enterprise
///   "export-options-plist": "ios/ExportOptions.plist",  // optional, overrides export-method
///   "archive-path":       "ios/build/Runner.xcarchive", // optional
///   "export-path":        "ios/build/ipa",               // optional
///   "derived-data-path":  "ios/build",                   // optional
/// }
/// ```
pub struct IOSXcodeBuilder;

// ─── AppBuilder impl ──────────────────────────────────────────────────────────

impl AppBuilder for IOSXcodeBuilder {
    fn name(&self) -> &str {
        "ios-xcode"
    }

    fn platform(&self) -> Platform {
        Platform::IOS
    }

    fn matches(&self, platform: &Platform, target: Option<&str>) -> bool {
        platform == &Platform::IOS && target == Some("ios-xcode")
    }

    fn is_supported_on_current_platform(&self) -> bool {
        Platform::current() == Some(Platform::MacOS)
    }

    fn build_subcommand(&self) -> &str {
        "ios-xcode"
    }

    fn validate_arguments(&self, config: &BuildConfig) -> Result<(), BuildError> {
        extract_str(config, "project")?;
        extract_str(config, "scheme")?;
        // Either export-method or export-options-plist must be provided
        if !config.arguments.contains_key("export-method")
            && !config.arguments.contains_key("export-options-plist")
        {
            return Err(BuildError::InvalidArgument(
                "Missing `export-method` or `export-options-plist` build argument. \
                 For iOS archive export you must specify how to export the IPA."
                    .to_string(),
            ));
        }
        Ok(())
    }

    fn resolve_output_files(
        &self,
        config: &BuildConfig,
        _environment: Option<&HashMap<String, String>>,
    ) -> Result<(PathBuf, Vec<PathBuf>), BuildError> {
        let export_path = extract_optional_str(config, "export-path")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("ios/build/ipa"));

        let mut files: Vec<PathBuf> = glob(&format!("{}/*.ipa", export_path.display()))
            .map_err(|e| BuildError::Parse(format!("Invalid glob pattern: {}", e)))?
            .filter_map(Result::ok)
            .collect();
        files.sort_by(|a, b| {
            let am = a.metadata().and_then(|m| m.modified()).ok();
            let bm = b.metadata().and_then(|m| m.modified()).ok();
            bm.cmp(&am)
        });
        // Return the most recent .ipa
        if let Some(first) = files.first().cloned() {
            Ok((export_path, vec![first]))
        } else {
            Ok((export_path, vec![]))
        }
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
            platform: Platform::IOS,
            target,
        }
    }
}

// ─── IOSXcodeAppBuilder ────────────────────────────────────────────────────────

/// High-level runner for native iOS Xcode projects.
pub struct IOSXcodeAppBuilder {
    builder: IOSXcodeBuilder,
}

impl Default for IOSXcodeAppBuilder {
    fn default() -> Self {
        Self {
            builder: IOSXcodeBuilder,
        }
    }
}

impl IOSXcodeAppBuilder {
    pub fn build(
        &self,
        platform: &str,
        _target: Option<&str>,
        arguments: serde_json::Map<String, serde_json::Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<BuildResult, BuildError> {
        if platform != "ios" {
            return Err(BuildError::UnsupportedBuilder(format!(
                "IOSXcodeAppBuilder only handles platform=\"ios\", got \"{}\"",
                platform
            )));
        }

        let config = BuildConfig::new(arguments);
        let project = extract_str(&config, "project")?.to_string();
        let scheme = extract_str(&config, "scheme")?.to_string();
        let configuration = extract_optional_str(&config, "configuration")
            .unwrap_or("Release")
            .to_string();
        let derived_data_path = extract_optional_str(&config, "derived-data-path");
        let archive_path = extract_optional_str(&config, "archive-path")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("ios/build/Runner.xcarchive"));
        let export_path = extract_optional_str(&config, "export-path")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("ios/build/ipa"));
        let export_method = extract_optional_str(&config, "export-method");
        let export_options_plist = extract_optional_str(&config, "export-options-plist");
        let xcconfig = extract_optional_str(&config, "xcconfig-override");

        let parsed_export_method = export_method
            .map(|raw| {
                raw.parse::<ExportMethod>()
                    .map_err(|e| BuildError::InvalidArgument(e.to_string()))
            })
            .transpose()?;

        // When no explicit ExportOptions.plist was supplied, try auto-generating
        // one from installed provisioning profiles BEFORE archiving so expired
        // profiles or missing local private keys fail fast.
        let pre_archive_export_options = if export_options_plist.is_none() {
            let dirs = default_provisioning_profiles_dirs();
            let identities = installed_code_signing_identity_sha1s();
            resolve_xcode_export_options(
                &discover_bundle_ids_from_xcodeproj(Path::new(&project), Some(&configuration)),
                parsed_export_method,
                &dirs,
                identities.as_deref(),
                SystemTime::now(),
            )?
        } else {
            None
        };

        if export_options_plist.is_none()
            && export_method.is_none()
            && pre_archive_export_options.is_none()
        {
            self.builder.validate_arguments(&config)?;
        }

        // Ensure directories exist
        if let Some(parent) = archive_path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::create_dir_all(&export_path).ok();

        let start = std::time::Instant::now();

        // ── Step 1: Archive ──────────────────────────────────────────────
        let mut archive_cmd = Command::new("xcodebuild");
        archive_cmd.args([
            "archive",
            "-project",
            &project,
            "-scheme",
            &scheme,
            "-configuration",
            &configuration,
            "-archivePath",
            &archive_path.to_string_lossy(),
        ]);

        if let Some(ddp) = derived_data_path {
            archive_cmd.args(["-derivedDataPath", ddp]);
        }

        if let Some(xc) = xcconfig {
            archive_cmd.args(["-xcconfig", xc]);
        }

        // Extra flags
        if let Some(flags) = config
            .arguments
            .get("extra-flags")
            .and_then(|v| v.as_array())
        {
            for flag in flags {
                if let Some(f) = flag.as_str() {
                    archive_cmd.arg(f);
                }
            }
        }

        eprintln!(
            "$ {} {}",
            archive_cmd.get_program().to_string_lossy(),
            archive_cmd
                .get_args()
                .map(|a| a.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        );

        if let Some(env) = &environment {
            archive_cmd.envs(env);
        }
        run(&mut archive_cmd)?;

        // ── Step 2: Export IPA ──────────────────────────────────────────
        let mut export_cmd = Command::new("xcodebuild");
        let mut export_args = vec![
            "-exportArchive".to_string(),
            "-archivePath".to_string(),
            archive_path.to_string_lossy().to_string(),
            "-exportPath".to_string(),
            export_path.to_string_lossy().to_string(),
        ];

        // Keep any generated temporary ExportOptions.plist alive through exportArchive.
        let _temp_plist_guard: Option<NamedTempFile>;

        if let Some(plist) = export_options_plist {
            _temp_plist_guard = None;
            export_args.push("-exportOptionsPlist".to_string());
            export_args.push(plist.to_string());
        } else {
            // Re-discover bundle IDs from the actual .xcarchive so any dynamic
            // $(...) xcconfig macros and embedded PlugIns/*.appex extensions are
            // guaranteed to be matched.
            let archive_bundle_ids = discover_bundle_ids_from_xcarchive(&archive_path);
            let dirs = default_provisioning_profiles_dirs();
            let identities = installed_code_signing_identity_sha1s();
            let generated = if !archive_bundle_ids.is_empty() {
                resolve_xcode_export_options(
                    &archive_bundle_ids,
                    parsed_export_method,
                    &dirs,
                    identities.as_deref(),
                    SystemTime::now(),
                )?
            } else {
                pre_archive_export_options
            };

            if let Some(generated) = generated {
                let temp = generated.write_temp_file().map_err(|e| {
                    BuildError::Io(format!("Failed to write export options plist: {e}"))
                })?;
                eprintln!(
                    "[fastforge] Generated temporary ExportOptions.plist (method={}, teamID={}, profiles={})",
                    generated.method,
                    generated.team_id,
                    generated.provisioning_profiles.len()
                );
                export_args.push("-exportOptionsPlist".to_string());
                export_args.push(temp.path().to_string_lossy().to_string());
                _temp_plist_guard = Some(temp);
            } else if let Some(method) = export_method {
                let mut temp = tempfile::Builder::new()
                    .prefix("fastforge-export-options-")
                    .suffix(".plist")
                    .tempfile()
                    .map_err(|e| {
                        BuildError::Io(format!("Failed to create export options plist: {e}"))
                    })?;
                let plist_content = format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>method</key>
    <string>{}</string>
    <key>signingStyle</key>
    <string>automatic</string>
</dict>
</plist>
"#,
                    method
                );
                std::io::Write::write_all(&mut temp, plist_content.as_bytes()).map_err(|e| {
                    BuildError::Io(format!("Failed to write export options plist: {e}"))
                })?;
                export_args.push("-exportOptionsPlist".to_string());
                export_args.push(temp.path().to_string_lossy().to_string());
                _temp_plist_guard = Some(temp);
            } else {
                return Err(BuildError::InvalidArgument(
                    "Missing `export-method` or `export-options-plist` build argument, and no matching installed provisioning profiles were found.".to_string(),
                ));
            }
        }

        let export_cmd_str = format!("xcodebuild {}", export_args.join(" "));
        eprintln!("$ {}", export_cmd_str);

        export_cmd.args(&export_args);
        if let Some(env) = &environment {
            export_cmd.envs(env);
        }
        run(&mut export_cmd)?;

        let duration = start.elapsed().as_millis();

        let (output_directory, output_files) = self
            .builder
            .resolve_output_files(&config, environment.as_ref())?;

        if output_files.is_empty() {
            return Err(BuildError::ArtifactNotFound(format!(
                "No .ipa found in '{}'. Check your archive/export configuration.",
                output_directory.display()
            )));
        }

        Ok(self
            .builder
            .build_result(config, output_directory, output_files, duration))
    }
}

/// Attempts to auto-generate `ExportOptions.plist` from installed profiles for
/// the discovered iOS Bundle IDs.
///
/// - Expired matching profiles, missing local private keys, and conflicting
///   Team IDs always return an immediate `Err(BuildError::InvalidArgument)`.
/// - When no matching profiles are installed and `export_method` IS specified,
///   returns `Ok(None)` so automatic signing fallback can proceed.
/// - When no matching profiles are installed and `export_method` is NOT
///   specified, returns `Err` when profiles were expected for discovered bundle
///   IDs (or `Ok(None)` if no bundle IDs could be parsed yet).
fn resolve_xcode_export_options(
    bundle_ids: &[String],
    export_method: Option<ExportMethod>,
    profiles_dirs: &[PathBuf],
    available_identities: Option<&[String]>,
    now: SystemTime,
) -> Result<Option<fastforge_core::signing::GeneratedExportOptions>, BuildError> {
    if bundle_ids.is_empty() {
        return Ok(None);
    }
    let profiles = scan_provisioning_profiles(profiles_dirs);
    let mut request = ExportOptionsRequest::new(Platform::IOS, bundle_ids.to_vec());
    request.export_method = export_method;
    request.searched_dirs = profiles_dirs.to_vec();
    request.now = now;

    match generate_export_options(&request, &profiles, available_identities) {
        Ok(generated) => Ok(Some(generated)),
        Err(ProvisioningError::NoMatchingProfile { .. }) if export_method.is_some() => Ok(None),
        Err(ProvisioningError::NoMatchingProfile { .. }) if profiles.is_empty() => Ok(None),
        Err(err) => Err(BuildError::InvalidArgument(err.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validate_accepts_minimal_config_with_export_method() {
        let mut args = serde_json::Map::new();
        args.insert("project".to_string(), json!("ios/Runner.xcodeproj"));
        args.insert("scheme".to_string(), json!("Runner"));
        args.insert("export-method".to_string(), json!("app-store"));
        let config = BuildConfig::new(args);
        assert!(IOSXcodeBuilder.validate_arguments(&config).is_ok());
    }

    #[test]
    fn validate_accepts_export_options_plist_instead_of_method() {
        let mut args = serde_json::Map::new();
        args.insert("project".to_string(), json!("ios/Runner.xcodeproj"));
        args.insert("scheme".to_string(), json!("Runner"));
        args.insert(
            "export-options-plist".to_string(),
            json!("ios/export.plist"),
        );
        let config = BuildConfig::new(args);
        assert!(IOSXcodeBuilder.validate_arguments(&config).is_ok());
    }

    #[test]
    fn validate_rejects_missing_export_config() {
        let mut args = serde_json::Map::new();
        args.insert("project".to_string(), json!("ios/Runner.xcodeproj"));
        args.insert("scheme".to_string(), json!("Runner"));
        let config = BuildConfig::new(args);
        assert!(IOSXcodeBuilder.validate_arguments(&config).is_err());
    }

    #[test]
    fn validate_rejects_missing_project() {
        let mut args = serde_json::Map::new();
        args.insert("scheme".to_string(), json!("Runner"));
        args.insert("export-method".to_string(), json!("ad-hoc"));
        let config = BuildConfig::new(args);
        assert!(IOSXcodeBuilder.validate_arguments(&config).is_err());
    }

    #[test]
    fn matches_target() {
        assert!(IOSXcodeBuilder.matches(&Platform::IOS, Some("ios-xcode")));
        assert!(!IOSXcodeBuilder.matches(&Platform::IOS, Some("ipa")));
        assert!(!IOSXcodeBuilder.matches(&Platform::MacOS, Some("ios-xcode")));
    }

    #[test]
    fn xcode_export_options_matches_multi_target_and_rejects_expired_or_missing_key() {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;
        use sha1::{Digest, Sha1};
        use std::time::{Duration, UNIX_EPOCH};

        let tmp = tempfile::tempdir().unwrap();
        let profiles_dir = tmp.path().join("profiles");
        std::fs::create_dir_all(&profiles_dir).unwrap();

        let cert = b"xcode-dist-cert";
        let cert_sha1 = {
            let mut hex = String::new();
            for b in Sha1::digest(cert) {
                hex.push_str(&format!("{b:02X}"));
            }
            hex
        };
        let cert_b64 = STANDARD.encode(cert);
        let write_profile = |file: &str, name: &str, uuid: &str, app_id: &str, exp: &str| {
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>Name</key><string>{name}</string>
  <key>UUID</key><string>{uuid}</string>
  <key>TeamIdentifier</key><array><string>TEAMXYZ123</string></array>
  <key>ApplicationIdentifierPrefix</key><array><string>TEAMXYZ123</string></array>
  <key>Platform</key><array><string>iOS</string></array>
  <key>ExpirationDate</key><date>{exp}</date>
  <key>DeveloperCertificates</key><array><data>{cert_b64}</data></array>
  <key>Entitlements</key><dict>
    <key>application-identifier</key><string>{app_id}</string>
    <key>get-task-allow</key><false/>
  </dict>
</dict></plist>"#
            );
            std::fs::write(profiles_dir.join(file), xml).unwrap();
        };

        let now = UNIX_EPOCH + Duration::from_secs(1_780_272_000);

        // Empty profiles directory with explicit export-method returns Ok(None) for automatic signing fallback.
        let bundle_ids = vec![
            "com.example.ios".to_string(),
            "com.example.ios.Widget".to_string(),
        ];
        assert!(
            resolve_xcode_export_options(
                &bundle_ids,
                Some(ExportMethod::AppStoreConnect),
                std::slice::from_ref(&profiles_dir),
                Some(std::slice::from_ref(&cert_sha1)),
                now,
            )
            .unwrap()
            .is_none()
        );

        // Install valid main + extension profiles.
        write_profile(
            "main.mobileprovision",
            "Example iOS AppStore",
            "UUID-1",
            "TEAMXYZ123.com.example.ios",
            "2027-06-01T00:00:00Z",
        );
        write_profile(
            "widget.mobileprovision",
            "Example Widget AppStore",
            "UUID-2",
            "TEAMXYZ123.com.example.ios.Widget",
            "2027-06-01T00:00:00Z",
        );

        let generated = resolve_xcode_export_options(
            &bundle_ids,
            None,
            std::slice::from_ref(&profiles_dir),
            Some(std::slice::from_ref(&cert_sha1)),
            now,
        )
        .unwrap()
        .expect("should auto-generate ExportOptions.plist");
        assert_eq!(generated.method, ExportMethod::AppStoreConnect);
        assert_eq!(generated.team_id, "TEAMXYZ123");
        assert_eq!(
            generated.provisioning_profiles["com.example.ios"],
            "Example iOS AppStore"
        );
        assert_eq!(
            generated.provisioning_profiles["com.example.ios.Widget"],
            "Example Widget AppStore"
        );

        // Missing local private key fails fast.
        let err = resolve_xcode_export_options(
            &bundle_ids,
            Some(ExportMethod::AppStoreConnect),
            std::slice::from_ref(&profiles_dir),
            Some(&[]),
            now,
        )
        .unwrap_err();
        assert!(err.to_string().contains("private key"), "{err}");

        // Overwrite widget profile with an expired one -> fails fast before archive.
        write_profile(
            "widget.mobileprovision",
            "Example Widget Expired",
            "UUID-2",
            "TEAMXYZ123.com.example.ios.Widget",
            "2025-01-01T00:00:00Z",
        );
        let err = resolve_xcode_export_options(
            &bundle_ids,
            Some(ExportMethod::AppStoreConnect),
            std::slice::from_ref(&profiles_dir),
            Some(std::slice::from_ref(&cert_sha1)),
            now,
        )
        .unwrap_err();
        assert!(err.to_string().contains("expired"), "{err}");
    }
}
