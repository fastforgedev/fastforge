# React Native 构建器

[English](../../en/builders/react-native.md) | 简体中文

React Native Builder 从 `package.json` 自动探测 React Native 项目，封装原生 Android（Gradle APK/AAB）与 iOS（Xcode IPA）构建，并与 Fastforge 的打包、签名、产物分析和商店发布能力打通。

## 当前接入状态

| 平台    | 目标格式     | 构建工具                                                      | 后续打包支持     |
| ------- | ------------ | ------------------------------------------------------------- | ---------------- |
| Android | `apk`、`aab` | Gradle Wrapper（`android/gradlew` 或 `android/gradlew.bat`）  | APK、AAB 打包器  |
| iOS     | `ipa`        | `xcodebuild archive` + `xcodebuild -exportArchive`（仅 macOS） | IPA 打包器       |

当项目根目录的 `package.json` 在 `dependencies`、`devDependencies` 或 `peerDependencies` 中声明了 `react-native`（且不含 `pubspec.yaml`）时，`fastforge package` 与 `fastforgedev/actions/package` 会在 `android` 和 `ios` 平台自动选择 React Native Builder。

## 快速开始

在 React Native 项目根目录直接执行打包：

```sh
# Android APK 与 AAB
fastforge package --targets apk,aab

# iOS IPA（需在 macOS 运行）
fastforge package --targets ipa --build-export-options-plist ios/ExportOptions.plist
```

对于 iOS，React Native Builder 会优先自动探测 `ios/*.xcworkspace`（CocoaPods 标准结构），其次回退到 `ios/*.xcodeproj`，并从工程名称推导默认 `scheme`。若未提供 `export-options-plist` 或 `export-method`，则会优先使用 `ios/ExportOptions.plist`，否则自动生成 `app-store-connect` 导出配置。

## 工作流用法

```yaml
- name: Package React Native Android AAB
  uses: fastforgedev/actions/package
  with:
    platform: android
    target: aab
    output: dist/
    build-args: |
      {
        "flavor": "prod",
        "gradle-property": {
          "MYAPP_UPLOAD_STORE_FILE": "release.keystore"
        }
      }

- name: Package React Native iOS IPA
  uses: fastforgedev/actions/package
  with:
    platform: ios
    target: ipa
    output: dist/
    build-name: 1.2.0
    build-number: 42
    build-args: |
      {
        "workspace": "ios/MyApp.xcworkspace",
        "scheme": "MyApp",
        "export-method": "app-store-connect"
      }
```

## 构建参数

### 通用参数

| 参数           | 必填 | 说明                                                                   |
| -------------- | :--: | ---------------------------------------------------------------------- |
| `package-json` |  否  | `package.json` 路径（默认为当前目录的 `package.json`）                 |
| `build-name`   |  否  | 版本名覆盖（iOS 映射为 `MARKETING_VERSION`；Android 用于产物体版本名） |
| `build-number` |  否  | 构建号覆盖（iOS 映射为 `CURRENT_PROJECT_VERSION`；Android 用于版本号） |
| `extra-flags`  |  否  | 追加到 Gradle 或 `xcodebuild archive` 的额外参数数组                   |

### Android 参数

| 参数              | 必填 | 说明                                                |
| ----------------- | :--: | --------------------------------------------------- |
| `android-dir`     |  否  | Android Gradle 工程目录路径（默认为 `android`）     |
| `module`          |  否  | Gradle 应用模块名（默认为 `app`）                   |
| `flavor`          |  否  | Android product flavor（如 `prod`、`staging`）      |
| `debug`/`profile` |  否  | 构建模式开关（默认为 `release`）                    |
| `gradle-property` |  否  | `-PKEY=VALUE` Gradle 属性 JSON 对象                 |
| `system-property` |  否  | `-DKEY=VALUE` JVM 系统属性 JSON 对象                |

### iOS 参数

| 参数                   | 必填 | 说明                                                                    |
| ---------------------- | :--: | ----------------------------------------------------------------------- |
| `ios-dir`              |  否  | iOS 工程目录路径（默认为 `ios`）                                        |
| `workspace`            |  否  | `.xcworkspace` 路径（未指定时自动扫描 `ios/`）                          |
| `project`              |  否  | `.xcodeproj` 路径（未指定且未发现 `.xcworkspace` 时使用）               |
| `scheme`               |  否  | Xcode scheme 名称（默认为 workspace/project 名称，再回退到 `app.json`） |
| `configuration`        |  否  | Xcode 构建配置（默认为 `Release`）                                      |
| `export-options-plist` |  否  | `ExportOptions.plist` 路径（若 `ios/ExportOptions.plist` 存在则默认使用） |
| `export-method`        |  否  | 未提供 plist 时的导出方式（如 `app-store-connect`、`ad-hoc` 等）        |
| `archive-path`         |  否  | 自定义 `.xcarchive` 输出路径（默认 `ios/build/<scheme>.xcarchive`）     |
| `export-path`          |  否  | 自定义 IPA 导出目录（默认 `ios/build/ipa`）                             |
| `derived-data-path`    |  否  | 传给 `xcodebuild archive` 的 `-derivedDataPath`                         |
| `xcconfig-override`    |  否  | 传给 `xcodebuild archive` 的 `-xcconfig` 文件路径                       |
| `build-settings`       |  否  | `KEY=VALUE` 形式的 Xcode 构建设置 JSON 对象                             |

## 示例 Fixture

最小参考工程位于 [`fixtures/react_native_app`](../../../fixtures/react_native_app/)。
