# Microsoft Store

English | [简体中文](../../zh-Hans/stores/msstore.md)

`fastforge msstore` talks directly to the Partner Center Microsoft Store Submission API v1.0 (`manage.devcenter.microsoft.com`), covering application lookup, MSIX/AppX submissions, gradual package rollouts, package flights, catalog synchronization, and raw API calls.

## Prerequisites

Partner Center cannot create a brand-new application listing through the Submission API. Before automating releases with Fastforge:

1. Reserve the app name and publish at least one initial submission manually in Partner Center (including age ratings, pricing, and market availability).
2. Associate a Microsoft Entra ID (Azure AD) application with your Partner Center account under **Account settings -> User management -> Microsoft Entra applications** and grant it Manager/Developer permissions.

## Authentication

Export your Entra ID client credentials as environment variables:

```bash
export MICROSOFT_STORE_TENANT_ID="<tenant-id>"
export MICROSOFT_STORE_CLIENT_ID="<client-id>"
export MICROSOFT_STORE_CLIENT_SECRET="<client-secret>"
```

Alternatively, provide a JSON file path or raw JSON string via `MICROSOFT_STORE_CREDENTIALS`:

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

## Applications

```bash
fastforge msstore app list
fastforge msstore app list --limit 20 --json id,primaryName
fastforge msstore app view 9NBLGGH4R315
```

`app list` follows Partner Center `@nextLink` pagination automatically (bounded by `--limit` when provided).

## Submissions

```bash
fastforge msstore submission list --app 9NBLGGH4R315
fastforge msstore submission view --app 9NBLGGH4R315 --pending
fastforge msstore submission create --app 9NBLGGH4R315 --replace-pending
fastforge msstore submission delete --app 9NBLGGH4R315 <submission-id>
```

Upload one or more `.msix` / `.msixbundle` / `.msixupload` / `.appx` / `.appxbundle` / `.appxupload` packages, optionally updating release notes, configuring a gradual rollout, committing, and waiting for publication:

```bash
fastforge msstore submission upload dist/app-x64.msix \
  --app 9NBLGGH4R315 \
  --replace-pending \
  --release-notes "Bug fixes and performance improvements" \
  --rollout-percentage 20 \
  --commit \
  --wait \
  --timeout 30m
```

- Partner Center allows only one uncommitted pending submission per app. By default, Fastforge fails if one already exists; pass `--replace-pending` to delete it first or `--submission-id <id>` to reuse it.
- Existing `Uploaded` packages are marked `PendingDelete` unless `--keep-existing-packages` is passed.
- Packages are packed into a temporary ZIP and uploaded to the submission's Azure Blob Storage SAS URL (`fileUploadUrl`), automatically switching to Azure Put Block + Put Block List for archives larger than 64 MiB.
- Do not edit an API-created draft manually in the Partner Center web portal while managing it via CLI.

Commit or track an existing submission:

```bash
fastforge msstore submission commit --app 9NBLGGH4R315 <submission-id> --wait
fastforge msstore submission status --app 9NBLGGH4R315 <submission-id> --wait --timeout 30m
```

## Gradual Package Rollout

```bash
fastforge msstore rollout update --app 9NBLGGH4R315 <submission-id> --percentage 50
fastforge msstore rollout halt --app 9NBLGGH4R315 <submission-id>
fastforge msstore rollout finalize --app 9NBLGGH4R315 <submission-id>
```

## Package Flights

Manage beta/ring distribution flights and flight submissions:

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

## Catalog and Raw API

- Store listing and screenshot synchronization is documented in [Unified Catalog](catalog.md).
- Call any Partner Center endpoint directly via `fastforge msstore api` (paths must start with `/v1.0/my/`):

```bash
fastforge msstore api get /v1.0/my/applications
fastforge msstore api post /v1.0/my/applications/9NBLGGH4R315/submissions --input submission.json
```

Supported methods are `get`, `post`, `put`, `patch`, and `delete`, with repeatable `--query KEY=VALUE` and optional `--input <json-file>`.
