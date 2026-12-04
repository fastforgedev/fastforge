use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Default timeout for running a tool's version/probe command so a hung shim
/// never stalls `fastforge doctor`.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Searches `PATH` (and `PATHEXT` on Windows) for an executable named `program`.
pub fn find_executable(program: &str) -> Option<PathBuf> {
    let path_env = std::env::var_os("PATH");
    let pathext_env = std::env::var_os("PATHEXT");
    find_executable_in_path(program, path_env.as_deref(), pathext_env.as_deref())
}

/// Searches `path_env` for `program`. Handles explicit paths and Windows
/// `PATHEXT` extensions.
pub fn find_executable_in_path(
    program: &str,
    path_env: Option<&OsStr>,
    pathext_env: Option<&OsStr>,
) -> Option<PathBuf> {
    if program.is_empty() {
        return None;
    }

    let as_path = Path::new(program);
    if as_path.components().count() > 1 || as_path.is_absolute() {
        return is_executable_file(as_path).then(|| as_path.to_path_buf());
    }

    let path_env = path_env?;
    let candidates = candidate_names(program, pathext_env);

    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for name in &candidates {
            let full = dir.join(name);
            if is_executable_file(&full) {
                return Some(full);
            }
        }
    }
    None
}

#[cfg(windows)]
fn candidate_names(program: &str, pathext_env: Option<&OsStr>) -> Vec<String> {
    if Path::new(program).extension().is_some() {
        return vec![program.to_string()];
    }
    let exts: Vec<String> = pathext_env
        .and_then(|v| v.to_str())
        .map(|raw| {
            raw.split(';')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase())
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| {
            vec![
                ".exe".to_string(),
                ".cmd".to_string(),
                ".bat".to_string(),
                ".com".to_string(),
            ]
        });

    let mut names = Vec::with_capacity(exts.len() + 1);
    for ext in exts {
        names.push(format!("{program}{ext}"));
    }
    names.push(program.to_string());
    names
}

#[cfg(not(windows))]
fn candidate_names(program: &str, _pathext_env: Option<&OsStr>) -> Vec<String> {
    vec![program.to_string()]
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// Runs `program` with `args` under a short timeout and returns the first
/// non-empty line from stdout (falling back to stderr) if it succeeds.
pub fn probe_version(program: &Path, args: &[&str]) -> Option<String> {
    let output = run_with_timeout(program, args, PROBE_TIMEOUT)?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if let Some(line) = first_non_empty_line(&stdout) {
        return Some(line);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    first_non_empty_line(&stderr)
}

/// Runs `program` with `args` under a short timeout and returns whether it
/// exited with status 0.
pub fn probe_success(program: &Path, args: &[&str]) -> bool {
    run_with_timeout(program, args, PROBE_TIMEOUT)
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn run_with_timeout(
    program: &Path,
    args: &[&str],
    timeout: Duration,
) -> Option<std::process::Output> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return None,
        }
    }
}

pub fn first_non_empty_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(ToString::to_string)
}

/// Extracts a concise version string from common CLI version banners.
pub fn clean_version_line(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= 96 {
        trimmed.to_string()
    } else {
        format!("{}...", &trimmed[..93])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_executable_in_custom_path() {
        let dir = tempfile::tempdir().unwrap();
        let tool_name = if cfg!(windows) {
            "fake_tool.exe"
        } else {
            "fake_tool"
        };
        let tool_path = dir.path().join(tool_name);
        std::fs::write(&tool_path, "#!/bin/sh\necho 1.2.3\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&tool_path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&tool_path, perms).unwrap();
        }

        let found = find_executable_in_path("fake_tool", Some(dir.path().as_os_str()), None);
        assert_eq!(found, Some(tool_path));
    }

    #[test]
    fn ignores_non_executable_files_on_unix() {
        let dir = tempfile::tempdir().unwrap();
        let tool_path = dir.path().join("not_exec");
        std::fs::write(&tool_path, "plain file").unwrap();

        #[cfg(unix)]
        {
            let found = find_executable_in_path("not_exec", Some(dir.path().as_os_str()), None);
            assert_eq!(found, None);
        }
    }

    #[test]
    fn first_non_empty_line_skips_blank_lines() {
        assert_eq!(
            first_non_empty_line("\n  \n  tool 2.0.1 \nextra"),
            Some("tool 2.0.1".to_string())
        );
    }
}
