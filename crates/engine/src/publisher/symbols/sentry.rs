//! Sentry crash symbol publisher (`sentry-cli debug-files upload` &
//! `sentry-cli upload-proguard`).

use crate::publisher::common::{argument, argument_or_env, artifact_path, resolve_app_version};
use crate::publisher::github::flag;
use crate::publisher::symbols::{
    CommandSpec, SymbolCommandRunner, SymbolKind, SystemSymbolCommandRunner, archive_symbols,
    discover_symbols,
};
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use std::path::{Path, PathBuf};

pub struct SentryPublisher;

const PUBLISHER_NAME: &str = "sentry";
const ENV_SENTRY_AUTH_TOKEN: &str = "SENTRY_AUTH_TOKEN";
const ENV_SENTRY_ORG: &str = "SENTRY_ORG";
const ENV_SENTRY_PROJECT: &str = "SENTRY_PROJECT";
const ENV_SENTRY_URL: &str = "SENTRY_URL";
const ENV_SENTRY_RELEASE: &str = "SENTRY_RELEASE";
const ENV_SENTRY_DIST: &str = "SENTRY_DIST";
const ENV_SENTRY_CLI_PATH: &str = "SENTRY_CLI_PATH";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentrySymbolType {
    Auto,
    DebugFiles,
    Proguard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentryConfig {
    pub auth_token: String,
    pub org: String,
    pub project: String,
    pub url: Option<String>,
    pub release: Option<String>,
    pub dist: Option<String>,
    pub symbol_type: SentrySymbolType,
    pub include_sources: bool,
    pub no_zips: bool,
    pub archive_path: Option<PathBuf>,
    pub cli_path: String,
}

impl SentryConfig {
    pub fn parse(config: &PublishConfig) -> Result<Self, PublishError> {
        let auth_token = argument_or_env(config, &["auth-token", "token"], &[ENV_SENTRY_AUTH_TOKEN])
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                PublishError::General(format!(
                    "Sentry auth token is required. Set `{ENV_SENTRY_AUTH_TOKEN}` or pass `--publish-arg auth-token=...`."
                ))
            })?;

        let org = argument_or_env(config, &["org"], &[ENV_SENTRY_ORG])
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                PublishError::General(format!(
                    "Sentry organization slug is required. Pass `--publish-arg org=<slug>` or set `{ENV_SENTRY_ORG}`."
                ))
            })?;

        let project = argument_or_env(config, &["project"], &[ENV_SENTRY_PROJECT])
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                PublishError::General(format!(
                    "Sentry project slug is required. Pass `--publish-arg project=<slug>` or set `{ENV_SENTRY_PROJECT}`."
                ))
            })?;

        let url = argument_or_env(config, &["url"], &[ENV_SENTRY_URL])
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|v| !v.is_empty());

        let app_version = resolve_app_version(config)?.map(|v| v.text);
        let release = argument_or_env(config, &["release"], &[ENV_SENTRY_RELEASE])
            .filter(|v| !v.trim().is_empty())
            .or(app_version);

        let dist =
            argument_or_env(config, &["dist"], &[ENV_SENTRY_DIST]).filter(|v| !v.trim().is_empty());

        let symbol_type = match argument(config, &["symbol-type", "type"])
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty())
            .as_deref()
        {
            None | Some("auto") => SentrySymbolType::Auto,
            Some("proguard") | Some("mapping") => SentrySymbolType::Proguard,
            Some("dsym") | Some("flutter") | Some("dif") | Some("debug-files") => {
                SentrySymbolType::DebugFiles
            }
            Some(other) => {
                return Err(PublishError::General(format!(
                    "Unsupported Sentry symbol-type `{other}`: expected `auto`, `dsym`, `proguard`, `flutter`, or `dif`."
                )));
            }
        };

        let archive_path = argument(config, &["archive-path"])
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from);

        let cli_path = argument_or_env(config, &["cli-path", "sentry-cli"], &[ENV_SENTRY_CLI_PATH])
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "sentry-cli".to_string());

        Ok(Self {
            auth_token,
            org,
            project,
            url,
            release,
            dist,
            symbol_type,
            include_sources: flag(config, &["include-sources"]),
            no_zips: flag(config, &["no-zips"]),
            archive_path,
            cli_path,
        })
    }

    fn base_env(&self) -> Vec<(String, String)> {
        let mut env = vec![
            (ENV_SENTRY_AUTH_TOKEN.to_string(), self.auth_token.clone()),
            (ENV_SENTRY_ORG.to_string(), self.org.clone()),
            (ENV_SENTRY_PROJECT.to_string(), self.project.clone()),
        ];
        if let Some(url) = &self.url {
            env.push((ENV_SENTRY_URL.to_string(), url.clone()));
        }
        env
    }

    fn project_url(&self) -> String {
        let base = self.url.as_deref().unwrap_or("https://sentry.io");
        format!(
            "{base}/organizations/{}/projects/{}/",
            self.org, self.project
        )
    }
}

impl AppPublisher for SentryPublisher {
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
        let sentry_config = SentryConfig::parse(config)?;
        upload_with_runner(Path::new(path), &sentry_config, &SystemSymbolCommandRunner)
    }
}

