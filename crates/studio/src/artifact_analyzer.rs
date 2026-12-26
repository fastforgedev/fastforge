//! Project artifact discovery (`dist/`), deep package analysis via
//! `fastforge_engine::analyzer`, normalization, and side-by-side diffing.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use fastforge_engine::analyzer::{
    AnalyzeConfig, AndroidAabAnalyzer, AndroidApkAnalyzer, AppAnalyzer, IOSIpaAnalyzer,
    MacOSAppAnalyzer, MacOSDmgAnalyzer,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::dto::{
    ArtifactAnalysisDetail, ArtifactDiffResponse, BreakdownDelta, DiscoveredProjectArtifact,
    FileSizeDelta, LargestFileEntry, SigningSummaryInfo, SizeBreakdownEntry,
};
use crate::error::{ApiError, ApiResult};

const MAX_DISCOVERED_ARTIFACTS: usize = 200;
const TOP_LARGEST_FILES: usize = 20;

const SUPPORTED_EXTENSIONS: &[&str] = &[
    "apk", "aab", "ipa", "dmg", "deb", "rpm", "appimage", "exe", "msi", "msix", "hap", "pkg",
    "zip", "json",
];

pub struct NormalizedAnalysis {
    pub artifact_name: String,
    pub artifact_path: String,
    pub platform: Option<String>,
    pub format: String,
    pub app_name: Option<String>,
    pub identifier: Option<String>,
    pub version: Option<String>,
    pub build_number: Option<String>,
    pub size_bytes: u64,
    pub uncompressed_bytes: Option<u64>,
    pub sha256: String,
    pub size_breakdown: Vec<SizeBreakdownEntry>,
    pub largest_files: Vec<LargestFileEntry>,
    pub tech_stack: Vec<String>,
    pub components: Vec<String>,
    pub permissions: Vec<String>,
    pub signing: SigningSummaryInfo,
    pub raw_report: Value,
}

/// Discovers distributable artifacts under `dist/` (and falls back to checking
/// `.fastforge/reports` for pre-generated analysis JSONs).
pub fn discover_project_artifacts(project_root: &Path) -> Vec<DiscoveredProjectArtifact> {
    let mut found = Vec::new();
    let dist_dir = project_root.join("dist");
    if dist_dir.is_dir() {
        walk_artifacts(project_root, &dist_dir, &mut found, 0);
    }
    found.sort_by(|a, b| {
        b.modified_at
            .cmp(&a.modified_at)
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });
    found.truncate(MAX_DISCOVERED_ARTIFACTS);
    found
}

fn walk_artifacts(
    project_root: &Path,
    dir: &Path,
    out: &mut Vec<DiscoveredProjectArtifact>,
    depth: usize,
) {
    if depth > 6 || out.len() >= MAX_DISCOVERED_ARTIFACTS {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if out.len() >= MAX_DISCOVERED_ARTIFACTS {
            break;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if path.is_dir() {
            if lower.ends_with(".app") {
                if let Some(item) = build_discovered_item(project_root, &path, "app") {
                    out.push(item);
                }
            } else {
                walk_artifacts(project_root, &path, out, depth + 1);
            }
        } else if path.is_file()
            && let Some(format) = detect_artifact_format(&lower)
            && let Some(item) = build_discovered_item(project_root, &path, format)
        {
            out.push(item);
        }
    }
}

fn detect_artifact_format(lower_name: &str) -> Option<&'static str> {
    if lower_name.ends_with(".tar.gz") || lower_name.ends_with(".tgz") {
        return Some("tar.gz");
    }
    let ext = lower_name.rsplit('.').next()?;
    if SUPPORTED_EXTENSIONS.contains(&ext) {
        Some(match ext {
            "apk" => "apk",
            "aab" => "aab",
            "ipa" => "ipa",
            "dmg" => "dmg",
            "deb" => "deb",
            "rpm" => "rpm",
            "appimage" => "appimage",
            "exe" => "exe",
            "msi" => "msi",
            "msix" => "msix",
            "hap" => "hap",
            "pkg" => "pkg",
            "zip" => "zip",
            "json" => "json",
            _ => return None,
        })
    } else {
        None
    }
}

fn build_discovered_item(
    project_root: &Path,
    path: &Path,
    format: &str,
) -> Option<DiscoveredProjectArtifact> {
    let meta = std::fs::metadata(path).ok()?;
    let size_bytes = if path.is_dir() {
        dir_size_bytes(path)
    } else {
        meta.len()
    };
    let modified_at = meta
        .modified()
        .ok()
        .map(|t| DateTime::<Utc>::from(t).to_rfc3339());
    let rel_path = path
        .strip_prefix(project_root)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&rel_path)
        .to_string();
    let deep_supported = matches!(
        format,
        "apk" | "aab" | "ipa" | "dmg" | "app" | "zip" | "json"
    );

    Some(DiscoveredProjectArtifact {
        name,
        rel_path,
        format: format.to_string(),
        size_bytes,
        modified_at,
        deep_supported,
    })
}

fn dir_size_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if let Ok(meta) = std::fs::symlink_metadata(&p) {
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() {
                total = total.saturating_add(dir_size_bytes(&p));
            }
        }
    }
    total
}

