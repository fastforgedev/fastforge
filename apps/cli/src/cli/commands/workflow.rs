use std::collections::HashMap;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use clap::{Args, Subcommand};
use minact_core::actions::{Action, ActionContext, ActionOutput};
use minact_core::{
    ActionRegistry, CommandStream, Engine, EngineResult, LogEvent, LogLevel, Reporter, SearchPath,
    StepConclusion, WorkflowError, WorkflowParser,
};
use serde_json::{Map, Value};
use tokio::sync::Mutex;

use super::workflow_secrets::{
    FastforgeSigningAction, FastforgeStoreReleaseAction, SecretMasker, WorkflowSecrets,
    inject_secrets_into_workflow, merge_action_env,
};

#[derive(Args)]
pub struct WorkflowArgs {
    #[command(subcommand)]
    pub command: WorkflowCommands,
}

#[derive(Subcommand)]
pub enum WorkflowCommands {
    /// Run a workflow
    Run {
        /// Path to a specific workflow file
        #[arg(short, long)]
        file: Option<PathBuf>,

        /// Event name to simulate (default: workflow_dispatch)
        #[arg(short, long, default_value = "workflow_dispatch")]
        event: String,

        /// Working directory (default: current directory)
        #[arg(short, long)]
        workspace: Option<PathBuf>,

        /// Input parameters (key=value)
        #[arg(short, long, value_parser = parse_key_val)]
        input: Vec<KeyVal>,

        /// Load secrets from a `.env` / `.secrets` file for `${{ secrets.* }}` (repeatable)
        #[arg(long = "secret-file", value_name = "PATH")]
        secret_file: Vec<PathBuf>,

        /// Inject a secret for `${{ secrets.* }}` (`KEY=VALUE`, or `KEY` to read from current env; repeatable)
        #[arg(short = 's', long = "secret", value_name = "KEY[=VALUE]")]
        secret: Vec<String>,
    },

    /// List available workflows
    List {
        /// Project directory to search
        #[arg(short, long)]
        dir: Option<PathBuf>,

        /// Show detailed info
        #[arg(short, long)]
        verbose: bool,
    },

