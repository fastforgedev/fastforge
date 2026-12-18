mod prompt;
mod templates;

use anyhow::{Context, Result, anyhow};
use clap::Args;
use fastforge_core::ProjectSettings;
use fastforge_engine::builder::Platform;
use fastforge_engine::doctor::checks::environment::{
    detect_builders, detect_platforms, detect_rune_project,
};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use prompt::{PromptDefaults, run_interactive};
use templates::{
    GeneratedFile, InitPlan, PlatformSelection, SUPPORTED_PUBLISHERS, SUPPORTED_STORES,
    available_targets_for_platform, default_targets_for_platform, generate_files,
};

#[derive(Args, Debug)]
pub struct InitArgs {
    /// Target project directory (defaults to current working directory).
    #[arg(long = "dir")]
    pub dir: Option<PathBuf>,
    /// Target platform(s) to scaffold (comma-separated or repeated).
    #[arg(short = 'p', long = "platform", value_delimiter = ',')]
    pub platforms: Vec<String>,
    /// Package target(s) to scaffold (comma-separated or repeated, e.g. apk,aab,dmg).
    #[arg(short = 't', long = "targets", value_delimiter = ',')]
    pub targets: Vec<String>,
    /// Optional publisher step(s) to include in the workflow (github, appstore, playstore, ...).
    #[arg(long = "publisher", value_delimiter = ',')]
    pub publishers: Vec<String>,
    /// Optional store section(s) to scaffold in .fastforge/config.yaml (appstore, appgallery, googleplay, msstore).
    #[arg(long = "store", value_delimiter = ',')]
    pub stores: Vec<String>,
    /// Workflow file name under .fastforge/workflows/ (default: release).
    #[arg(long = "workflow", default_value = "release")]
    pub workflow: String,
    /// Non-interactive mode; accept detected/default values without prompting.
    #[arg(short = 'y', long = "yes", default_value_t = false)]
    pub yes: bool,
    /// Overwrite existing files if they already exist.
    #[arg(long = "force", default_value_t = false)]
    pub force: bool,
    /// Preview files to be generated without writing to disk.
    #[arg(long = "dry-run", default_value_t = false)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOutcome {
    Created,
    Overwritten,
    Skipped,
    DryRun,
}