fn sha256_file_or_dir(path: &Path) -> ApiResult<String> {
    let mut hasher = Sha256::new();
    if path.is_file() {
        let mut file = File::open(path)?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
    } else {
        hasher.update(path.to_string_lossy().as_bytes());
        hasher.update(dir_size_bytes(path).to_le_bytes());
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Validates that `rel_or_abs` resolves inside `project_root` (preventing path traversal).
pub fn resolve_artifact_inside_project(project_root: &Path, raw: &str) -> ApiResult<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("Artifact path must not be empty"));
    }
    let candidate = PathBuf::from(trimmed);
    let joined = if candidate.is_absolute() {
        candidate
    } else {
        project_root.join(candidate)
    };
    let canonical_root = std::fs::canonicalize(project_root)?;
    let canonical_target = std::fs::canonicalize(&joined)
        .map_err(|_| ApiError::not_found(format!("Artifact not found on disk: {trimmed}")))?;
    if !canonical_target.starts_with(&canonical_root) {
        return Err(ApiError::bad_request(
            "Artifact path must stay within the project directory",
        ));
    }
    Ok(canonical_target)
}

/// Analyzes a single artifact (or pre-generated `fastforge analyze` JSON report)
/// and normalizes its metadata, size breakdown, top-20 largest files, tech stack,
/// embedded components, permissions, and signing status.
pub fn analyze_artifact(project_root: &Path, target: &Path) -> ApiResult<NormalizedAnalysis> {
    let canonical_root =
        std::fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let rel_path = target
        .strip_prefix(&canonical_root)
        .or_else(|_| target.strip_prefix(project_root))
        .unwrap_or(target)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    let artifact_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&rel_path)
        .to_string();
    let lower = artifact_name.to_ascii_lowercase();
    let format = if target.is_dir() && lower.ends_with(".app") {
        "app"
    } else {
        detect_artifact_format(&lower).unwrap_or("binary")
    };

    // 1. Pre-generated analyzer JSON report
    if format == "json" && target.is_file() {
        let raw_text = std::fs::read_to_string(target)?;
        let parsed: Value = serde_json::from_str(&raw_text)
            .map_err(|e| ApiError::unprocessable(format!("Invalid analysis JSON report: {e}")))?;
        let report_val = unwrap_report_envelope(parsed)?;
        let sha256 = sha256_file_or_dir(target)?;
        return Ok(normalize_analyzer_json(
            &artifact_name,
            &rel_path,
            report_val,
            std::fs::metadata(target)?.len(),
            sha256,
        ));
    }

    // 2. Native fastforge_engine analyzers (.apk, .aab, .ipa, .dmg, .app)
    let config = AnalyzeConfig {
        path: target.to_string_lossy().into_owned(),
    };
    let native_result = match format {
        "apk" => Some(AndroidApkAnalyzer::new().analyze(config)),
        "aab" => Some(AndroidAabAnalyzer::new().analyze(config)),
        "ipa" => Some(IOSIpaAnalyzer::new().analyze(config)),
        "dmg" => Some(MacOSDmgAnalyzer::new().analyze(config)),
        "app" => Some(MacOSAppAnalyzer::new().analyze(config)),
        _ => None,
    };

    let size_bytes = if target.is_dir() {
        dir_size_bytes(target)
    } else {
        std::fs::metadata(target)?.len()
    };
    let sha256 = sha256_file_or_dir(target)?;

    if let Some(Ok(result)) = native_result {
        let raw_val = serde_json::to_value(&result.data)
            .unwrap_or_else(|_| json!({ "format": format, "fileSize": size_bytes }));
        return Ok(normalize_analyzer_json(
            &artifact_name,
            &rel_path,
            raw_val,
            size_bytes,
            sha256,
        ));
    }

    // 3. Generic / ZIP-backed artifact fallback (supports .zip, .msix, .hap, .exe, .msi, .deb, .rpm, etc.)
    let (uncompressed_bytes, breakdown, largest_files) = if target.is_file() {
        inspect_zip_fallback(target).unwrap_or_else(|| {
            (
                Some(size_bytes),
                vec![SizeBreakdownEntry {
                    name: format.to_uppercase(),
                    size_bytes,
                    percent: 100.0,
                }],
                vec![LargestFileEntry {
                    path: artifact_name.clone(),
                    size_bytes,
                    compressed_bytes: Some(size_bytes),
                }],
            )
        })
    } else {
        (Some(size_bytes), Vec::new(), Vec::new())
    };

    let raw_report = json!({
        "format": format,
        "fileName": artifact_name,
        "fileSize": size_bytes,
        "uncompressedSize": uncompressed_bytes,
        "sha256": sha256,
        "sizeBreakdown": breakdown,
        "largestFiles": largest_files,
    });

    Ok(NormalizedAnalysis {
        artifact_name,
        artifact_path: rel_path,
        platform: infer_platform_from_format(format),
        format: format.to_string(),
        app_name: None,
        identifier: None,
        version: None,
        build_number: None,
        size_bytes,
        uncompressed_bytes,
        sha256,
        size_breakdown: breakdown,
        largest_files,
        tech_stack: Vec::new(),
        components: Vec::new(),
        permissions: Vec::new(),
        signing: SigningSummaryInfo::default(),
        raw_report,
    })
}

