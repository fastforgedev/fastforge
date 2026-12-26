# Homebrew Cask

[English](../../en/publishers/homebrew-cask.md) | 简体中文

`homebrew-cask` 目标会为 macOS 安装产物（`.dmg`、`.zip`、`.pkg`、`.tar.gz` 或 `.tgz`）自动计算 SHA-256 校验和、生成 Homebrew Cask 定义文件（`.rb`），并自动更新指定的 Homebrew Tap 仓库。该发布器支持在 macOS、Linux 与 Windows 上跨平台运行。

## 前提

- macOS 产物（`.dmg`、`.zip`、`.pkg`、`.tar.gz` 或 `.tgz`）已上传到公开下载地址，例如 [GitHub Releases](github.md)。
- 满足以下任意一种推送方式：
  - **GitHub API（推荐）**：拥有目标 Tap 仓库（例如 `owner/homebrew-tap`）写权限的 Token（`HOMEBREW_TAP_GITHUB_TOKEN` 或 `GITHUB_TOKEN`）。
  - **Git CLI**：本机安装 `git`，并通过 `git-url` 指定任意 Git 仓库地址（GitHub、GitLab、Gitea、自建服务或 SSH）。
  - **本地预览 / Dry Run**：传入 `--publish-arg dry-run=true` 或 `--publish-arg push=false`，无需凭证即可在本地生成 `.rb` 文件。

## 发布

### 直接提交到 GitHub Tap 仓库

```bash
export HOMEBREW_TAP_GITHUB_TOKEN=<具备-tap-仓库写权限的-pat>

fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3.dmg \
  --target homebrew-cask \
  --app-version 1.2.3 \
  --homebrew-cask-tap owner/homebrew-tap \
  --homebrew-cask-token my-app \
  --homebrew-cask-name "My App" \
  --homebrew-cask-desc "跨平台桌面应用" \
  --homebrew-cask-download-url https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3.dmg
```

当 `download-url` 为 GitHub Release 资产地址且未显式传入 `homepage` 时，Fastforge 会自动推断 `homepage` 为 `https://github.com/<owner>/<repo>`。对于 `.zip` 产物，省略 `app` 时会自动检测压缩包顶层的 `.app` 名称；对于 `.pkg` 安装包，默认生成 `pkg "<文件名>"`。

若生成的 Cask 内容与 Tap 仓库中的现有文件完全一致，Fastforge 会跳过提交并提示已为最新状态。

### 通过 Pull Request 更新受保护的 Tap 分支

当 Tap 仓库默认分支启用了分支保护时，使用 `--homebrew-cask-create-pr true`（或 `--publish-arg create-pr=true`）：

```bash
fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3.dmg \
  --target homebrew-cask \
  --app-version 1.2.3 \
  --homebrew-cask-tap owner/homebrew-tap \
  --homebrew-cask-token my-app \
  --homebrew-cask-download-url https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3.dmg \
  --homebrew-cask-create-pr true
```

Fastforge 会自动创建分支（默认 `fastforge/cask-<token>-<version>`）、提交 `Casks/<token>.rb`，并向目标分支发起（或更新）Pull Request。

### 同时发布 Apple Silicon（`arm64`）与 Intel（`x86_64`）双架构包

传入 `arm-url` 与 `intel-url`（配合 `intel-path` / `arm-path` 或显式 `arm-sha256` / `intel-sha256`），即可生成包含 `on_arm` / `on_intel` 块的 Cask：

```bash
fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3-arm64.dmg \
  --target homebrew-cask \
  --app-version 1.2.3 \
  --publish-arg tap=owner/homebrew-tap \
  --publish-arg token=my-app \
  --publish-arg name="My App" \
  --publish-arg arm-url=https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3-arm64.dmg \
  --publish-arg intel-path=dist/1.2.3/MyApp-1.2.3-x86_64.dmg \
  --publish-arg intel-url=https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3-x86_64.dmg
```

### 通过 Git CLI 推送（GitLab / Gitea / SSH）

```bash
fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3.dmg \
  --target homebrew-cask \
  --app-version 1.2.3 \
  --publish-arg git-url=git@github.com:owner/homebrew-tap.git \
  --publish-arg branch=main \
  --publish-arg token=my-app \
  --publish-arg download-url=https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3.dmg
```

## 环境变量

| 变量名                      | 说明                                                               |
| --------------------------- | ------------------------------------------------------------------ |
| `HOMEBREW_TAP_GITHUB_TOKEN` | 具备 Tap 仓库写权限的 GitHub Token（优先于 `GITHUB_TOKEN`）        |
| `GITHUB_TOKEN`              | 当 `HOMEBREW_TAP_GITHUB_TOKEN` 未设置时使用的回退 GitHub Token     |
| `HOMEBREW_TAP_REPO`         | 默认 Tap 仓库（`owner/homebrew-tap`）                              |
| `HOMEBREW_TAP_BRANCH`       | 默认目标分支                                                       |
| `HOMEBREW_TAP_GIT_URL`      | Git CLI 模式的默认远程仓库地址                                     |
| `HOMEBREW_TAP_API_BASE`     | 自定义 GitHub API 地址（适用于 GitHub Enterprise Server）          |

