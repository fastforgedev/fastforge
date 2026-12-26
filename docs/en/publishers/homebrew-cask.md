# Homebrew Cask

English | [简体中文](../../zh-Hans/publishers/homebrew-cask.md)

The `homebrew-cask` target generates a Homebrew Cask definition (`.rb`) with SHA-256 checksums for a macOS artifact (`.dmg`, `.zip`, `.pkg`, `.tar.gz`, or `.tgz`) and updates a Homebrew Tap repository automatically. It works cross-platform on macOS, Linux, and Windows.

## Requirements

- A macOS artifact (`.dmg`, `.zip`, `.pkg`, `.tar.gz`, or `.tgz`) already uploaded to a public download URL, such as a [GitHub Release](github.md).
- One of the following delivery configurations:
  - **GitHub API (recommended)**: a GitHub Tap repository (e.g., `owner/homebrew-tap`) and a token with write access (`HOMEBREW_TAP_GITHUB_TOKEN` or `GITHUB_TOKEN`).
  - **Git CLI**: `git` installed and a `git-url` pointing to any Git host (GitHub, GitLab, Gitea, self-hosted, or SSH).
  - **Dry run / local preview**: pass `--publish-arg dry-run=true` or `--publish-arg push=false` to render the `.rb` cask file locally without credentials.

## Publish

### Direct commit to a GitHub Tap

```bash
export HOMEBREW_TAP_GITHUB_TOKEN=<pat-with-tap-repo-write-access>

fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3.dmg \
  --target homebrew-cask \
  --app-version 1.2.3 \
  --homebrew-cask-tap owner/homebrew-tap \
  --homebrew-cask-token my-app \
  --homebrew-cask-name "My App" \
  --homebrew-cask-desc "Cross-platform desktop application" \
  --homebrew-cask-download-url https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3.dmg
```

When `download-url` points to a GitHub Release asset, `homepage` is automatically inferred as `https://github.com/<owner>/<repo>` unless explicitly specified. For `.zip` archives, Fastforge automatically detects the top-level `.app` bundle name when `app` is omitted; for `.pkg` installers, it defaults to `pkg "<filename>"`.

If the generated Cask matches what is already in the Tap repository, Fastforge skips creating an empty commit and reports that the cask is already up to date.

### Open a Pull Request instead of direct push

Use `--homebrew-cask-create-pr true` (or `--publish-arg create-pr=true`) when the Tap repository protects its default branch:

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

Fastforge creates a branch (`fastforge/cask-<token>-<version>` by default), commits `Casks/<token>.rb`, and opens (or updates) a pull request against the target branch.

### Separate Apple Silicon (`arm64`) and Intel (`x86_64`) builds

Pass `arm-url` and `intel-url` (plus `intel-path` / `arm-path` or explicit `arm-sha256` / `intel-sha256`) to generate `on_arm` and `on_intel` blocks:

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

### Push via Git CLI (GitLab / Gitea / SSH)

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

## Environment Variables

| Variable                    | Description                                                                        |
| --------------------------- | ---------------------------------------------------------------------------------- |
| `HOMEBREW_TAP_GITHUB_TOKEN` | GitHub token with write access to the Tap repository (preferred over `GITHUB_TOKEN`) |
| `GITHUB_TOKEN`              | Fallback GitHub token if `HOMEBREW_TAP_GITHUB_TOKEN` is unset                      |
| `HOMEBREW_TAP_REPO`         | Default Tap repository (`owner/homebrew-tap`)                                      |
| `HOMEBREW_TAP_BRANCH`       | Default target branch in the Tap repository                                        |
| `HOMEBREW_TAP_GIT_URL`      | Default Git remote URL for Git CLI mode                                            |
| `HOMEBREW_TAP_API_BASE`     | Custom GitHub API base URL (for GitHub Enterprise Server)                          |

## Arguments

All arguments can be passed with `--publish-arg KEY=VALUE`; common options also have `--homebrew-cask-<key>` flags.

