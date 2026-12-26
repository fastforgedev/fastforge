# Huawei AppGallery Connect

English | [简体中文](../../zh-Hans/stores/appgallery.md)

`fastforge appgallery` calls the AppGallery Connect Publishing API directly. The generated client covers app lookup and metadata, package queries, upload preparation, and release submission.

The CLI provides `app`, `package`, `release`, `catalog`, and `api` subcommands. Global options are `--json <FIELDS>`, `--verbose`, `--debug`, and `--no-color`. AppGallery is also integrated into [unified catalog synchronization](catalog.md).

## Authentication

Service accounts are recommended by Huawei. Set `APP_GALLERY_SERVICE_ACCOUNT_JSON` to either the downloaded credential JSON or its file path:

```bash
export APP_GALLERY_SERVICE_ACCOUNT_JSON=/secure/appgallery-private.json
```

`APP_GALLERY_SERVICE_ACCOUNT_KEY` is accepted as an alias with the same format (JSON content or file path); `APP_GALLERY_SERVICE_ACCOUNT_JSON` is checked first.

The legacy API client flow is also supported:

```bash
export APP_GALLERY_CLIENT_ID=client-id
export APP_GALLERY_CLIENT_SECRET=client-secret
```

When both are present, service-account authentication takes precedence.

## Apps

```bash
fastforge appgallery app resolve com.example.myapp
fastforge appgallery app view <app-id>
fastforge appgallery app view <app-id> --lang en-US --json appInfo,languages
```

- `app resolve` accepts up to 50 package names and maps them to AppGallery app IDs. `--package-types` is passed through to the API.
- `app view` accepts `--lang` and `--release-type` (default `1`).

## Packages

```bash
fastforge appgallery package list <app-id>
fastforge appgallery package status <app-id> <package-id>
fastforge appgallery package upload dist/app-release.aab --app-id <app-id> --wait --timeout 30m
```

- `package list` accepts `--offset` (default `0`) and `--limit` (default `10`, range 1–100), and shows each package's file name, version, version code, package ID, and size.
- `package status` accepts one or more package IDs and shows the AAB compilation status and failure reason.
- `package upload` requests an OBS upload URL, uploads the APK or AAB file, registers it with AppGallery Connect (`--release-type` default `1`, `--release-phase` default `0`), and when `--wait` is passed, polls package compilation status until it succeeds, fails, or hits `--timeout` (default `30m`).

## Catalog Synchronization

```bash
fastforge appgallery catalog pull --app <app-id> --output .fastforge/stores/appgallery
fastforge appgallery catalog push --app <app-id> --input .fastforge/stores/appgallery --dry-run
fastforge appgallery catalog push --app <app-id> --input .fastforge/stores/appgallery
```

- Pulls `app.yaml`, `languages/<lang>.yaml`, and downloadable images atomically into `<output>/<app-id>/`.
- `push --dry-run` compares local YAML against remote AppGallery state and prints field-level diffs without mutating the store. See [Unified Catalog](catalog.md) for the full directory layout.

## Submit for Review

```bash
fastforge appgallery release <app-id>
fastforge appgallery release <app-id> --release-time "2026-08-20T08:00:00+0800"
```

`--release-type` is passed through as the API's `releaseType` (default `1`). A typical flow is to upload with `fastforge publish --target appgallery`, confirm compilation with `package status`, and then run `release`.

## Raw API

Endpoints not yet exposed as typed commands can be called with an authenticated relative path:

```bash
fastforge appgallery api get /api/publish/v2/app-info \
  --query appId=<app-id>
fastforge appgallery api put /api/publish/v2/app-language-info \
  --query appId=<app-id> --input language.json
```

Supported methods are `get`, `post`, `put`, `patch`, and `delete`. The path must start with `/api/`, `--query KEY=VALUE` can be repeated, and `--input` points to a JSON request body file.

The checked-in source specification is [`scripts/generate/specs/app_gallery_connect.openapi.yaml`](../../../scripts/generate/specs/app_gallery_connect.openapi.yaml). Huawei publishes HTML API reference pages rather than a downloadable OAS document, so this normalized OpenAPI 3 file is maintained from the official reference and regenerated with:

```bash
python3 scripts/generate/app_gallery_connect.py
```

Official references: [Getting Started](https://developer.huawei.com/consumer/en/doc/appgallery-connect-guides/agcapi-getstarted-0000001111845114), [Querying App Information](https://developer.huawei.com/consumer/en/doc/AppGallery-connect-References/agcapi-app-info-query-0000001158365045).
