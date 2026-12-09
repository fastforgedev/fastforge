use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use minact_core::actions::{Action, ActionContext, ActionOutput};
use minact_core::workflow::Workflow;
use minact_core::{
    ActionRegistry, CommandStream, Engine, LogEvent, LogLevel, LogRecord, Reporter, StepConclusion,
    WorkflowError,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, RwLock, broadcast};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::db::StudioDb;
use crate::dto::{Artifact, RunLogEntry, RunStatus, RunStep, StepStatus};
use crate::logs::RunLogWriter;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunStreamEvent {
    Log(RunLogEntry),
    StepUpdated(RunStep),
    ArtifactCreated(Artifact),
    RunStatus {
        run_id: String,
        status: RunStatus,
        exit_code: Option<i32>,
        error_message: Option<String>,
    },
    Done {
        run_id: String,
        status: RunStatus,
    },
}

struct ActiveRun {
    cancel: CancellationToken,
    tx: broadcast::Sender<RunStreamEvent>,
}

#[derive(Clone, Default)]
pub struct RunManager {
    active: Arc<RwLock<HashMap<String, ActiveRun>>>,
}

impl RunManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn subscribe(&self, run_id: &str) -> Option<broadcast::Receiver<RunStreamEvent>> {
        let guard = self.active.read().await;
        guard.get(run_id).map(|run| run.tx.subscribe())
    }

    pub async fn cancel(&self, run_id: &str) -> bool {
        let guard = self.active.read().await;
        if let Some(run) = guard.get(run_id) {
            run.cancel.cancel();
            true
        } else {
            false
        }
    }

    pub async fn is_active(&self, run_id: &str) -> bool {
        let guard = self.active.read().await;
        guard.contains_key(run_id)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn spawn_workflow_run(
        &self,
        db: StudioDb,
        logs_dir: PathBuf,
        project_id: String,
        workspace: PathBuf,
        run_id: String,
        workflow: Workflow,
        event: String,
        inputs: HashMap<String, String>,
        fastforge_version: String,
    ) {
        let cancel = CancellationToken::new();
        let (tx, _) = broadcast::channel(512);

        {
            let mut guard = self.active.write().await;
            guard.insert(
                run_id.clone(),
                ActiveRun {
                    cancel: cancel.clone(),
                    tx: tx.clone(),
                },
            );
        }

        let manager = self.clone();
        tokio::spawn(async move {
            let started_at = Utc::now().to_rfc3339();
            let _ = db.update_run_status(
                &run_id,
                RunStatus::Running,
                Some(&started_at),
                None,
                None,
                None,
            );
            let _ = tx.send(RunStreamEvent::RunStatus {
                run_id: run_id.clone(),
                status: RunStatus::Running,
                exit_code: None,
                error_message: None,
            });

            let writer = match RunLogWriter::create(&logs_dir, &run_id) {
                Ok(w) => Arc::new(w),
                Err(err) => {
                    finish_run(
                        &db,
                        &tx,
                        &manager,
                        &run_id,
                        RunStatus::Failed,
                        Some(1),
                        Some(format!("Failed to create log file: {err}")),
                    )
                    .await;
                    return;
                }
            };

            let reporter = Arc::new(StudioReporter {
                db: db.clone(),
                run_id: run_id.clone(),
                writer: writer.clone(),
                tx: tx.clone(),
                state: Mutex::new(ReporterState::default()),
            });

            let mut engine = Engine::with_actions_and_reporter(
                workspace.clone(),
                ActionRegistry::new(),
                reporter,
            );
            engine.register_action(Box::new(StudioSetupAction {
                fastforge_version: fastforge_version.clone(),
                writer: writer.clone(),
                tx: tx.clone(),
            }));
            engine.register_action(Box::new(StudioCliSubprocessAction {
                action_id: "fastforgedev/actions/package",
                subcommand: "package",
                writer: writer.clone(),
                tx: tx.clone(),
                db: db.clone(),
                run_id: run_id.clone(),
                project_id: project_id.clone(),
                workspace: workspace.clone(),
            }));
            engine.register_action(Box::new(StudioCliSubprocessAction {
                action_id: "fastforgedev/actions/publish",
                subcommand: "publish",
                writer: writer.clone(),
                tx: tx.clone(),
                db: db.clone(),
                run_id: run_id.clone(),
                project_id: project_id.clone(),
                workspace: workspace.clone(),
            }));

            let exec_future = engine.run_workflow(&workflow, &event, inputs);
            tokio::select! {
                _ = cancel.cancelled() => {
                    if let Ok(entry) = writer.append(None, "system", "warn", "Run cancelled by user") {
                        let _ = tx.send(RunStreamEvent::Log(entry));
                    }
                    finish_run(
                        &db,
                        &tx,
                        &manager,
                        &run_id,
                        RunStatus::Cancelled,
                        Some(130),
                        Some("Cancelled by user".to_string()),
                    )
                    .await;
                }
                result = exec_future => {
                    match result {
                        Ok(engine_res) => {
                            let (status, exit_code, err_msg) = if engine_res.success {
                                (RunStatus::Success, Some(0), None)
                            } else {
                                (
                                    RunStatus::Failed,
                                    Some(1),
                                    Some("Workflow finished with failed jobs".to_string()),
                                )
                            };
                            finish_run(&db, &tx, &manager, &run_id, status, exit_code, err_msg).await;
                        }
                        Err(err) => {
                            if let Ok(entry) = writer.append(None, "system", "error", format!("Workflow error: {err}")) {
                                let _ = tx.send(RunStreamEvent::Log(entry));
                            }
                            finish_run(
                                &db,
                                &tx,
                                &manager,
                                &run_id,
                                RunStatus::Failed,
                                Some(1),
                                Some(err.to_string()),
                            )
                            .await;
                        }
                    }
                }
            }
        });
    }
}

