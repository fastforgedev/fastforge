//! Built-in Model Context Protocol (MCP) server (`fastforge mcp`).
//!
//! Exposes Fastforge diagnostics, artifact analysis, workflow inspection,
//! local builds/packaging, and (when explicitly enabled) publishing to AI
//! coding agents over stdio JSON-RPC 2.0.
//!
//! Safety defaults:
//! - Publishing (`fastforge_publish`) is **disabled by default** and requires
//!   both `--allow-publish` at server startup and `confirm: true` per call.
//! - `--read-only` disables all mutating tools (`build`, `package`,
//!   `workflow_run`, `publish`), exposing only read-only inspection tools.
//! - All tool file paths are confined to `--workspace` unless
//!   `--allow-outside-workspace` is explicitly passed.
//! - Subprocess-backed tools run with piped stdout/stderr so child output never
//!   corrupts the JSON-RPC stdio stream.

use std::collections::{BTreeMap, HashSet};
use std::io::{self, BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Result, anyhow};
use clap::{Args, ValueEnum};
use fastforge_engine::builder::{Platform, is_electron_project, is_react_native_project};
use fastforge_engine::doctor::{self, DoctorOptions};
use minact_core::{SearchPath, WorkflowParser};
use serde_json::{Map, Value, json};

use crate::cli::commands::analyze;

const PROTOCOL_VERSION_DEFAULT: &str = "2025-03-26";
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const SERVER_NAME: &str = "fastforge";
const MAX_OUTPUT_CHARS: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum McpTransport {
    Stdio,
}

#[derive(Args, Debug)]
pub struct McpArgs {
    /// Transport protocol (currently `stdio`).
    #[arg(long = "transport", value_enum, default_value_t = McpTransport::Stdio)]
    pub transport: McpTransport,

    /// Workspace / project root directory (defaults to current directory).
    #[arg(short = 'C', long = "workspace")]
    pub workspace: Option<PathBuf>,

    /// Strictly read-only mode: disables build, package, workflow_run, and publish tools.
    #[arg(
        long = "read-only",
        default_value_t = false,
        conflicts_with = "allow_publish"
    )]
    pub read_only: bool,

    /// Explicitly enable the `fastforge_publish` tool (disabled by default for safety).
    #[arg(long = "allow-publish", default_value_t = false)]
    pub allow_publish: bool,

    /// Allow tool path arguments outside `--workspace`.
    #[arg(long = "allow-outside-workspace", default_value_t = false)]
    pub allow_outside_workspace: bool,

    /// Optional comma-separated allowlist of MCP tool names to expose.
    #[arg(long = "allow-tools", value_delimiter = ',')]
    pub allow_tools: Vec<String>,

    /// Print a ready-to-paste `mcpServers` JSON config snippet for AI clients and exit.
    #[arg(long = "print-config", default_value_t = false)]
    pub print_config: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct McpPolicy {
    pub workspace: PathBuf,
    pub read_only: bool,
    pub allow_publish: bool,
    pub allow_outside_workspace: bool,
    pub allow_tools: Option<HashSet<String>>,
}

impl McpPolicy {
    fn from_args(args: &McpArgs) -> Result<Self> {
        let workspace = match &args.workspace {
            Some(dir) => {
                if !dir.is_dir() {
                    return Err(anyhow!(
                        "Workspace directory does not exist: {}",
                        dir.display()
                    ));
                }
                std::fs::canonicalize(dir)?
            }
            None => std::fs::canonicalize(std::env::current_dir()?)?,
        };
        let allow_tools = if args.allow_tools.is_empty() {
            None
        } else {
            Some(
                args.allow_tools
                    .iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect(),
            )
        };
        Ok(Self {
            workspace,
            read_only: args.read_only,
            allow_publish: args.allow_publish && !args.read_only,
            allow_outside_workspace: args.allow_outside_workspace,
            allow_tools,
        })
    }

    fn mode_label(&self) -> &'static str {
        if self.read_only {
            "read-only"
        } else if self.allow_publish {
            "publish-enabled"
        } else {
            "local-build"
        }
    }

    fn is_tool_allowed(&self, def: &ToolSpec) -> bool {
        if let Some(ref allowlist) = self.allow_tools
            && !allowlist.contains(def.name)
        {
            return false;
        }
        match def.tier {
            ToolTier::ReadOnly => true,
            ToolTier::LocalMutating => !self.read_only,
            ToolTier::Publish => !self.read_only && self.allow_publish,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolTier {
    ReadOnly,
    LocalMutating,
    Publish,
}

struct ToolSpec {
    name: &'static str,
    description: &'static str,
    tier: ToolTier,
    destructive: bool,
    idempotent: bool,
    open_world: bool,
    input_schema: fn() -> Value,
}

impl ToolSpec {
    fn to_mcp_json(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": (self.input_schema)(),
            "annotations": {
                "readOnlyHint": self.tier == ToolTier::ReadOnly,
                "destructiveHint": self.destructive,
                "idempotentHint": self.idempotent,
                "openWorldHint": self.open_world,
            }
        })
    }
}

