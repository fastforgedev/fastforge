use crate::analyzer::android::sdk;
use crate::doctor::probe::find_executable;
use crate::doctor::{CheckGroup, CheckItem, DoctorOptions, ProjectInfo};
use fastforge_core::Platform;
use std::path::PathBuf;

pub fn check(
    options: &DoctorOptions,
    project: &ProjectInfo,
    host: Option<Platform>,
) -> Option<CheckGroup> {
    let mut items = Vec::new();

    let check_android = options.all
        || options.platforms.contains(&Platform::Android)
        || (options.platforms.is_empty()
            && (project.platforms.iter().any(|p| p == "android") || sdk::sdk_root().is_some()));

    if check_android {
        items.push(check_android_aapt2());
        items.push(check_android_apksigner());
        if let Some(bundletool) = check_bundletool() {
            items.push(bundletool);
        }
    }

    let check_apple = host == Some(Platform::MacOS)
        && (options.all
            || options.platforms.contains(&Platform::MacOS)
            || options.platforms.contains(&Platform::IOS)
            || options.platforms.is_empty());

    if check_apple {
        items.push(check_apple_analyzers());
    }

    if items.is_empty() {
        None
    } else {
        Some(CheckGroup::new("analyzers", "Analyzers", items))
    }
}

fn check_android_aapt2() -> CheckItem {
    match sdk::build_tool("aapt2") {
        Some(path) => {
            let rev = path
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string());
            let summary = match &rev {
                Some(r) => format!("aapt2 (build-tools {})", r),
                None => "aapt2 found".to_string(),
            };
            CheckItem::ok("aapt2", summary)
                .with_version(rev)
                .with_path(Some(path.display().to_string()))
        }
        None => CheckItem::warn("aapt2", "aapt2 not found in Android build-tools").with_hint(
            "Set ANDROID_HOME and install Android SDK Build-Tools to analyze APK/AAB artifacts",
        ),
    }
}

fn check_android_apksigner() -> CheckItem {
    match sdk::build_tool("apksigner") {
        Some(path) => {
            let rev = path
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string());
            let summary = match &rev {
                Some(r) => format!("apksigner (build-tools {})", r),
                None => "apksigner found".to_string(),
            };
            CheckItem::ok("apksigner", summary)
                .with_version(rev)
                .with_path(Some(path.display().to_string()))
        }
        None => CheckItem::warn(
            "apksigner",
            "apksigner not found (optional, used for APK signature details)",
        )
        .with_hint("Install Android SDK Build-Tools under ANDROID_HOME"),
    }
}

fn check_bundletool() -> Option<CheckItem> {
    if let Ok(env_path) = std::env::var("BUNDLETOOL")
        && !env_path.trim().is_empty()
    {
        let p = PathBuf::from(&env_path);
        if p.is_file() {
            return Some(
                CheckItem::ok("bundletool", "BUNDLETOOL configured")
                    .with_path(Some(p.display().to_string())),
            );
        }
        return Some(
            CheckItem::warn(
                "bundletool",
                format!("BUNDLETOOL points to missing file: {}", env_path),
            )
            .with_hint("Point BUNDLETOOL to a valid bundletool jar/executable"),
        );
    }

    find_executable("bundletool").map(|p| {
        CheckItem::ok("bundletool", "bundletool found").with_path(Some(p.display().to_string()))
    })
}

fn check_apple_analyzers() -> CheckItem {
    let tools = ["codesign", "spctl", "hdiutil"];
    let mut details = Vec::new();
    let mut missing = Vec::new();

    for tool in tools {
        match find_executable(tool) {
            Some(p) => details.push(format!("{}: {}", tool, p.display())),
            None => missing.push(tool),
        }
    }

    if !missing.is_empty() {
        return CheckItem::warn("apple-tools", format!("{} not found", missing.join(", ")))
            .with_hint("Install Xcode Command Line Tools (`xcode-select --install`)")
            .with_details(details);
    }

    CheckItem::ok("apple-tools", "codesign, spctl, hdiutil").with_details(details)
}
