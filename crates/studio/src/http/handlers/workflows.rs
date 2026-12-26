use std::path::PathBuf;

use laravel::axum::Json as JsonBody;
use laravel::prelude::{Inject, IntoResponse, Json, Params, Response, StatusCode};
use minact_core::{JobScheduler, WorkflowParser};

use crate::discovery::{discover_workflows, find_workflow};
use crate::dto::{
    RunSummary, RunWorkflowRequest, WorkflowDetail, WorkflowListResponse,
    WorkflowValidationRequest, WorkflowValidationResponse,
};
use crate::error::{ApiError, ApiResult};
use crate::http::handlers::runs::start_workflow_run;
use crate::state::AppState;

#[utoipa::path(
    get,
    path = "/projects/{project_id}/workflows",
    tag = "Workflows",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    responses(
        (status = 200, description = "List discovered workflows in project", body = WorkflowListResponse),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn list_workflows(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
) -> ApiResult<Json<WorkflowListResponse>> {
    let rec = state
        .db
        .get_project(&project_id)?
        .ok_or_else(|| ApiError::not_found(format!("Project not found: {project_id}")))?;
    let root = PathBuf::from(&rec.path);
    if !root.is_dir() {
        return Err(ApiError::unprocessable(format!(
            "Project directory no longer exists: {}",
            rec.path
        )));
    }
    let items = discover_workflows(&root)
        .iter()
        .map(|wf| wf.to_summary())
        .collect();
    Ok(Json(WorkflowListResponse { items }))
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/workflows/{workflow_id}",
    tag = "Workflows",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("workflow_id" = String, Path, description = "Opaque base64url workflow identifier")
    ),
    responses(
        (status = 200, description = "Workflow definition and job topology", body = WorkflowDetail),
        (status = 404, description = "Project or workflow not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_workflow(
    state: Inject<AppState>,
    Params((project_id, workflow_id)): Params<(String, String)>,
) -> ApiResult<Json<WorkflowDetail>> {
    let rec = state
        .db
        .get_project(&project_id)?
        .ok_or_else(|| ApiError::not_found(format!("Project not found: {project_id}")))?;
    let root = PathBuf::from(&rec.path);
    let wf = find_workflow(&root, &workflow_id)
        .ok_or_else(|| ApiError::not_found(format!("Workflow not found: {workflow_id}")))?;
    Ok(Json(wf.to_detail()))
}

#[utoipa::path(
    post,
    path = "/projects/{project_id}/workflows/{workflow_id}/validate",
    tag = "Workflows",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("workflow_id" = String, Path, description = "Opaque base64url workflow identifier")
    ),
    request_body = WorkflowValidationRequest,
    responses(
        (status = 200, description = "Workflow syntax, structure, and DAG validation result", body = WorkflowValidationResponse),
        (status = 404, description = "Project or workflow not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn validate_workflow(
    state: Inject<AppState>,
    Params((project_id, workflow_id)): Params<(String, String)>,
    body: Option<JsonBody<WorkflowValidationRequest>>,
) -> ApiResult<Json<WorkflowValidationResponse>> {
    let rec = state
        .db
        .get_project(&project_id)?
        .ok_or_else(|| ApiError::not_found(format!("Project not found: {project_id}")))?;
    let root = PathBuf::from(&rec.path);
    let wf = find_workflow(&root, &workflow_id)
        .ok_or_else(|| ApiError::not_found(format!("Workflow not found: {workflow_id}")))?;

    let raw_yaml = match body.and_then(|JsonBody(req)| req.raw_yaml) {
        Some(override_yaml) => override_yaml,
        None => std::fs::read_to_string(&wf.abs_path)?,
    };

    Ok(Json(validate_workflow_yaml(&raw_yaml)))
}

#[utoipa::path(
    post,
    path = "/projects/{project_id}/workflows/{workflow_id}/run",
    tag = "Workflows",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("workflow_id" = String, Path, description = "Opaque base64url workflow identifier")
    ),
    request_body = RunWorkflowRequest,
    responses(
        (status = 202, description = "Workflow run scheduled", body = RunSummary),
        (status = 404, description = "Project or workflow not found", body = crate::error::ErrorResponse),
        (status = 422, description = "Workflow cannot be parsed", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn run_workflow(
    state: Inject<AppState>,
    Params((project_id, workflow_id)): Params<(String, String)>,
    body: Option<JsonBody<RunWorkflowRequest>>,
) -> ApiResult<Response> {
    let req = body.map(|JsonBody(r)| r).unwrap_or_default();
    let summary =
        start_workflow_run(&state, project_id, &workflow_id, req.event, req.inputs).await?;
    Ok(Json(summary).with_status(StatusCode::ACCEPTED))
}

pub fn validate_workflow_yaml(raw_yaml: &str) -> WorkflowValidationResponse {
    let workflow = match WorkflowParser::parse_yaml(raw_yaml, None) {
        Ok(wf) => wf,
        Err(err) => {
            return WorkflowValidationResponse {
                valid: false,
                errors: vec![err.to_string()],
                warnings: Vec::new(),
                layers: Vec::new(),
                job_count: 0,
                step_count: 0,
            };
        }
    };

    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    if workflow.jobs.is_empty() {
        errors.push("Workflow must define at least one job under `jobs:`.".to_string());
    }

    let mut step_count = 0usize;
    let mut job_ids: Vec<&String> = workflow.jobs.keys().collect();
    job_ids.sort();

    for job_id in job_ids {
        let job = &workflow.jobs[job_id];
        if job.steps.is_empty() {
            errors.push(format!("Job `{job_id}` must define at least one step."));
        }
        for (idx, step) in job.steps.iter().enumerate() {
            step_count += 1;
            let has_uses = step.uses.as_deref().is_some_and(|s| !s.trim().is_empty());
            let has_run = step.run.as_deref().is_some_and(|s| !s.trim().is_empty());
            if has_uses && has_run {
                errors.push(format!(
                    "Job `{job_id}` step #{} defines both `uses` and `run`; choose only one.",
                    idx + 1
                ));
            } else if !has_uses && !has_run {
                errors.push(format!(
                    "Job `{job_id}` step #{} must define either `uses` or `run`.",
                    idx + 1
                ));
            }
        }
        if let Some(needs) = &job.needs {
            for dep in needs {
                if !workflow.jobs.contains_key(dep) {
                    errors.push(format!(
                        "Job `{job_id}` depends on unknown job `{dep}` in `needs`."
                    ));
                }
            }
        }
    }

    if workflow.on.workflow_dispatch.is_none() {
        warnings.push(
            "Workflow does not declare `on.workflow_dispatch`; manual runs from Studio will use default inputs."
                .to_string(),
        );
    }

    let layers = match JobScheduler::new(&workflow).resolve_parallel_layers() {
        Ok(mut resolved) => {
            for layer in &mut resolved {
                layer.sort();
            }
            resolved
        }
        Err(err) => {
            errors.push(format!("Invalid job dependency DAG: {err}"));
            Vec::new()
        }
    };

    WorkflowValidationResponse {
        valid: errors.is_empty(),
        errors,
        warnings,
        layers,
        job_count: workflow.jobs.len(),
        step_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_multi_stage_dag_and_computes_layers() {
        let yaml = r#"
name: Release Pipeline
on:
  workflow_dispatch:
    inputs:
      channel:
        type: choice
        options: [beta, stable]
jobs:
  build_mac:
    runs-on: macos-latest
    steps:
      - run: echo mac
  build_win:
    runs-on: windows-latest
    steps:
      - run: echo win
  publish:
    needs: [build_mac, build_win]
    runs-on: ubuntu-latest
    steps:
      - uses: fastforgedev/actions/publish@main
"#;
        let res = validate_workflow_yaml(yaml);
        assert!(res.valid, "errors: {:?}", res.errors);
        assert_eq!(res.job_count, 3);
        assert_eq!(res.step_count, 3);
        assert_eq!(
            res.layers,
            vec![
                vec!["build_mac".to_string(), "build_win".to_string()],
                vec!["publish".to_string()],
            ]
        );
        assert!(res.warnings.is_empty());
    }

    #[test]
    fn detects_cycles_and_unknown_needs() {
        let cyclic = r#"
name: Cyclic
on:
  workflow_dispatch:
jobs:
  a:
    needs: [b]
    steps:
      - run: echo a
  b:
    needs: [a]
    steps:
      - run: echo b
"#;
        let res = validate_workflow_yaml(cyclic);
        assert!(!res.valid);
        assert!(!res.errors.is_empty());

        let unknown = r#"
name: Unknown Dep
on:
  push:
jobs:
  deploy:
    needs: [missing_build]
    steps:
      - run: echo deploy
"#;
        let res = validate_workflow_yaml(unknown);
        assert!(!res.valid);
        assert!(res.errors.iter().any(|e| e.contains("missing_build")));
        assert!(!res.warnings.is_empty());
    }
}
