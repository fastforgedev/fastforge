use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use clap::{Args, Subcommand, ValueEnum};
use fastforge_app_gallery_connect::AppGalleryContext;
use fastforge_app_store_connect::AppStoreConnectContext;
use fastforge_app_store_connect::cli::commands::app::resolve_app as resolve_appstore_app;
use fastforge_app_store_connect::cli::commands::testflight::fetch_latest_testflight_build;
use fastforge_core::{
    BumpOptions, BumpSpec, ComputedVersion, DiscoveredVersionFile, FileBumpResult, FileBumpStatus,
    VersionFileKind, apply_version_bump, compute_next_version, discover_version_files,
    inspect_version_file, resolve_current_version,
};
use fastforge_google_play_console::GooglePlayContext;
use fastforge_google_play_console::cli::commands::edit::{create_edit, delete_edit};
use serde::Serialize;

use crate::config::{AppStorePlatform, Config};

#[derive(Args, Debug)]
pub struct VersionArgs {
    #[command(subcommand)]
    pub command: VersionCommand,
}

#[derive(Subcommand, Debug)]
pub enum VersionCommand {
    /// Inspect discovered project version files (and optional remote store builds)
    #[command(visible_alias = "get", visible_alias = "current")]
    Show(VersionShowArgs),
    /// Bump version and build number across all detected project files
    Bump(VersionBumpArgs),
    /// Set an explicit version (and optional build number) across project files
    Set(VersionSetArgs),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncStoreArg {
    Appstore,
    Googleplay,
    Appgallery,
    All,
}

#[derive(Args, Debug, Clone, Default)]
pub struct StoreSyncArgs {
    /// Query latest build number from remote store(s) and bump above max(local, remote)
    #[arg(long = "sync-store", value_delimiter = ',')]
    pub sync_store: Vec<SyncStoreArg>,

    /// App Store Connect bundle ID or app ID (defaults to .fastforge/config.yaml)
    #[arg(long = "appstore-app")]
    pub appstore_app: Option<String>,

    /// App Store Connect platform filter (IOS, MAC_OS, TV_OS, VISION_OS)
    #[arg(long = "appstore-platform")]
    pub appstore_platform: Option<String>,

    /// Google Play package name (defaults to .fastforge/config.yaml)
    #[arg(long = "googleplay-package")]
    pub googleplay_package: Option<String>,

    /// Huawei AppGallery app ID or package name (defaults to .fastforge/config.yaml)
    #[arg(long = "appgallery-app")]
    pub appgallery_app: Option<String>,

    /// Fallback build number when a remote store has no uploaded builds yet
    #[arg(long = "initial-build", default_value_t = 0)]
    pub initial_build: u64,
}

#[derive(Args, Debug)]
pub struct VersionShowArgs {
    /// Project root directory to scan
    #[arg(long = "dir", default_value = ".")]
    pub dir: PathBuf,

    /// Explicit version file(s) to inspect instead of auto-discovering
    #[arg(long = "file", value_name = "PATH")]
    pub files: Vec<PathBuf>,

    /// Primary file used to determine the project's canonical current version
    #[arg(long = "from", value_name = "PATH")]
    pub from: Option<PathBuf>,

    #[command(flatten)]
    pub store_sync: StoreSyncArgs,

