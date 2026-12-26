# CLI Reference

English | [简体中文](../zh-Hans/cli.md)

```text
fastforge [OPTIONS] <COMMAND>
```

Global options:

| Option               | Description                                                             |
| -------------------- | ----------------------------------------------------------------------- |
| `-h, --help`         | Show help                                                               |
| `-V, --version`      | Show the version                                                        |
| `--no-version-check` | Skip the update check that runs before every command (on by default)    |
| `--version-check`    | Re-enable the update check (overrides an earlier `--no-version-check`) |

Before running a command (other than `upgrade` and `version-check`, which run their own check), fastforge checks GitHub releases for a newer version via the `/releases/latest` redirect and prints an upgrade hint (or a "latest version" note) to stderr. The check times out after 5 seconds and never fails the command.

Top-level commands:

| Command         | Description                                        |
| --------------- | -------------------------------------------------- |
| `analyze`       | Analyze app packages, or a directory of them       |
| `artifact`      | Upload and download build artifacts via S3 storage |
| `build`         | Build a project with Flutter Builder               |
| `doctor`        | Check environment and toolchain readiness          |
| `init`          | Initialize `.fastforge` config and workflow files  |
| `package`       | Build and package a project                        |
| `publish`       | Publish an existing artifact                       |
| `release`       | Preserve compatibility with legacy releases        |
| `signing`       | Manage code signing keychains, certificates, and credentials |
| `store`         | Manage aggregated store configuration and catalogs |
| `studio`        | Start the local Fastforge Studio API server and open the web UI |
| `workflow`      | Run local workflows                                |
| `appstore`      | Operate App Store Connect                          |
| `appgallery`    | Operate Huawei AppGallery Connect                  |
| `googleplay`    | Operate Google Play Console                        |
| `msstore`       | Operate Microsoft Store (Partner Center)           |
| `upgrade`       | Upgrade fastforge to the latest release            |
| `version-check` | Check for a newer version                          |

## `analyze`

```text
fastforge analyze [OPTIONS] <PATH>...
```

| Option                  | Required | Description                                                                    |
| ----------------------- | :------: | ------------------------------------------------------------------------------ |
| `<PATH>...`             |   Yes    | One or more `.apk`, `.aab`, `.ipa`, `.dmg` or `.app` paths, or directories to scan |
| `-o, --output <OUTPUT>` |    No    | Write the report to a file; otherwise write to stdout                          |
| `--format <FORMAT>`     |    No    | `json` or `html`. Defaults to the format implied by `--output`, else `json`    |

```bash
fastforge analyze dist/app.apk
fastforge analyze dist/app.ipa --output app-info.json
fastforge analyze dist --output report.html
```

See [App Package Analysis](tools/analyze.md) for format dependencies and output details.

## `artifact`

Upload and download `.zip` build artifacts using any S3-compatible object store (AWS S3, Cloudflare R2, MinIO, OSS, COS, B2, etc.). Objects are stored under `[<key_prefix>/]<scope>/<artifact_name>.zip`, where `key_prefix` defaults to `artifacts` and `scope` resolves from `--scope` / `FASTFORGE_ARTIFACT_SCOPE`, or `<repository>/<run_id>` (`--repository` / `GITHUB_REPOSITORY` and `--run-id` / `GITHUB_RUN_ID`).

### Upload

```text
fastforge artifact upload [OPTIONS]
```

| Option                       | Default    | Description                                                                        |
| ---------------------------- | ---------- | ---------------------------------------------------------------------------------- |
| `--name <NAME>`              | `artifact` | Artifact name                                                                      |
| `--path <PATH_OR_GLOB>`      | —          | File, directory, glob, or `!`-prefixed exclusion pattern; repeatable               |
| `--path-file <FILE>`         | —          | File containing newline-separated path, glob, and `!` exclusion patterns           |
| `--if-no-files-found <MODE>` | `warn`     | Behavior when no files match: `warn`, `error`, or `ignore`                         |
| `--compression-level <0..9>` | `6`        | Zip compression level (`0` = Stored, `1`–`9` = Deflated)                           |
| `--overwrite`                | `false`    | Overwrite an existing artifact with the same name (otherwise fails via `HEAD`)     |
| `--include-hidden-files`     | `false`    | Include files and directories whose names start with `.`                           |
| `--retention-days <DAYS>`    | —          | Optional retention hint written to `x-amz-meta-retention-days`                     |
| `--scope <SCOPE>`            | —          | Explicit storage scope                                                             |
| `--repository <OWNER/REPO>`  | —          | Repository for `<repository>/<run_id>` (defaults to `GITHUB_REPOSITORY`)           |
| `--run-id <RUN_ID>`          | —          | Run ID for `<repository>/<run_id>` (defaults to `GITHUB_RUN_ID`)                   |
| `--json`                     | `false`    | Emit only the result JSON (`uploaded`, `name`, `key`, `id`, `url`, `digest`, `size`, `file_count`) to stdout |

