use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::Deserialize;
use serde_yaml::{Mapping, Value as YamlValue};
use tokio::process::Command;
use uuid::Uuid;

use crate::dto::{
    CatalogFieldRule, CatalogLocaleEntry, CatalogScreenshotItem, CatalogSyncAction,
    CatalogSyncRequest, CatalogSyncResponse, CatalogTranslateMode, CatalogValidationIssue,
    CatalogValidationSeverity, CatalogValidationSummary, CatalogVersionOption,
    ReorderCatalogScreenshotsRequest, ReorderCatalogScreenshotsResponse, StoreCatalogResponse,
    TranslateCatalogRequest, TranslateCatalogResponse, UpdateCatalogLocalesRequest,
    UploadCatalogScreenshotRequest,
};
use crate::error::{ApiError, ApiResult};

const MAX_SCREENSHOT_BYTES: usize = 20 * 1024 * 1024;
const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
const DEFAULT_OPENAI_MODEL: &str = "gpt-4o-mini";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogStore {
    AppStore,
    GooglePlay,
    AppGallery,
    MsStore,
}

impl CatalogStore {
    pub fn parse(store_id: &str) -> ApiResult<Self> {
        match store_id {
            "appstore" => Ok(Self::AppStore),
            "googleplay" => Ok(Self::GooglePlay),
            "appgallery" => Ok(Self::AppGallery),
            "msstore" => Ok(Self::MsStore),
            _ => Err(ApiError::not_found(format!(
                "Unsupported store for catalog editor: {store_id}"
            ))),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::AppStore => "appstore",
            Self::GooglePlay => "googleplay",
            Self::AppGallery => "appgallery",
            Self::MsStore => "msstore",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::AppStore => "App Store Connect",
            Self::GooglePlay => "Google Play Console",
            Self::AppGallery => "Huawei AppGallery Connect",
            Self::MsStore => "Microsoft Store",
        }
    }
}

/// Returns the store-specific catalog metadata field rules and character limits.
pub fn field_rules_for_store(store: CatalogStore) -> Vec<CatalogFieldRule> {
    match store {
        CatalogStore::AppStore => vec![
            rule("name", "App Name", 30, true, false, "info"),
            rule("subtitle", "Subtitle", 30, false, false, "info"),
            rule(
                "promotionalText",
                "Promotional Text",
                170,
                false,
                true,
                "version",
            ),
            rule("description", "Description", 4000, true, true, "version"),
            rule("keywords", "Keywords", 100, false, false, "version"),
            rule("whatsNew", "What's New", 4000, false, true, "version"),
        ],
        CatalogStore::GooglePlay => vec![
            rule("title", "Title", 30, true, false, "listing"),
            rule(
                "shortDescription",
                "Short Description",
                80,
                true,
                true,
                "listing",
            ),
            rule(
                "fullDescription",
                "Full Description",
                4000,
                true,
                true,
                "listing",
            ),
            rule("whatsNew", "Release Notes", 500, false, true, "listing"),
        ],
        CatalogStore::AppGallery => vec![
            rule("appName", "App Name", 64, true, false, "language"),
            rule(
                "briefInfo",
                "Brief Introduction",
                80,
                false,
                true,
                "language",
            ),
            rule("appDesc", "App Description", 8000, true, true, "language"),
            rule("newFeatures", "New Features", 1000, false, true, "language"),
        ],
        CatalogStore::MsStore => vec![
            rule("title", "Title", 200, true, false, "listing"),
            rule(
                "shortDescription",
                "Short Description",
                270,
                false,
                true,
                "listing",
            ),
            rule("description", "Description", 10000, true, true, "listing"),
            rule(
                "releaseNotes",
                "Release Notes",
                1500,
                false,
                true,
                "listing",
            ),
        ],
    }
}

fn rule(
    key: &str,
    label: &str,
    max_chars: usize,
    required: bool,
    multiline: bool,
    scope: &str,
) -> CatalogFieldRule {
    CatalogFieldRule {
        key: key.to_string(),
        label: label.to_string(),
        max_chars,
        required,
        multiline,
        scope: scope.to_string(),
    }
}

/// Rejects unsafe path segments that could escape `.fastforge/stores/<store>/`.
pub fn validate_path_segment(label: &str, value: &str) -> ApiResult<String> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.contains("..")
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(ApiError::bad_request(format!("Invalid {label}: `{value}`")));
    }
    Ok(trimmed.to_string())
}

fn validate_file_name(file_name: &str) -> ApiResult<String> {
    let clean = validate_path_segment("file name", file_name)?;
    let lower = clean.to_ascii_lowercase();
    if !(lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp"))
    {
        return Err(ApiError::bad_request(format!(
            "Unsupported screenshot file extension: `{clean}`"
        )));
    }
    Ok(clean)
}

fn store_root_dir(project_root: &Path, store: CatalogStore) -> PathBuf {
    project_root
        .join(".fastforge")
        .join("stores")
        .join(store.id())
}

fn deepest_existing_canonical(path: &Path) -> ApiResult<PathBuf> {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        let Some(parent) = probe.parent() else {
            break;
        };
        probe = parent.to_path_buf();
    }
    std::fs::canonicalize(&probe).map_err(|err| {
        ApiError::bad_request(format!(
            "Unable to resolve catalog path `{}`: {err}",
            path.display()
        ))
    })
}

fn ensure_within_store_root(store_root: &Path, candidate: &Path) -> ApiResult<()> {
    if !candidate.starts_with(store_root) {
        return Err(ApiError::bad_request(
            "Requested path escapes store catalog directory",
        ));
    }

    let resolved_candidate = deepest_existing_canonical(candidate)?;
    if store_root.exists() {
        let canonical_root = std::fs::canonicalize(store_root).map_err(|err| {
            ApiError::bad_request(format!(
                "Unable to resolve store catalog root `{}`: {err}",
                store_root.display()
            ))
        })?;
        if !resolved_candidate.starts_with(&canonical_root) {
            return Err(ApiError::bad_request(
                "Requested path escapes store catalog directory via symlink",
            ));
        }
    } else {
        let canonical_ancestor = deepest_existing_canonical(store_root)?;
        if !resolved_candidate.starts_with(&canonical_ancestor) {
            return Err(ApiError::bad_request(
                "Requested path escapes store catalog directory via symlink",
            ));
        }
    }

    Ok(())
}

#[derive(Debug, Default, Deserialize)]
struct PartialConfig {
    #[serde(default)]
    stores: PartialStores,
}

#[derive(Debug, Default, Deserialize)]
struct PartialStores {
    #[serde(default)]
    appstore: Option<PartialAppStore>,
    #[serde(default)]
    googleplay: Option<PartialGooglePlay>,
    #[serde(default)]
    appgallery: Option<PartialAppGallery>,
    #[serde(default)]
    msstore: Option<PartialMsStore>,
}

#[derive(Debug, Default, Deserialize)]
struct PartialAppStore {
    #[serde(default)]
    apps: Vec<PartialAppStoreApp>,
}

