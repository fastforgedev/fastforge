//! Python desktop applications packaged into standalone native bundles via
//! **PyInstaller** (`--onedir`) or **Nuitka** (`--standalone`).
//!
//! Detects `pyproject.toml` or `setup.py`, resolves metadata and entry point,
//! runs PyInstaller or Nuitka, and stages the standalone output via
//! [`crate::builder::desktop_staging`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use fastforge_core::{BuildConfig, BuildError, BuildResult, Platform, ProjectSettings};
use serde_json::{Map, Value};

use crate::builder::desktop_staging::{
    DesktopAppMeta, bool_flag, is_desktop_supported_on_current_platform, normalized_architecture,
    stage_desktop_directory,
};
use crate::builder::xcode::helpers::{extract_optional_str, run};

/// Returns `true` when `dir` contains a Python project manifest (`pyproject.toml` or `setup.py`).
pub fn is_python_project(dir: &Path) -> bool {
    dir.join("pyproject.toml").is_file() || dir.join("setup.py").is_file()
}

/// Bundling backend used to compile a Python desktop app into a standalone directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PythonBackend {
    PyInstaller,
    Nuitka,
}

impl PythonBackend {
    pub fn parse(raw: &str) -> Result<Self, BuildError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pyinstaller" => Ok(Self::PyInstaller),
            "nuitka" => Ok(Self::Nuitka),
            other => Err(BuildError::InvalidArgument(format!(
                "Unsupported Python builder backend `{other}` (expected `pyinstaller` or `nuitka`)"
            ))),
        }
    }
}

/// Metadata resolved from `pyproject.toml` / `setup.py` and build arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonProject {
    pub root_dir: PathBuf,
    pub app_name: String,
    pub binary_name: String,
    pub version: String,
    pub entry: PathBuf,
    pub backend: PythonBackend,
}

impl PythonProject {
    pub fn from_config(config: &BuildConfig) -> Result<Self, BuildError> {
        let root_dir = if let Some(pyproject) = extract_optional_str(config, "pyproject") {
            Path::new(pyproject)
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        } else {
            PathBuf::from(".")
        };
        Self::load(&root_dir, config)
    }

    pub fn load(root_dir: &Path, config: &BuildConfig) -> Result<Self, BuildError> {
        let pyproject_path = extract_optional_str(config, "pyproject")
            .map(PathBuf::from)
            .unwrap_or_else(|| root_dir.join("pyproject.toml"));
        let setup_py_path = root_dir.join("setup.py");

        let (parsed_name, parsed_version, parsed_backend) = if pyproject_path.is_file() {
            let content = std::fs::read_to_string(&pyproject_path).map_err(|e| {
                BuildError::ArtifactNotFound(format!(
                    "Failed to read {}: {e}",
                    pyproject_path.display()
                ))
            })?;
            parse_pyproject_toml(&content)
        } else if setup_py_path.is_file() {
            let content = std::fs::read_to_string(&setup_py_path).map_err(|e| {
                BuildError::ArtifactNotFound(format!(
                    "Failed to read {}: {e}",
                    setup_py_path.display()
                ))
            })?;
            let (name, version) = parse_setup_py(&content);
            (name, version, None)
        } else if extract_optional_str(config, "entry").is_none()
            && extract_optional_str(config, "spec").is_none()
        {
            return Err(BuildError::ArtifactNotFound(format!(
                "No pyproject.toml or setup.py found in {}",
                root_dir.display()
            )));
        } else {
            (None, None, None)
        };

        let fallback_name = root_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty() && n != ".")
            .unwrap_or_else(|| "app".to_string());

