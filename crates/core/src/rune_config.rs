//! Rune (`anomalyco/rune`) project detection and bundle configuration loading.
//!
//! Rune apps configure bundle metadata in `Cargo.toml` under
//! `[package.metadata.rune.bundle]` and/or in `rune.toml` under `[bundle]`,
//! with `rune.toml` taking precedence over `Cargo.toml`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A resource entry from Rune's `resources` array (`"path"` or `{ src, dst }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuneResource {
    pub src: PathBuf,
    pub dst: Option<PathBuf>,
}

/// Bundle metadata parsed from `rune.toml` (`[bundle]`) or `Cargo.toml`
/// (`[package.metadata.rune.bundle]`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuneBundleConfig {
    pub name: Option<String>,
    pub id: Option<String>,
    pub icon: Option<String>,
    pub min_macos: Option<String>,
    pub resources: Option<Vec<RuneResource>>,
    pub usage_descriptions: BTreeMap<String, String>,
    pub mic: Option<bool>,
    pub camera: Option<bool>,
    pub copyright: Option<String>,
    pub category: Option<String>,
}

impl RuneBundleConfig {
    /// Default macOS minimum system version used by Rune apps when neither
    /// `minimum-system-version` nor `min_macos` is specified.
    pub const DEFAULT_MIN_MACOS: &'static str = "13.0";

    /// Returns `true` if no fields are populated.
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.id.is_none()
            && self.icon.is_none()
            && self.min_macos.is_none()
            && self.resources.is_none()
            && self.usage_descriptions.is_empty()
            && self.mic.is_none()
            && self.camera.is_none()
            && self.copyright.is_none()
            && self.category.is_none()
    }

    /// Merges `self` (higher precedence) over `fallback` (lower precedence).
    pub fn merge_over(self, fallback: Self) -> Self {
        let mut usage_descriptions = fallback.usage_descriptions;
        usage_descriptions.extend(self.usage_descriptions);
        Self {
            name: self.name.or(fallback.name),
            id: self.id.or(fallback.id),
            icon: self.icon.or(fallback.icon),
            min_macos: self.min_macos.or(fallback.min_macos),
            resources: self.resources.or(fallback.resources),
            usage_descriptions,
            mic: self.mic.or(fallback.mic),
            camera: self.camera.or(fallback.camera),
            copyright: self.copyright.or(fallback.copyright),
            category: self.category.or(fallback.category),
        }
    }

    /// Parses `[bundle]` from a `rune.toml` string, resolving relative `icon`
    /// and `resources` `src` paths against `base_dir` when provided.
    pub fn parse_rune_toml(content: &str, base_dir: Option<&Path>) -> Self {
        let root = parse_toml(content);
        let Some(bundle) = table_at(&root, &["bundle"]) else {
            return Self::default();
        };
        extract_bundle(bundle, base_dir)
    }

    /// Reads and parses `[bundle]` from a `rune.toml` file. Missing or
    /// unreadable files return an empty [`RuneBundleConfig`].
    pub fn from_rune_toml_file(path: &Path) -> Self {
        let Ok(content) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse_rune_toml(&content, config_base_dir(path))
    }

    /// Parses `[package.metadata.rune.bundle]` from a `Cargo.toml` string,
    /// resolving relative `icon` and `resources` `src` paths against `base_dir`
    /// when provided.
    pub fn parse_cargo_manifest(content: &str, base_dir: Option<&Path>) -> Self {
        let root = parse_toml(content);
        let Some(bundle) = table_at(&root, &["package", "metadata", "rune", "bundle"]) else {
            return Self::default();
        };
        extract_bundle(bundle, base_dir)
    }

    /// Inspects a `Cargo.toml` file, returning `(is_rune, bundle_config)`.
    pub fn inspect_cargo_manifest_file(path: &Path) -> (bool, Self) {
        let Ok(content) = std::fs::read_to_string(path) else {
            return (false, Self::default());
        };
        let root = parse_toml(&content);
        let is_rune = cargo_table_indicates_rune(&root);
        let bundle = table_at(&root, &["package", "metadata", "rune", "bundle"])
            .map(|t| extract_bundle(t, config_base_dir(path)))
            .unwrap_or_default();
        (is_rune, bundle)
    }

    /// Loads merged Rune bundle config from a directory (`rune.toml` taking
    /// precedence over `Cargo.toml [package.metadata.rune.bundle]`).
    pub fn load_from_dir(dir: &Path) -> Self {
        let from_rune_toml = Self::from_rune_toml_file(&dir.join("rune.toml"));
        let (_, from_cargo) = Self::inspect_cargo_manifest_file(&dir.join("Cargo.toml"));
        from_rune_toml.merge_over(from_cargo)
    }

    /// Produces macOS `Info.plist` string entries derived from Rune bundle
    /// metadata (`copyright`, `category`, `usage_descriptions`, and default
    /// `mic` / `camera` usage descriptions when not explicitly overridden).
    pub fn macos_info_plist_entries(&self, display_name: &str) -> BTreeMap<String, String> {
        let app = if display_name.trim().is_empty() {
            "This app"
        } else {
            display_name.trim()
        };
        let mut entries = BTreeMap::new();
        if let Some(copyright) = &self.copyright {
            entries.insert("NSHumanReadableCopyright".to_string(), copyright.clone());
        }
        if let Some(category) = &self.category {
            entries.insert("LSApplicationCategoryType".to_string(), category.clone());
        }
        for (key, value) in &self.usage_descriptions {
            entries.insert(key.clone(), value.clone());
        }
        if self.mic == Some(true) && !entries.contains_key("NSMicrophoneUsageDescription") {
            entries.insert(
                "NSMicrophoneUsageDescription".to_string(),
                format!("{app} needs access to the microphone."),
            );
        }
        if self.camera == Some(true) && !entries.contains_key("NSCameraUsageDescription") {
            entries.insert(
                "NSCameraUsageDescription".to_string(),
                format!("{app} needs access to the camera."),
            );
        }
        entries
    }
}

