//! Multi-platform project version discovery, SemVer/build-number calculation,
//! and format-preserving file updates.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned while discovering, calculating, or updating version files.
#[derive(Debug, Error)]
pub enum VersionBumpError {
    #[error("invalid version or bump target `{0}`: {1}")]
    InvalidTarget(String, String),
    #[error("no supported version files found under {0}")]
    NoVersionFilesFound(PathBuf),
    #[error("no readable semantic version found in discovered files under {0}")]
    NoReadableVersion(PathBuf),
    #[error("unsupported version file format: {0}")]
    UnsupportedFile(PathBuf),
    #[error("failed to read {path}: {source}")]
    IoRead {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to write {path}: {source}")]
    IoWrite {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse {path}: {message}")]
    Parse { path: PathBuf, message: String },
}

/// Supported project version file formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionFileKind {
    PubspecYaml,
    CargoToml,
    PackageJson,
    InfoPlist,
    AndroidGradle,
    Csproj,
    AppxManifest,
    OhosAppJson5,
    TauriConfJson,
}

impl VersionFileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PubspecYaml => "pubspec_yaml",
            Self::CargoToml => "cargo_toml",
            Self::PackageJson => "package_json",
            Self::InfoPlist => "info_plist",
            Self::AndroidGradle => "android_gradle",
            Self::Csproj => "csproj",
            Self::AppxManifest => "appx_manifest",
            Self::OhosAppJson5 => "ohos_app_json5",
            Self::TauriConfJson => "tauri_conf_json",
        }
    }

    /// Priority when choosing the primary current version source.
    fn priority(self) -> u8 {
        match self {
            Self::PubspecYaml => 1,
            Self::CargoToml => 2,
            Self::PackageJson => 3,
            Self::TauriConfJson => 4,
            Self::AndroidGradle => 5,
            Self::InfoPlist => 6,
            Self::Csproj => 7,
            Self::OhosAppJson5 => 8,
            Self::AppxManifest => 9,
        }
    }

    /// Detect format from a file path.
    pub fn detect(path: &Path) -> Option<Self> {
        let file_name = path.file_name()?.to_str()?;
        match file_name {
            "pubspec.yaml" | "pubspec.yml" => Some(Self::PubspecYaml),
            "Cargo.toml" => Some(Self::CargoToml),
            "package.json" => Some(Self::PackageJson),
            "Info.plist" => Some(Self::InfoPlist),
            "build.gradle" | "build.gradle.kts" => Some(Self::AndroidGradle),
            "tauri.conf.json" => Some(Self::TauriConfJson),
            "app.json5" => {
                let is_ohos = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("AppScope"));
                is_ohos.then_some(Self::OhosAppJson5)
            }
            name if name.ends_with(".csproj") => Some(Self::Csproj),
            name if name.eq_ignore_ascii_case("Package.appxmanifest")
                || name.to_ascii_lowercase().ends_with(".appxmanifest") =>
            {
                Some(Self::AppxManifest)
            }
            _ => None,
        }
    }
}

impl fmt::Display for VersionFileKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What bump operation to apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BumpSpec {
    Major,
    Minor,
    Patch,
    Build,
    Premajor,
    Preminor,
    Prepatch,
    Prerelease,
    Explicit {
        version_name: String,
        build_number: Option<u64>,
    },
}

impl BumpSpec {
    pub fn parse(raw: &str) -> Result<Self, VersionBumpError> {
        let trimmed = raw.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "major" => return Ok(Self::Major),
            "minor" => return Ok(Self::Minor),
            "patch" => return Ok(Self::Patch),
            "build" => return Ok(Self::Build),
            "premajor" => return Ok(Self::Premajor),
            "preminor" => return Ok(Self::Preminor),
            "prepatch" => return Ok(Self::Prepatch),
            "prerelease" | "pre" => return Ok(Self::Prerelease),
            _ => {}
        }

        let normalized = trimmed.strip_prefix('v').unwrap_or(trimmed);
        let parsed = semver::Version::parse(normalized).map_err(|err| {
            VersionBumpError::InvalidTarget(
                raw.to_string(),
                format!(
                    "expected major|minor|patch|build|premajor|preminor|prepatch|prerelease or semver X.Y.Z[+build]: {err}"
                ),
            )
        })?;
        let build_number = if parsed.build.is_empty() {
            None
        } else {
            let num = parsed.build.as_str().parse::<u64>().map_err(|_| {
                VersionBumpError::InvalidTarget(
                    raw.to_string(),
                    format!(
                        "build number `{}` in explicit version must be a positive integer",
                        parsed.build
                    ),
                )
            })?;
            Some(num)
        };
        let version_name = format_semver_without_build(&parsed);
        Ok(Self::Explicit {
            version_name,
            build_number,
        })
    }
}

/// How to handle the numeric build number during a bump.
#[derive(Debug, Clone, Default)]
pub struct BumpOptions {
    /// Explicit build number override (`--build-number`).
    pub explicit_build_number: Option<u64>,
    /// Keep existing build number unchanged when bumping major/minor/patch (`--no-bump-build`).
    pub no_bump_build: bool,
    /// Reset build number to `1` (`--reset-build`).
    pub reset_build: bool,
    /// Pre-release identifier (default `"rc"`).
    pub pre_id: String,
    /// Maximum remote store build number fetched via `--sync-store`, if any.
    pub remote_max_build: Option<u64>,
}

/// Snapshot of version fields read from a single project file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredVersionFile {
    pub path: PathBuf,
    pub kind: VersionFileKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_number: Option<u64>,
    /// True if version fields exist only as dynamic placeholders (e.g. `$(FLUTTER_BUILD_NAME)`).
    pub uses_placeholders: bool,
}

/// Result of updating (or planning an update for) a single file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileBumpResult {
    pub path: PathBuf,
    pub kind: VersionFileKind,
    pub status: FileBumpStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_build_number: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_build_number: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileBumpStatus {
    Updated,
    Unchanged,
    Skipped,
}

/// Computed target version + build number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputedVersion {
    pub previous_version: String,
    pub new_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_build_number: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_build_number: Option<u64>,
}

/// Discover all supported version files under `root`, skipping build/dependency directories.
pub fn discover_version_files(root: &Path) -> Result<Vec<DiscoveredVersionFile>, VersionBumpError> {
    let mut paths = Vec::new();
    collect_candidate_files(root, 0, &mut paths);
    paths.sort();

    let mut files = Vec::new();
    for path in paths {
        let Some(kind) = VersionFileKind::detect(&path) else {
            continue;
        };
        if let Ok(info) = inspect_version_file(&path, kind) {
            // Skip manifests that don't carry any version field at all (e.g. a virtual Cargo.toml
            // without [workspace.package].version or a sub-gradle file without defaultConfig).
            if info.version_name.is_some() || info.build_number.is_some() || info.uses_placeholders
            {
                files.push(info);
            }
        }
    }

    Ok(files)
}

