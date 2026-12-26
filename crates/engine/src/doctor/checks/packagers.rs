use crate::doctor::probe::{find_executable, probe_success};
use crate::doctor::{CheckGroup, CheckItem, DoctorOptions, ProjectInfo};
use crate::packager::windows::exe::{INNO_SETUP_ENV_VAR, resolve_iscc_path};
use crate::packager::windows::msi::{WIX_PATH_ENV_VAR, resolve_wix_path};
use crate::packager::windows::msix::find_windows_sdk_tool;
use crate::packager::windows::nsis::{NSIS_PATH_ENV_VAR, resolve_makensis_path};
use fastforge_core::Platform;
use std::path::PathBuf;

pub fn check(
    options: &DoctorOptions,
    project: &ProjectInfo,
    host: Option<Platform>,
) -> Vec<CheckGroup> {
    let explicit_targets: Vec<String> = options
        .targets
        .iter()
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();

    let platforms = select_platforms(options, project, host, &explicit_targets);
    let mut groups = Vec::new();

    for platform in platforms {
        let targets = targets_for_platform(platform, &explicit_targets);
        if targets.is_empty() {
            continue;
        }
        let required = !explicit_targets.is_empty();
        let mut items = Vec::new();
        for target in &targets {
            items.push(check_target(platform, target, host, required));
        }

        // Add notarization hint on macOS when checking dmg/pkg or default macOS suite.
        if platform == Platform::MacOS
            && host == Some(Platform::MacOS)
            && (explicit_targets.is_empty()
                || targets.iter().any(|t| matches!(t.as_str(), "dmg" | "pkg")))
        {
            items.push(check_macos_notarization());
        }

        groups.push(CheckGroup::new(
            format!("packagers-{}", platform.as_str()),
            format!("Packagers ({})", platform.as_str()),
            items,
        ));
    }

    // Report any unknown targets explicitly requested by the user.
    let unknown: Vec<&String> = explicit_targets
        .iter()
        .filter(|t| target_platforms(t).is_empty())
        .collect();
    if !unknown.is_empty() {
        let items = unknown
            .into_iter()
            .map(|t| {
                CheckItem::error(t, format!("Unknown package target `{}`", t)).with_hint(
                    "Supported targets: dmg, pkg, exe, msi, nsis, msix, deb, rpm, appimage, flatpak, pacman, nix, apk, aab, ipa, hap, app, zip, tar.gz, direct",
                )
            })
            .collect();
        groups.push(CheckGroup::new("packagers-unknown", "Packagers", items));
    }

    groups
}

fn select_platforms(
    options: &DoctorOptions,
    project: &ProjectInfo,
    host: Option<Platform>,
    explicit_targets: &[String],
) -> Vec<Platform> {
    if !options.platforms.is_empty() {
        return options.platforms.clone();
    }

    if !explicit_targets.is_empty() {
        let mut result = Vec::new();
        for target in explicit_targets {
            let candidates = target_platforms(target);
            // For ambiguous targets (zip, tar.gz, direct), prefer the host platform.
            if candidates.len() > 1 {
                if let Some(h) = host
                    && candidates.contains(&h)
                    && !result.contains(&h)
                {
                    result.push(h);
                }
            } else if let Some(&p) = candidates.first()
                && !result.contains(&p)
            {
                result.push(p);
            }
        }
        return result;
    }

    if options.all {
        if let Some(h) = host {
            return vec![h];
        }
        return Vec::new();
    }

    // Default: check the host desktop platform (if supported).
    let mut selected = Vec::new();
    if let Some(h) = host {
        selected.push(h);
    }
    // If project explicitly has android/ios/web/ohos, those are pure-Rust packagers
    // (no extra CLI beyond builders/analyzers), so keep default output focused on host.
    let _ = project;
    selected
}

fn target_platforms(target: &str) -> &'static [Platform] {
    match target {
        "aab" | "apk" => &[Platform::Android],
        "ipa" => &[Platform::IOS],
        "appimage" | "deb" | "flatpak" | "nix" | "pacman" | "rpm" => &[Platform::Linux],
        "dmg" | "pkg" => &[Platform::MacOS],
        "app" | "hap" => &[Platform::Ohos],
        "exe" | "msi" | "msix" | "nsis" => &[Platform::Windows],
        "zip" | "tar.gz" => &[
            Platform::Linux,
            Platform::MacOS,
            Platform::Web,
            Platform::Windows,
        ],
        "direct" => &[Platform::Linux, Platform::Web, Platform::Windows],
        _ => &[],
    }
}

