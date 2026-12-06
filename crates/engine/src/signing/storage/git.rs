use super::SigningStorage;
use crate::signing::SigningError;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

/// Configuration for the Git-backed encrypted signing vault.
#[derive(Debug, Clone)]
pub struct GitStorageConfig {
    pub url: String,
    pub branch: String,
    pub readonly: bool,
}

/// Git repository storage backend operating inside a temporary shallow clone.
pub struct GitStorage {
    config: GitStorageConfig,
    workdir: TempDir,
}

impl GitStorage {
    /// Clones the configured Git repository into a temporary working directory.
    /// Handles empty repositories and missing branches cleanly so a brand-new
    /// vault repo can be initialized on first push.
    pub fn open(config: GitStorageConfig) -> Result<Self, SigningError> {
        if config.url.trim().is_empty() {
            return Err(SigningError::Config(
                "Git signing vault URL cannot be empty".into(),
            ));
        }
        let branch = if config.branch.trim().is_empty() {
            "main".to_string()
        } else {
            config.branch.trim().to_string()
        };
        let config = GitStorageConfig { branch, ..config };

        let workdir = tempfile::Builder::new()
            .prefix("fastforge-signing-git-")
            .tempdir()
            .map_err(|e| SigningError::Io(format!("failed to create temp git dir: {e}")))?;

        let clone_out = Command::new("git")
            .args([
                "clone",
                "--depth",
                "1",
                "--branch",
                &config.branch,
                &config.url,
                ".",
            ])
            .current_dir(workdir.path())
            .output()
            .map_err(|e| SigningError::CommandFailed(format!("failed to run git clone: {e}")))?;

        if !clone_out.status.success() {
            // Fall back to cloning default branch (or empty repo) and checking out the target branch.
            let fallback = Command::new("git")
                .args(["clone", "--depth", "1", &config.url, "."])
                .current_dir(workdir.path())
                .output()
                .map_err(|e| {
                    SigningError::CommandFailed(format!("failed to run git clone: {e}"))
                })?;

            if !fallback.status.success() {
                let stderr = String::from_utf8_lossy(&fallback.stderr).trim().to_string();
                return Err(SigningError::Storage(format!(
                    "git clone failed for `{}`: {}",
                    config.url, stderr
                )));
            }

            // Ensure we are on the requested branch (handles empty repos & new branches).
            let checkout = Command::new("git")
                .args(["checkout", "-B", &config.branch])
                .current_dir(workdir.path())
                .output()
                .map_err(|e| {
                    SigningError::CommandFailed(format!("failed to run git checkout: {e}"))
                })?;
            if !checkout.status.success() {
                let stderr = String::from_utf8_lossy(&checkout.stderr).trim().to_string();
                return Err(SigningError::Storage(format!(
                    "git checkout -B {} failed: {}",
                    config.branch, stderr
                )));
            }
        }

        Ok(Self { config, workdir })
    }

    fn resolve_key_path(&self, key: &str) -> Result<PathBuf, SigningError> {
        let trimmed = key.trim_start_matches('/');
        if trimmed.is_empty() || trimmed.contains("..") || trimmed.starts_with(".git") {
            return Err(SigningError::Config(format!("invalid vault key `{key}`")));
        }
        Ok(self.workdir.path().join(trimmed))
    }

    fn run_git(&self, args: &[&str]) -> Result<String, SigningError> {
        let output = Command::new("git")
            .args(args)
            .current_dir(self.workdir.path())
            .output()
            .map_err(|e| {
                SigningError::CommandFailed(format!("failed to run git {}: {e}", args.join(" ")))
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(SigningError::Storage(format!(
                "git {} failed: {}",
                args.join(" "),
                stderr
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }
}

impl SigningStorage for GitStorage {
    fn list(&self, prefix: &str) -> Result<Vec<String>, SigningError> {
        let normalized_prefix = prefix.trim_start_matches('/');
        let mut keys = Vec::new();
        collect_files(self.workdir.path(), self.workdir.path(), &mut keys)?;
        keys.retain(|k| k.starts_with(normalized_prefix));
        keys.sort();
        Ok(keys)
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, SigningError> {
        let path = self.resolve_key_path(key)?;
        std::fs::read(&path).map_err(|e| {
            SigningError::Storage(format!("failed to read `{key}` from git vault: {e}"))
        })
    }

    fn put(&self, key: &str, data: &[u8]) -> Result<(), SigningError> {
        if self.config.readonly {
            return Err(SigningError::Readonly);
        }
        let path = self.resolve_key_path(key)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                SigningError::Io(format!(
                    "failed to create directory {}: {e}",
                    parent.display()
                ))
            })?;
        }
        std::fs::write(&path, data)
            .map_err(|e| SigningError::Io(format!("failed to write `{key}`: {e}")))
    }

    fn delete(&self, key: &str) -> Result<(), SigningError> {
        if self.config.readonly {
            return Err(SigningError::Readonly);
        }
        let path = self.resolve_key_path(key)?;
        if !path.exists() {
            return Err(SigningError::NotFound(key.to_string()));
        }
        std::fs::remove_file(&path)
            .map_err(|e| SigningError::Io(format!("failed to delete `{key}`: {e}")))
    }

    fn commit(&self, message: &str) -> Result<(), SigningError> {
        if self.config.readonly {
            return Err(SigningError::Readonly);
        }
        self.run_git(&["add", "-A"])?;
        let status = self.run_git(&["status", "--porcelain"])?;
        if status.trim().is_empty() {
            return Ok(());
        }

        // Ensure git user.name / user.email exist in CI environments where global
        // git config is not populated.
        if self.run_git(&["config", "user.name"]).is_err() {
            let _ = self.run_git(&["config", "user.name", "fastforge"]);
        }
        if self.run_git(&["config", "user.email"]).is_err() {
            let _ = self.run_git(&["config", "user.email", "fastforge@users.noreply.github.com"]);
        }

        self.run_git(&["commit", "-m", message])?;
        self.run_git(&["push", "-u", "origin", &self.config.branch])?;
        Ok(())
    }
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), SigningError> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| SigningError::Io(format!("failed to read {}: {e}", dir.display())))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else if path.is_file()
            && let Ok(rel) = path.strip_prefix(root)
        {
            let key = rel.to_string_lossy().replace('\\', "/");
            out.push(key);
        }
    }
    Ok(())
}
