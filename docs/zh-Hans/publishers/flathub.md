# Flathub

[English](../../en/publishers/flathub.md) | 简体中文

`flathub` 目标用于自动更新 Flathub manifest 仓库（`.yml`、`.yaml` 或 `.json`）中的发布包 URL 与 SHA-256 校验值，并向指定的 GitHub Flathub 仓库提交 Pull Request。

## 前置要求

- `PATH` 中已安装 `git`。
- 设置具备推送分支和创建 PR 权限的 `GITHUB_TOKEN`（或 `FLATHUB_GITHUB_TOKEN`）；如没有上游仓库直推权限，可配合 `fork-repo` 推送至个人 Fork。
- 发布压缩包或文件已上传至公开下载链接（例如 GitHub Release 资产）。传入 `--path <artifact>` 时 Fastforge 会自动计算 SHA-256（以及 `extra-data` 所需的 `size`）；也可通过 `--publish-arg sha256=<64-hex>` 直接指定。

## 发布

```bash
export GITHUB_TOKEN="ghp_..."
fastforge publish \
  --path dist/1.2.0+3/hello-1.2.0+3-linux.tar.gz \
  --target flathub \
  --flathub-repo flathub/com.example.Hello \
  --flathub-source-url https://github.com/owner/hello/releases/download/v1.2.0/hello-1.2.0+3-linux.tar.gz \
  --app-version 1.2.0
```

Fastforge 会克隆 Flathub 仓库，定位 `<app-id>.yml`/`.yaml`/`.json`，原地更新匹配的 `archive`/`file`/`extra-data` 源的 `url` 与 `sha256`（保留 YAML 注释与排版），在新分支 `update-<version>` 上提交并推送到目标仓库（或 `fork-repo`），最后通过 GitHub API 创建 PR。如果该分支已有打开的 PR，会直接返回已有 PR 链接。

## 参数

| 参数 / 选项                               | 环境变量               | 说明                                                                         |
| ----------------------------------------- | ---------------------- | ---------------------------------------------------------------------------- |
| `--flathub-repo` / `repo`                 | `FLATHUB_REPO`         | 目标 GitHub 仓库（`owner/repo`，如 `flathub/com.example.App`，必填）         |
| `--flathub-source-url` / `source-url`     | `FLATHUB_SOURCE_URL`   | 写入 manifest 的公开下载地址（必填）                                         |
| `sha256`                                  | —                      | 显式指定 64 位十六进制 SHA-256；省略时对 `--path` 文件自动计算               |
| `version`                                 | —                      | 用于分支名、提交说明和 PR 标题的版本号；默认取 `--app-version` 或 `pubspec.yaml` |
| `app-id`                                  | `FLATHUB_APP_ID`       | Flatpak 应用 ID；省略时从反向域名格式的 `repo` 名自动推断                    |
| `--flathub-manifest` / `manifest`         | —                      | 仓库内 manifest 的相对路径；省略时自动发现                                   |
| `module`                                  | —                      | `modules:` 中要更新的模块名；默认匹配最后一个含 URL 源的模块                 |
| `source-type`                             | —                      | 限定要更新的源类型（`archive`、`file` 或 `extra-data`）                      |
| `arch`                                    | —                      | 匹配 `only-arches` 包含指定架构的源（如 `x86_64`、`aarch64`）                |
| `--flathub-fork-repo` / `fork-repo`       | `FLATHUB_FORK_REPO`    | 先推送分支到该 Fork 仓库（`owner/repo`），再向上游提跨仓库 PR                |
| `base-branch`                             | —                      | PR 目标基础分支；默认使用仓库默认分支（`master`）                            |
| `branch`                                  | —                      | PR 来源分支名；默认为 `update-<version>`                                     |
| `update-metainfo`                         | —                      | 设为 `true` 时向 `<app-id>.metainfo.xml` 插入 `<release version="..." date="YYYY-MM-DD"/>` |
| `draft`                                   | —                      | 设为 `true` 时以草稿（Draft）形式打开 PR                                     |
| `commit-message` / `pr-title` / `pr-body` | —                      | 自定义提交说明、PR 标题或 PR 正文                                            |
| `git-url`                                 | —                      | 自定义 Git 远程地址（适合本地演练测试）                                      |
| `push`                                    | —                      | 设为 `false` 时仅本地提交而不推送或创建 PR，并输出检出目录供人工检查         |
