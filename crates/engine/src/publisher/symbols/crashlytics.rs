//! Firebase Crashlytics crash symbol publisher supporting:
//! - `firebase crashlytics:symbols:upload` (Android native / Flutter `--split-debug-info` / dSYM)
//! - `firebase crashlytics:mappingfile:upload` (Android ProGuard / R8 `mapping.txt`)
//! - Apple Crashlytics `upload-symbols -gsp <GoogleService-Info.plist> -p <platform>` (dSYM)

use crate::publisher::common::{argument, argument_or_env, artifact_path};
use crate::publisher::symbols::{
    CommandSpec, SymbolCommandRunner, SymbolKind, SystemSymbolCommandRunner, archive_symbols,
    discover_symbols,
};
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use std::path::{Path, PathBuf};

pub struct CrashlyticsPublisher;

const PUBLISHER_NAME: &str = "crashlytics";
const ENV_FIREBASE_APP_ID: &str = "FIREBASE_APP_ID";
const ENV_CRASHLYTICS_APP_ID: &str = "CRASHLYTICS_APP_ID";
const ENV_FIREBASE_TOKEN: &str = "FIREBASE_TOKEN";
const ENV_GOOGLE_SERVICES_PLIST: &str = "GOOGLE_SERVICES_PLIST";
const ENV_FIREBASE_CLI_PATH: &str = "FIREBASE_CLI_PATH";
const ENV_UPLOAD_SYMBOLS_PATH: &str = "CRASHLYTICS_UPLOAD_SYMBOLS_PATH";
const CRASHLYTICS_CONSOLE_URL: &str = "https://console.firebase.google.com/project/_/crashlytics";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashlyticsUploadMode {
    Auto,
    FirebaseCli,
    UploadSymbols,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashlyticsConfig {
    pub app_id: Option<String>,
    pub google_services_plist: Option<PathBuf>,
    pub platform: Option<String>,
    pub mode: CrashlyticsUploadMode,
    pub resource_file: Option<PathBuf>,
    pub token: Option<String>,
    pub archive_path: Option<PathBuf>,
    pub firebase_cli: String,
    pub upload_symbols_path: String,
}

impl CrashlyticsConfig {
    pub fn parse(config: &PublishConfig) -> Result<Self, PublishError> {
        let app_id = argument_or_env(
            config,
            &["app", "app-id", "firebase-app"],
            &[ENV_CRASHLYTICS_APP_ID, ENV_FIREBASE_APP_ID],
        )
        .filter(|v| !v.trim().is_empty());

        let google_services_plist = argument_or_env(
            config,
            &["google-services-plist", "gsp"],
            &[ENV_GOOGLE_SERVICES_PLIST],
        )
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from);

        let mode = match argument(config, &["mode"])
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty())
            .as_deref()
        {
            None | Some("auto") => CrashlyticsUploadMode::Auto,
            Some("firebase") | Some("firebase-cli") => CrashlyticsUploadMode::FirebaseCli,
            Some("upload-symbols") => CrashlyticsUploadMode::UploadSymbols,
            Some(other) => {
                return Err(PublishError::General(format!(
                    "Unsupported Crashlytics mode `{other}`: expected `auto`, `firebase-cli`, or `upload-symbols`."
                )));
            }
        };

        if mode == CrashlyticsUploadMode::UploadSymbols && google_services_plist.is_none() {
            return Err(PublishError::General(format!(
                "Crashlytics `upload-symbols` mode requires `google-services-plist` (or `{ENV_GOOGLE_SERVICES_PLIST}`)."
            )));
        }
        if app_id.is_none() && google_services_plist.is_none() {
            return Err(PublishError::General(format!(
                "Crashlytics requires either `app` / `{ENV_FIREBASE_APP_ID}` (for Firebase CLI) or `google-services-plist` / `{ENV_GOOGLE_SERVICES_PLIST}` (for Apple `upload-symbols`)."
            )));
        }

        let platform = argument(config, &["platform"])
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty());

        let resource_file = argument(config, &["resource-file"])
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from);

        let token = argument_or_env(config, &["token"], &[ENV_FIREBASE_TOKEN])
            .filter(|v| !v.trim().is_empty());

        let archive_path = argument(config, &["archive-path"])
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from);

        let firebase_cli = argument_or_env(
            config,
            &["firebase-cli", "cli-path"],
            &[ENV_FIREBASE_CLI_PATH],
        )
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "firebase".to_string());

        let upload_symbols_path =
            argument_or_env(config, &["upload-symbols-path"], &[ENV_UPLOAD_SYMBOLS_PATH])
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "upload-symbols".to_string());

        Ok(Self {
            app_id,
            google_services_plist,
            platform,
            mode,
            resource_file,
            token,
            archive_path,
            firebase_cli,
            upload_symbols_path,
        })
    }

    fn firebase_env(&self) -> Vec<(String, String)> {
        let mut env = Vec::new();
        if let Some(token) = &self.token {
            env.push((ENV_FIREBASE_TOKEN.to_string(), token.clone()));
        }
        env
    }
}

