use std::path::{Path, PathBuf};

use laravel::axum::Json as JsonBody;
use laravel::prelude::*;
use sha2::{Digest, Sha256};

use crate::dto::{
    ExpiryStatus, PackagingConfigItem, PackagingConfigListResponse, ProjectConfigResponse,
    ProjectSigningResponse, SigningAssetExpiry, SigningCheckItem, SigningPlatformGroup,
    SigningStatus, UpdatePackagingConfigRequest, UpdateProjectConfigRequest,
};
use crate::error::{ApiError, ApiResult};
use crate::signing_expiry::{EXPIRY_WARNING_THRESHOLD_DAYS, scan_signing_assets};
use crate::state::AppState;

const CONFIG_REL_PATH: &str = ".fastforge/config.yaml";
const MAX_CONFIG_BYTES: usize = 256 * 1024;

struct PackagingSpec {
    platform: &'static str,
    format: &'static str,
    label: &'static str,
    default_rel_path: &'static str,
    template: &'static str,
}

const PACKAGING_SPECS: &[PackagingSpec] = &[
    PackagingSpec {
        platform: "linux",
        format: "deb",
        label: "Linux DEB (control)",
        default_rel_path: ".fastforge/packaging/linux/deb/control",
        template: "Package: ${APP_ID}\nVersion: ${APP_VERSION}\nArchitecture: amd64\nMaintainer: Maintainer <dev@example.com>\nDescription: ${APP_NAME}\n",
    },
    PackagingSpec {
        platform: "linux",
        format: "pacman",
        label: "Linux Pacman (PKGINFO)",
        default_rel_path: ".fastforge/packaging/linux/pacman/PKGINFO",
        template: "pkgname = ${APP_ID}\npkgver = ${APP_VERSION}\npkgdesc = ${APP_NAME}\narch = x86_64\n",
    },
    PackagingSpec {
        platform: "linux",
        format: "rpm",
        label: "Linux RPM (spec)",
        default_rel_path: ".fastforge/packaging/linux/rpm/app.spec",
        template: "Name: ${APP_ID}\nVersion: ${APP_VERSION}\nRelease: 1\nSummary: ${APP_NAME}\nLicense: MIT\n\n%description\n${APP_NAME}\n",
    },
    PackagingSpec {
        platform: "linux",
        format: "desktop",
        label: "Linux Desktop Entry (.desktop)",
        default_rel_path: ".fastforge/packaging/linux/shared/app.desktop",
        template: "[Desktop Entry]\nType=Application\nName=${APP_NAME}\nExec=${APP_BINARY}\nIcon=${APP_ID}\nCategories=Utility;\n",
    },
    PackagingSpec {
        platform: "macos",
        format: "dmg",
        label: "macOS DMG (make_config.yaml)",
        default_rel_path: ".fastforge/packaging/macos/dmg/make_config.yaml",
        template: "title: MyApp\ncontents:\n  - x: 448\n    y: 344\n    type: link\n    path: /Applications\n  - x: 192\n    y: 344\n    type: file\n    path: MyApp.app\n",
    },
    PackagingSpec {
        platform: "macos",
        format: "pkg",
        label: "macOS PKG (make_config.yaml)",
        default_rel_path: ".fastforge/packaging/macos/pkg/make_config.yaml",
        template: "install-path: /Applications\n# sign-identity: \"3rd Party Mac Developer Installer: Example (TEAMID)\"\n# app-store: false\n",
    },
    PackagingSpec {
        platform: "windows",
        format: "exe",
        label: "Windows EXE (Inno Setup .iss)",
        default_rel_path: ".fastforge/packaging/windows/exe/setup.iss",
        template: "[Setup]\nAppName=${APP_NAME}\nAppVersion=${APP_VERSION}\nDefaultDirName={autopf}\\${APP_NAME}\nOutputBaseFilename=${APP_ID}-setup\nCompression=lzma\nSolidCompression=yes\n",
    },
    PackagingSpec {
        platform: "windows",
        format: "msix",
        label: "Windows MSIX (AppxManifest.xml)",
        default_rel_path: ".fastforge/packaging/windows/msix/AppxManifest.xml",
        template: "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Package xmlns=\"http://schemas.microsoft.com/appx/manifest/foundation/windows10\">\n  <Identity Name=\"com.example.app\" Publisher=\"CN=Example\" Version=\"1.0.0.0\" />\n  <Properties>\n    <DisplayName>MyApp</DisplayName>\n    <PublisherDisplayName>Example</PublisherDisplayName>\n  </Properties>\n</Package>\n",
    },
];

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn checked_path(project_root: &Path, relative: &str) -> ApiResult<PathBuf> {
    let mut path = project_root.to_path_buf();
    for part in Path::new(relative).components() {
        match part {
            std::path::Component::Normal(seg) => path.push(seg),
            _ => {
                return Err(ApiError::bad_request(
                    "Invalid relative path inside project",
                ));
            }
        }
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(ApiError::bad_request(
                    "Configuration files cannot follow symbolic links",
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(ApiError::from(err)),
        }
    }
    Ok(path)
}

fn project_root_for(state: &AppState, project_id: &str) -> ApiResult<PathBuf> {
    let rec = state
        .db
        .get_project(project_id)?
        .ok_or_else(|| ApiError::not_found(format!("Project not found: {project_id}")))?;
    let root = PathBuf::from(&rec.path);
    if !root.is_dir() {
        return Err(ApiError::unprocessable(format!(
            "Project directory no longer exists: {}",
            rec.path
        )));
    }
    Ok(root)
}

fn validate_text_content(content: &str) -> ApiResult<()> {
    if content.len() > MAX_CONFIG_BYTES || content.contains('\0') {
        return Err(ApiError::bad_request(
            "File content must be at most 256 KiB and contain no NUL bytes",
        ));
    }
    Ok(())
}

fn atomic_write(path: &Path, content: &str, existed: bool) -> ApiResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| ApiError::internal("Target file has no parent directory"))?;
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".studio-tmp-{}", uuid::Uuid::new_v4()));
    let write_res = (|| -> std::io::Result<()> {
        std::fs::write(&tmp, content)?;
        if existed {
            std::fs::set_permissions(&tmp, std::fs::metadata(path)?.permissions())?;
        }
        std::fs::rename(&tmp, path)
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(ApiError::from(err));
    }
    Ok(())
}

