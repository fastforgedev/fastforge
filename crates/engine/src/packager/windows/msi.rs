use std::path::{Path, PathBuf};
use std::process::Command;

use fastforge_core::{
    AppPackager, PackageConfig, PackageError, PackageResult, Platform, render_variables,
};
use serde::Deserialize;

use super::appxmanifest::xml_escape;
use super::common::{
    RawPackaging, WindowsSigningYaml, absolute, architecture, create_short_staging_dir,
    deterministic_guid, find_executable, resolve_ico_icon, sign_windows_artifact,
    windows_numeric_version,
};

pub(crate) const WIX_PATH_ENV_VAR: &str = "WIX_PATH";

/// Builds a Windows Installer (`.msi`) package using WiX Toolset v4+ (`wix build`).
///
/// Follows the Windows two-step staging + native template override model:
/// - Stages the build output (excluding `*.pdb`), `.fastforge/packaging/windows/shared/files/`,
///   and `.fastforge/packaging/windows/msi/files/`.
/// - Uses a custom `.fastforge/packaging/windows/msi/*.wxs` when present (rendered with
///   XML-escaped packaging variables), otherwise generates a standard WiX v4 `.wxs` with
///   `<MajorUpgrade />`, embedded `.cab`, recursive `<Files Include="$(var.SourceDir)\**" />`,
///   and Start Menu / optional Desktop shortcuts.
/// - Optionally signs the produced `.msi` with Authenticode.
pub struct WindowsMsiPackager;

/// Optional configuration schema for `windows/packaging/msi/make_config.yaml`.
#[derive(Debug, Default, Deserialize)]
pub struct MsiMakeConfig {
    pub display_name: Option<String>,
    #[serde(alias = "publisher_name", alias = "publisher")]
    pub manufacturer: Option<String>,
    pub publisher_url: Option<String>,
    pub executable_name: Option<String>,
    #[serde(alias = "upgrade-code", alias = "upgradeCode")]
    pub upgrade_code: Option<String>,
    pub product_version: Option<String>,
    pub install_dir_name: Option<String>,
    /// `"perMachine"` (default) or `"perUser"`.
    pub scope: Option<String>,
    pub icon_file: Option<String>,
    pub create_desktop_icon: Option<bool>,
    #[serde(default, alias = "wix-extensions")]
    pub wix_extensions: Vec<String>,
    #[serde(default, alias = "wix-args")]
    pub wix_args: Vec<String>,
    #[serde(flatten)]
    pub signing: WindowsSigningYaml,
}

impl MsiMakeConfig {
    fn load(config: &PackageConfig) -> Result<Self, PackageError> {
        let path = config.make_config_path("msi");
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

/// Resolves the `wix` executable from `WIX_PATH` (directory or full executable
/// path), falling back to `wix` on `PATH`.
pub(crate) fn resolve_wix_path(wix_path: Option<&str>) -> String {
    if let Some(raw) = wix_path.map(str::trim).filter(|p| !p.is_empty()) {
        let candidate = Path::new(raw);
        if candidate.is_file() {
            return candidate.display().to_string();
        }
        for name in ["wix.exe", "wix"] {
            let joined = candidate.join(name);
            if joined.is_file() {
                return joined.display().to_string();
            }
        }
    }
    "wix".to_string()
}

fn wix_missing_message() -> String {
    format!(
        "`wix` (WiX Toolset v4+) was not found. Install it (`dotnet tool install --global wix`), or set `{}` to its installation path.",
        WIX_PATH_ENV_VAR
    )
}

#[derive(Debug, Clone)]
struct MsiMetadata {
    display_name: String,
    manufacturer: String,
    publisher_url: Option<String>,
    version: String,
    upgrade_code: String,
    executable_name: String,
    install_dir_name: String,
    scope: String,
    icon_file: Option<PathBuf>,
    create_desktop_icon: bool,
}

impl MsiMetadata {
    fn resolve(
        config: &PackageConfig,
        make_config: &MsiMakeConfig,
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

        let manufacturer = make_config
            .manufacturer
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

        let version = make_config
            .product_version
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| windows_numeric_version(&config.app_version));

        let app_id_seed = raw
            .value("APP_ID")
            .unwrap_or_else(|| format!("fastforge.msi.{}", config.app_name));
        let upgrade_code = make_config
            .upgrade_code
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| raw.lookup_env(config, "WIX_UPGRADE_CODE"))
            .unwrap_or_else(|| deterministic_guid(&format!("fastforge:wix:{}", app_id_seed)));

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

        let scope = match make_config.scope.as_deref().map(str::trim) {
            Some(s) if s.eq_ignore_ascii_case("peruser") || s.eq_ignore_ascii_case("user") => {
                "perUser".to_string()
            }
            Some(s) if !s.is_empty() => s.to_string(),
            _ => "perMachine".to_string(),
        };

        let icon_file = resolve_ico_icon(
            make_config.icon_file.as_deref(),
            raw.settings.icon.as_deref(),
            temp_dir,
        )?;

        let create_desktop_icon = make_config.create_desktop_icon.unwrap_or(false);

        raw.variables
            .insert("EXECUTABLE_NAME".into(), executable_name.clone());
        raw.variables.insert("MSI_VERSION".into(), version.clone());
        raw.variables
            .insert("WIX_UPGRADE_CODE".into(), upgrade_code.clone());
        raw.variables
            .insert("PUBLISHER_NAME".into(), manufacturer.clone());
        if let Some(ref url) = publisher_url {
            raw.variables.insert("PUBLISHER_URL".into(), url.clone());
        }
        raw.variables
            .insert("INSTALL_DIR_NAME".into(), install_dir_name.clone());
        if let Some(ref icon) = icon_file {
            raw.variables.insert("ICON_FILE".into(), absolute(icon));
        }

        Ok(Self {
            display_name,
            manufacturer,
            publisher_url,
            version,
            upgrade_code,
            executable_name,
            install_dir_name,
            scope,
            icon_file,
            create_desktop_icon,
        })
    }

