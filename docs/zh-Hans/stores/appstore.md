# App Store Connect

[English](../../en/stores/appstore.md) | 简体中文

`fastforge appstore` 直接调用 App Store Connect API，覆盖应用查询、构建上传、签名证书与描述文件管理、TestFlight 分发与测试组管理、版本提交、审核 submission 和 catalog。

支持的平台为 `IOS`、`MAC_OS`、`TV_OS` 和 `VISION_OS`。带 `--platform` 选项的命令均接受这些值；`catalog pull` 默认使用 `IOS`。

## 认证

```bash
export APP_STORE_CONNECT_KEY_ID=ABC123DEFG
export APP_STORE_CONNECT_ISSUER_ID=00000000-0000-0000-0000-000000000000
export APP_STORE_CONNECT_KEY_PATH="$PWD/AuthKey_ABC123DEFG.p8"
```

三个变量均为必填。商店 API 命令只使用 API Key 认证。

使用 `direnv` 的项目要注意：非交互 shell、CI 和 Agent 工具不会执行交互 shell hook。只检查变量是否已设置，不要输出凭证值；后续所有 App Store 命令都保持在同一环境中运行：

```bash
direnv status
direnv exec . fastforge appstore app view com.example.myapp
```

`direnv exec .` 也会发现父目录中的 `.envrc`。这样可避免误用全局凭证而查询到另一个 App Store Connect 团队。

## 应用

```bash
fastforge appstore app list
fastforge appstore app view com.example.myapp
```

`view` 依次尝试按数字 App Store app id、bundle id、SKU 和应用名称匹配；匹配到多个应用时会报错。下文所有 `--app` 选项都使用相同的解析方式。

“建立 Store 档案”可能指三种不同操作：

1. 在 `.fastforge/config.yaml` 本地登记已有应用，供 `fastforge store` 聚合命令使用。
2. 对已有远端应用执行 `catalog pull`，建立本地元数据快照。
3. 在 App Store Connect 新建远端应用记录。本地登记和 `catalog pull` 都不会创建远端应用。

## 构建

```bash
fastforge appstore build upload dist/MyApp.ipa \
  --app com.example.myapp \
  --wait

fastforge appstore build upload dist/MyApp.pkg \
  --app com.example.myapp

fastforge appstore build list --app com.example.myapp --version 1.0.0
fastforge appstore build view <build-id>
fastforge appstore build wait <build-id> --timeout 30m
```

