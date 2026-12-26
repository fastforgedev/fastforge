# Local Workflows

English | [简体中文](../zh-Hans/workflows.md)

`fastforge workflow` discovers, validates, and runs YAML workflows, conventionally kept under `.fastforge/workflows/`. Use it to organize build, package, publish, and ordinary shell steps into repeatable tasks.

## Directory Structure

```text
your-project/
├── .fastforge/
│   └── workflows/
│       ├── android.yml
│       └── release.yml
└── project-files
```

## Minimal Workflow

```yaml
name: Android package

on:
  workflow_dispatch:
    inputs:
      flavor:
        description: Build flavor
        default: production

jobs:
  package:
    name: Package Android app
    steps:
      - name: Create APK
        uses: fastforgedev/actions/package
        with:
          platform: android
          target: apk
          output: dist/
          build-args: '{"flavor":"${{ inputs.flavor }}"}'
```

## Discover Workflows

```bash
fastforge workflow list
fastforge workflow list --verbose
fastforge workflow list --dir /path/to/project
```

Discovery reads `*.yml` and `*.yaml` files from three directories under the project (or `--workspace` for `run`), in this order:

1. `.fastforge/workflows/`
2. `.minact/workflows/`
3. `.github/workflows/`

GitHub Actions files therefore count too: a project with CI workflows usually needs `--file`, and a bare `fastforge workflow run` in a project whose only workflow is under `.github/workflows/` runs that file locally. Files that fail to parse are skipped with a warning and do not appear in `list`; run `validate` on them to see the error.

## Validate a Workflow

```bash
fastforge workflow validate .fastforge/workflows/release.yml
```

Validation parses the YAML and checks the workflow structure: at least one job, every job has steps, and each step has exactly one of `uses` or `run`. It exits with a nonzero status when the file is invalid. It does not run commands or actions, and action inputs (such as the required `platform`/`target`, or whether `build-args` is valid JSON) are only checked at run time.

## Run a Workflow

When discovery finds exactly one workflow:

```bash
fastforge workflow run
```

When several workflows are found, select a file explicitly (the path is relative to the current directory):

```bash
fastforge workflow run --file .fastforge/workflows/release.yml
```

Pass `workflow_dispatch` inputs and secrets:

```bash
fastforge workflow run \
  --file .fastforge/workflows/release.yml \
  --input flavor=staging \
  --input channel=beta \
  --secret-file .fastforge/.secrets \
  --secret GITHUB_TOKEN
```

## Secrets and Log Masking

Pass `--secret-file <PATH>` (`.env` / `.secrets` `KEY=VALUE` syntax, repeatable) and/or `-s, --secret KEY=VALUE` (or bare `--secret KEY` to read from the current shell environment, repeatable; CLI flags override file entries). Referenced `${{ secrets.<NAME> }}` expressions work across `env:`, `with:`, `run:`, and `if:` conditions, and every loaded secret value (including non-empty lines of multi-line keys such as `.p8` PEM files) is automatically masked as `***` in all run logs alongside runtime `::add-mask::` commands.

## `fastforgedev/actions/signing` Action

Declaratively configure Android keystores (`key.properties`) or Apple provisioning profiles and macOS temporary Keychains before packaging:

```yaml
- name: Prepare Android signing
  uses: fastforgedev/actions/signing@main
  with:
    platform: android
    keystore-base64: ${{ secrets.ANDROID_KEYSTORE_BASE64 }}
    store-password: ${{ secrets.ANDROID_STORE_PASSWORD }}
    key-alias: ${{ secrets.ANDROID_KEY_ALIAS }}
    key-password: ${{ secrets.ANDROID_KEY_PASSWORD }}
```

For Apple targets, pass `platform: ios` (or `macos` / `apple`) with `certificate-base64`, `certificate-password`, `keychain-name`, `keychain-password`, and `provisioning-profile-base64` (or `provisioning-profile-path`). Set `action: clean` in a cleanup step (`if: always()`) to wipe generated signing files or delete the temporary macOS keychain.

## `fastforgedev/actions/store-release` Action

Declaratively upload and release artifacts to TestFlight, App Store Connect, Google Play, Huawei AppGallery, or Microsoft Store:

```yaml
- name: Distribute to TestFlight
  uses: fastforgedev/actions/store-release@main
  env:
    APPSTORE_KEY_ID: ${{ secrets.APPSTORE_KEY_ID }}
    APPSTORE_ISSUER_ID: ${{ secrets.APPSTORE_ISSUER_ID }}
    APPSTORE_PRIVATE_KEY: ${{ secrets.APPSTORE_PRIVATE_KEY }}
  with:
    store: testflight
    app: com.example.app
    path: dist/app.ipa
    groups: Internal, External QA
    changelog: Weekly beta build
```

Supported `store` values: `testflight`, `appstore` (requires `version`, optional `path`/`build`/`wait`), `googleplay` (supports `path` for AAB upload or `track` + `version-code` + `edit-id` for track updates), `appgallery`, and `msstore`.

Simulate an event or change the working directory:

```bash
fastforge workflow run \
  --file .fastforge/workflows/release.yml \
  --event push \
  --workspace /path/to/project
```

## `fastforgedev/actions/package` Action

Required inputs:

| Input      | Description     |
| ---------- | --------------- |
| `platform` | Target platform |
| `target`   | Package format  |

Optional inputs:

