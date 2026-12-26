# 发布

[English](../en/publishing.md) | 简体中文

`publish` 用于把已经存在的文件或目录发送到一个或多个发布目标。

## 基本用法

```bash
fastforge publish \
  --path dist/my-app.apk \
  --target fir
```

`--path` 和 `--targets` 为必填参数（`--target` 与 `-t` 是别名；多个 target 用逗号分隔）。发布参数使用可重复的 `--publish-arg KEY=VALUE`：

```bash
fastforge publish \
  --path dist/app.zip \
  --target github \
  --publish-arg repo=owner/repository \
  --publish-arg release-title=v1.0.0 \
  --publish-arg release-tag=v1.0.0
```

`--app-version` 为需要版本号的 target 提供版本（例如 GitHub Release 的默认标题）；省略时，如果存在 `./pubspec.yaml`，会使用其中的 `version`。显式指定的版本（`--app-version` 或 `app-version` 参数）必须是语义化版本，例如 `1.0.0`、`1.2.3+45`，否则发布到任何 target 都会失败。

同样支持各发布器专属选项，例如 `--github-repo`、`--firebase-app`、`--pgyer-password`、`--playstore-track`，它们会以 `<target>-<name>` 形式转发；键相同时，`--publish-arg` 优先于该选项。任意参数键都可以带 `<target>-` 前缀：对该 target 会去掉前缀，且带前缀的键优先于不带前缀的同名键。一条命令发布到多个 target 时这很有用。

可用 target、各自的参数和凭证要求见[发布器总览](publishers/README.md)，也可以通过 `fastforge publish --help` 查看各发布器选项；其中 `--targets` 的取值占位只列出了部分 target，完整列表以总览为准。

## 校验和与签名

`github`、`gitea`、`s3`、`minio`、`oss` 和 `cos` 发布器支持自动生成标准 `SHA256SUMS.txt` 校验文件，并可选通过 [Cosign](https://docs.sigstore.dev/)（Sigstore 无密钥 OIDC 或指定密钥）或 GPG 对校验文件（以及可选对产物本身）签名：

```bash
fastforge publish \
  --path dist/my-app-1.0.0-macos.dmg \
  --target github \
  --github-repo owner/app \
  --github-release-title v1.0.0 \
  --checksums \
  --sign cosign
```

| CLI 参数 / Publish Arg | 环境变量 | 说明 |
| --- | --- | --- |
| `--checksums`（`checksums=true`） | — | 计算产物 SHA-256，与目标位置已有的校验文件增量合并，并上传 `SHA256SUMS.txt` |
| `--checksums-name <NAME>`（`checksums-name`） | — | 自定义校验文件名（默认：`SHA256SUMS.txt`） |
| `--sign <MODE>`（`sign`） | — | 签名工具：`cosign`、`gpg` 或 `none` |
| `--sign-artifact`（`sign-artifact=true`） | — | 同时对产物文件本身签名（未开启 `--checksums` 但开启 `--sign` 时默认对产物签名） |
| `--cosign-key <KEY>`（`cosign-key`） | `COSIGN_KEY` | 可选的 Cosign 密钥路径或 KMS URI；省略时使用 Sigstore 无密钥 OIDC 签名 |
| `--cosign-bundle-only`（`cosign-bundle-only=true`） | — | Cosign 仅输出 `<file>.bundle`（不额外生成 `.sig` 和 `.pem` 文件） |
| `--gpg-key <KEY_ID>`（`gpg-key`） | `GPG_KEY`、`FASTFORGE_GPG_KEY` | 可选的 GPG 密钥 ID / 指纹（传给 `gpg --local-user`） |
| `--gpg-no-armor`（`gpg-no-armor=true`） | — | GPG 输出二进制 `<file>.sig` 而非 ASCII 编码的 `<file>.asc` |

多平台产物依次发布到同一个 Release 或 S3 前缀时，每次发布都会自动下载已有的 `SHA256SUMS.txt`，按文件名排序合并新条目（同名覆盖）后再重新上传并生成最新签名。

在 GitHub Actions 中使用 Cosign 无密钥签名需要授予 OIDC 权限：

```yaml
permissions:
  contents: write
  id-token: write
```

终端用户可使用标准工具验证下载的产物：

```bash
sha256sum -c --ignore-missing SHA256SUMS.txt
cosign verify-blob --bundle SHA256SUMS.txt.bundle \
  --certificate-identity-regexp "https://github.com/owner/app/.*" \
  --certificate-oidc-issuer "https://token.actions.githubusercontent.com" \
  SHA256SUMS.txt
gpg --verify SHA256SUMS.txt.asc SHA256SUMS.txt
```

## 凭证

凭证优先通过环境变量传入。部分发布器也接受以参数形式传入凭证（例如 `access-key`、`client-secret`），但这会留在命令历史中，应尽量避免，也不要把密钥提交到版本库。`fastforge publish` 读取进程环境变量，以及当前目录 `distribute_options.yaml` 中的 `variables`（后者优先）。各 target 读取的环境变量见对应发布器页面。

## 多步骤自动化

需要组合构建、打包、发布和 shell 命令时，使用[本地工作流](workflows.md)。`fastforgedev/actions/publish` action 每次只发布到一个 `target`。非敏感参数可以直接写成 `with` 字段（例如 `checksums: "true"`、`sign: cosign`），也可以写成 `publish-args` JSON 字符串（值只能是字符串），或两者同时使用；同时提供时，同名键以 `publish-args` 为准。action 只从 `fastforge workflow run` 进程的环境变量读取凭证。

旧版 `fastforge release` 命令运行 `distribute_options.yaml` 中的 releases：每个 job 先打包，设置了 `publish_to` 或 `publish.target` 时，再用 `publish.args` 中的参数发布第一个产物。发布器可读取进程环境变量以及全局、release 和 job 级别的 `variables`；`publish.args` 未设置时，`APPSTORE_*`、`APP_STORE_CONNECT_*` 变量也会复制为对应的 `appstore` 参数。`release` 不传递应用版本，需要版本号的 target 会回退到 `./pubspec.yaml`。该命令已废弃，仅为兼容保留；新的自动化请使用工作流。