- 上传通过 `xcrun altool` 执行，因此需要 macOS。`.pkg` 文件按 macOS 应用上传，其他文件按 iOS 应用上传。
- `build wait` 每 30 秒轮询一次，直到处理状态为 `VALID`；遇到 `FAILED`、`INVALID` 或超时则失败。`--timeout` 默认 `30m`，支持 `m` 或 `s` 后缀；不带后缀的数字按秒计算。
- `build upload --wait` 使用固定的 30 分钟超时，并等待该应用最近上传的构建。如果新构建尚未出现在列表中，可能会选中旧构建；需要确定时，请先 `build list`，再执行 `build wait <build-id>`。
- TestFlight 相关能力（查询最新 Build 号、分发、测试组与测试员管理、Beta 审核）见 [TestFlight](#testflight)。

## 证书

```bash
fastforge appstore cert list --type DISTRIBUTION
fastforge appstore cert view <cert-id>
fastforge appstore cert download <cert-id> --output dist/cert.cer
fastforge appstore cert create \
  --type DISTRIBUTION \
  --csr dist/signing.csr \
  --output dist/distribution.cer
fastforge appstore cert revoke <cert-id>
```

- `cert` 支持别名 `certificate`、`certificates` 和 `certs`；`revoke` 支持别名 `delete`。
- `list` 支持按 `--type`、`--display-name` 和 `--serial` 筛选，并支持 `--limit` 与 `--paginate`。
- `download` 与 `create --output` 会将 App Store Connect 返回的 Base64 `certificateContent` 解码为二进制 DER `.cer` 文件。若 `--output` 指向已有目录（或 `download` 未传 `--output`），默认命名为 `<cert-id>.cer`。

## 描述文件（Profile）

```bash
fastforge appstore profile list --bundle-id com.example.myapp --type IOS_APP_STORE --state ACTIVE
fastforge appstore profile view <profile-id-or-name>
fastforge appstore profile download \
  --bundle-id com.example.myapp \
  --type IOS_APP_STORE \
  --install
fastforge appstore profile create \
  --name "MyApp AppStore" \
  --bundle-id com.example.myapp \
  --type IOS_APP_STORE \
  --certificate <cert-id> \
  --install
fastforge appstore profile delete <profile-id-or-name>
```

- `profile` 支持别名 `profiles`。
- `--bundle-id` 接受 Bundle Identifier（例如 `com.example.myapp`）或 App Store Connect 的 bundle ID 资源 ID。
- `profile download` 既可指定单个描述文件 ID/名称，也可配合 `--bundle-id` 批量拉取（未传 `--state` 时默认只下载 `ACTIVE` 状态）。可通过 `--output` 保存到指定路径或目录，并通过 `--install` 自动安装为 `<UUID>.mobileprovision`（macOS 为 `<UUID>.provisionprofile`）到 Xcode 描述文件目录（`~/Library/MobileDevice/Provisioning Profiles` 与 `~/Library/Developer/Xcode/UserData/Provisioning Profiles`）。
- `profile create` 至少需要传入一个 `--certificate <cert-id>`。创建开发版（`*_DEVELOPMENT`）或 Ad Hoc（`*_ADHOC`）描述文件时，需要传入 `--device <device-id>` 或 `--all-devices` 以自动包含该平台下所有已启用设备。

## TestFlight

查询最新的 TestFlight Build 号（支持 CI 自动递增）：

```bash
fastforge appstore testflight latest-build \
  --app com.example.myapp \
  --version 1.2.0 \
  --platform IOS

# 仅输出递增后的下一个 Build 号（适用于 CI 脚本）
NEXT_BUILD=$(fastforge appstore testflight latest-build \
  --app com.example.myapp \
  --initial 0 \
  --next)
```

- `latest-build` 按数值段比较 Build 号（支持点分格式，例如 `1.2.9` -> `1.2.10`），避免字典序比较误差。
- `--initial <BUILD_NUMBER>` 用于在应用或筛选条件下尚无任何构建时提供初始值。
- `--next` 会将最后一段数字加 1；文本模式下仅输出下一个 Build 号，`--json` 模式下会在结果中包含 `nextBuildNumber`。

将构建分发到 TestFlight 测试组：

```bash
fastforge appstore testflight distribute \
  --app com.example.myapp \
  --build latest \
  --group "Internal QA" \
  --group "External Beta" \
  --changelog "修复已知问题并优化性能" \
  --locale zh-Hans \
  --uses-non-exempt-encryption false \
  --notify \
  --submit-review \
  --wait \
  --timeout 30m
```

- `--build` 默认为 `latest`，会自动选择 `--app` 下最新的构建（可配合 `--version` 与 `--platform` 筛选）。
- `--group` 可重复传入，接受测试组名称或 ID。
- `--changelog`（别名 `--whats-new`）会更新或创建指定 `--locale`（默认 `en-US`）的 `betaBuildLocalization`。
- `--notify` / `--no-notify` 用于更新构建的 `buildBetaDetail.autoNotifyEnabled`。
- `--uses-non-exempt-encryption <true|false>` 用于设置出口合规属性。
- `--submit-review` 会为该构建提交 TestFlight Beta App Review（外部测试组分发需要）。
- `--wait` 会先等待构建处理状态变为 `VALID`，再执行分发操作。

管理 TestFlight 测试组、测试员与关联构建：

```bash
fastforge appstore testflight group list --app com.example.myapp
fastforge appstore testflight group view "External Beta" --app com.example.myapp
fastforge appstore testflight group create \
  --app com.example.myapp \
  --name "External Beta" \
  --public-link \
  --public-link-limit 100 \
  --feedback
fastforge appstore testflight group delete "External Beta" --app com.example.myapp

fastforge appstore testflight group testers "External Beta" --app com.example.myapp
fastforge appstore testflight group add-tester "External Beta" \
  --app com.example.myapp \
  --email tester@example.com \
  --first-name Jane \
  --last-name Doe
fastforge appstore testflight group remove-tester "External Beta" \
  --app com.example.myapp \
  --tester tester@example.com

fastforge appstore testflight group add-build "External Beta" \
  --app com.example.myapp \
  --build <build-id>
fastforge appstore testflight group remove-build "External Beta" \
  --app com.example.myapp \
  --build <build-id>
```

- `<GROUP>` 可直接传测试组 ID，或配合 `--app` 传测试组名称。
- `group add-tester` 会自动按邮箱查找已有测试员并关联，若不存在则创建并邀请新测试员。
- `group remove-tester --tester` 接受邮箱或测试员 ID。
- `group create --internal` 不能与 `--public-link` 或 `--public-link-limit` 同时使用。

## 版本

```bash
fastforge appstore version list --app com.example.myapp
fastforge appstore version view 1.0.0 --app com.example.myapp
fastforge appstore version submit 1.0.0 \
  --app com.example.myapp \
  --build <build-id> \
  --wait
```

`version view` 与 `version submit` 接受版本号或数字 App Store version ID。

`version submit` 会关联构建、按版本所属平台创建审核 submission、添加版本 item 并提交审核。

- 版本必须已在 App Store Connect 中存在；Fastforge 没有创建版本的命令。
- `--build latest` 会选择该版本号下最新的构建。
- 命令不会检查构建处理状态，请先等待构建处理完成。
- `--wait` 使用固定的 30 分钟超时，submission 进入 `WAITING_FOR_REVIEW`、`IN_REVIEW`、`COMPLETING` 或 `COMPLETE` 后即返回，不会等待 App Review 审核通过。

## 审核 submission

```bash
fastforge appstore submission list --app com.example.myapp
fastforge appstore submission view <submission-id>
fastforge appstore submission create \
  --app com.example.myapp \
  --platform IOS
fastforge appstore submission items <submission-id>
fastforge appstore submission add-item <submission-id> \
  --item-type appStoreVersions \
  --item-id <version-id>
fastforge appstore submission remove-item <item-id>
fastforge appstore submission submit <submission-id> --wait --timeout 30m
fastforge appstore submission cancel <submission-id>
```

- `list` 可以按 `--platform` 和 `--state` 筛选。状态包括 `READY_FOR_REVIEW`、`WAITING_FOR_REVIEW`、`IN_REVIEW`、`UNRESOLVED_ISSUES`、`CANCELING`、`COMPLETING`、`COMPLETE`。
- `create` 未指定 `--platform` 时不传平台，由 App Store Connect 决定。
- `remove-item` 接受 `items` 列出的 submission item ID。
- `submit --wait` 每 30 秒轮询一次，submission 进入 `WAITING_FOR_REVIEW`、`IN_REVIEW`、`COMPLETING` 或 `COMPLETE` 后返回；遇到 `UNRESOLVED_ISSUES`、`CANCELING` 或超时（`--timeout`，默认 `30m`）则失败。
- `add-item --item-type` 支持 `appStoreVersions`、`appCustomProductPageVersions`、`appStoreVersionExperiments`、`appStoreVersionExperimentsV2`、`appEvents`、`backgroundAssetVersions`、`gameCenterAchievementVersions`、`gameCenterActivityVersions`、`gameCenterChallengeVersions`、`gameCenterLeaderboardSetVersions` 和 `gameCenterLeaderboardVersions`。

## Catalog

App Store 的元数据、分类、截图和 preview 见[统一 Catalog](catalog.md)。

## 原始 API

```bash
fastforge appstore api get /v1/apps --query 'filter[bundleId]=com.example.myapp'
fastforge appstore api patch /v1/appStoreVersions/<version-id> --input version.json
```

支持的方法为 `get`、`post`、`patch` 和 `delete`。路径必须以 `/v1/` 开头，`--query KEY=VALUE` 可重复传入，`post`/`patch` 可用 `--input` 指定 JSON 请求体文件。响应会格式化为 JSON 输出。

原始 API 适合尚未封装的 App Store Connect 资源；自动化脚本应优先使用已有的类型化命令。
