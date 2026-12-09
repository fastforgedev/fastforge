use std::path::{Path, PathBuf};

use fastforge_engine::doctor::{CheckStatus, DoctorOptions};
use laravel::axum::Json as JsonBody;
use laravel::http::{Created, NoContent};
use laravel::prelude::*;

use crate::db::ProjectRecord;
use crate::discovery::discover_workflows;
use crate::dto::{
    CreateProjectRequest, DiagnosticGroup, DiagnosticItem, DiagnosticStatus, DiagnosticSummary,
    Project, ProjectAnalysisResponse, ProjectDiagnosticsResponse, ProjectListResponse,
    UpdateProjectRequest,
};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

#[utoipa::path(
    get,
    path = "/projects",
    tag = "Projects",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "List registered projects", body = ProjectListResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn list_projects(state: Inject<AppState>) -> ApiResult<Json<ProjectListResponse>> {
    let records = state.db.list_projects()?;
    let mut items = Vec::with_capacity(records.len());
    for rec in records {
        items.push(hydrate_project(&state, rec)?);
    }
    Ok(Json(ProjectListResponse { items }))
}

#[utoipa::path(
    post,
    path = "/projects",
    tag = "Projects",
    security(("bearer_auth" = [])),
    request_body = CreateProjectRequest,
    responses(
        (status = 201, description = "Project registered", body = Project),
        (status = 400, description = "Invalid project directory", body = crate::error::ErrorResponse),
        (status = 409, description = "Project already registered", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn create_project(
    state: Inject<AppState>,
    JsonBody(req): JsonBody<CreateProjectRequest>,
) -> ApiResult<Created<Project>> {
    let raw_path = req.path.trim();
    if raw_path.is_empty() {
        return Err(ApiError::bad_request("Project path must not be empty"));
    }
    let dir = PathBuf::from(raw_path);
    if !dir.is_dir() {
        return Err(ApiError::bad_request(format!(
            "Directory does not exist: {}",
            dir.display()
        )));
    }
    let canonical = std::fs::canonicalize(&dir).unwrap_or(dir);
    let canonical_str = canonical.display().to_string();

    let (builders, _platforms) = detect_project_metadata(&canonical, &state.fastforge_version);
    let framework = builders.first().cloned();
    let name = req
        .name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            canonical
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| canonical_str.clone())
        });

    let rec = state
        .db
        .create_project(&name, &canonical_str, framework.as_deref())?;
    let project = hydrate_project(&state, rec)?;
    Ok(Created(project))
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}",
    tag = "Projects",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    responses(
        (status = 200, description = "Project details", body = Project),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_project(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
) -> ApiResult<Json<Project>> {
    let rec = state
        .db
        .get_project(&project_id)?
        .ok_or_else(|| ApiError::not_found(format!("Project not found: {project_id}")))?;
    Ok(Json(hydrate_project(&state, rec)?))
}

#[utoipa::path(
    patch,
    path = "/projects/{project_id}",
    tag = "Projects",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    request_body = UpdateProjectRequest,
    responses(
        (status = 200, description = "Project updated", body = Project),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn update_project(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
    JsonBody(req): JsonBody<UpdateProjectRequest>,
) -> ApiResult<Json<Project>> {
    let name = req.name.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let rec = state
        .db
        .update_project(&project_id, name, None, req.touch_opened.unwrap_or(false))?
        .ok_or_else(|| ApiError::not_found(format!("Project not found: {project_id}")))?;
    Ok(Json(hydrate_project(&state, rec)?))
}

#[utoipa::path(
    delete,
    path = "/projects/{project_id}",
    tag = "Projects",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    responses(
        (status = 204, description = "Project unregistered"),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn delete_project(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
) -> ApiResult<NoContent> {
    if !state.db.delete_project(&project_id)? {
        return Err(ApiError::not_found(format!(
            "Project not found: {project_id}"
        )));
    }
    Ok(NoContent)
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/analysis",
    tag = "Projects",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    responses(
        (status = 200, description = "Detected project metadata and configuration", body = ProjectAnalysisResponse),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_project_analysis(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
) -> ApiResult<Json<ProjectAnalysisResponse>> {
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

    let options = DoctorOptions {
        fastforge_version: state.fastforge_version.clone(),
        cwd: root.clone(),
        ..DoctorOptions::default()
    };
    let (info, _) = fastforge_engine::doctor::checks::environment::check(&options);
    let workflow_count = discover_workflows(&root).len();
    let framework = info.builders.first().cloned();

    Ok(Json(ProjectAnalysisResponse {
        project_id,
        root: info.root,
        framework,
        builders: info.builders,
        platforms: info.platforms,
        config_path: info.config_path,
        config_valid: info.config_valid,
        configured_stores: info.configured_stores,
        workflow_count,
    }))
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/diagnostics",
    tag = "Projects",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    responses(
        (status = 200, description = "Environment and toolchain diagnostics report", body = ProjectDiagnosticsResponse),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_project_diagnostics(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
) -> ApiResult<Json<ProjectDiagnosticsResponse>> {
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

    let version = state.fastforge_version.clone();
    let report = tokio::task::spawn_blocking(move || {
        let options = DoctorOptions {
            fastforge_version: version,
            cwd: root,
            ..DoctorOptions::default()
        };
        fastforge_engine::doctor::run(&options)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Doctor task failed: {e}")))?;

    let groups = report
        .groups
        .into_iter()
        .map(|g| DiagnosticGroup {
            id: g.id,
            title: g.title,
            status: map_status(g.status),
            items: g
                .items
                .into_iter()
                .map(|i| DiagnosticItem {
                    name: i.name,
                    status: map_status(i.status),
                    summary: i.summary,
                    version: i.version,
                    path: i.path,
                    hint: i.hint,
                    details: i.details,
                })
                .collect(),
        })
        .collect();

    Ok(Json(ProjectDiagnosticsResponse {
        project_id,
        fastforge_version: report.fastforge_version,
        os: report.os,
        arch: report.arch,
        groups,
        summary: DiagnosticSummary {
            passed: report.summary.passed,
            warnings: report.summary.warnings,
            errors: report.summary.errors,
        },
    }))
}

fn map_status(s: CheckStatus) -> DiagnosticStatus {
    match s {
        CheckStatus::Ok => DiagnosticStatus::Ok,
        CheckStatus::Warn => DiagnosticStatus::Warn,
        CheckStatus::Error => DiagnosticStatus::Error,
    }
}

fn detect_project_metadata(root: &Path, fastforge_version: &str) -> (Vec<String>, Vec<String>) {
    if !root.is_dir() {
        return (Vec::new(), Vec::new());
    }
    let options = DoctorOptions {
        fastforge_version: fastforge_version.to_string(),
        cwd: root.to_path_buf(),
        ..DoctorOptions::default()
    };
    let (info, _) = fastforge_engine::doctor::checks::environment::check(&options);
    (info.builders, info.platforms)
}

pub(crate) fn hydrate_project(state: &AppState, rec: ProjectRecord) -> ApiResult<Project> {
    let root = Path::new(&rec.path);
    let exists = root.is_dir();
    let (builders, platforms) = if exists {
        detect_project_metadata(root, &state.fastforge_version)
    } else {
        (Vec::new(), Vec::new())
    };
    let has_config = exists && root.join(".fastforge").join("config.yaml").is_file();
    let last_run = state.db.latest_run_for_project(&rec.id)?;
    let framework = rec.framework.or_else(|| builders.first().cloned());

    Ok(Project {
        id: rec.id,
        name: rec.name,
        path: rec.path,
        exists,
        framework,
        builders,
        platforms,
        has_config,
        last_run,
        last_opened_at: rec.last_opened_at,
        created_at: rec.created_at,
        updated_at: rec.updated_at,
    })
}
