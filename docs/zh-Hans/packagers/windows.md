# Windows

[English](../../en/packagers/windows.md) | 简体中文

Fastforge 支持把 Flutter 和原生 .NET Windows 应用打包为 [EXE](#exe)、[MSIX](#msix)、[ZIP 或直接复制](#zip-和-direct)。

也支持 [tar.gz](tar-gz.md) 归档，无需安装外部压缩工具。

## 支持格式

| 构建系统        | `package` 状态                           |
| --------------- | ---------------------------------------- |
| Flutter Builder | EXE、MSIX、ZIP、direct 已通过 CLI/action 接入 |
| .NET Builder    | EXE、MSIX、ZIP、direct 已通过 CLI/action 接入 |

Windows 打包需要 Flutter 项目（含 `pubspec.yaml`）或原生 .NET 项目（通过 `project` 传入 `.csproj`，见 [.NET Builder](../builders/dotnet.md)）。构建只能在 Windows 宿主上执行；在其他宿主上，`fastforge package` 对 Flutter target 输出警告并跳过，对原生项目则直接报错。打包器使用 Flutter runner 目录 `build/windows/<arch>[/<flavor>]/runner/<Mode>/`（Flutter 3.15 以前为 `build/windows/runner/<Mode>/`；Windows flavor 需要 Flutter 3.47+）或 `dotnet publish` 目录，产物写入 `dist/<version>/`。

```bash
fastforge package --targets exe,zip
```

## 配置

Windows 与 Linux 采用相同的两步模型：先准备应用安装目录，再加入格式专属的原生元数据。通过 `.fastforge/packaging/windows/` 下的原生文件定制，并使用[打包变量](../packaging.md#打包变量)渲染：

```text
.fastforge/packaging/windows/
├── shared/files/                 # EXE 与 MSIX 共用的应用文件
├── exe/
│   ├── setup.iss                 # 一个 *.iss，名称不限
│   └── files/                    # EXE 专属应用文件
└── msix/
    ├── AppxManifest.xml          # 替换默认生成的清单
    └── files/Assets/             # MSIX 图标或其他应用文件
```

依次复制构建输出、`shared/files/` 和格式自身的 `files/`，后者覆盖前者。文件名、目录名和文本内容会渲染变量，二进制文件保持原样。原生元数据替换默认生成的脚本或清单。EXE 目录中存在多个 `*.iss` 会报错。ZIP 和 direct 继续直接处理构建输出，不应用覆盖层。所有格式都会排除构建输出中的调试符号（`*.pdb`）；如确需包含，可通过覆盖层添加。

构建不会产出的文件放在覆盖层中，例如许可证声明，或部分插件在未安装运行库的机器上所需的 Microsoft Visual C++ 运行库 DLL。放在可执行文件旁的文件会随应用一起安装：

```text
.fastforge/packaging/windows/shared/files/
├── LICENSE.txt
├── msvcp140.dll
├── vcruntime140.dll
└── vcruntime140_1.dll
```

DLL 从 Visual Studio 可再发行组件中对应构建架构的 `Microsoft.VC*.CRT` 目录（`VC\Redist\MSVC\<version>\<arch>\`）复制，分发前请确认其许可条款。

公共元数据来自 `.fastforge/config.yaml` 的 `project:`，包括 `display_name`、`description`、`homepage`、`app_id` 和 `icon`。Windows 图标支持 PNG 或 ICO：EXE 的默认脚本把项目 PNG 转为 ICO，MSIX 生成对应尺寸的 PNG。`files/Assets/` 中提供的 MSIX 图标保持原样。

Rust CLI 仍读取 `windows/packaging/<format>/make_config.yaml`；MSIX 还合并 `pubspec.yaml` 的 `msix_config`，以前者为准。旧字段覆盖 `project:` 提供的生成默认值；原生文件优先于生成元数据和旧 EXE `script_template`。新项目只需 `project:` 和原生文件，参见 [`examples/hello_world`](../../../examples/hello_world/.fastforge/packaging/windows/)。

## EXE

### 生成 Windows 安装程序

在 Windows 构建机上安装 Inno Setup 6，然后在项目根目录执行：

```powershell
fastforge package --targets exe
```

EXE 是唯一被标记为安装包的 Windows 格式，默认产物名以 `-setup.exe` 结尾。原生 .NET 项目可通过 `build-args` 传入 `project`（见 [.NET Builder](../builders/dotnet.md)）；已预构建的目录也可通过 `--input-dir` 直接打包。

以名称为 `my_app`、版本为 `1.2.3+4` 的项目为例，将 `dist/1.2.3+4/my_app-1.2.3+4-windows-setup.exe` 复制到与目标架构相同的干净 Windows 系统。运行安装程序并启动已安装的应用，确认插件和运行时 DLL 齐全。如需通过 Microsoft Store 分发，参见 [MSIX](#msix)。

### 覆盖安装与旧文件清理

默认 EXE 安装程序在应用目录的 `.fastforge-*.sha256` 文件中记录相对路径和 SHA-256。各版本应保持应用 ID 和安装目录一致。安装程序用上次安装记录的摘要校验旧清单。新文件安装完成后，只删除新版已移除且内容与旧包一致的文件，并清理空的父目录。用户修改过的文件、清单外文件和重解析点均会保留。自定义 Inno Setup 脚本自行管理升级。

如果旧版本没有清单，打包时可将 `FASTFORGE_WINDOWS_PREVIOUS_DIRS` 设为这些版本的可信解压目录，Windows 下用分号分隔。每个目录应与对应版本安装到应用目录的文件结构一致。请勿指向正在使用的安装目录或用户数据目录。安装程序会内嵌历史清单，仅在没有上次安装记录的摘要时使用。

```powershell
$env:FASTFORGE_WINDOWS_PREVIOUS_DIRS = 'C:\releases\previous;C:\releases\older'
fastforge package --targets exe
```

### 自定义 Inno Setup 安装程序

Fastforge 依次从 `INNO_SETUP_PATH`、`C:\Program Files (x86)\Inno Setup 6`、`PATH` 中的 `iscc` 查找编译器。`INNO_SETUP_PATH` 也可放在 `.fastforge/config.yaml` 的 `env:` 中。编译时显式指定输出目录和文件名，因此原生脚本也使用配置的产物名。

最小 `exe/setup.iss` 示例：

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

`{app}` 等 Inno 常量和预处理语法保持原样。渲染后的脚本位于暂存目录旁，应用文件和编译资源请通过 `${PACKAGING_DIRECTORY}` 引用。`EXECUTABLE_NAME` 优先使用 `<APP_BINARY_NAME>.exe`，避免选到随包附带的辅助程序。没有原生脚本时，默认脚本使用项目元数据，并根据可执行文件的机器类型（找不到时回退到构建路径中的 `arm64` 段）判断 ARM64 或 x64。未设置 `setup_icon_file` 和 `project.icon` 时，若存在 `windows/runner/resources/app_icon.ico`，则用作安装程序图标；原生 .NET 项目应设置 `project.icon`。

旧 `make_config.yaml` 支持 `app_id`、`publisher_name`、`publisher_url`、`display_name`、`executable_name`、`install_dir_name`、`setup_icon_file`、`locales`、`create_desktop_icon`、`launch_at_startup`、`privileges_required`、`architectures_allowed`、`architectures_install_in_64bit_mode`、`script_template`（`windows/packaging/exe/` 中的文件名）以及代码签名相关字段（`certificate_path`、`certificate_password`、`timestamp_url`、`signtool_options`、`sign_command` / `sign-command`、`sign_exe`、`sign_app_executable`、`sign_installer`、`azure_trusted_signing`）；旧自定义脚本继续使用 Liquid 语法。

### 代码签名（Authenticode）

配置任一签名后端后（见[代码签名](#代码签名)），`fastforge package --targets exe` 会分别对暂存的应用主程序 `.exe`（在生成 Inno Setup 升级用 SHA-256 清单之前）以及最终生成的 `*-setup.exe` 安装包执行 SHA-256 + RFC3161 时间戳签名（本地 `.pfx` 默认使用 `http://timestamp.digicert.com`，Azure Trusted Signing 默认使用 `http://timestamp.acs.microsoft.com`）。可设置 `sign_exe: false` 关闭签名、`sign_app_executable: false` 仅签安装包，或设置 `timestamp_url: none`（`WINDOWS_TIMESTAMP_URL=none`）跳过时间戳。

## MSIX

需要 `PATH` 中的 Windows SDK `makeappx`，签名时还需要 `signtool`。Fastforge 统一使用原生 MSIX 打包流程。

将原生清单放在 `msix/AppxManifest.xml`；没有该文件时，构建输出或 `files/` 覆盖层中已有的 `AppxManifest.xml` 会被保留，不再生成清单。这个文件中的变量值会自动进行 XML 转义，XML 标记保持原样。使用 `${APP_ID}` 作为应用标识、`${PACKAGE_VERSION}` 作为四段版本、`${PACKAGE_ARCH}` 作为架构、`${EXECUTABLE_NAME}` 作为可执行文件名、`${MSIX_PUBLISHER}` 作为发布者。标识需符合 MSIX 命名规则，例如不含下划线的 `dev.example.demo`。

未提供的元数据依次从旧配置、`project:` 和默认值生成。默认标识为 `com.flutter.<去掉下划线的应用名>`，版本为 `a.b.c.0`，不使用构建号。未显式设置 `MSIX_PUBLISHER` / `publisher` 时，若在 Windows 上配置了 PFX 签名证书（`certificate_path` / `MSIX_CERTIFICATE_PATH` 或 `signtool_options` 中的 `/f`），会自动读取该证书的 `Subject` 作为发布者，否则回退为 `CN=Publisher`。图标依次取 `logo_path`、`project.icon`、Flutter runner 图标或占位图；已提供的图标优先于自动生成：清单引用的每个 `Assets\*.png`，若构建输出或覆盖层已提供则保留，若构建输出只带 `scale-` 限定的变体（如 `StoreLogo.scale-200.png`）则复制最高缩放的变体，否则按磁贴尺寸生成（`Wide310x150Logo`、`Square71x71Logo`、`Square310x310Logo`、`LockScreenLogo`，或文件名中的 `<宽>x<高>`）。

### 原生 .NET 项目

原生 .NET 项目使用项目文件旁的 `Package.appxmanifest` 提供标识：`Identity Name`、`Version`、`Publisher`、`DisplayName` 和 `PublisherDisplayName` 分别作为 `APP_ID`、`PACKAGE_VERSION`、`MSIX_PUBLISHER` 和 `APP_DISPLAY_NAME` 的默认值（旧 `make_config.yaml` 字段仍可覆盖；环境变量或 `env:` 中的 `MSIX_PUBLISHER` 优先于清单中的发布者）。没有原生 `msix/AppxManifest.xml` 时，直接打包项目清单：功能、扩展和依赖原样保留，`$targetnametoken$` 和 `$targetentrypoint$` 替换为可执行文件和 `Windows.FullTrustApplication`，`Identity` 元素写入解析后的名称、发布者、版本和 `ProcessorArchitecture`，只有 MSBuild 才会展开的 `x-generate` 资源语言替换为 `en-us`。原生清单会整体替换项目清单，并可以使用上述变量。依赖框架的 Windows App SDK 应用必须在清单中声明 `Microsoft.WindowsAppRuntime` 的 `<PackageDependency>`，或以 `WindowsAppSDKSelfContained=true` 发布。

```yaml
env:
  MSIX_PUBLISHER: CN=Example Company
  MSIX_CERTIFICATE_PATH: ${MSIX_CERTIFICATE_PATH}
  MSIX_CERTIFICATE_PASSWORD: ${MSIX_CERTIFICATE_PASSWORD}
```

这些变量也可直接通过进程环境传入。MSIX 同样支持统一的[代码签名](#代码签名)后端（`WINDOWS_CERTIFICATE_PATH`、`WINDOWS_CERTIFICATE_BASE64`、通过 `AZURE_TRUSTED_SIGNING_*` 配置的 Azure Trusted Signing，以及自定义 `sign-command` / `WINDOWS_SIGN_COMMAND`）。旧 `certificate_path`、`certificate_password`、`timestamp_url`、`sign_command`（`sign-command`）、`azure_trusted_signing` 和 `signtool_options` 继续支持。优先级为显式 packager 参数、环境变量、旧配置。`signtool_options` 会替换默认的 `sign /fd SHA256 /a /f <证书> /p <密码>` 参数。未提供签名配置时生成未签名包并输出警告；旧 `store: true` 或 `sign_msix: false` 会跳过签名。

`debug` 和 `install_certificate` 不会安装证书，启用时会输出警告；开发证书需单独安装。`trim_logo` 默认开启：生成图标前裁掉透明边缘，再等比缩放；设为 `false` 可保留留白。构建产物或覆盖文件提供的图片会保留。capability、文件关联、协议、执行别名和开机启动可直接写入清单；默认生成清单时仍支持对应旧字段。生成的清单读取 `display_name`、`publisher_display_name`、`identity_name`、`msix_version`、`architecture`、`languages`、`capabilities`、`file_extension`、`protocol_activation`、`execution_alias`（或 `add_execution_alias`）、`enable_at_startup` 和 `publisher`。`output_path`、`output_name` 和 `build_windows` 会被忽略，产物使用 Fastforge 的输出目录和产物名。

生成的 capability 使用 Windows 清单要求的命名空间，并统一把设备能力放在末尾，不受输入顺序影响。重复项会去重，包括自动添加的 `runFullTrust`。未知名称及需要子元素的设备（如 `usb`）须使用原生 `AppxManifest.xml`；此时会明确报错，而不会猜测成普通 capability。

## 代码签名

[EXE](#exe)（应用主程序 + Inno Setup `*-setup.exe` 安装包）与 [MSIX](#msix) 共用同一套 Windows Authenticode 签名后端，按以下优先级解析：

1. **自定义 `sign-command` 钩子**（`EXE_SIGN_COMMAND` / `MSIX_SIGN_COMMAND` / `WINDOWS_SIGN_COMMAND`，或 `make_config.yaml` 中的 `sign-command` / `sign_command`）
2. **原生 `signtool_options`**（`EXE_SIGNTOOL_OPTIONS` / `MSIX_SIGNTOOL_OPTIONS` / `WINDOWS_SIGNTOOL_OPTIONS`，或 `make_config.yaml` 中的 `signtool_options`）
3. **本地或 Base64 `.pfx` 证书**（`<格式>_CERTIFICATE_PATH` / `WINDOWS_CERTIFICATE_PATH`、`<格式>_CERTIFICATE_BASE64` / `WINDOWS_CERTIFICATE_BASE64` 及 `<格式>_CERTIFICATE_PASSWORD` / `WINDOWS_CERTIFICATE_PASSWORD`）
4. **Microsoft Azure Trusted Signing**（`AZURE_TRUSTED_SIGNING_*` 环境变量或 `make_config.yaml` 中的 `azure_trusted_signing`）

Fastforge 会先在 `PATH` 中查找 `signtool.exe`，未找到时自动探测本机安装的 Windows Kits 10 SDK（`bin/<最高版本>/<架构>/signtool.exe`）。

### 本地或 Base64 `.pfx` 证书

```powershell
$env:WINDOWS_CERTIFICATE_PATH = "C:\certs\release.pfx"
# 或在 CI 中直接传入 Base64 编码的 PFX（自动落盘到临时文件并在退出时覆零清理）：
# $env:WINDOWS_CERTIFICATE_BASE64 = $env:CERT_B64
$env:WINDOWS_CERTIFICATE_PASSWORD = "your-password"
$env:WINDOWS_TIMESTAMP_URL = "http://timestamp.digicert.com" # EXE 默认启用；MSIX 可选
fastforge package --targets exe,msix
```

### Azure Trusted Signing

Fastforge 会根据 `AZURE_TRUSTED_SIGNING_*` 自动生成临时 `metadata.json` 并调用 `signtool sign /fd SHA256 /tr <timestamp> /td SHA256 /dlib Azure.CodeSigning.Dlib.dll /dmdf <metadata.json> <file>`（未设置 `AZURE_TRUSTED_SIGNING_DLIB_PATH` 时，自动在 `PATH`、`%LOCALAPPDATA%\Microsoft\MicrosoftArtifactSigningClientTools` 以及 NuGet `microsoft.trusted.signing.client` 缓存中查找 `Azure.CodeSigning.Dlib.dll`）。标准 Azure Identity 环境变量（`AZURE_TENANT_ID`、`AZURE_CLIENT_ID`、`AZURE_CLIENT_SECRET` 或 OIDC/托管标识）会自动透传。

| 环境变量                                         | 必填 | 说明                                                                           |
| ------------------------------------------------ | :--: | ------------------------------------------------------------------------------ |
| `AZURE_TRUSTED_SIGNING_ENDPOINT`                 |  是  | 区域 Endpoint URL（如 `https://eus.codesigning.azure.net/`）                   |
| `AZURE_TRUSTED_SIGNING_ACCOUNT_NAME`             |  是  | Trusted Signing 账户名称（别名 `AZURE_TRUSTED_SIGNING_ACCOUNT`）               |
| `AZURE_TRUSTED_SIGNING_CERTIFICATE_PROFILE_NAME` |  是  | 证书配置文件名称（别名 `AZURE_TRUSTED_SIGNING_PROFILE_NAME`）                  |
| `AZURE_TRUSTED_SIGNING_DLIB_PATH`                |  否  | `Azure.CodeSigning.Dlib.dll` 显式路径                                          |
| `AZURE_TRUSTED_SIGNING_TIMESTAMP_URL`            |  否  | RFC3161 时间戳服务器 URL（默认：`http://timestamp.acs.microsoft.com`）         |
| `AZURE_TRUSTED_SIGNING_CORRELATION_ID`           |  否  | 写入 `metadata.json` 的可选 Correlation ID                                     |
| `AZURE_TRUSTED_SIGNING_EXCLUDE_CREDENTIALS`      |  否  | 写入 `metadata.json` 的逗号分隔排除凭证类型列表                                |

### 自定义 `sign-command` 钩子

如需对接 DigiCert KeyLocker（`smctl`）、SignPath、AWS KMS 或 JSign 等第三方云签名服务，可配置 `WINDOWS_SIGN_COMMAND`（或在 `make_config.yaml` 中配置 `sign-command:`）。`{file}` 会被替换为待签名文件路径（未加引号且路径含空格时自动补引号），同时也会在环境变量中注入 `FASTFORGE_SIGN_FILE`：

```powershell
# DigiCert KeyLocker 示例
$env:WINDOWS_SIGN_COMMAND = 'smctl sign --keypair-alias=prod --input "{file}"'
fastforge package --targets exe,msix
```

在 Windows 上可使用以下命令校验 EXE 或 MSIX 产物签名：

```powershell
signtool verify /pa dist\1.2.3+4\my_app-1.2.3+4-windows-setup.exe
```

## ZIP 和 direct

`zip` 把 runner 目录（不含调试符号 `*.pdb`）压缩为归档；`direct` 以同样方式把它复制到 `dist/<version>/` 下以产物名（不含扩展名）命名的目录。两者都不需要额外工具。

返回[打包器总览](README.md)。
