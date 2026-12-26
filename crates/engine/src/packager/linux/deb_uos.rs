//! UOS / deepin App Store `.deb` layout (`--targets deb --layout uos`).
//!
//! Packages every installed file strictly under `/opt/apps/<appid>/`
//! (`info`, `entries/applications/<appid>.desktop`, `entries/icons/hicolor/`,
//! and `files/`), forbids `/usr`, `/etc`, and `/var`, isolates raw templates
//! under `.fastforge/packaging/linux/deb-uos/` (without inheriting `shared/`),
//! and validates store compliance before running `dpkg-deb --build`.

use std::path::Path;

use fastforge_core::{PackageConfig, PackageError, PackageResult, ProjectSettings};
use serde::Serialize;

use super::common::{
    FormatVariables, RAW_PACKAGING_DIR, RawPackaging, deb_architecture, desktop_categories,
    desktop_list, make_executable, render_desktop_entry, var,
};
use super::deb::{DebMakeConfig, build_deb_archive, write_control_file};
use super::staging::{self, Contents, Layout};

#[derive(Debug, Serialize)]
struct UosInfo<'a> {
    appid: &'a str,
    name: &'a str,
    version: &'a str,
    arch: Vec<&'a str>,
    permissions: UosPermissions,
}

#[derive(Debug, Default, Serialize)]
struct UosPermissions {
    autostart: bool,
    notification: bool,
    trayicon: bool,
    clipboard: bool,
    account: bool,
    bluetooth: bool,
    camera: bool,
    audio_record: bool,
    installed_apps: bool,
}

/// Validates a UOS / deepin App Store `appid` (which is also used as the
/// Debian `Package` name):
/// - reverse-DNS format containing at least one `.`;
/// - only lowercase ASCII letters (`a-z`), digits (`0-9`), `.`, and `-`;
/// - every dot-separated segment is non-empty and starts and ends with `[a-z0-9]`.
pub(crate) fn validate_uos_app_id(id: &str) -> Result<(), PackageError> {
    let is_alnum_lower = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let segments: Vec<&str> = id.split('.').collect();
    let valid = segments.len() >= 2
        && segments.iter().all(|seg| {
            let mut chars = seg.chars();
            let Some(first) = chars.next() else {
                return false;
            };
            let last = chars.clone().last().unwrap_or(first);
            is_alnum_lower(first)
                && is_alnum_lower(last)
                && seg.chars().all(|c| is_alnum_lower(c) || c == '-')
        });
    if valid {
        Ok(())
    } else {
        Err(PackageError::General(format!(
            "`{id}` is not a valid UOS app ID. Use a lowercase reverse-DNS name containing only `a-z`, `0-9`, `.`, and `-` (for example `com.example.demo`), with no uppercase letters or underscores. Set `project.app_id` in .fastforge/config.yaml or `APPLICATION_ID` in linux/CMakeLists.txt."
        )))
    }
}

/// Resolves the UOS `APP_ID` strictly from `project.app_id` or
/// `linux/CMakeLists.txt`'s `APPLICATION_ID` (never falling back to
/// `app_binary_name`) and validates it.
fn resolve_uos_app_id(settings: &ProjectSettings) -> Result<String, PackageError> {
    let raw = settings
        .app_id
        .as_deref()
        .or(settings.linux_application_id.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            PackageError::General(
                "UOS layout requires an explicit reverse-DNS app ID (falling back to the binary name is not allowed). Set `project.app_id` in .fastforge/config.yaml or `APPLICATION_ID` in linux/CMakeLists.txt."
                    .into(),
            )
        })?;
    validate_uos_app_id(raw)?;
    Ok(raw.to_string())
}