#[derive(Debug, Default, Deserialize)]
struct PartialAppStoreApp {
    #[serde(default)]
    bundle_id: Option<String>,
    #[serde(default)]
    app_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct PartialGooglePlay {
    #[serde(default)]
    apps: Vec<PartialGooglePlayApp>,
}

#[derive(Debug, Default, Deserialize)]
struct PartialGooglePlayApp {
    #[serde(default)]
    package_name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct PartialAppGallery {
    #[serde(default)]
    apps: Vec<PartialAppGalleryApp>,
}

#[derive(Debug, Default, Deserialize)]
struct PartialAppGalleryApp {
    #[serde(default)]
    package_name: Option<String>,
    #[serde(default)]
    app_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct PartialMsStore {
    #[serde(default)]
    apps: Vec<PartialMsStoreApp>,
}

#[derive(Debug, Default, Deserialize)]
struct PartialMsStoreApp {
    #[serde(default)]
    app_id: Option<String>,
}

fn discover_available_apps(project_root: &Path, store: CatalogStore) -> Vec<String> {
    let mut apps = BTreeSet::new();

    // 1. Discover directories under `.fastforge/stores/<store>/`
    let store_dir = store_root_dir(project_root, store);
    if let Ok(entries) = std::fs::read_dir(&store_dir) {
        for entry in entries.flatten() {
            if entry.path().is_dir()
                && let Some(name) = entry.file_name().to_str()
                && !name.starts_with('.')
            {
                apps.insert(name.to_string());
            }
        }
    }

    // 2. Discover configured apps in `.fastforge/config.yaml`
    let config_path = project_root.join(".fastforge").join("config.yaml");
    if let Ok(raw) = std::fs::read_to_string(&config_path)
        && let Ok(cfg) = serde_yaml::from_str::<PartialConfig>(&raw)
    {
        match store {
            CatalogStore::AppStore => {
                if let Some(s) = cfg.stores.appstore {
                    for app in s.apps {
                        if let Some(id) = app
                            .bundle_id
                            .or(app.app_id)
                            .map(|v| v.trim().to_string())
                            .filter(|v| !v.is_empty())
                        {
                            apps.insert(id);
                        }
                    }
                }
            }
            CatalogStore::GooglePlay => {
                if let Some(s) = cfg.stores.googleplay {
                    for app in s.apps {
                        if let Some(id) = app
                            .package_name
                            .map(|v| v.trim().to_string())
                            .filter(|v| !v.is_empty())
                        {
                            apps.insert(id);
                        }
                    }
                }
            }
            CatalogStore::AppGallery => {
                if let Some(s) = cfg.stores.appgallery {
                    for app in s.apps {
                        if let Some(id) = app
                            .package_name
                            .or(app.app_id)
                            .map(|v| v.trim().to_string())
                            .filter(|v| !v.is_empty())
                        {
                            apps.insert(id);
                        }
                    }
                }
            }
            CatalogStore::MsStore => {
                if let Some(s) = cfg.stores.msstore {
                    for app in s.apps {
                        if let Some(id) = app
                            .app_id
                            .map(|v| v.trim().to_string())
                            .filter(|v| !v.is_empty())
                        {
                            apps.insert(id);
                        }
                    }
                }
            }
        }
    }

    apps.into_iter().collect()
}

fn discover_appstore_versions(app_dir: &Path) -> Vec<CatalogVersionOption> {
    let mut versions = Vec::new();
    let versions_root = app_dir.join("versions");
    let Ok(platform_entries) = std::fs::read_dir(&versions_root) else {
        return versions;
    };
    let mut platforms: Vec<String> = platform_entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|name| !name.starts_with('.'))
        .collect();
    platforms.sort();

    for platform in platforms {
        let p_dir = versions_root.join(&platform);
        let Ok(ver_entries) = std::fs::read_dir(&p_dir) else {
            continue;
        };
        let mut vers: Vec<String> = ver_entries
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .filter(|name| !name.starts_with('.'))
            .collect();
        vers.sort();
        for version in vers {
            versions.push(CatalogVersionOption {
                platform: platform.clone(),
                version,
            });
        }
    }
    versions
}

fn read_yaml_mapping(path: &Path) -> Mapping {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Mapping::new();
    };
    match serde_yaml::from_str::<YamlValue>(&raw) {
        Ok(YamlValue::Mapping(map)) => map,
        _ => Mapping::new(),
    }
}

fn yaml_get_string(map: &Mapping, key: &str) -> Option<String> {
    map.get(YamlValue::String(key.to_string()))
        .and_then(|v| match v {
            YamlValue::String(s) => Some(s.clone()),
            YamlValue::Number(n) => Some(n.to_string()),
            _ => None,
        })
}

fn yaml_set_or_remove_string(map: &mut Mapping, key: &str, value: &str) {
    let ykey = YamlValue::String(key.to_string());
    if value.trim().is_empty() {
        map.remove(&ykey);
    } else {
        map.insert(ykey, YamlValue::String(value.to_string()));
    }
}

fn write_yaml_mapping(path: &Path, map: &Mapping) -> ApiResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let content = serde_yaml::to_string(&YamlValue::Mapping(map.clone()))
        .map_err(|e| ApiError::internal(format!("Failed to serialize catalog YAML: {e}")))?;
    std::fs::write(path, content)?;
    Ok(())
}

/// Validates all locales against the store's field rules and returns both
/// per-locale entries and the aggregate validation summary.
pub fn validate_catalog_locales(
    store: CatalogStore,
    raw_locales: &BTreeMap<String, BTreeMap<String, String>>,
) -> (Vec<CatalogLocaleEntry>, CatalogValidationSummary) {
    let rules = field_rules_for_store(store);
    let mut issues = Vec::new();
    let mut entries = Vec::new();
    let mut total_errors = 0usize;
    let mut total_warnings = 0usize;

    for (locale, fields) in raw_locales {
        let mut locale_errors = 0usize;
        let mut locale_warnings = 0usize;
        let mut filled = 0usize;
        let mut normalized_fields = BTreeMap::new();

        for rule in &rules {
            let value = fields.get(&rule.key).cloned().unwrap_or_default();
            let char_count = value.chars().count();
            if !value.trim().is_empty() {
                filled += 1;
            } else if rule.required {
                locale_warnings += 1;
                total_warnings += 1;
                issues.push(CatalogValidationIssue {
                    locale: locale.clone(),
                    field: rule.key.clone(),
                    severity: CatalogValidationSeverity::Warning,
                    current_chars: 0,
                    max_chars: rule.max_chars,
                    message: format!("{}: required field `{}` is empty", locale, rule.label),
                });
            }

            if char_count > rule.max_chars {
                locale_errors += 1;
                total_errors += 1;
                issues.push(CatalogValidationIssue {
                    locale: locale.clone(),
                    field: rule.key.clone(),
                    severity: CatalogValidationSeverity::Error,
                    current_chars: char_count,
                    max_chars: rule.max_chars,
                    message: format!(
                        "{}: `{}` exceeds {} character limit ({}/{})",
                        locale, rule.label, rule.max_chars, char_count, rule.max_chars
                    ),
                });
            }

            normalized_fields.insert(rule.key.clone(), value);
        }

        entries.push(CatalogLocaleEntry {
            locale: locale.clone(),
            fields: normalized_fields,
            filled_fields: filled,
            total_fields: rules.len(),
            error_count: locale_errors,
            warning_count: locale_warnings,
        });
    }

    let summary = CatalogValidationSummary {
        error_count: total_errors,
        warning_count: total_warnings,
        valid: total_errors == 0,
        issues,
    };

    (entries, summary)
}

fn resolve_appstore_platform_version(
    app_dir: &Path,
    platform_param: Option<&str>,
    version_param: Option<&str>,
) -> ApiResult<(String, String, Vec<CatalogVersionOption>)> {
    let available = discover_appstore_versions(app_dir);
    let platform = match platform_param.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => validate_path_segment("platform", p)?,
        None => available
            .last()
            .map(|v| v.platform.clone())
            .unwrap_or_else(|| "IOS".to_string()),
    };
    let version = match version_param.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => validate_path_segment("version", v)?,
        None => available
            .iter()
            .rev()
            .find(|v| v.platform == platform)
            .map(|v| v.version.clone())
            .or_else(|| available.last().map(|v| v.version.clone()))
            .unwrap_or_else(|| "1.0.0".to_string()),
    };
    Ok((platform, version, available))
}

fn screenshot_dir_for(
    app_dir: &Path,
    store: CatalogStore,
    platform: Option<&str>,
    version: Option<&str>,
    locale: &str,
    device_type: &str,
) -> PathBuf {
    match store {
        CatalogStore::AppStore => app_dir
            .join("versions")
            .join(platform.unwrap_or("IOS"))
            .join(version.unwrap_or("1.0.0"))
            .join(locale)
            .join("screenshots")
            .join(device_type),
        CatalogStore::GooglePlay => app_dir.join("screenshots").join(locale).join(device_type),
        CatalogStore::MsStore | CatalogStore::AppGallery => {
            app_dir.join("images").join(locale).join(device_type)
        }
    }
}

