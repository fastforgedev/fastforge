//! The staged Windows application and the raw files used to package it.

use std::path::{Path, PathBuf};
use std::process::Command;

use fastforge_core::{
    PackageConfig, PackageError, ProjectSettings, Variables, environment_variables,
    render_variables,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::packager::fs_util::copy_dir_contents_excluding;
use crate::packager::raw::{copy_rendered_tree, single_file_with_suffix};
use crate::packager::windows::msix::find_windows_sdk_tool;

pub(crate) struct RawPackaging {
    dir: PathBuf,
    pub settings: ProjectSettings,
    pub variables: Variables,
}

impl RawPackaging {
    pub fn load(config: &PackageConfig, root: &Path) -> Result<Self, PackageError> {
        Self::load_format(config, &config.package_format, root)
    }

    pub fn load_format(
        config: &PackageConfig,
        format_dir: &str,
        root: &Path,
    ) -> Result<Self, PackageError> {
        Self::new(
            Path::new(".fastforge/packaging/windows").join(format_dir),
            ProjectSettings::load()?,
            config,
            root,
        )
    }

    pub fn new(
        dir: PathBuf,
        settings: ProjectSettings,
        config: &PackageConfig,
        root: &Path,
    ) -> Result<Self, PackageError> {
        let mut variables = config.package_variables(&settings);
        let arch = architecture(&config.build_output_dir);
        variables.insert("PACKAGE_ARCH".into(), arch.into());
        variables.insert(
            "ARCH".into(),
            if arch == "arm64" { "aarch64" } else { "x86_64" }.into(),
        );
        variables.insert(
            "PACKAGE_NAME".into(),
            settings
                .package_name
                .clone()
                .unwrap_or_else(|| config.app_name.clone()),
        );
        variables.insert(
            "PACKAGE_VERSION".into(),
            config
                .app_version
                .split('+')
                .next()
                .unwrap_or(&config.app_version)
                .into(),
        );
        variables.insert("PACKAGING_DIRECTORY".into(), absolute(root));
        variables.insert(
            "OUTPUT_ARTIFACT_PATH".into(),
            absolute(&config.output_file()?),
        );
        Ok(Self {
            dir,
            settings,
            variables,
        })
    }

    pub fn template(&self, suffixes: &[&str]) -> Result<Option<PathBuf>, PackageError> {
        single_file_with_suffix(&self.dir, suffixes)
    }

    pub fn render(&self, path: &Path) -> Result<String, PackageError> {
        Ok(render_variables(
            &std::fs::read_to_string(path)?,
            &self.variables,
        ))
    }

    pub fn apply_env(&self, cmd: &mut Command, config: &PackageConfig) {
        cmd.envs(&config.environment);
        cmd.envs(environment_variables(&self.variables));
    }

    /// Bundle first, then the shared overlay, then the format's own files.
    pub fn stage(&self, config: &PackageConfig, root: &Path) -> Result<(), PackageError> {
        copy_dir_contents_excluding(&config.build_output_dir, root, &is_debug_symbols)?;
        self.install_overlay(root)
    }

    pub fn install_overlay(&self, root: &Path) -> Result<(), PackageError> {
        if let Some(parent) = self.dir.parent() {
            let shared = parent.join("shared/files");
            if shared.is_dir() {
                copy_rendered_tree(&shared, root, &self.variables, None)?;
            }
        }
        let own = self.dir.join("files");
        if own.is_dir() {
            copy_rendered_tree(&own, root, &self.variables, None)?;
        }
        Ok(())
    }

    /// Project variables are also available to generated defaults; legacy
    /// make_config values still take precedence for the actual metadata.
    pub fn value(&self, key: &str) -> Option<String> {
        self.variables.get(key).filter(|s| !s.is_empty()).cloned()
    }

    /// Looks up a variable in `self.variables`, then `config.environment`, then
    /// the current process environment.
    pub fn lookup_env(&self, config: &PackageConfig, key: &str) -> Option<String> {
        self.value(key)
            .or_else(|| config.env_var(key))
            .filter(|s| !s.trim().is_empty())
    }
}

/// Shared Authenticode signing options supported in `make_config.yaml` for
/// Windows installer packagers (`msi`, `nsis`).
#[derive(Debug, Default, Clone, Deserialize)]
pub struct WindowsSigningYaml {
    /// Set to `false` to skip signing even when signing environment variables are set.
    pub sign: Option<bool>,
    #[serde(default, alias = "certificate-path")]
    pub certificate_path: Option<String>,
    #[serde(default, alias = "certificate-password")]
    pub certificate_password: Option<String>,
    #[serde(default, alias = "timestamp-url")]
    pub timestamp_url: Option<String>,
    #[serde(default, alias = "signtool-options")]
    pub signtool_options: Option<String>,
    #[serde(default, alias = "sign-command")]
    pub sign_command: Option<String>,
}

const DEFAULT_TIMESTAMP_URL: &str = "http://timestamp.digicert.com";

/// Signs a produced Windows installer (`.msi` or NSIS `.exe`) with Authenticode
/// when signing settings are configured in `make_config.yaml` or environment
/// variables (`WINDOWS_SIGN_COMMAND`, `WINDOWS_CERTIFICATE_PATH` /
/// `MSIX_CERTIFICATE_PATH`, `WINDOWS_CERTIFICATE_PASSWORD` /
/// `MSIX_CERTIFICATE_PASSWORD`, `WINDOWS_TIMESTAMP_URL`).
pub(crate) fn sign_windows_artifact(
    artifact: &Path,
    signing: &WindowsSigningYaml,
    raw: &RawPackaging,
    config: &PackageConfig,
) -> Result<(), PackageError> {
    if signing.sign == Some(false) {
        return Ok(());
    }

    let custom_command = signing
        .sign_command
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| raw.lookup_env(config, "WINDOWS_SIGN_COMMAND"));
    if let Some(template) = custom_command {
        return run_custom_sign_command(&template, artifact, raw, config);
    }

    let signtool_options = signing
        .signtool_options
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| raw.lookup_env(config, "WINDOWS_SIGNTOOL_OPTIONS"));

    let cert_path = signing
        .certificate_path
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| raw.lookup_env(config, "WINDOWS_CERTIFICATE_PATH"))
        .or_else(|| raw.lookup_env(config, "MSIX_CERTIFICATE_PATH"));
    let cert_password = signing
        .certificate_password
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| raw.lookup_env(config, "WINDOWS_CERTIFICATE_PASSWORD"))
        .or_else(|| raw.lookup_env(config, "MSIX_CERTIFICATE_PASSWORD"));
    let timestamp_url = signing
        .timestamp_url
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| raw.lookup_env(config, "WINDOWS_TIMESTAMP_URL"))
        .unwrap_or_else(|| DEFAULT_TIMESTAMP_URL.to_string());

    if signtool_options.is_none() && cert_path.is_none() {
        return Ok(());
    }

    let path_env = raw
        .lookup_env(config, "PATH")
        .map(std::ffi::OsString::from)
        .or_else(|| std::env::var_os("PATH"));
    let signtool = find_windows_sdk_tool("signtool", path_env.as_deref()).ok_or_else(|| {
        PackageError::MissingTool(
            "signtool not found. Install the Windows 10/11 SDK or add signtool to PATH.".into(),
        )
    })?;

    let mut cmd = Command::new(&signtool);
    if let Some(opts) = signtool_options {
        let parsed = split_shell_args(&opts)?;
        if parsed.is_empty() {
            return Err(PackageError::General(
                "signtool_options cannot be empty when specified".into(),
            ));
        }
        if !parsed[0].eq_ignore_ascii_case("sign") {
            cmd.arg("sign");
        }
        cmd.args(&parsed);
    } else if let Some(cert) = cert_path {
        cmd.args(["sign", "/fd", "SHA256", "/f", &cert]);
        if let Some(password) = cert_password.as_deref() {
            cmd.args(["/p", password]);
        }
        if !timestamp_url.is_empty() {
            cmd.args(["/tr", &timestamp_url, "/td", "SHA256"]);
        }
    }
    cmd.arg(artifact);
    raw.apply_env(&mut cmd, config);

    let out = cmd.output().map_err(|e| {
        PackageError::MissingTool(format!("Failed to execute {}: {}", signtool.display(), e))
    })?;
    if !out.status.success() {
        let stderr = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let redacted = match cert_password.as_deref() {
            Some(pw) if !pw.is_empty() => stderr.replace(pw, "***"),
            _ => stderr,
        };
        return Err(PackageError::CommandFailed {
            command: signtool.display().to_string(),
            stderr: redacted,
        });
    }
    Ok(())
}