/// Normalizes an app version into UOS App Store's 4-segment numeric format
/// `{MAJOR}.{MINOR}.{PATCH}.{BUILD}` (for example `1.2.3+4` -> `1.2.3.4`,
/// `1.2.3+04` -> `1.2.3.4`, `1.2.3` -> `1.2.3.0`, `1.2` -> `1.2.0.0`).
///
/// Returns `(normalized, was_lossy)` where `was_lossy` is `true` when a
/// pre-release suffix, non-numeric build metadata, or extra segment was
/// stripped.
pub(crate) fn uos_version(app_version: &str) -> (String, bool) {
    let trimmed = app_version.trim();
    let (version_part, build_part) = match trimmed.split_once('+') {
        Some((v, b)) => (v, Some(b)),
        None => (trimmed, None),
    };
    let (core_part, prerelease) = match version_part.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (version_part, None),
    };

    let mut lossy = prerelease.is_some();

    let normalize_digits = |seg: &str| -> Option<String> {
        if !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()) {
            let stripped = seg.trim_start_matches('0');
            Some(if stripped.is_empty() {
                "0".to_string()
            } else {
                stripped.to_string()
            })
        } else {
            None
        }
    };

    let mut core_segments: Vec<String> = Vec::new();
    for seg in core_part.split('.') {
        if let Some(num) = normalize_digits(seg) {
            core_segments.push(num);
        } else {
            lossy = true;
            let leading: String = seg.chars().take_while(|c| c.is_ascii_digit()).collect();
            core_segments.push(normalize_digits(&leading).unwrap_or_else(|| "0".to_string()));
        }
    }

    let major = core_segments.first().cloned().unwrap_or_else(|| {
        lossy = true;
        "0".to_string()
    });
    let minor = core_segments
        .get(1)
        .cloned()
        .unwrap_or_else(|| "0".to_string());
    let patch = core_segments
        .get(2)
        .cloned()
        .unwrap_or_else(|| "0".to_string());

    let build = match build_part {
        Some(raw_build) => {
            if core_segments.len() > 3 {
                lossy = true;
            }
            if let Some(num) = normalize_digits(raw_build) {
                num
            } else {
                lossy = true;
                let leading: String = raw_build
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                normalize_digits(&leading).unwrap_or_else(|| "0".to_string())
            }
        }
        None => {
            if core_segments.len() > 4 {
                lossy = true;
            }
            core_segments
                .get(3)
                .cloned()
                .unwrap_or_else(|| "0".to_string())
        }
    };

    (format!("{major}.{minor}.{patch}.{build}"), lossy)
}

/// Renders the default `/opt/apps/<appid>/info` JSON document.
pub(crate) fn default_uos_info(app_id: &str, name: &str, version: &str, arch: &str) -> String {
    let info = UosInfo {
        appid: app_id,
        name,
        version,
        arch: vec![arch],
        permissions: UosPermissions::default(),
    };
    let mut rendered = serde_json::to_string_pretty(&info).unwrap_or_default();
    rendered.push('\n');
    rendered
}

/// Renders the default UOS desktop entry under
/// `opt/apps/<appid>/entries/applications/<appid>.desktop`.
pub(crate) fn desktop_file(
    make_config: &DebMakeConfig,
    config: &PackageConfig,
    raw: &RawPackaging,
    app_id: &str,
) -> String {
    let display_name = var(raw.variables(), "APP_DISPLAY_NAME")
        .or_else(|| make_config.display_name.clone())
        .unwrap_or_else(|| config.app_name.clone());
    render_desktop_entry(&[
        ("Type", Some("Application".to_string())),
        ("Name", Some(display_name)),
        ("GenericName", make_config.generic_name.clone()),
        ("Comment", var(raw.variables(), "APP_DESCRIPTION")),
        ("Icon", Some(app_id.to_string())),
        (
            "Exec",
            Some(format!(
                "/opt/apps/{app_id}/files/{} %U",
                config.app_binary_name
            )),
        ),
        ("Actions", desktop_list(&make_config.actions)),
        ("MimeType", desktop_list(&make_config.supported_mime_type)),
        ("Categories", desktop_categories(&make_config.categories)),
        ("Keywords", desktop_list(&make_config.keywords)),
        (
            "StartupNotify",
            make_config.startup_notify.map(|b| b.to_string()),
        ),
        ("StartupWMClass", make_config.startup_wm_class.clone()),
    ])
}