        let app_name = extract_optional_str(config, "app-name")
            .map(ToOwned::to_owned)
            .or(parsed_name)
            .unwrap_or(fallback_name);
        let binary_name = extract_optional_str(config, "bin")
            .or_else(|| extract_optional_str(config, "name"))
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| app_name.clone());
        let version = extract_optional_str(config, "version")
            .map(|v| v.trim().strip_prefix('v').unwrap_or(v.trim()).to_string())
            .or(parsed_version)
            .unwrap_or_else(|| "0.1.0".to_string());

        let backend = match extract_optional_str(config, "backend") {
            Some(raw) => PythonBackend::parse(raw)?,
            None => parsed_backend.unwrap_or(PythonBackend::PyInstaller),
        };

        let entry = resolve_entry_script(root_dir, &app_name, config)?;

        Ok(Self {
            root_dir: root_dir.to_path_buf(),
            app_name,
            binary_name,
            version,
            entry,
            backend,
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

/// Parses `name`, `version`, and backend hint (`nuitka` / `pyinstaller`) from `pyproject.toml`.
pub fn parse_pyproject_toml(
    content: &str,
) -> (Option<String>, Option<String>, Option<PythonBackend>) {
    let mut section = String::new();
    let mut project_name = None;
    let mut project_version = None;
    let mut poetry_name = None;
    let mut poetry_version = None;
    let mut backend_hint = None;

    for raw_line in content.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }

        if let Some((key, val)) = line.split_once('=') {
            let key = key.trim();
            let unquoted = val.trim().trim_matches('"').trim_matches('\'').trim();
            match (section.as_str(), key) {
                ("project", "name") if !unquoted.is_empty() => {
                    project_name = Some(unquoted.to_string());
                }
                ("project", "version") if !unquoted.is_empty() => {
                    project_version = Some(unquoted.to_string());
                }
                ("tool.poetry", "name") if !unquoted.is_empty() => {
                    poetry_name = Some(unquoted.to_string());
                }
                ("tool.poetry", "version") if !unquoted.is_empty() => {
                    poetry_version = Some(unquoted.to_string());
                }
                ("tool.fastforge.python", "backend") => {
                    backend_hint = PythonBackend::parse(unquoted).ok();
                }
                _ => {}
            }
        }
    }

    if backend_hint.is_none() {
        let lower = content.to_ascii_lowercase();
        let has_nuitka = lower.contains("nuitka");
        let has_pyinstaller = lower.contains("pyinstaller");
        if has_nuitka && !has_pyinstaller {
            backend_hint = Some(PythonBackend::Nuitka);
        } else if has_pyinstaller {
            backend_hint = Some(PythonBackend::PyInstaller);
        }
    }

    (
        project_name.or(poetry_name),
        project_version.or(poetry_version),
        backend_hint,
    )
}

fn parse_setup_py(content: &str) -> (Option<String>, Option<String>) {
    let extract_kw = |key: &str| {
        for raw_line in content.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if let Some(rest) = line.strip_prefix(key) {
                let rest = rest.trim_start();
                if let Some(after_eq) = rest.strip_prefix('=') {
                    let val = after_eq
                        .trim()
                        .trim_end_matches(',')
                        .trim()
                        .trim_matches('"')
                        .trim_matches('\'');
                    if !val.is_empty() {
                        return Some(val.to_string());
                    }
                }
            }
        }
        None
    };
    (extract_kw("name"), extract_kw("version"))
}

fn resolve_entry_script(
    root_dir: &Path,
    app_name: &str,
    config: &BuildConfig,
) -> Result<PathBuf, BuildError> {
    if let Some(spec) = extract_optional_str(config, "spec") {
        return Ok(PathBuf::from(spec));
    }
    if let Some(entry) =
        extract_optional_str(config, "entry").or_else(|| extract_optional_str(config, "entrypoint"))
    {
        return Ok(PathBuf::from(entry));
    }

    let pkg_slug = app_name.replace('-', "_");
    let candidates = [
        root_dir.join("main.py"),
        root_dir.join("app.py"),
        root_dir.join("src").join("main.py"),
        root_dir.join(&pkg_slug).join("__main__.py"),
        root_dir.join("src").join(&pkg_slug).join("__main__.py"),
    ];
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }

    Err(BuildError::InvalidArgument(
        "Unable to detect Python entry script (tried main.py, app.py, src/main.py, <pkg>/__main__.py). Pass `entry` in build-args."
            .to_string(),
    ))
}

