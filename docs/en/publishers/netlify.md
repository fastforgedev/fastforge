# Netlify

English | [简体中文](../../zh-Hans/publishers/netlify.md)

The `netlify` target deploys a static web build directory or `.zip` archive directly to a Netlify site via the Netlify Sites File Digest Deploy REST API — no `netlify-cli` installation required. Only files whose SHA-1 digests are requested by Netlify are uploaded.

## Environment Variables

| Variable             | Description                                                          |
| -------------------- | -------------------------------------------------------------------- |
| `NETLIFY_AUTH_TOKEN` | Netlify Personal Access Token                                        |
| `NETLIFY_SITE_ID`    | Target Netlify Site ID (API ID)                                      |
| `NETLIFY_API_BASE`   | Optional custom API base URL (defaults to `https://api.netlify.com/api/v1`) |

## Publish

Production deploy:

```bash
export NETLIFY_AUTH_TOKEN=<netlify-pat>
export NETLIFY_SITE_ID=<site-api-id>

fastforge publish \
  --path build/web \
  --target netlify \
  --netlify-title "Release 1.2.3"
```

Draft preview deploy:

```bash
fastforge publish \
  --path dist/1.2.3/my-app-1.2.3-web.zip \
  --target netlify \
  --netlify-draft true
```

## Arguments

| Argument     | Description                                                                   |
| ------------ | ----------------------------------------------------------------------------- |
| `site-id`    | Netlify Site ID (`--netlify-site-id`)                                         |
| `title`      | Optional deploy message/title (`--netlify-title`, alias: `message`)           |
| `branch`     | Optional branch name for branch deploys (`--netlify-branch`)                  |
| `draft`      | `true` creates a draft preview deploy (`--netlify-draft`, default `false`)    |
| `auth-token` | Optional token override (prefer `NETLIFY_AUTH_TOKEN`)                         |

The publishing result is the site's HTTPS URL (or the draft preview HTTPS URL when `draft=true`).
