use anyhow::{Result, anyhow};
use clap::{Args, ValueEnum};
use fastforge_engine::builder::Platform;
use fastforge_engine::doctor::{
    self, CheckGroup, CheckItem, CheckStatus, DoctorOptions, DoctorReport,
};
use std::io::{IsTerminal, Write};
use std::str::FromStr;

#[derive(Args, Debug)]
pub struct DoctorArgs {
    /// Target platform(s) to check (comma-separated or repeated).
    #[arg(short = 'p', long = "platform", value_delimiter = ',')]
    pub platforms: Vec<String>,
    /// Package target(s) to check (comma-separated or repeated, e.g. dmg,pkg).
    #[arg(short = 't', long = "targets", value_delimiter = ',')]
    pub targets: Vec<String>,
    /// Builder toolchain(s) to check (flutter, cargo, go, xcode, gradle, dotnet).
    #[arg(long = "builder", value_delimiter = ',')]
    pub builders: Vec<String>,
    /// Publisher toolchain(s) / credentials to check (appstore, firebase, vercel, ...).
    #[arg(long = "publisher", value_delimiter = ',')]
    pub publishers: Vec<String>,
    /// Check all supported toolchains on the current host instead of scoping to the project.
    #[arg(long = "all", default_value_t = false)]
    pub all: bool,
    /// Output format (text or json).
    #[arg(long = "format", value_enum)]
    pub format: Option<DoctorFormat>,
    /// Shorthand for `--format json`.
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
    /// Show resolved paths, environment details, and remediation hints.
    #[arg(short = 'v', long = "verbose", default_value_t = false)]
    pub verbose: bool,
    /// Exit with non-zero status when any warning is reported.
    #[arg(long = "strict", default_value_t = false)]
    pub strict: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum DoctorFormat {
    Text,
    Json,
}

pub async fn execute(args: &DoctorArgs) -> Result<()> {
    let options = build_options(args)?;
    let report = doctor::run(&options);
    let format = resolve_format(args);

    match format {
        DoctorFormat::Json => {
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        DoctorFormat::Text => {
            let use_color = should_use_color();
            print!("{}", render_text(&report, args.verbose, use_color));
        }
    }

    let _ = std::io::stdout().flush();

    if report.has_errors() || (args.strict && report.has_warnings()) {
        std::process::exit(1);
    }

    Ok(())
}

fn resolve_format(args: &DoctorArgs) -> DoctorFormat {
    if args.json {
        DoctorFormat::Json
    } else {
        args.format.unwrap_or(DoctorFormat::Text)
    }
}

fn build_options(args: &DoctorArgs) -> Result<DoctorOptions> {
    let mut platforms = Vec::new();
    for raw in &args.platforms {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let platform = Platform::from_str(trimmed)
            .map_err(|e| anyhow!("Invalid platform '{}': {}", trimmed, e))?;
        if !platforms.contains(&platform) {
            platforms.push(platform);
        }
    }

    Ok(DoctorOptions {
        fastforge_version: env!("FASTFORGE_BUILD_VERSION").to_string(),
        cwd: std::env::current_dir()?,
        platforms,
        targets: args.targets.clone(),
        builders: args.builders.clone(),
        publishers: args.publishers.clone(),
        all: args.all,
        host_os: Platform::current(),
    })
}

fn should_use_color() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

pub fn render_text(report: &DoctorReport, verbose: bool, color: bool) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Fastforge Doctor (fastforge {} • {}/{})\n",
        report.fastforge_version, report.os, report.arch
    ));

    for group in &report.groups {
        out.push('\n');
        render_group(&mut out, group, verbose, color);
    }

    out.push('\n');
    out.push_str(&format!(
        "Summary: {} passed, {} {}, {} {}\n",
        report.summary.passed,
        report.summary.warnings,
        if report.summary.warnings == 1 {
            "warning"
        } else {
            "warnings"
        },
        report.summary.errors,
        if report.summary.errors == 1 {
            "error"
        } else {
            "errors"
        },
    ));
    if !verbose {
        out.push_str("Run with `-v` for full paths and details.\n");
    }

    out
}