async fn finish_run(
    db: &StudioDb,
    tx: &broadcast::Sender<RunStreamEvent>,
    manager: &RunManager,
    run_id: &str,
    status: RunStatus,
    exit_code: Option<i32>,
    error_message: Option<String>,
) {
    let finished_at = Utc::now().to_rfc3339();
    let _ = db.update_run_status(
        run_id,
        status,
        None,
        Some(&finished_at),
        exit_code,
        error_message.as_deref(),
    );
    let _ = tx.send(RunStreamEvent::RunStatus {
        run_id: run_id.to_string(),
        status,
        exit_code,
        error_message,
    });
    let _ = tx.send(RunStreamEvent::Done {
        run_id: run_id.to_string(),
        status,
    });
    let mut guard = manager.active.write().await;
    guard.remove(run_id);
}

#[derive(Default)]
struct ReporterState {
    current_job: String,
    current_step_id: Option<String>,
    current_step_name: Option<String>,
}

struct StudioReporter {
    db: StudioDb,
    run_id: String,
    writer: Arc<RunLogWriter>,
    tx: broadcast::Sender<RunStreamEvent>,
    state: Mutex<ReporterState>,
}

impl StudioReporter {
    fn emit_log(
        &self,
        step_id: Option<String>,
        stream: &str,
        level: &str,
        message: impl Into<String>,
    ) {
        if let Ok(entry) = self.writer.append(step_id, stream, level, message) {
            let _ = self.tx.send(RunStreamEvent::Log(entry));
        }
    }

