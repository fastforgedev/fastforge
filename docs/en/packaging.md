# Packaging

English | [简体中文](../zh-Hans/packaging.md)

`fastforge package` prepares the project, runs the build, and turns its output into a distributable format.

```bash
fastforge package --targets apk,aab
fastforge package --platform macos --targets dmg,zip
```

`--targets` (alias `--target`) takes one or more comma-separated formats. `--platform` is optional: formats that belong to a single platform resolve it (`apk` → `android`, `dmg` → `macos`), multiple targets use the platform they share, and ambiguous formats (`zip`, `tar.gz`, `direct`, `custom`) fall back to the project's platform directories and the current host. See the [packager overview](packagers/README.md) for platform formats and environment requirements.

`tar.gz` is available for Linux, macOS, Windows, and Web without external archive tools. See [tar.gz](packagers/tar-gz.md) for archive layout and usage.

## Packaging Process

A packaging run contains these stages:

1. Detect the build system from project files.
2. Invoke the appropriate platform tools to build the project.
3. Run the pre-package hook.
4. Produce the final distributable artifact.
5. Run the post-package hook.

## Routing and Support

Routing depends on `pubspec.yaml` in the project root and the platform:

| Build system    | Project type            | Platform    | Formats                                                 |
| --------------- | ----------------------- | ----------- | ------------------------------------------------------- |
| Gradle          | Native Android          | Android     | `apk`, `aab`                                            |
| Xcode           | Native iOS              | iOS         | `ipa`                                                   |
| Xcode           | Native macOS            | macOS       | `dmg`, `pkg`, `zip`, `tar.gz`, `custom`                           |
| .NET            | Native Windows          | Windows     | `exe`, `msix`, `zip`, `tar.gz`, `direct`, `custom`                |
| Cargo           | Native Rust (`Cargo.toml`) | macOS    | `dmg`, `pkg`, `zip`, `tar.gz`, `custom`                           |
| Cargo           | Native Rust (`Cargo.toml`) | Windows  | `exe`, `msix`, `zip`, `tar.gz`, `direct`, `custom`                |
| Cargo           | Native Rust (`Cargo.toml`) | Linux    | `appimage`, `deb`, `rpm`, `pacman`, `flatpak`, `nix`, `zip`, `tar.gz`, `direct`, `custom` |
| Go              | Native Go (`go.mod`)    | macOS       | `dmg`, `pkg`, `zip`, `tar.gz`, `custom`                           |
| Go              | Native Go (`go.mod`)    | Windows     | `exe`, `msix`, `zip`, `tar.gz`, `direct`, `custom`                |
| Go              | Native Go (`go.mod`)    | Linux       | `appimage`, `deb`, `rpm`, `pacman`, `flatpak`, `nix`, `zip`, `tar.gz`, `direct`, `custom` |
| Flutter Builder | Contains `pubspec.yaml` | Android     | `apk`, `aab`, `custom`                                  |
| Flutter Builder | Contains `pubspec.yaml` | iOS         | `ipa`, `custom`                                         |
| Flutter Builder | Contains `pubspec.yaml` | macOS       | `dmg`, `pkg`, `zip`, `tar.gz`, `custom`                           |
| Flutter Builder | Contains `pubspec.yaml` | Windows     | `exe`, `msix`, `zip`, `tar.gz`, `direct`, `custom`                |
| Flutter Builder | Contains `pubspec.yaml` | Linux       | `appimage`, `deb`, `rpm`, `pacman`, `flatpak`, `nix`, `zip`, `tar.gz`, `direct`, `custom` |
| Flutter Builder | Contains `pubspec.yaml` | Web         | `zip`, `tar.gz`, `direct`, `custom`                               |
| Flutter Builder | Contains `pubspec.yaml` | OpenHarmony | `hap`, `app`, `custom`                                  |

Automatic build routing for native projects covers `android`, `ios`, `macos`, `windows`, and `linux` (Cargo/Go desktop / CrossXcodeBuild). Both the CLI and the `fastforgedev/actions/package` action can also package a prebuilt Windows or Linux application directory.

In Flutter projects, an unsupported platform/format pair is rejected before building, `flutter clean` runs at most once per invocation, and every platform except Android builds once and reuses the output for all targets.

> [!IMPORTANT]
> Host restrictions: iOS and macOS build only on macOS, Windows only on Windows, and Linux only on Linux. In a Flutter project, a target whose builder cannot run on the current host is **skipped with a warning and the command still exits with status 0**, so check the output rather than relying on the exit code alone.

