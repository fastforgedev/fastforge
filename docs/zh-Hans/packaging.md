# 打包

[English](../en/packaging.md) | 简体中文

`fastforge package` 负责准备项目、执行构建并把产物整理为可分发格式。

```bash
fastforge package --targets apk,aab
fastforge package --platform macos --targets dmg,zip
```

`--targets`（别名 `--target`）接受一个或多个以逗号分隔的格式。`--platform` 可省略：只属于单一平台的格式可以直接确定平台（`apk` → `android`、`dmg` → `macos`），多个 target 取它们共同的平台，有歧义的格式（`zip`、`tar.gz`、`direct`、`custom`）则根据项目的平台目录和当前宿主判断。各平台的格式和环境要求见[打包器总览](packagers/README.md)。

`tar.gz` 支持 Linux、macOS、Windows 和 Web，不需要安装外部压缩工具。归档结构与用法见 [tar.gz](packagers/tar-gz.md)。

## 打包流程

一次打包包含以下阶段：

1. 根据项目文件识别构建系统。
2. 调用对应平台工具完成构建。
3. 运行 pre-package hook。
4. 生成最终分发产物。
5. 运行 post-package hook。

## 路由与支持范围

路由取决于项目根目录是否存在 `pubspec.yaml` 以及目标平台：

| 构建系统        | 适用项目          | 平台        | 格式                                                          |
| --------------- | ----------------- | ----------- | ------------------------------------------------------------- |
| Gradle          | 原生 Android      | Android     | `apk`、`aab`                                                  |
| Xcode           | 原生 iOS          | iOS         | `ipa`                                                         |
| Xcode           | 原生 macOS        | macOS       | `dmg`、`pkg`、`zip`、`tar.gz`、`custom`                                 |
| .NET            | 原生 Windows      | Windows     | `exe`、`msix`、`zip`、`tar.gz`、`direct`、`custom`                      |
| Cargo           | 原生 Rust（`Cargo.toml`） | macOS  | `dmg`、`pkg`、`zip`、`tar.gz`、`custom`                                 |
| Cargo           | 原生 Rust（`Cargo.toml`） | Windows | `exe`、`msix`、`zip`、`tar.gz`、`direct`、`custom`                      |
| Cargo           | 原生 Rust（`Cargo.toml`） | Linux  | `appimage`、`deb`、`rpm`、`pacman`、`flatpak`、`nix`、`zip`、`tar.gz`、`direct`、`custom` |
| Go              | 原生 Go（`go.mod`）       | macOS  | `dmg`、`pkg`、`zip`、`tar.gz`、`custom`                                 |
| Go              | 原生 Go（`go.mod`）       | Windows | `exe`、`msix`、`zip`、`tar.gz`、`direct`、`custom`                      |
| Go              | 原生 Go（`go.mod`）       | Linux  | `appimage`、`deb`、`rpm`、`pacman`、`flatpak`、`nix`、`zip`、`tar.gz`、`direct`、`custom` |
| Flutter Builder | 含 `pubspec.yaml` | Android     | `apk`、`aab`、`custom`                                        |
| Flutter Builder | 含 `pubspec.yaml` | iOS         | `ipa`、`custom`                                               |
| Flutter Builder | 含 `pubspec.yaml` | macOS       | `dmg`、`pkg`、`zip`、`tar.gz`、`custom`                                 |
| Flutter Builder | 含 `pubspec.yaml` | Windows     | `exe`、`msix`、`zip`、`tar.gz`、`direct`、`custom`                      |
| Flutter Builder | 含 `pubspec.yaml` | Linux       | `appimage`、`deb`、`rpm`、`pacman`、`flatpak`、`nix`、`zip`、`tar.gz`、`direct`、`custom` |
| Flutter Builder | 含 `pubspec.yaml` | Web         | `zip`、`tar.gz`、`direct`、`custom`                                     |
| Flutter Builder | 含 `pubspec.yaml` | OpenHarmony | `hap`、`app`、`custom`                                        |

