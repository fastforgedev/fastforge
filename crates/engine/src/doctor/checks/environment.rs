use crate::doctor::{CheckGroup, CheckItem, DoctorOptions, ProjectInfo};
use fastforge_core::{Platform, RuneBundleConfig, is_rune_project};
use std::path::Path;

/// Inspects the working directory for project markers and `.fastforge/config.yaml`.
pub fn check(options: &DoctorOptions) -> (ProjectInfo, CheckGroup) {
    let root = &options.cwd;
    let host = options.host_os.or_else(Platform::current);
    let builders = detect_builders(root);
    let platforms = detect_platforms(root);
    let rune_detected = detect_rune_project(root);

    let mut info = ProjectInfo {
        root: root.display().to_string(),
        builders: builders.clone(),
        platforms: platforms.iter().map(|p| p.as_str().to_string()).collect(),
        config_path: None,
        config_valid: None,
        configured_stores: Vec::new(),
    };

    let mut items = Vec::new();

    if builders.is_empty() {
        items.push(CheckItem::ok(
            "project",
            "No project detected in current directory",
        ));
    } else {
        let builder_labels: Vec<String> = builders
            .iter()
            .map(|b| {
                if b == "cargo" && rune_detected {
                    "cargo (Rune)".to_string()
                } else {
                    b.clone()
                }
            })
            .collect();
        let platforms_str = if info.platforms.is_empty() {
            String::new()
        } else {
            format!(" (platforms: {})", info.platforms.join(", "))
        };
        items.push(
            CheckItem::ok(
                "project",
                format!("{}{}", builder_labels.join(", "), platforms_str),
            )
            .with_path(Some(info.root.clone())),
        );
    }

    if rune_detected {
        items.push(rune_check_item(root, host));
    }

    let config_path = root.join(".fastforge").join("config.yaml");
    if config_path.is_file() {
        info.config_path = Some(config_path.display().to_string());
        match std::fs::read_to_string(&config_path) {
            Ok(content) => match serde_yaml::from_str::<serde_yaml::Value>(&content) {
                Ok(doc) => {
                    info.config_valid = Some(true);
                    let stores = extract_configured_stores(&doc);
                    info.configured_stores = stores.clone();
                    let summary = if stores.is_empty() {
                        ".fastforge/config.yaml (valid)".to_string()
                    } else {
                        format!(
                            ".fastforge/config.yaml (valid, stores: {})",
                            stores.join(", ")
                        )
                    };
                    items.push(
                        CheckItem::ok("config", summary)
                            .with_path(Some(config_path.display().to_string())),
                    );
                }
                Err(err) => {
                    info.config_valid = Some(false);
                    items.push(
                        CheckItem::error(
                            "config",
                            format!(".fastforge/config.yaml is invalid YAML: {}", err),
                        )
                        .with_path(Some(config_path.display().to_string()))
                        .with_hint("Fix YAML syntax errors in .fastforge/config.yaml"),
                    );
                }
            },
            Err(err) => {
                info.config_valid = Some(false);
                items.push(
                    CheckItem::error(
                        "config",
                        format!("Failed to read .fastforge/config.yaml: {}", err),
                    )
                    .with_path(Some(config_path.display().to_string())),
                );
            }
        }
    }

    (info, CheckGroup::new("environment", "Environment", items))
}

fn extract_configured_stores(doc: &serde_yaml::Value) -> Vec<String> {
    let mut stores = Vec::new();
    let Some(stores_map) = doc.get("stores").and_then(|v| v.as_mapping()) else {
        return stores;
    };
    for name in ["appstore", "appgallery", "googleplay", "msstore"] {
        if stores_map
            .get(serde_yaml::Value::String(name.to_string()))
            .is_some_and(|v| !v.is_null())
        {
            stores.push(name.to_string());
        }
    }
    stores
}

pub fn detect_rune_project(root: &Path) -> bool {
    is_rune_project(root)
}