Native projects differ: each target triggers its own build, `flutter clean` is not run, channel and flavor are not used in artifact names, and native macOS Xcode validates the format only after the Xcode build. See [Gradle Builder](builders/gradle.md), [Xcode Builder](builders/xcode.md), [.NET Builder](builders/dotnet.md), [Cargo Builder](builders/cargo.md), and [Go Builder](builders/go.md) for their limitations.

To inspect a Flutter Builder result separately, run `fastforge build`; see [Building](building.md).

## Remote Packaging (`--host`)

To build and package for another OS from your current machine (for example, building a Windows installer or Linux DEB from macOS), pass `--host` with a host registered via [`fastforge host add`](hosts.md), a runner label, or an inline `ssh://user@host[:port]` / `docker://<image>` target:

```bash
# Package a Windows EXE on a registered SSH host and pull artifacts back into dist/
fastforge package --targets exe --host win-box

# Package a Linux DEB inside a Docker image
fastforge package --targets deb --host docker://ubuntu:24.04

# Ad-hoc SSH target without pre-registering in ~/.fastforge/hosts.yaml
fastforge package --platform windows --targets exe --host ci@192.168.1.30
```

Fastforge syncs the workspace (excluding `.git`, `target`, and `build` by default, while keeping `--output`), streams live remote build logs, and pulls generated artifacts back into the local `--output` directory. `fastforge build --host <HOST>` supports the same remote delegation while syncing `build/` back.

## Package a prebuilt desktop application

Build the application with its native toolchain and put the executable, runtime libraries, and resources in one directory. From the project root, run:

```sh
fastforge package --platform linux --targets deb --input-dir build/release \
  --app-name my-app --app-binary MyApp --app-version 1.2.3+4
```

Use `--platform windows --targets exe` for an Inno Setup installer. The Windows example expects `MyApp.exe` in the input directory. Fastforge reads the project's packaging configuration, and the format's host and tool requirements still apply. Choose an output directory outside the input directory. Run the command on the packaging host.

## Packaging Options