fn all_tools() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "fastforge_doctor",
            description: "Check environment, SDK, packager, and publisher toolchain readiness in the workspace.",
            tier: ToolTier::ReadOnly,
            destructive: false,
            idempotent: true,
            open_world: false,
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "platforms": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Optional platform filters (android, ios, macos, windows, linux, web, ohos)."
                        },
                        "targets": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Optional package target filters (apk, aab, ipa, dmg, pkg, exe, msix, deb, rpm, appimage, flatpak, snap, pacman, nix, zip, tar.gz)."
                        },
                        "builders": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Optional builder filters (flutter, cargo, go, xcode, gradle, dotnet)."
                        },
                        "publishers": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Optional publisher filters (appstore, playstore, appgallery, msstore, github, gitea, firebase, vercel, aur, snapcraft, flathub)."
                        },
                        "all": {
                            "type": "boolean",
                            "description": "Check all supported toolchains on the current host instead of scoping to the workspace."
                        }
                    },
                    "additionalProperties": false
                })
            },
        },
        ToolSpec {
            name: "fastforge_project_info",
            description: "Inspect the workspace project type(s), detected platforms, redacted .fastforge/config.yaml summary, and dist/ overview.",
            tier: ToolTier::ReadOnly,
            destructive: false,
            idempotent: true,
            open_world: false,
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                })
            },
        },
        ToolSpec {
            name: "fastforge_analyze",
            description: "Analyze one or more app packages (.apk, .aab, .ipa, .dmg, .app) or scan a workspace directory for structured size, metadata, permission, and signing reports.",
            tier: ToolTier::ReadOnly,
            destructive: false,
            idempotent: true,
            open_world: false,
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "paths": {
                            "type": "array",
                            "items": { "type": "string" },
                            "minItems": 1,
                            "description": "Paths to package files or directories (resolved relative to workspace)."
                        }
                    },
                    "required": ["paths"],
                    "additionalProperties": false
                })
            },
        },
        ToolSpec {
            name: "fastforge_list_artifacts",
            description: "List built/packaged artifacts in dist/ (or another workspace directory) with file size, format, and relative path.",
            tier: ToolTier::ReadOnly,
            destructive: false,
            idempotent: true,
            open_world: false,
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "dir": {
                            "type": "string",
                            "description": "Relative directory to scan (defaults to `dist`)."
                        }
                    },
                    "additionalProperties": false
                })
            },
        },
        ToolSpec {
            name: "fastforge_workflow_list",
            description: "Discover local Fastforge workflows under .fastforge/workflows, .minact/workflows, and .github/workflows.",
            tier: ToolTier::ReadOnly,
            destructive: false,
            idempotent: true,
            open_world: false,
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                })
            },
        },
        ToolSpec {
            name: "fastforge_workflow_validate",
            description: "Validate a workflow YAML file and return parsed triggers, jobs, and any syntax/schema errors.",
            tier: ToolTier::ReadOnly,
            destructive: false,
            idempotent: true,
            open_world: false,
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "file": {
                            "type": "string",
                            "description": "Path to the workflow YAML file (relative to workspace)."
                        }
                    },
                    "required": ["file"],
                    "additionalProperties": false
                })
            },
        },
        ToolSpec {
            name: "fastforge_build",
            description: "Build the application in the workspace for a target platform without packaging.",
            tier: ToolTier::LocalMutating,
            destructive: false,
            idempotent: false,
            open_world: false,
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "platform": {
                            "type": "string",
                            "description": "Target platform (android, ios, macos, windows, linux, web, ohos)."
                        },
                        "target": {
                            "type": "string",
                            "description": "Optional build target (e.g. apk, aab, ipa, dmg)."
                        },
                        "mode": {
                            "type": "string",
                            "enum": ["release", "profile", "debug"],
                            "description": "Build mode (defaults to release)."
                        },
                        "flavor": {
                            "type": "string",
                            "description": "Optional build flavor."
                        },
                        "build_args": {
                            "type": "object",
                            "additionalProperties": { "type": "string" },
                            "description": "Additional build key-value arguments forwarded via `--flutter-build-args`."
                        }
                    },
                    "additionalProperties": false
                })
            },
        },
        ToolSpec {
            name: "fastforge_package",
            description: "Build and package the application into distributable artifact(s) for the requested target formats.",
            tier: ToolTier::LocalMutating,
            destructive: false,
            idempotent: false,
            open_world: false,
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "platform": {
                            "type": "string",
                            "description": "Target platform (optional when inferable from targets)."
                        },
                        "targets": {
                            "type": "array",
                            "items": { "type": "string" },
                            "minItems": 1,
                            "description": "Package target formats (e.g. [\"deb\", \"appimage\"] or [\"dmg\", \"zip\"])."
                        },
                        "mode": {
                            "type": "string",
                            "enum": ["release", "profile", "debug"],
                            "description": "Build mode (defaults to release)."
                        },
                        "flavor": {
                            "type": "string",
                            "description": "Optional build flavor."
                        },
                        "output": {
                            "type": "string",
                            "description": "Optional output directory (defaults to dist/)."
                        },
                        "skip_build": {
                            "type": "boolean",
                            "description": "Skip building and package existing build output."
                        },
                        "input_dir": {
                            "type": "string",
                            "description": "Prebuilt application directory to package directly (requires `app_name`, `app_binary`, and `app_version`; conflicts with `skip_build`)."
                        },
                        "app_name": {
                            "type": "string",
                            "description": "Application name used in artifact filenames with `input_dir`."
                        },
                        "app_binary": {
                            "type": "string",
                            "description": "Main executable filename (without `.exe` on Windows) with `input_dir`."
                        },
                        "app_version": {
                            "type": "string",
                            "description": "Version of the prebuilt application (e.g. `1.2.3+4`) with `input_dir`."
                        },
                        "build_args": {
                            "type": "object",
                            "additionalProperties": { "type": "string" },
                            "description": "Additional build key-value arguments forwarded via `--flutter-build-args`."
                        }
                    },
                    "required": ["targets"],
                    "additionalProperties": false
                })
            },
        },
        ToolSpec {
            name: "fastforge_workflow_run",
            description: "Run a local workflow file in the workspace.",
            tier: ToolTier::LocalMutating,
            destructive: false,
            idempotent: false,
            open_world: true,
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "file": {
                            "type": "string",
                            "description": "Path to workflow YAML file (relative to workspace)."
                        },
                        "event": {
                            "type": "string",
                            "description": "Trigger event name (defaults to workflow_dispatch)."
                        },
                        "inputs": {
                            "type": "object",
                            "additionalProperties": { "type": "string" },
                            "description": "Workflow input key-value pairs."
                        }
                    },
                    "required": ["file"],
                    "additionalProperties": false
                })
            },
        },
        ToolSpec {
            name: "fastforge_publish",
            description: "Publish a built artifact to external store(s) or distribution targets. Disabled unless server started with `--allow-publish` AND called with `confirm: true`.",
            tier: ToolTier::Publish,
            destructive: true,
            idempotent: false,
            open_world: true,
            input_schema: || {
                json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Path to the artifact file to publish (relative to workspace)."
                        },
                        "targets": {
                            "type": "array",
                            "items": { "type": "string" },
                            "minItems": 1,
                            "description": "Publish targets (e.g. [\"github\"], [\"appstore\"], [\"playstore\"], [\"s3\"])."
                        },
                        "app_version": {
                            "type": "string",
                            "description": "Optional app version (e.g. 1.2.3+4)."
                        },
                        "publish_args": {
                            "type": "object",
                            "additionalProperties": { "type": "string" },
                            "description": "Additional `--publish-arg key=value` arguments."
                        },
                        "confirm": {
                            "type": "boolean",
                            "description": "Must be explicitly `true` to confirm publishing to external targets."
                        }
                    },
                    "required": ["path", "targets", "confirm"],
                    "additionalProperties": false
                })
            },
        },
    ]
}

pub async fn execute(args: &McpArgs) -> Result<()> {
    let policy = McpPolicy::from_args(args)?;
    if args.print_config {
        let snippet = render_client_config_snippet(args, &policy);
        println!("{}", serde_json::to_string_pretty(&snippet)?);
        return Ok(());
    }

    let _ = args.transport;
    let server = McpServer::new(policy);
    tokio::task::spawn_blocking(move || {
        let stdin = io::stdin();
        let stdout = io::stdout();
        server.serve_io(stdin.lock(), stdout.lock())
    })
    .await?
}

fn render_client_config_snippet(args: &McpArgs, policy: &McpPolicy) -> Value {
    let mut cmd_args = vec!["mcp".to_string()];
    if args.workspace.is_some() {
        cmd_args.push("--workspace".to_string());
        cmd_args.push(policy.workspace.display().to_string());
    }
    if policy.read_only {
        cmd_args.push("--read-only".to_string());
    }
    if policy.allow_publish {
        cmd_args.push("--allow-publish".to_string());
    }
    if policy.allow_outside_workspace {
        cmd_args.push("--allow-outside-workspace".to_string());
    }
    if !args.allow_tools.is_empty() {
        cmd_args.push("--allow-tools".to_string());
        cmd_args.push(args.allow_tools.join(","));
    }
    json!({
        "mcpServers": {
            "fastforge": {
                "command": "fastforge",
                "args": cmd_args
            }
        }
    })
}