const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".dart_tool",
    ".fastforge",
    ".gradle",
    ".idea",
    ".minact",
    ".vscode",
    "build",
    "target",
    "node_modules",
    "Pods",
    "DerivedData",
    "dist",
    "bin",
    "obj",
    "ephemeral",
    ".symlinks",
];

fn collect_candidate_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if path.is_dir() {
            if IGNORED_DIRS
                .iter()
                .any(|ignored| name.eq_ignore_ascii_case(ignored))
            {
                continue;
            }
            collect_candidate_files(&path, depth + 1, out);
        } else if VersionFileKind::detect(&path).is_some() {
            out.push(path);
        }
    }
}

/// Inspect a single version file and extract its current version name and build number.
pub fn inspect_version_file(
    path: &Path,
    kind: VersionFileKind,
) -> Result<DiscoveredVersionFile, VersionBumpError> {
    let content = std::fs::read_to_string(path).map_err(|source| VersionBumpError::IoRead {
        path: path.to_path_buf(),
        source,
    })?;
    let (version_name, build_number, uses_placeholders) = match kind {
        VersionFileKind::PubspecYaml => read_pubspec(&content),
        VersionFileKind::CargoToml => read_cargo_toml(&content),
        VersionFileKind::PackageJson | VersionFileKind::TauriConfJson => {
            read_json_version(&content)
        }
        VersionFileKind::InfoPlist => read_info_plist(&content),
        VersionFileKind::AndroidGradle => read_android_gradle(&content),
        VersionFileKind::Csproj => read_csproj(&content),
        VersionFileKind::AppxManifest => read_appx_manifest(&content),
        VersionFileKind::OhosAppJson5 => read_ohos_app_json5(&content),
    };

    Ok(DiscoveredVersionFile {
        path: path.to_path_buf(),
        kind,
        version_name,
        build_number,
        uses_placeholders,
    })
}

/// Select the primary current version and highest local build number across discovered files.
pub fn resolve_current_version(
    files: &[DiscoveredVersionFile],
    from_file: Option<&Path>,
    root: &Path,
) -> Result<(String, Option<u64>), VersionBumpError> {
    if let Some(explicit) = from_file {
        let resolved = if explicit.is_absolute() {
            explicit.to_path_buf()
        } else {
            root.join(explicit)
        };
        let kind = VersionFileKind::detect(&resolved)
            .ok_or_else(|| VersionBumpError::UnsupportedFile(resolved.clone()))?;
        let info = inspect_version_file(&resolved, kind)?;
        let version = info.version_name.ok_or_else(|| VersionBumpError::Parse {
            path: resolved,
            message: "file does not contain a literal semantic version".to_string(),
        })?;
        return Ok((version, info.build_number));
    }

    let mut ranked: Vec<&DiscoveredVersionFile> = files
        .iter()
        .filter(|file| file.version_name.is_some())
        .collect();
    ranked.sort_by_key(|file| {
        let rel_depth = file
            .path
            .strip_prefix(root)
            .map(|rel| rel.components().count())
            .unwrap_or(99);
        (file.kind.priority(), rel_depth, file.path.clone())
    });

    let primary = ranked
        .first()
        .ok_or_else(|| VersionBumpError::NoReadableVersion(root.to_path_buf()))?;
    let current_version = primary.version_name.clone().unwrap();
    let max_build = files
        .iter()
        .filter_map(|file| file.build_number)
        .max()
        .or(primary.build_number);
    Ok((current_version, max_build))
}

/// Compute the target version and build number given current state, bump spec, and options.
pub fn compute_next_version(
    current_version_raw: &str,
    current_build: Option<u64>,
    spec: &BumpSpec,
    options: &BumpOptions,
) -> Result<ComputedVersion, VersionBumpError> {
    let normalized = normalize_to_semver(current_version_raw).ok_or_else(|| {
        VersionBumpError::InvalidTarget(
            current_version_raw.to_string(),
            "current project version is not valid semver".to_string(),
        )
    })?;
    let mut ver = semver::Version::parse(&normalized).map_err(|err| {
        VersionBumpError::InvalidTarget(current_version_raw.to_string(), err.to_string())
    })?;
    let pre_id = if options.pre_id.trim().is_empty() {
        "rc"
    } else {
        options.pre_id.trim()
    };

    let (new_version, explicit_spec_build) = match spec {
        BumpSpec::Major => {
            ver.major += 1;
            ver.minor = 0;
            ver.patch = 0;
            ver.pre = semver::Prerelease::EMPTY;
            (format_semver_without_build(&ver), None)
        }
        BumpSpec::Minor => {
            ver.minor += 1;
            ver.patch = 0;
            ver.pre = semver::Prerelease::EMPTY;
            (format_semver_without_build(&ver), None)
        }
        BumpSpec::Patch => {
            if ver.pre.is_empty() {
                ver.patch += 1;
            } else {
                ver.pre = semver::Prerelease::EMPTY;
            }
            (format_semver_without_build(&ver), None)
        }
        BumpSpec::Build => (format_semver_without_build(&ver), None),
        BumpSpec::Premajor => {
            ver.major += 1;
            ver.minor = 0;
            ver.patch = 0;
            ver.pre = semver::Prerelease::new(&format!("{pre_id}.1")).map_err(|err| {
                VersionBumpError::InvalidTarget(pre_id.to_string(), err.to_string())
            })?;
            (format_semver_without_build(&ver), None)
        }
        BumpSpec::Preminor => {
            ver.minor += 1;
            ver.patch = 0;
            ver.pre = semver::Prerelease::new(&format!("{pre_id}.1")).map_err(|err| {
                VersionBumpError::InvalidTarget(pre_id.to_string(), err.to_string())
            })?;
            (format_semver_without_build(&ver), None)
        }
        BumpSpec::Prepatch => {
            ver.patch += 1;
            ver.pre = semver::Prerelease::new(&format!("{pre_id}.1")).map_err(|err| {
                VersionBumpError::InvalidTarget(pre_id.to_string(), err.to_string())
            })?;
            (format_semver_without_build(&ver), None)
        }
        BumpSpec::Prerelease => {
            ver = bump_prerelease(ver, pre_id)?;
            (format_semver_without_build(&ver), None)
        }
        BumpSpec::Explicit {
            version_name,
            build_number,
        } => (version_name.clone(), *build_number),
    };

    let new_build_number = if let Some(explicit) = options.explicit_build_number {
        Some(explicit)
    } else if let Some(spec_build) = explicit_spec_build {
        Some(spec_build)
    } else if let Some(remote_max) = options.remote_max_build {
        let baseline = current_build.unwrap_or(0).max(remote_max);
        Some(baseline + 1)
    } else if options.reset_build {
        Some(1)
    } else if matches!(spec, BumpSpec::Build) {
        Some(current_build.unwrap_or(0) + 1)
    } else if options.no_bump_build {
        current_build
    } else {
        current_build.map(|n| n + 1)
    };

    Ok(ComputedVersion {
        previous_version: current_version_raw.to_string(),
        new_version,
        previous_build_number: current_build,
        new_build_number,
    })
}

