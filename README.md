<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./apps/docs/public/brand-lockup.svg">
  <img alt="Fastforge" src="./apps/docs/public/brand-lockup.svg" width="480">
</picture>

# Fastforge <sub>formerly Flutter Distributor</sub>

[![GitHub Release][release-image]][release-url] [![pub version][pub-image]][pub-url] [![Discord][discord-image]][discord-url] [![All Contributors][all-contributors-image]](#contributors)

[release-image]: https://img.shields.io/github/v/release/fastforgedev/fastforge?style=flat-square
[release-url]: https://github.com/fastforgedev/fastforge/releases/latest
[pub-image]: https://img.shields.io/pub/v/fastforge.svg?style=flat-square&label=dart%20cli
[pub-url]: https://pub.dev/packages/fastforge
[discord-image]: https://img.shields.io/discord/884679008049037342.svg?style=flat-square
[discord-url]: https://discord.gg/zPa6EZ2jqb
[all-contributors-image]: https://img.shields.io/github/all-contributors/fastforgedev/fastforge?color=ee8449&style=flat-square

Ship every app faster to your users — Build, package, and publish with one clear configuration. Target popular distribution formats and app stores while fitting naturally into your CI/CD pipeline.

> [!NOTE]
> **Fastforge 0.7.0 (Native Rust CLI):** Fastforge now ships as a standalone native binary built in [Rust](https://www.rust-lang.org/) with zero runtime dependency on the Dart SDK. New project configuration lives in `.fastforge/` and automation runs via [local workflows](docs/en/workflows.md). The legacy Dart CLI (`distribute_options.yaml` / `release`) remains available for compatibility — see the [legacy documentation](https://legacy.fastforge.dev/).

---

English | [简体中文](./README-ZH.md)

---

## Documentation

- [Website & Documentation](https://fastforge.dev/docs) ([in-repo Markdown](docs/en/README.md))
- [Legacy Dart CLI documentation](https://legacy.fastforge.dev/)

## Key Features

- 🚀 **Multi-Stack Build**: Build Flutter, native Android (Gradle), iOS/macOS (Xcode), Windows (.NET / WinUI 3), and custom projects
- 📦 **All-in-One Packaging**: Package installers and bundles for Android, iOS, OpenHarmony, Linux, macOS, Windows, and Web
- 🌍 **Multi-Platform Publishing**: Publish to App Store, Google Play, AppGallery, Firebase, GitHub/Gitea Releases, AUR, APT/Pacman repos, S3/OSS/COS, PGYER, FIR, Vercel, and more
- 🔄 **Local Workflows & Remote Hosts**: Run repeatable YAML workflows under `.fastforge/workflows/` locally, in CI/CD, or across remote build hosts via SSH (`fastforge host`)
- 🔍 **Artifact Analysis & Store Management**: Inspect `.apk`, `.aab`, `.ipa`, `.dmg`, and `.app` artifacts (`fastforge analyze`) and manage store metadata

### Supported Builders

- [Flutter](docs/en/builders/flutter.md) (Android, iOS, OpenHarmony, Linux, macOS, Windows, Web)
- [Gradle](docs/en/builders/gradle.md) (Android)
- [Xcode](docs/en/builders/xcode.md) (iOS, macOS, including CrossXcodeBuild)
- [.NET](docs/en/builders/dotnet.md) (Windows / WinUI 3)
- [Custom](docs/en/building.md) build commands

### Supported Package Formats

- **Android**: [AAB](docs/en/packagers/android.md#aab), [APK](docs/en/packagers/android.md#apk)
- **iOS**: [IPA](docs/en/packagers/ios.md#ipa)
- **OpenHarmony**: [HAP](docs/en/packagers/ohos.md), [APP](docs/en/packagers/ohos.md)
- **Linux**: [AppImage](docs/en/packagers/linux.md#appimage), [DEB](docs/en/packagers/linux.md#deb), [RPM](docs/en/packagers/linux.md#rpm), [Pacman](docs/en/packagers/linux.md#pacman), [Flatpak](docs/en/packagers/linux.md#flatpak), [Nix](docs/en/packagers/linux.md#nix), [ZIP](docs/en/packagers/linux.md#zip-and-direct), [tar.gz](docs/en/packagers/tar-gz.md)
- **macOS**: [DMG](docs/en/packagers/macos.md#dmg), [PKG](docs/en/packagers/macos.md#pkg), [ZIP](docs/en/packagers/macos.md#zip), [tar.gz](docs/en/packagers/tar-gz.md)
- **Windows**: [EXE](docs/en/packagers/windows.md#exe), [MSIX](docs/en/packagers/windows.md#msix), [ZIP](docs/en/packagers/windows.md#zip-and-direct), [tar.gz](docs/en/packagers/tar-gz.md)
- **Web**: [ZIP](docs/en/packagers/web.md), [tar.gz](docs/en/packagers/tar-gz.md)
- **Any platform**: [custom](docs/en/packaging.md#custom-format) packaging commands; `direct` (the unpacked build output) on Linux, Windows and Web

### Supported Distribution Platforms

- [App Store](docs/en/publishers/appstore.md)
- [AppGallery](docs/en/publishers/appgallery.md)
- [Firebase](docs/en/publishers/firebase.md)
- [Firebase Hosting](docs/en/publishers/firebase.md#firebase-hosting)
- [FIR](docs/en/publishers/fir.md)
- [GitHub Releases](docs/en/publishers/github.md)
- [Gitea / Forgejo Releases](docs/en/publishers/gitea.md)
- [PGYER](docs/en/publishers/pgyer.md)
- [Play Store](docs/en/publishers/playstore.md)
- [Vercel](docs/en/publishers/vercel.md)
- [APT and Pacman repositories](docs/en/publishers/repositories.md)
- [AUR](docs/en/publishers/aur.md)
- Object storage: [S3 / MinIO](docs/en/publishers/s3.md#s3--minio), [Qiniu](docs/en/publishers/s3.md#qiniu), [Alibaba Cloud OSS](docs/en/publishers/s3.md#alibaba-cloud-oss), [Tencent Cloud COS](docs/en/publishers/s3.md#tencent-cloud-cos)
- [Custom](docs/en/publishers/custom.md) shell command

## Installation

**macOS & Linux:**

```bash
curl -fsSL https://fastforge.dev/install.sh | sh
```

**Windows (PowerShell):**

```powershell
iwr https://fastforge.dev/install.ps1 | iex
```

Verify the installation and keep it up to date with `fastforge upgrade`:

```bash
fastforge --version
```

See the [installation guide](docs/en/installation.md) for version pinning, manual downloads, and uninstalling. Looking for the legacy Dart CLI? See [legacy.fastforge.dev](https://legacy.fastforge.dev/).

## Quick Start

### Package & Publish Directly

```bash
# Package an Android APK or AAB
fastforge package --platform android --target apk

# Package a macOS DMG
fastforge package --platform macos --target dmg

# Publish an existing artifact
fastforge publish --path dist/your-app-1.0.0+1-android.apk --target github
```

### Automate with Local Workflows

Create `.fastforge/workflows/release.yml` in your project root:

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

Run it locally:

```bash
fastforge workflow run .fastforge/workflows/release.yml
```

See [Getting Started](docs/en/getting-started.md) and [Local Workflows](docs/en/workflows.md) for full configuration options.

## CLI Commands

```bash
# Build & package an app
fastforge package --platform android --target apk

# Publish an artifact to a store or platform
fastforge publish --path dist/app.apk --target pgyer

# Run a local workflow
fastforge workflow run .fastforge/workflows/release.yml

# Analyze an app artifact (.apk, .aab, .ipa, .dmg, .app)
fastforge analyze dist/app.apk

# Build or run on a remote host over SSH
fastforge host list
```

See the [CLI reference](docs/en/cli.md) and [Remote Hosts](docs/en/remote-hosts.md) for all commands and flags.

## Examples

Fastforge includes example projects to help you get started:

- **[hello_world](https://github.com/fastforgedev/fastforge/tree/main/examples/hello_world)** - Basic example demonstrating the core functionality.
- **[multiple_flavors](https://github.com/fastforgedev/fastforge/tree/main/examples/multiple_flavors)** - Example showing how to configure multiple application flavors.
- **[custom_binary_name](https://github.com/fastforgedev/fastforge/tree/main/examples/custom_binary_name)** - Example of how to customize binary output names.
- **[desktop_flavors](https://github.com/fastforgedev/fastforge/tree/main/examples/desktop_flavors)** - Example showing Windows and Linux desktop flavor configurations.

## CI/CD Integration

Fastforge fits naturally into CI/CD pipelines such as GitHub Actions:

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

Check the [documentation](https://fastforge.dev/docs) for more detailed CI/CD and publisher examples.

## Who's Using It?

- [Biyi](https://biyidev.com/) - A convenient translation and dictionary app.
- [Qianji](https://qianjiapp.com/) - A purely bookkeeping app.
- [Airclap](https://airclap.app/) - Send any file to any device. cross platform, ultra fast and easy to use.

## Contributing

- **Rust CLI & core crates** (`apps/cli/`, `crates/`): requires a stable Rust toolchain supporting the 2024 edition.
- **Legacy Dart packages** (`packages/`): development and CI use Flutter 3.47.6 stable and its bundled Dart 3.13.5 SDK (see [ci.yml](.github/workflows/ci.yml)).

See [AGENTS.md](AGENTS.md) for repository layout, environment setup, and validation commands.

Contributions are welcome! If you'd like to help improve Fastforge:

1. Fork the repository
2. Create your feature branch (`git checkout -b feature/amazing-feature`)
3. Commit your changes (`git commit -m 'Add some amazing feature'`)
4. Push to the branch (`git push origin feature/amazing-feature`)
5. Open a Pull Request

Please make sure to update tests as appropriate and follow the existing code style.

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

## Fastforge Studio

The Studio web client, local server, and shared packages live in this repository under the `studio-` package prefix. See the [Studio development guide](apps/studio-cli/README.md) for setup and checks.

## Agent Skills

Agent skills that teach Claude and other Agent-Skills-compatible harnesses how to use `fastforge` live in [`skills/`](skills/). Install them with `npx skills add fastforgedev/fastforge`; see the [skills guide](skills/README.md) for details.