| Argument              | Description                                                                                             |
| --------------------- | ------------------------------------------------------------------------------------------------------- |
| `tap`                 | GitHub Tap repository (`owner/homebrew-tap`, aliases: `tap-repo`, `repo`)                               |
| `tap-token`           | Optional GitHub token override (alias: `github-token`; prefer `HOMEBREW_TAP_GITHUB_TOKEN` / `GITHUB_TOKEN`) |
| `token`               | Cask token (`[a-z0-9@-]+`, aliases: `cask`, `cask-name`, `package`); defaults to slugified `name` or filename |
| `version`             | Cask version; defaults to `--app-version` or `pubspec.yaml`                                             |
| `download-url`        | Public artifact URL (aliases: `url`, `source-url`); required in single-artifact mode                    |
| `sha256`              | Optional SHA-256 override (64 hex chars or `no_check`); computed from `--path` by default               |
| `arm-url` / `intel-url` | Download URLs for dual-architecture `on_arm` / `on_intel` casks (aliases: `arm64-url`, `x86_64-url`)   |
| `arm-path` / `intel-path` | Local artifact paths to compute dual-arch SHA-256 checksums (`--path` fills the unspecified side)     |
| `arm-sha256` / `intel-sha256` | Explicit SHA-256 overrides for dual-architecture mode                                           |
| `url-verified`        | Optional `verified:` parameter for the `url` stanza (alias: `verified`)                                 |
| `name`                | Display name for `name "..."` (alias: `app-name`); defaults to `token`                                  |
| `desc`                | One-line description for `desc "..."` (alias: `description`)                                            |
| `homepage`            | App homepage URL; auto-inferred for GitHub Releases download URLs                                       |
| `app`                 | `.app` bundle name(s), comma-separated (auto-detected for `.zip`, defaults to `<name>.app`)             |
| `pkg`                 | `.pkg` filename(s), comma-separated (defaults to artifact filename for `.pkg` artifacts)                |
| `binary`              | Optional `binary` stanza target(s), comma-separated                                                     |
| `auto-updates`        | `true` adds `auto_updates true`                                                                         |
| `depends-on-macos`    | macOS version requirement, e.g. `>= :monterey`                                                         |
| `uninstall-quit`      | Bundle ID(s) for `uninstall quit:`, comma-separated                                                     |
| `uninstall-pkgutil`   | Package ID(s) for `uninstall pkgutil:`, comma-separated                                                 |
| `uninstall-delete`    | Path(s) for `uninstall delete:`, comma-separated                                                        |
| `zap-trash`           | Path(s) for `zap trash:`, comma-separated                                                               |
| `caveats`             | Optional `caveats` text block                                                                           |
| `template`            | Path to a custom `.rb` template supporting `{{token}}`, `{{version}}`, `{{sha256}}`, `{{url}}`, etc.    |
| `directory`           | Directory inside the Tap repository; defaults to `Casks`                                                |
| `branch`              | Target branch in the Tap repository (alias: `tap-branch`)                                               |
| `create-pr`           | `true` opens a pull request instead of committing directly (aliases: `pull-request`, `pr`)              |
| `pr-branch`           | Custom PR head branch name; defaults to `fastforge/cask-<token>-<version>`                              |
| `pr-title`            | Custom pull request title; defaults to `commit-message`                                                 |
| `pr-body`             | Custom pull request body                                                                                |
| `git-url`             | Git remote URL to update via `git` CLI instead of GitHub API                                            |
| `commit-message`      | Defaults to `Update <token> to <version>`                                                               |
| `commit-author-name`  | Commit author/committer name (must be paired with `commit-author-email`)                                |
| `commit-author-email` | Commit author/committer email (must be paired with `commit-author-name`)                                |
| `push`                | `false` commits locally (with `git-url`) or writes the `.rb` file locally without pushing               |
| `dry-run`             | `true` renders the `.rb` file locally without touching any remote repository                            |
| `output-path`         | Also write the rendered `.rb` cask to this local file path                                              |
| `api-base`            | Custom GitHub API base URL (defaults to `https://api.github.com`)                                       |

Once published, users can install and upgrade the app with:

```bash
brew install --cask owner/tap/my-app
```
