use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use fastforge_core::host::{
    DEFAULT_DOCKER_BINARY, DEFAULT_REMOTE_WORKSPACE, HostsConfig, parse_ssh_destination,
};
use fastforge_core::model::Platform;
use minact_core::actions::ActionContext;
use minact_core::workflow::{JobContainer, Workflow};
use minact_core::{
    CancellationToken, CommandStream, Config as MinactConfig, LogEvent, LogLevel, OutputSink,
    Reporter, RunnerSpec, StepRequest, WorkDir, WorkflowError,
};
use serde_json::{Map, Value};

use crate::cli::commands::host::host_entry_to_runner_spec;
use crate::config::{Config as FastforgeConfig, RunnerMapping};

/// Default bidirectional excludes added for SSH runners that did not specify
/// an explicit `exclude:` list.
///
/// Intentionally omits `dist` and `.minact/artifacts` so built artifacts are
/// pulled back to the local host by `minact_core`'s `SshExecutor::sync_back`.
/// (`.minact/_work` is always excluded by `minact_core` itself.)
pub const DEFAULT_SSH_EXCLUDES: &[&str] = &[".git", "target", "build"];

/// Resolved runner configuration passed to `minact_core::Engine` plus
/// human-readable route labels for progress and summary display.
#[derive(Debug, Clone, Default)]
pub struct ResolvedRunners {
    pub minact_config: MinactConfig,
    /// Human-readable target label per `runs-on` key, e.g. `ssh:win-box (ci@10.0.0.2)`,
    /// `docker:ubuntu:24.04`, or `local`.
    pub display_labels: HashMap<String, String>,
}

impl ResolvedRunners {
    /// Formats the resolved target for a job's `runs-on` / `container` spec.
    pub fn describe_job_target(
        &self,
        runs_on: Option<&str>,
        container: Option<&JobContainer>,
    ) -> String {
        if let Some(c) = container {
            return format!("docker:{}", c.image);
        }
        if let Some(label) = runs_on {
            if let Some(display) = self.display_labels.get(label) {
                return display.clone();
            }
            if let Some(spec) = self.minact_config.resolve(Some(label)) {
                return format_runner_spec(spec, None);
            }
        }
        "local".to_string()
    }

    /// Resolves the concrete [`RunnerSpec`] for a job step at runtime
    /// (evaluating `${{ ... }}` expressions on `runs-on` / `container.image`).
    pub fn resolve_runtime_spec(
        &self,
        runs_on: Option<&str>,
        container: Option<&JobContainer>,
        ctx: &minact_core::Context,
    ) -> Result<RunnerSpec, WorkflowError> {
        if let Some(c) = container {
            let image = minact_core::expr::evaluate_string(&c.image, ctx)?;
            let mut run_args = Vec::new();
            for port in &c.ports {
                run_args.push("-p".to_string());
                run_args.push(port.clone());
            }
            for vol in &c.volumes {
                run_args.push("-v".to_string());
                run_args.push(vol.clone());
            }
            if let Some(opts) = &c.options {
                run_args.extend(opts.split_whitespace().map(str::to_string));
            }
            return Ok(RunnerSpec::Docker {
                image,
                user: None,
                pull: false,
                run_args,
                binary: "docker".to_string(),
            });
        }

        let evaluated = match runs_on {
            Some(raw) => Some(minact_core::expr::evaluate_string(raw, ctx)?),
            None => None,
        };
        Ok(self
            .minact_config
            .resolve(evaluated.as_deref())
            .cloned()
            .unwrap_or(RunnerSpec::Local))
    }
}