原生项目的自动构建路由覆盖 `android`、`ios`、`macos`、`windows` 以及 `linux`（Cargo/Go 桌面项目 / CrossXcodeBuild）。CLI 和 `fastforgedev/actions/package` action 也可以直接打包已构建的 Windows 或 Linux 应用目录。

在 Flutter 项目中，不支持的平台/格式组合会在构建前被拒绝；每次调用最多执行一次 `flutter clean`；除 Android 外，所有平台只构建一次并在多个 target 间复用构建结果。

> [!IMPORTANT]
> 宿主限制：iOS 和 macOS 只能在 macOS 上构建，Windows 只能在 Windows 上构建，Linux 只能在 Linux 上构建。在 Flutter 项目中，如果某个 target 的构建器无法在当前宿主运行，该 target 会**输出警告并被跳过，命令仍以状态码 0 退出**。请检查输出，不要只依赖退出码。

原生项目的行为有所不同：每个 target 单独构建，不执行 `flutter clean`，产物名不使用 channel 和 flavor，原生 macOS Xcode 会在 Xcode 构建完成后才校验格式。相关限制见 [Gradle Builder](builders/gradle.md)、[Xcode Builder](builders/xcode.md)、[.NET Builder](builders/dotnet.md)、[Cargo Builder](builders/cargo.md) 和 [Go Builder](builders/go.md)。

需要单独检查 Flutter Builder 的结果时，运行 `fastforge build`，详见[构建](building.md)。

## 远程主机打包（`--host`）

如需在当前开发机上直接驱动其他操作系统的机器构建并拉回产物（例如在 macOS 上构建 Windows 安装包或 Linux DEB），可通过 `--host` 指定由 [`fastforge host add`](hosts.md) 注册的主机名、runner 标签，或直接传入 `ssh://user@host[:port]` / `docker://<image>`：

```bash
# 在已注册的 Windows SSH 主机上打包 EXE 并拉回 dist/
fastforge package --targets exe --host win-box

# 在 Docker 镜像中打包 Linux DEB
fastforge package --targets deb --host docker://ubuntu:24.04

# 临时指定 SSH 地址，无需预先注册到 ~/.fastforge/hosts.yaml
fastforge package --platform windows --targets exe --host ci@192.168.1.30
```

Fastforge 会自动同步工作区代码（默认排除 `.git`、`target` 与 `build`，保留 `--output`），实时流式输出远程构建日志，并在完成后将产物拉回本地 `--output` 目录。`fastforge build --host <HOST>` 同样支持远程构建并同步回 `build/` 产物。

## 打包已构建的桌面应用

用项目的原生工具链构建应用，将可执行文件、运行库和资源放在同一目录。在项目根目录运行：

```sh
fastforge package --platform linux --targets deb --input-dir build/release \
  --app-name my-app --app-binary MyApp --app-version 1.2.3+4
```

使用 `--platform windows --targets exe` 生成 Inno Setup 安装包，输入目录中应有 `MyApp.exe`。Fastforge 会读取项目的打包配置。请在满足格式工具要求的打包主机上运行，输出目录应在输入目录之外。

## 打包参数