/// Apply (or dry-run) version updates to a list of discovered files.
pub fn apply_version_bump(
    files: &[DiscoveredVersionFile],
    new_version: &str,
    new_build_number: Option<u64>,
    dry_run: bool,
) -> Result<Vec<FileBumpResult>, VersionBumpError> {
    let mut results = Vec::with_capacity(files.len());
    for file in files {
        let original =
            std::fs::read_to_string(&file.path).map_err(|source| VersionBumpError::IoRead {
                path: file.path.clone(),
                source,
            })?;

        let outcome = match file.kind {
            VersionFileKind::PubspecYaml => {
                update_pubspec(&original, new_version, new_build_number)
            }
            VersionFileKind::CargoToml => update_cargo_toml(&original, new_version),
            VersionFileKind::PackageJson | VersionFileKind::TauriConfJson => {
                update_json_version(&original, new_version)
            }
            VersionFileKind::InfoPlist => {
                update_info_plist(&original, new_version, new_build_number)
            }
            VersionFileKind::AndroidGradle => {
                update_android_gradle(&original, new_version, new_build_number)
            }
            VersionFileKind::Csproj => update_csproj(&original, new_version, new_build_number),
            VersionFileKind::AppxManifest => {
                update_appx_manifest(&original, new_version, new_build_number)
            }
            VersionFileKind::OhosAppJson5 => {
                update_ohos_app_json5(&original, new_version, new_build_number)
            }
        };

        match outcome {
            UpdateOutcome::Changed { content, note } => {
                if !dry_run {
                    std::fs::write(&file.path, &content).map_err(|source| {
                        VersionBumpError::IoWrite {
                            path: file.path.clone(),
                            source,
                        }
                    })?;
                }
                results.push(FileBumpResult {
                    path: file.path.clone(),
                    kind: file.kind,
                    status: FileBumpStatus::Updated,
                    previous_version: file.version_name.clone(),
                    new_version: Some(new_version.to_string()),
                    previous_build_number: file.build_number,
                    new_build_number,
                    note,
                });
            }
            UpdateOutcome::Unchanged { note } => {
                results.push(FileBumpResult {
                    path: file.path.clone(),
                    kind: file.kind,
                    status: FileBumpStatus::Unchanged,
                    previous_version: file.version_name.clone(),
                    new_version: file.version_name.clone(),
                    previous_build_number: file.build_number,
                    new_build_number: file.build_number,
                    note,
                });
            }
            UpdateOutcome::Skipped { note } => {
                results.push(FileBumpResult {
                    path: file.path.clone(),
                    kind: file.kind,
                    status: FileBumpStatus::Skipped,
                    previous_version: file.version_name.clone(),
                    new_version: None,
                    previous_build_number: file.build_number,
                    new_build_number: None,
                    note: Some(note),
                });
            }
        }
    }
    Ok(results)
}

enum UpdateOutcome {
    Changed {
        content: String,
        note: Option<String>,
    },
    Unchanged {
        note: Option<String>,
    },
    Skipped {
        note: String,
    },
}

fn format_semver_without_build(ver: &semver::Version) -> String {
    if ver.pre.is_empty() {
        format!("{}.{}.{}", ver.major, ver.minor, ver.patch)
    } else {
        format!("{}.{}.{}-{}", ver.major, ver.minor, ver.patch, ver.pre)
    }
}

fn normalize_to_semver(raw: &str) -> Option<String> {
    let trimmed = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    if semver::Version::parse(without_build).is_ok() {
        return Some(without_build.to_string());
    }
    // Support 4-part Windows/MSIX versions like 1.2.3.4 -> 1.2.3
    let parts: Vec<&str> = without_build.split('.').collect();
    if parts.len() == 4 && parts.iter().all(|p| p.parse::<u64>().is_ok()) {
        return Some(format!("{}.{}.{}", parts[0], parts[1], parts[2]));
    }
    // Support 2-part versions like 1.2 -> 1.2.0
    if parts.len() == 2 && parts.iter().all(|p| p.parse::<u64>().is_ok()) {
        return Some(format!("{}.{}.0", parts[0], parts[1]));
    }
    None
}

fn bump_prerelease(
    mut ver: semver::Version,
    pre_id: &str,
) -> Result<semver::Version, VersionBumpError> {
    if ver.pre.is_empty() {
        ver.patch += 1;
        ver.pre = semver::Prerelease::new(&format!("{pre_id}.1"))
            .map_err(|err| VersionBumpError::InvalidTarget(pre_id.to_string(), err.to_string()))?;
        return Ok(ver);
    }

    let parts: Vec<&str> = ver.pre.as_str().split('.').collect();
    if let Some((last, prefix)) = parts.split_last()
        && let Ok(num) = last.parse::<u64>()
    {
        let next = if prefix.is_empty() {
            (num + 1).to_string()
        } else {
            format!("{}.{}", prefix.join("."), num + 1)
        };
        ver.pre = semver::Prerelease::new(&next)
            .map_err(|err| VersionBumpError::InvalidTarget(next, err.to_string()))?;
    } else {
        let next = format!("{}.1", ver.pre);
        ver.pre = semver::Prerelease::new(&next)
            .map_err(|err| VersionBumpError::InvalidTarget(next, err.to_string()))?;
    }
    Ok(ver)
}

fn core_three_part(version: &str) -> String {
    let base = version.split(['-', '+']).next().unwrap_or(version).trim();
    let parts: Vec<&str> = base.split('.').collect();
    match parts.len() {
        1 => format!("{}.0.0", parts[0]),
        2 => format!("{}.{}.0", parts[0], parts[1]),
        _ => format!("{}.{}.{}", parts[0], parts[1], parts[2]),
    }
}

fn is_placeholder(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.contains("$(")
        || trimmed.contains("${")
        || trimmed.starts_with("flutter.")
        || trimmed.starts_with("project.")
        || trimmed.contains("flutterVersion")
}

// ── pubspec.yaml ────────────────────────────────────────────────────

