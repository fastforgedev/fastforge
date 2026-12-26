mod inventory;

use std::path::{Path, PathBuf};
use std::process::Command;

use fastforge_core::signing::windows::{
    DEFAULT_AUTHENTICODE_TIMESTAMP_URL, WindowsSignBackend, WindowsSigner, WindowsSigningLookup,
    resolve_windows_signing_backend,
};
use fastforge_core::{AppPackager, PackageConfig, PackageError, PackageResult, Platform};
use serde::Deserialize;

use super::common::{
    AzureTrustedSigningYaml, RawPackaging, absolute, architecture, find_executable,
};

/// Builds a Windows installer from a staged application using Inno Setup.
/// A raw `.fastforge/packaging/windows/exe/*.iss` file replaces the generated
/// script. Legacy make_config.yaml and Liquid script_template remain supported.
pub struct WindowsExePackager;

/// Dart's default Inno Setup script template (`inno_setup_script.dart`),
/// verbatim.
const DEFAULT_TEMPLATE: &str = r#"[Setup]
AppId={{APP_ID}}
AppVersion={{APP_VERSION}}
AppName={{DISPLAY_NAME}}
AppPublisher={{PUBLISHER_NAME}}
AppPublisherURL={{PUBLISHER_URL}}
AppSupportURL={{PUBLISHER_URL}}
AppUpdatesURL={{PUBLISHER_URL}}
DefaultDirName={{INSTALL_DIR_NAME}}
DisableProgramGroupPage=yes
OutputDir=.
OutputBaseFilename={{OUTPUT_BASE_FILENAME}}
Compression=lzma
SolidCompression=yes
SetupIconFile={{SETUP_ICON_FILE}}
WizardStyle=modern
PrivilegesRequired={{PRIVILEGES_REQUIRED}}
ArchitecturesAllowed={{ARCHITECTURES_ALLOWED}}
ArchitecturesInstallIn64BitMode={{ARCHITECTURES_INSTALL_IN_64BIT_MODE}}

[Languages]
{% for locale in LOCALES %}
{% if locale == 'en' %}Name: "english"; MessagesFile: "compiler:Default.isl"{% endif %}
{% if locale == 'hy' %}Name: "armenian"; MessagesFile: "compiler:Languages\Armenian.isl"{% endif %}
{% if locale == 'bg' %}Name: "bulgarian"; MessagesFile: "compiler:Languages\Bulgarian.isl"{% endif %}
{% if locale == 'ca' %}Name: "catalan"; MessagesFile: "compiler:Languages\Catalan.isl"{% endif %}
{% if locale == 'zh' %}Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"{% endif %}
{% if locale == 'co' %}Name: "corsican"; MessagesFile: "compiler:Languages\Corsican.isl"{% endif %}
{% if locale == 'cs' %}Name: "czech"; MessagesFile: "compiler:Languages\Czech.isl"{% endif %}
{% if locale == 'da' %}Name: "danish"; MessagesFile: "compiler:Languages\Danish.isl"{% endif %}
{% if locale == 'nl' %}Name: "dutch"; MessagesFile: "compiler:Languages\Dutch.isl"{% endif %}
{% if locale == 'fi' %}Name: "finnish"; MessagesFile: "compiler:Languages\Finnish.isl"{% endif %}
{% if locale == 'fr' %}Name: "french"; MessagesFile: "compiler:Languages\French.isl"{% endif %}
{% if locale == 'de' %}Name: "german"; MessagesFile: "compiler:Languages\German.isl"{% endif %}
{% if locale == 'he' %}Name: "hebrew"; MessagesFile: "compiler:Languages\Hebrew.isl"{% endif %}
{% if locale == 'is' %}Name: "icelandic"; MessagesFile: "compiler:Languages\Icelandic.isl"{% endif %}
{% if locale == 'it' %}Name: "italian"; MessagesFile: "compiler:Languages\Italian.isl"{% endif %}
{% if locale == 'ja' %}Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"{% endif %}
{% if locale == 'no' %}Name: "norwegian"; MessagesFile: "compiler:Languages\Norwegian.isl"{% endif %}
{% if locale == 'pl' %}Name: "polish"; MessagesFile: "compiler:Languages\Polish.isl"{% endif %}
{% if locale == 'pt' %}Name: "portuguese"; MessagesFile: "compiler:Languages\Portuguese.isl"{% endif %}
{% if locale == 'ru' %}Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"{% endif %}
{% if locale == 'sk' %}Name: "slovak"; MessagesFile: "compiler:Languages\Slovak.isl"{% endif %}
{% if locale == 'sl' %}Name: "slovenian"; MessagesFile: "compiler:Languages\Slovenian.isl"{% endif %}
{% if locale == 'es' %}Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"{% endif %}
{% if locale == 'tr' %}Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"{% endif %}
{% if locale == 'uk' %}Name: "ukrainian"; MessagesFile: "compiler:Languages\Ukrainian.isl"{% endif %}
{% endfor %}

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: {% if CREATE_DESKTOP_ICON != true %}unchecked{% else %}checkedonce{% endif %}
Name: "launchAtStartup"; Description: "{cm:AutoStartProgram,{{DISPLAY_NAME}}}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: {% if LAUNCH_AT_STARTUP != true %}unchecked{% else %}checkedonce{% endif %}
[Files]
Source: "{{SOURCE_DIR}}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
; NOTE: Don't use "Flags: ignoreversion" on any shared system files

[Icons]
Name: "{autoprograms}\{{DISPLAY_NAME}}"; Filename: "{app}\{{EXECUTABLE_NAME}}"
Name: "{autodesktop}\{{DISPLAY_NAME}}"; Filename: "{app}\{{EXECUTABLE_NAME}}"; Tasks: desktopicon
Name: "{userstartup}\{{DISPLAY_NAME}}"; Filename: "{app}\{{EXECUTABLE_NAME}}"; WorkingDir: "{app}"; Tasks: launchAtStartup
[Run]
Filename: "{app}\{{EXECUTABLE_NAME}}"; Description: "{cm:LaunchProgram,{{DISPLAY_NAME}}}"; Flags: {% if PRIVILEGES_REQUIRED == 'admin' %}runascurrentuser{% endif %} nowait postinstall skipifsilent
"#;

pub(crate) const INNO_SETUP_ENV_VAR: &str = "INNO_SETUP_PATH";
const DEFAULT_INNO_SETUP_PATH: &str = r"C:\Program Files (x86)\Inno Setup 6";