fn unwrap_report_envelope(value: Value) -> ApiResult<Value> {
    if let Some(results) = value.get("results").and_then(Value::as_array) {
        if let Some(first) = results.first() {
            return Ok(first.clone());
        }
        return Err(ApiError::unprocessable(
            "Analysis report `results` array is empty",
        ));
    }
    if value.is_object() {
        return Ok(value);
    }
    Err(ApiError::unprocessable(
        "Analysis JSON must be an object or contain a `results` array",
    ))
}

fn inspect_zip_fallback(
    path: &Path,
) -> Option<(Option<u64>, Vec<SizeBreakdownEntry>, Vec<LargestFileEntry>)> {
    let file = File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;

    let mut categories: BTreeMap<String, u64> = BTreeMap::new();
    let mut entries: Vec<LargestFileEntry> = Vec::new();
    let mut total_uncompressed = 0u64;

    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().ok()?.to_string();
        let size = entry.size();
        let compressed = entry.compressed_size();
        total_uncompressed = total_uncompressed.saturating_add(size);

        let category = top_level_category(&name);
        *categories.entry(category).or_insert(0) += size;
        entries.push(LargestFileEntry {
            path: name,
            size_bytes: size,
            compressed_bytes: Some(compressed),
        });
    }

    entries.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.path.cmp(&b.path))
    });
    entries.truncate(TOP_LARGEST_FILES);

    let mut breakdown: Vec<SizeBreakdownEntry> = categories
        .into_iter()
        .map(|(name, size_bytes)| SizeBreakdownEntry {
            name,
            size_bytes,
            percent: if total_uncompressed > 0 {
                ((size_bytes as f64 / total_uncompressed as f64) * 1000.0).round() / 10.0
            } else {
                0.0
            },
        })
        .collect();
    breakdown.sort_by_key(|a| std::cmp::Reverse(a.size_bytes));

    Some((Some(total_uncompressed), breakdown, entries))
}

fn top_level_category(entry_path: &str) -> String {
    let trimmed = entry_path.trim_start_matches('/');
    if let Some((first, _)) = trimmed.split_once('/') {
        first.to_string()
    } else if let Some((_, ext)) = trimmed.rsplit_once('.') {
        format!(".{}", ext.to_ascii_lowercase())
    } else {
        "root".to_string()
    }
}

fn infer_platform_from_format(format: &str) -> Option<String> {
    match format {
        "apk" | "aab" => Some("android".to_string()),
        "ipa" => Some("ios".to_string()),
        "dmg" | "app" | "pkg" => Some("macos".to_string()),
        "exe" | "msi" | "msix" => Some("windows".to_string()),
        "deb" | "rpm" | "appimage" => Some("linux".to_string()),
        "hap" => Some("ohos".to_string()),
        _ => None,
    }
}

pub fn normalize_analyzer_json(
    fallback_name: &str,
    rel_path: &str,
    raw: Value,
    fallback_size: u64,
    fallback_sha256: String,
) -> NormalizedAnalysis {
    // Unwrap nested `app` payload inside DMG reports when inspecting inner details.
    let inner = raw.get("app").filter(|v| v.is_object()).unwrap_or(&raw);

    let format = str_at(&raw, &["format"])
        .or_else(|| str_at(inner, &["format"]))
        .unwrap_or_else(|| "unknown".to_string());
    let platform = str_at(&raw, &["platform"])
        .or_else(|| str_at(inner, &["platform"]))
        .or_else(|| infer_platform_from_format(&format));

    let artifact_name = str_at(&raw, &["fileName"]).unwrap_or_else(|| fallback_name.to_string());
    let app_name = str_at(inner, &["appName"])
        .or_else(|| str_at(inner, &["displayName"]))
        .or_else(|| str_at(inner, &["name"]));
    let identifier = str_at(inner, &["bundleId"])
        .or_else(|| str_at(inner, &["packageName"]))
        .or_else(|| str_at(inner, &["applicationId"]))
        .or_else(|| str_at(inner, &["identifier"]));
    let version = str_at(inner, &["versionName"])
        .or_else(|| str_at(inner, &["version"]))
        .or_else(|| str_at(inner, &["shortVersion"]))
        .or_else(|| str_at(&raw, &["version"]));
    let build_number = str_or_int_at(inner, &["buildNumber"])
        .or_else(|| str_or_int_at(inner, &["versionCode"]))
        .or_else(|| str_or_int_at(&raw, &["buildNumber"]))
        .or_else(|| str_or_int_at(&raw, &["versionCode"]));

    let size_bytes = u64_at(&raw, &["sizeBytes"])
        .or_else(|| u64_at(&raw, &["fileSize"]))
        .or_else(|| u64_at(&raw, &["size"]))
        .or_else(|| u64_at(&raw, &["packageSize"]))
        .or_else(|| u64_at(inner, &["sizeBytes"]))
        .unwrap_or(fallback_size);
    let uncompressed_bytes = u64_at(inner, &["contents", "uncompressedSizeBytes"])
        .or_else(|| u64_at(&raw, &["contents", "uncompressedSizeBytes"]))
        .or_else(|| u64_at(inner, &["uncompressedSizeBytes"]))
        .or_else(|| u64_at(inner, &["uncompressedSize"]))
        .or_else(|| u64_at(&raw, &["uncompressedSizeBytes"]))
        .or_else(|| u64_at(&raw, &["uncompressedSize"]))
        .or_else(|| u64_at(inner, &["installedSize"]));
    let sha256 = str_at(&raw, &["sha256"])
        .or_else(|| str_at(&raw, &["checksums", "sha256"]))
        .unwrap_or(fallback_sha256);

    let size_breakdown = extract_size_breakdown(inner, &raw);
    let largest_files = extract_largest_files(inner, &raw);
    let tech_stack = extract_tech_stack(inner);
    let components = extract_components(inner);
    let permissions = extract_permissions(inner);
    let signing = extract_signing_summary(inner, &raw);

    NormalizedAnalysis {
        artifact_name,
        artifact_path: rel_path.to_string(),
        platform,
        format,
        app_name,
        identifier,
        version,
        build_number,
        size_bytes,
        uncompressed_bytes,
        sha256,
        size_breakdown,
        largest_files,
        tech_stack,
        components,
        permissions,
        signing,
        raw_report: raw,
    }
}