fn read_pubspec(content: &str) -> (Option<String>, Option<u64>, bool) {
    for line in content.lines() {
        if !line.starts_with("version:") {
            continue;
        }
        let rest = line["version:".len()..].trim();
        let value = rest.split('#').next().unwrap_or(rest).trim();
        let unquoted = value.trim_matches(|c| c == '"' || c == '\'');
        if unquoted.is_empty() {
            continue;
        }
        if let Some((name, build)) = unquoted.split_once('+') {
            return (
                Some(name.trim().to_string()),
                build.trim().parse::<u64>().ok(),
                false,
            );
        }
        return (Some(unquoted.to_string()), None, false);
    }
    (None, None, false)
}

fn update_pubspec(content: &str, new_version: &str, new_build: Option<u64>) -> UpdateOutcome {
    let formatted = match new_build {
        Some(build) => format!("{new_version}+{build}"),
        None => new_version.to_string(),
    };
    let mut out = String::with_capacity(content.len() + 16);
    let mut found = false;
    let mut changed = false;

    for segment in content.split_inclusive('\n') {
        let (line, ending) = split_line_ending(segment);
        if !found && line.starts_with("version:") {
            found = true;
            let after_colon = &line["version:".len()..];
            let (val_part, comment_part) = match after_colon.find('#') {
                Some(idx) => (&after_colon[..idx], &after_colon[idx..]),
                None => (after_colon, ""),
            };
            let trimmed_val = val_part.trim();
            let quote = if trimmed_val.starts_with('"') && trimmed_val.ends_with('"') {
                "\""
            } else if trimmed_val.starts_with('\'') && trimmed_val.ends_with('\'') {
                "'"
            } else {
                ""
            };
            let trailing_space = if !comment_part.is_empty() { " " } else { "" };
            let new_line =
                format!("version: {quote}{formatted}{quote}{trailing_space}{comment_part}");
            if new_line != line {
                changed = true;
            }
            out.push_str(&new_line);
            out.push_str(ending);
        } else {
            out.push_str(segment);
        }
    }

    if !found {
        return UpdateOutcome::Skipped {
            note: "no top-level `version:` key found".to_string(),
        };
    }
    if changed {
        UpdateOutcome::Changed {
            content: out,
            note: None,
        }
    } else {
        UpdateOutcome::Unchanged { note: None }
    }
}

// ── Cargo.toml ──────────────────────────────────────────────────────

fn read_cargo_toml(content: &str) -> (Option<String>, Option<u64>, bool) {
    let mut in_target_section = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
            let section = trimmed.split('#').next().unwrap_or(trimmed).trim();
            in_target_section = section == "[package]" || section == "[workspace.package]";
            continue;
        }
        if !in_target_section {
            continue;
        }
        if let Some(rest) = strip_key_equals(trimmed, "version") {
            let value = rest.split('#').next().unwrap_or(rest).trim();
            if value.starts_with('"') && value.ends_with('"') && value.len() >= 2 {
                return (Some(value[1..value.len() - 1].to_string()), None, false);
            }
        }
    }
    (None, None, false)
}

fn update_cargo_toml(content: &str, new_version: &str) -> UpdateOutcome {
    let mut out = String::with_capacity(content.len() + 16);
    let mut in_target_section = false;
    let mut found = false;
    let mut changed = false;

    for segment in content.split_inclusive('\n') {
        let (line, ending) = split_line_ending(segment);
        let trimmed = line.trim();
        if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
            let section = trimmed.split('#').next().unwrap_or(trimmed).trim();
            in_target_section = section == "[package]" || section == "[workspace.package]";
            out.push_str(segment);
            continue;
        }
        if in_target_section
            && !found
            && let Some(updated) = replace_toml_string_key(line, "version", new_version)
        {
            found = true;
            if updated != line {
                changed = true;
            }
            out.push_str(&updated);
            out.push_str(ending);
            continue;
        }
        out.push_str(segment);
    }

    if !found {
        return UpdateOutcome::Skipped {
            note: "no literal `version = \"...\"` in [package] or [workspace.package]".to_string(),
        };
    }
    if changed {
        UpdateOutcome::Changed {
            content: out,
            note: None,
        }
    } else {
        UpdateOutcome::Unchanged { note: None }
    }
}

fn strip_key_equals<'a>(trimmed: &'a str, key: &str) -> Option<&'a str> {
    let rest = trimmed.strip_prefix(key)?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=')?;
    Some(rest.trim_start())
}

fn replace_toml_string_key(line: &str, key: &str, new_val: &str) -> Option<String> {
    let indent_len = line.len() - line.trim_start().len();
    let indent = &line[..indent_len];
    let trimmed = &line[indent_len..];
    let rest = strip_key_equals(trimmed, key)?;
    let (val_part, comment_part) = match rest.find('#') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let val = val_part.trim();
    if !(val.starts_with('"') && val.ends_with('"') && val.len() >= 2) {
        return None;
    }
    let sep = if comment_part.is_empty() { "" } else { " " };
    Some(format!("{indent}{key} = \"{new_val}\"{sep}{comment_part}"))
}

// ── package.json / tauri.conf.json ──────────────────────────────────

fn read_json_version(content: &str) -> (Option<String>, Option<u64>, bool) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(content) else {
        return (None, None, false);
    };
    let version = value
        .get("version")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    (version, None, false)
}

fn update_json_version(content: &str, new_version: &str) -> UpdateOutcome {
    let mut out = String::with_capacity(content.len() + 16);
    let mut found = false;
    let mut changed = false;
    let mut depth: i32 = 0;

    for segment in content.split_inclusive('\n') {
        let (line, ending) = split_line_ending(segment);
        if !found
            && depth == 1
            && let Some(updated) = replace_json_string_field(line, "version", new_version)
        {
            found = true;
            if updated != line {
                changed = true;
            }
            out.push_str(&updated);
            out.push_str(ending);
        } else {
            out.push_str(segment);
        }
        depth += brace_delta(line);
    }

    if !found {
        return UpdateOutcome::Skipped {
            note: "no top-level `\"version\"` string field found".to_string(),
        };
    }
    if changed {
        UpdateOutcome::Changed {
            content: out,
            note: None,
        }
    } else {
        UpdateOutcome::Unchanged { note: None }
    }
}

fn replace_json_string_field(line: &str, field: &str, new_val: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let indent_len = line.len() - trimmed.len();
    let quoted_key = format!("\"{field}\"");
    let after_key = trimmed.strip_prefix(&quoted_key)?;
    let after_key_ws = after_key.trim_start();
    let after_colon = after_key_ws.strip_prefix(':')?;
    let after_colon_ws = after_colon.trim_start();
    if !after_colon_ws.starts_with('"') {
        return None;
    }
    let key_end = indent_len + quoted_key.len();
    let colon_ws_offset = line.len() - after_colon_ws.len();
    let value_start = colon_ws_offset + 1;
    let rest = &line[value_start..];
    let end_quote_rel = rest.find('"')?;
    let value_end = value_start + end_quote_rel;
    debug_assert!(value_start > key_end);
    let mut out = String::with_capacity(line.len() + new_val.len());
    out.push_str(&line[..value_start]);
    out.push_str(new_val);
    out.push_str(&line[value_end..]);
    Some(out)
}