    /// Emit structured JSON to stdout
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct VersionBumpArgs {
    /// Bump kind (major, minor, patch, build, premajor, preminor, prepatch, prerelease) or explicit semver X.Y.Z[+build]
    #[arg(value_name = "TARGET")]
    pub target: String,

    /// Project root directory to scan
    #[arg(long = "dir", default_value = ".")]
    pub dir: PathBuf,

    /// Explicit version file(s) to update instead of auto-discovering
    #[arg(long = "file", value_name = "PATH")]
    pub files: Vec<PathBuf>,

    /// Primary file used to determine the project's current version
    #[arg(long = "from", value_name = "PATH")]
    pub from: Option<PathBuf>,

    /// Explicit build number override
    #[arg(long = "build-number")]
    pub build_number: Option<u64>,

    /// Keep existing build number unchanged when bumping major/minor/patch
    #[arg(long = "no-bump-build", default_value_t = false, conflicts_with_all = ["reset_build", "build_number"])]
    pub no_bump_build: bool,

    /// Reset build number to 1
    #[arg(long = "reset-build", default_value_t = false, conflicts_with_all = ["no_bump_build", "build_number"])]
    pub reset_build: bool,

    /// Pre-release identifier used for premajor/preminor/prepatch/prerelease
    #[arg(long = "pre-id", default_value = "rc")]
    pub pre_id: String,

    #[command(flatten)]
    pub store_sync: StoreSyncArgs,

    /// Preview planned changes without writing files
    #[arg(long = "dry-run", default_value_t = false)]
    pub dry_run: bool,

    /// Emit structured JSON to stdout
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct VersionSetArgs {
    /// Explicit semantic version (e.g. 2.1.0 or 2.1.0+42)
    #[arg(value_name = "VERSION")]
    pub version: String,

    /// Project root directory to scan
    #[arg(long = "dir", default_value = ".")]
    pub dir: PathBuf,

    /// Explicit version file(s) to update instead of auto-discovering
    #[arg(long = "file", value_name = "PATH")]
    pub files: Vec<PathBuf>,

    /// Explicit build number override
    #[arg(long = "build-number")]
    pub build_number: Option<u64>,

    #[command(flatten)]
    pub store_sync: StoreSyncArgs,

    /// Preview planned changes without writing files
    #[arg(long = "dry-run", default_value_t = false)]
    pub dry_run: bool,

    /// Emit structured JSON to stdout
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreBuildRecord {
    pub store: String,
    pub identifier: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    pub latest_build_number: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_build: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShowReport {
    version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    build_number: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    store_builds: Vec<StoreBuildRecord>,
    files: Vec<DiscoveredVersionFile>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BumpReport {
    pub previous_version: String,
    pub new_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_build_number: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_build_number: Option<u64>,
    pub dry_run: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub store_builds: Vec<StoreBuildRecord>,
    pub files: Vec<FileBumpResult>,
}

#[allow(clippy::double_must_use)]
#[async_trait]
trait StoreBuildFetcher {
    async fn latest_appstore_build(
        &mut self,
        app: &str,
        platform: Option<&str>,
        initial: u64,
    ) -> Result<StoreBuildRecord>;

    async fn latest_googleplay_build(
        &mut self,
        package_name: &str,
        initial: u64,
    ) -> Result<StoreBuildRecord>;

    async fn latest_appgallery_build(
        &mut self,
        app: &str,
        initial: u64,
    ) -> Result<StoreBuildRecord>;
}

#[derive(Default)]
struct LiveStoreBuildFetcher {
    appstore: Option<AppStoreConnectContext>,
    googleplay: Option<GooglePlayContext>,
    appgallery: Option<AppGalleryContext>,
}

impl LiveStoreBuildFetcher {
    fn appstore_ctx(&mut self) -> Result<&AppStoreConnectContext> {
        if self.appstore.is_none() {
            self.appstore = Some(AppStoreConnectContext::from_env()?);
        }
        Ok(self.appstore.as_ref().unwrap())
    }

    async fn googleplay_ctx(&mut self) -> Result<&GooglePlayContext> {
        if self.googleplay.is_none() {
            self.googleplay = Some(GooglePlayContext::from_env().await?);
        }
        Ok(self.googleplay.as_ref().unwrap())
    }

    async fn appgallery_ctx(&mut self) -> Result<&AppGalleryContext> {
        if self.appgallery.is_none() {
            self.appgallery = Some(AppGalleryContext::from_env().await?);
        }
        Ok(self.appgallery.as_ref().unwrap())
    }
}

#[async_trait]
impl StoreBuildFetcher for LiveStoreBuildFetcher {
    async fn latest_appstore_build(
        &mut self,
        app: &str,
        platform: Option<&str>,
        initial: u64,
    ) -> Result<StoreBuildRecord> {
        let ctx = self.appstore_ctx()?;
        let app_row = resolve_appstore_app(ctx, app).await?;
        let initial_str = initial.to_string();
        let latest = fetch_latest_testflight_build(
            ctx,
            &app_row.id,
            None,
            platform,
            Some(&initial_str),
            true,
        )
        .await?;
        let numeric = parse_store_build_number(&latest.build_number).with_context(|| {
            format!(
                "failed to parse App Store build number `{}` for `{app}`",
                latest.build_number
            )
        })?;
        Ok(StoreBuildRecord {
            store: "appstore".to_string(),
            identifier: app_row.bundle_id,
            platform: platform.map(str::to_owned),
            latest_build_number: numeric,
            raw_build: Some(latest.build_number),
        })
    }

    async fn latest_googleplay_build(
        &mut self,
        package_name: &str,
        initial: u64,
    ) -> Result<StoreBuildRecord> {
        let ctx = self.googleplay_ctx().await?;
        let edit_id = create_edit(ctx, package_name)
            .await
            .with_context(|| format!("failed to create Google Play edit for `{package_name}`"))?;

        let tracks_result = ctx
            .client
            .androidpublisher_edits_tracks_list(
                package_name,
                &edit_id,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .await
            .map_err(|e| anyhow!("failed to list Google Play tracks for `{package_name}`: {e}"));

        let _ = delete_edit(ctx, package_name, &edit_id).await;
        let tracks = tracks_result?.into_inner().tracks;

        let max_code = tracks
            .iter()
            .flat_map(|track| track.releases.iter())
            .flat_map(|release| release.version_codes.iter())
            .filter_map(|code| code.parse::<u64>().ok())
            .max()
            .unwrap_or(initial);

        Ok(StoreBuildRecord {
            store: "googleplay".to_string(),
            identifier: package_name.to_string(),
            platform: None,
            latest_build_number: max_code,
            raw_build: Some(max_code.to_string()),
        })
    }

    async fn latest_appgallery_build(
        &mut self,
        app: &str,
        initial: u64,
    ) -> Result<StoreBuildRecord> {
        let ctx = self.appgallery_ctx().await?;
        let app_id = resolve_appgallery_app_id(ctx, app).await?;
        let response = ctx
            .client
            .get_package_list(&app_id, Some(0), Some(100), None)
            .await
            .map_err(|e| anyhow!("failed to query AppGallery package list for `{app_id}`: {e}"))?
            .into_inner();
        if response.ret.code != 0 {
            return Err(anyhow!(
                "AppGallery API error {}: {}",
                response.ret.code,
                response.ret.msg
            ));
        }

        let max_code = response
            .pkg_list
            .iter()
            .filter_map(|pkg| u64::try_from(pkg.version_code).ok())
            .max()
            .unwrap_or(initial);

        Ok(StoreBuildRecord {
            store: "appgallery".to_string(),
            identifier: app_id,
            platform: None,
            latest_build_number: max_code,
            raw_build: Some(max_code.to_string()),
        })
    }
}

async fn resolve_appgallery_app_id(ctx: &AppGalleryContext, app: &str) -> Result<String> {
    let trimmed = app.trim();
    if trimmed.chars().all(|c| c.is_ascii_digit()) && !trimmed.is_empty() {
        return Ok(trimmed.to_string());
    }
    let resp = ctx
        .client
        .get_app_ids(trimmed, None, None, None)
        .await
        .map_err(|e| anyhow!("failed to resolve AppGallery package `{trimmed}`: {e}"))?
        .into_inner();
    if resp.ret.code != 0 {
        return Err(anyhow!(
            "AppGallery API error {}: {}",
            resp.ret.code,
            resp.ret.msg
        ));
    }
    resp.appids
        .into_iter()
        .filter_map(|kv| kv.value.filter(|v| !v.trim().is_empty()))
        .next()
        .ok_or_else(|| anyhow!("AppGallery app `{trimmed}` not found"))
}

/// Parse a store build number into a numeric integer (supports plain integers `"42"`
/// as well as dotted Apple build strings `"1.2.42"` by taking the trailing numeric segment).
pub fn parse_store_build_number(raw: &str) -> Result<u64> {
    let trimmed = raw.trim();
    if let Ok(num) = trimmed.parse::<u64>() {
        return Ok(num);
    }
    if let Some(last) = trimmed.rsplit('.').next()
        && let Ok(num) = last.parse::<u64>()
    {
        return Ok(num);
    }
    Err(anyhow!("build number `{raw}` is not numeric"))
}

pub async fn execute(args: &VersionArgs) -> Result<()> {
    let mut fetcher = LiveStoreBuildFetcher::default();
    match &args.command {
        VersionCommand::Show(show_args) => execute_show(show_args, &mut fetcher).await,
        VersionCommand::Bump(bump_args) => {
            let report = execute_bump_with_fetcher(bump_args, &mut fetcher).await?;
            print_bump_report(&report, bump_args.json)
        }
        VersionCommand::Set(set_args) => {
            // Ensure `version set` parses as an explicit version rather than a bump keyword
            let spec = BumpSpec::parse(&set_args.version)?;
            if !matches!(spec, BumpSpec::Explicit { .. }) {
                return Err(anyhow!(
                    "`version set` requires an explicit semver version (e.g. `2.0.0` or `2.0.0+42`), got `{}`",
                    set_args.version
                ));
            }
            let bump_args = VersionBumpArgs {
                target: set_args.version.clone(),
                dir: set_args.dir.clone(),
                files: set_args.files.clone(),
                from: None,
                build_number: set_args.build_number,
                no_bump_build: false,
                reset_build: false,
                pre_id: "rc".to_string(),
                store_sync: set_args.store_sync.clone(),
                dry_run: set_args.dry_run,
                json: set_args.json,
            };
            let report = execute_bump_with_fetcher(&bump_args, &mut fetcher).await?;
            print_bump_report(&report, set_args.json)
        }
    }
}

fn load_target_files(dir: &Path, explicit_files: &[PathBuf]) -> Result<Vec<DiscoveredVersionFile>> {
    if !explicit_files.is_empty() {
        let mut files = Vec::with_capacity(explicit_files.len());
        for path in explicit_files {
            let resolved = if path.is_absolute() {
                path.clone()
            } else {
                dir.join(path)
            };
            let kind = VersionFileKind::detect(&resolved).ok_or_else(|| {
                anyhow!("unsupported version file format: {}", resolved.display())
            })?;
            files.push(inspect_version_file(&resolved, kind)?);
        }
        return Ok(files);
    }

    let files = discover_version_files(dir)?;
    if files.is_empty() {
        return Err(anyhow!(
            "no supported version files found under {}",
            dir.display()
        ));
    }
    Ok(files)
}

async fn fetch_requested_store_builds<F: StoreBuildFetcher>(
    sync: &StoreSyncArgs,
    dir: &Path,
    fetcher: &mut F,
) -> Result<Vec<StoreBuildRecord>> {
    if sync.sync_store.is_empty() {
        return Ok(Vec::new());
    }

    let config_path = dir.join(Config::DEFAULT_PATH);
    let config = if config_path.exists() {
        Config::from_file(&config_path)?
    } else {
        Config::load()?
    };

    let mut want_appstore = false;
    let mut want_googleplay = false;
    let mut want_appgallery = false;
    let mut requested_all = false;
    for item in &sync.sync_store {
        match item {
            SyncStoreArg::Appstore => want_appstore = true,
            SyncStoreArg::Googleplay => want_googleplay = true,
            SyncStoreArg::Appgallery => want_appgallery = true,
            SyncStoreArg::All => {
                requested_all = true;
                want_appstore = true;
                want_googleplay = true;
                want_appgallery = true;
            }
        }
    }

    let mut records = Vec::new();

    if want_appstore {
        let targets = resolve_appstore_sync_targets(sync, &config);
        if targets.is_empty() && !requested_all {
            return Err(anyhow!(
                "--sync-store appstore requires --appstore-app or stores.appstore.apps in {}",
                Config::DEFAULT_PATH
            ));
        }
        for (identifier, platform) in targets {
            records.push(
                fetcher
                    .latest_appstore_build(&identifier, platform.as_deref(), sync.initial_build)
                    .await?,
            );
        }
    }

    if want_googleplay {
        let targets = resolve_googleplay_sync_targets(sync, &config);
        if targets.is_empty() && !requested_all {
            return Err(anyhow!(
                "--sync-store googleplay requires --googleplay-package or stores.googleplay.apps in {}",
                Config::DEFAULT_PATH
            ));
        }
        for package_name in targets {
            records.push(
                fetcher
                    .latest_googleplay_build(&package_name, sync.initial_build)
                    .await?,
            );
        }
    }

    if want_appgallery {
        let targets = resolve_appgallery_sync_targets(sync, &config);
        if targets.is_empty() && !requested_all {
            return Err(anyhow!(
                "--sync-store appgallery requires --appgallery-app or stores.appgallery.apps in {}",
                Config::DEFAULT_PATH
            ));
        }
        for identifier in targets {
            records.push(
                fetcher
                    .latest_appgallery_build(&identifier, sync.initial_build)
                    .await?,
            );
        }
    }

    if requested_all && records.is_empty() {
        return Err(anyhow!(
            "--sync-store all found no configured stores in {} and no explicit --appstore-app / --googleplay-package / --appgallery-app flags",
            Config::DEFAULT_PATH
        ));
    }

    Ok(records)
}

fn resolve_appstore_sync_targets(
    sync: &StoreSyncArgs,
    config: &Config,
) -> Vec<(String, Option<String>)> {
    if let Some(app) = sync
        .appstore_app
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        return vec![(app.to_string(), sync.appstore_platform.clone())];
    }
    let Some(appstore) = &config.stores.appstore else {
        return Vec::new();
    };
    appstore
        .apps
        .iter()
        .filter_map(|app| {
            let id = app
                .bundle_id
                .as_deref()
                .or(app.app_id.as_deref())
                .filter(|s| !s.trim().is_empty())?
                .to_string();
            let platform = sync
                .appstore_platform
                .clone()
                .or_else(|| Some(AppStorePlatform::as_app_store_value(app.platform).to_string()));
            Some((id, platform))
        })
        .collect()
}

fn resolve_googleplay_sync_targets(sync: &StoreSyncArgs, config: &Config) -> Vec<String> {
    if let Some(pkg) = sync
        .googleplay_package
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        return vec![pkg.to_string()];
    }
    let Some(gp) = &config.stores.googleplay else {
        return Vec::new();
    };
    gp.apps
        .iter()
        .filter_map(|app| {
            app.package_name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
        })
        .collect()
}

fn resolve_appgallery_sync_targets(sync: &StoreSyncArgs, config: &Config) -> Vec<String> {
    if let Some(app) = sync
        .appgallery_app
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        return vec![app.to_string()];
    }
    let Some(ag) = &config.stores.appgallery else {
        return Vec::new();
    };
    ag.apps
        .iter()
        .filter_map(|app| {
            app.app_id
                .as_deref()
                .or(app.package_name.as_deref())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
        })
        .collect()
}

async fn execute_show<F: StoreBuildFetcher>(args: &VersionShowArgs, fetcher: &mut F) -> Result<()> {
    let files = load_target_files(&args.dir, &args.files)?;
    let (version, build_number) = resolve_current_version(&files, args.from.as_deref(), &args.dir)?;
    let store_builds = fetch_requested_store_builds(&args.store_sync, &args.dir, fetcher).await?;

    let report = ShowReport {
        version,
        build_number,
        store_builds,
        files,
    };

    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    match report.build_number {
        Some(build) => println!("Current version: {}+{build}", report.version),
        None => println!("Current version: {}", report.version),
    }

    if !report.store_builds.is_empty() {
        println!("\nRemote store builds:");
        for record in &report.store_builds {
            let platform = record
                .platform
                .as_deref()
                .map(|p| format!(" [{p}]"))
                .unwrap_or_default();
            println!(
                "  - {}{} ({}): {}",
                record.store, platform, record.identifier, record.latest_build_number
            );
        }
    }

    println!("\nDiscovered version files ({}):", report.files.len());
    for file in &report.files {
        let ver_str = match (&file.version_name, file.build_number) {
            (Some(v), Some(b)) => format!("{v}+{b}"),
            (Some(v), None) => v.clone(),
            (None, Some(b)) => format!("(build {b})"),
            (None, None) if file.uses_placeholders => "(placeholders)".to_string(),
            (None, None) => "-".to_string(),
        };
        println!("  - [{}] {} => {ver_str}", file.kind, file.path.display());
    }
    Ok(())
}

async fn execute_bump_with_fetcher<F: StoreBuildFetcher>(
    args: &VersionBumpArgs,
    fetcher: &mut F,
) -> Result<BumpReport> {
    let spec = BumpSpec::parse(&args.target)?;
    let files = load_target_files(&args.dir, &args.files)?;
    let (current_version, current_build) =
        resolve_current_version(&files, args.from.as_deref(), &args.dir)?;

    let store_builds = fetch_requested_store_builds(&args.store_sync, &args.dir, fetcher).await?;
    let remote_max_build = store_builds.iter().map(|r| r.latest_build_number).max();

    let computed: ComputedVersion = compute_next_version(
        &current_version,
        current_build,
        &spec,
        &BumpOptions {
            explicit_build_number: args.build_number,
            no_bump_build: args.no_bump_build,
            reset_build: args.reset_build,
            pre_id: args.pre_id.clone(),
            remote_max_build,
        },
    )?;

    let file_results = apply_version_bump(
        &files,
        &computed.new_version,
        computed.new_build_number,
        args.dry_run,
    )?;

    Ok(BumpReport {
        previous_version: computed.previous_version,
        new_version: computed.new_version,
        previous_build_number: computed.previous_build_number,
        new_build_number: computed.new_build_number,
        dry_run: args.dry_run,
        store_builds,
        files: file_results,
    })
}

fn print_bump_report(report: &BumpReport, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(report)?);
        return Ok(());
    }

    let prev = match report.previous_build_number {
        Some(b) => format!("{}+{b}", report.previous_version),
        None => report.previous_version.clone(),
    };
    let next = match report.new_build_number {
        Some(b) => format!("{}+{b}", report.new_version),
        None => report.new_version.clone(),
    };
    let mode = if report.dry_run { " (dry-run)" } else { "" };
    println!("Version{mode}: {prev} -> {next}");

    if !report.store_builds.is_empty() {
        println!("\nSynced store latest builds:");
        for record in &report.store_builds {
            let platform = record
                .platform
                .as_deref()
                .map(|p| format!(" [{p}]"))
                .unwrap_or_default();
            println!(
                "  - {}{} ({}): {}",
                record.store, platform, record.identifier, record.latest_build_number
            );
        }
    }

    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    println!("\nFiles:");
    for file in &report.files {
        let tag = match file.status {
            FileBumpStatus::Updated => "updated",
            FileBumpStatus::Unchanged => "unchanged",
            FileBumpStatus::Skipped => "skipped",
        };
        *counts.entry(tag).or_insert(0) += 1;
        let note = file
            .note
            .as_deref()
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        println!("  [{tag:>9}] [{}] {}{note}", file.kind, file.path.display());
    }
    println!(
        "\nSummary: {} updated, {} unchanged, {} skipped.",
        counts.get("updated").copied().unwrap_or(0),
        counts.get("unchanged").copied().unwrap_or(0),
        counts.get("skipped").copied().unwrap_or(0),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser, Debug)]
    struct TestCli {
        #[command(flatten)]
        version: VersionArgs,
    }

