use std::path::PathBuf;

use laravel::prelude::*;

use crate::discovery::{discover_workflows, find_workflow};
use crate::dto::{WorkflowDetail, WorkflowListResponse};
use crate::error::{ApiError, ApiResult};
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