fn is_image_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "webp"
                )
            })
}

fn mime_type_for_image(path: &Path) -> String {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png".to_string(),
        Some("jpg" | "jpeg") => "image/jpeg".to_string(),
        Some("webp") => "image/webp".to_string(),
        _ => "application/octet-stream".to_string(),
    }
}

/// Parses image dimensions from PNG IHDR or JPEG SOF headers without extra dependencies.
fn read_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG: 8-byte signature + 4-byte length + "IHDR" + width(4 BE) + height(4 BE)
    if bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return Some((w, h));
    }
    // JPEG SOF0/SOF2 marker scan
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = bytes[i + 1];
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            if i + 4 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
            if seg_len < 2 || i + 2 + seg_len > bytes.len() {
                break;
            }
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
                && i + 9 <= bytes.len()
            {
                let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as u32;
                return Some((w, h));
            }
            i += 2 + seg_len;
        }
    }
    None
}

fn scan_screenshots_in_dir(
    project_root: &Path,
    dir: &Path,
    locale: &str,
    device_type: &str,
) -> Vec<CatalogScreenshotItem> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_image_file(p))
        .collect();
    files.sort();

    files
        .into_iter()
        .enumerate()
        .filter_map(|(idx, path)| {
            let file_name = path.file_name()?.to_str()?.to_string();
            let meta = std::fs::metadata(&path).ok()?;
            let dims = std::fs::read(&path)
                .ok()
                .and_then(|b| read_image_dimensions(&b));
            let relative_path = path
                .strip_prefix(project_root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            Some(CatalogScreenshotItem {
                locale: locale.to_string(),
                device_type: device_type.to_string(),
                file_name,
                relative_path,
                order: idx + 1,
                size_bytes: meta.len(),
                width: dims.map(|(w, _)| w),
                height: dims.map(|(_, h)| h),
                mime_type: mime_type_for_image(&path),
            })
        })
        .collect()
}

fn collect_all_screenshots(
    project_root: &Path,
    app_dir: &Path,
    store: CatalogStore,
    platform: Option<&str>,
    version: Option<&str>,
) -> Vec<CatalogScreenshotItem> {
    let mut items = Vec::new();

    match store {
        CatalogStore::AppStore => {
            let version_dir = app_dir
                .join("versions")
                .join(platform.unwrap_or("IOS"))
                .join(version.unwrap_or("1.0.0"));
            let Ok(locale_entries) = std::fs::read_dir(&version_dir) else {
                return items;
            };
            let mut locales: Vec<String> = locale_entries
                .flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|name| !name.starts_with('.'))
                .collect();
            locales.sort();
            for locale in locales {
                let ss_root = version_dir.join(&locale).join("screenshots");
                let Ok(device_entries) = std::fs::read_dir(&ss_root) else {
                    continue;
                };
                let mut devices: Vec<String> = device_entries
                    .flatten()
                    .filter(|e| e.path().is_dir())
                    .filter_map(|e| e.file_name().to_str().map(str::to_string))
                    .filter(|name| !name.starts_with('.'))
                    .collect();
                devices.sort();
                for device in devices {
                    let device_dir = ss_root.join(&device);
                    items.extend(scan_screenshots_in_dir(
                        project_root,
                        &device_dir,
                        &locale,
                        &device,
                    ));
                }
            }
        }
        CatalogStore::GooglePlay | CatalogStore::MsStore | CatalogStore::AppGallery => {
            let root_name = match store {
                CatalogStore::GooglePlay => "screenshots",
                _ => "images",
            };
            let media_root = app_dir.join(root_name);
            let Ok(locale_entries) = std::fs::read_dir(&media_root) else {
                return items;
            };
            let mut locales: Vec<String> = locale_entries
                .flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|name| !name.starts_with('.'))
                .collect();
            locales.sort();
            for locale in locales {
                let locale_dir = media_root.join(&locale);
                let Ok(device_entries) = std::fs::read_dir(&locale_dir) else {
                    continue;
                };
                let mut devices: Vec<String> = device_entries
                    .flatten()
                    .filter(|e| e.path().is_dir())
                    .filter_map(|e| e.file_name().to_str().map(str::to_string))
                    .filter(|name| !name.starts_with('.'))
                    .collect();
                devices.sort();
                for device in devices {
                    let device_dir = locale_dir.join(&device);
                    items.extend(scan_screenshots_in_dir(
                        project_root,
                        &device_dir,
                        &locale,
                        &device,
                    ));
                }
            }
        }
    }

    items
}

fn read_raw_locales(
    app_dir: &Path,
    store: CatalogStore,
    platform: Option<&str>,
    version: Option<&str>,
) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut locales: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();

    match store {
        CatalogStore::AppStore => {
            // 1. Read info/<locale>.yaml (name, subtitle)
            let info_dir = app_dir.join("info");
            if let Ok(entries) = std::fs::read_dir(&info_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file()
                        && path.extension().and_then(|e| e.to_str()) == Some("yaml")
                        && let Some(locale) = path.file_stem().and_then(|s| s.to_str())
                    {
                        let map = read_yaml_mapping(&path);
                        let loc_entry = locales.entry(locale.to_string()).or_default();
                        for key in ["name", "subtitle"] {
                            if let Some(val) = yaml_get_string(&map, key) {
                                loc_entry.insert(key.to_string(), val);
                            }
                        }
                    }
                }
            }

            // 2. Read versions/<platform>/<version>/<locale>/localization.yaml (or legacy version.yaml)
            let version_dir = app_dir
                .join("versions")
                .join(platform.unwrap_or("IOS"))
                .join(version.unwrap_or("1.0.0"));
            if let Ok(entries) = std::fs::read_dir(&version_dir) {
                for entry in entries.flatten() {
                    let dir = entry.path();
                    if dir.is_dir()
                        && let Some(locale) = entry.file_name().to_str()
                        && !locale.starts_with('.')
                    {
                        let loc_path = dir.join("localization.yaml");
                        let fallback_path = dir.join("version.yaml");
                        let source_path = if loc_path.is_file() {
                            loc_path
                        } else if fallback_path.is_file() {
                            fallback_path
                        } else {
                            continue;
                        };
                        let map = read_yaml_mapping(&source_path);
                        let loc_entry = locales.entry(locale.to_string()).or_default();
                        for key in ["promotionalText", "description", "keywords", "whatsNew"] {
                            if let Some(val) = yaml_get_string(&map, key) {
                                loc_entry.insert(key.to_string(), val);
                            }
                        }
                    }
                }
            }
        }
        CatalogStore::GooglePlay => {
            let listings_dir = app_dir.join("listings");
            if let Ok(entries) = std::fs::read_dir(&listings_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file()
                        && path.extension().and_then(|e| e.to_str()) == Some("yaml")
                        && let Some(locale) = path.file_stem().and_then(|s| s.to_str())
                    {
                        let map = read_yaml_mapping(&path);
                        let loc_entry = locales.entry(locale.to_string()).or_default();
                        for key in ["title", "shortDescription", "fullDescription", "whatsNew"] {
                            if let Some(val) = yaml_get_string(&map, key) {
                                loc_entry.insert(key.to_string(), val);
                            }
                        }
                    }
                }
            }
        }
        CatalogStore::AppGallery => {
            let langs_dir = app_dir.join("languages");
            if let Ok(entries) = std::fs::read_dir(&langs_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file()
                        && path.extension().and_then(|e| e.to_str()) == Some("yaml")
                        && let Some(locale) = path.file_stem().and_then(|s| s.to_str())
                    {
                        let map = read_yaml_mapping(&path);
                        let loc_entry = locales.entry(locale.to_string()).or_default();
                        for key in ["appName", "briefInfo", "appDesc", "newFeatures"] {
                            if let Some(val) = yaml_get_string(&map, key) {
                                loc_entry.insert(key.to_string(), val);
                            }
                        }
                    }
                }
            }
        }
        CatalogStore::MsStore => {
            let listings_dir = app_dir.join("listings");
            if let Ok(entries) = std::fs::read_dir(&listings_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file()
                        && path.extension().and_then(|e| e.to_str()) == Some("yaml")
                        && let Some(locale) = path.file_stem().and_then(|s| s.to_str())
                    {
                        let map = read_yaml_mapping(&path);
                        let loc_entry = locales.entry(locale.to_string()).or_default();
                        for key in ["title", "shortDescription", "description", "releaseNotes"] {
                            if let Some(val) = yaml_get_string(&map, key) {
                                loc_entry.insert(key.to_string(), val);
                            }
                        }
                    }
                }
            }
        }
    }

    locales
}