    struct MockFetcher {
        appstore: Option<u64>,
        googleplay: Option<u64>,
        appgallery: Option<u64>,
    }

    #[async_trait]
    impl StoreBuildFetcher for MockFetcher {
        async fn latest_appstore_build(
            &mut self,
            app: &str,
            platform: Option<&str>,
            initial: u64,
        ) -> Result<StoreBuildRecord> {
            let build = self.appstore.unwrap_or(initial);
            Ok(StoreBuildRecord {
                store: "appstore".into(),
                identifier: app.into(),
                platform: platform.map(str::to_owned),
                latest_build_number: build,
                raw_build: Some(build.to_string()),
            })
        }

        async fn latest_googleplay_build(
            &mut self,
            package_name: &str,
            initial: u64,
        ) -> Result<StoreBuildRecord> {
            let build = self.googleplay.unwrap_or(initial);
            Ok(StoreBuildRecord {
                store: "googleplay".into(),
                identifier: package_name.into(),
                platform: None,
                latest_build_number: build,
                raw_build: Some(build.to_string()),
            })
        }

        async fn latest_appgallery_build(
            &mut self,
            app: &str,
            initial: u64,
        ) -> Result<StoreBuildRecord> {
            let build = self.appgallery.unwrap_or(initial);
            Ok(StoreBuildRecord {
                store: "appgallery".into(),
                identifier: app.into(),
                platform: None,
                latest_build_number: build,
                raw_build: Some(build.to_string()),
            })
        }
    }

