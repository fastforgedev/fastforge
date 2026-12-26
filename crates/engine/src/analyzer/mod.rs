pub mod android;
pub mod ios;
pub mod linux;
pub mod macos;
pub mod ohos;
pub mod windows;

mod archive;
mod checksum;
mod command;
mod der_util;
mod elf;
mod json_util;
mod linking;
mod macho;
mod plist_util;
mod provisioning;
mod sdks;
mod xml_util;

pub use android::{AndroidAabAnalyzer, AndroidApkAnalyzer};
pub use fastforge_core::{AnalyzeConfig, AnalyzeError, AnalyzeResult, AppAnalyzer};
pub use ios::IOSIpaAnalyzer;
pub use linux::{LinuxAppImageAnalyzer, LinuxDebAnalyzer, LinuxRpmAnalyzer};
pub use macos::{MacOSAppAnalyzer, MacOSDmgAnalyzer, MacOSPkgAnalyzer};
pub use ohos::{OhosAppAnalyzer, OhosHapAnalyzer};
pub use windows::{WindowsExeAnalyzer, WindowsMsixAnalyzer};

use serde_json::{Map, Value, json};
use std::path::Path;

/// File-level facts every analyzer reports alongside the package identity.
pub(crate) fn artifact_fields(path: &Path) -> Map<String, Value> {
    let mut fields = Map::new();
    json_util::insert_text(
        &mut fields,
        "path",
        Some(
            std::fs::canonicalize(path)
                .unwrap_or_else(|_| path.to_path_buf())
                .to_string_lossy()
                .into_owned(),
        ),
    );
    json_util::insert_text(
        &mut fields,
        "fileName",
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned()),
    );
    fields.insert(
        "sizeBytes".to_string(),
        json!(std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)),
    );
    json_util::insert_text(&mut fields, "sha256", checksum::sha256_of(path));
    fields
}