### Download

```text
fastforge artifact download [OPTIONS]
```

| Option                      | Default | Description                                                                   |
| --------------------------- | ------- | ----------------------------------------------------------------------------- |
| `--name <NAME>`             | —       | Exact artifact name to download; fails if not found                           |
| `--path <DIR>`              | `.`     | Destination directory                                                         |
| `--pattern <GLOB>`          | —       | Glob pattern to filter artifact names when downloading multiple artifacts     |
| `--merge-multiple`          | `false` | Extract multiple artifacts directly into `--path` instead of `<path>/<name>/` |
| `--scope <SCOPE>`           | —       | Explicit storage scope                                                        |
| `--repository <OWNER/REPO>` | —       | Repository for `<repository>/<run_id>` (defaults to `GITHUB_REPOSITORY`)      |
| `--run-id <RUN_ID>`         | —       | Run ID for `<repository>/<run_id>` (defaults to `GITHUB_RUN_ID`)              |
| `--json`                    | `false` | Emit only the result JSON (`download_path`, `artifacts`) to stdout            |

S3 configuration is read from environment variables with precedence `FASTFORGE_ARTIFACT_S3_*` → `S3_*` → `AWS_*` (endpoint, bucket, region, access key, secret key, session token, key prefix, path style, and public base URL). With `--json`, all progress and warning messages are written to stderr.

See [Artifacts](artifacts.md) for the full environment variable table, `--json` schemas, and `fastforgedev/actions/upload-artifact` / `download-artifact` GitHub Actions usage.

## `build`

```text
fastforge build [OPTIONS]
```

| Option                                | Description                          |
| ------------------------------------- | ------------------------------------ |
| `-p, --platform <PLATFORM>`           | Target platform; inferred from the target and project when omitted |
| `-t, --target <TARGET>`               | Build target                         |
| `--clean`                             | Clean before building                |
| `--flutter-build-args <ARGS>`         | Additional Flutter Builder arguments |
| `--build-target <PATH>`               | Flutter entry point                  |
| `--build-flavor <FLAVOR>`             | Build flavor                         |
| `--build-target-platform <PLATFORM>`  | Target architecture                  |
| `--build-export-options-plist <PATH>` | iOS ExportOptions plist              |
| `--build-export-method <METHOD>`      | iOS export method                    |
| `--build-dart-define <KEY=VALUE>`     | Compile-time variable; repeatable    |
| `--build-obfuscate`                   | Enable obfuscation                   |
| `--build-split-debug-info <PATH>`     | Debug-symbol output directory        |
| `--build-tree-shake-icons`            | Enable icon tree shaking             |
| `--build-profile`                     | Use profile mode                     |

See [Building](building.md) for the current scope of the `build` command and builder status.

## `doctor`

```text
fastforge doctor [OPTIONS]
```

Check whether required SDKs, builders, packagers, analyzers, and publisher tools are available on the current machine before running a build or release.

| Option                        | Description                                                                              |
| ----------------------------- | ---------------------------------------------------------------------------------------- |
| `-p, --platform <PLATFORM>`   | Target platform(s) to check (comma-separated or repeatable)                              |
| `-t, --targets <TARGET,...>`  | Package target(s) to check (e.g. `dmg,pkg`, `deb,rpm`); missing required tools fail (exit 1) |
| `--builder <BUILDER,...>`     | Builder toolchain(s) to check (`flutter`, `cargo`, `go`, `xcode`, `gradle`, `dotnet`)    |
| `--publisher <PUBLISHER,...>` | Publisher CLI tools / credentials to check (`appstore`, `firebase`, `vercel`, `aur`, ...) |
| `--all`                       | Check all supported toolchains on the current host instead of scoping to the project     |
| `--format <FORMAT>`           | Output format: `text` (default) or `json`                                                |
| `--json`                      | Shorthand for `--format json`                                                            |
| `-v, --verbose`               | Print resolved executable paths, environment details, and remediation hints              |
| `--strict`                    | Exit with status `1` when any warning is reported                                        |