pub fn load_store_catalog(
    project_root: &Path,
    store_id: &str,
    app_param: Option<&str>,
    platform_param: Option<&str>,
    version_param: Option<&str>,
) -> ApiResult<StoreCatalogResponse> {
    let store = CatalogStore::parse(store_id)?;
    let available_apps = discover_available_apps(project_root, store);

    let app_id = match app_param.map(str::trim).filter(|s| !s.is_empty()) {
        Some(a) => validate_path_segment("app_id", a)?,
        None => available_apps
            .first()
            .cloned()
            .unwrap_or_else(|| "default".to_string()),
    };

    let store_root = store_root_dir(project_root, store);
    let app_dir = store_root.join(&app_id);
    ensure_within_store_root(&store_root, &app_dir)?;

    let (platform, version, available_versions) = if store == CatalogStore::AppStore {
        let (p, v, list) =
            resolve_appstore_platform_version(&app_dir, platform_param, version_param)?;
        (Some(p), Some(v), list)
    } else {
        (None, None, Vec::new())
    };

    let raw_locales = read_raw_locales(&app_dir, store, platform.as_deref(), version.as_deref());
    let (locales, validation) = validate_catalog_locales(store, &raw_locales);
    let screenshots = collect_all_screenshots(
        project_root,
        &app_dir,
        store,
        platform.as_deref(),
        version.as_deref(),
    );

    let catalog_root = app_dir
        .strip_prefix(project_root)
        .unwrap_or(&app_dir)
        .to_string_lossy()
        .replace('\\', "/");

    Ok(StoreCatalogResponse {
        store_id: store.id().to_string(),
        app_id,
        available_apps,
        platform,
        version,
        available_versions,
        catalog_root,
        exists: app_dir.is_dir(),
        field_rules: field_rules_for_store(store),
        locales,
        screenshots,
        validation,
    })
}

pub fn save_store_catalog_locales(
    project_root: &Path,
    store_id: &str,
    req: &UpdateCatalogLocalesRequest,
) -> ApiResult<StoreCatalogResponse> {
    let store = CatalogStore::parse(store_id)?;
    let app_id = validate_path_segment("app_id", &req.app_id)?;
    let store_root = store_root_dir(project_root, store);
    let app_dir = store_root.join(&app_id);
    ensure_within_store_root(&store_root, &app_dir)?;

    let (platform, version) = if store == CatalogStore::AppStore {
        let (p, v, _) = resolve_appstore_platform_version(
            &app_dir,
            req.platform.as_deref(),
            req.version.as_deref(),
        )?;
        (Some(p), Some(v))
    } else {
        (None, None)
    };

    let rules = field_rules_for_store(store);
    let allowed_keys: BTreeSet<&str> = rules.iter().map(|r| r.key.as_str()).collect();

    for (raw_locale, fields) in &req.locales {
        let locale = validate_path_segment("locale", raw_locale)?;
        match store {
            CatalogStore::AppStore => {
                // Preserve unknown keys in info/<locale>.yaml and always ensure `locale` is set
                // for `fastforge appstore catalog push` compatibility.
                let info_path = app_dir.join("info").join(format!("{locale}.yaml"));
                ensure_within_store_root(&store_root, &info_path)?;
                let mut info_map = read_yaml_mapping(&info_path);
                info_map
                    .entry(YamlValue::String("locale".to_string()))
                    .or_insert_with(|| YamlValue::String(locale.clone()));
                for key in ["name", "subtitle"] {
                    if let Some(val) = fields.get(key) {
                        yaml_set_or_remove_string(&mut info_map, key, val);
                    }
                }
                write_yaml_mapping(&info_path, &info_map)?;

                // Preserve unknown keys in versions/<platform>/<version>/<locale>/localization.yaml
                // and ensure `locale` is present for newly added locales.
                let vloc_path = app_dir
                    .join("versions")
                    .join(platform.as_deref().unwrap_or("IOS"))
                    .join(version.as_deref().unwrap_or("1.0.0"))
                    .join(&locale)
                    .join("localization.yaml");
                ensure_within_store_root(&store_root, &vloc_path)?;
                let mut vloc_map = read_yaml_mapping(&vloc_path);
                vloc_map
                    .entry(YamlValue::String("locale".to_string()))
                    .or_insert_with(|| YamlValue::String(locale.clone()));
                for key in ["promotionalText", "description", "keywords", "whatsNew"] {
                    if let Some(val) = fields.get(key) {
                        yaml_set_or_remove_string(&mut vloc_map, key, val);
                    }
                }
                write_yaml_mapping(&vloc_path, &vloc_map)?;
            }
            CatalogStore::GooglePlay => {
                let listing_path = app_dir.join("listings").join(format!("{locale}.yaml"));
                ensure_within_store_root(&store_root, &listing_path)?;
                let mut map = read_yaml_mapping(&listing_path);
                map.entry(YamlValue::String("language".to_string()))
                    .or_insert_with(|| YamlValue::String(locale.clone()));
                for (key, val) in fields {
                    if allowed_keys.contains(key.as_str()) {
                        yaml_set_or_remove_string(&mut map, key, val);
                    }
                }
                write_yaml_mapping(&listing_path, &map)?;
            }
            CatalogStore::AppGallery => {
                let lang_path = app_dir.join("languages").join(format!("{locale}.yaml"));
                ensure_within_store_root(&store_root, &lang_path)?;
                let mut map = read_yaml_mapping(&lang_path);
                for (key, val) in fields {
                    if allowed_keys.contains(key.as_str()) {
                        yaml_set_or_remove_string(&mut map, key, val);
                    }
                }
                write_yaml_mapping(&lang_path, &map)?;
            }
            CatalogStore::MsStore => {
                let listing_path = app_dir.join("listings").join(format!("{locale}.yaml"));
                ensure_within_store_root(&store_root, &listing_path)?;
                let mut map = read_yaml_mapping(&listing_path);
                for (key, val) in fields {
                    if allowed_keys.contains(key.as_str()) {
                        yaml_set_or_remove_string(&mut map, key, val);
                    }
                }
                write_yaml_mapping(&listing_path, &map)?;
            }
        }
    }

    load_store_catalog(
        project_root,
        store_id,
        Some(&app_id),
        platform.as_deref(),
        version.as_deref(),
    )
}

fn strip_numeric_prefix(stem: &str) -> &str {
    let bytes = stem.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0 && i < bytes.len() && (bytes[i] == b'_' || bytes[i] == b'-') {
        let rest = &stem[i + 1..];
        if !rest.is_empty() {
            return rest;
        }
    }
    stem
}

fn sanitize_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('_');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "screenshot".to_string()
    } else {
        trimmed.chars().take(48).collect()
    }
}

fn detect_image_ext(bytes: &[u8]) -> ApiResult<&'static str> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        Ok("png")
    } else if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        Ok("jpg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Ok("webp")
    } else {
        Err(ApiError::bad_request(
            "Screenshot payload must be a valid PNG, JPEG, or WebP image",
        ))
    }
}

