use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};

use crate::dto::{
    AnalyzeProjectArtifactRequest, AnalyzeProjectArtifactResponse, Artifact,
    ArtifactAnalysisDetail, ArtifactAnalysisSummary, ArtifactDiffResponse, ArtifactListResponse,
    BreakdownDelta, CreateProjectRequest, CreateRunRequest, DiagnosticGroup, DiagnosticItem,
    DiagnosticStatus, DiagnosticSummary, DiscoveredProjectArtifact, FileSizeDelta, HealthResponse,
    LargestFileEntry, MetaResponse, PackagingConfigItem, PackagingConfigListResponse, Project,
    ProjectAnalysisResponse, ProjectArtifactsResponse, ProjectConfigResponse,
    ProjectDiagnosticsResponse, ProjectListResponse, ProjectSigningResponse, RunDetail, RunKind,
    RunListResponse, RunLogEntry, RunLogsResponse, RunStatus, RunStep, RunSummary,
    SigningCheckItem, SigningPlatformGroup, SigningStatus, SigningSummaryInfo, SizeBreakdownEntry,
    StepStatus, StoreAppListResponse, StoreAppSummary, StoreAuthField, StoreAuthFieldStatus,
    StoreCredentialStatus, StoreDetail, StoreListResponse, StoreSummary, StoreVerificationResponse,
    StoreVerificationStatus, UpdatePackagingConfigRequest, UpdateProjectConfigRequest,
    UpdateProjectRequest, UpdateRunRequest, WorkflowDetail, WorkflowInput, WorkflowJobSpec,
    WorkflowListResponse, WorkflowStepSpec, WorkflowSummary,
};
use crate::error::ErrorResponse;
use crate::http::handlers::{artifacts, projects, runs, settings, stores, system, workflows};

struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "bearer_auth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .description(Some("Local Studio Bearer token"))
                    .build(),
            ),
        );
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Fastforge Studio API",
        version = "0.1.0",
        description = "Local multi-project REST and SSE API server for Fastforge Studio."
    ),
    modifiers(&SecurityAddon),
    tags(
        (name = "System", description = "Service health and runtime metadata"),
        (name = "Projects", description = "Local project registration, analysis, and diagnostics"),
        (name = "Settings", description = "Project configuration, native packaging files, and redacted signing readiness"),
        (name = "Stores", description = "Distribution store readiness, redacted credentials, verification, and apps"),
        (name = "Workflows", description = "Workflow discovery and inspection"),
        (name = "Runs", description = "Workflow execution, logs, live SSE events, and cancellation"),
        (name = "Artifacts", description = "Build and package artifact metadata and downloads")
    ),
    paths(
        system::get_health,
        system::get_meta,
        projects::list_projects,
        projects::create_project,
        projects::get_project,
        projects::update_project,
        projects::delete_project,
        projects::get_project_analysis,
        projects::get_project_diagnostics,
        settings::get_project_config,
        settings::put_project_config,
        settings::list_packaging_configs,
        settings::put_packaging_config,
        settings::get_project_signing,
        stores::list_project_stores,
        stores::get_project_store,
        stores::list_project_store_apps,
        stores::create_project_store_verification,
        workflows::list_workflows,
        workflows::get_workflow,
        runs::list_project_runs,
        runs::create_project_run,
        runs::get_run,
        runs::update_run,
        runs::delete_run,
        runs::get_run_logs,
        runs::stream_run_events,
        runs::list_run_artifacts,
        artifacts::list_project_artifacts,
        artifacts::analyze_project_artifact,
        artifacts::get_artifact_analysis,
        artifacts::delete_artifact_analysis,
        artifacts::diff_project_artifacts,
        artifacts::get_artifact,
        artifacts::get_artifact_content,
    ),
    components(
        schemas(
            ErrorResponse,
            HealthResponse,
            MetaResponse,
            RunKind,
            RunStatus,
            StepStatus,
            RunSummary,
            Project,
            ProjectListResponse,
            CreateProjectRequest,
            UpdateProjectRequest,
            ProjectAnalysisResponse,
            DiagnosticStatus,
            DiagnosticItem,
            DiagnosticGroup,
            DiagnosticSummary,
            ProjectDiagnosticsResponse,
            WorkflowInput,
            WorkflowStepSpec,
            WorkflowJobSpec,
            WorkflowSummary,
            WorkflowListResponse,
            WorkflowDetail,
            CreateRunRequest,
            UpdateRunRequest,
            RunStep,
            Artifact,
            ArtifactListResponse,
            DiscoveredProjectArtifact,
            SizeBreakdownEntry,
            LargestFileEntry,
            SigningSummaryInfo,
            ArtifactAnalysisSummary,
            ArtifactAnalysisDetail,
            ProjectArtifactsResponse,
            AnalyzeProjectArtifactRequest,
            AnalyzeProjectArtifactResponse,
            BreakdownDelta,
            FileSizeDelta,
            ArtifactDiffResponse,
            RunDetail,
            RunListResponse,
            RunLogEntry,
            RunLogsResponse,
            ProjectConfigResponse,
            UpdateProjectConfigRequest,
            PackagingConfigItem,
            PackagingConfigListResponse,
            UpdatePackagingConfigRequest,
            SigningStatus,
            SigningCheckItem,
            SigningPlatformGroup,
            ProjectSigningResponse,
            StoreCredentialStatus,
            StoreSummary,
            StoreListResponse,
            StoreAuthFieldStatus,
            StoreAuthField,
            StoreAppSummary,
            StoreDetail,
            StoreAppListResponse,
            StoreVerificationStatus,
            StoreVerificationResponse,
        )
    )
)]
pub struct StudioApiDoc;

pub fn openapi_spec() -> utoipa::openapi::OpenApi {
    StudioApiDoc::openapi()
}

pub fn openapi_json() -> String {
    openapi_spec()
        .to_pretty_json()
        .expect("Failed to serialize OpenAPI spec to JSON")
}

pub fn openapi_yaml() -> String {
    openapi_spec()
        .to_yaml()
        .expect("Failed to serialize OpenAPI spec to YAML")
}