/// Builds [`ResolvedRunners`] by merging, from lowest to highest precedence:
///
/// 1. `~/.fastforge/hosts.yaml` + `<workspace>/.fastforge/hosts.yaml` (or explicit `hosts_file`)
/// 2. `<workspace>/.minact/config.{yml,yaml}` (`runners:` compatibility)
/// 3. `<workspace>/.fastforge/config.{yaml,yml}` (`runners:` host refs or inline specs)
/// 4. CLI `--runner <LABEL=HOST>` overrides
pub fn build_resolved_runners(
    workspace: &Path,
    hosts_file: Option<&Path>,
    cli_overrides: &[(String, String)],
    local_platform: Option<Platform>,
) -> Result<ResolvedRunners> {
    let hosts = match hosts_file {
        Some(path) => HostsConfig::load(path)?,
        None => HostsConfig::load_merged(Some(workspace))?,
    };

    let mut runners: HashMap<String, RunnerSpec> = HashMap::new();
    let mut display_labels: HashMap<String, String> = HashMap::new();

    // 1a. Register every host by its exact name.
    for (name, entry) in &hosts.hosts {
        let spec = runner_spec_with_defaults(host_entry_to_runner_spec(entry));
        let display = format_runner_spec(&spec, Some(name));
        runners.insert(name.clone(), spec);
        display_labels.insert(name.clone(), display);
    }

    // 1b. Register every explicit label on every host (without overriding an exact host name).
    for (name, entry) in &hosts.hosts {
        let spec = runner_spec_with_defaults(host_entry_to_runner_spec(entry));
        let display = format_runner_spec(&spec, Some(name));
        for label in &entry.labels {
            if !runners.contains_key(label) {
                runners.insert(label.clone(), spec.clone());
                display_labels.insert(label.clone(), display.clone());
            }
        }
    }

    // 1c. Bind standard GitHub runner labels (`macos-latest`, `windows-latest`, `ubuntu-latest`)
    //     for non-local platforms when a matching host exists and no explicit label claimed it.
    for (platform, std_label) in [
        (Platform::MacOS, "macos-latest"),
        (Platform::Windows, "windows-latest"),
        (Platform::Linux, "ubuntu-latest"),
    ] {
        if local_platform == Some(platform) || runners.contains_key(std_label) {
            continue;
        }
        if let Some((name, entry)) = hosts
            .hosts
            .iter()
            .find(|(_, entry)| entry.platform == Some(platform))
        {
            let spec = runner_spec_with_defaults(host_entry_to_runner_spec(entry));
            let display = format_runner_spec(&spec, Some(name));
            runners.insert(std_label.to_string(), spec);
            display_labels.insert(std_label.to_string(), display);
        }
    }

    // 2. Load `.minact/config.{yml,yaml}` if present.
    if let Some((_, minact_cfg)) = minact_core::Config::discover(workspace)
        .map_err(|e| anyhow!("failed to load .minact/config.yml: {e}"))?
    {
        for (label, spec) in minact_cfg.runners {
            let spec = runner_spec_with_defaults(spec);
            let display = format_runner_spec(&spec, None);
            runners.insert(label.clone(), spec);
            display_labels.insert(label, display);
        }
    }

    // 3. Load `.fastforge/config.{yaml,yml}` `runners:` section.
    let ff_config = FastforgeConfig::load_in(workspace)?;
    for (label, mapping) in ff_config.runners {
        let (spec, host_alias) = resolve_runner_mapping(&mapping, &hosts)?;
        let spec = runner_spec_with_defaults(spec);
        let display = format_runner_spec(&spec, host_alias.as_deref());
        runners.insert(label.clone(), spec);
        display_labels.insert(label, display);
    }

    // 4. Apply CLI `--runner LABEL=HOST` overrides.
    for (label, target) in cli_overrides {
        let (spec, host_alias) =
            resolve_runner_mapping(&RunnerMapping::HostRef(target.clone()), &hosts)?;
        let spec = runner_spec_with_defaults(spec);
        let display = format_runner_spec(&spec, host_alias.as_deref());
        runners.insert(label.clone(), spec);
        display_labels.insert(label.clone(), display);
    }

    Ok(ResolvedRunners {
        minact_config: MinactConfig { runners },
        display_labels,
    })
}

fn resolve_runner_mapping(
    mapping: &RunnerMapping,
    hosts: &HostsConfig,
) -> Result<(RunnerSpec, Option<String>)> {
    match mapping {
        RunnerMapping::Spec(spec) => Ok((spec.clone(), None)),
        RunnerMapping::HostRef(target) => {
            let trimmed = target.trim();
            if trimmed.eq_ignore_ascii_case("local") {
                return Ok((RunnerSpec::Local, None));
            }
            if let Some((resolved_name, entry)) = hosts.resolve(trimmed) {
                return Ok((
                    host_entry_to_runner_spec(entry),
                    Some(resolved_name.to_string()),
                ));
            }
            Err(anyhow!(
                "runner reference `{trimmed}` was not found in hosts.yaml (register it with `fastforge host add {trimmed} ...`)"
            ))
        }
    }
}

/// Resolved single host target for ad-hoc CLI commands (`fastforge package --host`,
/// `fastforge build --host`).
#[derive(Debug, Clone)]
pub struct ResolvedCliHost {
    pub spec: RunnerSpec,
    pub display: String,
    pub platform: Option<Platform>,
}

