# Snapcraft

English | [简体中文](../../zh-Hans/publishers/snapcraft.md)

The `snapcraft` target uploads a `.snap` package to the [Ubuntu Snap Store](https://snapcraft.io) and optionally releases it to one or more channels via `snapcraft upload --release=<channel>`.

## Requirements

- A [Snap](../packagers/linux.md#snap) package (`.snap`).
- `snapcraft` CLI installed (`sudo snap install snapcraft --classic`).
- Authenticated with `snapcraft login` locally, or `SNAPCRAFT_STORE_CREDENTIALS` exported in CI (generated via `snapcraft export-login`).

## Publish

```bash
export SNAPCRAFT_STORE_CREDENTIALS="$(cat snapcraft.login)"
fastforge publish \
  --path dist/1.2.0+3/hello-1.2.0+3-linux.snap \
  --target snapcraft \
  --snapcraft-channel stable
```

You can also pass multiple channels or tracks, such as `latest/candidate,edge` or `2.0/beta`:

```bash
fastforge publish \
  --path dist/1.2.0+3/hello-1.2.0+3-linux.snap \
  --target snapcraft \
  --publish-arg channel=latest/beta,edge
```

## Arguments

| Argument / Flag              | Environment Variable          | Description                                                          |
| ---------------------------- | ----------------------------- | -------------------------------------------------------------------- |
| `--snapcraft-channel` / `channel` / `release` | `SNAPCRAFT_RELEASE_CHANNEL` | Release channel(s) passed to `--release=<channel>` (optional)        |
| `credentials-file`           | `SNAPCRAFT_STORE_CREDENTIALS` | Path to exported login credentials file (injected via env, not argv) |
| `snap-name`                  | —                             | Override snap name used in the returned `snapcraft.io` URL           |
| `snapcraft-bin`              | `SNAPCRAFT_BIN`               | Custom path to the `snapcraft` executable                            |
| `dry-run`                    | —                             | `true` validates the `.snap` artifact and prints the command only    |