/// Static compliance validation performed right before `dpkg-deb --build`.
///
/// Returns `Ok(warnings)` when all hard UOS App Store rules pass, or `Err` on
/// the first blocking violation.
pub(crate) fn validate_uos_staging(
    pkg_dir: &Path,
    app_id: &str,
    expected_arch: &str,
) -> Result<Vec<String>, PackageError> {
    // 1. Directory isolation: root may only contain DEBIAN and opt;
    //    opt/ may only contain apps; opt/apps/ may only contain <appid>.
    let mut has_opt = false;
    for entry in std::fs::read_dir(pkg_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        match name_str.as_ref() {
            "DEBIAN" => {}
            "opt" => {
                if !entry.file_type()?.is_dir() {
                    return Err(PackageError::General(
                        "UOS compliance error: `opt` must be a directory.".into(),
                    ));
                }
                has_opt = true;
            }
            other => {
                return Err(PackageError::General(format!(
                    "UOS compliance error: forbidden top-level entry `/{other}` in package root (only `DEBIAN` and `opt` are allowed)."
                )));
            }
        }
    }
    if !has_opt {
        return Err(PackageError::General(format!(
            "UOS compliance error: missing `/opt/apps/{app_id}` directory."
        )));
    }

    let opt_dir = pkg_dir.join("opt");
    let mut has_apps = false;
    for entry in std::fs::read_dir(&opt_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "apps" {
            if !entry.file_type()?.is_dir() {
                return Err(PackageError::General(
                    "UOS compliance error: `/opt/apps` must be a directory.".into(),
                ));
            }
            has_apps = true;
        } else {
            return Err(PackageError::General(format!(
                "UOS compliance error: forbidden entry `/opt/{name_str}` (only `/opt/apps` is allowed under `/opt`)."
            )));
        }
    }
    if !has_apps {
        return Err(PackageError::General(format!(
            "UOS compliance error: missing `/opt/apps/{app_id}` directory."
        )));
    }

    let apps_dir = opt_dir.join("apps");
    let mut has_app_root = false;
    for entry in std::fs::read_dir(&apps_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == app_id {
            if !entry.file_type()?.is_dir() {
                return Err(PackageError::General(format!(
                    "UOS compliance error: `/opt/apps/{app_id}` must be a directory."
                )));
            }
            has_app_root = true;
        } else {
            return Err(PackageError::General(format!(
                "UOS compliance error: forbidden entry `/opt/apps/{name_str}` (only `/opt/apps/{app_id}` is allowed under `/opt/apps`)."
            )));
        }
    }
    if !has_app_root {
        return Err(PackageError::General(format!(
            "UOS compliance error: missing `/opt/apps/{app_id}` directory."
        )));
    }

    let app_root = apps_dir.join(app_id);

    // 2. `files/` integrity: must be a non-empty directory.
    let files_dir = app_root.join("files");
    if !files_dir.is_dir() || std::fs::read_dir(&files_dir)?.next().is_none() {
        return Err(PackageError::General(format!(
            "UOS compliance error: `/opt/apps/{app_id}/files` must be a non-empty directory."
        )));
    }

    // 3. `info` JSON validation.
    let info_path = app_root.join("info");
    if !info_path.is_file() {
        return Err(PackageError::General(format!(
            "UOS compliance error: missing required `/opt/apps/{app_id}/info` file."
        )));
    }
    let info_raw = std::fs::read_to_string(&info_path).map_err(|e| {
        PackageError::General(format!(
            "UOS compliance error: failed to read `/opt/apps/{app_id}/info`: {e}"
        ))
    })?;
    let info_json: serde_json::Value = serde_json::from_str(&info_raw).map_err(|e| {
        PackageError::General(format!(
            "UOS compliance error: `/opt/apps/{app_id}/info` is not valid JSON: {e}"
        ))
    })?;
    let info_obj = info_json.as_object().ok_or_else(|| {
        PackageError::General(format!(
            "UOS compliance error: `/opt/apps/{app_id}/info` must be a JSON object."
        ))
    })?;
    match info_obj.get("appid").and_then(serde_json::Value::as_str) {
        Some(found) if found == app_id => {}
        Some(found) => {
            return Err(PackageError::General(format!(
                "UOS compliance error: `info` field `appid` (`{found}`) does not match PACKAGE_NAME (`{app_id}`)."
            )));
        }
        None => {
            return Err(PackageError::General(format!(
                "UOS compliance error: `info` is missing string field `appid` (expected `{app_id}`)."
            )));
        }
    }
    match info_obj.get("version").and_then(serde_json::Value::as_str) {
        Some(v) if !v.trim().is_empty() => {}
        _ => {
            return Err(PackageError::General(
                "UOS compliance error: `info` must contain a non-empty string `version`.".into(),
            ));
        }
    }
    let arch_list = info_obj
        .get("arch")
        .and_then(serde_json::Value::as_array)
        .filter(|arr| !arr.is_empty())
        .ok_or_else(|| {
            PackageError::General(
                "UOS compliance error: `info` must contain a non-empty `arch` string array.".into(),
            )
        })?;
    let mut arches = Vec::with_capacity(arch_list.len());
    for entry in arch_list {
        let Some(arch_str) = entry.as_str().filter(|s| !s.trim().is_empty()) else {
            return Err(PackageError::General(
                "UOS compliance error: every element of `info.arch` must be a non-empty string."
                    .into(),
            ));
        };
        arches.push(arch_str);
    }
    if !arches.contains(&expected_arch) {
        return Err(PackageError::General(format!(
            "UOS compliance error: `info.arch` ({arches:?}) must include current PACKAGE_ARCH `{expected_arch}`."
        )));
    }

    // 4. `.desktop` compliance validation.
    let desktop_path = app_root
        .join("entries/applications")
        .join(format!("{app_id}.desktop"));
    if !desktop_path.is_file() {
        return Err(PackageError::General(format!(
            "UOS compliance error: missing required desktop entry `/opt/apps/{app_id}/entries/applications/{app_id}.desktop`."
        )));
    }
    let desktop_raw = std::fs::read_to_string(&desktop_path).map_err(|e| {
        PackageError::General(format!(
            "UOS compliance error: failed to read `{}`: {e}",
            desktop_path.display()
        ))
    })?;
    let exec_value = desktop_entry_exec(&desktop_raw).ok_or_else(|| {
        PackageError::General(format!(
            "UOS compliance error: `{app_id}.desktop` is missing `Exec=` in `[Desktop Entry]`."
        ))
    })?;
    let expected_prefix = format!("/opt/apps/{app_id}/");
    let valid_exec = desktop_exec_command(exec_value).is_some_and(|cmd| {
        cmd.starts_with(&expected_prefix)
            && cmd.len() > expected_prefix.len()
            && !Path::new(&cmd)
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
    });
    if !valid_exec {
        return Err(PackageError::General(format!(
            "UOS compliance error: `Exec={exec_value}` in `{app_id}.desktop` must reference an absolute path under `{expected_prefix}`."
        )));
    }

    // 5. Warnings (non-blocking).
    let mut warnings = Vec::new();
    let debian_dir = pkg_dir.join("DEBIAN");
    let present_scripts: Vec<&str> = ["preinst", "postinst", "prerm", "postrm"]
        .into_iter()
        .filter(|name| debian_dir.join(name).exists())
        .collect();
    if !present_scripts.is_empty() {
        warnings.push(format!(
            "DEBIAN maintainer script(s) present ({}); UOS App Store review strictly audits or rejects maintainer scripts.",
            present_scripts.join(", ")
        ));
    }

    let icons_dir = app_root.join("entries/icons/hicolor");
    if !contains_any_file(&icons_dir) {
        warnings.push(format!(
            "no icons found under `/opt/apps/{app_id}/entries/icons/hicolor`; set `project.icon` in .fastforge/config.yaml or add icons under `.fastforge/packaging/linux/deb-uos/files/`."
        ));
    }

    Ok(warnings)
}

