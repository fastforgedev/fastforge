# 仓库协作指南

本文件适用于整个 Fastforge 仓库。`AGENTS.md` 是协作说明的唯一维护源，根目录的 `CLAUDE.md` 通过相对符号链接指向本文件。

## 项目背景

Fastforge 用于构建、打包和发布应用，核心实现已从 Dart 迁移到 Rust。Rust 原生 CLI 为当前主力实现，命令行接口及配置格式应尽量与原有版本保持兼容。`packages/` 下的 Dart 版本已停止维护，**不要修改任何 Dart 版本代码**（包含 Dart 代码改动的 PR 会被 CI 自动回复并关闭）。

## 目录职责

| 路径 | 职责 |
| --- | --- |
| `apps/cli/` | Rust 原生 CLI，Cargo 包名 `fastforge_cli`，二进制名 `fastforge` |
| `crates/core/` | Rust 核心类型与配置 |
| `crates/engine/` | 核心执行引擎（`analyzer`、`builder`、`packager`、`publisher` 模块） |
| `crates/dmg_maker/` | macOS DMG 制作 |
| `crates/stores/` | App Store Connect、AppGallery Connect 和 Google Play 客户端 |
| `packages/` 中的 Dart 包 | 已停止维护的旧版 Dart CLI、构建器、打包器、发布器及辅助库（只读归档，不要修改） |
| `docs/en/`、`docs/zh-Hans/` | Rust 原生 CLI 的英文和简体中文文档 |
| `apps/docs/` | 现有文档网站（VitePress） |
| `examples/`、`fixtures/` | 使用示例与真实构建测试项目 |
| `scripts/generate/` | 商店客户端生成脚本与规范 |

## 环境与常用命令

以下命令默认在仓库根目录执行，按实际修改范围选择。以各目录的 README、清单文件和 CI 配置为准。

### Rust

使用支持 Rust 2024 edition 的 stable 工具链。

```sh
cargo run -p fastforge_cli -- --help
cargo fmt --all --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace --all-targets

# 按修改范围运行测试，例如引擎的单元测试：
cargo test -p fastforge_engine --lib
```

`crates/engine/tests/` 中的集成测试会实际调用 Flutter、Gradle 或 Xcode，部分需要平台 SDK、签名身份和匹配的操作系统。运行前阅读 `crates/engine/tests/README.md`；不要把缺少本机工具链造成的失败当成代码回归，也不要提交机器专属的签名配置。

### 文档网站

使用 pnpm；根目录指定 `pnpm@10.11.1`，Node.js 要求为 `>=22.16.0`。避免引入 npm 或 Yarn 锁文件。

```sh
pnpm install
pnpm --filter docs build
```

### Dart / Flutter

> 注意：`packages/` 下的 Dart 实现已停止维护，**不要修改任何 Dart 版本代码**。本节工具链说明仅用于运行 `examples/`、`fixtures/flutter_app/` 示例与集成测试，或只读校验。

开发和 CI 统一使用 Flutter 3.47.6 稳定版及其自带的 Dart 3.13.5，将 Flutter SDK 的 `bin` 目录加入 `PATH`。CI 的版本配置位于 `.github/workflows/ci.yml`。使用根目录 `pubspec.yaml` 声明的 Melos 8（基于 pub workspaces）。

安装 SDK 后，可运行以下只读检查命令：

```sh
dart pub get
dart run melos bootstrap
dart run melos run analyze --no-select
dart run melos run test --no-select
```

在单个示例或测试项目中，可运行 `flutter analyze --fatal-infos` 与 `flutter test`；格式检查使用 `dart format --output=none --set-exit-if-changed <文件或目录>`（现有 Melos `format-check` 脚本带有修改参数，不应视为只读检查）。

## 修改约定

- 仅在 Rust 实现（`apps/cli/`、`crates/`）中进行功能开发与缺陷修复；**不要修改 `packages/` 下的 Dart 版本代码**（PR 中若包含 Dart 版本代码改动，`.github/workflows/reject-dart-pr.yml` 会自动回复固定说明并关闭 PR）。
- 沿用相邻代码的结构和风格；在对应核心 crate 或共享包实现可复用逻辑，CLI 层负责参数及命令编排。
- 修改命令参数、配置解析或发布行为时，核对现有示例及两种语言的相关文档；涉及破坏性变更时明确说明兼容性影响。
- `distribute_options.yaml`（含 `release` 命令）已废弃：只为兼容 Dart 版保留现有行为和缺陷修复，不新增字段或功能；新配置放到 `.fastforge/`（项目）或 `~/.fastforge/`（本机），新的自动化能力放到工作流。
- 依赖调整使用对应生态的包管理工具，只保留与改动相关的锁文件变化。不要提交构建产物、缓存、令牌、签名材料或机器专属配置。
- 行为变更补充能覆盖实际回归的测试；纯文档改动只需检查内容、路径及差异，无需运行整套构建。未能执行的检查应注明原因，不声称通过。
- 完成时简要说明修改内容、实际执行的验证和仍存在的限制。
