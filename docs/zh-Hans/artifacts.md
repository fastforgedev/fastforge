# 产物存储（Artifacts）

[English](../en/artifacts.md) | 简体中文

`fastforge artifact` 基于任意 **S3 兼容对象存储**（AWS S3、Cloudflare R2、MinIO、阿里云 OSS、腾讯云 COS、Backblaze B2 等）上传和下载构建产物。配合 `fastforgedev/actions/upload-artifact` 和 `fastforgedev/actions/download-artifact`，可在 GitHub Actions、自托管 Runner、其他 CI 平台或本地脚本中作为官方 `actions/upload-artifact@v4` 与 `actions/download-artifact@v4` 的即插即用替代方案。

## 存储路径与作用域

每个 artifact 会打包为单个 `.zip` 对象存储在 Bucket 中：

```text
[<key_prefix>/]<scope>/<artifact_name>.zip
```

- **`key_prefix`**：默认 `artifacts`。可通过 `FASTFORGE_ARTIFACT_S3_KEY_PREFIX` 或 `S3_KEY_PREFIX` 覆盖（显式设为空字符串则不加前缀）。
- **`scope`**：按仓库与运行隔离产物，解析优先级如下：
  1. 显式传入 `--scope <SCOPE>` 或环境变量 `FASTFORGE_ARTIFACT_SCOPE`
  2. `<repository>/<run_id>`，其中 `repository` 取 `--repository` 或 `GITHUB_REPOSITORY`，`run_id` 取 `--run-id` 或 `GITHUB_RUN_ID`
  3. 以上均未设置时返回错误，避免不同项目或不同运行互相覆盖
- **`artifact_name`**：拒绝空字符串、`.`、`..`，以及包含 `/`, `\`, `"`, `:`, `<`, `>`, `|`, `*`, `?`, `\r`, `\n` 的名称。

例如，在 GitHub Actions 中仓库 `fastforgedev/fastforge` 的运行 `12345678901` 上传 `macos-dmg` 时，对象 Key 为：

```text
artifacts/fastforgedev/fastforge/12345678901/macos-dmg.zip
```

### 完整性校验、分片上传与保留期

- **SHA-256 校验**：上传前计算 `.zip` 的 SHA-256 摘要，以 `sha256:<hex>` 格式输出，并写入对象元数据头 `x-amz-meta-fastforge-sha256`。下载时若响应包含该元数据头，会自动校验完整性。
- **大文件分片上传**：体积大于等于 64 MiB 的压缩包自动切换为 S3 Multipart Upload。
- **Unix 权限与安全解压**：上传时保留 Unix 文件权限位（`+x`）；解压时自动恢复权限，并拒绝绝对路径和包含 `..` 的条目（防止 Zip Slip）。
- **保留期（`--retention-days` / `retention-days`）**：不同 S3 兼容存储对对象级 TTL 支持不一。Fastforge 会将其写入 `x-amz-meta-retention-days` 以保持兼容，实际自动清理请在 Bucket 层面配置 Lifecycle 规则（例如对 `artifacts/` 前缀设置 N 天后自动过期）。

## S3 环境变量

所有 S3 配置均通过环境变量传入，以确保 GitHub Actions 工作流中的 `with:` 参数与 `actions/upload-artifact@v4` / `actions/download-artifact@v4` 完全兼容。采用产物专用变量优先、通用 `S3_*` / `AWS_*` 兜底的顺序，方便同一工作流中 `fastforge publish --targets s3` 与产物存储使用不同的 Bucket。