/// Maps locale codes to Inno Setup language files, mirroring Dart's
/// `_localeToLanguageFile`.
const LOCALE_LANGUAGE_FILES: &[(&str, &str)] = &[
    ("en", "Default.isl"),
    ("hy", "Armenian.isl"),
    ("bg", "Bulgarian.isl"),
    ("ca", "Catalan.isl"),
    ("zh", "ChineseSimplified.isl"),
    ("co", "Corsican.isl"),
    ("cs", "Czech.isl"),
    ("da", "Danish.isl"),
    ("nl", "Dutch.isl"),
    ("fi", "Finnish.isl"),
    ("fr", "French.isl"),
    ("de", "German.isl"),
    ("he", "Hebrew.isl"),
    ("is", "Icelandic.isl"),
    ("it", "Italian.isl"),
    ("ja", "Japanese.isl"),
    ("no", "Norwegian.isl"),
    ("pl", "Polish.isl"),
    ("pt", "Portuguese.isl"),
    ("ru", "Russian.isl"),
    ("sk", "Slovak.isl"),
    ("sl", "Slovenian.isl"),
    ("es", "Spanish.isl"),
    ("tr", "Turkish.isl"),
    ("uk", "Ukrainian.isl"),
];

/// Schema of `windows/packaging/exe/make_config.yaml`, mirroring Dart's
/// `MakeExeConfig.fromJson`.
#[derive(Debug, Default, Deserialize)]
pub struct ExeMakeConfig {
    pub script_template: Option<String>,
    #[serde(alias = "appId")]
    pub app_id: Option<String>,
    pub executable_name: Option<String>,
    pub display_name: Option<String>,
    #[serde(alias = "appPublisher")]
    pub publisher_name: Option<String>,
    #[serde(alias = "appPublisherUrl")]
    pub publisher_url: Option<String>,
    pub create_desktop_icon: Option<bool>,
    pub launch_at_startup: Option<bool>,
    pub install_dir_name: Option<String>,
    pub setup_icon_file: Option<String>,
    pub privileges_required: Option<String>,
    pub locales: Option<Vec<String>>,
    pub architectures_allowed: Option<String>,
    pub architectures_install_in_64bit_mode: Option<String>,
    /// Local `.pfx` certificate path for Authenticode signing.
    #[serde(alias = "certificate-path")]
    pub certificate_path: Option<String>,
    /// `.pfx` certificate password.
    #[serde(alias = "certificate-password")]
    pub certificate_password: Option<String>,
    /// RFC3161 timestamp server URL (defaults to `http://timestamp.digicert.com`;
    /// set to `""` or `"none"` to disable timestamping).
    #[serde(alias = "timestamp-url")]
    pub timestamp_url: Option<String>,
    /// Raw `signtool sign` options (overrides default PFX arguments).
    #[serde(alias = "signtool-options")]
    pub signtool_options: Option<String>,
    /// Custom external signing command template supporting `{file}`.
    #[serde(alias = "sign-command")]
    pub sign_command: Option<String>,
    /// Set to `false` to explicitly disable EXE Authenticode signing.
    #[serde(alias = "sign", alias = "sign-exe")]
    pub sign_exe: Option<bool>,
    /// Sign the staged main application `.exe` before building the installer
    /// (defaults to `true` when signing is configured).
    #[serde(alias = "sign-app-executable")]
    pub sign_app_executable: Option<bool>,
    /// Sign the final Inno Setup `*-setup.exe` installer (defaults to `true`
    /// when signing is configured).
    #[serde(alias = "sign-installer")]
    pub sign_installer: Option<bool>,
    /// Optional Microsoft Azure Trusted Signing configuration.
    #[serde(default, alias = "azure-trusted-signing")]
    pub azure_trusted_signing: Option<AzureTrustedSigningYaml>,
}

impl ExeMakeConfig {
    fn load() -> Result<Self, PackageError> {
        Self::load_from(Path::new("windows/packaging/exe/make_config.yaml"))
    }

    fn load_from(path: &Path) -> Result<Self, PackageError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = std::fs::read_to_string(path).map_err(|e| {
            PackageError::General(format!("Failed to read {}: {}", path.display(), e))
        })?;
        serde_yaml::from_str::<Option<Self>>(&content)
            .map(Option::unwrap_or_default)
            .map_err(|e| {
                PackageError::General(format!("Failed to parse {}: {}", path.display(), e))
            })
    }
}

/// Resolves the path to `ISCC.exe` using the same order as Dart's
/// `InnoSetupCompiler`:
/// 1. `INNO_SETUP_PATH` (a directory containing ISCC.exe)
/// 2. The default install path (`C:\Program Files (x86)\Inno Setup 6`)
/// 3. `iscc` found in `PATH`
pub(crate) fn resolve_iscc_path(inno_setup_path: Option<&str>) -> String {
    if let Some(dir) = inno_setup_path.filter(|p| !p.is_empty()) {
        let iscc = Path::new(dir).join("ISCC.exe");
        if iscc.is_file() {
            return iscc.display().to_string();
        }
    }
    let default_iscc = Path::new(DEFAULT_INNO_SETUP_PATH).join("ISCC.exe");
    if default_iscc.is_file() {
        return default_iscc.display().to_string();
    }
    "iscc".to_string()
}

/// The hint Dart prints when Inno Setup cannot be found.
fn inno_setup_missing_message() -> String {
    format!(
        "`Inno Setup 6` was not installed. Please install it (https://jrsoftware.org/isinfo.php), or set the `{}` environment variable to the installation path.",
        INNO_SETUP_ENV_VAR
    )
}

/// Filters locales to those whose `.isl` files exist at the resolved Inno
/// Setup location, mirroring Dart's `_getAvailableLocales`. When iscc is only
/// available via `PATH` the directory is unknown, so all locales are kept.
fn available_locales(locales: &[String], iscc_path: &str) -> Vec<String> {
    if locales.is_empty() {
        return vec!["en".to_string()];
    }
    if iscc_path == "iscc" {
        return locales.to_vec();
    }
    let inno_dir = Path::new(iscc_path).parent().unwrap_or(Path::new("."));
    let mut available = Vec::new();
    for locale in locales {
        let Some((code, isl)) = LOCALE_LANGUAGE_FILES
            .iter()
            .find(|(code, _)| code == locale)
        else {
            available.push(locale.clone());
            continue;
        };
        // Default.isl lives in the ISCC root directory, the others in
        // `Languages/`.
        if *code == "en" {
            if inno_dir.join(isl).exists() {
                available.push(locale.clone());
            }
            continue;
        }
        let lang_file = inno_dir.join("Languages").join(isl);
        if lang_file.exists() {
            available.push(locale.clone());
        } else {
            eprintln!(
                "[fastforge] Language file not found, skipping locale \"{}\": {}",
                locale,
                lang_file.display()
            );
        }
    }
    if available.is_empty() {
        vec!["en".to_string()]
    } else {
        available
    }
}

