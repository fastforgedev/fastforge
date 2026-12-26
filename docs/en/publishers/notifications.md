# Release Notifications (Feishu, DingTalk, WeCom, Slack, Discord)

English | [简体中文](../../zh-Hans/publishers/notifications.md)

Fastforge can send structured release cards containing the app version, target, platform, artifact filename and human-readable file size, download link, and changelog to five team chat webhooks:

| Channel | Aliases | Webhook Env Var | Signing Secret Env Var | Message Format |
| --- | --- | --- | --- | --- |
| `feishu` | `lark` | `FEISHU_WEBHOOK_URL`, `LARK_WEBHOOK_URL` | `FEISHU_WEBHOOK_SECRET`, `LARK_WEBHOOK_SECRET` | Interactive card (`msg_type: interactive`) with HMAC-SHA256 `timestamp` + `sign` |
| `dingtalk` | `ding` | `DINGTALK_WEBHOOK_URL` | `DINGTALK_WEBHOOK_SECRET` | `actionCard` (with download button) or `markdown` with HMAC-SHA256 query signature |
| `wecom` | `wechat-work`, `wxwork` | `WECOM_WEBHOOK_URL` | — | Rich `markdown` card with quote metadata and download link |
| `slack` | — | `SLACK_WEBHOOK_URL` | — | Block Kit (`header`, `section` fields, changelog, primary download button) |
| `discord` | — | `DISCORD_WEBHOOK_URL` | — | Rich Embed (`title`, `url`, `color`, inline fields, `description`, `timestamp`) |

## Option 1: Automatic Post-Publish Notification (`fastforge publish --notify`)

Pass `--notify <channels>` to `fastforge publish` to automatically send release cards after each publish target succeeds, pre-populated with the returned download URL, artifact size, version, and changelog:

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

## Option 2: Standalone Command (`fastforge notify`)

Send a notification directly from any CI step or script:

```bash
fastforge notify \
  --channels feishu,dingtalk,wecom,slack,discord \
  --app-name "My App" \
  --app-version 1.2.0 \
  --platform macos \
  --target github \
  --path dist/my-app-1.2.0-macos.dmg \
  --download-url "https://github.com/owner/my-app/releases/download/v1.2.0/my-app-1.2.0-macos.dmg" \
  --changelog "- Improved startup speed\n- Fixed crash on macOS 15"
```

## Option 3: Local Workflow Action (`fastforgedev/actions/notify`)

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

## Option 4: Publisher Targets

Each channel (`feishu`, `dingtalk`, `wecom`, `slack`, `discord`) is also available directly as a `fastforge publish --target <channel>` publisher accepting `webhook-url`, `secret`, `title`, `app-name`, `download-url`, `platform`, `changelog`, and `changelog-file` arguments.
