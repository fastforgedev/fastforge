use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use fastforge_studio::db::StudioDb;
use fastforge_studio::dto::{
    AnalyzeProjectArtifactRequest, AnalyzeProjectArtifactResponse, Artifact,
    ArtifactAnalysisDetail, ArtifactDiffResponse, ArtifactListResponse, CreateProjectRequest,
    CreateRunRequest, HealthResponse, MetaResponse, PackagingConfigItem,
    PackagingConfigListResponse, Project, ProjectAnalysisResponse, ProjectArtifactsResponse,
    ProjectConfigResponse, ProjectDiagnosticsResponse, ProjectListResponse, ProjectSigningResponse,
    RunDetail, RunKind, RunListResponse, RunLogsResponse, RunStatus, RunSummary, SigningStatus,
    StepStatus, StoreAppListResponse, StoreCredentialStatus, StoreDetail, StoreListResponse,
    StoreVerificationResponse, StoreVerificationStatus, UpdatePackagingConfigRequest,
    UpdateProjectConfigRequest, UpdateProjectRequest, UpdateRunRequest, WorkflowDetail,
    WorkflowListResponse,
};
use fastforge_studio::openapi::{openapi_spec, openapi_yaml};
use fastforge_studio::{
    StudioServerConfig, build_app_state, build_router, ensure_project_registered,
};
use http_body_util::BodyExt;
use laravel::axum;
use laravel::axum::body::Body;
use laravel::axum::http::{Method, Request, StatusCode, header};
use tempfile::TempDir;
use tower::ServiceExt;

const TEST_TOKEN: &str = "test-studio-secret-token";

fn setup_test_app() -> (TempDir, fastforge_studio::state::AppState, axum::Router) {
    let home = TempDir::new().expect("create studio home tempdir");
    let config = StudioServerConfig {
        host: "127.0.0.1".to_string(),
        port: 0,
        studio_home: home.path().to_path_buf(),
        auth_token: Some(TEST_TOKEN.to_string()),
        allowed_origins: vec!["https://custom.fastforge.dev".to_string()],
        fastforge_version: "0.7.2-test".to_string(),
        default_cwd: Some(home.path().to_path_buf()),
    };
    let state = build_app_state(&config).expect("build app state");
    let router = build_router(state.clone());
    (home, state, router)
}

