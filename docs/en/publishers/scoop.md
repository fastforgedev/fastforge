# Scoop

English | [简体中文](../../zh-Hans/publishers/scoop.md)

The `scoop` target generates a [Scoop](https://scoop.sh/) app manifest (`.json`) with SHA-256 checksums for Windows archives or installers (`.zip`, `.exe`, `.msi`, `.msix`, `.7z`, `.tar.gz`, or `.tgz`) and updates a Scoop Bucket repository automatically via the GitHub Contents / Pull Request API or `git` CLI. It works cross-platform on Windows, macOS, and Linux.

## Requirements

- A Windows archive or installer already uploaded to a public download URL, such as a [GitHub Release](github.md).
- One of the following delivery configurations:
  - **GitHub API (recommended)**: a GitHub Scoop Bucket repository (e.g., `owner/scoop-bucket`) and a token (`SCOOP_BUCKET_GITHUB_TOKEN` or `GITHUB_TOKEN`).
  - **Git CLI**: `git` installed and a `git-url` pointing to any Git host.
  - **Dry run / local preview**: pass `--publish-arg dry-run=true` or `--publish-arg push=false` (with optional `output-path`) to render the `.json` manifest locally without credentials.

## Publish

### Direct commit to a GitHub Scoop Bucket

```bash
export SCOOP_BUCKET_GITHUB_TOKEN=<pat-with-bucket-repo-write-access>

fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3-windows-x64.zip \
  --target scoop \
  --app-version 1.2.3 \
  --scoop-bucket owner/scoop-bucket \
  --scoop-name my-app \
  --scoop-description "Cross-platform desktop application" \
  --scoop-license MIT \
  --scoop-download-url https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3-windows-x64.zip
```

When `download-url` points to a GitHub Release asset, `homepage` is inferred automatically as `https://github.com/<owner>/<repo>` unless explicitly specified. For `.zip` archives, Fastforge automatically detects the `.exe` binary for `bin` when omitted.

### Multi-architecture (`64bit` + `arm64`) manifest with PR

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

## Environment Variables

| Variable                     | Description                                                                             |
| ---------------------------- | --------------------------------------------------------------------------------------- |
| `SCOOP_BUCKET_GITHUB_TOKEN`  | GitHub token with write access to the Scoop bucket repo (preferred over `GITHUB_TOKEN`) |
| `GITHUB_TOKEN`               | Fallback GitHub token if `SCOOP_BUCKET_GITHUB_TOKEN` is unset                           |
| `SCOOP_BUCKET_REPO`          | Default Scoop Bucket repository (`owner/scoop-bucket`)                                  |
| `SCOOP_BUCKET_UPSTREAM_REPO` | Optional upstream repository for cross-repo fork PRs                                    |
| `SCOOP_BUCKET_BRANCH`        | Target or base branch                                                                   |
| `SCOOP_BUCKET_GIT_URL`       | Default Git remote URL for Git CLI mode                                                 |
| `SCOOP_BUCKET_API_BASE`      | Custom GitHub API base URL (for GitHub Enterprise Server)                               |

## Arguments

All arguments can be passed with `--publish-arg KEY=VALUE`; common options also have `--scoop-<key>` flags.

| Argument                             | Description                                                                                               |
| ------------------------------------ | --------------------------------------------------------------------------------------------------------- |
| `bucket`                             | GitHub Scoop bucket repository (`owner/scoop-bucket`, aliases: `bucket-repo`, `repo`)                     |
| `name`                               | Manifest name (`[a-z0-9_-]+`, aliases: `app`, `package`); defaults to slugified artifact stem             |
| `version`                            | Manifest version; defaults to `--app-version` or `pubspec.yaml`                                           |
| `download-url`                       | Public artifact URL (aliases: `url`, `source-url`); required in single-arch mode                          |
| `sha256`                             | Optional lowercase 64-char hex SHA-256 override (alias: `hash`); computed from `--path` by default        |
| `x64-url` / `arm64-url` / `x86-url`  | Multi-architecture URLs (`64bit-url` / `32bit-url` aliases; paired with `<arch>-path` or `<arch>-sha256`) |
| `description`                        | Short app description (alias: `desc`)                                                                     |
| `homepage`                           | App homepage URL; auto-inferred for GitHub Releases download URLs                                         |
| `license` / `license-url`            | License identifier (plus optional `license-url` to emit `{ "identifier", "url" }`)                        |
| `innosetup`                          | `true` sets `"innosetup": true` for Inno Setup `.exe` installers                                          |
| `extract-dir`                        | Optional `extract_dir` subdirectory inside the archive                                                    |
| `bin`                                | Comma-separated executable(s) to shim (auto-detected for `.zip` archives)                                 |
| `shortcuts`                          | Comma-separated Start Menu shortcuts formatted as `exe:Display Name` (or `exe:Display Name:Args`)         |
| `persist`                            | Comma-separated files/directories to persist across upgrades                                              |
| `notes`                              | Optional post-install `notes` text                                                                        |
| `checkver`                           | Optional `checkver` value (e.g. `github`)                                                                 |
| `autoupdate-url`                     | Optional `autoupdate.url` template (or `autoupdate-x64-url` / `autoupdate-arm64-url` / `autoupdate-x86-url`) |
| `template`                           | Path to a custom JSON template supporting `{{name}}`, `{{version}}`, `{{url}}`, `{{hash}}`, etc.          |
| `directory`                          | Directory inside the bucket repository; defaults to `bucket`                                              |
| `branch`                             | Target or base branch (alias: `bucket-branch`)                                                            |
| `upstream-repo`                      | Optional upstream GitHub repository for fork PRs (alias: `pr-base-repo`)                                  |
| `bucket-token`                       | Optional GitHub token override (alias: `github-token`; prefer `SCOOP_BUCKET_GITHUB_TOKEN`)                |
| `create-pr`                          | `true` opens a Pull Request instead of committing directly (aliases: `pull-request`, `pr`)                |
| `pr-branch` / `pr-title` / `pr-body` | Custom PR head branch, title, and body                                                                    |
| `git-url`                            | Git remote URL to update via `git` CLI                                                                    |
| `commit-message`                     | Defaults to `Update <name> to <version>`                                                                  |
| `commit-author-name` / `commit-author-email` | Optional commit author/committer identity (must be provided together)                             |
| `push` / `dry-run` / `output-path`   | Local preview and output options                                                                          |
| `api-base`                           | Custom GitHub API base URL (defaults to `https://api.github.com`)                                         |

Once published, users can install and update the app with:

```powershell
scoop bucket add mybucket https://github.com/owner/scoop-bucket
scoop install mybucket/my-app
```