| Input           | Description                             |
| --------------- | --------------------------------------- |
| `output`        | Output directory; defaults to `dist/`   |
| `artifact-name` | Artifact name template                  |
| `skip-clean`    | Skip cleaning when the string is `true` |
| `channel`       | Channel name used in the artifact name  |
| `build-target`  | Flutter Builder entry point             |
| `build-args`    | JSON object string                      |
| `hook-pre`      | Shell command to run before packaging   |
| `hook-post`     | Shell command to run after packaging    |
| `notarize`      | Notarize macOS DMG, PKG, and ZIP when the string is `true` |

`input-dir` selects a prebuilt Windows or Linux application directory. Also set `app-name`, `app-binary` (omit the Windows `.exe` suffix), and `app-version` when using this input. In this mode, the action uses the directory directly and accepts `channel` for artifact naming.

`skip-clean` applies to Flutter builds. Flutter builds and prebuilt directories support `channel`. The action takes the output directory from `output` and merges workflow, job and step variables with the process environment. Process variables take precedence.

The active builder determines the fields accepted by `build-args`. See [Gradle Builder](builders/gradle.md), [Xcode Builder](builders/xcode.md), [.NET Builder](builders/dotnet.md), and [Flutter Builder](builders/flutter.md).

Example:

```yaml
- name: Package
  uses: fastforgedev/actions/package
  with:
    platform: android
    target: aab
    output: artifacts/
    artifact-name: "my-app-{{build_name}}.{{ext}}"
    build-args: '{"flavor":"production","module":"app"}'
    hook-post: ./scripts/verify-artifact.sh
```

Action outputs:

- `artifact-count`
- `artifact-paths` (comma-separated)

## `fastforgedev/actions/publish` Action

Required inputs:

| Input    | Description                  |
| -------- | ---------------------------- |
| `path`   | File or directory to publish |
| `target` | Publishing target            |

Publishing parameters can be grouped in a JSON object whose values are all strings (numbers and booleans must be quoted, e.g. `"draft":"true"`):

```yaml
- name: Publish
  uses: fastforgedev/actions/publish
  with:
    path: dist/app.zip
    target: github
    publish-args: '{"repo":"owner/repository","release-tag":"v1.0.0"}'
```

If `publish-args` is omitted, every other `with` field except `path` and `target` becomes a publishing parameter:

```yaml
- name: Publish
  uses: fastforgedev/actions/publish
  with:
    path: dist/app.zip
    target: github
    repo: owner/repository
    release-tag: v1.0.0
```

The action outputs `message`.

## `fastforgedev/actions/upload-artifact` and `download-artifact`

For S3-backed artifact transfer across jobs or workflows, `fastforgedev/actions/upload-artifact` and `fastforgedev/actions/download-artifact` provide drop-in composite action replacements for `actions/upload-artifact@v4` and `actions/download-artifact@v4` backed by `fastforge artifact`. See [Artifacts](artifacts.md) for inputs, outputs, S3 environment variables, and workflow examples.

## Supported Syntax

The engine follows GitHub Actions syntax. Besides the five Fastforge actions (`fastforgedev/actions/setup`, `fastforgedev/actions/signing`, `fastforgedev/actions/package`, `fastforgedev/actions/publish`, `fastforgedev/actions/store-release`) — which match both bare names and `@ref` forms such as `fastforgedev/actions/package@main` so the same workflow runs locally and on GitHub Actions — it supports:

- `run` steps (with `shell`, `working-directory`, `env`), plus `if`, `continue-on-error`, and `timeout-minutes` on steps
- job `needs`, `if`, `outputs`, and `strategy.matrix`; `${{ }}` expressions over `inputs`, `env`, `secrets` (injected via `--secret-file` / `--secret`), `steps`, `needs`, `matrix`, `strategy`, `job`, `runner`, and `github` (`vars` evaluates to empty strings)
- `uses:` resolves, in order, to a built-in action (`fastforgedev/actions/setup`, `fastforgedev/actions/signing`, `fastforgedev/actions/package`, `fastforgedev/actions/publish`, `fastforgedev/actions/store-release`, `actions/checkout`, `actions/cache`, `actions/upload-artifact`, `actions/download-artifact`), a local `./path` action with an `action.yml`, a `docker://image`, or a remote `owner/repo@ref` action. Remote actions are fetched over the network and cached in `~/.minact/actions`.

Jobs run on this machine. `runs-on` does not select a runner: a label that doesn't match this machine only prints a warning. A job with `container:` runs its steps in that Docker image, and `services:` are not started. The engine keeps its scratch files in `.minact/_work/` under the workspace.

A build system Fastforge does not integrate can run as a `run` step, with its artifact path passed to a `fastforgedev/actions/publish` step.

## Execution Result

The workflow engine creates execution layers from dependencies and reports job, step, command, and action status as it proceeds. Any failure makes the final result fail with a nonzero exit status, so workflows can be used directly from local scripts or CI.

## Notes

- `build-args` and `publish-args` must be valid JSON, not YAML objects.
- The built-in package action has the same current packaging coverage as the CLI.
- `fastforgedev/actions/publish`, `fastforgedev/actions/signing`, and `fastforgedev/actions/store-release` merge workflow, job, and step `env:` underneath the process environment (process variables take precedence), and secret values injected via `--secret-file` / `--secret` are automatically masked as `***` in logs.
- When multiple workflows exist, use `--file` explicitly to avoid ambiguity.