/// Variables passed to the Inno Setup script template, mirroring Dart's
/// `InnoSetupScript.createFile`. `None` values are left undefined (Dart
/// removes `null` entries), so they render empty and are falsy in `{% if %}`.
#[derive(Debug, Clone)]
struct IssVariables {
    app_id: String,
    app_name: String,
    app_version: String,
    executable_name: String,
    display_name: Option<String>,
    publisher_name: Option<String>,
    publisher_url: Option<String>,
    create_desktop_icon: Option<bool>,
    launch_at_startup: Option<bool>,
    install_dir_name: String,
    source_dir: String,
    output_base_filename: String,
    locales: Vec<String>,
    setup_icon_file: String,
    privileges_required: String,
    architectures_allowed: String,
    architectures_install_in_64bit_mode: String,
}

impl IssVariables {
    fn to_liquid_object(&self) -> liquid::Object {
        use liquid::model::Value;
        let mut object = liquid::Object::new();
        let mut set = |key: &'static str, value: Value| {
            object.insert(key.into(), value);
        };
        let s = |v: &str| Value::scalar(v.to_string());
        set("APP_ID", s(&self.app_id));
        set("APP_NAME", s(&self.app_name));
        set("APP_VERSION", s(&self.app_version));
        set("EXECUTABLE_NAME", s(&self.executable_name));
        if let Some(v) = &self.display_name {
            set("DISPLAY_NAME", s(v));
        }
        if let Some(v) = &self.publisher_name {
            set("PUBLISHER_NAME", s(v));
        }
        if let Some(v) = &self.publisher_url {
            set("PUBLISHER_URL", s(v));
        }
        if let Some(v) = self.create_desktop_icon {
            set("CREATE_DESKTOP_ICON", Value::scalar(v));
        }
        if let Some(v) = self.launch_at_startup {
            set("LAUNCH_AT_STARTUP", Value::scalar(v));
        }
        set("INSTALL_DIR_NAME", s(&self.install_dir_name));
        set("SOURCE_DIR", s(&self.source_dir));
        set("OUTPUT_BASE_FILENAME", s(&self.output_base_filename));
        set(
            "LOCALES",
            Value::Array(self.locales.iter().map(|l| s(l)).collect()),
        );
        set("SETUP_ICON_FILE", s(&self.setup_icon_file));
        set("PRIVILEGES_REQUIRED", s(&self.privileges_required));
        set("ARCHITECTURES_ALLOWED", s(&self.architectures_allowed));
        set(
            "ARCHITECTURES_INSTALL_IN_64BIT_MODE",
            s(&self.architectures_install_in_64bit_mode),
        );
        object
    }

    /// Renders a Liquid template (Dart's default or a custom one).
    fn render(&self, template: &str) -> Result<String, PackageError> {
        render_liquid(template, self.to_liquid_object())
    }
}

/// Renders a Liquid template leniently: like Dart's `liquid_engine`,
/// undefined variables render as empty (nil) instead of failing.
fn render_liquid(template: &str, variables: liquid::Object) -> Result<String, PackageError> {
    let parser = liquid::ParserBuilder::with_stdlib()
        .build()
        .map_err(|e| PackageError::General(format!("Failed to build Liquid parser: {}", e)))?;
    let template = parser
        .parse(template)
        .map_err(|e| PackageError::General(format!("Invalid Inno Setup script template: {}", e)))?;
    template
        .render(&LenientGlobals(variables))
        .map_err(|e| PackageError::General(format!("Failed to render Inno Setup script: {}", e)))
}

static NIL: liquid::model::Value = liquid::model::Value::Nil;

/// Liquid globals that resolve unknown top-level variables to `nil`.
#[derive(Debug)]
struct LenientGlobals(liquid::Object);

impl liquid::ValueView for LenientGlobals {
    fn as_debug(&self) -> &dyn std::fmt::Debug {
        self
    }
    fn render(&self) -> liquid::model::DisplayCow<'_> {
        self.0.render()
    }
    fn source(&self) -> liquid::model::DisplayCow<'_> {
        self.0.source()
    }
    fn type_name(&self) -> &'static str {
        self.0.type_name()
    }
    fn query_state(&self, state: liquid::model::State) -> bool {
        self.0.query_state(state)
    }
    fn to_kstr(&self) -> liquid::model::KStringCow<'_> {
        self.0.to_kstr()
    }
    fn to_value(&self) -> liquid::model::Value {
        self.0.to_value()
    }
    fn as_object(&self) -> Option<&dyn liquid::ObjectView> {
        Some(self)
    }
}

impl liquid::ObjectView for LenientGlobals {
    fn as_value(&self) -> &dyn liquid::ValueView {
        self
    }
    fn size(&self) -> i64 {
        liquid::ObjectView::size(&self.0)
    }
    fn keys<'k>(&'k self) -> Box<dyn Iterator<Item = liquid::model::KStringCow<'k>> + 'k> {
        liquid::ObjectView::keys(&self.0)
    }
    fn values<'k>(&'k self) -> Box<dyn Iterator<Item = &'k dyn liquid::ValueView> + 'k> {
        liquid::ObjectView::values(&self.0)
    }
    fn iter<'k>(
        &'k self,
    ) -> Box<dyn Iterator<Item = (liquid::model::KStringCow<'k>, &'k dyn liquid::ValueView)> + 'k>
    {
        liquid::ObjectView::iter(&self.0)
    }
    fn contains_key(&self, _index: &str) -> bool {
        true
    }
    fn get<'s>(&'s self, index: &str) -> Option<&'s dyn liquid::ValueView> {
        Some(liquid::ObjectView::get(&self.0, index).unwrap_or(&NIL))
    }
}

/// `<packagingDir>.iss` (Dart: `File('${packagingDirectory.path}.iss')`).
/// Appending avoids `with_extension`, which would cut the name at the last
/// dot of the version.
fn create_short_staging_dir() -> Result<tempfile::TempDir, PackageError> {
    tempfile::Builder::new()
        .prefix("ff-")
        .tempdir()
        .map_err(|e| PackageError::General(format!("Failed to create temp staging dir: {e}")))
}

fn iss_path_for(pkg_dir: &Path) -> PathBuf {
    let mut path = pkg_dir.as_os_str().to_owned();
    path.push(".iss");
    PathBuf::from(path)
}

/// Dart's `outputBaseFileName`: the output file name with every `.exe`
/// removed.
fn output_base_filename(output_file: &Path) -> String {
    output_file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .replace(".exe", "")
}

