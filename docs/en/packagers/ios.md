# iOS

English | [简体中文](../../zh-Hans/packagers/ios.md)

Fastforge builds and prepares iOS application artifacts, producing [IPA](#ipa) files. Building iOS artifacts requires macOS and Xcode.

## Supported Formats

| Build system    | Project type | Formats                                          |
| --------------- | ------------ | ------------------------------------------------ |
| Xcode           | Native iOS   | IPA (package action recommended)                 |
| Flutter Builder | Flutter      | IPA (through the CLI and package action)         |

Both paths require export configuration, except for an unsigned Flutter IPA. Xcode Builder also requires `project` and `scheme`, which are best supplied through a workflow package action's `build-args`. The packaged IPA is copied to `dist/<version>/`.

## IPA

### Build a signed IPA for TestFlight

When matching provisioning profiles and signing certificates are already installed on the macOS build machine (under `~/Library/Developer/Xcode/UserData/Provisioning Profiles/` or `~/Library/MobileDevice/Provisioning Profiles/`, or `FASTFORGE_PROVISIONING_PROFILES_DIR`), Fastforge automatically scans them, matches the main app and any embedded App Extensions, validates that profiles are not expired and that a matching private key exists in Keychain, and generates a temporary `ExportOptions.plist` for you:

```bash
fastforge package --platform ios --targets ipa
```

To select a specific distribution method when multiple profiles are installed, pass `--build-export-method` (`app-store-connect`, `release-testing`, `enterprise`, or `debugging`; legacy `app-store`, `ad-hoc`, and `development` are also accepted):

```bash
fastforge package --platform ios --targets ipa \
  --build-export-method release-testing
```

You can also pass an explicit `ExportOptions.plist` (for example, `ios/ExportOptions.plist`) to bypass automatic generation:

```bash
fastforge package --targets ipa \
  --build-export-options-plist ios/ExportOptions.plist
```

For native Xcode projects, also supply `project` and `scheme` (recommended through workflow `build-args`; see [Xcode Builder](../builders/xcode.md)). For a project named `my_app` at version `1.2.3+4`, the signed file is `dist/1.2.3+4/my_app-1.2.3+4-ios.ipa`. Continue to [Publish to the App Store](#publish-to-the-app-store) to upload it for TestFlight processing.

### Other export options

You can also specify an export method through `--flutter-build-args export-method=app-store`. See [Flutter Builder](../builders/flutter.md) for all options.

To package without signing, for example to sign the IPA later or for a CI check, use `--flutter-build-args no-codesign`. No export configuration is needed: Flutter stops after the Xcode archive, and Fastforge wraps its `.app` as `Payload/<name>.app` in the IPA.

### Signing

Signing is done by Xcode while exporting the archive, so it is configured in the export options plist and the Xcode project, not in Fastforge. With automatic signing, `method` and `teamID` are enough; with manual signing, also name the provisioning profile for each bundle ID:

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

`method` is `app-store-connect`, `release-testing` (ad hoc), `enterprise`, or `debugging` (`app-store`, `ad-hoc`, and `development` on Xcode before 15.3). The signing certificate and profiles must be installed on the build machine; in CI, import the certificate into a temporary keychain and copy the profiles to `~/Library/MobileDevice/Provisioning Profiles/` (or `~/Library/Developer/Xcode/UserData/Provisioning Profiles/`, or set `FASTFORGE_PROVISIONING_PROFILES_DIR`) before running Fastforge. When `--build-export-options-plist` is omitted, Fastforge auto-generates this plist from the installed profiles and fails before building if a matched profile is expired or its certificate private key is missing from Keychain.

Package an Xcode project through a workflow:

```yaml
- name: Package IPA
  uses: fastforgedev/actions/package
  with:
    platform: ios
    target: ipa
    output: artifacts/
    build-args: '{"project":"ios/MyApp.xcodeproj","scheme":"MyApp","export-options-plist":"ios/ExportOptions.plist"}'
```

See [Xcode Builder](../builders/xcode.md#ios) for all options.

To generate only the raw IPA for a Flutter project:

```bash
fastforge build \
  --platform ios \
  --target ipa \
  --build-export-method app-store
```

### Publish to the App Store

[Configure App Store Connect credentials](../publishers/appstore.md), then upload the signed IPA from the example above:

```bash
fastforge publish --path dist/1.2.3+4/my_app-1.2.3+4-ios.ipa --targets appstore
```

See the [App Store publisher](../publishers/appstore.md) and [App Store Connect](../stores/appstore.md) for credentials, uploads, and review workflows.

Return to the [packager overview](README.md).
