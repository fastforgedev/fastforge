# Netlify

[English](../../en/publishers/netlify.md) | 简体中文

`netlify` 目标通过 Netlify Sites File Digest Deploy REST API 直接部署静态 Web 构建目录或 `.zip` 产物，无需安装 `netlify-cli`，且通过 SHA-1 摘要校验仅增量上传缺失文件。

## 环境变量

| 变量名               | 说明                                                                |
| -------------------- | ------------------------------------------------------------------- |
| `NETLIFY_AUTH_TOKEN` | Netlify Personal Access Token                                       |
| `NETLIFY_SITE_ID`    | 目标 Netlify 站点 ID（API ID）                                      |
| `NETLIFY_API_BASE`   | 可选自定义 API 基地址（默认 `https://api.netlify.com/api/v1`）      |

## 发布

生产部署：

```bash
export NETLIFY_AUTH_TOKEN=<netlify-pat>
export NETLIFY_SITE_ID=<site-api-id>

fastforge publish \
  --path build/web \
  --target netlify \
  --netlify-title "Release 1.2.3"
```

草稿预览部署：

```bash
fastforge publish \
  --path dist/1.2.3/my-app-1.2.3-web.zip \
  --target netlify \
  --netlify-draft true
```

## 参数

| 参数         | 说明                                                                      |
| ------------ | ------------------------------------------------------------------------- |
| `site-id`    | Netlify 站点 ID（`--netlify-site-id`）                                    |
| `title`      | 可选部署标题/说明（`--netlify-title`，别名 `message`）                    |
| `branch`     | 可选分支部署名称（`--netlify-branch`）                                    |
| `draft`      | `true` 时创建草稿预览部署（`--netlify-draft`，默认 `false`）              |
| `auth-token` | 可选 Token 覆盖值（推荐改用 `NETLIFY_AUTH_TOKEN`）                        |

发布结果为站点 HTTPS 地址（`draft=true` 时返回草稿预览 HTTPS 地址）。