/// Extracts the `Exec=` value from the `[Desktop Entry]` group.
fn desktop_entry_exec(desktop: &str) -> Option<&str> {
    let mut in_entry = false;
    for raw_line in desktop.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if in_entry && let Some(value) = line.strip_prefix("Exec=") {
            return Some(value.trim());
        }
    }
    None
}

/// Resolves the launched executable from a `.desktop` `Exec=` value,
/// skipping a leading `env` (or `/usr/bin/env`) wrapper and its `KEY=VAL`
/// assignments.
fn desktop_exec_command(exec_value: &str) -> Option<String> {
    let tokens = split_desktop_exec(exec_value);
    let mut iter = tokens.into_iter().peekable();
    let first = iter.next()?;
    if matches!(first.as_str(), "env" | "/usr/bin/env" | "/bin/env") {
        while let Some(token) = iter.peek() {
            if token == "--" {
                iter.next();
                break;
            }
            if token.starts_with('-') {
                let flag = iter.next().unwrap();
                if matches!(flag.as_str(), "-u" | "--unset" | "-C" | "--chdir") {
                    let _ = iter.next();
                }
                continue;
            }
            if token.contains('=') && !token.starts_with('/') {
                iter.next();
                continue;
            }
            break;
        }
        iter.next()
    } else {
        Some(first)
    }
}

