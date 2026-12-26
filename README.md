<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./apps/docs/public/brand-lockup.svg">
    <img alt="Fastforge" src="./apps/docs/public/brand-lockup.svg" width="420">
  </picture>
</p>

<p align="center">
  <strong>Ship every app faster to your users.</strong><br>
  Build, package, analyze, and publish apps across mobile, desktop, and web from one CLI.
</p>

<p align="center">
  <a href="https://github.com/fastforgedev/fastforge/releases/latest"><img src="https://img.shields.io/github/v/release/fastforgedev/fastforge?style=flat-square" alt="GitHub Release"></a>
  <a href="https://pub.dev/packages/fastforge"><img src="https://img.shields.io/pub/v/fastforge.svg?style=flat-square&label=dart%20cli" alt="Dart CLI on pub.dev"></a>
  <a href="https://discord.gg/zPa6EZ2jqb"><img src="https://img.shields.io/discord/884679008049037342.svg?style=flat-square" alt="Discord"></a>
  <a href="#contributors"><img src="https://img.shields.io/github/all-contributors/fastforgedev/fastforge?color=ee8449&style=flat-square" alt="All Contributors"></a>
</p>

<p align="center">
  <a href="https://fastforge.dev">Website</a> ·
  <a href="https://fastforge.dev/docs">Documentation</a> ·
  <a href="docs/en/README.md">In-Repo Docs</a> ·
  <a href="https://legacy.fastforge.dev/">Legacy Dart Docs</a> ·
  <a href="./README-ZH.md">简体中文</a>
</p>

