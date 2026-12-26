# Unified Catalog

English | [简体中文](../../zh-Hans/stores/catalog.md)

Catalog synchronization stores App Store, AppGallery, Google Play, and Microsoft Store metadata and images in a local directory for version control, bulk editing, and repeatable publishing.

## Bulk Synchronization

First register apps in `.fastforge/config.yaml`, then run:

```bash
fastforge store catalog pull
fastforge store catalog push --dry-run
fastforge store catalog push
```

- The command processes every App Store app in configuration order, then AppGallery, then Google Play, then Microsoft Store.
- App Store entries use `bundle_id` (falling back to `app_id`) and `apps[].platform`; older configurations without `platform` default to `IOS`.
- Bulk commands use the default directories. Pass `--dry-run` to `fastforge store catalog push` to compare every configured store against remote state and preview field-level and image-level diffs without mutating any store.
- A failure for one application does not stop subsequent applications, but the process exits with an error if any application failed.
- Two App Store entries with the same bundle ID and different platforms (for example `IOS` and `MAC_OS`) safely share `<bundle-id>/`: pulling one platform preserves other platforms' `versions/<PLATFORM>/` subdirectories and `.manifest.yaml` entries, and pushing scopes version changes to each entry's configured platform.

## Default Directory

```text
.fastforge/stores/
├── appstore/
│   └── com.example.myapp/
├── appgallery/
│   └── 987654321/
├── googleplay/
│   └── com.example.myapp/
└── msstore/
    └── 9NBLGGH4R315/
```

## Synchronize App Store Separately

```bash
fastforge appstore catalog pull \
  --app com.example.myapp \
  --platform MAC_OS \
  --version 1.0.0 \
  --output .fastforge/stores/appstore

fastforge appstore catalog push \
  --app com.example.myapp \
  --platform MAC_OS \
  --input .fastforge/stores/appstore \
  --dry-run
```

`--app` accepts the same identifiers as `appstore app view`. `--output` and `--input` are roots; the resolved bundle ID directory is appended. `--platform` defaults to `IOS` on `pull`, and omitting `--version` pulls every version for that platform. On `push`, `--platform` is optional and restricts version pushes to that platform.

Catalog pull stages a complete snapshot beside the destination and atomically replaces `<bundle-id>/` only after every required request and write succeeds. A failed pull discards its staged files and preserves the previous snapshot. Sibling platforms under `versions/<OTHER_PLATFORM>/` (and sibling versions when `--version` is set) plus their `.manifest.yaml` entries are preserved automatically across pulls, while the pulled slice replaces stale files cleanly. A failed screenshot or preview download only prints a warning and leaves that file out, and media that has no download URL yet is written as an empty placeholder file; check for both before pushing.

Directory structure:

```text
<bundle-id>/
├── app.yaml
├── app_info.yaml
├── info/
│   └── en-US.yaml
├── versions/
│   └── IOS/
│       └── 1.0.0/
│           ├── version.yaml
│           ├── review.yaml
│           ├── review.d/
│           │   └── <attachment-id>.yaml
│           └── en-US/
│               ├── localization.yaml
│               ├── screenshots/
│               │   └── <DISPLAY_TYPE>/001.png
│               └── previews/
│                   └── <PREVIEW_TYPE>/001_<id>.mov
└── .manifest.yaml
```

- `app.yaml` records the bundle ID, name, primary locale, and SKU; it is not pushed.
- `app_info.yaml` manages primary, secondary, and subcategories.
- `info/<locale>.yaml` stores app-info localizations such as name, subtitle, and privacy policy URL.
- `version.yaml` stores version-level fields (`_id`, `platform`, `versionString`, `state`, `copyright`).
- `review.yaml` stores App Review details; `review.d/` stores review attachment metadata.
- `localization.yaml` stores locale-specific fields such as description, keywords, what's new, promotional text, and URLs.
- `.manifest.yaml` stores remote screenshot IDs and checksums for each screenshot set.

Pull removes duplication across versions. For each platform, versions are processed from oldest to newest, and localization fields, copyright, `review.yaml`, and screenshot or preview sets are written only when they differ from the previous version. Sparse version directories are expected.

Push behavior:

- `app_info.yaml` and `info/<locale>.yaml` are updated; missing locales are created. Remote locales are never deleted.
- Only `copyright` from `version.yaml` is pushed. A version directory without a matching remote version is skipped; push does not create versions.
- `localization.yaml` updates changed fields and creates missing locales. Remote locales are never deleted.
- Screenshots are synchronized per display-type directory that contains files (PNG or JPEG only; any other non-hidden file fails the push). Missing screenshot sets are created: unchanged files are reused by checksum, new files are uploaded, remote screenshots without a local file are deleted, and order follows local file names. An empty or missing directory leaves the remote set unchanged.
- Previews are pulled but not pushed.
- `review.yaml` is updated or created. `review.d/` only updates existing attachments; new attachments are not uploaded.
- `push --dry-run` queries App Store Connect read-only and prints field-level (`create`/`update`/`unchanged`) and screenshot-level (`+upload`/`-delete`/`=reuse`/`reorder`) diffs without mutating remote state.

## Synchronize AppGallery Separately

