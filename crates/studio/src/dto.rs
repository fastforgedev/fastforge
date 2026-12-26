use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MetaResponse {
    pub fastforge_version: String,
    pub studio_version: String,
    pub os: String,
    pub arch: String,
    pub studio_home: String,
    pub default_cwd: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RunKind {
    Workflow,
}

impl RunKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Workflow => "workflow",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "workflow" => Some(Self::Workflow),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    Queued,
    Running,
    Success,
    Failed,
    Cancelled,
}

impl RunStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Success => "success",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(Self::Queued),
            "running" => Some(Self::Running),
            "success" => Some(Self::Success),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Success | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    Queued,
    Running,
    Success,
    Failed,
    Cancelled,
    Skipped,
}

impl StepStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Success => "success",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Skipped => "skipped",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(Self::Queued),
            "running" => Some(Self::Running),
            "success" => Some(Self::Success),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            "skipped" => Some(Self::Skipped),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub id: String,
    pub project_id: String,
    pub kind: RunKind,
    pub title: String,
    pub status: RunStatus,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub exit_code: Option<i32>,
    pub error_message: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub framework: Option<String>,
    pub builders: Vec<String>,
    pub platforms: Vec<String>,
    pub has_config: bool,
    pub last_run: Option<RunSummary>,
    pub last_opened_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectListResponse {
    pub items: Vec<Project>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateProjectRequest {
    pub path: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProjectRequest {
    pub name: Option<String>,
    pub touch_opened: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAnalysisResponse {
    pub project_id: String,
    pub root: String,
    pub framework: Option<String>,
    pub builders: Vec<String>,
    pub platforms: Vec<String>,
    pub config_path: Option<String>,
    pub config_valid: Option<bool>,
    pub configured_stores: Vec<String>,
    pub workflow_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticStatus {
    Ok,
    Warn,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticItem {
    pub name: String,
    pub status: DiagnosticStatus,
    pub summary: String,
    pub version: Option<String>,
    pub path: Option<String>,
    pub hint: Option<String>,
    pub details: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticGroup {
    pub id: String,
    pub title: String,
    pub status: DiagnosticStatus,
    pub items: Vec<DiagnosticItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticSummary {
    pub passed: usize,
    pub warnings: usize,
    pub errors: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDiagnosticsResponse {
    pub project_id: String,
    pub fastforge_version: String,
    pub os: String,
    pub arch: String,
    pub groups: Vec<DiagnosticGroup>,
    pub summary: DiagnosticSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowInput {
    pub name: String,
    pub description: Option<String>,
    pub required: bool,
    pub default_value: Option<String>,
    pub input_type: String,
    pub options: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStepSpec {
    pub id: Option<String>,
    pub name: Option<String>,
    pub uses: Option<String>,
    pub run: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowJobSpec {
    pub id: String,
    pub name: String,
    pub runs_on: String,
    pub needs: Vec<String>,
    pub steps: Vec<WorkflowStepSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSummary {
    pub id: String,
    pub name: String,
    pub path: String,
    pub source: String,
    pub triggers: Vec<String>,
    pub inputs: Vec<WorkflowInput>,
    pub job_count: usize,
    pub parse_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowListResponse {
    pub items: Vec<WorkflowSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDetail {
    pub id: String,
    pub name: String,
    pub path: String,
    pub source: String,
    pub triggers: Vec<String>,
    pub inputs: Vec<WorkflowInput>,
    pub jobs: Vec<WorkflowJobSpec>,
    pub raw_yaml: String,
    pub parse_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateRunRequest {
    pub kind: RunKind,
    /// Required when `kind` is `workflow`.
    pub workflow_id: Option<String>,
    /// Event name for workflow runs (defaults to `workflow_dispatch`).
    pub event: Option<String>,
    /// Input key-value pairs for workflow runs.
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRunRequest {
    pub status: RunStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunStep {
    pub id: String,
    pub run_id: String,
    pub job_id: String,
    pub name: String,
    pub status: StepStatus,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    pub id: String,
    pub run_id: String,
    pub project_id: String,
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub mime_type: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactListResponse {
    pub items: Vec<Artifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunDetail {
    pub id: String,
    pub project_id: String,
    pub kind: RunKind,
    pub title: String,
    pub status: RunStatus,
    pub params: serde_json::Value,
    pub steps: Vec<RunStep>,
    pub artifacts: Vec<Artifact>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub exit_code: Option<i32>,
    pub error_message: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunListResponse {
    pub items: Vec<RunSummary>,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunLogEntry {
    pub seq: u64,
    pub step_id: Option<String>,
    pub stream: String,
    pub level: String,
    pub message: String,
    pub ts: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunLogsResponse {
    pub items: Vec<RunLogEntry>,
    pub next_seq: Option<u64>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfigResponse {
    pub exists: bool,
    pub path: String,
    pub content: String,
    pub revision: Option<String>,
    pub valid: bool,
    pub parse_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProjectConfigRequest {
    pub content: String,
    pub expected_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackagingConfigItem {
    pub platform: String,
    pub format: String,
    pub label: String,
    pub rel_path: String,
    pub exists: bool,
    pub content: String,
    pub template: String,
    pub revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackagingConfigListResponse {
    pub items: Vec<PackagingConfigItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePackagingConfigRequest {
    pub content: String,
    pub expected_revision: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SigningStatus {
    Configured,
    Missing,
    Warning,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SigningCheckItem {
    pub id: String,
    pub name: String,
    pub status: SigningStatus,
    pub source: Option<String>,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SigningPlatformGroup {
    pub platform: String,
    pub label: String,
    pub items: Vec<SigningCheckItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSigningResponse {
    pub project_id: String,
    pub groups: Vec<SigningPlatformGroup>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum StoreCredentialStatus {
    Ready,
    Missing,
    Invalid,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StoreSummary {
    pub id: String,
    pub name: String,
    pub configured: bool,
    pub credential_status: StoreCredentialStatus,
    pub missing_fields: Vec<String>,
    pub app_count: usize,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StoreListResponse {
    pub items: Vec<StoreSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum StoreAuthFieldStatus {
    Configured,
    Missing,
    Invalid,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StoreAuthField {
    pub key: String,
    pub label: String,
    pub status: StoreAuthFieldStatus,
    pub source: Option<String>,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StoreAppSummary {
    pub id: String,
    pub name: String,
    pub identifier: String,
    pub platform: String,
    pub status: String,
    pub latest_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StoreDetail {
    pub id: String,
    pub name: String,
    pub configured: bool,
    pub credential_status: StoreCredentialStatus,
    pub missing_fields: Vec<String>,
    pub app_count: usize,
    pub hint: Option<String>,
    pub auth_type: String,
    pub auth_fields: Vec<StoreAuthField>,
    pub apps: Vec<StoreAppSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StoreAppListResponse {
    pub store_id: String,
    pub items: Vec<StoreAppSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum StoreVerificationStatus {
    Ok,
    Failed,
    Unconfigured,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StoreVerificationResponse {
    pub store_id: String,
    pub status: StoreVerificationStatus,
    pub checked_at: String,
    pub message: String,
    pub details: Vec<String>,
}

// ── Artifact Analyzer & Diff Workbench (#431) ───────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredProjectArtifact {
    pub name: String,
    pub rel_path: String,
    pub format: String,
    pub size_bytes: u64,
    pub modified_at: Option<String>,
    pub deep_supported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SizeBreakdownEntry {
    pub name: String,
    pub size_bytes: u64,
    pub percent: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LargestFileEntry {
    pub path: String,
    pub size_bytes: u64,
    pub compressed_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SigningSummaryInfo {
    pub signed: Option<bool>,
    pub notarized: Option<bool>,
    pub gatekeeper_accepted: Option<bool>,
    #[serde(default)]
    pub signers: Vec<String>,
    pub profile_expiry: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactAnalysisSummary {
    pub id: String,
    pub project_id: String,
    pub artifact_name: String,
    pub artifact_path: String,
    pub platform: Option<String>,
    pub format: String,
    pub version: Option<String>,
    pub build_number: Option<String>,
    pub size_bytes: u64,
    pub uncompressed_bytes: Option<u64>,
    pub sha256: String,
    pub signed: Option<bool>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactAnalysisDetail {
    pub id: String,
    pub project_id: String,
    pub artifact_name: String,
    pub artifact_path: String,
    pub platform: Option<String>,
    pub format: String,
    pub app_name: Option<String>,
    pub identifier: Option<String>,
    pub version: Option<String>,
    pub build_number: Option<String>,
    pub size_bytes: u64,
    pub uncompressed_bytes: Option<u64>,
    pub sha256: String,
    pub size_breakdown: Vec<SizeBreakdownEntry>,
    pub largest_files: Vec<LargestFileEntry>,
    pub tech_stack: Vec<String>,
    pub components: Vec<String>,
    pub permissions: Vec<String>,
    pub signing: SigningSummaryInfo,
    pub raw_report: serde_json::Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectArtifactsResponse {
    pub project_id: String,
    pub discovered: Vec<DiscoveredProjectArtifact>,
    pub analyses: Vec<ArtifactAnalysisSummary>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnalyzeProjectArtifactRequest {
    /// Project-relative (or absolute inside project) path to an artifact or analysis JSON report.
    pub path: Option<String>,
    /// When `true` and `path` is omitted, analyzes all discovered artifacts under `dist/`.
    #[serde(default)]
    pub analyze_all: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnalyzeProjectArtifactResponse {
    pub items: Vec<ArtifactAnalysisDetail>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BreakdownDelta {
    pub name: String,
    pub base_bytes: u64,
    pub head_bytes: u64,
    pub delta_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileSizeDelta {
    pub path: String,
    pub base_bytes: u64,
    pub head_bytes: u64,
    pub delta_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactDiffResponse {
    pub base_id: String,
    pub head_id: String,
    pub base_name: String,
    pub head_name: String,
    pub base_version: Option<String>,
    pub head_version: Option<String>,
    pub base_size_bytes: u64,
    pub head_size_bytes: u64,
    pub size_delta_bytes: i64,
    pub size_delta_percent: f64,
    pub uncompressed_delta_bytes: Option<i64>,
    pub breakdown_deltas: Vec<BreakdownDelta>,
    pub file_deltas: Vec<FileSizeDelta>,
    pub added_permissions: Vec<String>,
    pub removed_permissions: Vec<String>,
    pub added_components: Vec<String>,
    pub removed_components: Vec<String>,
    pub added_tech_stack: Vec<String>,
    pub removed_tech_stack: Vec<String>,
    pub signing_regression: bool,
}