/// Resolves the Python interpreter to invoke (`python` build-arg -> project
/// `.venv` -> `VIRTUAL_ENV` -> `python3` / `python`).
pub fn resolve_python_executable(
    root_dir: &Path,
    config: &BuildConfig,
    environment: Option<&HashMap<String, String>>,
) -> String {
    if let Some(explicit) = extract_optional_str(config, "python") {
        return explicit.to_string();
    }
    let venv_candidates = [
        root_dir.join(".venv/Scripts/python.exe"),
        root_dir.join(".venv/bin/python"),
        root_dir.join("venv/Scripts/python.exe"),
        root_dir.join("venv/bin/python"),
    ];
    for candidate in venv_candidates {
        if candidate.is_file() {
            return candidate.display().to_string();
        }
    }
    let venv_env = environment
        .and_then(|e| e.get("VIRTUAL_ENV"))
        .cloned()
        .or_else(|| std::env::var("VIRTUAL_ENV").ok());
    if let Some(venv) = venv_env.filter(|s| !s.trim().is_empty()) {
        for rel in ["Scripts/python.exe", "bin/python"] {
            let p = Path::new(&venv).join(rel);
            if p.is_file() {
                return p.display().to_string();
            }
        }
    }
    if cfg!(windows) {
        "python".to_string()
    } else {
        "python3".to_string()
    }
}

/// Builds a Python desktop application with PyInstaller or Nuitka and stages
/// its standalone output for `fastforge_engine::packager`.
#[derive(Default)]
pub struct PythonAppBuilder;

impl PythonAppBuilder {
    pub fn is_supported_on_current_platform(platform: Platform) -> bool {
        is_desktop_supported_on_current_platform(platform)
    }