fn check_expected_revision(
    current: Option<&str>,
    expected: Option<&str>,
    label: &str,
) -> ApiResult<()> {
    let Some(expected_rev) = expected else {
        return Ok(());
    };
    let matches = match current {
        Some(cur) => cur == expected_rev,
        None => expected_rev.is_empty(),
    };
    if !matches {
        return Err(ApiError::conflict(format!(
            "{label} changed on disk (revision mismatch). Reload before saving."
        )));
    }
    Ok(())
}

fn read_project_config(root: &Path) -> ApiResult<ProjectConfigResponse> {
    let path = checked_path(root, CONFIG_REL_PATH)?;
    match std::fs::metadata(&path) {
        Ok(meta) => {
            if meta.len() > MAX_CONFIG_BYTES as u64 {
                return Err(ApiError::bad_request("Config file exceeds 256 KiB"));
            }
            let bytes = std::fs::read(&path)?;
            let revision = Some(sha256_hex(&bytes));
            let content = String::from_utf8(bytes)
                .map_err(|e| ApiError::unprocessable(format!("Config file is not UTF-8: {e}")))?;
            let (valid, parse_error) = match serde_yaml::from_str::<serde_yaml::Value>(&content) {
                Ok(_) => (true, None),
                Err(err) => (false, Some(err.to_string())),
            };
            Ok(ProjectConfigResponse {
                exists: true,
                path: CONFIG_REL_PATH.to_string(),
                content,
                revision,
                valid,
                parse_error,
            })
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(ProjectConfigResponse {
            exists: false,
            path: CONFIG_REL_PATH.to_string(),
            content: String::new(),
            revision: None,
            valid: true,
            parse_error: None,
        }),
        Err(err) => Err(ApiError::from(err)),
    }
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/config",
    tag = "Settings",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    responses(
        (status = 200, description = "Project .fastforge/config.yaml contents and revision", body = ProjectConfigResponse),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_project_config(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
) -> ApiResult<Json<ProjectConfigResponse>> {
    let root = project_root_for(&state, &project_id)?;
    Ok(Json(read_project_config(&root)?))
}

#[utoipa::path(
    put,
    path = "/projects/{project_id}/config",
    tag = "Settings",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    request_body = UpdateProjectConfigRequest,
    responses(
        (status = 200, description = "Updated project configuration", body = ProjectConfigResponse),
        (status = 400, description = "Invalid content", body = crate::error::ErrorResponse),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 409, description = "Revision conflict", body = crate::error::ErrorResponse),
        (status = 422, description = "Invalid YAML syntax", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn put_project_config(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
    JsonBody(req): JsonBody<UpdateProjectConfigRequest>,
) -> ApiResult<Json<ProjectConfigResponse>> {
    validate_text_content(&req.content)?;
    if let Err(err) = serde_yaml::from_str::<serde_yaml::Value>(&req.content) {
        return Err(ApiError::unprocessable(format!(
            "Invalid YAML syntax in config.yaml: {err}"
        )));
    }

    let root = project_root_for(&state, &project_id)?;
    let current = read_project_config(&root)?;
    check_expected_revision(
        current.revision.as_deref(),
        req.expected_revision.as_deref(),
        CONFIG_REL_PATH,
    )?;

    let path = checked_path(&root, CONFIG_REL_PATH)?;
    atomic_write(&path, &req.content, current.exists)?;
    Ok(Json(read_project_config(&root)?))
}

fn resolve_packaging_rel_path(root: &Path, spec: &PackagingSpec) -> ApiResult<String> {
    if spec.platform == "linux" && spec.format == "pacman" {
        for candidate in [
            ".fastforge/packaging/linux/pacman/PKGINFO",
            ".fastforge/packaging/linux/pacman/.PKGINFO",
        ] {
            if checked_path(root, candidate)?.is_file() {
                return Ok(candidate.to_string());
            }
        }
    } else if spec.platform == "linux" && spec.format == "desktop" {
        let shared_rel = ".fastforge/packaging/linux/shared";
        let shared_dir = checked_path(root, shared_rel)?;
        if let Ok(entries) = std::fs::read_dir(&shared_dir) {
            let mut desktop_files: Vec<String> = entries
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if name.ends_with(".desktop") && e.path().is_file() {
                        Some(format!("{shared_rel}/{name}"))
                    } else {
                        None
                    }
                })
                .collect();
            desktop_files.sort();
            if let Some(first) = desktop_files.into_iter().next() {
                return Ok(first);
            }
        }
    }
    Ok(spec.default_rel_path.to_string())
}

fn read_packaging_item(root: &Path, spec: &PackagingSpec) -> ApiResult<PackagingConfigItem> {
    let rel_path = resolve_packaging_rel_path(root, spec)?;
    let path = checked_path(root, &rel_path)?;
    match std::fs::metadata(&path) {
        Ok(meta) => {
            if meta.len() > MAX_CONFIG_BYTES as u64 {
                return Err(ApiError::bad_request("Packaging file exceeds 256 KiB"));
            }
            let bytes = std::fs::read(&path)?;
            let revision = Some(sha256_hex(&bytes));
            let content = String::from_utf8(bytes).map_err(|e| {
                ApiError::unprocessable(format!("Packaging file is not UTF-8: {e}"))
            })?;
            Ok(PackagingConfigItem {
                platform: spec.platform.to_string(),
                format: spec.format.to_string(),
                label: spec.label.to_string(),
                rel_path,
                exists: true,
                content,
                template: spec.template.to_string(),
                revision,
            })
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(PackagingConfigItem {
            platform: spec.platform.to_string(),
            format: spec.format.to_string(),
            label: spec.label.to_string(),
            rel_path,
            exists: false,
            content: String::new(),
            template: spec.template.to_string(),
            revision: None,
        }),
        Err(err) => Err(ApiError::from(err)),
    }
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/packaging",
    tag = "Settings",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    responses(
        (status = 200, description = "List of supported native packaging configuration files", body = PackagingConfigListResponse),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn list_packaging_configs(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
) -> ApiResult<Json<PackagingConfigListResponse>> {
    let root = project_root_for(&state, &project_id)?;
    let mut items = Vec::with_capacity(PACKAGING_SPECS.len());
    for spec in PACKAGING_SPECS {
        items.push(read_packaging_item(&root, spec)?);
    }
    Ok(Json(PackagingConfigListResponse { items }))
}

#[utoipa::path(
    put,
    path = "/projects/{project_id}/packaging/{platform}/{format}",
    tag = "Settings",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("platform" = String, Path, description = "Target platform (linux, macos, windows)"),
        ("format" = String, Path, description = "Packaging format (deb, pacman, rpm, desktop, dmg, pkg, exe, msix)")
    ),
    request_body = UpdatePackagingConfigRequest,
    responses(
        (status = 200, description = "Updated packaging configuration file", body = PackagingConfigItem),
        (status = 400, description = "Invalid content", body = crate::error::ErrorResponse),
        (status = 404, description = "Project or packaging target not found", body = crate::error::ErrorResponse),
        (status = 409, description = "Revision conflict", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn put_packaging_config(
    state: Inject<AppState>,
    Params((project_id, platform, format)): Params<(String, String, String)>,
    JsonBody(req): JsonBody<UpdatePackagingConfigRequest>,
) -> ApiResult<Json<PackagingConfigItem>> {
    validate_text_content(&req.content)?;
    let spec = PACKAGING_SPECS
        .iter()
        .find(|s| s.platform == platform && s.format == format)
        .ok_or_else(|| {
            ApiError::not_found(format!("Unsupported packaging target: {platform}/{format}"))
        })?;

    let root = project_root_for(&state, &project_id)?;
    let current = read_packaging_item(&root, spec)?;
    check_expected_revision(
        current.revision.as_deref(),
        req.expected_revision.as_deref(),
        &current.rel_path,
    )?;

    let path = checked_path(&root, &current.rel_path)?;
    atomic_write(&path, &req.content, current.exists)?;
    Ok(Json(read_packaging_item(&root, spec)?))
}

fn env_is_set(name: &str) -> bool {
    std::env::var(name)
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
}

fn check_env_group(
    id: &str,
    name: &str,
    vars: &[&str],
    hint: &str,
    also_in_config: bool,
) -> SigningCheckItem {
    let present: Vec<&str> = vars.iter().copied().filter(|v| env_is_set(v)).collect();
    if present.len() == vars.len() {
        SigningCheckItem {
            id: id.to_string(),
            name: name.to_string(),
            status: SigningStatus::Configured,
            source: Some(format!("env:{}", present.join(", "))),
            hint: None,
        }
    } else if also_in_config {
        SigningCheckItem {
            id: id.to_string(),
            name: name.to_string(),
            status: SigningStatus::Configured,
            source: Some(CONFIG_REL_PATH.to_string()),
            hint: None,
        }
    } else if !present.is_empty() {
        SigningCheckItem {
            id: id.to_string(),
            name: name.to_string(),
            status: SigningStatus::Warning,
            source: Some(format!("env:{}", present.join(", "))),
            hint: Some(format!("Partially configured. {hint}")),
        }
    } else {
        SigningCheckItem {
            id: id.to_string(),
            name: name.to_string(),
            status: SigningStatus::Missing,
            source: None,
            hint: Some(hint.to_string()),
        }
    }
}

fn config_has_store(config_yaml: Option<&serde_yaml::Value>, store_key: &str) -> bool {
    let Some(val) = config_yaml else {
        return false;
    };
    val.get("stores")
        .and_then(|s| s.get(store_key))
        .is_some_and(|v| !v.is_null())
}

fn check_macos_keychain_identities() -> SigningCheckItem {
    #[cfg(target_os = "macos")]
    {
        match std::process::Command::new("security")
            .args(["find-identity", "-v", "-p", "codesigning"])
            .output()
        {
            Ok(out) if out.status.success() => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let count = stdout
                    .lines()
                    .filter(|line| line.trim_start().starts_with(|c: char| c.is_ascii_digit()))
                    .count();
                if count > 0 {
                    SigningCheckItem {
                        id: "apple-keychain-identities".to_string(),
                        name: "macOS Keychain Code Signing Identities".to_string(),
                        status: SigningStatus::Configured,
                        source: Some("keychain".to_string()),
                        hint: Some(format!("{count} valid signing identities available")),
                    }
                } else {
                    SigningCheckItem {
                        id: "apple-keychain-identities".to_string(),
                        name: "macOS Keychain Code Signing Identities".to_string(),
                        status: SigningStatus::Missing,
                        source: Some("keychain".to_string()),
                        hint: Some(
                            "Install a Developer ID or Apple Distribution certificate in Keychain"
                                .to_string(),
                        ),
                    }
                }
            }
            _ => SigningCheckItem {
                id: "apple-keychain-identities".to_string(),
                name: "macOS Keychain Code Signing Identities".to_string(),
                status: SigningStatus::Warning,
                source: Some("keychain".to_string()),
                hint: Some(
                    "Unable to query macOS Keychain via `security find-identity`".to_string(),
                ),
            },
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        SigningCheckItem {
            id: "apple-keychain-identities".to_string(),
            name: "macOS Keychain Code Signing Identities".to_string(),
            status: SigningStatus::Warning,
            source: None,
            hint: Some("Apple Keychain signing is only available on macOS hosts".to_string()),
        }
    }
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/signing",
    tag = "Settings",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    responses(
        (status = 200, description = "Redacted signing and store secret readiness status", body = ProjectSigningResponse),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_project_signing(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
) -> ApiResult<Json<ProjectSigningResponse>> {
    collect_project_signing(&state, project_id).await
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/signing/status",
    tag = "Settings",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    responses(
        (status = 200, description = "Redacted signing readiness and local certificate/profile/keystore expiry status", body = ProjectSigningResponse),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_project_signing_status(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
) -> ApiResult<Json<ProjectSigningResponse>> {
    collect_project_signing(&state, project_id).await
}

fn platform_expiry_check_item(
    platform: &str,
    id: &str,
    name: &str,
    assets: &[SigningAssetExpiry],
) -> Option<SigningCheckItem> {
    let scoped: Vec<&SigningAssetExpiry> =
        assets.iter().filter(|a| a.platform == platform).collect();
    if scoped.is_empty() {
        return None;
    }
    let expired = scoped
        .iter()
        .filter(|a| a.status == ExpiryStatus::Expired)
        .count();
    let soon = scoped
        .iter()
        .filter(|a| a.status == ExpiryStatus::ExpiringSoon)
        .count();

    if expired > 0 || soon > 0 {
        Some(SigningCheckItem {
            id: id.to_string(),
            name: name.to_string(),
            status: SigningStatus::Warning,
            source: Some(format!("{} asset(s) scanned", scoped.len())),
            hint: Some(format!(
                "{expired} expired, {soon} expiring within {EXPIRY_WARNING_THRESHOLD_DAYS} days"
            )),
        })
    } else {
        Some(SigningCheckItem {
            id: id.to_string(),
            name: name.to_string(),
            status: SigningStatus::Configured,
            source: Some(format!("{} asset(s) scanned", scoped.len())),
            hint: Some(format!(
                "All scanned assets have more than {EXPIRY_WARNING_THRESHOLD_DAYS} days remaining"
            )),
        })
    }
}

async fn collect_project_signing(
    state: &AppState,
    project_id: String,
) -> ApiResult<Json<ProjectSigningResponse>> {
    let root = project_root_for(state, &project_id)?;

    let (groups, assets, expiry_summary) = tokio::task::spawn_blocking(move || {
        let config_yaml = std::fs::read_to_string(root.join(CONFIG_REL_PATH))
            .ok()
            .and_then(|raw| serde_yaml::from_str::<serde_yaml::Value>(&raw).ok());

        let (assets, expiry_summary) = scan_signing_assets(&root);

        let mut apple_items = vec![
            check_macos_keychain_identities(),
            check_env_group(
                "apple-notarization-api-key",
                "App Store Connect API Key",
                &[
                    "APP_STORE_CONNECT_API_KEY_ID",
                    "APP_STORE_CONNECT_ISSUER_ID",
                    "APP_STORE_CONNECT_API_KEY_PATH",
                ],
                "Set APP_STORE_CONNECT_API_KEY_ID, APP_STORE_CONNECT_ISSUER_ID, and APP_STORE_CONNECT_API_KEY_PATH",
                config_has_store(config_yaml.as_ref(), "appstore"),
            ),
            check_env_group(
                "apple-notarization-apple-id",
                "Apple ID Notarization Credentials",
                &["APPLE_ID", "APPLE_TEAM_ID", "APPLE_APP_SPECIFIC_PASSWORD"],
                "Set APPLE_ID, APPLE_TEAM_ID, and APPLE_APP_SPECIFIC_PASSWORD for notarytool",
                false,
            ),
        ];
        if let Some(expiry_item) = platform_expiry_check_item(
            "apple",
            "apple-asset-expiry",
            "Apple Certificates & Provisioning Profiles Expiry",
            &assets,
        ) {
            apple_items.push(expiry_item);
        }
        let apple_group = SigningPlatformGroup {
            platform: "apple".to_string(),
            label: "Apple (macOS / iOS)".to_string(),
            items: apple_items,
        };

        let key_props_exists = root.join("android").join("key.properties").is_file();
        let android_keystore_env =
            env_is_set("ANDROID_KEYSTORE_PATH") || env_is_set("ANDROID_KEYSTORE_BASE64");
        let android_keystore_item = if android_keystore_env {
            SigningCheckItem {
                id: "android-keystore".to_string(),
                name: "Android Signing Keystore".to_string(),
                status: SigningStatus::Configured,
                source: Some(if env_is_set("ANDROID_KEYSTORE_PATH") {
                    "env:ANDROID_KEYSTORE_PATH".to_string()
                } else {
                    "env:ANDROID_KEYSTORE_BASE64".to_string()
                }),
                hint: None,
            }
        } else if key_props_exists {
            SigningCheckItem {
                id: "android-keystore".to_string(),
                name: "Android Signing Keystore".to_string(),
                status: SigningStatus::Configured,
                source: Some("android/key.properties".to_string()),
                hint: None,
            }
        } else {
            SigningCheckItem {
                id: "android-keystore".to_string(),
                name: "Android Signing Keystore".to_string(),
                status: SigningStatus::Missing,
                source: None,
                hint: Some(
                    "Configure android/key.properties or set ANDROID_KEYSTORE_PATH / ANDROID_KEYSTORE_BASE64"
                        .to_string(),
                ),
            }
        };

        let mut android_items = vec![
            android_keystore_item,
            check_env_group(
                "android-key-credentials",
                "Android Key Alias & Passwords",
                &[
                    "ANDROID_KEYSTORE_PASSWORD",
                    "ANDROID_KEY_ALIAS",
                    "ANDROID_KEY_PASSWORD",
                ],
                "Set ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS, and ANDROID_KEY_PASSWORD",
                key_props_exists,
            ),
        ];
        if let Some(expiry_item) = platform_expiry_check_item(
            "android",
            "android-keystore-expiry",
            "Android Keystore Certificate Expiry",
            &assets,
        ) {
            android_items.push(expiry_item);
        }
        let android_group = SigningPlatformGroup {
            platform: "android".to_string(),
            label: "Android".to_string(),
            items: android_items,
        };

        let windows_cert_env = env_is_set("WINDOWS_CERT_PATH")
            || env_is_set("WINDOWS_CERT_BASE64")
            || env_is_set("WINDOWS_CERT_THUMBPRINT");
        let windows_group = SigningPlatformGroup {
            platform: "windows".to_string(),
            label: "Windows".to_string(),
            items: vec![
                if windows_cert_env {
                    let src = if env_is_set("WINDOWS_CERT_PATH") {
                        "env:WINDOWS_CERT_PATH"
                    } else if env_is_set("WINDOWS_CERT_BASE64") {
                        "env:WINDOWS_CERT_BASE64"
                    } else {
                        "env:WINDOWS_CERT_THUMBPRINT"
                    };
                    SigningCheckItem {
                        id: "windows-certificate".to_string(),
                        name: "Windows Code Signing Certificate".to_string(),
                        status: SigningStatus::Configured,
                        source: Some(src.to_string()),
                        hint: None,
                    }
                } else {
                    SigningCheckItem {
                        id: "windows-certificate".to_string(),
                        name: "Windows Code Signing Certificate".to_string(),
                        status: SigningStatus::Missing,
                        source: None,
                        hint: Some(
                            "Set WINDOWS_CERT_PATH, WINDOWS_CERT_BASE64, or WINDOWS_CERT_THUMBPRINT"
                                .to_string(),
                        ),
                    }
                },
                check_env_group(
                    "windows-cert-password",
                    "Windows Certificate Password",
                    &["WINDOWS_CERT_PASSWORD"],
                    "Set WINDOWS_CERT_PASSWORD when signing with a PFX certificate",
                    false,
                ),
            ],
        };

        let stores_group = SigningPlatformGroup {
            platform: "stores".to_string(),
            label: "Stores & Publishers".to_string(),
            items: vec![
                check_env_group(
                    "store-github",
                    "GitHub Releases Token",
                    &["GITHUB_TOKEN"],
                    "Set GITHUB_TOKEN to publish releases to GitHub",
                    false,
                ),
                check_env_group(
                    "store-googleplay",
                    "Google Play Service Account",
                    &["GOOGLE_PLAY_CREDENTIALS_FILE"],
                    "Set GOOGLE_PLAY_CREDENTIALS_FILE or configure stores.googleplay in .fastforge/config.yaml",
                    config_has_store(config_yaml.as_ref(), "googleplay")
                        || config_has_store(config_yaml.as_ref(), "playstore"),
                ),
                check_env_group(
                    "store-appgallery",
                    "Huawei AppGallery Connect",
                    &["APPGALLERY_CLIENT_ID", "APPGALLERY_CLIENT_SECRET"],
                    "Set APPGALLERY_CLIENT_ID and APPGALLERY_CLIENT_SECRET or configure stores.appgallery in .fastforge/config.yaml",
                    config_has_store(config_yaml.as_ref(), "appgallery"),
                ),
            ],
        };

        (
            vec![apple_group, android_group, windows_group, stores_group],
            assets,
            expiry_summary,
        )
    })
    .await
    .map_err(|e| ApiError::internal(format!("Signing check task failed: {e}")))?;

    Ok(Json(ProjectSigningResponse {
        project_id,
        groups,
        assets,
        expiry_summary,
    }))
}