| Option                                | Description                                                                 |
| ------------------------------------- | --------------------------------------------------------------------------- |
| `--channel <CHANNEL>`                 | Channel name; replaces the flavor segment of the default artifact name      |
| `--artifact-name <TEMPLATE>`          | Mustache artifact-name template (see below)                                 |
| `--output <DIR>`                      | Output directory (see below)                                                |
| `--skip-clean`                        | Skip `flutter clean` before building                                        |
| `--skip-build`                        | Package an existing build output (see [below](#packaging-an-existing-build)) |
| `--build-target <PATH>`               | Custom Flutter entry point                                                  |
| `--build-flavor <FLAVOR>`             | Flavor (also used by native Gradle projects)                                |
| `--build-target-platform <PLATFORM>`  | Target architectures                                                        |
| `--build-export-options-plist <PATH>` | iOS export options                                                          |
| `--build-dart-define <KEY=VALUE>`     | Compile-time variable; repeatable                                           |
| `--flutter-build-args <ARG,...>`      | Other build arguments: `flag` or `key=value`, comma-separated               |
| `--hook-pre` / `--hook-post`          | Shell commands run before / after the packager                              |
| `--notarize`                          | Notarize macOS DMG, PKG, and ZIP; see [macOS](packagers/macos.md#notarization) |
| `--host <HOST>`                       | Run packaging on a remote build host (name/label in `hosts.yaml`, `ssh://user@host[:port]`, `docker://<image>`, or `local`) and pull artifacts back |
| `--hosts <PATH>`                      | Custom `hosts.yaml` file used to resolve `--host`                           |

Arguments without a dedicated flag, such as `profile`, `obfuscate`, `split-debug-info=<dir>`, or `export-method=app-store`, can be passed through `--flutter-build-args`.

### Output Location and Artifact Names

Artifacts are written to `<output>/<version>/<artifact name>`, for example `dist/1.2.3+4/my_app-1.2.3+4-macos.dmg`. In Flutter projects, `<version>` and the version in the artifact name and packaging variables come from `pubspec.yaml`, with `build-name` and `build-number` build arguments replacing their parts, so `--flutter-build-args build-name=2.0.0,build-number=42` packages `2.0.0+42` without editing `pubspec.yaml`. `<output>` is the `--output` argument when given, the `output` key of `distribute_options.yaml` otherwise, and `dist/` when neither is set — so a workflow can drive it without a `distribute_options.yaml`.

The default artifact name template is:

```text
{{name}}{{#flavor}}-{{flavor}}{{/flavor}}-{{build_name}}{{#has_build_number}}+{{build_number}}{{/has_build_number}}{{#is_profile}}-{{build_mode}}{{/is_profile}}-{{platform}}{{#is_installer}}-setup{{/is_installer}}{{#ext}}.{{ext}}{{/ext}}
```

When a channel is set, `{{channel}}` replaces the flavor segment. `ext` is the format name, except `AppImage` for AppImage, `pkg.tar.zst` for Pacman, and `output_extension` for `custom`; `direct` has no extension and produces a directory. Available variables for `--artifact-name`: `name`, `version`, `build_name`, `build_number`, `build_mode`, `platform`, `flavor`, `channel`, `ext`, and the booleans `is_installer` (only `exe`), `is_profile`, and `has_build_number`.

### Format Configuration

Most packagers read an optional `<platform>/packaging/<format>/make_config.yaml`, such as `macos/packaging/dmg/make_config.yaml` or `linux/packaging/deb/make_config.yaml`. A missing file means defaults; a file that cannot be parsed fails packaging. Only the `custom` format requires its configuration file. Native macOS Xcode projects read the same files from `packaging/<format>/` next to the `.xcodeproj` instead; see [Xcode Builder](builders/xcode.md#packaging-configuration-directory).

The Linux AppImage, DEB, RPM, and Pacman packagers also accept the format's own raw files in `.fastforge/packaging/linux/`, such as a Debian `control` file or an RPM spec, rendered with the packaging variables below. Raw files take precedence over `make_config.yaml`. See [Linux](packagers/linux.md#configuration). Windows EXE and MSIX use the same model in `.fastforge/packaging/windows/`, with a native Inno Setup script, an MSIX manifest, and shared file overlays; see [Windows](packagers/windows.md#configuration).

### Packaging Variables

Fastforge provides these variables to raw packaging files as `${NAME}`. It also sets them in the environment of the packaging tools, the `custom` script, and the lifecycle hooks; a variable with an empty value is left unset there.

| Variable                                                  | Value                                                                                               |
| --------------------------------------------------------- | --------------------------------------------------------------------------------------------------- |
| `APP_NAME`, `APP_BINARY_NAME`                             | The `pubspec.yaml` name and executable name; Cargo projects use the package and binary target names; native Windows .NET projects use the project file name and `<AssemblyName>` |
| `APP_VERSION`, `BUILD_NAME`, `BUILD_NUMBER`               | `1.2.3+4`, `1.2.3`, `4`; `BUILD_NUMBER` is empty without a build number                             |
| `APP_DISPLAY_NAME`                                        | `project.display_name`, else `display_name` from a Linux `make_config.yaml`, else `APP_NAME`        |
| `APP_DESCRIPTION`, `APP_HOMEPAGE`                         | `project.description` / `project.homepage`, else `pubspec.yaml` or `Cargo.toml`                     |
| `APP_ID`                                                  | `project.app_id`; Linux falls back to `APPLICATION_ID` from `linux/CMakeLists.txt`, then the binary name. Windows EXE/MSIX use the resolved installer/manifest identity |
| `APP_LICENSE`, `APP_MAINTAINER`                           | `project.license` (an SPDX expression) and `project.maintainer` (`Name <email>`), falling back to `Cargo.toml` (`license` / first `authors` entry) |
| `BUILD_MODE`, `FLAVOR`, `CHANNEL`, `PLATFORM`, `PACKAGE_FORMAT` | The build and packaging options                                                               |
| `BUILD_OUTPUT_DIRECTORY`, `OUTPUT_DIRECTORY`              | Absolute paths of the build output and of the output directory                                     |
| `PACKAGE_NAME`, `PACKAGE_VERSION`                         | `package_name` from `make_config.yaml` (Linux), else `project.package_name`, else the format default; the format's version. Windows uses the build name for EXE and `a.b.c.d` for MSIX |
| `PACKAGE_ARCH`, `ARCH`                                    | The format's architecture (`amd64` for DEB; `x64`/`arm64` for Windows, from the executable's machine type) and `x86_64` or `aarch64` |
| `INSTALL_DIR`                                             | DEB, RPM and Pacman: `project.install_dir` (rendered with packaging variables) or `/opt/<binary>`. Windows EXE: the Inno installation directory                                 |
| `RPM_RELEASE`, `RPM_FILE_LIST`, `RPM_PRIVATE_LIBS`        | RPM only. The first part of the build number (`1` without one), the path of the `%files -f` list, and the bundle's libraries for `%__requires_exclude` |
| `PACKAGING_DIRECTORY`, `OUTPUT_ARTIFACT_PATH`             | Linux/Windows native packages: the staged package root (the AppDir for AppImage) and the artifact path |

Windows EXE/MSIX also provide `EXECUTABLE_NAME`. EXE adds `OUTPUT_BASE_FILENAME`; MSIX resolves `MSIX_PUBLISHER` from your environment or legacy settings (default `CN=Publisher`). Windows legacy fields override `project:` defaults for generated metadata; see [Windows](packagers/windows.md#configuration).

Project metadata and your own variables come from `.fastforge/config.yaml`. An `env:` value written exactly as `${NAME}` is read from the environment. `env:` entries may not reuse a built-in name.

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

## Packaging an Existing Build

`--skip-build` packages the output of an earlier build instead of running `flutter clean` and `flutter build`. Use it when another tool builds the app into Flutter's output directories, such as [Shorebird](https://shorebird.dev), or to package one build several times with different channels:

```bash
shorebird release windows
fastforge package --platform windows --targets exe --skip-build
```

Pass the same options as the build, such as `--build-flavor`, `--build-target-platform`, `profile`, and `build-name`/`build-number`, so Fastforge finds the output and names the artifact the same way. Packaging fails when the output is missing. It is available for Flutter projects only.

## Custom Format

The `custom` target runs your own script to produce the artifact. It requires `<platform>/packaging/custom/make_config.yaml`:

```yaml
script: ./scripts/package.sh # required
# Omit or leave empty to produce a directory artifact instead of a file.
output_extension: tar.gz
```

```bash
fastforge package --platform linux --targets custom
```

The script runs through `sh -c` (`cmd /c` on Windows) and receives the [packaging variables](#packaging-variables) that apply to every format, including `.fastforge/config.yaml` `env:` entries, plus `OUTPUT_ARTIFACT_PATH`. `BUILD_NUMBER`, `FLAVOR`, and `CHANNEL` are set only when present. It must create the artifact at `OUTPUT_ARTIFACT_PATH`; a nonzero exit status or a missing artifact fails packaging. Native iOS and Android projects do not support `custom`.

## Lifecycle Hooks

```bash
fastforge package --targets zip \
  --hook-pre './scripts/before-package.sh' \
  --hook-post './scripts/after-package.sh'
```

Hooks run as `sh -c <command>` on every host, so Windows requires `sh` on `PATH`. In addition to the environment and `distribute_options.yaml` variables, Fastforge provides:

- `PLATFORM`
- `PACKAGE_FORMAT`
- `BUILD_MODE`
- `OUTPUT_DIRECTORY`
- `BUILD_OUTPUT_DIRECTORY`
- `BUILD_OUTPUT_FILES` (colon-separated; empty for directory builds such as Windows, Linux, and Web)

Hooks also receive the [packaging variables](#packaging-variables) that apply to every format, such as `APP_VERSION`, `APP_DISPLAY_NAME`, `CHANNEL`, `FLAVOR`, and `.fastforge/config.yaml` `env:` entries; `.fastforge/config.yaml` is read only when a hook is configured. Hooks do not receive the artifact path. Packaging fails immediately if any hook exits with a nonzero status.

## Automation

Use [Local Workflows](workflows.md) to combine multiple packaging targets, publishing operations, or other commands. The `fastforgedev/actions/package` action requires `platform` and a single `target`, and accepts `output` (default `dist/`), `artifact-name`, `channel`, `skip-clean`, `build-target`, `hook-pre`, `hook-post`, `notarize`, and `build-args` (a JSON object string for all other build arguments, such as `{"flavor":"dev","dart-define":{"APP_ENV":"dev"}}`).

Artifact templates reject unknown names, unclosed/mismatched sections, partials and delimiter changes. Known optional variables (`flavor`, `channel`, `build_number`, `ext`) may be empty. Comments, nested sections, inverted sections and unescaped variables remain supported. Package result JSON uses a stable common schema and effective common settings.