    pub fn architecture(config: &BuildConfig) -> &'static str {
        normalized_architecture(extract_optional_str(config, "arch"))
    }

    pub fn staging_directory(platform: Platform, config: &BuildConfig) -> PathBuf {
        PathBuf::from("build")
            .join("fastforge")
            .join(platform.as_str())
            .join(Self::architecture(config))
    }

    /// Computes the `python -m PyInstaller ...` CLI arguments.
    pub fn pyinstaller_arguments(
        project: &PythonProject,
        platform: Platform,
        dist_dir: &Path,
        work_dir: &Path,
        config: &BuildConfig,
        settings: &ProjectSettings,
    ) -> Result<Vec<String>, BuildError> {
        let mut args = vec![
            "-m".to_string(),
            "PyInstaller".to_string(),
            "--noconfirm".to_string(),
            "--clean".to_string(),
            "--distpath".to_string(),
            dist_dir.display().to_string(),
            "--workpath".to_string(),
            work_dir.display().to_string(),
        ];

        // When using a `.spec` file directly, PyInstaller forbids flags that
        // modify spec generation (`--onedir`, `--name`, `--windowed`, etc.).
        let is_spec = project
            .entry
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("spec"));
        if !is_spec {
            args.push("--onedir".to_string());
            args.extend(["--name".to_string(), project.binary_name.clone()]);
            args.extend(["--specpath".to_string(), work_dir.display().to_string()]);

            if !bool_flag(config, "console", false)? {
                args.push("--windowed".to_string());
            }

            if let Some(icon) = extract_optional_str(config, "icon")
                .or(settings.icon.as_deref())
                .filter(|s| !s.trim().is_empty())
            {
                args.extend(["--icon".to_string(), icon.to_string()]);
            }

            let data_sep = if platform == Platform::Windows {
                ';'
            } else {
                ':'
            };
            for item in extract_string_array(config, "add-data")? {
                let normalized = normalize_data_pair(&item, data_sep);
                args.extend(["--add-data".to_string(), normalized]);
            }
            for imp in extract_string_array(config, "hidden-imports")? {
                args.extend(["--hidden-import".to_string(), imp]);
            }
            for pkg in extract_string_array(config, "collect-all")? {
                args.extend(["--collect-all".to_string(), pkg]);
            }
        }

        args.extend(extract_string_array(config, "extra-flags")?);
        args.push(project.entry.display().to_string());
        Ok(args)
    }

    /// Computes the `python -m nuitka ...` CLI arguments.
    pub fn nuitka_arguments(
        project: &PythonProject,
        platform: Platform,
        dist_dir: &Path,
        config: &BuildConfig,
        settings: &ProjectSettings,
    ) -> Result<Vec<String>, BuildError> {
        let mut args = vec![
            "-m".to_string(),
            "nuitka".to_string(),
            "--standalone".to_string(),
            "--assume-yes-for-downloads".to_string(),
            format!("--output-dir={}", dist_dir.display()),
        ];

        let out_name = if platform == Platform::Windows {
            format!("{}.exe", project.binary_name)
        } else {
            project.binary_name.clone()
        };
        args.push(format!("--output-filename={out_name}"));

        let console = bool_flag(config, "console", false)?;
        match platform {
            Platform::MacOS => {
                if bool_flag(config, "app-bundle", true)? {
                    let display_name = settings
                        .display_name
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&project.app_name);
                    args.push("--macos-create-app-bundle".to_string());
                    args.push(format!("--macos-app-name={display_name}"));
                    args.push(format!("--macos-app-version={}", project.version));
                }
            }
            Platform::Windows if !console => {
                args.push("--windows-console-mode=disable".to_string());
            }
            _ => {}
        }

        for plugin in extract_string_array(config, "enable-plugins")? {
            args.push(format!("--enable-plugin={plugin}"));
        }
        for pkg in extract_string_array(config, "include-packages")? {
            args.push(format!("--include-package={pkg}"));
        }
        for data_dir in extract_string_array(config, "include-data-dirs")? {
            args.push(format!("--include-data-dir={data_dir}"));
        }
        for data_file in extract_string_array(config, "include-data-files")? {
            args.push(format!("--include-data-files={data_file}"));
        }

        args.extend(extract_string_array(config, "extra-flags")?);
        args.push(project.entry.display().to_string());
        Ok(args)
    }

    /// Builds the Python desktop project for `platform` and stages its output
    /// for `fastforge_engine::packager`.
    pub fn build(
        &self,
        platform: Platform,
        arguments: Map<String, Value>,
        environment: Option<HashMap<String, String>>,
    ) -> Result<(BuildResult, PythonProject), BuildError> {
        if !Self::is_supported_on_current_platform(platform) {
            return Err(BuildError::UnsupportedPlatform(format!(
                "Python desktop build for '{}' is not supported on this host",
                platform.as_str()
            )));
        }

        let config = BuildConfig::new(arguments);
        let project = PythonProject::from_config(&config)?;
        let settings = ProjectSettings::load().map_err(|e| {
            BuildError::Parse(format!("Failed to load .fastforge/config.yaml: {e}"))
        })?;

        let work_root = PathBuf::from("build").join("python").join(format!(
            "{}-{}",
            platform.as_str(),
            Self::architecture(&config)
        ));
        let dist_dir = work_root.join("dist");
        let work_dir = work_root.join("work");
        if dist_dir.exists() {
            std::fs::remove_dir_all(&dist_dir).ok();
        }
        std::fs::create_dir_all(&dist_dir).map_err(|e| BuildError::Io(e.to_string()))?;
        std::fs::create_dir_all(&work_dir).map_err(|e| BuildError::Io(e.to_string()))?;

        let python_bin =
            resolve_python_executable(&project.root_dir, &config, environment.as_ref());
        let args = match project.backend {
            PythonBackend::PyInstaller => Self::pyinstaller_arguments(
                &project, platform, &dist_dir, &work_dir, &config, &settings,
            )?,
            PythonBackend::Nuitka => {
                Self::nuitka_arguments(&project, platform, &dist_dir, &config, &settings)?
            }
        };

        let start = Instant::now();
        let mut cmd = Command::new(&python_bin);
        cmd.args(&args);
        if let Some(env) = &environment {
            cmd.envs(env);
        }
        run(&mut cmd)?;

        let built_dir = locate_python_output(platform, &project, &dist_dir)?;
        let staging_dir = Self::staging_directory(platform, &config);
        let output_files = stage_desktop_directory(
            platform,
            &project.desktop_meta(),
            &built_dir,
            &staging_dir,
            &config,
            &settings,
            environment.as_ref(),
        )?;

        let duration_ms = start.elapsed().as_millis();
        Ok((
            BuildResult {
                config,
                platform,
                target: None,
                output_directory: staging_dir,
                output_files,
                duration_ms,
            },
            project,
        ))
    }
}