    async fn handle_event(&self, event: LogEvent) {
        let mut st = self.state.lock().await;
        match event {
            LogEvent::WorkflowStarted {
                workflow_name,
                event_name,
            } => {
                self.emit_log(
                    None,
                    "system",
                    "info",
                    format!("Workflow '{workflow_name}' started (event: {event_name})"),
                );
            }
            LogEvent::ExecutionPlan { layers } => {
                let plan = layers
                    .iter()
                    .map(|l| l.join(", "))
                    .collect::<Vec<_>>()
                    .join(" -> ");
                self.emit_log(None, "system", "info", format!("Execution plan: {plan}"));
            }
            LogEvent::JobStarted { job_id, job_name } => {
                st.current_job = job_id.clone();
                st.current_step_id = None;
                self.emit_log(
                    None,
                    "system",
                    "info",
                    format!("Job started: {job_id} ({job_name})"),
                );
            }
            LogEvent::JobSkipped {
                job_id, condition, ..
            } => {
                self.emit_log(
                    None,
                    "system",
                    "warn",
                    format!("Job skipped: {job_id} ({condition})"),
                );
            }
            LogEvent::JobCancelled { job_id, reason, .. } => {
                self.emit_log(
                    None,
                    "system",
                    "warn",
                    format!("Job cancelled: {job_id} ({reason})"),
                );
            }
            LogEvent::JobFinished {
                job_id, conclusion, ..
            } => {
                self.emit_log(
                    None,
                    "system",
                    "info",
                    format!("Job finished: {job_id} ({conclusion:?})"),
                );
            }
            LogEvent::StepStarted {
                job_id,
                step_index,
                step_name,
            } => {
                let resolved_job = if job_id.is_empty() {
                    if st.current_job.is_empty() {
                        "default".to_string()
                    } else {
                        st.current_job.clone()
                    }
                } else {
                    st.current_job = job_id.clone();
                    job_id
                };
                let step_id = format!("{}:{}:{}", self.run_id, resolved_job, step_index);
                st.current_step_id = Some(step_id.clone());
                st.current_step_name = Some(step_name.clone());
                let now = Utc::now().to_rfc3339();
                if let Ok(step) = self.db.upsert_step(
                    &step_id,
                    &self.run_id,
                    &resolved_job,
                    &step_name,
                    StepStatus::Running,
                    Some(&now),
                    None,
                ) {
                    let _ = self.tx.send(RunStreamEvent::StepUpdated(step));
                }
                self.emit_log(
                    Some(step_id),
                    "system",
                    "info",
                    format!("Step started: {step_name}"),
                );
            }
            LogEvent::StepSkipped {
                job_id,
                step_index,
                step_name,
                ..
            } => {
                let resolved_job = if job_id.is_empty() {
                    if st.current_job.is_empty() {
                        "default".to_string()
                    } else {
                        st.current_job.clone()
                    }
                } else {
                    job_id
                };
                let step_id = format!("{}:{}:{}", self.run_id, resolved_job, step_index);
                let now = Utc::now().to_rfc3339();
                if let Ok(step) = self.db.upsert_step(
                    &step_id,
                    &self.run_id,
                    &resolved_job,
                    &step_name,
                    StepStatus::Skipped,
                    Some(&now),
                    Some(&now),
                ) {
                    let _ = self.tx.send(RunStreamEvent::StepUpdated(step));
                }
            }
            LogEvent::ActionFinished { conclusion, .. } => {
                if let (Some(step_id), Some(step_name)) =
                    (st.current_step_id.clone(), st.current_step_name.clone())
                {
                    let job_id = if st.current_job.is_empty() {
                        "default".to_string()
                    } else {
                        st.current_job.clone()
                    };
                    let status = match conclusion {
                        StepConclusion::Success => StepStatus::Success,
                        StepConclusion::Failure => StepStatus::Failed,
                        StepConclusion::Cancelled => StepStatus::Cancelled,
                        StepConclusion::Skipped => StepStatus::Skipped,
                    };
                    let now = Utc::now().to_rfc3339();
                    if let Ok(step) = self.db.upsert_step(
                        &step_id,
                        &self.run_id,
                        &job_id,
                        &step_name,
                        status,
                        None,
                        Some(&now),
                    ) {
                        let _ = self.tx.send(RunStreamEvent::StepUpdated(step));
                    }
                }
            }
            LogEvent::CommandFinished { success, .. } => {
                if let (Some(step_id), Some(step_name)) =
                    (st.current_step_id.clone(), st.current_step_name.clone())
                {
                    let job_id = if st.current_job.is_empty() {
                        "default".to_string()
                    } else {
                        st.current_job.clone()
                    };
                    let status = if success {
                        StepStatus::Success
                    } else {
                        StepStatus::Failed
                    };
                    let now = Utc::now().to_rfc3339();
                    if let Ok(step) = self.db.upsert_step(
                        &step_id,
                        &self.run_id,
                        &job_id,
                        &step_name,
                        status,
                        None,
                        Some(&now),
                    ) {
                        let _ = self.tx.send(RunStreamEvent::StepUpdated(step));
                    }
                }
            }
            LogEvent::CommandOutput { stream, line } => {
                let stream_name = match stream {
                    CommandStream::Stdout => "stdout",
                    CommandStream::Stderr => "stderr",
                };
                let level = match stream {
                    CommandStream::Stdout => "info",
                    CommandStream::Stderr => "warn",
                };
                self.emit_log(st.current_step_id.clone(), stream_name, level, line);
            }
            LogEvent::Message { level, message } => {
                let level_str = match level {
                    LogLevel::Info => "info",
                    LogLevel::Warn => "warn",
                    LogLevel::Error => "error",
                };
                self.emit_log(st.current_step_id.clone(), "system", level_str, message);
            }
            _ => {}
        }
    }
}

#[async_trait]
impl Reporter for StudioReporter {
    async fn emit(&self, event: LogEvent) {
        self.handle_event(event).await;
    }

    async fn emit_record(&self, entry: LogRecord) {
        self.handle_event(entry.event).await;
    }
}

struct StudioSetupAction {
    fastforge_version: String,
    writer: Arc<RunLogWriter>,
    tx: broadcast::Sender<RunStreamEvent>,
}