```bash
fastforge doctor
fastforge doctor --targets dmg,pkg
fastforge doctor --all -v
fastforge doctor --json
```

## `init`

```text
fastforge init [OPTIONS]
```

Interactively (or non-interactively with `--yes`) scaffold `.fastforge/workflows/*.yml` and optional `.fastforge/config.yaml` store configuration based on the detected project layout.

| Option                        | Description                                                                             |
| ----------------------------- | --------------------------------------------------------------------------------------- |
| `--dir <DIR>`                 | Target project directory (defaults to current directory)                                |
| `-p, --platform <PLATFORM>`   | Target platform(s) to scaffold (comma-separated or repeatable)                          |
| `-t, --targets <TARGET,...>`  | Package target(s) to scaffold (e.g. `apk,aab`, `dmg,pkg`)                               |
| `--publisher <PUBLISHER,...>` | Optional publisher step(s) to include (`github`, `appstore`, `playstore`, `fir`, ...)   |
| `--store <STORE,...>`         | Optional store section(s) in `.fastforge/config.yaml` (`appstore`, `appgallery`, `googleplay`) |
| `--workflow <NAME>`           | Workflow file name under `.fastforge/workflows/` (default: `release`)                   |
| `-y, --yes`                   | Non-interactive mode; use detected/default values without prompting                     |
| `--force`                     | Overwrite existing files                                                                |
| `--dry-run`                   | Preview generated files without writing to disk                                         |

```bash
fastforge init
fastforge init -y
fastforge init -y -p android,macos -t apk,dmg --publisher github
fastforge init --store appstore,googleplay -y --dry-run
```

## `package`

```text
fastforge package [OPTIONS]
```

| Option                                | Description                                                                 |
| ------------------------------------- | --------------------------------------------------------------------------- |
| `-p, --platform <PLATFORM>`           | Target platform; inferred from the targets and project when omitted         |
| `-t, --targets <TARGET,...>`          | Comma-separated package targets (alias `--target`); required                |
| `--channel <CHANNEL>`                 | Channel name used in the artifact name                                      |
| `--artifact-name <TEMPLATE>`          | Mustache artifact-name template                                             |
| `--output <DIR>`                      | Directory the artifacts are written to (default: `output` of `distribute_options.yaml`, else `dist/`) |
| `--skip-clean`                        | Skip `flutter clean` before the build                                       |
| `--skip-build`                        | Package an existing Flutter build output instead of building                |
| `--flutter-build-args <ARG,...>`      | Arguments passed to `flutter build` (`verbose,obfuscate`, `key=value`)      |
| `--build-target <PATH>`               | `--target` passed to `flutter build`                                        |
| `--build-flavor <FLAVOR>`             | `--flavor` passed to `flutter build`                                        |
| `--build-target-platform <PLATFORM>`  | `--target-platform` passed to `flutter build`                               |
| `--build-export-options-plist <PATH>` | `--export-options-plist` passed to `flutter build`                          |
| `--build-dart-define <KEY=VALUE>`     | `--dart-define` passed to `flutter build`; repeatable                       |
| `--hook-pre <COMMAND>`                | Shell command to run before packaging                                       |
| `--hook-post <COMMAND>`               | Shell command to run after packaging                                        |
| `--notarize`                          | Notarize and staple macOS DMG, PKG, and ZIP artifacts                       |

> [!WARNING]
> `distribute_options.yaml` is deprecated. It is still read for backward compatibility, but it gets no new features. Use `--output` and environment variables with `package`, and [local workflows](workflows.md) instead of `release`.

When `distribute_options.yaml` is present, `package` reads it: artifacts go to its `output` directory (default `dist/`), and its `variables` are layered over the environment for the build, the packagers (for example `INNO_SETUP_PATH`) and the hooks. A value written exactly as `${NAME}` or `$NAME` is read from the environment, and one that is unset or empty leaves the key to the environment, so `PGYER_API_KEY: ${PGYER_API_KEY}` works; `release` treats release- and job-level `variables` the same way. `flutter clean` runs at most once; non-Android platforms build once and reuse the output for every target. A target whose builder cannot run on the current OS is skipped with a warning.

