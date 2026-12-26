# Windows

English | [简体中文](../../zh-Hans/packagers/windows.md)

Fastforge packages Flutter and native .NET Windows applications as [EXE](#exe), [MSI](#msi), [NSIS](#nsis), [MSIX](#msix), [ZIP, or a direct copy](#zip-and-direct).

Also supports [tar.gz](tar-gz.md) archives without external compression tools.

## Supported Formats

| Build system    | `package` status                                      |
| --------------- | ----------------------------------------------------- |
| Flutter Builder | EXE, MSI, NSIS, MSIX, ZIP, and direct through CLI/action |
| .NET Builder    | EXE, MSI, NSIS, MSIX, ZIP, and direct through CLI/action |

Windows packaging requires a Flutter project (`pubspec.yaml`) or a native .NET project (a `.csproj` passed through `project`; see [.NET Builder](../builders/dotnet.md)). The build runs only on a Windows host; on other hosts `fastforge package` skips a Flutter target with a warning and fails a native one. The packagers use the Flutter runner directory `build/windows/<arch>[/<flavor>]/runner/<Mode>/` (`build/windows/runner/<Mode>/` on Flutter versions before 3.15; Windows flavors require Flutter 3.47+) or the `dotnet publish` directory, and artifacts are written to `dist/<version>/`.

```bash
fastforge package --targets exe,zip
```

## Configuration

Windows follows the same two-step model as Linux: stage the application directory, then add the format's native metadata. Customize it with raw files in `.fastforge/packaging/windows/`, rendered with the [packaging variables](../packaging.md#packaging-variables):

```text
.fastforge/packaging/windows/
├── shared/files/                 # installed by EXE, MSI, NSIS, and MSIX
├── exe/
│   ├── setup.iss                 # one *.iss, under any name
│   └── files/                    # EXE application files
├── msi/
│   ├── package.wxs               # one *.wxs, replaces the generated WiX v4 definition
│   └── files/                    # MSI application files
├── nsis/
│   ├── installer.nsi             # one *.nsi, replaces the generated NSIS script
│   └── files/                    # NSIS application files
└── msix/
    ├── AppxManifest.xml          # replaces the generated manifest
    └── files/Assets/             # MSIX assets or other application files
```

The bundle is copied first, then `shared/files/`, then the format's `files/`; later files win. File and directory names and text contents are rendered, while binary files are copied unchanged. Raw metadata replaces the generated script or manifest. Several `*.iss` scripts in the EXE directory fail packaging. ZIP and direct continue to package the build output without overlays. Every format leaves out the build output's debug symbols (`*.pdb`); an overlay can still add one.

Overlays are the place for files the build does not produce, such as license notices or the Microsoft Visual C++ runtime DLLs that some plugins need on machines without the redistributable. Files placed next to the executable are installed with it:

```text
.fastforge/packaging/windows/shared/files/
├── LICENSE.txt
├── msvcp140.dll
├── vcruntime140.dll
└── vcruntime140_1.dll
```

Copy the DLLs from the `Microsoft.VC*.CRT` directory of the Visual Studio redistributable (`VC\Redist\MSVC\<version>\<arch>\`) for the architecture you build, and check its license terms before distributing them.

Common metadata comes from `project:` in `.fastforge/config.yaml`: `display_name`, `description`, `homepage`, `app_id`, and `icon`. Windows icons accept PNG or ICO. An EXE's generated script converts a project PNG to an ICO; MSIX generates appropriately sized PNG assets. Supplied MSIX assets in `files/Assets/` are kept.

The Rust CLI still reads `windows/packaging/<format>/make_config.yaml`, and MSIX also reads `pubspec.yaml`'s `msix_config` (make_config wins). Legacy fields override generated metadata defaults from `project:`; raw files take precedence over generated metadata and the legacy EXE `script_template`. New projects can use only `project:` and native files. See [`examples/hello_world`](../../../examples/hello_world/.fastforge/packaging/windows/).

## EXE

### Build a Windows installer

Install Inno Setup 6 on the Windows build machine. From the project root, run:

```powershell
fastforge package --targets exe
```

EXE and NSIS are marked as `.exe` installers, so their default artifact name ends in `-setup.exe`. Native .NET projects pass `project` via `build-args` (see [.NET Builder](../builders/dotnet.md)); prebuilt directories can also be packaged via `--input-dir`.

For a project named `my_app` at version `1.2.3+4`, copy `dist/1.2.3+4/my_app-1.2.3+4-windows-setup.exe` to a clean Windows machine of the target architecture. Run the installer and launch the installed app to check that its plugins and runtime DLLs are included. For Microsoft Store distribution, see [MSIX](#msix).

### Upgrading an existing installation

The generated EXE records SHA-256 hashes and relative paths in an app-specific `.fastforge-*.sha256` file next to the executable. Keep the same application ID and install directory across versions. Setup checks the inventory digest against its previous installation data. After installing the new payload, it removes obsolete files only when their contents still match the old package. It removes empty parent directories and skips changed files, unknown files and reparse points. Custom Inno Setup scripts manage their own upgrades.

For upgrades from versions without an inventory, set `FASTFORGE_WINDOWS_PREVIOUS_DIRS` at package time to trusted, unpacked copies of those releases. Separate Windows paths with a semicolon. Each root should mirror the files that were shipped under the installation directory. Do not point it at a live installation or user data. The installer embeds the historical inventories and uses them only when there is no recorded digest.

```powershell
$env:FASTFORGE_WINDOWS_PREVIOUS_DIRS = 'C:\releases\previous;C:\releases\older'
fastforge package --targets exe
```

### Customize the Inno Setup installer

Fastforge resolves `ISCC.exe` from `INNO_SETUP_PATH`, then `C:\Program Files (x86)\Inno Setup 6`, then `iscc` on `PATH`. `INNO_SETUP_PATH` can also be set in `.fastforge/config.yaml`'s `env:`. The compiler receives the output directory and file name explicitly, so a raw script uses the configured artifact name too.

A minimal `exe/setup.iss`:

```ini
[Setup]
AppId=${APP_ID}
AppName=${APP_DISPLAY_NAME}
AppVersion=${BUILD_NAME}
DefaultDirName=${INSTALL_DIR}
OutputBaseFilename=${OUTPUT_BASE_FILENAME}

[Files]
Source: "${PACKAGING_DIRECTORY}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\${APP_DISPLAY_NAME}"; Filename: "{app}\${EXECUTABLE_NAME}"
```

Inno constants such as `{app}` and preprocessor syntax remain unchanged. The rendered script sits next to the staged directory; use `${PACKAGING_DIRECTORY}` for application files and compiler resources. `EXECUTABLE_NAME` prefers `<APP_BINARY_NAME>.exe` over bundled helper executables. Without a raw script, the generated script uses the project metadata, with ARM64 or x64 architecture settings derived from the executable's machine type (then from an `arm64` segment of the build output path). Without `setup_icon_file` or `project.icon`, its setup icon is `windows/runner/resources/app_icon.ico` when present; native .NET projects should set `project.icon`.

Legacy `make_config.yaml` keys include `app_id`, `publisher_name`, `publisher_url`, `display_name`, `executable_name`, `install_dir_name`, `setup_icon_file`, `locales`, `create_desktop_icon`, `launch_at_startup`, `privileges_required`, `architectures_allowed`, `architectures_install_in_64bit_mode`, and `script_template`, a file name in `windows/packaging/exe/`. The legacy custom script still uses Liquid syntax.

## MSI

Builds a standard Windows Installer (`.msi`) package via WiX Toolset v4+ (`wix build`), suited for enterprise GPO / Intune silent deployments (`msiexec /i app.msi /qn`).

Install WiX Toolset v4+:

```powershell
dotnet tool install --global wix
fastforge package --platform windows --targets msi
```

Fastforge resolves `wix` from `WIX_PATH` (directory or executable), then `wix` on `PATH`.

- **Default WiX v4 template**: generated from `.fastforge/config.yaml` (`project:`) and optional `windows/packaging/msi/make_config.yaml`, including `<MajorUpgrade />`, an embedded CAB (`<MediaTemplate EmbedCab="yes" />`), recursive `<Files Include="$(var.SourceDir)\**" />`, Start Menu / optional Desktop shortcuts, and a deterministic `UpgradeCode` GUID derived from `app_id` (override via `upgrade_code` or `WIX_UPGRADE_CODE`).
- **Custom template override**: place a single `*.wxs` file under `.fastforge/packaging/windows/msi/`. Variable substitutions (`${APP_DISPLAY_NAME}`, `${MSI_VERSION}`, `${WIX_UPGRADE_CODE}`, `${PACKAGE_ARCH}`, `${EXECUTABLE_NAME}`, `${PACKAGING_DIRECTORY}`, `${OUTPUT_ARTIFACT_PATH}`) are XML-escaped automatically; `$(var.SourceDir)` points to the staged application directory.
- **Configuration keys** (`windows/packaging/msi/make_config.yaml`): `display_name`, `manufacturer` (alias `publisher_name`), `publisher_url`, `executable_name`, `upgrade_code`, `product_version`, `install_dir_name`, `scope` (`perMachine` or `perUser`), `icon_file`, `create_desktop_icon`, `wix_extensions`, `wix_args`, and Authenticode signing keys (`sign`, `certificate_path`, `certificate_password`, `timestamp_url`, `signtool_options`, `sign_command`).

## NSIS

Builds a compact Unicode NSIS `.exe` installer via `makensis`, supporting both interactive MUI2 installation and silent enterprise install/uninstall (`setup.exe /S`, `Uninstall.exe /S`).

Install NSIS 3+ and run:

```powershell
fastforge package --platform windows --targets nsis
```

Fastforge resolves `makensis` from `NSIS_PATH` (or `MAKENSIS_PATH`), `C:\Program Files (x86)\NSIS`, `C:\Program Files\NSIS`, then `makensis` on `PATH`.

- **Default Unicode MUI2 template**: sets `Unicode True`, solid `lzma` compression, `VIProductVersion`/`VIAddVersionKey` metadata, Start Menu / optional Desktop shortcuts, and `HKLM`/`HKCU` Add/Remove Programs entries with `QuietUninstallString`.
- **Custom template override**: place a single `*.nsi` file under `.fastforge/packaging/windows/nsis/`. Packaging variables are substituted and `-DOUTFILE=<output>` and `-DSOURCEDIR=<staged dir>` are passed to `makensis`.
- **Configuration keys** (`windows/packaging/nsis/make_config.yaml`): `display_name`, `app_id`, `publisher_name`, `publisher_url`, `executable_name`, `install_dir_name`, `icon_file`, `create_desktop_icon`, `privileges_required` (`admin` or `lowest`), `compression` (`lzma`, `zlib`, `bzip2`), `languages`, `makensis_args`, and Authenticode signing keys (`sign`, `certificate_path`, `certificate_password`, `timestamp_url`, `signtool_options`, `sign_command`).

### Authenticode Signing for MSI and NSIS

Both `msi` and `nsis` sign the produced installer when configured via `make_config.yaml` or environment variables:

```yaml
env:
  WINDOWS_CERTIFICATE_PATH: ${WINDOWS_CERTIFICATE_PATH}
  WINDOWS_CERTIFICATE_PASSWORD: ${WINDOWS_CERTIFICATE_PASSWORD}
  WINDOWS_TIMESTAMP_URL: http://timestamp.digicert.com
```

You may also supply `WINDOWS_SIGN_COMMAND` / `sign_command` (with `{file}` placeholder, e.g. for HSM or cloud signing tools) or `WINDOWS_SIGNTOOL_OPTIONS` / `signtool_options`. Set `sign: false` in `make_config.yaml` to skip signing.

## MSIX

Requires Windows SDK `makeappx` on `PATH`, plus `signtool` when signing. Fastforge always packages MSIX natively.

Place a native manifest at `msix/AppxManifest.xml`; without it, an `AppxManifest.xml` already in the bundle or a `files/` overlay is kept instead of generating one. Substituted variable values in this file are XML-escaped automatically; XML markup is preserved. Use `${APP_ID}` for the identity, `${PACKAGE_VERSION}` for the four-part version, `${PACKAGE_ARCH}` for the target architecture, `${EXECUTABLE_NAME}` for the executable, and `${MSIX_PUBLISHER}` for the publisher. The identity must meet MSIX naming rules; for example, use `dev.example.demo` without underscores.

Missing metadata is generated from legacy settings, then `project:`, then defaults. The default identity is `com.flutter.<app name without underscores>` and the default version is `a.b.c.0` (the build number is not used). When `MSIX_PUBLISHER` / `publisher` is not explicitly set and a PFX certificate is configured for local signing on Windows (`certificate_path` / `MSIX_CERTIFICATE_PATH` or `/f` in `signtool_options`), Fastforge reads the certificate's `Subject` DN automatically; otherwise it falls back to `CN=Publisher`. Logo assets come from `logo_path`, then `project.icon`, then the Flutter runner icon, then a placeholder. Existing assets take precedence over generation: every `Assets\*.png` the manifest references is kept when the bundle or an overlay supplies it, copied from the highest `scale-` qualified variant the bundle ships (`StoreLogo.scale-200.png`), and otherwise generated at its tile size (`Wide310x150Logo`, `Square71x71Logo`, `Square310x310Logo`, `LockScreenLogo`, or `<width>x<height>` from the name).

### Native .NET projects

For a native .NET project, the `Package.appxmanifest` next to the project file supplies the identity: `Identity Name`, `Version`, and `Publisher`, `DisplayName`, and `PublisherDisplayName` become the defaults of `APP_ID`, `PACKAGE_VERSION`, `MSIX_PUBLISHER`, and `APP_DISPLAY_NAME` (legacy `make_config.yaml` fields still override them, and `MSIX_PUBLISHER` from the environment or `env:` wins over the manifest's publisher). Without a raw `msix/AppxManifest.xml`, the project manifest itself is packaged: its capabilities, extensions, and dependencies are kept verbatim, `$targetnametoken$` and `$targetentrypoint$` are replaced by the executable and `Windows.FullTrustApplication`, the `Identity` element receives the resolved name, publisher, version, and `ProcessorArchitecture`, and the `x-generate` resource language (expanded only by MSBuild) becomes `en-us`. A raw manifest replaces it entirely and may use the variables above. A framework-dependent Windows App SDK app must declare its `Microsoft.WindowsAppRuntime` `<PackageDependency>` in the manifest, or publish with `WindowsAppSDKSelfContained=true`.

```yaml
env:
  MSIX_PUBLISHER: CN=Example Company
  MSIX_CERTIFICATE_PATH: ${MSIX_CERTIFICATE_PATH}
  MSIX_CERTIFICATE_PASSWORD: ${MSIX_CERTIFICATE_PASSWORD}
```

These variables may also be supplied directly through the process environment. Certificate settings can still be provided through legacy `certificate_path`, `certificate_password`, and `signtool_options`. Explicit packager settings take precedence, followed by the environment variables and legacy settings. `signtool_options` replaces the default `sign /fd SHA256 /a /f <certificate> /p <password>` arguments. Without signing configuration, the package is unsigned and a warning is printed. Legacy `store: true` or `sign_msix: false` skips signing.

`debug` and `install_certificate` do not install certificates and print a warning when enabled. Install development certificates separately. `trim_logo` defaults to `true`: transparent borders are cropped before generated assets are resized; set it to `false` to preserve padding. Assets supplied by the bundle or overlays are preserved. Capabilities, file associations, protocols, aliases, and startup settings can be expressed directly in the manifest; their existing legacy keys remain supported for generated manifests. The generated manifest reads `display_name`, `publisher_display_name`, `identity_name`, `msix_version`, `architecture`, `languages`, `capabilities`, `file_extension`, `protocol_activation`, `execution_alias` (or `add_execution_alias`), `enable_at_startup`, and `publisher`. `output_path`, `output_name`, and `build_windows` are ignored; the artifact uses Fastforge's output directory and name.

Generated capabilities use the Windows schema namespaces and place device capabilities last, regardless of input order. Repeated names are removed, including the automatically added `runFullTrust`. Unknown names and devices requiring child elements (such as `usb`) require a raw `AppxManifest.xml`; they fail with an actionable error instead of being emitted as ordinary capabilities.

## ZIP and direct

`zip` archives the runner directory without debug symbols (`*.pdb`); `direct` copies it the same way to a directory named after the artifact (without an extension) in `dist/<version>/`. Both need no extra tools.

Return to the [packager overview](README.md).