fn str_at(val: &Value, path: &[&str]) -> Option<String> {
    let mut cur = val;
    for seg in path {
        cur = cur.get(*seg)?;
    }
    cur.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn u64_at(val: &Value, path: &[&str]) -> Option<u64> {
    let mut cur = val;
    for seg in path {
        cur = cur.get(*seg)?;
    }
    cur.as_u64()
}

fn str_or_int_at(val: &Value, path: &[&str]) -> Option<String> {
    let mut cur = val;
    for seg in path {
        cur = cur.get(*seg)?;
    }
    if let Some(s) = cur.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return Some(s.to_string());
    }
    if let Some(n) = cur.as_i64() {
        return Some(n.to_string());
    }
    cur.as_u64().map(|n| n.to_string())
}

fn extract_size_breakdown(inner: &Value, outer: &Value) -> Vec<SizeBreakdownEntry> {
    let src = inner
        .get("contents")
        .and_then(|c| c.get("sizeBreakdown"))
        .or_else(|| outer.get("contents").and_then(|c| c.get("sizeBreakdown")))
        .or_else(|| inner.get("sizeBreakdown"))
        .or_else(|| outer.get("sizeBreakdown"));
    let Some(val) = src else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    if let Some(map) = val.as_object() {
        for (name, v) in map {
            let bytes = v
                .as_u64()
                .or_else(|| v.get("size").and_then(Value::as_u64))
                .or_else(|| v.get("sizeBytes").and_then(Value::as_u64))
                .or_else(|| v.get("bytes").and_then(Value::as_u64))
                .unwrap_or(0);
            if bytes > 0 {
                entries.push(SizeBreakdownEntry {
                    name: name.clone(),
                    size_bytes: bytes,
                    percent: 0.0,
                });
            }
        }
    } else if let Some(arr) = val.as_array() {
        for item in arr {
            let name = item
                .get("name")
                .or_else(|| item.get("category"))
                .and_then(Value::as_str)
                .unwrap_or("other");
            let bytes = item
                .get("sizeBytes")
                .or_else(|| item.get("size"))
                .or_else(|| item.get("bytes"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if bytes > 0 {
                entries.push(SizeBreakdownEntry {
                    name: name.to_string(),
                    size_bytes: bytes,
                    percent: 0.0,
                });
            }
        }
    }

    let total: u64 = entries.iter().map(|e| e.size_bytes).sum();
    for entry in &mut entries {
        entry.percent = if total > 0 {
            ((entry.size_bytes as f64 / total as f64) * 1000.0).round() / 10.0
        } else {
            0.0
        };
    }
    entries.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.name.cmp(&b.name))
    });
    entries
}

fn extract_largest_files(inner: &Value, outer: &Value) -> Vec<LargestFileEntry> {
    let arr = inner
        .get("contents")
        .and_then(|c| c.get("largestEntries").or_else(|| c.get("largestFiles")))
        .or_else(|| {
            outer
                .get("contents")
                .and_then(|c| c.get("largestEntries").or_else(|| c.get("largestFiles")))
        })
        .or_else(|| inner.get("largestFiles"))
        .or_else(|| inner.get("largestEntries"))
        .or_else(|| outer.get("largestFiles"))
        .or_else(|| outer.get("largestEntries"))
        .and_then(Value::as_array);
    let Some(arr) = arr else {
        return Vec::new();
    };
    let mut items: Vec<LargestFileEntry> = arr
        .iter()
        .filter_map(|item| {
            let path = item
                .get("path")
                .or_else(|| item.get("name"))
                .and_then(Value::as_str)?
                .to_string();
            let size_bytes = item
                .get("sizeBytes")
                .or_else(|| item.get("uncompressedSize"))
                .or_else(|| item.get("size"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let compressed_bytes = item
                .get("compressedSizeBytes")
                .or_else(|| item.get("compressedBytes"))
                .or_else(|| item.get("compressedSize"))
                .and_then(Value::as_u64);
            Some(LargestFileEntry {
                path,
                size_bytes,
                compressed_bytes,
            })
        })
        .collect();
    items.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.path.cmp(&b.path))
    });
    items.truncate(TOP_LARGEST_FILES);
    items
}