fn rune_check_item(root: &Path, host: Option<Platform>) -> CheckItem {
    let rune_toml = root.join("rune.toml");
    let cargo_toml = root.join("Cargo.toml");
    let has_rune_toml = rune_toml.is_file();
    let (_, cargo_bundle) = RuneBundleConfig::inspect_cargo_manifest_file(&cargo_toml);
    let has_cargo_bundle = !cargo_bundle.is_empty();
    let bundle = RuneBundleConfig::load_from_dir(root);

    let summary = match (has_rune_toml, has_cargo_bundle) {
        (true, true) => {
            "Rune project detected (rune.toml + Cargo.toml [package.metadata.rune.bundle])"
        }
        (true, false) => "Rune project detected (rune.toml)",
        (false, true) => "Rune project detected (Cargo.toml [package.metadata.rune.bundle])",
        (false, false) => "Rune project detected (Cargo.toml)",
    };

    let path = if has_rune_toml {
        Some(rune_toml.display().to_string())
    } else if cargo_toml.is_file() {
        Some(cargo_toml.display().to_string())
    } else {
        None
    };

    let mut details = Vec::new();
    if let Some(name) = &bundle.name {
        details.push(format!("name: {name}"));
    }
    if let Some(id) = &bundle.id {
        details.push(format!("id: {id}"));
    }
    if let Some(icon) = &bundle.icon {
        details.push(format!("icon: {icon}"));
    }
    match &bundle.min_macos {
        Some(ver) => details.push(format!("min_macos: {ver} (configured)")),
        None => details.push(format!(
            "min_macos: {} (Rune default)",
            RuneBundleConfig::DEFAULT_MIN_MACOS
        )),
    }
    if let Some(resources) = &bundle.resources
        && !resources.is_empty()
    {
        details.push(format!("resources: {} entries", resources.len()));
    }

    let mut item = CheckItem::ok("rune", summary)
        .with_path(path)
        .with_details(details);

    match host {
        Some(Platform::Linux) => {
            item = item.with_hint(
                "Rune renders via GPU (Wayland/X11/Vulkan, not GTK); ensure runtime libraries such as libxkbcommon and libwayland-client (plus Vulkan drivers) are available, and provide .fastforge/packaging/linux/deb/control (or override deb dependencies) if you do not want libgtk-3-0.",
            );
        }
        Some(Platform::Windows) => {
            item = item.with_hint(
                "Rune on Windows requires the MSVC toolchain (Visual Studio Build Tools with C++ and Windows SDK) or a MinGW toolchain with dlltool.",
            );
        }
        Some(Platform::MacOS) => {
            item = item.with_hint(
                "Rune uses Metal on macOS and defaults LSMinimumSystemVersion to 13.0 (override via min_macos in rune.toml or build-args.minimum-system-version).",
            );
        }
        _ => {}
    }

    item
}

pub fn detect_builders(root: &Path) -> Vec<String> {
    let mut builders = Vec::new();

    if root.join("pubspec.yaml").is_file() {
        builders.push("flutter".to_string());
    }
    if root.join("Cargo.toml").is_file() || root.join("rune.toml").is_file() {
        builders.push("cargo".to_string());
    }
    if root.join("go.mod").is_file() {
        builders.push("go".to_string());
    }
    if root.join("gradlew").is_file()
        || root.join("gradlew.bat").is_file()
        || root.join("build.gradle").is_file()
        || root.join("build.gradle.kts").is_file()
        || root.join("app/build.gradle").is_file()
        || root.join("app/build.gradle.kts").is_file()
    {
        builders.push("gradle".to_string());
    }

    let extensions: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.path()
                .extension()
                .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        })
        .collect();

    if extensions
        .iter()
        .any(|ext| matches!(ext.as_str(), "xcodeproj" | "xcworkspace"))
    {
        builders.push("xcode".to_string());
    }
    if extensions
        .iter()
        .any(|ext| matches!(ext.as_str(), "csproj" | "fsproj" | "vbproj" | "sln"))
    {
        builders.push("dotnet".to_string());
    }

    builders
}

pub fn detect_platforms(root: &Path) -> Vec<Platform> {
    if root.join("pubspec.yaml").is_file() {
        return Platform::all()
            .iter()
            .copied()
            .filter(|p| root.join(p.as_str()).is_dir())
            .collect();
    }

    let mut platforms = Vec::new();
    let push_unique = |list: &mut Vec<Platform>, p: Platform| {
        if !list.contains(&p) {
            list.push(p);
        }
    };

    if root.join("gradlew").is_file()
        || root.join("app/build.gradle").is_file()
        || root.join("app/build.gradle.kts").is_file()
    {
        push_unique(&mut platforms, Platform::Android);
    }

    let extensions: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.path()
                .extension()
                .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        })
        .collect();

    if extensions
        .iter()
        .any(|ext| matches!(ext.as_str(), "xcodeproj" | "xcworkspace"))
    {
        push_unique(&mut platforms, Platform::IOS);
        push_unique(&mut platforms, Platform::MacOS);
    }
    if extensions
        .iter()
        .any(|ext| matches!(ext.as_str(), "csproj" | "fsproj" | "vbproj" | "sln"))
    {
        push_unique(&mut platforms, Platform::Windows);
    }
    if root.join("Cargo.toml").is_file()
        || root.join("rune.toml").is_file()
        || root.join("go.mod").is_file()
    {
        push_unique(&mut platforms, Platform::MacOS);
        push_unique(&mut platforms, Platform::Windows);
        push_unique(&mut platforms, Platform::Linux);
    }

    platforms
}