pub fn save_catalog_screenshot(
    project_root: &Path,
    store_id: &str,
    req: &UploadCatalogScreenshotRequest,
) -> ApiResult<CatalogScreenshotItem> {
    let store = CatalogStore::parse(store_id)?;
    let app_id = validate_path_segment("app_id", &req.app_id)?;
    let locale = validate_path_segment("locale", &req.locale)?;
    let device_type = validate_path_segment("device_type", &req.device_type)?;

    let store_root = store_root_dir(project_root, store);
    let app_dir = store_root.join(&app_id);
    ensure_within_store_root(&store_root, &app_dir)?;

    let (platform, version) = if store == CatalogStore::AppStore {
        let (p, v, _) = resolve_appstore_platform_version(
            &app_dir,
            req.platform.as_deref(),
            req.version.as_deref(),
        )?;
        (Some(p), Some(v))
    } else {
        (None, None)
    };

    let b64_payload = req
        .image_base64
        .trim()
        .split_once("base64,")
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| req.image_base64.trim());
    let bytes = BASE64_STANDARD
        .decode(b64_payload)
        .map_err(|e| ApiError::bad_request(format!("Invalid base64 image payload: {e}")))?;

    if bytes.is_empty() || bytes.len() > MAX_SCREENSHOT_BYTES {
        return Err(ApiError::bad_request(format!(
            "Screenshot size must be between 1 byte and {} MB",
            MAX_SCREENSHOT_BYTES / (1024 * 1024)
        )));
    }
    let ext = detect_image_ext(&bytes)?;

    let target_dir = screenshot_dir_for(
        &app_dir,
        store,
        platform.as_deref(),
        version.as_deref(),
        &locale,
        &device_type,
    );
    ensure_within_store_root(&store_root, &target_dir)?;
    std::fs::create_dir_all(&target_dir)?;

    let existing = scan_screenshots_in_dir(project_root, &target_dir, &locale, &device_type);
    let next_index = existing.len() + 1;

    let base_slug = req
        .file_name
        .as_deref()
        .and_then(|name| Path::new(name).file_stem().and_then(|s| s.to_str()))
        .map(strip_numeric_prefix)
        .map(sanitize_slug)
        .unwrap_or_else(|| "framed".to_string());

    let mut file_name = format!("{next_index:03}_{base_slug}.{ext}");
    let mut dest = target_dir.join(&file_name);
    let mut counter = next_index;
    while dest.exists() {
        counter += 1;
        file_name = format!("{counter:03}_{base_slug}.{ext}");
        dest = target_dir.join(&file_name);
    }

    std::fs::write(&dest, &bytes)?;

    let dims = read_image_dimensions(&bytes);
    let relative_path = dest
        .strip_prefix(project_root)
        .unwrap_or(&dest)
        .to_string_lossy()
        .replace('\\', "/");

    Ok(CatalogScreenshotItem {
        locale,
        device_type,
        file_name,
        relative_path,
        order: next_index,
        size_bytes: bytes.len() as u64,
        width: dims.map(|(w, _)| w),
        height: dims.map(|(_, h)| h),
        mime_type: mime_type_for_image(&dest),
    })
}

#[derive(Debug, Clone, Copy)]
pub struct CatalogScreenshotRef<'a> {
    pub app_id: &'a str,
    pub platform: Option<&'a str>,
    pub version: Option<&'a str>,
    pub locale: &'a str,
    pub device_type: &'a str,
    pub file_name: &'a str,
}

pub fn read_catalog_screenshot_bytes(
    project_root: &Path,
    store_id: &str,
    target_ref: CatalogScreenshotRef<'_>,
) -> ApiResult<(Vec<u8>, String)> {
    let store = CatalogStore::parse(store_id)?;
    let app_id = validate_path_segment("app_id", target_ref.app_id)?;
    let locale = validate_path_segment("locale", target_ref.locale)?;
    let device_type = validate_path_segment("device_type", target_ref.device_type)?;
    let file_name = validate_file_name(target_ref.file_name)?;

    let store_root = store_root_dir(project_root, store);
    let app_dir = store_root.join(&app_id);
    ensure_within_store_root(&store_root, &app_dir)?;

    let (platform, version) = if store == CatalogStore::AppStore {
        let (p, v, _) =
            resolve_appstore_platform_version(&app_dir, target_ref.platform, target_ref.version)?;
        (Some(p), Some(v))
    } else {
        (None, None)
    };

    let target = screenshot_dir_for(
        &app_dir,
        store,
        platform.as_deref(),
        version.as_deref(),
        &locale,
        &device_type,
    )
    .join(&file_name);
    ensure_within_store_root(&store_root, &target)?;

    if !target.is_file() {
        return Err(ApiError::not_found(format!(
            "Screenshot not found: {locale}/{device_type}/{file_name}"
        )));
    }
    let bytes = std::fs::read(&target)?;
    Ok((bytes, mime_type_for_image(&target)))
}

pub fn reorder_catalog_screenshots(
    project_root: &Path,
    store_id: &str,
    req: &ReorderCatalogScreenshotsRequest,
) -> ApiResult<ReorderCatalogScreenshotsResponse> {
    let store = CatalogStore::parse(store_id)?;
    let app_id = validate_path_segment("app_id", &req.app_id)?;
    let locale = validate_path_segment("locale", &req.locale)?;
    let device_type = validate_path_segment("device_type", &req.device_type)?;

    let store_root = store_root_dir(project_root, store);
    let app_dir = store_root.join(&app_id);
    ensure_within_store_root(&store_root, &app_dir)?;

    let (platform, version) = if store == CatalogStore::AppStore {
        let (p, v, _) = resolve_appstore_platform_version(
            &app_dir,
            req.platform.as_deref(),
            req.version.as_deref(),
        )?;
        (Some(p), Some(v))
    } else {
        (None, None)
    };

    let target_dir = screenshot_dir_for(
        &app_dir,
        store,
        platform.as_deref(),
        version.as_deref(),
        &locale,
        &device_type,
    );
    ensure_within_store_root(&store_root, &target_dir)?;

    if !target_dir.is_dir() {
        return Err(ApiError::not_found(format!(
            "Screenshot directory does not exist for {locale}/{device_type}"
        )));
    }

    let existing_items = scan_screenshots_in_dir(project_root, &target_dir, &locale, &device_type);
    let existing_set: BTreeSet<String> =
        existing_items.iter().map(|i| i.file_name.clone()).collect();

    let mut seen = BTreeSet::new();
    let mut final_order = Vec::new();
    for raw_name in &req.ordered_file_names {
        let name = validate_file_name(raw_name)?;
        if !existing_set.contains(&name) {
            return Err(ApiError::bad_request(format!(
                "Screenshot `{name}` does not exist in {locale}/{device_type}"
            )));
        }
        if !seen.insert(name.clone()) {
            return Err(ApiError::bad_request(format!(
                "Duplicate screenshot `{name}` in reorder list"
            )));
        }
        final_order.push(name);
    }

    // Append any remaining screenshots not explicitly listed to avoid accidental loss.
    for item in &existing_items {
        if !seen.contains(&item.file_name) {
            final_order.push(item.file_name.clone());
        }
    }

    // Two-phase collision-free rename so swapping 001 <-> 002 never overwrites files.
    let token = Uuid::new_v4().simple().to_string();
    let mut staged: Vec<(PathBuf, String, String)> = Vec::with_capacity(final_order.len());
    for (idx, file_name) in final_order.iter().enumerate() {
        let src = target_dir.join(file_name);
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png")
            .to_ascii_lowercase();
        let stem = src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("screenshot");
        let base_slug = sanitize_slug(strip_numeric_prefix(stem));
        let tmp_name = format!(".tmp_reorder_{token}_{idx:03}.{ext}");
        let tmp_path = target_dir.join(tmp_name);
        std::fs::rename(&src, &tmp_path)?;
        staged.push((tmp_path, base_slug, ext));
    }

    for (idx, (tmp_path, base_slug, ext)) in staged.into_iter().enumerate() {
        let dest_name = format!("{:03}_{base_slug}.{ext}", idx + 1);
        let dest_path = target_dir.join(dest_name);
        std::fs::rename(&tmp_path, &dest_path)?;
    }

    let items = scan_screenshots_in_dir(project_root, &target_dir, &locale, &device_type);
    Ok(ReorderCatalogScreenshotsResponse {
        locale,
        device_type,
        items,
    })
}

