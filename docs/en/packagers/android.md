# Android

English | [简体中文](../../zh-Hans/packagers/android.md)

Fastforge builds and prepares Android application artifacts, supporting [APK](#apk) and [AAB](#aab).

## Supported Formats

| Build system    | Project type            | `package` status      |
| --------------- | ----------------------- | --------------------- |
| Gradle          | Native Android          | APK and AAB supported |
| Flutter Builder | Flutter                 | APK and AAB supported |

The packager copies the built APK or AAB to `dist/<version>/` with the configured artifact name. Android builds are not reused across targets: `--targets apk,aab` runs two builds. Native Gradle projects have additional limitations; see [Gradle Builder](../builders/gradle.md#limitations).

## Requirements

- Android SDK
- A working Gradle and Android toolchain (plus the Flutter SDK for Flutter projects)
- For APK/AAB analysis, configure `ANDROID_HOME` and `aapt2`

## Signing

Fastforge provides `fastforge signing android` to configure CI keystores, inspect certificate fingerprints/expiry, and sign or verify `.apk` and `.aab` artifacts without hand-written shell scripts:

```bash
# Decode a Base64 keystore from CI env and generate android/key.properties (0600 on Unix)
fastforge signing android setup \
  --keystore-base64 "$ANDROID_KEYSTORE_BASE64" \
  --store-password "$ANDROID_STORE_PASSWORD" \
  --key-alias "$ANDROID_KEY_ALIAS" \
  --key-password "$ANDROID_KEY_PASSWORD" \
  --verify --min-validity-days 30

# Inspect SHA-1 / SHA-256 fingerprints and remaining certificate validity
fastforge signing android inspect --properties android/key.properties --json

# Sign an APK (zipalign + apksigner) or AAB (jarsigner) with automatic verification
fastforge signing android sign dist/app-release-unsigned.apk \
  --properties android/key.properties \
  --page-size 16 \
  --output dist/app-release.apk

fastforge signing android sign dist/app-release.aab \
  --properties android/key.properties \
  --in-place

# Verify an existing signed artifact
fastforge signing android verify dist/app-release.apk --check-alignment --page-size 16

# Securely wipe and remove generated CI signing files
fastforge signing android clean --also-keystore
```

Supported environment variables (overridden by explicit CLI flags and `--properties`):

| Variable | Description |
| --- | --- |
| `FASTFORGE_ANDROID_KEYSTORE` / `ANDROID_KEYSTORE_PATH` | Local path to `.jks`, `.keystore`, or `.p12` |
| `FASTFORGE_ANDROID_KEYSTORE_BASE64` / `ANDROID_KEYSTORE_BASE64` | Base64-encoded keystore payload |
| `FASTFORGE_ANDROID_STORE_PASSWORD` / `ANDROID_STORE_PASSWORD` / `KEYSTORE_PASSWORD` | Keystore password |
| `FASTFORGE_ANDROID_KEY_ALIAS` / `ANDROID_KEY_ALIAS` / `KEY_ALIAS` | Signing key alias |
| `FASTFORGE_ANDROID_KEY_PASSWORD` / `ANDROID_KEY_PASSWORD` / `KEY_PASSWORD` | Key password (defaults to store password) |

## APK

An APK is an Android application package that can be installed directly:

```bash
fastforge package --targets apk
```

In a Flutter project, Flutter build options apply, for example:

```bash
fastforge package --targets apk \
  --build-flavor dev \
  --build-dart-define APP_ENV=dev
```

Workflow example:

```yaml
- name: Package APK
  uses: fastforgedev/actions/package
  with:
    platform: android
    target: apk
    output: artifacts/
```

With `--flutter-build-args split-per-abi`, every split APK is packaged, with its ABI appended to the artifact name, such as `<artifact>-arm64-v8a.apk`. Without it, only the universal APK is packaged, even when the build directory still holds split APKs from an earlier build.

To generate only the raw Flutter artifact, run `fastforge build --platform android --target apk`. See [Flutter Builder](../builders/flutter.md) for all options.

## AAB

An AAB (Android App Bundle) is used for Google Play distribution:

```bash
fastforge package --targets aab
```

To generate only the raw Flutter artifact, run `fastforge build --platform android --target aab`.

### Upload to Google Play

For a direct upload of an AAB to a track, use the `playstore` publisher (it reads a service account key from `PLAYSTORE_CREDENTIALS`):

```bash
fastforge publish --path dist/<version>/<artifact>.aab --targets playstore \
  --playstore-package-name com.example.app --playstore-track internal
```

For edits, track updates, and rollouts, use the Google Play commands:

```bash
fastforge googleplay bundle upload --help
fastforge googleplay track update --help
```

See the [Play Store publisher](../publishers/playstore.md) and [Google Play](../stores/googleplay.md) for authentication and command details.

Return to the [packager overview](README.md).