pub async fn execute(args: &InitArgs) -> Result<()> {
    let root = match &args.dir {
        Some(dir) => dir.clone(),
        None => std::env::current_dir()?,
    };

    let preset_platforms = parse_platforms(&args.platforms)?;
    let preset_targets = normalize_list(&args.targets);
    let preset_publishers = validate_list(&args.publishers, SUPPORTED_PUBLISHERS, "publisher")?;
    let preset_stores = validate_list(&args.stores, SUPPORTED_STORES, "store")?;

    let detected_builders = detect_builders(&root);
    let detected_platforms = detect_platforms(&root);
    let is_rune = detect_rune_project(&root);
    let project_settings = ProjectSettings::load_from(
        &root.join(ProjectSettings::PATH),
        &root.join("pubspec.yaml"),
    )
    .unwrap_or_default()
    .with_rune_config(&root.join("rune.toml"))
    .with_cargo_manifest(&root.join("Cargo.toml"));
    let host_platform = Platform::current();

    let interactive =
        !args.yes && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();

    let plan = if interactive {
        if !detected_builders.is_empty() {
            let builder_labels: Vec<String> = detected_builders
                .iter()
                .map(|b| {
                    if b == "cargo" && is_rune {
                        "cargo (Rune)".to_string()
                    } else {
                        b.clone()
                    }
                })
                .collect();
            println!(
                "Detected project: {} (platforms: {})",
                builder_labels.join(", "),
                if detected_platforms.is_empty() {
                    "none".to_string()
                } else {
                    detected_platforms
                        .iter()
                        .map(|p| p.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            );
        }
        let result = run_interactive(&PromptDefaults {
            detected_platforms,
            host_platform,
            preset_platforms,
            preset_targets,
            preset_publishers,
            preset_stores,
            workflow_name: args.workflow.clone(),
        })?;
        InitPlan {
            project_builders: detected_builders,
            is_rune,
            project_display_name: project_settings.display_name,
            project_app_id: project_settings.app_id,
            project_maintainer: project_settings.maintainer,
            platforms: result.platforms,
            publishers: result.publishers,
            stores: result.stores,
            workflow_name: result.workflow_name,
            output_dir: "dist/".to_string(),
        }
    } else {
        let mut plan = build_non_interactive_plan(
            detected_builders,
            detected_platforms,
            host_platform,
            preset_platforms,
            preset_targets,
            preset_publishers,
            preset_stores,
            args.workflow.clone(),
        )?;
        plan.is_rune = is_rune;
        plan.project_display_name = project_settings.display_name;
        plan.project_app_id = project_settings.app_id;
        plan.project_maintainer = project_settings.maintainer;
        plan
    };

    let files = generate_files(&plan)?;
    let outcomes = apply_files(&root, &files, args.force, args.dry_run)?;

    if args.dry_run {
        for (file, _) in files.iter().zip(&outcomes) {
            println!("=== {} (dry-run) ===", file.relative_path.display());
            print!("{}", file.content);
            if !file.content.ends_with('\n') {
                println!();
            }
        }
        return Ok(());
    }

    for (file, outcome) in files.iter().zip(&outcomes) {
        let label = match outcome {
            WriteOutcome::Created => "created",
            WriteOutcome::Overwritten => "overwritten",
            WriteOutcome::Skipped => "skipped (already exists; pass --force to overwrite)",
            WriteOutcome::DryRun => "dry-run",
        };
        println!("  {}  {}", file.relative_path.display(), label);
    }

    if let Some(wf) = files.last() {
        println!();
        println!("Next steps:");
        println!("  fastforge doctor");
        println!(
            "  fastforge workflow validate {}",
            wf.relative_path.display()
        );
        println!(
            "  fastforge workflow run --file {}",
            wf.relative_path.display()
        );
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_non_interactive_plan(
    project_builders: Vec<String>,
    detected_platforms: Vec<Platform>,
    host_platform: Option<Platform>,
    preset_platforms: Vec<Platform>,
    preset_targets: Vec<String>,
    publishers: Vec<String>,
    stores: Vec<String>,
    workflow_name: String,
) -> Result<InitPlan> {
    let selected_platforms = if !preset_platforms.is_empty() {
        preset_platforms
    } else if !detected_platforms.is_empty() {
        detected_platforms
    } else if let Some(host) = host_platform {
        vec![host]
    } else {
        vec![Platform::Android]
    };

    // Ensure every explicitly requested target belongs to at least one selected platform.
    for target in &preset_targets {
        let matched = selected_platforms
            .iter()
            .any(|p| available_targets_for_platform(*p).contains(&target.as_str()));
        if !matched {
            return Err(anyhow!(
                "Target '{}' is not valid for the selected platform(s): {}",
                target,
                selected_platforms
                    .iter()
                    .map(|p| p.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }

    let mut platforms = Vec::new();
    for platform in selected_platforms {
        let available = available_targets_for_platform(platform);
        let targets: Vec<String> = if !preset_targets.is_empty() {
            let filtered: Vec<String> = preset_targets
                .iter()
                .filter(|t| available.contains(&t.as_str()))
                .cloned()
                .collect();
            if filtered.is_empty() {
                default_targets_for_platform(platform)
                    .iter()
                    .map(|t| (*t).to_string())
                    .collect()
            } else {
                filtered
            }
        } else {
            default_targets_for_platform(platform)
                .iter()
                .map(|t| (*t).to_string())
                .collect()
        };
        platforms.push(PlatformSelection { platform, targets });
    }

    Ok(InitPlan {
        project_builders,
        is_rune: false,
        project_display_name: None,
        project_app_id: None,
        project_maintainer: None,
        platforms,
        publishers,
        stores,
        workflow_name,
        output_dir: "dist/".to_string(),
    })
}

fn apply_files(
    root: &Path,
    files: &[GeneratedFile],
    force: bool,
    dry_run: bool,
) -> Result<Vec<WriteOutcome>> {
    let mut outcomes = Vec::with_capacity(files.len());
    for file in files {
        if dry_run {
            outcomes.push(WriteOutcome::DryRun);
            continue;
        }
        let target_path = root.join(&file.relative_path);
        let existed = target_path.exists();
        if existed && !force {
            outcomes.push(WriteOutcome::Skipped);
            continue;
        }
        if let Some(parent) = target_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create directory {}", parent.display()))?;
        }
        std::fs::write(&target_path, &file.content)
            .with_context(|| format!("Failed to write {}", target_path.display()))?;
        outcomes.push(if existed {
            WriteOutcome::Overwritten
        } else {
            WriteOutcome::Created
        });
    }
    Ok(outcomes)
}

fn parse_platforms(raw: &[String]) -> Result<Vec<Platform>> {
    let mut result = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        let platform = Platform::from_str(trimmed)
            .map_err(|e| anyhow!("Invalid platform '{}': {}", trimmed, e))?;
        if !result.contains(&platform) {
            result.push(platform);
        }
    }
    Ok(result)
}

fn normalize_list(raw: &[String]) -> Vec<String> {
    let mut result = Vec::new();
    for item in raw {
        let normalized = item.trim().to_ascii_lowercase();
        if !normalized.is_empty() && !result.contains(&normalized) {
            result.push(normalized);
        }
    }
    result
}

fn validate_list(raw: &[String], allowed: &[&str], kind: &str) -> Result<Vec<String>> {
    let items = normalize_list(raw);
    for item in &items {
        if !allowed.contains(&item.as_str()) {
            return Err(anyhow!(
                "Unsupported {} '{}'. Supported values: {}",
                kind,
                item,
                allowed.join(", ")
            ));
        }
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use minact_core::WorkflowParser;

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        init: InitArgs,
    }

    #[test]
    fn parses_cli_flags() {
        let parsed = TestCli::parse_from([
            "init",
            "-p",
            "android,macos",
            "-t",
            "apk,dmg",
            "--publisher",
            "github,appstore",
            "--store",
            "appstore,googleplay",
            "--workflow",
            "nightly",
            "-y",
            "--force",
            "--dry-run",
        ]);
        assert_eq!(parsed.init.platforms, vec!["android", "macos"]);
        assert_eq!(parsed.init.targets, vec!["apk", "dmg"]);
        assert_eq!(parsed.init.publishers, vec!["github", "appstore"]);
        assert_eq!(parsed.init.stores, vec!["appstore", "googleplay"]);
        assert_eq!(parsed.init.workflow, "nightly");
        assert!(parsed.init.yes);
        assert!(parsed.init.force);
        assert!(parsed.init.dry_run);
    }

    #[test]
    fn generates_valid_flutter_workflow_and_store_config() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("pubspec.yaml"), "name: demo\n").unwrap();
        std::fs::create_dir(dir.path().join("android")).unwrap();
        std::fs::create_dir(dir.path().join("macos")).unwrap();

        let plan = build_non_interactive_plan(
            detect_builders(dir.path()),
            detect_platforms(dir.path()),
            Some(Platform::MacOS),
            Vec::new(),
            Vec::new(),
            vec!["github".into(), "appstore".into()],
            vec!["appstore".into(), "googleplay".into()],
            "release".into(),
        )
        .unwrap();

        let files = generate_files(&plan).unwrap();
        assert_eq!(files.len(), 2);

        let outcomes = apply_files(dir.path(), &files, false, false).unwrap();
        assert_eq!(outcomes, vec![WriteOutcome::Created, WriteOutcome::Created]);

        // Re-running without --force skips existing files.
        let skipped = apply_files(dir.path(), &files, false, false).unwrap();
        assert_eq!(skipped, vec![WriteOutcome::Skipped, WriteOutcome::Skipped]);

        // Re-running with --force overwrites.
        let overwritten = apply_files(dir.path(), &files, true, false).unwrap();
        assert_eq!(
            overwritten,
            vec![WriteOutcome::Overwritten, WriteOutcome::Overwritten]
        );

        // Generated workflow parses cleanly via minact_core.
        let wf_path = dir.path().join(".fastforge/workflows/release.yml");
        let workflow = WorkflowParser::parse_file(&wf_path).unwrap();
        assert!(workflow.jobs.contains_key("package-android"));
        assert!(workflow.jobs.contains_key("package-macos"));

        // Generated config.yaml parses cleanly via crate::config::Config.
        let cfg =
            crate::config::Config::from_file(&dir.path().join(".fastforge/config.yaml")).unwrap();
        assert!(cfg.stores.appstore.is_some());
        assert!(cfg.stores.googleplay.is_some());
    }

    #[test]
    fn dry_run_does_not_write_files() {
        let dir = tempfile::tempdir().unwrap();
        let plan = build_non_interactive_plan(
            vec!["cargo".into()],
            vec![Platform::Linux],
            Some(Platform::Linux),
            Vec::new(),
            vec!["deb".into()],
            Vec::new(),
            Vec::new(),
            "release".into(),
        )
        .unwrap();

        let files = generate_files(&plan).unwrap();
        let outcomes = apply_files(dir.path(), &files, false, true).unwrap();
        assert_eq!(outcomes, vec![WriteOutcome::DryRun]);
        assert!(!dir.path().join(".fastforge").exists());
    }

    #[test]
    fn rejects_mismatched_target_for_selected_platform() {
        let err = build_non_interactive_plan(
            vec![],
            vec![],
            Some(Platform::MacOS),
            vec![Platform::Android],
            vec!["dmg".into()],
            vec![],
            vec![],
            "release".into(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("not valid"));
    }

    #[test]
    fn scaffolds_rune_project_reusing_metadata_and_non_gtk_deb_control() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            r#"
[package]
name = "rune-notes"
version = "0.1.0"
authors = ["Jane Doe <jane@example.com>"]

[dependencies]
rune = "0.1"
"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("rune.toml"),
            r#"
[bundle]
name = "Rune Notes"
id = "dev.example.rune-notes"
icon = "assets/icon.png"
"#,
        )
        .unwrap();

        let settings = ProjectSettings::default()
            .with_rune_config(&dir.path().join("rune.toml"))
            .with_cargo_manifest(&dir.path().join("Cargo.toml"));

        let mut plan = build_non_interactive_plan(
            detect_builders(dir.path()),
            detect_platforms(dir.path()),
            Some(Platform::MacOS),
            vec![Platform::MacOS, Platform::Linux],
            vec!["dmg".into(), "deb".into()],
            vec!["github".into()],
            vec!["appstore".into()],
            "release".into(),
        )
        .unwrap();
        plan.is_rune = detect_rune_project(dir.path());
        plan.project_display_name = settings.display_name;
        plan.project_app_id = settings.app_id;
        plan.project_maintainer = settings.maintainer;

        assert!(plan.is_rune);
        let files = generate_files(&plan).unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(
            files[0].relative_path,
            PathBuf::from(".fastforge/config.yaml")
        );
        assert_eq!(
            files[1].relative_path,
            PathBuf::from(".fastforge/packaging/linux/deb/control")
        );
        assert_eq!(
            files[2].relative_path,
            PathBuf::from(".fastforge/workflows/release.yml")
        );

        // Store config reuses rune.toml display_name and app_id without clobbering rune.toml.
        assert!(files[0].content.contains("name: Rune Notes"));
        assert!(
            files[0]
                .content
                .contains("bundle_id: dev.example.rune-notes")
        );
        assert!(files[0].content.contains("platform: MAC_OS"));
        assert!(!files[0].content.contains("\nproject:"));

        // Linux deb control avoids requiring libgtk-3-0.
        assert!(!files[1].content.contains("libgtk-3-0"));
        assert!(files[1].content.contains("${shlibs:Depends}"));
        assert!(files[1].content.contains("libxkbcommon0"));
        assert!(files[1].content.contains("Maintainer: ${APP_MAINTAINER}"));

        // Workflow is valid and remains the last file.
        WorkflowParser::parse_yaml(&files[2].content, Some(files[2].relative_path.clone()))
            .unwrap();
    }
}
