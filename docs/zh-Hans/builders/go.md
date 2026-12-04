# Go Builder

[English](../../en/builders/go.md) | 简体中文

Go Builder 用于通过 `go build` 构建原生 Go 桌面应用（如 Fyne、Gio、Wails、Ebitengine 等），并通过共享的桌面规整层将产物组装为各平台打包器期望的目录结构。

## 当前接入范围

| 平台    | 构建结果                                                                 | 后续打包                                                                              |
| ------- | ------------------------------------------------------------------------ | ------------------------------------------------------------------------------------- |
| macOS   | 组装后的 `<DisplayName>.app`（含 `Contents/MacOS`、`Info.plist`、可选图标与 `codesign`） | DMG、PKG、ZIP、`tar.gz` 和 `custom` 打包器 |
| Windows | 干净的暂存目录（`<bin>.exe` + 资源）                                     | EXE、MSIX、ZIP、`tar.gz`、`direct` 和 `custom` 打包器                                 |
| Linux   | 干净的暂存目录（`<bin>` + 资源）                                         | AppImage、DEB、RPM、Pacman、Flatpak、Nix、ZIP、`tar.gz`、`direct` 和 `custom` 打包器  |

当项目根目录包含 `go.mod`（且不含 `pubspec.yaml` 或 `Cargo.toml`）时，`fastforge package` 和 `fastforgedev/actions/package` 在 `macos`、`windows` 和 `linux` 上会自动选择 Go Builder。省略 `--platform` 时，平台推断也会识别 `go.mod` 并自动匹配当前宿主桌面平台。

由于 `go.mod` 不包含版本字段，Go Builder 按以下顺序解析版本：`version` 构建参数 → 最新 git tag（`git describe --tags --abbrev=0`，自动去除前缀 `v`）→ `0.1.0`。应用名与可执行文件名默认取 `package` 子包名（如 `./cmd/my-app`）或 `go.mod` 中 `module` 路径的最后一个非主版本段。

## 快速开始

在项目根目录添加 `.fastforge/config.yaml`，配置显示名称、应用 ID、简介和图标：

```yaml
project:
  display_name: My Go App
  app_id: dev.example.my-go-app
  description: Desktop application built with Go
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

可在 `fastforgedev/actions/package` 中通过 `build-args` 传入可选的 Go 构建参数：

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

## 参数说明

| 参数                     | 必填 | 说明                                                                                              |
| ------------------------ | :--: | ------------------------------------------------------------------------------------------------- |
| `mod-file`               |  否  | `go.mod` 路径（默认当前目录的 `go.mod`）                                                          |
| `package`                |  否  | 传给 `go build` 的包路径（默认 `.`）                                                              |
| `bin`                    |  否  | 输出可执行文件名（Windows 不含 `.exe`）；默认取子包名或 module 名                                 |
| `version`                |  否  | 显式版本号；未提供时依次回退到 `git describe --tags --abbrev=0` 与 `0.1.0`                        |
| `tags`                   |  否  | 逗号分隔字符串或构建标签数组（`-tags`）                                                           |
| `ldflags`                |  否  | 链接器参数字符串（`-ldflags`）                                                                    |
| `windows-gui`            |  否  | 仅 Windows：自动向 `-ldflags` 追加 `-H=windowsgui` 隐藏控制台黑框（默认 `true`）                  |
| `trimpath`               |  否  | 布尔值（`-trimpath`，默认 `true`）                                                                |
| `cgo`                    |  否  | 布尔值，设置 `CGO_ENABLED`（`1` 或 `0`）                                                          |
| `goos`、`goarch`         |  否  | 可选 `GOOS` / `GOARCH` 覆盖                                                                       |
| `extra-flags`            |  否  | 额外 `go build` 参数数组                                                                          |
| `resources`              |  否  | 需随应用一起打包的文件或目录路径数组（macOS 拷贝到 `Contents/Resources/`，Win/Linux 拷贝到暂存根目录） |
| `info-plist`             |  否  | 仅 macOS：自定义 `Info.plist` 模板路径（默认读取 `.fastforge/packaging/macos/Info.plist`，否则自动生成） |
| `minimum-system-version` |  否  | 仅 macOS：自动生成 `Info.plist` 时的 `LSMinimumSystemVersion`（默认 `11.0`）                      |
| `sign-identity`          |  否  | 仅 macOS：`codesign` 签名身份（也可通过 `CODESIGN_IDENTITY` 环境变量提供）                        |

## 平台说明

- **macOS**：在 `build/fastforge/macos/<arch>/<DisplayName>.app` 下组装 `.app`，与 [Cargo Builder](cargo.md) 共享同一套桌面规整链路（含 `.icns`/`.png` 图标处理、`Info.plist` 模板渲染、`codesign` 与 `--notarize`）。
- **Windows**：将 `<bin>.exe` 与 `resources` 暂存于 `build/fastforge/windows/<arch>/`。默认自动追加 `-H=windowsgui`，除非显式设置 `windows-gui: false` 或 `ldflags` 中已指定 `-H=`。
- **Linux**：将 `<bin>` 与 `resources` 暂存于 `build/fastforge/linux/<arch>/`。

## 示例 Fixtures

[`fixtures/`](../../../fixtures/) 下提供了主流 Go GUI 框架的最小可运行示例：

- [`fixtures/go_app`](../../../fixtures/go_app/)（零依赖基准项目）
- [`fixtures/fyne_app`](../../../fixtures/fyne_app/)（Fyne）
- [`fixtures/gio_app`](../../../fixtures/gio_app/)（Gio）
- [`fixtures/ebitengine_app`](../../../fixtures/ebitengine_app/)（Ebitengine）
- [`fixtures/wails_app`](../../../fixtures/wails_app/)（Wails v3）