fn targets_for_platform(platform: Platform, explicit_targets: &[String]) -> Vec<String> {
    if !explicit_targets.is_empty() {
        return explicit_targets
            .iter()
            .filter(|t| target_platforms(t).contains(&platform))
            .cloned()
            .collect();
    }
    match platform {
        Platform::MacOS => vec!["dmg".into(), "pkg".into(), "zip".into()],
        Platform::Windows => vec![
            "exe".into(),
            "msi".into(),
            "nsis".into(),
            "msix".into(),
            "zip".into(),
        ],
        Platform::Linux => vec![
            "deb".into(),
            "rpm".into(),
            "appimage".into(),
            "flatpak".into(),
            "pacman".into(),
            "nix".into(),
        ],
        Platform::Android => vec!["apk".into(), "aab".into()],
        Platform::IOS => vec!["ipa".into()],
        Platform::Ohos => vec!["hap".into(), "app".into()],
        Platform::Web => vec!["zip".into(), "direct".into()],
    }
}

fn missing(name: &str, summary: &str, hint: &str, required: bool) -> CheckItem {
    let item = if required {
        CheckItem::error(name, summary)
    } else {
        CheckItem::warn(name, summary)
    };
    item.with_hint(hint)
}

fn check_target(
    platform: Platform,
    target: &str,
    host: Option<Platform>,
    required: bool,
) -> CheckItem {
    match (platform, target) {
        // --- macOS ---
        (Platform::MacOS, "dmg") => {
            if host != Some(Platform::MacOS) {
                return missing(
                    "dmg",
                    "dmg packaging requires a macOS host",
                    "Run on macOS to create .dmg disk images",
                    required,
                );
            }
            check_tool_set(
                "dmg",
                &["hdiutil", "plutil"],
                &["codesign"],
                "Install macOS Command Line Tools (`xcode-select --install`)",
                required,
            )
        }
        (Platform::MacOS, "pkg") => {
            if host != Some(Platform::MacOS) {
                return missing(
                    "pkg",
                    "pkg packaging requires a macOS host",
                    "Run on macOS to create .pkg installers",
                    required,
                );
            }
            check_macos_pkg(required)
        }
        (Platform::MacOS, "zip") => check_tool_set(
            "zip",
            &["7z"],
            &[],
            "Install 7-Zip (e.g. `brew install p7zip` or `brew install sevenzip`)",
            required,
        ),

        // --- Windows ---
        (Platform::Windows, "exe") => {
            if host != Some(Platform::Windows) {
                return missing(
                    "exe",
                    "exe (Inno Setup) packaging requires a Windows host",
                    "Run on Windows with Inno Setup 6 installed",
                    required,
                );
            }
            check_windows_exe(required)
        }
        (Platform::Windows, "msi") => {
            if host != Some(Platform::Windows) {
                return missing(
                    "msi",
                    "msi (WiX Toolset) packaging requires a Windows host",
                    "Run on Windows with WiX Toolset v4+ installed (`dotnet tool install --global wix`)",
                    required,
                );
            }
            check_windows_msi(required)
        }
        (Platform::Windows, "nsis") => check_windows_nsis(required),
        (Platform::Windows, "msix") => {
            if host != Some(Platform::Windows) {
                return missing(
                    "msix",
                    "msix packaging requires a Windows host",
                    "Run on Windows with Windows SDK (makeappx, signtool) installed",
                    required,
                );
            }
            check_windows_msix(required)
        }

        // --- Linux ---
        (Platform::Linux, "deb") => check_tool_set(
            "deb",
            &["dpkg-deb"],
            &["dpkg-shlibdeps", "strip"],
            "Install dpkg (`sudo apt-get install dpkg dpkg-dev`)",
            required,
        ),
        (Platform::Linux, "rpm") => check_tool_set(
            "rpm",
            &["rpmbuild"],
            &["patchelf", "strip"],
            "Install rpm-build (`sudo dnf install rpm-build` or `sudo apt-get install rpm`)",
            required,
        ),
        (Platform::Linux, "appimage") => check_tool_set(
            "appimage",
            &["appimagetool", "ldd"],
            &["locate"],
            "Install appimagetool from https://github.com/AppImage/appimagetool/releases and add it to PATH",
            required,
        ),
        (Platform::Linux, "flatpak") => check_tool_set(
            "flatpak",
            &["flatpak", "flatpak-builder"],
            &[],
            "Install flatpak and flatpak-builder (`sudo apt-get install flatpak flatpak-builder`)",
            required,
        ),
        (Platform::Linux, "pacman") => check_tool_set(
            "pacman",
            &["bsdtar"],
            &[],
            "Install libarchive (`sudo pacman -S libarchive` or `sudo apt-get install libarchive-tools`)",
            required,
        ),
        (Platform::Linux, "nix") => {
            let found = find_executable("nix-build").or_else(|| find_executable("nix"));
            match found {
                Some(path) => CheckItem::ok("nix", "default.nix generator ready (nix available)")
                    .with_path(Some(path.display().to_string())),
                None => CheckItem::ok(
                    "nix",
                    "default.nix generator built-in (install Nix to run `nix-build`)",
                ),
            }
        }

        // --- Built-in / pure-Rust packagers ---
        (_, "zip" | "tar.gz" | "direct" | "apk" | "aab" | "ipa" | "hap" | "app") => {
            CheckItem::ok(target, "built-in (no external packaging tools required)")
        }
        (_, other) => CheckItem::error(other, format!("Unsupported target `{}`", other)),
    }
}