fn run_custom_sign_command(
    template: &str,
    artifact: &Path,
    raw: &RawPackaging,
    config: &PackageConfig,
) -> Result<(), PackageError> {
    let file_str = absolute(artifact);
    let rendered = template.replace("{file}", &file_str);

    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("cmd.exe");
        c.args(["/S", "/C"]).raw_arg(format!("\"{}\"", rendered));
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", &rendered]);
        c
    };

    raw.apply_env(&mut cmd, config);
    cmd.env("FASTFORGE_SIGN_FILE", &file_str);
    let out = cmd
        .output()
        .map_err(|e| PackageError::General(format!("Failed to run custom sign command: {}", e)))?;
    if !out.status.success() {
        return Err(PackageError::CommandFailed {
            command: "sign_command".to_string(),
            stderr: format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        });
    }
    Ok(())
}

fn split_shell_args(input: &str) -> Result<Vec<String>, PackageError> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;

    for ch in input.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                in_token = true;
            }
            None if ch.is_whitespace() => {
                if in_token {
                    args.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            None => {
                current.push(ch);
                in_token = true;
            }
        }
    }
    if quote.is_some() {
        return Err(PackageError::General(
            "Unterminated quote in signtool_options".into(),
        ));
    }
    if in_token {
        args.push(current);
    }
    Ok(args)
}