fn locate_python_output(
    platform: Platform,
    project: &PythonProject,
    dist_dir: &Path,
) -> Result<PathBuf, BuildError> {
    if platform == Platform::MacOS {
        // Look for any `.app` bundle produced by PyInstaller (`--windowed`) or Nuitka (`--macos-create-app-bundle`).
        if let Ok(entries) = std::fs::read_dir(dist_dir) {
            let mut apps: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app"))
                })
                .collect();
            apps.sort();
            if let Some(app) = apps.into_iter().next() {
                return Ok(app);
            }
        }
    }

    match project.backend {
        PythonBackend::PyInstaller => {
            let named = dist_dir.join(&project.binary_name);
            if named.is_dir() {
                return Ok(named);
            }
        }
        PythonBackend::Nuitka => {
            if let Some(stem) = project.entry.file_stem().map(|s| s.to_string_lossy()) {
                let dist_named = dist_dir.join(format!("{stem}.dist"));
                if dist_named.is_dir() {
                    return Ok(dist_named);
                }
            }
        }
    }

    // Fallback: pick the first directory under `dist_dir`.
    if let Ok(entries) = std::fs::read_dir(dist_dir) {
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        if let Some(first) = dirs.into_iter().next() {
            return Ok(first);
        }
    }

    Err(BuildError::ArtifactNotFound(format!(
        "No standalone Python output directory found in {}",
        dist_dir.display()
    )))
}

fn normalize_data_pair(raw: &str, sep: char) -> String {
    if let Some((src, dst)) = raw.split_once('=') {
        format!("{src}{sep}{dst}")
    } else {
        raw.to_string()
    }
}