    fn render_default_wxs(&self) -> String {
        let name = xml_escape(&self.display_name);
        let manufacturer = xml_escape(&self.manufacturer);
        let version = xml_escape(&self.version);
        let upgrade_code = xml_escape(&self.upgrade_code);
        let scope = xml_escape(&self.scope);
        let install_dir = xml_escape(&self.install_dir_name);
        let exe = xml_escape(&self.executable_name);

        let base_dir_id = if self.scope.eq_ignore_ascii_case("perUser") {
            "LocalAppDataFolder"
        } else {
            "ProgramFiles6432Folder"
        };

        let icon_block = match &self.icon_file {
            Some(icon) => format!(
                "    <Icon Id=\"AppIcon.ico\" SourceFile=\"{}\" />\n    <Property Id=\"ARPPRODUCTICON\" Value=\"AppIcon.ico\" />\n",
                xml_escape(&absolute(icon))
            ),
            None => String::new(),
        };

        let url_block = match &self.publisher_url {
            Some(url) => format!(
                "    <Property Id=\"ARPURLINFOABOUT\" Value=\"{}\" />\n",
                xml_escape(url)
            ),
            None => String::new(),
        };

        let desktop_dir_block = if self.create_desktop_icon {
            format!(
                concat!(
                    "    <StandardDirectory Id=\"DesktopFolder\">\n",
                    "      <Component Id=\"DesktopShortcut\" Guid=\"*\">\n",
                    "        <Shortcut Id=\"AppDesktopShortcut\" Name=\"{name}\" Target=\"[INSTALLFOLDER]{exe}\" WorkingDirectory=\"INSTALLFOLDER\" />\n",
                    "        <RegistryValue Root=\"HKCU\" Key=\"Software\\{manufacturer}\\{name}\" Name=\"desktopShortcut\" Type=\"integer\" Value=\"1\" KeyPath=\"yes\" />\n",
                    "      </Component>\n",
                    "    </StandardDirectory>\n"
                ),
                name = name,
                exe = exe,
                manufacturer = manufacturer,
            )
        } else {
            String::new()
        };

        let desktop_ref = if self.create_desktop_icon {
            "      <ComponentRef Id=\"DesktopShortcut\" />\n"
        } else {
            ""
        };

        format!(
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
                "<Wix xmlns=\"http://wixtoolset.org/schemas/v4/wxs\">\n",
                "  <Package Name=\"{name}\" Manufacturer=\"{manufacturer}\" Version=\"{version}\" UpgradeCode=\"{upgrade_code}\" Scope=\"{scope}\">\n",
                "    <MajorUpgrade DowngradeErrorMessage=\"A newer version of [ProductName] is already installed.\" AllowSameVersionUpgrades=\"yes\" />\n",
                "    <MediaTemplate EmbedCab=\"yes\" />\n",
                "{icon_block}",
                "{url_block}",
                "    <StandardDirectory Id=\"{base_dir_id}\">\n",
                "      <Directory Id=\"INSTALLFOLDER\" Name=\"{install_dir}\" />\n",
                "    </StandardDirectory>\n",
                "    <StandardDirectory Id=\"ProgramMenuFolder\">\n",
                "      <Component Id=\"StartMenuShortcut\" Guid=\"*\">\n",
                "        <Shortcut Id=\"AppStartMenuShortcut\" Name=\"{name}\" Target=\"[INSTALLFOLDER]{exe}\" WorkingDirectory=\"INSTALLFOLDER\" />\n",
                "        <RegistryValue Root=\"HKCU\" Key=\"Software\\{manufacturer}\\{name}\" Name=\"installed\" Type=\"integer\" Value=\"1\" KeyPath=\"yes\" />\n",
                "      </Component>\n",
                "    </StandardDirectory>\n",
                "{desktop_dir_block}",
                "    <ComponentGroup Id=\"AppFiles\" Directory=\"INSTALLFOLDER\">\n",
                "      <Files Include=\"$(var.SourceDir)\\**\" />\n",
                "    </ComponentGroup>\n",
                "    <Feature Id=\"Main\" Title=\"{name}\" Level=\"1\">\n",
                "      <ComponentGroupRef Id=\"AppFiles\" />\n",
                "      <ComponentRef Id=\"StartMenuShortcut\" />\n",
                "{desktop_ref}",
                "    </Feature>\n",
                "  </Package>\n",
                "</Wix>\n"
            ),
            name = name,
            manufacturer = manufacturer,
            version = version,
            upgrade_code = upgrade_code,
            scope = scope,
            icon_block = icon_block,
            url_block = url_block,
            base_dir_id = base_dir_id,
            install_dir = install_dir,
            exe = exe,
            desktop_dir_block = desktop_dir_block,
            desktop_ref = desktop_ref,
        )
    }
}

