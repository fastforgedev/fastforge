# 桌面端自动更新清单

[English](../../en/publishers/update-feeds.md) | 简体中文

`fastforge feed`（别名 `fastforge appcast`）用于生成桌面端自动更新描述文件，生成后可直接随安装包一并上传到 GitHub Releases、S3、OSS、COS 或 Cloudflare R2：

- **Sparkle 2 `appcast.xml`**（`fastforge feed sparkle`）：纯 Rust Ed25519（EdDSA）签名、自动计算文件体积、写入 Release Notes 并支持增量合并历史版本条目。
- **Windows MSIX `.appinstaller`**（`fastforge feed appinstaller`）：直接从已打包的 `.msix`/`.msixbundle`（或 `AppxManifest.xml`）提取 `Identity` 元数据并生成 `<UpdateSettings>` 后台更新策略。
- **通用 `latest.json`**（`fastforge feed json`）：汇总多平台产物下载 URL、SHA-256、体积与可选 Ed25519 签名，支持跨平台 CI 增量合并。

## Sparkle 2 `appcast.xml`

生成 Ed25519 签名密钥对（将 `SPARKLE_ED_PRIVATE_KEY` 存入 CI 密钥，将 `SUPublicEDKey` 写入 macOS `Info.plist`）：

```bash
fastforge feed keygen
```

生成或增量更新 `appcast.xml`：

```bash
export SPARKLE_ED_PRIVATE_KEY=<base64-ed25519-私钥>

fastforge feed sparkle \
  --path dist/1.2.3/MyApp-1.2.3.dmg \
  --download-url https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3.dmg \
  --app-version 1.2.3+45 \
  --title "My App" \
  --link https://example.com \
  --min-system-version 12.0 \
  --release-notes-file CHANGELOG-1.2.3.html \
  --output dist/appcast.xml \
  --in-place
```

- `--app-version 1.2.3+45` 会自动拆分 `sparkle:shortVersionString` 为 `1.2.3`、`sparkle:version` 为 `45`（亦可用 `--short-version` / `--build-version` 显式覆盖）。
- `--ed-private-key` / `--ed-private-key-file` / `SPARKLE_ED_PRIVATE_KEY` / `SPARKLE_PRIVATE_KEY` 均支持 Sparkle 2 的 Base64 32 字节种子、64 字节 `seed || pubkey` 及 PKCS#8 PEM 格式。
- `--merge <existing.xml>` 或 `--in-place` 会保留历史 `<item>` 条目，并在 `(version, shortVersionString, os, channel)` 相同时就地替换，避免重复；可用 `--max-items <N>` 限制条目数量。

## Windows MSIX `.appinstaller`

```bash
fastforge feed appinstaller \
  --path dist/1.2.3/MyApp-1.2.3-x64.msix \
  --uri https://downloads.example.com/MyApp.appinstaller \
  --package-uri https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3-x64.msix \
  --hours-between-update-checks 0 \
  --show-prompt \
  --force-update \
  --output dist/MyApp.appinstaller
```

- `--path` 会自动解析 `.msix`/`.appx` 内的 `AppxManifest.xml`（或 `.msixbundle`/`.appxbundle` 内的 `AppxMetadata/AppxBundleManifest.xml`，亦支持独立 `.appxmanifest` 文件）。
- 可使用 `--name`、`--publisher`、`--version`、`--arch` 或 `--bundle` 覆盖任一字段。
- 默认开启 `<AutomaticBackgroundTask />`（传 `--no-background-task` 关闭）。

## 跨平台通用 `latest.json`

单条命令汇总多个平台：

```bash
fastforge feed json \
  --version 1.2.3 \
  --notes-file RELEASE_NOTES.md \
  --artifact darwin-aarch64=dist/MyApp-arm64.dmg=https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-arm64.dmg \
  --artifact windows-x86_64=dist/MyApp-x64.exe=https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-x64.exe \
  --output dist/latest.json
```

也可在多平台 CI 矩阵任务中按平台增量合并（传入 `--in-place` 或 `--merge existing.json`；同一版本号会合并 `platforms`，新版本号会重置为新版本条目）：

```bash
fastforge feed json \
  --version 1.2.3 \
  --platform linux-x86_64 \
  --path dist/MyApp-x64.AppImage \
  --download-url https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-x64.AppImage \
  --output dist/latest.json \
  --in-place
```

## 工作流 Action（`fastforgedev/actions/feed`）

在 `.fastforge/workflows/*.yml` 中使用内置的 `fastforgedev/actions/feed` 动作生成清单，并可将输出 `steps.<id>.outputs.path` 直接交给 `fastforgedev/actions/publish` 上传：

```yaml
- id: appcast
  uses: fastforgedev/actions/feed@v1
  with:
    type: sparkle
    path: dist/1.2.3/MyApp-1.2.3.dmg
    download-url: https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-1.2.3.dmg
    app-version: 1.2.3+45
    output: dist/appcast.xml
    in-place: "true"

- uses: fastforgedev/actions/publish@v1
  with:
    path: ${{ steps.appcast.outputs.path }}
    target: github
```
