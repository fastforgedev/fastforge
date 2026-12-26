# Google Play

[English](../../en/stores/googleplay.md) | 简体中文

`fastforge googleplay` 直接操作 Google Play Developer API，覆盖应用校验、edit、AAB 上传、track 和 catalog。

## 认证

`GOOGLE_PLAY_SERVICE_ACCOUNT_JSON` 可以是完整服务账号 JSON 或文件路径：

```bash
export GOOGLE_PLAY_SERVICE_ACCOUNT_JSON="$PWD/service-account.json"
```

服务账号需要目标应用的 Google Play Developer API 权限。

## 应用

```bash
fastforge googleplay app view com.example.myapp
fastforge googleplay app check com.example.myapp
```

`app view` 只输出 package name 和 Play Console 链接，不调用 API。`app check` 通过创建并删除一个 edit 来校验访问权限。

## Edit 工作流

大多数写操作发生在 edit 中：

```bash
fastforge googleplay edit create \
  --package-name com.example.myapp

fastforge googleplay edit commit \
  --package-name com.example.myapp \
  --edit-id <edit-id>
```

不再需要 edit 时可以使用 `edit delete`。

## 上传 AAB

复用现有 edit：

```bash
fastforge googleplay bundle upload dist/app-release.aab \
  --package-name com.example.myapp \
  --edit-id <edit-id>
```

也可以在上传时指定 track、分阶段灰度比例、多语言更新日志并直接提交：

```bash
fastforge googleplay bundle upload dist/app-release.aab \
  --package-name com.example.myapp \
  --track production \
  --release-name '1.0.0 (1)' \
  --rollout 0.1 \
  --release-note 'en-US=Bug fixes and performance improvements' \
  --release-note 'zh-CN=修复已知问题并优化性能' \
  --in-app-update-priority 3 \
  --commit
```

- 只接受 `.aab` 文件。
- 未指定 `--edit-id` 时会新建 edit；未指定 `--commit` 时该 edit 保持未提交状态，输出中会包含 edit ID。
- 未指定 `--track` 时只上传 bundle，不会分配到任何 track（`--rollout`、更新日志与 `--in-app-update-priority` 需要配合 `--track` 使用）。
- `--rollout <FRACTION>`（别名 `--user-fraction`）取值范围为 `(0, 1]`。传入 `0 < rollout < 1` 时默认使用 `--status inProgress`；未传 `--rollout` 时 `--status` 默认 `completed`。`--release-name` 默认使用去掉 `.aab` 扩展名的 AAB 文件名。
- 多语言更新日志支持可重复的 `--release-note LOCALE=TEXT`（或 `LOCALE=@FILE`，别名 `--changelog`）、`--release-notes-dir <DIR>`（`<locale>.txt` 文件）与 `--release-notes-file <FILE>`（YAML/JSON 映射或 `[{language, text}]` 数组）。

## Track

```bash
fastforge googleplay track list --package-name com.example.myapp
fastforge googleplay track view production --package-name com.example.myapp

fastforge googleplay track update production \
  --package-name com.example.myapp \
  --version-code 42 \
  --rollout 0.1 \
  --release-notes-dir ./changelogs \
  --commit

# 将 beta 轨道版本晋级到 production 并以 10% 比例灰度发布
fastforge googleplay track promote \
  --package-name com.example.myapp \
  --from beta \
  --to production \
  --rollout 0.1 \
  --commit

# 暂停、恢复/扩大灰度比例，或全量发布至 100%
fastforge googleplay track halt production --package-name com.example.myapp --commit
fastforge googleplay track resume production --package-name com.example.myapp --rollout 0.5 --commit
fastforge googleplay track complete production --package-name com.example.myapp --commit
```

- Track 名称包括 `internal`、`alpha`、`beta`、`production` 以及自定义 track。
- 所有 `track` 子命令的 `--edit-id` 均为可选。只读命令（`list`、`view`）未传 `--edit-id` 时会自动创建并清理临时 edit；写命令（`update`、`promote`、`halt`、`resume`、`complete`）未传 `--edit-id` 时会新建 edit，仅在传入 `--commit` 时自动提交。
- `track update` 的 `--release-name` 默认为 `release <version-code>`，支持可重复的 `--version-code`、`--rollout`、`--status`、`--in-app-update-priority` 与多语言更新日志。
- `track promote` 会从 `--from` 轨道选取当前活跃 release（或匹配 `--version-code` 的 release）复制到 `--to` 轨道，默认保留原 release 名称、更新优先级与更新日志，并可按需覆盖或合并。
- `track halt` 将 `inProgress` 灰度发布暂停为 `halted`；`track resume` 恢复 `halted` 灰度发布（也可通过 `--rollout` 调整灰度比例，传 `1.0` 时全量完成）；`track complete` 将 `inProgress` 或 `halted` 发布全量完成为 `completed`（100%）。

## Catalog 与原始 API

- Listing、图片和 track 元数据同步见[统一 Catalog](catalog.md)。
- 未封装接口可以通过 `fastforge googleplay api` 调用：

```bash
fastforge googleplay api get /applications/com.example.myapp/edits/<edit-id>/tracks
fastforge googleplay api put /applications/com.example.myapp/edits/<edit-id>/tracks/beta \
  --input track.json
```

支持的方法为 `get`、`post`、`put`、`patch` 和 `delete`。路径相对于 `androidpublisher/v3`，且必须以 `/applications/` 开头；`--query KEY=VALUE` 可重复传入，`post`/`put`/`patch` 可用 `--input` 指定 JSON 请求体文件。
