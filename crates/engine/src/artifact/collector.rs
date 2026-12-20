//! File discovery, glob expansion, exclusion filtering, and common root calculation
//! aligned with `actions/upload-artifact@v4`.

use glob::{MatchOptions, Pattern};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use super::ArtifactError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathPattern {
    pub pattern: String,
    pub exclude: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectedFile {
    pub abs_path: PathBuf,
    /// Relative path inside the zip archive using `/` separators.
    pub archive_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectedFiles {
    pub root_dir: PathBuf,
    pub files: Vec<CollectedFile>,
}

/// Split multi-line path inputs into ordered include/exclude patterns.
pub fn parse_path_patterns(raw_paths: &[String]) -> Vec<PathPattern> {
    let mut result = Vec::new();
    for raw in raw_paths {
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix('!') {
                let inner = rest.trim();
                if !inner.is_empty() {
                    result.push(PathPattern {
                        pattern: inner.to_string(),
                        exclude: true,
                    });
                }
            } else {
                result.push(PathPattern {
                    pattern: trimmed.to_string(),
                    exclude: false,
                });
            }
        }
    }
    result
}

/// Collect matching files under `base_dir` according to `raw_paths` and `include_hidden_files`.
pub fn collect_files(
    base_dir: &Path,
    raw_paths: &[String],
    include_hidden_files: bool,
) -> Result<CollectedFiles, ArtifactError> {
    let patterns = parse_path_patterns(raw_paths);
    let normalized_base = normalize_path(base_dir);
    let mut matched: BTreeSet<PathBuf> = BTreeSet::new();

    for entry in &patterns {
        if entry.exclude {
            let matchers = build_exclusion_matchers(&normalized_base, &entry.pattern)?;
            let match_opts = MatchOptions {
                case_sensitive: true,
                require_literal_separator: false,
                require_literal_leading_dot: false,
            };
            matched.retain(|path| {
                let path_slash = path_to_slash_string(path);
                !matchers
                    .iter()
                    .any(|m| m.matches_with(&path_slash, match_opts))
            });
            continue;
        }

        if !has_glob_meta(&entry.pattern) {
            let resolved = resolve_against(&normalized_base, &entry.pattern);
            if resolved.is_file() {
                matched.insert(resolved);
            } else if resolved.is_dir() {
                walk_dir_files(&resolved, &resolved, include_hidden_files, &mut matched)?;
            }
            continue;
        }

        let mut glob_pattern = resolve_glob_pattern(&normalized_base, &entry.pattern);
        // In Rust's `glob` crate, a trailing `/**` only matches directories, whereas
        // `@actions/glob` matches all files recursively under it. Expanding trailing `/**`
        // (or bare `**`) to `/**/*` aligns with `actions/upload-artifact@v4`.
        if glob_pattern == "**" || glob_pattern.ends_with("/**") {
            glob_pattern.push_str("/*");
        }
        let options = MatchOptions {
            case_sensitive: true,
            require_literal_separator: false,
            require_literal_leading_dot: !include_hidden_files,
        };
        let entries = glob::glob_with(&glob_pattern, options).map_err(|e| {
            ArtifactError::InvalidInput(format!("Invalid glob pattern `{}`: {e}", entry.pattern))
        })?;

        for item in entries {
            let path = match item {
                Ok(p) => normalize_path(&p),
                Err(err) => {
                    log::warn!("Skipping unreadable path during glob expansion: {err}");
                    continue;
                }
            };
            if !path.is_file() {
                continue;
            }
            if !include_hidden_files
                && has_unrequested_hidden_segment(&path, &normalized_base, &entry.pattern)
            {
                continue;
            }
            matched.insert(path);
        }
    }

    if matched.is_empty() {
        return Ok(CollectedFiles {
            root_dir: normalized_base,
            files: Vec::new(),
        });
    }

    let file_list: Vec<PathBuf> = matched.into_iter().collect();
    let root_dir = compute_common_root(&file_list)?;

    let mut files = Vec::with_capacity(file_list.len());
    for abs_path in file_list {
        let rel = abs_path.strip_prefix(&root_dir).map_err(|_| {
            ArtifactError::General(format!(
                "Failed to compute relative path of `{}` under `{}`",
                abs_path.display(),
                root_dir.display()
            ))
        })?;
        let archive_path = path_to_slash_string(rel);
        files.push(CollectedFile {
            abs_path,
            archive_path,
        });
    }
    files.sort_by(|a, b| a.archive_path.cmp(&b.archive_path));

    Ok(CollectedFiles { root_dir, files })
}

/// Compute the longest common parent directory across all matched files.
pub fn compute_common_root(files: &[PathBuf]) -> Result<PathBuf, ArtifactError> {
    let mut parents = files.iter().map(|f| {
        f.parent().ok_or_else(|| {
            ArtifactError::General(format!(
                "Cannot determine parent directory for `{}`",
                f.display()
            ))
        })
    });

    let first_parent = match parents.next() {
        Some(p) => p?,
        None => {
            return Err(ArtifactError::General(
                "Cannot compute common root for empty file list".to_string(),
            ));
        }
    };

    let mut common: Vec<Component<'_>> = first_parent.components().collect();
    for parent_res in parents {
        let parent = parent_res?;
        let comps: Vec<Component<'_>> = parent.components().collect();
        let prefix_len = common
            .iter()
            .zip(comps.iter())
            .take_while(|(a, b)| a == b)
            .count();
        common.truncate(prefix_len);
    }

    if common.is_empty() {
        return Err(ArtifactError::General(
            "Matched files do not share a common root directory (for example, across different drives).".to_string(),
        ));
    }

    let mut root = PathBuf::new();
    for comp in common {
        root.push(comp.as_os_str());
    }
    Ok(root)
}

fn walk_dir_files(
    root: &Path,
    dir: &Path,
    include_hidden_files: bool,
    out: &mut BTreeSet<PathBuf>,
) -> Result<(), ArtifactError> {
    let entries = fs::read_dir(dir)?;
    for entry in entries {
        let entry = entry?;
        let path = normalize_path(&entry.path());
        if !include_hidden_files
            && let Ok(rel) = path.strip_prefix(root)
            && rel.components().any(is_hidden_component)
        {
            continue;
        }
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            walk_dir_files(root, &path, include_hidden_files, out)?;
        } else if file_type.is_file() || (file_type.is_symlink() && path.is_file()) {
            out.insert(path);
        }
    }
    Ok(())
}

