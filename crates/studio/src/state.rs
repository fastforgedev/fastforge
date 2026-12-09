use std::path::PathBuf;

use crate::db::StudioDb;
use crate::runner::RunManager;

#[derive(Clone)]
pub struct AppState {
    pub db: StudioDb,
    pub studio_home: PathBuf,
    pub logs_dir: PathBuf,
    pub runner: RunManager,
    pub auth_token: Option<String>,
    pub allowed_origins: Vec<String>,
    pub fastforge_version: String,
    pub default_cwd: Option<PathBuf>,
}