/// Resolves `--host <TARGET>` for `fastforge package --host` and `fastforge build --host`.
///
/// Accepts:
/// - `local`
/// - a registered host name or runner label in `~/.fastforge/hosts.yaml` / `.fastforge/hosts.yaml`
/// - inline `docker://<image>`
/// - inline `ssh://[user@]host[:port]` or `[user@]host[:port]` (containing `@` or `ssh://`)
pub fn resolve_cli_host_spec(
    target: &str,
    workspace: &Path,
    hosts_file: Option<&Path>,
    default_excludes: &[&str],
) -> Result<ResolvedCliHost> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("--host must not be empty"));
    }
    if trimmed.eq_ignore_ascii_case("local") {
        return Ok(ResolvedCliHost {
            spec: RunnerSpec::Local,
            display: "local".to_string(),
            platform: Platform::current(),
        });
    }

    // 1. Check registered hosts (`hosts.yaml`) by exact name or runner label first.
    let hosts = match hosts_file {
        Some(path) => HostsConfig::load(path)?,
        None => HostsConfig::load_merged(Some(workspace))?,
    };
    if let Some((resolved_name, entry)) = hosts.resolve(trimmed) {
        let spec = apply_ssh_excludes(host_entry_to_runner_spec(entry), default_excludes);
        let display = format_runner_spec(&spec, Some(resolved_name));
        let platform = entry
            .platform
            .or_else(|| matches!(spec, RunnerSpec::Docker { .. }).then_some(Platform::Linux));
        return Ok(ResolvedCliHost {
            spec,
            display,
            platform,
        });
    }

    // 2. Inline Docker shorthand `docker://<image>`.
    if let Some(image) = trimmed.strip_prefix("docker://") {
        let image = image.trim();
        if image.is_empty() {
            return Err(anyhow!("invalid docker host `{trimmed}`: image is empty"));
        }
        let spec = RunnerSpec::Docker {
            image: image.to_string(),
            user: None,
            pull: false,
            run_args: Vec::new(),
            binary: DEFAULT_DOCKER_BINARY.to_string(),
        };
        let display = format_runner_spec(&spec, None);
        return Ok(ResolvedCliHost {
            spec,
            display,
            platform: Some(Platform::Linux),
        });
    }

    // 3. Inline SSH shorthand `ssh://...` or `user@host[:port]`.
    if trimmed.starts_with("ssh://") || trimmed.contains('@') {
        let (user, host, port) = parse_ssh_destination(trimmed)?;
        let spec = apply_ssh_excludes(
            RunnerSpec::Ssh {
                host,
                user,
                port,
                identity_file: None,
                remote_workspace: DEFAULT_REMOTE_WORKSPACE.to_string(),
                sync: true,
                ssh_args: Vec::new(),
                shell: None,
                exclude: Vec::new(),
            },
            default_excludes,
        );
        let display = format_runner_spec(&spec, None);
        return Ok(ResolvedCliHost {
            spec,
            display,
            platform: None,
        });
    }

    Err(anyhow!(
        "host `{trimmed}` was not found in hosts.yaml (register it with `fastforge host add {trimmed} ...`, or pass `ssh://user@host` / `docker://image`)"
    ))
}

/// Computes default SSH sync excludes while ensuring `output_dir` (if under
/// the workspace) is never excluded so built artifacts sync back cleanly.
pub fn default_excludes_for_output(output_dir: Option<&str>) -> Vec<&'static str> {
    let first_component = output_dir.and_then(|raw| {
        Path::new(raw).components().find_map(|c| match c {
            std::path::Component::Normal(seg) => seg.to_str(),
            _ => None,
        })
    });
    DEFAULT_SSH_EXCLUDES
        .iter()
        .copied()
        .filter(|pat| !first_component.is_some_and(|seg| seg.eq_ignore_ascii_case(pat)))
        .collect()
}

fn apply_ssh_excludes(spec: RunnerSpec, default_excludes: &[&str]) -> RunnerSpec {
    match spec {
        RunnerSpec::Ssh {
            host,
            user,
            port,
            identity_file,
            remote_workspace,
            sync,
            ssh_args,
            shell,
            mut exclude,
        } => {
            if exclude.is_empty() {
                exclude = default_excludes.iter().map(|s| (*s).to_string()).collect();
            }
            RunnerSpec::Ssh {
                host,
                user,
                port,
                identity_file,
                remote_workspace,
                sync,
                ssh_args,
                shell,
                exclude,
            }
        }
        other => other,
    }
}