| 配置项          | 环境变量优先级（从高到低）                                                                   | 默认值       | 必填 |
| --------------- | -------------------------------------------------------------------------------------------- | ------------ | :--: |
| Endpoint        | `FASTFORGE_ARTIFACT_S3_ENDPOINT` → `S3_ENDPOINT` → `AWS_ENDPOINT_URL_S3` → `AWS_ENDPOINT_URL` | 无           |  是  |
| Bucket          | `FASTFORGE_ARTIFACT_S3_BUCKET` → `S3_BUCKET`                                                 | 无           |  是  |
| Region          | `FASTFORGE_ARTIFACT_S3_REGION` → `S3_REGION` → `AWS_REGION`                                  | `us-east-1`  |  否  |
| Access Key      | `FASTFORGE_ARTIFACT_S3_ACCESS_KEY` → `S3_ACCESS_KEY` → `AWS_ACCESS_KEY_ID`                   | 无           |  是  |
| Secret Key      | `FASTFORGE_ARTIFACT_S3_SECRET_KEY` → `S3_SECRET_KEY` → `AWS_SECRET_ACCESS_KEY`               | 无           |  是  |
| Session Token   | `FASTFORGE_ARTIFACT_S3_SESSION_TOKEN` → `AWS_SESSION_TOKEN`                                  | 无           |  否  |
| Key Prefix      | `FASTFORGE_ARTIFACT_S3_KEY_PREFIX` → `S3_KEY_PREFIX`                                         | `artifacts`  |  否  |
| Path Style      | `FASTFORGE_ARTIFACT_S3_FORCE_PATH_STYLE` → `S3_FORCE_PATH_STYLE`                             | `true`       |  否  |
| Public Base URL | `FASTFORGE_ARTIFACT_S3_PUBLIC_BASE_URL` → `S3_PUBLIC_BASE_URL`                               | 对象 URL     |  否  |

## CLI 用法

### 上传

```text
fastforge artifact upload [OPTIONS]
```

| 参数                         | 默认值     | 说明                                                                         |
| ---------------------------- | ---------- | ---------------------------------------------------------------------------- |
| `--name <NAME>`              | `artifact` | 产物名称                                                                     |
| `--path <PATH_OR_GLOB>`      | —          | 文件、目录、glob 或以 `!` 开头的排除模式；可重复                             |
| `--path-file <FILE>`         | —          | 从文件读取按行分隔的路径、glob 与 `!` 排除模式                               |
| `--if-no-files-found <MODE>` | `warn`     | 未匹配到文件时的行为：`warn`、`error` 或 `ignore`                            |
| `--compression-level <0..9>` | `6`        | Zip 压缩级别（`0` 为 Stored 无压缩，`1`–`9` 为 Deflated）                    |
| `--overwrite`                | `false`    | 允许覆盖同名产物（默认先 `HEAD` 检查，已存在时报错）                         |
| `--include-hidden-files`     | `false`    | 包含以 `.` 开头的隐藏文件与目录                                              |
| `--retention-days <DAYS>`    | —          | 可选保留天数提示，写入 `x-amz-meta-retention-days`                           |
| `--scope <SCOPE>`            | —          | 显式指定存储作用域（覆盖 `FASTFORGE_ARTIFACT_SCOPE` 和 `<repo>/<run_id>`）   |
| `--repository <OWNER/REPO>`  | —          | 用于派生 `<repository>/<run_id>` 的仓库名（默认 `GITHUB_REPOSITORY`）        |
| `--run-id <RUN_ID>`          | —          | 用于派生 `<repository>/<run_id>` 的运行 ID（默认 `GITHUB_RUN_ID`）           |
| `--json`                     | `false`    | 仅向 stdout 输出单个 JSON 对象（进度和警告统一输出到 stderr）                |

路径匹配遵循 `@actions/artifact` v4 语义：

- 目录会递归收集其下所有文件。
- 以 `!` 开头的模式排除匹配文件（例如 `!dist/**/*.dSYM`）。
- 单个文件直接放在 zip 根目录；多个文件按最长公共父目录计算相对路径。

示例：

