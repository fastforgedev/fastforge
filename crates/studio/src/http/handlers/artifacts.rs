use std::path::PathBuf;

use laravel::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use laravel::prelude::*;

use crate::dto::Artifact;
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
