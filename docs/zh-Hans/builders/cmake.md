# CMake / Qt 构建器

[English](../../en/builders/cmake.md) | 简体中文

CMake / Qt 构建器使用 `cmake`（`--build`、可选 `--install` 以及可选的 `macdeployqt` / `windeployqt` / `linuxdeployqt`）编译 C/C++ 与 Qt 桌面应用，并通过共享的桌面暂存层整备产物，直接对接各平台打包器。

## 当前接入状态

| 平台    | 构建结果                                                                    | 后续打包                                                                           |
| ------- | --------------------------------------------------------------------------- | ---------------------------------------------------------------------------------- |
| macOS   | 已有或暂存的 `<DisplayName>.app` bundle（支持可选 `macdeployqt` 与 `codesign`） | DMG、PKG、ZIP、`tar.gz`、`custom` 打包器                                           |
| Windows | 暂存桌面目录（`<bin>.exe` + 安装文件 + 可选 `windeployqt` 运行库）           | EXE、MSIX、ZIP、`tar.gz`、`direct`、`custom` 打包器                                |
| Linux   | 暂存桌面目录（`<bin>` + 安装文件 + 可选 `linuxdeployqt`）                   | AppImage、DEB、RPM、Pacman、Flatpak、Nix、ZIP、`tar.gz`、`direct`、`custom` 打包器 |

当项目根目录包含 `CMakeLists.txt`（且不含 `pubspec.yaml`、`Cargo.toml`、`go.mod` 或 Electron）时，`fastforge package` 与 `fastforgedev/actions/package` 会在 `macos`、`windows` 和 `linux` 上自动选择 CMake 构建器。

应用名称和版本自动从 `CMakeLists.txt` 中的 `project(<Name> VERSION <x.y.z>)` 解析（可通过 `app-name`、`bin`/`target`、`version` 参数覆盖）。检测到 `find_package(Qt6 ...)` / `find_package(Qt5 ...)` 或 `qt_add_executable` 时，若 `PATH` 中存在对应平台的 Qt 部署工具，将自动执行运行时依赖收集。

## 快速开始

在项目根目录添加 `.fastforge/config.yaml`：

```yaml
project:
  display_name: My Qt App
  app_id: dev.example.my-qt-app
  description: Desktop application built with CMake and Qt
  icon: assets/icon.png
```

随后按当前桌面平台打包：

```sh
# macOS
fastforge package --targets dmg

# Windows
fastforge package --targets exe,msix

# Linux
fastforge package --targets deb,appimage
```

## 构建参数

| 参数                     | 类型             | 默认值                          | 说明                                                        |
| ------------------------ | ---------------- | ------------------------------- | ----------------------------------------------------------- |
| `source-dir`             | string           | `.`                             | `CMakeLists.txt` 所在目录                                   |
| `cmake-lists`            | string           | `CMakeLists.txt`                | 显式指定 `CMakeLists.txt` 路径                              |
| `build-dir`              | string           | `build/cmake/<platform>-<arch>` | CMake 构建目录                                              |
| `preset` / `build-preset`| string           | —                               | CMake Preset 名称（`--preset`）                             |
| `generator`              | string           | CMake 默认                      | CMake 生成器（`-G`，如 `Ninja`）                            |
| `build-type` / `config`  | string           | `Release`                       | 构建配置（`CMAKE_BUILD_TYPE` 与 `--config`）                |
| `target`                 | string           | —                               | 传给 `cmake --build --target` 的构建目标                    |
| `bin`                    | string           | `target` 或项目名               | 可执行文件名（不含 `.exe`）                                 |
| `version`                | string           | `project(... VERSION ...)`      | 版本号覆盖                                                  |
| `install`                | bool             | 自动（检测 `install(` 规则）    | 执行 `cmake --install --prefix` 并暂存安装目录              |
| `defines`                | object 或 array  | —                               | 传给配置阶段的 `-DKEY=VALUE` 缓存变量                       |
| `configure-args`         | string array     | —                               | 附加到 `cmake` 配置阶段的额外参数                           |
| `build-args` / `extra-flags` | string array | —                               | 附加到 `cmake --build` 的额外参数                           |
| `qt-deploy`              | bool             | 自动（检测到 Qt 时开启）        | 暂存后执行 `macdeployqt` / `windeployqt` / `linuxdeployqt`  |
| `qt-deploy-tool`         | string           | 平台默认工具                    | 自定义 Qt 部署工具路径                                      |
| `qt-deploy-args`         | string array     | —                               | 传给 Qt 部署工具的额外参数（如 `--qmldir`）                 |
| `resources`              | array            | —                               | 额外复制到应用目录的资源文件或目录                          |
| `sign-identity`          | string           | `CODESIGN_IDENTITY` 环境变量    | macOS 暂存 `.app` bundle 的签名身份                         |

返回[构建器总览](README.md)。