fn brace_delta(line: &str) -> i32 {
    let mut delta = 0;
    let mut in_string = false;
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_string {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_string = !in_string;
            continue;
        }
        if !in_string {
            match ch {
                '{' => delta += 1,
                '}' => delta -= 1,
                _ => {}
            }
        }
    }
    delta
}

// ── Apple Info.plist ────────────────────────────────────────────────

fn extract_plist_string(content: &str, key: &str) -> Option<String> {
    let key_tag = format!("<key>{key}</key>");
    let key_idx = content.find(&key_tag)?;
    let after_key = &content[key_idx + key_tag.len()..];
    let after_open = after_key.trim_start().strip_prefix("<string>")?;
    let close = after_open.find("</string>")?;
    Some(after_open[..close].trim().to_string())
}

fn replace_plist_string(content: &str, key: &str, new_val: &str) -> Option<(String, bool)> {
    let key_tag = format!("<key>{key}</key>");
    let key_idx = content.find(&key_tag)?;
    let after_key = &content[key_idx + key_tag.len()..];
    let trimmed = after_key.trim_start();
    if !trimmed.starts_with("<string>") {
        return None;
    }
    let ws_len = after_key.len() - trimmed.len();
    let val_start = key_idx + key_tag.len() + ws_len + "<string>".len();
    let close = content[val_start..].find("</string>")?;
    let val_end = val_start + close;
    let old_val = &content[val_start..val_end];
    if is_placeholder(old_val) {
        return None;
    }
    if old_val == new_val {
        return Some((content.to_string(), false));
    }
    let mut out = String::with_capacity(content.len() + new_val.len());
    out.push_str(&content[..val_start]);
    out.push_str(new_val);
    out.push_str(&content[val_end..]);
    Some((out, true))
}

fn read_info_plist(content: &str) -> (Option<String>, Option<u64>, bool) {
    let short = extract_plist_string(content, "CFBundleShortVersionString");
    let build = extract_plist_string(content, "CFBundleVersion");
    let uses_placeholders = short.as_deref().is_some_and(is_placeholder)
        || build.as_deref().is_some_and(is_placeholder);
    let version_name = short.filter(|s| !is_placeholder(s));
    let build_number = build
        .filter(|s| !is_placeholder(s))
        .and_then(|s| s.parse::<u64>().ok());
    (version_name, build_number, uses_placeholders)
}

fn update_info_plist(content: &str, new_version: &str, new_build: Option<u64>) -> UpdateOutcome {
    let mut updated = content.to_string();
    let mut any_literal = false;
    let mut any_changed = false;
    let mut placeholder_skipped = false;

    if extract_plist_string(content, "CFBundleShortVersionString").is_some() {
        match replace_plist_string(&updated, "CFBundleShortVersionString", new_version) {
            Some((next, changed)) => {
                any_literal = true;
                any_changed |= changed;
                updated = next;
            }
            None => placeholder_skipped = true,
        }
    }

    if let Some(build) = new_build
        && extract_plist_string(&updated, "CFBundleVersion").is_some()
    {
        let build_str = build.to_string();
        match replace_plist_string(&updated, "CFBundleVersion", &build_str) {
            Some((next, changed)) => {
                any_literal = true;
                any_changed |= changed;
                updated = next;
            }
            None => placeholder_skipped = true,
        }
    }

    if !any_literal && placeholder_skipped {
        return UpdateOutcome::Skipped {
            note: "uses Xcode/Flutter build variable placeholders".to_string(),
        };
    }
    if !any_literal {
        return UpdateOutcome::Skipped {
            note: "no CFBundleShortVersionString or CFBundleVersion keys found".to_string(),
        };
    }
    let note = placeholder_skipped.then(|| "preserved variable placeholder field(s)".to_string());
    if any_changed {
        UpdateOutcome::Changed {
            content: updated,
            note,
        }
    } else {
        UpdateOutcome::Unchanged { note }
    }
}

// ── Android build.gradle / build.gradle.kts ─────────────────────────

fn parse_gradle_assignment<'a>(trimmed: &'a str, key: &str) -> Option<&'a str> {
    let rest = trimmed.strip_prefix(key)?;
    if !rest.starts_with(|c: char| c.is_whitespace() || c == '=') {
        return None;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    let without_comment = rest.split("//").next().unwrap_or(rest).trim();
    Some(without_comment.trim_end_matches(';').trim())
}

fn read_android_gradle(content: &str) -> (Option<String>, Option<u64>, bool) {
    let mut version_name = None;
    let mut build_number = None;
    let mut uses_placeholders = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if version_name.is_none()
            && let Some(val) = parse_gradle_assignment(trimmed, "versionName")
        {
            if (val.starts_with('"') && val.ends_with('"'))
                || (val.starts_with('\'') && val.ends_with('\''))
            {
                let inner = &val[1..val.len() - 1];
                if is_placeholder(inner) {
                    uses_placeholders = true;
                } else {
                    version_name = Some(inner.to_string());
                }
            } else {
                uses_placeholders = true;
            }
        }
        if build_number.is_none()
            && let Some(val) = parse_gradle_assignment(trimmed, "versionCode")
        {
            if let Ok(code) = val.parse::<u64>() {
                build_number = Some(code);
            } else {
                uses_placeholders = true;
            }
        }
    }

    (version_name, build_number, uses_placeholders)
}