    /// Validate a workflow file
    Validate {
        /// Path to workflow file
        file: PathBuf,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct KeyVal {
    key: String,
    value: String,
}

fn parse_key_val(s: &str) -> Result<KeyVal, String> {
    let pos = s
        .find('=')
        .ok_or_else(|| format!("Invalid KEY=value format: {}", s))?;
    Ok(KeyVal {
        key: s[..pos].to_string(),
        value: s[pos + 1..].to_string(),
    })
}

/// Where fastforge looks for workflow files.
///
/// minact only searches its own `.minact/workflows/` and `.github/workflows/`
/// by default, so fastforge's own directory has to be passed in explicitly.
fn search_paths() -> Vec<SearchPath> {
    let mut paths = vec![SearchPath::dir(".fastforge/workflows")];
    paths.extend(WorkflowParser::default_search_paths());
    paths
}

pub async fn execute(args: &WorkflowArgs) -> anyhow::Result<()> {
    match &args.command {
        WorkflowCommands::Run {
            file,
            event,
            workspace,
            input,
            secret_file,
            secret,
        } => cmd_run(file, event, workspace, input, secret_file, secret).await,
        WorkflowCommands::List { dir, verbose } => cmd_list(dir, *verbose),
        WorkflowCommands::Validate { file } => cmd_validate(file),
    }
}

async fn cmd_run(
    file: &Option<PathBuf>,
    event: &str,
    workspace: &Option<PathBuf>,
    input: &[KeyVal],
    secret_files: &[PathBuf],
    secret_specs: &[String],
) -> anyhow::Result<()> {
    let workspace = workspace
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let inputs: HashMap<String, String> = input
        .iter()
        .map(|kv| (kv.key.clone(), kv.value.clone()))
        .collect();

    // Load workflow secrets (`--secret-file` first, then `--secret` overrides)
    let mut secrets = WorkflowSecrets::new();
    for path in secret_files {
        let resolved = if path.is_absolute() {
            path.clone()
        } else {
            workspace.join(path)
        };
        secrets.load_file(&resolved)?;
    }
    for spec in secret_specs {
        secrets.load_cli_spec(spec)?;
    }

    // Load workflow
    let mut workflow = if let Some(file_path) = file {
        log::info!("Loading workflow from: {}", file_path.display());
        WorkflowParser::parse_file(file_path)?
    } else {
        // Discover workflows in workspace
        let search_paths = search_paths();
        let workflows = WorkflowParser::discover_workflows_in(&workspace, &search_paths)?;
        match workflows.len() {
            0 => {
                anyhow::bail!(
                    "No workflow files found in {}\n\
                     Looked in: {}",
                    workspace.display(),
                    WorkflowParser::search_path_summary(&search_paths)
                );
            }
            1 => workflows.into_iter().next().unwrap(),
            n => {
                log::warn!("Found {} workflows. Use --file to specify one.\n", n);
                for (i, wf) in workflows.iter().enumerate() {
                    let source = wf
                        .file_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "unknown".to_string());
                    log::warn!("  {}. {} ({})", i + 1, wf.name, source);
                }
                anyhow::bail!("Please specify a workflow file with --file");
            }
        }
    };

    // Inject `${{ secrets.* }}` expressions and register automatic log masking
    inject_secrets_into_workflow(&mut workflow, &secrets);
    let masker = SecretMasker::from_secrets(&secrets);

    // Create engine with fastforge-specific built-in actions
    let reporter: Arc<dyn Reporter> = Arc::new(PrettyReporter::with_masker(masker));
    let mut engine =
        Engine::with_actions_and_reporter(workspace.clone(), ActionRegistry::new(), reporter);
    engine.register_action(Box::new(FastforgeSetupAction));
    engine.register_action(Box::new(FastforgeSigningAction));
    engine.register_action(Box::new(FastforgePackageAction));
    engine.register_action(Box::new(FastforgePublishAction));
    engine.register_action(Box::new(FastforgeStoreReleaseAction));
    let result = engine.run_workflow(&workflow, event, inputs).await?;

    print_pretty_summary(&result);

    if !result.success {
        std::process::exit(1);
    }

    Ok(())
}

fn sorted_job_results(result: &EngineResult) -> Vec<(&String, &minact_core::engine::JobResult)> {
    let mut jobs: Vec<_> = result.job_results.iter().collect();
    jobs.sort_by_key(|(job_id, _)| *job_id);
    jobs
}

fn print_pretty_summary(result: &EngineResult) {
    println!();
    println!("{}", paint("Summary", Color::Bold));

    for (job_id, job_result) in sorted_job_results(result) {
        let status = match job_result.conclusion {
            StepConclusion::Success => paint("✓", Color::Green),
            StepConclusion::Failure => paint("✗", Color::Red),
            StepConclusion::Cancelled => paint("◯", Color::Yellow),
            StepConclusion::Skipped => paint("−", Color::Yellow),
        };
        println!("  {} {:<12} {}", status, job_id, job_result.job_name);
    }
}

#[derive(Default)]
struct PrettyReporter {
    state: Mutex<PrettyState>,
}

impl PrettyReporter {
    fn with_masker(masker: SecretMasker) -> Self {
        Self {
            state: Mutex::new(PrettyState {
                current_job: String::new(),
                masker,
            }),
        }
    }
}

#[derive(Default)]
struct PrettyState {
    current_job: String,
    masker: SecretMasker,
}

#[async_trait]
impl Reporter for PrettyReporter {
    async fn emit(&self, event: LogEvent) {
        let mut state = self.state.lock().await;
        match event {
            LogEvent::WorkflowStarted {
                workflow_name,
                event_name,
            } => {
                println!(
                    "{} {} {}",
                    paint("●", Color::Cyan),
                    paint(&workflow_name, Color::Bold),
                    paint(&format!("· {}", event_name), Color::Dim)
                );
            }
            LogEvent::ExecutionPlan { layers } => {
                let plan = layers
                    .iter()
                    .map(|layer| layer.join(", "))
                    .collect::<Vec<_>>()
                    .join(" → ");
                println!("  {} {}", paint("plan", Color::Dim), plan);
            }
            LogEvent::JobStarted { job_id, job_name } => {
                state.current_job = job_id;
                println!();
                println!(
                    "{} {} {}",
                    paint("◆", Color::Blue),
                    paint(&state.current_job, Color::Bold),
                    paint(&job_name, Color::Dim)
                );
            }
            LogEvent::JobSkipped {
                job_id, condition, ..
            } => {
                println!(
                    "  {} {} {}",
                    paint("−", Color::Yellow),
                    paint(&job_id, Color::Bold),
                    paint(&format!("skipped {}", condition), Color::Dim)
                );
            }
            LogEvent::JobCancelled { job_id, reason, .. } => {
                println!(
                    "  {} {} {}",
                    paint("◯", Color::Yellow),
                    paint(&job_id, Color::Bold),
                    paint(&format!("cancelled {}", reason), Color::Dim)
                );
            }
            LogEvent::JobFinished { success, .. } => {
                if success {
                    println!(
                        "  {} {}",
                        paint("✓", Color::Green),
                        paint("job done", Color::Dim)
                    );
                } else {
                    println!(
                        "  {} {}",
                        paint("✗", Color::Red),
                        paint("job failed", Color::Red)
                    );
                }
            }
            LogEvent::StepStarted { step_name, .. } => {
                println!(
                    "  {} {}",
                    paint("›", Color::Magenta),
                    paint(&step_name, Color::Bold)
                );
            }
            LogEvent::StepSkipped { condition, .. } => {
                println!("    {} skipped {}", paint("−", Color::Yellow), condition);
            }
            LogEvent::ActionStarted { uses } => {
                println!("    {} {}", paint("uses", Color::Dim), uses);
            }
            LogEvent::ActionInput { name, value } => {
                let masked = state.masker.mask(&value);
                println!("    {} {}={}", paint("with", Color::Dim), name, masked);
            }
            LogEvent::ActionFinished { success, .. } => {
                if success {
                    println!(
                        "    {} {}",
                        paint("✓", Color::Green),
                        paint("done", Color::Dim)
                    );
                } else {
                    println!(
                        "    {} {}",
                        paint("✗", Color::Red),
                        paint("failed", Color::Red)
                    );
                }
            }
            LogEvent::ActionError { message } => {
                let masked = state.masker.mask(&message);
                println!("    {} {}", paint("error", Color::Red), masked);
            }
            LogEvent::CommandStarted { command, shell, .. } => {
                let masked_cmd = state.masker.mask(&command);
                let mut lines = masked_cmd.lines();
                if let Some(first_line) = lines.next() {
                    let shell = if shell == "bash" {
                        String::new()
                    } else {
                        format!(" [{}]", shell)
                    };
                    println!("    {}{} {}", paint("$", Color::Green), shell, first_line);
                }
                for line in lines {
                    println!("      {}", line);
                }
            }
            LogEvent::CommandOutput { stream, line } => {
                if let Some(secret) = line.trim().strip_prefix("::add-mask::") {
                    state.masker.add_secret(secret);
                    return;
                }
                let masked = state.masker.mask(&line);
                let pipe = match stream {
                    CommandStream::Stdout => paint("│", Color::Dim),
                    CommandStream::Stderr => paint("│", Color::Yellow),
                };
                println!("    {} {}", pipe, masked);
            }
            LogEvent::CommandFinished { success, status } => {
                if success {
                    println!(
                        "    {} {}",
                        paint("✓", Color::Green),
                        paint(&short_status(&status), Color::Dim)
                    );
                } else {
                    println!(
                        "    {} {}",
                        paint("✗", Color::Red),
                        paint(&short_status(&status), Color::Red)
                    );
                }
            }
            LogEvent::Message { level, message } => {
                let masked = state.masker.mask(&message);
                let label = match level {
                    LogLevel::Info => paint("info", Color::Dim),
                    LogLevel::Warn => paint("warn", Color::Yellow),
                    LogLevel::Error => paint("error", Color::Red),
                };
                println!("    {} {}", label, masked);
            }
        }
    }
}

enum Color {
    Bold,
    Dim,
    Green,
    Yellow,
    Red,
    Blue,
    Cyan,
    Magenta,
}

fn paint(text: &str, color: Color) -> String {
    if !std::io::stdout().is_terminal() {
        return text.to_string();
    }

    let code = match color {
        Color::Bold => "1",
        Color::Dim => "2",
        Color::Green => "32",
        Color::Yellow => "33",
        Color::Red => "31",
        Color::Blue => "34",
        Color::Cyan => "36",
        Color::Magenta => "35",
    };
    format!("\x1b[{}m{}\x1b[0m", code, text)
}

fn short_status(status: &str) -> String {
    status
        .strip_prefix("exit status: ")
        .map(|code| format!("exit {}", code))
        .unwrap_or_else(|| status.to_string())
}

fn cmd_list(dir: &Option<PathBuf>, verbose: bool) -> anyhow::Result<()> {
    let dir = dir
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let search_paths = search_paths();
    let workflows = WorkflowParser::discover_workflows_in(&dir, &search_paths)?;

    if workflows.is_empty() {
        println!("No workflows found in {}", dir.display());
        println!(
            "Looked in: {}",
            WorkflowParser::search_path_summary(&search_paths)
        );
        return Ok(());
    }

    println!("Workflows in {}:", dir.display());
    println!();

    for workflow in &workflows {
        let source = workflow
            .file_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "unknown".to_string());

        if verbose {
            println!("  ┌─ {}", workflow.name);
            println!("  ├─ File: {}", source);
            println!("  ├─ Jobs: {}", workflow.jobs.len());
            println!("  ├─ Events:");
            if workflow.on.push.is_some() {
                println!("  │    • push");
            }
            if workflow.on.pull_request.is_some() {
                println!("  │    • pull_request");
            }
            if workflow.on.release.is_some() {
                println!("  │    • release");
            }
            if workflow.on.workflow_dispatch.is_some() {
                println!("  │    • workflow_dispatch");
            }
            if workflow.on.schedule.is_some() {
                println!("  │    • schedule");
            }
            println!("  └─ Jobs:");
            for (job_id, job) in &workflow.jobs {
                println!("       • {} ({})", job.name, job_id);
            }
            println!();
        } else {
            println!("  • {} ({})", workflow.name, source);
        }
    }

