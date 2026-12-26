# Flathub

English | [简体中文](../../zh-Hans/publishers/flathub.md)

The `flathub` target automates updating a Flathub manifest repository (`.yml`, `.yaml`, or `.json`) with a new release URL and SHA-256 digest and opening a pull request against the target repository on GitHub.

## Requirements

- `git` installed on `PATH`.
- `GITHUB_TOKEN` (or `FLATHUB_GITHUB_TOKEN`) with permission to push branches and create pull requests against the target Flathub repository (or your fork via `fork-repo`).
- The release archive/file uploaded to a public URL (such as a GitHub release asset). Passing `--path <artifact>` lets Fastforge compute the SHA-256 automatically (and `size` for `extra-data` sources); you can also supply `--publish-arg sha256=<64-hex>` directly.

## Publish

```bash
export GITHUB_TOKEN="ghp_..."
fastforge publish \
  --path dist/1.2.0+3/hello-1.2.0+3-linux.tar.gz \
  --target flathub \
  --flathub-repo flathub/com.example.Hello \
  --flathub-source-url https://github.com/owner/hello/releases/download/v1.2.0/hello-1.2.0+3-linux.tar.gz \
  --app-version 1.2.0
```

Fastforge clones the Flathub repository, locates `<app-id>.yml` / `.yaml` / `.json`, updates the matching `archive` / `file` / `extra-data` source's `url` and `sha256` (preserving YAML comments and formatting), commits on a new branch `update-<version>`, pushes to the repository (or `fork-repo`), and opens a pull request. If a pull request already exists for that branch, its URL is returned directly.

## Arguments

| Argument / Flag                         | Environment Variable   | Description                                                                           |
| --------------------------------------- | ---------------------- | ------------------------------------------------------------------------------------- |
| `--flathub-repo` / `repo`               | `FLATHUB_REPO`         | Target GitHub repository (`owner/repo`, e.g. `flathub/com.example.App`, required)     |
| `--flathub-source-url` / `source-url`   | `FLATHUB_SOURCE_URL`   | Public download URL to write into the manifest (required)                             |
| `sha256`                                | —                      | Explicit 64-char hex SHA-256 digest; defaults to hashing `--path`                     |
| `version`                               | —                      | Release version for branch/commit/PR title; defaults to `--app-version` or `pubspec.yaml` |
| `app-id`                                | `FLATHUB_APP_ID`       | Flatpak app ID; inferred from `repo` when it is a reverse-DNS name                    |
| `--flathub-manifest` / `manifest`       | —                      | Relative manifest path inside the repo; auto-detected when omitted                    |
| `module`                                | —                      | Target module name inside `modules:`; defaults to the last module with a URL source   |
| `source-type`                           | —                      | Filter source type (`archive`, `file`, or `extra-data`)                               |
| `arch`                                  | —                      | Match a source whose `only-arches` includes this architecture (e.g. `x86_64`, `aarch64`) |
| `--flathub-fork-repo` / `fork-repo`     | `FLATHUB_FORK_REPO`    | Fork `owner/repo` to push the branch to before opening a cross-repo PR                |
| `base-branch`                           | —                      | Target base branch; defaults to the repository's default branch (`master`)            |
| `branch`                                | —                      | Head branch name; defaults to `update-<version>`                                      |
| `update-metainfo`                       | —                      | `true` inserts `<release version="..." date="YYYY-MM-DD"/>` into `<app-id>.metainfo.xml` |
| `draft`                                 | —                      | `true` opens the pull request as a draft                                              |
| `commit-message` / `pr-title` / `pr-body` | —                    | Customize commit message, PR title, or PR body                                        |
| `git-url`                               | —                      | Custom git remote URL (useful for local testing)                                      |
| `push`                                  | —                      | `false` commits locally without pushing or opening a PR and prints the checkout path  |
