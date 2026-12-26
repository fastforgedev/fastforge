use std::path::{Path, PathBuf};
use std::process::Command;

use fastforge_core::{AppPackager, PackageConfig, PackageError, PackageResult, Platform};
use serde::Deserialize;

use super::common::{
    RawPackaging, WindowsSigningYaml, absolute, architecture, create_short_staging_dir,
    find_executable, resolve_ico_icon, sign_windows_artifact, windows_numeric_version,
};

pub(crate) const NSIS_PATH_ENV_VAR: &str = "NSIS_PATH";
const DEFAULT_NSIS_PATHS: &[&str] = &[r"C:\Program Files (x86)\NSIS", r"C:\Program Files\NSIS"];

/// Builds a Windows NSIS installer (`.exe`) using `makensis`.
///
/// Follows the Windows two-step staging + native template override model:
/// - Stages the build output (excluding `*.pdb`), `.fastforge/packaging/windows/shared/files/`,
///   and `.fastforge/packaging/windows/nsis/files/`.
/// - Uses a custom `.fastforge/packaging/windows/nsis/*.nsi` when present (rendered with
///   packaging variables), otherwise generates a Unicode MUI2 `.nsi` script with version info,
///   Start Menu / optional Desktop shortcuts, silent install/uninstall (`/S`), and Windows
///   Add/Remove Programs registration.
/// - Optionally signs the produced NSIS `.exe` with Authenticode.
pub struct WindowsNsisPackager;

/// Optional configuration schema for `windows/packaging/nsis/make_config.yaml`.
#[derive(Debug, Default, Deserialize)]
pub struct NsisMakeConfig {
    pub display_name: Option<String>,
    #[serde(alias = "appId")]
    pub app_id: Option<String>,
    #[serde(alias = "publisher", alias = "appPublisher")]
    pub publisher_name: Option<String>,
    #[serde(alias = "appPublisherUrl")]
    pub publisher_url: Option<String>,
    pub executable_name: Option<String>,
    pub install_dir_name: Option<String>,
    pub icon_file: Option<String>,
    pub create_desktop_icon: Option<bool>,
    /// `"admin"` (default, installs under `$PROGRAMFILES64`) or `"lowest"` / `"user"` (`$LOCALAPPDATA`).
    pub privileges_required: Option<String>,
    /// `"lzma"` (default), `"zlib"`, or `"bzip2"`.
    pub compression: Option<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default, alias = "makensis-args")]
    pub makensis_args: Vec<String>,
    #[serde(flatten)]
    pub signing: WindowsSigningYaml,
}

impl NsisMakeConfig {
    fn load(config: &PackageConfig) -> Result<Self, PackageError> {
        let path = config.make_config_path("nsis");
        Self::load_from(&path)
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

/// Resolves `makensis` from `NSIS_PATH` (directory or executable), standard
/// Windows install locations, then `makensis` on `PATH`.
pub(crate) fn resolve_makensis_path(nsis_path: Option<&str>) -> String {
    if let Some(raw) = nsis_path.map(str::trim).filter(|p| !p.is_empty()) {
        let candidate = Path::new(raw);
        if candidate.is_file() {
            return candidate.display().to_string();
        }
        for name in ["makensis.exe", "makensis"] {
            let joined = candidate.join(name);
            if joined.is_file() {
                return joined.display().to_string();
            }
        }
    }
    for dir in DEFAULT_NSIS_PATHS {
        let exe = Path::new(dir).join("makensis.exe");
        if exe.is_file() {
            return exe.display().to_string();
        }
    }
    "makensis".to_string()
}

fn makensis_missing_message() -> String {
    format!(
        "`makensis` (NSIS 3+) was not found. Install NSIS (https://nsis.sourceforge.io/), or set `{}` to the installation directory.",
        NSIS_PATH_ENV_VAR
    )
}

#[derive(Debug, Clone)]
struct NsisMetadata {
    display_name: String,
    app_id: String,
    publisher_name: String,
    publisher_url: Option<String>,
    version: String,
    vi_version: String,
    executable_name: String,
    install_dir_name: String,
    icon_file: Option<PathBuf>,
    create_desktop_icon: bool,
    per_user: bool,
    arch: String,
    compression: String,
    languages: Vec<String>,
    source_dir: String,
    output_file: String,
}

impl NsisMetadata {
    fn resolve(
        config: &PackageConfig,
        output_file: &Path,
        make_config: &NsisMakeConfig,
        raw: &mut RawPackaging,
        stage_dir: &Path,
        temp_dir: &Path,
    ) -> Result<Self, PackageError> {
        let display_name = make_config
            .display_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| raw.value("APP_DISPLAY_NAME"))
            .unwrap_or_else(|| config.app_name.clone());

        let app_id = make_config
            .app_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| raw.value("APP_ID"))
            .unwrap_or_else(|| config.app_name.clone());

        let publisher_name = make_config
            .publisher_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| raw.value("APP_MAINTAINER"))
            .or_else(|| raw.value("PUBLISHER_NAME"))
            .unwrap_or_else(|| display_name.clone());

