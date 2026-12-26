//! Variables fastforge provides while packaging.
//!
//! Packagers that accept a format's own raw files (for example a Debian
//! `control` file) render `${NAME}` references to these variables, and set
//! the same variables in the environment of the packaging tools, the
//! pre/post-package hooks and the `custom` packager's script.

use std::collections::BTreeMap;
use std::path::Path;

use serde_yaml::Value;

use crate::{PackageConfig, PackageError, Platform, RuneBundleConfig};

/// Variable name → value, ordered so rendered output and logs are stable.
pub type Variables = BTreeMap<String, String>;

/// Built-in variable names. `.fastforge/config.yaml` `env:` entries may not
/// reuse them; packagers add format-specific ones (`PACKAGE_ARCH`, ...).
pub const BUILTIN_VARIABLES: &[&str] = &[
    "APP_NAME",
    "APP_BINARY_NAME",
    "APP_VERSION",
    "APP_DISPLAY_NAME",
    "APP_DESCRIPTION",
    "APP_HOMEPAGE",
    "APP_ID",
    "APP_LICENSE",
    "APP_MAINTAINER",
    "BUILD_NAME",
    "BUILD_NUMBER",
    "BUILD_MODE",
    "FLAVOR",
    "CHANNEL",
    "PLATFORM",
    "PACKAGE_FORMAT",
    "PACKAGE_LAYOUT",
    "PACKAGE_NAME",
    "PACKAGE_VERSION",
    "PACKAGE_ARCH",
    "ARCH",
    "INSTALL_DIR",
    "UOS_APP_DIR",
    "RPM_RELEASE",
    "RPM_FILE_LIST",
    "RPM_PRIVATE_LIBS",
    "BUILD_OUTPUT_DIRECTORY",
    "OUTPUT_DIRECTORY",
    "OUTPUT_ARTIFACT_PATH",
    "PACKAGING_DIRECTORY",
    "EXECUTABLE_NAME",
    "OUTPUT_BASE_FILENAME",
];

/// Replaces `${NAME}` with the value of `NAME` when it is defined in
/// `variables`. Anything else is kept as written, so shell expansions such as
/// `$1`, `$(dirname "$0")` or `${HOME}`, RPM macros (`%{name}`) and desktop
/// field codes (`%U`) pass through untouched. `$${` renders a literal `${`.
pub fn render_variables(input: &str, variables: &Variables) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('$') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        if let Some(after) = tail.strip_prefix("$${") {
            out.push_str("${");
            rest = after;
            continue;
        }
        if let Some(body) = tail.strip_prefix("${")
            && let Some(end) = body.find('}')
            && let Some(value) = variables.get(&body[..end])
        {
            out.push_str(value);
            rest = &body[end + 1..];
            continue;
        }
        out.push('$');
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

/// The variables to set in a process environment: those with a value. An
/// empty value (no flavor, no build number, ...) leaves the variable unset.
pub fn environment_variables(variables: &Variables) -> impl Iterator<Item = (&str, &str)> {
    variables
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| (key.as_str(), value.as_str()))
}

/// The parts of the project's `.fastforge/config.yaml` that packaging reads:
///
/// ```yaml
/// project:
///   display_name: Hello World
///   description: A short description   # falls back to pubspec.yaml
///   homepage: https://example.com       # falls back to pubspec.yaml
///   app_id: dev.example.hello           # Linux: else `APPLICATION_ID` from linux/CMakeLists.txt
///   package_name: hello                 # Linux packages' name
///   install_dir: /opt/apps/hello        # Linux system packages' install dir (default: /opt/<binary>)
///   icon: assets/logo.png               # a PNG (resized as needed) or an SVG
///   license: MIT                        # an SPDX expression
///   maintainer: Jane Doe <jane@example.com>
/// env:
///   SIGNING_KEY_ID: ${SIGNING_KEY_ID}   # a whole-value reference reads the environment
///   SUPPORT_EMAIL: team@example.com
/// ```
#[derive(Debug, Clone, Default)]
pub struct ProjectSettings {
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub homepage: Option<String>,
    pub app_id: Option<String>,
    /// The Linux packages' name (`make_config.yaml`'s `package_name` wins).
    pub package_name: Option<String>,
    /// Custom installation directory for Linux system packages (DEB, RPM,
    /// Pacman), such as `/opt/apps/${PACKAGE_NAME}` (default: `/opt/<binary>`).
    pub install_dir: Option<String>,
    pub icon: Option<String>,
    pub license: Option<String>,
    pub maintainer: Option<String>,
    /// User-defined variables (`env:`), already resolved.
    pub env: Variables,
    /// `APPLICATION_ID` from a Flutter project's `linux/CMakeLists.txt`: the
    /// GTK application ID, used as `APP_ID` when packaging for Linux without
    /// `project.app_id`.
    pub linux_application_id: Option<String>,
}