See [Packaging](packaging.md) for current support.

See the [packager overview](packagers/README.md) for platform and format details.

## `publish`

```text
fastforge publish [OPTIONS]
```

| Option                         | Description                                                |
| ------------------------------ | ---------------------------------------------------------- |
| `--path <PATH>`                | File or directory path; required                           |
| `-t, --targets <TARGET,...>`   | Comma-separated publishing targets (alias `--target`); required |
| `--app-version <VERSION>`      | App version passed to publishers                           |
| `--publish-arg <KEY=VALUE>`    | Publisher argument; repeatable                             |

Provider-specific options are also accepted and forwarded to the matching publisher with their prefix stripped (`--github-repo` becomes `repo` for `github`): `--appgallery-app-id`, `--firebase-app`, `--firebase-release-notes[-file]`, `--firebase-testers[-file]`, `--firebase-groups[-file]`, `--firebase-hosting-project-id`, `--github-repo`, `--github-repo-owner`, `--github-repo-name`, `--github-release-title`, `--github-release-draft`, `--github-release-prerelease`, `--minio-endpoint`, `--minio-access-key`, `--minio-secret-key`, `--minio-region`, `--minio-bucket`, `--minio-savekey-prefix`, `--pgyer-*`, `--playstore-package-name`, `--playstore-track`, `--qiniu-bucket`, `--qiniu-bucket-domain`, `--qiniu-savekey-prefix`, `--vercel-org-id` and `--vercel-project-id`. `--firebase-app` is required for the `firebase` target. Publishers read credentials from the environment plus the `variables` in `distribute_options.yaml`.

See the [publisher overview](publishers/README.md) for credentials and arguments for each target.

## `release`

```text
fastforge release [--name <NAME>] [--jobs <JOB,...>] [--skip-jobs <JOB,...>] [--skip-clean] [--dry-run]
```

> [!WARNING]
> Deprecated together with `distribute_options.yaml`: kept for compatibility, no new features. Use [local workflows](workflows.md).

Runs the releases defined in `distribute_options.yaml`: every release when `--name` is omitted, otherwise the named one. `--jobs` selects jobs and takes precedence over `--skip-jobs`. Each job packages its target and, when `publish`/`publish_to` is set, publishes the first artifact. Variables are merged as environment < global `variables` < release `variables` < job `variables`. `flutter clean` runs at most once per release. The run ends with `RELEASE SUCCESSFUL in Ns` or `RELEASE FAILED in Ns`. For new automation, prefer `fastforge workflow`.

## `signing`

```text
fastforge signing <COMMAND>
```

Manage code signing keychains, certificates, and credentials for headless CI and local builds.

### `signing keychain`

Manage temporary macOS keychains via `/usr/bin/security` without triggering interactive `codesign` authorization prompts or polluting `login.keychain-db`. Passwords are never persisted to disk or printed in logs/error messages; Base64 certificates are decoded into `0600` temporary files that are zero-wiped and deleted immediately after import.

| Subcommand                         | Description                                                                                     |
| ---------------------------------- | ----------------------------------------------------------------------------------------------- |
| `init`                             | Create, configure, unlock, register in the search list, and optionally import certificates      |
| `import` (alias `add-certificate`) | Import `.p12`/`.cer` certificate(s) into an existing keychain and apply the key partition list  |
| `list` (alias `identities`)        | Show the default keychain, search list, Fastforge-managed keychains, and valid signing identities |
| `delete` (alias `cleanup`)         | Remove temporary keychain(s) from the search list, restore the previous default keychain, and delete |

#### `signing keychain init`

```text
fastforge signing keychain init [OPTIONS]
```

