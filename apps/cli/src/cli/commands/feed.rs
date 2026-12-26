use anyhow::{Result, anyhow};
use clap::{Args, Subcommand};
use fastforge_core::AppVersion;
use fastforge_engine::publisher::feed::{
    AppInstallerOptions, LatestJsonOptions, PlatformArtifactInput, SparkleAppcastOptions,
    UpdateSettings, generate_appinstaller, generate_latest_json, generate_sparkle_appcast,
    generate_sparkle_keypair,
    sparkle::{ENV_SPARKLE_ED_PRIVATE_KEY, ENV_SPARKLE_PRIVATE_KEY},
};
use std::path::{Path, PathBuf};

use crate::utils::bright_green;

/// Generate desktop auto-update feeds and manifests (Sparkle `appcast.xml`,
/// Windows MSIX `.appinstaller`, and cross-platform `latest.json`).
#[derive(Args)]
pub struct FeedArgs {
    #[command(subcommand)]
    pub command: FeedCommands,
}

#[derive(Subcommand)]
pub enum FeedCommands {
    /// Generate or incrementally merge a Sparkle 2 `appcast.xml` with Ed25519 signing
    #[command(visible_alias = "appcast")]
    Sparkle(SparkleArgs),
    /// Generate a new Sparkle 2 Ed25519 signing keypair
    Keygen,
    /// Generate a Windows MSIX `.appinstaller` XML manifest
    #[command(name = "appinstaller")]
    AppInstaller(AppInstallerArgs),
    /// Generate or incrementally merge a cross-platform `latest.json` manifest
    #[command(visible_alias = "latest")]
    Json(LatestJsonArgs),
}

#[derive(Args, Clone)]
pub struct SparkleArgs {
    /// Path to the macOS/Windows update archive (e.g., `.dmg`, `.zip`, `.tar.xz`)
    #[arg(long = "path")]
    pub path: PathBuf,
    /// Public download URL of the update archive
    #[arg(long = "download-url", alias = "url")]
    pub download_url: String,
    /// Semantic app version (e.g., `1.2.3` or `1.2.3+45`; splits into shortVersionString + version)
    #[arg(long = "app-version", alias = "version")]
    pub app_version: Option<String>,
    /// Explicit `sparkle:version` (machine-comparable build number; overrides `--app-version` build)
    #[arg(long = "build-version")]
    pub build_version: Option<String>,
    /// Explicit `sparkle:shortVersionString` (human-readable version)
    #[arg(long = "short-version")]
    pub short_version: Option<String>,
    /// Output `appcast.xml` file path
    #[arg(short, long = "output", default_value = "appcast.xml")]
    pub output: PathBuf,
    /// RSS channel title (app name)
    #[arg(long = "title")]
    pub title: Option<String>,
    /// RSS channel homepage link
    #[arg(long = "link")]
    pub link: Option<String>,
    /// RSS channel description
    #[arg(long = "description")]
    pub description: Option<String>,
    /// RSS channel language (default: en)
    #[arg(long = "language")]
    pub language: Option<String>,
    /// Item title (defaults to `Version <shortVersion>`)
    #[arg(long = "item-title")]
    pub item_title: Option<String>,
    /// Explicit RFC 2822 publication date
    #[arg(long = "pub-date")]
    pub pub_date: Option<String>,
    /// Inline HTML/text release notes (written inside CDATA)
    #[arg(long = "release-notes")]
    pub release_notes: Option<String>,
    /// File containing release notes
    #[arg(long = "release-notes-file")]
    pub release_notes_file: Option<PathBuf>,
    /// External URL to HTML release notes (`sparkle:releaseNotesLink`)
    #[arg(long = "release-notes-link")]
    pub release_notes_link: Option<String>,
    /// Minimum OS version (`sparkle:minimumSystemVersion`, e.g., `12.0`)
    #[arg(long = "min-system-version")]
    pub min_system_version: Option<String>,
    /// Target OS attribute (`sparkle:os`, e.g., `macos` or `windows`)
    #[arg(long = "os")]
    pub os: Option<String>,
    /// Optional Sparkle update channel (e.g., `beta`)
    #[arg(long = "channel")]
    pub channel: Option<String>,
    /// Mark this release as a critical update (`<sparkle:criticalUpdate/>`)
    #[arg(long = "critical")]
    pub critical: bool,
    /// Sparkle Ed25519 private key (prefer `SPARKLE_ED_PRIVATE_KEY` or `SPARKLE_PRIVATE_KEY` env var)
    #[arg(long = "ed-private-key")]
    pub ed_private_key: Option<String>,
    /// Path to a file containing the Sparkle Ed25519 private key
    #[arg(long = "ed-private-key-file")]
    pub ed_private_key_file: Option<PathBuf>,
    /// Existing `appcast.xml` file to merge historical entries from (defaults to `--output` when `--in-place` is set)
    #[arg(long = "merge")]
    pub merge: Option<PathBuf>,
    /// Merge with `--output` if it already exists
    #[arg(long = "in-place")]
    pub in_place: bool,
    /// Maximum number of `<item>` entries to keep when merging
    #[arg(long = "max-items")]
    pub max_items: Option<usize>,
}

