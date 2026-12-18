pub mod checks;
pub mod probe;

use fastforge_core::Platform;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Outcome of a single diagnostic check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Warn,
    Error,
}

/// A single item inside a diagnostic group.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckItem {
    pub name: String,
    pub status: CheckStatus,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
}

impl CheckItem {
    pub fn ok(name: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Ok,
            summary: summary.into(),
            version: None,
            path: None,
            hint: None,
            details: Vec::new(),
        }
    }

    pub fn warn(name: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Warn,
            summary: summary.into(),
            version: None,
            path: None,
            hint: None,
            details: Vec::new(),
        }
    }

    pub fn error(name: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Error,
            summary: summary.into(),
            version: None,
            path: None,
            hint: None,
            details: Vec::new(),
        }
    }

    pub fn with_version(mut self, version: Option<String>) -> Self {
        self.version = version;
        self
    }

    pub fn with_path(mut self, path: Option<String>) -> Self {
        self.path = path;
        self
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn with_details(mut self, details: Vec<String>) -> Self {
        self.details = details;
        self
    }
}

/// A logical section in the doctor report (e.g. Environment, Builders, Packagers).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckGroup {
    pub id: String,
    pub title: String,
    pub status: CheckStatus,
    pub items: Vec<CheckItem>,
}

impl CheckGroup {
    pub fn new(id: impl Into<String>, title: impl Into<String>, items: Vec<CheckItem>) -> Self {
        let status = items
            .iter()
            .map(|item| item.status)
            .max()
            .unwrap_or(CheckStatus::Ok);
        Self {
            id: id.into(),
            title: title.into(),
            status,
            items,
        }
    }
}

/// Aggregate counters across all check items.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DoctorSummary {
    pub passed: usize,
    pub warnings: usize,
    pub errors: usize,
}

/// Metadata detected from the current working directory.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub root: String,
    #[serde(default)]
    pub builders: Vec<String>,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_valid: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configured_stores: Vec<String>,
}

/// Full structured report produced by `fastforge doctor`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorReport {
    pub fastforge_version: String,
    pub os: String,
    pub arch: String,
    pub project: ProjectInfo,
    pub groups: Vec<CheckGroup>,
    pub summary: DoctorSummary,
}

impl DoctorReport {
    pub fn has_errors(&self) -> bool {
        self.summary.errors > 0
    }

    pub fn has_warnings(&self) -> bool {
        self.summary.warnings > 0
    }
}

/// Options controlling what `doctor::run` inspects.
#[derive(Debug, Clone)]
pub struct DoctorOptions {
    pub fastforge_version: String,
    pub cwd: PathBuf,
    pub platforms: Vec<Platform>,
    pub targets: Vec<String>,
    pub builders: Vec<String>,
    pub publishers: Vec<String>,
    pub all: bool,
    /// Host OS override (defaults to `Platform::current()`, useful for tests).
    pub host_os: Option<Platform>,
}

impl Default for DoctorOptions {
    fn default() -> Self {
        Self {
            fastforge_version: env!("CARGO_PKG_VERSION").to_string(),
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            platforms: Vec::new(),
            targets: Vec::new(),
            builders: Vec::new(),
            publishers: Vec::new(),
            all: false,
            host_os: Platform::current(),
        }
    }
}

