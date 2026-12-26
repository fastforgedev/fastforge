use anyhow::{Result, anyhow};
use clap::Args;
use fastforge_engine::builder::{FlutterAppBuilder, Platform};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::str::FromStr;

#[derive(Args)]
pub struct BuildArgs {
    /// Target platform (auto-detected from the target and project layout
    /// when omitted).
    #[arg(short, long = "platform")]
    pub platform: Option<String>,
    #[arg(short, long = "target")]
    pub target: Option<String>,
    #[arg(long = "clean", default_value_t = false)]
    pub clean: bool,
    #[arg(long = "flutter-build-args")]
    pub flutter_build_args: Option<String>,
    #[arg(long = "build-target")]
    pub build_target: Option<String>,
    #[arg(long = "build-flavor")]
    pub build_flavor: Option<String>,
    #[arg(long = "build-target-platform")]
    pub build_target_platform: Option<String>,
    #[arg(long = "build-export-options-plist")]
    pub build_export_options_plist: Option<String>,
    #[arg(long = "build-export-method")]
    pub build_export_method: Option<String>,
    #[arg(long = "build-dart-define")]
    pub build_dart_define: Vec<String>,
    #[arg(long = "build-obfuscate", default_value_t = false)]
    pub build_obfuscate: bool,
    #[arg(long = "build-split-debug-info")]
    pub build_split_debug_info: Option<String>,
    #[arg(long = "build-tree-shake-icons", default_value_t = false)]
    pub build_tree_shake_icons: bool,
    #[arg(long = "build-profile", default_value_t = false)]
    pub build_profile: bool,
    /// Execute the build on a remote host (registered host name/label from
    /// `~/.fastforge/hosts.yaml`, `ssh://user@host[:port]`, `docker://<image>`, or `local`)
    /// and sync outputs back.
    #[arg(long = "host", value_name = "HOST")]
    pub host: Option<String>,
    /// Path to a custom `hosts.yaml` file used to resolve `--host`.
    #[arg(long = "hosts", value_name = "PATH")]
    pub hosts: Option<PathBuf>,
}

impl BuildArgs {
    /// Builds the remote `fastforge build ...` argv (omitting `--host`/`--hosts`).
    pub fn to_remote_argv(&self, resolved_platform: Option<&Platform>) -> Vec<String> {
        let mut argv = vec![
            "fastforge".to_string(),
            "--no-version-check".to_string(),
            "build".to_string(),
        ];
        if let Some(platform) = resolved_platform {
            argv.push("--platform".to_string());
            argv.push(platform.as_str().to_string());
        }
        if let Some(target) = &self.target {
            argv.push("--target".to_string());
            argv.push(target.clone());
        }
        if self.clean {
            argv.push("--clean".to_string());
        }
        if let Some(args) = &self.flutter_build_args {
            argv.push("--flutter-build-args".to_string());
            argv.push(args.clone());
        }
        if let Some(t) = &self.build_target {
            argv.push("--build-target".to_string());
            argv.push(t.clone());
        }
        if let Some(f) = &self.build_flavor {
            argv.push("--build-flavor".to_string());
            argv.push(f.clone());
        }
        if let Some(tp) = &self.build_target_platform {
            argv.push("--build-target-platform".to_string());
            argv.push(tp.clone());
        }
        if let Some(plist) = &self.build_export_options_plist {
            argv.push("--build-export-options-plist".to_string());
            argv.push(plist.clone());
        }
        if let Some(method) = &self.build_export_method {
            argv.push("--build-export-method".to_string());
            argv.push(method.clone());
        }
        for define in &self.build_dart_define {
            argv.push("--build-dart-define".to_string());
            argv.push(define.clone());
        }
        if self.build_obfuscate {
            argv.push("--build-obfuscate".to_string());
        }
        if let Some(split) = &self.build_split_debug_info {
            argv.push("--build-split-debug-info".to_string());
            argv.push(split.clone());
        }
        if self.build_tree_shake_icons {
            argv.push("--build-tree-shake-icons".to_string());
        }
        if self.build_profile {
            argv.push("--build-profile".to_string());
        }
        argv
    }
}