fn render_group(out: &mut String, group: &CheckGroup, verbose: bool, color: bool) {
    let badge = status_badge(group.status, color);
    out.push_str(&format!("{} {}\n", badge, group.title));
    for item in &group.items {
        render_item(out, item, verbose, color);
    }
}

fn render_item(out: &mut String, item: &CheckItem, verbose: bool, color: bool) {
    let icon = status_icon(item.status, color);
    out.push_str(&format!("    {} {}: {}\n", icon, item.name, item.summary));

    if let Some(hint) = &item.hint
        && (item.status != CheckStatus::Ok || verbose)
    {
        out.push_str(&format!("      → {}\n", hint));
    }

    if verbose {
        if let Some(path) = &item.path {
            out.push_str(&format!("      path: {}\n", path));
        }
        for detail in &item.details {
            out.push_str(&format!("      • {}\n", detail));
        }
    }
}

fn status_badge(status: CheckStatus, color: bool) -> &'static str {
    match (status, color) {
        (CheckStatus::Ok, true) => "\x1b[1;32m[✓]\x1b[0m",
        (CheckStatus::Warn, true) => "\x1b[1;33m[!]\x1b[0m",
        (CheckStatus::Error, true) => "\x1b[1;31m[✗]\x1b[0m",
        (CheckStatus::Ok, false) => "[✓]",
        (CheckStatus::Warn, false) => "[!]",
        (CheckStatus::Error, false) => "[✗]",
    }
}

fn status_icon(status: CheckStatus, color: bool) -> &'static str {
    match (status, color) {
        (CheckStatus::Ok, true) => "\x1b[32m✓\x1b[0m",
        (CheckStatus::Warn, true) => "\x1b[33m!\x1b[0m",
        (CheckStatus::Error, true) => "\x1b[31m✗\x1b[0m",
        (CheckStatus::Ok, false) => "✓",
        (CheckStatus::Warn, false) => "!",
        (CheckStatus::Error, false) => "✗",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use fastforge_engine::doctor::{DoctorSummary, ProjectInfo};

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        doctor: DoctorArgs,
    }

    #[test]
    fn parses_cli_flags_and_delimiters() {
        let parsed = TestCli::parse_from([
            "doctor",
            "--platform",
            "macos,android",
            "--targets",
            "dmg,pkg",
            "--builder",
            "flutter",
            "--publisher",
            "appstore,firebase",
            "--json",
            "--strict",
            "-v",
        ]);
        assert_eq!(parsed.doctor.platforms, vec!["macos", "android"]);
        assert_eq!(parsed.doctor.targets, vec!["dmg", "pkg"]);
        assert_eq!(parsed.doctor.builders, vec!["flutter"]);
        assert_eq!(parsed.doctor.publishers, vec!["appstore", "firebase"]);
        assert_eq!(resolve_format(&parsed.doctor), DoctorFormat::Json);
        assert!(parsed.doctor.strict);
        assert!(parsed.doctor.verbose);
    }

    #[test]
    fn renders_plain_text_report() {
        let report = DoctorReport {
            fastforge_version: "0.7.1".into(),
            os: "macos".into(),
            arch: "aarch64".into(),
            project: ProjectInfo::default(),
            groups: vec![CheckGroup::new(
                "packagers-macos",
                "Packagers (macos)",
                vec![
                    CheckItem::ok("dmg", "hdiutil, plutil")
                        .with_path(Some("/usr/bin/hdiutil".into())),
                    CheckItem::warn("zip", "7z not found").with_hint("brew install p7zip"),
                ],
            )],
            summary: DoctorSummary {
                passed: 1,
                warnings: 1,
                errors: 0,
            },
        };

        let text = render_text(&report, false, false);
        assert!(text.contains("Fastforge Doctor (fastforge 0.7.1 • macos/aarch64)"));
        assert!(text.contains("[!] Packagers (macos)"));
        assert!(text.contains("✓ dmg: hdiutil, plutil"));
        assert!(text.contains("! zip: 7z not found"));
        assert!(text.contains("→ brew install p7zip"));
        assert!(text.contains("Summary: 1 passed, 1 warning, 0 errors"));
        assert!(!text.contains("path: /usr/bin/hdiutil"));

        let verbose_text = render_text(&report, true, false);
        assert!(verbose_text.contains("path: /usr/bin/hdiutil"));
    }
}