    Ok(())
}

fn cmd_validate(file: &std::path::Path) -> anyhow::Result<()> {
    if !file.exists() {
        anyhow::bail!("File not found: {}", file.display());
    }

    match WorkflowParser::parse_file(file) {
        Ok(workflow) => {
            println!("✓ Valid workflow: {}", workflow.name);
            println!("  Jobs: {}", workflow.jobs.len());
            for (job_id, job) in &workflow.jobs {
                println!(
                    "    • {} ({}) — {} step(s)",
                    job.name,
                    job_id,
                    job.steps.len()
                );
            }
            Ok(())
        }
        Err(e) => {
            println!("✗ Invalid workflow: {}", e);
            std::process::exit(1);
        }
    }
}

/// Restores the original working directory when dropped.
struct WorkingDirectoryGuard(Option<std::path::PathBuf>);

impl Drop for WorkingDirectoryGuard {
    fn drop(&mut self) {
        if let Some(prev) = &self.0 {
            std::env::set_current_dir(prev).ok();
        }
    }
}

// ---------------------------------------------------------------------------
// Built-in action: fastforgedev/actions/setup
// ---------------------------------------------------------------------------

struct FastforgeSetupAction;

#[async_trait]
impl Action for FastforgeSetupAction {
    fn id(&self) -> &'static str {
        "fastforgedev/actions/setup"
    }

    fn validate(&self, _ctx: &ActionContext) -> Result<(), WorkflowError> {
        Ok(())
    }

    async fn run(&self, ctx: &ActionContext) -> Result<ActionOutput, WorkflowError> {
        let version = env!("FASTFORGE_BUILD_VERSION").to_string();
        let install_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string()))
            .unwrap_or_default();

        tracing::info!(
            "[fastforgedev/actions/setup] Using local fastforge {} ({})",
            version,
            install_dir
        );

        let want_cxb = ctx
            .inputs
            .get("crossxcodebuild")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
            || ctx
                .inputs
                .get("crossxcodebuild-version")
                .is_some_and(|v| !v.trim().is_empty());

        let mut cxb_version = String::new();
        if want_cxb {
            let requested_tag = ctx
                .inputs
                .get("crossxcodebuild-version")
                .and_then(|raw| fastforge_engine::builder::normalize_crossxcodebuild_tag(raw));

            let mut env = ctx.env.clone();
            if let Some(token) = ctx
                .inputs
                .get("token")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                env.entry("GITHUB_TOKEN".to_string())
                    .or_insert_with(|| token.to_string());
            }

            let bin_path = fastforge_engine::builder::ensure_crossxcodebuild_downloaded(
                requested_tag.as_deref(),
                Some(&env),
            )
            .map_err(|e| WorkflowError::Other(format!("CrossXcodeBuild setup failed: {e}")))?;

            if let Ok(output) = std::process::Command::new(&bin_path)
                .arg("-version")
                .output()
                && output.status.success()
            {
                cxb_version = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_string();
            }

            tracing::info!(
                "[fastforgedev/actions/setup] CrossXcodeBuild ready at '{}'{}",
                bin_path.display(),
                if cxb_version.is_empty() {
                    String::new()
                } else {
                    format!(" ({cxb_version})")
                }
            );
        }

        Ok(ActionOutput {
            success: true,
            conclusion: StepConclusion::Success,
            outputs: HashMap::from([
                ("version".to_string(), version),
                ("path".to_string(), install_dir),
                ("crossxcodebuild-version".to_string(), cxb_version),
            ]),
            artifacts: vec![],
        })
    }
}