impl AppPackager for WindowsExePackager {
    fn name(&self) -> &str {
        "exe"
    }

    fn platform(&self) -> Platform {
        Platform::Windows
    }

    fn package_format(&self) -> &str {
        "exe"
    }

    #[cfg(not(target_os = "windows"))]
    fn is_supported_on_current_platform(&self) -> bool {
        false
    }

    fn package(&self, config: &PackageConfig) -> Result<PackageResult, PackageError> {
        let make_config = ExeMakeConfig::load()?;
        let output_file = config.output_file()?;
        if let Some(parent) = output_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Stage Inno Setup inputs in a short temporary directory so deep
        // resource trees (for example SwiftPM `.resources` bundles) do not
        // exceed the 260-character Windows MAX_PATH limit inside 32-bit
        // `ISCC.exe`.
        let staging_temp = create_short_staging_dir()?;
        let pkg_dir = staging_temp.path().join("s");
        std::fs::create_dir_all(&pkg_dir)?;
        let mut raw = RawPackaging::load(config, &pkg_dir)?;
        let iscc_path = resolve_iscc_path(
            raw.value(INNO_SETUP_ENV_VAR)
                .or_else(|| config.env_var(INNO_SETUP_ENV_VAR))
                .as_deref(),
        );
        let signing_backend = resolve_exe_signing_backend(&make_config, config, &raw)?;
        let signing_env = raw.signing_env(config);
        let signer = WindowsSigner::new();
        let sign_app_exe = make_config.sign_app_executable.unwrap_or(true);
        let sign_installer = make_config.sign_installer.unwrap_or(true);

        let content = prepare_script_with_signer(
            config,
            &make_config,
            &mut raw,
            &pkg_dir,
            &iscc_path,
            |staged_exe| {
                if sign_app_exe && let Some(ref backend) = signing_backend {
                    signer.sign(staged_exe, backend, &signing_env)?;
                }
                Ok(())
            },
        )?;
        let iss_path = iss_path_for(&pkg_dir);
        std::fs::write(&iss_path, format!("\u{FEFF}{}", content))?;

        let mut command = Command::new(&iscc_path);
        command
            .arg(format!(
                "/O{}",
                absolute(output_file.parent().unwrap_or(Path::new(".")))
            ))
            .arg(format!("/F{}", output_base_filename(&output_file)))
            .arg(&iss_path);
        raw.apply_env(&mut command, config);
        let out = command.output();
        let out = match out {
            Ok(out) => out,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(PackageError::MissingTool(inno_setup_missing_message()));
            }
            Err(e) => return Err(PackageError::MissingTool(format!("{}: {}", iscc_path, e))),
        };
        if !out.status.success() {
            return Err(PackageError::CommandFailed {
                command: iscc_path,
                stderr: format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                ),
            });
        }
        if sign_installer && let Some(ref backend) = signing_backend {
            signer.sign(&output_file, backend, &signing_env)?;
        }
        config.resolve_result(output_file)
    }
}

/// Resolves the active Authenticode signing backend for EXE packaging.
///
/// Defaults to SHA-256 + RFC3161 timestamping (`http://timestamp.digicert.com`)
/// when signing with a `.pfx` certificate unless `timestamp_url` /
/// `WINDOWS_TIMESTAMP_URL` overrides or disables it (`""` / `"none"`).
fn resolve_exe_signing_backend(
    make_config: &ExeMakeConfig,
    config: &PackageConfig,
    raw: &RawPackaging,
) -> Result<Option<WindowsSignBackend>, PackageError> {
    if make_config.sign_exe == Some(false) {
        return Ok(None);
    }
    let lookup = WindowsSigningLookup {
        explicit_certificate_path: None,
        explicit_certificate_password: None,
        config_certificate_path: make_config.certificate_path.clone(),
        config_certificate_password: make_config.certificate_password.clone(),
        config_signtool_options: make_config.signtool_options.clone(),
        config_sign_command: make_config.sign_command.clone(),
        config_timestamp_url: make_config.timestamp_url.clone(),
        config_azure: make_config
            .azure_trusted_signing
            .clone()
            .map(AzureTrustedSigningYaml::into_config),
        default_timestamp_url: Some(DEFAULT_AUTHENTICODE_TIMESTAMP_URL.to_string()),
        description: make_config
            .display_name
            .clone()
            .or_else(|| raw.value("APP_DISPLAY_NAME")),
        description_url: make_config
            .publisher_url
            .clone()
            .or_else(|| raw.value("APP_HOMEPAGE")),
    };
    resolve_windows_signing_backend("EXE", &lookup, |key| raw.lookup_env(config, key))
        .map_err(Into::into)
}

/// Resolve defaults once for both generated and raw scripts.
#[cfg(test)]
fn prepare_script(
    config: &PackageConfig,
    make_config: &ExeMakeConfig,
    raw: &mut RawPackaging,
    pkg_dir: &Path,
    iscc_path: &str,
) -> Result<String, PackageError> {
    prepare_script_with_signer(config, make_config, raw, pkg_dir, iscc_path, |_| Ok(()))
}

