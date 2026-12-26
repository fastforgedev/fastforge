# 构建器

[English](../../en/builders/README.md) | 简体中文

构建器负责选择项目构建工具、执行构建命令并定位生成的产物。打包器只消费构建结果，两者的职责不同。

## 构建器

| 构建器               | 平台或目标                                            | 入口                                             | 文档                                      |
| -------------------- | ----------------------------------------------------- | ------------------------------------------------ | ----------------------------------------- |
| Gradle Android       | Android APK、AAB                                      | `package` 与 `fastforgedev/actions/package` action          | [Gradle](gradle.md)                       |
| Gradle Multiplatform | Android、桌面、iOS framework                          | 库 API（CLI 中请使用工作流 `run` 步骤）          | [Gradle](gradle.md#multiplatform-builder) |
| Xcode                | iOS IPA、macOS `.app`，以及基于 CrossXcodeBuild 的 Windows/Linux/Web/Android/HarmonyOS | `package` 与 `fastforgedev/actions/package` action | [Xcode](xcode.md) |
| .NET                 | Windows `dotnet publish` 目录                         | `package` 与 `fastforgedev/actions/package` action          | [.NET](dotnet.md)                         |
| Cargo                | macOS `.app`、Windows/Linux 暂存桌面目录              | `package` 与 `fastforgedev/actions/package` action          | [Cargo](cargo.md)                         |
| Go                   | macOS `.app`、Windows/Linux 暂存桌面目录              | `package` 与 `fastforgedev/actions/package` action          | [Go](go.md)                               |
| Electron             | macOS `.app`、Windows/Linux unpacked 桌面目录         | `package` 与 `fastforgedev/actions/package` action          | [Electron](electron.md)                   |
| CMake / Qt           | macOS `.app`、Windows/Linux 暂存桌面目录              | `package` 与 `fastforgedev/actions/package` action          | [CMake / Qt](cmake.md)                    |
| Python               | macOS `.app`、Windows/Linux 独立桌面目录              | `package` 与 `fastforgedev/actions/package` action          | [Python](python.md)                       |
| React Native         | Android APK/AAB、iOS IPA                              | `package` 与 `fastforgedev/actions/package` action          | [React Native](react-native.md)           |
| Flutter              | Android、iOS、macOS、Windows、Linux、Web、OpenHarmony | `build`、`package` 与 `fastforgedev/actions/package` action | [Flutter Builder](flutter.md)             |
| Custom               | 用户自定义命令和产物规则                              | 库 API（CLI 中请使用工作流 `run` 步骤）          | [Custom Builder](custom.md)               |

## 路由方式

`fastforge package` 和 `fastforgedev/actions/package` action 按项目类型与目标平台（通过 `--platform` 指定或根据 target 推断）选择构建器：

1. Flutter 项目（根目录含 `pubspec.yaml`）：选择 Flutter Builder。
2. Cargo 项目（根目录含 `Cargo.toml` 或传入 `manifest-path`，且未显式传入 Xcode / .NET 的 `project`/`workspace` 参数）面向 `macos`、`windows` 或 `linux`：选择 Cargo Builder。
3. Go 项目（根目录含 `go.mod` 或传入 `mod-file`，且未显式传入 Xcode / .NET 的 `project`/`workspace` 参数）面向 `macos`、`windows` 或 `linux`：选择 Go Builder。
4. Electron 项目（`package.json` 含 `electron` 依赖，且未显式传入 Xcode / .NET 的 `project`/`workspace` 参数）面向 `macos`、`windows` 或 `linux`：选择 Electron Builder。
5. CMake / Qt 项目（根目录含 `CMakeLists.txt` 或传入 `cmake-lists`/`source-dir`，且未显式传入 Xcode / .NET 的 `project`/`workspace` 参数）面向 `macos`、`windows` 或 `linux`：选择 CMake Builder。
6. Python 项目（根目录含 `pyproject.toml` 或 `setup.py`，或传入 `pyproject`/`entry`/`backend`，且未显式传入 Xcode / .NET 的 `project`/`workspace` 参数）面向 `macos`、`windows` 或 `linux`：选择 Python Builder。
7. React Native 项目（`package.json` 含 `react-native` 依赖）面向 `android` 或 `ios`：选择 React Native Builder。
8. 原生 `macos` 或 `ios` 项目：选择 Xcode Builder（Apple `xcodebuild`）。
9. 原生 Xcode 工程（含 `.xcodeproj` / `.xcworkspace` 或传入 Xcode 构建参数）面向 `windows`、`linux`、`web`、`android` 或 `ohos`：通过 CrossXcodeBuild（`crossswift/crossswift`）选择 Xcode Builder。
10. 原生 `android` 项目：选择 Gradle Builder。
11. 原生 `windows` 项目：选择 .NET Builder。
12. 其他不支持的平台与项目组合：直接报错提示。

`fastforge build` 不做路由，始终使用 Flutter Builder。

当前判断规则较简单。执行命令前应确认工作目录就是项目根目录，避免选择到错误的构建器。

## 如何选择入口

- Flutter 项目：使用 `fastforge package` 为任意平台生成可分发格式，或使用 `fastforge build` 生成原始产物。
- 原生 Android Gradle 项目：使用 `fastforge package` 或工作流 package action。
- 原生 iOS / macOS Xcode 项目：使用工作流 package action，以 `build-args` 提供工程参数。
- 原生 Windows .NET 项目：使用工作流 package action，或 `fastforge package` 配合 `--flutter-build-args project=...`，见 [.NET Builder](dotnet.md)。
- Rust / Cargo 桌面项目（Rune、GPUI、Iced、egui、Slint、Dioxus 等）：直接运行 `fastforge package --targets ...` 或使用工作流 package action，见 [Cargo Builder](cargo.md)。
- Go 桌面项目（Fyne、Gio、Wails、Ebitengine 等）：直接运行 `fastforge package --targets ...` 或使用工作流 package action，见 [Go Builder](go.md)。
- Electron 桌面项目：直接运行 `fastforge package --targets ...` 或使用工作流 package action，见 [Electron Builder](electron.md)。
- CMake / Qt 桌面项目：直接运行 `fastforge package --targets ...` 或使用工作流 package action，见 [CMake / Qt Builder](cmake.md)。
- Python 桌面项目（PyInstaller / Nuitka）：直接运行 `fastforge package --targets ...` 或使用工作流 package action，见 [Python Builder](python.md)。
- React Native 移动项目：直接运行 `fastforge package --targets apk,aab` 或 `--targets ipa`，或使用工作流 package action，见 [React Native Builder](react-native.md)。
- 其他构建系统：在本地工作流的 `run` 步骤中执行项目自身的构建命令，再将产物路径交给 `fastforge publish`。

构建命令和结果结构见[构建](../building.md)。