pub fn delete_catalog_screenshot(
    project_root: &Path,
    store_id: &str,
    target_ref: CatalogScreenshotRef<'_>,
) -> ApiResult<()> {
    let store = CatalogStore::parse(store_id)?;
    let app_id = validate_path_segment("app_id", target_ref.app_id)?;
    let locale = validate_path_segment("locale", target_ref.locale)?;
    let device_type = validate_path_segment("device_type", target_ref.device_type)?;
    let file_name = validate_file_name(target_ref.file_name)?;

    let store_root = store_root_dir(project_root, store);
    let app_dir = store_root.join(&app_id);
    ensure_within_store_root(&store_root, &app_dir)?;

    let (platform, version) = if store == CatalogStore::AppStore {
        let (p, v, _) =
            resolve_appstore_platform_version(&app_dir, target_ref.platform, target_ref.version)?;
        (Some(p), Some(v))
    } else {
        (None, None)
    };

    let target = screenshot_dir_for(
        &app_dir,
        store,
        platform.as_deref(),
        version.as_deref(),
        &locale,
        &device_type,
    )
    .join(&file_name);
    ensure_within_store_root(&store_root, &target)?;

    if !target.is_file() {
        return Err(ApiError::not_found(format!(
            "Screenshot not found: {locale}/{device_type}/{file_name}"
        )));
    }
    std::fs::remove_file(&target)?;
    Ok(())
}

/// Builds a structured translation prompt that includes exact store character limits.
pub fn build_translation_prompt(
    store: CatalogStore,
    source_locale: &str,
    target_locales: &[String],
    source_fields: &BTreeMap<String, String>,
    rules: &[CatalogFieldRule],
) -> String {
    let mut limit_lines = Vec::new();
    for rule in rules {
        if source_fields.contains_key(&rule.key) {
            limit_lines.push(format!(
                "- `{}` ({}): MAXIMUM {} characters",
                rule.key, rule.label, rule.max_chars
            ));
        }
    }

    let source_json =
        serde_json::to_string_pretty(source_fields).unwrap_or_else(|_| "{}".to_string());

    format!(
        "Translate the following {} app store listing fields from `{}` into these target locales: {}.\n\
         Strictly respect each field's maximum character limit (counting every Unicode character):\n\
         {}\n\n\
         Return ONLY valid JSON with top-level keys equal to the target locale codes, mapping each locale to an object of translated field keys and strings.\n\
         Preserve brand names, URLs, and formatting naturally for each locale.\n\n\
         Source ({}):\n{}",
        store.display_name(),
        source_locale,
        target_locales.join(", "),
        limit_lines.join("\n"),
        source_locale,
        source_json
    )
}

fn resolve_translate_api_key(req_key: Option<&str>) -> Option<String> {
    if let Some(k) = req_key.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(k.to_string());
    }
    for env_name in ["FASTFORGE_TRANSLATE_API_KEY", "OPENAI_API_KEY"] {
        if let Ok(val) = std::env::var(env_name)
            && !val.trim().is_empty()
        {
            return Some(val.trim().to_string());
        }
    }
    None
}

fn strip_code_fences(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(after_open) = trimmed.strip_prefix("```") {
        let body = after_open
            .split_once('\n')
            .map(|(_, rest)| rest)
            .unwrap_or(after_open);
        body.strip_suffix("```").unwrap_or(body).trim()
    } else {
        trimmed
    }
}

pub async fn translate_store_catalog(
    project_root: &Path,
    store_id: &str,
    req: &TranslateCatalogRequest,
) -> ApiResult<TranslateCatalogResponse> {
    let store = CatalogStore::parse(store_id)?;
    let app_id = validate_path_segment("app_id", &req.app_id)?;
    let source_locale = validate_path_segment("source_locale", &req.source_locale)?;

    let mut target_locales = Vec::new();
    for loc in &req.target_locales {
        let clean = validate_path_segment("target_locale", loc)?;
        if clean != source_locale && !target_locales.contains(&clean) {
            target_locales.push(clean);
        }
    }
    if target_locales.is_empty() {
        return Err(ApiError::bad_request(
            "At least one target locale different from sourceLocale is required",
        ));
    }

    let catalog = load_store_catalog(
        project_root,
        store_id,
        Some(&app_id),
        req.platform.as_deref(),
        req.version.as_deref(),
    )?;
    let rules = field_rules_for_store(store);
    let rule_map: BTreeMap<String, &CatalogFieldRule> =
        rules.iter().map(|r| (r.key.clone(), r)).collect();

    let selected_fields: BTreeSet<String> = if req.fields.is_empty() {
        rules.iter().map(|r| r.key.clone()).collect()
    } else {
        req.fields
            .iter()
            .filter(|f| rule_map.contains_key(f.as_str()))
            .cloned()
            .collect()
    };

    let mut source_fields = BTreeMap::new();
    if let Some(override_fields) = &req.source_fields {
        for (k, v) in override_fields {
            if selected_fields.contains(k) && !v.trim().is_empty() {
                source_fields.insert(k.clone(), v.clone());
            }
        }
    } else if let Some(entry) = catalog.locales.iter().find(|l| l.locale == source_locale) {
        for (k, v) in &entry.fields {
            if selected_fields.contains(k) && !v.trim().is_empty() {
                source_fields.insert(k.clone(), v.clone());
            }
        }
    }

    if source_fields.is_empty() {
        return Err(ApiError::bad_request(format!(
            "No non-empty source fields found for locale `{source_locale}`"
        )));
    }

    let prompt = build_translation_prompt(
        store,
        &source_locale,
        &target_locales,
        &source_fields,
        &rules,
    );

    let Some(api_key) = resolve_translate_api_key(req.api_key.as_deref()) else {
        return Ok(TranslateCatalogResponse {
            mode: CatalogTranslateMode::PromptOnly,
            source_locale,
            target_locales,
            applied: false,
            model: None,
            prompt,
            translations: BTreeMap::new(),
            warnings: vec![
                "No LLM API key provided (provide one per request or set FASTFORGE_TRANSLATE_API_KEY / OPENAI_API_KEY). Copy the generated prompt below to translate with any LLM."
                    .to_string(),
            ],
            message: "Generated character-limit-aware translation prompt".to_string(),
        });
    };

    let base_url = req
        .api_base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_OPENAI_BASE_URL)
        .trim_end_matches('/');
    let model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_OPENAI_MODEL)
        .to_string();

    let endpoint = format!("{base_url}/chat/completions");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| ApiError::internal(format!("Failed to initialize HTTP client: {e}")))?;

    let payload = serde_json::json!({
        "model": model,
        "temperature": 0.2,
        "response_format": { "type": "json_object" },
        "messages": [
            {
                "role": "system",
                "content": "You are an expert mobile & desktop app store localization translator. Output ONLY valid JSON respecting all field character limits."
            },
            {
                "role": "user",
                "content": prompt
            }
        ]
    });

    let response = client
        .post(&endpoint)
        .bearer_auth(&api_key)
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            // Never include api_key in error messages.
            ApiError::unprocessable(format!("Translation API request failed: {e}"))
        })?;

    let status = response.status();
    let body_text = response.text().await.map_err(|e| {
        ApiError::unprocessable(format!("Failed to read translation response: {e}"))
    })?;

    if !status.is_success() {
        let snippet: String = body_text.chars().take(300).collect();
        return Err(ApiError::unprocessable(format!(
            "Translation API returned HTTP {}: {}",
            status.as_u16(),
            snippet
        )));
    }

    let parsed_resp: serde_json::Value = serde_json::from_str(&body_text)
        .map_err(|e| ApiError::unprocessable(format!("Invalid translation API JSON: {e}")))?;
    let content = parsed_resp["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| {
            ApiError::unprocessable("Translation API response did not contain message content")
        })?;
    let cleaned = strip_code_fences(content);
    let raw_translations: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_str(cleaned).map_err(|e| {
            ApiError::unprocessable(format!("Failed to parse translated JSON payload: {e}"))
        })?;

    let existing_by_locale: BTreeMap<String, BTreeMap<String, String>> = catalog
        .locales
        .into_iter()
        .map(|l| (l.locale, l.fields))
        .collect();

    let mut filtered_translations: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut warnings = Vec::new();

    for target in &target_locales {
        let Some(translated_fields) = raw_translations.get(target) else {
            warnings.push(format!("LLM response omitted locale `{target}`"));
            continue;
        };
        let mut out_fields = BTreeMap::new();
        for (field_key, translated_value) in translated_fields {
            if !selected_fields.contains(field_key) {
                continue;
            }
            if !req.overwrite_existing
                && existing_by_locale
                    .get(target)
                    .and_then(|m| m.get(field_key))
                    .is_some_and(|v| !v.trim().is_empty())
            {
                continue;
            }
            if let Some(rule) = rule_map.get(field_key) {
                let len = translated_value.chars().count();
                if len > rule.max_chars {
                    warnings.push(format!(
                        "{target}.{field_key}: translation is {len} chars (limit {})",
                        rule.max_chars
                    ));
                }
            }
            out_fields.insert(field_key.clone(), translated_value.clone());
        }
        if !out_fields.is_empty() {
            filtered_translations.insert(target.clone(), out_fields);
        }
    }

    let mut applied = false;
    if req.apply && !filtered_translations.is_empty() {
        let mut merged_to_save = BTreeMap::new();
        for (locale, translated_fields) in &filtered_translations {
            let mut merged = existing_by_locale.get(locale).cloned().unwrap_or_default();
            for (k, v) in translated_fields {
                merged.insert(k.clone(), v.clone());
            }
            merged_to_save.insert(locale.clone(), merged);
        }
        save_store_catalog_locales(
            project_root,
            store_id,
            &UpdateCatalogLocalesRequest {
                app_id,
                platform: req.platform.clone(),
                version: req.version.clone(),
                locales: merged_to_save,
            },
        )?;
        applied = true;
    }

    Ok(TranslateCatalogResponse {
        mode: CatalogTranslateMode::Llm,
        source_locale,
        target_locales,
        applied,
        model: Some(model),
        prompt,
        translations: filtered_translations,
        warnings,
        message: if applied {
            "Translations generated and saved to local catalog".to_string()
        } else {
            "Translations generated (preview ready)".to_string()
        },
    })
}

