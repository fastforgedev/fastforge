//! Lightweight Conventional Commits changelog generator supporting Markdown,
//! plain-text store release notes (App Store, Google Play, AppGallery), and JSON.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Character limits enforced by distribution stores for release notes.
pub const APPSTORE_WHATS_NEW_MAX_CHARS: usize = 4_000;
pub const GOOGLEPLAY_RELEASE_NOTES_MAX_CHARS: usize = 500;
pub const APPGALLERY_NEW_FEATURES_MAX_CHARS: usize = 1_000;

/// Errors returned while generating or writing changelogs.
#[derive(Debug, Error)]
pub enum ChangelogError {
    #[error("git command failed: {0}")]
    Git(String),
    #[error("failed to read or write changelog file `{path}`: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

/// Output format for generated changelogs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangelogFormat {
    #[default]
    Markdown,
    Plain,
    Appstore,
    Googleplay,
    Appgallery,
    Json,
}

impl ChangelogFormat {
    /// Default store character limit, if any.
    pub fn default_max_chars(self) -> Option<usize> {
        match self {
            Self::Appstore => Some(APPSTORE_WHATS_NEW_MAX_CHARS),
            Self::Googleplay => Some(GOOGLEPLAY_RELEASE_NOTES_MAX_CHARS),
            Self::Appgallery => Some(APPGALLERY_NEW_FEATURES_MAX_CHARS),
            Self::Markdown | Self::Plain | Self::Json => None,
        }
    }
}

/// Language for section headings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ChangelogLang {
    #[default]
    En,
    ZhHans,
}

/// Raw git commit record collected from `git log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawCommit {
    pub hash: String,
    pub short_hash: String,
    pub subject: String,
    pub body: String,
    pub author: String,
    pub date: String,
}

/// Parsed commit entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedCommit {
    pub hash: String,
    pub short_hash: String,
    pub commit_type: Option<String>,
    pub scope: Option<String>,
    pub description: String,
    pub breaking: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub breaking_note: Option<String>,
    pub author: String,
    pub date: String,
}

/// A grouped changelog section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogSection {
    pub key: String,
    pub title: String,
    pub commits: Vec<ParsedCommit>,
}

/// Options controlling filtering and rendering.
#[derive(Debug, Clone, Default)]
pub struct ChangelogOptions {
    pub version: Option<String>,
    pub date: Option<String>,
    pub from_ref: Option<String>,
    pub to_ref: String,
    pub format: ChangelogFormat,
    pub lang: ChangelogLang,
    pub max_chars: Option<usize>,
    pub include_types: Vec<String>,
    pub include_scopes: Vec<String>,
    pub include_all: bool,
    pub include_merges: bool,
    pub repo: Option<String>,
    pub include_links: bool,
}

/// Complete generated changelog result.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedChangelog {
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_ref: Option<String>,
    pub to_ref: String,
    pub commit_count: usize,
    pub breaking_changes: Vec<ParsedCommit>,
    pub sections: Vec<ChangelogSection>,
    pub rendered: String,
    pub char_count: usize,
    pub truncated: bool,
}

/// Collect git commits in `<from_ref>..<to_ref>` (or `<to_ref>` if `from_ref` is `None`).
pub fn collect_git_commits(
    repo_dir: &Path,
    from_ref: Option<&str>,
    to_ref: &str,
    include_merges: bool,
) -> Result<Vec<RawCommit>, ChangelogError> {
    let range = match from_ref {
        Some(from) if !from.trim().is_empty() => format!("{from}..{to_ref}"),
        _ => to_ref.to_string(),
    };

    let mut cmd = Command::new("git");
    cmd.current_dir(repo_dir).args([
        "log",
        &range,
        "--date=short",
        "--format=%H%x1f%h%x1f%s%x1f%b%x1f%an%x1f%ad%x1e",
    ]);
    if !include_merges {
        cmd.arg("--no-merges");
    }

    let output = cmd
        .output()
        .map_err(|err| ChangelogError::Git(format!("failed to invoke git: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(ChangelogError::Git(format!(
            "git log `{range}` failed: {}",
            stderr.trim()
        )));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut commits = Vec::new();
    for record in stdout.split('\x1e') {
        let trimmed = record.trim_matches(|c| c == '\n' || c == '\r');
        if trimmed.is_empty() {
            continue;
        }
        let mut fields = trimmed.split('\x1f');
        let Some(hash) = fields.next() else { continue };
        let Some(short_hash) = fields.next() else {
            continue;
        };
        let Some(subject) = fields.next() else {
            continue;
        };
        let body = fields.next().unwrap_or_default();
        let author = fields.next().unwrap_or_default();
        let date = fields.next().unwrap_or_default();

        commits.push(RawCommit {
            hash: hash.trim().to_string(),
            short_hash: short_hash.trim().to_string(),
            subject: subject.trim().to_string(),
            body: body.trim().to_string(),
            author: author.trim().to_string(),
            date: date.trim().to_string(),
        });
    }

    Ok(commits)
}