pub(crate) struct McpServer {
    policy: McpPolicy,
    tools: Vec<ToolSpec>,
}

impl McpServer {
    pub(crate) fn new(policy: McpPolicy) -> Self {
        Self {
            policy,
            tools: all_tools(),
        }
    }

    pub(crate) fn serve_io<R: BufRead, W: Write>(&self, reader: R, mut writer: W) -> Result<()> {
        for line in reader.lines() {
            let line = line?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(response) = self.handle_line(trimmed) {
                let serialized = serde_json::to_string(&response)?;
                writeln!(writer, "{serialized}")?;
                writer.flush()?;
            }
        }
        Ok(())
    }

    pub(crate) fn handle_line(&self, line: &str) -> Option<Value> {
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                return Some(jsonrpc_error(
                    Value::Null,
                    -32700,
                    format!("Parse error: {e}"),
                ));
            }
        };

        let Some(obj) = req.as_object() else {
            return Some(jsonrpc_error(
                Value::Null,
                -32600,
                "Invalid Request: expected JSON object".to_string(),
            ));
        };

        // Notifications omit `id` and MUST NOT receive a JSON-RPC response.
        let id = obj.get("id").cloned();
        let method = match obj.get("method").and_then(Value::as_str) {
            Some(m) => m,
            None => {
                return id.map(|req_id| {
                    jsonrpc_error(req_id, -32600, "Invalid Request: missing `method`".into())
                });
            }
        };
        let params = obj.get("params").cloned().unwrap_or(Value::Null);

        if id.is_none() || method.starts_with("notifications/") {
            return None;
        }
        let req_id = id.unwrap();

        let response = match method {
            "initialize" => self.handle_initialize(req_id, &params),
            "ping" => jsonrpc_ok(req_id, json!({})),
            "tools/list" => self.handle_tools_list(req_id),
            "tools/call" => self.handle_tools_call(req_id, &params),
            "resources/list" => self.handle_resources_list(req_id),
            "resources/read" => self.handle_resources_read(req_id, &params),
            other => jsonrpc_error(req_id, -32601, format!("Method not found: {other}")),
        };
        Some(response)
    }

    fn handle_initialize(&self, id: Value, params: &Value) -> Value {
        let requested = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(PROTOCOL_VERSION_DEFAULT);
        let negotiated = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
            requested
        } else {
            PROTOCOL_VERSION_DEFAULT
        };

        let instructions = format!(
            "Fastforge MCP server running in `{}` mode for workspace `{}`. {}",
            self.policy.mode_label(),
            self.policy.workspace.display(),
            if self.policy.read_only {
                "Read-only inspection tools only."
            } else if self.policy.allow_publish {
                "Local build/package and publishing tools are enabled (`fastforge_publish` still requires `confirm: true`)."
            } else {
                "Local inspection, build, package, and workflow tools are enabled; publishing is disabled unless started with `--allow-publish`."
            }
        );

        jsonrpc_ok(
            id,
            json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false }
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": env!("FASTFORGE_BUILD_VERSION")
                },
                "instructions": instructions
            }),
        )
    }

    fn handle_tools_list(&self, id: Value) -> Value {
        let tools: Vec<Value> = self
            .tools
            .iter()
            .filter(|t| self.policy.is_tool_allowed(t))
            .map(ToolSpec::to_mcp_json)
            .collect();
        jsonrpc_ok(id, json!({ "tools": tools }))
    }

    fn handle_tools_call(&self, id: Value, params: &Value) -> Value {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return jsonrpc_error(id, -32602, "Invalid params: missing tool `name`".into());
        };
        let arguments = params
            .get("arguments")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let Some(spec) = self.tools.iter().find(|t| t.name == name) else {
            return jsonrpc_error(id, -32602, format!("Unknown tool: `{name}`"));
        };

        if !self.policy.is_tool_allowed(spec) {
            let reason = match spec.tier {
                ToolTier::Publish if !self.policy.allow_publish && !self.policy.read_only => {
                    format!(
                        "Tool `{name}` is disabled by default for safety. Restart the MCP server with `fastforge mcp --allow-publish` to enable publishing."
                    )
                }
                _ if self.policy.read_only => {
                    format!(
                        "Tool `{name}` is blocked because the MCP server is running in `--read-only` mode."
                    )
                }
                _ => {
                    format!(
                        "Tool `{name}` is not permitted by the configured `--allow-tools` policy."
                    )
                }
            };
            return jsonrpc_ok(id, tool_error_result(reason));
        }

        let outcome = match name {
            "fastforge_doctor" => self.tool_doctor(&arguments),
            "fastforge_project_info" => self.tool_project_info(),
            "fastforge_analyze" => self.tool_analyze(&arguments),
            "fastforge_list_artifacts" => self.tool_list_artifacts(&arguments),
            "fastforge_workflow_list" => self.tool_workflow_list(),
            "fastforge_workflow_validate" => self.tool_workflow_validate(&arguments),
            "fastforge_build" => self.tool_build(&arguments),
            "fastforge_package" => self.tool_package(&arguments),
            "fastforge_workflow_run" => self.tool_workflow_run(&arguments),
            "fastforge_publish" => self.tool_publish(&arguments),
            _ => Err(anyhow!("Unhandled tool `{name}`")),
        };

        match outcome {
            Ok(payload) => jsonrpc_ok(id, tool_ok_result(payload)),
            Err(err) => jsonrpc_ok(id, tool_error_result(err.to_string())),
        }
    }

    fn handle_resources_list(&self, id: Value) -> Value {
        jsonrpc_ok(
            id,
            json!({
                "resources": [
                    {
                        "uri": "fastforge://workspace/config",
                        "name": "Fastforge Workspace Configuration",
                        "description": "Parsed .fastforge/config.yaml with sensitive credential values redacted.",
                        "mimeType": "application/json"
                    },
                    {
                        "uri": "fastforge://workspace/doctor",
                        "name": "Fastforge Environment Doctor Report",
                        "description": "Live toolchain and environment readiness diagnostics for the workspace.",
                        "mimeType": "application/json"
                    },
                    {
                        "uri": "fastforge://workspace/workflows",
                        "name": "Fastforge Workspace Workflows",
                        "description": "Discovered workflow definitions under .fastforge/workflows, .minact/workflows, and .github/workflows.",
                        "mimeType": "application/json"
                    }
                ]
            }),
        )
    }

    fn handle_resources_read(&self, id: Value, params: &Value) -> Value {
        let Some(uri) = params.get("uri").and_then(Value::as_str) else {
            return jsonrpc_error(id, -32602, "Invalid params: missing resource `uri`".into());
        };
        let payload = match uri {
            "fastforge://workspace/config" => self.read_redacted_config_json(),
            "fastforge://workspace/doctor" => self.tool_doctor(&Map::new()),
            "fastforge://workspace/workflows" => self.tool_workflow_list(),
            _ => {
                return jsonrpc_error(id, -32602, format!("Unknown resource URI: `{uri}`"));
            }
        };
        match payload {
            Ok(val) => {
                let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                jsonrpc_ok(
                    id,
                    json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "application/json",
                            "text": text
                        }]
                    }),
                )
            }
            Err(err) => jsonrpc_error(id, -32603, err.to_string()),
        }
    }

    // ── Read-only tools ──────────────────────────────────────────────────────

    fn tool_doctor(&self, args: &Map<String, Value>) -> Result<Value> {
        let raw_platforms = get_string_array(args, "platforms")?;
        let mut platforms = Vec::new();
        for p in raw_platforms {
            let parsed: Platform = p
                .parse()
                .map_err(|e| anyhow!("Invalid platform `{p}`: {e}"))?;
            if !platforms.contains(&parsed) {
                platforms.push(parsed);
            }
        }
        let options = DoctorOptions {
            fastforge_version: env!("FASTFORGE_BUILD_VERSION").to_string(),
            cwd: self.policy.workspace.clone(),
            platforms,
            targets: get_string_array(args, "targets")?,
            builders: get_string_array(args, "builders")?,
            publishers: get_string_array(args, "publishers")?,
            all: get_bool(args, "all", false)?,
            host_os: Platform::current(),
        };
        let report = doctor::run(&options);
        Ok(serde_json::to_value(report)?)
    }

    fn tool_project_info(&self) -> Result<Value> {
        let root = &self.policy.workspace;
        let mut stacks = Vec::new();
        if root.join("pubspec.yaml").is_file() {
            stacks.push("flutter");
        }
        if root.join("Cargo.toml").is_file() {
            stacks.push("cargo");
        }
        if root.join("go.mod").is_file() {
            stacks.push("go");
        }
        if is_electron_project(root) {
            stacks.push("electron");
        }
        if is_react_native_project(root) {
            stacks.push("react-native");
        }
        if root.join("gradlew").is_file()
            || root.join("app/build.gradle").is_file()
            || root.join("app/build.gradle.kts").is_file()
        {
            stacks.push("gradle");
        }
        if let Ok(entries) = std::fs::read_dir(root) {
            let mut has_xcode = false;
            let mut has_dotnet = false;
            for entry in entries.flatten() {
                let ext = entry
                    .path()
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase);
                match ext.as_deref() {
                    Some("xcodeproj" | "xcworkspace") => has_xcode = true,
                    Some("csproj" | "fsproj" | "vbproj" | "sln") => has_dotnet = true,
                    _ => {}
                }
            }
            if has_xcode {
                stacks.push("xcode");
            }
            if has_dotnet {
                stacks.push("dotnet");
            }
        }

        let mut platforms = Vec::new();
        for p in Platform::all() {
            if root.join(p.as_str()).is_dir() {
                platforms.push(p.as_str());
            }
        }

        let config = self.read_redacted_config_json()?;
        let dist_dir = root.join("dist");
        let dist_artifacts = if dist_dir.is_dir() {
            scan_artifacts(&dist_dir, root)?.len()
        } else {
            0
        };

        Ok(json!({
            "workspace": root.display().to_string(),
            "mode": self.policy.mode_label(),
            "host_platform": Platform::current().map(|p| p.as_str()),
            "detected_stacks": stacks,
            "platform_directories": platforms,
            "has_fastforge_config": root.join(".fastforge/config.yaml").is_file(),
            "has_legacy_distribute_options": root.join("distribute_options.yaml").is_file(),
            "dist_artifact_count": dist_artifacts,
            "config": config,
        }))
    }

    fn read_redacted_config_json(&self) -> Result<Value> {
        let cfg_path = self.policy.workspace.join(".fastforge/config.yaml");
        if !cfg_path.is_file() {
            return Ok(json!({ "present": false }));
        }
        let raw = std::fs::read_to_string(&cfg_path)?;
        let yaml_val: serde_yaml::Value = serde_yaml::from_str(&raw)
            .map_err(|e| anyhow!("Failed to parse {}: {e}", cfg_path.display()))?;
        let mut json_val = serde_json::to_value(yaml_val)?;
        redact_sensitive_json(&mut json_val);
        Ok(json!({
            "present": true,
            "path": ".fastforge/config.yaml",
            "data": json_val,
        }))
    }

    fn tool_analyze(&self, args: &Map<String, Value>) -> Result<Value> {
        let raw_paths = get_string_array(args, "paths")?;
        if raw_paths.is_empty() {
            return Err(anyhow!(
                "`paths` must contain at least one file or directory path."
            ));
        }
        let mut resolved = Vec::with_capacity(raw_paths.len());
        for p in &raw_paths {
            let path = resolve_workspace_path(
                &self.policy.workspace,
                p,
                self.policy.allow_outside_workspace,
                true,
            )?;
            resolved.push(path.display().to_string());
        }
        analyze::analyze_paths_json(&resolved)
    }

    fn tool_list_artifacts(&self, args: &Map<String, Value>) -> Result<Value> {
        let dir_arg = get_optional_string(args, "dir")?.unwrap_or_else(|| "dist".to_string());
        let target = resolve_workspace_path(
            &self.policy.workspace,
            &dir_arg,
            self.policy.allow_outside_workspace,
            false,
        )?;
        if !target.exists() {
            return Ok(json!({
                "directory": dir_arg,
                "exists": false,
                "artifacts": []
            }));
        }
        if !target.is_dir() {
            return Err(anyhow!("Not a directory: {}", target.display()));
        }
        let artifacts = scan_artifacts(&target, &self.policy.workspace)?;
        Ok(json!({
            "directory": dir_arg,
            "exists": true,
            "count": artifacts.len(),
            "artifacts": artifacts
        }))
    }

    fn tool_workflow_list(&self) -> Result<Value> {
        let mut paths = vec![SearchPath::dir(".fastforge/workflows")];
        paths.extend(WorkflowParser::default_search_paths());
        let discovered = WorkflowParser::discover_workflows_in(&self.policy.workspace, &paths)
            .map_err(|e| anyhow!("Failed to discover workflows: {e}"))?;

        let mut workflows = Vec::new();
        for wf in discovered {
            let rel = wf
                .file_path
                .as_ref()
                .map(|p| {
                    p.strip_prefix(&self.policy.workspace)
                        .unwrap_or(p)
                        .to_string_lossy()
                        .replace('\\', "/")
                })
                .unwrap_or_else(|| "unknown".to_string());
            let jobs: Vec<Value> = wf
                .jobs
                .iter()
                .map(|(job_id, job)| {
                    json!({
                        "id": job_id,
                        "name": job.name,
                        "runs_on": job.runs_on,
                        "needs": job.needs,
                        "step_count": job.steps.len(),
                    })
                })
                .collect();
            workflows.push(json!({
                "name": wf.name,
                "path": rel,
                "jobs": jobs,
            }));
        }

        Ok(json!({
            "count": workflows.len(),
            "workflows": workflows
        }))
    }

    fn tool_workflow_validate(&self, args: &Map<String, Value>) -> Result<Value> {
        let file = get_required_string(args, "file")?;
        let resolved = resolve_workspace_path(
            &self.policy.workspace,
            &file,
            self.policy.allow_outside_workspace,
            true,
        )?;
        match WorkflowParser::parse_file(&resolved) {
            Ok(wf) => {
                let jobs: Vec<Value> = wf
                    .jobs
                    .iter()
                    .map(|(job_id, job)| {
                        json!({
                            "id": job_id,
                            "name": job.name,
                            "runs_on": job.runs_on,
                            "needs": job.needs,
                            "step_count": job.steps.len(),
                        })
                    })
                    .collect();
                Ok(json!({
                    "valid": true,
                    "file": file,
                    "name": wf.name,
                    "jobs": jobs
                }))
            }
            Err(err) => Ok(json!({
                "valid": false,
                "file": file,
                "error": err.to_string()
            })),
        }
    }

    // ── Subprocess-backed mutating tools ─────────────────────────────────────

    fn tool_build(&self, args: &Map<String, Value>) -> Result<Value> {
        let argv = build_build_argv(args)?;
        self.run_fastforge_subcommand(&argv)
    }

    fn tool_package(&self, args: &Map<String, Value>) -> Result<Value> {
        let argv = build_package_argv(args, &self.policy)?;
        let mut res = self.run_fastforge_subcommand(&argv)?;
        let out_dir = get_optional_string(args, "output")?.unwrap_or_else(|| "dist".to_string());
        if let Ok(resolved_out) = resolve_workspace_path(
            &self.policy.workspace,
            &out_dir,
            self.policy.allow_outside_workspace,
            false,
        ) && resolved_out.is_dir()
            && let Ok(artifacts) = scan_artifacts(&resolved_out, &self.policy.workspace)
            && let Some(obj) = res.as_object_mut()
        {
            obj.insert("artifacts".into(), Value::Array(artifacts));
        }
        Ok(res)
    }

    fn tool_workflow_run(&self, args: &Map<String, Value>) -> Result<Value> {
        let argv = build_workflow_run_argv(args, &self.policy)?;
        self.run_fastforge_subcommand(&argv)
    }

    fn tool_publish(&self, args: &Map<String, Value>) -> Result<Value> {
        let confirm = get_bool(args, "confirm", false)?;
        if !confirm {
            return Err(anyhow!(
                "`fastforge_publish` requires `confirm: true` to explicitly authorize publishing to external targets."
            ));
        }
        let argv = build_publish_argv(args, &self.policy)?;
        self.run_fastforge_subcommand(&argv)
    }

    fn run_fastforge_subcommand(&self, argv: &[String]) -> Result<Value> {
        let exe = std::env::current_exe()?;
        let start = Instant::now();
        let output = Command::new(&exe)
            .arg("--no-version-check")
            .args(argv)
            .current_dir(&self.policy.workspace)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| anyhow!("Failed to invoke fastforge subprocess: {e}"))?;

        let duration_ms = start.elapsed().as_millis();
        let exit_code = output.status.code().unwrap_or(-1);
        let stdout = truncate_output(&String::from_utf8_lossy(&output.stdout));
        let stderr = truncate_output(&String::from_utf8_lossy(&output.stderr));
        let success = output.status.success();

        let payload = json!({
            "success": success,
            "exit_code": exit_code,
            "duration_ms": duration_ms,
            "command": format!("fastforge {}", argv.join(" ")),
            "stdout": stdout,
            "stderr": stderr,
        });

        if success {
            Ok(payload)
        } else {
            Err(anyhow!(
                "Command `fastforge {}` exited with code {exit_code}:\n{}\n{}",
                argv.join(" "),
                stderr.trim(),
                stdout.trim()
            ))
        }
    }
}

