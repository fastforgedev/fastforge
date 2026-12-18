---
name: fastforge
description: >-
  Build, package, analyze, publish, and operate app stores with the Fastforge
  CLI: installing/upgrading fastforge, project configuration
  (.fastforge/config.yaml), packaging apps (APK/AAB, IPA, DMG/PKG/ZIP, EXE/MSIX,
  AppImage/DEB/RPM/Pacman/Flatpak/Nix, HAP/APP, Web, tar.gz, custom), publishing
  artifacts (S3/MinIO/Qiniu/OSS/COS, fir.im, PGYER, Firebase, GitHub/Gitea
  Releases, App Store, Play Store, AppGallery, Vercel, APT/Pacman repos, AUR,
  custom), local YAML workflows (.fastforge/workflows/*.yml), artifact analysis
  (fastforge analyze for APK/AAB/IPA/DMG/.app), and store operations (App Store
  Connect, Google Play Console, Huawei AppGallery Connect, catalog sync). Use
  this skill whenever fastforge is mentioned or the user wants to build,
  package ("打包"), publish/upload ("发布/上传"), analyze, submit for review
  ("提审/上架"), push tracks, or sync store metadata/screenshots with fastforge.
---

# Fastforge

Fastforge is a standalone CLI for building, packaging, analyzing, publishing,
and operating app stores across Flutter, Rust/Cargo (Rune, GPUI, Iced, egui,
Slint, Dioxus), Go, Electron, React Native, and native projects (Android
Gradle, iOS/macOS Xcode & CrossXcodeBuild, Windows .NET / WinUI 3).

## Command map & references

| Command | Purpose | Reference |
| --- | --- | --- |
| `fastforge package` / `build` | Build and package distributable artifacts | [android.md](references/android.md), [ios.md](references/ios.md), [macos.md](references/macos.md), [other-platforms.md](references/other-platforms.md) |
| `fastforge publish` | Upload an existing artifact to a distribution target | [publishers.md](references/publishers.md) |
| `fastforge appstore` | App Store Connect: builds, versions, review submissions, catalog, raw API | [appstore.md](references/appstore.md) |
| `fastforge googleplay` | Google Play Console: edits, AAB uploads, tracks, catalog, raw API | [googleplay.md](references/googleplay.md) |
| `fastforge appgallery` | AppGallery Connect: app resolve, package status, release, raw API | [appgallery.md](references/appgallery.md) |
| `fastforge store` | Multi-store listing & metadata/screenshot catalog sync | [config.md](references/config.md), [catalog.md](references/catalog.md) |
| `fastforge workflow` | Discover, validate, and run local YAML workflows | [workflow.md](references/workflow.md) |
| `fastforge analyze` | Inspect APK/AAB/IPA/DMG/.app identity, size, tech stack, signing | [analyze.md](references/analyze.md) |
| `fastforge upgrade` / `version-check` | Self-update or check for newer releases | below |
| `fastforge release` | Legacy `distribute_options.yaml` compatibility (prefer `workflow`) | — |

Read the relevant file in `references/` before composing non-trivial commands or
generating config/workflow files.

## Installation & upgrades

The CLI is a standalone binary; it does not bundle platform SDKs, build tools,
signing tools, or third-party publishing clients.

macOS / Linux (default `$HOME/.local/bin/fastforge`, no `sudo`; auto-adds to
shell `PATH` if missing):

```bash
curl -fsSL https://fastforge.dev/install.sh | sh
```

Pin a version (no leading `v`) or override directory on the `sh` side of the
pipe: `curl -fsSL https://fastforge.dev/install.sh | FASTFORGE_VERSION=0.7.0 sh`.

Windows x86_64/ARM64 (PowerShell; installs to `%LOCALAPPDATA%\fastforge\bin`):

```powershell
iwr https://fastforge.dev/install.ps1 | iex
```

- **Upgrade:** `fastforge upgrade` (`--force` reinstalls).
- **Version checks:** every command checks GitHub `/releases/latest` redirect
  (5s timeout, stderr hint, never fails the command). Pass `--no-version-check`
  in CI. `fastforge version-check --current-only` prints the local version
  offline.
- **Uninstall:** `https://fastforge.dev/uninstall.sh` / `uninstall.ps1`.
- **Toolchain prerequisites:** Android SDK/Gradle (`aapt2` or `BUNDLETOOL` for
  APK/AAB analysis), macOS + Xcode (`xcrun` for iOS/macOS builds, DMG/`.app`
  analysis, App Store upload), Rust/Cargo (Cargo & Rune desktop projects), .NET
  SDK (native Windows), Flutter SDK (Flutter projects), Firebase CLI (`firebase`
  / `firebase-hosting`), Vercel CLI (`vercel`).

## Building & packaging

Always run `fastforge` from the actual project root.

### Builder routing (`fastforge package` / `fastforgedev/actions/package`)

1. Flutter project (`pubspec.yaml` in root) → **Flutter Builder**
2. Cargo project (`Cargo.toml` in root or `manifest-path`, including **Rune** `rune.toml` apps) targeting `macos`/`windows`/`linux` → **Cargo Builder** (see [references/other-platforms.md](references/other-platforms.md))
3. Go project (`go.mod`) targeting `macos`/`windows`/`linux` → **Go Builder**
4. Electron project (`package.json` with `electron`) targeting `macos`/`windows`/`linux` → **Electron Builder**
5. React Native project (`package.json` with `react-native`) targeting `android`/`ios` → **React Native Builder**
6. Native `macos` / `ios` → **Xcode Builder** (`xcodebuild`)
7. Native Xcode project targeting `windows`/`linux`/`web`/`android`/`ohos` → **Xcode Builder** via CrossXcodeBuild
8. Native `android` → **Gradle Builder**
9. Native `windows` → **.NET Builder**
10. `fastforge build` does no routing — it always runs Flutter Builder.

### Platform / format matrix

Unsupported pairs fail fast before building:

| Platform | Targets |
| --- | --- |
| `android` | `aab`, `apk` |
| `ios` | `ipa` |
| `macos` | `dmg`, `pkg`, `zip`, `tar.gz` |
| `windows` | `exe`, `msix`, `zip`, `tar.gz`, `direct` |
| `linux` | `appimage`, `deb`, `rpm`, `pacman`, `flatpak`, `nix`, `zip`, `tar.gz`, `direct` |
| `web` | `zip`, `tar.gz`, `direct` |
| `ohos` | `hap`, `app` |
| any | `custom` (script-driven — see [references/other-platforms.md](references/other-platforms.md)) |

Key packaging rules:

- `--platform` is optional when targets are unambiguous (`apk` → android,
  `dmg` → macos); ambiguous targets (`zip`, `tar.gz`, `direct`, `custom`) infer
  from project layout and host OS.
- In Flutter projects, a target whose builder cannot run on the current host is
  *skipped with a warning* and exits 0 — check output, not just exit code.
- Artifacts land in `<output>/<version>/<artifact name>` (default `dist/`).
  Override with `--output`, `--channel`, `--artifact-name` (Mustache template),
  `--skip-clean`, `--skip-build`, `--notarize` (macOS), `--build-flavor`,
  `--build-dart-define KEY=VALUE`, `--flutter-build-args`.
- Xcode (`project`, `scheme`) and .NET (`project`) arguments can be passed via
  `--flutter-build-args project=...,scheme=...` or a workflow's `build-args`.
- Lifecycle: detect builder → build → `--hook-pre` → package → `--hook-post`
  (hooks run via `sh -c` with `PLATFORM`, `PACKAGE_FORMAT`, `BUILD_MODE`,
  `OUTPUT_DIRECTORY`, `BUILD_OUTPUT_DIRECTORY`, `BUILD_OUTPUT_FILES`).
- Optional per-format config lives at
  `<platform>/packaging/<format>/make_config.yaml` or `.fastforge/packaging/`.

## Publishing

`fastforge publish` uploads one existing file or directory to one or more
targets (`--path` and `--targets` required; repeatable `--publish-arg KEY=VALUE`
and provider flags like `--github-repo`, `--firebase-app`, `--pgyer-*`). A
`<target>-` prefixed key strips the prefix and wins over the unprefixed key.

| Goal | Target |
| --- | --- |
| Object storage | `s3` / `minio`, `oss`, `cos`, `qiniu` |
| Tester distribution | `fir`, `pgyer`, `firebase` |
| Static web hosting | `firebase-hosting`, `vercel` (directory path) |
| Git releases | `github`, `gitea` |
| Linux package repos | `apt`, `pacman`, `aur` |
| Store uploads | `appstore` (IPA/PKG, macOS `xcrun`), `playstore` (AAB), `appgallery` |
| Custom | `custom` (shell command with `ARTIFACT_PATH` & `PUBLISH_ARG_*`) |

Read [references/publishers.md](references/publishers.md) before publishing.
Critical gotchas:

- Prefer environment variables for credentials (never commit or leak in CLI
  history).
- **GitHub release selection:** matches a release **by name** (`release-title`,
  else `v<app-version>`); if missing, creates it with `release-tag` (or title).
  On the CLI use `--github-release-draft true` /
  `--github-release-prerelease true` (plain `--publish-arg release-draft=true`
  is overridden by the flag defaults).
- `firebase` on the CLI requires `--firebase-app` and `FIREBASE_TOKEN`.
- `playstore` accepts `.aab` only and needs `package-name` + service account
  JSON file path (`PLAYSTORE_CREDENTIALS`).
- **Publish vs. Store operations:** `fastforge publish` only uploads the
  artifact (e.g. `--target appstore` does **not** submit for review). Use
  `fastforge appstore` / `googleplay` / `appgallery` / `store` for review
  submission, tracks, and metadata.

## Store operations & catalog sync

Read the store reference before composing commands:
[appstore.md](references/appstore.md), [googleplay.md](references/googleplay.md),
[appgallery.md](references/appgallery.md), [catalog.md](references/catalog.md).

Credentials come from environment variables:

- **App Store Connect:** `APP_STORE_CONNECT_KEY_ID`,
  `APP_STORE_CONNECT_ISSUER_ID`, `APP_STORE_CONNECT_KEY_PATH`
- **Google Play:** `GOOGLE_PLAY_SERVICE_ACCOUNT_JSON` (file path or JSON)
- **AppGallery:** `APP_GALLERY_SERVICE_ACCOUNT_JSON` (or
  `APP_GALLERY_CLIENT_ID` + `APP_GALLERY_CLIENT_SECRET`)

Canonical flows:

```bash
# App Store (version must already exist in App Store Connect)
fastforge appstore build upload dist/MyApp.ipa --app com.example.myapp --wait
fastforge appstore version submit 1.0.0 --app com.example.myapp --build latest --wait

# Google Play (writes require an edit commit — don't forget --commit)
fastforge googleplay bundle upload dist/app-release.aab \
  --package-name com.example.myapp --track internal --release-name '1.0.0 (1)' --commit

# AppGallery (upload with `fastforge publish --target appgallery`, then:)
fastforge appgallery app resolve com.example.myapp
fastforge appgallery package status <app-id> <package-id>
fastforge appgallery release <app-id>
```

Catalog sync (`fastforge store catalog pull|push` for App Store & Google Play;
AppGallery has no catalog) snapshots listings/screenshots under
`.fastforge/stores/<store>/<id>/`. Push is destructive and has no dry-run —
follow [references/catalog.md](references/catalog.md).

## Project config, workflows & analysis

```text
.fastforge/
├── config.yaml      # project metadata + store apps/auth (references/config.md)
├── workflows/       # local workflow YAML files (references/workflow.md)
└── stores/          # pulled store catalog data (references/catalog.md)
```

- **Workflows:** Use `.fastforge/workflows/<name>.yml` for repeatable releases,
  multi-step package+publish pipelines, CI, or native Xcode/.NET projects.
  Validate with `fastforge workflow validate <file>`. Most common authoring bug:
  `build-args` and `publish-args` must be **JSON object strings**, not YAML
  maps. Read [references/workflow.md](references/workflow.md) first.
- **Artifact analysis:** `fastforge analyze dist/app.apk` (JSON to stdout) or
  `fastforge analyze dist --output report.html` (self-contained HTML report).
  DMG/`.app` analysis runs only on macOS. See
  [references/analyze.md](references/analyze.md).
