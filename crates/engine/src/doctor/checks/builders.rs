use crate::analyzer::android::sdk;
use crate::builder::FlutterCommand;
use crate::doctor::probe::{clean_version_line, find_executable, probe_version};
use crate::doctor::{CheckGroup, CheckItem, DoctorOptions, ProjectInfo};
use fastforge_core::Platform;
use std::path::Path;

const ALL_BUILDERS: &[&str] = &["flutter", "xcode", "gradle", "cargo", "go", "dotnet"];

pub fn check(
    options: &DoctorOptions,
    project: &ProjectInfo,
    host: Option<Platform>,
) -> Option<CheckGroup> {
    let explicit = !options.builders.is_empty();
    let selected = select_builders(options, project, host);
    if selected.is_empty() {
        return None;
    }

    let mut items = Vec::new();
    for builder in selected {
        match builder.as_str() {
            "flutter" => items.push(check_flutter(explicit)),
            "xcode" => items.extend(check_xcode(host, explicit)),
            "gradle" => items.extend(check_gradle(&options.cwd, explicit)),
            "cargo" => items.push(check_cargo(explicit)),
            "go" => items.push(check_go(explicit)),
            "dotnet" => items.push(check_dotnet(explicit)),
            other => {
                items.push(
                    CheckItem::error(other, format!("Unknown builder `{}`", other))
                        .with_hint(format!("Supported builders: {}", ALL_BUILDERS.join(", "))),
                );
            }
        }
    }

    if items.is_empty() {
        None
    } else {
        Some(CheckGroup::new("builders", "Builders", items))
    }
}

fn select_builders(
    options: &DoctorOptions,
    project: &ProjectInfo,
    host: Option<Platform>,
) -> Vec<String> {
    if !options.builders.is_empty() {
        return options
            .builders
            .iter()
            .map(|b| b.trim().to_ascii_lowercase())
            .filter(|b| !b.is_empty())
            .collect();
    }

    if options.all {
        return ALL_BUILDERS.iter().map(|s| s.to_string()).collect();
    }

    let mut selected = project.builders.clone();
    let push_unique = |list: &mut Vec<String>, name: &str| {
        if !list.iter().any(|b| b == name) {
            list.push(name.to_string());
        }
    };

    // Include host-relevant builders when project implies those platforms.
    if host == Some(Platform::MacOS)
        && (project.platforms.iter().any(|p| p == "macos" || p == "ios") || selected.is_empty())
    {
        push_unique(&mut selected, "xcode");
    }
    if project.platforms.iter().any(|p| p == "android") {
        push_unique(&mut selected, "gradle");
    }

    // If running outside a recognized project, check the most common toolchains
    // on the current host so `fastforge doctor` is still useful out of the box.
    if project.builders.is_empty() {
        push_unique(&mut selected, "flutter");
        push_unique(&mut selected, "cargo");
        push_unique(&mut selected, "go");
        if host == Some(Platform::Windows) {
            push_unique(&mut selected, "dotnet");
        }
    }

    selected
}

fn missing_item(name: &str, summary: &str, hint: &str, required: bool) -> CheckItem {
    let item = if required {
        CheckItem::error(name, summary)
    } else {
        CheckItem::warn(name, summary)
    };
    item.with_hint(hint)
}

fn check_flutter(required: bool) -> CheckItem {
    let flutter = FlutterCommand::new(None);
    let executable = match flutter.base_command() {
        Ok(cmd) => {
            let prog = cmd.get_program().to_string_lossy().to_string();
            find_executable(&prog)
        }
        Err(err) => {
            return missing_item(
                "flutter",
                &format!("flutter unavailable ({})", err),
                "Install Flutter SDK (https://docs.flutter.dev/get-started/install) or check FLUTTER_ROOT",
                required,
            );
        }
    };

    match executable {
        Some(path) => {
            let version = flutter
                .version()
                .ok()
                .and_then(|v| v.flutter_version)
                .or_else(|| probe_version(&path, &["--version"]).map(|s| clean_version_line(&s)));
            let summary = match &version {
                Some(v) => format!("flutter {}", v),
                None => "flutter found".to_string(),
            };
            CheckItem::ok("flutter", summary)
                .with_version(version)
                .with_path(Some(path.display().to_string()))
        }
        None => missing_item(
            "flutter",
            "flutter not found in PATH",
            "Install Flutter SDK (https://docs.flutter.dev/get-started/install) and add `flutter/bin` to PATH",
            required,
        ),
    }
}