> [!NOTE]
> **Fastforge 0.7.0** (formerly *Flutter Distributor*) ships as a standalone native binary written in [Rust](https://www.rust-lang.org/) with zero runtime dependency on the Dart SDK. New project configuration lives in `.fastforge/` and automation runs via [local workflows](docs/en/workflows.md). The legacy Dart CLI (`distribute_options.yaml` / `release`) remains available for compatibility — see [legacy.fastforge.dev](https://legacy.fastforge.dev/).

## Installation

**macOS & Linux:**

```bash
curl -fsSL https://fastforge.dev/install.sh | sh
```

**Windows (PowerShell):**

```powershell
iwr https://fastforge.dev/install.ps1 | iex
```

Verify the installation or update to the latest release at any time:

```bash
fastforge --version
fastforge upgrade
```

See the [installation guide](docs/en/installation.md) for version pinning, manual downloads, and uninstalling.

## Quick Start

### 1. Package & Publish

Run commands from your project root:

```bash
# Build and package an Android APK or macOS DMG
fastforge package --platform android --target apk
fastforge package --platform macos --target dmg

# Publish an existing artifact
fastforge publish --path dist/your-app-1.0.0+1-android.apk --target github

# Inspect an artifact (.apk, .aab, .ipa, .dmg, .app)
fastforge analyze dist/your-app-1.0.0+1-android.apk
```

### 2. Automate with Local Workflows

Define repeatable build, package, and publish pipelines in `.fastforge/workflows/release.yml`:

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

See [Getting Started](docs/en/getting-started.md), [CLI Reference](docs/en/cli.md), and [Local Workflows](docs/en/workflows.md) for full details.

## Supported Platforms

### Builders

| Builder | Target Platforms | Docs |
| --- | --- | --- |
| **Flutter** | Android, iOS, OpenHarmony, Linux, macOS, Windows, Web | [Guide](docs/en/builders/flutter.md) |
| **Gradle** | Android | [Guide](docs/en/builders/gradle.md) |
| **Xcode** | iOS, macOS (including CrossXcodeBuild) | [Guide](docs/en/builders/xcode.md) |
| **.NET** | Windows (WinUI 3 / .NET) | [Guide](docs/en/builders/dotnet.md) |
| **Cargo** | macOS, Windows, Linux (Rune, GPUI, Iced, egui, Slint, Dioxus) | [Guide](docs/en/builders/cargo.md) |
| **Custom** | Any platform via custom build command | [Guide](docs/en/building.md) |

### Package Formats

| Platform | Formats |
| --- | --- |
| **Android** | [AAB](docs/en/packagers/android.md#aab), [APK](docs/en/packagers/android.md#apk) |
| **iOS** | [IPA](docs/en/packagers/ios.md#ipa) |
| **OpenHarmony** | [HAP](docs/en/packagers/ohos.md), [APP](docs/en/packagers/ohos.md) |
| **Linux** | [AppImage](docs/en/packagers/linux.md#appimage), [DEB](docs/en/packagers/linux.md#deb), [RPM](docs/en/packagers/linux.md#rpm), [Pacman](docs/en/packagers/linux.md#pacman), [Flatpak](docs/en/packagers/linux.md#flatpak), [Nix](docs/en/packagers/linux.md#nix), [ZIP / direct](docs/en/packagers/linux.md#zip-and-direct), [tar.gz](docs/en/packagers/tar-gz.md) |
| **macOS** | [DMG](docs/en/packagers/macos.md#dmg), [PKG](docs/en/packagers/macos.md#pkg), [ZIP](docs/en/packagers/macos.md#zip), [tar.gz](docs/en/packagers/tar-gz.md) |
| **Windows** | [EXE](docs/en/packagers/windows.md#exe), [MSIX](docs/en/packagers/windows.md#msix), [ZIP / direct](docs/en/packagers/windows.md#zip-and-direct), [tar.gz](docs/en/packagers/tar-gz.md) |
| **Web** | [ZIP / direct](docs/en/packagers/web.md), [tar.gz](docs/en/packagers/tar-gz.md) |
| **Any** | [Custom](docs/en/packaging.md#custom-format) packaging commands |

### Publishers

| Category | Targets |
| --- | --- |
| **App Stores** | [App Store](docs/en/publishers/appstore.md), [Play Store](docs/en/publishers/playstore.md), [AppGallery](docs/en/publishers/appgallery.md) |
| **Beta & Hosting** | [Firebase](docs/en/publishers/firebase.md), [Firebase Hosting](docs/en/publishers/firebase.md#firebase-hosting), [FIR](docs/en/publishers/fir.md), [PGYER](docs/en/publishers/pgyer.md), [Vercel](docs/en/publishers/vercel.md), [Cloudflare Pages](docs/en/publishers/cloudflare-pages.md), [Netlify](docs/en/publishers/netlify.md) |
| **Git & Linux Repos** | [GitHub Releases](docs/en/publishers/github.md), [Gitea / Forgejo](docs/en/publishers/gitea.md), [GitLab Releases](docs/en/publishers/gitlab.md), [APT & Pacman repos](docs/en/publishers/repositories.md), [AUR](docs/en/publishers/aur.md) |
| **Object Storage** | [S3 / MinIO](docs/en/publishers/s3.md#s3--minio), [Cloudflare R2](docs/en/publishers/s3.md#cloudflare-r2), [Qiniu](docs/en/publishers/s3.md#qiniu), [Alibaba Cloud OSS](docs/en/publishers/s3.md#alibaba-cloud-oss), [Tencent Cloud COS](docs/en/publishers/s3.md#tencent-cloud-cos) |
| **Custom** | [Custom shell command](docs/en/publishers/custom.md) |

## CI/CD Integration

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

## Ecosystem & Tools

- **Examples**: [hello_world](examples/hello_world), [multiple_flavors](examples/multiple_flavors), [custom_binary_name](examples/custom_binary_name), [desktop_flavors](examples/desktop_flavors)
- **Agent Skills**: Skills for Claude and other Agent-Skills-compatible tools live in [`skills/`](skills/) — install with `npx skills add fastforgedev/fastforge` ([guide](skills/README.md))

## Who's Using It?

- [Biyi](https://biyidev.com/) — A convenient translation and dictionary app.
- [Qianji](https://qianjiapp.com/) — A clean personal bookkeeping app.
- [Airclap](https://airclap.app/) — Send any file to any device, cross-platform and ultra fast.

## Contributing

- **Rust CLI & core crates** (`apps/cli/`, `crates/`): requires a stable Rust toolchain supporting the 2024 edition.
- **Legacy Dart packages** (`packages/`): development and CI use Flutter 3.47.6 stable and Dart 3.13.5 (see [ci.yml](.github/workflows/ci.yml)).

See [AGENTS.md](AGENTS.md) for repository layout, environment setup, and validation commands.

1. Fork the repository and create a branch (`git checkout -b feature/amazing-feature`)
2. Make your changes with tests and follow the repository style
3. Open a Pull Request

## Contributors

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
          <a href="https://all-contributors.js.org/docs/bot/usage">Add your contributions</a>
        </img>
      </td>
    </tr>
  </tfoot>
</table>

<!-- markdownlint-restore -->
<!-- prettier-ignore-end -->

<!-- ALL-CONTRIBUTORS-LIST:END -->

## License

[MIT](./LICENSE)