fn build_exclusion_matchers(base_dir: &Path, pattern: &str) -> Result<Vec<Pattern>, ArtifactError> {
    let resolved = resolve_glob_pattern(base_dir, pattern);
    let trimmed = resolved.trim_end_matches('/');
    let mut matchers = Vec::new();
    matchers.push(Pattern::new(trimmed).map_err(|e| {
        ArtifactError::InvalidInput(format!("Invalid exclusion pattern `!{pattern}`: {e}"))
    })?);
    let sub_pattern = format!("{trimmed}/**");
    matchers.push(Pattern::new(&sub_pattern).map_err(|e| {
        ArtifactError::InvalidInput(format!("Invalid exclusion pattern `!{pattern}`: {e}"))
    })?);
    Ok(matchers)
}

fn has_glob_meta(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?') || pattern.contains('[')
}

fn resolve_against(base_dir: &Path, pattern: &str) -> PathBuf {
    let p = Path::new(pattern);
    if p.is_absolute() {
        normalize_path(p)
    } else {
        normalize_path(&base_dir.join(p))
    }
}

fn resolve_glob_pattern(base_dir: &Path, pattern: &str) -> String {
    let p = Path::new(pattern);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_dir.join(p)
    };
    path_to_slash_string(&normalize_path(&joined))
}

fn has_unrequested_hidden_segment(path: &Path, base_dir: &Path, raw_pattern: &str) -> bool {
    let explicit_hidden_segments: BTreeSet<&str> = raw_pattern
        .split(['/', '\\'])
        .filter(|seg| seg.starts_with('.') && *seg != "." && *seg != "..")
        .collect();

    let rel = path.strip_prefix(base_dir).unwrap_or(path);
    for comp in rel.components() {
        if let Component::Normal(os) = comp
            && let Some(name) = os.to_str()
            && name.starts_with('.')
            && !explicit_hidden_segments.contains(name)
        {
            return true;
        }
    }
    false
}

fn is_hidden_component(comp: Component<'_>) -> bool {
    matches!(comp, Component::Normal(os) if os.to_str().is_some_and(|s| s.starts_with('.')))
}