```bash
export FASTFORGE_ARTIFACT_S3_ENDPOINT=https://s3.example.com
export FASTFORGE_ARTIFACT_S3_BUCKET=ci-artifacts
export FASTFORGE_ARTIFACT_S3_ACCESS_KEY=access-key
export FASTFORGE_ARTIFACT_S3_SECRET_KEY=secret-key

fastforge artifact upload \
  --name macos-dmg \
  --path 'dist/**/*.dmg' \
  --path '!dist/**/debug-*' \
  --scope fastforgedev/fastforge/local-1 \
  --json
```

`--json` 输出：

```json
{
  "uploaded": true,
  "name": "macos-dmg",
  "key": "artifacts/fastforgedev/fastforge/local-1/macos-dmg.zip",
  "id": "artifacts/fastforgedev/fastforge/local-1/macos-dmg.zip",
  "url": "https://s3.example.com/ci-artifacts/artifacts/fastforgedev/fastforge/local-1/macos-dmg.zip",
  "digest": "sha256:e3b0c44298fc1c149afbf4c8996fb924...",
  "size": 10485760,
  "file_count": 3
}
```

当未匹配到文件且 `--if-no-files-found` 为 `warn` 或 `ignore` 时，`uploaded` 为 `false`，`key`/`id`/`url`/`digest` 为空字符串，`size`/`file_count` 为 `0`。

### 下载

```text
fastforge artifact download [OPTIONS]
```

| 参数                        | 默认值  | 说明                                                                       |
| --------------------------- | ------- | -------------------------------------------------------------------------- |
| `--name <NAME>`             | —       | 指定下载的单个产物名称；不存在时报错                                       |
| `--path <DIR>`              | `.`     | 解压目标目录                                                               |
| `--pattern <GLOB>`          | —       | 批量下载时用于过滤产物名称的 glob 模式                                     |
| `--merge-multiple`          | `false` | 批量下载时直接合并解压到 `--path`，而非各自解压到 `<path>/<name>/`         |
| `--scope <SCOPE>`           | —       | 显式指定存储作用域（覆盖 `FASTFORGE_ARTIFACT_SCOPE` 和 `<repo>/<run_id>`） |
| `--repository <OWNER/REPO>` | —       | 用于派生 `<repository>/<run_id>` 的仓库名（默认 `GITHUB_REPOSITORY`）      |
| `--run-id <RUN_ID>`         | —       | 用于派生 `<repository>/<run_id>` 的运行 ID（默认 `GITHUB_RUN_ID`）         |
| `--json`                    | `false` | 仅向 stdout 输出单个 JSON 对象（进度和警告统一输出到 stderr）              |

指定 `--name` 时直接解压到 `--path`。未指定 `--name`（或使用 `--pattern`）时会列出 `[<key_prefix>/]<scope>/` 下的所有 `.zip` 对象：若未匹配到任何产物，会向 stderr 打印警告并以 `"artifacts": []` 成功退出。

示例：

```bash
fastforge artifact download \
  --pattern 'macos-*' \
  --path ./downloaded \
  --merge-multiple \
  --scope fastforgedev/fastforge/local-1 \
  --json
```

`--json` 输出：

```json
{
  "download_path": "/path/to/downloaded",
  "artifacts": [
    {
      "name": "macos-dmg",
      "key": "artifacts/fastforgedev/fastforge/local-1/macos-dmg.zip",
      "path": "/path/to/downloaded",
      "digest": "sha256:e3b0c44298fc1c149afbf4c8996fb924..."
    }
  ]
}
```

## GitHub Actions 无痛替代

`fastforgedev/actions/upload-artifact` 和 `fastforgedev/actions/download-artifact` 是与 `actions/upload-artifact@v4`、`actions/download-artifact@v4` 接口对齐的 Composite Actions。迁移现有工作流只需三步：