#[async_trait]
impl Action for StudioSetupAction {
    fn id(&self) -> &'static str {
        "fastforgedev/actions/setup"
    }

    fn validate(&self, _ctx: &ActionContext) -> Result<(), WorkflowError> {
        Ok(())
    }

    async fn run(&self, _ctx: &ActionContext) -> Result<ActionOutput, WorkflowError> {
        let install_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string()))
            .unwrap_or_default();
        if let Ok(entry) = self.writer.append(
            None,
            "system",
            "info",
            format!(
                "[fastforgedev/actions/setup] Using local fastforge {} ({})",
                self.fastforge_version, install_dir
            ),
        ) {
            let _ = self.tx.send(RunStreamEvent::Log(entry));
        }
        Ok(ActionOutput {
            success: true,
            conclusion: StepConclusion::Success,
            outputs: HashMap::from([
                ("version".to_string(), self.fastforge_version.clone()),
                ("path".to_string(), install_dir),
            ]),
            artifacts: vec![],
        })
    }
}

struct StudioCliSubprocessAction {
    action_id: &'static str,
    subcommand: &'static str,
    writer: Arc<RunLogWriter>,
    tx: broadcast::Sender<RunStreamEvent>,
    db: StudioDb,
    run_id: String,
    project_id: String,
    workspace: PathBuf,
}

#[async_trait]
impl Action for StudioCliSubprocessAction {
    fn id(&self) -> &'static str {
        self.action_id
    }

    fn validate(&self, _ctx: &ActionContext) -> Result<(), WorkflowError> {
        Ok(())
    }

    async fn run(&self, ctx: &ActionContext) -> Result<ActionOutput, WorkflowError> {
        let exe = std::env::current_exe()
            .map_err(|e| WorkflowError::Other(format!("Failed to locate fastforge binary: {e}")))?;
        let cwd = ctx
            .working_directory
            .clone()
            .unwrap_or_else(|| self.workspace.clone());

        let mut cmd = Command::new(exe);
        cmd.arg(self.subcommand);
        cmd.current_dir(&cwd);
        for (k, v) in &ctx.env {
            cmd.env(k, v);
        }

        // Map standard workflow action inputs to CLI flags.
        for (k, v) in &ctx.inputs {
            if v.trim().is_empty() {
                continue;
            }
            if v.eq_ignore_ascii_case("true") {
                cmd.arg(format!("--{k}"));
            } else if !v.eq_ignore_ascii_case("false") {
                cmd.arg(format!("--{k}")).arg(v);
            }
        }

        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| WorkflowError::Other(format!("Failed to spawn fastforge: {e}")))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let writer_out = self.writer.clone();
        let tx_out = self.tx.clone();
        let out_task = tokio::spawn(async move {
            if let Some(out) = stdout {
                let mut lines = BufReader::new(out).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Ok(entry) = writer_out.append(None, "stdout", "info", line) {
                        let _ = tx_out.send(RunStreamEvent::Log(entry));
                    }
                }
            }
        });

        let writer_err = self.writer.clone();
        let tx_err = self.tx.clone();
        let err_task = tokio::spawn(async move {
            if let Some(err) = stderr {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Ok(entry) = writer_err.append(None, "stderr", "warn", line) {
                        let _ = tx_err.send(RunStreamEvent::Log(entry));
                    }
                }
            }
        });

        let status = child
            .wait()
            .await
            .map_err(|e| WorkflowError::Other(format!("Failed to wait for fastforge: {e}")))?;
        let _ = out_task.await;
        let _ = err_task.await;

        // If packaging succeeded and produced files in the output directory, index them.
        if status.success() && self.subcommand == "package" {
            let output_dir = ctx
                .inputs
                .get("output")
                .map(|p| cwd.join(p))
                .unwrap_or_else(|| cwd.join("dist"));
            index_artifacts_in_dir(
                &self.db,
                &self.tx,
                &self.run_id,
                &self.project_id,
                &output_dir,
            );
        }

        Ok(ActionOutput {
            success: status.success(),
            conclusion: if status.success() {
                StepConclusion::Success
            } else {
                StepConclusion::Failure
            },
            outputs: HashMap::new(),
            artifacts: vec![],
        })
    }
}

fn index_artifacts_in_dir(
    db: &StudioDb,
    tx: &broadcast::Sender<RunStreamEvent>,
    run_id: &str,
    project_id: &str,
    dir: &Path,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            index_artifacts_in_dir(db, tx, run_id, project_id, &path);
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let sha256 = hex::encode(hasher.finalize());
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "artifact".to_string());
        let mime_type = mime_guess::from_path(&path)
            .first_or_octet_stream()
            .essence_str()
            .to_string();
        let artifact = Artifact {
            id: Uuid::new_v4().to_string(),
            run_id: run_id.to_string(),
            project_id: project_id.to_string(),
            name,
            path: path.display().to_string(),
            size_bytes: meta.len(),
            sha256,
            mime_type,
            created_at: Utc::now().to_rfc3339(),
        };
        if db.insert_artifact(&artifact).is_ok() {
            let _ = tx.send(RunStreamEvent::ArtifactCreated(artifact));
        }
    }
}