// ── Argv builders (validated against flag injection) ─────────────────────────

fn validate_safe_value(name: &str, value: &str) -> Result<()> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("Argument `{name}` cannot be empty."));
    }
    if trimmed.starts_with('-') {
        return Err(anyhow!(
            "Argument `{name}` value `{trimmed}` cannot start with `-`."
        ));
    }
    Ok(())
}

fn validate_safe_key(name: &str, key: &str) -> Result<()> {
    let valid = !key.is_empty()
        && !key.starts_with('-')
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !valid {
        return Err(anyhow!("Invalid key `{key}` in `{name}`."));
    }
    Ok(())
}

fn build_build_argv(args: &Map<String, Value>) -> Result<Vec<String>> {
    let mut argv = vec!["build".to_string()];
    if let Some(platform) = get_optional_string(args, "platform")? {
        validate_safe_value("platform", &platform)?;
        argv.push("--platform".into());
        argv.push(platform);
    }
    if let Some(target) = get_optional_string(args, "target")? {
        validate_safe_value("target", &target)?;
        argv.push("--target".into());
        argv.push(target);
    }
    let mut extra_build_args = Vec::new();
    if let Some(mode) = get_optional_string(args, "mode")? {
        match mode.as_str() {
            "release" => {}
            "profile" => argv.push("--build-profile".into()),
            "debug" => extra_build_args.push("debug".to_string()),
            other => return Err(anyhow!("Invalid build mode `{other}`")),
        }
    }
    if let Some(flavor) = get_optional_string(args, "flavor")? {
        validate_safe_value("flavor", &flavor)?;
        argv.push("--build-flavor".into());
        argv.push(flavor);
    }
    for (k, v) in get_string_map(args, "build_args")? {
        extra_build_args.push(format_flutter_build_arg_item(&k, &v)?);
    }
    if !extra_build_args.is_empty() {
        argv.push("--flutter-build-args".into());
        argv.push(extra_build_args.join(","));
    }
    Ok(argv)
}

