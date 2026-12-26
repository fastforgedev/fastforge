# GitLab Releases

[English](../../en/publishers/gitlab.md) | 简体中文

`gitlab` 目标将产物上传到 GitLab Generic Packages Registry，并自动创建或更新对应的 GitLab Release 及资产链接。同时支持 `gitlab.com` 与自托管 GitLab 实例。

## 环境变量

| 变量名              | 说明                                                                              |
| ------------------- | --------------------------------------------------------------------------------- |
| `GITLAB_TOKEN`      | Personal / Project / Group Access Token（需要 `api` 权限，通过 `PRIVATE-TOKEN` 发送） |
| `CI_JOB_TOKEN`      | GitLab CI 作业令牌回退（未设置 `GITLAB_TOKEN` 时通过 `JOB-TOKEN` 发送）            |
| `GITLAB_SERVER_URL` | GitLab 服务器地址（回退 `CI_SERVER_URL`，默认 `https://gitlab.com`）              |
| `GITLAB_PROJECT_ID` | 数字项目 ID 或 `group/project` 路径（回退 `CI_PROJECT_ID` / `CI_PROJECT_PATH`）   |
| `CI_COMMIT_SHA`     | 创建新标签/Release 时的默认 `ref`（回退 `CI_COMMIT_REF_NAME`）                    |

## 发布

```bash
export GITLAB_TOKEN=<pat-or-project-token>
export GITLAB_PROJECT_ID=group/my-app

fastforge publish \
  --path dist/1.2.3/my-app-1.2.3-linux.AppImage \
  --target gitlab \
  --app-version 1.2.3 \
  --gitlab-release-ref main \
  --gitlab-release-description "Release 1.2.3"
```

自托管 GitLab 示例：

```bash
export GITLAB_TOKEN=<token>
export GITLAB_SERVER_URL=https://git.example.com

fastforge publish \
  --path dist/1.2.3/my-app-1.2.3.dmg \
  --target gitlab \
  --app-version 1.2.3 \
  --gitlab-project team/sub/my-app
```

若目标 Tag 的 Release 已存在，Fastforge 会把上传后的 Generic Package 自动挂载为该 Release 的新资产链接。

## 参数

| 参数                  | 说明                                                                               |
| --------------------- | ---------------------------------------------------------------------------------- |
| `server`              | GitLab 服务器地址（`--gitlab-server`），默认 `https://gitlab.com`                  |
| `project`             | 项目数字 ID 或 `group/project`（`--gitlab-project`，别名 `project-id`、`repo`）    |
| `package-name`        | Generic Package 名称（`--gitlab-package-name`），默认取项目名                      |
| `package-version`     | Generic Package 版本号，默认取 `--app-version`                                     |
| `release-tag`         | Release 标签（`--gitlab-release-tag`，别名 `tag`），默认 `v<version>`              |
| `release-title`       | Release 标题（`--gitlab-release-title`，支持 `{appVersion}`、`{appBuildName}`、`{appBuildNumber}`） |
| `release-description` | Release 说明（`--gitlab-release-description`，别名 `description`、`release-notes`） |
| `release-ref`         | 创建 Release 时用于打 Tag 的分支或提交（`--gitlab-release-ref`，别名 `ref`）       |
| `asset-name`          | Release 资产链接显示名（别名 `link-name`，默认取文件名）                           |
| `link-type`           | 资产链接类型（`package`、`other`、`image`、`runbook`，默认 `package`）             |

发布结果为上传后的 Generic Package 下载地址。