/// Executes an ad-hoc `fastforge` CLI invocation (`package` or `build`) on a
/// remote SSH or Docker host, streaming live output and pulling produced
/// artifacts back into `workspace`.
pub async fn run_remote_cli_command(
    host: &ResolvedCliHost,
    workspace: &Path,
    argv: Vec<String>,
    env: HashMap<String, String>,
    output_dir_to_track: Option<&Path>,
) -> Result<Vec<PathBuf>> {
    let before = output_dir_to_track.map(snapshot_files);

    let work = WorkDir::for_workspace(workspace);
    let job_temp = work
        .job_temp("remote-cli")
        .map_err(|e| anyhow!("failed to create remote scratch directory: {e}"))?;
    let temp_dir = job_temp.path().to_path_buf();

    let executor = host.spec.build(workspace, &temp_dir, &[]).map_err(|e| {
        anyhow!(
            "failed to initialize remote executor for {}: {e}",
            host.display
        )
    })?;
    let sink = StdioOutputSink;

    executor
        .prepare(&sink)
        .await
        .map_err(|e| anyhow!("failed to prepare remote host {}: {e}", host.display))?;

    let request = StepRequest {
        step_name: format!("remote {}", argv.join(" ")),
        script: String::new(),
        shell: "sh".to_string(),
        working_directory: workspace.to_path_buf(),
        env,
        extra_paths: Vec::new(),
        node: None,
        runner_temp: temp_dir,
        command: Some(argv),
    };

    let outcome = executor
        .run_step(request, &sink, &CancellationToken::new())
        .await;
    let sync_result = executor.sync_back(&sink).await;
    executor.cleanup(&sink).await;
    drop(job_temp);

    let outcome =
        outcome.map_err(|e| anyhow!("remote execution failed on {}: {e}", host.display))?;
    sync_result.map_err(|e| anyhow!("failed to sync artifacts back from {}: {e}", host.display))?;

    if !outcome.success {
        return Err(anyhow!(
            "remote command failed on {} ({})",
            host.display,
            outcome.status
        ));
    }

    let produced = match (output_dir_to_track, before) {
        (Some(dir), Some(before_map)) => {
            let after = snapshot_files(dir);
            diff_produced_artifacts(&before_map, &after)
        }
        _ => Vec::new(),
    };

    Ok(produced)
}

struct StdioOutputSink;

#[async_trait]
impl OutputSink for StdioOutputSink {
    async fn line(&self, stream: CommandStream, line: String) {
        match stream {
            CommandStream::Stdout => println!("{line}"),
            CommandStream::Stderr => eprintln!("{line}"),
        }
    }

    async fn note(&self, level: LogLevel, message: String) {
        match level {
            LogLevel::Info => eprintln!("[remote] {message}"),
            LogLevel::Warn => eprintln!("[remote warn] {message}"),
            LogLevel::Error => eprintln!("[remote error] {message}"),
        }
    }
}

/// Ensures SSH runners have sensible default sync excludes (`.git`, `target`,
/// `build`) when none were configured, while never excluding `dist/`.
pub fn runner_spec_with_defaults(spec: RunnerSpec) -> RunnerSpec {
    apply_ssh_excludes(spec, DEFAULT_SSH_EXCLUDES)
}

/// Formats a [`RunnerSpec`] concisely as `local`, `docker:<image>`, or
/// `ssh:<alias>` / `ssh:<user>@<host>`.
pub fn format_runner_spec(spec: &RunnerSpec, alias: Option<&str>) -> String {
    match spec {
        RunnerSpec::Local => "local".to_string(),
        RunnerSpec::Docker { image, .. } => match alias {
            Some(name) => format!("docker:{name} ({image})"),
            None => format!("docker:{image}"),
        },
        RunnerSpec::Ssh { host, user, .. } => {
            let addr = match user.as_deref().filter(|u| !u.is_empty()) {
                Some(u) => format!("{u}@{host}"),
                None => host.clone(),
            };
            match alias {
                Some(name) if name != host => format!("ssh:{name} ({addr})"),
                _ => format!("ssh:{addr}"),
            }
        }
    }
}

/// Precomputes static display targets per job ID from a parsed workflow.
pub fn initial_job_targets(
    workflow: &Workflow,
    resolved: &ResolvedRunners,
) -> HashMap<String, String> {
    workflow
        .jobs
        .iter()
        .map(|(job_id, job)| {
            let target =
                resolved.describe_job_target(job.runs_on.as_deref(), job.container.as_ref());
            (job_id.clone(), target)
        })
        .collect()
}

