# Snapcraft

[English](../../en/publishers/snapcraft.md) | 简体中文

`snapcraft` 目标用于通过 `snapcraft upload --release=<channel>` 将 `.snap` 包上传到 [Ubuntu Snap Store](https://snapcraft.io)，并可选地发布至指定频道（channel）。

## 前置要求

- 已构建的 [Snap](../packagers/linux.md#snap) 安装包（`.snap`）。
- 已安装 `snapcraft` CLI（`sudo snap install snapcraft --classic`）。
- 本地已执行 `snapcraft login`，或在 CI 中设置 `SNAPCRAFT_STORE_CREDENTIALS` 环境变量（通过 `snapcraft export-login` 导出）。

## 发布

```bash
export SNAPCRAFT_STORE_CREDENTIALS="$(cat snapcraft.login)"
fastforge publish \
  --path dist/1.2.0+3/hello-1.2.0+3-linux.snap \
  --target snapcraft \
  --snapcraft-channel stable
```

也支持多频道或指定 track（例如 `latest/candidate,edge` 或 `2.0/beta`）：

```bash
fastforge publish \
  --path dist/1.2.0+3/hello-1.2.0+3-linux.snap \
  --target snapcraft \
  --publish-arg channel=latest/beta,edge
```

## 参数

| 参数 / 选项                                    | 环境变量                       | 说明                                                           |
| ---------------------------------------------- | ------------------------------ | -------------------------------------------------------------- |
| `--snapcraft-channel` / `channel` / `release`  | `SNAPCRAFT_RELEASE_CHANNEL`    | 传给 `--release=<channel>` 的发布频道（可选）                  |
| `credentials-file`                             | `SNAPCRAFT_STORE_CREDENTIALS`  | 导出的登录凭证文件路径（通过子进程环境变量注入，不进入命令行） |
| `snap-name`                                    | —                              | 覆盖返回的 `snapcraft.io` 链接中的 snap 名称                   |
| `snapcraft-bin`                                | `SNAPCRAFT_BIN`                | 自定义 `snapcraft` 可执行文件路径                              |
| `dry-run`                                      | —                              | 设为 `true` 时仅校验 `.snap` 文件并输出计划执行的命令          |
