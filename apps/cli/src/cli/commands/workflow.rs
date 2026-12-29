use std::collections::HashMap;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;

use async_trait::async_trait;
use clap::{Args, Subcommand};
use fastforge_core::{CliArtifact, CliJsonResponse, CliPublished};
use minact_core::actions::{Action, ActionContext, ActionOutput};
use minact_core::{
    ActionRegistry, CommandStream, Engine, EngineResult, LogEvent, LogLevel, Reporter, SearchPath,
    StepConclusion, WorkflowError, WorkflowParser,
};
use serde_json::{Map, Value};
use tokio::sync::Mutex;

use crate::utils::emit_human_line;

#[derive(Args)]
pub struct WorkflowArgs {
    /// Emit structured JSON output to stdout (shorthand for `--output-format json`).
    #[arg(long = "json", default_value_t = false, global = true)]
    pub json: bool,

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

pub async fn execute(args: &WorkflowArgs, json_mode: bool) -> anyhow::Result<()> {
    match &args.command {
        WorkflowCommands::Run {
            file,
            event,
            workspace,
            input,
        } => cmd_run(file, event, workspace, input, json_mode).await,
        WorkflowCommands::List { dir, verbose } => cmd_list(dir, *verbose, json_mode),
        WorkflowCommands::Validate { file } => cmd_validate(file, json_mode),
    }
}

async fn cmd_run(
    file: &Option<PathBuf>,
    event: &str,
    workspace: &Option<PathBuf>,
    input: &[KeyVal],
    json_mode: bool,
) -> anyhow::Result<()> {
    let started = Instant::now();
    let collected_artifacts = Arc::new(StdMutex::new(Vec::<PathBuf>::new()));
    let collected_published = Arc::new(StdMutex::new(Vec::<CliPublished>::new()));

    match cmd_run_inner(
        file,
        event,
        workspace,
        input,
        Arc::clone(&collected_artifacts),
        Arc::clone(&collected_published),
    )
    .await
    {
        Ok(result) => {
            if json_mode {
                print_pretty_summary(&result);
                let artifacts: Vec<CliArtifact> = collected_artifacts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                    .map(CliArtifact::from_path_lossy)
                    .collect();
                let published: Vec<CliPublished> = collected_published
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let jobs: Vec<Value> = result
                    .ordered()
                    .into_iter()
                    .map(|job| {
                        serde_json::json!({
                            "jobId": job.job_id,
                            "instanceId": job.instance_id,
                            "jobName": job.job_name,
                            "success": job.success,
                            "conclusion": conclusion_label(job.conclusion),
                            "outputs": job.outputs,
                            "stepCount": job.step_results.len(),
                        })
                    })
                    .collect();
                let data = serde_json::json!({
                    "workflow": result.workflow_name,
                    "event": event,
                    "jobs": jobs,
                });
                let duration_ms = started.elapsed().as_millis() as u64;
                let response = if result.success {
                    CliJsonResponse::success("workflow run", duration_ms)
                        .with_artifacts(artifacts)
                        .with_published(published)
                        .with_data(data)
                } else {
                    CliJsonResponse::failure(
                        "workflow run",
                        duration_ms,
                        "workflow_failed",
                        format!("Workflow '{}' failed", result.workflow_name),
                    )
                    .with_artifacts(artifacts)
                    .with_published(published)
                    .with_data(data)
                };
                println!("{}", response.to_json_pretty()?);
                if !result.success {
                    std::process::exit(1);
                }
                Ok(())
            } else {
                print_pretty_summary(&result);
                if !result.success {
                    std::process::exit(1);
                }
                Ok(())
            }
        }
        Err(err) => {
            if json_mode {
                let response = CliJsonResponse::failure(
                    "workflow run",
                    started.elapsed().as_millis() as u64,
                    "workflow_error",
                    err.to_string(),
                );
                println!("{}", response.to_json_pretty()?);
                std::process::exit(1);
            }
            Err(err)
        }
    }
}

async fn cmd_run_inner(
    file: &Option<PathBuf>,
    event: &str,
    workspace: &Option<PathBuf>,
    input: &[KeyVal],
    collected_artifacts: Arc<StdMutex<Vec<PathBuf>>>,
    collected_published: Arc<StdMutex<Vec<CliPublished>>>,
) -> anyhow::Result<EngineResult> {
    let workspace = workspace
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let inputs: HashMap<String, String> = input
        .iter()
        .map(|kv| (kv.key.clone(), kv.value.clone()))
        .collect();

    // Load workflow
    let workflow = if let Some(file_path) = file {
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

    // Create engine with fastforge-specific built-in actions
    let reporter: Arc<dyn Reporter> = Arc::new(PrettyReporter::default());
    let mut engine =
        Engine::with_actions_and_reporter(workspace.clone(), ActionRegistry::new(), reporter);
    engine.register_action(Box::new(FastforgeSetupAction));
    engine.register_action(Box::new(FastforgePackageAction {
        collected_artifacts: Some(collected_artifacts),
    }));
    engine.register_action(Box::new(FastforgePublishAction {
        collected_published: Some(collected_published),
    }));
    Ok(engine.run_workflow(&workflow, event, inputs).await?)
}

fn conclusion_label(conclusion: StepConclusion) -> &'static str {
    match conclusion {
        StepConclusion::Success => "success",
        StepConclusion::Failure => "failure",
        StepConclusion::Cancelled => "cancelled",
        StepConclusion::Skipped => "skipped",
    }
}

fn sorted_job_results(result: &EngineResult) -> Vec<(&String, &minact_core::engine::JobResult)> {
    let mut jobs: Vec<_> = result.job_results.iter().collect();
    jobs.sort_by_key(|(job_id, _)| *job_id);
    jobs
}

fn print_pretty_summary(result: &EngineResult) {
    emit_human_line("");
    emit_human_line(&paint("Summary", Color::Bold));

    for (job_id, job_result) in sorted_job_results(result) {
        let status = match job_result.conclusion {
            StepConclusion::Success => paint("✓", Color::Green),
            StepConclusion::Failure => paint("✗", Color::Red),
            StepConclusion::Cancelled => paint("◯", Color::Yellow),
            StepConclusion::Skipped => paint("−", Color::Yellow),
        };
        emit_human_line(&format!(
            "  {} {:<12} {}",
            status, job_id, job_result.job_name
        ));
    }
}

#[derive(Default)]
struct PrettyReporter {
    state: Mutex<PrettyState>,
}

#[derive(Default)]
struct PrettyState {
    current_job: String,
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
                emit_human_line(&format!(
                    "{} {} {}",
                    paint("●", Color::Cyan),
                    paint(&workflow_name, Color::Bold),
                    paint(&format!("· {}", event_name), Color::Dim)
                ));
            }
            LogEvent::ExecutionPlan { layers } => {
                let plan = layers
                    .iter()
                    .map(|layer| layer.join(", "))
                    .collect::<Vec<_>>()
                    .join(" → ");
                emit_human_line(&format!("  {} {}", paint("plan", Color::Dim), plan));
            }
            LogEvent::JobStarted { job_id, job_name } => {
                state.current_job = job_id;
                emit_human_line("");
                emit_human_line(&format!(
                    "{} {} {}",
                    paint("◆", Color::Blue),
                    paint(&state.current_job, Color::Bold),
                    paint(&job_name, Color::Dim)
                ));
            }
            LogEvent::JobSkipped {
                job_id, condition, ..
            } => {
                emit_human_line(&format!(
                    "  {} {} {}",
                    paint("−", Color::Yellow),
                    paint(&job_id, Color::Bold),
                    paint(&format!("skipped {}", condition), Color::Dim)
                ));
            }
            LogEvent::JobCancelled { job_id, reason, .. } => {
                emit_human_line(&format!(
                    "  {} {} {}",
                    paint("◯", Color::Yellow),
                    paint(&job_id, Color::Bold),
                    paint(&format!("cancelled {}", reason), Color::Dim)
                ));
            }
            LogEvent::JobFinished { success, .. } => {
                if success {
                    emit_human_line(&format!(
                        "  {} {}",
                        paint("✓", Color::Green),
                        paint("job done", Color::Dim)
                    ));
                } else {
                    emit_human_line(&format!(
                        "  {} {}",
                        paint("✗", Color::Red),
                        paint("job failed", Color::Red)
                    ));
                }
            }
            LogEvent::StepStarted { step_name, .. } => {
                emit_human_line(&format!(
                    "  {} {}",
                    paint("›", Color::Magenta),
                    paint(&step_name, Color::Bold)
                ));
            }
            LogEvent::StepSkipped { condition, .. } => {
                emit_human_line(&format!(
                    "    {} skipped {}",
                    paint("−", Color::Yellow),
                    condition
                ));
            }
            LogEvent::ActionStarted { uses } => {
                emit_human_line(&format!("    {} {}", paint("uses", Color::Dim), uses));
            }
            LogEvent::ActionInput { name, value } => {
                emit_human_line(&format!(
                    "    {} {}={}",
                    paint("with", Color::Dim),
                    name,
                    value
                ));
            }
            LogEvent::ActionFinished { success, .. } => {
                if success {
                    emit_human_line(&format!(
                        "    {} {}",
                        paint("✓", Color::Green),
                        paint("done", Color::Dim)
                    ));
                } else {
                    emit_human_line(&format!(
                        "    {} {}",
                        paint("✗", Color::Red),
                        paint("failed", Color::Red)
                    ));
                }
            }
            LogEvent::ActionError { message } => {
                emit_human_line(&format!("    {} {}", paint("error", Color::Red), message));
            }
            LogEvent::CommandStarted { command, shell, .. } => {
                let mut lines = command.lines();
                if let Some(first_line) = lines.next() {
                    let shell = if shell == "bash" {
                        String::new()
                    } else {
                        format!(" [{}]", shell)
                    };
                    emit_human_line(&format!(
                        "    {}{} {}",
                        paint("$", Color::Green),
                        shell,
                        first_line
                    ));
                }
                for line in lines {
                    emit_human_line(&format!("      {}", line));
                }
            }
            LogEvent::CommandOutput { stream, line } => {
                let pipe = match stream {
                    CommandStream::Stdout => paint("│", Color::Dim),
                    CommandStream::Stderr => paint("│", Color::Yellow),
                };
                emit_human_line(&format!("    {} {}", pipe, line));
            }
            LogEvent::CommandFinished { success, status } => {
                if success {
                    emit_human_line(&format!(
                        "    {} {}",
                        paint("✓", Color::Green),
                        paint(&short_status(&status), Color::Dim)
                    ));
                } else {
                    emit_human_line(&format!(
                        "    {} {}",
                        paint("✗", Color::Red),
                        paint(&short_status(&status), Color::Red)
                    ));
                }
            }
            LogEvent::Message { level, message } => {
                let label = match level {
                    LogLevel::Info => paint("info", Color::Dim),
                    LogLevel::Warn => paint("warn", Color::Yellow),
                    LogLevel::Error => paint("error", Color::Red),
                };
                emit_human_line(&format!("    {} {}", label, message));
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
    let is_tty = if fastforge_core::is_json_output_enabled() {
        std::io::stderr().is_terminal()
    } else {
        std::io::stdout().is_terminal()
    };
    if !is_tty {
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

fn cmd_list(dir: &Option<PathBuf>, verbose: bool, json_mode: bool) -> anyhow::Result<()> {
    let started = Instant::now();
    let dir = dir
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let search_paths = search_paths();
    let workflows = match WorkflowParser::discover_workflows_in(&dir, &search_paths) {
        Ok(workflows) => workflows,
        Err(err) => {
            if json_mode {
                let response = CliJsonResponse::failure(
                    "workflow list",
                    started.elapsed().as_millis() as u64,
                    "workflow_list_failed",
                    err.to_string(),
                );
                println!("{}", response.to_json_pretty()?);
                std::process::exit(1);
            }
            return Err(err.into());
        }
    };

    if json_mode {
        let items: Vec<Value> = workflows
            .iter()
            .map(|wf| {
                let mut events = Vec::new();
                if wf.on.push.is_some() {
                    events.push("push");
                }
                if wf.on.pull_request.is_some() {
                    events.push("pull_request");
                }
                if wf.on.release.is_some() {
                    events.push("release");
                }
                if wf.on.workflow_dispatch.is_some() {
                    events.push("workflow_dispatch");
                }
                if wf.on.schedule.is_some() {
                    events.push("schedule");
                }
                let mut jobs: Vec<Value> = wf
                    .jobs
                    .iter()
                    .map(|(job_id, job)| {
                        serde_json::json!({
                            "id": job_id,
                            "name": job.name,
                            "steps": job.steps.len(),
                        })
                    })
                    .collect();
                jobs.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
                serde_json::json!({
                    "name": wf.name,
                    "file": wf.file_path.as_ref().map(|p| p.display().to_string()),
                    "events": events,
                    "jobs": jobs,
                })
            })
            .collect();
        let response =
            CliJsonResponse::success("workflow list", started.elapsed().as_millis() as u64)
                .with_data(serde_json::json!({
                    "dir": dir.display().to_string(),
                    "workflows": items,
                }));
        println!("{}", response.to_json_pretty()?);
        return Ok(());
    }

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

fn cmd_validate(file: &std::path::Path, json_mode: bool) -> anyhow::Result<()> {
    let started = Instant::now();
    if !file.exists() {
        let message = format!("File not found: {}", file.display());
        if json_mode {
            let response = CliJsonResponse::failure(
                "workflow validate",
                started.elapsed().as_millis() as u64,
                "file_not_found",
                message,
            )
            .with_data(serde_json::json!({
                "file": file.display().to_string(),
                "valid": false,
            }));
            println!("{}", response.to_json_pretty()?);
            std::process::exit(1);
        }
        anyhow::bail!("{message}");
    }

    match WorkflowParser::parse_file(file) {
        Ok(workflow) => {
            if json_mode {
                let mut jobs: Vec<Value> = workflow
                    .jobs
                    .iter()
                    .map(|(job_id, job)| {
                        serde_json::json!({
                            "id": job_id,
                            "name": job.name,
                            "steps": job.steps.len(),
                        })
                    })
                    .collect();
                jobs.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
                let response = CliJsonResponse::success(
                    "workflow validate",
                    started.elapsed().as_millis() as u64,
                )
                .with_data(serde_json::json!({
                    "file": file.display().to_string(),
                    "valid": true,
                    "name": workflow.name,
                    "jobs": jobs,
                }));
                println!("{}", response.to_json_pretty()?);
                return Ok(());
            }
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
            if json_mode {
                let response = CliJsonResponse::failure(
                    "workflow validate",
                    started.elapsed().as_millis() as u64,
                    "workflow_invalid",
                    e.to_string(),
                )
                .with_data(serde_json::json!({
                    "file": file.display().to_string(),
                    "valid": false,
                }));
                println!("{}", response.to_json_pretty()?);
                std::process::exit(1);
            }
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

#[derive(Default)]
struct FastforgePackageAction {
    collected_artifacts: Option<Arc<StdMutex<Vec<PathBuf>>>>,
}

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
        let layout = ctx.inputs.get("layout").cloned();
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

        let mut environment: HashMap<String, String> = ctx.env.clone();
        environment.extend(std::env::vars());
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
                layout,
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
                layout,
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
                layout,
                !skip_clean,
                hooks.as_ref(),
            )
            .map_err(|e| WorkflowError::Other(format!("Package failed: {}", e)))?
        };

        let artifact_paths: Vec<String> = artifacts
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();

        if let Some(sink) = &self.collected_artifacts {
            sink.lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend(artifacts.iter().cloned());
        }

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

#[derive(Default)]
struct FastforgePublishAction {
    collected_published: Option<Arc<StdMutex<Vec<CliPublished>>>>,
}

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

        let message = super::publish::publish_artifact(artifact_path, target, publish_arguments)
            .map_err(|e| WorkflowError::Other(format!("Publish failed: {}", e)))?;

        if let Some(sink) = &self.collected_published {
            sink.lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(CliPublished::new(target.clone(), message.clone()));
        }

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
        registry.register(Box::new(FastforgePackageAction::default()));
        registry.register(Box::new(FastforgePublishAction::default()));

        for uses in [
            "fastforgedev/actions/setup",
            "fastforgedev/actions/setup@main",
            "fastforgedev/actions/package",
            "fastforgedev/actions/package@main",
            "fastforgedev/actions/publish",
            "fastforgedev/actions/publish@v1",
        ] {
            assert!(
                registry.has_action(registry_name(uses)),
                "expected built-in action for `{uses}`"
            );
        }

        assert!(!registry.has_action(registry_name("fastforge/package")));
        assert!(!registry.has_action(registry_name("fastforge/publish")));
    }
}
