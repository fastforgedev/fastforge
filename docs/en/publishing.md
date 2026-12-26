# Publishing

English | [简体中文](../zh-Hans/publishing.md)

`publish` sends an existing file or directory to one or more publishing targets.

## Basic Usage

```bash
fastforge publish \
  --path dist/my-app.apk \
  --target fir
```

`--path` and `--targets` are required (`--target` and `-t` are aliases; separate multiple targets with commas). Pass publishing parameters with repeatable `--publish-arg KEY=VALUE` options:

```bash
fastforge publish \
  --path dist/app.zip \
  --target github \
  --publish-arg repo=owner/repository \
  --publish-arg release-title=v1.0.0 \
  --publish-arg release-tag=v1.0.0
```

`--app-version` provides the version used by targets that need one (for example the default GitHub release title); when omitted, the `version` in `./pubspec.yaml` is used if present. An explicit version (`--app-version` or an `app-version` argument) must be a semantic version such as `1.0.0` or `1.2.3+45`, otherwise publishing fails for every target.

Provider-specific options are also accepted, such as `--github-repo`, `--firebase-app`, `--pgyer-password`, and `--playstore-track`. They are forwarded as `<target>-<name>` parameters; a `--publish-arg` with the same key takes precedence over the option. Any parameter key may use a `<target>-` prefix: for that target the prefix is stripped, and the prefixed key takes precedence over the unprefixed one. This is useful when one command publishes to several targets.

See the [publisher overview](publishers/README.md) for available targets, parameters, and credential requirements. You can also inspect the provider options in the `fastforge publish --help` output; the value placeholder of `--targets` there lists only some targets, and the overview is the complete list.

## Checksums and Signatures

The `github`, `gitea`, `s3`, `minio`, `oss`, and `cos` publishers can automatically generate a standard `SHA256SUMS.txt` checksum manifest and sign it (and optionally the artifact itself) using [Cosign](https://docs.sigstore.dev/) (Sigstore keyless OIDC or key-based) or GPG:

```bash
fastforge publish \
  --path dist/my-app-1.0.0-macos.dmg \
  --target github \
  --github-repo owner/app \
  --github-release-title v1.0.0 \
  --checksums \
  --sign cosign
```

| CLI Option / Publish Arg | Env Var | Description |
| --- | --- | --- |
| `--checksums` (`checksums=true`) | — | Compute SHA-256 of the artifact, merge into an existing manifest on the target if present, and upload `SHA256SUMS.txt` |
| `--checksums-name <NAME>` (`checksums-name`) | — | Custom manifest filename (default: `SHA256SUMS.txt`) |
| `--sign <MODE>` (`sign`) | — | Signing tool: `cosign`, `gpg`, or `none` |
| `--sign-artifact` (`sign-artifact=true`) | — | Also sign the artifact file itself (when `--checksums` is omitted and `--sign` is set, the artifact is always signed) |
| `--cosign-key <KEY>` (`cosign-key`) | `COSIGN_KEY` | Optional Cosign key path or KMS URI; omit for Sigstore keyless OIDC signing |
| `--cosign-bundle-only` (`cosign-bundle-only=true`) | — | Emit only `<file>.bundle` for Cosign (skip legacy `.sig` and `.pem` sidecars) |
| `--gpg-key <KEY_ID>` (`gpg-key`) | `GPG_KEY`, `FASTFORGE_GPG_KEY` | Optional GPG key ID / fingerprint passed to `gpg --local-user` |
| `--gpg-no-armor` (`gpg-no-armor=true`) | — | Emit binary `<file>.sig` instead of ASCII-armored `<file>.asc` for GPG |

When publishing multiple platform artifacts to the same release or S3 prefix, each publish downloads any existing `SHA256SUMS.txt`, merges the new entry (sorted by filename, updating any matching filename in place), and uploads the updated manifest and fresh signatures.

In GitHub Actions, grant OIDC permission for Cosign keyless signing:

```yaml
permissions:
  contents: write
  id-token: write
```

End users can verify downloaded artifacts with standard tools:

```bash
sha256sum -c --ignore-missing SHA256SUMS.txt
cosign verify-blob --bundle SHA256SUMS.txt.bundle \
  --certificate-identity-regexp "https://github.com/owner/app/.*" \
  --certificate-oidc-issuer "https://token.actions.githubusercontent.com" \
  SHA256SUMS.txt
gpg --verify SHA256SUMS.txt.asc SHA256SUMS.txt
```

## Credentials

Prefer passing credentials through environment variables. Some publishers also accept credentials as parameters (for example `access-key` or `client-secret`), but that exposes them in command history, so avoid it and never commit secrets to the repository. `fastforge publish` reads the process environment plus the `variables` in `distribute_options.yaml` in the current directory (which take precedence). Each publisher page lists the environment variables that target reads.

## Multi-step Automation

Use [Local Workflows](workflows.md) to combine build, package, publish, and shell commands. The `fastforgedev/actions/publish` action publishes to a single `target`. Put non-sensitive parameters in `with` fields (such as `checksums: "true"` and `sign: cosign`), in a `publish-args` JSON string (string values only), or both; when both are present, `publish-args` keys take precedence over matching `with` fields. Actions read credentials from the environment of the `fastforge workflow run` process only.

The legacy `fastforge release` command runs the releases in `distribute_options.yaml`: each job packages its target and, when `publish_to` or `publish.target` is set, publishes the first artifact with the parameters in `publish.args`. The publisher sees the process environment plus the global, release, and job `variables`, and the `APPSTORE_*` / `APP_STORE_CONNECT_*` variables are also copied into the matching `appstore` arguments when `publish.args` does not set them. `release` does not pass an app version, so targets that need one fall back to `./pubspec.yaml`. This command is deprecated and kept only for compatibility; use workflows for new automation.
