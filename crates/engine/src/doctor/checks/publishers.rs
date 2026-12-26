use crate::doctor::probe::{clean_version_line, find_executable, probe_version};
use crate::doctor::{CheckGroup, CheckItem, DoctorOptions, ProjectInfo};
use fastforge_core::Platform;
use std::path::Path;

const ALL_CLI_PUBLISHERS: &[&str] = &[
    "appstore",
    "firebase",
    "firebase_hosting",
    "vercel",
    "aur",
    "apt",
    "pacman",
];

pub fn check(
    options: &DoctorOptions,
    project: &ProjectInfo,
    host: Option<Platform>,
) -> Option<CheckGroup> {
    let explicit = !options.publishers.is_empty();
    let selected = select_publishers(options, project);
    if selected.is_empty() {
        return None;
    }

    let mut items = Vec::new();
    for publisher in selected {
        match publisher.as_str() {
            "appstore" => items.push(check_appstore(host, explicit)),
            "firebase" | "firebase_hosting" => items.push(check_cli_publisher(
                &publisher,
                "firebase",
                &["--version"],
                "Install Firebase CLI (`npm install -g firebase-tools`)",
                explicit,
            )),
            "vercel" => items.push(check_cli_publisher(
                "vercel",
                "vercel",
                &["--version"],
                "Install Vercel CLI (`npm install -g vercel`)",
                explicit,
            )),
            "aur" => items.push(check_tool_pair(
                "aur",
                &["git", "bsdtar"],
                "Install `git` and `bsdtar` (libarchive) to publish AUR packages",
                explicit,
            )),
            "apt" => items.push(check_tool_pair(
                "apt",
                &["dpkg-deb", "gpg"],
                "Install `dpkg-deb` and `gpg` to publish APT repositories",
                explicit,
            )),
            "pacman" => items.push(check_tool_pair(
                "pacman",
                &["repo-add", "gpg"],
                "Install `pacman` (repo-add) and `gpg` to publish Pacman repositories",
                explicit,
            )),
            "appgallery" => items.push(check_env_publisher(
                "appgallery",
                &[
                    ("APPGALLERY_CLIENT_ID", "Client ID"),
                    ("APPGALLERY_CLIENT_SECRET", "Client Secret"),
                ],
                "Configure AppGallery Connect credentials in `.fastforge/config.yaml` or env vars",
                explicit,
            )),
            "googleplay" | "playstore" => items.push(check_env_publisher(
                &publisher,
                &[("GOOGLE_PLAY_CREDENTIALS_FILE", "Service Account JSON")],
                "Configure Google Play credentials in `.fastforge/config.yaml` or GOOGLE_PLAY_CREDENTIALS_FILE",
                explicit,
            )),
            "msstore" => items.push(check_msstore(explicit)),
            "github" => items.push(check_env_publisher(
                "github",
                &[("GITHUB_TOKEN", "GitHub Token")],
                "Set GITHUB_TOKEN to publish releases to GitHub",
                explicit,
            )),
            "winget" => items.push(check_git_or_token_publisher(
                "winget",
                "WINGET_GITHUB_TOKEN",
                "Set WINGET_GITHUB_TOKEN (or GITHUB_TOKEN) for GitHub WinGet PR/push, or install `git` to push via `git-url`",
                explicit,
            )),
            "scoop" => items.push(check_git_or_token_publisher(
                "scoop",
                "SCOOP_BUCKET_GITHUB_TOKEN",
                "Set SCOOP_BUCKET_GITHUB_TOKEN (or GITHUB_TOKEN) for GitHub Scoop bucket updates, or install `git` to push via `git-url`",
                explicit,
            )),
            "gitea" => items.push(check_env_publisher(
                "gitea",
                &[("GITEA_TOKEN", "Gitea Token")],
                "Set GITEA_TOKEN to publish releases to Gitea",
                explicit,
            )),
            "pgyer" => items.push(check_env_publisher(
                "pgyer",
                &[("PGYER_API_KEY", "Pgyer API Key")],
                "Set PGYER_API_KEY to publish to Pgyer",
                explicit,
            )),
            "fir" => items.push(check_env_publisher(
                "fir",
                &[("FIR_API_TOKEN", "fir.im API Token")],
                "Set FIR_API_TOKEN to publish to fir.im",
                explicit,
            )),
            other => {
                items.push(
                    CheckItem::error(other, format!("Unknown publisher `{}`", other)).with_hint(
                        "Supported publishers: appstore, appgallery, msstore, playstore, firebase, firebase_hosting, vercel, github, gitea, winget, scoop, aur, apt, pacman, pgyer, fir",
                    ),
                );
            }
        }
    }

    if items.is_empty() {
        None
    } else {
        Some(CheckGroup::new("publishers", "Publishers & Stores", items))
    }
}

fn select_publishers(options: &DoctorOptions, project: &ProjectInfo) -> Vec<String> {
    if !options.publishers.is_empty() {
        return options
            .publishers
            .iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
    }

    if options.all {
        return ALL_CLI_PUBLISHERS.iter().map(|s| s.to_string()).collect();
    }

    project.configured_stores.clone()
}

fn missing(name: &str, summary: &str, hint: &str, required: bool) -> CheckItem {
    let item = if required {
        CheckItem::error(name, summary)
    } else {
        CheckItem::warn(name, summary)
    };
    item.with_hint(hint)
}

