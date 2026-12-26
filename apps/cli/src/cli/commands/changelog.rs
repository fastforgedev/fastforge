use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono::Utc;
use clap::{Args, ValueEnum};
use fastforge_core::{
    ChangelogFormat, ChangelogLang, ChangelogOptions, GeneratedChangelog, collect_git_commits,
    detect_origin_repo, detect_previous_tag, generate_changelog, prepend_changelog_file,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum OutputFormatArg {
    Markdown,
    Plain,
    Appstore,
    Googleplay,
    Appgallery,
    Json,
}

impl From<OutputFormatArg> for ChangelogFormat {
    fn from(value: OutputFormatArg) -> Self {
        match value {
            OutputFormatArg::Markdown => Self::Markdown,
            OutputFormatArg::Plain => Self::Plain,
            OutputFormatArg::Appstore => Self::Appstore,
            OutputFormatArg::Googleplay => Self::Googleplay,
            OutputFormatArg::Appgallery => Self::Appgallery,
            OutputFormatArg::Json => Self::Json,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum LangArg {
    En,
    #[value(name = "zh-Hans", alias = "zh", alias = "zh-CN")]
    ZhHans,
}

impl From<LangArg> for ChangelogLang {
    fn from(value: LangArg) -> Self {
        match value {
            LangArg::En => Self::En,
            LangArg::ZhHans => Self::ZhHans,
        }
    }
}

#[derive(Args, Debug)]
pub struct ChangelogArgs {
    /// Git repository directory (default: current directory)
    #[arg(long = "dir", default_value = ".")]
    pub dir: PathBuf,

    /// Starting git ref/tag (auto-detects previous tag before --to if omitted)
    #[arg(long = "from")]
    pub from: Option<String>,

    /// Ending git ref (default: HEAD)
    #[arg(long = "to", default_value = "HEAD")]
    pub to: String,

    /// Release heading version/tag (e.g. v1.3.0; defaults to --to if non-HEAD, else Unreleased)
    #[arg(
        long = "release-version",
        visible_alias = "tag",
        visible_alias = "title"
    )]
    pub release_version: Option<String>,

    /// Release date in YYYY-MM-DD format (defaults to today UTC)
    #[arg(long = "date")]
    pub date: Option<String>,

    /// Output format: markdown, plain, appstore (<=4000 chars), googleplay (<=500 chars), appgallery (<=1000 chars), or json
    #[arg(long = "format", value_enum, default_value_t = OutputFormatArg::Markdown)]
    pub format: OutputFormatArg,

    /// Section heading language (en or zh-Hans)
    #[arg(long = "lang", value_enum, default_value_t = LangArg::En)]
    pub lang: LangArg,

    /// Override maximum character limit (defaults to store limit for store formats)
    #[arg(long = "max-chars")]
    pub max_chars: Option<usize>,

    /// Include only specific conventional commit types (comma-separated, e.g. feat,fix,perf)
    #[arg(long = "types", value_delimiter = ',')]
    pub types: Vec<String>,

    /// Include only specific conventional commit scopes (comma-separated, e.g. cli,stores)
    #[arg(long = "scopes", value_delimiter = ',')]
    pub scopes: Vec<String>,

    /// Include maintenance, docs, CI, and non-conventional commits
    #[arg(long = "include-all", default_value_t = false)]
    pub include_all: bool,

    /// Include git merge commits
    #[arg(long = "include-merges", default_value_t = false)]
    pub include_merges: bool,

    /// Repository slug (`owner/repo`) for commit/compare links (auto-detected from origin when --links is set)
    #[arg(long = "repo")]
    pub repo: Option<String>,

    /// Include commit links and compare URL in Markdown output
    #[arg(long = "links", default_value_t = false)]
    pub links: bool,

    /// Write rendered changelog to a file instead of stdout
    #[arg(short = 'o', long = "output", value_name = "FILE")]
    pub output: Option<PathBuf>,

    /// Prepend generated Markdown section to a CHANGELOG.md file (creating it if missing)
    #[arg(long = "prepend", value_name = "CHANGELOG_FILE")]
    pub prepend: Option<PathBuf>,
}

pub async fn execute(args: &ChangelogArgs) -> Result<()> {
    let generated = build_changelog(args)?;

    if let Some(prepend_path) = &args.prepend {
        // Always prepend Markdown regardless of stdout/output format.
        let md_section = if args.format == OutputFormatArg::Markdown {
            generated.rendered.clone()
        } else {
            let mut md_args = clone_options_from_args(args, generated.from_ref.clone());
            md_args.format = ChangelogFormat::Markdown;
            let raw = collect_git_commits(
                &args.dir,
                generated.from_ref.as_deref(),
                &args.to,
                args.include_merges,
            )?;
            generate_changelog(&raw, &md_args).rendered
        };
        prepend_changelog_file(prepend_path, &md_section)?;
        eprintln!("Prepended changelog section to {}", prepend_path.display());
    }

    let payload = if args.format == OutputFormatArg::Json {
        serde_json::to_string_pretty(&generated)?
    } else {
        generated.rendered.clone()
    };

    if let Some(output_path) = &args.output {
        if let Some(parent) = output_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        std::fs::write(output_path, &payload)
            .with_context(|| format!("failed to write {}", output_path.display()))?;
        eprintln!(
            "Wrote changelog ({} commits, {} chars{}) to {}",
            generated.commit_count,
            generated.char_count,
            if generated.truncated {
                ", truncated"
            } else {
                ""
            },
            output_path.display()
        );
    } else if args.prepend.is_none() {
        print!("{payload}");
        if !payload.ends_with('\n') {
            println!();
        }
    }

    Ok(())
}

fn clone_options_from_args(args: &ChangelogArgs, from_ref: Option<String>) -> ChangelogOptions {
    let version = args.release_version.clone().or_else(|| {
        if args.to != "HEAD" {
            Some(args.to.clone())
        } else {
            None
        }
    });
    let date = args
        .date
        .clone()
        .or_else(|| Some(Utc::now().format("%Y-%m-%d").to_string()));
    let repo = args
        .repo
        .clone()
        .or_else(|| args.links.then(|| detect_origin_repo(&args.dir)).flatten());

    ChangelogOptions {
        version,
        date,
        from_ref,
        to_ref: args.to.clone(),
        format: args.format.into(),
        lang: args.lang.into(),
        max_chars: args.max_chars,
        include_types: args.types.clone(),
        include_scopes: args.scopes.clone(),
        include_all: args.include_all,
        include_merges: args.include_merges,
        repo,
        include_links: args.links,
    }
}

pub fn build_changelog(args: &ChangelogArgs) -> Result<GeneratedChangelog> {
    let from_ref = args
        .from
        .clone()
        .or_else(|| detect_previous_tag(&args.dir, &args.to));
    let commits = collect_git_commits(
        &args.dir,
        from_ref.as_deref(),
        &args.to,
        args.include_merges,
    )?;
    let options = clone_options_from_args(args, from_ref);
    Ok(generate_changelog(&commits, &options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::process::Command;

    #[derive(Parser, Debug)]
    struct TestCli {
        #[command(flatten)]
        changelog: ChangelogArgs,
    }

    #[test]
    fn parses_changelog_cli_flags_and_store_formats() {
        let cli = TestCli::try_parse_from([
            "test",
            "--from",
            "v1.0.0",
            "--to",
            "HEAD",
            "--release-version",
            "v1.1.0",
            "--format",
            "googleplay",
            "--lang",
            "zh-Hans",
            "--types",
            "feat,fix",
            "--links",
            "-o",
            "notes.txt",
        ])
        .unwrap();

        assert_eq!(cli.changelog.from.as_deref(), Some("v1.0.0"));
        assert_eq!(cli.changelog.release_version.as_deref(), Some("v1.1.0"));
        assert_eq!(cli.changelog.format, OutputFormatArg::Googleplay);
        assert_eq!(cli.changelog.lang, LangArg::ZhHans);
        assert_eq!(cli.changelog.types, vec!["feat", "fix"]);
        assert!(cli.changelog.links);
        assert_eq!(cli.changelog.output, Some(PathBuf::from("notes.txt")));
    }

    #[tokio::test]
    async fn generates_and_prepends_changelog_from_real_temp_git_repo() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        let git = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(root)
                .args(args)
                .env("GIT_AUTHOR_NAME", "Tester")
                .env("GIT_AUTHOR_EMAIL", "tester@example.com")
                .env("GIT_COMMITTER_NAME", "Tester")
                .env("GIT_COMMITTER_EMAIL", "tester@example.com")
                .output()
                .expect("git must be installed");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };

        git(&["init"]);
        std::fs::write(root.join("README.md"), "init\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "feat: initial release"]);
        git(&["tag", "v1.0.0"]);

        std::fs::write(root.join("a.txt"), "1\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "feat(cli): add changelog generator"]);

        std::fs::write(root.join("b.txt"), "2\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "fix(stores): handle empty response"]);

        std::fs::write(root.join("c.txt"), "3\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "chore: internal cleanup"]);

        let out_file = root.join("RELEASE_NOTES.md");
        let changelog_md = root.join("CHANGELOG.md");

        execute(&ChangelogArgs {
            dir: root.to_path_buf(),
            from: None, // auto-detects v1.0.0!
            to: "HEAD".into(),
            release_version: Some("v1.1.0".into()),
            date: Some("2026-12-26".into()),
            format: OutputFormatArg::Markdown,
            lang: LangArg::En,
            max_chars: None,
            types: Vec::new(),
            scopes: Vec::new(),
            include_all: false,
            include_merges: false,
            repo: Some("fastforgedev/fastforge".into()),
            links: true,
            output: Some(out_file.clone()),
            prepend: Some(changelog_md.clone()),
        })
        .await
        .unwrap();

        let notes = std::fs::read_to_string(&out_file).unwrap();
        assert!(notes.contains("## v1.1.0 (2026-12-26)"));
        assert!(notes.contains("add changelog generator"));
        assert!(notes.contains("handle empty response"));
        assert!(!notes.contains("initial release"));
        assert!(!notes.contains("internal cleanup"));
        assert!(notes.contains("compare/v1.0.0...v1.1.0"));

        let changelog_content = std::fs::read_to_string(&changelog_md).unwrap();
        assert!(changelog_content.starts_with("# Changelog\n\n## v1.1.0 (2026-12-26)"));
    }
}