## 参数

所有参数均可通过 `--publish-arg KEY=VALUE` 传入；常用参数也提供 `--homebrew-cask-<key>` 专有选项。

| 参数                          | 说明                                                                                         |
| ----------------------------- | -------------------------------------------------------------------------------------------- |
| `tap`                         | GitHub Tap 仓库（`owner/homebrew-tap`，别名 `tap-repo`、`repo`）                             |
| `tap-token`                   | 可选 GitHub Token 覆盖值（别名 `github-token`，推荐改用 `HOMEBREW_TAP_GITHUB_TOKEN` / `GITHUB_TOKEN`） |
| `token`                       | Cask 标识（`[a-z0-9@-]+`，别名 `cask`、`cask-name`、`package`）；默认从 `name` 或文件名推导 |
| `version`                     | Cask 版本号；默认取 `--app-version` 或 `pubspec.yaml`                                        |
| `download-url`                | 产物公开下载地址（别名 `url`、`source-url`）；单产物模式必填                                 |
| `sha256`                      | 可选 SHA-256 覆盖值（64 位十六进制或 `no_check`）；默认自动计算 `--path` 文件校验和          |
| `arm-url` / `intel-url`       | 双架构 `on_arm` / `on_intel` 下载地址（别名 `arm64-url`、`x86_64-url`）                      |
| `arm-path` / `intel-path`     | 用于计算双架构校验和的本地产物路径（未指定的一侧回退使用 `--path`）                          |
| `arm-sha256` / `intel-sha256` | 双架构模式的显式 SHA-256 覆盖值                                                              |
| `url-verified`                | `url` 语句的可选 `verified:` 参数（别名 `verified`）                                         |
| `name`                        | `name "..."` 显示名称（别名 `app-name`）；默认使用 `token`                                   |
| `desc`                        | `desc "..."` 一句话简介（别名 `description`）                                                |
| `homepage`                    | 应用主页地址；GitHub Releases 下载地址可自动推断                                             |
| `app`                         | `.app` 应用包名，逗号分隔（`.zip` 自动探测，否则默认 `<name>.app`）                          |
| `pkg`                         | `.pkg` 安装包文件名，逗号分隔（`.pkg` 产物默认取当前文件名）                                 |
| `binary`                      | 可选 `binary` 可执行文件声明，逗号分隔                                                       |
| `auto-updates`                | `true` 时添加 `auto_updates true`                                                            |
| `depends-on-macos`            | macOS 系统版本要求，例如 `>= :monterey`                                                      |
| `uninstall-quit`              | `uninstall quit:` Bundle ID，逗号分隔                                                        |
| `uninstall-pkgutil`           | `uninstall pkgutil:` 包 ID，逗号分隔                                                         |
| `uninstall-delete`            | `uninstall delete:` 删除路径，逗号分隔                                                       |
| `zap-trash`                   | `zap trash:` 清理路径，逗号分隔                                                              |
| `caveats`                     | 可选 `caveats` 提示文本块                                                                    |
| `template`                    | 自定义 `.rb` 模板路径，支持 `{{token}}`、`{{version}}`、`{{sha256}}`、`{{url}}` 等占位符     |
| `directory`                   | Tap 仓库中的 Cask 目录，默认 `Casks`                                                         |
| `branch`                      | Tap 仓库目标分支（别名 `tap-branch`）                                                        |
| `create-pr`                   | `true` 时创建 Pull Request 而非直接提交（别名 `pull-request`、`pr`）                         |
| `pr-branch`                   | 自定义 PR 源分支名，默认 `fastforge/cask-<token>-<version>`                                  |
| `pr-title`                    | 自定义 PR 标题，默认使用 `commit-message`                                                    |
| `pr-body`                     | 自定义 PR 描述内容                                                                           |
| `git-url`                     | 使用 `git` CLI 推送的远程仓库地址                                                            |
| `commit-message`              | 默认 `Update <token> to <version>`                                                           |
| `commit-author-name`          | 提交作者名（需与 `commit-author-email` 同时指定）                                            |
| `commit-author-email`         | 提交作者邮箱（需与 `commit-author-name` 同时指定）                                           |
| `push`                        | `false` 时仅在本地提交（配合 `git-url`）或仅写出 `.rb` 文件而不推送                          |
| `dry-run`                     | `true` 时仅在本地渲染 `.rb` 文件，不访问远程仓库                                             |
| `output-path`                 | 同时将生成的 `.rb` 文件写入指定本地路径                                                      |
| `api-base`                    | 自定义 GitHub API 基地址（默认 `https://api.github.com`）                                    |

发布完成后，用户即可通过 Homebrew 安装与升级应用：

```bash
brew install --cask owner/tap/my-app
```
