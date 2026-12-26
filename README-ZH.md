<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./apps/docs/public/brand-lockup.svg">
    <img alt="Fastforge" src="./apps/docs/public/brand-lockup.svg" width="420">
  </picture>
</p>

<p align="center">
  <strong>让每一个应用更快抵达用户。</strong><br>
  用一套命令行工具完成移动端、桌面端与 Web 应用的构建、打包、分析与发布。
</p>

<p align="center">
  <a href="https://github.com/fastforgedev/fastforge/releases/latest"><img src="https://img.shields.io/github/v/release/fastforgedev/fastforge?style=flat-square" alt="GitHub Release"></a>
  <a href="https://pub.dev/packages/fastforge"><img src="https://img.shields.io/pub/v/fastforge.svg?style=flat-square&label=dart%20cli" alt="Dart CLI on pub.dev"></a>
  <a href="https://discord.gg/zPa6EZ2jqb"><img src="https://img.shields.io/discord/884679008049037342.svg?style=flat-square" alt="Discord"></a>
  <a href="#贡献者"><img src="https://img.shields.io/github/all-contributors/fastforgedev/fastforge?color=ee8449&style=flat-square" alt="All Contributors"></a>
</p>

<p align="center">
  <a href="https://fastforge.dev">官网</a> ·
  <a href="https://fastforge.dev/zh/docs">在线文档</a> ·
  <a href="docs/zh-Hans/README.md">仓库文档</a> ·
  <a href="https://legacy.fastforge.dev/zh">旧版 Dart 文档</a> ·
  <a href="./README.md">English</a>
</p>

