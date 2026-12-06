# Electron 构建器

[English](../../en/builders/electron.md) | 简体中文

Electron Builder 从 `package.json` 自动探测 Electron 桌面项目，使用探测到的包管理器（`pnpm`、`npm`、`yarn` 或 `bun`）执行项目构建脚本产出 unpacked 应用目录（macOS 为 `.app` 包），并直接交由 Fastforge 原生桌面打包器与签名/公证流程完成分发打包。

## 当前接入状态

| 平台    | 构建结果                                                                 | 后续打包支持                                                                         |
| ------- | ------------------------------------------------------------------------ | ------------------------------------------------------------------------------------ |
| macOS   | Unpacked `<ProductName>.app` 应用包（支持可选 `codesign` 与公证）        | DMG、PKG、ZIP、`tar.gz` 与 `custom` 打包器                                           |
| Windows | Unpacked 应用目录（`<ProductName>.exe`、`resources/app.asar`、DLL 等） | EXE、MSIX、ZIP、`tar.gz`、`direct` 与 `custom` 打包器                                |
| Linux   | Unpacked 应用目录（`<name>`、`resources/app.asar`、动态库等）            | AppImage、DEB、RPM、Pacman、Flatpak、Nix、ZIP、`tar.gz`、`direct` 与 `custom` 打包器 |

当项目根目录存在包含 `electron` 依赖（`dependencies`、`devDependencies` 或 `optionalDependencies`）的 `package.json`（且不含 `pubspec.yaml`、`Cargo.toml` 或 `go.mod`）时，`fastforge package` 与 `fastforgedev/actions/package` 会在 `macos`、`windows` 和 `linux` 上自动选择 Electron Builder。省略 `--platform` 时，平台推断也会识别 Electron 项目并选择当前宿主桌面平台。

## 包管理器、脚本与产物探测

1. **包管理器**：按顺序从 `package-manager` 构建参数 → `package.json` 的 `packageManager` 字段 → 锁文件（`pnpm-lock.yaml`、`yarn.lock`、`bun.lock`/`bun.lockb`、`package-lock.json`）→ `npm` 解析。
2. **构建脚本**：按顺序从 `script` 构建参数 → 平台专属脚本（`package:mac`/`build:mac`/`dist:mac`、`package:win`/`build:win`/`dist:win`、`package:linux`/`build:linux`/`dist:linux`）→ 通用脚本（`package`、`pack`、`dist:dir`、`build:unpacked`、`build:dir`、`build`）解析。
3. **Unpacked 产物目录**：优先使用 `unpacked-dir`（或 `output-dir`）构建参数；未指定时自动扫描 Electron Forge、`@electron/packager` 与 `electron-builder --dir` 的常见输出目录（`dist/mac-arm64`、`dist/mac`、`dist/win-unpacked`、`dist/linux-unpacked`、`out/<app>-<os>-<arch>`、`release/...`）。

## 快速开始

在项目根目录添加 `.fastforge/config.yaml` 配置展示名称、应用 ID、描述与图标：

```yaml
project:
  display_name: My Electron App
  app_id: dev.example.my-electron-app
  description: Desktop application built with Electron
  icon: assets/icon.png
```

确认 `package.json` 中包含产出 unpacked 目录的脚本（例如 `electron-builder --dir` 或 `electron-forge package`）：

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

随后按当前桌面系统直接打包：

```sh
# macOS
fastforge package --targets dmg

# Windows
fastforge package --targets exe,zip

# Linux
fastforge package --targets deb,appimage
```

如果前一步已经生成了 unpacked 目录，可直接传入 `--skip-build`（以及可选的 `unpacked-dir=...`）：

```sh
fastforge package --skip-build --targets dmg
```

## 工作流用法

在 `fastforgedev/actions/package` 中通过 `build-args` 传入可选参数：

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

## 构建参数

| 参数              | 必填 | 说明                                                                                      |
| ----------------- | :--: | ----------------------------------------------------------------------------------------- |
| `package-json`    |  否  | `package.json` 路径（默认为当前目录的 `package.json`）                                    |
| `package-manager` |  否  | 显式指定包管理器：`pnpm`、`npm`、`yarn` 或 `bun`（默认自动探测）                          |
| `script`          |  否  | `package.json` 中要执行的脚本名（默认自动探测）                                           |
| `unpacked-dir`    |  否  | unpacked 应用目录或 macOS `.app` 包路径（默认自动探测）                                   |
| `bin`             |  否  | 主可执行文件名（Windows 不含 `.exe`）；未指定时自动从 unpacked 产物中探测                 |
| `version`         |  否  | 显式版本覆盖（也支持 `build-name`）；否则回退到 `package.json` 的 `version`，默认 `0.1.0` |
| `arch`            |  否  | 架构提示（`arm64` 或 `x64`），用于在多架构 unpacked 目录中优先选择                        |
| `skip-build`      |  否  | 布尔值（默认 `false`）：跳过构建脚本，直接打包已有 unpacked 产物                          |
| `extra-flags`     |  否  | 追加到构建脚本的额外命令行参数数组                                                        |
| `sign-identity`   |  否  | 仅 macOS：`codesign` 签名身份（也可通过环境变量 `CODESIGN_IDENTITY` 提供）                |

## 示例 Fixture

最小参考工程位于 [`fixtures/electron_app`](../../../fixtures/electron_app/)。
