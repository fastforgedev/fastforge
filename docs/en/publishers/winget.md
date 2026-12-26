# WinGet

English | [简体中文](../../zh-Hans/publishers/winget.md)

The `winget` target generates the multi-file [Windows Package Manager (WinGet)](https://learn.microsoft.com/en-us/windows/package-manager/) manifest set (version, installer, and defaultLocale YAML v1.6.0) with uppercase SHA-256 checksums for Windows artifacts (`.exe`, `.msi`, `.msix`, `.msixbundle`, `.appx`, `.appxbundle`, or `.zip`), and either pushes directly to a WinGet repository or opens a Pull Request (including cross-repo fork PRs against `microsoft/winget-pkgs`). It works cross-platform on Windows, macOS, and Linux.

## Requirements

- A Windows installer or archive already uploaded to a public download URL, such as a [GitHub Release](github.md).
- One of the following delivery configurations:
  - **GitHub API (recommended)**: a GitHub repository (for example, your fork `myuser/winget-pkgs` + `upstream-repo=microsoft/winget-pkgs`, or a private WinGet repository) and a token (`WINGET_GITHUB_TOKEN` or `GITHUB_TOKEN`).
  - **Git CLI**: `git` installed and a `git-url` pointing to any Git host.
  - **Dry run / local preview**: pass `--publish-arg dry-run=true` or `--publish-arg push=false` (with optional `output-dir`) to write the 3 YAML manifest files locally without credentials.

## Publish

### Submit a Pull Request to `microsoft/winget-pkgs` via a fork

```bash
export WINGET_GITHUB_TOKEN=<pat-with-public-repo-write-access>

fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3-x64-setup.exe \
  --target winget \
  --app-version 1.2.3 \
  --winget-package-identifier Contoso.MyApp \
  --winget-publisher "Contoso Inc." \
  --winget-package-name "My App" \
  --winget-license MIT \
  --winget-short-description "Cross-platform desktop application" \
  --winget-download-url https://github.com/contoso/myapp/releases/download/v1.2.3/MyApp-1.2.3-x64-setup.exe \
  --winget-repo myuser/winget-pkgs \
  --winget-upstream-repo microsoft/winget-pkgs
```

Fastforge generates the three files under `manifests/c/Contoso/MyApp/1.2.3/`:
- `Contoso.MyApp.yaml` (version manifest)
- `Contoso.MyApp.installer.yaml` (installer manifest)
- `Contoso.MyApp.locale.en-US.yaml` (defaultLocale manifest)

It creates a branch on `myuser/winget-pkgs`, commits all three YAML manifests, and opens a cross-repo Pull Request against `microsoft/winget-pkgs`. When `download-url` points to a GitHub Release asset, `package-url` and `release-notes-url` are inferred automatically if omitted.

### Multi-architecture (`x64` + `arm64`) installers

```bash
fastforge publish \
  --path dist/1.2.3/MyApp-1.2.3-x64.exe \
  --target winget \
  --app-version 1.2.3 \
  --publish-arg package-identifier=Contoso.MyApp \
  --publish-arg license=MIT \
  --publish-arg short-description="Cross-platform desktop application" \
  --publish-arg x64-url=https://github.com/contoso/myapp/releases/download/v1.2.3/MyApp-1.2.3-x64.exe \
  --publish-arg arm64-path=dist/1.2.3/MyApp-1.2.3-arm64.exe \
  --publish-arg arm64-url=https://github.com/contoso/myapp/releases/download/v1.2.3/MyApp-1.2.3-arm64.exe \
  --publish-arg repo=myuser/winget-pkgs \
  --publish-arg upstream-repo=microsoft/winget-pkgs
```

## Environment Variables

| Variable               | Description                                                                   |
| ---------------------- | ----------------------------------------------------------------------------- |
| `WINGET_GITHUB_TOKEN`  | GitHub token with write access to the fork / target repo (preferred over `GITHUB_TOKEN`) |
| `GITHUB_TOKEN`         | Fallback GitHub token if `WINGET_GITHUB_TOKEN` is unset                       |
| `WINGET_REPO`          | Default repository to commit/push branches to (e.g. `myuser/winget-pkgs`)     |
| `WINGET_UPSTREAM_REPO` | Optional upstream repository for fork PRs (e.g. `microsoft/winget-pkgs`)      |
| `WINGET_BRANCH`        | Target or base branch (defaults to repository default branch)                 |
| `WINGET_GIT_URL`       | Default Git remote URL for Git CLI mode                                       |
| `WINGET_API_BASE`      | Custom GitHub API base URL (for GitHub Enterprise Server)                     |

## Arguments

All arguments can be passed with `--publish-arg KEY=VALUE`; common options also have `--winget-<key>` flags.

| Argument                      | Description                                                                                         |
| ----------------------------- | --------------------------------------------------------------------------------------------------- |
| `package-identifier`          | WinGet PackageIdentifier (`Publisher.PackageName`, aliases: `package-id`, `id`; required)           |
| `version`                     | PackageVersion; defaults to `--app-version` or `pubspec.yaml`                                       |
| `default-locale`              | BCP-47 locale tag (alias: `locale`; defaults to `en-US`)                                            |
| `publisher`                   | Publisher display name; defaults to the first segment of `package-identifier`                       |
| `package-name`                | PackageName display name (alias: `name`); defaults to the last segment of `package-identifier`      |
| `license`                     | License identifier (e.g. `MIT`, `Apache-2.0`, `Proprietary`; required)                              |
| `short-description`           | ShortDescription (aliases: `desc`, `description`; required)                                         |
| `long-description`            | Optional multi-line `Description` field                                                             |
| `download-url`                | Public installer URL (aliases: `url`, `source-url`); required in single-arch mode                   |
| `arch`                        | Architecture (`x64`, `x86`, `arm64`, `arm`, `neutral`, alias: `architecture`); auto-inferred        |
| `sha256`                      | Optional 64-char hex SHA-256 override; auto-computed from `--path` (uppercased for WinGet)          |
| `x64-url` / `arm64-url` / `x86-url` | Multi-architecture installer URLs (paired with `<arch>-path` or `<arch>-sha256`)              |
| `installer-type`              | `inno`, `nullsoft`, `wix`, `burn`, `msi`, `msix`, `exe`, `zip`, `portable`, `appx`; auto-inferred   |
| `scope`                       | `user` or `machine`                                                                                 |
| `minimum-os-version`          | Minimum Windows OS version (e.g. `10.0.17763.0`)                                                    |
| `install-modes`               | Comma-separated install modes (e.g. `interactive,silent,silentWithProgress`)                        |
| `silent-switch` / `silent-with-progress-switch` / `custom-switch` | Optional `InstallerSwitches` entries                                            |
| `upgrade-behavior`            | `install` or `uninstallPrevious`                                                                    |
| `package-family-name`         | MSIX/AppX `PackageFamilyName`                                                                       |
| `nested-installer-type`       | For `zip` installers; defaults to `portable`                                                        |
| `nested-installer-file`       | Relative `.exe`/`.msi` inside `.zip`; auto-detected when omitted                                    |
| `command-alias`               | Optional `PortableCommandAlias` for portable/zip installers (alias: `portable-alias`)               |
| `package-url`                 | Homepage URL (alias: `homepage`); auto-inferred for GitHub Releases URLs                            |
| `publisher-url` / `publisher-support-url` / `license-url` / `release-notes-url` | Optional metadata URLs                                                    |
| `author` / `copyright` / `moniker` / `tags` / `release-notes` | Optional locale manifest metadata (`tags` is comma-separated)                       |
| `repo`                        | Target GitHub repository (`owner/repo`, aliases: `winget-repo`, `repository`)                       |
| `upstream-repo`               | Optional upstream GitHub repo to open a fork PR against (alias: `pr-base-repo`)                     |
| `winget-token`                | Optional GitHub token override (alias: `github-token`; prefer `WINGET_GITHUB_TOKEN`)                |
| `directory`                   | Manifest root directory in repository; defaults to `manifests`                                      |
| `branch`                      | Target / base branch                                                                                |
| `create-pr`                   | `true` opens a Pull Request (automatically enabled when `upstream-repo` is set)                     |
| `pr-branch` / `pr-title` / `pr-body` | Custom PR branch, title, and body                                                            |
| `git-url`                     | Git remote URL to update via `git` CLI                                                              |
| `commit-message`              | Defaults to `New version: <PackageIdentifier> version <PackageVersion>`                             |
| `commit-author-name` / `commit-author-email` | Optional commit author/committer identity (must be provided together)                |
| `push` / `dry-run` / `output-dir` | Local preview and output options                                                                |
| `api-base`                    | Custom GitHub API base URL (defaults to `https://api.github.com`)                                   |
