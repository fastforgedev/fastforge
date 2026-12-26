# Cloudflare Pages

English | [简体中文](../../zh-Hans/publishers/cloudflare-pages.md)

The `cloudflare-pages` target deploys a static web build directory or `.zip` bundle directly to Cloudflare Pages via the Direct Upload REST API — no `wrangler` CLI installation required. Only files missing from Cloudflare's asset cache are uploaded.

## Environment Variables

| Variable                        | Description                                                       |
| ------------------------------- | ----------------------------------------------------------------- |
| `CLOUDFLARE_API_TOKEN`          | Cloudflare API Token with `Cloudflare Pages: Edit` permission     |
| `CLOUDFLARE_ACCOUNT_ID`         | Cloudflare Account ID                                             |
| `CLOUDFLARE_PAGES_PROJECT_NAME` | Target Cloudflare Pages project name                              |
| `CLOUDFLARE_PAGES_BRANCH`       | Optional deployment branch (defaults to production branch)        |
| `CLOUDFLARE_API_BASE`           | Optional custom API base URL (defaults to `https://api.cloudflare.com/client/v4`) |

## Publish

```bash
export CLOUDFLARE_API_TOKEN=<api-token>
export CLOUDFLARE_ACCOUNT_ID=<account-id>
export CLOUDFLARE_PAGES_PROJECT_NAME=my-web-app

fastforge publish \
  --path build/web \
  --target cloudflare-pages \
  --cloudflare-pages-branch main
```

You can also pass a `.zip` bundle produced by `fastforge package --platform web --target zip`:

```bash
fastforge publish \
  --path dist/1.0.0/my-app-1.0.0-web.zip \
  --target cloudflare-pages
```

## Arguments

| Argument         | Description                                                                   |
| ---------------- | ----------------------------------------------------------------------------- |
| `account-id`     | Cloudflare Account ID (`--cloudflare-pages-account-id`)                       |
| `project-name`   | Cloudflare Pages project name (`--cloudflare-pages-project-name`, alias: `project`) |
| `branch`         | Target deployment branch (`--cloudflare-pages-branch`)                        |
| `commit-hash`    | Optional Git commit SHA attached to the deployment metadata                   |
| `commit-message` | Optional Git commit message attached to the deployment metadata               |
| `commit-dirty`   | Optional boolean (`true`/`false`) marking dirty working tree metadata         |
| `api-token`      | Optional token override (prefer `CLOUDFLARE_API_TOKEN`)                       |

The publishing result is the deployment URL (e.g., `https://<hash>.<project>.pages.dev`).
