# MCP Server (`fastforge mcp`)

English | [简体中文](../zh-Hans/mcp.md)

Fastforge includes a built-in [Model Context Protocol (MCP)](https://modelcontextprotocol.io/) server over stdio JSON-RPC 2.0 so AI coding agents (Claude Code, Cursor, Antigravity, Codex, etc.) can invoke Fastforge with strongly typed schemas, structured JSON outputs, and explicit safety guardrails.

## Quick Start

Print a ready-to-paste `mcpServers` JSON snippet for your AI client:

```bash
fastforge mcp --print-config
fastforge mcp --read-only --print-config
```

Example client configuration:

```json
{
  "mcpServers": {
    "fastforge": {
      "command": "fastforge",
      "args": ["mcp", "--read-only"]
    }
  }
}
```

## Safety Modes

| Launch Flags | Mode | Allowed Tools |
| --- | --- | --- |
| `fastforge mcp --read-only` | `read-only` | Read-only diagnostics, project info, artifact listing/analysis, and workflow inspection/validation only |
| `fastforge mcp` (default) | `local-build` | Read-only tools + local `build`, `package`, and `workflow_run`; **`fastforge_publish` is disabled** |
| `fastforge mcp --allow-publish` | `publish-enabled` | All tools including `fastforge_publish`, which still requires `confirm: true` on every call |

Additional protections:

- **Workspace confinement**: all path arguments are resolved inside `--workspace` (defaults to current working directory) and symlink/traversal escapes are rejected unless `--allow-outside-workspace` is explicitly passed.
- **Tool allowlist**: pass `--allow-tools fastforge_doctor,fastforge_analyze` to expose only an exact subset of tools.
- **Secret redaction**: `fastforge_project_info` and `fastforge://workspace/config` automatically redact keys containing `token`, `secret`, `password`, `api_key`, `private_key`, `credential`, `p12`, `pem`, or `auth`.
- **Clean stdio framing**: startup version checks are skipped and subprocess-backed tools capture stdout/stderr internally so child logs never corrupt JSON-RPC frames.

## Tools

### Read-Only Tools (`readOnlyHint: true`)

| Tool | Description |
| --- | --- |
| `fastforge_doctor` | Check environment, SDK, packager, and publisher toolchain readiness |
| `fastforge_project_info` | Detect project stacks, platform directories, `dist/` count, and redacted `.fastforge/config.yaml` |
| `fastforge_analyze` | Analyze `.apk`, `.aab`, `.ipa`, `.dmg`, or `.app` packages (or scan a directory) |
| `fastforge_list_artifacts` | List artifacts under `dist/` (or a custom workspace directory) with format and byte size |
| `fastforge_workflow_list` | Discover workflows under `.fastforge/workflows`, `.minact/workflows`, and `.github/workflows` |
| `fastforge_workflow_validate` | Validate a workflow YAML file and inspect parsed jobs |

### Local Mutating Tools (disabled by `--read-only`)

| Tool | Description |
| --- | --- |
| `fastforge_build` | Run `fastforge build` for a platform/target/mode/flavor |
| `fastforge_package` | Run `fastforge package` for one or more targets and return produced artifacts |
| `fastforge_workflow_run` | Run a local workflow file with optional event and inputs |

### External Publishing Tool (requires `--allow-publish` AND `confirm: true`)

| Tool | Description |
| --- | --- |
| `fastforge_publish` | Run `fastforge publish` for a workspace artifact and target provider(s) |

## Resources

| URI | Description |
| --- | --- |
| `fastforge://workspace/config` | Parsed `.fastforge/config.yaml` with sensitive fields redacted |
| `fastforge://workspace/doctor` | Live environment doctor JSON report |
| `fastforge://workspace/workflows` | Discovered workflow definitions in the workspace |