pub(crate) fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push(comp.as_os_str());
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn path_to_slash_string(path: &Path) -> String {
    let mut parts = Vec::new();
    let mut prefix_root = String::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => {
                prefix_root.push_str(&p.as_os_str().to_string_lossy());
            }
            Component::RootDir => {
                prefix_root.push('/');
            }
            Component::Normal(s) => {
                parts.push(s.to_string_lossy().into_owned());
            }
            Component::CurDir => {}
            Component::ParentDir => parts.push("..".to_string()),
        }
    }
    if prefix_root.is_empty() {
        parts.join("/")
    } else if parts.is_empty() {
        prefix_root
    } else if prefix_root.ends_with('/') {
        format!("{prefix_root}{}", parts.join("/"))
    } else {
        format!("{prefix_root}/{}", parts.join("/"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_path_patterns_handles_multiline_blanks_and_exclusions() {
        let input = vec!["\n  dist/** \r\n\n !dist/**/*.dSYM \n  README.md\n".to_string()];
        let parsed = parse_path_patterns(&input);
        assert_eq!(
            parsed,
            vec![
                PathPattern {
                    pattern: "dist/**".to_string(),
                    exclude: false,
                },
                PathPattern {
                    pattern: "dist/**/*.dSYM".to_string(),
                    exclude: true,
                },
                PathPattern {
                    pattern: "README.md".to_string(),
                    exclude: false,
                },
            ]
        );
    }

    #[test]
    fn collect_files_single_file_places_it_at_archive_root() {
        let tmp = tempfile::tempdir().unwrap();
        let nested = tmp.path().join("a/b");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("app.dmg"), b"dmg").unwrap();

        let collected = collect_files(tmp.path(), &["a/b/app.dmg".to_string()], false).unwrap();
        assert_eq!(collected.files.len(), 1);
        assert_eq!(collected.files[0].archive_path, "app.dmg");
    }

    #[test]
    fn collect_files_directory_skips_hidden_by_default_and_includes_when_enabled() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("dist/.hidden_dir")).unwrap();
        fs::write(tmp.path().join("dist/app.bin"), b"bin").unwrap();
        fs::write(tmp.path().join("dist/.env"), b"secret").unwrap();
        fs::write(tmp.path().join("dist/.hidden_dir/file.txt"), b"x").unwrap();

        let without_hidden = collect_files(tmp.path(), &["dist".to_string()], false).unwrap();
        let names: Vec<_> = without_hidden
            .files
            .iter()
            .map(|f| f.archive_path.as_str())
            .collect();
        assert_eq!(names, vec!["app.bin"]);

        let with_hidden = collect_files(tmp.path(), &["dist".to_string()], true).unwrap();
        let names: Vec<_> = with_hidden
            .files
            .iter()
            .map(|f| f.archive_path.as_str())
            .collect();
        assert_eq!(names, vec![".env", ".hidden_dir/file.txt", "app.bin"]);
    }

    #[test]
    fn collect_files_supports_globs_and_exclusions() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("dist/sub")).unwrap();
        fs::write(tmp.path().join("dist/app.dmg"), b"1").unwrap();
        fs::write(tmp.path().join("dist/app.dSYM"), b"2").unwrap();
        fs::write(tmp.path().join("dist/sub/extra.dmg"), b"3").unwrap();
        fs::write(tmp.path().join("dist/sub/debug.dSYM"), b"4").unwrap();

        let patterns = vec!["dist/**\n!dist/**/*.dSYM".to_string()];
        let collected = collect_files(tmp.path(), &patterns, false).unwrap();
        let names: Vec<_> = collected
            .files
            .iter()
            .map(|f| f.archive_path.as_str())
            .collect();
        assert_eq!(names, vec!["app.dmg", "sub/extra.dmg"]);
    }

    #[test]
    fn collect_files_computes_common_root_across_sibling_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("out/a")).unwrap();
        fs::create_dir_all(tmp.path().join("out/b")).unwrap();
        fs::write(tmp.path().join("out/a/one.txt"), b"1").unwrap();
        fs::write(tmp.path().join("out/b/two.txt"), b"2").unwrap();

        let patterns = vec!["out/a/one.txt".to_string(), "out/b/two.txt".to_string()];
        let collected = collect_files(tmp.path(), &patterns, false).unwrap();
        let names: Vec<_> = collected
            .files
            .iter()
            .map(|f| f.archive_path.as_str())
            .collect();
        assert_eq!(names, vec!["a/one.txt", "b/two.txt"]);
    }
}