fn format_flutter_build_arg_item(key: &str, value: &str) -> Result<String> {
    validate_safe_key("build_args", key)?;
    if value.contains(',') {
        return Err(anyhow!(
            "Value for `build_args.{key}` cannot contain `,` when forwarded via `--flutter-build-args`."
        ));
    }
    if value == "true" {
        Ok(key.to_string())
    } else if value.contains('=') {
        Err(anyhow!(
            "Value for `build_args.{key}` cannot contain `=` when forwarded via `--flutter-build-args`."
        ))
    } else {
        Ok(format!("{key}={value}"))
    }
}

fn build_package_argv(args: &Map<String, Value>, policy: &McpPolicy) -> Result<Vec<String>> {
    let targets = get_string_array(args, "targets")?;
    if targets.is_empty() {
        return Err(anyhow!(
            "`targets` must contain at least one target format."
        ));
    }
    for t in &targets {
        validate_safe_value("targets", t)?;
    }
    let mut argv = vec!["package".to_string()];
    if let Some(platform) = get_optional_string(args, "platform")? {
        validate_safe_value("platform", &platform)?;
        argv.push("--platform".into());
        argv.push(platform);
    }
    argv.push("--targets".into());
    argv.push(targets.join(","));

    let mut extra_build_args = Vec::new();
    if let Some(mode) = get_optional_string(args, "mode")? {
        match mode.as_str() {
            "release" => {}
            "profile" => extra_build_args.push("profile".to_string()),
            "debug" => extra_build_args.push("debug".to_string()),
            other => return Err(anyhow!("Invalid build mode `{other}`")),
        }
    }
    if let Some(flavor) = get_optional_string(args, "flavor")? {
        validate_safe_value("flavor", &flavor)?;
        argv.push("--build-flavor".into());
        argv.push(flavor);
    }
    if let Some(output) = get_optional_string(args, "output")? {
        let resolved = resolve_workspace_path(
            &policy.workspace,
            &output,
            policy.allow_outside_workspace,
            false,
        )?;
        argv.push("--output".into());
        argv.push(resolved.display().to_string());
    }
    let skip_build = get_bool(args, "skip_build", false)?;
    if skip_build {
        argv.push("--skip-build".into());
    }
    let input_dir = get_optional_string(args, "input_dir")?;
    let app_name = get_optional_string(args, "app_name")?;
    let app_binary = get_optional_string(args, "app_binary")?;
    let app_version = get_optional_string(args, "app_version")?;

    if let Some(input_dir) = input_dir {
        if skip_build {
            return Err(anyhow!("`input_dir` cannot be combined with `skip_build`."));
        }
        let name = app_name
            .ok_or_else(|| anyhow!("`app_name` is required when `input_dir` is specified."))?;
        let binary = app_binary
            .ok_or_else(|| anyhow!("`app_binary` is required when `input_dir` is specified."))?;
        let version = app_version
            .ok_or_else(|| anyhow!("`app_version` is required when `input_dir` is specified."))?;
        validate_safe_value("app_name", &name)?;
        validate_safe_value("app_binary", &binary)?;
        validate_safe_value("app_version", &version)?;
        let resolved = resolve_workspace_path(
            &policy.workspace,
            &input_dir,
            policy.allow_outside_workspace,
            true,
        )?;
        argv.push("--input-dir".into());
        argv.push(resolved.display().to_string());
        argv.push("--app-name".into());
        argv.push(name);
        argv.push("--app-binary".into());
        argv.push(binary);
        argv.push("--app-version".into());
        argv.push(version);
    } else if app_name.is_some() || app_binary.is_some() || app_version.is_some() {
        return Err(anyhow!(
            "`app_name`, `app_binary`, and `app_version` are only valid when `input_dir` is specified."
        ));
    }

    for (k, v) in get_string_map(args, "build_args")? {
        extra_build_args.push(format_flutter_build_arg_item(&k, &v)?);
    }
    if !extra_build_args.is_empty() {
        argv.push("--flutter-build-args".into());
        argv.push(extra_build_args.join(","));
    }
    Ok(argv)
}

