# Builders

English | [简体中文](../../zh-Hans/builders/README.md)

Builders select a project's build tool, run the build command, and locate generated artifacts. Packagers consume build results; the two have distinct responsibilities.

## Builders

| Builder              | Platforms or targets                                  | Entry point                                                | Documentation                             |
| -------------------- | ----------------------------------------------------- | ---------------------------------------------------------- | ----------------------------------------- |
| Gradle Android       | Android APK, AAB                                      | `package` and `fastforgedev/actions/package` action                   | [Gradle](gradle.md)                       |
| Gradle Multiplatform | Android, desktop, iOS framework                       | Library API (use workflow `run` steps from the CLI)        | [Gradle](gradle.md#multiplatform-builder) |
| Xcode                | iOS IPA, macOS `.app`, plus Windows/Linux/Web/Android/HarmonyOS via CrossXcodeBuild | `package` and `fastforgedev/actions/package` action | [Xcode](xcode.md) |
| .NET                 | Windows `dotnet publish` directory                    | `package` and `fastforgedev/actions/package` action                   | [.NET](dotnet.md)                         |
| Cargo                | macOS `.app`, Windows/Linux staged desktop directory  | `package` and `fastforgedev/actions/package` action                   | [Cargo](cargo.md)                         |
| Go                   | macOS `.app`, Windows/Linux staged desktop directory  | `package` and `fastforgedev/actions/package` action                   | [Go](go.md)                               |
| Electron             | macOS `.app`, Windows/Linux unpacked desktop directory | `package` and `fastforgedev/actions/package` action                  | [Electron](electron.md)                   |
| CMake / Qt           | macOS `.app`, Windows/Linux staged desktop directory  | `package` and `fastforgedev/actions/package` action                   | [CMake / Qt](cmake.md)                    |
| Python               | macOS `.app`, Windows/Linux standalone directory      | `package` and `fastforgedev/actions/package` action                   | [Python](python.md)                       |
| React Native         | Android APK/AAB, iOS IPA                              | `package` and `fastforgedev/actions/package` action                   | [React Native](react-native.md)           |
| Flutter              | Android, iOS, macOS, Windows, Linux, Web, OpenHarmony | `build`, `package`, and `fastforgedev/actions/package` action         | [Flutter Builder](flutter.md)             |
| Custom               | User-defined commands and artifact rules              | Library API (use workflow `run` steps from the CLI)        | [Custom Builder](custom.md)               |

## Routing

`fastforge package` and the `fastforgedev/actions/package` action select a builder based on the project type and target platform (given with `--platform` or inferred from the targets):

1. Flutter project (`pubspec.yaml` in project root): select Flutter Builder.
2. Cargo project (`Cargo.toml` in project root or `manifest-path` argument, without explicit Xcode/`.NET` `project`/`workspace` arguments) targeting `macos`, `windows`, or `linux`: select Cargo Builder.
3. Go project (`go.mod` in project root or `mod-file` argument, without explicit Xcode/`.NET` `project`/`workspace` arguments) targeting `macos`, `windows`, or `linux`: select Go Builder.
4. Electron project (`package.json` with an `electron` dependency, without explicit Xcode/`.NET` `project`/`workspace` arguments) targeting `macos`, `windows`, or `linux`: select Electron Builder.
5. CMake / Qt project (`CMakeLists.txt` in project root or `cmake-lists`/`source-dir` argument, without explicit Xcode/`.NET` `project`/`workspace` arguments) targeting `macos`, `windows`, or `linux`: select CMake Builder.
6. Python project (`pyproject.toml` or `setup.py` in project root or `pyproject`/`entry`/`backend` argument, without explicit Xcode/`.NET` `project`/`workspace` arguments) targeting `macos`, `windows`, or `linux`: select Python Builder.
7. React Native project (`package.json` with a `react-native` dependency) targeting `android` or `ios`: select React Native Builder.
8. Native `macos` or `ios` project: select Xcode Builder (Apple `xcodebuild`).
9. Native Xcode project (`.xcodeproj` / `.xcworkspace` or Xcode build arguments) targeting `windows`, `linux`, `web`, `android`, or `ohos`: select Xcode Builder via CrossXcodeBuild (`crossswift/crossswift`).
10. Native `android` project: select Gradle Builder.
11. Native `windows` project: select .NET Builder.
12. Any other unsupported platform/project combination: fail with an explicit error.

`fastforge build` does not route; it always uses Flutter Builder.

The current detection rules are intentionally simple. Run commands from the actual project root to avoid selecting the wrong builder.

## Choosing an Entry Point

- Flutter projects: use `fastforge package` for distributable formats on every platform, or `fastforge build` for raw artifacts.
- Native Android Gradle projects: use `fastforge package` or the workflow package action.
- Native iOS / macOS Xcode projects: use the workflow package action and pass project arguments through `build-args`.
- Native Windows .NET projects: use the workflow package action, or `fastforge package` with `--flutter-build-args project=...`; see [.NET Builder](dotnet.md).
- Rust / Cargo desktop projects (Rune, GPUI, Iced, egui, Slint, Dioxus, etc.): use `fastforge package --targets ...` directly or the workflow package action; see [Cargo Builder](cargo.md).
- Go desktop projects (Fyne, Gio, Wails, Ebitengine, etc.): use `fastforge package --targets ...` directly or the workflow package action; see [Go Builder](go.md).
- Electron desktop projects: use `fastforge package --targets ...` directly or the workflow package action; see [Electron Builder](electron.md).
- CMake / Qt desktop projects: use `fastforge package --targets ...` directly or the workflow package action; see [CMake / Qt Builder](cmake.md).
- Python desktop projects (PyInstaller / Nuitka): use `fastforge package --targets ...` directly or the workflow package action; see [Python Builder](python.md).
- React Native mobile projects: use `fastforge package --targets apk,aab` or `--targets ipa`, or the workflow package action; see [React Native Builder](react-native.md).
- Other build systems: run your project's build command in a local workflow `run` step and pass the resulting artifact to `fastforge publish`.

See [Building](../building.md) for build commands and the result structure.
