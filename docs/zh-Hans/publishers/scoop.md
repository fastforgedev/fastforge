# Scoop

[English](../../en/publishers/scoop.md) | 简体中文

`scoop` 目标会为 Windows 压缩包或安装包（`.zip`、`.exe`、`.msi`、`.msix`、`.7z`、`.tar.gz` 或 `.tgz`）自动计算 SHA-256 校验和、生成 [Scoop](https://scoop.sh/) 应用清单（`.json`），并通过 GitHub Contents / Pull Request API 或 `git` CLI 自动更新 Scoop Bucket 仓库。支持在 Windows、macOS 与 Linux 跨平台运行。

## 前提

- Windows 压缩包或安装包已上传到公开下载地址，例如 [GitHub Releases](github.md)。
- 满足以下任意一种推送方式：
  - **GitHub API（推荐）**：GitHub Scoop Bucket 仓库（例如 `owner/scoop-bucket`）及 Token（`SCOOP_BUCKET_GITHUB_TOKEN` 或 `GITHUB_TOKEN`）。
  - **Git CLI**：本机安装 `git`，并通过 `git-url` 指定任意 Git 仓库地址。
  - **本地预览 / Dry Run**：传入 `--publish-arg dry-run=true` 或 `--publish-arg push=false`（可配合 `output-path`），无需凭证即可在本地生成 `.json` 清单文件。

## 发布

### 直接提交到 GitHub Scoop Bucket 仓库

```bash
export SCOOP_BUCKET_GITHUB_TOKEN=<具备-bucket-仓库写权限的-pat>

fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3-windows-x64.zip \
  --target scoop \
  --app-version 1.2.3 \
  --scoop-bucket owner/scoop-bucket \
  --scoop-name my-app \
  --scoop-description "跨平台桌面应用" \
  --scoop-license MIT \
  --scoop-download-url https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3-windows-x64.zip
```

当 `download-url` 为 GitHub Release 资产地址且未显式传入 `homepage` 时，Fastforge 会自动推断 `homepage` 为 `https://github.com/<owner>/<repo>`；对于 `.zip` 产物，省略 `bin` 时会自动探测其中的 `.exe` 可执行文件。

### 多架构（`64bit` + `arm64`）清单并通过 PR 提交

```bash
fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3-x64.zip \
  --target scoop \
  --app-version 1.2.3 \
  --publish-arg bucket=owner/scoop-bucket \
  --publish-arg name=my-app \
  --publish-arg x64-url=https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3-x64.zip \
  --publish-arg arm64-path=dist/1.2.3/MyApp-1.2.3-arm64.zip \
  --publish-arg arm64-url=https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3-arm64.zip \
  --publish-arg create-pr=true
```

## 环境变量

| 变量名                       | 说明                                                                   |
| ---------------------------- | ---------------------------------------------------------------------- |
| `SCOOP_BUCKET_GITHUB_TOKEN`  | 具备 Scoop Bucket 仓库写权限的 GitHub Token（优先于 `GITHUB_TOKEN`）   |
| `GITHUB_TOKEN`               | 当 `SCOOP_BUCKET_GITHUB_TOKEN` 未设置时使用的回退 GitHub Token         |
| `SCOOP_BUCKET_REPO`          | 默认 Scoop Bucket 仓库（`owner/scoop-bucket`）                         |
| `SCOOP_BUCKET_UPSTREAM_REPO` | 可选上游仓库，用于跨仓库 Fork PR                                       |
| `SCOOP_BUCKET_BRANCH`        | 目标或基准分支                                                         |
| `SCOOP_BUCKET_GIT_URL`       | Git CLI 模式的默认远程仓库地址                                         |
| `SCOOP_BUCKET_API_BASE`      | 自定义 GitHub API 基地址（适用于 GitHub Enterprise Server）            |

## 参数

所有参数均可通过 `--publish-arg KEY=VALUE` 传入；常用参数也提供 `--scoop-<key>` 专有选项。

| 参数                                         | 说明                                                                                           |
| -------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| `bucket`                                     | GitHub Scoop Bucket 仓库（`owner/scoop-bucket`，别名 `bucket-repo`、`repo`）                   |
| `name`                                       | 清单名称（`[a-z0-9_-]+`，别名 `app`、`package`）；默认按产物文件名推导                         |
| `version`                                    | 清单版本号；默认取 `--app-version` 或 `pubspec.yaml`                                           |
| `download-url`                               | 产物公开下载地址（别名 `url`、`source-url`）；单架构模式必填                                   |
| `sha256`                                     | 可选小写 64 位十六进制 SHA-256 覆盖值（别名 `hash`）；默认自动计算 `--path` 文件校验和         |
| `x64-url` / `arm64-url` / `x86-url`          | 多架构下载地址（支持 `64bit-url` / `32bit-url`，配合 `<arch>-path` 或 `<arch>-sha256`）        |
| `description`                                | 应用简介（别名 `desc`）                                                                        |
| `homepage`                                   | 应用主页地址；GitHub Releases 地址自动推断                                                     |
| `license` / `license-url`                    | 许可证标识（同时提供 `license-url` 时生成 `{ "identifier", "url" }`）                          |
| `innosetup`                                  | `true` 时写入 `"innosetup": true`（适用于 Inno Setup `.exe` 安装包）                           |
| `extract-dir`                                | 可选 `extract_dir` 解压子目录                                                                  |
| `bin`                                        | 逗号分隔的可执行文件路径（`.zip` 产物省略时自动探测）                                          |
| `shortcuts`                                  | 逗号分隔的开始菜单快捷方式，格式 `exe:显示名称`（或 `exe:显示名称:参数`）                      |
| `persist`                                    | 逗号分隔的升级时保留的文件或目录                                                               |
| `notes`                                      | 可选安装后提示文本                                                                             |
| `checkver`                                   | 可选 `checkver` 字段（例如 `github`）                                                          |
| `autoupdate-url`                             | 可选 `autoupdate.url` 模板（或 `autoupdate-x64-url` / `autoupdate-arm64-url` / `autoupdate-x86-url`） |
| `template`                                   | 自定义 JSON 模板路径，支持 `{{name}}`、`{{version}}`、`{{url}}`、`{{hash}}` 等占位符           |
| `directory`                                  | Bucket 仓库中的清单目录，默认 `bucket`                                                         |
| `branch`                                     | 目标或基准分支（别名 `bucket-branch`）                                                         |
| `upstream-repo`                              | 可选上游仓库，用于跨仓库 Fork PR（别名 `pr-base-repo`）                                        |
| `bucket-token`                               | 可选 GitHub Token 覆盖值（别名 `github-token`，推荐改用 `SCOOP_BUCKET_GITHUB_TOKEN`）          |
| `create-pr`                                  | `true` 时创建 Pull Request 而非直接提交（别名 `pull-request`、`pr`）                           |
| `pr-branch` / `pr-title` / `pr-body`         | 自定义 PR 源分支、标题与正文                                                                   |
| `git-url`                                    | 使用 `git` CLI 推送的远程仓库地址                                                              |
| `commit-message`                             | 默认 `Update <name> to <version>`                                                              |
| `commit-author-name` / `commit-author-email` | 可选提交作者信息（需成对提供）                                                                 |
| `push` / `dry-run` / `output-path`           | 本地预览与输出路径选项                                                                         |
| `api-base`                                   | 自定义 GitHub API 基地址（默认 `https://api.github.com`）                                      |

发布完成后，用户即可通过 Scoop 安装与升级应用：

```powershell
scoop bucket add mybucket https://github.com/owner/scoop-bucket
scoop install mybucket/my-app
```