/// Builds the `fastforge package` command argv executed on a remote SSH or
/// Docker runner for `fastforgedev/actions/package`.
pub fn build_remote_package_args(
    inputs: &HashMap<String, String>,
) -> Result<Vec<String>, WorkflowError> {
    let platform = &inputs["platform"];
    let target = &inputs["target"];
    let output = inputs.get("output").map(String::as_str).unwrap_or("dist/");

    let mut args = vec![
        "fastforge".to_string(),
        "--no-version-check".to_string(),
        "package".to_string(),
        "--platform".to_string(),
        platform.clone(),
        "--targets".to_string(),
        target.clone(),
        "--output".to_string(),
        output.to_string(),
    ];

    if let Some(name) = inputs.get("artifact-name").filter(|s| !s.is_empty()) {
        args.push("--artifact-name".to_string());
        args.push(name.clone());
    }
    if let Some(channel) = inputs.get("channel").filter(|s| !s.is_empty()) {
        args.push("--channel".to_string());
        args.push(channel.clone());
    }
    if inputs.get("skip-clean").is_some_and(|v| v == "true") {
        args.push("--skip-clean".to_string());
    }
    if inputs.get("notarize").is_some_and(|v| v == "true") {
        args.push("--notarize".to_string());
    }
    if let Some(pre) = inputs.get("hook-pre").filter(|s| !s.is_empty()) {
        args.push("--hook-pre".to_string());
        args.push(pre.clone());
    }
    if let Some(post) = inputs.get("hook-post").filter(|s| !s.is_empty()) {
        args.push("--hook-post".to_string());
        args.push(post.clone());
    }

    if let Some(input_dir) = inputs.get("input-dir").filter(|s| !s.is_empty()) {
        let req = |key: &str| {
            inputs
                .get(key)
                .filter(|s| !s.is_empty())
                .cloned()
                .ok_or_else(|| {
                    WorkflowError::Other(format!(
                        "fastforgedev/actions/package with input-dir requires '{key}'"
                    ))
                })
        };
        args.push("--input-dir".to_string());
        args.push(input_dir.clone());
        args.push("--app-name".to_string());
        args.push(req("app-name")?);
        args.push("--app-binary".to_string());
        args.push(req("app-binary")?);
        args.push("--app-version".to_string());
        args.push(req("app-version")?);
    }

    let mut build_args = Map::new();
    if let Some(args_json) = inputs.get("build-args").filter(|s| !s.trim().is_empty()) {
        build_args = serde_json::from_str(args_json)
            .map_err(|e| WorkflowError::Other(format!("Invalid build-args JSON: {e}")))?;
    }
    if let Some(bt) = inputs.get("build-target").filter(|s| !s.is_empty()) {
        build_args.insert("target".to_string(), Value::String(bt.clone()));
    }

    let mut extra_flutter_flags = Vec::new();
    for (key, value) in &build_args {
        match key.as_str() {
            "target" => push_opt_str(&mut args, "--build-target", value),
            "flavor" => push_opt_str(&mut args, "--build-flavor", value),
            "target-platform" => push_opt_str(&mut args, "--build-target-platform", value),
            "export-options-plist" => {
                push_opt_str(&mut args, "--build-export-options-plist", value)
            }
            "build-name" => push_opt_str(&mut args, "--build-name", value),
            "build-number" => push_opt_str(&mut args, "--build-number", value),
            "dart-define" => match value {
                Value::Object(map) => {
                    for (k, v) in map {
                        args.push("--build-dart-define".to_string());
                        args.push(format!("{k}={}", value_to_scalar(v)));
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        args.push("--build-dart-define".to_string());
                        args.push(value_to_scalar(item));
                    }
                }
                other => {
                    args.push("--build-dart-define".to_string());
                    args.push(value_to_scalar(other));
                }
            },
            "build-setting" | "settings" => match value {
                Value::Object(map) => {
                    for (k, v) in map {
                        args.push("--build-setting".to_string());
                        args.push(format!("{k}={}", value_to_scalar(v)));
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        args.push("--build-setting".to_string());
                        args.push(value_to_scalar(item));
                    }
                }
                other => {
                    args.push("--build-setting".to_string());
                    args.push(value_to_scalar(other));
                }
            },
            other => match value {
                Value::Bool(true) => extra_flutter_flags.push(other.to_string()),
                Value::String(s) if !s.is_empty() => {
                    extra_flutter_flags.push(format!("{other}={s}"))
                }
                _ => {}
            },
        }
    }

    if !extra_flutter_flags.is_empty() {
        args.push("--flutter-build-args".to_string());
        args.push(extra_flutter_flags.join(","));
    }

    Ok(args)
}