impl AppPackager for WindowsMsiPackager {
    fn name(&self) -> &str {
        "msi"
    }

    fn platform(&self) -> Platform {
        Platform::Windows
    }

    fn package_format(&self) -> &str {
        "msi"
    }

    #[cfg(not(target_os = "windows"))]
    fn is_supported_on_current_platform(&self) -> bool {
        false
    }

    fn package(&self, config: &PackageConfig) -> Result<PackageResult, PackageError> {
        let make_config = MsiMakeConfig::load(config)?;
        let output_file = config.output_file()?;
        if let Some(parent) = output_file.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let staging_temp = create_short_staging_dir()?;
        let stage_dir = staging_temp.path().join("s");
        std::fs::create_dir_all(&stage_dir)?;

        let mut raw = RawPackaging::load_format(config, "msi", &stage_dir)?;
        raw.stage(config, &stage_dir)?;

        let meta = MsiMetadata::resolve(
            config,
            &make_config,
            &mut raw,
            &stage_dir,
            staging_temp.path(),
        )?;
        let wxs_content = match raw.template(&[".wxs"])? {
            Some(custom_path) => {
                let escaped_vars = raw
                    .variables
                    .iter()
                    .map(|(k, v)| (k.clone(), xml_escape(v)))
                    .collect();
                render_variables(&std::fs::read_to_string(&custom_path)?, &escaped_vars)
            }
            None => meta.render_default_wxs(),
        };

        let wxs_path = staging_temp.path().join("package.wxs");
        std::fs::write(&wxs_path, wxs_content)?;

        let wix_path = resolve_wix_path(raw.lookup_env(config, WIX_PATH_ENV_VAR).as_deref());
        let arch = architecture(&config.build_output_dir);

        let mut cmd = Command::new(&wix_path);
        cmd.arg("build")
            .args(["-arch", arch])
            .arg("-d")
            .arg(format!("SourceDir={}", absolute(&stage_dir)));
        for ext in &make_config.wix_extensions {
            cmd.args(["-ext", ext]);
        }
        for arg in &make_config.wix_args {
            cmd.arg(arg);
        }
        cmd.arg("-o").arg(absolute(&output_file)).arg(&wxs_path);
        raw.apply_env(&mut cmd, config);

        let out = match cmd.output() {
            Ok(out) => out,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(PackageError::MissingTool(wix_missing_message()));
            }
            Err(e) => return Err(PackageError::MissingTool(format!("{}: {}", wix_path, e))),
        };
        if !out.status.success() {
            return Err(PackageError::CommandFailed {
                command: wix_path,
                stderr: format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                ),
            });
        }

        sign_windows_artifact(&output_file, &make_config.signing, &raw, config)?;
        config.resolve_result(output_file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packager::windows::common::tests as common_tests;
    use fastforge_core::ProjectSettings;

    #[test]
    fn generates_valid_wix_v4_xml_with_deterministic_upgrade_code() {
        let tmp = tempfile::tempdir().unwrap();
        let config = common_tests::config(tmp.path(), "msi");
        let stage = tmp.path().join("stage");
        common_tests::write(&stage.join("runner.exe"), b"exe");

        let settings = ProjectSettings {
            display_name: Some("Acme & Demo".into()),
            app_id: Some("dev.example.demo".into()),
            homepage: Some("https://example.com".into()),
            ..Default::default()
        };

        let mut raw = RawPackaging::new(
            tmp.path().join(".fastforge/packaging/windows/msi"),
            settings,
            &config,
            &stage,
        )
        .unwrap();
        let make_config = MsiMakeConfig {
            manufacturer: Some("Acme Corp".into()),
            create_desktop_icon: Some(true),
            ..Default::default()
        };

        let meta1 =
            MsiMetadata::resolve(&config, &make_config, &mut raw, &stage, tmp.path()).unwrap();
        let meta2 =
            MsiMetadata::resolve(&config, &make_config, &mut raw, &stage, tmp.path()).unwrap();
        assert_eq!(meta1.upgrade_code, meta2.upgrade_code);
        assert!(meta1.upgrade_code.starts_with('{') && meta1.upgrade_code.ends_with('}'));
        assert_eq!(meta1.version, "1.2.3.4");

        let wxs = meta1.render_default_wxs();
        assert!(wxs.contains("xmlns=\"http://wixtoolset.org/schemas/v4/wxs\""));
        assert!(wxs.contains("Name=\"Acme &amp; Demo\""));
        assert!(wxs.contains("Manufacturer=\"Acme Corp\""));
        assert!(wxs.contains("Version=\"1.2.3.4\""));
        assert!(wxs.contains("Scope=\"perMachine\""));
        assert!(wxs.contains("<MajorUpgrade "));
        assert!(wxs.contains("<MediaTemplate EmbedCab=\"yes\" />"));
        assert!(wxs.contains("<Files Include=\"$(var.SourceDir)\\**\" />"));
        assert!(wxs.contains("Target=\"[INSTALLFOLDER]runner.exe\""));
        assert!(wxs.contains("AppDesktopShortcut"));
        assert!(wxs.contains("ARPURLINFOABOUT"));
    }

    #[test]
    fn per_user_scope_targets_local_app_data() {
        let tmp = tempfile::tempdir().unwrap();
        let config = common_tests::config(tmp.path(), "msi");
        let stage = tmp.path().join("stage");
        common_tests::write(&stage.join("runner.exe"), b"exe");
        let mut raw = RawPackaging::new(
            tmp.path().join("msi"),
            ProjectSettings::default(),
            &config,
            &stage,
        )
        .unwrap();
        let make_config = MsiMakeConfig {
            scope: Some("perUser".into()),
            ..Default::default()
        };
        let meta =
            MsiMetadata::resolve(&config, &make_config, &mut raw, &stage, tmp.path()).unwrap();
        let wxs = meta.render_default_wxs();
        assert!(wxs.contains("Scope=\"perUser\""));
        assert!(wxs.contains("StandardDirectory Id=\"LocalAppDataFolder\""));
    }

    #[test]
    fn resolves_wix_from_dir_or_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let wix = tmp.path().join("wix.exe");
        std::fs::write(&wix, b"").unwrap();
        assert_eq!(
            resolve_wix_path(Some(&tmp.path().display().to_string())),
            wix.display().to_string()
        );
        assert_eq!(resolve_wix_path(None), "wix");
    }

    #[cfg(windows)]
    #[test]
    fn windows_msi_packager_runs_wix_and_custom_sign_command() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let build_dir = root.join("build/windows/x64/runner/Release");
        common_tests::write(
            &build_dir.join("runner.exe"),
            common_tests::pe_image(0x8664),
        );
        common_tests::write(&build_dir.join("runner.pdb"), b"debug symbols");

        let fake_wix = root.join("fake wix.cmd");
        std::fs::write(
            &fake_wix,
            "@echo off\r\nsetlocal\r\n:loop\r\nif \"%~1\"==\"\" goto done\r\nif \"%~1\"==\"-o\" (\r\n  set \"OUT=%~2\"\r\n  shift\r\n)\r\nshift\r\ngoto loop\r\n:done\r\necho MSI_OK>\"%OUT%\"\r\n",
        )
        .unwrap();

        let signed_marker = root.join("signed marker.txt");
        let mut config = common_tests::config(root, "msi");
        config.build_output_dir = build_dir;
        config
            .environment
            .insert(WIX_PATH_ENV_VAR.into(), fake_wix.display().to_string());
        config.environment.insert(
            "WINDOWS_SIGN_COMMAND".into(),
            format!("echo \"{{file}}\">\"{}\"", signed_marker.display()),
        );

        let result = WindowsMsiPackager.package(&config).unwrap();
        assert_eq!(result.artifacts.len(), 1);
        assert!(result.artifacts[0].extension().unwrap() == "msi");
        assert!(
            std::fs::read_to_string(&result.artifacts[0])
                .unwrap()
                .contains("MSI_OK")
        );
        let marker = std::fs::read_to_string(&signed_marker).unwrap();
        assert!(marker.contains("demo-1.2.3+4-windows.msi"), "{marker}");
    }
}