fn check_xcode(host: Option<Platform>, required: bool) -> Vec<CheckItem> {
    if host != Some(Platform::MacOS) {
        // Non-macOS hosts may use crossxcodebuild.
        let cross_env = std::env::var("CROSSXCODEBUILD_PATH")
            .ok()
            .or_else(|| std::env::var("CROSSXCODEBUILD").ok());
        let cross_path = cross_env
            .as_deref()
            .and_then(find_executable)
            .or_else(|| find_executable("crossxcodebuild"));
        return match cross_path {
            Some(path) => {
                let version = probe_version(&path, &["--version"]).map(|s| clean_version_line(&s));
                let summary = match &version {
                    Some(v) => format!("crossxcodebuild ({})", v),
                    None => "crossxcodebuild found".to_string(),
                };
                vec![
                    CheckItem::ok("xcode", summary)
                        .with_version(version)
                        .with_path(Some(path.display().to_string())),
                ]
            }
            None => vec![missing_item(
                "xcode",
                "xcodebuild requires macOS (and crossxcodebuild not found)",
                "Run Xcode builds on macOS, or install crossxcodebuild and set CROSSXCODEBUILD_PATH",
                required,
            )],
        };
    }

    let mut items = Vec::new();
    match find_executable("xcodebuild") {
        Some(path) => {
            let version = probe_version(&path, &["-version"]).map(|s| clean_version_line(&s));
            let summary = match &version {
                Some(v) => v.clone(),
                None => "xcodebuild found".to_string(),
            };
            let mut details = Vec::new();
            for helper in ["xcrun", "codesign", "sips", "iconutil"] {
                if let Some(p) = find_executable(helper) {
                    details.push(format!("{}: {}", helper, p.display()));
                }
            }
            items.push(
                CheckItem::ok("xcodebuild", summary)
                    .with_version(version)
                    .with_path(Some(path.display().to_string()))
                    .with_details(details),
            );
        }
        None => {
            items.push(missing_item(
                "xcodebuild",
                "xcodebuild not found",
                "Install Xcode from the Mac App Store and run `xcode-select --install`",
                required,
            ));
        }
    }
    items
}

fn check_gradle(cwd: &Path, required: bool) -> Vec<CheckItem> {
    let mut items = Vec::new();

    // Android SDK
    match sdk::sdk_root() {
        Some(root) if root.is_dir() => {
            items.push(
                CheckItem::ok("android-sdk", format!("Android SDK ({})", root.display()))
                    .with_path(Some(root.display().to_string())),
            );
        }
        Some(root) => {
            items.push(missing_item(
                "android-sdk",
                &format!(
                    "ANDROID_HOME/ANDROID_SDK_ROOT points to missing directory: {}",
                    root.display()
                ),
                "Install Android SDK and point ANDROID_HOME to a valid directory",
                required,
            ));
        }
        None => {
            items.push(missing_item(
                "android-sdk",
                "ANDROID_HOME / ANDROID_SDK_ROOT is not set",
                "Set ANDROID_HOME to your Android SDK path",
                required,
            ));
        }
    }

    // Java
    match find_executable("java") {
        Some(path) => {
            let version = probe_version(&path, &["-version"]).map(|s| clean_version_line(&s));
            let summary = match &version {
                Some(v) => format!("java ({})", v),
                None => "java found".to_string(),
            };
            items.push(
                CheckItem::ok("java", summary)
                    .with_version(version)
                    .with_path(Some(path.display().to_string())),
            );
        }
        None => {
            items.push(missing_item(
                "java",
                "java not found in PATH",
                "Install a JDK (17+) and set JAVA_HOME / add `bin` to PATH",
                required,
            ));
        }
    }

    // Gradle wrapper or system gradle
    let wrapper_name = if cfg!(windows) {
        "gradlew.bat"
    } else {
        "gradlew"
    };
    let wrapper = cwd.join(wrapper_name);
    if wrapper.is_file() {
        items.push(
            CheckItem::ok("gradle", format!("Gradle wrapper ({})", wrapper_name))
                .with_path(Some(wrapper.display().to_string())),
        );
    } else if let Some(path) = find_executable("gradle") {
        let version = probe_version(&path, &["--version"]).map(|s| clean_version_line(&s));
        items.push(
            CheckItem::ok("gradle", "gradle found")
                .with_version(version)
                .with_path(Some(path.display().to_string())),
        );
    } else if required {
        items.push(missing_item(
            "gradle",
            "Neither gradlew nor gradle found",
            "Run inside a Gradle project with gradlew, or install Gradle and add it to PATH",
            true,
        ));
    }

    items
}

fn check_cargo(required: bool) -> CheckItem {
    match find_executable("cargo") {
        Some(path) => {
            let version = probe_version(&path, &["--version"]).map(|s| clean_version_line(&s));
            let summary = version.clone().unwrap_or_else(|| "cargo found".to_string());
            let mut details = Vec::new();
            if let Some(rustc) = find_executable("rustc") {
                let rv = probe_version(&rustc, &["--version"]).unwrap_or_default();
                details.push(format!("rustc: {} ({})", rv, rustc.display()));
            }
            CheckItem::ok("cargo", summary)
                .with_version(version)
                .with_path(Some(path.display().to_string()))
                .with_details(details)
        }
        None => missing_item(
            "cargo",
            "cargo not found in PATH",
            "Install Rust toolchain via https://rustup.rs",
            required,
        ),
    }
}

fn check_go(required: bool) -> CheckItem {
    match find_executable("go") {
        Some(path) => {
            let version = probe_version(&path, &["version"]).map(|s| clean_version_line(&s));
            let summary = version.clone().unwrap_or_else(|| "go found".to_string());
            CheckItem::ok("go", summary)
                .with_version(version)
                .with_path(Some(path.display().to_string()))
        }
        None => missing_item(
            "go",
            "go not found in PATH",
            "Install Go from https://go.dev/dl/",
            required,
        ),
    }
}

fn check_dotnet(required: bool) -> CheckItem {
    match find_executable("dotnet") {
        Some(path) => {
            let version = probe_version(&path, &["--version"]).map(|s| clean_version_line(&s));
            let summary = match &version {
                Some(v) => format!("dotnet {}", v),
                None => "dotnet found".to_string(),
            };
            CheckItem::ok("dotnet", summary)
                .with_version(version)
                .with_path(Some(path.display().to_string()))
        }
        None => missing_item(
            "dotnet",
            "dotnet not found in PATH",
            "Install .NET SDK from https://dotnet.microsoft.com/download",
            required,
        ),
    }
}
