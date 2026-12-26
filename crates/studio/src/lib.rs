pub mod app;
pub mod artifact_analyzer;
pub mod db;
pub mod discovery;
pub mod dto;
pub mod error;
pub mod http;
pub mod logs;
pub mod openapi;
pub mod routes;
pub mod runner;
pub mod state;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::Context;
use laravel::Application;
use laravel::axum;
use tokio::net::TcpListener;
use uuid::Uuid;

use crate::db::StudioDb;
use crate::runner::RunManager;
use crate::state::AppState;

/// Configuration for running the local Studio API server.
#[derive(Debug, Clone)]
pub struct StudioServerConfig {
    pub host: String,
    pub port: u16,
    pub studio_home: PathBuf,
    pub auth_token: Option<String>,
    pub allowed_origins: Vec<String>,
    pub fastforge_version: String,
    pub default_cwd: Option<PathBuf>,
}

/// Resolves the Studio home directory (`FASTFORGE_STUDIO_HOME` or `~/.fastforge/studio`).
pub fn resolve_studio_home() -> PathBuf {
    if let Ok(custom) = std::env::var("FASTFORGE_STUDIO_HOME") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".fastforge")
        .join("studio")
}

/// Generates a random Bearer token suitable for local Studio authentication.
pub fn generate_auth_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// Constructs [`AppState`] from [`StudioServerConfig`], opening SQLite and creating log directories.
pub fn build_app_state(config: &StudioServerConfig) -> anyhow::Result<AppState> {
    let db = StudioDb::open(&config.studio_home).map_err(|e| anyhow::anyhow!(e.to_string()))?;
    let logs_dir = config.studio_home.join("logs");
    std::fs::create_dir_all(&logs_dir)
        .with_context(|| format!("Failed to create logs directory: {}", logs_dir.display()))?;

    Ok(AppState {
        db,
        studio_home: config.studio_home.clone(),
        logs_dir,
        runner: RunManager::new(),
        auth_token: config.auth_token.clone(),
        allowed_origins: config.allowed_origins.clone(),
        fastforge_version: config.fastforge_version.clone(),
        default_cwd: config.default_cwd.clone(),
    })
}

/// Builds the Laravel Rust [`Application`] instance configured with Studio routes,
/// service container bindings, and CORS/Auth middleware.
pub fn build_application(state: AppState) -> anyhow::Result<Application> {
    app::configure(state)
        .try_create()
        .map_err(|err| anyhow::anyhow!("Failed to create Laravel Studio application: {err}"))
}

/// Builds the HTTP router from the Laravel Rust [`Application`].
pub fn build_router(state: AppState) -> axum::Router {
    build_application(state)
        .expect("Failed to build Laravel Studio application")
        .into_router()
}

/// Registers `dir` as a project if it is not already registered, or returns the existing project ID.
///
/// When `only_if_project` is true, directories without recognizable project markers
/// (`.fastforge/`, `pubspec.yaml`, `package.json`, `Cargo.toml`, `distribute_options.yaml`,
/// or `.github/workflows/`) are skipped and `Ok(None)` is returned.
pub fn ensure_project_registered(
    state: &AppState,
    dir: &Path,
    only_if_project: bool,
) -> anyhow::Result<Option<String>> {
    if !dir.is_dir() {
        anyhow::bail!("Directory does not exist: {}", dir.display());
    }
    let canonical = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let canonical_str = canonical.display().to_string();

    if let Some(existing) = state
        .db
        .find_project_by_path(&canonical_str)
        .map_err(|e| anyhow::anyhow!(e.to_string()))?
    {
        let _ = state.db.update_project(&existing.id, None, None, true);
        return Ok(Some(existing.id));
    }

    if only_if_project && !looks_like_project(&canonical) {
        return Ok(None);
    }

    let options = fastforge_engine::doctor::DoctorOptions {
        fastforge_version: state.fastforge_version.clone(),
        cwd: canonical.clone(),
        ..fastforge_engine::doctor::DoctorOptions::default()
    };
    let (info, _) = fastforge_engine::doctor::checks::environment::check(&options);
    let framework = info.builders.first().cloned();
    let name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| canonical_str.clone());

    let rec = state
        .db
        .create_project(&name, &canonical_str, framework.as_deref())
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    Ok(Some(rec.id))
}

fn looks_like_project(dir: &Path) -> bool {
    dir.join(".fastforge").is_dir()
        || dir.join("pubspec.yaml").is_file()
        || dir.join("package.json").is_file()
        || dir.join("Cargo.toml").is_file()
        || dir.join("distribute_options.yaml").is_file()
        || dir.join(".github").join("workflows").is_dir()
}

/// Binds a TCP listener on `host:port` and returns the bound address and listener.
pub async fn bind_listener(host: &str, port: u16) -> anyhow::Result<(TcpListener, SocketAddr)> {
    let addr = format!("{host}:{port}");
    let listener = TcpListener::bind(&addr)
        .await
        .with_context(|| format!("Failed to bind Studio API server on {addr}"))?;
    let local_addr = listener.local_addr()?;
    Ok((listener, local_addr))
}

/// Boots the Laravel Rust [`Application`] and serves it on an already-bound listener
/// until Ctrl+C / SIGTERM.
pub async fn serve(listener: TcpListener, state: AppState) -> anyhow::Result<()> {
    let application = build_application(state)?;
    application
        .boot()
        .await
        .map_err(|err| anyhow::anyhow!("Failed to boot Laravel Studio application: {err}"))?;
    let router = application.into_router();
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("Studio API server exited with error")
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
