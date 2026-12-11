# Electron Builder

English | [简体中文](../../zh-Hans/builders/electron.md)

Electron Builder detects Electron desktop projects from `package.json`, runs the project's build script with the detected package manager (`pnpm`, `npm`, `yarn`, or `bun`) to produce an unpacked application directory (or `.app` bundle on macOS), and passes that output directly to Fastforge's native desktop packagers and signing/notarization flow.

## Current Integration

| Platform | Build result                                                                       | Subsequent packaging                                                                          |
| -------- | ---------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| macOS    | Unpacked `<ProductName>.app` bundle (with optional `codesign` and notarization)    | DMG, PKG, ZIP, `tar.gz`, and `custom` packagers                                               |
| Windows  | Unpacked application directory (`<ProductName>.exe`, `resources/app.asar`, DLLs)   | EXE, MSIX, ZIP, `tar.gz`, `direct`, and `custom` packagers                                    |
| Linux    | Unpacked application directory (`<name>`, `resources/app.asar`, shared libraries)  | AppImage, DEB, RPM, Pacman, Flatpak, Nix, ZIP, `tar.gz`, `direct`, and `custom` packagers     |

When a project root contains a `package.json` with `electron` in `dependencies`, `devDependencies`, or `optionalDependencies` (and no `pubspec.yaml`, `Cargo.toml`, or `go.mod`), `fastforge package` and `fastforgedev/actions/package` automatically select Electron Builder on `macos`, `windows`, and `linux`. Platform inference also detects Electron projects and selects the current host desktop platform when `--platform` is omitted.

## Package Manager and Script Detection

1. **Package manager**: resolved in order from `package-manager` build argument → `packageManager` field in `package.json` → lockfile (`pnpm-lock.yaml`, `yarn.lock`, `bun.lock`/`bun.lockb`, `package-lock.json`) → `npm`.
2. **Build script**: resolved in order from `script` build argument → platform-specific script (`package:mac`/`build:mac`/`dist:mac`, `package:win`/`build:win`/`dist:win`, `package:linux`/`build:linux`/`dist:linux`) → generic script (`package`, `pack`, `dist:dir`, `build:unpacked`, `build:dir`, `build`).
3. **Unpacked output**: resolved from `unpacked-dir` (or `output-dir`) build argument, or auto-discovered from standard Electron Forge / `@electron/packager` / `electron-builder --dir` locations (`dist/mac-arm64`, `dist/mac`, `dist/win-unpacked`, `dist/linux-unpacked`, `out/<app>-<os>-<arch>`, `release/...`).

## Quick Start

Add `.fastforge/config.yaml` at the project root for display name, app ID, description, and icon:

```yaml
project:
  display_name: My Electron App
  app_id: dev.example.my-electron-app
  description: Desktop application built with Electron
  icon: assets/icon.png
```

Ensure your `package.json` has a script that produces an unpacked bundle (for example `electron-builder --dir` or `electron-forge package`):

```json
{
  "name": "my-electron-app",
  "productName": "My Electron App",
  "version": "1.0.0",
  "scripts": {
    "package": "electron-builder --dir"
  },
  "devDependencies": {
    "electron": "^35.0.0"
  }
}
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

If you already built the unpacked directory in a previous step, pass `--skip-build` (and optionally `unpacked-dir=...`):

```sh
fastforge package --skip-build --targets dmg
```

## Workflow Usage

Pass optional Electron build arguments through `build-args` in `fastforgedev/actions/package`:

```yaml
- name: Package Electron desktop app
  uses: fastforgedev/actions/package
  with:
    platform: macos
    target: dmg
    output: dist/
    build-args: |
      {
        "package-manager": "pnpm",
        "script": "package:mac",
        "unpacked-dir": "out/My Electron App-darwin-arm64"
      }
```

## Arguments

| Argument          | Required | Description                                                                                                |
| ----------------- | :------: | ---------------------------------------------------------------------------------------------------------- |
| `package-json`    |    No    | Path to `package.json` (defaults to `package.json` in the current directory)                               |
| `package-manager` |    No    | Package manager override: `pnpm`, `npm`, `yarn`, or `bun` (auto-detected if omitted)                       |
| `script`          |    No    | Script name in `package.json` to run (auto-detected if omitted)                                            |
| `unpacked-dir`    |    No    | Path to the unpacked application directory or macOS `.app` bundle (auto-discovered if omitted)             |
| `bin`             |    No    | Main executable name (without `.exe` on Windows); auto-detected from the unpacked output when omitted      |
| `version`         |    No    | Explicit version override (also accepts `build-name`); falls back to `package.json` `version`, then `0.1.0` |
| `arch`            |    No    | Architecture hint (`arm64` or `x64`) used when choosing between multi-arch unpacked directories            |
| `skip-build`      |    No    | Boolean (default `false`): skip running the build script and package the existing unpacked output          |
| `extra-flags`     |    No    | Array of additional CLI flags forwarded to the build script                                                |
| `sign-identity`   |    No    | macOS only: `codesign` signing identity (also falls back to `CODESIGN_IDENTITY` env var)                   |

## Fixtures

A minimal reference fixture lives at [`fixtures/electron_app`](../../../fixtures/electron_app/).
