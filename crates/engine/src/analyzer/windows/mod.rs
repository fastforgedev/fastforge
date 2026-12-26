pub mod exe;
pub mod msix;
mod pe;

pub use exe::WindowsExeAnalyzer;
pub use msix::WindowsMsixAnalyzer;

use crate::analyzer::command;
use crate::analyzer::json_util;
use serde_json::{Map, Value};
use std::path::Path;

/// Optionally verifies an Authenticode signature via `signtool` on Windows.
///
/// Only invoked when embedded signature bytes are already present, so unsigned
/// artifacts stay fast and deterministic across platforms.
#[cfg(target_os = "windows")]
pub(crate) fn verify_authenticode(path: &Path, sig: &mut Map<String, Value>) {
    let path_str = path.to_string_lossy().into_owned();
    let Some(output) = command::run("signtool", &["verify", "/pa", "/q", &path_str]) else {
        return;
    };
    sig.insert("verified".to_string(), Value::Bool(output.success));
    if !output.success {
        let reason = output
            .combined_text()
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string);
        json_util::insert_text(sig, "reason", reason);
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn verify_authenticode(_path: &Path, _sig: &mut Map<String, Value>) {
    let _ = (command::DEFAULT_TIMEOUT, json_util::insert_text);
}