fn push_opt_str(args: &mut Vec<String>, flag: &str, value: &Value) {
    let s = value_to_scalar(value);
    if !s.is_empty() {
        args.push(flag.to_string());
        args.push(s);
    }
}

fn value_to_scalar(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Runs `fastforge package` inside a remote SSH or Docker runner, pulls the
/// produced artifacts back into the local workspace, and returns their paths.
pub async fn run_remote_package(
    spec: &RunnerSpec,
    ctx: &ActionContext,
    reporter: Arc<dyn Reporter>,
) -> Result<Vec<PathBuf>, WorkflowError> {
    let argv = build_remote_package_args(&ctx.inputs)?;
    let working_dir = ctx
        .working_directory
        .clone()
        .unwrap_or_else(|| ctx.workspace.clone());
    let output_rel = ctx
        .inputs
        .get("output")
        .map(String::as_str)
        .unwrap_or("dist/");
    let output_dir = if Path::new(output_rel).is_absolute() {
        PathBuf::from(output_rel)
    } else {
        working_dir.join(output_rel)
    };

    let before = snapshot_files(&output_dir);

    fs::create_dir_all(&ctx.temp_dir).map_err(WorkflowError::IoError)?;
    let executor = spec.build(&ctx.workspace, &ctx.temp_dir, &[])?;
    let sink = ReporterOutputSink { reporter };

    executor.prepare(&sink).await?;

    let mut step_env = ctx.env.clone();
    if ctx.inputs.get("notarize").is_some_and(|v| v == "true") {
        step_env.insert(
            fastforge_engine::packager::NOTARIZE_ENV.to_string(),
            "true".to_string(),
        );
    }

    let request = StepRequest {
        step_name: "fastforgedev/actions/package".to_string(),
        script: String::new(),
        shell: "sh".to_string(),
        working_directory: working_dir,
        env: step_env,
        extra_paths: Vec::new(),
        node: None,
        runner_temp: ctx.temp_dir.clone(),
        command: Some(argv),
    };

    let outcome = executor
        .run_step(request, &sink, &CancellationToken::new())
        .await;
    let sync_result = executor.sync_back(&sink).await;
    executor.cleanup(&sink).await;

    let outcome = outcome?;
    sync_result?;

    if !outcome.success {
        return Err(WorkflowError::Other(format!(
            "Remote fastforge package failed on {} ({})",
            spec.describe(),
            outcome.status
        )));
    }

    let after = snapshot_files(&output_dir);
    Ok(diff_produced_artifacts(&before, &after))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileFingerprint {
    len: u64,
    modified: Option<SystemTime>,
}

fn snapshot_files(root: &Path) -> BTreeMap<PathBuf, FileFingerprint> {
    let mut map = BTreeMap::new();
    if !root.exists() {
        return map;
    }
    collect_files_recursive(root, &mut map);
    map
}

fn collect_files_recursive(dir: &Path, out: &mut BTreeMap<PathBuf, FileFingerprint>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursive(&path, out);
        } else if path.is_file()
            && let Ok(meta) = entry.metadata()
        {
            out.insert(
                path,
                FileFingerprint {
                    len: meta.len(),
                    modified: meta.modified().ok(),
                },
            );
        }
    }
}

/// Returns files newly created or modified (by size or mtime, tolerating
/// host/remote clock skew), falling back to all files in `after` if unchanged.
fn diff_produced_artifacts(
    before: &BTreeMap<PathBuf, FileFingerprint>,
    after: &BTreeMap<PathBuf, FileFingerprint>,
) -> Vec<PathBuf> {
    let mut changed: Vec<PathBuf> = after
        .iter()
        .filter(|(path, fp)| before.get(*path) != Some(*fp))
        .map(|(path, _)| path.clone())
        .collect();
    if changed.is_empty() {
        changed = after.keys().cloned().collect();
    }
    changed
}

struct ReporterOutputSink {
    reporter: Arc<dyn Reporter>,
}

#[async_trait]
impl OutputSink for ReporterOutputSink {
    async fn line(&self, stream: CommandStream, line: String) {
        self.reporter
            .emit(LogEvent::CommandOutput { stream, line })
            .await;
    }

