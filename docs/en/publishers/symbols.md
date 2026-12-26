# Crash Symbols (Sentry & Firebase Crashlytics)

English | [简体中文](../../zh-Hans/publishers/symbols.md)

The `sentry` and `crashlytics` publishers discover, optionally zip-archive, and upload debug symbol files produced during builds:

- Apple `.dSYM` bundles and `.dSYM.zip` archives
- Android ProGuard / R8 `mapping.txt`
- Flutter `--split-debug-info` `.symbols` files
- Native debug binaries (`.so`, `.pdb`, `.sym`, `.debug`, `.dwarf`)

Point `--path` at a single file, a `.dSYM` bundle directory, or a directory containing mixed symbol files. Fastforge recursively discovers symbol units without splitting `.dSYM` bundles and routes ProGuard mappings and native/Flutter/dSYM debug files to the appropriate upload subcommands automatically.

## Sentry (`sentry`)

Requires [`sentry-cli`](https://docs.sentry.io/cli/) on `PATH` (or configured via `cli-path` / `SENTRY_CLI_PATH`). The authentication token is passed to `sentry-cli` strictly through the `SENTRY_AUTH_TOKEN` environment variable.

```bash
export SENTRY_AUTH_TOKEN=sntrys_...
fastforge publish \
  --path build/symbols \
  --target sentry \
  --app-version 1.2.3+45 \
  --publish-arg org=my-org \
  --publish-arg project=my-app \
  --publish-arg archive-path=dist/symbols-1.2.3.zip
```

| Parameter | Env Var | Required | Description |
| --- | --- | :--: | --- |
| `auth-token` / `token` | `SENTRY_AUTH_TOKEN` | Yes | Sentry authentication token (prefer env var) |
| `org` | `SENTRY_ORG` | Yes | Sentry organization slug |
| `project` | `SENTRY_PROJECT` | Yes | Sentry project slug |
| `url` | `SENTRY_URL` | No | Custom Sentry server URL for self-hosted instances |
| `release` | `SENTRY_RELEASE` | No | Release identifier for ProGuard mapping uploads (falls back to `--app-version` / `pubspec.yaml`) |
| `dist` | `SENTRY_DIST` | No | Optional distribution identifier for ProGuard mapping uploads |
| `symbol-type` / `type` | — | No | `auto` (default), `dsym`, `proguard`, `flutter`, or `dif` |
| `include-sources` | — | No | Pass `--include-sources` to `sentry-cli debug-files upload` |
| `no-zips` | — | No | Pass `--no-zips` to `sentry-cli debug-files upload` |
| `archive-path` | — | No | Optional `.zip` path to archive discovered symbols locally before uploading |
| `cli-path` / `sentry-cli` | `SENTRY_CLI_PATH` | No | Custom path to the `sentry-cli` binary |

## Firebase Crashlytics (`crashlytics`)

Supports both Firebase CLI (`firebase crashlytics:symbols:upload` and `firebase crashlytics:mappingfile:upload`) and Apple Crashlytics `upload-symbols` (`-gsp <GoogleService-Info.plist> -p <platform>`).

### Android / Flutter / Firebase CLI

```bash
export FIREBASE_TOKEN=...
fastforge publish \
  --path build/app/outputs/mapping/release/mapping.txt \
  --target crashlytics \
  --publish-arg app=1:123456789:android:abcdef123456
```

### Apple dSYM via `upload-symbols`

```bash
fastforge publish \
  --path build/ios/archive/Runner.xcarchive/dSYMs \
  --target crashlytics \
  --publish-arg google-services-plist=ios/Runner/GoogleService-Info.plist \
  --publish-arg platform=ios
```

| Parameter | Env Var | Required | Description |
| --- | --- | :--: | --- |
| `app` / `app-id` / `firebase-app` | `CRASHLYTICS_APP_ID`, `FIREBASE_APP_ID` | Conditional | Firebase App ID (required for Firebase CLI uploads) |
| `google-services-plist` / `gsp` | `GOOGLE_SERVICES_PLIST` | Conditional | Path to `GoogleService-Info.plist` (used by Apple `upload-symbols`) |
| `mode` | — | No | `auto` (default), `firebase-cli`, or `upload-symbols` |
| `platform` | — | No | Apple platform for `upload-symbols`: `ios` (default), `macos`, or `tvos` |
| `resource-file` | — | No | Optional Android resource file passed to `firebase crashlytics:mappingfile:upload --resource-file` |
| `token` | `FIREBASE_TOKEN` | No | Firebase CLI CI token (passed via `FIREBASE_TOKEN` env var) |
| `archive-path` | — | No | Optional `.zip` path to archive discovered symbols locally before uploading |
| `firebase-cli` / `cli-path` | `FIREBASE_CLI_PATH` | No | Custom path to the `firebase` CLI binary |
| `upload-symbols-path` | `CRASHLYTICS_UPLOAD_SYMBOLS_PATH` | No | Custom path to the Apple Crashlytics `upload-symbols` binary |