fn extract_tech_stack(val: &Value) -> Vec<String> {
    let mut set = BTreeSet::new();
    if let Some(ts) = val.get("techStack") {
        if let Some(fw) = ts.get("framework").and_then(Value::as_str) {
            set.insert(fw.to_string());
        }
        for key in [
            "frameworks",
            "languages",
            "runtimes",
            "libraries",
            "dependencies",
        ] {
            if let Some(arr) = ts.get(key).and_then(Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        set.insert(s.to_string());
                    } else if let Some(name) = item.get("name").and_then(Value::as_str) {
                        if let Some(ver) = item.get("version").and_then(Value::as_str) {
                            set.insert(format!("{name}@{ver}"));
                        } else {
                            set.insert(name.to_string());
                        }
                    }
                }
            }
        }
    }
    if let Some(sdks) = val.get("thirdPartySdks").and_then(Value::as_array) {
        for item in sdks {
            if let Some(s) = item.as_str() {
                set.insert(s.to_string());
            } else if let Some(name) = item.get("name").and_then(Value::as_str) {
                set.insert(name.to_string());
            }
        }
    }
    set.into_iter().collect()
}

fn extract_components(val: &Value) -> Vec<String> {
    let mut set = BTreeSet::new();
    if let Some(comps) = val.get("components").and_then(Value::as_object) {
        for (group, list) in comps {
            if let Some(arr) = list.as_array() {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        set.insert(format!("{group}: {s}"));
                    } else if let Some(name) = item.get("name").and_then(Value::as_str) {
                        set.insert(format!("{group}: {name}"));
                    }
                }
            }
        }
    }
    for key in ["embeddedFrameworks", "nativeLibraries"] {
        if let Some(arr) = val.get(key).and_then(Value::as_array) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    set.insert(s.to_string());
                } else if let Some(name) = item.get("name").and_then(Value::as_str) {
                    set.insert(name.to_string());
                }
            }
        }
    }
    set.into_iter().collect()
}

fn extract_permissions(val: &Value) -> Vec<String> {
    let mut set = BTreeSet::new();
    if let Some(arr) = val.get("permissions").and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str() {
                set.insert(s.to_string());
            } else if let Some(name) = item.get("name").and_then(Value::as_str) {
                set.insert(name.to_string());
            }
        }
    }
    for container in [Some(val), val.get("capabilities")] {
        let Some(c) = container else {
            continue;
        };
        if let Some(usage) = c.get("privacyUsageDescriptions").and_then(Value::as_object) {
            for k in usage.keys() {
                set.insert(k.clone());
            }
        }
        if let Some(bg) = c.get("backgroundModes").and_then(Value::as_array) {
            for item in bg.iter().filter_map(Value::as_str) {
                set.insert(format!("backgroundMode:{item}"));
            }
        }
    }
    if let Some(manifest) = val.get("manifest")
        && let Some(arr) = manifest.get("permissions").and_then(Value::as_array)
    {
        for item in arr {
            if let Some(s) = item.as_str() {
                set.insert(s.to_string());
            } else if let Some(name) = item.get("name").and_then(Value::as_str) {
                set.insert(name.to_string());
            }
        }
    }
    set.into_iter().collect()
}

fn extract_signing_summary(inner: &Value, outer: &Value) -> SigningSummaryInfo {
    let sig = inner
        .get("codeSignature")
        .or_else(|| inner.get("signature"))
        .or_else(|| outer.get("codeSignature"))
        .or_else(|| outer.get("signature"))
        .or_else(|| inner.get("signing"))
        .or_else(|| outer.get("signing"))
        .or_else(|| inner.get("codeSign"))
        .or_else(|| outer.get("codeSign"));
    let mut info = SigningSummaryInfo::default();
    if let Some(s) = sig {
        info.signed = s
            .get("signed")
            .and_then(Value::as_bool)
            .or_else(|| s.get("isSigned").and_then(Value::as_bool))
            .or_else(|| s.get("verified").and_then(Value::as_bool))
            .or_else(|| s.get("jarSigned").and_then(Value::as_bool));
        info.notarized = s.get("notarized").and_then(Value::as_bool).or_else(|| {
            s.get("notarization")
                .and_then(|n| n.get("stapled").or_else(|| n.get("notarized")))
                .and_then(Value::as_bool)
        });
        info.gatekeeper_accepted = s
            .get("gatekeeper")
            .and_then(|g| g.get("accepted"))
            .and_then(Value::as_bool);
        if let Some(authority) = s.get("authority").and_then(Value::as_str) {
            info.signers.push(authority.to_string());
        }
        if let Some(authorities) = s.get("authorities").and_then(Value::as_array) {
            for a in authorities.iter().filter_map(Value::as_str) {
                info.signers.push(a.to_string());
            }
        }
        for key in ["signers", "certificates"] {
            if let Some(list) = s.get(key).and_then(Value::as_array) {
                for entry in list {
                    if let Some(subj) = entry.as_str() {
                        info.signers.push(subj.to_string());
                    } else if let Some(subj) = entry.get("subject").and_then(Value::as_str) {
                        info.signers.push(subj.to_string());
                    }
                }
            }
        }
    }
    if let Some(profile) = inner.get("provisioningProfile") {
        info.profile_expiry = profile
            .get("expirationDate")
            .and_then(Value::as_str)
            .map(ToString::to_string);
    }
    info
}