pub fn upload_with_runner(
    path: &Path,
    config: &SentryConfig,
    runner: &dyn SymbolCommandRunner,
) -> Result<PublishResult, PublishError> {
    let symbols = discover_symbols(path)?;

    if let Some(archive_path) = &config.archive_path {
        archive_symbols(&symbols, archive_path)?;
    }

    let mut proguard_paths: Vec<PathBuf> = Vec::new();
    let mut debug_paths: Vec<PathBuf> = Vec::new();

    match config.symbol_type {
        SentrySymbolType::Proguard => {
            proguard_paths.extend(symbols.iter().map(|s| s.path.clone()));
        }
        SentrySymbolType::DebugFiles => {
            debug_paths.extend(symbols.iter().map(|s| s.path.clone()));
        }
        SentrySymbolType::Auto => {
            for symbol in &symbols {
                if symbol.kind == SymbolKind::ProguardMapping {
                    proguard_paths.push(symbol.path.clone());
                } else {
                    debug_paths.push(symbol.path.clone());
                }
            }
        }
    }

    if !proguard_paths.is_empty() {
        let mut args = vec![
            "upload-proguard".to_string(),
            "--org".to_string(),
            config.org.clone(),
            "--project".to_string(),
            config.project.clone(),
        ];
        if let Some(release) = &config.release {
            args.push("--release".to_string());
            args.push(release.clone());
        }
        if let Some(dist) = &config.dist {
            args.push("--dist".to_string());
            args.push(dist.clone());
        }
        for p in &proguard_paths {
            args.push(p.to_string_lossy().to_string());
        }
        runner.run(&CommandSpec {
            program: config.cli_path.clone(),
            args,
            env: config.base_env(),
        })?;
    }

    if !debug_paths.is_empty() {
        let mut args = vec![
            "debug-files".to_string(),
            "upload".to_string(),
            "--org".to_string(),
            config.org.clone(),
            "--project".to_string(),
            config.project.clone(),
        ];
        if config.include_sources {
            args.push("--include-sources".to_string());
        }
        if config.no_zips {
            args.push("--no-zips".to_string());
        }
        for p in &debug_paths {
            args.push(p.to_string_lossy().to_string());
        }
        runner.run(&CommandSpec {
            program: config.cli_path.clone(),
            args,
            env: config.base_env(),
        })?;
    }

    Ok(PublishResult {
        success: true,
        message: config.project_url(),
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

    fn base_config() -> PublishConfig {
        PublishConfig {
            app_version: Some("1.4.0+12".to_string()),
            publish_arguments: Some(HashMap::from([
                ("org".to_string(), "acme".to_string()),
                ("project".to_string(), "mobile".to_string()),
                ("include-sources".to_string(), "true".to_string()),
            ])),
            environment: HashMap::from([(
                ENV_SENTRY_AUTH_TOKEN.to_string(),
                "sntrys_secret_token".to_string(),
            )]),
            ..Default::default()
        }
    }

    #[test]
    fn auto_routes_mixed_proguard_dsym_and_flutter_symbols_and_keeps_token_in_env() {
        let dir = tempdir().unwrap();
        let dsym_dwarf = dir
            .path()
            .join("App.dSYM")
            .join("Contents")
            .join("Resources")
            .join("DWARF");
        std::fs::create_dir_all(&dsym_dwarf).unwrap();
        std::fs::write(dsym_dwarf.join("App"), b"dwarf").unwrap();
        std::fs::write(dir.path().join("mapping.txt"), b"a -> b:\n").unwrap();
        std::fs::write(dir.path().join("app.ios-arm64.symbols"), b"flutter-sym").unwrap();

        let archive_out = dir.path().join("backup").join("all-symbols.zip");
        let mut cfg = base_config();
        cfg.publish_arguments.as_mut().unwrap().insert(
            "archive-path".to_string(),
            archive_out.to_string_lossy().to_string(),
        );

        let sentry_cfg = SentryConfig::parse(&cfg).unwrap();
        let runner = RecordingRunner::new();
        let result = upload_with_runner(dir.path(), &sentry_cfg, &runner).unwrap();

        assert!(result.success);
        assert_eq!(
            result.message,
            "https://sentry.io/organizations/acme/projects/mobile/"
        );
        assert!(archive_out.is_file());

        let specs = runner.specs.borrow();
        assert_eq!(specs.len(), 2);

        // First command: ProGuard mapping
        assert_eq!(specs[0].program, "sentry-cli");
        assert_eq!(specs[0].args[0], "upload-proguard");
        assert!(specs[0].args.contains(&"--release".to_string()));
        assert!(specs[0].args.contains(&"1.4.0+12".to_string()));
        assert!(
            !specs[0]
                .args
                .iter()
                .any(|a| a.contains("sntrys_secret_token"))
        );
        assert!(specs[0].env.contains(&(
            ENV_SENTRY_AUTH_TOKEN.to_string(),
            "sntrys_secret_token".to_string()
        )));

        // Second command: debug-files (dSYM + Flutter symbols)
        assert_eq!(specs[1].args[0], "debug-files");
        assert_eq!(specs[1].args[1], "upload");
        assert!(specs[1].args.contains(&"--include-sources".to_string()));
        assert!(specs[1].args.iter().any(|a| a.ends_with("App.dSYM")));
        assert!(
            specs[1]
                .args
                .iter()
                .any(|a| a.ends_with("app.ios-arm64.symbols"))
        );
        assert!(
            !specs[1]
                .args
                .iter()
                .any(|a| a.contains("sntrys_secret_token"))
        );
    }

    #[test]
    fn rejects_missing_required_fields() {
        let err = SentryConfig::parse(&PublishConfig::default()).unwrap_err();
        assert!(err.to_string().contains("SENTRY_AUTH_TOKEN"));
    }
}