/// Creates a short temporary staging directory to avoid Windows MAX_PATH limits.
pub(crate) fn create_short_staging_dir() -> Result<tempfile::TempDir, PackageError> {
    tempfile::Builder::new()
        .prefix("ff-")
        .tempdir()
        .map_err(|e| PackageError::General(format!("Failed to create temp staging dir: {e}")))
}

/// Derives a stable, deterministic uppercase GUID `{XXXXXXXX-XXXX-5XXX-YXXX-XXXXXXXXXXXX}`
/// from `seed` (used as default WiX `UpgradeCode` so major upgrades stay stable
/// across builds of the same application).
pub(crate) fn deterministic_guid(seed: &str) -> String {
    let digest = Sha256::digest(seed.as_bytes());
    let mut b = [0u8; 16];
    b.copy_from_slice(&digest[..16]);
    b[6] = (b[6] & 0x0F) | 0x50;
    b[8] = (b[8] & 0x3F) | 0x80;
    format!(
        "{{{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        b[0],
        b[1],
        b[2],
        b[3],
        b[4],
        b[5],
        b[6],
        b[7],
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    )
}

/// Converts a Fastforge app version such as `1.2.3+4` or `1.2.3-beta.1` into a
/// numeric Windows four-part version `a.b.c.d` accepted by WiX `Package/@Version`
/// and NSIS `VIProductVersion`.
pub(crate) fn windows_numeric_version(app_version: &str) -> String {
    let (core, build) = match app_version.split_once('+') {
        Some((c, b)) => (c, Some(b)),
        None => (app_version, None),
    };
    let core = core.split('-').next().unwrap_or(core);
    let mut nums: Vec<u16> = core
        .split('.')
        .take(4)
        .map(|part| {
            part.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u16>()
                .unwrap_or(0)
        })
        .collect();
    while nums.len() < 3 {
        nums.push(0);
    }
    if nums.len() == 3 {
        let rev = build
            .and_then(|b| {
                b.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .parse::<u16>()
                    .ok()
            })
            .unwrap_or(0);
        nums.push(rev);
    }
    // Windows Installer caps major/minor at 255 and build at 65535.
    let major = nums[0].min(255);
    let minor = nums[1].min(255);
    let patch = nums[2];
    let rev = nums[3];
    format!("{}.{}.{}.{}", major, minor, patch, rev)
}