/// Computes a structured side-by-side diff between two persisted artifact analyses.
pub fn diff_analyses(
    base: &ArtifactAnalysisDetail,
    head: &ArtifactAnalysisDetail,
) -> ArtifactDiffResponse {
    let size_delta_bytes = head.size_bytes as i64 - base.size_bytes as i64;
    let size_delta_percent = if base.size_bytes > 0 {
        ((size_delta_bytes as f64 / base.size_bytes as f64) * 1000.0).round() / 10.0
    } else {
        0.0
    };
    let uncompressed_delta_bytes = match (base.uncompressed_bytes, head.uncompressed_bytes) {
        (Some(b), Some(h)) => Some(h as i64 - b as i64),
        _ => None,
    };

    // Breakdown deltas
    let mut base_bd: BTreeMap<&str, u64> = BTreeMap::new();
    for entry in &base.size_breakdown {
        base_bd.insert(entry.name.as_str(), entry.size_bytes);
    }
    let mut head_bd: BTreeMap<&str, u64> = BTreeMap::new();
    for entry in &head.size_breakdown {
        head_bd.insert(entry.name.as_str(), entry.size_bytes);
    }
    let all_cats: BTreeSet<&str> = base_bd.keys().chain(head_bd.keys()).copied().collect();
    let mut breakdown_deltas: Vec<BreakdownDelta> = all_cats
        .into_iter()
        .map(|name| {
            let b = base_bd.get(name).copied().unwrap_or(0);
            let h = head_bd.get(name).copied().unwrap_or(0);
            BreakdownDelta {
                name: name.to_string(),
                base_bytes: b,
                head_bytes: h,
                delta_bytes: h as i64 - b as i64,
            }
        })
        .collect();
    breakdown_deltas.sort_by(|a, b| {
        b.delta_bytes
            .abs()
            .cmp(&a.delta_bytes.abs())
            .then_with(|| a.name.cmp(&b.name))
    });

    // Largest file deltas
    let mut base_files: BTreeMap<&str, u64> = BTreeMap::new();
    for f in &base.largest_files {
        base_files.insert(f.path.as_str(), f.size_bytes);
    }
    let mut head_files: BTreeMap<&str, u64> = BTreeMap::new();
    for f in &head.largest_files {
        head_files.insert(f.path.as_str(), f.size_bytes);
    }
    let all_files: BTreeSet<&str> = base_files
        .keys()
        .chain(head_files.keys())
        .copied()
        .collect();
    let mut file_deltas: Vec<FileSizeDelta> = all_files
        .into_iter()
        .filter_map(|path| {
            let b = base_files.get(path).copied().unwrap_or(0);
            let h = head_files.get(path).copied().unwrap_or(0);
            let delta = h as i64 - b as i64;
            if delta == 0 {
                return None;
            }
            Some(FileSizeDelta {
                path: path.to_string(),
                base_bytes: b,
                head_bytes: h,
                delta_bytes: delta,
            })
        })
        .collect();
    file_deltas.sort_by(|a, b| {
        b.delta_bytes
            .abs()
            .cmp(&a.delta_bytes.abs())
            .then_with(|| a.path.cmp(&b.path))
    });
    file_deltas.truncate(TOP_LARGEST_FILES);

    let (added_permissions, removed_permissions) =
        diff_string_sets(&base.permissions, &head.permissions);
    let (added_components, removed_components) =
        diff_string_sets(&base.components, &head.components);
    let (added_tech_stack, removed_tech_stack) =
        diff_string_sets(&base.tech_stack, &head.tech_stack);

    let signing_regression =
        base.signing.signed == Some(true) && head.signing.signed == Some(false);

    ArtifactDiffResponse {
        base_id: base.id.clone(),
        head_id: head.id.clone(),
        base_name: base.artifact_name.clone(),
        head_name: head.artifact_name.clone(),
        base_version: base.version.clone(),
        head_version: head.version.clone(),
        base_size_bytes: base.size_bytes,
        head_size_bytes: head.size_bytes,
        size_delta_bytes,
        size_delta_percent,
        uncompressed_delta_bytes,
        breakdown_deltas,
        file_deltas,
        added_permissions,
        removed_permissions,
        added_components,
        removed_components,
        added_tech_stack,
        removed_tech_stack,
        signing_regression,
    }
}