pub async fn execute(args: &BuildArgs) -> Result<()> {
    log::info!("Executing build command");
    if let Some(host_ref) = args.host.as_deref() {
        let workspace = std::env::current_dir()?;
        // Preserve `build/` during sync-back so Flutter build outputs return to the host.
        let excludes = super::workflow_runners::default_excludes_for_output(Some("build"));
        let resolved_host = super::workflow_runners::resolve_cli_host_spec(
            host_ref,
            &workspace,
            args.hosts.as_deref(),
            &excludes,
        )?;
        if !resolved_host.spec.is_local() {
            let remote_platform: Option<Platform> = match args.platform.as_deref() {
                Some(platform_str) => Some(
                    Platform::from_str(platform_str)
                        .map_err(|e| anyhow!("Invalid platform '{}': {}", platform_str, e))?,
                ),
                None => {
                    let targets: Vec<&str> = args.target.as_deref().into_iter().collect();
                    super::platform_infer::infer_platform_in(
                        &targets,
                        &workspace,
                        resolved_host.platform,
                    )
                    .ok()
                }
            };
            let options = crate::config::DistributeOptions::load()?;
            let remote_env = options.variables.clone().unwrap_or_default();
            let argv = args.to_remote_argv(remote_platform.as_ref());
            let build_dir = workspace.join("build");
            super::workflow_runners::run_remote_cli_command(
                &resolved_host,
                &workspace,
                argv,
                remote_env,
                Some(&build_dir),
            )
            .await?;
            return Ok(());
        }
    }

    let platform: Platform = match args.platform.as_deref() {
        Some(platform_str) => Platform::from_str(platform_str)
            .map_err(|e| anyhow!("Invalid platform '{}': {}", platform_str, e))?,
        None => {
            let targets: Vec<&str> = args.target.as_deref().into_iter().collect();
            super::platform_infer::infer_platform(&targets)?
        }
    };

    let mut build_arguments = generate_build_args(args);
    merge_flutter_build_args(&mut build_arguments, args.flutter_build_args.as_deref())?;

    let env: HashMap<String, String> =
        crate::utils::global_variables(&crate::config::DistributeOptions::load()?);
    let builder = FlutterAppBuilder::default();
    if args.clean {
        builder.clean(Some(&env)).map_err(|e| anyhow!("{}", e))?;
    }

    let result = builder
        .build(
            &platform,
            args.target.as_deref(),
            build_arguments,
            Some(env),
        )
        .map_err(|e| anyhow!("{}", e))?;

    println!(
        "{}",
        serde_json::to_string_pretty(&result.to_json_compatible())?
    );
    Ok(())
}

fn generate_build_args(args: &BuildArgs) -> Map<String, Value> {
    let mut build_arguments = Map::<String, Value>::new();

    if let Some(value) = &args.build_target {
        build_arguments.insert("target".to_string(), Value::String(value.clone()));
    }
    if let Some(value) = &args.build_flavor {
        build_arguments.insert("flavor".to_string(), Value::String(value.clone()));
    }
    if let Some(value) = &args.build_target_platform {
        build_arguments.insert("target-platform".to_string(), Value::String(value.clone()));
    }
    if let Some(value) = &args.build_export_options_plist {
        build_arguments.insert(
            "export-options-plist".to_string(),
            Value::String(value.clone()),
        );
    }
    if let Some(value) = &args.build_export_method {
        build_arguments.insert("export-method".to_string(), Value::String(value.clone()));
    }
    if args.build_obfuscate {
        build_arguments.insert("obfuscate".to_string(), Value::Bool(true));
    }
    if let Some(value) = &args.build_split_debug_info {
        build_arguments.insert("split-debug-info".to_string(), Value::String(value.clone()));
    }
    if args.build_tree_shake_icons {
        build_arguments.insert("tree-shake-icons".to_string(), Value::Bool(true));
    }
    if args.build_profile {
        build_arguments.insert("profile".to_string(), Value::Bool(true));
    }
    if !args.build_dart_define.is_empty() {
        let mut map = Map::<String, Value>::new();
        for item in &args.build_dart_define {
            if let Some((k, v)) = item.split_once('=') {
                map.insert(k.to_string(), Value::String(v.to_string()));
            }
        }
        if !map.is_empty() {
            build_arguments.insert("dart-define".to_string(), Value::Object(map));
        }
    }

    build_arguments
}

fn merge_flutter_build_args(
    build_arguments: &mut Map<String, Value>,
    flutter_build_args: Option<&str>,
) -> Result<()> {
    for arg in flutter_build_args.unwrap_or_default().split(',') {
        let trimmed = arg.trim();
        if trimmed.is_empty() {
            continue;
        }
        let pieces: Vec<&str> = trimmed.split('=').collect();
        match pieces.len() {
            1 => {
                build_arguments.insert(pieces[0].to_string(), Value::Bool(true));
            }
            2 => {
                build_arguments.insert(pieces[0].to_string(), Value::String(pieces[1].to_string()));
            }
            _ => {
                return Err(anyhow!("Invalid --flutter-build-args item: {}", trimmed));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        args: BuildArgs,
    }

    #[test]
    fn build_remote_argv_strips_host_flags_and_preserves_build_options() {
        let parsed = TestCli::try_parse_from([
            "build",
            "--platform",
            "windows",
            "--target",
            "exe",
            "--clean",
            "--build-flavor",
            "prod",
            "--build-dart-define",
            "ENV=prod",
            "--build-obfuscate",
            "--host",
            "win-box",
            "--hosts",
            "custom-hosts.yaml",
        ])
        .unwrap();

        let argv = parsed.args.to_remote_argv(Some(&Platform::Windows));
        assert_eq!(argv[0], "fastforge");
        assert!(argv.windows(2).any(|w| w == ["--platform", "windows"]));
        assert!(argv.windows(2).any(|w| w == ["--target", "exe"]));
        assert!(argv.contains(&"--clean".to_string()));
        assert!(argv.windows(2).any(|w| w == ["--build-flavor", "prod"]));
        assert!(
            argv.windows(2)
                .any(|w| w == ["--build-dart-define", "ENV=prod"])
        );
        assert!(argv.contains(&"--build-obfuscate".to_string()));
        assert!(!argv.contains(&"--host".to_string()));
        assert!(!argv.contains(&"--hosts".to_string()));
    }
}
