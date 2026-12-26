# Desktop Auto-Update Feeds

English | [简体中文](../../zh-Hans/publishers/update-feeds.md)

`fastforge feed` (alias `fastforge appcast`) generates desktop auto-update manifests that can be uploaded alongside your release artifacts (for example to GitHub Releases, S3, OSS, COS, or Cloudflare R2):

- **Sparkle 2 `appcast.xml`** (`fastforge feed sparkle`): pure-Rust Ed25519 (EdDSA) signing, file size, release notes, and incremental historical `<item>` merging.
- **Windows MSIX `.appinstaller`** (`fastforge feed appinstaller`): extracts `Identity` metadata directly from a packaged `.msix`/`.msixbundle` (or `AppxManifest.xml`) and renders `<UpdateSettings>`.
- **Generic `latest.json`** (`fastforge feed json`): cross-platform JSON manifest aggregating per-platform URLs, SHA-256 checksums, file sizes, and optional Ed25519 signatures with incremental multi-platform merging.

## Sparkle 2 `appcast.xml`

Generate an Ed25519 signing keypair (store `SPARKLE_ED_PRIVATE_KEY` as a CI secret and put `SUPublicEDKey` in your macOS `Info.plist`):

```bash
fastforge feed keygen
```

Generate or incrementally update `appcast.xml`:

```bash
export SPARKLE_ED_PRIVATE_KEY=<base64-ed25519-private-key>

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

- `--app-version 1.2.3+45` automatically sets `sparkle:shortVersionString` to `1.2.3` and `sparkle:version` to `45` (override explicitly with `--short-version` / `--build-version`).
- `--ed-private-key` / `--ed-private-key-file` / `SPARKLE_ED_PRIVATE_KEY` / `SPARKLE_PRIVATE_KEY` accept Sparkle's Base64 32-byte seed, 64-byte `seed || pubkey`, or PKCS#8 PEM format.
- `--merge <existing.xml>` or `--in-place` preserves historical `<item>` entries and replaces matching `(version, shortVersionString, os, channel)` entries instead of duplicating them. Use `--max-items <N>` to bound feed history.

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

- `--path` reads `<Identity Name Publisher Version ProcessorArchitecture>` directly from `AppxManifest.xml` inside `.msix`/`.appx` (or `AppxMetadata/AppxBundleManifest.xml` inside `.msixbundle`/`.appxbundle`, or a standalone `.appxmanifest` file).
- Override any field with `--name`, `--publisher`, `--version`, `--arch`, or `--bundle`.
- `<AutomaticBackgroundTask />` is enabled by default (disable with `--no-background-task`).

## Cross-Platform `latest.json`

Aggregate multiple platforms in one command:

```bash
fastforge feed json \
  --version 1.2.3 \
  --notes-file RELEASE_NOTES.md \
  --artifact darwin-aarch64=dist/MyApp-arm64.dmg=https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-arm64.dmg \
  --artifact windows-x86_64=dist/MyApp-x64.exe=https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-x64.exe \
  --output dist/latest.json
```

Or merge platform entries incrementally across separate CI matrix jobs (pass `--in-place` or `--merge existing.json`; entries are merged when `version` matches and reset cleanly on a new `version`):

```bash
fastforge feed json \
  --version 1.2.3 \
  --platform linux-x86_64 \
  --path dist/MyApp-x64.AppImage \
  --download-url https://github.com/owner/my-app/releases/download/v1.2.3/MyApp-x64.AppImage \
  --output dist/latest.json \
  --in-place
```

## Workflow Action (`fastforgedev/actions/feed`)

Use the built-in `fastforgedev/actions/feed` action in `.fastforge/workflows/*.yml`, then publish its `steps.<id>.outputs.path` output:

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
