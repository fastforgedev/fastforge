# 构建器

[English](../../en/builders/README.md) | 简体中文

构建器负责选择项目构建工具、执行构建命令并定位生成的产物。打包器只消费构建结果，两者的职责不同。

## 构建器

| 构建器               | 平台或目标                                            | 入口                                             | 文档                                      |
| -------------------- | ----------------------------------------------------- | ------------------------------------------------ | ----------------------------------------- |
| Gradle Android       | Android APK、AAB                                      | `package` 与 `fastforge/package` action          | [Gradle](gradle.md)                       |
| Gradle Multiplatform | Android、桌面、iOS framework                          | 库 API（CLI 中请使用工作流 `run` 步骤）          | [Gradle](gradle.md#multiplatform-builder) |
| Xcode                | iOS IPA、macOS `.app`，以及基于 CrossXcodeBuild 的 Windows/Linux/Web/Android/HarmonyOS | `package` 与 `fastforge/package` action | [Xcode](xcode.md) |
| .NET                 | Windows `dotnet publish` 目录                         | `package` 与 `fastforge/package` action          | [.NET](dotnet.md)                         |
| Flutter              | Android、iOS、macOS、Windows、Linux、Web、OpenHarmony | `build`、`package` 与 `fastforge/package` action | [Flutter Builder](flutter.md)             |
| Custom               | 用户自定义命令和产物规则                              | 库 API（CLI 中请使用工作流 `run` 步骤）          | [Custom Builder](custom.md)               |

## 路由方式

`fastforge package` 和 `fastforge/package` action 按项目根目录是否存在 `pubspec.yaml` 以及平台（通过 `--platform` 指定或根据 target 推断）选择构建路径：

1. 不存在 `pubspec.yaml` 且平台为 `macos` 或 `ios`：选择 Xcode Builder（Apple `xcodebuild`）。
2. 不存在 `pubspec.yaml` 且平台为 `windows`、`linux`、`web`、`android` 或 `ohos`，同时为 Xcode 工程（含 `.xcodeproj` / `.xcworkspace` 或传入 Xcode 构建参数）：通过 CrossXcodeBuild（`libnativeapi/crossswift`）选择 Xcode Builder。
3. 不存在 `pubspec.yaml` 且平台为 `android`：选择 Gradle Builder。
4. 不存在 `pubspec.yaml` 且平台为 `windows`：选择 .NET Builder。
5. 不存在 `pubspec.yaml` 且为其他平台：报错，这些平台需要 Flutter 或 Xcode 项目。
6. 存在 `pubspec.yaml`：选择 Flutter Builder。

`fastforge build` 不做路由，始终使用 Flutter Builder。

当前判断规则较简单。执行命令前应确认工作目录就是项目根目录，避免选择到错误的构建器。

## 如何选择入口

- Flutter 项目：使用 `fastforge package` 为任意平台生成可分发格式，或使用 `fastforge build` 生成原始产物。
- 原生 Android Gradle 项目：使用 `fastforge package` 或工作流 package action。
- 原生 iOS / macOS Xcode 项目：使用工作流 package action，以 `build-args` 提供工程参数。
- 原生 Windows .NET 项目：使用工作流 package action，或 `fastforge package` 配合 `--flutter-build-args project=...`，见 [.NET Builder](dotnet.md)。
- 其他构建系统：在本地工作流的 `run` 步骤中执行项目自身的构建命令，再将产物路径交给 `fastforge publish`。

构建命令和结果结构见[构建](../building.md)。
