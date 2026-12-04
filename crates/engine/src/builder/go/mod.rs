//! Native Go desktop applications (including Fyne, Gio, Wails, Ebitengine,
//! etc.) built with `go build`.
//!
//! Reads `go.mod` to resolve module/app metadata, runs `go build`, and
//! delegates desktop bundle/directory staging to [`crate::builder::desktop_staging`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use fastforge_core::{BuildConfig, BuildError, BuildResult, Platform, ProjectSettings};
use serde_json::{Map, Value};

use crate::builder::desktop_staging::{
    DesktopAppMeta, bool_flag, is_desktop_supported_on_current_platform, normalized_architecture,
    stage_desktop_binary,
};
use crate::builder::xcode::helpers::{extract_optional_str, run};

// ─── GoProject ────────────────────────────────────────────────────────────────

/// Metadata of a Go module project resolved from `go.mod` and optional build
/// arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoProject {
    pub mod_file: PathBuf,
    pub module_path: String,
    pub package: String,
    pub app_name: String,
    pub binary_name: String,
    pub version: String,
}

impl GoProject {
    /// Resolves the Go project from `go.mod` (or `mod-file` / current dir) and
    /// `config`.
    pub fn from_config(config: &BuildConfig) -> Result<Self, BuildError> {
        let mod_file = extract_optional_str(config, "mod-file")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("go.mod"));
        Self::load(&mod_file, config)
    }

    pub fn load(mod_file: &Path, config: &BuildConfig) -> Result<Self, BuildError> {
        let content = std::fs::read_to_string(mod_file).map_err(|e| {
            BuildError::ArtifactNotFound(format!("Failed to read {}: {e}", mod_file.display()))
        })?;
        let module_path = parse_go_mod_module(&content).ok_or_else(|| {
            BuildError::Parse(format!(
                "Could not find `module` directive in {}",
                mod_file.display()
            ))
        })?;

        let package = extract_optional_str(config, "package")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(".")
            .to_string();

        let default_name = derive_app_name(&module_path, &package);
        let binary_name = extract_optional_str(config, "bin")
            .filter(|s| !s.trim().is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| default_name.clone());

        let version = resolve_go_version(config, mod_file.parent().unwrap_or(Path::new(".")));

        Ok(Self {
            mod_file: mod_file.to_path_buf(),
            module_path,
            package,
            app_name: default_name,
            binary_name,
            version,
        })
    }

    pub fn desktop_meta(&self) -> DesktopAppMeta {
        DesktopAppMeta {
            app_name: self.app_name.clone(),
            binary_name: self.binary_name.clone(),
            version: self.version.clone(),
        }
    }
}

/// Parses the `module <path>` directive from `go.mod`.
pub fn parse_go_mod_module(content: &str) -> Option<String> {
    for raw_line in content.lines() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        if let Some(rest) = line.strip_prefix("module")
            && rest.starts_with(char::is_whitespace)
        {
            let module = rest.trim().trim_matches('"').trim();
            if !module.is_empty() {
                return Some(module.to_string());
            }
        }
    }
    None
}

/// Derives a default application/binary name from the `package` path (when a
/// subpackage like `./cmd/myapp` is given) or the last non-version segment of
/// `module_path` (skipping major-version suffixes like `/v2`).
fn derive_app_name(module_path: &str, package: &str) -> String {
    let trimmed_pkg = package.trim().trim_end_matches('/');
    if !trimmed_pkg.is_empty()
        && trimmed_pkg != "."
        && trimmed_pkg != "./"
        && let Some(last) = trimmed_pkg.rsplit('/').next()
        && !last.is_empty()
        && last != "."
        && last != ".."
        && last != "..."
    {
        return last.to_string();
    }

    let mut segments = module_path.split('/').filter(|s| !s.is_empty()).rev();
    if let Some(last) = segments.next() {
        if is_major_version_suffix(last)
            && let Some(prev) = segments.next()
        {
            return prev.to_string();
        }
        return last.to_string();
    }
    "app".to_string()
}

fn is_major_version_suffix(segment: &str) -> bool {
    segment
        .strip_prefix('v')
        .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
}