| Option                         | Default                       | Description                                                                                         |
| ------------------------------ | ----------------------------- | --------------------------------------------------------------------------------------------------- |
| `--name <NAME>`                | `fastforge-build.keychain-db` | Keychain name placed under `~/Library/Keychains/` (auto-appends `.keychain-db` when omitted)        |
| `--path <PATH>`                | —                             | Explicit filesystem path for the temporary keychain (conflicts with `--name`)                       |
| `--password <PASSWORD>`        | auto-generated                | Keychain password (falls back to `FASTFORGE_KEYCHAIN_PASSWORD`; random 256-bit password if omitted) |
| `--certificate <FILE>`         | —                             | Local `.p12` or `.cer` file to import immediately; repeatable                                       |
| `--certificate-base64 <B64>`   | —                             | Base64-encoded `.p12` payload to import immediately; repeatable                                     |
| `--certificate-password <PW>`  | —                             | Password for imported `.p12` file(s); repeatable (falls back to `FASTFORGE_CERTIFICATE_PASSWORD`, `APPLE_CERTIFICATE_PASSWORD`, `P12_PASSWORD`) |
| `--format <auto\|pkcs12\|x509>` | `auto`                       | Certificate format                                                                                  |
| `--timeout <SECONDS>`          | disabled                      | Auto-lock timeout in seconds (omit to disable auto-lock during long CI builds)                      |
| `--lock-on-sleep`              | `false`                       | Lock the keychain when the system sleeps                                                            |
| `--no-default`                 | `false`                       | Keep the existing user default keychain instead of switching to the temporary keychain              |
| `--force` (alias `--recreate`) | `false`                       | Delete and recreate the temporary keychain if it already exists                                     |
| `--partition-list <LIST>`      | `apple-tool:,apple:,codesign:` | Comma-separated partition list for `security set-key-partition-list`                               |
| `--trusted-app <APP_PATH>`     | codesign/security/pkg tools   | Trusted binary path passed via `-T` to `security import`; repeatable                                |
| `--no-allow-any-application`   | `false`                       | Omit `-A` from `security import` (restrict key access to `--trusted-app` entries only)              |
| `--json`                       | `false`                       | Emit only the result JSON to stdout                                                                 |

#### `signing keychain import`

```text
fastforge signing keychain import [OPTIONS]
```

Accepts `--name` / `--path`, `--password` (required when applying `set-key-partition-list` to `.p12` keys; falls back to `FASTFORGE_KEYCHAIN_PASSWORD`), `--certificate`, `--certificate-base64`, `--certificate-password`, `--format`, `--partition-list`, `--trusted-app`, `--no-allow-any-application`, `--skip-partition-list`, and `--json`.

#### `signing keychain list`

```text
fastforge signing keychain list [--name <NAME> | --path <PATH>] [--json]
```

Lists the current default keychain, user search list, Fastforge-managed temporary keychains recorded in `~/.fastforge/signing/keychains` (overridable via `FASTFORGE_KEYCHAIN_STATE_DIR`), and valid code signing identities (`security find-identity -v -p codesigning`).

#### `signing keychain delete`

```text
fastforge signing keychain delete [--name <NAME> | --path <PATH> | --all] [--ignore-missing] [--json]
```

Removes the temporary keychain from the user search list, restores the previous default keychain if needed, deletes the keychain file, and removes its metadata record. Refuses to delete protected system or login keychains (`login.keychain-db`, `System.keychain`). Use `--ignore-missing` in `if: always()` CI cleanup steps.

```bash
# Headless CI setup (single step)
fastforge signing keychain init \
  --force \
  --certificate-base64 "$BUILD_CERTIFICATE_BASE64" \
  --certificate-password "$P12_PASSWORD"

# Inspect ready identities
fastforge signing keychain list

# Cleanup in an `if: always()` CI step
fastforge signing keychain delete --ignore-missing
```

## `store`

```text
fastforge store <COMMAND>
```

| Subcommand     | Description                                                 |
| -------------- | ----------------------------------------------------------- |
| `list`         | List stores and apps configured in `.fastforge/config.yaml` |
| `catalog pull` | Pull catalogs for all configured apps                       |
| `catalog push` | Push catalogs for all configured apps                       |

## `workflow`

### Run

```text
fastforge workflow run [OPTIONS]
```

| Option                        | Description                                          |
| ----------------------------- | ---------------------------------------------------- |
| `-f, --file <FILE>`           | Select a workflow file                               |
| `-e, --event <EVENT>`         | Simulate an event; defaults to `workflow_dispatch`   |
| `-w, --workspace <WORKSPACE>` | Working directory; defaults to the current directory |
| `-i, --input <KEY=VALUE>`     | Input; repeatable                                    |

