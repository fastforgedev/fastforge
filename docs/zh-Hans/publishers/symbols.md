# 崩溃符号表上传（Sentry 与 Firebase Crashlytics）

[English](../../en/publishers/symbols.md) | 简体中文

`sentry` 和 `crashlytics` 发布器会自动发现、可选打包为 `.zip` 归档，并上传构建产出的调试符号文件：

- Apple `.dSYM` 目录与 `.dSYM.zip` 压缩包
- Android ProGuard / R8 `mapping.txt`
- Flutter `--split-debug-info` 产出的 `*.symbols` 文件
- 原生调试符号（`.so`、`.pdb`、`.sym`、`.debug`、`.dwarf`）

`--path` 可以指向单个符号文件、单个 `.dSYM` 目录或包含多种符号文件的目录。Fastforge 会递归扫描符号单元（不会拆散 `.dSYM` 目录），并自动将 ProGuard 映射文件与原生 / Flutter / dSYM 调试符号分别路由到对应的上传子命令。

## Sentry（`sentry`）

需要本机 `PATH` 中存在 [`sentry-cli`](https://docs.sentry.io/cli/)（或通过 `cli-path` / `SENTRY_CLI_PATH` 指定）。认证令牌严格通过 `SENTRY_AUTH_TOKEN` 环境变量传入子进程，不出现在命令行参数中。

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

| 参数 | 环境变量 | 必填 | 说明 |
| --- | --- | :--: | --- |
| `auth-token` / `token` | `SENTRY_AUTH_TOKEN` | 是 | Sentry 认证令牌（优先使用环境变量） |
| `org` | `SENTRY_ORG` | 是 | Sentry 组织标识（organization slug） |
| `project` | `SENTRY_PROJECT` | 是 | Sentry 项目标识（project slug） |
| `url` | `SENTRY_URL` | 否 | 自托管 Sentry 服务地址 |
| `release` | `SENTRY_RELEASE` | 否 | ProGuard 映射关联的 Release 标识（默认回退到 `--app-version` / `pubspec.yaml`） |
| `dist` | `SENTRY_DIST` | 否 | 可选的 ProGuard 映射 `dist` 标识 |
| `symbol-type` / `type` | — | 否 | `auto`（默认）、`dsym`、`proguard`、`flutter` 或 `dif` |
| `include-sources` | — | 否 | 为 `sentry-cli debug-files upload` 添加 `--include-sources` |
| `no-zips` | — | 否 | 为 `sentry-cli debug-files upload` 添加 `--no-zips` |
| `archive-path` | — | 否 | 上传前将收集到的符号归档到指定本地 `.zip` 路径 |
| `cli-path` / `sentry-cli` | `SENTRY_CLI_PATH` | 否 | 自定义 `sentry-cli` 可执行文件路径 |

## Firebase Crashlytics（`crashlytics`）

同时支持 Firebase CLI（`firebase crashlytics:symbols:upload` 与 `firebase crashlytics:mappingfile:upload`）和 Apple Crashlytics `upload-symbols`（`-gsp <GoogleService-Info.plist> -p <platform>`）。

### Android / Flutter / Firebase CLI

```bash
export FIREBASE_TOKEN=...
fastforge publish \
  --path build/app/outputs/mapping/release/mapping.txt \
  --target crashlytics \
  --publish-arg app=1:123456789:android:abcdef123456
```

### 通过 `upload-symbols` 上传 Apple dSYM

```bash
fastforge publish \
  --path build/ios/archive/Runner.xcarchive/dSYMs \
  --target crashlytics \
  --publish-arg google-services-plist=ios/Runner/GoogleService-Info.plist \
  --publish-arg platform=ios
```

| 参数 | 环境变量 | 必填 | 说明 |
| --- | --- | :--: | --- |
| `app` / `app-id` / `firebase-app` | `CRASHLYTICS_APP_ID`、`FIREBASE_APP_ID` | 条件必填 | Firebase App ID（使用 Firebase CLI 上传时必填） |
| `google-services-plist` / `gsp` | `GOOGLE_SERVICES_PLIST` | 条件必填 | `GoogleService-Info.plist` 路径（使用 Apple `upload-symbols` 时必填） |
| `mode` | — | 否 | `auto`（默认）、`firebase-cli` 或 `upload-symbols` |
| `platform` | — | 否 | `upload-symbols` 目标平台：`ios`（默认）、`macos` 或 `tvos` |
| `resource-file` | — | 否 | 传给 `firebase crashlytics:mappingfile:upload --resource-file` 的资源文件路径 |
| `token` | `FIREBASE_TOKEN` | 否 | Firebase CLI CI 令牌（通过 `FIREBASE_TOKEN` 环境变量传入） |
| `archive-path` | — | 否 | 上传前将收集到的符号归档到指定本地 `.zip` 路径 |
| `firebase-cli` / `cli-path` | `FIREBASE_CLI_PATH` | 否 | 自定义 `firebase` CLI 可执行文件路径 |
| `upload-symbols-path` | `CRASHLYTICS_UPLOAD_SYMBOLS_PATH` | 否 | 自定义 Apple Crashlytics `upload-symbols` 工具路径 |
