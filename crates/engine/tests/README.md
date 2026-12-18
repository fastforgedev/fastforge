# Build layer integration tests

`flutter_builder.rs`, `gradle_builder.rs`, `xcode_builder.rs`, and
`dotnet_builder.rs` run the real `flutter`, `gradle`, `xcodebuild`, and
`dotnet` CLIs against fixture projects under [`fixtures/`](../../../fixtures)
at the repo root, and assert on real build artifacts. They complement — not
replace — the synthetic-`BuildConfig` unit tests already inline in
`src/gradle/mod.rs`, `src/xcode/{ios,macos}.rs`, and `src/dotnet/mod.rs`,
which cover argument encoding and output-path logic without touching a real
toolchain.

## Fixtures used

| Test file            | Fixture(s)                                             |
| --------------------- | ------------------------------------------------------- |
| `flutter_builder.rs`  | `fixtures/flutter_app`                                   |
| `gradle_builder.rs`   | `fixtures/native_android`, `fixtures/native_android_flavors` |
| `xcode_builder.rs`    | `fixtures/native_ios`, `fixtures/native_macos`            |
| `dotnet_builder.rs`   | `fixtures/native_windows`                                 |
| `cargo_builder.rs`    | `fixtures/cargo_app`, `fixtures/gpui_app`, `fixtures/iced_app`, `fixtures/egui_app`, `fixtures/slint_app`, `fixtures/dioxus_app`, `fixtures/rune_app` |
| `go_builder.rs`       | `fixtures/go_app`, `fixtures/fyne_app`, `fixtures/gio_app`, `fixtures/ebitengine_app`, `fixtures/wails_app`                     |

## Requirements to run

- **flutter_builder.rs** — Flutter 3.47.6 stable with its bundled Dart 3.13.5
  on `PATH`, matching `.github/workflows/ci.yml`
  (or pass `FLUTTER_ROOT` via the `environment` argument). The macOS fixture
  uses local ad hoc signing; `builds_ios` needs a usable Xcode development
  signing identity (an Apple ID signed into Xcode). The
  `builds_linux`/`builds_windows` tests are `#[ignore]`d — they only build on
  their respective host OS and run in the `flutter-desktop` CI matrix. They
  validate the bundle directory's executable, engine, AOT code and assets;
  `output_files` is intentionally empty for these directory-style builders.
- **gradle_builder.rs** — `gradle` on `PATH` (no wrapper is checked into the
  fixtures — `GradleAppBuilder` falls back to the system `gradle`) and
  `ANDROID_HOME` or `ANDROID_SDK_ROOT` set in the environment. Gradle does
  **not** read `HTTP_PROXY`/`HTTPS_PROXY`; if your network needs a proxy,
  export `GRADLE_OPTS` before running, e.g.:
  ```sh
  export GRADLE_OPTS="-Dhttps.proxyHost=127.0.0.1 -Dhttps.proxyPort=7890 -Dhttp.proxyHost=127.0.0.1 -Dhttp.proxyPort=7890"
  ```
- **xcode_builder.rs** — macOS with the Xcode command-line tools.
  `native_macos` builds unsigned (`CODE_SIGNING_ALLOWED=NO`) and needs no
  Apple account. `native_ios` needs a working development signing
  identity/provisioning profile — see the caveat below.
- **dotnet_builder.rs** — Windows with the .NET SDK (`dotnet` on `PATH`).
  The test is `#[ignore]`d and runs in the `windows` CI job, which also
  packages the fixture as ZIP and MSIX through the CLI:
  ```sh
  cargo test -p fastforge_engine --test dotnet_builder -- --ignored --nocapture
  ```

## Running

Every test that changes the process's working directory is `#[serial]`-tagged
(see `support/mod.rs`), so plain parallel `cargo test` is safe:

```sh
cargo test -p fastforge_engine
```

Run a desktop build explicitly on a matching machine:

```sh
cargo test -p fastforge_engine --test flutter_builder builds_linux -- --ignored --nocapture
# On Windows, use builds_windows instead.
```

Real DMG, PKG and AppImage packaging/launch/upgrade tests build two versions
of the same fixture through `FlutterAppBuilder`; see
[`app_packager/tests/README.md`](../../app_packager/tests/README.md).

## Known limitation: iOS signing is machine-specific

