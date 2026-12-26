# 统一 Catalog

[English](../../en/stores/catalog.md) | 简体中文

Catalog 把 App Store、AppGallery、Google Play 与 Microsoft Store 的元数据和图片同步到本地目录，便于版本控制、批量编辑和重复发布。

## 批量同步

先在 `.fastforge/config.yaml` 登记应用，然后运行：

```bash
fastforge store catalog pull
fastforge store catalog push --dry-run
fastforge store catalog push
```

- 命令按配置顺序依次处理 App Store、AppGallery、Google Play 和 Microsoft Store 的全部应用。
- App Store 条目使用 `bundle_id`（缺失时回退到 `app_id`）和 `apps[].platform`；未配置 `platform` 的旧配置默认使用 `IOS`。
- 聚合命令使用默认目录。为 `fastforge store catalog push` 传入 `--dry-run` 时，会在不修改任何远端商店的前提下对比远端状态并预览字段级与图片级 diff。
- 单个应用失败不会中断后续应用；最终只要存在失败，进程就以错误状态退出。
- bundle ID 相同但平台不同的 App Store 条目（例如 `IOS` 与 `MAC_OS`）可以安全共用 `<bundle-id>/` 目录：拉取某一平台时会自动保留其他平台的 `versions/<PLATFORM>/` 子目录与 `.manifest.yaml` 条目，推送时按各条目配置的平台范围执行。

## 默认目录

```text
.fastforge/stores/
├── appstore/
│   └── com.example.myapp/
├── appgallery/
│   └── 987654321/
├── googleplay/
│   └── com.example.myapp/
└── msstore/
    └── 9NBLGGH4R315/
```

## 单独同步 App Store

```bash
fastforge appstore catalog pull \
  --app com.example.myapp \
  --platform MAC_OS \
  --version 1.0.0 \
  --output .fastforge/stores/appstore

fastforge appstore catalog push \
  --app com.example.myapp \
  --platform MAC_OS \
  --input .fastforge/stores/appstore \
  --dry-run
```

`--app` 接受与 `appstore app view` 相同的标识。`--output` 和 `--input` 是根目录，命令会在其后追加解析出的 bundle ID 目录。`pull` 时 `--platform` 默认 `IOS`，省略 `--version` 时拉取该平台的全部版本；`push` 时可选传入 `--platform` 仅推送指定平台的版本。

Catalog pull 会先在目标目录旁生成完整快照，所有必要请求和写入成功后才原子替换 `<bundle-id>/` 目录。pull 失败时会丢弃 staging 文件并保留上一次快照。拉取单个平台（或指定 `--version`）时，已有目录中其他平台的 `versions/<OTHER_PLATFORM>/`（以及同平台下其他版本）和对应 `.manifest.yaml` 条目会自动保留，而本次拉取范围内的过期文件会被干净替换。单个截图或 preview 下载失败只会输出警告并缺少该文件；尚无下载地址的媒体会写成空的占位文件，push 前请检查这两种情况。

目录结构：

```text
<bundle-id>/
├── app.yaml
├── app_info.yaml
├── info/
│   └── en-US.yaml
├── versions/
│   └── IOS/
│       └── 1.0.0/
│           ├── version.yaml
│           ├── review.yaml
│           ├── review.d/
│           │   └── <attachment-id>.yaml
│           └── en-US/
│               ├── localization.yaml
│               ├── screenshots/
│               │   └── <DISPLAY_TYPE>/001.png
│               └── previews/
│                   └── <PREVIEW_TYPE>/001_<id>.mov
└── .manifest.yaml
```

- `app.yaml` 记录 bundle ID、名称、主语言和 SKU，不会被 push。
- `app_info.yaml` 管理主分类、次分类和子分类。
- `info/<locale>.yaml` 保存应用信息本地化字段，例如名称、副标题和隐私政策 URL。
- `version.yaml` 保存版本级字段（`_id`、`platform`、`versionString`、`state`、`copyright`）。
- `review.yaml` 保存 App Review 审核信息；`review.d/` 保存审核附件元数据。
- `localization.yaml` 保存语言相关字段，例如描述、关键词、更新说明、推广文本和 URL。
- `.manifest.yaml` 保存每个截图集的远端截图 ID 与校验和。

pull 会在版本之间去重：每个平台按从旧到新的顺序处理版本，本地化字段、版权、`review.yaml` 以及截图或 preview 集只有与上一个版本不同时才会写入。版本目录内容稀疏属于正常情况。

push 行为：

- 更新 `app_info.yaml` 与 `info/<locale>.yaml`，并创建缺失的语言；不会删除远端语言。
- `version.yaml` 只推送 `copyright`。远端不存在对应版本的目录会被跳过；push 不会创建版本。
- `localization.yaml` 会更新有变化的字段并创建缺失的语言；不会删除远端语言。
- 截图按包含文件的 display type 目录同步（仅支持 PNG 或 JPEG，其他非隐藏文件会导致 push 失败），缺失的截图集会被创建：未变化的文件按校验和复用，新文件上传，本地没有对应文件的远端截图会被删除，顺序按本地文件名排列。空目录或缺失目录不会改动对应的远端截图集。
- preview 只拉取，不推送。
- `review.yaml` 会被更新或创建。`review.d/` 只更新已有附件，不会上传新附件。
- `push --dry-run` 以只读方式拉取 App Store Connect 远端状态，输出字段级（`create`/`update`/`unchanged`）与截图级（`+upload`/`-delete`/`=reuse`/`reorder`）diff，不修改任何远端数据。

## 单独同步 AppGallery

```bash
fastforge appgallery catalog pull \
  --app 987654321 \
  --output .fastforge/stores/appgallery

fastforge appgallery catalog push \
  --app 987654321 \
  --input .fastforge/stores/appgallery \
  --dry-run
```