impl AppPublisher for CrashlyticsPublisher {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        PUBLISHER_NAME
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_publish(
        &self,
        config: &PublishConfig,
        _on_progress: Option<&PublishProgressCallback>,
    ) -> Result<PublishResult, PublishError> {
        let path = artifact_path(config)?;
        let crashlytics_cfg = CrashlyticsConfig::parse(config)?;
        upload_with_runner(
            Path::new(path),
            &crashlytics_cfg,
            &SystemSymbolCommandRunner,
        )
    }
}

pub fn upload_with_runner(
    path: &Path,
    config: &CrashlyticsConfig,
    runner: &dyn SymbolCommandRunner,
) -> Result<PublishResult, PublishError> {
    let symbols = discover_symbols(path)?;

    if let Some(archive_path) = &config.archive_path {
        archive_symbols(&symbols, archive_path)?;
    }

    let mut proguard_files = Vec::new();
    let mut dsym_items = Vec::new();
    let mut other_symbols = Vec::new();

    for symbol in &symbols {
        match symbol.kind {
            SymbolKind::ProguardMapping => proguard_files.push(symbol.path.clone()),
            SymbolKind::Dsym => dsym_items.push(symbol.path.clone()),
            _ => other_symbols.push(symbol.path.clone()),
        }
    }

    let use_upload_symbols_for_dsym = match config.mode {
        CrashlyticsUploadMode::UploadSymbols => true,
        CrashlyticsUploadMode::FirebaseCli => false,
        CrashlyticsUploadMode::Auto => {
            config.google_services_plist.is_some() && !dsym_items.is_empty()
        }
    };

    if use_upload_symbols_for_dsym {
        let gsp = config.google_services_plist.as_ref().ok_or_else(|| {
            PublishError::General(
                "Crashlytics `upload-symbols` requires `google-services-plist`.".to_string(),
            )
        })?;
        let apple_platform = config.platform.as_deref().unwrap_or("ios");
        let targets = if dsym_items.is_empty() {
            symbols.iter().map(|s| s.path.clone()).collect::<Vec<_>>()
        } else {
            dsym_items.clone()
        };
        for target in targets {
            runner.run(&CommandSpec {
                program: config.upload_symbols_path.clone(),
                args: vec![
                    "-gsp".to_string(),
                    gsp.to_string_lossy().to_string(),
                    "-p".to_string(),
                    apple_platform.to_string(),
                    target.to_string_lossy().to_string(),
                ],
                env: Vec::new(),
            })?;
        }
    } else {
        other_symbols.extend(dsym_items);
    }

    if !proguard_files.is_empty() || !other_symbols.is_empty() {
        let app_id = config.app_id.as_deref().ok_or_else(|| {
            PublishError::General(format!(
                "Firebase Crashlytics CLI upload requires `app` (or `{ENV_FIREBASE_APP_ID}`)."
            ))
        })?;

        for mapping in &proguard_files {
            let mut args = vec![
                "crashlytics:mappingfile:upload".to_string(),
                "--app".to_string(),
                app_id.to_string(),
            ];
            if let Some(res) = &config.resource_file {
                args.push("--resource-file".to_string());
                args.push(res.to_string_lossy().to_string());
            }
            args.push(mapping.to_string_lossy().to_string());
            runner.run(&CommandSpec {
                program: config.firebase_cli.clone(),
                args,
                env: config.firebase_env(),
            })?;
        }

        if !other_symbols.is_empty() {
            // `firebase crashlytics:symbols:upload` accepts either a directory
            // containing symbol files or individual paths; pass the original
            // directory when all discovered symbols are non-ProGuard debug
            // symbols to avoid redundant CLI invocations.
            if path.is_dir() && proguard_files.is_empty() && !use_upload_symbols_for_dsym {
                runner.run(&CommandSpec {
                    program: config.firebase_cli.clone(),
                    args: vec![
                        "crashlytics:symbols:upload".to_string(),
                        "--app".to_string(),
                        app_id.to_string(),
                        path.to_string_lossy().to_string(),
                    ],
                    env: config.firebase_env(),
                })?;
            } else {
                for sym in &other_symbols {
                    runner.run(&CommandSpec {
                        program: config.firebase_cli.clone(),
                        args: vec![
                            "crashlytics:symbols:upload".to_string(),
                            "--app".to_string(),
                            app_id.to_string(),
                            sym.to_string_lossy().to_string(),
                        ],
                        env: config.firebase_env(),
                    })?;
                }
            }
        }
    }

    Ok(PublishResult {
        success: true,
        message: CRASHLYTICS_CONSOLE_URL.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use tempfile::tempdir;

    struct RecordingRunner {
        specs: RefCell<Vec<CommandSpec>>,
    }

    impl RecordingRunner {
        fn new() -> Self {
            Self {
                specs: RefCell::new(Vec::new()),
            }
        }
    }

    impl SymbolCommandRunner for RecordingRunner {
        fn run(&self, spec: &CommandSpec) -> Result<(), PublishError> {
            self.specs.borrow_mut().push(spec.clone());
            Ok(())
        }
    }

    #[test]
    fn uploads_proguard_mapping_and_flutter_symbols_via_firebase_cli() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("mapping.txt"), b"com.app -> a:\n").unwrap();
        std::fs::write(dir.path().join("app.android-arm64.symbols"), b"elf").unwrap();

        let config = PublishConfig {
            publish_arguments: Some(HashMap::from([
                ("app".to_string(), "1:123456:android:abcdef".to_string()),
                (
                    "resource-file".to_string(),
                    "res/values/strings.xml".to_string(),
                ),
            ])),
            environment: HashMap::from([(
                ENV_FIREBASE_TOKEN.to_string(),
                "fb-secret-token".to_string(),
            )]),
            ..Default::default()
        };

        let parsed = CrashlyticsConfig::parse(&config).unwrap();
        let runner = RecordingRunner::new();
        let res = upload_with_runner(dir.path(), &parsed, &runner).unwrap();

        assert!(res.success);
        let specs = runner.specs.borrow();
        assert_eq!(specs.len(), 2);

        assert_eq!(specs[0].program, "firebase");
        assert_eq!(specs[0].args[0], "crashlytics:mappingfile:upload");
        assert!(
            specs[0]
                .args
                .contains(&"1:123456:android:abcdef".to_string())
        );
        assert!(specs[0].args.contains(&"--resource-file".to_string()));
        assert!(!specs[0].args.iter().any(|a| a.contains("fb-secret-token")));
        assert!(specs[0].env.contains(&(
            ENV_FIREBASE_TOKEN.to_string(),
            "fb-secret-token".to_string()
        )));

        assert_eq!(specs[1].args[0], "crashlytics:symbols:upload");
        assert!(
            specs[1]
                .args
                .iter()
                .any(|a| a.ends_with("app.android-arm64.symbols"))
        );
    }

    #[test]
    fn uses_apple_upload_symbols_when_gsp_is_provided_for_dsym() {
        let dir = tempdir().unwrap();
        let dsym = dir.path().join("Runner.app.dSYM");
        std::fs::create_dir_all(dsym.join("Contents")).unwrap();
        let gsp = dir.path().join("GoogleService-Info.plist");
        std::fs::write(&gsp, b"<plist/>").unwrap();

        let config = PublishConfig {
            publish_arguments: Some(HashMap::from([
                (
                    "google-services-plist".to_string(),
                    gsp.to_string_lossy().to_string(),
                ),
                ("platform".to_string(), "macos".to_string()),
            ])),
            ..Default::default()
        };

        let parsed = CrashlyticsConfig::parse(&config).unwrap();
        let runner = RecordingRunner::new();
        upload_with_runner(&dsym, &parsed, &runner).unwrap();

        let specs = runner.specs.borrow();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].program, "upload-symbols");
        assert_eq!(specs[0].args[0], "-gsp");
        assert_eq!(specs[0].args[2], "-p");
        assert_eq!(specs[0].args[3], "macos");
        assert!(specs[0].args[4].ends_with("Runner.app.dSYM"));
    }

    #[test]
    fn rejects_missing_app_and_gsp() {
        let err = CrashlyticsConfig::parse(&PublishConfig::default()).unwrap_err();
        assert!(err.to_string().contains("FIREBASE_APP_ID"));
    }
}