/// Returns `true` if a `Cargo.toml` manifest's contents indicate a Rune app
/// (`[package.metadata.rune]` or a dependency on `rune` / `rune-ui`).
pub fn cargo_manifest_indicates_rune(content: &str) -> bool {
    let root = parse_toml(content);
    cargo_table_indicates_rune(&root)
}

/// Returns `true` if `root` looks like a Rune project:
/// - contains `rune.toml`, OR
/// - contains `Cargo.toml` declaring `[package.metadata.rune]` or depending on
///   `rune` / `rune-ui`, OR
/// - is a Cargo virtual workspace whose explicit member directory contains
///   `rune.toml` or a Rune-depending `Cargo.toml`.
pub fn is_rune_project(root: &Path) -> bool {
    if root.join("rune.toml").is_file() {
        return true;
    }
    let cargo_path = root.join("Cargo.toml");
    let Ok(content) = std::fs::read_to_string(&cargo_path) else {
        return false;
    };
    let parsed = parse_toml(&content);
    if cargo_table_indicates_rune(&parsed) {
        return true;
    }
    // Check explicit non-glob workspace members for virtual workspaces.
    if table_at(&parsed, &["package"]).is_none()
        && let Some(workspace) = table_at(&parsed, &["workspace"])
        && let Some(TomlValue::Array(members)) = workspace.get("members")
    {
        for member in members {
            let TomlValue::String(rel) = member else {
                continue;
            };
            if rel.contains('*') || rel.contains('?') || rel.contains('[') {
                continue;
            }
            let member_dir = root.join(rel);
            if member_dir.join("rune.toml").is_file() {
                return true;
            }
            if let Ok(member_cargo) = std::fs::read_to_string(member_dir.join("Cargo.toml"))
                && cargo_manifest_indicates_rune(&member_cargo)
            {
                return true;
            }
        }
    }
    false
}

/// Returns `true` if `name` is one of the Rune UI framework crates.
pub fn is_rune_crate_name(name: &str) -> bool {
    matches!(name, "rune" | "rune-ui")
}

fn config_base_dir(path: &Path) -> Option<&Path> {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty() && *p != Path::new("."))
}

fn resolve_relative_string(base_dir: Option<&Path>, raw: &str) -> String {
    let p = Path::new(raw);
    if p.is_absolute() {
        return raw.to_string();
    }
    match base_dir {
        Some(dir) => dir.join(p).to_string_lossy().into_owned(),
        None => raw.to_string(),
    }
}