#[derive(Args, Clone)]
pub struct AppInstallerArgs {
    /// Path to a packaged `.msix`/`.appx`/`.msixbundle` or `AppxManifest.xml` to read identity metadata from
    #[arg(long = "path")]
    pub path: Option<PathBuf>,
    /// Public URL where this `.appinstaller` file will be hosted (`AppInstaller/@Uri`)
    #[arg(long = "uri")]
    pub uri: String,
    /// Public URL of the `.msix`/`.msixbundle` package (`MainPackage/@Uri` or `MainBundle/@Uri`)
    #[arg(long = "package-uri")]
    pub package_uri: String,
    /// Output `.appinstaller` file path
    #[arg(short, long = "output")]
    pub output: PathBuf,
    /// Override `Identity/@Name`
    #[arg(long = "name")]
    pub name: Option<String>,
    /// Override `Identity/@Publisher`
    #[arg(long = "publisher")]
    pub publisher: Option<String>,
    /// Override package version (3-part `1.2.3` is normalized to `1.2.3.0`)
    #[arg(long = "version", alias = "app-version")]
    pub version: Option<String>,
    /// Override `ProcessorArchitecture` (for single-package `.msix`)
    #[arg(long = "arch")]
    pub arch: Option<String>,
    /// Force `<MainBundle>` instead of `<MainPackage>`
    #[arg(long = "bundle")]
    pub bundle: bool,
    /// Hours between update checks on launch (`0..=255`, default: `0`)
    #[arg(long = "hours-between-update-checks", default_value_t = 0)]
    pub hours_between_update_checks: u8,
    /// Show update UI prompt on launch
    #[arg(long = "show-prompt")]
    pub show_prompt: bool,
    /// Block app launch until update completes (requires `--show-prompt`)
    #[arg(long = "update-blocks-activation")]
    pub update_blocks_activation: bool,
    /// Disable `<AutomaticBackgroundTask />`
    #[arg(long = "no-background-task")]
    pub no_background_task: bool,
    /// Enable `<ForceUpdateFromAnyVersion>true</ForceUpdateFromAnyVersion>`
    #[arg(long = "force-update")]
    pub force_update: bool,
}