impl ProjectSettings {
    pub const PATH: &'static str = ".fastforge/config.yaml";

    /// Loads `.fastforge/config.yaml` and `pubspec.yaml` from the current
    /// directory. Missing files yield empty settings; a file that is not
    /// valid YAML, or an `env:` entry that redefines a built-in variable,
    /// is an error.
    pub fn load() -> Result<Self, PackageError> {
        Self::load_for_flavor(None)
    }

    /// Like [`Self::load`], resolving flavor-conditional `APPLICATION_ID`
    /// blocks in `linux/CMakeLists.txt` for `flavor`.
    pub fn load_for_flavor(flavor: Option<&str>) -> Result<Self, PackageError> {
        Self::load_from(Path::new(Self::PATH), Path::new("pubspec.yaml")).map(|settings| {
            settings
                .with_rune_config(Path::new("rune.toml"))
                .with_cargo_manifest(Path::new("Cargo.toml"))
                .with_linux_application_id_for_flavor(Path::new("linux/CMakeLists.txt"), flavor)
        })
    }

    /// Fills unset metadata fields (`display_name`, `app_id`, `icon`) from a
    /// Rune `rune.toml` `[bundle]` section. Missing or unreadable files are
    /// ignored. Relative `icon` paths are resolved relative to `path`'s
    /// directory when it has a non-empty, non-`.` parent.
    pub fn with_rune_config(mut self, path: &Path) -> Self {
        let bundle = RuneBundleConfig::from_rune_toml_file(path);
        self.apply_rune_bundle(bundle);
        self
    }

    /// Fills unset metadata fields from a Cargo manifest:
    /// - `[package.metadata.rune.bundle]` (`display_name`, `app_id`, `icon`)
    /// - `[package]` or `[workspace.package]` (`description`, `homepage`,
    ///   `license`, `maintainer`)
    ///
    /// Missing or unreadable files are ignored.
    pub fn with_cargo_manifest(mut self, manifest: &Path) -> Self {
        let Ok(content) = std::fs::read_to_string(manifest) else {
            return self;
        };
        let base_dir = manifest
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && *p != Path::new("."));
        let rune_bundle = RuneBundleConfig::parse_cargo_manifest(&content, base_dir);
        self.apply_rune_bundle(rune_bundle);
        let meta = parse_cargo_package_metadata(&content);
        if self.description.is_none() {
            self.description = meta.description;
        }
        if self.homepage.is_none() {
            self.homepage = meta.homepage;
        }
        if self.license.is_none() {
            self.license = meta.license;
        }
        if self.maintainer.is_none() {
            self.maintainer = meta.maintainer;
        }
        self
    }

    fn apply_rune_bundle(&mut self, bundle: RuneBundleConfig) {
        if self.display_name.is_none() {
            self.display_name = bundle.name;
        }
        if self.app_id.is_none() {
            self.app_id = bundle.id;
        }
        if self.icon.is_none() {
            self.icon = bundle.icon;
        }
    }

    /// Reads `set(APPLICATION_ID "...")` from `cmake` (`linux/CMakeLists.txt`).
    pub fn with_linux_application_id(self, cmake: &Path) -> Self {
        self.with_linux_application_id_for_flavor(cmake, None)
    }

    /// Reads `APPLICATION_ID` from `cmake` (`linux/CMakeLists.txt`), evaluating
    /// `FLUTTER_APP_FLAVOR` conditionals for `flavor`.
    pub fn with_linux_application_id_for_flavor(
        mut self,
        cmake: &Path,
        flavor: Option<&str>,
    ) -> Self {
        self.linux_application_id = std::fs::read_to_string(cmake)
            .ok()
            .and_then(|content| parse_linux_application_id(&content, flavor));
        self
    }

    pub fn load_from(config: &Path, pubspec: &Path) -> Result<Self, PackageError> {
        let mut settings = match read_yaml(config)? {
            Some(value) => Self::from_value(&value, |name| std::env::var(name).ok())?,
            None => Self::default(),
        };
        if let Some(pubspec) = read_yaml(pubspec)? {
            if settings.description.is_none() {
                settings.description = string_at(&pubspec, "description");
            }
            if settings.homepage.is_none() {
                settings.homepage = string_at(&pubspec, "homepage");
            }
        }
        Ok(settings)
    }

    fn from_value(
        value: &Value,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, PackageError> {
        let project = value.get("project").cloned().unwrap_or(Value::Null);
        let mut env = Variables::new();
        if let Some(entries) = value.get("env").and_then(Value::as_mapping) {
            for (key, raw) in entries {
                let Some(key) = scalar(key) else { continue };
                if BUILTIN_VARIABLES.contains(&key.as_str()) {
                    return Err(PackageError::General(format!(
                        "`env.{key}` in {} redefines a built-in packaging variable",
                        Self::PATH
                    )));
                }
                let raw = scalar(raw).unwrap_or_default();
                let value = match env_reference(&raw) {
                    Some(name) => lookup(name).unwrap_or_default(),
                    None => raw,
                };
                env.insert(key, value);
            }
        }
        Ok(Self {
            display_name: string_at(&project, "display_name"),
            description: string_at(&project, "description"),
            homepage: string_at(&project, "homepage"),
            app_id: string_at(&project, "app_id"),
            package_name: string_at(&project, "package_name"),
            install_dir: string_at(&project, "install_dir"),
            icon: string_at(&project, "icon"),
            license: string_at(&project, "license"),
            maintainer: string_at(&project, "maintainer"),
            env,
            linux_application_id: None,
        })
    }
}