fn resolve_relative_path(base_dir: Option<&Path>, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    match base_dir {
        Some(dir) => dir.join(p),
        None => p.to_path_buf(),
    }
}

fn cargo_table_indicates_rune(root: &TomlTable) -> bool {
    if table_at(root, &["package", "metadata", "rune"]).is_some() {
        return true;
    }
    if let Some(deps) = table_at(root, &["dependencies"])
        && deps_table_uses_rune(deps)
    {
        return true;
    }
    if let Some(deps) = table_at(root, &["workspace", "dependencies"])
        && deps_table_uses_rune(deps)
    {
        return true;
    }
    if let Some(targets) = table_at(root, &["target"]) {
        for target_val in targets.values() {
            if let TomlValue::Table(target_tbl) = target_val
                && let Some(TomlValue::Table(deps)) = target_tbl.get("dependencies")
                && deps_table_uses_rune(deps)
            {
                return true;
            }
        }
    }
    false
}

fn deps_table_uses_rune(deps: &TomlTable) -> bool {
    for (name, spec) in deps {
        if is_rune_crate_name(name) {
            return true;
        }
        if let TomlValue::Table(tbl) = spec
            && let Some(TomlValue::String(pkg)) = tbl.get("package")
            && is_rune_crate_name(pkg)
        {
            return true;
        }
    }
    false
}

fn extract_bundle(bundle: &TomlTable, base_dir: Option<&Path>) -> RuneBundleConfig {
    let non_empty_str = |key: &str| -> Option<String> {
        match bundle.get(key) {
            Some(TomlValue::String(s)) if !s.trim().is_empty() => Some(s.clone()),
            _ => None,
        }
    };
    let bool_val = |key: &str| -> Option<bool> {
        match bundle.get(key) {
            Some(TomlValue::Bool(b)) => Some(*b),
            _ => None,
        }
    };

    let icon = non_empty_str("icon").map(|s| resolve_relative_string(base_dir, &s));

    let resources = match bundle.get("resources") {
        Some(TomlValue::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                match item {
                    TomlValue::String(s) if !s.trim().is_empty() => {
                        out.push(RuneResource {
                            src: resolve_relative_path(base_dir, s.trim()),
                            dst: None,
                        });
                    }
                    TomlValue::Table(tbl) => {
                        if let Some(TomlValue::String(src)) = tbl.get("src")
                            && !src.trim().is_empty()
                        {
                            let dst = match tbl.get("dst") {
                                Some(TomlValue::String(d)) if !d.trim().is_empty() => {
                                    Some(PathBuf::from(d.trim()))
                                }
                                _ => None,
                            };
                            out.push(RuneResource {
                                src: resolve_relative_path(base_dir, src.trim()),
                                dst,
                            });
                        }
                    }
                    _ => {}
                }
            }
            Some(out)
        }
        _ => None,
    };

    let mut usage_descriptions = BTreeMap::new();
    if let Some(TomlValue::Table(map)) = bundle.get("usage_descriptions") {
        for (key, value) in map {
            if let TomlValue::String(s) = value
                && !key.trim().is_empty()
                && !s.trim().is_empty()
            {
                usage_descriptions.insert(key.clone(), s.clone());
            }
        }
    }

    RuneBundleConfig {
        name: non_empty_str("name"),
        id: non_empty_str("id"),
        icon,
        min_macos: non_empty_str("min_macos"),
        resources,
        usage_descriptions,
        mic: bool_val("mic"),
        camera: bool_val("camera"),
        copyright: non_empty_str("copyright"),
        category: non_empty_str("category"),
    }
}

// ─── Minimal TOML parser (no external crate dependency) ───────────────────────

type TomlTable = BTreeMap<String, TomlValue>;

#[derive(Debug, Clone)]
enum TomlValue {
    String(String),
    Bool(bool),
    Array(Vec<TomlValue>),
    Table(TomlTable),
    Other,
}

fn table_at<'a>(root: &'a TomlTable, path: &[&str]) -> Option<&'a TomlTable> {
    let mut cur = root;
    for segment in path {
        match cur.get(*segment) {
            Some(TomlValue::Table(next)) => cur = next,
            _ => return None,
        }
    }
    Some(cur)
}

