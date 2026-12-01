# Builders

English | [简体中文](../../zh-Hans/builders/README.md)

Builders select a project's build tool, run the build command, and locate generated artifacts. Packagers consume build results; the two have distinct responsibilities.

## Builders

| Builder              | Platforms or targets                                  | Entry point                                                | Documentation                             |
| -------------------- | ----------------------------------------------------- | ---------------------------------------------------------- | ----------------------------------------- |
| Gradle Android       | Android APK, AAB                                      | `package` and `fastforge/package` action                   | [Gradle](gradle.md)                       |
| Gradle Multiplatform | Android, desktop, iOS framework                       | Library API (use workflow `run` steps from the CLI)        | [Gradle](gradle.md#multiplatform-builder) |
| Xcode                | iOS IPA, macOS `.app`, plus Windows/Linux/Web/Android/HarmonyOS via CrossXcodeBuild | `package` and `fastforge/package` action | [Xcode](xcode.md) |
| .NET                 | Windows `dotnet publish` directory                    | `package` and `fastforge/package` action                   | [.NET](dotnet.md)                         |
| Flutter              | Android, iOS, macOS, Windows, Linux, Web, OpenHarmony | `build`, `package`, and `fastforge/package` action         | [Flutter Builder](flutter.md)             |
| Custom               | User-defined commands and artifact rules              | Library API (use workflow `run` steps from the CLI)        | [Custom Builder](custom.md)               |

## Routing

`fastforge package` and the `fastforge/package` action select a build path based on the presence of `pubspec.yaml` in the project root and the platform (given with `--platform` or inferred from the targets):

1. No `pubspec.yaml`, and the platform is `macos` or `ios`: select Xcode Builder (Apple `xcodebuild`).
2. No `pubspec.yaml`, and the platform is `windows`, `linux`, `web`, `android`, or `ohos` with an Xcode project (`.xcodeproj` / `.xcworkspace` or Xcode build arguments): select Xcode Builder via CrossXcodeBuild (`libnativeapi/crossswift`).
3. No `pubspec.yaml`, and the platform is `android`: select Gradle Builder.
4. No `pubspec.yaml`, and the platform is `windows`: select .NET Builder.
5. No `pubspec.yaml`, and any other platform: fail, because those platforms require a Flutter or Xcode project.
6. `pubspec.yaml` present: select Flutter Builder.

`fastforge build` does not route; it always uses Flutter Builder.

The current detection rules are intentionally simple. Run commands from the actual project root to avoid selecting the wrong builder.

## Choosing an Entry Point

- Flutter projects: use `fastforge package` for distributable formats on every platform, or `fastforge build` for raw artifacts.
- Native Android Gradle projects: use `fastforge package` or the workflow package action.
- Native iOS / macOS Xcode projects: use the workflow package action and pass project arguments through `build-args`.
- Native Windows .NET projects: use the workflow package action, or `fastforge package` with `--flutter-build-args project=...`; see [.NET Builder](dotnet.md).
- Other build systems: run your project's build command in a local workflow `run` step and pass the resulting artifact to `fastforge publish`.

See [Building](../building.md) for build commands and the result structure.
