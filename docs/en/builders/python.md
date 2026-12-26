# Python Builder

English | [简体中文](../../zh-Hans/builders/python.md)

Python Builder packages Python desktop applications (PySide6, PyQt6, Tkinter, CustomTkinter, wxPython, AI desktop clients, etc.) into standalone directories using **PyInstaller** (`--onedir`) or **Nuitka** (`--standalone`), then stages them for Fastforge's macOS, Windows, and Linux packagers.

## Current Integration

| Platform | Build result                                                                                | Subsequent packaging                                                                          |
| -------- | ------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| macOS    | Native or wrapped `<DisplayName>.app` bundle (with `Info.plist`, icon, optional `codesign`) | DMG, PKG, ZIP, `tar.gz`, and `custom` packagers                                               |
| Windows  | Standalone application directory (`<bin>.exe` + embedded Python runtime & libraries)        | EXE, MSIX, ZIP, `tar.gz`, `direct`, and `custom` packagers                                    |
| Linux    | Standalone application directory (`<bin>` + embedded Python runtime & libraries)            | AppImage, DEB, RPM, Pacman, Flatpak, Nix, ZIP, `tar.gz`, `direct`, and `custom` packagers     |

When a project root contains `pyproject.toml` or `setup.py`, `fastforge package` and `fastforgedev/actions/package` automatically detect Python Builder on `macos`, `windows`, and `linux`. Local virtual environments (`.venv/` or `venv/`, or `VIRTUAL_ENV`) are preferred automatically over the global Python interpreter.

Backend selection defaults to `pyinstaller` unless `nuitka` is declared in `pyproject.toml` (or explicitly chosen via `backend: nuitka`).

## Quick Start

Add `.fastforge/config.yaml` at the project root:

```yaml
project:
  display_name: My Python App
  app_id: dev.example.my-python-app
  description: Desktop application built with Python
  icon: assets/icon.png
```

Then package for the current desktop OS:

```sh
# macOS (PyInstaller default)
fastforge package --targets dmg

# Windows with Nuitka
fastforge package --targets exe --flutter-build-args backend=nuitka,entry=main.py

# Linux
fastforge package --targets deb,appimage
```

## Build Arguments

| Argument             | Type         | Default                            | Description                                                                   |
| -------------------- | ------------ | ---------------------------------- | ----------------------------------------------------------------------------- |
| `backend`            | string       | auto (`pyinstaller` or `nuitka`)   | Standalone compiler backend: `pyinstaller` or `nuitka`                        |
| `entry` / `entrypoint` | string     | `main.py` / `app.py` / `__main__.py` | Python entry script path                                                    |
| `spec`               | string       | —                                  | Existing PyInstaller `.spec` file (used directly instead of generated flags)  |
| `python`             | string       | `.venv` -> `VIRTUAL_ENV` -> `python3`/`python` | Python interpreter executable                                     |
| `pyproject`          | string       | `pyproject.toml`                   | Explicit path to `pyproject.toml`                                             |
| `bin` / `name`       | string       | project name                       | Output executable name (without `.exe`)                                       |
| `version`            | string       | `pyproject.toml` / `setup.py`      | Version override                                                              |
| `console`            | bool         | `false`                            | Keep console window enabled (`false` passes `--windowed` / disables console)  |
| `icon`               | string       | `project.icon`                     | Icon passed to PyInstaller (`--icon`)                                         |
| `add-data`           | string array | —                                  | PyInstaller `--add-data` pairs (`src=dst`, converted to `;` on Windows / `:` on Unix) |
| `hidden-imports`     | string array | —                                  | PyInstaller `--hidden-import` module names                                    |
| `collect-all`        | string array | —                                  | PyInstaller `--collect-all` packages                                          |
| `enable-plugins`     | string array | —                                  | Nuitka `--enable-plugin` names (e.g. `pyside6`, `pyqt6`, `tk-inter`)          |
| `include-packages`   | string array | —                                  | Nuitka `--include-package` names                                              |
| `include-data-dirs`  | string array | —                                  | Nuitka `--include-data-dir=src=dst` entries                                   |
| `include-data-files` | string array | —                                  | Nuitka `--include-data-files=src=dst` entries                                 |
| `app-bundle`         | bool         | `true` (macOS)                     | Pass `--macos-create-app-bundle` to Nuitka on macOS                           |
| `extra-flags`        | string array | —                                  | Additional raw flags passed to PyInstaller or Nuitka                          |
| `resources`          | array        | —                                  | Extra files or directories copied into the staged app                         |
| `sign-identity`      | string       | `CODESIGN_IDENTITY` env            | macOS signing identity for the staged `.app` bundle                           |

Return to the [builder overview](README.md).
