# Microsoft Store

English | [简体中文](../../zh-Hans/publishers/msstore.md)

The `msstore` target uploads Windows MSIX/AppX packages to Microsoft Partner Center and optionally commits the submission (or package flight submission) for certification. It works cross-platform from macOS, Linux, and Windows.

## Authentication

Export Microsoft Entra ID client credentials associated with your Partner Center account:

```bash
export MICROSOFT_STORE_TENANT_ID="<tenant-id>"
export MICROSOFT_STORE_CLIENT_ID="<client-id>"
export MICROSOFT_STORE_CLIENT_SECRET="<client-secret>"
```

Or point `MICROSOFT_STORE_CREDENTIALS` to a JSON file (or raw JSON string) containing `tenant_id`, `client_id`, and `client_secret`.

## Publish

Accepts `.msix`, `.msixbundle`, `.msixupload`, `.appx`, `.appxbundle`, `.appxupload`, and `.zip`:

```bash
fastforge publish \
  --path dist/1.0.0+1/my_app-1.0.0+1-windows.msix \
  --target msstore \
  --publish-arg app-id=9NBLGGH4R315 \
  --publish-arg replace-pending=true
```

You can also use the dedicated provider flags (`--msstore-app-id`, `--msstore-flight-id`, `--msstore-commit`, `--msstore-wait`, `--msstore-replace-pending`, `--msstore-keep-existing-packages`, `--msstore-rollout-percentage`, `--msstore-release-notes`):

| Argument | Required | Default | Description |
| --- | :--: | --- | --- |
| `app-id` | Yes | — | Partner Center Store ID (e.g. `9NBLGGH4R315`) |
| `tenant-id` | No | `MICROSOFT_STORE_TENANT_ID` | Microsoft Entra ID tenant ID |
| `client-id` | No | `MICROSOFT_STORE_CLIENT_ID` | Microsoft Entra ID client ID |
| `client-secret` | No | `MICROSOFT_STORE_CLIENT_SECRET` | Microsoft Entra ID client secret |
| `credentials-file` | No | `MICROSOFT_STORE_CREDENTIALS` | JSON credentials file path or JSON content |
| `flight-id` | No | — | Publish to a Package Flight instead of the main store submission |
| `commit` | No | `true` | Commit the submission after upload (`false` keeps a draft) |
| `wait` | No | `false` | When `commit=true`, poll submission status until published or failed |
| `timeout` | No | `30m` | Maximum wait duration when `wait=true` |
| `replace-pending` | No | `false` | Delete an existing uncommitted pending submission before creating a new one |
| `keep-existing-packages` | No | `false` | Keep previously uploaded packages instead of marking them `PendingDelete` |
| `rollout-percentage` | No | — | Enable gradual package rollout at the given percentage (`0`–`100`) |
| `release-notes` | No | — | Set `releaseNotes` across existing listing locales |

The publisher creates a submission, updates `applicationPackages` (or `flightPackages`), packs the artifact into a temporary ZIP, uploads it to the Azure Blob Storage SAS URL returned by Partner Center (using chunked Put Block + Put Block List above 64 MiB), and commits when `commit=true`. The published result URL points to the Partner Center submission page.

## Further Store Management

For listing applications, managing gradual rollouts, package flights, and syncing store listings and screenshots, use `fastforge msstore`. See [Microsoft Store](../stores/msstore.md).
