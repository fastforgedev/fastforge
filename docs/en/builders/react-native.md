# React Native Builder

English | [简体中文](../../zh-Hans/builders/react-native.md)

React Native Builder detects React Native projects from `package.json` and encapsulates native Android (Gradle APK/AAB) and iOS (Xcode IPA) builds, integrating them with Fastforge's packaging, signing, analysis, and store publishing flows.

## Current Integration

| Platform | Target(s) | Build tool                                                       | Subsequent packaging |
| -------- | --------- | ---------------------------------------------------------------- | -------------------- |
| Android  | `apk`, `aab` | Gradle wrapper (`android/gradlew` or `android/gradlew.bat`)   | APK, AAB packagers   |
| iOS      | `ipa`     | `xcodebuild archive` + `xcodebuild -exportArchive` (macOS only)  | IPA packager         |

When a project root contains a `package.json` with `react-native` in `dependencies`, `devDependencies`, or `peerDependencies` (and no `pubspec.yaml`), `fastforge package` and `fastforgedev/actions/package` automatically select React Native Builder on `android` and `ios`.

## Quick Start

Package Android and iOS builds directly from your React Native project root:

```sh
# Android APK and AAB
fastforge package --targets apk,aab

# iOS IPA (on macOS)
fastforge package --targets ipa --build-export-options-plist ios/ExportOptions.plist
```

For iOS, React Native Builder automatically discovers `ios/*.xcworkspace` (CocoaPods, preferred) or `ios/*.xcodeproj` and derives the Xcode scheme from the workspace/project name. If neither `export-options-plist` nor `export-method` is passed, it uses `ios/ExportOptions.plist` when present or generates one with `app-store-connect` signing.

## Workflow Usage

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

## Arguments

### Common

| Argument       | Required | Description                                                                   |
| -------------- | :------: | ----------------------------------------------------------------------------- |
| `package-json` |    No    | Path to `package.json` (defaults to `package.json` in the current directory)  |
| `build-name`   |    No    | Version name override (`MARKETING_VERSION` on iOS; artifact version on Android) |
| `build-number` |    No    | Build number override (`CURRENT_PROJECT_VERSION` on iOS; version code on Android) |
| `extra-flags`  |    No    | Array of extra flags forwarded to Gradle or `xcodebuild archive`              |

### Android

| Argument          | Required | Description                                                               |
| ----------------- | :------: | ------------------------------------------------------------------------- |
| `android-dir`     |    No    | Path to the Android Gradle project directory (defaults to `android`)      |
| `module`          |    No    | Gradle application module name (defaults to `app`)                        |
| `flavor`          |    No    | Android product flavor (e.g. `prod`, `staging`)                           |
| `debug`/`profile` |    No    | Build type switch (defaults to `release`)                                 |
| `gradle-property` |    No    | JSON object of `-PKEY=VALUE` Gradle properties                            |
| `system-property` |    No    | JSON object of `-DKEY=VALUE` JVM system properties                        |

### iOS

| Argument               | Required | Description                                                                         |
| ---------------------- | :------: | ----------------------------------------------------------------------------------- |
| `ios-dir`              |    No    | Path to the iOS directory (defaults to `ios`)                                       |
| `workspace`            |    No    | Path to `.xcworkspace` (auto-discovered in `ios/` if omitted)                       |
| `project`              |    No    | Path to `.xcodeproj` (used when no `.xcworkspace` is specified or found)            |
| `scheme`               |    No    | Xcode scheme name (defaults to the workspace/project name, then `app.json` `name`)  |
| `configuration`        |    No    | Xcode build configuration (defaults to `Release`)                                   |
| `export-options-plist` |    No    | Path to `ExportOptions.plist` (defaults to `ios/ExportOptions.plist` if present)    |
| `export-method`        |    No    | Export method when no plist is provided (`app-store-connect`, `ad-hoc`, etc.)       |
| `archive-path`         |    No    | Custom `.xcarchive` path (defaults to `ios/build/<scheme>.xcarchive`)               |
| `export-path`          |    No    | Custom IPA export directory (defaults to `ios/build/ipa`)                           |
| `derived-data-path`    |    No    | Optional `-derivedDataPath` passed to `xcodebuild archive`                          |
| `xcconfig-override`    |    No    | Optional `-xcconfig` file path                                                      |
| `build-settings`       |    No    | JSON object of `KEY=VALUE` Xcode build settings                                     |

## Fixtures

A minimal reference fixture lives at [`fixtures/react_native_app`](../../../fixtures/react_native_app/).
