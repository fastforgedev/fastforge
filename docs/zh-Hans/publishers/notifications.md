# 多渠道发布通知（飞书、钉钉、企业微信、Slack、Discord）

[English](../../en/publishers/notifications.md) | 简体中文

Fastforge 支持通过 Webhook 向团队群聊发送包含版本号、发布目标、平台、产物文件名、产物大小、下载链接与变更日志的结构化卡片通知，覆盖五个主流渠道：

| 渠道 | 别名 | Webhook 环境变量 | 加签密钥环境变量 | 消息格式 |
| --- | --- | --- | --- | --- |
| `feishu` | `lark` | `FEISHU_WEBHOOK_URL`、`LARK_WEBHOOK_URL` | `FEISHU_WEBHOOK_SECRET`、`LARK_WEBHOOK_SECRET` | 飞书交互式卡片（`msg_type: interactive`），支持 HMAC-SHA256 `timestamp` + `sign` 加签 |
| `dingtalk` | `ding` | `DINGTALK_WEBHOOK_URL` | `DINGTALK_WEBHOOK_SECRET` | `actionCard`（带下载按钮）或 `markdown`，支持 HMAC-SHA256 URL 加签 |
| `wecom` | `wechat-work`、`wxwork` | `WECOM_WEBHOOK_URL` | — | 企业微信 `markdown` 卡片（引用字段 + 下载链接 + 变更日志） |
| `slack` | — | `SLACK_WEBHOOK_URL` | — | Slack Block Kit（标题、字段网格、变更日志与下载按钮） |
| `discord` | — | `DISCORD_WEBHOOK_URL` | — | Discord Embed 富文本卡片（标题、链接、内联字段、描述与时间戳） |

## 方式一：发布成功后自动通知（`fastforge publish --notify`）

在 `fastforge publish` 中传入 `--notify <channels>`，每次发布成功后会自动携带返回的下载链接、产物大小、版本号和变更日志发送通知卡片：

```bash
export SLACK_WEBHOOK_URL="https://hooks.slack.com/services/..."
export FEISHU_WEBHOOK_URL="https://open.feishu.cn/open-apis/bot/v2/hook/..."
export FEISHU_WEBHOOK_SECRET="..."

fastforge publish \
  --path dist/my-app-1.2.0-macos.dmg \
  --target github \
  --github-repo owner/my-app \
  --app-version 1.2.0 \
  --notify slack,feishu \
  --notify-app-name "My App" \
  --notify-changelog-file RELEASE_NOTES.md
```

## 方式二：独立命令（`fastforge notify`）

在任意 CI 步骤或脚本中直接发送发布通知：

```bash
fastforge notify \
  --channels feishu,dingtalk,wecom,slack,discord \
  --app-name "My App" \
  --app-version 1.2.0 \
  --platform macos \
  --target github \
  --path dist/my-app-1.2.0-macos.dmg \
  --download-url "https://github.com/owner/my-app/releases/download/v1.2.0/my-app-1.2.0-macos.dmg" \
  --changelog "- 提升启动速度\n- 修复 macOS 15 崩溃问题"
```

## 方式三：本地工作流 Action（`fastforgedev/actions/notify`）

```yaml
- name: Notify release channels
  uses: fastforgedev/actions/notify@main
  with:
    channels: slack,feishu,discord
    app-name: My App
    app-version: ${{ inputs.version }}
    target: github
    path: dist/my-app.dmg
    download-url: ${{ steps.publish.outputs.message }}
    changelog-file: RELEASE_NOTES.md
```

## 方式四：作为发布器 Target 调用

五个渠道（`feishu`、`dingtalk`、`wecom`、`slack`、`discord`）也可以直接作为 `fastforge publish --target <channel>` 的发布目标调用，支持 `webhook-url`、`secret`、`title`、`app-name`、`download-url`、`platform`、`changelog` 和 `changelog-file` 参数。