/// Detect the most recent reachable tag before `to_ref`.
pub fn detect_previous_tag(repo_dir: &Path, to_ref: &str) -> Option<String> {
    // First try `<to_ref>^` so if HEAD itself is tagged we get the previous tag.
    for candidate in [format!("{to_ref}^"), to_ref.to_string()] {
        let output = Command::new("git")
            .current_dir(repo_dir)
            .args(["describe", "--tags", "--abbrev=0", &candidate])
            .output()
            .ok()?;
        if output.status.success() {
            let tag = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !tag.is_empty() && tag != to_ref {
                return Some(tag);
            }
        }
    }
    None
}

/// Detect GitHub/Gitea `owner/repo` slug from `git remote get-url origin`.
pub fn detect_origin_repo(repo_dir: &Path) -> Option<String> {
    let output = Command::new("git")
        .current_dir(repo_dir)
        .args(["remote", "get-url", "origin"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&output.stdout).trim().to_string();
    parse_repo_slug_from_remote(&url)
}

/// Extract `owner/repo` from HTTPS or SSH git remote URLs.
pub fn parse_repo_slug_from_remote(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/').trim_end_matches(".git");
    if let Some((_, rest)) = trimmed.split_once("://") {
        let (_host, path) = rest.split_once('/')?;
        let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if segments.len() >= 2 {
            return Some(format!(
                "{}/{}",
                segments[segments.len() - 2],
                segments[segments.len() - 1]
            ));
        }
    } else if let Some((_, path)) = trimmed.split_once(':') {
        let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if segments.len() >= 2 {
            return Some(format!(
                "{}/{}",
                segments[segments.len() - 2],
                segments[segments.len() - 1]
            ));
        }
    }
    None
}

/// Parse a raw commit according to Conventional Commits 1.0.0.
pub fn parse_conventional_commit(raw: &RawCommit) -> ParsedCommit {
    let breaking_note = extract_breaking_footer(&raw.body);
    let mut parsed_header = None;

    if let Some((prefix, desc)) = raw.subject.split_once(':') {
        let desc = desc.trim();
        if !desc.is_empty() && !prefix.contains(char::is_whitespace) {
            let (prefix, bang) = match prefix.strip_suffix('!') {
                Some(stripped) => (stripped, true),
                None => (prefix, false),
            };
            let (commit_type, scope) = if let Some(open) = prefix.find('(')
                && prefix.ends_with(')')
            {
                let t = &prefix[..open];
                let s = &prefix[open + 1..prefix.len() - 1];
                (t, (!s.trim().is_empty()).then(|| s.trim().to_string()))
            } else {
                (prefix, None)
            };

            if !commit_type.is_empty()
                && commit_type
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                parsed_header = Some((commit_type.to_ascii_lowercase(), scope, bang, desc));
            }
        }
    }

    match parsed_header {
        Some((commit_type, scope, bang, desc)) => ParsedCommit {
            hash: raw.hash.clone(),
            short_hash: raw.short_hash.clone(),
            commit_type: Some(commit_type),
            scope,
            description: desc.to_string(),
            breaking: bang || breaking_note.is_some(),
            breaking_note,
            author: raw.author.clone(),
            date: raw.date.clone(),
        },
        None => ParsedCommit {
            hash: raw.hash.clone(),
            short_hash: raw.short_hash.clone(),
            commit_type: None,
            scope: None,
            description: raw.subject.clone(),
            breaking: breaking_note.is_some(),
            breaking_note,
            author: raw.author.clone(),
            date: raw.date.clone(),
        },
    }
}

fn extract_breaking_footer(body: &str) -> Option<String> {
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(note) = trimmed
            .strip_prefix("BREAKING CHANGE:")
            .or_else(|| trimmed.strip_prefix("BREAKING-CHANGE:"))
        {
            let note = note.trim();
            if !note.is_empty() {
                return Some(note.to_string());
            }
        }
    }
    None
}

