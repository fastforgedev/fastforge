use std::path::{Path, PathBuf};

use chrono::Utc;
use laravel::prelude::*;
use serde::Deserialize;

use crate::dto::{
    StoreAppListResponse, StoreAppSummary, StoreAuthField, StoreAuthFieldStatus,
    StoreCredentialStatus, StoreDetail, StoreListResponse, StoreSummary, StoreVerificationResponse,
    StoreVerificationStatus,
};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

const CONFIG_REL_PATH: &str = ".fastforge/config.yaml";

#[derive(Debug, Default, Deserialize)]
struct RawConfig {
    #[serde(default)]
    stores: RawStoresConfig,
}

#[derive(Debug, Default, Deserialize)]
struct RawStoresConfig {
    #[serde(default)]
    appstore: Option<RawAppStoreConfig>,
    #[serde(default)]
    googleplay: Option<RawGooglePlayConfig>,
    #[serde(default)]
    appgallery: Option<RawAppGalleryConfig>,
}

#[derive(Debug, Default, Deserialize)]
struct RawAppStoreConfig {
    #[serde(default)]
    auth: RawAppStoreAuth,
    #[serde(default)]
    apps: Vec<RawAppStoreApp>,
}

#[derive(Debug, Default, Deserialize)]
struct RawAppStoreAuth {
    #[serde(default)]
    key_id: Option<String>,
    #[serde(default)]
    issuer_id: Option<String>,
    #[serde(default)]
    key_path: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawAppStoreApp {
    #[serde(default)]
    bundle_id: Option<String>,
    #[serde(default)]
    app_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    platform: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawGooglePlayConfig {
    #[serde(default)]
    auth: RawGooglePlayAuth,
    #[serde(default)]
    apps: Vec<RawGooglePlayApp>,
}

#[derive(Debug, Default, Deserialize)]
struct RawGooglePlayAuth {
    #[serde(default)]
    service_account_key: Option<String>,
    #[serde(default)]
    service_account_json: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawGooglePlayApp {
    #[serde(default)]
    package_name: Option<String>,
    #[serde(default)]
    track: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawAppGalleryConfig {
    #[serde(default)]
    auth: RawAppGalleryAuth,
    #[serde(default)]
    apps: Vec<RawAppGalleryApp>,
}

#[derive(Debug, Default, Deserialize)]
struct RawAppGalleryAuth {
    #[serde(default)]
    service_account_key: Option<String>,
    #[serde(default)]
    service_account_json: Option<String>,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    client_secret: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawAppGalleryApp {
    #[serde(default)]
    app_id: Option<String>,
    #[serde(default)]
    package_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

enum ResolvedField {
    /// Field is configured; carries redacted source description and internal value (never returned to client).
    Present { source: String, value: String },
    /// Field references `${ENV_VAR}` which is currently unset.
    UnsetEnvRef { var_name: String },
    /// Field is not set in config or environment.
    Missing,
}

fn resolve_field(raw: Option<&str>, env_fallbacks: &[&str]) -> ResolvedField {
    if let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(var_name) = val
            .strip_prefix("${")
            .and_then(|s| s.strip_suffix('}'))
            .filter(|s| !s.is_empty())
        {
            return match std::env::var(var_name) {
                Ok(v) if !v.trim().is_empty() => ResolvedField::Present {
                    source: format!("env:{var_name}"),
                    value: v,
                },
                _ => ResolvedField::UnsetEnvRef {
                    var_name: var_name.to_string(),
                },
            };
        }
        return ResolvedField::Present {
            source: CONFIG_REL_PATH.to_string(),
            value: val.to_string(),
        };
    }

    for &env_key in env_fallbacks {
        if let Ok(v) = std::env::var(env_key)
            && !v.trim().is_empty()
        {
            return ResolvedField::Present {
                source: format!("env:{env_key}"),
                value: v,
            };
        }
    }

    ResolvedField::Missing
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

enum ConfigLoadState {
    Missing,
    Loaded(Box<RawConfig>),
    Invalid(String),
}

fn load_stores_config(root: &Path) -> ConfigLoadState {
    let path = root.join(CONFIG_REL_PATH);
    if !path.is_file() {
        return ConfigLoadState::Missing;
    }
    match std::fs::read_to_string(&path) {
        Ok(raw) => match serde_yaml::from_str::<RawConfig>(&raw) {
            Ok(cfg) => ConfigLoadState::Loaded(Box::new(cfg)),
            Err(err) => ConfigLoadState::Invalid(format!("Invalid .fastforge/config.yaml: {err}")),
        },
        Err(err) => {
            ConfigLoadState::Invalid(format!("Failed to read .fastforge/config.yaml: {err}"))
        }
    }
}

fn field_to_auth_entry(
    key: &str,
    label: &str,
    resolved: &ResolvedField,
    missing_hint: &str,
) -> (StoreAuthField, Option<String>) {
    match resolved {
        ResolvedField::Present { source, .. } => (
            StoreAuthField {
                key: key.to_string(),
                label: label.to_string(),
                status: StoreAuthFieldStatus::Configured,
                source: Some(source.clone()),
                hint: None,
            },
            None,
        ),
        ResolvedField::UnsetEnvRef { var_name } => (
            StoreAuthField {
                key: key.to_string(),
                label: label.to_string(),
                status: StoreAuthFieldStatus::Missing,
                source: Some(format!("env:{var_name}")),
                hint: Some(format!(
                    "Environment variable `{var_name}` referenced in {CONFIG_REL_PATH} is not set"
                )),
            },
            Some(key.to_string()),
        ),
        ResolvedField::Missing => (
            StoreAuthField {
                key: key.to_string(),
                label: label.to_string(),
                status: StoreAuthFieldStatus::Missing,
                source: None,
                hint: Some(missing_hint.to_string()),
            },
            Some(key.to_string()),
        ),
    }
}

fn resolve_file_path(root: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() { p } else { root.join(p) }
}

fn build_appstore_detail(root: &Path, config_state: &ConfigLoadState) -> StoreDetail {
    let id = "appstore".to_string();
    let name = "App Store Connect".to_string();

    if let ConfigLoadState::Invalid(err) = config_state {
        return invalid_store_detail(id, name, err);
    }

    let cfg = match config_state {
        ConfigLoadState::Loaded(c) => c.stores.appstore.as_ref(),
        _ => None,
    };
    let configured = cfg.is_some();

    let key_id = resolve_field(
        cfg.and_then(|c| c.auth.key_id.as_deref()),
        &[
            "APP_STORE_CONNECT_KEY_ID",
            "APP_STORE_CONNECT_API_KEY_ID",
            "APPSTORE_APIKEY",
        ],
    );
    let issuer_id = resolve_field(
        cfg.and_then(|c| c.auth.issuer_id.as_deref()),
        &["APP_STORE_CONNECT_ISSUER_ID", "APPSTORE_APIISSUER"],
    );
    let key_path = resolve_field(
        cfg.and_then(|c| c.auth.key_path.as_deref()),
        &[
            "APP_STORE_CONNECT_KEY_PATH",
            "APP_STORE_CONNECT_API_KEY_PATH",
        ],
    );
    let username = resolve_field(
        cfg.and_then(|c| c.auth.username.as_deref()),
        &["APPSTORE_USERNAME"],
    );
    let password = resolve_field(
        cfg.and_then(|c| c.auth.password.as_deref()),
        &["APPSTORE_PASSWORD"],
    );

    let use_user_pass = matches!(key_id, ResolvedField::Missing)
        && matches!(issuer_id, ResolvedField::Missing)
        && matches!(key_path, ResolvedField::Missing)
        && (!matches!(username, ResolvedField::Missing)
            || !matches!(password, ResolvedField::Missing));

    let mut auth_fields = Vec::new();
    let mut missing_fields = Vec::new();
    let mut has_invalid = false;
    let auth_type;

    if use_user_pass {
        auth_type = "username_password".to_string();
        let (f_user, m_user) = field_to_auth_entry(
            "username",
            "Apple ID Username",
            &username,
            "Set stores.appstore.auth.username or APPSTORE_USERNAME",
        );
        let (f_pass, m_pass) = field_to_auth_entry(
            "password",
            "App-Specific Password",
            &password,
            "Set stores.appstore.auth.password or APPSTORE_PASSWORD",
        );
        auth_fields.push(f_user);
        auth_fields.push(f_pass);
        if let Some(m) = m_user {
            missing_fields.push(m);
        }
        if let Some(m) = m_pass {
            missing_fields.push(m);
        }
    } else {
        auth_type = "api_key".to_string();
        let (f_key, m_key) = field_to_auth_entry(
            "key_id",
            "API Key ID",
            &key_id,
            "Set stores.appstore.auth.key_id or APP_STORE_CONNECT_KEY_ID",
        );
        let (f_issuer, m_issuer) = field_to_auth_entry(
            "issuer_id",
            "Issuer ID",
            &issuer_id,
            "Set stores.appstore.auth.issuer_id or APP_STORE_CONNECT_ISSUER_ID",
        );
        let (mut f_path, m_path) = field_to_auth_entry(
            "key_path",
            "Private Key (.p8)",
            &key_path,
            "Set stores.appstore.auth.key_path or APP_STORE_CONNECT_KEY_PATH",
        );
        if let ResolvedField::Present { value, .. } = &key_path {
            let p = resolve_file_path(root, value);
            if !p.is_file() {
                f_path.status = StoreAuthFieldStatus::Invalid;
                f_path.hint =
                    Some("Configured .p8 private key file does not exist on disk".to_string());
                has_invalid = true;
            }
        }
        auth_fields.push(f_key);
        auth_fields.push(f_issuer);
        auth_fields.push(f_path);
        if let Some(m) = m_key {
            missing_fields.push(m);
        }
        if let Some(m) = m_issuer {
            missing_fields.push(m);
        }
        if let Some(m) = m_path {
            missing_fields.push(m);
        }
    }

    let apps: Vec<StoreAppSummary> = cfg
        .map(|c| {
            c.apps
                .iter()
                .enumerate()
                .map(|(idx, app)| {
                    let identifier = app
                        .bundle_id
                        .clone()
                        .or_else(|| app.app_id.clone())
                        .unwrap_or_else(|| format!("app-{}", idx + 1));
                    let app_name = app.name.clone().unwrap_or_else(|| identifier.clone());
                    let platform = app
                        .platform
                        .as_deref()
                        .map(|p| p.to_ascii_lowercase().replace('_', ""))
                        .unwrap_or_else(|| "ios".to_string());
                    StoreAppSummary {
                        id: app.app_id.clone().unwrap_or_else(|| identifier.clone()),
                        name: app_name,
                        identifier,
                        platform,
                        status: "configured".to_string(),
                        latest_version: None,
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let credential_status = if has_invalid {
        StoreCredentialStatus::Invalid
    } else if missing_fields.is_empty() {
        StoreCredentialStatus::Ready
    } else {
        StoreCredentialStatus::Missing
    };

    let hint = match credential_status {
        StoreCredentialStatus::Ready => None,
        StoreCredentialStatus::Invalid => {
            Some("Verify the .p8 private key file path for App Store Connect".to_string())
        }
        StoreCredentialStatus::Missing => {
            Some("Configure stores.appstore.auth in .fastforge/config.yaml or set App Store Connect env vars".to_string())
        }
    };

    StoreDetail {
        id,
        name,
        configured,
        credential_status,
        missing_fields,
        app_count: apps.len(),
        hint,
        auth_type,
        auth_fields,
        apps,
    }
}

fn build_googleplay_detail(root: &Path, config_state: &ConfigLoadState) -> StoreDetail {
    let id = "googleplay".to_string();
    let name = "Google Play Console".to_string();

    if let ConfigLoadState::Invalid(err) = config_state {
        return invalid_store_detail(id, name, err);
    }

    let cfg = match config_state {
        ConfigLoadState::Loaded(c) => c.stores.googleplay.as_ref(),
        _ => None,
    };
    let configured = cfg.is_some();

    let sa_key = resolve_field(
        cfg.and_then(|c| c.auth.service_account_key.as_deref()),
        &[
            "GOOGLE_PLAY_SERVICE_ACCOUNT_KEY",
            "GOOGLE_PLAY_CREDENTIALS_FILE",
            "GOOGLE_APPLICATION_CREDENTIALS",
        ],
    );
    let sa_json = resolve_field(
        cfg.and_then(|c| c.auth.service_account_json.as_deref()),
        &["GOOGLE_PLAY_SERVICE_ACCOUNT_JSON"],
    );

    let mut auth_fields = Vec::new();
    let mut missing_fields = Vec::new();
    let mut has_invalid = false;

    let has_json = matches!(sa_json, ResolvedField::Present { .. });
    let has_key = matches!(sa_key, ResolvedField::Present { .. });

    if has_json && !has_key {
        let (mut f_json, _) = field_to_auth_entry(
            "service_account_json",
            "Service Account JSON",
            &sa_json,
            "Set stores.googleplay.auth.service_account_json or GOOGLE_PLAY_SERVICE_ACCOUNT_JSON",
        );
        if let ResolvedField::Present { value, .. } = &sa_json
            && !is_valid_service_account_json(value)
        {
            f_json.status = StoreAuthFieldStatus::Invalid;
            f_json.hint = Some(
                "Service Account JSON is malformed or missing client_email/private_key".to_string(),
            );
            has_invalid = true;
        }
        auth_fields.push(f_json);
    } else {
        let (mut f_key, m_key) = field_to_auth_entry(
            "service_account_key",
            "Service Account Key File",
            &sa_key,
            "Set stores.googleplay.auth.service_account_key or GOOGLE_PLAY_SERVICE_ACCOUNT_KEY",
        );
        if let ResolvedField::Present { value, .. } = &sa_key {
            let p = resolve_file_path(root, value);
            if !p.is_file() {
                f_key.status = StoreAuthFieldStatus::Invalid;
                f_key.hint =
                    Some("Configured service account JSON file does not exist on disk".to_string());
                has_invalid = true;
            }
        }
        auth_fields.push(f_key);
        if let Some(m) = m_key {
            missing_fields.push(m);
        }
    }

    let apps: Vec<StoreAppSummary> = cfg
        .map(|c| {
            c.apps
                .iter()
                .enumerate()
                .map(|(idx, app)| {
                    let identifier = app
                        .package_name
                        .clone()
                        .unwrap_or_else(|| format!("app-{}", idx + 1));
                    let app_name = app.name.clone().unwrap_or_else(|| identifier.clone());
                    let status = app
                        .track
                        .as_deref()
                        .map(|t| format!("track:{t}"))
                        .unwrap_or_else(|| "configured".to_string());
                    StoreAppSummary {
                        id: identifier.clone(),
                        name: app_name,
                        identifier,
                        platform: "android".to_string(),
                        status,
                        latest_version: None,
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let credential_status = if has_invalid {
        StoreCredentialStatus::Invalid
    } else if missing_fields.is_empty() {
        StoreCredentialStatus::Ready
    } else {
        StoreCredentialStatus::Missing
    };

    let hint = match credential_status {
        StoreCredentialStatus::Ready => None,
        StoreCredentialStatus::Invalid => {
            Some("Check Google Play service account JSON file path and contents".to_string())
        }
        StoreCredentialStatus::Missing => {
            Some("Configure stores.googleplay.auth in .fastforge/config.yaml or set GOOGLE_PLAY_SERVICE_ACCOUNT_KEY".to_string())
        }
    };

    StoreDetail {
        id,
        name,
        configured,
        credential_status,
        missing_fields,
        app_count: apps.len(),
        hint,
        auth_type: "service_account".to_string(),
        auth_fields,
        apps,
    }
}

fn build_appgallery_detail(root: &Path, config_state: &ConfigLoadState) -> StoreDetail {
    let id = "appgallery".to_string();
    let name = "Huawei AppGallery Connect".to_string();

    if let ConfigLoadState::Invalid(err) = config_state {
        return invalid_store_detail(id, name, err);
    }

    let cfg = match config_state {
        ConfigLoadState::Loaded(c) => c.stores.appgallery.as_ref(),
        _ => None,
    };
    let configured = cfg.is_some();

    let sa_key = resolve_field(
        cfg.and_then(|c| c.auth.service_account_key.as_deref()),
        &["APP_GALLERY_SERVICE_ACCOUNT_KEY"],
    );
    let sa_json = resolve_field(
        cfg.and_then(|c| c.auth.service_account_json.as_deref()),
        &["APP_GALLERY_SERVICE_ACCOUNT_JSON"],
    );
    let client_id = resolve_field(
        cfg.and_then(|c| c.auth.client_id.as_deref()),
        &["APP_GALLERY_CLIENT_ID", "APPGALLERY_CLIENT_ID"],
    );
    let client_secret = resolve_field(
        cfg.and_then(|c| c.auth.client_secret.as_deref()),
        &["APP_GALLERY_CLIENT_SECRET", "APPGALLERY_CLIENT_SECRET"],
    );

    let use_service_account =
        !matches!(sa_key, ResolvedField::Missing) || !matches!(sa_json, ResolvedField::Missing);

    let mut auth_fields = Vec::new();
    let mut missing_fields = Vec::new();
    let mut has_invalid = false;
    let auth_type;

    if use_service_account {
        auth_type = "service_account".to_string();
        if matches!(sa_json, ResolvedField::Present { .. })
            && !matches!(sa_key, ResolvedField::Present { .. })
        {
            let (f_json, _) = field_to_auth_entry(
                "service_account_json",
                "Service Account JSON",
                &sa_json,
                "Set stores.appgallery.auth.service_account_json or APP_GALLERY_SERVICE_ACCOUNT_JSON",
            );
            auth_fields.push(f_json);
        } else {
            let (mut f_key, m_key) = field_to_auth_entry(
                "service_account_key",
                "Service Account Key File",
                &sa_key,
                "Set stores.appgallery.auth.service_account_key or APP_GALLERY_SERVICE_ACCOUNT_KEY",
            );
            if let ResolvedField::Present { value, .. } = &sa_key {
                let p = resolve_file_path(root, value);
                if !p.is_file() {
                    f_key.status = StoreAuthFieldStatus::Invalid;
                    f_key.hint =
                        Some("Configured AppGallery key file does not exist on disk".to_string());
                    has_invalid = true;
                }
            }
            auth_fields.push(f_key);
            if let Some(m) = m_key {
                missing_fields.push(m);
            }
        }
    } else {
        auth_type = "api_client".to_string();
        let (f_id, m_id) = field_to_auth_entry(
            "client_id",
            "Client ID",
            &client_id,
            "Set stores.appgallery.auth.client_id or APP_GALLERY_CLIENT_ID",
        );
        let (f_secret, m_secret) = field_to_auth_entry(
            "client_secret",
            "Client Secret",
            &client_secret,
            "Set stores.appgallery.auth.client_secret or APP_GALLERY_CLIENT_SECRET",
        );
        auth_fields.push(f_id);
        auth_fields.push(f_secret);
        if let Some(m) = m_id {
            missing_fields.push(m);
        }
        if let Some(m) = m_secret {
            missing_fields.push(m);
        }
    }

    let apps: Vec<StoreAppSummary> = cfg
        .map(|c| {
            c.apps
                .iter()
                .enumerate()
                .map(|(idx, app)| {
                    let identifier = app
                        .package_name
                        .clone()
                        .or_else(|| app.app_id.clone())
                        .unwrap_or_else(|| format!("app-{}", idx + 1));
                    let app_name = app.name.clone().unwrap_or_else(|| identifier.clone());
                    StoreAppSummary {
                        id: app.app_id.clone().unwrap_or_else(|| identifier.clone()),
                        name: app_name,
                        identifier,
                        platform: "android".to_string(),
                        status: "configured".to_string(),
                        latest_version: None,
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let credential_status = if has_invalid {
        StoreCredentialStatus::Invalid
    } else if missing_fields.is_empty() {
        StoreCredentialStatus::Ready
    } else {
        StoreCredentialStatus::Missing
    };

    let hint = match credential_status {
        StoreCredentialStatus::Ready => None,
        StoreCredentialStatus::Invalid => {
            Some("Check AppGallery Connect key file path and credentials".to_string())
        }
        StoreCredentialStatus::Missing => {
            Some("Configure stores.appgallery.auth in .fastforge/config.yaml or set APP_GALLERY_CLIENT_ID / APP_GALLERY_CLIENT_SECRET".to_string())
        }
    };

    StoreDetail {
        id,
        name,
        configured,
        credential_status,
        missing_fields,
        app_count: apps.len(),
        hint,
        auth_type,
        auth_fields,
        apps,
    }
}

fn invalid_store_detail(id: String, name: String, err: &str) -> StoreDetail {
    StoreDetail {
        id,
        name,
        configured: false,
        credential_status: StoreCredentialStatus::Invalid,
        missing_fields: Vec::new(),
        app_count: 0,
        hint: Some(err.to_string()),
        auth_type: "unknown".to_string(),
        auth_fields: Vec::new(),
        apps: Vec::new(),
    }
}

fn detail_to_summary(d: &StoreDetail) -> StoreSummary {
    StoreSummary {
        id: d.id.clone(),
        name: d.name.clone(),
        configured: d.configured,
        credential_status: d.credential_status,
        missing_fields: d.missing_fields.clone(),
        app_count: d.app_count,
        hint: d.hint.clone(),
    }
}

fn build_store_detail_by_id(
    root: &Path,
    config_state: &ConfigLoadState,
    store_id: &str,
) -> ApiResult<StoreDetail> {
    match store_id {
        "appstore" => Ok(build_appstore_detail(root, config_state)),
        "googleplay" => Ok(build_googleplay_detail(root, config_state)),
        "appgallery" => Ok(build_appgallery_detail(root, config_state)),
        _ => Err(ApiError::not_found(format!(
            "Unsupported store: {store_id}"
        ))),
    }
}

fn is_valid_service_account_json(raw: &str) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return false;
    };
    val.get("client_email")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty())
        && val
            .get("private_key")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.contains("PRIVATE KEY"))
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/stores",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier")
    ),
    responses(
        (status = 200, description = "List of supported distribution stores and credential readiness", body = StoreListResponse),
        (status = 404, description = "Project not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn list_project_stores(
    state: Inject<AppState>,
    Params(project_id): Params<String>,
) -> ApiResult<Json<StoreListResponse>> {
    let root = project_root_for(&state, &project_id)?;
    let cfg = load_stores_config(&root);
    let items = [
        build_appstore_detail(&root, &cfg),
        build_googleplay_detail(&root, &cfg),
        build_appgallery_detail(&root, &cfg),
    ]
    .iter()
    .map(detail_to_summary)
    .collect();
    Ok(Json(StoreListResponse { items }))
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/stores/{store_id}",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("store_id" = String, Path, description = "Store identifier (appstore, googleplay, appgallery)")
    ),
    responses(
        (status = 200, description = "Detailed store credential readiness (redacted) and configured apps", body = StoreDetail),
        (status = 404, description = "Project or store not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn get_project_store(
    state: Inject<AppState>,
    Params((project_id, store_id)): Params<(String, String)>,
) -> ApiResult<Json<StoreDetail>> {
    let root = project_root_for(&state, &project_id)?;
    let cfg = load_stores_config(&root);
    let detail = build_store_detail_by_id(&root, &cfg, &store_id)?;
    Ok(Json(detail))
}

#[utoipa::path(
    get,
    path = "/projects/{project_id}/stores/{store_id}/apps",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("store_id" = String, Path, description = "Store identifier (appstore, googleplay, appgallery)")
    ),
    responses(
        (status = 200, description = "Configured apps for the store", body = StoreAppListResponse),
        (status = 404, description = "Project or store not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn list_project_store_apps(
    state: Inject<AppState>,
    Params((project_id, store_id)): Params<(String, String)>,
) -> ApiResult<Json<StoreAppListResponse>> {
    let root = project_root_for(&state, &project_id)?;
    let cfg = load_stores_config(&root);
    let detail = build_store_detail_by_id(&root, &cfg, &store_id)?;
    Ok(Json(StoreAppListResponse {
        store_id,
        items: detail.apps,
    }))
}

#[utoipa::path(
    post,
    path = "/projects/{project_id}/stores/{store_id}/verifications",
    tag = "Stores",
    security(("bearer_auth" = [])),
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("store_id" = String, Path, description = "Store identifier (appstore, googleplay, appgallery)")
    ),
    responses(
        (status = 200, description = "Store credential verification result (redacted)", body = StoreVerificationResponse),
        (status = 404, description = "Project or store not found", body = crate::error::ErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ErrorResponse)
    )
)]
pub async fn create_project_store_verification(
    state: Inject<AppState>,
    Params((project_id, store_id)): Params<(String, String)>,
) -> ApiResult<Json<StoreVerificationResponse>> {
    let root = project_root_for(&state, &project_id)?;
    let checked_at = Utc::now().to_rfc3339();
    let cfg = load_stores_config(&root);
    let detail = build_store_detail_by_id(&root, &cfg, &store_id)?;

    if let ConfigLoadState::Invalid(err) = &cfg {
        return Ok(Json(StoreVerificationResponse {
            store_id,
            status: StoreVerificationStatus::Failed,
            checked_at,
            message: "Project configuration file could not be parsed".to_string(),
            details: vec![err.clone()],
        }));
    }

    if detail.credential_status == StoreCredentialStatus::Missing {
        let mut details = vec![format!("Auth mode: {}", detail.auth_type)];
        if !detail.missing_fields.is_empty() {
            details.push(format!(
                "Missing required fields: {}",
                detail.missing_fields.join(", ")
            ));
        }
        return Ok(Json(StoreVerificationResponse {
            store_id,
            status: StoreVerificationStatus::Unconfigured,
            checked_at,
            message: format!("{} credentials are not fully configured", detail.name),
            details,
        }));
    }

    if detail.credential_status == StoreCredentialStatus::Invalid {
        let details: Vec<String> = detail
            .auth_fields
            .iter()
            .filter(|f| f.status == StoreAuthFieldStatus::Invalid)
            .filter_map(|f| f.hint.clone())
            .collect();
        return Ok(Json(StoreVerificationResponse {
            store_id,
            status: StoreVerificationStatus::Failed,
            checked_at,
            message: format!("{} credentials failed local validation", detail.name),
            details,
        }));
    }

    // Perform deep structural validation of key files without leaking secret contents.
    let mut details = vec![
        format!("Auth mode: {}", detail.auth_type),
        format!("Configured apps: {}", detail.app_count),
    ];

    if let ConfigLoadState::Loaded(raw_cfg) = &cfg {
        match store_id.as_str() {
            "appstore" => {
                let key_path = resolve_field(
                    raw_cfg
                        .stores
                        .appstore
                        .as_ref()
                        .and_then(|c| c.auth.key_path.as_deref()),
                    &[
                        "APP_STORE_CONNECT_KEY_PATH",
                        "APP_STORE_CONNECT_API_KEY_PATH",
                    ],
                );
                if let ResolvedField::Present { value, .. } = key_path {
                    let p = resolve_file_path(&root, &value);
                    match std::fs::read_to_string(&p) {
                        Ok(pem) if pem.contains("BEGIN PRIVATE KEY") => {
                            details.push("Verified .p8 private key PEM header".to_string());
                        }
                        Ok(_) => {
                            return Ok(Json(StoreVerificationResponse {
                                store_id,
                                status: StoreVerificationStatus::Failed,
                                checked_at,
                                message:
                                    "App Store Connect .p8 key file is not a valid PEM private key"
                                        .to_string(),
                                details: vec![
                                    "Expected PEM header `BEGIN PRIVATE KEY` in configured key_path"
                                        .to_string(),
                                ],
                            }));
                        }
                        Err(_) => {
                            return Ok(Json(StoreVerificationResponse {
                                store_id,
                                status: StoreVerificationStatus::Failed,
                                checked_at,
                                message: "Unable to read App Store Connect .p8 private key file"
                                    .to_string(),
                                details: vec![
                                    "Ensure the configured key_path exists and is readable"
                                        .to_string(),
                                ],
                            }));
                        }
                    }
                }
            }
            "googleplay" => {
                let sa_key = resolve_field(
                    raw_cfg
                        .stores
                        .googleplay
                        .as_ref()
                        .and_then(|c| c.auth.service_account_key.as_deref()),
                    &[
                        "GOOGLE_PLAY_SERVICE_ACCOUNT_KEY",
                        "GOOGLE_PLAY_CREDENTIALS_FILE",
                        "GOOGLE_APPLICATION_CREDENTIALS",
                    ],
                );
                if let ResolvedField::Present { value, .. } = sa_key {
                    let p = resolve_file_path(&root, &value);
                    match std::fs::read_to_string(&p) {
                        Ok(json) if is_valid_service_account_json(&json) => {
                            details.push(
                                "Verified Google Play service account JSON structure".to_string(),
                            );
                        }
                        Ok(_) => {
                            return Ok(Json(StoreVerificationResponse {
                                store_id,
                                status: StoreVerificationStatus::Failed,
                                checked_at,
                                message:
                                    "Google Play service account JSON is missing required fields"
                                        .to_string(),
                                details: vec![
                                    "Expected valid JSON containing `client_email` and `private_key`"
                                        .to_string(),
                                ],
                            }));
                        }
                        Err(_) => {
                            return Ok(Json(StoreVerificationResponse {
                                store_id,
                                status: StoreVerificationStatus::Failed,
                                checked_at,
                                message: "Unable to read Google Play service account JSON file"
                                    .to_string(),
                                details: vec![
                                    "Ensure the configured service_account_key file exists and is readable"
                                        .to_string(),
                                ],
                            }));
                        }
                    }
                }
            }
            "appgallery" => {
                details.push("AppGallery Connect credentials present".to_string());
            }
            _ => {}
        }
    }

    Ok(Json(StoreVerificationResponse {
        store_id,
        status: StoreVerificationStatus::Ok,
        checked_at,
        message: format!("{} credentials verified", detail.name),
        details,
    }))
}
