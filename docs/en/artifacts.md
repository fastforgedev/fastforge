# Artifacts

English | [简体中文](../zh-Hans/artifacts.md)

`fastforge artifact` uploads and downloads build artifacts using any **S3-compatible object storage** (AWS S3, Cloudflare R2, MinIO, Alibaba Cloud OSS, Tencent Cloud COS, Backblaze B2, and others). Together with `fastforgedev/actions/upload-artifact` and `fastforgedev/actions/download-artifact`, it serves as a drop-in replacement for GitHub's `actions/upload-artifact@v4` and `actions/download-artifact@v4` in GitHub Actions, self-hosted runners, other CI platforms, or local scripts.

## Storage Layout and Scope

Each artifact is archived as a single `.zip` object in your bucket:

```text
[<key_prefix>/]<scope>/<artifact_name>.zip
```

- **`key_prefix`**: defaults to `artifacts`. Override with `FASTFORGE_ARTIFACT_S3_KEY_PREFIX` or `S3_KEY_PREFIX` (set to an empty string to omit the prefix).
- **`scope`**: isolates artifacts per repository and run. Resolved in order:
  1. Explicit `--scope <SCOPE>` or `FASTFORGE_ARTIFACT_SCOPE`
  2. `<repository>/<run_id>`, where `repository` comes from `--repository` or `GITHUB_REPOSITORY`, and `run_id` comes from `--run-id` or `GITHUB_RUN_ID`
  3. Error when neither is available, preventing accidental overwrites across projects or runs
- **`artifact_name`**: cannot be empty, `.`, `..`, or contain `/`, `\`, `"`, `:`, `<`, `>`, `|`, `*`, `?`, `\r`, or `\n`.

For example, in GitHub Actions for `fastforgedev/fastforge` run `12345678901`, an artifact named `macos-dmg` is stored at:

```text
artifacts/fastforgedev/fastforge/12345678901/macos-dmg.zip
```

### Integrity, Multipart Uploads, and Retention

- **SHA-256 verification**: Fastforge computes the `.zip` archive's SHA-256 digest before upload, reports it as `sha256:<hex>`, and stores the hex digest in `x-amz-meta-fastforge-sha256`. Downloads verify the digest automatically when that metadata header is present.
- **Large files**: Archives of 64 MiB or larger automatically switch to S3 multipart upload.
- **Unix permissions & safety**: Uploads preserve Unix file permissions (`+x`) in zip entries; downloads restore them and reject absolute paths or `..` traversal entries (Zip Slip protection).
- **Retention (`--retention-days` / `retention-days`)**: S3-compatible providers vary in per-object TTL support. Fastforge records `x-amz-meta-retention-days` for compatibility; configure a bucket Lifecycle rule (for example, expiring objects under `artifacts/` after N days) to enforce automatic cleanup.

## S3 Environment Variables

All S3 configuration is passed via environment variables so GitHub Actions workflows stay compatible with `actions/upload-artifact@v4` and `actions/download-artifact@v4` inputs. Artifact-specific variables take precedence over generic `S3_*` and `AWS_*` variables, allowing artifacts and `fastforge publish --targets s3` to use different buckets in the same workflow.