`--app` 支持数字形式的应用 ID 或包名（自动通过 `getAppIds` 解析）。`--output` 和 `--input` 是根目录，命令会在其后追加解析出的应用 ID 目录。`pull` 会先在同级临时目录中构建完整快照，成功后原子替换 `<app-id>/`。

目录结构：

```text
<app-id>/
├── app.yaml
├── languages/
│   └── <lang>.yaml
└── images/
    └── <lang>/
        ├── icon/001.png
        └── device_<type>/screenshots/001.png
```

- `app.yaml` 保存可编辑的 AppGallery 应用元数据（`defaultLang`、`parentType`、`childType`、`grandChildType`、`privacyPolicy`、`isFree`、`publishCountry`）以及 `appId`。
- `languages/<lang>.yaml` 保存多语言字段（`appName`、`appDesc`、`briefInfo`、`newFeatures`、`icon`、`introPic`）。
- `push --dry-run` 会将本地 `app.yaml` 与 `languages/*.yaml` 与远端 AppGallery 状态对比并输出字段级 diff，不执行任何写入。
- 实际 `push` 仅通过 `updateAppInfo` 与 `updateAppLanguageInfo` 推送有变更的资源，未变更的资源会被跳过。

## 单独同步 Google Play

```bash
fastforge googleplay catalog pull \
  --package-name com.example.myapp \
  --output .fastforge/stores/googleplay

fastforge googleplay catalog push \
  --package-name com.example.myapp \
  --input .fastforge/stores/googleplay \
  --dry-run
```

`--output` 和 `--input` 是根目录，命令会在其后追加 package name 目录。

目录结构：

```text
<package-name>/
├── app.yaml
├── listings/
│   └── <language>.yaml
├── screenshots/
│   └── <language>/
│       └── <type>/NNN_<image-id>.<ext>
└── tracks/
    └── <track>.yaml
```

- `<type>` 为 `phone_screenshots`、`seven_inch_screenshots`、`ten_inch_screenshots`、`tv_screenshots`、`wear_screenshots`、`feature_graphic`、`tv_banner` 或 `icon` 之一。
- track 名称中的冒号在文件名中会替换为下划线（例如 `wear:production` 对应 `wear_production.yaml`）。
- Google Play `pull` 会先在同级临时目录中构建完整快照，成功后原子替换 `<package-name>/`（失败时丢弃临时目录并清理临时 edit），避免远端已删除的图片在本地残留。

push 在单个 edit 中执行，结束时自动提交（任意步骤失败时自动删除未提交的 edit）：

- `push --dry-run` 会创建临时 edit，对比远端文案、图片（按 SHA-256 校验和与顺序）及 track 状态，输出字段级和图片级 diff，随后删除临时 edit 而不会提交。
- `listings/*.yaml` 会被创建或更新；不会删除远端语言。
- 对每个包含文件的图片类型目录，先删除该语言和类型下的全部远端图片，再按文件名顺序上传本地文件。任意单张图片上传失败都会立即返回非零错误并删除未提交的 edit，避免提交残缺图片集。空目录或缺失目录不会改动远端图片。
- 每个 `tracks/*.yaml` 文件都会原样发送，并替换该 track 的 release，包括状态、`userFraction` 和更新说明。过期的 track 文件可能改动线上 release；push 前请移除不打算修改的 track 文件。

## 单独同步 Microsoft Store

```bash
fastforge msstore catalog pull \
  --app 9NBLGGH4R315 \
  --output .fastforge/stores/msstore

fastforge msstore catalog push \
  --app 9NBLGGH4R315 \
  --input .fastforge/stores/msstore \
  --dry-run
```

`--output` 和 `--input` 是根目录，命令会在其后追加 Store ID（`app_id`）目录。`pull` 会先在同级临时目录中构建完整快照，成功后原子替换 `<app-id>/`。

目录结构：

```text
<app-id>/
├── app.yaml
├── listings/
│   └── <locale>.yaml
└── images/
    └── <locale>/
        └── <image_type>/NNN_<image-id>.<ext>
```

- `app.yaml` 记录只读应用信息（`id`、`primaryName`、`packageFamilyName`、`submissionId`）。
- `listings/<locale>.yaml` 保存可编辑的 `baseListing` 字段（标题、描述、简介、更新说明、特性、关键词、URL 等）。
- `images/<locale>/<image_type>/` 存放 PNG/JPEG 图片资源（如 `desktop_screenshots`、`mobile_screenshots`、`xbox_screenshots`、`store_logo_9x16`、`icon`）。
- `push --dry-run` 会在不创建或修改任何远端草稿的前提下，对比远端提交并输出字段级与图片级 diff。
- 实际 `push` 会复用已有 pending 提交（或新建提交，传入 `--replace-pending` 可重建），在保留未知 Partner Center 字段与 `platformOverrides` 的同时更新文案，将本地非空图片目录对应的旧图标记为 `PendingDelete` 并将新图打包为 ZIP 上传至 `fileUploadUrl`；仅在显式传入 `--commit` 时提交审核。

## 安全操作顺序

1. 运行 `pull` 获取所有已配置商店的最新远端状态（`fastforge store catalog pull` 或各商店独立命令）。
2. 在独立分支编辑 YAML 和图片。
3. 校验本地 git diff。从非空目录中删除截图会同时删除远端截图；删除整个语言或图片目录不会删除任何远端内容。
4. 使用 `fastforge store catalog push --dry-run`（或各商店的 `catalog push --dry-run`）与远端对比，预览真实字段级与图片级 diff。
5. 确认后执行实际 push。