    #[test]
    fn parses_version_subcommands_and_sync_store_flags() {
        let cli = TestCli::try_parse_from([
            "test",
            "bump",
            "minor",
            "--sync-store",
            "appstore,googleplay",
            "--appstore-app",
            "com.example.app",
            "--googleplay-package",
            "com.example.app",
            "--dry-run",
            "--json",
        ])
        .unwrap();

        match cli.version.command {
            VersionCommand::Bump(args) => {
                assert_eq!(args.target, "minor");
                assert_eq!(
                    args.store_sync.sync_store,
                    vec![SyncStoreArg::Appstore, SyncStoreArg::Googleplay]
                );
                assert!(args.dry_run);
                assert!(args.json);
            }
            other => panic!("expected Bump, got {other:?}"),
        }

        let set_cli =
            TestCli::try_parse_from(["test", "set", "2.1.0", "--build-number", "50"]).unwrap();
        assert!(matches!(set_cli.version.command, VersionCommand::Set(_)));

        let show_cli = TestCli::try_parse_from(["test", "show", "--json"]).unwrap();
        assert!(matches!(show_cli.version.command, VersionCommand::Show(_)));
    }

    #[test]
    fn parses_plain_and_dotted_store_build_numbers() {
        assert_eq!(parse_store_build_number("42").unwrap(), 42);
        assert_eq!(parse_store_build_number("1.2.42").unwrap(), 42);
        assert!(parse_store_build_number("abc").is_err());
    }

