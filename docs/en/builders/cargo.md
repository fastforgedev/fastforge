# Cargo Builder

English | [简体中文](../../zh-Hans/builders/cargo.md)

Cargo Builder builds native Rust desktop applications (such as [Rune](https://github.com/anomalyco/rune), GPUI, Iced, egui/eframe, Slint, and Dioxus Desktop) with `cargo build`, then stages the output into the layout expected by the platform packagers.

## Current Integration

| Platform | Build result                                          | Subsequent packaging                                                                          |
| -------- | ----------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| macOS    | Staged `<DisplayName>.app` bundle (`Contents/MacOS`, `Info.plist`, optional icon and `codesign`) | DMG, PKG, ZIP, `tar.gz`, and `custom` packagers |
| Windows  | Clean staging directory (`<bin>.exe` + resources)     | EXE, MSIX, ZIP, `tar.gz`, `direct`, and `custom` packagers                                    |
| Linux    | Clean staging directory (`<bin>` + resources)         | AppImage, DEB, RPM, Pacman, Flatpak, Nix, ZIP, `tar.gz`, `direct`, and `custom` packagers     |

When a project root contains `Cargo.toml` (and no `pubspec.yaml`), `fastforge package` and `fastforgedev/actions/package` automatically detect Cargo Builder on `macos`, `windows`, and `linux`. Platform inference also detects `Cargo.toml` and selects the current host desktop platform when `--platform` is omitted.

For Cargo projects, each target runs its own build, `flutter clean` is not run, and the package format is validated before building. Package metadata (`name`, `version`, `description`, `homepage`, `license`, and first `authors` entry as `maintainer`) is read from `cargo metadata` / `Cargo.toml`, with Rune bundle metadata (`[package.metadata.rune.bundle]` and `rune.toml` `[bundle]`) and `.fastforge/config.yaml` (`project:`) taking precedence in that order.

## Quick Start

Add an optional `.fastforge/config.yaml` at the project root for display name, app ID, and icon:

```yaml
project:
  display_name: My GPUI App
  app_id: dev.example.my-gpui-app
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

Pass optional Cargo build arguments through `build-args` in `fastforgedev/actions/package`:

```yaml
- name: Package desktop app
  uses: fastforgedev/actions/package
  with:
    platform: macos
    target: dmg
    output: dist/
    build-args: |
      {
        "package": "my-gpui-app",
        "bin": "my-app",
        "features": ["bundled-fonts"],
        "locked": true,
        "resources": ["assets/themes"]
      }
```

## Arguments

| Argument                 | Required | Description                                                                                             |
| ------------------------ | :------: | ------------------------------------------------------------------------------------------------------- |
| `manifest-path`          |    No    | Path to `Cargo.toml` (passed to `cargo metadata` and `cargo build`)                                     |
| `package`                |    No    | Workspace package name (`--package`); auto-detected for single-package or single-binary workspaces      |
| `bin`                    |    No    | Binary target name (`--bin`); falls back to `default-run`, sole binary target, or package name          |
| `target`                 |    No    | Rust target triple (`--target`, e.g. `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`)                  |
| `profile`                |    No    | Cargo profile; defaults to `release` (`--release`), otherwise passes `--profile <name>`                 |
| `features`               |    No    | Comma-separated string or array of feature names (`--features`)                                         |
| `all-features`           |    No    | Boolean (`--all-features`)                                                                              |
| `no-default-features`    |    No    | Boolean (`--no-default-features`)                                                                       |
| `locked`                 |    No    | Boolean (`--locked`)                                                                                    |
| `extra-flags`            |    No    | Array of additional `cargo build` flags                                                                 |
| `resources`              |    No    | Array of file/directory paths or `{ "src": "...", "dst": "..." }` entries copied into `Contents/Resources/` (macOS) or the staging root (Win/Linux); falls back to Rune `resources` when omitted |
| `info-plist`             |    No    | macOS only: custom `Info.plist` template path (otherwise `.fastforge/packaging/macos/Info.plist`, else generated) |
| `minimum-system-version` |    No    | macOS only: `LSMinimumSystemVersion` in generated `Info.plist` (default `11.0`, or `min_macos` / `13.0` for Rune apps) |
| `sign-identity`          |    No    | macOS only: `codesign` signing identity (also falls back to `CODESIGN_IDENTITY` env var)                |

## Rune (`rune.toml`) Integration

Fastforge automatically recognizes [Rune](https://github.com/anomalyco/rune) (`anomalyco/rune`) projects when `rune.toml`, `[package.metadata.rune]`, or a `rune` / `rune-ui` dependency is present, while continuing to route through Cargo Builder.

- **Automatic metadata reuse & precedence**: Fastforge reads Rune bundle settings from `Cargo.toml` (`[package.metadata.rune.bundle]`) and `rune.toml` (`[bundle]`), resolving metadata from lowest to highest precedence:
  `Cargo.toml [package]` < `Cargo.toml [package.metadata.rune.bundle]` < workspace `rune.toml [bundle]` < package sibling `rune.toml [bundle]` < `.fastforge/config.yaml` < explicit CLI / `build-args`.
  - `name` maps to `display_name`, `id` maps to `app_id`, and `icon` maps to `icon` (resolved relative to the config file directory).
- **macOS `Info.plist` & resources mapping**:
  - `LSMinimumSystemVersion` resolves as `build-args.minimum-system-version` > `rune.toml` `min_macos` > `Cargo.toml` `min_macos` > `13.0` (Rune default, instead of `11.0`).
  - `resources` (string paths, inline `{ src, dst }` tables, or `[[bundle.resources]]` / `[[package.metadata.rune.bundle.resources]]` tables) are staged automatically when `build-args.resources` is omitted.
  - `usage_descriptions` (merged per key, with `rune.toml` overriding `Cargo.toml`), `mic = true` (default `NSMicrophoneUsageDescription`), `camera = true` (default `NSCameraUsageDescription`), `copyright` (`NSHumanReadableCopyright`), and `category` (`LSApplicationCategoryType`) are emitted into generated macOS `Info.plist`.
- **Linux non-GTK dependencies**: Rune renders via Wayland/X11/Vulkan (`libxkbcommon`, `libwayland-client`) rather than GTK. Running `fastforge init` on a Rune project generates a non-GTK `.fastforge/packaging/linux/deb/control` (`Depends: ${shlibs:Depends}, libxkbcommon0, libwayland-client0`), or you can override `dependencies` in `linux/packaging/deb/make_config.yaml`.
- **Windows toolchain & console subsystem**: Use the MSVC toolchain (`x86_64-pc-windows-msvc`; MinGW GNU builds require `dlltool`), and include `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` in `src/main.rs` so release binaries launch without a console window.
- **Complementary to `rune bundle`**: Keep using `rune bundle` for quick local bundling (`.app`, `.dmg`, `.zip`, `.msix`, `.deb`, `.AppImage`) and add Fastforge when you need macOS `.pkg`, Windows Inno Setup `.exe`, Linux `.rpm` / `pacman` / `flatpak` / `nix`, macOS notarization (`--notarize`), automated publishing (GitHub Releases, App Store, Microsoft Store, Play Store, S3, AUR, etc.), `fastforge analyze`, or unified YAML workflows. `fastforge doctor` also surfaces Rune-specific environment hints, and `fastforge init` reuses `rune.toml` `name` / `id` without modifying `rune.toml`.

## Platform Details

- **macOS**: Cargo Builder assembles `<target_dir>/fastforge/macos/<arch>/<DisplayName>.app`. If `project.icon` points to a `.icns` file it is copied as `AppIcon.icns`; if it points to a `.png` file, `sips` and `iconutil` convert it automatically. Custom `Info.plist` templates support `${APP_NAME}`, `${APP_BINARY_NAME}`, `${APP_DISPLAY_NAME}`, `${APP_ID}`, `${APP_VERSION}`, `${BUILD_NAME}`, and `${BUILD_NUMBER}`. Combine with `--notarize` to notarize and staple the resulting `.dmg`, `.pkg`, or `.zip`.
- **Windows**: Compiled `<bin>.exe` and `resources` are staged under `<target_dir>/fastforge/windows/<arch>/`. Add `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` in `src/main.rs` so GUI apps do not open a console window in release builds.
- **Linux**: Compiled `<bin>` and `resources` are staged under `<target_dir>/fastforge/linux/<arch>/`. For non-GTK GUI apps (such as Rune, GPUI, or Iced), override `dependencies` in `linux/packaging/deb/make_config.yaml` or provide a raw `.fastforge/packaging/linux/deb/control` file if you do not want the default `libgtk-3-0` dependency.

## Fixtures

Reference fixtures for mainstream Rust GUI frameworks live under [`fixtures/`](../../../fixtures/):

- [`fixtures/cargo_app`](../../../fixtures/cargo_app/) (zero-dependency baseline)
- [`fixtures/rune_app`](../../../fixtures/rune_app/) (Rune)
- [`fixtures/gpui_app`](../../../fixtures/gpui_app/) (GPUI)
- [`fixtures/iced_app`](../../../fixtures/iced_app/) (Iced)
- [`fixtures/egui_app`](../../../fixtures/egui_app/) (egui / eframe)
- [`fixtures/slint_app`](../../../fixtures/slint_app/) (Slint)
- [`fixtures/dioxus_app`](../../../fixtures/dioxus_app/) (Dioxus Desktop)
