# iOS

[English](../../en/packagers/ios.md) | 简体中文

Fastforge 构建并整理 iOS 应用产物，输出格式为 [IPA](#ipa)。构建 iOS 产物需要 macOS 与 Xcode。

## 支持格式

| 构建系统        | 适用项目 | 支持格式                                |
| --------------- | -------- | --------------------------------------- |
| Xcode           | 原生 iOS | IPA（推荐使用 package action）          |
| Flutter Builder | Flutter  | IPA（支持 CLI 与 package action）       |

除未签名的 Flutter IPA 外，两条路径都需要导出配置。Xcode Builder 还需要 `project` 和 `scheme`，推荐通过工作流 package action 的 `build-args` 传入。打包后的 IPA 会复制到 `dist/<version>/`。

## IPA

### 为 TestFlight 构建签名的 IPA

只要 macOS 构建机已安装匹配的描述文件与签名证书（位于 `~/Library/Developer/Xcode/UserData/Provisioning Profiles/`、`~/Library/MobileDevice/Provisioning Profiles/`，或通过 `FASTFORGE_PROVISIONING_PROFILES_DIR` 指定），Fastforge 就会自动扫描已安装的描述文件，匹配主 App 及全部 App Extensions，并在构建前校验描述文件未过期且本地钥匙串存在对应私钥，自动生成临时 `ExportOptions.plist`：

```bash
fastforge package --platform ios --targets ipa
```

若本机同时安装了多种分发类型的描述文件，可通过 `--build-export-method` 指定导出方式（`app-store-connect`、`release-testing`、`enterprise` 或 `debugging`，兼容旧名 `app-store`、`ad-hoc`、`development`）：

```bash
fastforge package --platform ios --targets ipa \
  --build-export-method release-testing
```

也可以显式传入 `ExportOptions.plist`（例如 `ios/ExportOptions.plist`）以跳过自动生成：

```bash
fastforge package --targets ipa \
  --build-export-options-plist ios/ExportOptions.plist
```

原生 Xcode 项目还需传入 `project` 和 `scheme`（建议通过工作流 `build-args` 配置，见 [Xcode Builder](../builders/xcode.md)）。以名称为 `my_app`、版本为 `1.2.3+4` 的项目为例，签名后的文件为 `dist/1.2.3+4/my_app-1.2.3+4-ios.ipa`。按[发布到 App Store](#发布到-app-store)中的步骤上传，等待 TestFlight 处理。

### 其他导出方式

也可以通过 `--flutter-build-args export-method=app-store` 指定导出方式。完整参数见 [Flutter Builder](../builders/flutter.md)。

如需不签名打包（例如稍后再签名，或用于 CI 检查），使用 `--flutter-build-args no-codesign`。此时无需导出配置：Flutter 在生成 Xcode archive 后停止，Fastforge 把其中的 `.app` 以 `Payload/<name>.app` 的形式打包为 IPA。

### 签名

签名由 Xcode 在导出 archive 时完成，因此在 export options plist 和 Xcode 项目中配置，而不是在 Fastforge 中。自动签名只需 `method` 和 `teamID`；手动签名还需为每个 Bundle ID 指定描述文件：

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>method</key>
  <string>app-store-connect</string>
  <key>teamID</key>
  <string>ABCDE12345</string>
  <key>signingStyle</key>
  <string>manual</string>
  <key>provisioningProfiles</key>
  <dict>
    <key>com.example.app</key>
    <string>Example App Store Profile</string>
  </dict>
</dict>
</plist>
```

`method` 可为 `app-store-connect`、`release-testing`（ad hoc）、`enterprise` 或 `debugging`（Xcode 15.3 之前为 `app-store`、`ad-hoc`、`development`）。签名证书和描述文件需安装在构建机上；在 CI 中，请在运行 Fastforge 前把证书导入临时钥匙串，并把描述文件复制到 `~/Library/MobileDevice/Provisioning Profiles/`（或 `~/Library/Developer/Xcode/UserData/Provisioning Profiles/`，或设置 `FASTFORGE_PROVISIONING_PROFILES_DIR`）。省略 `--build-export-options-plist` 时，Fastforge 会根据已安装的描述文件自动生成该 plist，并在匹配到的描述文件已过期或本地缺少对应私钥时提前报错。

Xcode 项目通过工作流打包：

```yaml
- name: Package IPA
  uses: fastforgedev/actions/package
  with:
    platform: ios
    target: ipa
    output: artifacts/
    build-args: '{"project":"ios/MyApp.xcodeproj","scheme":"MyApp","export-options-plist":"ios/ExportOptions.plist"}'
```

完整参数见 [Xcode Builder](../builders/xcode.md#ios)。

Flutter 项目只需要原始 IPA 时：

```bash
fastforge build \
  --platform ios \
  --target ipa \
  --build-export-method app-store
```

### 发布到 App Store

先[配置 App Store Connect 凭证](../publishers/appstore.md)，再上传上例生成的签名 IPA：

```bash
fastforge publish --path dist/1.2.3+4/my_app-1.2.3+4-ios.ipa --targets appstore
```

凭证、上传和审核流程见 [App Store 发布器](../publishers/appstore.md)与 [App Store Connect](../stores/appstore.md)。

返回[打包器总览](README.md)。
