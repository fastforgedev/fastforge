# CMake / Qt Builder

English | [简体中文](../../zh-Hans/builders/cmake.md)

CMake / Qt Builder configures and compiles C/C++ and Qt desktop projects with `cmake` (`--build`, optional `--install`, and optional `macdeployqt` / `windeployqt` / `linuxdeployqt`), then stages the output through the shared desktop staging layer for Fastforge's platform packagers.

## Current Integration

| Platform | Build result                                                                                | Subsequent packaging                                                                          |
| -------- | ------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| macOS    | Pre-built or staged `<DisplayName>.app` bundle (with optional `macdeployqt` and `codesign`) | DMG, PKG, ZIP, `tar.gz`, and `custom` packagers                                               |
| Windows  | Staged desktop directory (`<bin>.exe` + installed files + optional `windeployqt` DLLs)      | EXE, MSIX, ZIP, `tar.gz`, `direct`, and `custom` packagers                                    |
| Linux    | Staged desktop directory (`<bin>` + installed files + optional `linuxdeployqt`)             | AppImage, DEB, RPM, Pacman, Flatpak, Nix, ZIP, `tar.gz`, `direct`, and `custom` packagers     |

When a project root contains `CMakeLists.txt` (without `pubspec.yaml`, `Cargo.toml`, `go.mod`, or Electron), `fastforge package` and `fastforgedev/actions/package` automatically select CMake Builder on `macos`, `windows`, and `linux`.

App name and version are read from `project(<Name> VERSION <x.y.z>)` in `CMakeLists.txt` (overridable with `app-name`, `bin`/`target`, and `version` build arguments). When `find_package(Qt6 ...)` / `find_package(Qt5 ...)` or `qt_add_executable` is detected, Qt runtime deployment is enabled automatically when the platform's deploy tool is on `PATH`.

## Quick Start

Add `.fastforge/config.yaml` at the project root:

```yaml
project:
  display_name: My Qt App
  app_id: dev.example.my-qt-app
  description: Desktop application built with CMake and Qt
  icon: assets/icon.png
```

Then package for the current desktop OS:

```sh
# macOS
fastforge package --targets dmg

# Windows
fastforge package --targets exe,msix

# Linux
fastforge package --targets deb,appimage
```

## Build Arguments

| Argument                 | Type             | Default                      | Description                                                                        |
| ------------------------ | ---------------- | ---------------------------- | ---------------------------------------------------------------------------------- |
| `source-dir`             | string           | `.`                          | Directory containing `CMakeLists.txt`                                              |
| `cmake-lists`            | string           | `CMakeLists.txt`             | Explicit path to `CMakeLists.txt`                                                  |
| `build-dir`              | string           | `build/cmake/<platform>-<arch>` | CMake binary/build directory                                                    |
| `preset` / `build-preset`| string           | —                            | CMake configure/build preset name (`--preset`)                                     |
| `generator`              | string           | CMake default                | CMake generator (`-G`, e.g. `Ninja`)                                               |
| `build-type` / `config`  | string           | `Release`                    | Build configuration (`CMAKE_BUILD_TYPE` and `--config`)                            |
| `target`                 | string           | —                            | Specific build target passed to `cmake --build --target`                           |
| `bin`                    | string           | `target` or project name     | Executable file name (without `.exe`)                                              |
| `version`                | string           | `project(... VERSION ...)`   | Version override                                                                   |
| `install`                | bool             | auto (`install(` in CMake)   | Run `cmake --install --prefix` and stage installed files                           |
| `defines`                | object or array  | —                            | `-DKEY=VALUE` cache entries passed to configure                                    |
| `configure-args`         | string array     | —                            | Extra arguments passed to `cmake` configure                                        |
| `build-args` / `extra-flags` | string array | —                            | Extra arguments passed to `cmake --build`                                          |
| `qt-deploy`              | bool             | auto (when Qt is detected)   | Run `macdeployqt` / `windeployqt` / `linuxdeployqt` after staging                  |
| `qt-deploy-tool`         | string           | platform default             | Custom path to Qt deploy executable                                                |
| `qt-deploy-args`         | string array     | —                            | Extra arguments passed to the Qt deploy tool (e.g. `--qmldir`)                     |
| `resources`              | array            | —                            | Extra files or directories copied into the staged app                              |
| `sign-identity`          | string           | `CODESIGN_IDENTITY` env      | macOS signing identity for the staged `.app` bundle                                |

Return to the [builder overview](README.md).
