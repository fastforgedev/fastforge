use std::path::PathBuf;

use chrono::Utc;
use laravel::axum::Json as JsonBody;
use laravel::axum::extract::Query;
use laravel::http::NoContent;
use laravel::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use laravel::prelude::*;
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::artifact_analyzer::{
    analyze_artifact, diff_analyses, discover_project_artifacts, resolve_artifact_inside_project,
};
use crate::dto::{
    AnalyzeProjectArtifactRequest, AnalyzeProjectArtifactResponse, Artifact,
    ArtifactAnalysisDetail, ArtifactDiffResponse, ProjectArtifactsResponse,
};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

#[utoipa::path(
    get,
    path = "/artifacts/{artifact_id}",
    tag = "Artifacts",
    security(("bearer_auth" = [])),
    params(
        ("artifact_id" = String, Path, description = "Artifact identifier")
    ),
    responses(
        (status = 200, description = "Artifact metadata", body = Artifact),
        (status = 404, description = "Artifact not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_artifact(
    state: Inject<AppState>,
    Params(artifact_id): Params<String>,
) -> ApiResult<Json<Artifact>> {
    let artifact = state
        .db
        .get_artifact(&artifact_id)?
        .ok_or_else(|| ApiError::not_found(format!("Artifact not found: {artifact_id}")))?;
    Ok(Json(artifact))
}

#[utoipa::path(
    get,
    path = "/artifacts/{artifact_id}/content",
    tag = "Artifacts",
    security(("bearer_auth" = [])),
    params(
        ("artifact_id" = String, Path, description = "Artifact identifier")
    ),
    responses(
        (status = 200, description = "Raw artifact binary content", content_type = "application/octet-stream"),
        (status = 404, description = "Artifact not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_artifact_content(
    state: Inject<AppState>,
    Params(artifact_id): Params<String>,
) -> ApiResult<Response> {
    let artifact = state
        .db
        .get_artifact(&artifact_id)?
        .ok_or_else(|| ApiError::not_found(format!("Artifact not found: {artifact_id}")))?;
    let path = PathBuf::from(&artifact.path);
    if !path.is_file() {
        return Err(ApiError::not_found(format!(
            "Artifact file no longer exists on disk: {}",
            artifact.path
        )));
    }
    let bytes = tokio::fs::read(&path).await?;
    let disposition = format!(
        "attachment; filename=\"{}\"",
        artifact.name.replace('"', "_")
    );
    Ok(Response::new(bytes)
        .with_header(CONTENT_TYPE, artifact.mime_type)
        .with_header(CONTENT_DISPOSITION, disposition))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactDiffQuery {
    pub base: String,
    pub head: String,
}

fn project_root_for(state: &AppState, project_id: &str) -> ApiResult<PathBuf> {
    let rec = state
        .db
        .get_project(project_id)?
        .ok_or_else(|| ApiError::not_found(format!("Project not found: {project_id}")))?;
    let root = PathBuf::from(&rec.path);
    if !root.is_dir() {
        return Err(ApiError::unprocessable(format!(
            "Project directory no longer exists: {}",
            rec.path
        )));
    }
    Ok(root)
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/artifacts",
    tag = "Artifacts",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    responses(
        (status = 200, description = "Discovered dist/ artifacts and persisted analysis history", body = ProjectArtifactsResponse),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn list_project_artifacts(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
) -> ApiResult<Json<ProjectArtifactsResponse>> {
    let root = project_root_for(&state, &project_id)?;
    let discovered = tokio::task::spawn_blocking(move || discover_project_artifacts(&root))
        .await
        .map_err(|e| ApiError::internal(format!("Artifact discovery failed: {e}")))?;
    let analyses = state.db.list_artifact_analyses(&project_id, 100)?;
    Ok(Json(ProjectArtifactsResponse {
        project_id,
        discovered,
        analyses,
    }))
}

#[utoipa::path(
    post,
    path = "/projects/{project_id}/artifacts/analyze",
    tag = "Artifacts",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    request_body = AnalyzeProjectArtifactRequest,
    responses(
        (status = 200, description = "Persisted artifact analysis report(s)", body = AnalyzeProjectArtifactResponse),
        (status = 400, description = "Invalid artifact path", body = crate::error::ErrorResponse),
        (status = 404, description = "Project or artifact not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn analyze_project_artifact(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
    body: Option<JsonBody<AnalyzeProjectArtifactRequest>>,
) -> ApiResult<Json<AnalyzeProjectArtifactResponse>> {
    let root = project_root_for(&state, &project_id)?;
    let req = body.map(|JsonBody(r)| r).unwrap_or_default();

    let targets: Vec<PathBuf> =
        if let Some(raw_path) = req.path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            vec![resolve_artifact_inside_project(&root, raw_path)?]
        } else {
            let root_clone = root.clone();
            let discovered =
                tokio::task::spawn_blocking(move || discover_project_artifacts(&root_clone))
                    .await
                    .map_err(|e| ApiError::internal(format!("Artifact discovery failed: {e}")))?;
            let mut paths = Vec::new();
            for item in discovered {
                if let Ok(resolved) = resolve_artifact_inside_project(&root, &item.rel_path) {
                    paths.push(resolved);
                }
                if !req.analyze_all && !paths.is_empty() {
                    break;
                }
            }
            if paths.is_empty() {
                return Err(ApiError::not_found(
                    "No distributable artifacts found under dist/".to_string(),
                ));
            }
            paths
        };

    let root_for_work = root.clone();
    let normalized_items = tokio::task::spawn_blocking(move || {
        let mut results = Vec::with_capacity(targets.len());
        for target in &targets {
            results.push(analyze_artifact(&root_for_work, target)?);
        }
        Ok::<_, ApiError>(results)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Artifact analysis task failed: {e}")))??;

    let mut persisted = Vec::with_capacity(normalized_items.len());
    for item in normalized_items {
        let detail = ArtifactAnalysisDetail {
            id: Uuid::new_v4().to_string(),
            project_id: project_id.clone(),
            artifact_name: item.artifact_name,
            artifact_path: item.artifact_path,
            platform: item.platform,
            format: item.format,
            app_name: item.app_name,
            identifier: item.identifier,
            version: item.version,
            build_number: item.build_number,
            size_bytes: item.size_bytes,
            uncompressed_bytes: item.uncompressed_bytes,
            sha256: item.sha256,
            size_breakdown: item.size_breakdown,
            largest_files: item.largest_files,
            tech_stack: item.tech_stack,
            components: item.components,
            permissions: item.permissions,
            signing: item.signing,
            raw_report: item.raw_report,
            created_at: Utc::now().to_rfc3339(),
        };
        state.db.insert_artifact_analysis(&detail)?;
        persisted.push(detail);
    }

    Ok(Json(AnalyzeProjectArtifactResponse { items: persisted }))
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/artifacts/analyses/{analysis_id}",
    tag = "Artifacts",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("analysis_id" = String, Path, description = "Persisted analysis identifier")
    ),
    responses(
        (status = 200, description = "Detailed artifact analysis snapshot", body = ArtifactAnalysisDetail),
        (status = 404, description = "Project or analysis not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_artifact_analysis(
    state: Inject<AppState>,
    Params((project_id, analysis_id)): Params<(String, String)>,
) -> ApiResult<Json<ArtifactAnalysisDetail>> {
    let detail = state
        .db
        .get_artifact_analysis(&project_id, &analysis_id)?
        .ok_or_else(|| {
            ApiError::not_found(format!("Artifact analysis not found: {analysis_id}"))
        })?;
    Ok(Json(detail))
}

#[utoipa::path(
    delete,
    path = "/projects/{project_id}/artifacts/analyses/{analysis_id}",
    tag = "Artifacts",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("analysis_id" = String, Path, description = "Persisted analysis identifier")
    ),
    responses(
        (status = 204, description = "Analysis snapshot deleted"),
        (status = 404, description = "Project or analysis not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn delete_artifact_analysis(
    state: Inject<AppState>,
    Params((project_id, analysis_id)): Params<(String, String)>,
) -> ApiResult<NoContent> {
    if !state
        .db
        .delete_artifact_analysis(&project_id, &analysis_id)?
    {
        return Err(ApiError::not_found(format!(
            "Artifact analysis not found: {analysis_id}"
        )));
    }
    Ok(NoContent)
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/artifacts/diff",
    tag = "Artifacts",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ArtifactDiffQuery
    ),
    responses(
        (status = 200, description = "Side-by-side comparison of two artifact analysis snapshots", body = ArtifactDiffResponse),
        (status = 404, description = "Project or analysis not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn diff_project_artifacts(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
    Query(query): Query<ArtifactDiffQuery>,
) -> ApiResult<Json<ArtifactDiffResponse>> {
    let base = state
        .db
        .get_artifact_analysis(&project_id, &query.base)?
        .ok_or_else(|| ApiError::not_found(format!("Base analysis not found: {}", query.base)))?;
    let head = state
        .db
        .get_artifact_analysis(&project_id, &query.head)?
        .ok_or_else(|| ApiError::not_found(format!("Head analysis not found: {}", query.head)))?;
    Ok(Json(diff_analyses(&base, &head)))
}
