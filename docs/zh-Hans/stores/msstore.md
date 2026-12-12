# Microsoft Store

[English](../../en/stores/msstore.md) | 简体中文

`fastforge msstore` 直接调用 Partner Center Microsoft Store Submission API v1.0（`manage.devcenter.microsoft.com`），覆盖应用查询、MSIX/AppX 提交、分阶段发布、Package Flight 测试分发、Catalog 元数据同步与原始 API 调用。

## 前置条件

Partner Center Submission API 不支持从零创建全新应用。在使用 Fastforge 自动化发布之前，请先完成：

1. 在 Partner Center 网页端保留应用名称并手动完成至少一次初始提交（包含年龄分级问卷、定价与发行市场设置）。
2. 在 Partner Center **帐户设置 -> 用户管理 -> Microsoft Entra 应用程序** 中关联一个 Microsoft Entra ID（原 Azure AD）应用，并授予开发者/管理者权限。

## 认证

导出 Entra ID Client Credentials 环境变量：

```bash
export MICROSOFT_STORE_TENANT_ID="<tenant-id>"
export MICROSOFT_STORE_CLIENT_ID="<client-id>"
export MICROSOFT_STORE_CLIENT_SECRET="<client-secret>"
```

也可以通过 `MICROSOFT_STORE_CREDENTIALS` 传入 JSON 文件路径或 JSON 内容：

```json
{
  "tenant_id": "<tenant-id>",
  "client_id": "<client-id>",
  "client_secret": "<client-secret>"
}
```

```bash
export MICROSOFT_STORE_CREDENTIALS="$PWD/msstore-credentials.json"
```

## 应用

```bash
fastforge msstore app list
fastforge msstore app list --limit 20 --json id,primaryName
fastforge msstore app view 9NBLGGH4R315
```

`app list` 会自动跟踪 Partner Center `@nextLink` 翻页（传入 `--limit` 时按上限截断）。

## 提交管理

```bash
fastforge msstore submission list --app 9NBLGGH4R315
fastforge msstore submission view --app 9NBLGGH4R315 --pending
fastforge msstore submission create --app 9NBLGGH4R315 --replace-pending
fastforge msstore submission delete --app 9NBLGGH4R315 <submission-id>
```

上传一个或多个 `.msix` / `.msixbundle` / `.msixupload` / `.appx` / `.appxbundle` / `.appxupload` 包，并可选写入更新说明、设置分阶段发布比例、直接提交与等待发布完成：

```bash
fastforge msstore submission upload dist/app-x64.msix \
  --app 9NBLGGH4R315 \
  --replace-pending \
  --release-notes "问题修复与性能优化" \
  --rollout-percentage 20 \
  --commit \
  --wait \
  --timeout 30m
```

- Partner Center 同一应用同时只能有一个未提交草稿（`pendingApplicationSubmission`）。存在已有草稿时默认报错并提示 ID；可传 `--replace-pending` 先删除旧草稿，或传 `--submission-id <id>` 复用已有草稿。
- 默认会将继承自上一版本的旧包标记为 `PendingDelete`；如需在同一次提交中追加多架构包，传入 `--keep-existing-packages`。
- 安装包会被打成临时 ZIP 上传至提交返回的 Azure Blob Storage SAS 地址（`fileUploadUrl`），超过 64 MiB 自动切换为 Azure Put Block + Put Block List 分块上传。
- 通过 API 创建提交草稿后，请勿同时在 Partner Center 网页端手工修改该草稿，以免状态冲突。

手动提交或轮询状态：

```bash
fastforge msstore submission commit --app 9NBLGGH4R315 <submission-id> --wait
fastforge msstore submission status --app 9NBLGGH4R315 <submission-id> --wait --timeout 30m
```

## 分阶段发布（Rollout）

```bash
fastforge msstore rollout update --app 9NBLGGH4R315 <submission-id> --percentage 50
fastforge msstore rollout halt --app 9NBLGGH4R315 <submission-id>
fastforge msstore rollout finalize --app 9NBLGGH4R315 <submission-id>
```

## Package Flights（测试分发通道）

```bash
fastforge msstore flight list --app 9NBLGGH4R315
fastforge msstore flight view --app 9NBLGGH4R315 <flight-id>
fastforge msstore flight create \
  --app 9NBLGGH4R315 \
  --friendly-name "Beta Ring" \
  --group-id <tester-group-id>

fastforge msstore flight submission upload dist/app-x64.msix \
  --app 9NBLGGH4R315 \
  --flight <flight-id> \
  --replace-pending \
  --commit \
  --wait

fastforge msstore flight delete --app 9NBLGGH4R315 <flight-id>
```

## Catalog 与原始 API

- 商店文案与截图的本地同步见[统一 Catalog](catalog.md)。
- 未封装接口可通过 `fastforge msstore api` 直接调用（路径必须以 `/v1.0/my/` 开头）：

```bash
fastforge msstore api get /v1.0/my/applications
fastforge msstore api post /v1.0/my/applications/9NBLGGH4R315/submissions --input submission.json
```

支持 `get`、`post`、`put`、`patch` 与 `delete`，支持可重复的 `--query KEY=VALUE` 与 `--input <json-file>`。
