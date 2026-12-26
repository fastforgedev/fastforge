# WinGet

[English](../../en/publishers/winget.md) | 简体中文

`winget` 目标会为 Windows 安装产物（`.exe`、`.msi`、`.msix`、`.msixbundle`、`.appx`、`.appxbundle` 或 `.zip`）自动计算大写 SHA-256 校验和、生成符合 [Windows Package Manager（WinGet）](https://learn.microsoft.com/en-us/windows/package-manager/) v1.6.0 规范的多文件 YAML 清单（version、installer、defaultLocale），并自动推送到 WinGet 仓库或向 `microsoft/winget-pkgs` 发起 Fork Pull Request。支持在 Windows、macOS 与 Linux 跨平台运行。

## 前提

- Windows 安装包或压缩包已上传到公开下载地址，例如 [GitHub Releases](github.md)。
- 满足以下任意一种推送方式：
  - **GitHub API（推荐）**：目标 GitHub 仓库（例如你的 Fork `myuser/winget-pkgs` 搭配 `upstream-repo=microsoft/winget-pkgs`，或私有 WinGet 仓库）及 Token（`WINGET_GITHUB_TOKEN` 或 `GITHUB_TOKEN`）。
  - **Git CLI**：本机安装 `git`，并通过 `git-url` 指定任意 Git 仓库地址。
  - **本地预览 / Dry Run**：传入 `--publish-arg dry-run=true` 或 `--publish-arg push=false`（可配合 `output-dir`），无需凭证即可在本地写出 3 个 YAML 清单文件。

## 发布

### 通过 Fork 向 `microsoft/winget-pkgs` 提交 Pull Request

```bash
export WINGET_GITHUB_TOKEN=<具备-fork-与-pr-权限的-pat>

fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3-x64-setup.exe \
  --target winget \
  --app-version 1.2.3 \
  --winget-package-identifier Contoso.MyApp \
  --winget-publisher "Contoso Inc." \
  --winget-package-name "My App" \
  --winget-license MIT \
  --winget-short-description "跨平台桌面应用" \
  --winget-download-url https://github.com/contoso/myapp/releases/download/v1.2.3/MyApp-1.2.3-x64-setup.exe \
  --winget-repo myuser/winget-pkgs \
  --winget-upstream-repo microsoft/winget-pkgs
```

Fastforge 会在 `manifests/c/Contoso/MyApp/1.2.3/` 下生成以下 3 个文件：
- `Contoso.MyApp.yaml`（version 清单）
- `Contoso.MyApp.installer.yaml`（installer 清单）
- `Contoso.MyApp.locale.en-US.yaml`（defaultLocale 清单）

随后自动在 `myuser/winget-pkgs` 创建分支、提交清单并向 `microsoft/winget-pkgs` 发起跨仓库 Pull Request。当 `download-url` 为 GitHub Release 资产地址且未显式指定时，`package-url` 与 `release-notes-url` 会自动推断。

### 多架构（`x64` + `arm64`）安装包

```bash
fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3-x64.exe \
  --target winget \
  --app-version 1.2.3 \
  --publish-arg package-identifier=Contoso.MyApp \
  --publish-arg license=MIT \
  --publish-arg short-description="跨平台桌面应用" \
  --publish-arg x64-url=https://github.com/contoso/myapp/releases/download/v1.2.3/MyApp-1.2.3-x64.exe \
  --publish-arg arm64-path=dist/1.2.3/MyApp-1.2.3-arm64.exe \
  --publish-arg arm64-url=https://github.com/contoso/myapp/releases/download/v1.2.3/MyApp-1.2.3-arm64.exe \
  --publish-arg repo=myuser/winget-pkgs \
  --publish-arg upstream-repo=microsoft/winget-pkgs
```

## 环境变量

| 变量名                 | 说明                                                                 |
| ---------------------- | -------------------------------------------------------------------- |
| `WINGET_GITHUB_TOKEN`  | 具备目标仓库/Fork 写权限的 GitHub Token（优先于 `GITHUB_TOKEN`）     |
| `GITHUB_TOKEN`         | 当 `WINGET_GITHUB_TOKEN` 未设置时使用的回退 GitHub Token             |
| `WINGET_REPO`          | 默认提交/推送分支的仓库（例如 `myuser/winget-pkgs`）                 |
| `WINGET_UPSTREAM_REPO` | 可选上游仓库，用于跨仓库 Fork PR（例如 `microsoft/winget-pkgs`）     |
| `WINGET_BRANCH`        | 目标或基准分支（默认使用仓库默认分支）                               |
| `WINGET_GIT_URL`       | Git CLI 模式的默认远程仓库地址                                       |
| `WINGET_API_BASE`      | 自定义 GitHub API 基地址（适用于 GitHub Enterprise Server）          |

## 参数

所有参数均可通过 `--publish-arg KEY=VALUE` 传入；常用参数也提供 `--winget-<key>` 专有选项。

| 参数                                                              | 说明                                                                                      |
| ----------------------------------------------------------------- | ----------------------------------------------------------------------------------------- |
| `package-identifier`                                              | WinGet 包标识（`Publisher.PackageName`，别名 `package-id`、`id`，必填）                   |
| `version`                                                         | PackageVersion；默认取 `--app-version` 或 `pubspec.yaml`                                  |
| `default-locale`                                                  | BCP-47 语言标签（别名 `locale`，默认 `en-US`）                                            |
| `publisher`                                                       | 发布者显示名称；默认取 `package-identifier` 第一段                                        |
| `package-name`                                                    | 应用显示名称（别名 `name`）；默认取 `package-identifier` 最后一段                         |
| `license`                                                         | 许可证标识（例如 `MIT`、`Apache-2.0`、`Proprietary`，必填）                               |
| `short-description`                                               | 简短描述（别名 `desc`、`description`，必填）                                              |
| `long-description`                                                | 可选多行详细描述（`Description`）                                                         |
| `download-url`                                                    | 安装包公开下载地址（别名 `url`、`source-url`）；单架构模式必填                            |
| `arch`                                                            | 架构（`x64`、`x86`、`arm64`、`arm`、`neutral`，别名 `architecture`）；默认按文件名推断    |
| `sha256`                                                          | 可选 64 位十六进制 SHA-256 覆盖值；默认自动计算 `--path` 并转为大写                       |
| `x64-url` / `arm64-url` / `x86-url`                               | 多架构下载地址（配合 `<arch>-path` 或 `<arch>-sha256`）                                   |
| `installer-type`                                                  | `inno`、`nullsoft`、`wix`、`burn`、`msi`、`msix`、`exe`、`zip`、`portable`、`appx`；自动推断 |
| `scope`                                                           | `user` 或 `machine`                                                                       |
| `minimum-os-version`                                              | 最低 Windows 系统版本（例如 `10.0.17763.0`）                                              |
| `install-modes`                                                   | 逗号分隔的安装模式（例如 `interactive,silent,silentWithProgress`）                        |
| `silent-switch` / `silent-with-progress-switch` / `custom-switch` | 可选静默安装参数（`InstallerSwitches`）                                                   |
| `upgrade-behavior`                                                | `install` 或 `uninstallPrevious`                                                          |
| `package-family-name`                                             | MSIX/AppX 的 `PackageFamilyName`                                                          |
| `nested-installer-type`                                           | `zip` 内部安装器类型，默认 `portable`                                                     |
| `nested-installer-file`                                           | `.zip` 内部 `.exe`/`.msi` 相对路径；省略时自动探测                                        |
| `command-alias`                                                   | 便携版命令别名 `PortableCommandAlias`（别名 `portable-alias`）                            |
| `package-url`                                                     | 应用主页（别名 `homepage`）；GitHub Releases 地址自动推断                                 |
| `publisher-url` / `publisher-support-url` / `license-url` / `release-notes-url` | 可选元数据链接                                                              |
| `author` / `copyright` / `moniker` / `tags` / `release-notes`     | 可选语言清单元数据（`tags` 逗号分隔）                                                     |
| `repo`                                                            | 目标 GitHub 仓库（`owner/repo`，别名 `winget-repo`、`repository`）                        |
| `upstream-repo`                                                   | 可选上游 GitHub 仓库，用于跨仓库 Fork PR（别名 `pr-base-repo`）                           |
| `winget-token`                                                    | 可选 GitHub Token 覆盖值（别名 `github-token`，推荐改用 `WINGET_GITHUB_TOKEN`）           |
| `directory`                                                       | 仓库中的清单根目录，默认 `manifests`                                                      |
| `branch`                                                          | 目标/基准分支                                                                             |
| `create-pr`                                                       | `true` 时创建 Pull Request（设置 `upstream-repo` 时自动开启）                             |
| `pr-branch` / `pr-title` / `pr-body`                              | 自定义 PR 源分支、标题与正文                                                              |
| `git-url`                                                         | 使用 `git` CLI 推送的远程仓库地址                                                         |
| `commit-message`                                                  | 默认 `New version: <PackageIdentifier> version <PackageVersion>`                          |
| `commit-author-name` / `commit-author-email`                      | 可选提交作者信息（需成对提供）                                                            |
| `push` / `dry-run` / `output-dir`                                 | 本地预览与输出目录选项                                                                    |
| `api-base`                                                        | 自定义 GitHub API 基地址（默认 `https://api.github.com`）                                 |