    async fn note(&self, level: LogLevel, message: String) {
        self.reporter
            .emit(LogEvent::Message { level, message })
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastforge_core::host::{HostEntry, HostTransport};

    #[test]
    fn merges_hosts_config_project_config_and_cli_overrides_with_default_excludes() {
        let temp = tempfile::tempdir().unwrap();
        let hosts_path = temp.path().join("hosts.yaml");

        let mut hosts = HostsConfig::default();
        hosts
            .upsert(
                "win-box".to_string(),
                HostEntry {
                    transport: HostTransport::Ssh {
                        host: "10.0.0.20".to_string(),
                        user: Some("ci".to_string()),
                        port: Some(22),
                        identity_file: None,
                        remote_workspace: "C:/work".to_string(),
                        sync: true,
                        ssh_args: vec![],
                        shell: None,
                        exclude: vec![],
                    },
                    platform: Some(Platform::Windows),
                    labels: vec![],
                    description: None,
                },
                false,
            )
            .unwrap();
        hosts
            .upsert(
                "linux-ci".to_string(),
                HostEntry {
                    transport: HostTransport::Docker {
                        image: "ubuntu:24.04".to_string(),
                        user: None,
                        pull: false,
                        run_args: vec![],
                        binary: "docker".to_string(),
                    },
                    platform: Some(Platform::Linux),
                    labels: vec!["ubuntu-latest".to_string()],
                    description: None,
                },
                false,
            )
            .unwrap();
        hosts.save(&hosts_path).unwrap();

        // Project .fastforge/config.yaml overrides a label with HostRef and adds custom label.
        fs::create_dir_all(temp.path().join(".fastforge")).unwrap();
        fs::write(
            temp.path().join(".fastforge/config.yaml"),
            "runners:\n  custom-win: win-box\n  macos-latest:\n    type: local\n",
        )
        .unwrap();

        // Simulate running on macOS so `windows-latest` auto-binds to `win-box`.
        let resolved = build_resolved_runners(
            temp.path(),
            Some(&hosts_path),
            &[("override-linux".to_string(), "linux-ci".to_string())],
            Some(Platform::MacOS),
        )
        .unwrap();

        // Standard label auto-bound from platform + default SSH excludes applied (without excluding `dist`).
        match resolved.minact_config.resolve(Some("windows-latest")) {
            Some(RunnerSpec::Ssh { host, exclude, .. }) => {
                assert_eq!(host, "10.0.0.20");
                assert!(exclude.contains(&".git".to_string()));
                assert!(exclude.contains(&"target".to_string()));
                assert!(exclude.contains(&"build".to_string()));
                assert!(!exclude.contains(&"dist".to_string()));
            }
            other => panic!("expected SSH runner for windows-latest, got {other:?}"),
        }

        // Explicit label from hosts.yaml
        assert!(matches!(
            resolved.minact_config.resolve(Some("ubuntu-latest")),
            Some(RunnerSpec::Docker { image, .. }) if image == "ubuntu:24.04"
        ));
        // HostRef in .fastforge/config.yaml
        assert!(matches!(
            resolved.minact_config.resolve(Some("custom-win")),
            Some(RunnerSpec::Ssh { host, .. }) if host == "10.0.0.20"
        ));
        // Inline `local` in .fastforge/config.yaml
        assert!(matches!(
            resolved.minact_config.resolve(Some("macos-latest")),
            Some(RunnerSpec::Local)
        ));
        // CLI `--runner` override
        assert!(matches!(
            resolved.minact_config.resolve(Some("override-linux")),
            Some(RunnerSpec::Docker { image, .. }) if image == "ubuntu:24.04"
        ));

        assert_eq!(
            resolved.describe_job_target(Some("windows-latest"), None),
            "ssh:win-box (ci@10.0.0.20)"
        );
        assert_eq!(
            resolved.describe_job_target(Some("ubuntu-latest"), None),
            "docker:linux-ci (ubuntu:24.04)"
        );
        assert_eq!(
            resolved.describe_job_target(Some("macos-latest"), None),
            "local"
        );
    }

    #[test]
    fn builds_remote_package_argv_and_diffs_artifacts_across_clock_skew() {
        let mut inputs = HashMap::new();
        inputs.insert("platform".to_string(), "windows".to_string());
        inputs.insert("target".to_string(), "exe".to_string());
        inputs.insert("output".to_string(), "dist/".to_string());
        inputs.insert("skip-clean".to_string(), "true".to_string());
        inputs.insert(
            "build-args".to_string(),
            r#"{"flavor":"prod","build-name":"1.2.3","dart-define":{"ENV":"prod"},"obfuscate":true}"#
                .to_string(),
        );

        let argv = build_remote_package_args(&inputs).unwrap();
        assert_eq!(argv[0], "fastforge");
        assert!(argv.windows(2).any(|w| w == ["--platform", "windows"]));
        assert!(argv.windows(2).any(|w| w == ["--targets", "exe"]));
        assert!(argv.contains(&"--skip-clean".to_string()));
        assert!(argv.windows(2).any(|w| w == ["--build-flavor", "prod"]));
        assert!(argv.windows(2).any(|w| w == ["--build-name", "1.2.3"]));
        assert!(
            argv.windows(2)
                .any(|w| w == ["--build-dart-define", "ENV=prod"])
        );
        assert!(
            argv.windows(2)
                .any(|w| w == ["--flutter-build-args", "obfuscate"])
        );

        // Diff detects newly added or size-changed files regardless of clock direction.
        let temp = tempfile::tempdir().unwrap();
        let dist = temp.path().join("dist");
        fs::create_dir_all(&dist).unwrap();
        let old = dist.join("old.exe");
        fs::write(&old, b"old").unwrap();
        let before = snapshot_files(&dist);

        let fresh = dist.join("app-1.2.3-windows-setup.exe");
        fs::write(&fresh, b"new-installer-bytes").unwrap();
        let after = snapshot_files(&dist);

        let produced = diff_produced_artifacts(&before, &after);
        assert_eq!(produced, vec![fresh]);
    }

    #[test]
    fn resolves_cli_host_specs_from_registry_inline_shorthands_and_output_excludes() {
        let temp = tempfile::tempdir().unwrap();
        let hosts_path = temp.path().join("hosts.yaml");
        let mut hosts = HostsConfig::default();
        hosts
            .upsert(
                "win-box".to_string(),
                HostEntry {
                    transport: HostTransport::Ssh {
                        host: "win.internal".to_string(),
                        user: Some("builder".to_string()),
                        port: Some(22),
                        identity_file: None,
                        remote_workspace: "C:/work".to_string(),
                        sync: true,
                        ssh_args: vec![],
                        shell: None,
                        exclude: vec![],
                    },
                    platform: Some(Platform::Windows),
                    labels: vec!["windows-latest".to_string()],
                    description: None,
                },
                false,
            )
            .unwrap();
        hosts.save(&hosts_path).unwrap();

        // `local` shorthand
        let local = resolve_cli_host_spec(
            "local",
            temp.path(),
            Some(&hosts_path),
            DEFAULT_SSH_EXCLUDES,
        )
        .unwrap();
        assert!(local.spec.is_local());

        // Registered label with custom output under `build/out` must drop `build` from excludes
        let excludes = default_excludes_for_output(Some("build/out"));
        assert!(!excludes.contains(&"build"));
        assert!(excludes.contains(&".git"));
        let win =
            resolve_cli_host_spec("windows-latest", temp.path(), Some(&hosts_path), &excludes)
                .unwrap();
        match win.spec {
            RunnerSpec::Ssh { host, exclude, .. } => {
                assert_eq!(host, "win.internal");
                assert!(!exclude.contains(&"build".to_string()));
                assert!(exclude.contains(&".git".to_string()));
            }
            other => panic!("expected SSH runner, got {other:?}"),
        }

        // Inline docker:// and ssh:// shorthands
        let docker = resolve_cli_host_spec(
            "docker://ubuntu:24.04",
            temp.path(),
            Some(&hosts_path),
            DEFAULT_SSH_EXCLUDES,
        )
        .unwrap();
        assert!(matches!(docker.spec, RunnerSpec::Docker { image, .. } if image == "ubuntu:24.04"));

        let adhoc_ssh = resolve_cli_host_spec(
            "ci@192.168.1.50:2222",
            temp.path(),
            Some(&hosts_path),
            DEFAULT_SSH_EXCLUDES,
        )
        .unwrap();
        assert!(matches!(
            adhoc_ssh.spec,
            RunnerSpec::Ssh { host, user: Some(u), port: Some(2222), .. }
            if host == "192.168.1.50" && u == "ci"
        ));

        // Unknown bare name fails with actionable message
        assert!(
            resolve_cli_host_spec(
                "unknown-box",
                temp.path(),
                Some(&hosts_path),
                DEFAULT_SSH_EXCLUDES
            )
            .is_err()
        );
    }
}