fn diff_string_sets(base: &[String], head: &[String]) -> (Vec<String>, Vec<String>) {
    let base_set: BTreeSet<&str> = base.iter().map(String::as_str).collect();
    let head_set: BTreeSet<&str> = head.iter().map(String::as_str).collect();
    let added = head_set
        .difference(&base_set)
        .map(|s| (*s).to_string())
        .collect();
    let removed = base_set
        .difference(&head_set)
        .map(|s| (*s).to_string())
        .collect();
    (added, removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;

    #[test]
    fn discovers_dist_artifacts_and_analyzes_zip_and_json_reports() {
        let dir = tempdir().unwrap();
        let dist = dir.path().join("dist");
        std::fs::create_dir_all(&dist).unwrap();

        // Create a .app bundle directory (must be reported as 1 item, not walked inside)
        let app_dir = dist.join("Demo.app").join("Contents").join("MacOS");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::write(app_dir.join("Demo"), b"macho").unwrap();

        // Create a zip artifact
        let zip_path = dist.join("demo-1.0.0.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            zw.start_file("bin/app", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(&vec![b'x'; 4096]).unwrap();
            zw.start_file("assets/logo.png", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(&vec![b'y'; 1024]).unwrap();
            zw.finish().unwrap();
        }

        // Create a pre-generated analyzer JSON report
        let report_path = dist.join("demo-1.0.0.apk.json");
        std::fs::write(
            &report_path,
            serde_json::to_string(&json!({
                "format": "apk",
                "platform": "android",
                "fileName": "demo-1.0.0.apk",
                "appName": "Demo",
                "packageName": "dev.fastforge.demo",
                "versionName": "1.0.0",
                "versionCode": "10",
                "fileSize": 10_000_000u64,
                "uncompressedSize": 18_000_000u64,
                "sizeBreakdown": { "lib": 6_000_000u64, "assets": 4_000_000u64 },
                "largestFiles": [
                    { "path": "lib/arm64-v8a/libapp.so", "size": 5_000_000u64 }
                ],
                "techStack": { "framework": "flutter", "libraries": ["firebase_core"] },
                "permissions": ["android.permission.INTERNET"],
                "signing": { "signed": true, "authority": "CN=Demo" }
            }))
            .unwrap(),
        )
        .unwrap();

        let discovered = discover_project_artifacts(dir.path());
        assert_eq!(discovered.len(), 3);
        assert!(
            discovered
                .iter()
                .any(|a| a.format == "app" && a.name == "Demo.app")
        );
        assert!(discovered.iter().any(|a| a.format == "zip"));
        assert!(discovered.iter().any(|a| a.format == "json"));

        let zip_analysis = analyze_artifact(dir.path(), &zip_path).unwrap();
        assert_eq!(zip_analysis.uncompressed_bytes, Some(5120));
        assert_eq!(zip_analysis.largest_files.len(), 2);
        assert_eq!(zip_analysis.largest_files[0].path, "bin/app");

        let json_analysis = analyze_artifact(dir.path(), &report_path).unwrap();
        assert_eq!(json_analysis.format, "apk");
        assert_eq!(json_analysis.version.as_deref(), Some("1.0.0"));
        assert_eq!(json_analysis.size_bytes, 10_000_000);
        assert_eq!(
            json_analysis.permissions,
            vec!["android.permission.INTERNET"]
        );
        assert_eq!(json_analysis.signing.signed, Some(true));
    }

    #[test]
    fn diffs_two_analyses_and_detects_signing_regression() {
        let base = ArtifactAnalysisDetail {
            id: "a1".to_string(),
            project_id: "p1".to_string(),
            artifact_name: "demo-1.0.0.apk".to_string(),
            artifact_path: "dist/demo-1.0.0.apk".to_string(),
            platform: Some("android".to_string()),
            format: "apk".to_string(),
            app_name: Some("Demo".to_string()),
            identifier: Some("dev.demo".to_string()),
            version: Some("1.0.0".to_string()),
            build_number: Some("1".to_string()),
            size_bytes: 10_000_000,
            uncompressed_bytes: Some(15_000_000),
            sha256: "aaa".to_string(),
            size_breakdown: vec![
                SizeBreakdownEntry {
                    name: "lib".to_string(),
                    size_bytes: 6_000_000,
                    percent: 60.0,
                },
                SizeBreakdownEntry {
                    name: "assets".to_string(),
                    size_bytes: 4_000_000,
                    percent: 40.0,
                },
            ],
            largest_files: vec![LargestFileEntry {
                path: "lib/libapp.so".to_string(),
                size_bytes: 5_000_000,
                compressed_bytes: None,
            }],
            tech_stack: vec!["flutter".to_string()],
            components: vec!["libapp.so".to_string()],
            permissions: vec!["android.permission.INTERNET".to_string()],
            signing: SigningSummaryInfo {
                signed: Some(true),
                ..Default::default()
            },
            raw_report: json!({}),
            created_at: "2026-06-01T00:00:00Z".to_string(),
        };

        let mut head = base.clone();
        head.id = "a2".to_string();
        head.version = Some("1.1.0".to_string());
        head.size_bytes = 12_500_000;
        head.uncompressed_bytes = Some(18_000_000);
        head.size_breakdown[0].size_bytes = 8_500_000;
        head.largest_files[0].size_bytes = 7_500_000;
        head.permissions
            .push("android.permission.CAMERA".to_string());
        head.signing.signed = Some(false);

        let diff = diff_analyses(&base, &head);
        assert_eq!(diff.size_delta_bytes, 2_500_000);
        assert_eq!(diff.size_delta_percent, 25.0);
        assert_eq!(diff.uncompressed_delta_bytes, Some(3_000_000));
        assert_eq!(diff.added_permissions, vec!["android.permission.CAMERA"]);
        assert!(diff.removed_permissions.is_empty());
        assert!(diff.signing_regression);
        assert_eq!(diff.file_deltas[0].delta_bytes, 2_500_000);
    }

    #[test]
    fn normalizes_real_native_apk_ipa_and_macos_schemas_and_canonical_rel_path() {
        // 1. Real AndroidApkAnalyzer payload: nested `contents`, integer `buildNumber`, `signature`
        let apk_raw = json!({
            "platform": "android",
            "format": "apk",
            "identifier": "dev.fastforge.demo",
            "name": "Demo",
            "version": "2.1.0",
            "buildNumber": 42,
            "fileName": "demo-2.1.0.apk",
            "sizeBytes": 14_000_000u64,
            "manifest": { "permissions": ["android.permission.INTERNET"] },
            "contents": {
                "uncompressedSizeBytes": 26_000_000u64,
                "sizeBreakdown": { "lib": 9_000_000u64, "assets": 5_000_000u64 },
                "largestEntries": [
                    { "path": "lib/arm64-v8a/libflutter.so", "sizeBytes": 8_000_000u64, "compressedSizeBytes": 4_200_000u64 }
                ]
            },
            "signature": {
                "verified": true,
                "schemes": ["v2", "v3"],
                "signers": [{ "subject": "CN=Fastforge Release" }]
            }
        });
        let apk = normalize_analyzer_json("demo.apk", "dist/demo.apk", apk_raw, 0, "abc".into());
        assert_eq!(apk.size_bytes, 14_000_000);
        assert_eq!(apk.uncompressed_bytes, Some(26_000_000));
        assert_eq!(apk.build_number.as_deref(), Some("42"));
        assert_eq!(apk.size_breakdown.len(), 2);
        assert_eq!(apk.largest_files[0].compressed_bytes, Some(4_200_000));
        assert_eq!(apk.signing.signed, Some(true));
        assert_eq!(apk.signing.signers, vec!["CN=Fastforge Release"]);
        assert_eq!(apk.permissions, vec!["android.permission.INTERNET"]);

        // 2. Real IOSIpaAnalyzer / MacOS payload: `capabilities` nested perms + `codeSignature`
        let ipa_raw = json!({
            "platform": "ios",
            "format": "ipa",
            "identifier": "dev.fastforge.demo",
            "name": "Demo",
            "version": "2.1.0",
            "buildNumber": "42",
            "fileName": "demo-2.1.0.ipa",
            "sizeBytes": 18_000_000u64,
            "capabilities": {
                "privacyUsageDescriptions": { "NSCameraUsageDescription": "Scan QR" },
                "backgroundModes": ["fetch"]
            },
            "contents": {
                "uncompressedSizeBytes": 31_000_000u64,
                "sizeBreakdown": { "Frameworks": 12_000_000u64 },
                "largestEntries": [
                    { "path": "Frameworks/Flutter.framework/Flutter", "sizeBytes": 11_000_000u64, "compressedSizeBytes": 5_000_000u64 }
                ]
            },
            "codeSignature": {
                "signed": true,
                "notarized": true,
                "gatekeeper": { "accepted": true },
                "authorities": ["Apple Distribution: Acme Corp"]
            }
        });
        let ipa = normalize_analyzer_json("demo.ipa", "dist/demo.ipa", ipa_raw, 0, "def".into());
        assert_eq!(ipa.size_bytes, 18_000_000);
        assert_eq!(ipa.uncompressed_bytes, Some(31_000_000));
        assert!(
            ipa.permissions
                .contains(&"NSCameraUsageDescription".to_string())
        );
        assert!(
            ipa.permissions
                .contains(&"backgroundMode:fetch".to_string())
        );
        assert_eq!(ipa.signing.signed, Some(true));
        assert_eq!(ipa.signing.notarized, Some(true));
        assert_eq!(ipa.signing.gatekeeper_accepted, Some(true));
        assert_eq!(ipa.signing.signers, vec!["Apple Distribution: Acme Corp"]);

        // 3. Canonicalized target path still produces clean project-relative artifact_path
        let dir = tempdir().unwrap();
        let dist = dir.path().join("dist");
        std::fs::create_dir_all(&dist).unwrap();
        let artifact = dist.join("sample.bin");
        std::fs::write(&artifact, b"hello").unwrap();
        let canonical_target =
            resolve_artifact_inside_project(dir.path(), "dist/sample.bin").unwrap();
        let analyzed = analyze_artifact(dir.path(), &canonical_target).unwrap();
        assert_eq!(analyzed.artifact_path, "dist/sample.bin");
    }
}