        let publisher_url = make_config
            .publisher_url
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| raw.value("APP_HOMEPAGE"));

        let version = config
            .app_version
            .split('+')
            .next()
            .unwrap_or(&config.app_version)
            .to_string();
        let vi_version = windows_numeric_version(&config.app_version);

        let executable_name = make_config
            .executable_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| find_executable(stage_dir, &config.app_binary_name));

        let install_dir_name = make_config
            .install_dir_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| display_name.clone());

        let per_user = make_config
            .privileges_required
            .as_deref()
            .map(str::trim)
            .is_some_and(|p| p.eq_ignore_ascii_case("lowest") || p.eq_ignore_ascii_case("user"));

        let compression = match make_config
            .compression
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("zlib") => "zlib",
            Some("bzip2") => "bzip2",
            _ => "lzma",
        }
        .to_string();

        let languages = if make_config.languages.is_empty() {
            vec!["English".to_string()]
        } else {
            make_config.languages.clone()
        };

        let icon_file = resolve_ico_icon(
            make_config.icon_file.as_deref(),
            raw.settings.icon.as_deref(),
            temp_dir,
        )?;
        let create_desktop_icon = make_config.create_desktop_icon.unwrap_or(false);
        let arch = architecture(&config.build_output_dir).to_string();
        let source_dir = absolute(stage_dir);
        let output_str = absolute(output_file);

        raw.variables
            .insert("EXECUTABLE_NAME".into(), executable_name.clone());
        raw.variables.insert("APP_ID".into(), app_id.clone());
        raw.variables
            .insert("PUBLISHER_NAME".into(), publisher_name.clone());
        if let Some(ref url) = publisher_url {
            raw.variables.insert("PUBLISHER_URL".into(), url.clone());
        }
        raw.variables
            .insert("INSTALL_DIR_NAME".into(), install_dir_name.clone());
        raw.variables
            .insert("NSIS_VI_VERSION".into(), vi_version.clone());
        if let Some(ref icon) = icon_file {
            raw.variables.insert("ICON_FILE".into(), absolute(icon));
        }

        Ok(Self {
            display_name,
            app_id,
            publisher_name,
            publisher_url,
            version,
            vi_version,
            executable_name,
            install_dir_name,
            icon_file,
            create_desktop_icon,
            per_user,
            arch,
            compression,
            languages,
            source_dir,
            output_file: output_str,
        })
    }

    fn render_default_nsi(&self) -> String {
        let name = nsis_escape(&self.display_name);
        let app_id = nsis_escape(&self.app_id);
        let publisher = nsis_escape(&self.publisher_name);
        let version = nsis_escape(&self.version);
        let exe = nsis_escape(&self.executable_name);
        let install_dir = nsis_escape(&self.install_dir_name);
        let source_dir = nsis_escape(&self.source_dir);
        let out_file = nsis_escape(&self.output_file);

        let (exec_level, reg_root, install_root, shell_context) = if self.per_user {
            ("user", "HKCU", "$LOCALAPPDATA", "current")
        } else if self.arch == "x86" {
            ("admin", "HKLM", "$PROGRAMFILES", "all")
        } else {
            ("admin", "HKLM", "$PROGRAMFILES64", "all")
        };

        let icon_lines = match &self.icon_file {
            Some(icon) => {
                let escaped = nsis_escape(&absolute(icon));
                format!("!define MUI_ICON \"{escaped}\"\n!define MUI_UNICON \"{escaped}\"\n")
            }
            None => String::new(),
        };

        let url_reg_line = match &self.publisher_url {
            Some(url) => format!(
                "  WriteRegStr {reg_root} \"${{UNINST_KEY}}\" \"URLInfoAbout\" \"{}\"\n",
                nsis_escape(url)
            ),
            None => String::new(),
        };

        let desktop_create = if self.create_desktop_icon {
            format!("  CreateShortCut \"$DESKTOP\\{name}.lnk\" \"$INSTDIR\\{exe}\"\n")
        } else {
            String::new()
        };
        let desktop_delete = if self.create_desktop_icon {
            format!("  Delete \"$DESKTOP\\{name}.lnk\"\n")
        } else {
            String::new()
        };

        let mut lang_lines = String::new();
        for lang in &self.languages {
            lang_lines.push_str(&format!(
                "!insertmacro MUI_LANGUAGE \"{}\"\n",
                nsis_escape(lang)
            ));
        }

        format!(
            concat!(
                "Unicode True\n",
                "SetCompressor /SOLID {compression}\n",
                "!include \"MUI2.nsh\"\n\n",
                "!define APP_NAME \"{name}\"\n",
                "!define APP_VERSION \"{version}\"\n",
                "!define PUBLISHER \"{publisher}\"\n",
                "!define UNINST_KEY \"Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{app_id}\"\n\n",
                "Name \"${{APP_NAME}}\"\n",
                "OutFile \"{out_file}\"\n",
                "InstallDir \"{install_root}\\{install_dir}\"\n",
                "InstallDirRegKey {reg_root} \"${{UNINST_KEY}}\" \"InstallLocation\"\n",
                "RequestExecutionLevel {exec_level}\n\n",
                "VIProductVersion \"{vi_version}\"\n",
                "VIAddVersionKey \"ProductName\" \"{name}\"\n",
                "VIAddVersionKey \"CompanyName\" \"{publisher}\"\n",
                "VIAddVersionKey \"FileDescription\" \"{name} Installer\"\n",
                "VIAddVersionKey \"FileVersion\" \"{version}\"\n",
                "VIAddVersionKey \"ProductVersion\" \"{version}\"\n\n",
                "{icon_lines}",
                "!define MUI_ABORTWARNING\n",
                "!define MUI_FINISHPAGE_RUN \"$INSTDIR\\{exe}\"\n",
                "!insertmacro MUI_PAGE_WELCOME\n",
                "!insertmacro MUI_PAGE_DIRECTORY\n",
                "!insertmacro MUI_PAGE_INSTFILES\n",
                "!insertmacro MUI_PAGE_FINISH\n\n",
                "!insertmacro MUI_UNPAGE_CONFIRM\n",
                "!insertmacro MUI_UNPAGE_INSTFILES\n\n",
                "{lang_lines}\n",
                "Section \"Install\"\n",
                "  SetShellVarContext {shell_context}\n",
                "  SetOutPath \"$INSTDIR\"\n",
                "  File /r \"{source_dir}\\*.*\"\n",
                "  WriteUninstaller \"$INSTDIR\\Uninstall.exe\"\n",
                "  CreateShortCut \"$SMPROGRAMS\\{name}.lnk\" \"$INSTDIR\\{exe}\"\n",
                "{desktop_create}",
                "  WriteRegStr {reg_root} \"${{UNINST_KEY}}\" \"DisplayName\" \"${{APP_NAME}}\"\n",
                "  WriteRegStr {reg_root} \"${{UNINST_KEY}}\" \"DisplayVersion\" \"${{APP_VERSION}}\"\n",
                "  WriteRegStr {reg_root} \"${{UNINST_KEY}}\" \"Publisher\" \"${{PUBLISHER}}\"\n",
                "  WriteRegStr {reg_root} \"${{UNINST_KEY}}\" \"InstallLocation\" \"$INSTDIR\"\n",
                "  WriteRegStr {reg_root} \"${{UNINST_KEY}}\" \"UninstallString\" '\"$INSTDIR\\Uninstall.exe\"'\n",
                "  WriteRegStr {reg_root} \"${{UNINST_KEY}}\" \"QuietUninstallString\" '\"$INSTDIR\\Uninstall.exe\" /S'\n",
                "{url_reg_line}",
                "SectionEnd\n\n",
                "Section \"Uninstall\"\n",
                "  SetShellVarContext {shell_context}\n",
                "  Delete \"$SMPROGRAMS\\{name}.lnk\"\n",
                "{desktop_delete}",
                "  RMDir /r \"$INSTDIR\"\n",
                "  DeleteRegKey {reg_root} \"${{UNINST_KEY}}\"\n",
                "SectionEnd\n"
            ),
            compression = self.compression,
            name = name,
            version = version,
            publisher = publisher,
            app_id = app_id,
            out_file = out_file,
            install_root = install_root,
            install_dir = install_dir,
            reg_root = reg_root,
            exec_level = exec_level,
            vi_version = self.vi_version,
            icon_lines = icon_lines,
            exe = exe,
            lang_lines = lang_lines,
            shell_context = shell_context,
            source_dir = source_dir,
            desktop_create = desktop_create,
            url_reg_line = url_reg_line,
            desktop_delete = desktop_delete,
        )
    }
}