`fixtures/native_ios/project.yml` hardcodes `DEVELOPMENT_TEAM` to the Apple
Developer team ID of whichever machine first generated the fixture. On a
different machine/Apple ID, `builds_ios_ipa` in `xcode_builder.rs` will fail
to find a matching automatic-signing identity. To run it locally, edit
`DEVELOPMENT_TEAM` in `project.yml` to your own team ID and regenerate (see
below) — do not commit that change.

## Regenerating the Xcode fixtures

`fixtures/native_ios` and `fixtures/native_macos` are generated from
`project.yml` via [XcodeGen](https://github.com/yonaskolb/XcodeGen)
(`brew install xcodegen`). After editing `project.yml`, regenerate the
`.xcodeproj` from inside the fixture directory:

```sh
xcodegen generate
```

---

# Native packaging integration tests

`linux_packagers.rs` and `windows_native.rs` exercise the real system packaging
tools and package managers with small native test bundles. Missing tools can
skip a Linux check locally; `FASTFORGE_REQUIRE_NATIVE_TESTS=1` makes that a
failure in CI. Linux package manager tests use temporary roots, never the
host's installed packages. Windows installer tests require the signing and
installation setup in `.github/workflows/ci.yml`.

`flutter_desktop.rs` covers the real Flutter build → native packager → launch
path. Each test copies `fixtures/flutter_app` into a fresh temporary project,
builds release versions 1.0.0 and 1.1.0 with `FlutterAppBuilder`, and packages
each version. The dedicated `lib/desktop_smoke.dart` entry point starts the
normal fixture UI and exits after the first rendered frame, printing the
compiled version. A successful launch therefore checks the engine, AOT code,
assets and upgraded application, rather than just checking a process exists.
Each launch has a 60-second timeout and fails on a missing version marker.

Requirements: Flutter 3.47.6 stable with its bundled Dart 3.13.5, matching
`.github/workflows/ci.yml`, the host's desktop build
toolchain, a graphical session, and several GiB free for build intermediates
(including macOS framework debug symbols). No Apple Developer account, distribution
certificate or notarization credentials are used.

## Linux AppImage

Install `appimagetool`, `ldd`, GTK development libraries, clang, CMake, Ninja
and pkg-config. The test inspects the extracted AppDir, installs by replacing
one AppImage path, and launches both versions with
`--appimage-extract-and-run` (no FUSE mount required).

```sh
cargo test -p fastforge_engine --test flutter_desktop appimage_flutter -- --ignored --nocapture --test-threads=1
```

For headless CI, install Xvfb and Mesa, then run:

```sh
GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 xvfb-run -a -s '-screen 0 1280x800x24' cargo test -p fastforge_engine --test flutter_desktop appimage_flutter -- --ignored --nocapture --test-threads=1
```

CI installs appimagetool 1.9.1. Its wrapper uses `--appimage-extract-and-run`
so the tool itself also works without FUSE. CI fetches the Type 2 runtime
explicitly with a download timeout and passes `--runtime-file`, avoiding an
unbounded implicit download inside appimagetool.

## macOS DMG and PKG

Install Xcode and its command-line tools. The test creates and mounts real
DMGs, launches their applications, copies them into a temporary Applications
directory, replaces version 1 with version 2 and launches again. It expands
both PKGs with `pkgutil --expand-full`, checks domain and relocation metadata,
and launches the payload applications.

```sh
cargo test -p fastforge_engine --test flutter_desktop macos_flutter -- --ignored --nocapture --test-threads=1
```

For actual PKG installation and upgrade, set `FASTFORGE_TEST_PKG_INSTALL=1`.
This requires passwordless `sudo` and fails if it is unavailable. It creates
a separate 1 GiB HFS+ disk image, runs `installer` with that volume as its
target, launches both installed versions, and checks application versions
and receipts on that volume. The mounted images and temporary project are
cleaned up when the test finishes. The host's `/Applications` is untouched.

```sh
FASTFORGE_TEST_PKG_INSTALL=1 cargo test -p fastforge_engine --test flutter_desktop macos_flutter -- --ignored --nocapture --test-threads=1
```

The `flutter-desktop` CI job runs Linux and Windows real-build checks, the
AppImage launch/upgrade test, and the macOS test with PKG installation enabled.
Unsigned/ad hoc package validation does not cover Gatekeeper, notarization,
distribution signing or an automatic update service.