fn update_android_gradle(
    content: &str,
    new_version: &str,
    new_build: Option<u64>,
) -> UpdateOutcome {
    let mut out = String::with_capacity(content.len() + 32);
    let mut any_literal = false;
    let mut any_changed = false;
    let mut placeholder_skipped = false;
    let mut updated_name = false;
    let mut updated_code = false;

    for segment in content.split_inclusive('\n') {
        let (line, ending) = split_line_ending(segment);
        let indent_len = line.len() - line.trim_start().len();
        let indent = &line[..indent_len];
        let trimmed = &line[indent_len..];

        if !updated_name && let Some(val) = parse_gradle_assignment(trimmed, "versionName") {
            let is_quoted = (val.starts_with('"') && val.ends_with('"'))
                || (val.starts_with('\'') && val.ends_with('\''));
            if is_quoted && !is_placeholder(&val[1..val.len() - 1]) {
                any_literal = true;
                updated_name = true;
                let quote = &val[..1];
                let has_equals = trimmed["versionName".len()..].trim_start().starts_with('=');
                let new_line = if has_equals {
                    format!("{indent}versionName = {quote}{new_version}{quote}")
                } else {
                    format!("{indent}versionName {quote}{new_version}{quote}")
                };
                if new_line != line {
                    any_changed = true;
                }
                out.push_str(&new_line);
                out.push_str(ending);
                continue;
            } else {
                placeholder_skipped = true;
            }
        }

        if !updated_code
            && let Some(build) = new_build
            && let Some(val) = parse_gradle_assignment(trimmed, "versionCode")
        {
            if val.parse::<u64>().is_ok() {
                any_literal = true;
                updated_code = true;
                let has_equals = trimmed["versionCode".len()..].trim_start().starts_with('=');
                let new_line = if has_equals {
                    format!("{indent}versionCode = {build}")
                } else {
                    format!("{indent}versionCode {build}")
                };
                if new_line != line {
                    any_changed = true;
                }
                out.push_str(&new_line);
                out.push_str(ending);
                continue;
            } else {
                placeholder_skipped = true;
            }
        }

        out.push_str(segment);
    }

    if !any_literal && placeholder_skipped {
        return UpdateOutcome::Skipped {
            note: "uses dynamic Gradle/Flutter version expressions".to_string(),
        };
    }
    if !any_literal {
        return UpdateOutcome::Skipped {
            note: "no literal versionName or versionCode found".to_string(),
        };
    }
    if any_changed {
        UpdateOutcome::Changed {
            content: out,
            note: None,
        }
    } else {
        UpdateOutcome::Unchanged { note: None }
    }
}

// ── .NET .csproj ────────────────────────────────────────────────────

fn extract_xml_tag(content: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = content.find(&open)? + open.len();
    let end = content[start..].find(&close)? + start;
    Some(content[start..end].trim().to_string())
}

fn replace_xml_tag(content: &str, tag: &str, new_val: &str) -> Option<(String, bool)> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = content.find(&open)? + open.len();
    let end = content[start..].find(&close)? + start;
    let old_val = &content[start..end];
    if is_placeholder(old_val) {
        return None;
    }
    if old_val == new_val {
        return Some((content.to_string(), false));
    }
    let mut out = String::with_capacity(content.len() + new_val.len());
    out.push_str(&content[..start]);
    out.push_str(new_val);
    out.push_str(&content[end..]);
    Some((out, true))
}

fn read_csproj(content: &str) -> (Option<String>, Option<u64>, bool) {
    let version = extract_xml_tag(content, "Version")
        .or_else(|| extract_xml_tag(content, "ApplicationDisplayVersion"))
        .or_else(|| extract_xml_tag(content, "AssemblyVersion"))
        .or_else(|| extract_xml_tag(content, "FileVersion"));
    let build = extract_xml_tag(content, "ApplicationVersion").and_then(|v| v.parse::<u64>().ok());
    let uses_placeholders = version.as_deref().is_some_and(is_placeholder);
    (
        version.filter(|v| !is_placeholder(v)),
        build,
        uses_placeholders,
    )
}

fn update_csproj(content: &str, new_version: &str, new_build: Option<u64>) -> UpdateOutcome {
    let mut updated = content.to_string();
    let mut any_found = false;
    let mut any_changed = false;

    let four_part = format!(
        "{}.{}",
        core_three_part(new_version),
        new_build.unwrap_or(0)
    );

    for (tag, target) in [
        ("Version", new_version.to_string()),
        ("ApplicationDisplayVersion", new_version.to_string()),
        ("AssemblyVersion", four_part.clone()),
        ("FileVersion", four_part),
    ] {
        if let Some((next, changed)) = replace_xml_tag(&updated, tag, &target) {
            any_found = true;
            any_changed |= changed;
            updated = next;
        }
    }

    if let Some(build) = new_build
        && let Some((next, changed)) =
            replace_xml_tag(&updated, "ApplicationVersion", &build.to_string())
    {
        any_found = true;
        any_changed |= changed;
        updated = next;
    }

    if !any_found {
        return UpdateOutcome::Skipped {
            note: "no <Version>/<ApplicationDisplayVersion>/<ApplicationVersion> tags found"
                .to_string(),
        };
    }
    if any_changed {
        UpdateOutcome::Changed {
            content: updated,
            note: None,
        }
    } else {
        UpdateOutcome::Unchanged { note: None }
    }
}

// ── Windows Package.appxmanifest ────────────────────────────────────

fn read_appx_manifest(content: &str) -> (Option<String>, Option<u64>, bool) {
    let Some(id_start) = content.find("<Identity") else {
        return (None, None, false);
    };
    let rest = &content[id_start..];
    let Some(tag_end) = rest.find('>') else {
        return (None, None, false);
    };
    let tag = &rest[..tag_end];
    let Some(ver_idx) = tag.find("Version=\"") else {
        return (None, None, false);
    };
    let after = &tag[ver_idx + "Version=\"".len()..];
    let Some(quote_end) = after.find('"') else {
        return (None, None, false);
    };
    let raw = &after[..quote_end];
    let parts: Vec<&str> = raw.split('.').collect();
    if parts.len() == 4 {
        let ver = format!("{}.{}.{}", parts[0], parts[1], parts[2]);
        let build = parts[3].parse::<u64>().ok();
        return (Some(ver), build, false);
    }
    (Some(raw.to_string()), None, false)
}

fn update_appx_manifest(content: &str, new_version: &str, new_build: Option<u64>) -> UpdateOutcome {
    let Some(id_start) = content.find("<Identity") else {
        return UpdateOutcome::Skipped {
            note: "no <Identity> element found".to_string(),
        };
    };
    let rest = &content[id_start..];
    let Some(tag_end) = rest.find('>') else {
        return UpdateOutcome::Skipped {
            note: "malformed <Identity> element".to_string(),
        };
    };
    let tag = &rest[..tag_end];
    let Some(ver_rel) = tag.find("Version=\"") else {
        return UpdateOutcome::Skipped {
            note: "no Version attribute on <Identity>".to_string(),
        };
    };
    let val_start = id_start + ver_rel + "Version=\"".len();
    let Some(quote_rel) = content[val_start..].find('"') else {
        return UpdateOutcome::Skipped {
            note: "unterminated Version attribute".to_string(),
        };
    };
    let val_end = val_start + quote_rel;
    let four_part = format!(
        "{}.{}",
        core_three_part(new_version),
        new_build.unwrap_or(0)
    );
    if content[val_start..val_end] == four_part {
        return UpdateOutcome::Unchanged { note: None };
    }
    let mut out = String::with_capacity(content.len() + four_part.len());
    out.push_str(&content[..val_start]);
    out.push_str(&four_part);
    out.push_str(&content[val_end..]);
    UpdateOutcome::Changed {
        content: out,
        note: None,
    }
}

// ── OpenHarmony AppScope/app.json5 ──────────────────────────────────