/// Generate a grouped, formatted changelog from raw commits and options.
pub fn generate_changelog(
    raw_commits: &[RawCommit],
    options: &ChangelogOptions,
) -> GeneratedChangelog {
    let type_filter: HashSet<String> = options
        .include_types
        .iter()
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let scope_filter: HashSet<String> = options
        .include_scopes
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let mut breaking_changes = Vec::new();
    let mut buckets: BTreeMap<usize, (&'static str, Vec<ParsedCommit>)> = BTreeMap::new();
    let mut total_included = 0usize;

    for raw in raw_commits {
        if !options.include_merges && is_merge_subject(&raw.subject) {
            continue;
        }
        let parsed = parse_conventional_commit(raw);

        if !scope_filter.is_empty() {
            let scope_matches = parsed
                .scope
                .as_deref()
                .is_some_and(|s| scope_filter.contains(&s.to_ascii_lowercase()));
            if !scope_matches {
                continue;
            }
        }

        if !type_filter.is_empty() {
            let type_matches = parsed
                .commit_type
                .as_deref()
                .is_some_and(|t| type_filter.contains(t));
            if !type_matches && !parsed.breaking {
                continue;
            }
        } else if !options.include_all && !parsed.breaking {
            // Default user-facing release notes: feat, fix, perf, revert, refactor
            match parsed.commit_type.as_deref() {
                Some("feat" | "fix" | "perf" | "revert" | "refactor") => {}
                _ => continue,
            }
        }

        total_included += 1;
        if parsed.breaking {
            breaking_changes.push(parsed.clone());
        }

        let (order, key) = section_bucket(parsed.commit_type.as_deref());
        buckets
            .entry(order)
            .or_insert_with(|| (key, Vec::new()))
            .1
            .push(parsed);
    }

    let sections: Vec<ChangelogSection> = buckets
        .into_values()
        .map(|(key, commits)| ChangelogSection {
            key: key.to_string(),
            title: section_title(key, options.lang).to_string(),
            commits,
        })
        .collect();

    let version = options
        .version
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or("Unreleased")
        .to_string();

    let raw_rendered = match options.format {
        ChangelogFormat::Markdown | ChangelogFormat::Json => {
            render_markdown(&version, &breaking_changes, &sections, options)
        }
        ChangelogFormat::Plain
        | ChangelogFormat::Appstore
        | ChangelogFormat::Googleplay
        | ChangelogFormat::Appgallery => render_plain(&breaking_changes, &sections, options.lang),
    };

    let limit = options
        .max_chars
        .or_else(|| options.format.default_max_chars());
    let (rendered, truncated) = match limit {
        Some(max_chars) => truncate_at_line_boundary(&raw_rendered, max_chars),
        None => (raw_rendered, false),
    };
    let char_count = rendered.chars().count();

    GeneratedChangelog {
        version,
        date: options.date.clone(),
        from_ref: options.from_ref.clone(),
        to_ref: options.to_ref.clone(),
        commit_count: total_included,
        breaking_changes,
        sections,
        rendered,
        char_count,
        truncated,
    }
}

/// Prepend a newly generated Markdown changelog section into `CHANGELOG.md`
/// right after the `# Changelog` header (or create the file if missing).
pub fn prepend_changelog_file(path: &Path, section_md: &str) -> Result<(), ChangelogError> {
    let section = section_md.trim();
    if !path.exists() {
        let initial = format!("# Changelog\n\n{section}\n");
        std::fs::write(path, initial).map_err(|source| ChangelogError::Io {
            path: path.display().to_string(),
            source,
        })?;
        return Ok(());
    }

    let existing = std::fs::read_to_string(path).map_err(|source| ChangelogError::Io {
        path: path.display().to_string(),
        source,
    })?;
    let updated = insert_section_after_title(&existing, section);
    std::fs::write(path, updated).map_err(|source| ChangelogError::Io {
        path: path.display().to_string(),
        source,
    })?;
    Ok(())
}

fn insert_section_after_title(existing: &str, section: &str) -> String {
    if let Some(heading_idx) = existing.find("\n## ") {
        let prefix = existing[..heading_idx].trim_end();
        let rest = existing[heading_idx + 1..].trim_start();
        format!("{prefix}\n\n{section}\n\n{rest}")
    } else if existing.starts_with("# ") {
        let trimmed = existing.trim_end();
        format!("{trimmed}\n\n{section}\n")
    } else {
        format!("# Changelog\n\n{section}\n\n{}", existing.trim_start())
    }
}

fn is_merge_subject(subject: &str) -> bool {
    subject.starts_with("Merge pull request ")
        || subject.starts_with("Merge branch ")
        || subject.starts_with("Merge remote-tracking branch ")
}

fn section_bucket(commit_type: Option<&str>) -> (usize, &'static str) {
    match commit_type {
        Some("feat") => (1, "feat"),
        Some("fix") => (2, "fix"),
        Some("perf") => (3, "perf"),
        Some("refactor") => (4, "refactor"),
        Some("revert") => (5, "revert"),
        Some("docs") => (6, "docs"),
        Some("build" | "ci") => (7, "build"),
        Some("chore" | "style" | "test") => (8, "chore"),
        _ => (9, "other"),
    }
}

fn section_title(key: &str, lang: ChangelogLang) -> &'static str {
    match (key, lang) {
        ("breaking", ChangelogLang::En) => "Breaking Changes",
        ("breaking", ChangelogLang::ZhHans) => "破坏性变更",
        ("feat", ChangelogLang::En) => "Features",
        ("feat", ChangelogLang::ZhHans) => "新功能",
        ("fix", ChangelogLang::En) => "Bug Fixes",
        ("fix", ChangelogLang::ZhHans) => "问题修复",
        ("perf", ChangelogLang::En) => "Performance",
        ("perf", ChangelogLang::ZhHans) => "性能优化",
        ("refactor", ChangelogLang::En) => "Refactoring",
        ("refactor", ChangelogLang::ZhHans) => "代码重构",
        ("revert", ChangelogLang::En) => "Reverts",
        ("revert", ChangelogLang::ZhHans) => "回滚变更",
        ("docs", ChangelogLang::En) => "Documentation",
        ("docs", ChangelogLang::ZhHans) => "文档更新",
        ("build", ChangelogLang::En) => "Build & CI",
        ("build", ChangelogLang::ZhHans) => "构建与 CI",
        ("chore", ChangelogLang::En) => "Maintenance",
        ("chore", ChangelogLang::ZhHans) => "维护与测试",
        (_, ChangelogLang::En) => "Other Changes",
        (_, ChangelogLang::ZhHans) => "其他变更",
    }
}