/// Runs the environment and toolchain diagnostics according to `options`.
pub fn run(options: &DoctorOptions) -> DoctorReport {
    let host = options.host_os.or_else(Platform::current);
    let (project, env_group) = checks::environment::check(options);

    let explicit_filter = !options.platforms.is_empty()
        || !options.targets.is_empty()
        || !options.builders.is_empty()
        || !options.publishers.is_empty();

    let mut groups = vec![env_group];

    // Builders
    let include_builders = options.all || !options.builders.is_empty() || !explicit_filter;
    if include_builders && let Some(group) = checks::builders::check(options, &project, host) {
        groups.push(group);
    }

    // Packagers
    let include_packagers = options.all
        || !options.targets.is_empty()
        || !options.platforms.is_empty()
        || !explicit_filter;
    if include_packagers {
        groups.extend(checks::packagers::check(options, &project, host));
    }

    // Analyzers
    let include_analyzers = options.all || !options.platforms.is_empty() || !explicit_filter;
    if include_analyzers && let Some(group) = checks::analyzers::check(options, &project, host) {
        groups.push(group);
    }

    // Publishers & Stores
    let include_publishers = options.all
        || !options.publishers.is_empty()
        || (!explicit_filter && !project.configured_stores.is_empty());
    if include_publishers && let Some(group) = checks::publishers::check(options, &project, host) {
        groups.push(group);
    }

    let mut summary = DoctorSummary::default();
    for group in &groups {
        for item in &group.items {
            match item.status {
                CheckStatus::Ok => summary.passed += 1,
                CheckStatus::Warn => summary.warnings += 1,
                CheckStatus::Error => summary.errors += 1,
            }
        }
    }

    let os = host
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| std::env::consts::OS.to_string());

    DoctorReport {
        fastforge_version: options.fastforge_version.clone(),
        os,
        arch: std::env::consts::ARCH.to_string(),
        project,
        groups,
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_options(cwd: PathBuf, host: Platform) -> DoctorOptions {
        DoctorOptions {
            fastforge_version: "0.7.1-test".into(),
            cwd,
            platforms: Vec::new(),
            targets: Vec::new(),
            builders: Vec::new(),
            publishers: Vec::new(),
            all: false,
            host_os: Some(host),
        }
    }

    #[test]
    fn detects_flutter_project_and_valid_config() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("pubspec.yaml"), "name: demo\n").unwrap();
        std::fs::create_dir(dir.path().join("android")).unwrap();
        std::fs::create_dir(dir.path().join("macos")).unwrap();
        std::fs::create_dir_all(dir.path().join(".fastforge")).unwrap();
        std::fs::write(
            dir.path().join(".fastforge/config.yaml"),
            "stores:\n  appstore:\n    apps: []\n",
        )
        .unwrap();

        let mut opts = base_options(dir.path().to_path_buf(), Platform::MacOS);
        opts.targets = vec!["tar.gz".into()];
        let report = run(&opts);

        assert_eq!(report.project.builders, vec!["flutter"]);
        assert!(report.project.platforms.contains(&"android".to_string()));
        assert!(report.project.platforms.contains(&"macos".to_string()));
        assert_eq!(report.project.config_valid, Some(true));
        assert_eq!(report.project.configured_stores, vec!["appstore"]);
        assert!(!report.has_errors());
    }

    #[test]
    fn reports_error_on_invalid_config_yaml() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".fastforge")).unwrap();
        std::fs::write(
            dir.path().join(".fastforge/config.yaml"),
            "stores: [\n  unclosed",
        )
        .unwrap();

        let mut opts = base_options(dir.path().to_path_buf(), Platform::Linux);
        opts.targets = vec!["tar.gz".into()];
        let report = run(&opts);

        assert_eq!(report.project.config_valid, Some(false));
        assert!(report.has_errors());
    }

    #[test]
    fn explicit_target_for_other_host_is_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = base_options(dir.path().to_path_buf(), Platform::Linux);
        opts.targets = vec!["dmg".into()];
        let report = run(&opts);

        assert!(report.has_errors());
        let pkg_group = report
            .groups
            .iter()
            .find(|g| g.id == "packagers-macos")
            .expect("macos packagers group");
        assert_eq!(pkg_group.status, CheckStatus::Error);
        assert_eq!(pkg_group.items[0].name, "dmg");
    }

    #[test]
    fn unknown_filters_report_errors() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = base_options(dir.path().to_path_buf(), Platform::MacOS);
        opts.targets = vec!["unknown_fmt".into()];
        opts.builders = vec!["unknown_builder".into()];
        opts.publishers = vec!["unknown_pub".into()];
        let report = run(&opts);

        assert!(report.summary.errors >= 3);
    }

    #[test]
    fn report_serializes_to_json() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = base_options(dir.path().to_path_buf(), Platform::Linux);
        opts.targets = vec!["tar.gz".into()];
        let report = run(&opts);

        let json = serde_json::to_string_pretty(&report).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["fastforge_version"], "0.7.1-test");
        assert_eq!(parsed["os"], "linux");
        assert!(parsed["groups"].is_array());
        assert!(parsed["summary"]["passed"].as_u64().unwrap() >= 2);
    }

    #[test]
    fn detects_msstore_store_and_publisher_check() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".fastforge")).unwrap();
        std::fs::write(
            dir.path().join(".fastforge/config.yaml"),
            "stores:\n  msstore:\n    apps:\n      - app_id: \"9NBLGGH4R315\"\n",
        )
        .unwrap();

        let mut opts = base_options(dir.path().to_path_buf(), Platform::Windows);
        opts.publishers = vec!["msstore".into()];
        let report = run(&opts);

        assert_eq!(report.project.configured_stores, vec!["msstore"]);
        let pub_group = report
            .groups
            .iter()
            .find(|g| g.id == "publishers")
            .expect("publishers group");
        assert_eq!(pub_group.items[0].name, "msstore");
    }

    #[test]
    fn detects_rune_project_and_emits_platform_hints() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"rune-demo\"\nversion = \"0.1.0\"\n[dependencies]\nrune = \"0.1\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("rune.toml"),
            "[bundle]\nname = \"Rune Demo\"\nid = \"dev.example.rune-demo\"\n",
        )
        .unwrap();

        // Linux host should mention libxkbcommon and libwayland-client.
        let mut linux_opts = base_options(dir.path().to_path_buf(), Platform::Linux);
        linux_opts.targets = vec!["tar.gz".into()];
        let linux_report = run(&linux_opts);
        assert_eq!(linux_report.project.builders, vec!["cargo"]);
        assert!(!linux_report.has_errors());
        let env_group = linux_report
            .groups
            .iter()
            .find(|g| g.id == "environment")
            .expect("environment group");
        let rune_item = env_group
            .items
            .iter()
            .find(|item| item.name == "rune")
            .expect("rune check item");
        assert_eq!(rune_item.status, CheckStatus::Ok);
        assert!(
            rune_item
                .hint
                .as_deref()
                .is_some_and(|h| h.contains("libxkbcommon") && h.contains("libwayland-client"))
        );
        assert!(rune_item.details.iter().any(|d| d == "name: Rune Demo"));
        assert!(rune_item.details.iter().any(|d| d.contains("13.0")));

        // Windows host should mention MSVC or dlltool.
        let mut win_opts = base_options(dir.path().to_path_buf(), Platform::Windows);
        win_opts.targets = vec!["zip".into()];
        let win_report = run(&win_opts);
        let win_env = win_report
            .groups
            .iter()
            .find(|g| g.id == "environment")
            .expect("environment group");
        let win_rune = win_env
            .items
            .iter()
            .find(|item| item.name == "rune")
            .expect("rune check item on Windows");
        assert!(
            win_rune
                .hint
                .as_deref()
                .is_some_and(|h| h.contains("MSVC") && h.contains("dlltool"))
        );
    }
}
