# Cargo Builder

[English](../../en/builders/cargo.md) | 简体中文

Cargo Builder 用于通过 `cargo build` 构建原生 Rust 桌面应用（如 [Rune](https://github.com/anomalyco/rune)、GPUI、Iced、egui/eframe、Slint、Dioxus Desktop 等），并将编译产物规整为各平台打包器期望的目录结构。

## 当前接入范围

| 平台    | 构建结果                                                                 | 后续打包                                                                              |
| ------- | ------------------------------------------------------------------------ | ------------------------------------------------------------------------------------- |
| macOS   | 组装后的 `<DisplayName>.app`（含 `Contents/MacOS`、`Info.plist`、可选图标与 `codesign`） | DMG、PKG、ZIP、`tar.gz` 和 `custom` 打包器 |
| Windows | 干净的暂存目录（`<bin>.exe` + 资源）                                     | EXE、MSIX、ZIP、`tar.gz`、`direct` 和 `custom` 打包器                                 |
| Linux   | 干净的暂存目录（`<bin>` + 资源）                                         | AppImage、DEB、RPM、Pacman、Flatpak、Nix、ZIP、`tar.gz`、`direct` 和 `custom` 打包器  |

当项目根目录包含 `Cargo.toml`（且不含 `pubspec.yaml`）时，`fastforge package` 和 `fastforgedev/actions/package` 在 `macos`、`windows` 和 `linux` 上会自动选择 Cargo Builder。省略 `--platform` 时，平台推断也会识别 `Cargo.toml` 并自动匹配当前宿主桌面平台。

对于 Cargo 项目，每个 target 单独构建，不执行 `flutter clean`，打包格式在构建前校验。应用元数据（`name`、`version`、`description`、`homepage`、`license` 以及 `authors` 的首项作为 `maintainer`）自动从 `cargo metadata` / `Cargo.toml` 读取，Rune 打包元数据（`[package.metadata.rune.bundle]` 与 `rune.toml` `[bundle]`）以及 `.fastforge/config.yaml` 中的 `project:` 字段依次具有更高优先级。

## 快速开始

在项目根目录可选地添加 `.fastforge/config.yaml`，配置显示名称、应用 ID 和图标：

```yaml
project:
  display_name: My GPUI App
  app_id: dev.example.my-gpui-app
  icon: assets/icon.png
```

随后直接在对应桌面系统上运行打包命令：

```sh
# macOS
fastforge package --targets dmg

# Windows
fastforge package --targets exe,zip

# Linux
fastforge package --targets deb,appimage
```

## 工作流用法

可在 `fastforgedev/actions/package` 中通过 `build-args` 传入可选的 Cargo 构建参数：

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

## 参数说明

| 参数                     | 必填 | 说明                                                                                              |
| ------------------------ | :--: | ------------------------------------------------------------------------------------------------- |
| `manifest-path`          |  否  | `Cargo.toml` 路径（透传给 `cargo metadata` 与 `cargo build`）                                     |
| `package`                |  否  | Workspace 包名（`--package`）；单包或单二进制 workspace 会自动推断                                |
| `bin`                    |  否  | 二进制目标名（`--bin`）；默认按 `default-run`、唯一 bin 目标、与包名同名依次回退                  |
| `target`                 |  否  | Rust 目标三元组（`--target`，如 `aarch64-apple-darwin`、`x86_64-pc-windows-msvc`）                |
| `profile`                |  否  | Cargo profile，默认 `release`（传 `--release`），否则传 `--profile <name>`                        |
| `features`               |  否  | 逗号分隔字符串或字符串数组（`--features`）                                                        |
| `all-features`           |  否  | 布尔值（`--all-features`）                                                                        |
| `no-default-features`    |  否  | 布尔值（`--no-default-features`）                                                                 |
| `locked`                 |  否  | 布尔值（`--locked`）                                                                              |
| `extra-flags`            |  否  | 额外 `cargo build` 参数数组                                                                       |
| `resources`              |  否  | 需随应用一起打包的文件/目录路径或 `{ "src": "...", "dst": "..." }` 对象数组（macOS 拷贝到 `Contents/Resources/`，Win/Linux 拷贝到暂存根目录）；省略时自动回退至 Rune `resources` |
| `info-plist`             |  否  | 仅 macOS：自定义 `Info.plist` 模板路径（默认读取 `.fastforge/packaging/macos/Info.plist`，否则自动生成） |
| `minimum-system-version` |  否  | 仅 macOS：自动生成 `Info.plist` 时的 `LSMinimumSystemVersion`（默认 `11.0`，Rune 应用默认回退 `min_macos` 或 `13.0`） |
| `sign-identity`          |  否  | 仅 macOS：`codesign` 签名身份（也可通过 `CODESIGN_IDENTITY` 环境变量提供）                        |

## Rune（`rune.toml`）集成

当项目包含 `rune.toml`、`[package.metadata.rune]` 或依赖 `rune` / `rune-ui` 时，Fastforge 会自动识别 [Rune](https://github.com/anomalyco/rune)（`anomalyco/rune`）项目，并继续通过 Cargo Builder 执行构建与打包。

- **自动复用元数据与优先级**：Fastforge 自动读取 `Cargo.toml` 的 `[package.metadata.rune.bundle]` 和 `rune.toml` 的 `[bundle]` 配置，优先级从低到高为：
  `Cargo.toml [package]` < `Cargo.toml [package.metadata.rune.bundle]` < 工作区根 `rune.toml [bundle]` < 包同级 `rune.toml [bundle]` < `.fastforge/config.yaml` < 显式 CLI / `build-args`。
  - `name` 映射为 `display_name`，`id` 映射为 `app_id`，`icon` 映射为 `icon`（位于子目录时相对配置文件所在目录解析）。
- **macOS `Info.plist` 与资源映射**：
  - `LSMinimumSystemVersion` 按 `build-args.minimum-system-version` > `rune.toml` `min_macos` > `Cargo.toml` `min_macos` > `13.0`（Rune 默认值，替代常规 Cargo 应用的 `11.0`）依次解析。
  - 省略 `build-args.resources` 时，自动复用 Rune 的 `resources`（支持字符串路径、内联 `{ src, dst }` 表或 `[[bundle.resources]]` / `[[package.metadata.rune.bundle.resources]]` 数组表）。
  - `usage_descriptions`（按键合并，`rune.toml` 覆盖 `Cargo.toml`）、`mic = true`（默认生成 `NSMicrophoneUsageDescription`）、`camera = true`（默认生成 `NSCameraUsageDescription`）、`copyright`（`NSHumanReadableCopyright`）以及 `category`（`LSApplicationCategoryType`）都会自动写入生成的 macOS `Info.plist`。
- **Linux 非 GTK 依赖说明**：Rune 使用 Wayland/X11/Vulkan（依赖 `libxkbcommon`、`libwayland-client`），而非 GTK。对 Rune 项目执行 `fastforge init` 且选择 Linux `deb` 时，会自动生成非 GTK 的 `.fastforge/packaging/linux/deb/control`（`Depends: ${shlibs:Depends}, libxkbcommon0, libwayland-client0`）；也可在 `linux/packaging/deb/make_config.yaml` 中自行覆写 `dependencies`。
- **Windows 工具链与子系统说明**：建议使用 MSVC 工具链（`x86_64-pc-windows-msvc`；若使用 MinGW GNU 工具链需准备 `dlltool`），并在 `src/main.rs` 顶部加入 `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`，避免 Release 模式弹出控制台窗口。
- **与 `rune bundle` 互补**：日常本地快速打包可继续使用 `rune bundle`（`.app`、`.dmg`、`.zip`、`.msix`、`.deb`、`.AppImage`）；当需要 macOS `.pkg`、Windows Inno Setup `.exe`、Linux `.rpm` / `pacman` / `flatpak` / `nix`、macOS 公证（`--notarize`）、多平台自动发布（GitHub Releases、App Store、Microsoft Store、Play Store、S3、AUR 等）、`fastforge analyze` 或统一的 YAML 工作流时，可直接使用 Fastforge。`fastforge doctor` 也会识别 Rune 项目并给出平台环境提示，`fastforge init` 会复用 `rune.toml` 中的 `name` / `id` 且不会覆盖 `rune.toml`。

## 平台说明

- **macOS**：Cargo Builder 在 `<target_dir>/fastforge/macos/<arch>/<DisplayName>.app` 下组装 `.app`。当 `project.icon` 指向 `.icns` 时直接复制为 `AppIcon.icns`，指向 `.png` 时自动通过 `sips` 和 `iconutil` 转换。自定义 `Info.plist` 模板支持 `${APP_NAME}`、`${APP_BINARY_NAME}`、`${APP_DISPLAY_NAME}`、`${APP_ID}`、`${APP_VERSION}`、`${BUILD_NAME}`、`${BUILD_NUMBER}` 变量替换。配合 `--notarize` 可对产出的 `.dmg`、`.pkg`、`.zip` 进行公证并装订票据。
- **Windows**：编译出的 `<bin>.exe` 与 `resources` 暂存于 `<target_dir>/fastforge/windows/<arch>/`。建议在 `src/main.rs` 顶部添加 `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`，避免 Release GUI 应用启动时弹出控制台窗口。
- **Linux**：编译出的 `<bin>` 与 `resources` 暂存于 `<target_dir>/fastforge/linux/<arch>/`。对于非 GTK 的 GUI 应用（如 Rune、GPUI、Iced），如不需要默认的 `libgtk-3-0` 依赖，可在 `linux/packaging/deb/make_config.yaml` 中覆写 `dependencies` 或提供原始 `.fastforge/packaging/linux/deb/control`。

## 示例 Fixtures

[`fixtures/`](../../../fixtures/) 下提供了主流 Rust GUI 框架的最小可运行示例：

- [`fixtures/cargo_app`](../../../fixtures/cargo_app/)（零依赖基准项目）
- [`fixtures/rune_app`](../../../fixtures/rune_app/)（Rune）
- [`fixtures/gpui_app`](../../../fixtures/gpui_app/)（GPUI）
- [`fixtures/iced_app`](../../../fixtures/iced_app/)（Iced）
- [`fixtures/egui_app`](../../../fixtures/egui_app/)（egui / eframe）
- [`fixtures/slint_app`](../../../fixtures/slint_app/)（Slint）
- [`fixtures/dioxus_app`](../../../fixtures/dioxus_app/)（Dioxus Desktop）