fn build_workflow_run_argv(args: &Map<String, Value>, policy: &McpPolicy) -> Result<Vec<String>> {
    let file = get_required_string(args, "file")?;
    let resolved = resolve_workspace_path(
        &policy.workspace,
        &file,
        policy.allow_outside_workspace,
        true,
    )?;
    let mut argv = vec![
        "workflow".to_string(),
        "run".to_string(),
        "--file".to_string(),
        resolved.display().to_string(),
        "--workspace".to_string(),
        policy.workspace.display().to_string(),
    ];
    if let Some(event) = get_optional_string(args, "event")? {
        validate_safe_value("event", &event)?;
        argv.push("--event".into());
        argv.push(event);
    }
    for (k, v) in get_string_map(args, "inputs")? {
        validate_safe_key("inputs", &k)?;
        argv.push("--input".into());
        argv.push(format!("{k}={v}"));
    }
    Ok(argv)
}

fn build_publish_argv(args: &Map<String, Value>, policy: &McpPolicy) -> Result<Vec<String>> {
    let path = get_required_string(args, "path")?;
    let resolved = resolve_workspace_path(
        &policy.workspace,
        &path,
        policy.allow_outside_workspace,
        true,
    )?;
    let targets = get_string_array(args, "targets")?;
    if targets.is_empty() {
        return Err(anyhow!(
            "`targets` must contain at least one publish target."
        ));
    }
    for t in &targets {
        validate_safe_value("targets", t)?;
    }
    let mut argv = vec![
        "publish".to_string(),
        "--path".to_string(),
        resolved.display().to_string(),
        "--targets".to_string(),
        targets.join(","),
    ];
    if let Some(version) = get_optional_string(args, "app_version")? {
        validate_safe_value("app_version", &version)?;
        argv.push("--app-version".into());
        argv.push(version);
    }
    for (k, v) in get_string_map(args, "publish_args")? {
        validate_safe_key("publish_args", &k)?;
        argv.push("--publish-arg".into());
        argv.push(format!("{k}={v}"));
    }
    Ok(argv)
}

// ── Path confinement, redaction, scanning & JSON-RPC helpers ─────────────────

/// Resolves `raw_path` relative to `workspace` and rejects paths escaping
/// `workspace` unless `allow_outside` is `true`.
pub(crate) fn resolve_workspace_path(
    workspace: &Path,
    raw_path: &str,
    allow_outside: bool,
    must_exist: bool,
) -> Result<PathBuf> {
    let input = Path::new(raw_path);
    let candidate = if input.is_absolute() {
        input.to_path_buf()
    } else {
        workspace.join(input)
    };

    if must_exist && !candidate.exists() {
        return Err(anyhow!("Path does not exist: {}", candidate.display()));
    }

    let resolved = if candidate.exists() {
        std::fs::canonicalize(&candidate)?
    } else {
        // Canonicalize the deepest existing ancestor so symlinks inside the
        // workspace cannot escape containment for not-yet-created paths.
        let normalized = normalize_lexical(&candidate);
        let mut existing = normalized.as_path();
        let mut tail: Vec<std::ffi::OsString> = Vec::new();
        while !existing.exists() {
            let Some(name) = existing.file_name() else {
                break;
            };
            tail.push(name.to_os_string());
            let Some(parent) = existing.parent() else {
                break;
            };
            existing = parent;
        }
        let mut base = if existing.exists() {
            std::fs::canonicalize(existing)?
        } else {
            normalized
        };
        for seg in tail.into_iter().rev() {
            base.push(seg);
        }
        base
    };

    if !allow_outside {
        let canonical_ws =
            std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
        if !resolved.starts_with(&canonical_ws) {
            return Err(anyhow!(
                "Path `{raw_path}` resolves outside workspace `{}`. Start with `--allow-outside-workspace` to permit external paths.",
                workspace.display()
            ));
        }
    }

    Ok(resolved)
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "secret",
        "token",
        "password",
        "passwd",
        "api_key",
        "apikey",
        "private_key",
        "privatekey",
        "credential",
        "signing_key",
        "key_content",
        "pem",
        "p12",
        "keystore_pass",
        "key_pass",
        "auth",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn redact_sensitive_json(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if is_sensitive_key(k) {
                    if !v.is_null() && !v.is_object() {
                        *v = Value::String("[REDACTED]".to_string());
                    } else {
                        redact_sensitive_json(v);
                    }
                } else {
                    redact_sensitive_json(v);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_sensitive_json(item);
            }
        }
        _ => {}
    }
}