| 参数                                  | 说明                                                   |
| ------------------------------------- | ------------------------------------------------------ |
| `--channel <CHANNEL>`                 | 渠道名；在默认产物名中替代 flavor 段                   |
| `--artifact-name <TEMPLATE>`          | Mustache 产物名模板（见下文）                          |
| `--output <DIR>`                      | 输出目录（见下文）                                     |
| `--skip-clean`                        | 构建前跳过 `flutter clean`                             |
| `--skip-build`                        | 打包已有的构建输出（见[下文](#打包已有的构建输出)）    |
| `--build-target <PATH>`               | 自定义 Flutter 入口                                    |
| `--build-flavor <FLAVOR>`             | flavor（原生 Gradle 项目同样使用）                     |
| `--build-target-platform <PLATFORM>`  | 目标架构                                               |
| `--build-export-options-plist <PATH>` | iOS 导出配置                                           |
| `--build-dart-define <KEY=VALUE>`     | 编译变量；可重复                                       |
| `--flutter-build-args <ARG,...>`      | 其他构建参数，`flag` 或 `key=value`，以逗号分隔        |
| `--hook-pre` / `--hook-post`          | 打包器执行前 / 后运行的 shell 命令                     |
| `--notarize`                          | 公证 macOS DMG、PKG 和 ZIP，见 [macOS](packagers/macos.md#公证) |
| `--host <HOST>`                       | 在远程构建机上透明打包并拉回产物（支持 `hosts.yaml` 主机名/标签、`ssh://user@host[:port]`、`docker://<image>` 或 `local`） |
| `--hosts <PATH>`                      | 指定解析 `--host` 所用的自定义 `hosts.yaml` 路径       |

没有专用参数的选项，例如 `profile`、`obfuscate`、`split-debug-info=<dir>` 或 `export-method=app-store`，可以通过 `--flutter-build-args` 传入。

### 输出位置与产物名

产物写入 `<output>/<version>/<产物名>`，例如 `dist/1.2.3+4/my_app-1.2.3+4-macos.dmg`。在 Flutter 项目中，`<version>` 以及产物名和打包变量中的版本取自 `pubspec.yaml`，构建参数 `build-name` 和 `build-number` 会替换对应部分，因此 `--flutter-build-args build-name=2.0.0,build-number=42` 无需修改 `pubspec.yaml` 即可打包 `2.0.0+42`。`<output>` 优先取 `--output` 参数，其次取 `distribute_options.yaml` 的 `output`，两者都没有时为 `dist/` —— 因此工作流无需 `distribute_options.yaml` 也能指定输出目录。

默认产物名模板为：

```text
{{name}}{{#flavor}}-{{flavor}}{{/flavor}}-{{build_name}}{{#has_build_number}}+{{build_number}}{{/has_build_number}}{{#is_profile}}-{{build_mode}}{{/is_profile}}-{{platform}}{{#is_installer}}-setup{{/is_installer}}{{#ext}}.{{ext}}{{/ext}}
```

设置 channel 后，`{{channel}}` 会替代 flavor 段。`ext` 为格式名，但 AppImage 为 `AppImage`、Pacman 为 `pkg.tar.zst`、`custom` 为 `output_extension`；`direct` 没有扩展名，产物是一个目录。`--artifact-name` 可用的变量有 `name`、`version`、`build_name`、`build_number`、`build_mode`、`platform`、`flavor`、`channel`、`ext`，以及布尔值 `is_installer`（仅 `exe`）、`is_profile` 和 `has_build_number`。

### 格式配置

大多数打包器会读取可选的 `<platform>/packaging/<format>/make_config.yaml`，例如 `macos/packaging/dmg/make_config.yaml` 或 `linux/packaging/deb/make_config.yaml`。文件不存在时使用默认值；文件无法解析时打包失败。只有 `custom` 格式必须提供配置文件。原生 macOS Xcode 项目改为从 `.xcodeproj` 旁边的 `packaging/<format>/` 读取同样的文件，见 [Xcode Builder](builders/xcode.md#打包配置目录)。

Linux 的 AppImage、DEB、RPM 和 Pacman 打包器还接受放在 `.fastforge/packaging/linux/` 中的各格式原始文件，例如 Debian 的 `control` 文件或 RPM spec，并用下文的打包变量渲染。原始文件优先于 `make_config.yaml`，详见 [Linux](packagers/linux.md#配置)。Windows EXE 和 MSIX 在 `.fastforge/packaging/windows/` 中采用同样的原生文件模型，支持 Inno Setup 脚本、MSIX 清单和共享文件覆盖层，参见 [Windows](packagers/windows.md#配置)。

### 打包变量

Fastforge 在原始打包文件中以 `${NAME}` 的形式提供以下变量，同时把它们设置到打包工具、`custom` 脚本和生命周期钩子的环境中；值为空的变量不会设置到环境中。

| 变量                                                      | 值                                                                                     |
| --------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| `APP_NAME`、`APP_BINARY_NAME`                             | `pubspec.yaml` 中的名称和可执行文件名；Cargo 项目取包名与二进制目标名；原生 Windows .NET 项目取项目文件名和 `<AssemblyName>` |
| `APP_VERSION`、`BUILD_NAME`、`BUILD_NUMBER`               | `1.2.3+4`、`1.2.3`、`4`；没有构建号时 `BUILD_NUMBER` 为空                               |
| `APP_DISPLAY_NAME`                                        | `project.display_name`，其次 Linux `make_config.yaml` 的 `display_name`，最后为 `APP_NAME` |
| `APP_DESCRIPTION`、`APP_HOMEPAGE`                         | `project.description` / `project.homepage`，其次取自 `pubspec.yaml` 或 `Cargo.toml`     |
| `APP_ID`                                                  | `project.app_id`；Linux 其次取 `linux/CMakeLists.txt` 的 `APPLICATION_ID`，最后为可执行文件名；Windows EXE/MSIX 使用最终安装器或清单标识 |
| `APP_LICENSE`、`APP_MAINTAINER`                           | `project.license`（SPDX 表达式）和 `project.maintainer`（`姓名 <邮箱>`），其次回退到 `Cargo.toml` 的 `license` 与首个 `authors` |
| `BUILD_MODE`、`FLAVOR`、`CHANNEL`、`PLATFORM`、`PACKAGE_FORMAT` | 构建与打包选项                                                                    |
| `BUILD_OUTPUT_DIRECTORY`、`OUTPUT_DIRECTORY`              | 构建输出目录和产物输出目录的绝对路径                                                   |
| `PACKAGE_NAME`、`PACKAGE_VERSION`                         | Linux 的 `make_config.yaml` 的 `package_name`，其次 `project.package_name`，最后为格式默认值；版本采用该格式语法，Windows EXE 使用构建名称，MSIX 使用四段版本号 |
| `PACKAGE_ARCH`、`ARCH`                                    | 该格式的架构名（DEB 为 `amd64`，Windows 为 `x64`/`arm64`，取自可执行文件的机器类型）以及 `x86_64` 或 `aarch64`                    |
| `INSTALL_DIR`                                             | DEB、RPM 和 Pacman 为 `project.install_dir`（支持打包变量渲染）或默认 `/opt/<binary>`；Windows EXE 为 Inno 安装目录 |
| `RPM_RELEASE`、`RPM_FILE_LIST`、`RPM_PRIVATE_LIBS`        | 仅 RPM。构建号的第一段（没有构建号时为 `1`）、`%files -f` 清单的路径，以及用于 `%__requires_exclude` 的 bundle 库清单 |
| `PACKAGING_DIRECTORY`、`OUTPUT_ARTIFACT_PATH`             | Linux/Windows 原生包的暂存根目录（AppImage 为 AppDir）和产物路径           |

Windows EXE/MSIX 还提供 `EXECUTABLE_NAME`。EXE 增加 `OUTPUT_BASE_FILENAME`；MSIX 从环境或旧配置解析 `MSIX_PUBLISHER`，默认为 `CN=Publisher`。Windows 的旧字段覆盖生成元数据的 `project:` 默认值，详见 [Windows](packagers/windows.md#配置)。

项目元数据和自定义变量来自 `.fastforge/config.yaml`。`env:` 中整个值写成 `${NAME}` 时，从环境变量读取。`env:` 中的键不能与内置变量重名。

```yaml
project:
  display_name: Hello World
  description: A short description
  homepage: https://example.com
  app_id: com.example.hello
  package_name: hello
  install_dir: /opt/apps/${PACKAGE_NAME}
  icon: assets/logo.png
  license: MIT
  maintainer: Jane Doe <jane@example.com>
env:
  SUPPORT_EMAIL: team@example.com
  SIGNING_KEY_ID: ${SIGNING_KEY_ID}
```

## 打包已有的构建输出

`--skip-build` 直接打包之前构建的输出，不再运行 `flutter clean` 和 `flutter build`。适用于由其他工具构建到 Flutter 输出目录的应用（例如 [Shorebird](https://shorebird.dev)），或用同一次构建以不同渠道打包多次：

```bash
shorebird release windows
fastforge package --platform windows --targets exe --skip-build
```

请传入与构建时相同的参数，例如 `--build-flavor`、`--build-target-platform`、`profile` 以及 `build-name`/`build-number`，这样 Fastforge 才能找到输出并以相同方式命名产物。输出不存在时打包失败。仅支持 Flutter 项目。

## 自定义格式

`custom` target 运行你自己的脚本来生成产物，必须提供 `<platform>/packaging/custom/make_config.yaml`：

```yaml
script: ./scripts/package.sh # 必填
# 省略或留空时生成目录产物，而不是文件。
output_extension: tar.gz
```

```bash
fastforge package --platform linux --targets custom
```

脚本通过 `sh -c`（Windows 上为 `cmd /c`）执行，并获得适用于所有格式的[打包变量](#打包变量)（包括 `.fastforge/config.yaml` 中的 `env:`）以及 `OUTPUT_ARTIFACT_PATH`。`BUILD_NUMBER`、`FLAVOR` 和 `CHANNEL` 仅在存在时设置。脚本必须在 `OUTPUT_ARTIFACT_PATH` 生成产物；退出码非零或产物不存在时打包失败。原生 iOS 和 Android 项目不支持 `custom`。

## 生命周期钩子

```bash
fastforge package --targets zip \
  --hook-pre './scripts/before-package.sh' \
  --hook-post './scripts/after-package.sh'
```

钩子在所有宿主上都以 `sh -c <command>` 执行，因此 Windows 上需要 `PATH` 中有 `sh`。除环境变量和 `distribute_options.yaml` 中的变量外，Fastforge 还会提供：

- `PLATFORM`
- `PACKAGE_FORMAT`
- `BUILD_MODE`
- `OUTPUT_DIRECTORY`
- `BUILD_OUTPUT_DIRECTORY`
- `BUILD_OUTPUT_FILES`（以 `:` 分隔；Windows、Linux、Web 等目录型构建为空）

钩子还会获得适用于所有格式的[打包变量](#打包变量)，例如 `APP_VERSION`、`APP_DISPLAY_NAME`、`CHANNEL`、`FLAVOR` 以及 `.fastforge/config.yaml` 中的 `env:`；只有配置了钩子时才会读取 `.fastforge/config.yaml`。钩子不会获得产物路径。任意钩子返回非零退出码时，打包立即失败。

## 自动化

需要组合多个打包目标、发布或其他命令时，使用[本地工作流](workflows.md)。`fastforgedev/actions/package` action 要求提供 `platform` 和单个 `target`，并接受 `output`（默认 `dist/`）、`artifact-name`、`channel`、`skip-clean`、`build-target`、`hook-pre`、`hook-post`、`notarize` 和 `build-args`（JSON object 字符串，承载其他所有构建参数，如 `{"flavor":"dev","dart-define":{"APP_ENV":"dev"}}`）。

产物模板会拒绝未知变量、未闭合或不匹配的区块、partial 及分隔符修改；已知可选变量（`flavor`、`channel`、`build_number`、`ext`）允许缺失。仍支持注释、嵌套／反向区块和不转义变量。打包 JSON 使用统一的公共字段，反映最终公共配置。
