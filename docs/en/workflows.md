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

Pass `workflow_dispatch` inputs:

```bash
fastforge workflow run \
  --file .fastforge/workflows/release.yml \
  --input flavor=staging \
  --input channel=beta
```

Simulate an event, change the working directory, or override runner routing:

```bash
fastforge workflow run \
  --file .fastforge/workflows/release.yml \
  --event push \
  --workspace /path/to/project \
  --runner windows-latest=win-box \
  --job build-windows
```

## Remote Runners (`runs-on`)

`fastforge workflow run` bridges `runs-on` labels into `minact`'s local, Docker/Podman, and SSH executors so a single multi-platform release workflow can build macOS, Linux, and Windows targets from one workstation.

Runner mappings are merged in this order (later sources override earlier ones):

1. `~/.fastforge/hosts.yaml` and project-local `.fastforge/hosts.yaml` (registered via [`fastforge host add`](hosts.md); matched by host name, explicit `labels`, or non-local `platform` default such as `windows-latest` / `ubuntu-latest` / `macos-latest`)
2. `.minact/config.yml` (backward-compatible runner definitions)
3. `.fastforge/config.yaml` (`runners:` section, supporting both host-name references and inline `type: local | docker | ssh` specs)
4. CLI `--runner <LABEL=HOST>` flags (e.g. `--runner windows-latest=win-box` or `--runner ubuntu-latest=local`)

Example `.fastforge/config.yaml`:

```yaml
runners:
  macos-latest:
    type: local
  ubuntu-latest:
    type: docker
    image: ubuntu:24.04
  windows-latest: win-box # references a host in ~/.fastforge/hosts.yaml
```

During execution:

- Each job prints the resolved target (`[local]`, `[docker:<image>]`, or `[ssh:<host>]`) both when the job starts and in the final summary.
- SSH jobs automatically sync the workspace (excluding `.git`, `target`, `build`, and `.minact/_work` by default) and pull built files under `dist/` back to the local host.
- `fastforgedev/actions/package` automatically delegates `fastforge package` onto the remote SSH/Docker runner when a job is non-local, syncs produced artifacts back into the workspace, and exposes them to `actions/upload-artifact` and downstream jobs (`actions/download-artifact`).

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

The engine follows GitHub Actions syntax. Besides the three Fastforge actions (`fastforgedev/actions/setup`, `fastforgedev/actions/package`, `fastforgedev/actions/publish`) — which match both bare names and `@ref` forms such as `fastforgedev/actions/package@main` so the same workflow runs locally and on GitHub Actions — it supports:

- `run` steps (with `shell`, `working-directory`, `env`), plus `if`, `continue-on-error`, and `timeout-minutes` on steps
- job `needs`, `if`, `outputs`, and `strategy.matrix`; `${{ }}` expressions over `inputs`, `env`, `steps`, `needs`, `matrix`, `strategy`, `job`, `runner`, and `github` (`secrets` and `vars` always evaluate to empty strings)
- `uses:` resolves, in order, to a built-in action (`fastforgedev/actions/setup`, `fastforgedev/actions/package`, `fastforgedev/actions/publish`, `actions/checkout`, `actions/cache`, `actions/upload-artifact`, `actions/download-artifact`), a local `./path` action with an `action.yml`, a `docker://image`, or a remote `owner/repo@ref` action. Remote actions are fetched over the network and cached in `~/.minact/actions`.

Jobs route to the runner matched by `runs-on` (from `~/.fastforge/hosts.yaml`, `.fastforge/config.yaml`, `.minact/config.yml`, or `--runner`); labels without a configured runner fall back to this machine with a warning. A job with `container:` runs its steps in that Docker image, and `services:` are not started. The engine keeps its scratch files in `.minact/_work/` under the workspace.

A build system Fastforge does not integrate can run as a `run` step, with its artifact path passed to a `fastforgedev/actions/publish` step.

## Execution Result

The workflow engine creates execution layers from dependencies and reports job, step, command, and action status as it proceeds. Any failure makes the final result fail with a nonzero exit status, so workflows can be used directly from local scripts or CI.

## Notes

- `build-args` and `publish-args` must be valid JSON, not YAML objects.
- The built-in package action has the same current packaging coverage as the CLI.
- Pass publishing credentials through environment variables on the running process. `fastforgedev/actions/publish` reads only the process environment, not `env:` from the workflow, and `with` values are printed in the run log.
- When multiple workflows exist, use `--file` explicitly to avoid ambiguity.