fn scan_artifacts(dir: &Path, workspace: &Path) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    scan_artifacts_recursive(dir, workspace, 0, &mut items)?;
    items.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(items)
}

fn scan_artifacts_recursive(
    dir: &Path,
    workspace: &Path,
    depth: usize,
    out: &mut Vec<Value>,
) -> Result<()> {
    if depth > 8 {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let rel = path
            .strip_prefix(workspace)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("app"))
            {
                out.push(json!({
                    "path": rel,
                    "format": "app",
                    "is_directory": true,
                }));
            } else {
                scan_artifacts_recursive(&path, workspace, depth + 1, out)?;
            }
        } else if path.is_file() {
            let meta = entry.metadata()?;
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let format = if name.ends_with(".tar.gz") {
                "tar.gz".to_string()
            } else if name.ends_with(".pkg.tar.zst") {
                "pacman".to_string()
            } else {
                path.extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase()
            };
            out.push(json!({
                "path": rel,
                "format": format,
                "size_bytes": meta.len(),
                "is_directory": false,
            }));
        }
    }
    Ok(())
}

fn truncate_output(text: &str) -> String {
    if text.len() <= MAX_OUTPUT_CHARS {
        return text.to_string();
    }
    let mut end = MAX_OUTPUT_CHARS;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n... [truncated]", &text[..end])
}

fn get_optional_string(args: &Map<String, Value>, key: &str) -> Result<Option<String>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Some(_) => Err(anyhow!("Argument `{key}` must be a string.")),
    }
}

fn get_required_string(args: &Map<String, Value>, key: &str) -> Result<String> {
    get_optional_string(args, key)?.ok_or_else(|| anyhow!("Missing required argument `{key}`."))
}

fn get_bool(args: &Map<String, Value>, key: &str, default: bool) -> Result<bool> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(anyhow!("Argument `{key}` must be a boolean.")),
    }
}

fn get_string_array(args: &Map<String, Value>, key: &str) -> Result<Vec<String>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                match item {
                    Value::String(s) if !s.trim().is_empty() => out.push(s.trim().to_string()),
                    _ => return Err(anyhow!("All items in `{key}` must be non-empty strings.")),
                }
            }
            Ok(out)
        }
        Some(_) => Err(anyhow!("Argument `{key}` must be an array of strings.")),
    }
}

fn get_string_map(args: &Map<String, Value>, key: &str) -> Result<BTreeMap<String, String>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(obj)) => {
            let mut out = BTreeMap::new();
            for (k, v) in obj {
                let val_str = match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    _ => {
                        return Err(anyhow!(
                            "Values in `{key}` must be scalar strings/numbers/booleans."
                        ));
                    }
                };
                out.insert(k.clone(), val_str);
            }
            Ok(out)
        }
        Some(_) => Err(anyhow!("Argument `{key}` must be a JSON object.")),
    }
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: Value, code: i64, message: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn tool_ok_result(payload: Value) -> Value {
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": payload,
        "isError": false
    })
}

