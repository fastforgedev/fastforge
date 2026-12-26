use std::path::{Path, PathBuf};
use std::process::Command;

use fastforge_core::{AppPackager, PackageConfig, PackageError, PackageResult, Platform};

use super::common::{FormatVariables, RawPackaging, render_desktop_entry, var};
use super::staging::{self, Contents, Layout};

/// Builds a Linux Snap package (`.snap`) with `snapcraft`.
///
/// The application is staged into a temporary Snapcraft project directory:
/// `usr/lib/<binary>`, `usr/bin/<binary>`, and desktop metadata in `usr/share/`.
/// By default Fastforge generates `snap/snapcraft.yaml` using the `dump` plugin
/// on `core22` (with the `gnome` extension under `strict` confinement).
/// Placing a `snapcraft.yaml` (or `snapcraft.yml`) in
/// `.fastforge/packaging/linux/snap/` replaces the generated manifest and is
/// rendered with Fastforge's packaging variables.
///
/// Requires `snapcraft`.
pub struct LinuxSnapPackager;

const DEFAULT_BASE: &str = "core22";
const DEFAULT_CONFINEMENT: &str = "strict";
const DEFAULT_GRADE: &str = "stable";
const DEFAULT_EXTENSIONS: &str = "gnome";
const DEFAULT_PLUGS: &str = "network,opengl";
const MAX_SUMMARY_CHARS: usize = 78;

fn run(cmd: &mut Command) -> Result<(), PackageError> {
    let program = cmd.get_program().to_string_lossy().to_string();
    let out = cmd
        .output()
        .map_err(|e| PackageError::MissingTool(format!("{}: {}", program, e)))?;
    if !out.status.success() {
        return Err(PackageError::CommandFailed {
            command: program,
            stderr: format!(
                "{}\n{}",
                String::from_utf8_lossy(&out.stderr).trim(),
                String::from_utf8_lossy(&out.stdout).trim()
            )
            .trim()
            .to_string(),
        });
    }
    Ok(())
}