// ---------------------------------------------------------------------------
// Built-in action: fastforgedev/actions/package
// ---------------------------------------------------------------------------

struct FastforgePackageAction;

#[async_trait]
impl Action for FastforgePackageAction {
    fn id(&self) -> &'static str {
        "fastforgedev/actions/package"
    }

    fn validate(&self, ctx: &ActionContext) -> Result<(), WorkflowError> {
        if !ctx.inputs.contains_key("platform") {
            return Err(WorkflowError::Other(
                "fastforgedev/actions/package requires 'platform' input".to_string(),
            ));
        }
        if !ctx.inputs.contains_key("target") {
            return Err(WorkflowError::Other(
                "fastforgedev/actions/package requires 'target' input".to_string(),
            ));
        }
        Ok(())
    }

    async fn run(&self, ctx: &ActionContext) -> Result<ActionOutput, WorkflowError> {
        // Change to the working directory if specified (restored on drop)
        let _wd_guard = if let Some(ref wd) = ctx.working_directory {
            let prev = std::env::current_dir().ok();
            std::env::set_current_dir(wd).map_err(|e| {
                WorkflowError::Other(format!("Failed to chdir to {}: {}", wd.display(), e))
            })?;
            Some(WorkingDirectoryGuard(prev))
        } else {
            None
        };

        let platform = &ctx.inputs["platform"];
        let target = &ctx.inputs["target"];
        let output = ctx
            .inputs
            .get("output")
            .cloned()
            .unwrap_or_else(|| "dist/".to_string());
        let artifact_name = ctx.inputs.get("artifact-name").cloned();
        let skip_clean = ctx
            .inputs
            .get("skip-clean")
            .map(|s| s == "true")
            .unwrap_or(false);
        let build_target = ctx.inputs.get("build-target").cloned();

        // Parse additional build-args from JSON string (if provided)
        let mut build_args = Map::new();
        if let Some(args_json) = ctx.inputs.get("build-args") {
            let parsed: Map<String, Value> = serde_json::from_str(args_json)
                .map_err(|e| WorkflowError::Other(format!("Invalid build-args JSON: {}", e)))?;
            build_args = parsed;
        }
        if let Some(bt) = &build_target {
            build_args.insert("target".to_string(), Value::String(bt.clone()));
        }

        // Resolve hooks from inputs
        let hooks: Option<HashMap<String, serde_yaml::Value>> = {
            let mut map = HashMap::new();
            if let Some(cmd) = ctx.inputs.get("hook-pre") {
                map.insert("pre".to_string(), serde_yaml::Value::String(cmd.clone()));
            }
            if let Some(cmd) = ctx.inputs.get("hook-post") {
                map.insert("post".to_string(), serde_yaml::Value::String(cmd.clone()));
            }
            if map.is_empty() { None } else { Some(map) }
        };

        tracing::info!(
            "[fastforgedev/actions/package] Packaging platform={} target={}...",
            platform,
            target
        );

        let mut environment: HashMap<String, String> = merge_action_env(ctx);
        if ctx
            .inputs
            .get("notarize")
            .is_some_and(|value| value == "true")
        {
            environment.insert(
                fastforge_engine::packager::NOTARIZE_ENV.to_string(),
                "true".to_string(),
            );
        }

        // Auto-detect project type: Flutter, Cargo/Rust, or native
        // Xcode/Gradle/.NET.
        let is_native = !super::package::is_flutter_project();

        let artifacts = if let Some(input_dir) = ctx.inputs.get("input-dir") {
            let input = |key: &str| {
                ctx.inputs.get(key).map(String::as_str).ok_or_else(|| {
                    WorkflowError::Other(format!(
                        "fastforgedev/actions/package with input-dir requires '{key}'"
                    ))
                })
            };
            super::package::package_prebuilt_directory(
                std::path::Path::new(input_dir),
                input("app-name")?,
                input("app-binary")?,
                input("app-version")?,
                platform,
                std::slice::from_ref(target),
                &output,
                artifact_name,
                ctx.inputs.get("channel").cloned(),
                environment,
                hooks.as_ref(),
            )
            .map_err(|e| WorkflowError::Other(format!("Package failed: {e}")))?
        } else if is_native {
            super::package::package_native_artifact(
                platform,
                target,
                build_args,
                environment,
                &output,
                artifact_name,
                hooks.as_ref(),
            )
            .map_err(|e| WorkflowError::Other(format!("Package failed: {}", e)))?
        } else {
            super::package::package_flutter_artifact(
                platform,
                target,
                build_args,
                environment,
                &output,
                artifact_name,
                ctx.inputs.get("channel").cloned(),
                !skip_clean,
                hooks.as_ref(),
            )
            .map_err(|e| WorkflowError::Other(format!("Package failed: {}", e)))?
        };

        let artifact_paths: Vec<String> = artifacts
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();

        tracing::info!(
            "[fastforgedev/actions/package] Package completed: {} artifact(s)",
            artifacts.len()
        );

        Ok(ActionOutput {
            success: true,
            conclusion: StepConclusion::Success,
            outputs: HashMap::from([
                ("artifact-count".to_string(), artifacts.len().to_string()),
                ("artifact-paths".to_string(), artifact_paths.join(",")),
            ]),
            artifacts: artifacts
                .into_iter()
                .map(|p| minact_core::Artifact {
                    name: p
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                    path: p,
                })
                .collect(),
        })
    }
}