#[derive(Args, Clone)]
pub struct LatestJsonArgs {
    /// Release version (e.g., `1.2.3`)
    #[arg(long = "version", alias = "app-version")]
    pub version: String,
    /// Output `latest.json` file path
    #[arg(short, long = "output", default_value = "latest.json")]
    pub output: PathBuf,
    /// Platform artifact tuple formatted as `PLATFORM=PATH=URL` (may be repeated)
    #[arg(long = "artifact", value_name = "PLATFORM=PATH=URL")]
    pub artifacts: Vec<String>,
    /// Single-artifact convenience platform key (e.g., `darwin-aarch64`, `windows-x86_64`)
    #[arg(long = "platform")]
    pub platform: Option<String>,
    /// Single-artifact convenience local file path
    #[arg(long = "path")]
    pub path: Option<PathBuf>,
    /// Single-artifact convenience public download URL
    #[arg(long = "download-url", alias = "url")]
    pub download_url: Option<String>,
    /// Inline release notes
    #[arg(long = "notes", alias = "release-notes")]
    pub notes: Option<String>,
    /// File containing release notes
    #[arg(long = "notes-file", alias = "release-notes-file")]
    pub notes_file: Option<PathBuf>,
    /// External release notes URL
    #[arg(long = "release-notes-url")]
    pub release_notes_url: Option<String>,
    /// Optional release channel (e.g., `stable`, `beta`)
    #[arg(long = "channel")]
    pub channel: Option<String>,
    /// Explicit RFC 3339 publication date
    #[arg(long = "pub-date")]
    pub pub_date: Option<String>,
    /// Optional Ed25519 private key for signing each artifact
    #[arg(long = "ed-private-key")]
    pub ed_private_key: Option<String>,
    /// Path to a file containing an Ed25519 private key
    #[arg(long = "ed-private-key-file")]
    pub ed_private_key_file: Option<PathBuf>,
    /// Existing `latest.json` file to merge platforms from (when version matches)
    #[arg(long = "merge")]
    pub merge: Option<PathBuf>,
    /// Merge with `--output` if it already exists
    #[arg(long = "in-place")]
    pub in_place: bool,
}

pub async fn execute(args: &FeedArgs) -> Result<()> {
    match &args.command {
        FeedCommands::Sparkle(opts) => {
            let out = run_sparkle(opts)?;
            println!(
                "{}",
                bright_green(&format!("Generated Sparkle appcast at {}", out.display()))
            );
        }
        FeedCommands::Keygen => {
            let kp = generate_sparkle_keypair().map_err(|e| anyhow!(e.to_string()))?;
            println!("SPARKLE_ED_PRIVATE_KEY={}", kp.private_key_base64);
            println!("SUPublicEDKey={}", kp.public_key_base64);
        }
        FeedCommands::AppInstaller(opts) => {
            let out = run_appinstaller(opts)?;
            println!(
                "{}",
                bright_green(&format!("Generated MSIX appinstaller at {}", out.display()))
            );
        }
        FeedCommands::Json(opts) => {
            let out = run_latest_json(opts)?;
            println!(
                "{}",
                bright_green(&format!("Generated update manifest at {}", out.display()))
            );
        }
    }
    Ok(())
}

pub fn run_sparkle(args: &SparkleArgs) -> Result<PathBuf> {
    let (version, short_version_string) = resolve_sparkle_versions(
        args.app_version.as_deref(),
        args.build_version.as_deref(),
        args.short_version.as_deref(),
    )?;
    let release_notes = read_optional_text(
        args.release_notes.as_deref(),
        args.release_notes_file.as_deref(),
    )?;
    let ed_private_key = resolve_ed_private_key(
        args.ed_private_key.as_deref(),
        args.ed_private_key_file.as_deref(),
    )?;
    let existing_xml = read_merge_source(args.merge.as_deref(), &args.output, args.in_place)?;

    let xml = generate_sparkle_appcast(&SparkleAppcastOptions {
        artifact_path: args.path.clone(),
        download_url: args.download_url.clone(),
        version,
        short_version_string,
        channel_title: args.title.clone(),
        channel_link: args.link.clone(),
        channel_description: args.description.clone(),
        language: args.language.clone(),
        item_title: args.item_title.clone(),
        pub_date: args.pub_date.clone(),
        release_notes,
        release_notes_link: args.release_notes_link.clone(),
        minimum_system_version: args.min_system_version.clone(),
        os: args.os.clone(),
        channel: args.channel.clone(),
        critical_update: args.critical,
        ed_private_key,
        existing_xml,
        max_items: args.max_items,
    })
    .map_err(|e| anyhow!(e.to_string()))?;

    write_output(&args.output, &xml)?;
    Ok(args.output.clone())
}