/// Resolves the Go app version: explicit `version` build argument, else latest
/// git tag (stripping leading `v`), else `"0.1.0"`.
fn resolve_go_version(config: &BuildConfig, project_dir: &Path) -> String {
    if let Some(v) = extract_optional_str(config, "version")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return v.strip_prefix('v').unwrap_or(v).to_string();
    }
    if let Ok(out) = Command::new("git")
        .args(["describe", "--tags", "--abbrev=0"])
        .current_dir(project_dir)
        .output()
        && out.status.success()
    {
        let tag = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let cleaned = tag.strip_prefix('v').unwrap_or(&tag).trim();
        if !cleaned.is_empty() {
            return cleaned.to_string();
        }
    }
    "0.1.0".to_string()
}

// ─── GoAppBuilder ─────────────────────────────────────────────────────────────

/// Builds a native Go desktop application (Fyne, Gio, Wails, Ebitengine, etc.)
/// with `go build` and stages its output for `fastforge_engine::packager`.
#[derive(Default)]
pub struct GoAppBuilder;

impl GoAppBuilder {
    /// Whether `platform` can be built natively with `go build` on this host.
    pub fn is_supported_on_current_platform(platform: Platform) -> bool {
        is_desktop_supported_on_current_platform(platform)
    }

    /// Architecture segment (`arm64` or `x64`) used in the staging path.
    pub fn architecture(config: &BuildConfig) -> &'static str {
        normalized_architecture(extract_optional_str(config, "goarch"))
    }

    /// Staging directory under `build/fastforge/<platform>/<arch>`.
    pub fn staging_directory(platform: Platform, config: &BuildConfig) -> PathBuf {
        PathBuf::from("build")
            .join("fastforge")
            .join(platform.as_str())
            .join(Self::architecture(config))
    }

    /// Computes the `go build` CLI arguments for `project`, `platform`,
    /// `output_bin`, and `config`.
    pub fn build_arguments(
        project: &GoProject,
        platform: Platform,
        output_bin: &Path,
        config: &BuildConfig,
    ) -> Result<Vec<String>, BuildError> {
        let mut args = vec!["build".to_string()];

        if bool_flag(config, "trimpath", true)? {
            args.push("-trimpath".to_string());
        }

        if let Some(tags) = config.arguments.get("tags") {
            match tags {
                Value::String(s) if !s.trim().is_empty() => {
                    args.extend(["-tags".to_string(), s.trim().to_string()]);
                }
                Value::Array(items) => {
                    let joined: Vec<&str> = items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !joined.is_empty() {
                        args.extend(["-tags".to_string(), joined.join(",")]);
                    }
                }
                Value::Null => {}
                other => {
                    return Err(BuildError::InvalidArgument(format!(
                        "`tags` must be a string or array of strings, got {other}"
                    )));
                }
            }
        }

        let mut ldflags = extract_optional_str(config, "ldflags")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if platform == Platform::Windows
            && bool_flag(config, "windows-gui", true)?
            && !ldflags.contains("-H=")
            && !ldflags.contains("-H ")
        {
            if !ldflags.is_empty() {
                ldflags.push(' ');
            }
            ldflags.push_str("-H=windowsgui");
        }
        if !ldflags.is_empty() {
            args.extend(["-ldflags".to_string(), ldflags]);
        }

        if let Some(flags) = config
            .arguments
            .get("extra-flags")
            .and_then(Value::as_array)
        {
            args.extend(flags.iter().filter_map(Value::as_str).map(String::from));
        }

        args.extend(["-o".to_string(), output_bin.display().to_string()]);
        args.push(project.package.clone());

        Ok(args)
    }

    /// Builds the Go project for `platform` and stages its output for
    /// `fastforge_engine::packager`.
    pub fn build(
        &self,
        platform: Platform,
        arguments: Map<String, Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<(BuildResult, GoProject), BuildError> {
        if !matches!(
            platform,
            Platform::MacOS | Platform::Windows | Platform::Linux
        ) {
            return Err(BuildError::UnsupportedPlatform(format!(
                "Go builder currently supports macos, windows, and linux (got `{}`)",
                platform.as_str()
            )));
        }

        if !Self::is_supported_on_current_platform(platform) {
            return Err(BuildError::UnsupportedPlatform(format!(
                "go-{} is not supported on the current platform",
                platform.as_str()
            )));
        }

        let config = BuildConfig::new(arguments);
        let project = GoProject::from_config(&config)?;

        let arch = Self::architecture(&config);
        let raw_dir = PathBuf::from("build")
            .join("fastforge")
            .join("go-bin")
            .join(platform.as_str())
            .join(arch);
        std::fs::create_dir_all(&raw_dir)
            .map_err(|e| BuildError::Io(format!("Failed to create {}: {e}", raw_dir.display())))?;
        let bin_filename = if platform == Platform::Windows {
            format!("{}.exe", project.binary_name)
        } else {
            project.binary_name.clone()
        };
        let compiled_bin = raw_dir.join(bin_filename);

        let go_args = Self::build_arguments(&project, platform, &compiled_bin, &config)?;

        let start = Instant::now();
        let mut cmd = Command::new("go");
        cmd.args(&go_args);
        if let Some(env) = &environment {
            cmd.envs(env);
        }
        if let Some(goos) = extract_optional_str(&config, "goos") {
            cmd.env("GOOS", goos);
        }
        if let Some(goarch) = extract_optional_str(&config, "goarch") {
            cmd.env("GOARCH", goarch);
        }
        if config.arguments.contains_key("cgo") {
            let enabled = bool_flag(&config, "cgo", true)?;
            cmd.env("CGO_ENABLED", if enabled { "1" } else { "0" });
        }
        run(&mut cmd)?;

        if !compiled_bin.is_file() {
            return Err(BuildError::ArtifactNotFound(format!(
                "Compiled Go binary not found at {}",
                compiled_bin.display()
            )));
        }

        let settings = ProjectSettings::load().unwrap_or_default();
        let staging_dir = Self::staging_directory(platform, &config);
        let meta = project.desktop_meta();

        let output_files = stage_desktop_binary(
            platform,
            &meta,
            &compiled_bin,
            &staging_dir,
            &config,
            &settings,
            environment.as_ref(),
        )?;

        let result = BuildResult {
            config,
            output_directory: staging_dir,
            output_files,
            duration_ms: start.elapsed().as_millis(),
            platform,
            target: Some(format!("{}-go", platform.as_str())),
        };
        Ok((result, project))
    }
}

