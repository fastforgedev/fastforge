pub mod appimage;
pub mod deb;
pub mod rpm;

pub use appimage::LinuxAppImageAnalyzer;
pub use deb::LinuxDebAnalyzer;
pub use rpm::LinuxRpmAnalyzer;

use crate::analyzer::json_util;
use serde_json::{Map, Value};

/// Infers a basic Linux tech stack from file paths inside a package (`.deb`
/// `data.tar*`, `.rpm` file list, or `.AppImage` listing).
pub(crate) fn detect_tech_stack_from_paths<'a>(
    paths: impl IntoIterator<Item = &'a str>,
) -> Map<String, Value> {
    let mut is_flutter = false;
    let mut is_electron = false;
    let mut is_qt = false;
    let mut is_gtk = false;
    let mut is_java = false;
    let mut native_libs: Vec<String> = Vec::new();

    for path in paths {
        let lower = path.to_ascii_lowercase();
        let file_name = path.rsplit('/').next().unwrap_or(path);
        let lower_name = file_name.to_ascii_lowercase();

        if lower_name.starts_with("libflutter_linux") && lower_name.contains(".so") {
            is_flutter = true;
        } else if lower.ends_with("app.asar")
            || lower_name == "libffmpeg.so" && lower.contains("electron")
        {
            is_electron = true;
        } else if lower_name.starts_with("libqt5core.so") || lower_name.starts_with("libqt6core.so")
        {
            is_qt = true;
        } else if lower_name.starts_with("libgtk-3.so") || lower_name.starts_with("libgtk-4.so") {
            is_gtk = true;
        } else if lower_name.ends_with(".jar") {
            is_java = true;
        }

        if (lower_name.ends_with(".so") || lower_name.contains(".so."))
            && !native_libs.iter().any(|existing| existing == file_name)
        {
            native_libs.push(file_name.to_string());
        }
    }

    native_libs.sort();

    let runtime = if is_flutter {
        "flutter"
    } else if is_electron {
        "electron"
    } else if is_qt {
        "qt"
    } else if is_java {
        "java"
    } else {
        "native"
    };

    let mut ui_toolkits = Vec::new();
    if is_qt {
        ui_toolkits.push("Qt".to_string());
    }
    if is_gtk {
        ui_toolkits.push("GTK".to_string());
    }

    let mut stack = Map::new();
    stack.insert("runtime".to_string(), Value::String(runtime.to_string()));
    json_util::insert_text_array(&mut stack, "uiToolkits", Some(ui_toolkits));
    json_util::insert_text_array(&mut stack, "nativeLibraries", Some(native_libs));
    stack
}
