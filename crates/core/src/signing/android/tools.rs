use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::signing::android::AndroidSigningError;

/// Discovers and invokes JDK (`keytool`, `jarsigner`) and Android SDK
/// build-tools (`apksigner`, `zipalign`) binaries.
#[derive(Debug, Clone, Default)]
pub struct AndroidTools {
    pub android_home: Option<PathBuf>,
    pub java_home: Option<PathBuf>,
    pub keytool: Option<PathBuf>,
    pub jarsigner: Option<PathBuf>,
    pub apksigner: Option<PathBuf>,
    pub zipalign: Option<PathBuf>,
}

/// Captured output from an invoked Android/JDK signing tool.
#[derive(Debug, Clone)]
pub struct ToolOutput {
    pub success: bool,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl ToolOutput {
    pub fn combined(&self) -> String {
        let mut combined = self.stdout.clone();
        if !self.stderr.is_empty() {
            if !combined.is_empty() && !combined.ends_with('\n') {
                combined.push('\n');
            }
            combined.push_str(&self.stderr);
        }
        combined
    }

    pub fn summary_line(&self) -> String {
        let combined = self.combined();
        combined
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(4)
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

impl AndroidTools {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn resolve_keytool(&self) -> Result<PathBuf, AndroidSigningError> {
        self.resolve_jdk_tool("keytool", self.keytool.as_deref())
    }

    pub fn resolve_jarsigner(&self) -> Result<PathBuf, AndroidSigningError> {
        self.resolve_jdk_tool("jarsigner", self.jarsigner.as_deref())
    }

    pub fn resolve_apksigner(&self) -> Result<PathBuf, AndroidSigningError> {
        self.resolve_build_tool("apksigner", self.apksigner.as_deref())
    }

    pub fn resolve_zipalign(&self) -> Result<PathBuf, AndroidSigningError> {
        self.resolve_build_tool("zipalign", self.zipalign.as_deref())
    }

    fn resolve_jdk_tool(
        &self,
        name: &'static str,
        explicit: Option<&Path>,
    ) -> Result<PathBuf, AndroidSigningError> {
        if let Some(path) = explicit {
            if path.is_file() {
                return Ok(path.to_path_buf());
            }
            return Err(AndroidSigningError::ToolNotFound {
                tool: name,
                hint: format!("configured path `{}` does not exist", path.display()),
            });
        }

        if let Some(java_home) = self.effective_java_home()
            && let Some(found) = find_executable_in_dir(&java_home.join("bin"), name)
        {
            return Ok(found);
        }

        if let Some(found) = find_in_path(name) {
            return Ok(found);
        }

        Err(AndroidSigningError::ToolNotFound {
            tool: name,
            hint: "install a JDK and set JAVA_HOME or add its bin directory to PATH".to_string(),
        })
    }

    fn resolve_build_tool(
        &self,
        name: &'static str,
        explicit: Option<&Path>,
    ) -> Result<PathBuf, AndroidSigningError> {
        if let Some(path) = explicit {
            if path.is_file() {
                return Ok(path.to_path_buf());
            }
            return Err(AndroidSigningError::ToolNotFound {
                tool: name,
                hint: format!("configured path `{}` does not exist", path.display()),
            });
        }

        if let Some(sdk_root) = self.effective_android_home()
            && let Some(found) = build_tool_in_sdk(&sdk_root, name)
        {
            return Ok(found);
        }

        if let Some(found) = find_in_path(name) {
            return Ok(found);
        }

        Err(AndroidSigningError::ToolNotFound {
            tool: name,
            hint: "install Android SDK build-tools and set ANDROID_HOME (or ANDROID_SDK_ROOT)"
                .to_string(),
        })
    }

    fn effective_java_home(&self) -> Option<PathBuf> {
        if let Some(home) = &self.java_home {
            return Some(home.clone());
        }
        env::var("JAVA_HOME")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
    }

    fn effective_android_home(&self) -> Option<PathBuf> {
        if let Some(home) = &self.android_home {
            return Some(home.clone());
        }
        ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
            .into_iter()
            .filter_map(|var| env::var(var).ok())
            .find(|v| !v.trim().is_empty())
            .map(PathBuf::from)
    }
}

/// Runs `program` with arguments and sensitive environment variables, returning
/// captured stdout/stderr without leaking env values.
pub fn run_tool(
    tool_name: &'static str,
    program: &Path,
    args: &[String],
    envs: &[(&str, &str)],
) -> Result<ToolOutput, AndroidSigningError> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for (key, value) in envs {
        cmd.env(key, value);
    }

    let output = cmd
        .output()
        .map_err(|source| AndroidSigningError::ToolSpawn {
            tool: tool_name,
            source,
        })?;

    Ok(ToolOutput {
        success: output.status.success(),
        exit_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Locates a tool inside `<sdk_root>/build-tools/<highest-version>/`.
pub fn build_tool_in_sdk(sdk_root: &Path, name: &str) -> Option<PathBuf> {
    for revision in build_tools_revisions_in(sdk_root) {
        if let Some(tool) = find_executable_in_dir(&revision, name) {
            return Some(tool);
        }
    }
    None
}

fn build_tools_revisions_in(sdk_root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(sdk_root.join("build-tools")) else {
        return Vec::new();
    };

    let mut revisions: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| !name.to_string_lossy().starts_with('.'))
        })
        .collect();
    revisions.sort_by_key(|revision| std::cmp::Reverse(version_key(revision)));
    revisions
}

fn version_key(path: &Path) -> Vec<u32> {
    path.file_name()
        .map(|name| {
            name.to_string_lossy()
                .split('.')
                .map(|part| part.parse::<u32>().unwrap_or(0))
                .collect()
        })
        .unwrap_or_default()
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        if let Some(found) = find_executable_in_dir(&dir, name) {
            return Some(found);
        }
    }
    None
}

#[cfg(windows)]
fn find_executable_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    [
        format!("{name}.exe"),
        format!("{name}.bat"),
        format!("{name}.cmd"),
        name.to_string(),
    ]
    .into_iter()
    .map(|candidate| dir.join(candidate))
    .find(|candidate| candidate.is_file())
}

#[cfg(not(windows))]
fn find_executable_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    let candidate = dir.join(name);
    candidate.is_file().then_some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_highest_build_tools_revision_and_java_home() {
        let temp = tempfile::tempdir().unwrap();
        let sdk = temp.path().join("sdk");
        let rev_old = sdk.join("build-tools").join("9.0.0");
        let rev_new = sdk.join("build-tools").join("35.0.1");
        let java_bin = temp.path().join("jdk").join("bin");
        fs::create_dir_all(&rev_old).unwrap();
        fs::create_dir_all(&rev_new).unwrap();
        fs::create_dir_all(&java_bin).unwrap();

        let apksigner_name = if cfg!(windows) {
            "apksigner.bat"
        } else {
            "apksigner"
        };
        let keytool_name = if cfg!(windows) {
            "keytool.exe"
        } else {
            "keytool"
        };

        fs::write(rev_old.join(apksigner_name), "old").unwrap();
        let expected_apksigner = rev_new.join(apksigner_name);
        fs::write(&expected_apksigner, "new").unwrap();
        let expected_keytool = java_bin.join(keytool_name);
        fs::write(&expected_keytool, "jdk").unwrap();

        let tools = AndroidTools {
            android_home: Some(sdk),
            java_home: Some(temp.path().join("jdk")),
            ..Default::default()
        };

        assert_eq!(tools.resolve_apksigner().unwrap(), expected_apksigner);
        assert_eq!(tools.resolve_keytool().unwrap(), expected_keytool);
    }
}