/// Resolves an `.ico` icon path from explicit config, `project.icon`, or the
/// Flutter runner default, converting PNGs into a temporary `.ico` when needed.
pub(crate) fn resolve_ico_icon(
    configured: Option<&str>,
    project_icon: Option<&str>,
    temp_dir: &Path,
) -> Result<Option<PathBuf>, PackageError> {
    let candidate = configured
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            project_icon
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            let flutter_default = PathBuf::from("windows/runner/resources/app_icon.ico");
            flutter_default.is_file().then_some(flutter_default)
        });

    let Some(path) = candidate else {
        return Ok(None);
    };
    let resolved = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()?.join(&path)
    };
    if !resolved.is_file() {
        return Ok(None);
    }
    if resolved
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ico"))
    {
        return Ok(Some(resolved));
    }

    // Convert PNG (or other supported image) into a 256x256 ICO in temp_dir.
    let img = image::open(&resolved).map_err(|e| {
        PackageError::General(format!("Failed to open icon {}: {}", resolved.display(), e))
    })?;
    let resized = img.resize(256, 256, image::imageops::FilterType::Lanczos3);
    let ico_path = temp_dir.join("app_icon.ico");
    resized
        .save_with_format(&ico_path, image::ImageFormat::Ico)
        .map_err(|e| {
            PackageError::General(format!(
                "Failed to convert icon {} to ICO: {}",
                resolved.display(),
                e
            ))
        })?;
    Ok(Some(ico_path))
}

/// Program databases (`*.pdb`) in the build output are debug symbols, not
/// part of the application, so no Windows format ships them. An overlay can
/// still add one deliberately.
pub(crate) fn is_debug_symbols(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdb"))
}

pub(crate) fn absolute(path: &Path) -> String {
    std::path::absolute(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string()
}

/// The target architecture of the staged application: the machine type of
/// an executable in the build output, else `arm64` when the output path has
/// an `arm64` component (Flutter's `build/windows/arm64/...`), else `x64`.
pub(crate) fn architecture(build_output_dir: &Path) -> &'static str {
    if let Some(arch) = executable_architecture(build_output_dir) {
        return arch;
    }
    if build_output_dir
        .components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case("arm64"))
    {
        "arm64"
    } else {
        "x64"
    }
}

/// The machine type of the first PE executable in `dir`.
fn executable_architecture(dir: &Path) -> Option<&'static str> {
    let mut exes: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")))
        .collect();
    exes.sort();
    exes.iter()
        .find_map(|exe| std::fs::read(exe).ok().and_then(|bytes| pe_machine(&bytes)))
}

/// `x64` or `arm64` from a PE image's COFF machine type.
pub(crate) fn pe_machine(bytes: &[u8]) -> Option<&'static str> {
    if bytes.get(0..2)? != b"MZ" {
        return None;
    }
    let offset = u32::from_le_bytes(bytes.get(0x3C..0x40)?.try_into().ok()?) as usize;
    if bytes.get(offset..offset + 4)? != b"PE\0\0" {
        return None;
    }
    match u16::from_le_bytes(bytes.get(offset + 4..offset + 6)?.try_into().ok()?) {
        0x8664 => Some("x64"),
        0xAA64 => Some("arm64"),
        _ => None,
    }
}

