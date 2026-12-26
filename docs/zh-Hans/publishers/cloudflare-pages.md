# Cloudflare Pages

[English](../../en/publishers/cloudflare-pages.md) | 简体中文

`cloudflare-pages` 目标通过 Cloudflare Pages Direct Upload REST API 直接部署静态 Web 构建目录或 `.zip` 产物，无需安装 `wrangler` CLI，且通过哈希校验仅增量上传缺失文件。

## 环境变量

| 变量名                          | 说明                                                                 |
| ------------------------------- | -------------------------------------------------------------------- |
| `CLOUDFLARE_API_TOKEN`          | 具备 `Cloudflare Pages: Edit` 权限的 Cloudflare API Token            |
| `CLOUDFLARE_ACCOUNT_ID`         | Cloudflare Account ID                                                |
| `CLOUDFLARE_PAGES_PROJECT_NAME` | 目标 Cloudflare Pages 项目名                                         |
| `CLOUDFLARE_PAGES_BRANCH`       | 可选部署分支（默认部署至生产分支）                                   |
| `CLOUDFLARE_API_BASE`           | 可选自定义 API 基地址（默认 `https://api.cloudflare.com/client/v4`） |

## 发布

```bash
export CLOUDFLARE_API_TOKEN=<api-token>
export CLOUDFLARE_ACCOUNT_ID=<account-id>
export CLOUDFLARE_PAGES_PROJECT_NAME=my-web-app

fastforge publish \
  --path build/web \
  --target cloudflare-pages \
  --cloudflare-pages-branch main
```

也支持直接传入 `fastforge package --platform web --target zip` 生成的 `.zip` 压缩包：

```bash
fastforge publish \
  --path dist/1.0.0/my-app-1.0.0-web.zip \
  --target cloudflare-pages
```

## 参数

| 参数             | 说明                                                                          |
| ---------------- | ----------------------------------------------------------------------------- |
| `account-id`     | Cloudflare Account ID（`--cloudflare-pages-account-id`）                      |
| `project-name`   | Cloudflare Pages 项目名（`--cloudflare-pages-project-name`，别名 `project`）  |
| `branch`         | 目标部署分支（`--cloudflare-pages-branch`）                                   |
| `commit-hash`    | 可选部署元数据中的 Git 提交哈希                                               |
| `commit-message` | 可选部署元数据中的 Git 提交信息                                               |
| `commit-dirty`   | 可选布尔值（`true`/`false`），标记工作区是否存在未提交修改                    |
| `api-token`      | 可选 API Token 覆盖值（推荐改用 `CLOUDFLARE_API_TOKEN`）                      |

发布结果为部署预览/正式链接（例如 `https://<hash>.<project>.pages.dev`）。