#[derive(Clone)]
enum PathStep {
    Key(String),
    ArrayLast(String),
}

fn parse_toml(input: &str) -> TomlTable {
    let mut root = TomlTable::new();
    let mut current_path: Vec<PathStep> = Vec::new();
    let mut parser = TomlParser::new(input);

    loop {
        parser.skip_ws_and_comments(true);
        if parser.is_eof() {
            break;
        }
        if parser.peek_str("[[") {
            parser.advance(2);
            if let Some(keys) = parser.parse_key_path() {
                parser.skip_ws_inline();
                if parser.peek_str("]]") {
                    parser.advance(2);
                }
                current_path = ensure_array_table(&mut root, &keys);
            }
            parser.skip_to_eol();
            continue;
        }
        if parser.peek_char() == Some('[') {
            parser.advance(1);
            if let Some(keys) = parser.parse_key_path() {
                parser.skip_ws_inline();
                if parser.peek_char() == Some(']') {
                    parser.advance(1);
                }
                current_path = ensure_table(&mut root, &keys);
            }
            parser.skip_to_eol();
            continue;
        }

        if let Some(keys) = parser.parse_key_path() {
            parser.skip_ws_inline();
            if parser.peek_char() == Some('=') {
                parser.advance(1);
                parser.skip_ws_inline();
                let value = parser.parse_value();
                if let Some(target) = resolve_table_mut(&mut root, &current_path) {
                    insert_dotted_key(target, &keys, value);
                }
                parser.skip_to_eol();
                continue;
            }
        }
        parser.skip_to_eol();
    }

    root
}

fn ensure_table(root: &mut TomlTable, keys: &[String]) -> Vec<PathStep> {
    let mut steps = Vec::with_capacity(keys.len());
    let mut cur = root;
    for key in keys {
        let is_array = matches!(cur.get(key), Some(TomlValue::Array(_)));
        if is_array {
            let Some(TomlValue::Array(arr)) = cur.get_mut(key) else {
                unreachable!();
            };
            if arr.is_empty() {
                arr.push(TomlValue::Table(TomlTable::new()));
            }
            if !matches!(arr.last(), Some(TomlValue::Table(_))) {
                arr.push(TomlValue::Table(TomlTable::new()));
            }
            let Some(TomlValue::Table(last)) = arr.last_mut() else {
                unreachable!();
            };
            steps.push(PathStep::ArrayLast(key.clone()));
            cur = last;
            continue;
        }
        let entry = cur
            .entry(key.clone())
            .or_insert_with(|| TomlValue::Table(TomlTable::new()));
        if !matches!(entry, TomlValue::Table(_)) {
            *entry = TomlValue::Table(TomlTable::new());
        }
        let TomlValue::Table(next) = entry else {
            unreachable!();
        };
        steps.push(PathStep::Key(key.clone()));
        cur = next;
    }
    steps
}

fn ensure_array_table(root: &mut TomlTable, keys: &[String]) -> Vec<PathStep> {
    if keys.is_empty() {
        return Vec::new();
    }
    let (parents, last_key) = (&keys[..keys.len() - 1], &keys[keys.len() - 1]);
    let mut steps = ensure_table(root, parents);
    let Some(parent_tbl) = resolve_table_mut(root, &steps) else {
        return steps;
    };
    let entry = parent_tbl
        .entry(last_key.clone())
        .or_insert_with(|| TomlValue::Array(Vec::new()));
    if !matches!(entry, TomlValue::Array(_)) {
        *entry = TomlValue::Array(Vec::new());
    }
    if let TomlValue::Array(arr) = entry {
        arr.push(TomlValue::Table(TomlTable::new()));
    }
    steps.push(PathStep::ArrayLast(last_key.clone()));
    steps
}

fn resolve_table_mut<'a>(root: &'a mut TomlTable, path: &[PathStep]) -> Option<&'a mut TomlTable> {
    let mut cur = root;
    for step in path {
        match step {
            PathStep::Key(k) => match cur.get_mut(k) {
                Some(TomlValue::Table(next)) => cur = next,
                _ => return None,
            },
            PathStep::ArrayLast(k) => match cur.get_mut(k) {
                Some(TomlValue::Array(arr)) => match arr.last_mut() {
                    Some(TomlValue::Table(next)) => cur = next,
                    _ => return None,
                },
                _ => return None,
            },
        }
    }
    Some(cur)
}

