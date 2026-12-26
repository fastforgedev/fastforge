# 远程构建机管理

[English](../en/hosts.md) | 简体中文

Fastforge 支持在 `~/.fastforge/hosts.yaml`（或项目级 `.fastforge/hosts.yaml`）中统一注册远程 SSH 构建机、Docker/Podman 容器与本地构建节点，并从单台开发机一键检查连通性与工具链就绪状态。

## 配置文件

`fastforge host` 默认读写 `~/.fastforge/hosts.yaml`（可通过 `--config <PATH>` 或 `FASTFORGE_HOSTS_FILE` 覆盖）。在 Unix 系统上，配置文件以 `0600` 权限写入。

配置格式与 `minact` 的 runner 定义（`local`、`docker`、`ssh`）保持一致，便于直接桥接到多平台工作流（`runs-on`）与远程打包：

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
    description: 办公室 Mac mini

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

## 管理构建主机

```bash
# 注册 SSH 构建主机（macOS、Linux 或 Windows）
fastforge host add mac-mini \
  --ssh builder@192.168.1.20 \
  --identity-file ~/.ssh/id_ed25519 \
  --platform macos \
  --label macos-latest,macos-arm64 \
  --check

# 注册 Windows SSH 构建主机
fastforge host add win-box \
  --ssh ci@win-builder.local \
  --remote-workspace C:/fastforge/work \
  --platform windows \
  --label windows-latest

# 注册 Docker/Podman 容器构建主机
fastforge host add linux-ci \
  --docker ubuntu:24.04 \
  --platform linux \
  --label ubuntu-latest \
  --run-arg=--platform --run-arg=linux/amd64

# 列出、查看与删除主机
fastforge host list
fastforge host list --platform macos --json
fastforge host show mac-mini
fastforge host remove linux-ci
```

## 连通性与工具链体检

`fastforge host check`（别名：`doctor`、`test`、`ping`）会以非交互批处理模式（`BatchMode=yes`）探测主机连通性与延迟，自动识别操作系统、架构与可用磁盘空间，检查工作区同步工具（`rsync` / `tar`）以及常见构建工具链（`fastforge`、`flutter`、`cargo`、`go`、`dotnet`、`xcodebuild`、`codesign`、`signtool`、`dpkg-deb`、`rpmbuild`、`docker`、`git`、`java`、`node`）：

```bash
# 检查指定主机（支持主机名或 runner 标签）
fastforge host check mac-mini

# 检查所有已注册主机并输出 JSON 供 CI 消费
fastforge host check --json

# 对本地已拉取的 Docker 镜像启动临时容器进一步检测工具链
fastforge host check linux-ci --inspect-container
```

当任意被检查主机不可达时，命令返回非零退出码。

## 远程执行一次性命令

可在已注册的构建机上直接执行诊断或维护命令：

```bash
fastforge host exec mac-mini -- fastforge doctor --targets dmg,ipa
fastforge host exec linux-ci -- uname -a
```
