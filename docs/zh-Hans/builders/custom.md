# Custom Builder

[English](../../en/builders/custom.md) | 简体中文

Custom Builder 通过 Rust 库 API 调用任意命令并按 glob 规则收集产物；在 CLI 中，请通过本地工作流的 shell 步骤执行自定义构建命令。

## 构建器模型

自定义构建需要以下信息：

| 参数                | 必填 | 说明                             |
| ------------------- | :--: | -------------------------------- |
| `command`           |  是  | 要执行的程序或脚本               |
| `args`              |  否  | 字符串或字符串数组               |
| `output-directory`  |  是  | 产物根目录                       |
| `artifact-patterns` |  是  | 相对产物目录的 glob 字符串或数组 |

命令返回非零退出码，或者执行成功后没有匹配到任何产物时，构建都会失败。

## 在 CLI 中使用

在本地工作流中使用普通 shell（`run`）步骤执行自定义构建，再把产物路径交给 `fastforge publish`。

Custom Builder 与 `custom` 打包格式不同。`fastforge package --targets custom` 仍使用 Flutter Builder（原生 macOS 项目为 Xcode Builder）构建，然后运行你的打包脚本，详见[打包](../packaging.md#自定义格式)。
