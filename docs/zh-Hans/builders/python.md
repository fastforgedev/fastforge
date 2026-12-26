# Python 构建器

[English](../../en/builders/python.md) | 简体中文

Python 构建器使用 **PyInstaller**（`--onedir`）或 **Nuitka**（`--standalone`）将 Python 桌面应用（PySide6、PyQt6、Tkinter、CustomTkinter、wxPython、AI 客户端等）编译为独立运行目录，并通过共享的桌面暂存层接入 macOS、Windows 与 Linux 打包器。

## 当前接入状态

| 平台    | 构建结果                                                                 | 后续打包                                                                           |
| ------- | ------------------------------------------------------------------------ | ---------------------------------------------------------------------------------- |
| macOS   | 原生或封装的 `<DisplayName>.app` bundle（含 `Info.plist`、图标、可选签名） | DMG、PKG、ZIP、`tar.gz`、`custom` 打包器                                           |
| Windows | 独立应用目录（`<bin>.exe` + 内嵌 Python 运行时与依赖库）                 | EXE、MSIX、ZIP、`tar.gz`、`direct`、`custom` 打包器                                |
| Linux   | 独立应用目录（`<bin>` + 内嵌 Python 运行时与依赖库）                     | AppImage、DEB、RPM、Pacman、Flatpak、Nix、ZIP、`tar.gz`、`direct`、`custom` 打包器 |

当项目根目录包含 `pyproject.toml` 或 `setup.py` 时，`fastforge package` 与 `fastforgedev/actions/package` 会在 `macos`、`windows` 和 `linux` 上自动选择 Python 构建器。解释器解析会优先使用项目下的虚拟环境（`.venv/`、`venv/` 或 `VIRTUAL_ENV`），再回退到系统 `python3` / `python`。

后端默认使用 `pyinstaller`；当 `pyproject.toml` 中声明了 `nuitka`（或显式传入 `backend: nuitka`）时自动切换为 Nuitka。

## 快速开始

在项目根目录添加 `.fastforge/config.yaml`：

```yaml
project:
  display_name: My Python App
  app_id: dev.example.my-python-app
  description: Desktop application built with Python
  icon: assets/icon.png
```

随后按当前桌面平台打包：

```sh
# macOS（默认 PyInstaller）
fastforge package --targets dmg

# Windows（使用 Nuitka）
fastforge package --targets exe --flutter-build-args backend=nuitka,entry=main.py

# Linux
fastforge package --targets deb,appimage
```

## 构建参数

| 参数                   | 类型         | 默认值                                         | 说明                                                               |
| ---------------------- | ------------ | ---------------------------------------------- | ------------------------------------------------------------------ |
| `backend`              | string       | 自动（`pyinstaller` 或 `nuitka`）              | 打包后端：`pyinstaller` 或 `nuitka`                                |
| `entry` / `entrypoint` | string       | `main.py` / `app.py` / `__main__.py`           | Python 入口脚本路径                                                |
| `spec`                 | string       | —                                              | 现有 PyInstaller `.spec` 文件（直接传给 PyInstaller）              |
| `python`               | string       | `.venv` -> `VIRTUAL_ENV` -> `python3`/`python` | Python 解释器路径                                                  |
| `pyproject`            | string       | `pyproject.toml`                               | 显式指定 `pyproject.toml` 路径                                     |
| `bin` / `name`         | string       | 项目名                                         | 输出可执行文件名（不含 `.exe`）                                    |
| `version`              | string       | `pyproject.toml` / `setup.py`                  | 版本号覆盖                                                         |
| `console`              | bool         | `false`                                        | 是否保留控制台窗口（`false` 时启用 `--windowed` / 禁用 Windows 控制台） |
| `icon`                 | string       | `project.icon`                                 | 传给 PyInstaller 的图标路径（`--icon`）                            |
| `add-data`             | string array | —                                              | PyInstaller `--add-data` 项（`src=dst`，Windows 自动转为 `;`，Unix 为 `:`） |
| `hidden-imports`       | string array | —                                              | PyInstaller `--hidden-import` 模块列表                             |
| `collect-all`          | string array | —                                              | PyInstaller `--collect-all` 包列表                                 |
| `enable-plugins`       | string array | —                                              | Nuitka `--enable-plugin` 插件列表（如 `pyside6`、`pyqt6`、`tk-inter`） |
| `include-packages`     | string array | —                                              | Nuitka `--include-package` 包列表                                  |
| `include-data-dirs`    | string array | —                                              | Nuitka `--include-data-dir=src=dst` 列表                           |
| `include-data-files`   | string array | —                                              | Nuitka `--include-data-files=src=dst` 列表                         |
| `app-bundle`           | bool         | `true`（macOS）                                | macOS 上向 Nuitka 传入 `--macos-create-app-bundle`                 |
| `extra-flags`          | string array | —                                              | 透传给 PyInstaller 或 Nuitka 的额外参数                            |
| `resources`            | array        | —                                              | 额外复制到暂存应用目录的资源文件或目录                             |
| `sign-identity`        | string       | `CODESIGN_IDENTITY` 环境变量                   | macOS 暂存 `.app` bundle 的签名身份                                |

返回[构建器总览](README.md)。