Without `--file`, workflows are discovered in `.fastforge/workflows/`, `.minact/workflows/` and `.github/workflows/` under the workspace; the command runs only when exactly one is found. See [Local Workflows](workflows.md#discover-workflows).

### List

```text
fastforge workflow list [OPTIONS]
```

| Option            | Description      |
| ----------------- | ---------------- |
| `-d, --dir <DIR>` | Search directory |
| `-v, --verbose`   | Show details     |

### Validate

```text
fastforge workflow validate <FILE>
```

Checks the YAML and its structure (at least one job, every job has steps, each step has exactly one of `uses` or `run`) and exits nonzero when invalid. Action inputs are not checked until the workflow runs.

## `appstore`

```text
fastforge appstore [GLOBAL OPTIONS] <COMMAND>
```

| Command group | Subcommands                                                                      |
| ------------- | -------------------------------------------------------------------------------- |
| `app`         | `list`, `view`                                                                   |
| `build`       | `list`, `view`, `upload`, `wait`                                                 |
| `version`     | `list`, `view`, `submit`                                                         |
| `submission`  | `list`, `view`, `create`, `items`, `add-item`, `remove-item`, `submit`, `cancel` |
| `catalog`     | `pull`, `push`                                                                   |
| `api`         | `get`, `post`, `patch`, `delete`                                                 |

Global options:

- `--json <FIELDS>`
- `--limit <LIMIT>`
- `--paginate`
- `--verbose`
- `--debug`
- `--no-color`

## `appgallery`

```text
fastforge appgallery [GLOBAL OPTIONS] <COMMAND>
```

| Command group | Subcommands                             |
| ------------- | --------------------------------------- |
| `app`         | `resolve`, `view`                       |
| `package`     | `list`, `status`                        |
| `release`     | submit an app for review                |
| `api`         | `get`, `post`, `put`, `patch`, `delete` |

See [AppGallery Connect](stores/appgallery.md) for authentication and examples.

## `googleplay`

```text
fastforge googleplay [GLOBAL OPTIONS] <COMMAND>
```

| Command group | Subcommands                             |
| ------------- | --------------------------------------- |
| `app`         | `view`, `check`                         |
| `edit`        | `create`, `commit`, `delete`            |
| `bundle`      | `upload`                                |
| `track`       | `list`, `view`, `update`                |
| `catalog`     | `pull`, `push`                          |
| `api`         | `get`, `post`, `put`, `patch`, `delete` |

Global options:

- `--json <FIELDS>`
- `--limit <LIMIT>`
- `--verbose`
- `--debug`
- `--no-color`

Store subcommands have many options. Use help at each command level to inspect the current definitions:

```bash
fastforge appstore build upload --help
fastforge appstore submission create --help
fastforge appgallery app resolve --help
fastforge googleplay bundle upload --help
fastforge googleplay track update --help
```

## `studio`

```text
fastforge studio [OPTIONS] [DIR]
```

Start the local multi-project Fastforge Studio REST/SSE API server with a freshly generated Bearer token, register `[DIR]` (or the current directory if it looks like a project), and open the hosted web UI at `https://studio.fastforge.dev`.

| Option                | Description                                                                        |
| --------------------- | ---------------------------------------------------------------------------------- |
| `--host <HOST>`       | Interface to bind the local Studio API server on (default: `127.0.0.1`)            |
| `--port <PORT>`       | Port to bind the local Studio API server on (default: `7391`)                      |
| `--web-url <WEB_URL>` | Studio web UI URL to open in the browser (default: `https://studio.fastforge.dev`) |
| `--no-open`           | Do not automatically open the browser after starting the server                    |
| `[DIR]`               | Optional project directory to register and open automatically                      |

Studio stores project registrations, run history, and artifact metadata in `~/.fastforge/studio/db.sqlite3` and per-run logs in `~/.fastforge/studio/logs/<run_id>.ndjson` (override the base directory with `FASTFORGE_STUDIO_HOME`).

```bash
fastforge studio
fastforge studio ./my-app --port 7391
fastforge studio --no-open --web-url http://localhost:5173
```

## `version-check`

```text
fastforge version-check [--current-only]
```

Queries GitHub releases for the newest published version that ships a prebuilt binary for the current platform and reports whether an upgrade is available. With `--current-only`, prints only the local version without touching the network.

## `upgrade`

```text
fastforge upgrade [--force]
```

Downloads the latest release archive for the current platform (the same `fastforge-<version>-<target>` archive the installation scripts use) and replaces the running binary in place. It does nothing when the current version is already the latest; `--force` reinstalls anyway. If the binary lives in a directory you cannot write to (for example `/usr/local/bin`), re-run with elevated permissions or use the installation script.
