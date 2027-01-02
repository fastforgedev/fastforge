use laravel::routing::Router;

use crate::http::handlers::{
    artifacts, catalog, projects, runs, settings, stores, system, workflows,
};

/// Registers all strictly RESTful Studio API routes (no `/v1` or `/api` prefix).
pub fn routes(route: &mut Router) {
    // System metadata & OpenAPI
    route.get("/health", system::get_health);
    route.get("/meta", system::get_meta);
    route.get("/openapi.json", system::get_openapi_json);
    route.get("/openapi.yaml", system::get_openapi_yaml);

    // Projects
    route.get("/projects", projects::list_projects);
    route.post("/projects", projects::create_project);
    route.get("/projects/{project_id}", projects::get_project);
    route.patch("/projects/{project_id}", projects::update_project);
    route.delete("/projects/{project_id}", projects::delete_project);
    route.get(
        "/projects/{project_id}/analysis",
        projects::get_project_analysis,
    );
    route.get(
        "/projects/{project_id}/diagnostics",
        projects::get_project_diagnostics,
    );

    // Project Settings (Config, Packaging, Signing)
    route.get(
        "/projects/{project_id}/config",
        settings::get_project_config,
    );
    route.put(
        "/projects/{project_id}/config",
        settings::put_project_config,
    );
    route.get(
        "/projects/{project_id}/packaging",
        settings::list_packaging_configs,
    );
    route.put(
        "/projects/{project_id}/packaging/{platform}/{format}",
        settings::put_packaging_config,
    );
    route.get(
        "/projects/{project_id}/signing",
        settings::get_project_signing,
    );

    // Distribution Stores
    route.get("/projects/{project_id}/stores", stores::list_project_stores);
    route.get(
        "/projects/{project_id}/stores/{store_id}",
        stores::get_project_store,
    );
    route.get(
        "/projects/{project_id}/stores/{store_id}/apps",
        stores::list_project_store_apps,
    );
    route.post(
        "/projects/{project_id}/stores/{store_id}/verifications",
        stores::create_project_store_verification,
    );

    // Store Catalog Editor
    route.get(
        "/projects/{project_id}/stores/{store_id}/catalog",
        catalog::get_store_catalog,
    );
    route.put(
        "/projects/{project_id}/stores/{store_id}/catalog/locales",
        catalog::put_store_catalog_locales,
    );
    route.post(
        "/projects/{project_id}/stores/{store_id}/catalog/translate",
        catalog::translate_store_catalog_locales,
    );
    route.post(
        "/projects/{project_id}/stores/{store_id}/catalog/screenshots",
        catalog::upload_store_catalog_screenshot,
    );
    route.put(
        "/projects/{project_id}/stores/{store_id}/catalog/screenshots/order",
        catalog::reorder_store_catalog_screenshots,
    );
    route.delete(
        "/projects/{project_id}/stores/{store_id}/catalog/screenshots",
        catalog::delete_store_catalog_screenshot,
    );
    route.get(
        "/projects/{project_id}/stores/{store_id}/catalog/screenshots/content",
        catalog::get_store_catalog_screenshot_content,
    );
    route.post(
        "/projects/{project_id}/stores/{store_id}/catalog/sync",
        catalog::sync_store_catalog_action,
    );

    // Workflows
    route.get(
        "/projects/{project_id}/workflows",
        workflows::list_workflows,
    );
    route.get(
        "/projects/{project_id}/workflows/{workflow_id}",
        workflows::get_workflow,
    );

    // Runs
    route.get("/projects/{project_id}/runs", runs::list_project_runs);
    route.post("/projects/{project_id}/runs", runs::create_project_run);
    route.get("/runs/{run_id}", runs::get_run);
    route.patch("/runs/{run_id}", runs::update_run);
    route.delete("/runs/{run_id}", runs::delete_run);
    route.get("/runs/{run_id}/logs", runs::get_run_logs);
    route.get("/runs/{run_id}/events", runs::stream_run_events);
    route.get("/runs/{run_id}/artifacts", runs::list_run_artifacts);

    // Artifacts
    route.get("/artifacts/{artifact_id}", artifacts::get_artifact);
    route.get(
        "/artifacts/{artifact_id}/content",
        artifacts::get_artifact_content,
    );
}