fn prepare_script_with_signer<F>(
    config: &PackageConfig,
    make_config: &ExeMakeConfig,
    raw: &mut RawPackaging,
    pkg_dir: &Path,
    iscc_path: &str,
    mut sign_staged_executable: F,
) -> Result<String, PackageError>
where
    F: FnMut(&Path) -> Result<(), PackageError>,
{
    let output_file = config.output_file()?;
    // Absolute setup icon path (mirrors Dart, which joins with cwd);
    // empty when not configured or blank.
    let configured_setup_icon = make_config
        .setup_icon_file
        .as_deref()
        .map(str::trim)
        .filter(|icon| !icon.is_empty());
    let setup_icon_file = configured_setup_icon
        .map(|icon| {
            std::env::current_dir()
                .map(|cwd| cwd.join(icon).display().to_string())
                .unwrap_or_else(|_| icon.to_string())
        })
        .unwrap_or_default();
    // Inno Setup only reports "cannot find the path" for a missing icon.
    if !setup_icon_file.is_empty() && !Path::new(&setup_icon_file).is_file() {
        return Err(PackageError::NotFound(format!(
            "setup_icon_file `{}` from windows/packaging/exe/make_config.yaml: no file at {} (paths are relative to the project root)",
            configured_setup_icon.unwrap_or_default(),
            setup_icon_file
        )));
    }

    let locales = available_locales(
        &make_config
            .locales
            .clone()
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| vec!["en".to_string()]),
        iscc_path,
    );

    let mut variables = IssVariables {
        // Dart requires `app_id`; fall back to the app name.
        app_id: make_config
            .app_id
            .clone()
            .or_else(|| raw.value("APP_ID"))
            .unwrap_or_else(|| config.app_name.clone()),
        app_name: config.app_name.clone(),
        app_version: config.app_version.clone(),
        executable_name: make_config
            .executable_name
            .clone()
            .unwrap_or_else(|| find_executable(&config.build_output_dir, &config.app_binary_name)),
        // Inno Setup requires AppName; fall back to the app name instead
        // of rendering it empty.
        display_name: Some(
            make_config
                .display_name
                .clone()
                .or_else(|| raw.value("APP_DISPLAY_NAME"))
                .unwrap_or_else(|| config.app_name.clone()),
        ),
        publisher_name: make_config.publisher_name.clone(),
        publisher_url: make_config
            .publisher_url
            .clone()
            .or_else(|| raw.value("APP_HOMEPAGE")),
        create_desktop_icon: make_config.create_desktop_icon,
        launch_at_startup: make_config.launch_at_startup,
        install_dir_name: make_config
            .install_dir_name
            .clone()
            .unwrap_or_else(|| format!("{{autopf64}}\\{}", config.app_name)),
        source_dir: pkg_dir
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default(),
        output_base_filename: output_base_filename(&output_file),
        locales,
        setup_icon_file,
        privileges_required: make_config
            .privileges_required
            .clone()
            .unwrap_or_else(|| "none".to_string()),
        architectures_allowed: make_config
            .architectures_allowed
            .clone()
            .unwrap_or_else(|| {
                if architecture(&config.build_output_dir) == "arm64" {
                    "arm64"
                } else {
                    "x64compatible"
                }
                .to_string()
            }),
        architectures_install_in_64bit_mode: make_config
            .architectures_install_in_64bit_mode
            .clone()
            .unwrap_or_else(|| {
                if architecture(&config.build_output_dir) == "arm64" {
                    "arm64"
                } else {
                    "x64compatible"
                }
                .to_string()
            }),
    };

    raw.variables
        .insert("APP_ID".into(), variables.app_id.clone());
    raw.variables.insert(
        "APP_DISPLAY_NAME".into(),
        variables.display_name.clone().unwrap_or_default(),
    );
    raw.variables
        .insert("EXECUTABLE_NAME".into(), variables.executable_name.clone());
    raw.variables
        .insert("INSTALL_DIR".into(), variables.install_dir_name.clone());
    raw.variables.insert(
        "OUTPUT_BASE_FILENAME".into(),
        variables.output_base_filename.clone(),
    );
    raw.stage(config, pkg_dir)?;
    // Sign the staged main executable BEFORE rendering custom scripts or
    // computing the upgrade SHA-256 inventory so the recorded digest matches
    // the signed binary installed on user machines.
    let staged_exe = pkg_dir.join(&variables.executable_name);
    if staged_exe.is_file() {
        sign_staged_executable(&staged_exe)?;
    }
    if let Some(template) = raw.template(&[".iss"])? {
        return raw.render(&template);
    }
    let template = match &make_config.script_template {
        Some(name) => std::fs::read_to_string(Path::new("windows/packaging/exe").join(name))?,
        None => DEFAULT_TEMPLATE.to_string(),
    };
    if variables.setup_icon_file.is_empty() {
        variables.setup_icon_file = prepare_setup_icon(raw.settings.icon.as_deref(), pkg_dir)?;
    }
    let mut script = variables.render(&template)?;
    if make_config.script_template.is_none() {
        let previous = raw
            .value(inventory::PREVIOUS_DIRS)
            .or_else(|| config.env_var(inventory::PREVIOUS_DIRS));
        inventory::add(&mut script, pkg_dir, &variables.app_id, previous.as_deref())?;
    }
    Ok(script)
}

fn prepare_setup_icon(icon: Option<&str>, root: &Path) -> Result<String, PackageError> {
    let Some(icon) = icon.map(str::trim).filter(|s| !s.is_empty()) else {
        let runner = Path::new("windows/runner/resources/app_icon.ico");
        return Ok(if runner.is_file() {
            absolute(runner)
        } else {
            String::new()
        });
    };
    let path = Path::new(icon);
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ico"))
    {
        if !path.is_file() {
            return Err(PackageError::NotFound(format!("Icon not found: {icon}")));
        }
        return Ok(absolute(path));
    }
    let image = image::open(path).map_err(|e| {
        PackageError::General(format!("Windows icon must be a PNG or ICO ({icon}): {e}"))
    })?;
    let resized = image.resize(256, 256, image::imageops::FilterType::Lanczos3);
    let mut canvas = image::RgbaImage::new(256, 256);
    image::imageops::overlay(
        &mut canvas,
        &resized.to_rgba8(),
        i64::from((256 - resized.width()) / 2),
        i64::from((256 - resized.height()) / 2),
    );
    // Keep compiler resources outside the installed application directory.
    let output = setup_icon_path_for(root);
    canvas
        .save_with_format(&output, image::ImageFormat::Ico)
        .map_err(|e| PackageError::General(format!("Failed to write setup icon: {e}")))?;
    Ok(absolute(&output))
}

