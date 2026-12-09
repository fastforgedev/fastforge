use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::Utc;

use crate::dto::RunLogEntry;
use crate::error::ApiResult;

/// Append-only NDJSON log store under `<studio_home>/logs/<run_id>.ndjson`.
pub struct RunLogWriter {
    file: Mutex<File>,
    next_seq: AtomicU64,
}

impl RunLogWriter {
    pub fn create(logs_dir: &Path, run_id: &str) -> ApiResult<Self> {
        fs::create_dir_all(logs_dir)?;
        let path = log_file_path(logs_dir, run_id);
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self {
            file: Mutex::new(file),
            next_seq: AtomicU64::new(1),
        })
    }

    pub fn append(
        &self,
        step_id: Option<String>,
        stream: impl Into<String>,
        level: impl Into<String>,
        message: impl Into<String>,
    ) -> ApiResult<RunLogEntry> {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let entry = RunLogEntry {
            seq,
            step_id,
            stream: stream.into(),
            level: level.into(),
            message: message.into(),
            ts: Utc::now().to_rfc3339(),
        };
        let line = serde_json::to_string(&entry)
            .map_err(|e| crate::error::ApiError::internal(format!("Log serialize error: {e}")))?;
        let mut guard = self
            .file
            .lock()
            .map_err(|_| crate::error::ApiError::internal("Log writer lock poisoned"))?;
        writeln!(guard, "{line}")?;
        guard.flush()?;
        Ok(entry)
    }
}

pub fn log_file_path(logs_dir: &Path, run_id: &str) -> PathBuf {
    logs_dir.join(format!("{run_id}.ndjson"))
}

pub fn read_logs(
    logs_dir: &Path,
    run_id: &str,
    after_seq: u64,
    limit: usize,
) -> ApiResult<(Vec<RunLogEntry>, bool)> {
    let path = log_file_path(logs_dir, run_id);
    if !path.is_file() {
        return Ok((Vec::new(), false));
    }

    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut items = Vec::new();
    let mut has_more = false;

    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<RunLogEntry>(&line) else {
            continue;
        };
        if entry.seq <= after_seq {
            continue;
        }
        if items.len() >= limit {
            has_more = true;
            break;
        }
        items.push(entry);
    }

    Ok((items, has_more))
}

pub fn delete_log_file(logs_dir: &Path, run_id: &str) {
    let path = log_file_path(logs_dir, run_id);
    let _ = fs::remove_file(path);
}
