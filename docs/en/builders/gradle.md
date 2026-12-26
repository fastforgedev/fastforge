# Gradle Builder

English | [简体中文](../../zh-Hans/builders/gradle.md)

Gradle Builder builds APK and AAB artifacts for native Android projects and supports Kotlin Multiplatform (KMP / Compose Multiplatform) projects targeting Android, desktop (macOS, Windows, Linux), and iOS. It prefers the Gradle Wrapper in the project root (`./gradlew`, or `gradlew.bat` on Windows) and falls back to `gradle` from `PATH` when no wrapper is found.

## Supported Targets

| Type                  | Target                                                    | Entry point                                         |
| --------------------- | --------------------------------------------------------- | --------------------------------------------------- |
| Android               | `apk`                                                     | `package` and `fastforgedev/actions/package` action |
| Android               | `aab`                                                     | `package` and `fastforgedev/actions/package` action |
| Multiplatform Android | `apk`, `aab` (Library API: `android-apk`, `android-aab`)  | `package` and `fastforgedev/actions/package` action |
| Multiplatform Desktop | `dmg`, `pkg`, `exe`, `msix`, `deb`, `rpm`, `pacman`, `appimage`, `flatpak`, `nix`, `zip`, `tar.gz`, `direct` (Library API: `desktop`) | `package` and `fastforgedev/actions/package` action |
| Multiplatform iOS     | `ipa`, `custom` (Library API: `ios-framework`)            | `package` and `fastforgedev/actions/package` action |

## Android Builds

When packaging directly, Fastforge runs the Gradle build automatically:

```bash
fastforge package --targets apk
fastforge package --targets apk,aab --build-flavor dev
```

Each target runs its own Gradle build. `flutter clean` is not run for native projects.

The default build uses the Release variant. The Gradle task is generated from the target, flavor, and module:

| Target | No flavor         | `dev` flavor         |
| ------ | ----------------- | -------------------- |
| `apk`  | `assembleRelease` | `assembleDevRelease` |
| `aab`  | `bundleRelease`   | `bundleDevRelease`   |

When a module is specified, the task receives a module prefix, such as `:androidApp:assembleDevRelease`.

## Build Arguments

On the CLI, `--build-flavor` sets the flavor, and string arguments can be passed through `--flutter-build-args` (for example `module=app,profile`). JSON object arguments such as `gradle-property` require the package action's `build-args`:

```yaml
- name: Package Android APK
  uses: fastforgedev/actions/package
  with:
    platform: android
    target: apk
    output: artifacts/
    build-args: '{"flavor":"dev","module":"app","gradle-property":{"versionCode":"42"}}'
```

The builder recognizes these arguments:

| Argument          | Description                                         |
| ----------------- | --------------------------------------------------- |
| `flavor`          | Android product flavor                              |
| `profile`         | Use Profile when this key exists; otherwise Release |
| `module`          | Gradle module name (auto-detected for KMP, e.g. `composeApp` / `shared`) |
| `task`            | Custom Gradle task name (prefixed with `:<module>:` unless starting with `:`) |
| `gradle-property` | JSON object converted to `-Pkey=value`              |
| `system-property` | JSON object converted to `-Dkey=value`              |
| `app-image-dir`   | KMP Desktop: explicit path to an unpacked Compose app-image directory |
| `skip-build`      | KMP Desktop: skip Gradle and package an existing app-image |
| `skip-framework`  | KMP iOS (`ipa`): skip `assembleXCFramework` before running `xcodebuild` |

`build-args` must be a JSON object string.

## Artifact Locations

| Target | Default search location                                                  |
| ------ | ------------------------------------------------------------------------ |
| APK    | `app/build/outputs/apk/<mode>/` or `app/build/outputs/apk/<flavor>/<mode>/` |
| AAB    | `app/build/outputs/bundle/<mode>/` or `app/build/outputs/bundle/<flavor><Mode>/` |

If the build command succeeds but no file with the expected extension is found, Fastforge treats the build as failed.

## Limitations

- Artifact search paths are fixed to the `app/` module. When `module` names a different module, the Gradle task runs but no artifact is found, so the build fails.
- After building, Fastforge reads `applicationId`, `versionName`, and `versionCode` from `app/build.gradle.kts` for the artifact name. Projects that only have a Groovy `app/build.gradle` fail at this step.
- Channel and flavor are not included in the artifact name.

## Multiplatform Builder

Fastforge automatically detects Kotlin Multiplatform (KMP) and Compose Multiplatform projects when the Gradle project declares `kotlin("multiplatform")` / `org.jetbrains.kotlin.multiplatform` / `org.jetbrains.compose` (in `build.gradle[.kts]` or `gradle/libs.versions.toml`) or contains a `composeApp` module.

### CLI Usage

Run `fastforge package` from the KMP project root on the target host OS (platform is inferred automatically from unambiguous targets):

```bash
# Android APK / AAB (runs on any host)
fastforge package --targets apk,aab

# Desktop targets (run on matching host OS: macOS, Linux, or Windows)
fastforge package --targets dmg
fastforge package --targets deb
fastforge package --targets exe

# iOS IPA (runs on macOS; assembles XCFramework and archives iosApp/)
fastforge package --targets ipa
```

Override the Gradle module or task via `--flutter-build-args`:

```bash
fastforge package --targets deb --flutter-build-args module=composeApp,task=createReleaseDistributable
```

### Workflow Action (`fastforgedev/actions/package`)

Pass `module` and `task` either inside `build-args` JSON or as direct step inputs:

```yaml
- name: Package KMP Linux DEB
  uses: fastforgedev/actions/package
  with:
    platform: linux
    target: deb
    output: dist/
    build-args: '{"module":"composeApp","task":"createDistributable"}'
```

### How Artifacts Are Handled

- **Android (`apk`, `aab`)**: Resolves the Android module (explicit `module`, else the module with `com.android.application`, else `composeApp`), runs `:<module>:assembleRelease` / `:<module>:bundleRelease`, reads `applicationId`, `versionName`, and `versionCode` from `<module>/build.gradle[.kts]`, and hands the artifact to the Android packager.
- **Desktop (`macos`, `windows`, `linux`)**: Runs `:<module>:createDistributable` (overridable via `task`) to build a self-contained Compose/jpackage app-image under `<module>/build/compose/binaries/main/app/` (or `main-release/app/`), then hands the macOS `.app` bundle, Windows app directory, or staged Linux bundle (with a top-level launcher delegating to `bin/<binary>`) to Fastforge's native desktop packagers. See [`fixtures/kmp_app`](../../../fixtures/kmp_app/) for a reference layout.
- **iOS (`ipa`, `custom`)**: Runs `:<module>:assembleXCFramework` (skip with `skip-framework: true`), then discovers `iosApp/*.xcworkspace` or `iosApp/*.xcodeproj` (or uses explicit `workspace`/`project` build args) and builds the IPA with Xcode Builder.