impl PackageConfig {
    /// The variables shared by every packager: the app and build metadata,
    /// `project:` metadata and the user's `env:` entries.
    pub fn package_variables(&self, settings: &ProjectSettings) -> Variables {
        let mut version = self.app_version.splitn(2, '+');
        let build_name = version.next().unwrap_or_default().to_string();
        let build_number = version.next().unwrap_or_default().to_string();
        let absolute = |path: &Path| {
            std::path::absolute(path)
                .unwrap_or_else(|_| path.to_path_buf())
                .display()
                .to_string()
        };

        let mut variables = settings.env.clone();
        let mut set = |key: &str, value: String| {
            variables.insert(key.to_string(), value);
        };
        set("APP_NAME", self.app_name.clone());
        set("APP_BINARY_NAME", self.app_binary_name.clone());
        set("APP_VERSION", self.app_version.clone());
        set(
            "APP_DISPLAY_NAME",
            settings
                .display_name
                .clone()
                .unwrap_or_else(|| self.app_name.clone()),
        );
        set(
            "APP_DESCRIPTION",
            settings.description.clone().unwrap_or_default(),
        );
        set(
            "APP_HOMEPAGE",
            settings.homepage.clone().unwrap_or_default(),
        );
        // On Linux the app ID always has a value: `project.app_id`, else the
        // GTK application ID from `linux/CMakeLists.txt`, else the binary.
        let app_id = settings.app_id.clone().or_else(|| {
            (self.platform == Platform::Linux).then(|| {
                settings
                    .linux_application_id
                    .clone()
                    .unwrap_or_else(|| self.app_binary_name.clone())
            })
        });
        set("APP_ID", app_id.unwrap_or_default());
        set("APP_LICENSE", settings.license.clone().unwrap_or_default());
        set(
            "APP_MAINTAINER",
            settings.maintainer.clone().unwrap_or_default(),
        );
        set("BUILD_NAME", build_name);
        set("BUILD_NUMBER", build_number);
        set("BUILD_MODE", self.build_mode.clone());
        set("FLAVOR", self.flavor.clone().unwrap_or_default());
        set("CHANNEL", self.channel.clone().unwrap_or_default());
        set("PLATFORM", self.platform.as_str().to_string());
        set("PACKAGE_FORMAT", self.package_format.clone());
        set("PACKAGE_LAYOUT", self.layout.clone().unwrap_or_default());
        set("BUILD_OUTPUT_DIRECTORY", absolute(&self.build_output_dir));
        set("OUTPUT_DIRECTORY", absolute(&self.output_dir));
        variables
    }
}

fn read_yaml(path: &Path) -> Result<Option<Value>, PackageError> {
    if !path.is_file() {
        return Ok(None);
    }
    let content = std::fs::read_to_string(path)
        .map_err(|e| PackageError::General(format!("Failed to read {}: {}", path.display(), e)))?;
    serde_yaml::from_str(&content)
        .map(Some)
        .map_err(|e| PackageError::General(format!("Failed to parse {}: {}", path.display(), e)))
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn string_at(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(scalar)
        .filter(|s| !s.trim().is_empty())
}

/// `NAME` from a value that is exactly `${NAME}` (the convention
/// `.fastforge/config.yaml` already uses for store credentials).
fn env_reference(value: &str) -> Option<&str> {
    let name = value.trim().strip_prefix("${")?.strip_suffix('}')?;
    (!name.is_empty()).then_some(name)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CmakeToken {
    text: String,
    quoted: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CmakeCond {
    True,
    False,
    Unknown,
}

impl CmakeCond {
    fn from_bool(value: bool) -> Self {
        if value { Self::True } else { Self::False }
    }

    fn not(self) -> Self {
        match self {
            Self::True => Self::False,
            Self::False => Self::True,
            Self::Unknown => Self::Unknown,
        }
    }

    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::False, _) | (_, Self::False) => Self::False,
            (Self::True, Self::True) => Self::True,
            _ => Self::Unknown,
        }
    }

    fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::True, _) | (_, Self::True) => Self::True,
            (Self::False, Self::False) => Self::False,
            _ => Self::Unknown,
        }
    }
}

struct CmakeIfFrame {
    parent_active: bool,
    branch_taken: bool,
    current_active: bool,
    unknown: bool,
}

