use laravel::http::header::CONTENT_TYPE;
use laravel::prelude::*;

use crate::dto::{HealthResponse, MetaResponse};
use crate::openapi::{openapi_json, openapi_yaml};
use crate::state::AppState;

#[utoipa::path(
    get,
    path = "/health",
    tag = "System",
    responses(
        (status = 200, description = "Service is healthy", body = HealthResponse)
    )
)]
pub async fn get_health(state: Inject<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: state.fastforge_version.clone(),
    })
}

#[utoipa::path(
    get,
    path = "/meta",
    tag = "System",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Host and Studio runtime metadata", body = MetaResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_meta(state: Inject<AppState>) -> Json<MetaResponse> {
    Json(MetaResponse {
        fastforge_version: state.fastforge_version.clone(),
        studio_version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        studio_home: state.studio_home.display().to_string(),
        default_cwd: state.default_cwd.as_ref().map(|p| p.display().to_string()),
    })
}

pub async fn get_openapi_json() -> Response {
    Response::new(openapi_json()).with_header(CONTENT_TYPE, "application/json; charset=utf-8")
}

pub async fn get_openapi_yaml() -> Response {
    Response::new(openapi_yaml()).with_header(CONTENT_TYPE, "application/yaml; charset=utf-8")
}