fn read_ohos_app_json5(content: &str) -> (Option<String>, Option<u64>, bool) {
    let mut version_name = None;
    let mut version_code = None;
    for line in content.lines() {
        let trimmed = line.trim();
        if version_name.is_none()
            && let Some(idx) = trimmed.find("\"versionName\"")
            && let Some(colon) = trimmed[idx + "\"versionName\"".len()..].find(':')
        {
            let after = trimmed[idx + "\"versionName\"".len() + colon + 1..].trim();
            if let Some(q1) = after.find('"')
                && let Some(q2) = after[q1 + 1..].find('"')
            {
                version_name = Some(after[q1 + 1..q1 + 1 + q2].to_string());
            }
        }
        if version_code.is_none()
            && let Some(idx) = trimmed.find("\"versionCode\"")
            && let Some(colon) = trimmed[idx + "\"versionCode\"".len()..].find(':')
        {
            let after = trimmed[idx + "\"versionCode\"".len() + colon + 1..].trim();
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(code) = digits.parse::<u64>() {
                version_code = Some(code);
            }
        }
    }
    (version_name, version_code, false)
}

fn update_ohos_app_json5(
    content: &str,
    new_version: &str,
    new_build: Option<u64>,
) -> UpdateOutcome {
    let mut out = String::with_capacity(content.len() + 16);
    let mut found = false;
    let mut changed = false;

    for segment in content.split_inclusive('\n') {
        let (line, ending) = split_line_ending(segment);
        if let Some(updated) = replace_json_string_field(line, "versionName", new_version) {
            found = true;
            if updated != line {
                changed = true;
            }
            out.push_str(&updated);
            out.push_str(ending);
            continue;
        }
        if let Some(build) = new_build
            && let Some(updated) = replace_json_number_field(line, "versionCode", build)
        {
            found = true;
            if updated != line {
                changed = true;
            }
            out.push_str(&updated);
            out.push_str(ending);
            continue;
        }
        out.push_str(segment);
    }

    if !found {
        return UpdateOutcome::Skipped {
            note: "no versionName or versionCode fields found".to_string(),
        };
    }
    if changed {
        UpdateOutcome::Changed {
            content: out,
            note: None,
        }
    } else {
        UpdateOutcome::Unchanged { note: None }
    }
}