/// Escapes NSIS double-quoted string characters (`$` -> `$$`, `"` -> `$\"`).
fn nsis_escape(value: &str) -> String {
    value.replace('$', "$$").replace('"', "$\\\"")
}

impl AppPackager for WindowsNsisPackager {
    fn name(&self) -> &str {
        "nsis"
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
        let make_config = NsisMakeConfig::load(config)?;

        // NSIS compiles to a Windows `.exe` installer.
        let mut effective = config.clone();
        effective.package_format = "exe".to_string();
        effective.is_installer = true;

        let output_file = effective.output_file()?;
        if let Some(parent) = output_file.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let staging_temp = create_short_staging_dir()?;
        let stage_dir = staging_temp.path().join("s");
        std::fs::create_dir_all(&stage_dir)?;

        let mut raw = RawPackaging::load_format(&effective, "nsis", &stage_dir)?;
        raw.stage(&effective, &stage_dir)?;

        let meta = NsisMetadata::resolve(
            &effective,
            &output_file,
            &make_config,
            &mut raw,
            &stage_dir,
            staging_temp.path(),
        )?;
        let nsi_content = match raw.template(&[".nsi"])? {
            Some(custom_path) => raw.render(&custom_path)?,
            None => meta.render_default_nsi(),
        };

        let nsi_path = staging_temp.path().join("installer.nsi");
        std::fs::write(&nsi_path, nsi_content)?;

        let makensis_path = resolve_makensis_path(
            raw.lookup_env(&effective, NSIS_PATH_ENV_VAR)
                .or_else(|| raw.lookup_env(&effective, "MAKENSIS_PATH"))
                .as_deref(),
        );

        let mut cmd = Command::new(&makensis_path);
        cmd.args(["-NOCD", "-INPUTCHARSET", "UTF8"])
            .arg(format!("-DOUTFILE={}", absolute(&output_file)))
            .arg(format!("-DSOURCEDIR={}", absolute(&stage_dir)));
        for arg in &make_config.makensis_args {
            cmd.arg(arg);
        }
        cmd.arg(&nsi_path);
        raw.apply_env(&mut cmd, &effective);

        let out = match cmd.output() {
            Ok(out) => out,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(PackageError::MissingTool(makensis_missing_message()));
            }
            Err(e) => {
                return Err(PackageError::MissingTool(format!(
                    "{}: {}",
                    makensis_path, e
                )));
            }
        };
        if !out.status.success() {
            return Err(PackageError::CommandFailed {
                command: makensis_path,
                stderr: format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                ),
            });
        }

        sign_windows_artifact(&output_file, &make_config.signing, &raw, &effective)?;
        effective.resolve_result(output_file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packager::windows::common::tests as common_tests;
    use fastforge_core::ProjectSettings;

    #[test]
    fn generates_unicode_mui2_nsis_script_with_quiet_uninstall() {
        let tmp = tempfile::tempdir().unwrap();
        let mut config = common_tests::config(tmp.path(), "exe");
        config.is_installer = true;
        let stage = tmp.path().join("stage");
        common_tests::write(&stage.join("runner.exe"), b"exe");
        let output = tmp
            .path()
            .join("dist/1.2.3+4/demo-1.2.3+4-windows-setup.exe");

        let settings = ProjectSettings {
            display_name: Some("Demo App".into()),
            app_id: Some("dev.example.demo".into()),
            homepage: Some("https://example.com".into()),
            ..Default::default()
        };

        let mut raw = RawPackaging::new(
            tmp.path().join(".fastforge/packaging/windows/nsis"),
            settings,
            &config,
            &stage,
        )
        .unwrap();
        let make_config = NsisMakeConfig {
            publisher_name: Some("Example Corp".into()),
            create_desktop_icon: Some(true),
            languages: vec!["English".into(), "SimpChinese".into()],
            ..Default::default()
        };

        let meta =
            NsisMetadata::resolve(&config, &output, &make_config, &mut raw, &stage, tmp.path())
                .unwrap();
        let script = meta.render_default_nsi();

        assert!(script.contains("Unicode True"));
        assert!(script.contains("SetCompressor /SOLID lzma"));
        assert!(script.contains("!include \"MUI2.nsh\""));
        assert!(script.contains("VIProductVersion \"1.2.3.4\""));
        assert!(script.contains("RequestExecutionLevel admin"));
        assert!(script.contains("InstallDir \"$PROGRAMFILES64\\Demo App\""));
        assert!(script.contains("QuietUninstallString"));
        assert!(script.contains("\"$INSTDIR\\Uninstall.exe\" /S"));
        assert!(script.contains("CreateShortCut \"$DESKTOP\\Demo App.lnk\""));
        assert!(script.contains("!insertmacro MUI_LANGUAGE \"SimpChinese\""));
    }

    #[test]
    fn per_user_nsis_uses_hkcu_and_localappdata() {
        let tmp = tempfile::tempdir().unwrap();
        let config = common_tests::config(tmp.path(), "exe");
        let stage = tmp.path().join("stage");
        common_tests::write(&stage.join("runner.exe"), b"exe");
        let output = tmp.path().join("dist/demo-setup.exe");

        let mut raw = RawPackaging::new(
            tmp.path().join("nsis"),
            ProjectSettings::default(),
            &config,
            &stage,
        )
        .unwrap();
        let make_config = NsisMakeConfig {
            privileges_required: Some("lowest".into()),
            compression: Some("zlib".into()),
            ..Default::default()
        };
        let meta =
            NsisMetadata::resolve(&config, &output, &make_config, &mut raw, &stage, tmp.path())
                .unwrap();
        let script = meta.render_default_nsi();

        assert!(script.contains("SetCompressor /SOLID zlib"));
        assert!(script.contains("RequestExecutionLevel user"));
        assert!(script.contains("SetShellVarContext current"));
        assert!(script.contains("InstallDir \"$LOCALAPPDATA\\demo\""));
        assert!(script.contains("WriteRegStr HKCU"));
    }

    #[test]
    fn resolves_makensis_from_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("makensis.exe");
        std::fs::write(&exe, b"").unwrap();
        assert_eq!(
            resolve_makensis_path(Some(&tmp.path().display().to_string())),
            exe.display().to_string()
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_nsis_packager_runs_makensis_and_custom_sign_command() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let build_dir = root.join("build/windows/x64/runner/Release");
        common_tests::write(
            &build_dir.join("runner.exe"),
            common_tests::pe_image(0x8664),
        );

        let fake_nsis = root.join("fake makensis.cmd");
        std::fs::write(
            &fake_nsis,
            "@echo off\r\necho NSIS_OK>\"%OUTPUT_ARTIFACT_PATH%\"\r\n",
        )
        .unwrap();

        let signed_marker = root.join("nsis signed.txt");
        let mut config = common_tests::config(root, "nsis");
        config.build_output_dir = build_dir;
        config
            .environment
            .insert(NSIS_PATH_ENV_VAR.into(), fake_nsis.display().to_string());
        config.environment.insert(
            "WINDOWS_SIGN_COMMAND".into(),
            format!("echo \"{{file}}\">\"{}\"", signed_marker.display()),
        );

        let result = WindowsNsisPackager.package(&config).unwrap();
        assert_eq!(result.artifacts.len(), 1);
        assert!(
            result.artifacts[0]
                .file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with("-windows-setup.exe")
        );
        assert!(
            std::fs::read_to_string(&result.artifacts[0])
                .unwrap()
                .contains("NSIS_OK")
        );
        let marker = std::fs::read_to_string(&signed_marker).unwrap();
        assert!(
            marker.contains("demo-1.2.3+4-windows-setup.exe"),
            "{marker}"
        );
    }
}