fn check_tool_set(
    name: &str,
    required_tools: &[&str],
    optional_tools: &[&str],
    hint: &str,
    required: bool,
) -> CheckItem {
    let mut found_req = Vec::new();
    let mut missing_req = Vec::new();
    let mut details = Vec::new();

    for &tool in required_tools {
        match find_executable(tool) {
            Some(path) => {
                found_req.push(tool);
                details.push(format!("{}: {}", tool, path.display()));
            }
            None => missing_req.push(tool),
        }
    }

    let mut missing_opt = Vec::new();
    for &tool in optional_tools {
        match find_executable(tool) {
            Some(path) => details.push(format!("{} (optional): {}", tool, path.display())),
            None => missing_opt.push(tool),
        }
    }

    if !missing_req.is_empty() {
        return missing(
            name,
            &format!("{} not found", missing_req.join(", ")),
            hint,
            required,
        )
        .with_details(details);
    }

    let mut summary = found_req.join(", ");
    if !missing_opt.is_empty() {
        summary.push_str(&format!(" (optional missing: {})", missing_opt.join(", ")));
    }
    CheckItem::ok(name, summary).with_details(details)
}

fn check_macos_pkg(required: bool) -> CheckItem {
    let mut details = Vec::new();
    let Some(xcrun) = find_executable("xcrun") else {
        return missing(
            "pkg",
            "xcrun not found",
            "Install Xcode Command Line Tools (`xcode-select --install`)",
            required,
        );
    };
    details.push(format!("xcrun: {}", xcrun.display()));

    let mut missing_tools = Vec::new();
    for sub in ["pkgbuild", "productbuild", "productsign"] {
        if probe_success(&xcrun, &["--find", sub]) {
            details.push(format!("xcrun {} available", sub));
        } else {
            missing_tools.push(sub);
        }
    }
    match find_executable("pkgutil") {
        Some(p) => details.push(format!("pkgutil: {}", p.display())),
        None => missing_tools.push("pkgutil"),
    }

    if !missing_tools.is_empty() {
        return missing(
            "pkg",
            &format!("{} not found", missing_tools.join(", ")),
            "Install Xcode Command Line Tools (`xcode-select --install`)",
            required,
        )
        .with_details(details);
    }

    CheckItem::ok("pkg", "pkgbuild, productbuild, pkgutil, productsign").with_details(details)
}

