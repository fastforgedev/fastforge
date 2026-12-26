# Gradle Builder

[English](../../en/builders/gradle.md) | 简体中文

Gradle Builder 用于原生 Android 项目的 APK 和 AAB 构建，同时也支持 Kotlin Multiplatform（KMP / Compose Multiplatform）项目的 Android、桌面端（macOS、Windows、Linux）与 iOS 构建。它优先使用项目根目录的 Gradle Wrapper（`./gradlew`，Windows 上为 `gradlew.bat`）；找不到 Wrapper 时使用 `PATH` 中的 `gradle`。

## 支持目标

| 类型                  | target                                                                      | 入口                                             |
| --------------------- | --------------------------------------------------------------------------- | ------------------------------------------------ |
| Android               | `apk`                                                                       | `package` 与 `fastforgedev/actions/package` action |
| Android               | `aab`                                                                       | `package` 与 `fastforgedev/actions/package` action |
| Multiplatform Android | `apk`、`aab`（库 API：`android-apk`、`android-aab`）                        | `package` 与 `fastforgedev/actions/package` action |
| Multiplatform Desktop | `dmg`、`pkg`、`exe`、`msix`、`deb`、`rpm`、`pacman`、`appimage`、`flatpak`、`nix`、`zip`、`tar.gz`、`direct`（库 API：`desktop`） | `package` 与 `fastforgedev/actions/package` action |
| Multiplatform iOS     | `ipa`、`custom`（库 API：`ios-framework`）                                  | `package` 与 `fastforgedev/actions/package` action |

## Android 构建

直接打包时，Fastforge 会自动执行 Gradle 构建：

```bash
fastforge package --targets apk
fastforge package --targets apk,aab --build-flavor dev
```

每个 target 单独执行一次 Gradle 构建。原生项目不会执行 `flutter clean`。

默认构建 Release 变体。Gradle 任务根据 target、flavor 和 module 生成：

| target | 无 flavor         | flavor 为 `dev`      |
| ------ | ----------------- | -------------------- |
| `apk`  | `assembleRelease` | `assembleDevRelease` |
| `aab`  | `bundleRelease`   | `bundleDevRelease`   |

指定 module 后，任务会增加 module 前缀，例如 `:androidApp:assembleDevRelease`。

## 构建参数

在 CLI 中，`--build-flavor` 用于设置 flavor，字符串参数可以通过 `--flutter-build-args` 传入（如 `module=app,profile`）。`gradle-property` 等 JSON object 参数需要使用 package action 的 `build-args`：

```yaml
- name: Package Android APK
  uses: fastforgedev/actions/package
  with:
    platform: android
    target: apk
    output: artifacts/
    build-args: '{"flavor":"dev","module":"app","gradle-property":{"versionCode":"42"}}'
```

构建器识别以下参数：

| 参数              | 说明                                                               |
| ----------------- | ------------------------------------------------------------------ |
| `flavor`          | Android product flavor                                             |
| `profile`         | 存在该键时使用 Profile，否则使用 Release                           |
| `module`          | Gradle module 名称（KMP 项目可自动探测，如 `composeApp` / `shared`） |
| `task`            | 自定义 Gradle 任务名（未以 `:` 开头时自动加上 `:<module>:` 前缀）  |
| `gradle-property` | 转换为 `-Pkey=value` 的 JSON object                                |
| `system-property` | 转换为 `-Dkey=value` 的 JSON object                                |
| `app-image-dir`   | KMP 桌面端：显式指定已构建的 Compose app-image 目录路径            |
| `skip-build`      | KMP 桌面端：跳过 Gradle 构建，直接打包已有 app-image               |
| `skip-framework`  | KMP iOS（`ipa`）：跳过 `assembleXCFramework`，直接执行 `xcodebuild` |

`build-args` 必须是 JSON object 字符串。

## 产物定位

| target | 默认查找位置                                                                     |
| ------ | -------------------------------------------------------------------------------- |
| APK    | `app/build/outputs/apk/<mode>/` 或 `app/build/outputs/apk/<flavor>/<mode>/`      |
| AAB    | `app/build/outputs/bundle/<mode>/` 或 `app/build/outputs/bundle/<flavor><Mode>/` |

构建命令成功但没有匹配到对应扩展名时，Fastforge 会把本次构建视为失败。

## 限制

- 产物查找路径固定为 `app/` module。`module` 指定其他 module 时，Gradle 任务可以执行，但找不到产物，构建会失败。
- 构建完成后，Fastforge 会从 `app/build.gradle.kts` 读取 `applicationId`、`versionName` 和 `versionCode` 用于产物名。只有 Groovy `app/build.gradle` 的项目会在这一步失败。
- 产物名不包含 channel 和 flavor。

## Multiplatform Builder

当 Gradle 项目在 `build.gradle[.kts]` 或 `gradle/libs.versions.toml` 中声明了 `kotlin("multiplatform")` / `org.jetbrains.kotlin.multiplatform` / `org.jetbrains.compose`，或包含 `composeApp` 模块时，Fastforge 会自动识别为 Kotlin Multiplatform（Compose Multiplatform）工程。

### CLI 用法

在 KMP 项目根目录直接运行 `fastforge package`（单平台 target 会自动推断目标平台）：

```bash
# Android APK / AAB（任意宿主均可运行）
fastforge package --targets apk,aab

# 桌面端产物（在对应宿主 OS 运行：macOS、Linux 或 Windows）
fastforge package --targets dmg
fastforge package --targets deb
fastforge package --targets exe

# iOS IPA（在 macOS 运行；先构建 XCFramework 再归档 iosApp/）
fastforge package --targets ipa
```

可通过 `--flutter-build-args` 自定义模块或 Gradle 任务：

```bash
fastforge package --targets deb --flutter-build-args module=composeApp,task=createReleaseDistributable
```

### 工作流 Action（`fastforgedev/actions/package`）

可在 `build-args` JSON 或顶层输入中传入 `module` 和 `task`：

```yaml
- name: Package KMP Linux DEB
  uses: fastforgedev/actions/package
  with:
    platform: linux
    target: deb
    output: dist/
    build-args: '{"module":"composeApp","task":"createDistributable"}'
```

### 产物对接说明

- **Android（`apk`、`aab`）**：自动解析 Android 模块（优先显式 `module`，其次含 `com.android.application` 的模块，默认 `composeApp`），执行 `:<module>:assembleRelease` / `:<module>:bundleRelease`，从 `<module>/build.gradle[.kts]` 读取 `applicationId`、`versionName`、`versionCode` 后交给 Android 打包器。
- **桌面端（`macos`、`windows`、`linux`）**：默认执行 `:<module>:createDistributable`（可通过 `task` 覆盖）在 `<module>/build/compose/binaries/main/app/`（或 `main-release/app/`）生成 Compose/jpackage app-image，并自动对接 macOS `.app`、Windows 应用目录与 Linux 暂存 bundle（自动补齐顶层启动入口以调用 `bin/<binary>`），交付给各平台原生打包器。参考结构见 [`fixtures/kmp_app`](../../../fixtures/kmp_app/)。
- **iOS（`ipa`、`custom`）**：默认先执行 `:<module>:assembleXCFramework`（可通过 `skip-framework: true` 跳过），随后自动发现 `iosApp/*.xcworkspace` 或 `iosApp/*.xcodeproj`（也可在 `build-args` 中显式指定 `workspace`/`project`），交由 Xcode Builder 导出 IPA。