fn tool_error_result(message: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn test_server(workspace: &Path, read_only: bool, allow_publish: bool) -> McpServer {
        McpServer::new(McpPolicy {
            workspace: std::fs::canonicalize(workspace).unwrap(),
            read_only,
            allow_publish,
            allow_outside_workspace: false,
            allow_tools: None,
        })
    }

    #[test]
    fn jsonrpc_lifecycle_initialize_ping_and_notifications() {
        let tmp = tempfile::tempdir().unwrap();
        let server = test_server(tmp.path(), true, false);

        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"unknown/method\"}\n",
            "{not-valid-json\n"
        );
        let mut output = Vec::new();
        server.serve_io(Cursor::new(input), &mut output).unwrap();

        let lines: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        // Notification must NOT emit a response: 4 responses total.
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0]["id"], 1);
        assert_eq!(lines[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(lines[0]["result"]["serverInfo"]["name"], "fastforge");
        assert_eq!(lines[1]["id"], 2);
        assert_eq!(lines[1]["result"], json!({}));
        assert_eq!(lines[2]["id"], 3);
        assert_eq!(lines[2]["error"]["code"], -32601);
        assert_eq!(lines[3]["error"]["code"], -32700);
    }

    #[test]
    fn safety_modes_gate_mutating_and_publish_tools() {
        let tmp = tempfile::tempdir().unwrap();

        // 1. Default mode: read + local build/package allowed, publish blocked.
        let default_srv = test_server(tmp.path(), false, false);
        let list_res = default_srv
            .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
            .unwrap();
        let names: Vec<&str> = list_res["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"fastforge_doctor"));
        assert!(names.contains(&"fastforge_package"));
        assert!(!names.contains(&"fastforge_publish"));

        let blocked_pub = default_srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fastforge_publish","arguments":{"path":"a.apk","targets":["github"],"confirm":true}}}"#,
            )
            .unwrap();
        assert_eq!(blocked_pub["result"]["isError"], true);
        assert!(
            blocked_pub["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("--allow-publish")
        );

        // 2. Read-only mode: blocks package/build/workflow_run/publish.
        let ro_srv = test_server(tmp.path(), true, false);
        let ro_list = ro_srv
            .handle_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#)
            .unwrap();
        let ro_names: Vec<&str> = ro_list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(ro_names.contains(&"fastforge_doctor"));
        assert!(ro_names.contains(&"fastforge_analyze"));
        assert!(!ro_names.contains(&"fastforge_package"));
        assert!(!ro_names.contains(&"fastforge_build"));
        assert!(!ro_names.contains(&"fastforge_publish"));

        let blocked_pkg = ro_srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"fastforge_package","arguments":{"targets":["zip"]}}}"#,
            )
            .unwrap();
        assert_eq!(blocked_pkg["result"]["isError"], true);
        assert!(
            blocked_pkg["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("--read-only")
        );

        // 3. Publish-enabled mode: still requires `confirm: true`.
        let pub_srv = test_server(tmp.path(), false, true);
        let unconfirmed = pub_srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"fastforge_publish","arguments":{"path":"a.apk","targets":["github"],"confirm":false}}}"#,
            )
            .unwrap();
        assert_eq!(unconfirmed["result"]["isError"], true);
        assert!(
            unconfirmed["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("confirm: true")
        );
    }

    #[test]
    fn project_info_redacts_secrets_and_lists_artifacts_and_workflows() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("Cargo.toml"),
            "[package]\nname = \"demo\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(tmp.path().join(".fastforge/workflows")).unwrap();
        std::fs::write(
            tmp.path().join(".fastforge/config.yaml"),
            "project:\n  display_name: Demo\nenv:\n  GITHUB_TOKEN: ghp_super_secret\n  APP_ENV: prod\n",
        )
        .unwrap();
        std::fs::write(
            tmp.path().join(".fastforge/workflows/ci.yml"),
            "name: CI\non: workflow_dispatch\njobs:\n  check:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n",
        )
        .unwrap();
        std::fs::create_dir_all(tmp.path().join("dist/1.0.0")).unwrap();
        std::fs::write(
            tmp.path().join("dist/1.0.0/demo-1.0.0-linux.tar.gz"),
            b"abc",
        )
        .unwrap();

        let server = test_server(tmp.path(), true, false);

        // Project info + secret redaction
        let info_res = server
            .handle_line(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"fastforge_project_info","arguments":{}}}"#,
            )
            .unwrap();
        let sc = &info_res["result"]["structuredContent"];
        assert_eq!(sc["detected_stacks"][0], "cargo");
        assert_eq!(sc["dist_artifact_count"], 1);
        assert_eq!(sc["config"]["data"]["env"]["GITHUB_TOKEN"], "[REDACTED]");
        assert_eq!(sc["config"]["data"]["env"]["APP_ENV"], "prod");

        // Artifact listing
        let art_res = server
            .handle_line(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fastforge_list_artifacts","arguments":{}}}"#,
            )
            .unwrap();
        assert_eq!(art_res["result"]["structuredContent"]["count"], 1);
        assert_eq!(
            art_res["result"]["structuredContent"]["artifacts"][0]["format"],
            "tar.gz"
        );

        // Workflow discovery + validation
        let wf_list = server
            .handle_line(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"fastforge_workflow_list","arguments":{}}}"#,
            )
            .unwrap();
        assert_eq!(wf_list["result"]["structuredContent"]["count"], 1);

        let wf_val = server
            .handle_line(
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"fastforge_workflow_validate","arguments":{"file":".fastforge/workflows/ci.yml"}}}"#,
            )
            .unwrap();
        assert_eq!(wf_val["result"]["structuredContent"]["valid"], true);

        // Doctor tool
        let doc_res = server
            .handle_line(
                r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"fastforge_doctor","arguments":{"targets":["zip"]}}}"#,
            )
            .unwrap();
        assert_eq!(doc_res["result"]["isError"], false);
        assert!(doc_res["result"]["structuredContent"]["summary"].is_object());

        // Resources list + read
        let r_read = server
            .handle_line(
                r#"{"jsonrpc":"2.0","id":6,"method":"resources/read","params":{"uri":"fastforge://workspace/config"}}"#,
            )
            .unwrap();
        let text = r_read["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(text.contains("[REDACTED]"));
        assert!(!text.contains("ghp_super_secret"));
    }

    #[test]
    fn workspace_path_confinement_and_flag_injection_guards() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = std::fs::canonicalize(tmp.path()).unwrap();

        assert!(resolve_workspace_path(&ws, "../outside.txt", false, false).is_err());
        assert!(resolve_workspace_path(&ws, "dist/out.apk", false, false).is_ok());

        let mut bad_args = Map::new();
        bad_args.insert("targets".into(), json!(["--malicious"]));
        let policy = McpPolicy {
            workspace: ws,
            read_only: false,
            allow_publish: true,
            allow_outside_workspace: false,
            allow_tools: None,
        };
        assert!(build_package_argv(&bad_args, &policy).is_err());
    }

    #[test]
    fn generated_subcommand_argvs_parse_with_real_clap_cli() {
        use clap::Parser;

        let tmp = tempfile::tempdir().unwrap();
        let ws = std::fs::canonicalize(tmp.path()).unwrap();
        let prebuilt_dir = ws.join("prebuilt");
        std::fs::create_dir_all(&prebuilt_dir).unwrap();
        let wf_file = ws.join(".fastforge/workflows/release.yml");
        std::fs::create_dir_all(wf_file.parent().unwrap()).unwrap();
        std::fs::write(&wf_file, "name: Release\n").unwrap();
        let artifact = ws.join("dist/app.apk");
        std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
        std::fs::write(&artifact, b"apk").unwrap();

        let policy = McpPolicy {
            workspace: ws,
            read_only: false,
            allow_publish: true,
            allow_outside_workspace: false,
            allow_tools: None,
        };

        let parse_cli = |argv: Vec<String>| {
            let full: Vec<String> = std::iter::once("fastforge".to_string())
                .chain(std::iter::once("--no-version-check".to_string()))
                .chain(argv)
                .collect();
            crate::Cli::try_parse_from(&full).unwrap_or_else(|e| {
                panic!("Clap rejected generated argv {:?}: {e}", full);
            })
        };

        // 1. fastforge build (release, profile, debug + build_args)
        for mode in ["release", "profile", "debug"] {
            let mut args = Map::new();
            args.insert("platform".into(), json!("android"));
            args.insert("target".into(), json!("apk"));
            args.insert("mode".into(), json!(mode));
            args.insert("flavor".into(), json!("prod"));
            args.insert(
                "build_args".into(),
                json!({ "obfuscate": "true", "split-debug-info": "symbols" }),
            );
            let argv = build_build_argv(&args).unwrap();
            parse_cli(argv);
        }

        // 2. fastforge package (release, profile, debug + build_args)
        for mode in ["release", "profile", "debug"] {
            let mut args = Map::new();
            args.insert("platform".into(), json!("linux"));
            args.insert("targets".into(), json!(["deb", "appimage"]));
            args.insert("mode".into(), json!(mode));
            args.insert("flavor".into(), json!("staging"));
            args.insert("output".into(), json!("dist"));
            args.insert("skip_build".into(), json!(true));
            args.insert("build_args".into(), json!({ "verbose": "true" }));
            let argv = build_package_argv(&args, &policy).unwrap();
            parse_cli(argv);
        }

        // 3. fastforge package with --input-dir + companion flags
        let mut input_args = Map::new();
        input_args.insert("platform".into(), json!("linux"));
        input_args.insert("targets".into(), json!(["zip"]));
        input_args.insert("input_dir".into(), json!("prebuilt"));
        input_args.insert("app_name".into(), json!("demo"));
        input_args.insert("app_binary".into(), json!("demo"));
        input_args.insert("app_version".into(), json!("1.2.3+4"));
        let argv = build_package_argv(&input_args, &policy).unwrap();
        parse_cli(argv);

        // Missing companion flags must error before spawning.
        let mut incomplete_input = Map::new();
        incomplete_input.insert("targets".into(), json!(["zip"]));
        incomplete_input.insert("input_dir".into(), json!("prebuilt"));
        assert!(build_package_argv(&incomplete_input, &policy).is_err());

        // 4. fastforge workflow run
        let mut wf_args = Map::new();
        wf_args.insert("file".into(), json!(".fastforge/workflows/release.yml"));
        wf_args.insert("event".into(), json!("workflow_dispatch"));
        wf_args.insert("inputs".into(), json!({ "channel": "beta" }));
        let argv = build_workflow_run_argv(&wf_args, &policy).unwrap();
        parse_cli(argv);

        // 5. fastforge publish
        let mut pub_args = Map::new();
        pub_args.insert("path".into(), json!("dist/app.apk"));
        pub_args.insert("targets".into(), json!(["github"]));
        pub_args.insert("app_version".into(), json!("1.2.3+4"));
        pub_args.insert("publish_args".into(), json!({ "github-repo": "org/repo" }));
        let argv = build_publish_argv(&pub_args, &policy).unwrap();
        parse_cli(argv);
    }
}
