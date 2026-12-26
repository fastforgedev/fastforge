# 商店管理

[English](../../en/stores/README.md) | 简体中文

商店命令与通用 `publish` 的职责不同：发布器负责上传单个产物，商店命令负责查询应用、管理版本与轨道、提交审核，以及同步元数据和图片。

## 入口

| 入口                   | 用途                              | 文档                             |
| ---------------------- | --------------------------------- | -------------------------------- |
| `fastforge appstore`   | App Store Connect API、构建与审核 | [App Store Connect](appstore.md) |
| `fastforge appgallery` | 华为应用、软件包与提交审核        | [AppGallery Connect](appgallery.md) |
| `fastforge googleplay` | Google Play edit、AAB 与 track    | [Google Play](googleplay.md)     |
| `fastforge msstore`    | Microsoft Store 提交、Flight 与分阶段发布 | [Microsoft Store](msstore.md) |
| `fastforge store`      | 列出配置的应用；App Store、AppGallery、Google Play 与 Microsoft Store catalog | [统一 Catalog](catalog.md)       |

## 项目配置

商店应用清单位于 `.fastforge/config.yaml`：

```yaml
stores:
  appstore:
    apps:
      - bundle_id: com.example.myapp
        app_id: "1234567890"
  appgallery:
    apps:
      - app_id: "987654321"
        package_name: com.example.myapp
  googleplay:
    apps:
      - package_name: com.example.myapp
        track: production
  msstore:
    apps:
      - app_id: "9NBLGGH4R315"
        name: My Windows App
```

```bash
fastforge store list
```

认证凭证应通过进程环境变量提供，完整字段见[商店配置](configuration.md)。

## 输出选项

`appstore`、`appgallery`、`googleplay` 与 `msstore` 命令支持：

- `--json <FIELDS>`
- `--verbose`
- `--debug`
- `--no-color`

`--json` 接受逗号分隔的字段列表，以 JSON 输出类型化查询结果中选定的字段（字段不存在时会报错并列出可用字段）；原始 `api`、`catalog` 与 `appgallery release` 命令会忽略该选项。`--verbose` 会向 stderr 输出请求与执行诊断日志，`--debug` 会额外输出 HTTP 状态与响应体大小等调试信息，`--no-color` 会关闭表格表头的 ANSI 样式（同时遵循 `NO_COLOR` 环境变量）。

`appstore` 与 `googleplay` 还支持 `--limit <LIMIT>`。`appstore` 会把它传给 `app list`、`build list`、`version list`、`submission list` 和 `submission items`；`googleplay` 会用它限制 `track list` 等列表输出条目数。`appgallery` 只有 `package list` 自带 `--limit` 和 `--offset`。`appstore` 的 `--paginate` 会在 `app list`、`build list`、`version list`、`submission list`、`submission items`、`testflight` 与 `api get` 中自动跟随 `links.next` 拉取全部分页。