fn check_appstore(host: Option<Platform>, required: bool) -> CheckItem {
    let mut details = Vec::new();
    let has_xcrun = if host == Some(Platform::MacOS) {
        if let Some(p) = find_executable("xcrun") {
            details.push(format!("xcrun: {}", p.display()));
            true
        } else {
            false
        }
    } else {
        false
    };

    // Check API key env vars without exposing secret values.
    let key_path = std::env::var("APP_STORE_CONNECT_KEY_PATH").ok();
    let has_key_id = std::env::var("APP_STORE_CONNECT_KEY_ID")
        .or_else(|_| std::env::var("FASTFORGE_APPSTORE_APIKEY"))
        .is_ok_and(|v| !v.trim().is_empty());
    let has_issuer = std::env::var("APP_STORE_CONNECT_ISSUER_ID")
        .or_else(|_| std::env::var("FASTFORGE_APPSTORE_APIISSUER"))
        .is_ok_and(|v| !v.trim().is_empty());

    if let Some(ref kp) = key_path {
        if Path::new(kp).is_file() {
            details.push(format!("APP_STORE_CONNECT_KEY_PATH: readable ({})", kp));
        } else {
            return CheckItem::error(
                "appstore",
                format!("APP_STORE_CONNECT_KEY_PATH does not exist: {}", kp),
            )
            .with_hint("Point APP_STORE_CONNECT_KEY_PATH to a valid .p8 private key file")
            .with_details(details);
        }
    }

    if host == Some(Platform::MacOS) && !has_xcrun {
        return missing(
            "appstore",
            "xcrun not found (required for App Store uploads)",
            "Install Xcode Command Line Tools (`xcode-select --install`)",
            required,
        );
    }

    if has_key_id && has_issuer {
        details.push("API key credentials detected in environment".to_string());
    }

    let summary = if has_xcrun {
        "xcrun available".to_string()
    } else {
        "API mode (xcrun upload requires macOS)".to_string()
    };
    CheckItem::ok("appstore", summary).with_details(details)
}

fn check_cli_publisher(
    name: &str,
    program: &str,
    version_args: &[&str],
    hint: &str,
    required: bool,
) -> CheckItem {
    match find_executable(program) {
        Some(path) => {
            let version = probe_version(&path, version_args).map(|s| clean_version_line(&s));
            let summary = match &version {
                Some(v) => format!("{} ({})", program, v),
                None => format!("{} found", program),
            };
            CheckItem::ok(name, summary)
                .with_version(version)
                .with_path(Some(path.display().to_string()))
        }
        None => missing(
            name,
            &format!("{} not found in PATH", program),
            hint,
            required,
        ),
    }
}

fn check_tool_pair(name: &str, tools: &[&str], hint: &str, required: bool) -> CheckItem {
    let mut details = Vec::new();
    let mut missing_tools = Vec::new();
    for &tool in tools {
        match find_executable(tool) {
            Some(p) => details.push(format!("{}: {}", tool, p.display())),
            None => missing_tools.push(tool),
        }
    }

    if !missing_tools.is_empty() {
        return missing(
            name,
            &format!("{} not found", missing_tools.join(", ")),
            hint,
            required,
        )
        .with_details(details);
    }

    CheckItem::ok(name, tools.join(", ")).with_details(details)
}

fn check_env_publisher(name: &str, vars: &[(&str, &str)], hint: &str, required: bool) -> CheckItem {
    let mut missing_vars = Vec::new();
    let mut present_vars = Vec::new();
    for &(var, _label) in vars {
        if std::env::var(var).is_ok_and(|v| !v.trim().is_empty()) {
            present_vars.push(var);
        } else {
            missing_vars.push(var);
        }
    }

    if !missing_vars.is_empty() {
        return missing(
            name,
            &format!("missing env: {}", missing_vars.join(", ")),
            hint,
            required,
        );
    }

    CheckItem::ok(
        name,
        format!("env configured ({})", present_vars.join(", ")),
    )
}

fn check_msstore(required: bool) -> CheckItem {
    if std::env::var("MICROSOFT_STORE_CREDENTIALS").is_ok_and(|v| !v.trim().is_empty()) {
        return CheckItem::ok("msstore", "env configured (MICROSOFT_STORE_CREDENTIALS)");
    }
    check_env_publisher(
        "msstore",
        &[
            ("MICROSOFT_STORE_TENANT_ID", "Tenant ID"),
            ("MICROSOFT_STORE_CLIENT_ID", "Client ID"),
            ("MICROSOFT_STORE_CLIENT_SECRET", "Client Secret"),
        ],
        "Configure Microsoft Store Entra ID credentials via MICROSOFT_STORE_TENANT_ID, MICROSOFT_STORE_CLIENT_ID, and MICROSOFT_STORE_CLIENT_SECRET (or MICROSOFT_STORE_CREDENTIALS)",
        required,
    )
}

fn check_git_or_token_publisher(
    name: &str,
    primary_env: &str,
    hint: &str,
    required: bool,
) -> CheckItem {
    let mut details = Vec::new();
    let has_primary = std::env::var(primary_env).is_ok_and(|v| !v.trim().is_empty());
    let has_github = std::env::var("GITHUB_TOKEN").is_ok_and(|v| !v.trim().is_empty());
    let git_path = find_executable("git");

    if has_primary {
        details.push(format!("{primary_env}: set"));
    }
    if has_github {
        details.push("GITHUB_TOKEN: set".to_string());
    }
    if let Some(ref p) = git_path {
        details.push(format!("git: {}", p.display()));
    }

    if has_primary {
        return CheckItem::ok(name, format!("env configured ({primary_env})"))
            .with_details(details);
    }
    if has_github {
        return CheckItem::ok(name, "env configured (GITHUB_TOKEN)").with_details(details);
    }
    if git_path.is_some() {
        return CheckItem::ok(
            name,
            format!("git available (use `git-url` or set {primary_env})"),
        )
        .with_details(details);
    }

    missing(
        name,
        &format!("missing {primary_env} / GITHUB_TOKEN and git not found"),
        hint,
        required,
    )
}