fn insert_dotted_key(target: &mut TomlTable, keys: &[String], value: TomlValue) {
    if keys.is_empty() {
        return;
    }
    let mut cur = target;
    for key in &keys[..keys.len() - 1] {
        let entry = cur
            .entry(key.clone())
            .or_insert_with(|| TomlValue::Table(TomlTable::new()));
        if !matches!(entry, TomlValue::Table(_)) {
            *entry = TomlValue::Table(TomlTable::new());
        }
        let TomlValue::Table(next) = entry else {
            unreachable!();
        };
        cur = next;
    }
    cur.insert(keys[keys.len() - 1].clone(), value);
}

struct TomlParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> TomlParser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn peek_char(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn peek_str(&self, s: &str) -> bool {
        self.rest().starts_with(s)
    }

    fn advance(&mut self, bytes: usize) {
        self.pos = (self.pos + bytes).min(self.src.len());
    }

    fn next_char(&mut self) -> Option<char> {
        let ch = self.peek_char()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_ws_inline(&mut self) {
        while let Some(ch) = self.peek_char() {
            if ch == ' ' || ch == '\t' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn skip_ws_and_comments(&mut self, skip_newlines: bool) {
        loop {
            match self.peek_char() {
                Some(' ' | '\t') => self.pos += 1,
                Some('\n' | '\r') if skip_newlines => self.pos += 1,
                Some('#') => {
                    while let Some(ch) = self.peek_char() {
                        if ch == '\n' {
                            break;
                        }
                        self.pos += ch.len_utf8();
                    }
                }
                _ => break,
            }
        }
    }

    fn skip_to_eol(&mut self) {
        while let Some(ch) = self.next_char() {
            if ch == '\n' {
                break;
            }
        }
    }

    fn parse_key_path(&mut self) -> Option<Vec<String>> {
        let mut keys = Vec::new();
        loop {
            self.skip_ws_inline();
            let key = self.parse_single_key()?;
            keys.push(key);
            self.skip_ws_inline();
            if self.peek_char() == Some('.') {
                self.advance(1);
            } else {
                break;
            }
        }
        Some(keys)
    }

    fn parse_single_key(&mut self) -> Option<String> {
        match self.peek_char()? {
            '"' => self.parse_basic_string(),
            '\'' => self.parse_literal_string(),
            ch if is_bare_key_char(ch) => {
                let start = self.pos;
                while let Some(c) = self.peek_char() {
                    if is_bare_key_char(c) {
                        self.pos += c.len_utf8();
                    } else {
                        break;
                    }
                }
                Some(self.src[start..self.pos].to_string())
            }
            _ => None,
        }
    }

    fn parse_value(&mut self) -> TomlValue {
        self.skip_ws_inline();
        if self.peek_str("\"\"\"") {
            return self
                .parse_multiline_basic_string()
                .map(TomlValue::String)
                .unwrap_or(TomlValue::Other);
        }
        if self.peek_str("'''") {
            return self
                .parse_multiline_literal_string()
                .map(TomlValue::String)
                .unwrap_or(TomlValue::Other);
        }
        match self.peek_char() {
            Some('"') => self
                .parse_basic_string()
                .map(TomlValue::String)
                .unwrap_or(TomlValue::Other),
            Some('\'') => self
                .parse_literal_string()
                .map(TomlValue::String)
                .unwrap_or(TomlValue::Other),
            Some('[') => self.parse_array(),
            Some('{') => self.parse_inline_table(),
            _ => self.parse_bare_scalar(),
        }
    }

    fn parse_basic_string(&mut self) -> Option<String> {
        if self.peek_char() != Some('"') {
            return None;
        }
        self.advance(1);
        let mut out = String::new();
        while let Some(ch) = self.next_char() {
            match ch {
                '"' => return Some(out),
                '\\' => {
                    if let Some(esc) = self.next_char() {
                        push_toml_escape(&mut out, esc, self);
                    }
                }
                '\n' => return None,
                other => out.push(other),
            }
        }
        None
    }

    fn parse_multiline_basic_string(&mut self) -> Option<String> {
        if !self.peek_str("\"\"\"") {
            return None;
        }
        self.advance(3);
        if self.peek_str("\r\n") {
            self.advance(2);
        } else if self.peek_char() == Some('\n') {
            self.advance(1);
        }
        let mut out = String::new();
        while !self.is_eof() {
            if self.peek_str("\"\"\"") {
                self.advance(3);
                return Some(out);
            }
            let ch = self.next_char()?;
            if ch == '\\' {
                // Line-ending backslash trims following whitespace/newlines.
                if matches!(self.peek_char(), Some(' ' | '\t' | '\r' | '\n')) {
                    while matches!(self.peek_char(), Some(' ' | '\t' | '\r' | '\n')) {
                        self.next_char();
                    }
                } else if let Some(esc) = self.next_char() {
                    push_toml_escape(&mut out, esc, self);
                }
            } else {
                out.push(ch);
            }
        }
        None
    }

    fn parse_literal_string(&mut self) -> Option<String> {
        if self.peek_char() != Some('\'') {
            return None;
        }
        self.advance(1);
        let start = self.pos;
        while let Some(ch) = self.next_char() {
            if ch == '\'' {
                return Some(self.src[start..self.pos - 1].to_string());
            }
            if ch == '\n' {
                return None;
            }
        }
        None
    }

    fn parse_multiline_literal_string(&mut self) -> Option<String> {
        if !self.peek_str("'''") {
            return None;
        }
        self.advance(3);
        if self.peek_str("\r\n") {
            self.advance(2);
        } else if self.peek_char() == Some('\n') {
            self.advance(1);
        }
        let start = self.pos;
        while !self.is_eof() {
            if self.peek_str("'''") {
                let end = self.pos;
                self.advance(3);
                return Some(self.src[start..end].to_string());
            }
            self.next_char();
        }
        None
    }

    fn parse_array(&mut self) -> TomlValue {
        self.advance(1); // '['
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments(true);
            if self.is_eof() {
                break;
            }
            if self.peek_char() == Some(']') {
                self.advance(1);
                break;
            }
            let val = self.parse_value();
            items.push(val);
            self.skip_ws_and_comments(true);
            if self.peek_char() == Some(',') {
                self.advance(1);
            } else if self.peek_char() == Some(']') {
                self.advance(1);
                break;
            } else {
                // Unexpected token: stop parsing array safely.
                break;
            }
        }
        TomlValue::Array(items)
    }

    fn parse_inline_table(&mut self) -> TomlValue {
        self.advance(1); // '{'
        let mut table = TomlTable::new();
        loop {
            self.skip_ws_and_comments(true);
            if self.is_eof() {
                break;
            }
            if self.peek_char() == Some('}') {
                self.advance(1);
                break;
            }
            let Some(keys) = self.parse_key_path() else {
                break;
            };
            self.skip_ws_inline();
            if self.peek_char() != Some('=') {
                break;
            }
            self.advance(1);
            self.skip_ws_and_comments(true);
            let val = self.parse_value();
            insert_dotted_key(&mut table, &keys, val);
            self.skip_ws_and_comments(true);
            if self.peek_char() == Some(',') {
                self.advance(1);
            } else if self.peek_char() == Some('}') {
                self.advance(1);
                break;
            } else {
                break;
            }
        }
        TomlValue::Table(table)
    }

    fn parse_bare_scalar(&mut self) -> TomlValue {
        let start = self.pos;
        while let Some(ch) = self.peek_char() {
            if matches!(ch, ',' | ']' | '}' | '\n' | '\r' | '#') {
                break;
            }
            self.pos += ch.len_utf8();
        }
        let token = self.src[start..self.pos].trim();
        match token {
            "true" => TomlValue::Bool(true),
            "false" => TomlValue::Bool(false),
            _ => TomlValue::Other,
        }
    }
}

fn push_toml_escape(out: &mut String, esc: char, parser: &mut TomlParser<'_>) {
    match esc {
        '"' => out.push('"'),
        '\\' => out.push('\\'),
        'n' => out.push('\n'),
        'r' => out.push('\r'),
        't' => out.push('\t'),
        'b' => out.push('\u{0008}'),
        'f' => out.push('\u{000C}'),
        'u' => {
            if let Some(ch) = parse_unicode_hex(parser, 4) {
                out.push(ch);
            }
        }
        'U' => {
            if let Some(ch) = parse_unicode_hex(parser, 8) {
                out.push(ch);
            }
        }
        other => out.push(other),
    }
}

fn parse_unicode_hex(parser: &mut TomlParser<'_>, digits: usize) -> Option<char> {
    let mut buf = String::with_capacity(digits);
    for _ in 0..digits {
        let ch = parser.peek_char()?;
        if !ch.is_ascii_hexdigit() {
            return None;
        }
        parser.next_char();
        buf.push(ch);
    }
    u32::from_str_radix(&buf, 16).ok().and_then(char::from_u32)
}

fn is_bare_key_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rune_toml_bundle_fields_resources_and_usage_descriptions() {
        let toml = r#"
[bundle]
name = "Rune Studio"
id = "dev.example.rune-studio"
icon = "assets/icon.png"
min_macos = "14.0"
mic = true
camera = false
copyright = "Copyright 2026 Example & Co."
category = "public.app-category.developer-tools"
resources = [
  "assets/fonts",
  # inline table resource with explicit dst
  { src = "assets/shaders/main.wgsl", dst = "shaders/main.wgsl" },
]

[bundle.usage_descriptions]
NSLocationWhenInUseUsageDescription = "Show local timezone"
"#;
        let cfg = RuneBundleConfig::parse_rune_toml(toml, None);
        assert_eq!(cfg.name.as_deref(), Some("Rune Studio"));
        assert_eq!(cfg.id.as_deref(), Some("dev.example.rune-studio"));
        assert_eq!(cfg.icon.as_deref(), Some("assets/icon.png"));
        assert_eq!(cfg.min_macos.as_deref(), Some("14.0"));
        assert_eq!(cfg.mic, Some(true));
        assert_eq!(cfg.camera, Some(false));
        assert_eq!(
            cfg.copyright.as_deref(),
            Some("Copyright 2026 Example & Co.")
        );
        assert_eq!(
            cfg.category.as_deref(),
            Some("public.app-category.developer-tools")
        );
        assert_eq!(
            cfg.resources,
            Some(vec![
                RuneResource {
                    src: PathBuf::from("assets/fonts"),
                    dst: None,
                },
                RuneResource {
                    src: PathBuf::from("assets/shaders/main.wgsl"),
                    dst: Some(PathBuf::from("shaders/main.wgsl")),
                },
            ])
        );
        assert_eq!(
            cfg.usage_descriptions
                .get("NSLocationWhenInUseUsageDescription")
                .map(String::as_str),
            Some("Show local timezone")
        );

        let plist_entries = cfg.macos_info_plist_entries("Rune Studio");
        assert_eq!(
            plist_entries
                .get("NSHumanReadableCopyright")
                .map(String::as_str),
            Some("Copyright 2026 Example & Co.")
        );
        assert_eq!(
            plist_entries
                .get("LSApplicationCategoryType")
                .map(String::as_str),
            Some("public.app-category.developer-tools")
        );
        assert_eq!(
            plist_entries
                .get("NSLocationWhenInUseUsageDescription")
                .map(String::as_str),
            Some("Show local timezone")
        );
        assert!(
            plist_entries
                .get("NSMicrophoneUsageDescription")
                .is_some_and(|s| s.contains("Rune Studio"))
        );
        assert!(!plist_entries.contains_key("NSCameraUsageDescription"));
    }

    #[test]
    fn parses_cargo_metadata_rune_bundle_and_array_of_tables_resources() {
        let cargo = r#"
[package]
name = "my-rune-app"
version = "0.1.0"

[dependencies]
rune = { git = "https://github.com/anomalyco/rune" }

[package.metadata.rune.bundle]
name = "Cargo Rune App"
id = "com.example.cargo-rune"
icon = "icons/app.icns"
min_macos = "13.5"
camera = true
usage_descriptions = { NSCameraUsageDescription = "Custom camera prompt" }

[[package.metadata.rune.bundle.resources]]
src = "data/presets.json"
dst = "presets/default.json"
"#;
        assert!(cargo_manifest_indicates_rune(cargo));
        let cfg = RuneBundleConfig::parse_cargo_manifest(cargo, Some(Path::new("apps/desktop")));
        assert_eq!(cfg.name.as_deref(), Some("Cargo Rune App"));
        assert_eq!(cfg.id.as_deref(), Some("com.example.cargo-rune"));
        assert_eq!(
            cfg.icon.as_deref().map(Path::new),
            Some(Path::new("apps/desktop/icons/app.icns"))
        );
        assert_eq!(cfg.min_macos.as_deref(), Some("13.5"));
        assert_eq!(
            cfg.resources,
            Some(vec![RuneResource {
                src: PathBuf::from("apps/desktop/data/presets.json"),
                dst: Some(PathBuf::from("presets/default.json")),
            }])
        );

        // Explicit usage_descriptions entry wins over camera = true default.
        let plist_entries = cfg.macos_info_plist_entries("Cargo Rune App");
        assert_eq!(
            plist_entries
                .get("NSCameraUsageDescription")
                .map(String::as_str),
            Some("Custom camera prompt")
        );
    }

    #[test]
    fn rune_toml_overrides_cargo_metadata_on_merge() {
        let cargo = RuneBundleConfig::parse_cargo_manifest(
            r#"
[package.metadata.rune.bundle]
name = "From Cargo"
id = "com.example.cargo"
icon = "cargo.png"
min_macos = "13.2"
mic = true

[package.metadata.rune.bundle.usage_descriptions]
NSCameraUsageDescription = "From Cargo"
NSMicrophoneUsageDescription = "From Cargo Mic"
"#,
            None,
        );
        let rune_toml = RuneBundleConfig::parse_rune_toml(
            r#"
[bundle]
name = "From rune.toml"
min_macos = "14.2"

[bundle.usage_descriptions]
NSMicrophoneUsageDescription = "From rune.toml Mic"
"#,
            None,
        );

        let merged = rune_toml.merge_over(cargo);
        assert_eq!(merged.name.as_deref(), Some("From rune.toml"));
        assert_eq!(merged.id.as_deref(), Some("com.example.cargo"));
        assert_eq!(merged.icon.as_deref(), Some("cargo.png"));
        assert_eq!(merged.min_macos.as_deref(), Some("14.2"));
        assert_eq!(merged.mic, Some(true));
        assert_eq!(
            merged
                .usage_descriptions
                .get("NSMicrophoneUsageDescription")
                .map(String::as_str),
            Some("From rune.toml Mic")
        );
        assert_eq!(
            merged
                .usage_descriptions
                .get("NSCameraUsageDescription")
                .map(String::as_str),
            Some("From Cargo")
        );
    }

    #[test]
    fn detects_rune_projects_by_file_metadata_or_dependencies() {
        let dir_rune_toml = tempfile::tempdir().unwrap();
        std::fs::write(dir_rune_toml.path().join("rune.toml"), "[bundle]\n").unwrap();
        assert!(is_rune_project(dir_rune_toml.path()));

        let dir_dep = tempfile::tempdir().unwrap();
        std::fs::write(
            dir_dep.path().join("Cargo.toml"),
            "[package]\nname = \"demo\"\n[dependencies]\nrune-ui = \"0.1\"\n",
        )
        .unwrap();
        assert!(is_rune_project(dir_dep.path()));

        let dir_renamed = tempfile::tempdir().unwrap();
        std::fs::write(
            dir_renamed.path().join("Cargo.toml"),
            "[package]\nname = \"demo\"\n[target.'cfg(target_os = \"macos\")'.dependencies]\nui = { package = \"rune\", version = \"0.1\" }\n",
        )
        .unwrap();
        assert!(is_rune_project(dir_renamed.path()));

        let dir_plain = tempfile::tempdir().unwrap();
        std::fs::write(
            dir_plain.path().join("Cargo.toml"),
            "[package]\nname = \"demo\"\n[dependencies]\nserde = \"1\"\n",
        )
        .unwrap();
        assert!(!is_rune_project(dir_plain.path()));
    }
}