/// Normalizes a binary or project name into a Snap Store compatible default
/// package name (lowercase ASCII letters, digits, and single hyphens).
pub(crate) fn default_snap_name(binary_name: &str) -> String {
    let mut out = String::new();
    let mut prev_hyphen = false;
    for ch in binary_name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_hyphen = false;
        } else if !prev_hyphen && !out.is_empty() {
            out.push('-');
            prev_hyphen = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Snap names must be 1–40 characters of `[a-z0-9-]`, contain at least one
/// lowercase letter, must not start or end with `-`, and must not contain `--`.
pub(crate) fn validate_snap_name(name: &str) -> Result<(), PackageError> {
    let valid = !name.is_empty()
        && name.len() <= 40
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name.chars().any(|c| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if valid {
        Ok(())
    } else {
        Err(PackageError::General(format!(
            "`{name}` is not a valid Snap package name. Snap names must be 1-40 lowercase ASCII letters, digits, or single hyphens, contain at least one letter, and not start or end with `-`. Set `project.package_name` in .fastforge/config.yaml."
        )))
    }
}

/// Snap versions are 1–32 characters of `[A-Za-z0-9.+:~-]` and must start with
/// an alphanumeric character.
pub(crate) fn normalize_snap_version(version: &str) -> String {
    let mut normalized: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | ':' | '~' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if normalized.len() > 32 {
        normalized.truncate(32);
    }
    if normalized.is_empty() {
        "0.1.0".to_string()
    } else {
        normalized
    }
}

fn yaml_single_quoted(value: &str) -> String {
    let cleaned = value.replace(['\r', '\n'], " ");
    format!("'{}'", cleaned.trim().replace('\'', "''"))
}

fn truncate_summary(value: &str) -> String {
    let single_line: String = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for ch in single_line.chars() {
        if out.chars().count() >= MAX_SUMMARY_CHARS {
            break;
        }
        out.push(ch);
    }
    out.trim().to_string()
}

fn parse_csv_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    trimmed
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

struct SnapManifestOptions<'a> {
    name: &'a str,
    version: &'a str,
    title: Option<&'a str>,
    summary: &'a str,
    description: &'a str,
    base: &'a str,
    confinement: &'a str,
    grade: &'a str,
    license: Option<&'a str>,
    website: Option<&'a str>,
    icon_rel_path: Option<&'a str>,
    binary_name: &'a str,
    app_id: &'a str,
    extensions: Vec<String>,
    plugs: Vec<String>,
}

fn render_default_snapcraft_yaml(opts: &SnapManifestOptions<'_>) -> String {
    let mut lines = vec![
        format!("name: {}", opts.name),
        format!("base: {}", opts.base),
        format!("version: {}", yaml_single_quoted(opts.version)),
    ];
    if let Some(title) = opts.title.filter(|s| !s.trim().is_empty()) {
        lines.push(format!("title: {}", yaml_single_quoted(title)));
    }
    let summary = truncate_summary(opts.summary);
    let summary = if summary.is_empty() {
        opts.name.to_string()
    } else {
        summary
    };
    lines.push(format!("summary: {}", yaml_single_quoted(&summary)));
    lines.push("description: |".to_string());
    let desc_text = if opts.description.trim().is_empty() {
        summary.as_str()
    } else {
        opts.description.trim()
    };
    for desc_line in desc_text.lines() {
        if desc_line.trim().is_empty() {
            lines.push(String::new());
        } else {
            lines.push(format!("  {desc_line}"));
        }
    }
    lines.push(format!("grade: {}", opts.grade));
    lines.push(format!("confinement: {}", opts.confinement));

    if let Some(license) = opts.license.filter(|s| !s.trim().is_empty()) {
        lines.push(format!("license: {}", yaml_single_quoted(license)));
    }
    if let Some(website) = opts.website.filter(|s| !s.trim().is_empty()) {
        lines.push(format!("website: {}", yaml_single_quoted(website)));
    }
    if let Some(icon) = opts.icon_rel_path.filter(|s| !s.trim().is_empty()) {
        lines.push(format!("icon: {}", yaml_single_quoted(icon)));
    }

    lines.push(String::new());
    lines.push("apps:".to_string());
    lines.push(format!("  {}:", opts.name));
    lines.push(format!("    command: bin/{}", opts.binary_name));
    lines.push(format!(
        "    desktop: share/applications/{}.desktop",
        opts.app_id
    ));

    // Classic snaps cannot declare extensions or plugs in Snapcraft.
    if opts.confinement != "classic" {
        if !opts.extensions.is_empty() {
            lines.push("    extensions:".to_string());
            for ext in &opts.extensions {
                lines.push(format!("      - {ext}"));
            }
        }
        if !opts.plugs.is_empty() {
            lines.push("    plugs:".to_string());
            for plug in &opts.plugs {
                lines.push(format!("      - {plug}"));
            }
        }
    }

    lines.push(String::new());
    lines.push("parts:".to_string());
    lines.push(format!("  {}:", opts.name));
    lines.push("    plugin: dump".to_string());
    lines.push("    source: usr".to_string());

    lines.join("\n") + "\n"
}

fn default_desktop(config: &PackageConfig, raw: &RawPackaging) -> String {
    let variables = raw.variables();
    render_desktop_entry(&[
        ("Type", Some("Application".to_string())),
        (
            "Name",
            var(variables, "APP_DISPLAY_NAME").or_else(|| Some(config.app_name.clone())),
        ),
        ("Comment", var(variables, "APP_DESCRIPTION")),
        ("Exec", Some(format!("{} %U", config.app_binary_name))),
        ("Icon", Some(raw.app_id().to_string())),
        ("Categories", Some("Utility;".to_string())),
        ("StartupWMClass", Some(raw.app_id().to_string())),
    ])
}

/// Finds the largest staged icon under `root/usr/share/icons/hicolor`, returned
/// as a path relative to `root` (e.g. `usr/share/icons/hicolor/256x256/apps/<id>.png`).
fn staged_icon_rel_path(root: &Path, app_id: &str) -> Option<String> {
    let hicolor = root.join("usr/share/icons/hicolor");
    let candidates = [
        format!("scalable/apps/{app_id}.svg"),
        format!("512x512/apps/{app_id}.png"),
        format!("256x256/apps/{app_id}.png"),
        format!("128x128/apps/{app_id}.png"),
        format!("64x64/apps/{app_id}.png"),
        format!("48x48/apps/{app_id}.png"),
    ];
    candidates.into_iter().find_map(|rel| {
        if hicolor.join(&rel).is_file() {
            Some(format!("usr/share/icons/hicolor/{rel}"))
        } else {
            None
        }
    })
}

/// Returns the user's raw `snapcraft.yaml` / `snapcraft.yml` template if present
/// under `.fastforge/packaging/linux/snap/`.
fn custom_snapcraft_template(raw: &RawPackaging) -> Result<Option<PathBuf>, PackageError> {
    let yaml = raw.file(&["snapcraft.yaml"]);
    let yml = raw.file(&["snapcraft.yml"]);
    let nested_yaml = raw.file(&["snap/snapcraft.yaml"]);
    let nested_yml = raw.file(&["snap/snapcraft.yml"]);

    let matches: Vec<PathBuf> = [yaml, yml, nested_yaml, nested_yml]
        .into_iter()
        .flatten()
        .collect();
    match matches.len() {
        0 => Ok(None),
        1 => Ok(matches.into_iter().next()),
        _ => Err(PackageError::General(
            "Several Snapcraft manifests found in .fastforge/packaging/linux/snap/; keep one `snapcraft.yaml`."
                .into(),
        )),
    }
}

fn is_truthy(val: &str) -> bool {
    matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Constructs `snapcraft` CLI arguments based on environment/config settings.
fn snapcraft_arguments(output_file: &Path, lookup: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut args = Vec::new();
    let destructive = lookup("SNAP_DESTRUCTIVE_MODE").is_some_and(|v| is_truthy(&v))
        || lookup("SNAPCRAFT_BUILD_ENVIRONMENT")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("host"));
    let use_lxd = lookup("SNAP_USE_LXD").is_some_and(|v| is_truthy(&v));

    if destructive {
        args.push("--destructive-mode".to_string());
    } else if use_lxd {
        args.push("--use-lxd".to_string());
    }

    if let Some(extra) = lookup("SNAPCRAFT_ARGS") {
        for token in extra.split_whitespace() {
            if !token.is_empty() {
                args.push(token.to_string());
            }
        }
    }

    args.push("--output".to_string());
    args.push(output_file.display().to_string());
    args
}

/// Fallback finder if `snapcraft` emitted a `<name>_<version>_<arch>.snap` in
/// the working directory rather than at `--output`.
fn find_produced_snap(root: &Path) -> Result<Option<PathBuf>, PackageError> {
    let mut snaps = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        if path.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("snap"))
        {
            snaps.push(path);
        }
    }
    snaps.sort();
    Ok(snaps.into_iter().next())
}

