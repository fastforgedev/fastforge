# Fastforge CLI Documentation

English | [简体中文](../zh-Hans/README.md)

This directory documents the actual behavior of the current Fastforge CLI. Its contents follow the command implementations, core modules, and installation scripts in this repository.

The legacy Dart CLI documentation is available at [legacy.fastforge.dev](https://legacy.fastforge.dev/) (source in [`apps/docs`](../../apps/docs/)).

## Documentation

### Guides

- [Installation](installation.md): install the native binary, build from source, and review environment requirements
- [Getting Started](getting-started.md): verify the installation, package a project, and analyze artifacts
- [Building](building.md): build commands, build results, and builder boundaries
- [Packaging](packaging.md): the packaging process, build stage, and lifecycle hooks
- [Publishing](publishing.md): publishing targets, parameters, and credentials
- [Artifacts](artifacts.md): upload and download build artifacts via S3-compatible storage and GitHub Actions
- [Remote Build Hosts](hosts.md): register SSH, Docker, and local build hosts and check readiness
- [Local Workflows](workflows.md): discover, validate, and run `.fastforge/workflows`
- [CLI Reference](cli.md): top-level commands and options

### Builders

- [Builder overview](builders/README.md)
- [Gradle](builders/gradle.md) · [Xcode](builders/xcode.md) · [.NET](builders/dotnet.md) · [Cargo](builders/cargo.md) · [Go](builders/go.md)
- [Flutter Builder](builders/flutter.md) · [Custom Builder](builders/custom.md)

### Packagers

- [Packager overview](packagers/README.md)
- [Android](packagers/android.md): [APK](packagers/android.md#apk) · [AAB](packagers/android.md#aab)
- [iOS](packagers/ios.md): [IPA](packagers/ios.md#ipa)
- [macOS](packagers/macos.md): [DMG](packagers/macos.md#dmg) · [PKG](packagers/macos.md#pkg) · [ZIP](packagers/macos.md#zip)
- [Windows](packagers/windows.md) · [Linux](packagers/linux.md) · [Web](packagers/web.md) · [OpenHarmony](packagers/ohos.md) · [tar.gz](packagers/tar-gz.md)

### Publishing Targets

- [Publisher overview](publishers/README.md)
- [Object storage](publishers/s3.md) · [fir.im](publishers/fir.md) · [PGYER](publishers/pgyer.md) · [Firebase](publishers/firebase.md)
- [GitHub](publishers/github.md) · [Gitea](publishers/gitea.md) · [App Store](publishers/appstore.md) · [Google Play](publishers/playstore.md) · [AppGallery](publishers/appgallery.md)
- [Vercel](publishers/vercel.md) · [APT/Pacman repositories](publishers/repositories.md) · [AUR](publishers/aur.md) · [Custom](publishers/custom.md)

### Stores and Tools

- [Store management](stores/README.md): App Store Connect, AppGallery Connect, Google Play, and catalog synchronization
- [App package analysis](tools/analyze.md): APK, AAB, IPA, DMG, and `.app`

## Capabilities

| Capability               | Entry point                                        |
| ------------------------ | -------------------------------------------------- |
| App package analysis     | [Analyze](tools/analyze.md)                        |
| Multi-platform packaging | [Packager overview](packagers/README.md)           |
| Multi-stack builders     | [Builder overview](builders/README.md)             |
| Artifact publishing      | [Publisher overview](publishers/README.md)         |
| S3 artifact storage      | [Artifacts](artifacts.md)                          |
| Remote build hosts       | [Remote Build Hosts](hosts.md)                     |
| Local workflows          | [Local workflows](workflows.md)                    |
| App Store Connect        | [App Store](stores/appstore.md)                    |
| AppGallery Connect       | [AppGallery](stores/appgallery.md)                 |
| Google Play Console      | [Google Play](stores/googleplay.md)                |
| Multi-store catalog sync | [Catalog](stores/catalog.md)                       |
| Self-upgrade             | [`fastforge upgrade`](installation.md#upgrade)     |
| Online version checks    | Before most commands, or `fastforge version-check` |

## Get Current Version Information

```bash
fastforge --version
fastforge --help
fastforge version-check --current-only
```