fn replace_json_number_field(line: &str, field: &str, new_val: u64) -> Option<String> {
    let trimmed = line.trim_start();
    let quoted_key = format!("\"{field}\"");
    let after_key = trimmed.strip_prefix(&quoted_key)?;
    let after_colon = after_key.trim_start().strip_prefix(':')?;
    let after_colon_ws = after_colon.trim_start();
    let num_start = line.len() - after_colon_ws.len();
    let digits_len = line[num_start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .count();
    if digits_len == 0 {
        return None;
    }
    let num_end = num_start + digits_len;
    let mut out = String::with_capacity(line.len() + 16);
    out.push_str(&line[..num_start]);
    out.push_str(&new_val.to_string());
    out.push_str(&line[num_end..]);
    Some(out)
}

fn split_line_ending(segment: &str) -> (&str, &str) {
    if let Some(stripped) = segment.strip_suffix("\r\n") {
        (stripped, "\r\n")
    } else if let Some(stripped) = segment.strip_suffix('\n') {
        (stripped, "\n")
    } else {
        (segment, "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_semver_and_build_bumps_with_remote_store_sync() {
        // Minor bump with store build ahead of local build -> max(10, 42) + 1 = 43
        let computed = compute_next_version(
            "1.2.3",
            Some(10),
            &BumpSpec::Minor,
            &BumpOptions {
                remote_max_build: Some(42),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(computed.new_version, "1.3.0");
        assert_eq!(computed.new_build_number, Some(43));

        // Build-only bump keeps semver unchanged and increments build
        let build_only =
            compute_next_version("1.2.3", Some(10), &BumpSpec::Build, &BumpOptions::default())
                .unwrap();
        assert_eq!(build_only.new_version, "1.2.3");
        assert_eq!(build_only.new_build_number, Some(11));

        // Prerelease bump sequence: 1.2.3 -> 1.2.4-rc.1 -> 1.2.4-rc.2 -> patch -> 1.2.4
        let pre1 = compute_next_version(
            "1.2.3",
            Some(1),
            &BumpSpec::Prerelease,
            &BumpOptions {
                pre_id: "beta".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(pre1.new_version, "1.2.4-beta.1");
        let pre2 = compute_next_version(
            &pre1.new_version,
            pre1.new_build_number,
            &BumpSpec::Prerelease,
            &BumpOptions::default(),
        )
        .unwrap();
        assert_eq!(pre2.new_version, "1.2.4-beta.2");
        let release = compute_next_version(
            &pre2.new_version,
            pre2.new_build_number,
            &BumpSpec::Patch,
            &BumpOptions::default(),
        )
        .unwrap();
        assert_eq!(release.new_version, "1.2.4");

        // Explicit version with inline +build
        let explicit = compute_next_version(
            "1.2.3",
            Some(1),
            &BumpSpec::parse("2.5.0+99").unwrap(),
            &BumpOptions::default(),
        )
        .unwrap();
        assert_eq!(explicit.new_version, "2.5.0");
        assert_eq!(explicit.new_build_number, Some(99));
    }

    #[test]
    fn updates_all_multi_platform_version_files_and_preserves_placeholders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        // 1. pubspec.yaml (with inline comment)
        std::fs::write(
            root.join("pubspec.yaml"),
            "name: demo\nversion: 1.2.3+10 # app version\n",
        )
        .unwrap();

        // 2. Cargo.toml (with dependency also having a version key)
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"1.2.3\" # crate\n\n[dependencies]\nserde = { version = \"1.0\" }\n",
        )
        .unwrap();

        // 3. package.json
        std::fs::write(
            root.join("package.json"),
            "{\n  \"name\": \"demo\",\n  \"version\": \"1.2.3\",\n  \"dependencies\": {\n    \"version\": \"0.0.1\"\n  }\n}\n",
        )
        .unwrap();

        // 4. Native Info.plist (literal values)
        std::fs::create_dir_all(root.join("macos/App")).unwrap();
        std::fs::write(
            root.join("macos/App/Info.plist"),
            "<plist><dict>\n\t<key>CFBundleShortVersionString</key>\n\t<string>1.2.3</string>\n\t<key>CFBundleVersion</key>\n\t<string>10</string>\n</dict></plist>\n",
        )
        .unwrap();

        // 5. Flutter Info.plist (Xcode placeholders -> must NOT overwrite!)
        std::fs::create_dir_all(root.join("ios/Runner")).unwrap();
        std::fs::write(
            root.join("ios/Runner/Info.plist"),
            "<plist><dict>\n\t<key>CFBundleShortVersionString</key>\n\t<string>$(FLUTTER_BUILD_NAME)</string>\n\t<key>CFBundleVersion</key>\n\t<string>$(FLUTTER_BUILD_NUMBER)</string>\n</dict></plist>\n",
        )
        .unwrap();

        // 6. Native Android build.gradle.kts
        std::fs::create_dir_all(root.join("android/app")).unwrap();
        std::fs::write(
            root.join("android/app/build.gradle.kts"),
            "android {\n    defaultConfig {\n        versionCode = 10\n        versionName = \"1.2.3\"\n    }\n}\n",
        )
        .unwrap();

        // 7. .NET .csproj
        std::fs::write(
            root.join("Demo.csproj"),
            "<Project>\n  <PropertyGroup>\n    <Version>1.2.3</Version>\n    <ApplicationDisplayVersion>1.2.3</ApplicationDisplayVersion>\n    <ApplicationVersion>10</ApplicationVersion>\n  </PropertyGroup>\n</Project>\n",
        )
        .unwrap();

        // 8. Windows Package.appxmanifest
        std::fs::write(
            root.join("Package.appxmanifest"),
            "<Package><Identity Name=\"Demo\" Version=\"1.2.3.10\" /></Package>\n",
        )
        .unwrap();

        // 9. OpenHarmony AppScope/app.json5
        std::fs::create_dir_all(root.join("ohos/AppScope")).unwrap();
        std::fs::write(
            root.join("ohos/AppScope/app.json5"),
            "{\n  \"app\": {\n    \"versionCode\": 10,\n    \"versionName\": \"1.2.3\"\n  }\n}\n",
        )
        .unwrap();

        let files = discover_version_files(root).unwrap();
        assert_eq!(files.len(), 9);

        let (current_ver, current_build) = resolve_current_version(&files, None, root).unwrap();
        assert_eq!(current_ver, "1.2.3");
        assert_eq!(current_build, Some(10));

        // Dry run must leave files untouched
        let dry_results = apply_version_bump(&files, "1.3.0", Some(42), true).unwrap();
        assert!(
            dry_results
                .iter()
                .any(|r| r.status == FileBumpStatus::Updated)
        );
        assert!(
            std::fs::read_to_string(root.join("pubspec.yaml"))
                .unwrap()
                .contains("1.2.3+10")
        );

        // Real apply
        let results = apply_version_bump(&files, "1.3.0", Some(42), false).unwrap();
        let flutter_plist = results
            .iter()
            .find(|r| {
                r.path.ends_with("Runner/Info.plist") || r.path.ends_with(r"Runner\Info.plist")
            })
            .unwrap();
        assert_eq!(flutter_plist.status, FileBumpStatus::Skipped);

        assert_eq!(
            std::fs::read_to_string(root.join("pubspec.yaml")).unwrap(),
            "name: demo\nversion: 1.3.0+42 # app version\n"
        );
        let cargo = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        assert!(cargo.contains("version = \"1.3.0\" # crate"));
        assert!(cargo.contains("serde = { version = \"1.0\" }"));
        let pkg = std::fs::read_to_string(root.join("package.json")).unwrap();
        assert!(pkg.contains("\"version\": \"1.3.0\""));
        assert!(pkg.contains("\"version\": \"0.0.1\""));
        let mac_plist = std::fs::read_to_string(root.join("macos/App/Info.plist")).unwrap();
        assert!(mac_plist.contains("<string>1.3.0</string>"));
        assert!(mac_plist.contains("<string>42</string>"));
        let ios_plist = std::fs::read_to_string(root.join("ios/Runner/Info.plist")).unwrap();
        assert!(ios_plist.contains("$(FLUTTER_BUILD_NAME)"));
        let gradle = std::fs::read_to_string(root.join("android/app/build.gradle.kts")).unwrap();
        assert!(gradle.contains("versionCode = 42"));
        assert!(gradle.contains("versionName = \"1.3.0\""));
        let csproj = std::fs::read_to_string(root.join("Demo.csproj")).unwrap();
        assert!(csproj.contains("<Version>1.3.0</Version>"));
        assert!(csproj.contains("<ApplicationVersion>42</ApplicationVersion>"));
        let appx = std::fs::read_to_string(root.join("Package.appxmanifest")).unwrap();
        assert!(appx.contains("Version=\"1.3.0.42\""));
        let ohos = std::fs::read_to_string(root.join("ohos/AppScope/app.json5")).unwrap();
        assert!(ohos.contains("\"versionCode\": 42"));
        assert!(ohos.contains("\"versionName\": \"1.3.0\""));
    }

    #[test]
    fn plist_non_string_value_does_not_corrupt_following_key() {
        let plist = "<plist><dict>\n\t<key>CFBundleShortVersionString</key>\n\t<string>1.0.0</string>\n\t<key>CFBundleVersion</key>\n\t<integer>10</integer>\n\t<key>CFBundleDisplayName</key>\n\t<string>Keep Me</string>\n</dict></plist>\n";
        let (ver, build, _) = read_info_plist(plist);
        assert_eq!(ver.as_deref(), Some("1.0.0"));
        assert_eq!(build, None);

        let UpdateOutcome::Changed { content, .. } = update_info_plist(plist, "2.0.0", Some(99))
        else {
            panic!("expected Info.plist update");
        };
        assert!(
            content.contains("<key>CFBundleShortVersionString</key>\n\t<string>2.0.0</string>")
        );
        assert!(content.contains("<key>CFBundleVersion</key>\n\t<integer>10</integer>"));
        assert!(content.contains("<key>CFBundleDisplayName</key>\n\t<string>Keep Me</string>"));
    }

    #[test]
    fn json_update_ignores_nested_single_line_objects_and_descriptions() {
        let json = "{\n  \"name\": \"demo\",\n  \"description\": \"bump \\\"version\\\": \\\"1.0\\\"\",\n  \"dependencies\": { \"version\": \"0.0.1\" },\n  \"version\": \"1.2.3\"\n}\n";
        let UpdateOutcome::Changed { content, .. } = update_json_version(json, "2.0.0") else {
            panic!("expected package.json update");
        };
        assert!(content.contains("\"description\": \"bump \\\"version\\\": \\\"1.0\\\"\""));
        assert!(content.contains("\"dependencies\": { \"version\": \"0.0.1\" }"));
        assert!(content.contains("  \"version\": \"2.0.0\""));
    }

    #[test]
    fn resolve_current_version_joins_relative_from_against_root() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("subapp");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("pubspec.yaml"), "name: sub\nversion: 3.4.5+7\n").unwrap();

        let (ver, build) =
            resolve_current_version(&[], Some(Path::new("pubspec.yaml")), &sub).unwrap();
        assert_eq!(ver, "3.4.5");
        assert_eq!(build, Some(7));
    }
}