#[derive(Default)]
struct CargoPackageMeta {
    description: Option<String>,
    homepage: Option<String>,
    license: Option<String>,
    maintainer: Option<String>,
}

/// Extracts `description`, `homepage`, `license`, and first `authors` entry
/// from `[package]` (falling back to `[workspace.package]`) in a `Cargo.toml`.
fn parse_cargo_package_metadata(manifest: &str) -> CargoPackageMeta {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Other,
        Package,
        WorkspacePackage,
    }

    let mut pkg = CargoPackageMeta::default();
    let mut ws = CargoPackageMeta::default();
    let mut section = Section::Other;

    for raw_line in manifest.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let header = line.trim_matches(|c| c == '[' || c == ']').trim();
            section = match header {
                "package" => Section::Package,
                "workspace.package" => Section::WorkspacePackage,
                _ => Section::Other,
            };
            continue;
        }
        let target = match section {
            Section::Package => &mut pkg,
            Section::WorkspacePackage => &mut ws,
            Section::Other => continue,
        };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "description" => {
                if let Some(s) = parse_toml_string(value) {
                    target.description = Some(s);
                }
            }
            "homepage" => {
                if let Some(s) = parse_toml_string(value) {
                    target.homepage = Some(s);
                }
            }
            "license" => {
                if let Some(s) = parse_toml_string(value) {
                    target.license = Some(s);
                }
            }
            "authors" => {
                if let Some(first) = parse_toml_first_array_string(value) {
                    target.maintainer = Some(first);
                }
            }
            _ => {}
        }
    }

    CargoPackageMeta {
        description: pkg.description.or(ws.description),
        homepage: pkg.homepage.or(ws.homepage),
        license: pkg.license.or(ws.license),
        maintainer: pkg.maintainer.or(ws.maintainer),
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn parse_toml_string(raw: &str) -> Option<String> {
    if let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => break,
                }
            } else {
                out.push(ch);
            }
        }
        return (!out.trim().is_empty()).then_some(out);
    }
    if let Some(inner) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return (!inner.trim().is_empty()).then(|| inner.to_string());
    }
    None
}

fn parse_toml_first_array_string(raw: &str) -> Option<String> {
    let inner = raw.strip_prefix('[')?.strip_suffix(']')?.trim();
    if inner.is_empty() {
        return None;
    }
    let quote = inner.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut escaped = false;
    for (idx, ch) in inner.char_indices().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if quote == '"' && ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            return parse_toml_string(&inner[..=idx]);
        }
    }
    None
}

/// Parses `APPLICATION_ID` from a Flutter `linux/CMakeLists.txt` file,
/// evaluating `FLUTTER_APP_FLAVOR` conditionals (`if`/`elseif`/`else`/`endif`)
/// and `${FLUTTER_APP_FLAVOR}` / `${APPLICATION_ID}` substitutions for `flavor`.
pub fn parse_linux_application_id(cmake: &str, flavor: Option<&str>) -> Option<String> {
    let flavor = flavor.filter(|s| !s.trim().is_empty());
    let mut stack: Vec<CmakeIfFrame> = Vec::new();
    let mut current_id: Option<String> = None;

    for raw_line in cmake.lines() {
        let line = strip_cmake_comment(raw_line).trim();
        let Some((cmd, args)) = split_cmake_command(line) else {
            continue;
        };
        let tokens = tokenize_cmake_args(args);
        if cmd.eq_ignore_ascii_case("if") {
            let parent_active = stack.last().is_none_or(|f| f.current_active);
            let cond = eval_flavor_condition(&tokens, flavor);
            stack.push(CmakeIfFrame {
                parent_active,
                branch_taken: cond == CmakeCond::True,
                current_active: parent_active && cond == CmakeCond::True,
                unknown: cond == CmakeCond::Unknown,
            });
        } else if cmd.eq_ignore_ascii_case("elseif") {
            if let Some(top) = stack.last_mut() {
                if top.branch_taken {
                    top.current_active = false;
                } else {
                    let cond = eval_flavor_condition(&tokens, flavor);
                    if cond == CmakeCond::Unknown {
                        top.unknown = true;
                    }
                    top.current_active = top.parent_active && cond == CmakeCond::True;
                    if cond == CmakeCond::True {
                        top.branch_taken = true;
                    }
                }
            }
        } else if cmd.eq_ignore_ascii_case("else") {
            if let Some(top) = stack.last_mut() {
                top.current_active = top.parent_active && !top.branch_taken && !top.unknown;
                top.branch_taken = true;
            }
        } else if cmd.eq_ignore_ascii_case("endif") {
            stack.pop();
        } else if cmd.eq_ignore_ascii_case("set")
            && stack.last().is_none_or(|f| f.current_active)
            && tokens.len() >= 2
            && !tokens[0].quoted
            && tokens[0].text == "APPLICATION_ID"
        {
            let mut value = tokens[1].text.clone();
            if let Some(existing) = &current_id {
                value = value.replace("${APPLICATION_ID}", existing);
            }
            if let Some(flavor) = flavor {
                value = value.replace("${FLUTTER_APP_FLAVOR}", flavor);
            }
            if !value.is_empty() && !value.contains("${") {
                current_id = Some(value);
            }
        }
    }

    current_id
}

