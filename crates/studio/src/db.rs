use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use crate::dto::{
    Artifact, ArtifactAnalysisDetail, ArtifactAnalysisSummary, RunDetail, RunKind, RunStatus,
    RunStep, RunSummary, StepStatus,
};
use crate::error::{ApiError, ApiResult};

#[derive(Debug, Clone)]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    pub path: String,
    pub framework: Option<String>,
    pub last_opened_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone)]
pub struct StudioDb {
    conn: Arc<Mutex<Connection>>,
    db_path: PathBuf,
}

impl StudioDb {
    pub fn open(studio_home: &Path) -> ApiResult<Self> {
        fs::create_dir_all(studio_home)?;
        let db_path = studio_home.join("db.sqlite3");
        let conn = Connection::open(&db_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path,
        })
    }

    pub fn path(&self) -> &Path {
        &self.db_path
    }

    fn lock(&self) -> ApiResult<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| ApiError::internal("SQLite connection lock poisoned"))
    }

    pub fn list_projects(&self) -> ApiResult<Vec<ProjectRecord>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, path, framework, last_opened_at, created_at, updated_at
             FROM projects
             ORDER BY COALESCE(last_opened_at, updated_at) DESC, name ASC",
        )?;
        let rows = stmt.query_map([], map_project_row)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn get_project(&self, id: &str) -> ApiResult<Option<ProjectRecord>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id, name, path, framework, last_opened_at, created_at, updated_at
             FROM projects WHERE id = ?1",
            params![id],
            map_project_row,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn find_project_by_path(&self, path: &str) -> ApiResult<Option<ProjectRecord>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id, name, path, framework, last_opened_at, created_at, updated_at
             FROM projects WHERE path = ?1",
            params![path],
            map_project_row,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn create_project(
        &self,
        name: &str,
        path: &str,
        framework: Option<&str>,
    ) -> ApiResult<ProjectRecord> {
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4().to_string();
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO projects (id, name, path, framework, last_opened_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, name, path, framework, now, now, now],
        )
        .map_err(|err| {
            if let rusqlite::Error::SqliteFailure(code, _) = &err
                && code.code == rusqlite::ErrorCode::ConstraintViolation
            {
                return ApiError::conflict(format!("Project already registered at path: {path}"));
            }
            ApiError::from(err)
        })?;
        Ok(ProjectRecord {
            id,
            name: name.to_string(),
            path: path.to_string(),
            framework: framework.map(str::to_string),
            last_opened_at: Some(now.clone()),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn update_project(
        &self,
        id: &str,
        name: Option<&str>,
        framework: Option<&str>,
        touch_opened: bool,
    ) -> ApiResult<Option<ProjectRecord>> {
        let Some(mut existing) = self.get_project(id)? else {
            return Ok(None);
        };
        let now = Utc::now().to_rfc3339();
        if let Some(name) = name {
            existing.name = name.to_string();
        }
        if let Some(framework) = framework {
            existing.framework = Some(framework.to_string());
        }
        if touch_opened {
            existing.last_opened_at = Some(now.clone());
        }
        existing.updated_at = now;

        let conn = self.lock()?;
        conn.execute(
            "UPDATE projects
             SET name = ?2, framework = ?3, last_opened_at = ?4, updated_at = ?5
             WHERE id = ?1",
            params![
                existing.id,
                existing.name,
                existing.framework,
                existing.last_opened_at,
                existing.updated_at
            ],
        )?;
        Ok(Some(existing))
    }

    pub fn delete_project(&self, id: &str) -> ApiResult<bool> {
        let conn = self.lock()?;
        let affected = conn.execute("DELETE FROM projects WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

    pub fn create_run(
        &self,
        project_id: &str,
        kind: RunKind,
        title: &str,
        params_json: &serde_json::Value,
    ) -> ApiResult<RunSummary> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let params_str = serde_json::to_string(params_json)
            .map_err(|e| ApiError::internal(format!("Failed to serialize run params: {e}")))?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO runs (id, project_id, kind, title, status, params_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                project_id,
                kind.as_str(),
                title,
                RunStatus::Queued.as_str(),
                params_str,
                now
            ],
        )?;
        Ok(RunSummary {
            id,
            project_id: project_id.to_string(),
            kind,
            title: title.to_string(),
            status: RunStatus::Queued,
            started_at: None,
            finished_at: None,
            exit_code: None,
            error_message: None,
            created_at: now,
        })
    }

    pub fn update_run_status(
        &self,
        run_id: &str,
        status: RunStatus,
        started_at: Option<&str>,
        finished_at: Option<&str>,
        exit_code: Option<i32>,
        error_message: Option<&str>,
    ) -> ApiResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE runs
             SET status = ?2,
                 started_at = COALESCE(?3, started_at),
                 finished_at = COALESCE(?4, finished_at),
                 exit_code = COALESCE(?5, exit_code),
                 error_message = COALESCE(?6, error_message)
             WHERE id = ?1",
            params![
                run_id,
                status.as_str(),
                started_at,
                finished_at,
                exit_code,
                error_message
            ],
        )?;
        Ok(())
    }

    pub fn list_runs(
        &self,
        project_id: &str,
        kind: Option<RunKind>,
        status: Option<RunStatus>,
        limit: usize,
        offset: usize,
    ) -> ApiResult<(Vec<RunSummary>, usize)> {
        let conn = self.lock()?;
        let kind_str = kind.map(|k| k.as_str().to_string());
        let status_str = status.map(|s| s.as_str().to_string());

        let total: usize = conn.query_row(
            "SELECT COUNT(*) FROM runs
             WHERE project_id = ?1
               AND (?2 IS NULL OR kind = ?2)
               AND (?3 IS NULL OR status = ?3)",
            params![project_id, kind_str, status_str],
            |row| row.get::<_, i64>(0),
        )? as usize;

        let mut stmt = conn.prepare(
            "SELECT id, project_id, kind, title, status, started_at, finished_at, exit_code, error_message, created_at
             FROM runs
             WHERE project_id = ?1
               AND (?2 IS NULL OR kind = ?2)
               AND (?3 IS NULL OR status = ?3)
             ORDER BY created_at DESC
             LIMIT ?4 OFFSET ?5",
        )?;
        let rows = stmt.query_map(
            params![
                project_id,
                kind_str,
                status_str,
                limit as i64,
                offset as i64
            ],
            map_run_summary_row,
        )?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok((items, total))
    }

    pub fn latest_run_for_project(&self, project_id: &str) -> ApiResult<Option<RunSummary>> {
        let (mut items, _) = self.list_runs(project_id, None, None, 1, 0)?;
        Ok(items.pop())
    }

    pub fn get_run(&self, run_id: &str) -> ApiResult<Option<RunDetail>> {
        let conn = self.lock()?;
        let row = conn
            .query_row(
                "SELECT id, project_id, kind, title, status, params_json, started_at, finished_at, exit_code, error_message, created_at
                 FROM runs WHERE id = ?1",
                params![run_id],
                |r| {
                    let kind_raw: String = r.get(2)?;
                    let status_raw: String = r.get(4)?;
                    let params_raw: String = r.get(5)?;
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        kind_raw,
                        r.get::<_, String>(3)?,
                        status_raw,
                        params_raw,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, Option<i32>>(8)?,
                        r.get::<_, Option<String>>(9)?,
                        r.get::<_, String>(10)?,
                    ))
                },
            )
            .optional()?;

        let Some((
            id,
            project_id,
            kind_raw,
            title,
            status_raw,
            params_raw,
            started_at,
            finished_at,
            exit_code,
            error_message,
            created_at,
        )) = row
        else {
            return Ok(None);
        };

        let steps = {
            let mut stmt = conn.prepare(
                "SELECT id, run_id, job_id, name, status, started_at, finished_at
                 FROM run_steps WHERE run_id = ?1 ORDER BY rowid ASC",
            )?;
            let mapped = stmt.query_map(params![run_id], map_step_row)?;
            let mut list = Vec::new();
            for item in mapped {
                list.push(item?);
            }
            list
        };

        let artifacts = {
            let mut stmt = conn.prepare(
                "SELECT id, run_id, project_id, name, path, size_bytes, sha256, mime_type, created_at
                 FROM run_artifacts WHERE run_id = ?1 ORDER BY created_at ASC",
            )?;
            let mapped = stmt.query_map(params![run_id], map_artifact_row)?;
            let mut list = Vec::new();
            for item in mapped {
                list.push(item?);
            }
            list
        };

        Ok(Some(RunDetail {
            id,
            project_id,
            kind: RunKind::parse(&kind_raw).unwrap_or(RunKind::Workflow),
            title,
            status: RunStatus::parse(&status_raw).unwrap_or(RunStatus::Failed),
            params: serde_json::from_str(&params_raw).unwrap_or(serde_json::Value::Null),
            steps,
            artifacts,
            started_at,
            finished_at,
            exit_code,
            error_message,
            created_at,
        }))
    }

    pub fn delete_run(&self, run_id: &str) -> ApiResult<bool> {
        let conn = self.lock()?;
        let affected = conn.execute("DELETE FROM runs WHERE id = ?1", params![run_id])?;
        Ok(affected > 0)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_step(
        &self,
        step_id: &str,
        run_id: &str,
        job_id: &str,
        name: &str,
        status: StepStatus,
        started_at: Option<&str>,
        finished_at: Option<&str>,
    ) -> ApiResult<RunStep> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO run_steps (id, run_id, job_id, name, status, started_at, finished_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
               status = excluded.status,
               started_at = COALESCE(run_steps.started_at, excluded.started_at),
               finished_at = COALESCE(excluded.finished_at, run_steps.finished_at)",
            params![
                step_id,
                run_id,
                job_id,
                name,
                status.as_str(),
                started_at,
                finished_at
            ],
        )?;
        conn.query_row(
            "SELECT id, run_id, job_id, name, status, started_at, finished_at
             FROM run_steps WHERE id = ?1",
            params![step_id],
            map_step_row,
        )
        .map_err(Into::into)
    }

    pub fn insert_artifact(&self, artifact: &Artifact) -> ApiResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO run_artifacts (id, run_id, project_id, name, path, size_bytes, sha256, mime_type, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                artifact.id,
                artifact.run_id,
                artifact.project_id,
                artifact.name,
                artifact.path,
                artifact.size_bytes as i64,
                artifact.sha256,
                artifact.mime_type,
                artifact.created_at
            ],
        )?;
        Ok(())
    }

    pub fn list_artifacts_for_run(&self, run_id: &str) -> ApiResult<Vec<Artifact>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, run_id, project_id, name, path, size_bytes, sha256, mime_type, created_at
             FROM run_artifacts WHERE run_id = ?1 ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map(params![run_id], map_artifact_row)?;
        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn get_artifact(&self, artifact_id: &str) -> ApiResult<Option<Artifact>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id, run_id, project_id, name, path, size_bytes, sha256, mime_type, created_at
             FROM run_artifacts WHERE id = ?1",
            params![artifact_id],
            map_artifact_row,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn insert_artifact_analysis(&self, detail: &ArtifactAnalysisDetail) -> ApiResult<()> {
        let conn = self.lock()?;
        let detail_json = serde_json::to_string(detail)
            .map_err(|e| ApiError::internal(format!("Failed to serialize analysis detail: {e}")))?;
        let signed_int: Option<i64> = detail.signing.signed.map(|b| if b { 1 } else { 0 });
        conn.execute(
            "INSERT INTO artifact_analyses (
                id, project_id, artifact_name, artifact_path, platform, format,
                version, build_number, size_bytes, uncompressed_bytes, sha256,
                signed, detail_json, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                detail.id,
                detail.project_id,
                detail.artifact_name,
                detail.artifact_path,
                detail.platform,
                detail.format,
                detail.version,
                detail.build_number,
                detail.size_bytes as i64,
                detail.uncompressed_bytes.map(|v| v as i64),
                detail.sha256,
                signed_int,
                detail_json,
                detail.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_artifact_analyses(
        &self,
        project_id: &str,
        limit: usize,
    ) -> ApiResult<Vec<ArtifactAnalysisSummary>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, artifact_name, artifact_path, platform, format,
                    version, build_number, size_bytes, uncompressed_bytes, sha256,
                    signed, created_at
             FROM artifact_analyses
             WHERE project_id = ?1
             ORDER BY created_at DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![project_id, limit as i64], |row| {
            let signed_raw: Option<i64> = row.get(11)?;
            Ok(ArtifactAnalysisSummary {
                id: row.get(0)?,
                project_id: row.get(1)?,
                artifact_name: row.get(2)?,
                artifact_path: row.get(3)?,
                platform: row.get(4)?,
                format: row.get(5)?,
                version: row.get(6)?,
                build_number: row.get(7)?,
                size_bytes: row.get::<_, i64>(8)?.max(0) as u64,
                uncompressed_bytes: row.get::<_, Option<i64>>(9)?.map(|v| v.max(0) as u64),
                sha256: row.get(10)?,
                signed: signed_raw.map(|v| v != 0),
                created_at: row.get(12)?,
            })
        })?;
        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn get_artifact_analysis(
        &self,
        project_id: &str,
        analysis_id: &str,
    ) -> ApiResult<Option<ArtifactAnalysisDetail>> {
        let conn = self.lock()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT detail_json FROM artifact_analyses WHERE project_id = ?1 AND id = ?2",
                params![project_id, analysis_id],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(json_str) => {
                let detail: ArtifactAnalysisDetail = serde_json::from_str(&json_str)
                    .map_err(|e| ApiError::internal(format!("Corrupt analysis record: {e}")))?;
                Ok(Some(detail))
            }
            None => Ok(None),
        }
    }

    pub fn delete_artifact_analysis(&self, project_id: &str, analysis_id: &str) -> ApiResult<bool> {
        let conn = self.lock()?;
        let affected = conn.execute(
            "DELETE FROM artifact_analyses WHERE project_id = ?1 AND id = ?2",
            params![project_id, analysis_id],
        )?;
        Ok(affected > 0)
    }
}

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS projects (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            path TEXT NOT NULL UNIQUE,
            framework TEXT,
            last_opened_at TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS runs (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            kind TEXT NOT NULL,
            title TEXT NOT NULL,
            status TEXT NOT NULL,
            params_json TEXT NOT NULL,
            started_at TEXT,
            finished_at TEXT,
            exit_code INTEGER,
            error_message TEXT,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_runs_project_created ON runs(project_id, created_at DESC);

        CREATE TABLE IF NOT EXISTS run_steps (
            id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
            job_id TEXT NOT NULL,
            name TEXT NOT NULL,
            status TEXT NOT NULL,
            started_at TEXT,
            finished_at TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_run_steps_run ON run_steps(run_id);

        CREATE TABLE IF NOT EXISTS run_artifacts (
            id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
            project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            path TEXT NOT NULL,
            size_bytes INTEGER NOT NULL,
            sha256 TEXT NOT NULL,
            mime_type TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_run_artifacts_run ON run_artifacts(run_id);

        CREATE TABLE IF NOT EXISTS artifact_analyses (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            artifact_name TEXT NOT NULL,
            artifact_path TEXT NOT NULL,
            platform TEXT,
            format TEXT NOT NULL,
            version TEXT,
            build_number TEXT,
            size_bytes INTEGER NOT NULL,
            uncompressed_bytes INTEGER,
            sha256 TEXT NOT NULL,
            signed INTEGER,
            detail_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_artifact_analyses_project_created
            ON artifact_analyses(project_id, created_at DESC);
        ",
    )
}

fn map_project_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectRecord> {
    Ok(ProjectRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        path: row.get(2)?,
        framework: row.get(3)?,
        last_opened_at: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

fn map_run_summary_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunSummary> {
    let kind_raw: String = row.get(2)?;
    let status_raw: String = row.get(4)?;
    Ok(RunSummary {
        id: row.get(0)?,
        project_id: row.get(1)?,
        kind: RunKind::parse(&kind_raw).unwrap_or(RunKind::Workflow),
        title: row.get(3)?,
        status: RunStatus::parse(&status_raw).unwrap_or(RunStatus::Failed),
        started_at: row.get(5)?,
        finished_at: row.get(6)?,
        exit_code: row.get(7)?,
        error_message: row.get(8)?,
        created_at: row.get(9)?,
    })
}

fn map_step_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunStep> {
    let status_raw: String = row.get(4)?;
    Ok(RunStep {
        id: row.get(0)?,
        run_id: row.get(1)?,
        job_id: row.get(2)?,
        name: row.get(3)?,
        status: StepStatus::parse(&status_raw).unwrap_or(StepStatus::Failed),
        started_at: row.get(5)?,
        finished_at: row.get(6)?,
    })
}

fn map_artifact_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Artifact> {
    Ok(Artifact {
        id: row.get(0)?,
        run_id: row.get(1)?,
        project_id: row.get(2)?,
        name: row.get(3)?,
        path: row.get(4)?,
        size_bytes: row.get::<_, i64>(5)?.max(0) as u64,
        sha256: row.get(6)?,
        mime_type: row.get(7)?,
        created_at: row.get(8)?,
    })
}