fn render_markdown(
    version: &str,
    breaking: &[ParsedCommit],
    sections: &[ChangelogSection],
    options: &ChangelogOptions,
) -> String {
    let mut out = String::new();
    match options.date.as_deref().filter(|d| !d.trim().is_empty()) {
        Some(date) => out.push_str(&format!("## {version} ({date})\n")),
        None => out.push_str(&format!("## {version}\n")),
    }

    if !breaking.is_empty() {
        out.push_str(&format!(
            "\n### {}\n\n",
            section_title("breaking", options.lang)
        ));
        for commit in breaking {
            let text = commit
                .breaking_note
                .as_deref()
                .unwrap_or(&commit.description);
            out.push_str(&format_md_bullet(commit, text, options));
        }
    }

    for section in sections {
        out.push_str(&format!("\n### {}\n\n", section.title));
        for commit in &section.commits {
            out.push_str(&format_md_bullet(commit, &commit.description, options));
        }
    }

    if options.include_links
        && let Some(repo) = options.repo.as_deref().filter(|r| !r.is_empty())
        && let Some(from) = options.from_ref.as_deref().filter(|f| !f.is_empty())
    {
        let label = match options.lang {
            ChangelogLang::En => "Full Changelog",
            ChangelogLang::ZhHans => "完整变更记录",
        };
        let to_label = if options.to_ref == "HEAD" && version != "Unreleased" {
            version
        } else {
            &options.to_ref
        };
        out.push_str(&format!(
            "\n**{label}**: https://github.com/{repo}/compare/{from}...{to_label}\n"
        ));
    }

    out
}