```bash
fastforge appgallery catalog pull \
  --app 987654321 \
  --output .fastforge/stores/appgallery

fastforge appgallery catalog push \
  --app 987654321 \
  --input .fastforge/stores/appgallery \
  --dry-run
```

`--app` accepts either a numeric AppGallery app ID or a package name (resolved automatically via `getAppIds`). `--output` and `--input` are roots; the resolved app ID directory is appended. `pull` stages a complete snapshot beside the destination and atomically replaces `<app-id>/` on success.

Directory structure:

```text
<app-id>/
├── app.yaml
├── languages/
│   └── <lang>.yaml
└── images/
    └── <lang>/
        ├── icon/001.png
        └── device_<type>/screenshots/001.png
```

- `app.yaml` stores editable AppGallery app metadata (`defaultLang`, `parentType`, `childType`, `grandChildType`, `privacyPolicy`, `isFree`, `publishCountry`) plus `appId`.
- `languages/<lang>.yaml` stores per-language fields (`appName`, `appDesc`, `briefInfo`, `newFeatures`, `icon`, `introPic`).
- `push --dry-run` compares local `app.yaml` and `languages/*.yaml` against remote AppGallery state and prints field-level diffs without mutating the store.
- Live `push` updates only changed fields/languages via `updateAppInfo` and `updateAppLanguageInfo`, skipping unchanged resources.

## Synchronize Google Play Separately

```bash
fastforge googleplay catalog pull \
  --package-name com.example.myapp \
  --output .fastforge/stores/googleplay

fastforge googleplay catalog push \
  --package-name com.example.myapp \
  --input .fastforge/stores/googleplay \
  --dry-run
```

`--output` and `--input` are roots; the package name directory is appended.

Directory structure:

```text
<package-name>/
├── app.yaml
├── listings/
│   └── <language>.yaml
├── screenshots/
│   └── <language>/
│       └── <type>/NNN_<image-id>.<ext>
└── tracks/
    └── <track>.yaml
```

- `<type>` is one of `phone_screenshots`, `seven_inch_screenshots`, `ten_inch_screenshots`, `tv_screenshots`, `wear_screenshots`, `feature_graphic`, `tv_banner`, or `icon`.
- Colons in track names become underscores in file names (for example, `wear:production` becomes `wear_production.yaml`).
- Google Play `pull` stages a complete snapshot beside the destination and atomically replaces `<package-name>/` on success (discarding staging files and deleting the temporary edit on failure), so images deleted remotely are removed cleanly locally.

Push runs in a single edit that is committed automatically at the end (and deleted automatically on error):

- `push --dry-run` opens a temporary edit, compares local listings, images (by SHA-256 checksum and order), and tracks against remote state, prints field-level and image-level diffs, and deletes the temporary edit without committing.
- `listings/*.yaml` are created or updated. Remote languages are never deleted.
- For each image-type directory that contains files, all remote images of that type and language are deleted, then local files are uploaded in file-name order. If any single image upload fails, `push` aborts with a non-zero error and deletes the uncommitted edit instead of committing a partial image set. Empty or missing directories leave remote images unchanged.
- Every `tracks/*.yaml` file is sent as-is and replaces that track's releases, including status, `userFraction`, and release notes. A stale track file can change live releases; remove track files you do not intend to change before pushing.

## Synchronize Microsoft Store Separately

```bash
fastforge msstore catalog pull \
  --app 9NBLGGH4R315 \
  --output .fastforge/stores/msstore

fastforge msstore catalog push \
  --app 9NBLGGH4R315 \
  --input .fastforge/stores/msstore \
  --dry-run
```

`--output` and `--input` are roots; the Store ID (`app_id`) directory is appended. `pull` stages a complete snapshot beside the destination and atomically replaces `<app-id>/` on success.

Directory structure:

```text
<app-id>/
├── app.yaml
├── listings/
│   └── <locale>.yaml
└── images/
    └── <locale>/
        └── <image_type>/NNN_<image-id>.<ext>
```

- `app.yaml` stores read-only application metadata (`id`, `primaryName`, `packageFamilyName`, `submissionId`).
- `listings/<locale>.yaml` stores editable `baseListing` fields (title, description, short description, release notes, features, keywords, URLs, etc.).
- `images/<locale>/<image_type>/` holds PNG/JPEG assets (for example `desktop_screenshots`, `mobile_screenshots`, `xbox_screenshots`, `store_logo_9x16`, `icon`).
- `push --dry-run` compares local YAML and images against the remote submission without creating or mutating any draft, reporting exact field-level diffs.
- Live `push` reuses an existing pending submission (or creates one; pass `--replace-pending` to recreate it), updates changed listings while preserving unknown Partner Center fields and `platformOverrides`, marks replaced image types as `PendingDelete`, uploads new images in a ZIP to `fileUploadUrl`, and commits only when `--commit` is passed.

## Safe Operating Sequence

1. Run `pull` to retrieve the latest remote state across all configured stores (`fastforge store catalog pull` or individual store commands).
2. Edit YAML and images on a separate branch.
3. Review the local git diff. Removing a screenshot from a non-empty directory deletes it remotely; removing a whole locale or image directory deletes nothing remotely.
4. Preview with `fastforge store catalog push --dry-run` (or the individual store's `catalog push --dry-run`) to inspect real field-level and image-level diffs against remote state.
5. Run the actual push after confirmation.