fn setup_icon_path_for(root: &Path) -> PathBuf {
    let mut path = root.as_os_str().to_owned();
    path.push(".ico");
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::super::common::tests::{config, write};
    use super::*;
    use fastforge_core::ProjectSettings;

    #[test]
    fn raw_script_wins_over_legacy_template_and_stages_resolved_variables() {
        let tmp = tempfile::tempdir().unwrap();
        let config = config(tmp.path(), "exe");
        write(&config.build_output_dir.join("runner.exe"), "runner");
        write(&config.build_output_dir.join("aaa_helper.exe"), "helper");
        let dir = tmp.path().join("packaging/exe");
        write(
            &dir.join("setup.iss"),
            "AppId=${APP_ID}\nAppName=${APP_DISPLAY_NAME}\nSource: \"${PACKAGING_DIRECTORY}\\*\"; DestDir: \"{app}\"\nExe=${EXECUTABLE_NAME}\n$${APP_NAME} ${UNKNOWN}",
        );
        write(&dir.join("files/${APP_ID}.txt"), "${EXECUTABLE_NAME}");
        let root = tmp.path().join("stage");
        let mut raw = RawPackaging::new(
            dir,
            ProjectSettings {
                app_id: Some("dev.example.demo".into()),
                display_name: Some("Demo App".into()),
                ..Default::default()
            },
            &config,
            &root,
        )
        .unwrap();
        let mc = ExeMakeConfig {
            script_template: Some("does-not-exist.iss".into()),
            ..Default::default()
        };
        let script = prepare_script(&config, &mc, &mut raw, &root, "iscc").unwrap();
        assert!(script.contains("AppId=dev.example.demo\nAppName=Demo App"));
        assert!(script.contains("Exe=runner.exe"));
        assert!(script.contains("DestDir: \"{app}\""));
        assert!(script.contains("${APP_NAME} ${UNKNOWN}"));
        assert_eq!(
            std::fs::read_to_string(root.join("dev.example.demo.txt")).unwrap(),
            "runner.exe"
        );
    }

    #[test]
    fn missing_setup_icon_file_is_reported_before_inno_setup_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let config = config(tmp.path(), "exe");
        write(&config.build_output_dir.join("runner.exe"), "runner");
        let root = tmp.path().join("stage");
        let mut raw = RawPackaging::new(
            tmp.path().join("exe"),
            ProjectSettings::default(),
            &config,
            &root,
        )
        .unwrap();
        let missing = tmp.path().join("assets/logo.ico");
        let mc = ExeMakeConfig {
            setup_icon_file: Some(missing.display().to_string()),
            ..Default::default()
        };
        let error = prepare_script(&config, &mc, &mut raw, &root, "iscc")
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("setup_icon_file") && error.contains("logo.ico"),
            "{error}"
        );

        write(&missing, "ico");
        let script = prepare_script(&config, &mc, &mut raw, &root, "iscc").unwrap();
        assert!(script.contains("logo.ico"));
    }

    #[test]
    fn generated_script_uses_project_metadata_arm64_and_converts_icon() {
        let tmp = tempfile::tempdir().unwrap();
        let config = config(tmp.path(), "exe");
        write(&config.build_output_dir.join("runner.exe"), "runner");
        let icon = tmp.path().join("logo.png");
        image::RgbaImage::new(300, 100).save(&icon).unwrap();
        let root = tmp.path().join("stage");
        let mut raw = RawPackaging::new(
            tmp.path().join("exe"),
            ProjectSettings {
                display_name: Some("Demo App".into()),
                app_id: Some("dev.example.demo".into()),
                homepage: Some("https://example.com".into()),
                icon: Some(icon.display().to_string()),
                ..Default::default()
            },
            &config,
            &root,
        )
        .unwrap();
        let script =
            prepare_script(&config, &ExeMakeConfig::default(), &mut raw, &root, "iscc").unwrap();
        assert!(script.contains("AppName=Demo App\n"));
        assert!(script.contains("AppId=dev.example.demo\n"));
        assert!(script.contains("AppPublisherURL=https://example.com\n"));
        assert!(script.contains("ArchitecturesAllowed=arm64\n"));
        assert!(script.contains("ArchitecturesInstallIn64BitMode=arm64\n"));
        let ico = image::open(setup_icon_path_for(&root)).unwrap();
        assert_eq!((ico.width(), ico.height()), (256, 256));
    }

    fn test_variables() -> IssVariables {
        IssVariables {
            app_id: "6BCF1E88-6912-4D77-8FE8-B10A2A1B5A0E".into(),
            app_name: "hola_amigos".into(),
            app_version: "1.2.3+4".into(),
            executable_name: "hola_amigos.exe".into(),
            display_name: Some("Hola Amigos".into()),
            publisher_name: Some("ACME".into()),
            publisher_url: Some("https://example.com".into()),
            create_desktop_icon: Some(true),
            launch_at_startup: None,
            install_dir_name: "{autopf64}\\hola_amigos".into(),
            source_dir: "hola_amigos-1.2.3+4-windows-setup_exe".into(),
            output_base_filename: "hola_amigos-1.2.3+4-windows-setup".into(),
            locales: vec!["en".into(), "zh".into()],
            setup_icon_file: "C:\\proj\\icon.ico".into(),
            privileges_required: "admin".into(),
            architectures_allowed: "x64compatible".into(),
            architectures_install_in_64bit_mode: "x64compatible".into(),
        }
    }

    #[test]
    fn default_script_contains_all_sections() {
        let iss = test_variables().render(DEFAULT_TEMPLATE).unwrap();
        assert!(iss.starts_with("[Setup]\nAppId=6BCF1E88-6912-4D77-8FE8-B10A2A1B5A0E\n"));
        assert!(iss.contains("AppVersion=1.2.3+4"));
        assert!(iss.contains("AppName=Hola Amigos"));
        assert!(iss.contains("AppPublisher=ACME"));
        assert!(iss.contains("AppPublisherURL=https://example.com"));
        assert!(iss.contains("DefaultDirName={autopf64}\\hola_amigos"));
        assert!(iss.contains("OutputBaseFilename=hola_amigos-1.2.3+4-windows-setup\n"));
        assert!(iss.contains("SetupIconFile=C:\\proj\\icon.ico"));
        assert!(iss.contains("PrivilegesRequired=admin"));
        assert!(iss.contains("ArchitecturesAllowed=x64compatible"));
        assert!(iss.contains("Name: \"english\"; MessagesFile: \"compiler:Default.isl\""));
        assert!(iss.contains(
            "Name: \"chinesesimplified\"; MessagesFile: \"compiler:Languages\\ChineseSimplified.isl\""
        ));
        assert!(!iss.contains("armenian"));
        // CREATE_DESKTOP_ICON = true, LAUNCH_AT_STARTUP undefined.
        assert!(iss.contains(
            "Name: \"desktopicon\"; Description: \"{cm:CreateDesktopIcon}\"; GroupDescription: \"{cm:AdditionalIcons}\"; Flags: checkedonce\n"
        ));
        assert!(iss.contains(
            "Name: \"launchAtStartup\"; Description: \"{cm:AutoStartProgram,Hola Amigos}\"; GroupDescription: \"{cm:AdditionalIcons}\"; Flags: unchecked\n"
        ));
        assert!(
            iss.contains(
                "Source: \"hola_amigos-1.2.3+4-windows-setup_exe\\*\"; DestDir: \"{app}\""
            )
        );
        assert!(iss.contains(
            "Name: \"{autoprograms}\\Hola Amigos\"; Filename: \"{app}\\hola_amigos.exe\""
        ));
        assert!(iss.ends_with(
            "Filename: \"{app}\\hola_amigos.exe\"; Description: \"{cm:LaunchProgram,Hola Amigos}\"; Flags: runascurrentuser nowait postinstall skipifsilent\n"
        ));
    }

    #[test]
    fn default_script_languages_block_matches_liquid_whitespace() {
        // Liquid keeps the newline after every `{% if %}` line, exactly like
        // Dart's liquid_engine, so each locale produces a block of blank
        // lines around its `Name:` entry.
        let mut vars = test_variables();
        vars.locales = vec!["en".into()];
        let iss = vars.render(DEFAULT_TEMPLATE).unwrap();
        let start = iss.find("[Languages]\n").unwrap() + "[Languages]\n".len();
        let end = iss.find("[Tasks]").unwrap();
        let block = &iss[start..end];
        // "{% for %}\n" + the matching line + 24 empty `{% if %}` lines, then
        // "{% endfor %}\n" and the blank line before `[Tasks]`.
        let expected = format!(
            "\n{}{}\n\n",
            "Name: \"english\"; MessagesFile: \"compiler:Default.isl\"\n",
            "\n".repeat(24)
        );
        assert_eq!(block, expected);
    }

    #[test]
    fn non_admin_run_flags() {
        let mut vars = test_variables();
        vars.privileges_required = "none".into();
        let iss = vars.render(DEFAULT_TEMPLATE).unwrap();
        assert!(iss.contains("Flags:  nowait postinstall skipifsilent"));
        assert!(!iss.contains("runascurrentuser"));
    }

    #[test]
    fn custom_template_supports_liquid_logic_and_whitespace() {
        let iss = test_variables()
            .render(
                "[Setup]\nAppId={{ APP_ID }}\nAppName={{DISPLAY_NAME}}\nApp={{ APP_NAME }}\n{% for locale in LOCALES %}L={{ locale }};{% endfor %}\n{% if CREATE_DESKTOP_ICON %}desktop{% endif %}{% if LAUNCH_AT_STARTUP %}startup{% else %}nostartup{% endif %}\nSource: \"{{SOURCE_DIR}}\\*\"\nUnknown=[{{ NOT_A_VARIABLE }}]{% if NOT_A_VARIABLE %}x{% endif %}",
            )
            .unwrap();
        assert_eq!(
            iss,
            "[Setup]\nAppId=6BCF1E88-6912-4D77-8FE8-B10A2A1B5A0E\nAppName=Hola Amigos\nApp=hola_amigos\nL=en;L=zh;\ndesktopnostartup\nSource: \"hola_amigos-1.2.3+4-windows-setup_exe\\*\"\nUnknown=[]"
        );
    }

    #[test]
    fn undefined_optional_variables_render_empty() {
        let mut vars = test_variables();
        vars.publisher_name = None;
        vars.publisher_url = None;
        let iss = vars
            .render("P={{PUBLISHER_NAME}}|U={{ PUBLISHER_URL }}|{% if PUBLISHER_URL %}set{% else %}unset{% endif %}")
            .unwrap();
        assert_eq!(iss, "P=|U=|unset");
    }

    #[test]
    fn iss_path_and_output_base_filename() {
        let pkg_dir = Path::new("dist/1.2.3+4/hola-1.2.3+4-windows-setup_exe");
        assert_eq!(
            iss_path_for(pkg_dir),
            PathBuf::from("dist/1.2.3+4/hola-1.2.3+4-windows-setup_exe.iss")
        );
        assert_eq!(
            output_base_filename(Path::new("dist/1.2.3+4/hola-1.2.3+4-windows-setup.exe")),
            "hola-1.2.3+4-windows-setup"
        );
        assert_eq!(
            output_base_filename(Path::new("my.exe.tool.exe")),
            "my.tool"
        );
    }

    #[test]
    fn iscc_resolution_prefers_inno_setup_path() {
        let tmp = tempfile::tempdir().unwrap();
        // Without ISCC.exe in the directory the variable is ignored.
        let resolved = resolve_iscc_path(Some(&tmp.path().display().to_string()));
        assert!(resolved == "iscc" || resolved.contains("Inno Setup 6"));
        std::fs::write(tmp.path().join("ISCC.exe"), b"").unwrap();
        assert_eq!(
            resolve_iscc_path(Some(&tmp.path().display().to_string())),
            tmp.path().join("ISCC.exe").display().to_string()
        );
    }

    #[test]
    fn inno_setup_path_is_read_from_config_environment() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("ISCC.exe"), b"").unwrap();
        let mut environment = std::collections::HashMap::new();
        environment.insert(
            INNO_SETUP_ENV_VAR.to_string(),
            tmp.path().display().to_string(),
        );
        let config = PackageConfig {
            app_name: "demo".into(),
            app_binary_name: "demo".into(),
            app_version: "1.0.0".into(),
            build_mode: "release".into(),
            platform: Platform::Windows,
            flavor: None,
            channel: None,
            artifact_name: None,
            package_format: "exe".into(),
            is_installer: true,
            build_output_dir: PathBuf::new(),
            build_output_files: vec![],
            output_dir: PathBuf::new(),
            packaging_root: None,
            environment,
        };
        assert_eq!(
            resolve_iscc_path(config.env_var(INNO_SETUP_ENV_VAR).as_deref()),
            tmp.path().join("ISCC.exe").display().to_string()
        );
    }

    #[test]
    fn locales_filtering() {
        assert_eq!(available_locales(&[], "iscc"), vec!["en".to_string()]);
        // With PATH-resolved iscc all locales are kept
        assert_eq!(
            available_locales(&["en".to_string(), "zh".to_string()], "iscc"),
            vec!["en".to_string(), "zh".to_string()]
        );
        let tmp = tempfile::tempdir().unwrap();
        let iscc = tmp.path().join("ISCC.exe");
        std::fs::write(tmp.path().join("Default.isl"), b"").unwrap();
        std::fs::create_dir_all(tmp.path().join("Languages")).unwrap();
        std::fs::write(tmp.path().join("Languages/German.isl"), b"").unwrap();
        assert_eq!(
            available_locales(
                &["en".into(), "de".into(), "ja".into(), "xx".into()],
                &iscc.display().to_string()
            ),
            vec!["en".to_string(), "de".to_string(), "xx".to_string()]
        );
    }

    #[test]
    fn make_config_loads_empty_and_comment_only_yaml() {
        let tmp = tempfile::tempdir().unwrap();

        // Missing file returns defaults.
        let missing = ExeMakeConfig::load_from(&tmp.path().join("missing.yaml")).unwrap();
        assert!(missing.app_id.is_none());
        assert!(missing.setup_icon_file.is_none());

        // Empty, whitespace-only, and comment-only YAML files return defaults.
        for (name, content) in [
            ("empty.yaml", ""),
            ("whitespace.yaml", "   \n  \n"),
            ("comments.yaml", "# only comments\n# app_id: ignored\n"),
        ] {
            let path = tmp.path().join(name);
            std::fs::write(&path, content).unwrap();
            let loaded = ExeMakeConfig::load_from(&path).unwrap();
            assert!(loaded.app_id.is_none(), "{name}");
            assert!(loaded.setup_icon_file.is_none(), "{name}");
        }

        // Valid YAML still deserializes fields.
        let valid = tmp.path().join("valid.yaml");
        std::fs::write(&valid, "app_id: dev.example.demo\nsetup_icon_file: \"\"\n").unwrap();
        let loaded = ExeMakeConfig::load_from(&valid).unwrap();
        assert_eq!(loaded.app_id.as_deref(), Some("dev.example.demo"));
        assert_eq!(loaded.setup_icon_file.as_deref(), Some(""));

        // Malformed YAML still returns a parse error.
        let invalid = tmp.path().join("invalid.yaml");
        std::fs::write(&invalid, "app_id: [unclosed\n").unwrap();
        assert!(
            ExeMakeConfig::load_from(&invalid)
                .unwrap_err()
                .to_string()
                .contains("Failed to parse")
        );
    }

    #[test]
    fn blank_setup_icon_file_is_treated_like_none() {
        let tmp = tempfile::tempdir().unwrap();
        let config = config(tmp.path(), "exe");
        write(&config.build_output_dir.join("runner.exe"), "runner");

        let render_with = |setup_icon_file: Option<String>, settings: ProjectSettings| {
            let root = tmp.path().join("stage");
            if root.exists() {
                std::fs::remove_dir_all(&root).unwrap();
            }
            let mut raw =
                RawPackaging::new(tmp.path().join("exe"), settings, &config, &root).unwrap();
            let mc = ExeMakeConfig {
                setup_icon_file,
                ..Default::default()
            };
            prepare_script(&config, &mc, &mut raw, &root, "iscc").unwrap()
        };

        let baseline = render_with(None, ProjectSettings::default());
        assert_eq!(
            render_with(Some(String::new()), ProjectSettings::default()),
            baseline
        );
        assert_eq!(
            render_with(Some("   \t ".into()), ProjectSettings::default()),
            baseline
        );

        // Blank setup_icon_file also allows fallback to ProjectSettings::icon.
        let ico = tmp.path().join("app.ico");
        write(&ico, "ico");
        let settings = ProjectSettings {
            icon: Some(ico.display().to_string()),
            ..Default::default()
        };
        let with_empty = render_with(Some(String::new()), settings);
        assert!(with_empty.contains("app.ico"), "{with_empty}");
    }

    #[test]
    fn exe_make_config_parses_signing_options_and_resolves_backends() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = config(tmp.path(), "exe");
        let root = tmp.path().join("stage");
        let raw = RawPackaging::new(
            tmp.path().join("packaging/exe"),
            ProjectSettings::default(),
            &cfg,
            &root,
        )
        .unwrap();

        let mc: ExeMakeConfig = serde_yaml::from_str(
            r#"
certificate_path: C:\certs\app.pfx
certificate_password: secret
sign-command: smctl sign --input "{file}"
sign_app_executable: true
sign_installer: true
"#,
        )
        .unwrap();
        assert_eq!(
            mc.sign_command.as_deref(),
            Some(r#"smctl sign --input "{file}""#)
        );
        assert!(matches!(
            resolve_exe_signing_backend(&mc, &cfg, &raw).unwrap(),
            Some(WindowsSignBackend::CustomCommand { .. })
        ));

        // sign_exe: false disables signing completely.
        let disabled = ExeMakeConfig {
            sign_exe: Some(false),
            sign_command: Some("smctl sign {file}".into()),
            ..Default::default()
        };
        assert!(
            resolve_exe_signing_backend(&disabled, &cfg, &raw)
                .unwrap()
                .is_none()
        );

        // PFX defaults to RFC3161 timestamping for EXE.
        let pfx_only = ExeMakeConfig {
            certificate_path: Some("app.pfx".into()),
            certificate_password: Some("pw".into()),
            ..Default::default()
        };
        match resolve_exe_signing_backend(&pfx_only, &cfg, &raw).unwrap() {
            Some(WindowsSignBackend::Pfx(pfx)) => {
                assert_eq!(
                    pfx.timestamp_url.as_deref(),
                    Some(DEFAULT_AUTHENTICODE_TIMESTAMP_URL)
                );
            }
            other => panic!("expected Pfx backend, got {other:?}"),
        }

        // Azure Trusted Signing via environment variables.
        cfg.environment.insert(
            "AZURE_TRUSTED_SIGNING_ENDPOINT".into(),
            "https://eus.codesigning.azure.net/".into(),
        );
        cfg.environment.insert(
            "AZURE_TRUSTED_SIGNING_ACCOUNT_NAME".into(),
            "acme-acct".into(),
        );
        cfg.environment.insert(
            "AZURE_TRUSTED_SIGNING_CERTIFICATE_PROFILE_NAME".into(),
            "acme-prof".into(),
        );
        assert!(matches!(
            resolve_exe_signing_backend(&ExeMakeConfig::default(), &cfg, &raw).unwrap(),
            Some(WindowsSignBackend::AzureTrustedSigning(_))
        ));
    }

    #[test]
    fn staged_main_executable_is_signed_before_upgrade_inventory_hashing() {
        use sha2::{Digest, Sha256};

        let tmp = tempfile::tempdir().unwrap();
        let cfg = config(tmp.path(), "exe");
        write(&cfg.build_output_dir.join("runner.exe"), b"unsigned-binary");
        let root = tmp.path().join("stage");
        let mut raw = RawPackaging::new(
            tmp.path().join("exe"),
            ProjectSettings::default(),
            &cfg,
            &root,
        )
        .unwrap();

        let mut signed_targets = Vec::new();
        prepare_script_with_signer(
            &cfg,
            &ExeMakeConfig::default(),
            &mut raw,
            &root,
            "iscc",
            |exe_path| {
                signed_targets.push(exe_path.to_path_buf());
                // Simulate Authenticode appending a signature to the staged binary.
                std::fs::write(exe_path, b"signed-binary-with-authenticode")?;
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(signed_targets, vec![root.join("runner.exe")]);

        // Verify the generated `.fastforge-*.sha256` inventory hashed the SIGNED binary.
        let expected_hash = format!("{:x}", Sha256::digest(b"signed-binary-with-authenticode"));
        let inv_file = std::fs::read_dir(&root)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(".fastforge-") && n.ends_with(".sha256"))
            })
            .expect("upgrade inventory file must be generated");
        let inv_content = std::fs::read_to_string(&inv_file).unwrap();
        assert!(
            inv_content.contains(&expected_hash),
            "inventory must record the post-sign SHA-256 ({expected_hash}), got:\n{inv_content}"
        );
    }
}
