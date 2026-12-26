# Google Play

English | [简体中文](../../zh-Hans/stores/googleplay.md)

`fastforge googleplay` operates the Google Play Developer API directly, covering app verification, edits, AAB uploads, tracks, and catalogs.

## Authentication

`GOOGLE_PLAY_SERVICE_ACCOUNT_JSON` may contain complete service-account JSON or a file path:

```bash
export GOOGLE_PLAY_SERVICE_ACCOUNT_JSON="$PWD/service-account.json"
```

The service account needs Google Play Developer API access to the target app.

## Apps

```bash
fastforge googleplay app view com.example.myapp
fastforge googleplay app check com.example.myapp
```

`app view` prints the package name and Play Console URL without calling the API. `app check` verifies access by creating and deleting an edit.

## Edit Workflow

Most write operations take place within an edit:

```bash
fastforge googleplay edit create \
  --package-name com.example.myapp

fastforge googleplay edit commit \
  --package-name com.example.myapp \
  --edit-id <edit-id>
```

Use `edit delete` when an edit is no longer needed.

## Upload an AAB

Reuse an existing edit:

```bash
fastforge googleplay bundle upload dist/app-release.aab \
  --package-name com.example.myapp \
  --edit-id <edit-id>
```

You can also assign a track, configure a staged rollout and localized release notes, and commit immediately after the upload:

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

- Only `.aab` files are accepted.
- Without `--edit-id`, a new edit is created. Without `--commit`, that edit stays uncommitted; the output includes its edit ID.
- Without `--track`, the bundle is uploaded but not assigned to a track (`--rollout`, release notes, and `--in-app-update-priority` require `--track`).
- `--rollout <FRACTION>` (alias `--user-fraction`) accepts a value in `(0, 1]`. Passing `0 < rollout < 1` automatically uses `--status inProgress`; omitting `--rollout` defaults `--status` to `completed`. `--release-name` defaults to the AAB file name without the `.aab` extension.
- Localized release notes can be supplied via repeatable `--release-note LOCALE=TEXT` (or `LOCALE=@FILE`, alias `--changelog`), `--release-notes-dir <DIR>` (`<locale>.txt` files), and/or `--release-notes-file <FILE>` (YAML/JSON map or `[{language, text}]` list).

## Tracks

```bash
fastforge googleplay track list --package-name com.example.myapp
fastforge googleplay track view production --package-name com.example.myapp

fastforge googleplay track update production \
  --package-name com.example.myapp \
  --version-code 42 \
  --rollout 0.1 \
  --release-notes-dir ./changelogs \
  --commit

# Promote from beta to production at 10% rollout
fastforge googleplay track promote \
  --package-name com.example.myapp \
  --from beta \
  --to production \
  --rollout 0.1 \
  --commit

# Halt, resume/increase rollout, or complete to 100%
fastforge googleplay track halt production --package-name com.example.myapp --commit
fastforge googleplay track resume production --package-name com.example.myapp --rollout 0.5 --commit
fastforge googleplay track complete production --package-name com.example.myapp --commit
```

- Track names include `internal`, `alpha`, `beta`, `production`, and custom tracks.
- `--edit-id` is optional on all `track` subcommands. Read commands (`list`, `view`) create and delete a temporary edit when `--edit-id` is omitted; write commands (`update`, `promote`, `halt`, `resume`, `complete`) create a new edit when `--edit-id` is omitted and commit it only when `--commit` is passed.
- `track update` defaults `--release-name` to `release <version-code>` and supports repeatable `--version-code`, `--rollout`, `--status`, `--in-app-update-priority`, and localized release notes.
- `track promote` copies the active release (or the release matching `--version-code`) from `--from` to `--to`, preserving its release name, in-app update priority, and release notes unless overridden.
- `track halt` switches an `inProgress` rollout to `halted`; `track resume` resumes a `halted` rollout (or adjusts `--rollout` on an active/halted rollout, completing at `1.0`); `track complete` promotes an `inProgress` or `halted` rollout to `completed` (100%).

## Catalog and Raw API

- See [Unified Catalog](catalog.md) for listing, image, and track metadata synchronization.
- Call endpoints without typed commands through `fastforge googleplay api`:

```bash
fastforge googleplay api get /applications/com.example.myapp/edits/<edit-id>/tracks
fastforge googleplay api put /applications/com.example.myapp/edits/<edit-id>/tracks/beta \
  --input track.json
```

Supported methods are `get`, `post`, `put`, `patch`, and `delete`. The path is relative to `androidpublisher/v3` and must start with `/applications/`, `--query KEY=VALUE` can be repeated, and `post`/`put`/`patch` accept `--input` pointing to a JSON request body file.