fn resolve_fastforge_cli_binary() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(stem) = exe.file_stem().and_then(|s| s.to_str())
        && stem.eq_ignore_ascii_case("fastforge")
    {
        return exe;
    }
    PathBuf::from("fastforge")
}

pub async fn sync_store_catalog(
    project_root: &Path,
    store_id: &str,
    req: &CatalogSyncRequest,
) -> ApiResult<CatalogSyncResponse> {
    let store = CatalogStore::parse(store_id)?;
    let app_id = validate_path_segment("app_id", &req.app_id)?;

    if store == CatalogStore::AppGallery {
        return Ok(CatalogSyncResponse {
            store_id: store.id().to_string(),
            app_id,
            action: req.action,
            success: false,
            exit_code: None,
            command: "fastforge appgallery catalog".to_string(),
            stdout: String::new(),
            stderr: String::new(),
            message: "Remote catalog pull/push CLI is not yet available for AppGallery Connect; local YAML and screenshot edits are saved under .fastforge/stores/appgallery/."
                .to_string(),
        });
    }

    let mut args: Vec<String> = Vec::new();
    match store {
        CatalogStore::AppStore => {
            args.push("appstore".to_string());
            args.push("catalog".to_string());
            match req.action {
                CatalogSyncAction::Pull => {
                    args.push("pull".to_string());
                    args.push("--app".to_string());
                    args.push(app_id.clone());
                }
                CatalogSyncAction::Push => {
                    args.push("push".to_string());
                    args.push("--app".to_string());
                    args.push(app_id.clone());
                }
                CatalogSyncAction::PushDryRun => {
                    args.push("push".to_string());
                    args.push("--app".to_string());
                    args.push(app_id.clone());
                    args.push("--dry-run".to_string());
                }
            }
        }
        CatalogStore::GooglePlay => {
            args.push("googleplay".to_string());
            args.push("catalog".to_string());
            match req.action {
                CatalogSyncAction::Pull => {
                    args.push("pull".to_string());
                    args.push("--package-name".to_string());
                    args.push(app_id.clone());
                }
                CatalogSyncAction::Push => {
                    args.push("push".to_string());
                    args.push("--package-name".to_string());
                    args.push(app_id.clone());
                }
                CatalogSyncAction::PushDryRun => {
                    args.push("push".to_string());
                    args.push("--package-name".to_string());
                    args.push(app_id.clone());
                    args.push("--dry-run".to_string());
                }
            }
        }
        CatalogStore::MsStore => {
            args.push("msstore".to_string());
            args.push("catalog".to_string());
            match req.action {
                CatalogSyncAction::Pull => {
                    args.push("pull".to_string());
                    args.push("--app".to_string());
                    args.push(app_id.clone());
                }
                CatalogSyncAction::Push => {
                    args.push("push".to_string());
                    args.push("--app".to_string());
                    args.push(app_id.clone());
                }
                CatalogSyncAction::PushDryRun => {
                    args.push("push".to_string());
                    args.push("--app".to_string());
                    args.push(app_id.clone());
                    args.push("--dry-run".to_string());
                }
            }
        }
        CatalogStore::AppGallery => unreachable!(),
    }

    let binary = resolve_fastforge_cli_binary();
    let display_cmd = format!("fastforge {}", args.join(" "));

    let output = match Command::new(&binary)
        .args(&args)
        .current_dir(project_root)
        .output()
        .await
    {
        Ok(out) => out,
        Err(err) => {
            return Ok(CatalogSyncResponse {
                store_id: store.id().to_string(),
                app_id,
                action: req.action,
                success: false,
                exit_code: None,
                command: display_cmd,
                stdout: String::new(),
                stderr: err.to_string(),
                message: format!("Failed to invoke `{}`: {err}", binary.display()),
            });
        }
    };

    let exit_code = output.status.code();
    let success = output.status.success();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let message = if success {
        format!("Catalog command succeeded: {display_cmd}")
    } else {
        format!(
            "Catalog command exited with code {}: {display_cmd}",
            exit_code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "unknown".to_string())
        )
    };

    Ok(CatalogSyncResponse {
        store_id: store.id().to_string(),
        app_id,
        action: req.action,
        success,
        exit_code,
        command: display_cmd,
        stdout,
        stderr,
        message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn sample_png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 2, 0, 0, 0]); // bit depth, color type, etc.
        bytes.extend_from_slice(&[0, 0, 0, 0]); // dummy CRC
        bytes
    }

    #[test]
    fn validates_store_character_limits_and_unicode_counts() {
        let mut locales = BTreeMap::new();
        let mut zh = BTreeMap::new();
        // 31 CJK characters -> exceeds App Store 30-char name limit
        zh.insert("name".to_string(), "测".repeat(31));
        zh.insert("subtitle".to_string(), "副标题".to_string());
        // description left empty -> required field warning
        locales.insert("zh-Hans".to_string(), zh);

        let (entries, summary) = validate_catalog_locales(CatalogStore::AppStore, &locales);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].error_count, 1);
        assert_eq!(entries[0].warning_count, 1);
        assert!(!summary.valid);
        assert_eq!(summary.error_count, 1);
        assert_eq!(summary.warning_count, 1);
        assert!(summary.issues.iter().any(|i| {
            i.field == "name"
                && i.severity == CatalogValidationSeverity::Error
                && i.current_chars == 31
                && i.max_chars == 30
        }));
        assert!(summary.issues.iter().any(|i| {
            i.field == "description" && i.severity == CatalogValidationSeverity::Warning
        }));
    }

    #[test]
    fn preserves_unknown_yaml_keys_when_saving_appstore_and_googleplay() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();

        // Pre-populate App Store info + version localization with extra keys
        let info_dir = root.join(".fastforge/stores/appstore/com.demo.app/info");
        let ver_dir = root.join(".fastforge/stores/appstore/com.demo.app/versions/IOS/1.2.0/en-US");
        std::fs::create_dir_all(&info_dir).unwrap();
        std::fs::create_dir_all(&ver_dir).unwrap();
        std::fs::write(
            info_dir.join("en-US.yaml"),
            "_id: info-123\nname: Old Name\nprivacyPolicyUrl: https://example.com/privacy\n",
        )
        .unwrap();
        std::fs::write(
            ver_dir.join("localization.yaml"),
            "_id: loc-456\ndescription: Old desc\nsupportUrl: https://example.com/support\n",
        )
        .unwrap();

        let mut locales = BTreeMap::new();
        let mut en = BTreeMap::new();
        en.insert("name".to_string(), "New App".to_string());
        en.insert("subtitle".to_string(), "Fast & clean".to_string());
        en.insert("description".to_string(), "Updated description".to_string());
        en.insert("keywords".to_string(), "fastforge,release".to_string());
        locales.insert("en-US".to_string(), en);

        let saved = save_store_catalog_locales(
            root,
            "appstore",
            &UpdateCatalogLocalesRequest {
                app_id: "com.demo.app".to_string(),
                platform: Some("IOS".to_string()),
                version: Some("1.2.0".to_string()),
                locales,
            },
        )
        .unwrap();

        assert!(saved.validation.valid);
        assert_eq!(saved.locales.len(), 1);
        assert_eq!(
            saved.locales[0].fields.get("name").map(String::as_str),
            Some("New App")
        );

        let info_raw = std::fs::read_to_string(info_dir.join("en-US.yaml")).unwrap();
        assert!(info_raw.contains("privacyPolicyUrl: https://example.com/privacy"));
        assert!(info_raw.contains("_id: info-123"));
        let vloc_raw = std::fs::read_to_string(ver_dir.join("localization.yaml")).unwrap();
        assert!(vloc_raw.contains("supportUrl: https://example.com/support"));
        assert!(vloc_raw.contains("_id: loc-456"));
    }

    #[test]
    fn saves_parses_dimensions_and_reorders_screenshots_without_prefix_drift() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        let png_b64 = BASE64_STANDARD.encode(sample_png_bytes(1290, 2796));

        let first = save_catalog_screenshot(
            root,
            "googleplay",
            &UploadCatalogScreenshotRequest {
                app_id: "com.demo.play".to_string(),
                platform: None,
                version: None,
                locale: "en-US".to_string(),
                device_type: "phone_screenshots".to_string(),
                file_name: Some("hero.png".to_string()),
                image_base64: format!("data:image/png;base64,{png_b64}"),
            },
        )
        .unwrap();
        assert_eq!(first.file_name, "001_hero.png");
        assert_eq!(first.width, Some(1290));
        assert_eq!(first.height, Some(2796));

        let second = save_catalog_screenshot(
            root,
            "googleplay",
            &UploadCatalogScreenshotRequest {
                app_id: "com.demo.play".to_string(),
                platform: None,
                version: None,
                locale: "en-US".to_string(),
                device_type: "phone_screenshots".to_string(),
                file_name: Some("dashboard.png".to_string()),
                image_base64: png_b64,
            },
        )
        .unwrap();
        assert_eq!(second.file_name, "002_dashboard.png");

        let reordered = reorder_catalog_screenshots(
            root,
            "googleplay",
            &ReorderCatalogScreenshotsRequest {
                app_id: "com.demo.play".to_string(),
                platform: None,
                version: None,
                locale: "en-US".to_string(),
                device_type: "phone_screenshots".to_string(),
                ordered_file_names: vec![second.file_name.clone(), first.file_name.clone()],
            },
        )
        .unwrap();

        assert_eq!(reordered.items.len(), 2);
        assert_eq!(reordered.items[0].file_name, "001_dashboard.png");
        assert_eq!(reordered.items[1].file_name, "002_hero.png");
    }

    #[test]
    fn rejects_path_traversal_segments() {
        assert!(validate_path_segment("app_id", "../escape").is_err());
        assert!(validate_path_segment("locale", "en/US").is_err());
        assert!(validate_path_segment("device_type", "..").is_err());
        assert!(validate_file_name("../secret.png").is_err());
        assert!(validate_file_name("script.sh").is_err());
    }

    #[test]
    fn appstore_new_locale_writes_locale_key_for_catalog_push() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();

        let mut locales = BTreeMap::new();
        let mut ja = BTreeMap::new();
        ja.insert("name".to_string(), "デモアプリ".to_string());
        ja.insert("description".to_string(), "日本語の説明".to_string());
        locales.insert("ja".to_string(), ja);

        save_store_catalog_locales(
            root,
            "appstore",
            &UpdateCatalogLocalesRequest {
                app_id: "com.demo.newloc".to_string(),
                platform: Some("IOS".to_string()),
                version: Some("1.0.0".to_string()),
                locales,
            },
        )
        .unwrap();

        let info_path = root.join(".fastforge/stores/appstore/com.demo.newloc/info/ja.yaml");
        let vloc_path = root.join(
            ".fastforge/stores/appstore/com.demo.newloc/versions/IOS/1.0.0/ja/localization.yaml",
        );
        let info_map = read_yaml_mapping(&info_path);
        let vloc_map = read_yaml_mapping(&vloc_path);
        assert_eq!(yaml_get_string(&info_map, "locale").as_deref(), Some("ja"));
        assert_eq!(yaml_get_string(&vloc_map, "locale").as_deref(), Some("ja"));
    }

    #[test]
    fn ensure_within_store_root_rejects_outside_and_symlink_escape() {
        let project = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let store_root = project.path().join(".fastforge/stores/appstore");
        std::fs::create_dir_all(&store_root).unwrap();

        // Direct outside path is rejected
        assert!(ensure_within_store_root(&store_root, &outside.path().join("evil.yaml")).is_err());

        // Inside non-existent child is allowed
        let valid_child = store_root.join("com.demo.app/info/en-US.yaml");
        assert!(ensure_within_store_root(&store_root, &valid_child).is_ok());

        // Symlink inside store_root pointing outside must be rejected
        let link_path = store_root.join("escaped_app");
        #[cfg(unix)]
        let symlink_res = std::os::unix::fs::symlink(outside.path(), &link_path);
        #[cfg(windows)]
        let symlink_res = std::os::windows::fs::symlink_dir(outside.path(), &link_path);

        if symlink_res.is_ok() {
            let escaped_target = link_path.join("info/en-US.yaml");
            assert!(
                ensure_within_store_root(&store_root, &escaped_target).is_err(),
                "Symlink pointing outside store_root must be rejected"
            );
        }
    }

    #[test]
    fn translation_prompt_lists_exact_character_limits() {
        let mut fields = BTreeMap::new();
        fields.insert("title".to_string(), "Fastforge".to_string());
        fields.insert("shortDescription".to_string(), "Ship faster".to_string());
        let rules = field_rules_for_store(CatalogStore::GooglePlay);
        let prompt = build_translation_prompt(
            CatalogStore::GooglePlay,
            "en-US",
            &["zh-CN".to_string(), "ja-JP".to_string()],
            &fields,
            &rules,
        );
        assert!(prompt.contains("MAXIMUM 30 characters"));
        assert!(prompt.contains("MAXIMUM 80 characters"));
        assert!(prompt.contains("zh-CN, ja-JP"));
    }
}