async fn send_json<T: serde::de::DeserializeOwned>(
    router: &axum::Router,
    req: Request<Body>,
) -> (StatusCode, T) {
    let resp = router.clone().oneshot(req).await.expect("oneshot request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed: T = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        panic!(
            "Failed to parse JSON (status {status}): {e}\nBody: {}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, parsed)
}

fn authed_request(method: Method, uri: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {TEST_TOKEN}"))
}

fn create_sample_project_dir() -> TempDir {
    let dir = TempDir::new().expect("create project tempdir");
    let workflows_dir = dir.path().join(".fastforge").join("workflows");
    std::fs::create_dir_all(&workflows_dir).expect("create workflows dir");

    std::fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("write Cargo.toml");

    std::fs::write(
        workflows_dir.join("hello.yml"),
        r#"name: Hello Studio
on:
  workflow_dispatch:
    inputs:
      greeting:
        description: Greeting message
        required: false
        default: hello
        type: string
jobs:
  greet:
    name: Greet
    runs-on: local
    steps:
      - name: Say hello
        run: echo "studio-hello-output"
"#,
    )
    .expect("write hello.yml");

    std::fs::write(
        workflows_dir.join("broken.yml"),
        "name: Broken\non: [invalid: yaml: :\n",
    )
    .expect("write broken.yml");

    dir
}

fn write_slow_workflow(project_dir: &Path) {
    let workflows_dir = project_dir.join(".fastforge").join("workflows");
    std::fs::create_dir_all(&workflows_dir).expect("create workflows dir");
    std::fs::write(
        workflows_dir.join("slow.yml"),
        r#"name: Slow Workflow
on:
  workflow_dispatch:
jobs:
  wait:
    name: Wait
    runs-on: local
    steps:
      - name: Sleep
        run: sleep 30
"#,
    )
    .expect("write slow.yml");
}

#[test]
fn openapi_yaml_has_no_drift_and_no_v1_prefix() {
    let committed = include_str!("../openapi.yaml");
    let generated = openapi_yaml();
    assert_eq!(
        committed, generated,
        "crates/studio/openapi.yaml is out of date; run `cargo run -p fastforge_studio --bin export-openapi`"
    );

    let spec = openapi_spec();
    assert!(!spec.paths.paths.is_empty());
    for path in spec.paths.paths.keys() {
        assert!(
            !path.starts_with("/v1"),
            "OpenAPI path must not have /v1 prefix: {path}"
        );
    }
}

#[test]
fn sqlite_crud_projects_runs_steps_and_artifacts() {
    let home = TempDir::new().expect("temp home");
    let db = StudioDb::open(home.path()).expect("open db");
    assert!(home.path().join("db.sqlite3").is_file());

    // Create project
    let proj = db
        .create_project("Demo", "/tmp/demo", Some("rust"))
        .expect("create project");
    assert_eq!(proj.name, "Demo");
    assert_eq!(proj.framework.as_deref(), Some("rust"));

    // Duplicate path rejected with conflict
    let dup = db.create_project("Demo 2", "/tmp/demo", None);
    assert!(dup.is_err());

    // Update project
    let updated = db
        .update_project(&proj.id, Some("Demo Renamed"), Some("flutter"), true)
        .expect("update project")
        .expect("project exists");
    assert_eq!(updated.name, "Demo Renamed");
    assert_eq!(updated.framework.as_deref(), Some("flutter"));

    // Create run + step + artifact
    let run = db
        .create_run(
            &proj.id,
            RunKind::Workflow,
            "Build App",
            &serde_json::json!({"workflowId": "abc"}),
        )
        .expect("create run");
    assert_eq!(run.status, RunStatus::Queued);

    db.update_run_status(
        &run.id,
        RunStatus::Running,
        Some("2026-01-01T00:00:00Z"),
        None,
        None,
        None,
    )
    .expect("update run status");

    let step = db
        .upsert_step(
            &format!("{}:build:0", run.id),
            &run.id,
            "build",
            "Compile",
            StepStatus::Running,
            Some("2026-01-01T00:00:01Z"),
            None,
        )
        .expect("upsert step");
    assert_eq!(step.status, StepStatus::Running);

    let step_done = db
        .upsert_step(
            &format!("{}:build:0", run.id),
            &run.id,
            "build",
            "Compile",
            StepStatus::Success,
            None,
            Some("2026-01-01T00:00:05Z"),
        )
        .expect("upsert step done");
    assert_eq!(step_done.status, StepStatus::Success);
    assert_eq!(
        step_done.started_at.as_deref(),
        Some("2026-01-01T00:00:01Z")
    );
    assert_eq!(
        step_done.finished_at.as_deref(),
        Some("2026-01-01T00:00:05Z")
    );

    let artifact = Artifact {
        id: "art-1".to_string(),
        run_id: run.id.clone(),
        project_id: proj.id.clone(),
        name: "app.dmg".to_string(),
        path: "/tmp/app.dmg".to_string(),
        size_bytes: 1234,
        sha256: "deadbeef".to_string(),
        mime_type: "application/octet-stream".to_string(),
        created_at: "2026-01-01T00:00:06Z".to_string(),
    };
    db.insert_artifact(&artifact).expect("insert artifact");

    let detail = db.get_run(&run.id).expect("get run").expect("run exists");
    assert_eq!(detail.steps.len(), 1);
    assert_eq!(detail.artifacts.len(), 1);

    // Cascade delete project removes runs, steps, artifacts
    assert!(db.delete_project(&proj.id).expect("delete project"));
    assert!(
        db.get_run(&run.id)
            .expect("get run after cascade")
            .is_none()
    );
    assert!(
        db.get_artifact("art-1")
            .expect("get artifact after cascade")
            .is_none()
    );
}

#[tokio::test]
async fn cors_private_network_access_and_bearer_auth() {
    let (_home, _state, router) = setup_test_app();

    // 1. /health is public (no auth required) and accepts real Host headers (127.0.0.1 / localhost)
    for host in ["127.0.0.1:7391", "localhost:7391"] {
        let (status, health): (StatusCode, HealthResponse) = send_json(
            &router,
            Request::builder()
                .method(Method::GET)
                .uri("/health")
                .header(header::HOST, host)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(health.status, "ok");
        assert_eq!(health.version, "0.7.2-test");
    }

    // 2. /projects rejects missing token with 401
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/projects")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 3. /projects rejects wrong token with 401
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/projects")
                .header(header::AUTHORIZATION, "Bearer wrong-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 4. Query param ?token= works (for EventSource & artifact download)
    let (status, meta): (StatusCode, MetaResponse) = send_json(
        &router,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/meta?token={TEST_TOKEN}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(meta.fastforge_version, "0.7.2-test");

    // 5. CORS preflight from https://studio.fastforge.dev succeeds with Private Network header
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/projects")
                .header(header::ORIGIN, "https://studio.fastforge.dev")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        resp.headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("https://studio.fastforge.dev")
    );
    assert_eq!(
        resp.headers()
            .get("access-control-allow-private-network")
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );

    // 6. CORS preflight from localhost and custom allowed origin succeed
    for origin in ["http://localhost:5173", "https://custom.fastforge.dev"] {
        let resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::OPTIONS)
                    .uri("/projects")
                    .header(header::ORIGIN, origin)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            resp.headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .and_then(|v| v.to_str().ok()),
            Some(origin)
        );
    }

    // 7. Disallowed Origin is rejected with 401
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/projects")
                .header(header::ORIGIN, "https://evil.example.com")
                .header(header::AUTHORIZATION, format!("Bearer {TEST_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 8. /openapi.yaml is public and matches exported spec
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/openapi.yaml")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(String::from_utf8_lossy(&body), openapi_yaml());
}

#[tokio::test]
async fn projects_analysis_diagnostics_and_workflows_endpoints() {
    let (_home, state, router) = setup_test_app();
    let project_dir = create_sample_project_dir();

    // POST /projects with invalid directory -> 400
    let resp = router
        .clone()
        .oneshot(
            authed_request(Method::POST, "/projects")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&CreateProjectRequest {
                        path: "/nonexistent/fastforge-studio-dir-xyz".to_string(),
                        name: None,
                    })
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // POST /projects -> 201
    let (status, created): (StatusCode, Project) = send_json(
        &router,
        authed_request(Method::POST, "/projects")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&CreateProjectRequest {
                    path: project_dir.path().display().to_string(),
                    name: Some("Sample App".to_string()),
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created.name, "Sample App");
    assert!(created.exists);

    // ensure_project_registered returns existing id without duplicating
    let existing_id = ensure_project_registered(&state, project_dir.path(), false)
        .expect("ensure registered")
        .expect("id present");
    assert_eq!(existing_id, created.id);

    // GET /projects -> includes created project
    let (status, list): (StatusCode, ProjectListResponse) = send_json(
        &router,
        authed_request(Method::GET, "/projects")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.items.len(), 1);
    assert_eq!(list.items[0].id, created.id);

    // PATCH /projects/{id}
    let (status, patched): (StatusCode, Project) = send_json(
        &router,
        authed_request(Method::PATCH, &format!("/projects/{}", created.id))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&UpdateProjectRequest {
                    name: Some("Sample App v2".to_string()),
                    touch_opened: Some(true),
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched.name, "Sample App v2");

    // GET /projects/{id}/analysis
    let (status, analysis): (StatusCode, ProjectAnalysisResponse) = send_json(
        &router,
        authed_request(Method::GET, &format!("/projects/{}/analysis", created.id))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(analysis.project_id, created.id);
    assert_eq!(analysis.workflow_count, 2);

    // GET /projects/{id}/diagnostics
    let (status, diagnostics): (StatusCode, ProjectDiagnosticsResponse) = send_json(
        &router,
        authed_request(
            Method::GET,
            &format!("/projects/{}/diagnostics", created.id),
        )
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(diagnostics.project_id, created.id);
    assert!(!diagnostics.groups.is_empty());

    // GET /projects/{id}/workflows
    let (status, workflows): (StatusCode, WorkflowListResponse) = send_json(
        &router,
        authed_request(Method::GET, &format!("/projects/{}/workflows", created.id))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(workflows.items.len(), 2);

    let hello_wf = workflows
        .items
        .iter()
        .find(|w| w.path.ends_with("hello.yml"))
        .expect("hello.yml discovered");
    assert_eq!(hello_wf.name, "Hello Studio");
    assert!(hello_wf.parse_error.is_none());
    assert_eq!(hello_wf.inputs.len(), 1);
    assert_eq!(hello_wf.inputs[0].name, "greeting");

    let broken_wf = workflows
        .items
        .iter()
        .find(|w| w.path.ends_with("broken.yml"))
        .expect("broken.yml discovered");
    assert!(broken_wf.parse_error.is_some());

    // GET /projects/{id}/workflows/{workflow_id}
    let (status, detail): (StatusCode, WorkflowDetail) = send_json(
        &router,
        authed_request(
            Method::GET,
            &format!("/projects/{}/workflows/{}", created.id, hello_wf.id),
        )
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail.jobs.len(), 1);
    assert_eq!(detail.jobs[0].id, "greet");
    assert!(detail.raw_yaml.contains("Hello Studio"));

    // DELETE /projects/{id} -> 204
    let resp = router
        .clone()
        .oneshot(
            authed_request(Method::DELETE, &format!("/projects/{}", created.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn workflow_run_logs_sse_artifacts_and_delete() {
    let (_home, state, router) = setup_test_app();
    let project_dir = create_sample_project_dir();

    // Register project
    let (_, project): (StatusCode, Project) = send_json(
        &router,
        authed_request(Method::POST, "/projects")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&CreateProjectRequest {
                    path: project_dir.path().display().to_string(),
                    name: Some("Run Test".to_string()),
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;

    // Discover hello workflow
    let (_, workflows): (StatusCode, WorkflowListResponse) = send_json(
        &router,
        authed_request(Method::GET, &format!("/projects/{}/workflows", project.id))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let hello_wf = workflows
        .items
        .iter()
        .find(|w| w.path.ends_with("hello.yml"))
        .expect("hello.yml");

    // POST /projects/{id}/runs -> 202
    let (status, run): (StatusCode, RunSummary) = send_json(
        &router,
        authed_request(Method::POST, &format!("/projects/{}/runs", project.id))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&CreateRunRequest {
                    kind: RunKind::Workflow,
                    workflow_id: Some(hello_wf.id.clone()),
                    event: Some("workflow_dispatch".to_string()),
                    inputs: BTreeMap::from([("greeting".to_string(), "hi".to_string())]),
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(run.kind, RunKind::Workflow);

    // Poll until run finishes (max 10s)
    let mut final_detail = None;
    for _ in 0..100 {
        let (_, detail): (StatusCode, RunDetail) = send_json(
            &router,
            authed_request(Method::GET, &format!("/runs/{}", run.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        if detail.status.is_terminal() {
            final_detail = Some(detail);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let detail = final_detail.expect("workflow run finished in time");
    assert_eq!(detail.status, RunStatus::Success, "run detail: {detail:?}");
    assert!(!detail.steps.is_empty());

    // GET /projects/{id}/runs
    let (status, runs_list): (StatusCode, RunListResponse) = send_json(
        &router,
        authed_request(Method::GET, &format!("/projects/{}/runs", project.id))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(runs_list.total, 1);

    // GET /runs/{id}/logs
    let (status, logs): (StatusCode, RunLogsResponse) = send_json(
        &router,
        authed_request(Method::GET, &format!("/runs/{}/logs", run.id))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        logs.items
            .iter()
            .any(|l| l.message.contains("studio-hello-output")),
        "expected stdout log line, got: {:?}",
        logs.items
    );

    // GET /runs/{id}/events (SSE replay + terminal done)
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/runs/{}/events?token={TEST_TOKEN}", run.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let sse_text = String::from_utf8_lossy(
        &resp
            .into_body()
            .collect()
            .await
            .expect("collect SSE body")
            .to_bytes(),
    )
    .into_owned();
    assert!(sse_text.contains("event: log"), "SSE output: {sse_text}");
    assert!(sse_text.contains("event: done"), "SSE output: {sse_text}");

    // Artifacts endpoints
    let artifact_path = project_dir.path().join("sample-artifact.txt");
    std::fs::write(&artifact_path, b"artifact-bytes-123").expect("write artifact");
    let artifact = Artifact {
        id: "test-artifact-1".to_string(),
        run_id: run.id.clone(),
        project_id: project.id.clone(),
        name: "sample-artifact.txt".to_string(),
        path: artifact_path.display().to_string(),
        size_bytes: 18,
        sha256: "abc123".to_string(),
        mime_type: "text/plain".to_string(),
        created_at: chrono::Utc::now().to_rfc3339(),
    };
    state
        .db
        .insert_artifact(&artifact)
        .expect("insert artifact");

    let (status, art_list): (StatusCode, ArtifactListResponse) = send_json(
        &router,
        authed_request(Method::GET, &format!("/runs/{}/artifacts", run.id))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(art_list.items.len(), 1);

    let (status, fetched_art): (StatusCode, Artifact) = send_json(
        &router,
        authed_request(Method::GET, "/artifacts/test-artifact-1")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched_art.name, "sample-artifact.txt");

    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/artifacts/test-artifact-1/content?token={TEST_TOKEN}"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let content = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&content[..], b"artifact-bytes-123");

    // DELETE /runs/{id} -> 204
    let resp = router
        .clone()
        .oneshot(
            authed_request(Method::DELETE, &format!("/runs/{}", run.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn cancel_active_workflow_run_via_patch() {
    let (_home, _state, router) = setup_test_app();
    let project_dir = create_sample_project_dir();
    write_slow_workflow(project_dir.path());

    let (_, project): (StatusCode, Project) = send_json(
        &router,
        authed_request(Method::POST, "/projects")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&CreateProjectRequest {
                    path: project_dir.path().display().to_string(),
                    name: Some("Cancel Test".to_string()),
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;

    let (_, workflows): (StatusCode, WorkflowListResponse) = send_json(
        &router,
        authed_request(Method::GET, &format!("/projects/{}/workflows", project.id))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let slow_wf = workflows
        .items
        .iter()
        .find(|w| w.path.ends_with("slow.yml"))
        .expect("slow.yml");

    let (status, run): (StatusCode, RunSummary) = send_json(
        &router,
        authed_request(Method::POST, &format!("/projects/{}/runs", project.id))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&CreateRunRequest {
                    kind: RunKind::Workflow,
                    workflow_id: Some(slow_wf.id.clone()),
                    event: None,
                    inputs: BTreeMap::new(),
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    // Give the background task a moment to start
    tokio::time::sleep(Duration::from_millis(200)).await;

    // DELETE while active -> 409 Conflict
    let del_resp = router
        .clone()
        .oneshot(
            authed_request(Method::DELETE, &format!("/runs/{}", run.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::CONFLICT);

    // PATCH /runs/{id} { status: "cancelled" } -> 200
    let (status, _): (StatusCode, RunDetail) = send_json(
        &router,
        authed_request(Method::PATCH, &format!("/runs/{}", run.id))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&UpdateRunRequest {
                    status: RunStatus::Cancelled,
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Wait for cancellation to persist
    let mut cancelled = false;
    for _ in 0..50 {
        let (_, detail): (StatusCode, RunDetail) = send_json(
            &router,
            authed_request(Method::GET, &format!("/runs/{}", run.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        if detail.status == RunStatus::Cancelled {
            cancelled = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(cancelled, "expected run to transition to cancelled");
}

#[tokio::test]
async fn project_config_packaging_and_signing_endpoints() {
    let (_home, _state, router) = setup_test_app();
    let project_dir = create_sample_project_dir();

    // Register project
    let (_, project): (StatusCode, Project) = send_json(
        &router,
        authed_request(Method::POST, "/projects")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&CreateProjectRequest {
                    path: project_dir.path().display().to_string(),
                    name: Some("Settings Test".to_string()),
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;

    // 1. GET /projects/{id}/config when missing
    let (status, cfg): (StatusCode, ProjectConfigResponse) = send_json(
        &router,
        authed_request(Method::GET, &format!("/projects/{}/config", project.id))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!cfg.exists);
    assert!(cfg.revision.is_none());
    assert!(cfg.valid);

    // 2. PUT /projects/{id}/config with invalid YAML -> 422
    let resp = router
        .clone()
        .oneshot(
            authed_request(Method::PUT, &format!("/projects/{}/config", project.id))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&UpdateProjectConfigRequest {
                        content: "stores: [invalid: yaml: :\n".to_string(),
                        expected_revision: None,
                    })
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 3. PUT /projects/{id}/config with valid YAML (including a sentinel secret that must NEVER leak in /signing)
    let sentinel_secret = "SUPER_SECRET_SENTINEL_DO_NOT_LEAK_987654";
    let valid_yaml = format!(
        "stores:\n  appgallery:\n    client_id: demo-id\n    client_secret: {sentinel_secret}\n"
    );
    let (status, saved_cfg): (StatusCode, ProjectConfigResponse) = send_json(
        &router,
        authed_request(Method::PUT, &format!("/projects/{}/config", project.id))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&UpdateProjectConfigRequest {
                    content: valid_yaml,
                    expected_revision: Some(String::new()),
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(saved_cfg.exists);
    assert!(saved_cfg.valid);
    let rev1 = saved_cfg.revision.clone().expect("revision present");

    // 4. PUT /projects/{id}/config with stale revision -> 409 Conflict
    let resp = router
        .clone()
        .oneshot(
            authed_request(Method::PUT, &format!("/projects/{}/config", project.id))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&UpdateProjectConfigRequest {
                        content: "stores: {}\n".to_string(),
                        expected_revision: Some("stale-revision-hash".to_string()),
                    })
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    // 5. GET /projects/{id}/signing -> redacted, no raw secret leaked, appgallery configured from config.yaml
    let resp = router
        .clone()
        .oneshot(
            authed_request(Method::GET, &format!("/projects/{}/signing", project.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let signing_bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let signing_raw = String::from_utf8_lossy(&signing_bytes);
    assert!(
        !signing_raw.contains(sentinel_secret),
        "Signing endpoint must NEVER leak raw secret values!"
    );
    let signing: ProjectSigningResponse = serde_json::from_slice(&signing_bytes).unwrap();
    assert_eq!(signing.project_id, project.id);
    assert_eq!(signing.groups.len(), 4);
    let stores_group = signing
        .groups
        .iter()
        .find(|g| g.platform == "stores")
        .expect("stores group");
    let appgallery = stores_group
        .items
        .iter()
        .find(|i| i.id == "store-appgallery")
        .expect("appgallery item");
    assert_eq!(appgallery.status, SigningStatus::Configured);

    // 6. PUT /projects/{id}/config with matching revision -> 200
    let (status, updated_cfg): (StatusCode, ProjectConfigResponse) = send_json(
        &router,
        authed_request(Method::PUT, &format!("/projects/{}/config", project.id))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&UpdateProjectConfigRequest {
                    content: "stores: {}\n".to_string(),
                    expected_revision: Some(rev1),
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated_cfg.content, "stores: {}\n");

    // 7. GET /projects/{id}/packaging
    let (status, pkg_list): (StatusCode, PackagingConfigListResponse) = send_json(
        &router,
        authed_request(Method::GET, &format!("/projects/{}/packaging", project.id))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(pkg_list.items.len() >= 8);
    let deb = pkg_list
        .items
        .iter()
        .find(|i| i.platform == "linux" && i.format == "deb")
        .expect("linux/deb present");
    assert!(!deb.exists);
    assert!(!deb.template.is_empty());

    // 8. PUT /projects/{id}/packaging/linux/deb
    let (status, saved_deb): (StatusCode, PackagingConfigItem) = send_json(
        &router,
        authed_request(
            Method::PUT,
            &format!("/projects/{}/packaging/linux/deb", project.id),
        )
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&UpdatePackagingConfigRequest {
                content: deb.template.clone(),
                expected_revision: Some(String::new()),
            })
            .unwrap(),
        ))
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(saved_deb.exists);
    assert!(saved_deb.revision.is_some());

    // 9. Stale revision on packaging -> 409 Conflict
    let resp = router
        .clone()
        .oneshot(
            authed_request(
                Method::PUT,
                &format!("/projects/{}/packaging/linux/deb", project.id),
            )
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&UpdatePackagingConfigRequest {
                    content: "Package: changed\n".to_string(),
                    expected_revision: Some("wrong-rev".to_string()),
                })
                .unwrap(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    // 10. Unknown packaging target -> 404
    let resp = router
        .clone()
        .oneshot(
            authed_request(
                Method::PUT,
                &format!("/projects/{}/packaging/plan9/tar", project.id),
            )
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&UpdatePackagingConfigRequest {
                    content: "x".to_string(),
                    expected_revision: None,
                })
                .unwrap(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn stores_list_detail_apps_verifications_and_redaction() {
    let (_home, _state, router) = setup_test_app();
    let project_dir = create_sample_project_dir();

    // Register project
    let (_, project): (StatusCode, Project) = send_json(
        &router,
        authed_request(Method::POST, "/projects")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&CreateProjectRequest {
                    path: project_dir.path().display().to_string(),
                    name: Some("Stores Test".to_string()),
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;

    // Create a valid fake .p8 file and a valid fake Google Play service account JSON
    let p8_path = project_dir.path().join("AuthKey_TEST.p8");
    let p8_secret = "BEGIN PRIVATE KEY_SENTINEL_P8_BODY_DO_NOT_LEAK";
    std::fs::write(
        &p8_path,
        format!("-----BEGIN PRIVATE KEY-----\n{p8_secret}\n-----END PRIVATE KEY-----\n"),
    )
    .unwrap();

    let gp_path = project_dir.path().join("play-sa.json");
    let gp_secret = "GP_PRIVATE_KEY_SENTINEL_DO_NOT_LEAK";
    std::fs::write(
        &gp_path,
        serde_json::json!({
            "client_email": "ci@example.iam.gserviceaccount.com",
            "private_key": format!("-----BEGIN PRIVATE KEY-----\n{gp_secret}\n-----END PRIVATE KEY-----")
        })
        .to_string(),
    )
    .unwrap();

    let ag_secret = "APPGALLERY_CLIENT_SECRET_SENTINEL_DO_NOT_LEAK";
    let config_yaml = format!(
        r#"stores:
  appstore:
    auth:
      key_id: ABC1234567
      issuer_id: 00000000-0000-0000-0000-000000000000
      key_path: {}
    apps:
      - bundle_id: dev.fastforge.demo
        app_id: "123456789"
        name: Fastforge Demo
        platform: MAC_OS
  googleplay:
    auth:
      service_account_key: {}
    apps:
      - package_name: dev.fastforge.demo
        track: internal
  appgallery:
    auth:
      client_id: demo-client-id
      client_secret: {ag_secret}
    apps:
      - app_id: "987654321"
        package_name: dev.fastforge.demo
        name: Fastforge Demo AG
"#,
        p8_path.display(),
        gp_path.display()
    );
    std::fs::write(
        project_dir.path().join(".fastforge").join("config.yaml"),
        config_yaml,
    )
    .unwrap();

    // 1. GET /projects/{id}/stores
    let (status, stores): (StatusCode, StoreListResponse) = send_json(
        &router,
        authed_request(Method::GET, &format!("/projects/{}/stores", project.id))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stores.items.len(), 3);
    for store in &stores.items {
        assert!(store.configured);
        assert_eq!(store.credential_status, StoreCredentialStatus::Ready);
        assert_eq!(store.app_count, 1);
        assert!(store.missing_fields.is_empty());
    }

    // 2. GET /projects/{id}/stores/unknown -> 404
    let resp = router
        .clone()
        .oneshot(
            authed_request(
                Method::GET,
                &format!("/projects/{}/stores/unknown", project.id),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    // 3. GET /projects/{id}/stores/{store_id} + secret redaction check
    for (store_id, forbidden) in [
        ("appstore", p8_secret),
        ("googleplay", gp_secret),
        ("appgallery", ag_secret),
    ] {
        let resp = router
            .clone()
            .oneshot(
                authed_request(
                    Method::GET,
                    &format!("/projects/{}/stores/{store_id}", project.id),
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let raw = String::from_utf8_lossy(&bytes);
        assert!(
            !raw.contains(forbidden),
            "Store detail for {store_id} must NEVER leak raw secret values!"
        );
        let detail: StoreDetail = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(detail.id, store_id);
        assert_eq!(detail.credential_status, StoreCredentialStatus::Ready);
        assert_eq!(detail.apps.len(), 1);
    }

    // 4. GET /projects/{id}/stores/appstore/apps
    let (status, apps): (StatusCode, StoreAppListResponse) = send_json(
        &router,
        authed_request(
            Method::GET,
            &format!("/projects/{}/stores/appstore/apps", project.id),
        )
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(apps.store_id, "appstore");
    assert_eq!(apps.items.len(), 1);
    assert_eq!(apps.items[0].identifier, "dev.fastforge.demo");
    assert_eq!(apps.items[0].platform, "macos");

    // 5. POST /projects/{id}/stores/{store_id}/verifications -> ok for all 3 + no secret leak
    for (store_id, forbidden) in [
        ("appstore", p8_secret),
        ("googleplay", gp_secret),
        ("appgallery", ag_secret),
    ] {
        let resp = router
            .clone()
            .oneshot(
                authed_request(
                    Method::POST,
                    &format!("/projects/{}/stores/{store_id}/verifications", project.id),
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let raw = String::from_utf8_lossy(&bytes);
        assert!(
            !raw.contains(forbidden),
            "Store verification for {store_id} must NEVER leak raw secret values!"
        );
        let verify: StoreVerificationResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(verify.store_id, store_id);
        assert_eq!(verify.status, StoreVerificationStatus::Ok);
    }

    // 6. Remove config.yaml -> verification reports unconfigured
    std::fs::remove_file(project_dir.path().join(".fastforge").join("config.yaml")).unwrap();
    let (status, verify): (StatusCode, StoreVerificationResponse) = send_json(
        &router,
        authed_request(
            Method::POST,
            &format!("/projects/{}/stores/appgallery/verifications", project.id),
        )
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(verify.status, StoreVerificationStatus::Unconfigured);
}

#[tokio::test]
async fn project_artifacts_analyze_history_and_diff_endpoints() {
    let (_home, _state, router) = setup_test_app();
    let project_dir = create_sample_project_dir();
    let dist = project_dir.path().join("dist");
    std::fs::create_dir_all(&dist).unwrap();

    // Write two pre-generated analysis reports simulating v1.0.0 and v1.1.0 builds
    std::fs::write(
        dist.join("app-1.0.0.apk.json"),
        serde_json::to_string(&serde_json::json!({
            "format": "apk",
            "platform": "android",
            "fileName": "app-1.0.0.apk",
            "versionName": "1.0.0",
            "fileSize": 10_000_000u64,
            "uncompressedSize": 16_000_000u64,
            "sizeBreakdown": { "lib": 6_000_000u64, "assets": 4_000_000u64 },
            "largestFiles": [{ "path": "lib/arm64-v8a/libapp.so", "size": 5_000_000u64 }],
            "permissions": ["android.permission.INTERNET"],
            "signing": { "signed": true }
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        dist.join("app-1.1.0.apk.json"),
        serde_json::to_string(&serde_json::json!({
            "format": "apk",
            "platform": "android",
            "fileName": "app-1.1.0.apk",
            "versionName": "1.1.0",
            "fileSize": 12_000_000u64,
            "uncompressedSize": 19_000_000u64,
            "sizeBreakdown": { "lib": 8_000_000u64, "assets": 4_000_000u64 },
            "largestFiles": [{ "path": "lib/arm64-v8a/libapp.so", "size": 7_000_000u64 }],
            "permissions": ["android.permission.INTERNET", "android.permission.CAMERA"],
            "signing": { "signed": false }
        }))
        .unwrap(),
    )
    .unwrap();

    let (status, project): (StatusCode, Project) = send_json(
        &router,
        authed_request(Method::POST, "/projects")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&CreateProjectRequest {
                    path: project_dir.path().display().to_string(),
                    name: Some("Analyzer Project".to_string()),
                })
                .unwrap(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // 1. Discover dist/ artifacts
    let (status, listing): (StatusCode, ProjectArtifactsResponse) = send_json(
        &router,
        authed_request(Method::GET, &format!("/projects/{}/artifacts", project.id))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listing.discovered.len(), 2);
    assert!(listing.analyses.is_empty());

    // 2. Reject path traversal outside project root
    let resp = router
        .clone()
        .oneshot(
            authed_request(
                Method::POST,
                &format!("/projects/{}/artifacts/analyze", project.id),
            )
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&AnalyzeProjectArtifactRequest {
                    path: Some("../../etc/passwd".to_string()),
                    analyze_all: false,
                })
                .unwrap(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert!(resp.status().is_client_error());

    // 3. Analyze v1.0.0 and v1.1.0
    let (status, res1): (StatusCode, AnalyzeProjectArtifactResponse) = send_json(
        &router,
        authed_request(
            Method::POST,
            &format!("/projects/{}/artifacts/analyze", project.id),
        )
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&AnalyzeProjectArtifactRequest {
                path: Some("dist/app-1.0.0.apk.json".to_string()),
                analyze_all: false,
            })
            .unwrap(),
        ))
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let base_id = res1.items[0].id.clone();

    let (status, res2): (StatusCode, AnalyzeProjectArtifactResponse) = send_json(
        &router,
        authed_request(
            Method::POST,
            &format!("/projects/{}/artifacts/analyze", project.id),
        )
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&AnalyzeProjectArtifactRequest {
                path: Some("dist/app-1.1.0.apk.json".to_string()),
                analyze_all: false,
            })
            .unwrap(),
        ))
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let head_id = res2.items[0].id.clone();

    // 4. Fetch individual analysis detail
    let (status, detail): (StatusCode, ArtifactAnalysisDetail) = send_json(
        &router,
        authed_request(
            Method::GET,
            &format!("/projects/{}/artifacts/analyses/{}", project.id, head_id),
        )
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail.version.as_deref(), Some("1.1.0"));
    assert_eq!(detail.size_bytes, 12_000_000);

    // 5. Diff base vs head
    let (status, diff): (StatusCode, ArtifactDiffResponse) = send_json(
        &router,
        authed_request(
            Method::GET,
            &format!(
                "/projects/{}/artifacts/diff?base={}&head={}",
                project.id, base_id, head_id
            ),
        )
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(diff.size_delta_bytes, 2_000_000);
    assert_eq!(diff.size_delta_percent, 20.0);
    assert_eq!(diff.added_permissions, vec!["android.permission.CAMERA"]);
    assert!(diff.signing_regression);

    // 6. Delete snapshot -> 204
    let resp = router
        .clone()
        .oneshot(
            authed_request(
                Method::DELETE,
                &format!("/projects/{}/artifacts/analyses/{}", project.id, base_id),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}