fn strip_cmake_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn split_cmake_command(line: &str) -> Option<(&str, &str)> {
    let open = line.find('(')?;
    let cmd = line[..open].trim();
    if cmd.is_empty() || !cmd.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let rest = &line[open + 1..];
    let mut in_quotes = false;
    let mut escaped = false;
    let mut depth = 1usize;
    for (idx, ch) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            '(' if !in_quotes => depth += 1,
            ')' if !in_quotes => {
                depth -= 1;
                if depth == 0 {
                    return Some((cmd, &rest[..idx]));
                }
            }
            _ => {}
        }
    }
    None
}

fn tokenize_cmake_args(args: &str) -> Vec<CmakeToken> {
    let mut tokens = Vec::new();
    let mut chars = args.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        if ch == '"' {
            chars.next();
            let mut text = String::new();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if let Some(next) = chars.next() {
                        text.push(next);
                    }
                } else if c == '"' {
                    break;
                } else {
                    text.push(c);
                }
            }
            tokens.push(CmakeToken { text, quoted: true });
        } else {
            let mut text = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                text.push(c);
                chars.next();
            }
            tokens.push(CmakeToken {
                text,
                quoted: false,
            });
        }
    }
    tokens
}

fn eval_flavor_condition(tokens: &[CmakeToken], flavor: Option<&str>) -> CmakeCond {
    if tokens.is_empty() {
        return CmakeCond::Unknown;
    }
    // Lowest precedence: OR.
    if let Some(pos) = tokens.iter().position(|t| !t.quoted && t.text == "OR") {
        let lhs = eval_flavor_condition(&tokens[..pos], flavor);
        let rhs = eval_flavor_condition(&tokens[pos + 1..], flavor);
        return lhs.or(rhs);
    }
    // Next precedence: AND.
    if let Some(pos) = tokens.iter().position(|t| !t.quoted && t.text == "AND") {
        let lhs = eval_flavor_condition(&tokens[..pos], flavor);
        let rhs = eval_flavor_condition(&tokens[pos + 1..], flavor);
        return lhs.and(rhs);
    }
    // Unary NOT.
    if !tokens[0].quoted && tokens[0].text == "NOT" {
        return eval_flavor_condition(&tokens[1..], flavor).not();
    }
    // DEFINED FLUTTER_APP_FLAVOR
    if tokens.len() == 2
        && !tokens[0].quoted
        && tokens[0].text == "DEFINED"
        && tokens[1].text == "FLUTTER_APP_FLAVOR"
    {
        return CmakeCond::from_bool(flavor.is_some());
    }
    // FLUTTER_APP_FLAVOR / "${FLUTTER_APP_FLAVOR}"
    if tokens.len() == 1
        && ((!tokens[0].quoted && tokens[0].text == "FLUTTER_APP_FLAVOR")
            || tokens[0].text == "${FLUTTER_APP_FLAVOR}")
    {
        return CmakeCond::from_bool(flavor.is_some());
    }
    // <lhs> STREQUAL <rhs>
    if tokens.len() == 3 && !tokens[1].quoted && tokens[1].text == "STREQUAL" {
        let is_flavor_ref = |t: &CmakeToken| {
            (!t.quoted && t.text == "FLUTTER_APP_FLAVOR") || t.text == "${FLUTTER_APP_FLAVOR}"
        };
        fn resolve<'a>(t: &'a CmakeToken, flavor: Option<&'a str>) -> Option<&'a str> {
            if t.text == "${FLUTTER_APP_FLAVOR}" {
                Some(flavor.unwrap_or(""))
            } else if !t.quoted && t.text == "FLUTTER_APP_FLAVOR" {
                Some(flavor.unwrap_or("FLUTTER_APP_FLAVOR"))
            } else if t.text.contains("${") {
                None
            } else {
                Some(t.text.as_str())
            }
        }
        if (is_flavor_ref(&tokens[0]) || is_flavor_ref(&tokens[2]))
            && let (Some(lhs), Some(rhs)) =
                (resolve(&tokens[0], flavor), resolve(&tokens[2], flavor))
        {
            return CmakeCond::from_bool(lhs == rhs);
        }
    }
    CmakeCond::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Platform;
    use std::path::PathBuf;

    fn vars(entries: &[(&str, &str)]) -> Variables {
        entries
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn renders_defined_variables_only() {
        let v = vars(&[("APP_VERSION", "1.2.3"), ("APP_NAME", "demo")]);
        assert_eq!(
            render_variables("Version: ${APP_VERSION}\nPackage: ${APP_NAME}", &v),
            "Version: 1.2.3\nPackage: demo"
        );
        // Unknown names, shell expansions and other `$` uses pass through.
        assert_eq!(
            render_variables("${HOME}/x $1 $(dirname \"$0\") $ ${ ${APP_NAME", &v),
            "${HOME}/x $1 $(dirname \"$0\") $ ${ ${APP_NAME"
        );
        assert_eq!(
            render_variables("%{buildroot}%{_bindir} Exec=demo %U", &v),
            "%{buildroot}%{_bindir} Exec=demo %U"
        );
    }

    #[test]
    fn dollar_dollar_brace_is_a_literal() {
        let v = vars(&[("APP_NAME", "demo")]);
        assert_eq!(render_variables("$${APP_NAME}", &v), "${APP_NAME}");
        assert_eq!(render_variables("$$ $${", &v), "$$ ${");
        assert_eq!(render_variables("ünï ${APP_NAME}ç", &v), "ünï demoç");
    }

    #[test]
    fn settings_parse_project_and_env() {
        let value: Value = serde_yaml::from_str(
            r#"
project:
  name: ignored
  display_name: Hello World
  app_id: dev.example.hello
  icon: assets/logo.png
  license: MIT
  maintainer: Jane Doe <jane@example.com>
env:
  SUPPORT: team@example.com
  LEVEL: 3
  TOKEN: ${MY_TOKEN}
  MISSING: ${NOT_SET}
stores: {}
"#,
        )
        .unwrap();
        let settings = ProjectSettings::from_value(&value, |name| {
            (name == "MY_TOKEN").then(|| "secret".to_string())
        })
        .unwrap();
        assert_eq!(settings.display_name.as_deref(), Some("Hello World"));
        assert_eq!(settings.app_id.as_deref(), Some("dev.example.hello"));
        assert_eq!(settings.icon.as_deref(), Some("assets/logo.png"));
        assert_eq!(settings.license.as_deref(), Some("MIT"));
        assert_eq!(
            settings.maintainer.as_deref(),
            Some("Jane Doe <jane@example.com>")
        );
        assert_eq!(settings.description, None);
        assert_eq!(
            settings.env,
            vars(&[
                ("LEVEL", "3"),
                ("MISSING", ""),
                ("SUPPORT", "team@example.com"),
                ("TOKEN", "secret"),
            ])
        );
    }

    #[test]
    fn env_may_not_redefine_builtins() {
        let value: Value = serde_yaml::from_str("env:\n  APP_VERSION: 9.9.9\n").unwrap();
        let err = ProjectSettings::from_value(&value, |_| None).unwrap_err();
        assert!(err.to_string().contains("env.APP_VERSION"));
    }

    #[test]
    fn load_falls_back_to_pubspec_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yaml");
        let pubspec = dir.path().join("pubspec.yaml");
        std::fs::write(
            &config,
            "project:\n  homepage: https://own.example\n  install_dir: /opt/apps/${PACKAGE_NAME}\n",
        )
        .unwrap();
        std::fs::write(
            &pubspec,
            "name: demo\ndescription: From pubspec\nhomepage: https://pub.example\n",
        )
        .unwrap();
        let settings = ProjectSettings::load_from(&config, &pubspec).unwrap();
        assert_eq!(settings.description.as_deref(), Some("From pubspec"));
        assert_eq!(settings.homepage.as_deref(), Some("https://own.example"));
        assert_eq!(
            settings.install_dir.as_deref(),
            Some("/opt/apps/${PACKAGE_NAME}")
        );

        let missing =
            ProjectSettings::load_from(&dir.path().join("none.yaml"), &dir.path().join("none"))
                .unwrap();
        assert!(missing.env.is_empty());
        assert_eq!(missing.description, None);
    }

    #[test]
    fn package_variables_cover_app_and_build() {
        let directory = tempfile::tempdir().unwrap();
        let config = PackageConfig {
            app_name: "hello_world".into(),
            app_binary_name: "hello-world".into(),
            app_version: "1.2.3+4".into(),
            build_mode: "release".into(),
            platform: Platform::Linux,
            flavor: None,
            channel: Some("beta".into()),
            layout: None,
            artifact_name: None,
            package_format: "deb".into(),
            is_installer: false,
            build_output_dir: directory.path().join("bundle"),
            build_output_files: vec![],
            output_dir: directory.path().join("dist"),
            packaging_root: None,
            environment: Default::default(),
        };
        let settings = ProjectSettings {
            env: vars(&[("SUPPORT", "team@example.com")]),
            ..Default::default()
        };
        let v = config.package_variables(&settings);
        assert_eq!(v["APP_NAME"], "hello_world");
        assert_eq!(v["APP_BINARY_NAME"], "hello-world");
        assert_eq!(v["APP_DISPLAY_NAME"], "hello_world");
        assert_eq!(v["BUILD_NAME"], "1.2.3");
        assert_eq!(v["BUILD_NUMBER"], "4");
        assert_eq!(v["FLAVOR"], "");
        assert_eq!(v["CHANNEL"], "beta");
        assert_eq!(v["PLATFORM"], "linux");
        assert_eq!(v["PACKAGE_FORMAT"], "deb");
        assert_eq!(v["PACKAGE_LAYOUT"], "");
        assert!(
            environment_variables(&v).all(|(k, _)| k != "PACKAGE_LAYOUT"),
            "empty PACKAGE_LAYOUT must not be exported to process environment"
        );
        assert_eq!(
            Path::new(&v["BUILD_OUTPUT_DIRECTORY"]),
            config.build_output_dir
        );
        assert_eq!(v["SUPPORT"], "team@example.com");

        let with_layout = PackageConfig {
            layout: Some("uos".into()),
            ..config.clone()
        };
        let vl = with_layout.package_variables(&settings);
        assert_eq!(vl["PACKAGE_LAYOUT"], "uos");
        assert!(
            environment_variables(&vl).any(|(k, val)| k == "PACKAGE_LAYOUT" && val == "uos"),
            "non-empty PACKAGE_LAYOUT must be exported to process environment"
        );

        let unnumbered = PackageConfig {
            app_version: "1.2.3".into(),
            ..config
        };
        assert_eq!(unnumbered.package_variables(&settings)["BUILD_NUMBER"], "");
    }

    #[test]
    fn linux_app_id_falls_back_to_cmake_then_binary() {
        let dir = tempfile::tempdir().unwrap();
        let cmake = dir.path().join("CMakeLists.txt");
        std::fs::write(
            &cmake,
            "set(BINARY_NAME \"hola\")\nset(APPLICATION_ID \"dev.example.hola\")\n",
        )
        .unwrap();
        let config = PackageConfig {
            app_name: "hola".into(),
            app_binary_name: "hola".into(),
            app_version: "1.0.0".into(),
            build_mode: "release".into(),
            platform: Platform::Linux,
            flavor: None,
            channel: None,
            layout: None,
            artifact_name: None,
            package_format: "deb".into(),
            is_installer: false,
            build_output_dir: PathBuf::new(),
            build_output_files: vec![],
            output_dir: PathBuf::new(),
            packaging_root: None,
            environment: Default::default(),
        };
        let from_cmake = ProjectSettings::default().with_linux_application_id(&cmake);
        assert_eq!(
            config.package_variables(&from_cmake)["APP_ID"],
            "dev.example.hola"
        );
        let explicit = ProjectSettings {
            app_id: Some("dev.example.other".into()),
            ..from_cmake.clone()
        };
        assert_eq!(
            config.package_variables(&explicit)["APP_ID"],
            "dev.example.other"
        );
        let none =
            ProjectSettings::default().with_linux_application_id(&dir.path().join("missing"));
        assert_eq!(config.package_variables(&none)["APP_ID"], "hola");
        // Other platforms only use `project.app_id`.
        let android = PackageConfig {
            platform: Platform::Android,
            ..config
        };
        assert_eq!(android.package_variables(&from_cmake)["APP_ID"], "");
    }

    #[test]
    fn linux_application_id_respects_flavor_conditionals() {
        let cmake = r#"
cmake_minimum_required(VERSION 3.13)
set(BINARY_NAME "my_app")
set(APPLICATION_ID "com.example.my_app")

add_subdirectory(${FLUTTER_MANAGED_DIR})

if(DEFINED FLUTTER_APP_FLAVOR)
  if(FLUTTER_APP_FLAVOR STREQUAL "staging")
    set(APPLICATION_ID "com.example.my_app.staging")
  elseif("${FLUTTER_APP_FLAVOR}" STREQUAL "production")
    set(APPLICATION_ID "com.example.my_app.prod")
  endif()
endif()
"#;
        assert_eq!(
            parse_linux_application_id(cmake, None).as_deref(),
            Some("com.example.my_app")
        );
        assert_eq!(
            parse_linux_application_id(cmake, Some("")).as_deref(),
            Some("com.example.my_app")
        );
        assert_eq!(
            parse_linux_application_id(cmake, Some("staging")).as_deref(),
            Some("com.example.my_app.staging")
        );
        assert_eq!(
            parse_linux_application_id(cmake, Some("production")).as_deref(),
            Some("com.example.my_app.prod")
        );
        assert_eq!(
            parse_linux_application_id(cmake, Some("dev")).as_deref(),
            Some("com.example.my_app")
        );

        // Interpolation and else() branch.
        let interpolated = r#"
set(APPLICATION_ID "com.example.app")
if(DEFINED FLUTTER_APP_FLAVOR AND NOT FLUTTER_APP_FLAVOR STREQUAL "prod")
  set(APPLICATION_ID "${APPLICATION_ID}.${FLUTTER_APP_FLAVOR}")
endif()
"#;
        assert_eq!(
            parse_linux_application_id(interpolated, Some("staging")).as_deref(),
            Some("com.example.app.staging")
        );
        assert_eq!(
            parse_linux_application_id(interpolated, Some("prod")).as_deref(),
            Some("com.example.app")
        );
        assert_eq!(
            parse_linux_application_id(interpolated, None).as_deref(),
            Some("com.example.app")
        );

        // Unrelated conditionals and comments do not override APPLICATION_ID.
        let unrelated = r#"
# set(APPLICATION_ID "com.example.commented")
set(APPLICATION_ID "com.example.base")
if(SOME_OTHER_OPTION)
  set(APPLICATION_ID "com.example.other")
else()
  set(APPLICATION_ID "com.example.other_else")
endif()
"#;
        assert_eq!(
            parse_linux_application_id(unrelated, Some("staging")).as_deref(),
            Some("com.example.base")
        );
    }

    #[test]
    fn cargo_manifest_fills_missing_project_settings() {
        let dir = tempfile::tempdir().unwrap();
        let cargo_toml = dir.path().join("Cargo.toml");
        std::fs::write(
            &cargo_toml,
            r#"
[workspace.package]
license = "Apache-2.0"
homepage = "https://workspace.example.com"

[package]
name = "gpui-demo"
version = "0.2.0"
description = "A fast GPUI desktop app"
authors = ["Jane Doe <jane@example.com>", "Other <other@example.com>"]
license.workspace = true
homepage.workspace = true
"#,
        )
        .unwrap();

        let settings = ProjectSettings {
            description: Some("Override from config".into()),
            ..Default::default()
        }
        .with_cargo_manifest(&cargo_toml);

        assert_eq!(
            settings.description.as_deref(),
            Some("Override from config")
        );
        assert_eq!(
            settings.homepage.as_deref(),
            Some("https://workspace.example.com")
        );
        assert_eq!(settings.license.as_deref(), Some("Apache-2.0"));
        assert_eq!(
            settings.maintainer.as_deref(),
            Some("Jane Doe <jane@example.com>")
        );
    }

    #[test]
    fn rune_config_and_cargo_metadata_respect_precedence() {
        let dir = tempfile::tempdir().unwrap();
        let config_yaml = dir.path().join("config.yaml");
        let pubspec = dir.path().join("pubspec.yaml");
        let cargo_toml = dir.path().join("Cargo.toml");
        let rune_toml = dir.path().join("rune.toml");

        std::fs::write(
            &config_yaml,
            "project:\n  display_name: From Fastforge Config\n",
        )
        .unwrap();
        std::fs::write(
            &cargo_toml,
            r#"
[package]
name = "rune-demo"
version = "0.1.0"
description = "Rune package description"
homepage = "https://rune.example.com"
license = "MIT"
authors = ["Rune Dev <dev@example.com>"]

[package.metadata.rune.bundle]
name = "From Cargo Metadata"
id = "com.example.from-cargo"
icon = "assets/cargo-icon.png"
"#,
        )
        .unwrap();
        std::fs::write(
            &rune_toml,
            r#"
[bundle]
name = "From Rune Toml"
id = "com.example.from-rune-toml"
"#,
        )
        .unwrap();

        // Precedence: Cargo.toml [package] < [package.metadata.rune.bundle] < rune.toml [bundle] < .fastforge/config.yaml
        let settings = ProjectSettings::load_from(&config_yaml, &pubspec)
            .unwrap()
            .with_rune_config(&rune_toml)
            .with_cargo_manifest(&cargo_toml);

        // .fastforge/config.yaml wins over rune.toml and Cargo.toml
        assert_eq!(
            settings.display_name.as_deref(),
            Some("From Fastforge Config")
        );
        // rune.toml wins over [package.metadata.rune.bundle]
        assert_eq!(
            settings.app_id.as_deref(),
            Some("com.example.from-rune-toml")
        );
        // icon falls back to [package.metadata.rune.bundle] (resolved relative to Cargo.toml dir)
        assert_eq!(
            settings.icon.as_deref(),
            Some(
                dir.path()
                    .join("assets/cargo-icon.png")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        // Cargo.toml [package] metadata still fills remaining fields
        assert_eq!(
            settings.description.as_deref(),
            Some("Rune package description")
        );
        assert_eq!(
            settings.homepage.as_deref(),
            Some("https://rune.example.com")
        );
        assert_eq!(settings.license.as_deref(), Some("MIT"));
        assert_eq!(
            settings.maintainer.as_deref(),
            Some("Rune Dev <dev@example.com>")
        );

        // Without .fastforge/config.yaml, rune.toml supplies display_name.
        let without_config = ProjectSettings::default()
            .with_rune_config(&rune_toml)
            .with_cargo_manifest(&cargo_toml);
        assert_eq!(
            without_config.display_name.as_deref(),
            Some("From Rune Toml")
        );
    }
}
