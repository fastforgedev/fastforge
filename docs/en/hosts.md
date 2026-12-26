# Remote Build Hosts

English | [简体中文](../zh-Hans/hosts.md)

Fastforge lets you register remote SSH build machines, Docker/Podman containers, and local runners in `~/.fastforge/hosts.yaml` (or a project-local `.fastforge/hosts.yaml`) and check their connectivity and toolchain readiness from one workstation.

## Configuration File

By default, `fastforge host` reads and writes `~/.fastforge/hosts.yaml` (override with `--config <PATH>` or `FASTFORGE_HOSTS_FILE`). On Unix, the file is saved with `0600` permissions.

The YAML schema matches `minact`'s runner configuration (`local`, `docker`, `ssh`) so registered hosts can be bridged directly into multi-platform workflows (`runs-on`) and remote packaging:

```yaml
hosts:
  mac-mini:
    type: ssh
    host: 192.168.1.20
    user: builder
    port: 22
    identity-file: ~/.ssh/id_ed25519
    remote-workspace: ~/fastforge-workspace
    sync: true
    exclude:
      - .git
      - target
      - build
      - dist
    platform: macos
    labels:
      - macos-latest
      - macos-arm64
    description: Office Mac mini

  win-box:
    type: ssh
    host: win-builder.local
    user: ci
    remote-workspace: C:/fastforge/work
    platform: windows
    labels:
      - windows-latest

  linux-ci:
    type: docker
    image: ubuntu:24.04
    binary: docker
    run-args:
      - --platform
      - linux/amd64
    platform: linux
    labels:
      - ubuntu-latest
```

## Managing Hosts

```bash
# Register an SSH build host (macOS, Linux, or Windows)
fastforge host add mac-mini \
  --ssh builder@192.168.1.20 \
  --identity-file ~/.ssh/id_ed25519 \
  --platform macos \
  --label macos-latest,macos-arm64 \
  --check

# Register a Windows SSH build host
fastforge host add win-box \
  --ssh ci@win-builder.local \
  --remote-workspace C:/fastforge/work \
  --platform windows \
  --label windows-latest

# Register a Docker/Podman container build host
fastforge host add linux-ci \
  --docker ubuntu:24.04 \
  --platform linux \
  --label ubuntu-latest \
  --run-arg=--platform --run-arg=linux/amd64

# List, inspect, and remove hosts
fastforge host list
fastforge host list --platform macos --json
fastforge host show mac-mini
fastforge host remove linux-ci
```

## Health & Toolchain Check

`fastforge host check` (aliases: `doctor`, `test`, `ping`) probes connectivity in non-interactive batch mode (`BatchMode=yes`), measures round-trip latency, detects OS/architecture/free disk space, verifies workspace sync availability (`rsync` / `tar`), and checks installed toolchains (`fastforge`, `flutter`, `cargo`, `go`, `dotnet`, `xcodebuild`, `codesign`, `signtool`, `dpkg-deb`, `rpmbuild`, `docker`, `git`, `java`, `node`):

```bash
# Check a single host (by name or runner label)
fastforge host check mac-mini

# Check all configured hosts and emit JSON for CI
fastforge host check --json

# Also inspect toolchains inside a locally pulled Docker image
fastforge host check linux-ci --inspect-container
```

The command exits with a non-zero status if any checked host is unreachable.

## Running One-Off Commands

Run a diagnostic or maintenance command directly on a registered host:

```bash
fastforge host exec mac-mini -- fastforge doctor --targets dmg,ipa
fastforge host exec linux-ci -- uname -a
```