impl AppPackager for LinuxSnapPackager {
    fn name(&self) -> &str {
        "snap"
    }

    fn platform(&self) -> Platform {
        Platform::Linux
    }

    fn package_format(&self) -> &str {
        "snap"
    }

    #[cfg(not(target_os = "linux"))]
    fn is_supported_on_current_platform(&self) -> bool {
        false
    }

    fn package(&self, config: &PackageConfig) -> Result<PackageResult, PackageError> {
        let pkg_dir = config.packaging_dir()?;
        let output_file = config.output_file()?;
        let abs_output = std::path::absolute(&output_file)?;
        if let Some(parent) = abs_output.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let binary_name = &config.app_binary_name;
        let layout = Layout::flatpak(binary_name);
        let root = std::path::absolute(&pkg_dir)?;
        let app_tree = root.join("usr");
        let snap_version = normalize_snap_version(&config.app_version);

        let raw = RawPackaging::load(
            config,
            "snap",
            FormatVariables {
                package_name: None,
                default_package_name: default_snap_name(binary_name),
                package_version: snap_version.clone(),
                package_arch: super::common::deb_architecture().to_string(),
                install_dir: Some(format!(
                    "/snap/{}/current/lib/{}",
                    default_snap_name(binary_name),
                    binary_name
                )),
                display_name: None,
                packaging_dir: &app_tree,
                output_file: &abs_output,
                extra: vec![],
            },
        )?;

        let result = (|| {
            let variables = raw.variables();
            let package_name =
                var(variables, "PACKAGE_NAME").unwrap_or_else(|| default_snap_name(binary_name));
            validate_snap_name(&package_name)?;

            staging::stage(
                &raw,
                config,
                &root,
                &layout,
                Contents {
                    icon: raw.icon(None),
                    metainfo: None,
                },
                || default_desktop(config, &raw),
            )?;

            let bin = app_tree.join("bin");
            std::fs::create_dir_all(&bin)?;
            staging::symlink(
                &format!("../lib/{0}/{0}", binary_name),
                &bin.join(binary_name),
            )?;

            let lookup = |key: &str| var(raw.variables(), key).or_else(|| config.env_var(key));

            let snap_dir = root.join("snap");
            std::fs::create_dir_all(&snap_dir)?;
            let manifest_dest = snap_dir.join("snapcraft.yaml");

            match custom_snapcraft_template(&raw)? {
                Some(src) => {
                    std::fs::write(&manifest_dest, raw.render(&src)?)?;
                }
                None => {
                    let base = lookup("SNAP_BASE").unwrap_or_else(|| DEFAULT_BASE.to_string());
                    let confinement = lookup("SNAP_CONFINEMENT")
                        .unwrap_or_else(|| DEFAULT_CONFINEMENT.to_string());
                    let grade = lookup("SNAP_GRADE").unwrap_or_else(|| DEFAULT_GRADE.to_string());
                    let extensions = parse_csv_list(
                        &lookup("SNAP_EXTENSIONS")
                            .unwrap_or_else(|| DEFAULT_EXTENSIONS.to_string()),
                    );
                    let plugs = parse_csv_list(
                        &lookup("SNAP_PLUGS").unwrap_or_else(|| DEFAULT_PLUGS.to_string()),
                    );
                    let display_name = var(variables, "APP_DISPLAY_NAME");
                    let description = var(variables, "APP_DESCRIPTION")
                        .or_else(|| display_name.clone())
                        .unwrap_or_else(|| config.app_name.clone());
                    let summary = var(variables, "SNAP_SUMMARY")
                        .or_else(|| var(variables, "APP_DESCRIPTION"))
                        .or_else(|| display_name.clone())
                        .unwrap_or_else(|| config.app_name.clone());
                    let license = var(variables, "APP_LICENSE");
                    let website = var(variables, "APP_HOMEPAGE");
                    let icon_rel = staged_icon_rel_path(&root, raw.app_id());

                    let yaml = render_default_snapcraft_yaml(&SnapManifestOptions {
                        name: &package_name,
                        version: &snap_version,
                        title: display_name.as_deref(),
                        summary: &summary,
                        description: &description,
                        base: &base,
                        confinement: &confinement,
                        grade: &grade,
                        license: license.as_deref(),
                        website: website.as_deref(),
                        icon_rel_path: icon_rel.as_deref(),
                        binary_name,
                        app_id: raw.app_id(),
                        extensions,
                        plugs,
                    });
                    std::fs::write(&manifest_dest, yaml)?;
                }
            }

            let snapcraft_bin = lookup("SNAPCRAFT_BIN").unwrap_or_else(|| "snapcraft".to_string());
            let args = snapcraft_arguments(&abs_output, lookup);
            let mut cmd = Command::new(&snapcraft_bin);
            cmd.current_dir(&root).args(&args);
            raw.apply_env(&mut cmd);
            run(&mut cmd)?;

            if !abs_output.is_file() {
                if let Some(found) = find_produced_snap(&root)? {
                    std::fs::copy(&found, &abs_output)?;
                } else {
                    return Err(PackageError::NotFound(format!(
                        "snapcraft succeeded but no `.snap` artifact was found at {}",
                        abs_output.display()
                    )));
                }
            }
            Ok(())
        })();

        std::fs::remove_dir_all(&pkg_dir).ok();
        result?;
        config.resolve_result(output_file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_names_follow_store_rules() {
        assert_eq!(default_snap_name("hello_world"), "hello-world");
        assert_eq!(default_snap_name("My__App!"), "my-app");

        for ok in ["hello", "hello-world", "app2", "a-b-c-1"] {
            assert!(validate_snap_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "12345",
            "Hello",
            "-hello",
            "hello-",
            "hello--world",
            "hello_world",
            &"a".repeat(41),
        ] {
            assert!(validate_snap_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn generated_snapcraft_yaml_is_valid_and_respects_overrides() {
        let long_summary = "A".repeat(120);
        let yaml = render_default_snapcraft_yaml(&SnapManifestOptions {
            name: "hello-world",
            version: "1.2.3+4",
            title: Some("Hello World"),
            summary: &long_summary,
            description: "First line\nSecond line",
            base: "core24",
            confinement: "strict",
            grade: "stable",
            license: Some("MIT"),
            website: Some("https://example.com"),
            icon_rel_path: Some("usr/share/icons/hicolor/256x256/apps/com.example.App.png"),
            binary_name: "hello_world",
            app_id: "com.example.App",
            extensions: vec!["gnome".to_string()],
            plugs: vec!["network".to_string(), "opengl".to_string()],
        });

        let parsed: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(parsed["name"], "hello-world");
        assert_eq!(parsed["base"], "core24");
        assert_eq!(parsed["version"], "1.2.3+4");
        assert_eq!(parsed["summary"].as_str().unwrap().chars().count(), 78);
        assert_eq!(parsed["confinement"], "strict");
        assert_eq!(parsed["apps"]["hello-world"]["command"], "bin/hello_world");
        assert_eq!(
            parsed["apps"]["hello-world"]["desktop"],
            "share/applications/com.example.App.desktop"
        );
        assert_eq!(parsed["apps"]["hello-world"]["extensions"][0], "gnome");
        assert!(parsed["apps"]["hello_world"].is_null());
        assert_eq!(parsed["parts"]["hello-world"]["plugin"], "dump");
        assert_eq!(parsed["parts"]["hello-world"]["source"], "usr");
        assert!(parsed["parts"]["hello_world"].is_null());

        // Classic confinement must omit extensions and plugs.
        let classic = render_default_snapcraft_yaml(&SnapManifestOptions {
            name: "cli-tool",
            version: "2.0.0",
            title: None,
            summary: "CLI utility",
            description: "CLI utility",
            base: "core22",
            confinement: "classic",
            grade: "devel",
            license: None,
            website: None,
            icon_rel_path: None,
            binary_name: "cli_tool",
            app_id: "com.example.Cli",
            extensions: vec!["gnome".to_string()],
            plugs: vec!["network".to_string()],
        });
        let classic_parsed: serde_yaml::Value = serde_yaml::from_str(&classic).unwrap();
        assert_eq!(classic_parsed["confinement"], "classic");
        assert_eq!(
            classic_parsed["apps"]["cli-tool"]["command"],
            "bin/cli_tool"
        );
        assert!(classic_parsed["apps"]["cli-tool"]["extensions"].is_null());
        assert!(classic_parsed["apps"]["cli-tool"]["plugs"].is_null());
    }

    #[test]
    fn snapcraft_cli_arguments_honor_mode_and_output() {
        let out = Path::new("/tmp/dist/hello.snap");
        let args = snapcraft_arguments(out, |k| match k {
            "SNAP_DESTRUCTIVE_MODE" => Some("true".to_string()),
            "SNAPCRAFT_ARGS" => Some("--verbosity=verbose --enable-experimental-extensions".into()),
            _ => None,
        });
        assert_eq!(
            args,
            vec![
                "--destructive-mode",
                "--verbosity=verbose",
                "--enable-experimental-extensions",
                "--output",
                "/tmp/dist/hello.snap",
            ]
        );

        let lxd_args = snapcraft_arguments(out, |k| match k {
            "SNAP_USE_LXD" => Some("1".to_string()),
            _ => None,
        });
        assert_eq!(
            lxd_args,
            vec!["--use-lxd", "--output", "/tmp/dist/hello.snap"]
        );
    }

    #[test]
    fn custom_snapcraft_yaml_template_is_rendered_with_variables() {
        let tmp = tempfile::tempdir().unwrap();
        let snap_dir = tmp.path().join(".fastforge/packaging/linux/snap");
        std::fs::create_dir_all(&snap_dir).unwrap();
        std::fs::write(
            snap_dir.join("snapcraft.yaml"),
            "name: ${PACKAGE_NAME}\nversion: '${PACKAGE_VERSION}'\napps:\n  ${PACKAGE_NAME}:\n    command: bin/${APP_BINARY_NAME}\n",
        )
        .unwrap();

        let config = PackageConfig {
            app_name: "my_app".into(),
            app_binary_name: "my_app".into(),
            app_version: "3.1.4+7".into(),
            build_mode: "release".into(),
            platform: Platform::Linux,
            flavor: None,
            channel: None,
            artifact_name: None,
            package_format: "snap".into(),
            is_installer: false,
            build_output_dir: tmp.path().join("bundle"),
            build_output_files: vec![],
            output_dir: tmp.path().join("dist"),
            packaging_root: Some(tmp.path().join(".fastforge/packaging/linux")),
            environment: Default::default(),
        };

        let raw = RawPackaging::load_from(
            snap_dir,
            fastforge_core::ProjectSettings::default(),
            &config,
            FormatVariables {
                package_name: None,
                default_package_name: default_snap_name("my_app"),
                package_version: normalize_snap_version("3.1.4+7"),
                package_arch: "amd64".into(),
                install_dir: None,
                display_name: None,
                packaging_dir: &tmp.path().join("stage/usr"),
                output_file: &tmp.path().join("dist/my_app.snap"),
                extra: vec![],
            },
        )
        .unwrap();

        let template = custom_snapcraft_template(&raw).unwrap().unwrap();
        let rendered = raw.render(&template).unwrap();
        let parsed: serde_yaml::Value = serde_yaml::from_str(&rendered).unwrap();
        assert_eq!(parsed["name"], "my-app");
        assert_eq!(parsed["version"], "3.1.4+7");
        assert_eq!(parsed["apps"]["my-app"]["command"], "bin/my_app");
    }
}