/// Prefer the build system's binary name over helpers bundled alongside it.
pub(crate) fn find_executable(root: &Path, binary_name: &str) -> String {
    let preferred = format!("{binary_name}.exe");
    if root.join(&preferred).is_file() {
        return preferred;
    }
    let mut exes: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")))
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    exes.sort();
    exes.into_iter().next().unwrap_or(preferred)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use fastforge_core::Platform;

    pub fn config(root: &Path, format: &str) -> PackageConfig {
        PackageConfig {
            app_name: "demo".into(),
            app_binary_name: "runner".into(),
            app_version: "1.2.3+4".into(),
            build_mode: "release".into(),
            platform: Platform::Windows,
            flavor: None,
            channel: None,
            artifact_name: None,
            package_format: format.into(),
            is_installer: format == "exe",
            build_output_dir: root.join("build/windows/arm64/runner/Release"),
            build_output_files: vec![],
            output_dir: root.join("dist"),
            packaging_root: None,
            environment: Default::default(),
        }
    }

    pub fn write(path: &Path, bytes: impl AsRef<[u8]>) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// A minimal PE image header with the given COFF machine type.
    pub fn pe_image(machine: u16) -> Vec<u8> {
        let mut bytes = vec![0u8; 0x80];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        bytes[0x40..0x44].copy_from_slice(b"PE\0\0");
        bytes[0x44..0x46].copy_from_slice(&machine.to_le_bytes());
        bytes
    }

    #[test]
    fn architecture_prefers_the_executable_machine_type_over_the_path() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("build/windows/arm64/runner/Release");
        write(&dir.join("runner.exe"), "not a PE image");
        assert_eq!(architecture(&dir), "arm64");
        let flavored_dir = tmp
            .path()
            .join("build/windows/arm64/staging/runner/Release");
        write(&flavored_dir.join("runner.exe"), "not a PE image");
        assert_eq!(architecture(&flavored_dir), "arm64");
        write(&dir.join("runner.exe"), pe_image(0x8664));
        assert_eq!(architecture(&dir), "x64");
        let dir = tmp.path().join("publish");
        write(&dir.join("helper.exe"), pe_image(0x014C));
        write(&dir.join("app.exe"), pe_image(0xAA64));
        assert_eq!(architecture(&dir), "arm64");
        assert_eq!(pe_machine(b"MZ"), None);
    }

    #[test]
    fn stages_bundle_shared_then_format_files_and_renders_names() {
        let tmp = tempfile::tempdir().unwrap();
        let config = config(tmp.path(), "exe");
        let dir = tmp.path().join("packaging/exe");
        let raw = RawPackaging::new(
            dir.clone(),
            ProjectSettings::default(),
            &config,
            &tmp.path().join("stage"),
        )
        .unwrap();
        write(&config.build_output_dir.join("runner.exe"), b"exe\0");
        write(&config.build_output_dir.join("data/app.txt"), "bundle");
        write(
            &dir.parent().unwrap().join("shared/files/data/app.txt"),
            "shared",
        );
        write(&dir.join("files/data/app.txt"), "${APP_VERSION}");
        write(&dir.join("files/${APP_NAME}.bin"), b"\0${APP_NAME}");
        let stage = tmp.path().join("stage");
        raw.stage(&config, &stage).unwrap();
        assert_eq!(std::fs::read(stage.join("runner.exe")).unwrap(), b"exe\0");
        assert_eq!(
            std::fs::read_to_string(stage.join("data/app.txt")).unwrap(),
            "1.2.3+4"
        );
        assert_eq!(
            std::fs::read(stage.join("demo.bin")).unwrap(),
            b"\0${APP_NAME}"
        );
        assert_eq!(raw.value("PACKAGE_ARCH").as_deref(), Some("arm64"));
    }

    #[test]
    fn several_scripts_are_rejected_and_tool_environment_is_applied() {
        let tmp = tempfile::tempdir().unwrap();
        let mut config = config(tmp.path(), "exe");
        config
            .environment
            .insert("TEST_VALUE".into(), "legacy".into());
        let mut settings = ProjectSettings::default();
        settings.env.insert("TEST_VALUE".into(), "project".into());
        let dir = tmp.path().join("exe");
        let raw =
            RawPackaging::new(dir.clone(), settings, &config, &tmp.path().join("stage")).unwrap();
        write(&dir.join("a.iss"), "");
        write(&dir.join("b.iss"), "");
        assert!(
            raw.template(&[".iss"])
                .unwrap_err()
                .to_string()
                .contains("several")
        );
        let mut command = Command::new("tool");
        raw.apply_env(&mut command, &config);
        let env: std::collections::BTreeMap<_, _> = command.get_envs().collect();
        assert_eq!(
            env[std::ffi::OsStr::new("TEST_VALUE")],
            Some(std::ffi::OsStr::new("project"))
        );
        assert_eq!(
            env[std::ffi::OsStr::new("PACKAGE_ARCH")],
            Some(std::ffi::OsStr::new("arm64"))
        );
    }
}