fn extract_string_array(config: &BuildConfig, key: &str) -> Result<Vec<String>, BuildError> {
    match config.arguments.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Some(s) = item.as_str() else {
                    return Err(BuildError::InvalidArgument(format!(
                        "`{key}` entries must be strings, got {item}"
                    )));
                };
                out.push(s.to_string());
            }
            Ok(out)
        }
        Some(other) => Err(BuildError::InvalidArgument(format!(
            "`{key}` must be an array of strings, got {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_pyproject_toml_and_auto_detects_nuitka_backend() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("pyproject.toml"),
            r#"
[project]
name = "ai-assistant"
version = "0.9.2"
dependencies = ["PySide6>=6.7"]

[project.optional-dependencies]
build = ["nuitka>=2.4"]
"#,
        )
        .unwrap();
        std::fs::write(dir.path().join("main.py"), "print('hi')\n").unwrap();

        let project = PythonProject::load(dir.path(), &BuildConfig::new(Map::new())).unwrap();
        assert_eq!(project.app_name, "ai-assistant");
        assert_eq!(project.binary_name, "ai-assistant");
        assert_eq!(project.version, "0.9.2");
        assert_eq!(project.backend, PythonBackend::Nuitka);
        assert!(project.entry.ends_with("main.py"));
    }

    #[test]
    fn constructs_pyinstaller_and_nuitka_arguments() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("pyproject.toml"),
            "[project]\nname = \"demo-py\"\nversion = \"1.3.0\"\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("app.py"), "").unwrap();

        let mut args = Map::new();
        args.insert("add-data".into(), json!(["assets=assets"]));
        args.insert("hidden-imports".into(), json!(["PIL._tkinter_finder"]));
        args.insert("enable-plugins".into(), json!(["pyside6"]));
        let config = BuildConfig::new(args);
        let project = PythonProject::load(dir.path(), &config).unwrap();
        let settings = ProjectSettings {
            display_name: Some("Demo Py".into()),
            ..Default::default()
        };

        let pyi = PythonAppBuilder::pyinstaller_arguments(
            &project,
            Platform::Windows,
            Path::new("dist"),
            Path::new("work"),
            &config,
            &settings,
        )
        .unwrap();
        assert!(pyi.contains(&"--onedir".to_string()));
        assert!(pyi.contains(&"--windowed".to_string()));
        assert!(pyi.contains(&"assets;assets".to_string()));
        assert!(pyi.contains(&"PIL._tkinter_finder".to_string()));

        let nuitka = PythonAppBuilder::nuitka_arguments(
            &project,
            Platform::MacOS,
            Path::new("dist"),
            &config,
            &settings,
        )
        .unwrap();
        assert!(nuitka.contains(&"--standalone".to_string()));
        assert!(nuitka.contains(&"--macos-create-app-bundle".to_string()));
        assert!(nuitka.contains(&"--macos-app-name=Demo Py".to_string()));
        assert!(nuitka.contains(&"--enable-plugin=pyside6".to_string()));
    }

    #[test]
    fn rejects_unknown_backend() {
        let err = PythonBackend::parse("cx_freeze").unwrap_err();
        assert!(
            err.to_string()
                .contains("Unsupported Python builder backend")
        );
    }

    #[test]
    fn stages_standalone_python_directory_for_windows_and_macos() {
        let tmp = tempfile::tempdir().unwrap();
        let dist_dir = tmp.path().join("pydist");
        std::fs::create_dir_all(dist_dir.join("_internal")).unwrap();
        std::fs::write(dist_dir.join("demo.exe"), b"MZ").unwrap();
        std::fs::write(dist_dir.join("demo"), b"#!/bin/sh\n").unwrap();
        std::fs::write(dist_dir.join("_internal/python312.dll"), b"dll").unwrap();

        let meta = DesktopAppMeta {
            app_name: "demo".into(),
            binary_name: "demo".into(),
            version: "1.0.0".into(),
        };
        let config = BuildConfig::new(Map::new());
        let settings = ProjectSettings {
            display_name: Some("Demo Py".into()),
            ..Default::default()
        };

        let win_stage = tmp.path().join("stage-win");
        let win_files = stage_desktop_directory(
            Platform::Windows,
            &meta,
            &dist_dir,
            &win_stage,
            &config,
            &settings,
            None,
        )
        .unwrap();
        assert!(win_files.is_empty());
        assert!(win_stage.join("demo.exe").is_file());
        assert!(win_stage.join("_internal/python312.dll").is_file());

        let mac_stage = tmp.path().join("stage-mac");
        let mac_files = stage_desktop_directory(
            Platform::MacOS,
            &meta,
            &dist_dir,
            &mac_stage,
            &config,
            &settings,
            None,
        )
        .unwrap();
        assert_eq!(mac_files, vec![mac_stage.join("Demo Py.app")]);
        assert!(mac_stage.join("Demo Py.app/Contents/MacOS/demo").is_file());
        assert!(mac_stage.join("Demo Py.app/Contents/Info.plist").is_file());
    }
}