pub fn run_appinstaller(args: &AppInstallerArgs) -> Result<PathBuf> {
    let xml = generate_appinstaller(&AppInstallerOptions {
        artifact_path: args.path.clone(),
        appinstaller_uri: args.uri.clone(),
        package_uri: args.package_uri.clone(),
        identity_name: args.name.clone(),
        publisher: args.publisher.clone(),
        version: args.version.clone(),
        processor_architecture: args.arch.clone(),
        is_bundle: if args.bundle { Some(true) } else { None },
        update_settings: UpdateSettings {
            hours_between_update_checks: args.hours_between_update_checks,
            show_prompt: args.show_prompt.then_some(true),
            update_blocks_activation: args.update_blocks_activation.then_some(true),
            automatic_background_task: !args.no_background_task,
            force_update_from_any_version: args.force_update,
        },
    })
    .map_err(|e| anyhow!(e.to_string()))?;

    write_output(&args.output, &xml)?;
    Ok(args.output.clone())
}

pub fn run_latest_json(args: &LatestJsonArgs) -> Result<PathBuf> {
    let mut artifacts = Vec::new();
    for spec in &args.artifacts {
        artifacts.push(parse_platform_artifact_spec(spec)?);
    }
    if let (Some(platform), Some(path), Some(url)) =
        (&args.platform, &args.path, &args.download_url)
    {
        artifacts.push(PlatformArtifactInput {
            platform: platform.clone(),
            artifact_path: path.clone(),
            download_url: url.clone(),
        });
    } else if args.platform.is_some() || args.path.is_some() || args.download_url.is_some() {
        return Err(anyhow!(
            "Single-artifact mode requires `--platform`, `--path`, and `--download-url` together (or use `--artifact PLATFORM=PATH=URL`)."
        ));
    }

    let notes = read_optional_text(args.notes.as_deref(), args.notes_file.as_deref())?;
    let ed_private_key = resolve_ed_private_key(
        args.ed_private_key.as_deref(),
        args.ed_private_key_file.as_deref(),
    )?;
    let existing_json = read_merge_source(args.merge.as_deref(), &args.output, args.in_place)?;

    let json_text = generate_latest_json(&LatestJsonOptions {
        version: args.version.clone(),
        pub_date: args.pub_date.clone(),
        notes,
        release_notes_url: args.release_notes_url.clone(),
        channel: args.channel.clone(),
        artifacts,
        ed_private_key,
        existing_json,
    })
    .map_err(|e| anyhow!(e.to_string()))?;

    write_output(&args.output, &json_text)?;
    Ok(args.output.clone())
}

fn resolve_sparkle_versions(
    app_version: Option<&str>,
    build_version: Option<&str>,
    short_version: Option<&str>,
) -> Result<(String, Option<String>)> {
    if let Some(app_ver) = app_version.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(parsed) = AppVersion::parse(app_ver) {
            let short = short_version
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| parsed.build_name.clone());
            let build = build_version
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or(parsed.build_number)
                .unwrap_or_else(|| parsed.build_name.clone());
            return Ok((build, Some(short)));
        }
        let build = build_version
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| app_ver.to_string());
        let short = short_version
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| Some(app_ver.to_string()));
        return Ok((build, short));
    }

    if let Some(build) = build_version.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok((
            build.to_string(),
            short_version
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        ));
    }

    Err(anyhow!(
        "App version is required: pass `--app-version` (e.g., `1.2.3+45`) or `--build-version`."
    ))
}

fn parse_platform_artifact_spec(spec: &str) -> Result<PlatformArtifactInput> {
    let (platform, rest) = spec.split_once('=').ok_or_else(|| {
        anyhow!("Invalid `--artifact` value `{spec}`: expected `PLATFORM=PATH=URL`.")
    })?;
    let (path, url) = rest.split_once('=').ok_or_else(|| {
        anyhow!("Invalid `--artifact` value `{spec}`: expected `PLATFORM=PATH=URL`.")
    })?;
    let platform = platform.trim();
    let path = path.trim();
    let url = url.trim();
    if platform.is_empty() || path.is_empty() || url.is_empty() {
        return Err(anyhow!(
            "Invalid `--artifact` value `{spec}`: platform, path, and url must all be non-empty."
        ));
    }
    Ok(PlatformArtifactInput {
        platform: platform.to_string(),
        artifact_path: PathBuf::from(path),
        download_url: url.to_string(),
    })
}