// ─── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_go_mod_module_and_derives_app_name() {
        let go_mod = r#"
// sample module
module github.com/example/fyne-notes/v2

go 1.24
"#;
        assert_eq!(
            parse_go_mod_module(go_mod).as_deref(),
            Some("github.com/example/fyne-notes/v2")
        );
        assert_eq!(
            derive_app_name("github.com/example/fyne-notes/v2", "."),
            "fyne-notes"
        );
        assert_eq!(
            derive_app_name("github.com/example/monorepo", "./cmd/desktop-app"),
            "desktop-app"
        );
    }

    #[test]
    fn builds_go_arguments_with_windows_gui_and_tags() {
        let project = GoProject {
            mod_file: PathBuf::from("go.mod"),
            module_path: "github.com/example/my-app".into(),
            package: "./cmd/my-app".into(),
            app_name: "my-app".into(),
            binary_name: "my-app".into(),
            version: "1.0.0".into(),
        };

        let mut args = Map::new();
        args.insert("tags".into(), json!(["production", "desktop"]));
        args.insert("ldflags".into(), json!("-s -w"));
        let config = BuildConfig::new(args);

        let win = GoAppBuilder::build_arguments(
            &project,
            Platform::Windows,
            Path::new("out/my-app.exe"),
            &config,
        )
        .unwrap();
        assert_eq!(
            win,
            vec![
                "build",
                "-trimpath",
                "-tags",
                "production,desktop",
                "-ldflags",
                "-s -w -H=windowsgui",
                "-o",
                "out/my-app.exe",
                "./cmd/my-app",
            ]
        );

        let mac = GoAppBuilder::build_arguments(
            &project,
            Platform::MacOS,
            Path::new("out/my-app"),
            &config,
        )
        .unwrap();
        assert_eq!(
            mac,
            vec![
                "build",
                "-trimpath",
                "-tags",
                "production,desktop",
                "-ldflags",
                "-s -w",
                "-o",
                "out/my-app",
                "./cmd/my-app",
            ]
        );
    }
}