fn format_md_bullet(commit: &ParsedCommit, text: &str, options: &ChangelogOptions) -> String {
    let scope = commit
        .scope
        .as_deref()
        .map(|s| format!("**{s}**: "))
        .unwrap_or_default();
    let hash_ref = if options.include_links
        && let Some(repo) = options.repo.as_deref().filter(|r| !r.is_empty())
    {
        format!(
            " ([`{}`](https://github.com/{repo}/commit/{}))",
            commit.short_hash, commit.hash
        )
    } else if !commit.short_hash.is_empty() {
        format!(" (`{}`)", commit.short_hash)
    } else {
        String::new()
    };
    format!("- {scope}{text}{hash_ref}\n")
}

fn render_plain(
    breaking: &[ParsedCommit],
    sections: &[ChangelogSection],
    lang: ChangelogLang,
) -> String {
    let mut lines = Vec::new();

    if !breaking.is_empty() {
        lines.push(format!("{}:", section_title("breaking", lang)));
        for commit in breaking {
            let scope = commit
                .scope
                .as_deref()
                .map(|s| format!("[{s}] "))
                .unwrap_or_default();
            let text = commit
                .breaking_note
                .as_deref()
                .unwrap_or(&commit.description);
            lines.push(format!("- {scope}{text}"));
        }
        lines.push(String::new());
    }

    for section in sections {
        lines.push(format!("{}:", section.title));
        for commit in &section.commits {
            let scope = commit
                .scope
                .as_deref()
                .map(|s| format!("[{s}] "))
                .unwrap_or_default();
            lines.push(format!("- {scope}{}", commit.description));
        }
        lines.push(String::new());
    }

    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

/// Truncate text cleanly at a line boundary (falling back to a char boundary)
/// so its character count never exceeds `max_chars`.
pub fn truncate_at_line_boundary(text: &str, max_chars: usize) -> (String, bool) {
    if text.chars().count() <= max_chars {
        return (text.to_string(), false);
    }
    const ELLIPSIS: &str = "...";
    const LINE_SUFFIX: &str = "\n...\n";
    if max_chars <= ELLIPSIS.len() {
        return (text.chars().take(max_chars).collect(), true);
    }

    let budget = max_chars.saturating_sub(LINE_SUFFIX.len());
    let mut kept_lines = Vec::new();
    let mut used = 0usize;
    if budget > 0 {
        for line in text.lines() {
            let line_len = line.chars().count();
            let extra = if kept_lines.is_empty() {
                line_len
            } else {
                line_len + 1
            };
            if used + extra > budget {
                break;
            }
            kept_lines.push(line);
            used += extra;
        }
    }

    while kept_lines.last().is_some_and(|l| l.trim().is_empty()) {
        kept_lines.pop();
    }

    if kept_lines.is_empty() {
        let clipped: String = text.chars().take(max_chars - ELLIPSIS.len()).collect();
        return (format!("{clipped}{ELLIPSIS}"), true);
    }

    let out = format!("{}{LINE_SUFFIX}", kept_lines.join("\n"));
    debug_assert!(out.chars().count() <= max_chars);
    (out, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(hash: &str, subject: &str, body: &str) -> RawCommit {
        RawCommit {
            hash: format!("{hash}0000000000000000"),
            short_hash: hash.to_string(),
            subject: subject.to_string(),
            body: body.to_string(),
            author: "Dev".to_string(),
            date: "2026-12-26".to_string(),
        }
    }

    #[test]
    fn parses_conventional_commits_scopes_and_breaking_changes() {
        let feat = parse_conventional_commit(&raw("abc1234", "feat(cli): add changelog", ""));
        assert_eq!(feat.commit_type.as_deref(), Some("feat"));
        assert_eq!(feat.scope.as_deref(), Some("cli"));
        assert_eq!(feat.description, "add changelog");
        assert!(!feat.breaking);

        let bang = parse_conventional_commit(&raw("def5678", "feat(stores)!: drop legacy v1", ""));
        assert!(bang.breaking);
        assert_eq!(bang.commit_type.as_deref(), Some("feat"));

        let footer = parse_conventional_commit(&raw(
            "999aaaa",
            "refactor: simplify config",
            "Details here\n\nBREAKING CHANGE: config key renamed",
        ));
        assert!(footer.breaking);
        assert_eq!(footer.breaking_note.as_deref(), Some("config key renamed"));

        let plain = parse_conventional_commit(&raw("111bbbb", "Update README", ""));
        assert_eq!(plain.commit_type, None);
        assert_eq!(plain.description, "Update README");
    }

    #[test]
    fn generates_markdown_with_links_and_filters_chore_by_default() {
        let commits = vec![
            raw("aaa1111", "feat(cli): add version bump", ""),
            raw("bbb2222", "fix(appstore): preserve sibling platforms", ""),
            raw("ccc3333", "chore: bump deps", ""),
            raw("ddd4444", "Merge pull request #10 from foo/bar", ""),
        ];

        let result = generate_changelog(
            &commits,
            &ChangelogOptions {
                version: Some("v1.3.0".into()),
                date: Some("2026-12-26".into()),
                from_ref: Some("v1.2.0".into()),
                to_ref: "HEAD".into(),
                format: ChangelogFormat::Markdown,
                lang: ChangelogLang::En,
                repo: Some("fastforgedev/fastforge".into()),
                include_links: true,
                ..Default::default()
            },
        );

        assert_eq!(result.commit_count, 2);
        assert!(result.rendered.contains("## v1.3.0 (2026-12-26)"));
        assert!(result.rendered.contains("### Features"));
        assert!(result.rendered.contains("### Bug Fixes"));
        assert!(!result.rendered.contains("bump deps"));
        assert!(!result.rendered.contains("Merge pull request"));
        assert!(
            result
                .rendered
                .contains("https://github.com/fastforgedev/fastforge/compare/v1.2.0...v1.3.0")
        );
    }

    #[test]
    fn enforces_google_play_500_char_limit_at_line_boundary() {
        let commits: Vec<RawCommit> = (1..=30)
            .map(|i| {
                raw(
                    &format!("h{i:06}"),
                    &format!("feat(ui): implement detailed user-facing enhancement number {i}"),
                    "",
                )
            })
            .collect();

        let result = generate_changelog(
            &commits,
            &ChangelogOptions {
                to_ref: "HEAD".into(),
                format: ChangelogFormat::Googleplay,
                lang: ChangelogLang::ZhHans,
                ..Default::default()
            },
        );

        assert!(result.truncated);
        assert!(result.char_count <= GOOGLEPLAY_RELEASE_NOTES_MAX_CHARS);
        assert!(result.rendered.starts_with("新功能:\n"));
        assert!(result.rendered.trim_end().ends_with("..."));
    }

    #[test]
    fn prepends_to_existing_changelog_file_after_title() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("CHANGELOG.md");
        std::fs::write(
            &file,
            "# Changelog\n\n## v1.0.0\n\n### Features\n\n- init\n",
        )
        .unwrap();

        prepend_changelog_file(&file, "## v1.1.0\n\n### Features\n\n- next\n").unwrap();
        let updated = std::fs::read_to_string(&file).unwrap();
        let idx_new = updated.find("## v1.1.0").unwrap();
        let idx_old = updated.find("## v1.0.0").unwrap();
        assert!(idx_new < idx_old);
        assert!(updated.starts_with("# Changelog\n\n## v1.1.0"));
    }

    #[test]
    fn parses_https_and_ssh_remote_urls() {
        assert_eq!(
            parse_repo_slug_from_remote("https://github.com/fastforgedev/fastforge.git").as_deref(),
            Some("fastforgedev/fastforge")
        );
        assert_eq!(
            parse_repo_slug_from_remote("git@github.com:fastforgedev/fastforge.git").as_deref(),
            Some("fastforgedev/fastforge")
        );
    }

    #[test]
    fn truncate_never_exceeds_max_chars_at_exact_line_budget_boundaries() {
        // First line is 15 chars + "\n...\n" (5 chars) = 20 chars exact
        let sample = "123456789012345\nsecond line here\nthird line here\n";
        for max_chars in 0..=40 {
            let (out, truncated) = truncate_at_line_boundary(sample, max_chars);
            assert!(truncated, "expected truncation at max_chars={max_chars}");
            assert!(
                out.chars().count() <= max_chars,
                "max_chars={max_chars}, got {} chars: {out:?}",
                out.chars().count()
            );
        }
        // Exact budget hit: 15-char line + "\n...\n" (5) == 20
        let (exact, _) = truncate_at_line_boundary(sample, 20);
        assert_eq!(exact, "123456789012345\n...\n");
        assert_eq!(exact.chars().count(), 20);

        // 16-char line with max_chars=20 must NOT overflow to 21 chars
        let sample16 = "1234567890123456\nsecond line here\n";
        let (clipped, _) = truncate_at_line_boundary(sample16, 20);
        assert!(clipped.chars().count() <= 20);
    }
}