> [!NOTE]
> **Fastforge 0.7.0**（原 *Flutter Distributor*）现已作为基于 [Rust](https://www.rust-lang.org/) 的独立原生二进制正式发布，运行时零 Dart SDK 依赖。新项目配置放在 `.fastforge/`，自动化流程使用[本地工作流](docs/zh-Hans/workflows.md)。旧版 Dart CLI（`distribute_options.yaml` / `release`）继续保留以维持兼容，详见 [legacy.fastforge.dev](https://legacy.fastforge.dev/zh)。

## 安装

**macOS & Linux：**

```bash
curl -fsSL https://fastforge.dev/install.sh | sh
```

**Windows（PowerShell）：**

```powershell
iwr https://fastforge.dev/install.ps1 | iex
```

验证安装或随时升级到最新版本：

```bash
fastforge --version
fastforge upgrade
```

指定版本安装、手动下载与卸载请见[安装指南](docs/zh-Hans/installation.md)。

## 快速开始

### 1. 打包、发布与分析

在项目根目录运行：

```bash
# 构建并打包 Android APK 或 macOS DMG
fastforge package --platform android --target apk
fastforge package --platform macos --target dmg

# 发布已有产物
fastforge publish --path dist/your-app-1.0.0+1-android.apk --target github

# 分析产物信息（.apk、.aab、.ipa、.dmg、.app）
fastforge analyze dist/your-app-1.0.0+1-android.apk
```

### 2. 使用本地工作流自动化

在 `.fastforge/workflows/release.yml` 中编排可复用的构建、打包与发布流程：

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
        uses: fastforgedev/actions/package
        with:
          platform: android
          target: apk
          output: dist/
          build-args: '{"flavor":"${{ inputs.flavor }}"}'
```

```bash
fastforge workflow run .fastforge/workflows/release.yml
```

更多用法见[快速开始](docs/zh-Hans/getting-started.md)、[CLI 参考](docs/zh-Hans/cli.md)与[本地工作流](docs/zh-Hans/workflows.md)。

## 支持矩阵

### 构建器

| 构建器 | 目标平台 | 文档 |
| --- | --- | --- |
| **Flutter** | Android、iOS、OpenHarmony、Linux、macOS、Windows、Web | [文档](docs/zh-Hans/builders/flutter.md) |
| **Gradle** | Android | [文档](docs/zh-Hans/builders/gradle.md) |
| **Xcode** | iOS、macOS（含 CrossXcodeBuild） | [文档](docs/zh-Hans/builders/xcode.md) |
| **.NET** | Windows（WinUI 3 / .NET） | [文档](docs/zh-Hans/builders/dotnet.md) |
| **Cargo** | macOS、Windows、Linux（Rune、GPUI、Iced、egui、Slint、Dioxus） | [文档](docs/zh-Hans/builders/cargo.md) |
| **自定义** | 任意平台（自定义构建命令） | [文档](docs/zh-Hans/building.md) |

### 打包格式

| 平台 | 支持格式 |
| --- | --- |
| **Android** | [AAB](docs/zh-Hans/packagers/android.md#aab)、[APK](docs/zh-Hans/packagers/android.md#apk) |
| **iOS** | [IPA](docs/zh-Hans/packagers/ios.md#ipa) |
| **OpenHarmony** | [HAP](docs/zh-Hans/packagers/ohos.md)、[APP](docs/zh-Hans/packagers/ohos.md) |
| **Linux** | [AppImage](docs/zh-Hans/packagers/linux.md#appimage)、[DEB](docs/zh-Hans/packagers/linux.md#deb)、[RPM](docs/zh-Hans/packagers/linux.md#rpm)、[Pacman](docs/zh-Hans/packagers/linux.md#pacman)、[Flatpak](docs/zh-Hans/packagers/linux.md#flatpak)、[Nix](docs/zh-Hans/packagers/linux.md#nix)、[ZIP / direct](docs/zh-Hans/packagers/linux.md#zip-和-direct)、[tar.gz](docs/zh-Hans/packagers/tar-gz.md) |
| **macOS** | [DMG](docs/zh-Hans/packagers/macos.md#dmg)、[PKG](docs/zh-Hans/packagers/macos.md#pkg)、[ZIP](docs/zh-Hans/packagers/macos.md#zip)、[tar.gz](docs/zh-Hans/packagers/tar-gz.md) |
| **Windows** | [EXE](docs/zh-Hans/packagers/windows.md#exe)、[MSIX](docs/zh-Hans/packagers/windows.md#msix)、[ZIP / direct](docs/zh-Hans/packagers/windows.md#zip-和-direct)、[tar.gz](docs/zh-Hans/packagers/tar-gz.md) |
| **Web** | [ZIP / direct](docs/zh-Hans/packagers/web.md)、[tar.gz](docs/zh-Hans/packagers/tar-gz.md) |
| **任意平台** | [自定义打包命令](docs/zh-Hans/packaging.md#自定义格式) |

### 发布平台

| 分类 | 目标平台 |
| --- | --- |
| **应用商店** | [App Store](docs/zh-Hans/publishers/appstore.md)、[Play Store](docs/zh-Hans/publishers/playstore.md)、[AppGallery](docs/zh-Hans/publishers/appgallery.md) |
| **内测与托管** | [Firebase](docs/zh-Hans/publishers/firebase.md)、[Firebase Hosting](docs/zh-Hans/publishers/firebase.md#firebase-hosting)、[FIR](docs/zh-Hans/publishers/fir.md)、[蒲公英](docs/zh-Hans/publishers/pgyer.md)、[Vercel](docs/zh-Hans/publishers/vercel.md)、[Cloudflare Pages](docs/zh-Hans/publishers/cloudflare-pages.md)、[Netlify](docs/zh-Hans/publishers/netlify.md) |
| **Git 与 Linux 软件源** | [GitHub Releases](docs/zh-Hans/publishers/github.md)、[Gitea / Forgejo](docs/zh-Hans/publishers/gitea.md)、[GitLab Releases](docs/zh-Hans/publishers/gitlab.md)、[APT 与 Pacman 软件源](docs/zh-Hans/publishers/repositories.md)、[AUR](docs/zh-Hans/publishers/aur.md) |
| **对象存储** | [S3 / MinIO](docs/zh-Hans/publishers/s3.md#s3--minio)、[Cloudflare R2](docs/zh-Hans/publishers/s3.md#cloudflare-r2)、[七牛云](docs/zh-Hans/publishers/s3.md#七牛云)、[阿里云 OSS](docs/zh-Hans/publishers/s3.md#阿里云-oss)、[腾讯云 COS](docs/zh-Hans/publishers/s3.md#腾讯云-cos) |
| **自定义** | [自定义 shell 命令](docs/zh-Hans/publishers/custom.md) |

## CI/CD 集成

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

## 生态与工具

- **示例项目**：[hello_world](examples/hello_world)、[multiple_flavors](examples/multiple_flavors)、[custom_binary_name](examples/custom_binary_name)、[desktop_flavors](examples/desktop_flavors)
- **Agent Skills**：面向 Claude 等兼容工具的技能位于 [`skills/`](skills/)，可通过 `npx skills add fastforgedev/fastforge` 安装（[说明](skills/README.md)）

## 谁在使用？

- [比译](https://biyidev.com/) — 便捷的翻译与词典应用。
- [钱迹](https://qianjiapp.com/) — 纯粹的个人记账应用。
- [Airclap](https://airclap.app/) — 跨平台高速文件传输应用。

## 参与贡献

- **Rust 原生 CLI 与核心 crate**（`apps/cli/`、`crates/`）：需要支持 Rust 2024 edition 的 stable 工具链。
- **旧版 Dart 包**（`packages/`）：开发和 CI 使用 Flutter 3.47.6 稳定版与 Dart 3.13.5（详见 [ci.yml](.github/workflows/ci.yml)）。

仓库结构、环境配置与验证命令见 [AGENTS.md](AGENTS.md)。

1. Fork 仓库并创建分支（`git checkout -b feature/amazing-feature`）
2. 完成修改与测试，保持代码风格一致
3. 提交 Pull Request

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