| Setting         | Environment variable precedence (highest to lowest)                                          | Default      | Required |
| --------------- | -------------------------------------------------------------------------------------------- | ------------ | :------: |
| Endpoint        | `FASTFORGE_ARTIFACT_S3_ENDPOINT` → `S3_ENDPOINT` → `AWS_ENDPOINT_URL_S3` → `AWS_ENDPOINT_URL` | —            |   Yes    |
| Bucket          | `FASTFORGE_ARTIFACT_S3_BUCKET` → `S3_BUCKET`                                                 | —            |   Yes    |
| Region          | `FASTFORGE_ARTIFACT_S3_REGION` → `S3_REGION` → `AWS_REGION`                                  | `us-east-1`  |    No    |
| Access key      | `FASTFORGE_ARTIFACT_S3_ACCESS_KEY` → `S3_ACCESS_KEY` → `AWS_ACCESS_KEY_ID`                   | —            |   Yes    |
| Secret key      | `FASTFORGE_ARTIFACT_S3_SECRET_KEY` → `S3_SECRET_KEY` → `AWS_SECRET_ACCESS_KEY`               | —            |   Yes    |
| Session token   | `FASTFORGE_ARTIFACT_S3_SESSION_TOKEN` → `AWS_SESSION_TOKEN`                                  | —            |    No    |
| Key prefix      | `FASTFORGE_ARTIFACT_S3_KEY_PREFIX` → `S3_KEY_PREFIX`                                         | `artifacts`  |    No    |
| Path style      | `FASTFORGE_ARTIFACT_S3_FORCE_PATH_STYLE` → `S3_FORCE_PATH_STYLE`                             | `true`       |    No    |
| Public base URL | `FASTFORGE_ARTIFACT_S3_PUBLIC_BASE_URL` → `S3_PUBLIC_BASE_URL`                               | Object URL   |    No    |

## CLI Usage

### Upload

```text
fastforge artifact upload [OPTIONS]
```

| Option                       | Default    | Description                                                                        |
| ---------------------------- | ---------- | ---------------------------------------------------------------------------------- |
| `--name <NAME>`              | `artifact` | Artifact name                                                                      |
| `--path <PATH_OR_GLOB>`      | —          | File, directory, glob, or `!`-prefixed exclusion pattern; repeatable               |
| `--path-file <FILE>`         | —          | Read newline-separated path, glob, and `!` exclusion patterns from a file          |
| `--if-no-files-found <MODE>` | `warn`     | Behavior when no files match: `warn`, `error`, or `ignore`                         |
| `--compression-level <0..9>` | `6`        | Zip compression level (`0` = Stored, `1`–`9` = Deflated)                           |
| `--overwrite`                | `false`    | Overwrite an existing artifact with the same name (otherwise fails if it exists)   |
| `--include-hidden-files`     | `false`    | Include files and directories whose names start with `.`                           |
| `--retention-days <DAYS>`    | —          | Optional retention hint stored in `x-amz-meta-retention-days`                      |
| `--scope <SCOPE>`            | —          | Explicit storage scope (overrides `FASTFORGE_ARTIFACT_SCOPE` and `<repo>/<run_id>`) |
| `--repository <OWNER/REPO>`  | —          | Repository used to derive `<repository>/<run_id>` (defaults to `GITHUB_REPOSITORY`) |
| `--run-id <RUN_ID>`          | —          | Run ID used to derive `<repository>/<run_id>` (defaults to `GITHUB_RUN_ID`)        |
| `--json`                     | `false`    | Print a single JSON object to stdout (progress and warnings go to stderr)          |

Path matching follows `@actions/artifact` v4 semantics:

- Directories are traversed recursively.
- Patterns starting with `!` exclude matching files (for example, `!dist/**/*.dSYM`).
- Single-file uploads place the file at the zip root; multi-file uploads store paths relative to their longest common parent directory.

Example:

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

`--json` output:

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

When no files match and `--if-no-files-found` is `warn` or `ignore`, `uploaded` is `false`, `key`/`id`/`url`/`digest` are empty strings, and `size`/`file_count` are `0`.

### Download

```text
fastforge artifact download [OPTIONS]
```

