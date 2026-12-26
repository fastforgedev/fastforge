# MCP Server（`fastforge mcp`）

[English](../en/mcp.md) | 简体中文

Fastforge 内置基于 stdio JSON-RPC 2.0 的 [Model Context Protocol (MCP)](https://modelcontextprotocol.io/) Server，便于 AI Coding Agent（Claude Code、Cursor、Antigravity、Codex 等）通过强类型 Schema 与结构化 JSON 输出安全调用 Fastforge 核心能力。

## 快速开始

打印可直接粘贴到 AI 客户端的 `mcpServers` 配置片段：

```bash
fastforge mcp --print-config
fastforge mcp --read-only --print-config
```

客户端配置示例：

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

## 安全模式

| 启动参数 | 模式 | 允许调用的工具 |
| --- | --- | --- |
| `fastforge mcp --read-only` | `read-only` | 仅限只读诊断、项目信息、产物列表/分析以及工作流发现与校验 |
| `fastforge mcp`（默认） | `local-build` | 只读工具 + 本地 `build`、`package` 与 `workflow_run`；**默认禁用 `fastforge_publish`** |
| `fastforge mcp --allow-publish` | `publish-enabled` | 启用全部工具（含 `fastforge_publish`），但每次发布调用仍要求显式传入 `confirm: true` |

更多安全保护：

- **工作区路径隔离**：所有路径参数均限制在 `--workspace`（默认当前目录）内，并拦截符号链接与 `..` 越界访问；仅在显式传入 `--allow-outside-workspace` 时放开。
- **工具白名单**：通过 `--allow-tools fastforge_doctor,fastforge_analyze` 精确限定暴露的工具集合。
- **敏感信息脱敏**：`fastforge_project_info` 与 `fastforge://workspace/config` 会自动脱敏名称包含 `token`、`secret`、`password`、`api_key`、`private_key`、`credential`、`p12`、`pem` 或 `auth` 的配置项。
- **纯净 stdio 通道**：启动时跳过版本检查，子进程工具的标准输出与错误输出全部被捕获封装为结构化响应，不会污染 JSON-RPC 协议帧。

## 工具列表

### 只读工具（`readOnlyHint: true`）

| 工具 | 说明 |
| --- | --- |
| `fastforge_doctor` | 检查环境、SDK、打包器与发布器工具链就绪状态 |
| `fastforge_project_info` | 识别项目技术栈、平台目录、`dist/` 产物数量及脱敏后的 `.fastforge/config.yaml` |
| `fastforge_analyze` | 分析 `.apk`、`.aab`、`.ipa`、`.dmg`、`.app` 安装包（或扫描目录） |
| `fastforge_list_artifacts` | 列出 `dist/`（或自定义工作区目录）下的产物、格式与体积 |
| `fastforge_workflow_list` | 发现 `.fastforge/workflows`、`.minact/workflows` 与 `.github/workflows` 下的工作流 |
| `fastforge_workflow_validate` | 校验工作流 YAML 语法与结构并返回解析出的 jobs |

### 本地执行工具（`--read-only` 模式下禁用）

| 工具 | 说明 |
| --- | --- |
| `fastforge_build` | 按指定平台、目标、模式与 flavor 执行 `fastforge build` |
| `fastforge_package` | 执行 `fastforge package` 并返回产出产物列表 |
| `fastforge_workflow_run` | 在工作区内运行指定工作流文件 |

### 外部发布工具（需同时开启 `--allow-publish` 并传 `confirm: true`）

| 工具 | 说明 |
| --- | --- |
| `fastforge_publish` | 将工作区产物发布到目标平台或应用商店 |

## 资源（Resources）

| URI | 说明 |
| --- | --- |
| `fastforge://workspace/config` | 敏感字段已脱敏的 `.fastforge/config.yaml` |
| `fastforge://workspace/doctor` | 实时环境诊断 JSON 报告 |
| `fastforge://workspace/workflows` | 当前工作区发现的工作流定义列表 |