    #[tokio::test]
    async fn bumps_multi_platform_files_and_syncs_above_highest_remote_store_build() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        std::fs::create_dir_all(root.join(".fastforge")).unwrap();
        std::fs::write(
            root.join(".fastforge/config.yaml"),
            r#"
stores:
  appstore:
    apps:
      - bundle_id: com.example.demo
        platform: IOS
  googleplay:
    apps:
      - package_name: com.example.demo
  appgallery:
    apps:
      - app_id: "100200300"
"#,
        )
        .unwrap();
        std::fs::write(root.join("pubspec.yaml"), "name: demo\nversion: 1.2.3+10\n").unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"1.2.3\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("android/app")).unwrap();
        std::fs::write(
            root.join("android/app/build.gradle"),
            "android {\n    defaultConfig {\n        versionCode 10\n        versionName \"1.2.3\"\n    }\n}\n",
        )
        .unwrap();

        let mut fetcher = MockFetcher {
            appstore: Some(38),
            googleplay: Some(41),
            appgallery: Some(35),
        };

        let args = VersionBumpArgs {
            target: "minor".into(),
            dir: root.to_path_buf(),
            files: Vec::new(),
            from: None,
            build_number: None,
            no_bump_build: false,
            reset_build: false,
            pre_id: "rc".into(),
            store_sync: StoreSyncArgs {
                sync_store: vec![SyncStoreArg::All],
                appstore_app: None,
                appstore_platform: None,
                googleplay_package: None,
                appgallery_app: None,
                initial_build: 0,
            },
            dry_run: false,
            json: false,
        };

        let report = execute_bump_with_fetcher(&args, &mut fetcher)
            .await
            .unwrap();

        assert_eq!(report.previous_version, "1.2.3");
        assert_eq!(report.new_version, "1.3.0");
        assert_eq!(report.previous_build_number, Some(10));
        assert_eq!(report.new_build_number, Some(42)); // max(10, 38, 41, 35) + 1
        assert_eq!(report.store_builds.len(), 3);
        assert!(
            std::fs::read_to_string(root.join("pubspec.yaml"))
                .unwrap()
                .contains("version: 1.3.0+42")
        );
        assert!(
            std::fs::read_to_string(root.join("Cargo.toml"))
                .unwrap()
                .contains("version = \"1.3.0\"")
        );
        let gradle = std::fs::read_to_string(root.join("android/app/build.gradle")).unwrap();
        assert!(gradle.contains("versionCode 42"));
        assert!(gradle.contains("versionName \"1.3.0\""));
    }
}