// ---------------------------------------------------------------------------
// Built-in action: fastforgedev/actions/publish
// ---------------------------------------------------------------------------

struct FastforgePublishAction;

#[async_trait]
impl Action for FastforgePublishAction {
    fn id(&self) -> &'static str {
        "fastforgedev/actions/publish"
    }

    fn validate(&self, ctx: &ActionContext) -> Result<(), WorkflowError> {
        if !ctx.inputs.contains_key("path") {
            return Err(WorkflowError::Other(
                "fastforgedev/actions/publish requires 'path' input".to_string(),
            ));
        }
        if !ctx.inputs.contains_key("target") {
            return Err(WorkflowError::Other(
                "fastforgedev/actions/publish requires 'target' input (e.g. s3, qiniu, oss, fir, firebase, github, appstore)"
                    .to_string(),
            ));
        }
        Ok(())
    }

    async fn run(&self, ctx: &ActionContext) -> Result<ActionOutput, WorkflowError> {
        // Change to the working directory if specified (restored on drop)
        let _wd_guard = if let Some(ref wd) = ctx.working_directory {
            let prev = std::env::current_dir().ok();
            std::env::set_current_dir(wd).map_err(|e| {
                WorkflowError::Other(format!("Failed to chdir to {}: {}", wd.display(), e))
            })?;
            Some(WorkingDirectoryGuard(prev))
        } else {
            None
        };

        let artifact_path = &ctx.inputs["path"];
        let target = &ctx.inputs["target"];

        // Parse publish-args from JSON string (if provided)
        let publish_arguments: HashMap<String, String> = if let Some(args_json) =
            ctx.inputs.get("publish-args")
        {
            serde_json::from_str(args_json)
                .map_err(|e| WorkflowError::Other(format!("Invalid publish-args JSON: {}", e)))?
        } else {
            // Fall back to treating all extra inputs as publish arguments
            let mut args = HashMap::new();
            for (key, value) in &ctx.inputs {
                if key != "path" && key != "target" && key != "publish-args" {
                    args.insert(key.clone(), value.clone());
                }
            }
            args
        };

        tracing::info!(
            "[fastforgedev/actions/publish] Publishing '{}' to target '{}'...",
            artifact_path,
            target
        );

        let environment = merge_action_env(ctx);
        let message = super::publish::publish_artifact_with_env(
            artifact_path,
            target,
            publish_arguments,
            environment,
        )
        .map_err(|e| WorkflowError::Other(format!("Publish failed: {}", e)))?;

        tracing::info!(
            "[fastforgedev/actions/publish] Publish completed: {}",
            message
        );

        Ok(ActionOutput {
            success: true,
            conclusion: StepConclusion::Success,
            outputs: HashMap::from([("message".to_string(), message)]),
            artifacts: vec![],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use minact_core::actions::registry_name;

    #[test]
    fn builtin_action_ids_match_github_actions_names() {
        let mut registry = ActionRegistry::new();
        registry.register(Box::new(FastforgeSetupAction));
        registry.register(Box::new(FastforgeSigningAction));
        registry.register(Box::new(FastforgePackageAction));
        registry.register(Box::new(FastforgePublishAction));
        registry.register(Box::new(FastforgeStoreReleaseAction));

        for uses in [
            "fastforgedev/actions/setup",
            "fastforgedev/actions/setup@main",
            "fastforgedev/actions/signing",
            "fastforgedev/actions/signing@main",
            "fastforgedev/actions/package",
            "fastforgedev/actions/package@main",
            "fastforgedev/actions/publish",
            "fastforgedev/actions/publish@v1",
            "fastforgedev/actions/store-release",
            "fastforgedev/actions/store-release@main",
        ] {
            assert!(
                registry.has_action(registry_name(uses)),
                "expected built-in action for `{uses}`"
            );
        }

        assert!(!registry.has_action(registry_name("fastforge/package")));
        assert!(!registry.has_action(registry_name("fastforge/publish")));
    }

    #[tokio::test]
    async fn end_to_end_workflow_injects_secrets_runs_signing_and_masks_logs() {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_path_buf();
        std::fs::create_dir_all(workspace.join("android")).unwrap();

        let fake_jks = b"\xfe\xed\xfe\xedworkflow-secret-jks";
        let ks_b64 = STANDARD.encode(fake_jks);
        let secret_pass = "SuperSecret#Pass=2026!";

        let secrets_file = workspace.join(".secrets");
        std::fs::write(
            &secrets_file,
            format!(
                "ANDROID_KEYSTORE_BASE64={ks_b64}\n\
                 ANDROID_STORE_PASSWORD=\"{secret_pass}\"\n\
                 ANDROID_KEY_ALIAS=upload\n"
            ),
        )
        .unwrap();

        let wf_yaml = r#"
name: Signing with secrets
on: workflow_dispatch
jobs:
  release:
    if: ${{ secrets.ANDROID_STORE_PASSWORD != '' }}
    env:
      ANDROID_STORE_PASSWORD: ${{ secrets.ANDROID_STORE_PASSWORD }}
    steps:
      - name: Configure Android signing
        id: sign
        uses: fastforgedev/actions/signing@main
        with:
          platform: android
          keystore-base64: ${{ secrets.ANDROID_KEYSTORE_BASE64 }}
          key-alias: ${{ secrets.ANDROID_KEY_ALIAS }}
      - name: Cleanup Android signing
        uses: fastforgedev/actions/signing@main
        with:
          platform: android
          action: clean
"#;

        let mut workflow = WorkflowParser::parse_yaml(wf_yaml, None).unwrap();
        let mut secrets = WorkflowSecrets::new();
        secrets.load_file(&secrets_file).unwrap();
        inject_secrets_into_workflow(&mut workflow, &secrets);

        // Capture all reporter events to verify masking.
        struct CapturingReporter {
            masker: SecretMasker,
            lines: Mutex<Vec<String>>,
        }
        #[async_trait]
        impl Reporter for CapturingReporter {
            async fn emit(&self, event: LogEvent) {
                let mut lines = self.lines.lock().await;
                match event {
                    LogEvent::ActionInput { name, value } => {
                        lines.push(format!("{name}={}", self.masker.mask(&value)));
                    }
                    LogEvent::CommandOutput { line, .. } => {
                        lines.push(self.masker.mask(&line));
                    }
                    LogEvent::ActionError { message } => {
                        lines.push(self.masker.mask(&message));
                    }
                    _ => {}
                }
            }
        }

        let capturing = Arc::new(CapturingReporter {
            masker: SecretMasker::from_secrets(&secrets),
            lines: Mutex::new(Vec::new()),
        });
        let mut engine = Engine::with_actions_and_reporter(
            workspace.clone(),
            ActionRegistry::new(),
            capturing.clone(),
        );
        engine.register_action(Box::new(FastforgeSigningAction));

        let result = engine
            .run_workflow(&workflow, "workflow_dispatch", HashMap::new())
            .await
            .unwrap();
        assert!(
            result.success,
            "signing workflow with secrets should succeed"
        );

        // Cleanup step must have removed both generated files.
        assert!(!workspace.join("android/key.properties").exists());
        assert!(!workspace.join("android/upload-keystore.jks").exists());

        // Captured logs must never contain the raw secret payload.
        let captured = capturing.lines.lock().await.join("\n");
        assert!(!captured.contains(&ks_b64));
        assert!(!captured.contains(secret_pass));
        assert!(captured.contains("***"));
    }

    #[tokio::test]
    async fn publish_action_receives_workflow_env_vars() {
        // Verify merge_action_env forwards workflow env vars (including injected
        // secret assignments) while stripping internal __FASTFORGE_SECRET_* keys
        // and letting process env take precedence.
        let ctx = ActionContext {
            inputs: HashMap::new(),
            env: HashMap::from([
                (
                    "FASTFORGE_WORKFLOW_TEST_TOKEN".to_string(),
                    "from-workflow".to_string(),
                ),
                (
                    "__FASTFORGE_SECRET_API_KEY".to_string(),
                    "internal-must-strip".to_string(),
                ),
            ]),
            workspace: PathBuf::from("."),
            working_directory: None,
            temp_dir: PathBuf::from("."),
            context: minact_core::Context::default(),
        };

        let merged = merge_action_env(&ctx);
        assert_eq!(
            merged
                .get("FASTFORGE_WORKFLOW_TEST_TOKEN")
                .map(String::as_str),
            Some("from-workflow")
        );
        assert!(!merged.contains_key("__FASTFORGE_SECRET_API_KEY"));
    }
}