| Option                      | Default | Description                                                                          |
| --------------------------- | ------- | ------------------------------------------------------------------------------------ |
| `--name <NAME>`             | —       | Exact artifact name to download; fails if not found                                  |
| `--path <DIR>`              | `.`     | Destination directory                                                                |
| `--pattern <GLOB>`          | —       | Glob pattern to filter artifact names when downloading multiple artifacts            |
| `--merge-multiple`          | `false` | Extract multiple artifacts directly into `--path` instead of `<path>/<name>/`        |
| `--scope <SCOPE>`           | —       | Explicit storage scope (overrides `FASTFORGE_ARTIFACT_SCOPE` and `<repo>/<run_id>`) |
| `--repository <OWNER/REPO>` | —       | Repository used to derive `<repository>/<run_id>` (defaults to `GITHUB_REPOSITORY`)  |
| `--run-id <RUN_ID>`         | —       | Run ID used to derive `<repository>/<run_id>` (defaults to `GITHUB_RUN_ID`)          |
| `--json`                    | `false` | Print a single JSON object to stdout (progress and warnings go to stderr)            |

When `--name` is given, the artifact extracts directly into `--path`. When `--name` is omitted (or `--pattern` is used), Fastforge lists all `.zip` objects under `[<key_prefix>/]<scope>/`: if zero artifacts match, it prints a warning to stderr and exits successfully with `"artifacts": []`.

Example:

```bash
fastforge artifact download \
  --pattern 'macos-*' \
  --path ./downloaded \
  --merge-multiple \
  --scope fastforgedev/fastforge/local-1 \
  --json
```

`--json` output:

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

## GitHub Actions Drop-in Replacement

`fastforgedev/actions/upload-artifact` and `fastforgedev/actions/download-artifact` are composite actions aligned with `actions/upload-artifact@v4` and `actions/download-artifact@v4`. To migrate an existing workflow:

1. Run `fastforgedev/actions/setup@main` so `fastforge` is available in `PATH`.
2. Set the S3 environment variables once at the `workflow` or `job` level (`env:`).
3. Replace `actions/upload-artifact@v4` with `fastforgedev/actions/upload-artifact@main`, and `actions/download-artifact@v4` with `fastforgedev/actions/download-artifact@main`—no `with:` changes are required.

### `fastforgedev/actions/upload-artifact`

| Input                  | Default    | Notes                                                                    |
| ---------------------- | ---------- | ------------------------------------------------------------------------ |
| `name`                 | `artifact` | Matches `actions/upload-artifact@v4`                                     |
| `path`                 | Required   | Supports multiline paths, directories, globs, and `!` exclusions         |
| `if-no-files-found`    | `warn`     | `warn`, `error`, or `ignore`                                             |
| `retention-days`       | `""`       | Stored as `x-amz-meta-retention-days`; enforce expiry via bucket rules   |
| `compression-level`    | `6`        | `0`–`9`                                                                  |
| `overwrite`            | `false`    | Overwrite existing artifact with the same name                           |
| `include-hidden-files` | `false`    | Include hidden files and directories                                     |

| Output            | Description                                                                   |
| ----------------- | ----------------------------------------------------------------------------- |
| `artifact-id`     | S3 object key                                                                 |
| `artifact-url`    | Object URL (uses `FASTFORGE_ARTIFACT_S3_PUBLIC_BASE_URL` / `S3_PUBLIC_BASE_URL` when set) |
| `artifact-digest` | SHA-256 digest of the `.zip` archive (`sha256:<hex>`)                         |

### `fastforgedev/actions/download-artifact`

| Input            | Default                   | Notes                                                               |
| ---------------- | ------------------------- | ------------------------------------------------------------------- |
| `name`           | `""`                      | Exact artifact name; omit to download all artifacts in the run      |
| `path`           | `.`                       | Destination directory                                               |
| `pattern`        | `""`                      | Glob pattern to filter multiple artifacts                           |
| `merge-multiple` | `false`                   | Merge multiple artifacts into `path` instead of per-name subfolders |
| `github-token`   | `""`                      | Accepted for v4 compatibility and ignored in S3 mode                |
| `repository`     | `${{ github.repository }}` | Supports cross-repository downloads within the same bucket          |
| `run-id`         | `${{ github.run_id }}`    | Supports cross-run downloads within the same bucket                 |

| Output          | Description                                      |
| --------------- | ------------------------------------------------ |
| `download-path` | Absolute path where artifacts were downloaded    |

### Workflow Example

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