fn check_macos_notarization() -> CheckItem {
    let mut details = Vec::new();
    let Some(xcrun) = find_executable("xcrun") else {
        return CheckItem::warn("notarization", "xcrun not found")
            .with_hint("Install Xcode Command Line Tools to enable notarization");
    };

    let has_notarytool = probe_success(&xcrun, &["--find", "notarytool"]);
    let has_stapler = probe_success(&xcrun, &["--find", "stapler"]);
    let has_ditto = find_executable("ditto").is_some();

    if !has_notarytool || !has_stapler || !has_ditto {
        let mut missing_list = Vec::new();
        if !has_notarytool {
            missing_list.push("notarytool");
        }
        if !has_stapler {
            missing_list.push("stapler");
        }
        if !has_ditto {
            missing_list.push("ditto");
        }
        return CheckItem::warn(
            "notarization",
            format!("{} not found", missing_list.join(", ")),
        )
        .with_hint("Install Xcode 13+ Command Line Tools for notarization");
    }

    let env_vars = [
        "APPLE_NOTARY_KEYCHAIN_PROFILE",
        "APPLE_ID",
        "APPLE_TEAM_ID",
        "APPLE_APP_SPECIFIC_PASSWORD",
    ];
    let set_vars: Vec<&str> = env_vars
        .iter()
        .copied()
        .filter(|k| std::env::var(k).is_ok_and(|v| !v.trim().is_empty()))
        .collect();
    if set_vars.is_empty() {
        details.push(
            "Notarization env vars not set (APPLE_NOTARY_KEYCHAIN_PROFILE or APPLE_ID/APPLE_TEAM_ID/APPLE_APP_SPECIFIC_PASSWORD)"
                .to_string(),
        );
    } else {
        details.push(format!("Configured env: {}", set_vars.join(", ")));
    }

    CheckItem::ok("notarization", "xcrun notarytool, stapler, ditto").with_details(details)
}

fn check_windows_exe(required: bool) -> CheckItem {
    let env_val = std::env::var(INNO_SETUP_ENV_VAR).ok();
    let resolved = resolve_iscc_path(env_val.as_deref());
    let path_candidate = PathBuf::from(&resolved);
    let found = if path_candidate.is_file() {
        Some(path_candidate)
    } else {
        find_executable(&resolved)
    };

    match found {
        Some(path) => {
            CheckItem::ok("exe", "iscc (Inno Setup)").with_path(Some(path.display().to_string()))
        }
        None => missing(
            "exe",
            "iscc (Inno Setup 6) not found",
            "Install Inno Setup 6 (https://jrsoftware.org/isinfo.php) or set INNO_SETUP_PATH",
            required,
        ),
    }
}

fn check_windows_msix(required: bool) -> CheckItem {
    let path_env = std::env::var_os("PATH");
    let makeappx = find_windows_sdk_tool("makeappx", path_env.as_deref());
    let signtool = find_windows_sdk_tool("signtool", path_env.as_deref());

    let mut details = Vec::new();
    let mut missing_tools = Vec::new();
    match makeappx {
        Some(p) => details.push(format!("makeappx: {}", p.display())),
        None => missing_tools.push("makeappx"),
    }
    match signtool {
        Some(p) => details.push(format!("signtool: {}", p.display())),
        None => missing_tools.push("signtool"),
    }

    if !missing_tools.is_empty() {
        return missing(
            "msix",
            &format!("{} not found", missing_tools.join(", ")),
            "Install the Windows 10/11 SDK or run from a Visual Studio Developer Prompt",
            required,
        )
        .with_details(details);
    }

    CheckItem::ok("msix", "makeappx, signtool").with_details(details)
}

fn check_windows_msi(required: bool) -> CheckItem {
    let env_val = std::env::var(WIX_PATH_ENV_VAR).ok();
    let resolved = resolve_wix_path(env_val.as_deref());
    let path_candidate = PathBuf::from(&resolved);
    let found = if path_candidate.is_file() {
        Some(path_candidate)
    } else {
        find_executable(&resolved)
    };

    match found {
        Some(path) => {
            CheckItem::ok("msi", "wix (WiX Toolset)").with_path(Some(path.display().to_string()))
        }
        None => missing(
            "msi",
            "wix (WiX Toolset v4+) not found",
            "Install WiX Toolset (`dotnet tool install --global wix`) or set WIX_PATH",
            required,
        ),
    }
}

fn check_windows_nsis(required: bool) -> CheckItem {
    let env_val = std::env::var(NSIS_PATH_ENV_VAR)
        .ok()
        .or_else(|| std::env::var("MAKENSIS_PATH").ok());
    let resolved = resolve_makensis_path(env_val.as_deref());
    let path_candidate = PathBuf::from(&resolved);
    let found = if path_candidate.is_file() {
        Some(path_candidate)
    } else {
        find_executable(&resolved)
    };

    match found {
        Some(path) => {
            CheckItem::ok("nsis", "makensis (NSIS)").with_path(Some(path.display().to_string()))
        }
        None => missing(
            "nsis",
            "makensis (NSIS) not found",
            "Install NSIS (https://nsis.sourceforge.io/) or set NSIS_PATH",
            required,
        ),
    }
}
