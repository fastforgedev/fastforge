# Microsoft Store

[English](../../en/publishers/msstore.md) | 简体中文

`msstore` target 将 Windows MSIX/AppX 产物上传到 Microsoft Partner Center，并可自动提交审核（或发布至 Package Flight）。该发布器纯 HTTP 实现，支持在 macOS、Linux 与 Windows 跨平台运行。

## 认证

导出已关联 Partner Center 账号的 Microsoft Entra ID 凭证：

```bash
export MICROSOFT_STORE_TENANT_ID="<tenant-id>"
export MICROSOFT_STORE_CLIENT_ID="<client-id>"
export MICROSOFT_STORE_CLIENT_SECRET="<client-secret>"
```

也可以将 `MICROSOFT_STORE_CREDENTIALS` 设为包含 `tenant_id`、`client_id`、`client_secret` 的 JSON 文件路径或 JSON 内容。

## 发布

支持 `.msix`、`.msixbundle`、`.msixupload`、`.appx`、`.appxbundle`、`.appxupload` 与 `.zip`：

```bash
fastforge publish \
  --path dist/1.0.0+1/my_app-1.0.0+1-windows.msix \
  --target msstore \
  --publish-arg app-id=9NBLGGH4R315 \
  --publish-arg replace-pending=true
```

也支持直接使用专有选项（`--msstore-app-id`、`--msstore-flight-id`、`--msstore-commit`、`--msstore-wait`、`--msstore-replace-pending`、`--msstore-keep-existing-packages`、`--msstore-rollout-percentage`、`--msstore-release-notes`）：

| 参数 | 必填 | 默认值 | 说明 |
| --- | :--: | --- | --- |
| `app-id` | 是 | — | Partner Center Store ID（如 `9NBLGGH4R315`） |
| `tenant-id` | 否 | `MICROSOFT_STORE_TENANT_ID` | Microsoft Entra ID Tenant ID |
| `client-id` | 否 | `MICROSOFT_STORE_CLIENT_ID` | Microsoft Entra ID Client ID |
| `client-secret` | 否 | `MICROSOFT_STORE_CLIENT_SECRET` | Microsoft Entra ID Client Secret |
| `credentials-file` | 否 | `MICROSOFT_STORE_CREDENTIALS` | JSON 凭证文件路径或 JSON 字符串 |
| `flight-id` | 否 | — | 发布至指定 Package Flight，而非主商店提交 |
| `commit` | 否 | `true` | 上传后是否立即提交审核（`false` 时保留为草稿） |
| `wait` | 否 | `false` | `commit=true` 时是否轮询状态直至发布成功或失败 |
| `timeout` | 否 | `30m` | `wait=true` 时的最大等待时长 |
| `replace-pending` | 否 | `false` | 若存在未提交草稿，是否先删除再新建 |
| `keep-existing-packages` | 否 | `false` | 保留已有包而不标记为 `PendingDelete` |
| `rollout-percentage` | 否 | — | 开启分阶段发布并设置初始比例（`0`–`100`） |
| `release-notes` | 否 | — | 为已有语言 listing 批量更新 `releaseNotes` |

发布器会创建提交、更新 `applicationPackages`（或 `flightPackages`）、将产物打成临时 ZIP 并上传到 Partner Center 返回的 Azure Blob Storage SAS 地址（超过 64 MiB 自动分块上传），在 `commit=true` 时提交审核并返回 Partner Center 提交页面链接。

## 后续管理

查询应用列表、管理分阶段发布、Package Flights 以及同步商店多语言文案与截图，请使用 `fastforge msstore`，见 [Microsoft Store](../stores/msstore.md)。
