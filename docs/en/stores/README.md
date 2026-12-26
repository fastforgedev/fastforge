# Store Management

English | [简体中文](../../zh-Hans/stores/README.md)

Store commands have a different responsibility from the general `publish` command. Publishers upload one artifact, while store commands query apps, manage versions and tracks, submit reviews, and synchronize metadata and images.

## Entry Points

| Entry point            | Purpose                                   | Documentation                    |
| ---------------------- | ----------------------------------------- | -------------------------------- |
| `fastforge appstore`   | App Store Connect API, builds, and review | [App Store Connect](appstore.md) |
| `fastforge appgallery` | Huawei apps, packages, and releases       | [AppGallery Connect](appgallery.md) |
| `fastforge googleplay` | Google Play edits, AABs, and tracks       | [Google Play](googleplay.md)     |
| `fastforge msstore`    | Microsoft Store submissions, flights, and rollouts | [Microsoft Store](msstore.md) |
| `fastforge store`      | List configured apps; App Store, AppGallery, Google Play, and Microsoft Store catalogs | [Unified Catalog](catalog.md)    |

## Project Configuration

The store application list lives in `.fastforge/config.yaml`:

```yaml
stores:
  appstore:
    apps:
      - bundle_id: com.example.myapp
        app_id: "1234567890"
  appgallery:
    apps:
      - app_id: "987654321"
        package_name: com.example.myapp
  googleplay:
    apps:
      - package_name: com.example.myapp
        track: production
  msstore:
    apps:
      - app_id: "9NBLGGH4R315"
        name: My Windows App
```

```bash
fastforge store list
```

Provide authentication credentials through process environment variables. See [Store Configuration](configuration.md) for all fields.

## Output Options

The `appstore`, `appgallery`, `googleplay`, and `msstore` commands support:

- `--json <FIELDS>`
- `--verbose`
- `--debug`
- `--no-color`

`--json` takes a comma-separated list of fields and prints the selected fields of typed query results as JSON (an unknown field fails and lists the available ones); raw `api`, `catalog`, and `appgallery release` commands ignore it. `--verbose` logs request and workflow diagnostics to stderr, `--debug` adds detailed HTTP status and payload diagnostics, and `--no-color` disables ANSI styling in table output (the `NO_COLOR` environment variable is also respected).

`appstore` and `googleplay` also accept `--limit <LIMIT>`. In `appstore` it is passed to `app list`, `build list`, `version list`, `submission list`, and `submission items`; in `googleplay` it caps list output such as `track list`. For `appgallery`, `package list` has its own `--limit` and `--offset`. In `appstore`, `--paginate` follows `links.next` across pages in `app list`, `build list`, `version list`, `submission list`, `submission items`, `testflight`, and `api get`.
