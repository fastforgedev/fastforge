<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./apps/docs/public/brand-lockup.svg">
  <img alt="Fastforge" src="./apps/docs/public/brand-lockup.svg" width="480">
</picture>

# Fastforge <sub>原 Flutter Distributor</sub>

[![GitHub Release][release-image]][release-url] [![pub version][pub-image]][pub-url] [![Discord][discord-image]][discord-url] [![All Contributors][all-contributors-image]](#贡献者)

[release-image]: https://img.shields.io/github/v/release/fastforgedev/fastforge?style=flat-square
[release-url]: https://github.com/fastforgedev/fastforge/releases/latest
[pub-image]: https://img.shields.io/pub/v/fastforge.svg?style=flat-square&label=dart%20cli
[pub-url]: https://pub.dev/packages/fastforge
[discord-image]: https://img.shields.io/discord/884679008049037342.svg?style=flat-square
[discord-url]: https://discord.gg/zPa6EZ2jqb
[all-contributors-image]: https://img.shields.io/github/all-contributors/fastforgedev/fastforge?color=ee8449&style=flat-square

让每一个应用更快抵达用户 — 用一套清晰的配置完成构建、打包与发布。覆盖主流分发格式和应用市场，也能自然融入团队的 CI/CD 流程。

> [!NOTE]
> **Fastforge 0.7.0（Rust 原生 CLI）：** Fastforge 现已作为基于 [Rust](https://www.rust-lang.org/) 的独立原生二进制正式发布，运行时零 Dart SDK 依赖。新项目配置统一放在 `.fastforge/`，自动化流程使用[本地工作流](docs/zh-Hans/workflows.md)。旧版 Dart CLI（`distribute_options.yaml` / `release`）继续保留以维持兼容，详见[旧版文档](https://legacy.fastforge.dev/zh)。

---

[English](./README.md) | 简体中文

---

## 文档

- [官网与在线文档](https://fastforge.dev/zh/docs)（[仓库内 Markdown](docs/zh-Hans/README.md)）
- [旧版 Dart CLI 文档](https://legacy.fastforge.dev/zh)

## 主要特性

- 🚀 **多技术栈构建**：支持 Flutter、原生 Android（Gradle）、iOS/macOS（Xcode）、Windows（.NET / WinUI 3）及自定义构建
- 📦 **一站式打包**：覆盖 Android、iOS、OpenHarmony、Linux、macOS、Windows 和 Web 的主流分发格式
- 🌍 **多平台发布**：支持 App Store、Google Play、AppGallery、Firebase、GitHub/Gitea Releases、AUR、APT/Pacman 软件源、S3/OSS/COS、蒲公英、FIR、Vercel 等
- 🔄 **本地工作流与远程主机**：通过 `.fastforge/workflows/` 编排可复用的 YAML 工作流，支持本地、CI/CD 及 SSH 远程主机构建（`fastforge host`）
- 🔍 **产物分析与商店管理**：内置 `.apk`、`.aab`、`.ipa`、`.dmg`、`.app` 分析（`fastforge analyze`）与商店元数据管理

### 支持的构建器

- [Flutter](docs/zh-Hans/builders/flutter.md)（Android、iOS、OpenHarmony、Linux、macOS、Windows、Web）
- [Gradle](docs/zh-Hans/builders/gradle.md)（Android）
- [Xcode](docs/zh-Hans/builders/xcode.md)（iOS、macOS，含 CrossXcodeBuild）
- [.NET](docs/zh-Hans/builders/dotnet.md)（Windows / WinUI 3）
- [自定义](docs/zh-Hans/building.md)构建命令

### 支持的打包格式

- **Android**: [AAB](docs/zh-Hans/packagers/android.md#aab), [APK](docs/zh-Hans/packagers/android.md#apk)
- **iOS**: [IPA](docs/zh-Hans/packagers/ios.md#ipa)
- **OpenHarmony**: [HAP](docs/zh-Hans/packagers/ohos.md), [APP](docs/zh-Hans/packagers/ohos.md)
- **Linux**: [AppImage](docs/zh-Hans/packagers/linux.md#appimage), [DEB](docs/zh-Hans/packagers/linux.md#deb), [RPM](docs/zh-Hans/packagers/linux.md#rpm), [Pacman](docs/zh-Hans/packagers/linux.md#pacman), [Flatpak](docs/zh-Hans/packagers/linux.md#flatpak), [Nix](docs/zh-Hans/packagers/linux.md#nix), [ZIP](docs/zh-Hans/packagers/linux.md#zip-和-direct), [tar.gz](docs/zh-Hans/packagers/tar-gz.md)
- **macOS**: [DMG](docs/zh-Hans/packagers/macos.md#dmg), [PKG](docs/zh-Hans/packagers/macos.md#pkg), [ZIP](docs/zh-Hans/packagers/macos.md#zip), [tar.gz](docs/zh-Hans/packagers/tar-gz.md)
- **Windows**: [EXE](docs/zh-Hans/packagers/windows.md#exe), [MSIX](docs/zh-Hans/packagers/windows.md#msix), [ZIP](docs/zh-Hans/packagers/windows.md#zip-和-direct), [tar.gz](docs/zh-Hans/packagers/tar-gz.md)
- **Web**: [ZIP](docs/zh-Hans/packagers/web.md), [tar.gz](docs/zh-Hans/packagers/tar-gz.md)
- **任意平台**: [custom](docs/zh-Hans/packaging.md#自定义格式) 自定义打包命令；Linux、Windows 和 Web 还支持 `direct`（未打包的构建输出）

### 支持的分发平台

- [App Store](docs/zh-Hans/publishers/appstore.md)
- [AppGallery](docs/zh-Hans/publishers/appgallery.md)
- [Firebase](docs/zh-Hans/publishers/firebase.md)
- [Firebase Hosting](docs/zh-Hans/publishers/firebase.md#firebase-hosting)
- [FIR](docs/zh-Hans/publishers/fir.md)
- [GitHub Releases](docs/zh-Hans/publishers/github.md)
- [Gitea / Forgejo Releases](docs/zh-Hans/publishers/gitea.md)
- [蒲公英](docs/zh-Hans/publishers/pgyer.md)
- [Play Store](docs/zh-Hans/publishers/playstore.md)
- [Vercel](docs/zh-Hans/publishers/vercel.md)
- [APT 与 Pacman 软件源](docs/zh-Hans/publishers/repositories.md)
- [AUR](docs/zh-Hans/publishers/aur.md)
- 对象存储：[S3 / MinIO](docs/zh-Hans/publishers/s3.md#s3--minio)、[七牛云](docs/zh-Hans/publishers/s3.md#七牛云)、[阿里云 OSS](docs/zh-Hans/publishers/s3.md#阿里云-oss)、[腾讯云 COS](docs/zh-Hans/publishers/s3.md#腾讯云-cos)
- [自定义](docs/zh-Hans/publishers/custom.md) shell 命令

## 安装

**macOS & Linux：**

```bash
curl -fsSL https://fastforge.dev/install.sh | sh
```

**Windows（PowerShell）：**

```powershell
iwr https://fastforge.dev/install.ps1 | iex
```

验证安装（后续可通过 `fastforge upgrade` 升级）：

```bash
fastforge --version
```

指定版本安装、手动下载与卸载请见[安装指南](docs/zh-Hans/installation.md)。如需使用旧版 Dart CLI，请参阅 [legacy.fastforge.dev](https://legacy.fastforge.dev/zh)。

## 快速开始

### 直接打包与发布

```bash
# 打包 Android APK 或 AAB
fastforge package --platform android --target apk

# 打包 macOS DMG
fastforge package --platform macos --target dmg

# 发布已有产物
fastforge publish --path dist/your-app-1.0.0+1-android.apk --target github
```

### 使用本地工作流自动化

在项目根目录创建 `.fastforge/workflows/release.yml`：

```yaml
name: Release Android

on:
  workflow_dispatch:
    inputs:
      flavor:
        description: Build flavor
        default: production

jobs:
  package:
    name: Package Android app
    steps:
      - name: Create APK
        uses: fastforge/package
        with:
          platform: android
          target: apk
          output: dist/
          build-args: '{"flavor":"${{ inputs.flavor }}"}'
```

本地运行工作流：

```bash
fastforge workflow run .fastforge/workflows/release.yml
```

完整用法见[快速开始](docs/zh-Hans/getting-started.md)与[本地工作流](docs/zh-Hans/workflows.md)。

## CLI 命令

```bash
# 构建并打包应用
fastforge package --platform android --target apk

# 发布应用包到分发平台或商店
fastforge publish --path dist/app.apk --target pgyer

# 运行本地工作流
fastforge workflow run .fastforge/workflows/release.yml

# 分析应用产物（.apk、.aab、.ipa、.dmg、.app）
fastforge analyze dist/app.apk

# 在远程主机上通过 SSH 构建或运行
fastforge host list
```

更多命令与参数见 [CLI 参考](docs/zh-Hans/cli.md) 和[远程主机](docs/zh-Hans/remote-hosts.md)。

## 示例项目

Fastforge 包含多个示例项目，帮助您快速上手：

- **[hello_world](https://github.com/fastforgedev/fastforge/tree/main/examples/hello_world)** - 演示核心功能的基础示例。
- **[multiple_flavors](https://github.com/fastforgedev/fastforge/tree/main/examples/multiple_flavors)** - 展示如何配置多种应用风格的示例。
- **[custom_binary_name](https://github.com/fastforgedev/fastforge/tree/main/examples/custom_binary_name)** - 展示如何自定义二进制输出名称的示例。
- **[desktop_flavors](https://github.com/fastforgedev/fastforge/tree/main/examples/desktop_flavors)** - 展示 Windows 与 Linux 桌面端 flavor 配置的示例。

## CI/CD 集成

Fastforge 可直接集成到 GitHub Actions 等 CI/CD 流程中：

```yaml
jobs:
  build-and-publish:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: subosito/flutter-action@v2
      - name: Install Fastforge
        run: curl -fsSL https://fastforge.dev/install.sh | sh
      - name: Package APK
        run: fastforge --no-version-check package --platform android --target apk
      - name: Publish to GitHub Releases
        run: fastforge --no-version-check publish --path dist/*.apk --target github
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
```

更详细的 CI/CD 与发布配置请查阅[在线文档](https://fastforge.dev/zh/docs)。

## 谁在使用？

- [比译](https://biyidev.com/) - 一个便捷的翻译和词典应用。
- [钱迹](https://qianjiapp.com/) - 一款纯粹记账的应用。
- [Airclap](https://airclap.app/) - 任何文件，任意设备，随意发送。简单好用的跨平台高速文件传输 APP。

## 参与贡献

- **Rust 原生 CLI 与核心 crate**（`apps/cli/`、`crates/`）：需要支持 Rust 2024 edition 的 stable 工具链。
- **旧版 Dart 包**（`packages/`）：开发和 CI 使用 Flutter 3.47.6 稳定版及其自带的 Dart 3.13.5 SDK（详见 [ci.yml](.github/workflows/ci.yml)）。

仓库结构、环境配置与验证命令见 [AGENTS.md](AGENTS.md)。

欢迎贡献代码！如果您想帮助改进 Fastforge：

1. Fork 仓库
2. 创建您的特性分支 (`git checkout -b feature/amazing-feature`)
3. 提交您的更改 (`git commit -m '添加一些很棒的特性'`)
4. 推送到分支 (`git push origin feature/amazing-feature`)
5. 创建一个 Pull Request

请确保适当更新测试并遵循现有的代码风格。

## 贡献者

<!-- ALL-CONTRIBUTORS-LIST:START - Do not remove or modify this section -->
<!-- prettier-ignore-start -->
<!-- markdownlint-disable -->
<table>
  <tbody>
    <tr>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/lijy91"><img src="https://avatars.githubusercontent.com/u/3889523?v=4?s=100" width="100px;" alt="LiJianying"/><br /><sub><b>LiJianying</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=lijy91" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://juejin.cn/user/764915820276439"><img src="https://avatars.githubusercontent.com/u/8764899?v=4?s=100" width="100px;" alt="Zero"/><br /><sub><b>Zero</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=BytesZero" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/KRTirtho"><img src="https://avatars.githubusercontent.com/u/61944859?v=4?s=100" width="100px;" alt="Kingkor Roy Tirtho"/><br /><sub><b>Kingkor Roy Tirtho</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=KRTirtho" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/laiiihz"><img src="https://avatars.githubusercontent.com/u/35956195?v=4?s=100" width="100px;" alt="LAIIIHZ"/><br /><sub><b>LAIIIHZ</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=laiiihz" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/ueki-tomohiro"><img src="https://avatars.githubusercontent.com/u/27331430?v=4?s=100" width="100px;" alt="Tomohiro Ueki"/><br /><sub><b>Tomohiro Ueki</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=ueki-tomohiro" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://cybrox.eu/"><img src="https://avatars.githubusercontent.com/u/2383736?v=4?s=100" width="100px;" alt="Sven Gehring"/><br /><sub><b>Sven Gehring</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=cybrox" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/GargantuaX"><img src="https://avatars.githubusercontent.com/u/14013111?v=4?s=100" width="100px;" alt="GargantuaX"/><br /><sub><b>GargantuaX</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=GargantuaX" title="Code">💻</a></td>
    </tr>
    <tr>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/hiperioncn"><img src="https://avatars.githubusercontent.com/u/6045710?v=4?s=100" width="100px;" alt="Hiperion"/><br /><sub><b>Hiperion</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=hiperioncn" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/GroovinChip"><img src="https://avatars.githubusercontent.com/u/4250470?v=4?s=100" width="100px;" alt="Reuben Turner"/><br /><sub><b>Reuben Turner</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=GroovinChip" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="http://animator.github.io"><img src="https://avatars.githubusercontent.com/u/615622?v=4?s=100" width="100px;" alt="Ankit Mahato"/><br /><sub><b>Ankit Mahato</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=animator" title="Documentation">📖</a></td>
      <td align="center" valign="top" width="14.28%"><a href="http://tienisto.com"><img src="https://avatars.githubusercontent.com/u/38380847?v=4?s=100" width="100px;" alt="Tien Do Nam"/><br /><sub><b>Tien Do Nam</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=Tienisto" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://zacksleo.top/"><img src="https://avatars.githubusercontent.com/u/3369169?v=4?s=100" width="100px;" alt="zacks"/><br /><sub><b>zacks</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=zacksleo" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/M97Chahboun"><img src="https://avatars.githubusercontent.com/u/69054810?v=4?s=100" width="100px;" alt="Mohammed  CHAHBOUN"/><br /><sub><b>Mohammed  CHAHBOUN</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=M97Chahboun" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/prateekmedia"><img src="https://avatars.githubusercontent.com/u/41370460?v=4?s=100" width="100px;" alt="Prateek Sunal"/><br /><sub><b>Prateek Sunal</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=prateekmedia" title="Code">💻</a></td>
    </tr>
    <tr>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/LailaiMaster"><img src="https://avatars.githubusercontent.com/u/19606597?v=4?s=100" width="100px;" alt="lllgm"/><br /><sub><b>lllgm</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=LailaiMaster" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://arran4.github.io/"><img src="https://avatars.githubusercontent.com/u/111667?v=4?s=100" width="100px;" alt="Arran Ubels"/><br /><sub><b>Arran Ubels</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=arran4" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://0x0.ink/"><img src="https://avatars.githubusercontent.com/u/49977991?v=4?s=100" width="100px;" alt="Sherman Chu"/><br /><sub><b>Sherman Chu</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=yeliulee" title="Code">💻</a> <a href="https://github.com/fastforgedev/fastforge/commits?author=yeliulee" title="Documentation">📖</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/Drsheppard01"><img src="https://avatars.githubusercontent.com/u/60893791?v=4?s=100" width="100px;" alt="DrSheppard"/><br /><sub><b>DrSheppard</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=Drsheppard01" title="Documentation">📖</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/cranst0n"><img src="https://avatars.githubusercontent.com/u/1173143?v=4?s=100" width="100px;" alt="cranst0n"/><br /><sub><b>cranst0n</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=cranst0n" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/duskygloom"><img src="https://avatars.githubusercontent.com/u/65943118?v=4?s=100" width="100px;" alt="duskygloom"/><br /><sub><b>duskygloom</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=duskygloom" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/imnadev"><img src="https://avatars.githubusercontent.com/u/46110906?v=4?s=100" width="100px;" alt="imnadev"/><br /><sub><b>imnadev</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=imnadev" title="Code">💻</a></td>
    </tr>
    <tr>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/jenken827"><img src="https://avatars.githubusercontent.com/u/185325381?v=4?s=100" width="100px;" alt="jenken827"/><br /><sub><b>jenken827</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=jenken827" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/kecson"><img src="https://avatars.githubusercontent.com/u/10434414?v=4?s=100" width="100px;" alt="kecson"/><br /><sub><b>kecson</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=kecson" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/zzqayy"><img src="https://avatars.githubusercontent.com/u/29256984?v=4?s=100" width="100px;" alt="zzqayy"/><br /><sub><b>zzqayy</b></sub></a><br /><a href="https://github.com/fastforgedev/fastforge/commits?author=zzqayy" title="Code">💻</a></td>
    </tr>
  </tbody>
  <tfoot>
    <tr>
      <td align="center" size="13px" colspan="7">
        <img src="https://raw.githubusercontent.com/all-contributors/all-contributors-cli/1b8533af435da9854653492b1327a23a4dbd0a10/assets/logo-small.svg">
          <a href="https://all-contributors.js.org/docs/en/bot/usage">Add your contributions</a>
        </img>
      </td>
    </tr>
  </tfoot>
</table>

<!-- markdownlint-restore -->
<!-- prettier-ignore-end -->

<!-- ALL-CONTRIBUTORS-LIST:END -->

## 许可证

[MIT](./LICENSE)

## Fastforge Studio

Studio 的 Web 界面、本地服务与共享包已整合到本仓库，包名统一使用 `studio-` 前缀。开发和检查命令见 [Studio 文档](apps/studio-cli/README.md)。

## Agent Skills

用于指导 Claude 等兼容 Agent Skills 的工具使用 `fastforge` 的技能位于 [`skills/`](skills/) 目录。可通过 `npx skills add fastforgedev/fastforge` 安装，详见 [Skills 说明](skills/README.md)。