1. 添加 `fastforgedev/actions/setup@main`，确保 `fastforge` 在 `PATH` 中可用。
2. 在 `workflow` 或 `job` 顶层 `env:` 中一次性配置 S3 环境变量。
3. 将 `actions/upload-artifact@v4` 替换为 `fastforgedev/actions/upload-artifact@main`，将 `actions/download-artifact@v4` 替换为 `fastforgedev/actions/download-artifact@main`，无需修改 `with:` 参数。

### `fastforgedev/actions/upload-artifact`

| Input                  | 默认值     | 说明                                                                 |
| ---------------------- | ---------- | -------------------------------------------------------------------- |
| `name`                 | `artifact` | 与 `actions/upload-artifact@v4` 对齐                                 |
| `path`                 | 必填       | 支持多行路径、目录、glob 和 `!` 排除模式                             |
| `if-no-files-found`    | `warn`     | `warn`、`error` 或 `ignore`                                          |
| `retention-days`       | `""`       | 写入 `x-amz-meta-retention-days`；实际过期由 Bucket Lifecycle 管理   |
| `compression-level`    | `6`        | `0`–`9`                                                              |
| `overwrite`            | `false`    | 是否覆盖同名产物                                                     |
| `include-hidden-files` | `false`    | 是否包含隐藏文件与目录                                               |

| Output            | 说明                                                                                      |
| ----------------- | ----------------------------------------------------------------------------------------- |
| `artifact-id`     | S3 对象 Key                                                                               |
| `artifact-url`    | 对象访问 URL（配置了 `FASTFORGE_ARTIFACT_S3_PUBLIC_BASE_URL` 或 `S3_PUBLIC_BASE_URL` 时优先使用） |
| `artifact-digest` | `.zip` 的 SHA-256 摘要（格式 `sha256:<hex>`）                                             |

### `fastforgedev/actions/download-artifact`

| Input            | 默认值                    | 说明                                                       |
| ---------------- | ------------------------- | ---------------------------------------------------------- |
| `name`           | `""`                      | 单个产物名称；省略时下载当前运行的所有产物                 |
| `path`           | `.`                       | 解压目标目录                                               |
| `pattern`        | `""`                      | 用于过滤多个产物的 glob 模式                               |
| `merge-multiple` | `false`                   | 多个产物是否合并解压到 `path`，而非按名称建子目录          |
| `github-token`   | `""`                      | 为兼容 v4 保留，S3 模式下忽略                              |
| `repository`     | `${{ github.repository }}` | 支持跨仓库下载同一 S3 Bucket 内的产物                      |
| `run-id`         | `${{ github.run_id }}`    | 支持跨 workflow run 下载同一 S3 Bucket 内的产物            |

| Output          | 说明                     |
| --------------- | ------------------------ |
| `download-path` | 产物下载解压后的绝对路径 |

### 工作流示例

```yaml
env:
  S3_ENDPOINT: ${{ vars.ARTIFACT_S3_ENDPOINT }}
  S3_BUCKET: ${{ vars.ARTIFACT_S3_BUCKET }}
  S3_REGION: ${{ vars.ARTIFACT_S3_REGION }}
  S3_ACCESS_KEY: ${{ secrets.ARTIFACT_S3_ACCESS_KEY }}
  S3_SECRET_KEY: ${{ secrets.ARTIFACT_S3_SECRET_KEY }}

jobs:
  build:
    runs-on: macos-latest
    steps:
      - uses: actions/checkout@v4
      - uses: fastforgedev/actions/setup@main

      - name: Package
        uses: fastforgedev/actions/package@main
        with:
          platform: macos
          target: dmg

      - name: Upload Artifact
        uses: fastforgedev/actions/upload-artifact@main
        with:
          name: macos-dmg
          path: |
            dist/
            !dist/**/*.dSYM

  release:
    needs: build
    runs-on: ubuntu-latest
    steps:
      - uses: fastforgedev/actions/setup@main

      - name: Download Artifacts
        uses: fastforgedev/actions/download-artifact@main
        with:
          pattern: macos-*
          path: artifacts
          merge-multiple: true
```
