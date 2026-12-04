# Go Builder

English | [简体中文](../../zh-Hans/builders/go.md)

Go Builder builds native Go desktop applications (such as Fyne, Gio, Wails, and Ebitengine) with `go build`, then stages the output through the shared desktop staging layer into the layout expected by the platform packagers.

## Current Integration

| Platform | Build result                                                                                          | Subsequent packaging                                                                          |
| -------- | ----------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| macOS    | Staged `<DisplayName>.app` bundle (`Contents/MacOS`, `Info.plist`, optional icon and `codesign`)      | DMG, PKG, ZIP, `tar.gz`, and `custom` packagers                                               |
| Windows  | Clean staging directory (`<bin>.exe` + resources)                                                     | EXE, MSIX, ZIP, `tar.gz`, `direct`, and `custom` packagers                                    |
| Linux    | Clean staging directory (`<bin>` + resources)                                                         | AppImage, DEB, RPM, Pacman, Flatpak, Nix, ZIP, `tar.gz`, `direct`, and `custom` packagers     |

When a project root contains `go.mod` (and no `pubspec.yaml` or `Cargo.toml`), `fastforge package` and `fastforgedev/actions/package` automatically detect Go Builder on `macos`, `windows`, and `linux`. Platform inference also detects `go.mod` and selects the current host desktop platform when `--platform` is omitted.

Because `go.mod` does not declare a version, Go Builder resolves the app version in order: the `version` build argument → the latest git tag (`git describe --tags --abbrev=0`, stripping any leading `v`) → `0.1.0`. The app and binary names default to the `package` subpackage name (when building e.g. `./cmd/my-app`) or the last non-version segment of the `module` path in `go.mod`.

## Quick Start

Add `.fastforge/config.yaml` at the project root for display name, app ID, description, and icon:

```yaml
project:
  display_name: My Go App
  app_id: dev.example.my-go-app
  description: Desktop application built with Go
  icon: assets/icon.png
```

Then package for the current desktop OS:

```sh
# macOS
fastforge package --targets dmg

# Windows
fastforge package --targets exe,zip

# Linux
fastforge package --targets deb,appimage
```

## Workflow Usage

Pass optional Go build arguments through `build-args` in `fastforgedev/actions/package`:

```yaml
- name: Package Go desktop app
  uses: fastforgedev/actions/package
  with:
    platform: windows
    target: exe
    output: dist/
    build-args: |
      {
        "package": "./cmd/my-app",
        "version": "1.2.0",
        "tags": ["production"],
        "ldflags": "-s -w",
        "resources": ["assets/themes"]
      }
```

## Arguments

| Argument                 | Required | Description                                                                                             |
| ------------------------ | :------: | ------------------------------------------------------------------------------------------------------- |
| `mod-file`               |    No    | Path to `go.mod` (defaults to `go.mod` in the current directory)                                        |
| `package`                |    No    | Go package path passed to `go build` (defaults to `.`)                                                  |
| `bin`                    |    No    | Output executable name (without `.exe` on Windows); defaults to the package or module name              |
| `version`                |    No    | Explicit version string; falls back to `git describe --tags --abbrev=0`, then `0.1.0`                   |
| `tags`                   |    No    | Comma-separated string or array of build tags (`-tags`)                                                 |
| `ldflags`                |    No    | Linker flags string (`-ldflags`)                                                                        |
| `windows-gui`            |    No    | Windows only: append `-H=windowsgui` to `-ldflags` so GUI apps do not open a console (default `true`)   |
| `trimpath`               |    No    | Boolean (`-trimpath`, default `true`)                                                                   |
| `cgo`                    |    No    | Boolean setting `CGO_ENABLED` (`1` or `0`)                                                              |
| `goos`, `goarch`         |    No    | Optional `GOOS` / `GOARCH` overrides                                                                    |
| `extra-flags`            |    No    | Array of additional `go build` flags                                                                    |
| `resources`              |    No    | Array of file or directory paths copied into `Contents/Resources/` (macOS) or the staging root (Win/Linux) |
| `info-plist`             |    No    | macOS only: custom `Info.plist` template path (otherwise `.fastforge/packaging/macos/Info.plist`, else generated) |
| `minimum-system-version` |    No    | macOS only: `LSMinimumSystemVersion` in generated `Info.plist` (default `11.0`)                         |
| `sign-identity`          |    No    | macOS only: `codesign` signing identity (also falls back to `CODESIGN_IDENTITY` env var)                |

## Platform Details

- **macOS**: Assembles `build/fastforge/macos/<arch>/<DisplayName>.app` using the same staging pipeline as [Cargo Builder](cargo.md) (including `.icns` / `.png` icon handling, `Info.plist` template rendering, `codesign`, and `--notarize`).
- **Windows**: Stages `<bin>.exe` and `resources` under `build/fastforge/windows/<arch>/`. `-H=windowsgui` is added automatically unless `windows-gui: false` is set or `-H=` is already present in `ldflags`.
- **Linux**: Stages `<bin>` and `resources` under `build/fastforge/linux/<arch>/`.

## Fixtures

Reference fixtures for mainstream Go GUI frameworks live under [`fixtures/`](../../../fixtures/):

- [`fixtures/go_app`](../../../fixtures/go_app/) (zero-dependency baseline)
- [`fixtures/fyne_app`](../../../fixtures/fyne_app/) (Fyne)
- [`fixtures/gio_app`](../../../fixtures/gio_app/) (Gio)
- [`fixtures/ebitengine_app`](../../../fixtures/ebitengine_app/) (Ebitengine)
- [`fixtures/wails_app`](../../../fixtures/wails_app/) (Wails v3)
