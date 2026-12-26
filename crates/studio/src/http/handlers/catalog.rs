use std::path::PathBuf;

use laravel::axum::Json as JsonBody;
use laravel::axum::extract::Query;
use laravel::http::NoContent;
use laravel::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use laravel::prelude::*;
use serde::Deserialize;
use utoipa::IntoParams;

use crate::catalog::{
    CatalogScreenshotRef, delete_catalog_screenshot, load_store_catalog,
    read_catalog_screenshot_bytes, reorder_catalog_screenshots, save_catalog_screenshot,
    save_store_catalog_locales, sync_store_catalog, translate_store_catalog,
};
use crate::dto::{
    CatalogScreenshotItem, CatalogSyncRequest, CatalogSyncResponse,
    ReorderCatalogScreenshotsRequest, ReorderCatalogScreenshotsResponse, StoreCatalogResponse,
    TranslateCatalogRequest, TranslateCatalogResponse, UpdateCatalogLocalesRequest,
    UploadCatalogScreenshotRequest,
};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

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

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct GetCatalogQuery {
    pub app: Option<String>,
    pub platform: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotFileQuery {
    pub app: String,
    pub locale: String,
    pub device_type: String,
    pub file_name: String,
    pub platform: Option<String>,
    pub version: Option<String>,
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/stores/{store_id}/catalog",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("store_id" = String, Path, description = "Store identifier (appstore, googleplay, appgallery, msstore)"),
        GetCatalogQuery
    ),
    responses(
        (status = 200, description = "Store catalog metadata, validation status, and screenshots", body = StoreCatalogResponse),
        (status = 404, description = "Project or store not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_store_catalog(
    state: Inject<AppState>,
    Params((project_id, store_id)): Params<(String, String)>,
    Query(query): Query<GetCatalogQuery>,
) -> ApiResult<Json<StoreCatalogResponse>> {
    let root = project_root_for(&state, &project_id)?;
    let catalog = load_store_catalog(
        &root,
        &store_id,
        query.app.as_deref(),
        query.platform.as_deref(),
        query.version.as_deref(),
    )?;
    Ok(Json(catalog))
}

#[utoipa::path(
    put,
    path = "/projects/{project_id}/stores/{store_id}/catalog/locales",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("store_id" = String, Path, description = "Store identifier")
    ),
    request_body = UpdateCatalogLocalesRequest,
    responses(
        (status = 200, description = "Updated store catalog with validation summary", body = StoreCatalogResponse),
        (status = 400, description = "Invalid input", body = crate::error::ErrorResponse),
        (status = 404, description = "Project or store not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn put_store_catalog_locales(
    state: Inject<AppState>,
    Params((project_id, store_id)): Params<(String, String)>,
    JsonBody(body): JsonBody<UpdateCatalogLocalesRequest>,
) -> ApiResult<Json<StoreCatalogResponse>> {
    let root = project_root_for(&state, &project_id)?;
    let catalog = save_store_catalog_locales(&root, &store_id, &body)?;
    Ok(Json(catalog))
}

#[utoipa::path(
    post,
    path = "/projects/{project_id}/stores/{store_id}/catalog/translate",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("store_id" = String, Path, description = "Store identifier")
    ),
    request_body = TranslateCatalogRequest,
    responses(
        (status = 200, description = "Batch translation result or character-limit-aware prompt export", body = TranslateCatalogResponse),
        (status = 400, description = "Invalid input", body = crate::error::ErrorResponse),
        (status = 422, description = "Upstream translation API error", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn translate_store_catalog_locales(
    state: Inject<AppState>,
    Params((project_id, store_id)): Params<(String, String)>,
    JsonBody(body): JsonBody<TranslateCatalogRequest>,
) -> ApiResult<Json<TranslateCatalogResponse>> {
    let root = project_root_for(&state, &project_id)?;
    let result = translate_store_catalog(&root, &store_id, &body).await?;
    Ok(Json(result))
}

#[utoipa::path(
    post,
    path = "/projects/{project_id}/stores/{store_id}/catalog/screenshots",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("store_id" = String, Path, description = "Store identifier")
    ),
    request_body = UploadCatalogScreenshotRequest,
    responses(
        (status = 200, description = "Saved catalog screenshot metadata", body = CatalogScreenshotItem),
        (status = 400, description = "Invalid image payload or path", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn upload_store_catalog_screenshot(
    state: Inject<AppState>,
    Params((project_id, store_id)): Params<(String, String)>,
    JsonBody(body): JsonBody<UploadCatalogScreenshotRequest>,
) -> ApiResult<Json<CatalogScreenshotItem>> {
    let root = project_root_for(&state, &project_id)?;
    let item = save_catalog_screenshot(&root, &store_id, &body)?;
    Ok(Json(item))
}

#[utoipa::path(
    put,
    path = "/projects/{project_id}/stores/{store_id}/catalog/screenshots/order",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("store_id" = String, Path, description = "Store identifier")
    ),
    request_body = ReorderCatalogScreenshotsRequest,
    responses(
        (status = 200, description = "Reordered screenshots with updated numeric prefixes", body = ReorderCatalogScreenshotsResponse),
        (status = 400, description = "Invalid reorder payload", body = crate::error::ErrorResponse),
        (status = 404, description = "Screenshot directory not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn reorder_store_catalog_screenshots(
    state: Inject<AppState>,
    Params((project_id, store_id)): Params<(String, String)>,
    JsonBody(body): JsonBody<ReorderCatalogScreenshotsRequest>,
) -> ApiResult<Json<ReorderCatalogScreenshotsResponse>> {
    let root = project_root_for(&state, &project_id)?;
    let result = reorder_catalog_screenshots(&root, &store_id, &body)?;
    Ok(Json(result))
}

#[utoipa::path(
    delete,
    path = "/projects/{project_id}/stores/{store_id}/catalog/screenshots",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("store_id" = String, Path, description = "Store identifier"),
        ScreenshotFileQuery
    ),
    responses(
        (status = 204, description = "Screenshot removed"),
        (status = 404, description = "Screenshot not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn delete_store_catalog_screenshot(
    state: Inject<AppState>,
    Params((project_id, store_id)): Params<(String, String)>,
    Query(query): Query<ScreenshotFileQuery>,
) -> ApiResult<NoContent> {
    let root = project_root_for(&state, &project_id)?;
    delete_catalog_screenshot(
        &root,
        &store_id,
        CatalogScreenshotRef {
            app_id: &query.app,
            platform: query.platform.as_deref(),
            version: query.version.as_deref(),
            locale: &query.locale,
            device_type: &query.device_type,
            file_name: &query.file_name,
        },
    )?;
    Ok(NoContent)
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/stores/{store_id}/catalog/screenshots/content",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("store_id" = String, Path, description = "Store identifier"),
        ScreenshotFileQuery
    ),
    responses(
        (status = 200, description = "Raw screenshot image bytes", content_type = "image/png"),
        (status = 404, description = "Screenshot not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_store_catalog_screenshot_content(
    state: Inject<AppState>,
    Params((project_id, store_id)): Params<(String, String)>,
    Query(query): Query<ScreenshotFileQuery>,
) -> ApiResult<Response> {
    let root = project_root_for(&state, &project_id)?;
    let (bytes, mime_type) = read_catalog_screenshot_bytes(
        &root,
        &store_id,
        CatalogScreenshotRef {
            app_id: &query.app,
            platform: query.platform.as_deref(),
            version: query.version.as_deref(),
            locale: &query.locale,
            device_type: &query.device_type,
            file_name: &query.file_name,
        },
    )?;
    Ok(Response::new(bytes)
        .with_header(CONTENT_TYPE, mime_type)
        .with_header(CACHE_CONTROL, "no-store"))
}

#[utoipa::path(
    post,
    path = "/projects/{project_id}/stores/{store_id}/catalog/sync",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("store_id" = String, Path, description = "Store identifier")
    ),
    request_body = CatalogSyncRequest,
    responses(
        (status = 200, description = "Store catalog CLI pull/push execution outcome", body = CatalogSyncResponse),
        (status = 400, description = "Invalid input", body = crate::error::ErrorResponse),
        (status = 404, description = "Project or store not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn sync_store_catalog_action(
    state: Inject<AppState>,
    Params((project_id, store_id)): Params<(String, String)>,
    JsonBody(body): JsonBody<CatalogSyncRequest>,
) -> ApiResult<Json<CatalogSyncResponse>> {
    let root = project_root_for(&state, &project_id)?;
    let result = sync_store_catalog(&root, &store_id, &body).await?;
    Ok(Json(result))
}
