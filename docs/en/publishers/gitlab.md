# GitLab Releases

English | [简体中文](../../zh-Hans/publishers/gitlab.md)

The `gitlab` target uploads an artifact to the GitLab Generic Packages Registry and creates or updates the matching GitLab Release with an attached package asset link. It supports both `gitlab.com` and self-hosted GitLab instances.

## Environment Variables

| Variable             | Description                                                                           |
| -------------------- | ------------------------------------------------------------------------------------- |
| `GITLAB_TOKEN`       | Personal, Project, or Group Access Token (`api` scope; sent via `PRIVATE-TOKEN`)      |
| `CI_JOB_TOKEN`       | GitLab CI job token fallback (sent via `JOB-TOKEN` when `GITLAB_TOKEN` is unset)      |
| `GITLAB_SERVER_URL`  | GitLab server base URL (falls back to `CI_SERVER_URL`, defaults to `https://gitlab.com`) |
| `GITLAB_PROJECT_ID`  | Numeric project ID or `group/project` path (falls back to `CI_PROJECT_ID` / `CI_PROJECT_PATH`) |
| `CI_COMMIT_SHA`      | Default `ref` when creating a new tag/release (`CI_COMMIT_REF_NAME` fallback)         |

## Publish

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

Self-hosted GitLab example:

```bash
export GITLAB_TOKEN=<token>
export GITLAB_SERVER_URL=https://git.example.com

fastforge publish \
  --path dist/1.2.3/my-app-1.2.3.dmg \
  --target gitlab \
  --app-version 1.2.3 \
  --gitlab-project team/sub/my-app
```

If a release for the tag already exists, Fastforge attaches the uploaded generic package as a new asset link on that release.

## Arguments

| Argument              | Description                                                                   |
| --------------------- | ----------------------------------------------------------------------------- |
| `server`              | GitLab server URL (`--gitlab-server`); defaults to `https://gitlab.com`       |
| `project`             | Numeric ID or `group/project` (`--gitlab-project`, aliases: `project-id`, `repo`) |
| `package-name`        | Generic Package name (`--gitlab-package-name`); defaults to project name      |
| `package-version`     | Generic Package version; defaults to `--app-version`                          |
| `release-tag`         | Release tag (`--gitlab-release-tag`, alias: `tag`); defaults to `v<version>`  |
| `release-title`       | Release title (`--gitlab-release-title`, supports `{appVersion}`, `{appBuildName}`, `{appBuildNumber}`) |
| `release-description` | Release notes / description (`--gitlab-release-description`, aliases: `description`, `release-notes`) |
| `release-ref`         | Git ref to tag if creating the release (`--gitlab-release-ref`, alias: `ref`) |
| `asset-name`          | Display name for the release asset link (alias: `link-name`; defaults to filename) |
| `link-type`           | Asset link type (`package`, `other`, `image`, `runbook`; defaults to `package`) |

The publishing result is the uploaded Generic Package download URL.