fn read_optional_text(inline: Option<&str>, file: Option<&Path>) -> Result<Option<String>> {
    if let Some(text) = inline.filter(|s| !s.trim().is_empty()) {
        return Ok(Some(text.to_string()));
    }
    if let Some(path) = file {
        return Ok(Some(std::fs::read_to_string(path)?));
    }
    Ok(None)
}

fn resolve_ed_private_key(inline: Option<&str>, file: Option<&Path>) -> Result<Option<String>> {
    if let Some(key) = inline.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(Some(key.to_string()));
    }
    if let Some(path) = file {
        let content = std::fs::read_to_string(path)?;
        let trimmed = content.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_string()));
        }
    }
    for env_key in [ENV_SPARKLE_ED_PRIVATE_KEY, ENV_SPARKLE_PRIVATE_KEY] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Ok(Some(trimmed.to_string()));
            }
        }
    }
    Ok(None)
}

fn read_merge_source(
    merge_path: Option<&Path>,
    output_path: &Path,
    in_place: bool,
) -> Result<Option<String>> {
    if let Some(path) = merge_path {
        return Ok(Some(std::fs::read_to_string(path)?));
    }
    if in_place && output_path.is_file() {
        return Ok(Some(std::fs::read_to_string(output_path)?));
    }
    Ok(None)
}

fn write_output(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, content)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn splits_semver_build_into_sparkle_version_and_short_version() {
        let (ver, short) = resolve_sparkle_versions(Some("1.2.3+45"), None, None).unwrap();
        assert_eq!(ver, "45");
        assert_eq!(short.as_deref(), Some("1.2.3"));

        let (ver2, short2) = resolve_sparkle_versions(Some("2.0.0-beta.1"), None, None).unwrap();
        assert_eq!(ver2, "2.0.0-beta.1");
        assert_eq!(short2.as_deref(), Some("2.0.0-beta.1"));
    }

    #[test]
    fn parses_platform_artifact_tuple() {
        let parsed = parse_platform_artifact_spec(
            "darwin-aarch64=dist/app.dmg=https://example.com/app.dmg?v=1",
        )
        .unwrap();
        assert_eq!(parsed.platform, "darwin-aarch64");
        assert_eq!(parsed.artifact_path, PathBuf::from("dist/app.dmg"));
        assert_eq!(parsed.download_url, "https://example.com/app.dmg?v=1");
    }

    #[test]
    fn run_latest_json_writes_and_merges_in_place() {
        let dir = tempdir().unwrap();
        let mac = dir.path().join("app.dmg");
        let win = dir.path().join("app.exe");
        let out = dir.path().join("latest.json");
        std::fs::write(&mac, b"mac").unwrap();
        std::fs::write(&win, b"win").unwrap();

        run_latest_json(&LatestJsonArgs {
            version: "1.0.0".to_string(),
            output: out.clone(),
            artifacts: vec![],
            platform: Some("darwin-aarch64".to_string()),
            path: Some(mac),
            download_url: Some("https://example.com/app.dmg".to_string()),
            notes: Some("Release notes".to_string()),
            notes_file: None,
            release_notes_url: None,
            channel: None,
            pub_date: Some("2026-12-26T00:00:00Z".to_string()),
            ed_private_key: None,
            ed_private_key_file: None,
            merge: None,
            in_place: true,
        })
        .unwrap();

        run_latest_json(&LatestJsonArgs {
            version: "1.0.0".to_string(),
            output: out.clone(),
            artifacts: vec![format!(
                "windows-x86_64={}=https://example.com/app.exe",
                win.display()
            )],
            platform: None,
            path: None,
            download_url: None,
            notes: None,
            notes_file: None,
            release_notes_url: None,
            channel: None,
            pub_date: None,
            ed_private_key: None,
            ed_private_key_file: None,
            merge: None,
            in_place: true,
        })
        .unwrap();

        let text = std::fs::read_to_string(&out).unwrap();
        assert!(text.contains("\"darwin-aarch64\""));
        assert!(text.contains("\"windows-x86_64\""));
    }
}