fn split_desktop_exec(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match quote {
            Some(q) => {
                if ch == '\\' && q == '"' {
                    escaped = true;
                } else if ch == q {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            None => match ch {
                '\\' => escaped = true,
                '"' | '\'' => quote = Some(ch),
                c if c.is_whitespace() => {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                }
                c => current.push(c),
            },
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn contains_any_file(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_file() {
            return true;
        }
        if file_type.is_dir() && contains_any_file(&entry.path()) {
            return true;
        }
    }
    false
}

/// Packages a Linux application as a UOS / deepin App Store compliant `.deb`.
pub(super) fn package(config: &PackageConfig) -> Result<PackageResult, PackageError> {
    let make_config = DebMakeConfig::load()?;
    let settings = ProjectSettings::load_for_flavor(config.flavor.as_deref())?;
    let app_id = resolve_uos_app_id(&settings)?;

    if let Some(configured) = make_config
        .package_name
        .as_deref()
        .or(settings.package_name.as_deref())
        .filter(|name| *name != app_id)
    {
        eprintln!(
            "Note: UOS layout locks PACKAGE_NAME to APP_ID `{app_id}` (ignoring configured package_name `{configured}`)."
        );
    }
    if let Some(configured_dir) = settings.install_dir.as_deref() {
        eprintln!(
            "Note: UOS layout ignores project.install_dir `{configured_dir}` and installs to `/opt/apps/{app_id}/files`."
        );
    }

    let (package_version, lossy_version) = uos_version(&config.app_version);
    if lossy_version {
        eprintln!(
            "Note: UOS layout normalized version `{}` to `{package_version}` (override `control` and `info` under `.fastforge/packaging/linux/deb-uos/` to customize).",
            config.app_version
        );
    }

    let package_arch = deb_architecture().to_string();
    let pkg_dir = config.packaging_dir()?;
    let output_file = config.output_file()?;
    let layout = Layout::uos(&app_id);
    let uos_app_dir = format!("/opt/apps/{app_id}");

    let raw = RawPackaging::load_from_with_shared(
        Path::new(RAW_PACKAGING_DIR).join("deb-uos"),
        settings,
        config,
        FormatVariables {
            package_name: Some(app_id.clone()),
            default_package_name: app_id.clone(),
            package_version: package_version.clone(),
            package_arch: package_arch.clone(),
            install_dir: Some(layout.install_dir()),
            display_name: make_config.display_name.clone(),
            packaging_dir: &pkg_dir,
            output_file: &output_file,
            extra: vec![("UOS_APP_DIR", uos_app_dir)],
        },
        false,
    )?;

    staging::stage(
        &raw,
        config,
        &pkg_dir,
        &layout,
        Contents {
            icon: raw.icon(make_config.icon.as_ref()),
            metainfo: None,
        },
        || desktop_file(&make_config, config, &raw, &app_id),
    )?;

    // Write `/opt/apps/<appid>/info`: explicit `deb-uos/info` wins, else keep
    // an overlay-provided `info`, else generate the default JSON.
    let info_path = pkg_dir.join("opt/apps").join(&app_id).join("info");
    if let Some(src) = raw.file(&["info"]) {
        std::fs::write(&info_path, raw.render(&src)?)?;
    } else if !info_path.is_file() {
        let display_name =
            var(raw.variables(), "APP_DISPLAY_NAME").unwrap_or_else(|| config.app_name.clone());
        std::fs::write(
            &info_path,
            default_uos_info(&app_id, &display_name, &package_version, &package_arch),
        )?;
    }

    let debian_dir = pkg_dir.join("DEBIAN");
    std::fs::create_dir_all(&debian_dir)?;
    make_executable(&debian_dir)?;

    write_control_file(&raw, &make_config, config, &pkg_dir, &debian_dir)?;

    // Maintainer scripts are only written when explicitly provided under
    // `.fastforge/packaging/linux/deb-uos/` (no launcher_repair and
    // make_config.yaml postinstall/postuninstall scripts are ignored).
    for name in ["postinst", "postrm", "preinst", "prerm", "config"] {
        if let Some(src) = raw.file(&[name]) {
            let dest = debian_dir.join(name);
            std::fs::write(&dest, raw.render(&src)?)?;
            make_executable(&dest)?;
        }
    }

    // Other optional DEBIAN control files.
    for name in ["triggers", "templates", "shlibs", "symbols", "conffiles"] {
        if let Some(src) = raw.file(&[name]) {
            std::fs::write(debian_dir.join(name), raw.render(&src)?)?;
        }
    }

    std::fs::write(
        debian_dir.join("md5sums"),
        staging::md5sums(&pkg_dir, &["DEBIAN"])?,
    )?;

    for warning in validate_uos_staging(&pkg_dir, &app_id, &package_arch)? {
        eprintln!("Warning: {warning}");
    }

    build_deb_archive(&raw, &pkg_dir, &output_file)?;

    std::fs::remove_dir_all(&pkg_dir).ok();
    config.resolve_result(output_file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_file(path: &Path, content: impl AsRef<[u8]>) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn valid_staged_root(app_id: &str, arch: &str) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write_file(
            &root.join("DEBIAN/control"),
            format!("Package: {app_id}\nVersion: 1.2.3.4\nArchitecture: {arch}\nDescription: d\n"),
        );
        write_file(
            &root.join(format!("opt/apps/{app_id}/files/demo")),
            b"binary",
        );
        write_file(
            &root.join(format!("opt/apps/{app_id}/info")),
            default_uos_info(app_id, "Demo", "1.2.3.4", arch),
        );
        write_file(
            &root.join(format!(
                "opt/apps/{app_id}/entries/applications/{app_id}.desktop"
            )),
            format!(
                "[Desktop Entry]\nType=Application\nName=Demo\nExec=/opt/apps/{app_id}/files/demo %U\nIcon={app_id}\nCategories=Utility;\n"
            ),
        );
        write_file(
            &root.join(format!(
                "opt/apps/{app_id}/entries/icons/hicolor/256x256/apps/{app_id}.png"
            )),
            b"png",
        );
        tmp
    }

    #[test]
    fn validate_uos_app_id_accepts_and_rejects_cases() {
        for valid in [
            "com.example.demo",
            "org.deepin.my-app",
            "io.github.foo-bar.v2",
            "cn.uos.app123",
            "a.b",
            "0.1",
        ] {
            assert!(
                validate_uos_app_id(valid).is_ok(),
                "expected `{valid}` to be valid"
            );
        }
        for invalid in [
            "",
            "demo",
            "com.Example.demo",
            "com.example.my_app",
            ".com.example",
            "com.example.",
            "com..example",
            "com.-example.demo",
            "com.example-.demo",
            "com.example.demo ",
            "com.example/demo",
        ] {
            assert!(
                validate_uos_app_id(invalid).is_err(),
                "expected `{invalid}` to be rejected"
            );
        }
    }

    #[test]
    fn resolve_uos_app_id_forbids_binary_fallback() {
        let empty = ProjectSettings::default();
        assert!(resolve_uos_app_id(&empty).is_err());

        let from_cmake = ProjectSettings {
            linux_application_id: Some("com.example.cmake".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_uos_app_id(&from_cmake).unwrap(),
            "com.example.cmake"
        );

        let explicit = ProjectSettings {
            app_id: Some("com.example.explicit".into()),
            linux_application_id: Some("com.example.cmake".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_uos_app_id(&explicit).unwrap(),
            "com.example.explicit"
        );
    }

    #[test]
    fn uos_version_normalizes_four_numeric_segments() {
        assert_eq!(uos_version("1.2.3+4"), ("1.2.3.4".into(), false));
        assert_eq!(uos_version("1.2.3+04"), ("1.2.3.4".into(), false));
        assert_eq!(uos_version("1.2.3"), ("1.2.3.0".into(), false));
        assert_eq!(uos_version("1.2"), ("1.2.0.0".into(), false));
        assert_eq!(uos_version("1"), ("1.0.0.0".into(), false));
        assert_eq!(uos_version("1.2.3.4"), ("1.2.3.4".into(), false));
        assert_eq!(uos_version("1.2.3+0"), ("1.2.3.0".into(), false));
        assert_eq!(uos_version("1.2.3-beta.1+4"), ("1.2.3.4".into(), true));
        assert_eq!(uos_version("1.2.3-rc.1"), ("1.2.3.0".into(), true));
        assert_eq!(uos_version("1.2.3+abc"), ("1.2.3.0".into(), true));
        assert_eq!(uos_version("1.2.3+2026_01"), ("1.2.3.2026".into(), true));
        assert_eq!(uos_version("1.2.3.4+5"), ("1.2.3.5".into(), true));
    }

    #[test]
    fn default_uos_info_matches_store_json_schema() {
        let rendered = default_uos_info("com.example.demo", "Demo", "1.2.3.4", "amd64");
        let parsed: serde_json::Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(parsed["appid"], "com.example.demo");
        assert_eq!(parsed["name"], "Demo");
        assert_eq!(parsed["version"], "1.2.3.4");
        assert_eq!(parsed["arch"], serde_json::json!(["amd64"]));
        let perms = parsed["permissions"].as_object().unwrap();
        assert_eq!(perms.len(), 9);
        for key in [
            "autostart",
            "notification",
            "trayicon",
            "clipboard",
            "account",
            "bluetooth",
            "camera",
            "audio_record",
            "installed_apps",
        ] {
            assert_eq!(perms.get(key), Some(&serde_json::Value::Bool(false)));
        }
    }

    #[test]
    fn validate_uos_staging_passes_clean_tree_without_warnings() {
        let tmp = valid_staged_root("com.example.demo", "amd64");
        let warnings = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap();
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    }

    #[test]
    fn validate_uos_staging_allows_env_exec_and_quoted_paths() {
        let tmp = valid_staged_root("com.example.demo", "amd64");
        let desktop = tmp
            .path()
            .join("opt/apps/com.example.demo/entries/applications/com.example.demo.desktop");
        write_file(
            &desktop,
            "[Desktop Entry]\nType=Application\nName=Demo\nExec=env GDK_BACKEND=x11 FOO=\"a b\" /opt/apps/com.example.demo/files/demo %U\n",
        );
        assert!(validate_uos_staging(tmp.path(), "com.example.demo", "amd64").is_ok());

        write_file(
            &desktop,
            "[Desktop Entry]\nType=Application\nName=Demo\nExec=\"/opt/apps/com.example.demo/files/my demo\" %U\n",
        );
        assert!(validate_uos_staging(tmp.path(), "com.example.demo", "amd64").is_ok());
    }

    #[test]
    fn validate_uos_staging_rejects_all_error_conditions() {
        // Forbidden top-level usr/
        let tmp = valid_staged_root("com.example.demo", "amd64");
        write_file(&tmp.path().join("usr/bin/demo"), b"x");
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap_err();
        assert!(err.to_string().contains("/usr"), "{err}");

        // Forbidden top-level etc/
        let tmp = valid_staged_root("com.example.demo", "amd64");
        write_file(&tmp.path().join("etc/demo.conf"), b"x");
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap_err();
        assert!(err.to_string().contains("/etc"), "{err}");

        // Forbidden sibling under opt/
        let tmp = valid_staged_root("com.example.demo", "amd64");
        write_file(&tmp.path().join("opt/other/bin"), b"x");
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap_err();
        assert!(err.to_string().contains("/opt/other"), "{err}");

        // Forbidden sibling under opt/apps/
        let tmp = valid_staged_root("com.example.demo", "amd64");
        write_file(&tmp.path().join("opt/apps/com.other.app/x"), b"x");
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap_err();
        assert!(err.to_string().contains("/opt/apps/com.other.app"), "{err}");

        // Empty files/ directory
        let tmp = valid_staged_root("com.example.demo", "amd64");
        std::fs::remove_file(tmp.path().join("opt/apps/com.example.demo/files/demo")).unwrap();
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap_err();
        assert!(err.to_string().contains("files"), "{err}");

        // Invalid JSON in info
        let tmp = valid_staged_root("com.example.demo", "amd64");
        write_file(
            &tmp.path().join("opt/apps/com.example.demo/info"),
            "{not json",
        );
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap_err();
        assert!(err.to_string().contains("valid JSON"), "{err}");

        // Mismatched appid in info
        let tmp = valid_staged_root("com.example.demo", "amd64");
        write_file(
            &tmp.path().join("opt/apps/com.example.demo/info"),
            default_uos_info("com.other.demo", "Demo", "1.2.3.4", "amd64"),
        );
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap_err();
        assert!(err.to_string().contains("appid"), "{err}");

        // Empty version in info
        let tmp = valid_staged_root("com.example.demo", "amd64");
        write_file(
            &tmp.path().join("opt/apps/com.example.demo/info"),
            default_uos_info("com.example.demo", "Demo", "", "amd64"),
        );
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap_err();
        assert!(err.to_string().contains("version"), "{err}");

        // Missing expected arch in info
        let tmp = valid_staged_root("com.example.demo", "amd64");
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "arm64").unwrap_err();
        assert!(err.to_string().contains("arm64"), "{err}");

        // Missing .desktop file
        let tmp = valid_staged_root("com.example.demo", "amd64");
        std::fs::remove_file(
            tmp.path()
                .join("opt/apps/com.example.demo/entries/applications/com.example.demo.desktop"),
        )
        .unwrap();
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap_err();
        assert!(err.to_string().contains(".desktop"), "{err}");

        // Non-UOS Exec= path in .desktop
        let tmp = valid_staged_root("com.example.demo", "amd64");
        write_file(
            &tmp.path()
                .join("opt/apps/com.example.demo/entries/applications/com.example.demo.desktop"),
            "[Desktop Entry]\nType=Application\nName=Demo\nExec=demo %U\n",
        );
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap_err();
        assert!(err.to_string().contains("Exec="), "{err}");

        // Path traversal in Exec=
        let tmp = valid_staged_root("com.example.demo", "amd64");
        write_file(
            &tmp.path()
                .join("opt/apps/com.example.demo/entries/applications/com.example.demo.desktop"),
            "[Desktop Entry]\nType=Application\nName=Demo\nExec=/opt/apps/com.example.demo/../../../usr/bin/demo\n",
        );
        let err = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap_err();
        assert!(err.to_string().contains("Exec="), "{err}");
    }

    #[test]
    fn validate_uos_staging_emits_warnings_for_scripts_and_missing_icons() {
        let tmp = valid_staged_root("com.example.demo", "amd64");
        write_file(&tmp.path().join("DEBIAN/postinst"), "#!/bin/sh\nexit 0\n");
        std::fs::remove_dir_all(tmp.path().join("opt/apps/com.example.demo/entries/icons"))
            .unwrap();

        let warnings = validate_uos_staging(tmp.path(), "com.example.demo", "amd64").unwrap();
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings[0].contains("postinst"), "{warnings:?}");
        assert!(warnings[1].contains("icons"), "{warnings:?}");
    }
}
