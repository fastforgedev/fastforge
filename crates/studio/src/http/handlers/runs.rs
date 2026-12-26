use std::collections::HashMap;
use std::path::PathBuf;

use laravel::axum::Json as JsonBody;
use laravel::axum::extract::Query;
use laravel::http::sse::{Event, EventStream};
use laravel::http::{HeaderMap, NoContent};
use laravel::prelude::{Inject, IntoResponse, Json, Params, Response, StatusCode};
use serde::Deserialize;
use utoipa::IntoParams;

use crate::discovery::find_workflow;
use crate::dto::{
    ArtifactListResponse, CreateRunRequest, RunDetail, RunKind, RunListResponse, RunLogsResponse,
    RunStatus, RunSummary, UpdateRunRequest,
};
use crate::error::{ApiError, ApiResult};
use crate::logs::{delete_log_file, read_logs};
use crate::runner::RunStreamEvent;
use crate::state::AppState;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct ListRunsQuery {
    pub kind: Option<RunKind>,
    pub status: Option<RunStatus>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct GetRunLogsQuery {
    pub after_seq: Option<u64>,
    pub limit: Option<usize>,
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/runs",
    tag = "Runs",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ListRunsQuery
    ),
    responses(
        (status = 200, description = "Paginated run history for project", body = RunListResponse),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn list_project_runs(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
    Query(query): Query<ListRunsQuery>,
) -> ApiResult<Json<RunListResponse>> {
    if state.db.get_project(&project_id)?.is_none() {
        return Err(ApiError::not_found(format!(
            "Project not found: {project_id}"
        )));
    }
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let offset = query.offset.unwrap_or(0);
    let (items, total) =
        state
            .db
            .list_runs(&project_id, query.kind, query.status, limit, offset)?;
    Ok(Json(RunListResponse { items, total }))
}

#[utoipa::path(
    post,
    path = "/projects/{project_id}/runs",
    tag = "Runs",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    request_body = CreateRunRequest,
    responses(
        (status = 202, description = "Run created and scheduled for execution", body = RunSummary),
        (status = 400, description = "Invalid run request", body = crate::error::ErrorResponse),
        (status = 404, description = "Project or workflow not found", body = crate::error::ErrorResponse),
        (status = 422, description = "Workflow cannot be parsed", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn create_project_run(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
    JsonBody(req): JsonBody<CreateRunRequest>,
) -> ApiResult<Response> {
    match req.kind {
        RunKind::Workflow => {
            let workflow_id = req
                .workflow_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    ApiError::bad_request("workflowId is required when kind is 'workflow'")
                })?;
            let summary =
                start_workflow_run(&state, project_id, workflow_id, req.event, req.inputs).await?;
            Ok(Json(summary).with_status(StatusCode::ACCEPTED))
        }
    }
}

pub(crate) async fn start_workflow_run(
    state: &AppState,
    project_id: String,
    workflow_id: &str,
    event: Option<String>,
    inputs_map: std::collections::BTreeMap<String, String>,
) -> ApiResult<RunSummary> {
    let project = state
        .db
        .get_project(&project_id)?
        .ok_or_else(|| ApiError::not_found(format!("Project not found: {project_id}")))?;
    let workspace = PathBuf::from(&project.path);
    if !workspace.is_dir() {
        return Err(ApiError::unprocessable(format!(
            "Project directory does not exist: {}",
            project.path
        )));
    }

    let discovered = find_workflow(&workspace, workflow_id)
        .ok_or_else(|| ApiError::not_found(format!("Workflow not found: {workflow_id}")))?;
    let workflow = discovered
        .parsed
        .map_err(|err| ApiError::unprocessable(format!("Workflow file has parse errors: {err}")))?;
    let event = event
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "workflow_dispatch".to_string());
    let title = if workflow.name.trim().is_empty() {
        discovered.rel_path.clone()
    } else {
        workflow.name.clone()
    };
    let params_json = serde_json::json!({
        "workflowId": workflow_id,
        "workflowPath": discovered.rel_path,
        "event": event,
        "inputs": inputs_map,
    });
    let summary = state
        .db
        .create_run(&project_id, RunKind::Workflow, &title, &params_json)?;

    let inputs: HashMap<String, String> = inputs_map.into_iter().collect();
    state
        .runner
        .spawn_workflow_run(
            state.db.clone(),
            state.logs_dir.clone(),
            project_id,
            workspace,
            summary.id.clone(),
            workflow,
            event,
            inputs,
            state.fastforge_version.clone(),
        )
        .await;

    Ok(summary)
}

#[utoipa::path(
    get,
    path = "/runs/{run_id}",
    tag = "Runs",
    security(("bearer_auth" = [])),
    params(
        ("run_id" = String, Path, description = "Run identifier")
    ),
    responses(
        (status = 200, description = "Run detail including steps and artifacts", body = RunDetail),
        (status = 404, description = "Run not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_run(
    state: Inject<AppState>,
    Params(run_id): Params<String>,
) -> ApiResult<Json<RunDetail>> {
    let run = state
        .db
        .get_run(&run_id)?
        .ok_or_else(|| ApiError::not_found(format!("Run not found: {run_id}")))?;
    Ok(Json(run))
}

#[utoipa::path(
    patch,
    path = "/runs/{run_id}",
    tag = "Runs",
    security(("bearer_auth" = [])),
    params(
        ("run_id" = String, Path, description = "Run identifier")
    ),
    request_body = UpdateRunRequest,
    responses(
        (status = 200, description = "Updated run detail", body = RunDetail),
        (status = 400, description = "Unsupported state transition", body = crate::error::ErrorResponse),
        (status = 404, description = "Run not found", body = crate::error::ErrorResponse),
        (status = 409, description = "Run is already finished", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn update_run(
    state: Inject<AppState>,
    Params(run_id): Params<String>,
    JsonBody(req): JsonBody<UpdateRunRequest>,
) -> ApiResult<Json<RunDetail>> {
    if req.status != RunStatus::Cancelled {
        return Err(ApiError::bad_request(
            "Only status='cancelled' is supported via PATCH /runs/{run_id}",
        ));
    }
    let run = state
        .db
        .get_run(&run_id)?
        .ok_or_else(|| ApiError::not_found(format!("Run not found: {run_id}")))?;
    if run.status.is_terminal() {
        return Err(ApiError::conflict(format!(
            "Run '{run_id}' has already finished with status '{}'",
            run.status.as_str()
        )));
    }
    let cancelled = state.runner.cancel(&run_id).await;
    if !cancelled {
        let now = chrono::Utc::now().to_rfc3339();
        state.db.update_run_status(
            &run_id,
            RunStatus::Cancelled,
            None,
            Some(&now),
            Some(130),
            Some("Cancelled by user"),
        )?;
    }
    let updated = state
        .db
        .get_run(&run_id)?
        .ok_or_else(|| ApiError::not_found(format!("Run not found: {run_id}")))?;
    Ok(Json(updated))
}

#[utoipa::path(
    delete,
    path = "/runs/{run_id}",
    tag = "Runs",
    security(("bearer_auth" = [])),
    params(
        ("run_id" = String, Path, description = "Run identifier")
    ),
    responses(
        (status = 204, description = "Run record deleted"),
        (status = 404, description = "Run not found", body = crate::error::ErrorResponse),
        (status = 409, description = "Cannot delete a running task", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn delete_run(
    state: Inject<AppState>,
    Params(run_id): Params<String>,
) -> ApiResult<NoContent> {
    if state.runner.is_active(&run_id).await {
        return Err(ApiError::conflict(
            "Cannot delete an active run; cancel it first",
        ));
    }
    if !state.db.delete_run(&run_id)? {
        return Err(ApiError::not_found(format!("Run not found: {run_id}")));
    }
    delete_log_file(&state.logs_dir, &run_id);
    Ok(NoContent)
}

#[utoipa::path(
    get,
    path = "/runs/{run_id}/logs",
    tag = "Runs",
    security(("bearer_auth" = [])),
    params(
        ("run_id" = String, Path, description = "Run identifier"),
        GetRunLogsQuery
    ),
    responses(
        (status = 200, description = "Paginated run log entries", body = RunLogsResponse),
        (status = 404, description = "Run not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_run_logs(
    state: Inject<AppState>,
    Params(run_id): Params<String>,
    Query(query): Query<GetRunLogsQuery>,
) -> ApiResult<Json<RunLogsResponse>> {
    if state.db.get_run(&run_id)?.is_none() {
        return Err(ApiError::not_found(format!("Run not found: {run_id}")));
    }
    let after_seq = query.after_seq.unwrap_or(0);
    let limit = query.limit.unwrap_or(500).clamp(1, 5000);
    let (items, has_more) = read_logs(&state.logs_dir, &run_id, after_seq, limit)?;
    let next_seq = items.last().map(|e| e.seq);
    Ok(Json(RunLogsResponse {
        items,
        next_seq,
        has_more,
    }))
}

#[utoipa::path(
    get,
    path = "/runs/{run_id}/events",
    tag = "Runs",
    security(("bearer_auth" = [])),
    params(
        ("run_id" = String, Path, description = "Run identifier")
    ),
    responses(
        (status = 200, description = "Server-Sent Events stream of live run logs and status updates", content_type = "text/event-stream"),
        (status = 404, description = "Run not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn stream_run_events(
    state: Inject<AppState>,
    Params(run_id): Params<String>,
    headers: HeaderMap,
) -> ApiResult<EventStream> {
    let run = state
        .db
        .get_run(&run_id)?
        .ok_or_else(|| ApiError::not_found(format!("Run not found: {run_id}")))?;

    let last_event_id: u64 = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let rx = state.runner.subscribe(&run_id).await;
    let logs_dir = state.logs_dir.clone();
    let initial_status = run.status;

    Ok(EventStream::channel(async move |sender| {
        let mut last_seq = last_event_id;
        // Replay persisted logs beyond `last_event_id`.
        if let Ok((backlog, _)) = read_logs(&logs_dir, &run_id, last_seq, 5000) {
            for entry in backlog {
                last_seq = entry.seq;
                let ev = Event::new("log", Json(RunStreamEvent::Log(entry.clone())))
                    .id(entry.seq.to_string());
                sender.send(ev).await?;
            }
        }

        if let Some(mut receiver) = rx {
            loop {
                match receiver.recv().await {
                    Ok(ev) => match &ev {
                        RunStreamEvent::Log(entry) => {
                            if entry.seq <= last_seq {
                                continue;
                            }
                            last_seq = entry.seq;
                            let sse_ev =
                                Event::new("log", Json(ev.clone())).id(entry.seq.to_string());
                            sender.send(sse_ev).await?;
                        }
                        RunStreamEvent::StepUpdated(_) => {
                            sender.send(Event::new("step_updated", Json(ev))).await?;
                        }
                        RunStreamEvent::ArtifactCreated(_) => {
                            sender
                                .send(Event::new("artifact_created", Json(ev)))
                                .await?;
                        }
                        RunStreamEvent::RunStatus { .. } => {
                            sender.send(Event::new("run_status", Json(ev))).await?;
                        }
                        RunStreamEvent::Done { .. } => {
                            sender.send(Event::new("done", Json(ev))).await?;
                            break;
                        }
                    },
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        } else {
            // Run already completed; emit terminal done event.
            let done = RunStreamEvent::Done {
                run_id: run_id.clone(),
                status: initial_status,
            };
            sender.send(Event::new("done", Json(done))).await?;
        }

        Ok(())
    })
    .without_end_event())
}

#[utoipa::path(
    get,
    path = "/runs/{run_id}/artifacts",
    tag = "Runs",
    security(("bearer_auth" = [])),
    params(
        ("run_id" = String, Path, description = "Run identifier")
    ),
    responses(
        (status = 200, description = "Artifacts produced by run", body = ArtifactListResponse),
        (status = 404, description = "Run not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn list_run_artifacts(
    state: Inject<AppState>,
    Params(run_id): Params<String>,
) -> ApiResult<Json<ArtifactListResponse>> {
    if state.db.get_run(&run_id)?.is_none() {
        return Err(ApiError::not_found(format!("Run not found: {run_id}")));
    }
    let items = state.db.list_artifacts_for_run(&run_id)?;
    Ok(Json(ArtifactListResponse { items }))
}
