use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, anyhow};
use async_trait::async_trait;
use fastforge_core::signing::{Redacted, SecretInput, TempSecretFile};
use minact_core::actions::{Action, ActionContext, ActionOutput};
use minact_core::workflow::Workflow;
use minact_core::{StepConclusion, WorkflowError};

/// Prefix for internal environment variables injected into `Workflow.env` to
/// bridge `${{ secrets.* }}` expressions into `minact-core`.
pub const INTERNAL_SECRET_ENV_PREFIX: &str = "__FASTFORGE_SECRET_";
const MISSING_SECRET_ENV: &str = "__FASTFORGE_SECRET__MISSING__";

/// Secret store loaded from `--secret-file` and `--secret` flags.
///
/// All values are wrapped in [`Redacted`] so secrets never appear in `Debug`
/// output or error chains.
#[derive(Debug, Clone, Default)]
pub struct WorkflowSecrets {
    entries: BTreeMap<String, Redacted<String>>,
}

impl WorkflowSecrets {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts a secret key/value pair.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let key = key.into();
        if !key.trim().is_empty() {
            self.entries.insert(key, Redacted::new(value.into()));
        }
    }

    /// Loads secrets from a `.env` / `.secrets` file (`KEY=VALUE`, optional
    /// `export `, single/double quotes, `#` comments).
    pub fn load_file(&mut self, path: &Path) -> Result<()> {
        let content = fs::read_to_string(path)
            .with_context(|| format!("failed to read secret file `{}`", path.display()))?;
        for (key, value) in parse_dotenv(&content) {
            self.insert(key, value);
        }
        Ok(())
    }

    /// Parses a CLI `--secret` argument: `KEY=VALUE` sets the literal value,
    /// while bare `KEY` reads `KEY` from the current process environment.
    pub fn load_cli_spec(&mut self, spec: &str) -> Result<()> {
        if let Some((key, value)) = spec.split_once('=') {
            let key = key.trim();
            if key.is_empty() {
                return Err(anyhow!("invalid --secret `{spec}`: empty key"));
            }
            self.insert(key.to_string(), value.to_string());
            Ok(())
        } else {
            let key = spec.trim();
            if key.is_empty() {
                return Err(anyhow!("invalid --secret: empty key"));
            }
            let value = std::env::var(key).map_err(|_| {
                anyhow!("--secret `{key}` has no value and environment variable `{key}` is not set")
            })?;
            self.insert(key.to_string(), value);
            Ok(())
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(Redacted::expose_str).or_else(|| {
            self.entries
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.expose_str())
        })
    }

    pub fn values(&self) -> impl Iterator<Item = &str> {
        self.entries.values().map(Redacted::expose_str)
    }
}

/// Parses `.env` / `.secrets` text into `(key, value)` pairs.
pub fn parse_dotenv(content: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let body = line
            .strip_prefix("export ")
            .or_else(|| line.strip_prefix("export\t"))
            .map(str::trim_start)
            .unwrap_or(line);
        let Some((raw_key, raw_val)) = body.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        if key.is_empty() {
            continue;
        }
        let value = parse_dotenv_value(raw_val.trim());
        out.push((key.to_string(), value));
    }
    out
}

fn parse_dotenv_value(raw: &str) -> String {
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(ch);
            }
        }
        return out;
    }
    if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        return raw[1..raw.len() - 1].to_string();
    }
    // Strip unquoted inline `# comment` when preceded by whitespace.
    if let Some(idx) = raw.find(" #") {
        return raw[..idx].trim_end().to_string();
    }
    raw.to_string()
}

/// Redacts secret values (and non-trivial lines of multi-line secrets) from
/// workflow logs with `***`, matching GitHub Actions `::add-mask::`.
#[derive(Debug, Clone, Default)]
pub struct SecretMasker {
    /// Sorted longest-first so shorter substrings do not partially mask longer secrets.
    masks: Vec<String>,
}

impl SecretMasker {
    pub fn from_secrets(secrets: &WorkflowSecrets) -> Self {
        let mut masker = Self::default();
        for value in secrets.values() {
            masker.add_secret(value);
        }
        masker
    }

    pub fn add_secret(&mut self, secret: &str) {
        if secret.is_empty() {
            return;
        }
        self.push_unique(secret.to_string());
        if secret.contains('\n') {
            for line in secret.lines() {
                let trimmed = line.trim();
                if trimmed.len() >= 4 {
                    self.push_unique(trimmed.to_string());
                }
            }
        }
        self.masks.sort_by_key(|m| std::cmp::Reverse(m.len()));
    }

    fn push_unique(&mut self, value: String) {
        if !value.is_empty() && !self.masks.iter().any(|existing| existing == &value) {
            self.masks.push(value);
        }
    }

    /// Replaces all registered secret values in `text` with `***`.
    pub fn mask(&self, text: &str) -> String {
        if self.masks.is_empty() || text.is_empty() {
            return text.to_string();
        }
        let mut out = text.to_string();
        for secret in &self.masks {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), "***");
            }
        }
        out
    }
}

/// Rewrites `${{ secrets.<KEY> }}` (and bare `if:` expressions) across a parsed
/// [`Workflow`] to internal `env.__FASTFORGE_SECRET_<KEY>` variables populated
/// from `secrets`, without modifying `minact-core`.
pub fn inject_secrets_into_workflow(workflow: &mut Workflow, secrets: &WorkflowSecrets) {
    let mut injected: BTreeMap<String, String> = BTreeMap::new();

    // Top-level workflow `env:` values are copied verbatim by minact without
    // expression evaluation, so expand `${{ secrets.<KEY> }}` directly here.
    let top_env: HashMap<String, String> = workflow
        .env
        .iter()
        .map(|(k, v)| (k.clone(), expand_secrets_directly(v, secrets)))
        .collect();
    workflow.env = top_env;

    for job in workflow.jobs.values_mut() {
        if let Some(cond) = job.if_condition.as_mut() {
            *cond = rewrite_condition_secrets(cond, secrets, &mut injected);
        }
        for val in job.env.values_mut() {
            *val = rewrite_template_secrets(val, secrets, &mut injected);
        }
        if let Some(runs_on) = job.runs_on.as_mut() {
            *runs_on = rewrite_template_secrets(runs_on, secrets, &mut injected);
        }
        if let Some(outputs) = job.outputs.as_mut() {
            for val in outputs.values_mut() {
                *val = rewrite_template_secrets(val, secrets, &mut injected);
            }
        }
        if let Some(container) = job.container.as_mut() {
            container.image = rewrite_template_secrets(&container.image, secrets, &mut injected);
            for val in container.env.values_mut() {
                *val = rewrite_template_secrets(val, secrets, &mut injected);
            }
        }
        for step in &mut job.steps {
            if let Some(cond) = step.if_condition.as_mut() {
                *cond = rewrite_condition_secrets(cond, secrets, &mut injected);
            }
            for val in step.env.values_mut() {
                *val = rewrite_template_secrets(val, secrets, &mut injected);
            }
            for val in step.with.values_mut() {
                *val = rewrite_template_secrets(val, secrets, &mut injected);
            }
            if let Some(run) = step.run.as_mut() {
                *run = rewrite_template_secrets(run, secrets, &mut injected);
            }
            if let Some(wd) = step.working_directory.as_mut() {
                *wd = rewrite_template_secrets(wd, secrets, &mut injected);
            }
        }
    }

    for (env_key, secret_val) in injected {
        workflow.env.insert(env_key, secret_val);
    }
}

fn expand_secrets_directly(template: &str, secrets: &WorkflowSecrets) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("${{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 3..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let expr = after[..end].trim();
        if let Some(key) = parse_pure_secret_expr(expr) {
            out.push_str(secrets.get(&key).unwrap_or(""));
        } else {
            out.push_str("${{");
            out.push_str(&after[..end]);
            out.push_str("}}");
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

fn parse_pure_secret_expr(expr: &str) -> Option<String> {
    if let Some(rest) = expr.strip_prefix("secrets.")
        && !rest.is_empty()
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Some(rest.to_string());
    }
    if let Some(inner) = expr
        .strip_prefix("secrets['")
        .and_then(|s| s.strip_suffix("']"))
        .or_else(|| {
            expr.strip_prefix("secrets[\"")
                .and_then(|s| s.strip_suffix("\"]"))
        })
        && !inner.is_empty()
    {
        return Some(inner.to_string());
    }
    None
}

fn rewrite_condition_secrets(
    cond: &str,
    secrets: &WorkflowSecrets,
    injected: &mut BTreeMap<String, String>,
) -> String {
    if cond.contains("${{") {
        rewrite_template_secrets(cond, secrets, injected)
    } else {
        rewrite_expr_secrets(cond, secrets, injected)
    }
}

fn rewrite_template_secrets(
    template: &str,
    secrets: &WorkflowSecrets,
    injected: &mut BTreeMap<String, String>,
) -> String {
    if !template.contains("${{") || !template.contains("secrets") {
        return template.to_string();
    }
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("${{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 3..];
        let Some(end) = find_expr_close(after) else {
            out.push_str(&rest[start..]);
            return out;
        };
        let expr = &after[..end];
        let rewritten = rewrite_expr_secrets(expr, secrets, injected);
        out.push_str("${{");
        out.push_str(&rewritten);
        out.push_str("}}");
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

fn find_expr_close(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut in_single = false;
    while i < bytes.len() {
        if in_single {
            if bytes[i] == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'\'' {
            in_single = true;
            i += 1;
            continue;
        }
        if bytes[i] == b'}' && i + 1 < bytes.len() && bytes[i + 1] == b'}' {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Rewrites `secrets.FOO`, `secrets['FOO']`, and `secrets["FOO"]` inside an
/// expression while ignoring string literals.
fn rewrite_expr_secrets(
    expr: &str,
    secrets: &WorkflowSecrets,
    injected: &mut BTreeMap<String, String>,
) -> String {
    let bytes = expr.as_bytes();
    let mut out = String::with_capacity(expr.len());
    let mut i = 0;
    let mut in_single = false;
    let mut in_double = false;

    while let Some(ch) = expr[i..].chars().next() {
        let ch_len = ch.len_utf8();
        if in_single {
            out.push(ch);
            if ch == '\'' {
                if expr[i + ch_len..].starts_with('\'') {
                    out.push('\'');
                    i += ch_len + 1;
                    continue;
                }
                in_single = false;
            }
            i += ch_len;
            continue;
        }
        if in_double {
            out.push(ch);
            if ch == '\\'
                && let Some(escaped) = expr[i + ch_len..].chars().next()
            {
                out.push(escaped);
                i += ch_len + escaped.len_utf8();
                continue;
            }
            if ch == '"' {
                in_double = false;
            }
            i += ch_len;
            continue;
        }

        if ch == '\'' {
            in_single = true;
            out.push('\'');
            i += ch_len;
            continue;
        }
        if ch == '"' {
            in_double = true;
            out.push('"');
            i += ch_len;
            continue;
        }

        let boundary_before = i == 0 || !is_ident_char(bytes[i - 1]);
        if boundary_before && expr[i..].starts_with("secrets") {
            let after_kw = i + "secrets".len();
            if after_kw < bytes.len() && bytes[after_kw] == b'.' {
                let mut end = after_kw + 1;
                while end < bytes.len() && is_ident_char(bytes[end]) {
                    end += 1;
                }
                if end > after_kw + 1 {
                    let key = &expr[after_kw + 1..end];
                    let env_ref = register_secret_env(key, secrets, injected);
                    out.push_str(&env_ref);
                    i = end;
                    continue;
                }
            } else if after_kw + 2 < bytes.len()
                && bytes[after_kw] == b'['
                && matches!(bytes[after_kw + 1], b'\'' | b'"')
            {
                let quote = bytes[after_kw + 1];
                if let Some(rel_close) = expr[after_kw + 2..].find(quote as char) {
                    let key_end = after_kw + 2 + rel_close;
                    if key_end + 1 < bytes.len() && bytes[key_end + 1] == b']' {
                        let key = &expr[after_kw + 2..key_end];
                        let env_ref = register_secret_env(key, secrets, injected);
                        out.push_str(&env_ref);
                        i = key_end + 2;
                        continue;
                    }
                }
            }
        }

        out.push(ch);
        i += ch_len;
    }

    out
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn register_secret_env(
    key: &str,
    secrets: &WorkflowSecrets,
    injected: &mut BTreeMap<String, String>,
) -> String {
    if let Some(val) = secrets.get(key) {
        let sanitized: String = key
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let env_name = format!("{INTERNAL_SECRET_ENV_PREFIX}{sanitized}");
        injected.insert(env_name.clone(), val.to_string());
        format!("env.{env_name}")
    } else {
        format!("env.{MISSING_SECRET_ENV}")
    }
}

/// Merges workflow/job/step `env:` (stripping internal secret bridge keys)
/// underneath the current process environment (process env takes precedence,
/// matching `FastforgePackageAction`).
pub fn merge_action_env(ctx: &ActionContext) -> HashMap<String, String> {
    let mut env: HashMap<String, String> = ctx
        .env
        .iter()
        .filter(|(k, _)| !k.starts_with(INTERNAL_SECRET_ENV_PREFIX))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    env.extend(std::env::vars());
    env
}

// ---------------------------------------------------------------------------
// Built-in action: fastforgedev/actions/signing
// ---------------------------------------------------------------------------

pub struct FastforgeSigningAction;

#[async_trait]
impl Action for FastforgeSigningAction {
    fn id(&self) -> &'static str {
        "fastforgedev/actions/signing"
    }

    fn validate(&self, ctx: &ActionContext) -> Result<(), WorkflowError> {
        let has_platform = ctx
            .inputs
            .get("platform")
            .is_some_and(|s| !s.trim().is_empty());
        let has_any_input = [
            "keystore",
            "keystore-base64",
            "certificate-path",
            "certificate-base64",
            "provisioning-profile-path",
            "provisioning-profile-base64",
            "action",
        ]
        .iter()
        .any(|k| ctx.inputs.get(*k).is_some_and(|s| !s.trim().is_empty()));

        if !has_platform && !has_any_input {
            return Err(WorkflowError::Other(
                "fastforgedev/actions/signing requires `platform` (`android` | `apple` | `ios` | `macos`) or signing inputs"
                    .to_string(),
            ));
        }
        Ok(())
    }

    async fn run(&self, ctx: &ActionContext) -> Result<ActionOutput, WorkflowError> {
        let work_dir = ctx
            .working_directory
            .clone()
            .unwrap_or_else(|| ctx.workspace.clone());
        let merged_env = merge_action_env(ctx);

        let platform = infer_signing_platform(&ctx.inputs)?;
        let action_mode = ctx
            .inputs
            .get("action")
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_else(|| "setup".to_string());

        match platform.as_str() {
            "android" => {
                if action_mode == "clean" {
                    run_android_signing_clean(&work_dir, &ctx.inputs)
                } else {
                    run_android_signing_setup(&work_dir, &ctx.inputs, &merged_env)
                }
            }
            "apple" | "ios" | "macos" => {
                if action_mode == "clean" {
                    run_apple_signing_clean(&ctx.inputs)
                } else {
                    run_apple_signing_setup(&work_dir, &ctx.inputs, &merged_env)
                }
            }
            other => Err(WorkflowError::Other(format!(
                "unsupported signing platform `{other}` (expected `android`, `apple`, `ios`, or `macos`)"
            ))),
        }
    }
}

fn infer_signing_platform(inputs: &HashMap<String, String>) -> Result<String, WorkflowError> {
    if let Some(p) = inputs
        .get("platform")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        return Ok(p);
    }
    if inputs.contains_key("keystore") || inputs.contains_key("keystore-base64") {
        return Ok("android".to_string());
    }
    if inputs.contains_key("certificate-base64")
        || inputs.contains_key("certificate-path")
        || inputs.contains_key("provisioning-profile-base64")
        || inputs.contains_key("provisioning-profile-path")
        || inputs.contains_key("keychain-name")
    {
        return Ok("apple".to_string());
    }
    Err(WorkflowError::Other(
        "could not infer `platform` for fastforgedev/actions/signing; pass `platform: android` or `platform: apple`"
            .to_string(),
    ))
}

fn resolve_input_or_env(
    inputs: &HashMap<String, String>,
    env: &HashMap<String, String>,
    input_key: &str,
    env_keys: &[&str],
) -> Option<String> {
    if let Some(v) = inputs.get(input_key).filter(|s| !s.is_empty()) {
        return Some(v.clone());
    }
    for key in env_keys {
        if let Some(v) = env.get(*key).filter(|s| !s.is_empty()) {
            return Some(v.clone());
        }
    }
    None
}

fn run_android_signing_setup(
    work_dir: &Path,
    inputs: &HashMap<String, String>,
    env: &HashMap<String, String>,
) -> Result<ActionOutput, WorkflowError> {
    let keystore_input = if let Some(path) = resolve_input_or_env(
        inputs,
        env,
        "keystore",
        &["FASTFORGE_ANDROID_KEYSTORE", "ANDROID_KEYSTORE_PATH"],
    ) {
        SecretInput::from_path(resolve_rel_path(work_dir, &path))
    } else if let Some(b64) = resolve_input_or_env(
        inputs,
        env,
        "keystore-base64",
        &[
            "FASTFORGE_ANDROID_KEYSTORE_BASE64",
            "ANDROID_KEYSTORE_BASE64",
        ],
    ) {
        SecretInput::from_base64(b64)
    } else {
        return Err(WorkflowError::Other(
            "Android signing requires `keystore` or `keystore-base64` (or ANDROID_KEYSTORE_BASE64 env)"
                .to_string(),
        ));
    };

    let store_password = resolve_input_or_env(
        inputs,
        env,
        "store-password",
        &[
            "FASTFORGE_ANDROID_STORE_PASSWORD",
            "ANDROID_STORE_PASSWORD",
            "KEYSTORE_PASSWORD",
        ],
    )
    .ok_or_else(|| {
        WorkflowError::Other(
            "Android signing requires `store-password` (or ANDROID_STORE_PASSWORD env)".to_string(),
        )
    })?;

    let key_alias = resolve_input_or_env(
        inputs,
        env,
        "key-alias",
        &[
            "FASTFORGE_ANDROID_KEY_ALIAS",
            "ANDROID_KEY_ALIAS",
            "KEY_ALIAS",
        ],
    )
    .ok_or_else(|| {
        WorkflowError::Other(
            "Android signing requires `key-alias` (or ANDROID_KEY_ALIAS env)".to_string(),
        )
    })?;

    let key_password = resolve_input_or_env(
        inputs,
        env,
        "key-password",
        &[
            "FASTFORGE_ANDROID_KEY_PASSWORD",
            "ANDROID_KEY_PASSWORD",
            "KEY_PASSWORD",
        ],
    )
    .unwrap_or_else(|| store_password.clone());

    let props_path = inputs
        .get("properties-path")
        .filter(|s| !s.trim().is_empty())
        .map(|p| resolve_rel_path(work_dir, p))
        .unwrap_or_else(|| default_android_properties_path(work_dir));
    let props_dir = props_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(work_dir);

    let keystore_path = match (
        &keystore_input,
        inputs.get("keystore-out").filter(|s| !s.trim().is_empty()),
    ) {
        (SecretInput::Path(existing), None) => {
            if !existing.is_file() {
                return Err(WorkflowError::Other(format!(
                    "Android keystore not found: {}",
                    existing.display()
                )));
            }
            canonical_clean_path(existing)
        }
        (secret, maybe_out) => {
            let dest = maybe_out
                .map(|p| resolve_rel_path(work_dir, p))
                .unwrap_or_else(|| props_dir.join("upload-keystore.jks"));
            let bytes = secret.load_bytes().map_err(|e| {
                WorkflowError::Other(format!("failed to load Android keystore: {e}"))
            })?;
            write_restricted_file(&dest, bytes.expose_bytes())?;
            canonical_clean_path(&dest)
        }
    };

    let store_file_val = normalize_gradle_path(&keystore_path);
    let props_text = format!(
        "storePassword={}\nkeyPassword={}\nkeyAlias={}\nstoreFile={}\n",
        escape_java_property(&store_password),
        escape_java_property(&key_password),
        escape_java_property(&key_alias),
        escape_java_property(&store_file_val),
    );
    write_restricted_file(&props_path, props_text.as_bytes())?;

    Ok(ActionOutput {
        success: true,
        conclusion: StepConclusion::Success,
        outputs: HashMap::from([
            (
                "keystore-path".to_string(),
                keystore_path.to_string_lossy().into_owned(),
            ),
            (
                "properties-path".to_string(),
                props_path.to_string_lossy().into_owned(),
            ),
            ("key-alias".to_string(), key_alias),
        ]),
        artifacts: vec![],
    })
}

fn run_android_signing_clean(
    work_dir: &Path,
    inputs: &HashMap<String, String>,
) -> Result<ActionOutput, WorkflowError> {
    let props_path = inputs
        .get("properties-path")
        .filter(|s| !s.trim().is_empty())
        .map(|p| resolve_rel_path(work_dir, p))
        .unwrap_or_else(|| default_android_properties_path(work_dir));
    let ks_path = inputs
        .get("keystore-out")
        .or_else(|| inputs.get("keystore"))
        .filter(|s| !s.trim().is_empty())
        .map(|p| resolve_rel_path(work_dir, p))
        .unwrap_or_else(|| {
            props_path
                .parent()
                .unwrap_or(work_dir)
                .join("upload-keystore.jks")
        });

    let _ = secure_delete_file(&props_path);
    let _ = secure_delete_file(&ks_path);

    Ok(ActionOutput {
        success: true,
        conclusion: StepConclusion::Success,
        outputs: HashMap::from([
            (
                "properties-path".to_string(),
                props_path.to_string_lossy().into_owned(),
            ),
            (
                "keystore-path".to_string(),
                ks_path.to_string_lossy().into_owned(),
            ),
        ]),
        artifacts: vec![],
    })
}

fn run_apple_signing_setup(
    work_dir: &Path,
    inputs: &HashMap<String, String>,
    env: &HashMap<String, String>,
) -> Result<ActionOutput, WorkflowError> {
    let mut outputs = HashMap::new();

    // 1. Optional provisioning profile installation (cross-platform when
    //    `provisioning-profiles-dir` or `FASTFORGE_PROVISIONING_PROFILES_DIR` is set).
    let profile_b64s: Vec<String> = inputs
        .get("provisioning-profile-base64")
        .map(|s| split_profile_inputs(s))
        .unwrap_or_default();
    let profile_paths_in: Vec<String> = inputs
        .get("provisioning-profile-path")
        .map(|s| split_profile_inputs(s))
        .unwrap_or_default();

    if !profile_b64s.is_empty() || !profile_paths_in.is_empty() {
        let dest_dirs = resolve_provisioning_dest_dirs(work_dir, inputs, env)?;
        let mut installed_paths = Vec::new();
        let mut installed_uuids = Vec::new();

        for (idx, b64) in profile_b64s.iter().enumerate() {
            let bytes = SecretInput::from_base64(b64).load_bytes().map_err(|e| {
                WorkflowError::Other(format!("invalid provisioning profile base64: {e}"))
            })?;
            install_provisioning_bytes(
                bytes.expose_bytes(),
                &format!("profile-{idx}"),
                &dest_dirs,
                &mut installed_paths,
                &mut installed_uuids,
            )?;
        }
        for raw_path in &profile_paths_in {
            let path = resolve_rel_path(work_dir, raw_path);
            let bytes = fs::read(&path).map_err(|e| {
                WorkflowError::Other(format!(
                    "failed to read provisioning profile `{}`: {e}",
                    path.display()
                ))
            })?;
            let fallback = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("profile");
            install_provisioning_bytes(
                &bytes,
                fallback,
                &dest_dirs,
                &mut installed_paths,
                &mut installed_uuids,
            )?;
        }

        outputs.insert("profile-paths".to_string(), installed_paths.join(","));
        outputs.insert("profile-uuids".to_string(), installed_uuids.join(","));
    }

    // 2. Optional macOS temporary Keychain creation + certificate import.
    let cert_input = if let Some(path) = inputs.get("certificate-path").filter(|s| !s.is_empty()) {
        Some(SecretInput::from_path(resolve_rel_path(work_dir, path)))
    } else {
        resolve_input_or_env(
            inputs,
            env,
            "certificate-base64",
            &["APPLE_CERTIFICATE_BASE64", "BUILD_CERTIFICATE_BASE64"],
        )
        .map(SecretInput::from_base64)
    };

    let want_keychain = cert_input.is_some()
        || inputs
            .get("keychain-name")
            .is_some_and(|s| !s.trim().is_empty());

    if want_keychain {
        if !cfg!(target_os = "macos") {
            return Err(WorkflowError::Other(
                "macOS Keychain initialization is only supported on macOS hosts".to_string(),
            ));
        }
        let keychain_name = inputs
            .get("keychain-name")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("fastforge-build.keychain-db");
        let keychain_path = resolve_macos_keychain_path(keychain_name)?;
        let keychain_pass = resolve_input_or_env(
            inputs,
            env,
            "keychain-password",
            &["FASTFORGE_KEYCHAIN_PASSWORD"],
        )
        .unwrap_or_else(|| "fastforge-ci-keychain".to_string());

        init_macos_keychain(&keychain_path, &keychain_pass)?;

        if let Some(cert) = cert_input {
            let cert_pass = resolve_input_or_env(
                inputs,
                env,
                "certificate-password",
                &[
                    "FASTFORGE_CERTIFICATE_PASSWORD",
                    "APPLE_CERTIFICATE_PASSWORD",
                    "P12_PASSWORD",
                ],
            )
            .unwrap_or_default();
            let temp_cert: TempSecretFile = cert.materialize(Some(".p12")).map_err(|e| {
                WorkflowError::Other(format!("failed to materialize certificate: {e}"))
            })?;
            import_macos_certificate(&keychain_path, &keychain_pass, temp_cert.path(), &cert_pass)?;
        }

        outputs.insert(
            "keychain-path".to_string(),
            keychain_path.to_string_lossy().into_owned(),
        );
    }

    Ok(ActionOutput {
        success: true,
        conclusion: StepConclusion::Success,
        outputs,
        artifacts: vec![],
    })
}

fn run_apple_signing_clean(
    inputs: &HashMap<String, String>,
) -> Result<ActionOutput, WorkflowError> {
    if !cfg!(target_os = "macos") {
        return Ok(ActionOutput {
            success: true,
            conclusion: StepConclusion::Success,
            outputs: HashMap::new(),
            artifacts: vec![],
        });
    }
    let keychain_name = inputs
        .get("keychain-name")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("fastforge-build.keychain-db");
    let keychain_path = resolve_macos_keychain_path(keychain_name)?;
    let _ = Command::new("security")
        .arg("delete-keychain")
        .arg(&keychain_path)
        .status();

    Ok(ActionOutput {
        success: true,
        conclusion: StepConclusion::Success,
        outputs: HashMap::from([(
            "keychain-path".to_string(),
            keychain_path.to_string_lossy().into_owned(),
        )]),
        artifacts: vec![],
    })
}

fn split_profile_inputs(raw: &str) -> Vec<String> {
    // Support newline-separated or comma-separated profile inputs while leaving
    // single Base64 strings with embedded line breaks intact when they look like
    // one Base64 payload.
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.contains(',') {
        return trimmed
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
    }
    vec![trimmed.to_string()]
}

fn resolve_provisioning_dest_dirs(
    work_dir: &Path,
    inputs: &HashMap<String, String>,
    env: &HashMap<String, String>,
) -> Result<Vec<PathBuf>, WorkflowError> {
    if let Some(dir) = inputs
        .get("provisioning-profiles-dir")
        .filter(|s| !s.trim().is_empty())
    {
        return Ok(vec![resolve_rel_path(work_dir, dir)]);
    }
    if let Some(dir) = env
        .get("FASTFORGE_PROVISIONING_PROFILES_DIR")
        .filter(|s| !s.trim().is_empty())
    {
        return Ok(vec![PathBuf::from(dir)]);
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map(PathBuf::from)
        .map_err(|_| {
            WorkflowError::Other(
                "cannot determine home directory for provisioning profiles; pass `provisioning-profiles-dir`"
                    .to_string(),
            )
        })?;
    Ok(vec![
        home.join("Library/Developer/Xcode/UserData/Provisioning Profiles"),
        home.join("Library/MobileDevice/Provisioning Profiles"),
    ])
}

fn install_provisioning_bytes(
    bytes: &[u8],
    fallback_stem: &str,
    dest_dirs: &[PathBuf],
    installed_paths: &mut Vec<String>,
    installed_uuids: &mut Vec<String>,
) -> Result<(), WorkflowError> {
    let uuid = extract_plist_uuid(bytes);
    let stem = uuid.as_deref().unwrap_or(fallback_stem);
    let ext = if is_macos_profile(bytes) {
        "provisionprofile"
    } else {
        "mobileprovision"
    };
    let file_name = format!("{stem}.{ext}");

    for dir in dest_dirs {
        fs::create_dir_all(dir).map_err(WorkflowError::IoError)?;
        let target = dir.join(&file_name);
        write_restricted_file(&target, bytes)?;
        installed_paths.push(target.to_string_lossy().into_owned());
    }
    if let Some(u) = uuid {
        installed_uuids.push(u);
    }
    Ok(())
}

/// Extracts `<key>UUID</key><string>...</string>` from CMS-wrapped or XML
/// provisioning profile bytes without adding extra dependencies.
fn extract_plist_uuid(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let key_pos = text.find("<key>UUID</key>")?;
    let after_key = &text[key_pos + "<key>UUID</key>".len()..];
    let trimmed = after_key.trim_start();
    let after_open = trimmed.strip_prefix("<string>")?;
    let end = after_open.find("</string>")?;
    let uuid = after_open[..end].trim();
    (!uuid.is_empty()).then(|| uuid.to_string())
}

fn is_macos_profile(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    text.contains("<string>OSX</string>") || text.contains("<string>macOS</string>")
}

fn resolve_macos_keychain_path(name: &str) -> Result<PathBuf, WorkflowError> {
    if Path::new(name).is_absolute() {
        return Ok(PathBuf::from(name));
    }
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .map_err(|_| WorkflowError::Other("HOME is not set".to_string()))?;
    Ok(home.join("Library/Keychains").join(name))
}

fn init_macos_keychain(path: &Path, password: &str) -> Result<(), WorkflowError> {
    let _ = Command::new("security")
        .arg("delete-keychain")
        .arg(path)
        .status();

    run_security(&["create-keychain", "-p", password, &path.to_string_lossy()])?;
    run_security(&[
        "set-keychain-settings",
        "-lut",
        "21600",
        &path.to_string_lossy(),
    ])?;
    run_security(&["unlock-keychain", "-p", password, &path.to_string_lossy()])?;
    run_security(&[
        "list-keychains",
        "-d",
        "user",
        "-s",
        &path.to_string_lossy(),
        "login.keychain-db",
    ])?;
    run_security(&["default-keychain", "-s", &path.to_string_lossy()])?;
    Ok(())
}

fn import_macos_certificate(
    keychain_path: &Path,
    keychain_pass: &str,
    cert_path: &Path,
    cert_pass: &str,
) -> Result<(), WorkflowError> {
    let ks = keychain_path.to_string_lossy().into_owned();
    let cert = cert_path.to_string_lossy().into_owned();
    run_security(&[
        "import",
        &cert,
        "-P",
        cert_pass,
        "-A",
        "-t",
        "cert",
        "-f",
        "pkcs12",
        "-k",
        &ks,
        "-T",
        "/usr/bin/codesign",
        "-T",
        "/usr/bin/security",
    ])?;
    run_security(&[
        "set-key-partition-list",
        "-S",
        "apple-tool:,apple:,codesign:",
        "-k",
        keychain_pass,
        &ks,
    ])?;
    Ok(())
}

fn run_security(args: &[&str]) -> Result<(), WorkflowError> {
    let output = Command::new("security")
        .args(args)
        .output()
        .map_err(WorkflowError::IoError)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(WorkflowError::Other(format!(
            "macOS `security {}` failed: {}",
            args.first().copied().unwrap_or(""),
            stderr.trim()
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Built-in action: fastforgedev/actions/store-release
// ---------------------------------------------------------------------------

pub struct FastforgeStoreReleaseAction;

/// One `fastforge ...` CLI step planned by [`FastforgeStoreReleaseAction`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreReleaseStep {
    pub description: String,
    pub argv: Vec<String>,
}

/// Builds the ordered list of `fastforge` store CLI steps for
/// `fastforgedev/actions/store-release` inputs.
pub fn build_store_release_plan(
    inputs: &HashMap<String, String>,
) -> Result<Vec<StoreReleaseStep>, WorkflowError> {
    let store = inputs
        .get("store")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            WorkflowError::Other(
                "fastforgedev/actions/store-release requires `store` (`testflight`, `appstore`, `googleplay`, `appgallery`, or `msstore`)"
                    .to_string(),
            )
        })?;

    let action = inputs
        .get("action")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut steps = Vec::new();
    match store.as_str() {
        "testflight" | "appstore" => {
            let app = req_input(inputs, "app")?;
            let is_testflight = store == "testflight" || action.as_deref() == Some("testflight");

            if let Some(path) = opt_input(inputs, "path") {
                let mut argv = vec![
                    "--no-version-check".to_string(),
                    "appstore".to_string(),
                    "build".to_string(),
                    "upload".to_string(),
                    path.to_string(),
                    "--app".to_string(),
                    app.to_string(),
                ];
                let want_wait = inputs.get("wait").map(|v| v != "false").unwrap_or(true);
                if want_wait {
                    argv.push("--wait".to_string());
                }
                steps.push(StoreReleaseStep {
                    description: "Upload build to App Store Connect".to_string(),
                    argv,
                });
            }

            if is_testflight {
                let mut argv = vec![
                    "--no-version-check".to_string(),
                    "appstore".to_string(),
                    "testflight".to_string(),
                    "distribute".to_string(),
                    "--app".to_string(),
                    app.to_string(),
                    "--build".to_string(),
                    opt_input(inputs, "build").unwrap_or("latest").to_string(),
                ];
                if let Some(ver) = opt_input(inputs, "version") {
                    argv.push("--version".to_string());
                    argv.push(ver.to_string());
                }
                if let Some(plat) = opt_input(inputs, "platform") {
                    argv.push("--platform".to_string());
                    argv.push(plat.to_string());
                }
                if let Some(groups) =
                    opt_input(inputs, "groups").or_else(|| opt_input(inputs, "group"))
                {
                    for g in groups.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        argv.push("--group".to_string());
                        argv.push(g.to_string());
                    }
                }
                if let Some(notes) =
                    opt_input(inputs, "changelog").or_else(|| opt_input(inputs, "whats-new"))
                {
                    argv.push("--changelog".to_string());
                    argv.push(notes.to_string());
                }
                if let Some(locale) = opt_input(inputs, "locale") {
                    argv.push("--locale".to_string());
                    argv.push(locale.to_string());
                }
                if let Some(notify) = opt_input(inputs, "notify") {
                    if notify == "true" {
                        argv.push("--notify".to_string());
                    } else if notify == "false" {
                        argv.push("--no-notify".to_string());
                    }
                }
                if opt_input(inputs, "submit-review") == Some("true") {
                    argv.push("--submit-review".to_string());
                }
                if let Some(enc) = opt_input(inputs, "uses-non-exempt-encryption") {
                    argv.push("--uses-non-exempt-encryption".to_string());
                    argv.push(enc.to_string());
                }
                if opt_input(inputs, "wait") == Some("true") {
                    argv.push("--wait".to_string());
                }
                if let Some(timeout) = opt_input(inputs, "timeout") {
                    argv.push("--timeout".to_string());
                    argv.push(timeout.to_string());
                }
                steps.push(StoreReleaseStep {
                    description: "Distribute build to TestFlight".to_string(),
                    argv,
                });
            } else {
                let version = req_input(inputs, "version")?;
                let build = opt_input(inputs, "build").unwrap_or("latest");
                let mut argv = vec![
                    "--no-version-check".to_string(),
                    "appstore".to_string(),
                    "version".to_string(),
                    "submit".to_string(),
                    version.to_string(),
                    "--app".to_string(),
                    app.to_string(),
                    "--build".to_string(),
                    build.to_string(),
                ];
                if opt_input(inputs, "wait") == Some("true") {
                    argv.push("--wait".to_string());
                }
                steps.push(StoreReleaseStep {
                    description: format!("Submit App Store version {version} for review"),
                    argv,
                });
            }
        }
        "googleplay" | "playstore" => {
            let pkg = req_input(inputs, "package-name").or_else(|_| req_input(inputs, "app"))?;
            let commit = opt_input(inputs, "commit") != Some("false");

            if let Some(path) = opt_input(inputs, "path") {
                let mut argv = vec![
                    "--no-version-check".to_string(),
                    "googleplay".to_string(),
                    "bundle".to_string(),
                    "upload".to_string(),
                    path.to_string(),
                    "--package-name".to_string(),
                    pkg.to_string(),
                ];
                if let Some(edit_id) = opt_input(inputs, "edit-id") {
                    argv.push("--edit-id".to_string());
                    argv.push(edit_id.to_string());
                }
                if let Some(track) = opt_input(inputs, "track") {
                    argv.push("--track".to_string());
                    argv.push(track.to_string());
                }
                if let Some(name) = opt_input(inputs, "release-name") {
                    argv.push("--release-name".to_string());
                    argv.push(name.to_string());
                }
                if let Some(status) = opt_input(inputs, "status") {
                    argv.push("--status".to_string());
                    argv.push(status.to_string());
                }
                if commit {
                    argv.push("--commit".to_string());
                }
                steps.push(StoreReleaseStep {
                    description: "Upload AAB to Google Play".to_string(),
                    argv,
                });
            } else {
                let track = req_input(inputs, "track")?;
                let version_code = req_input(inputs, "version-code")?;
                let edit_id = req_input(inputs, "edit-id")?;
                let mut argv = vec![
                    "--no-version-check".to_string(),
                    "googleplay".to_string(),
                    "track".to_string(),
                    "update".to_string(),
                    track.to_string(),
                    "--package-name".to_string(),
                    pkg.to_string(),
                    "--edit-id".to_string(),
                    edit_id.to_string(),
                    "--version-code".to_string(),
                    version_code.to_string(),
                ];
                if let Some(status) = opt_input(inputs, "status") {
                    argv.push("--status".to_string());
                    argv.push(status.to_string());
                }
                if let Some(name) = opt_input(inputs, "release-name") {
                    argv.push("--release-name".to_string());
                    argv.push(name.to_string());
                }
                steps.push(StoreReleaseStep {
                    description: format!("Update Google Play track `{track}`"),
                    argv,
                });
                if commit {
                    steps.push(StoreReleaseStep {
                        description: "Commit Google Play edit".to_string(),
                        argv: vec![
                            "--no-version-check".to_string(),
                            "googleplay".to_string(),
                            "edit".to_string(),
                            "commit".to_string(),
                            "--package-name".to_string(),
                            pkg.to_string(),
                            "--edit-id".to_string(),
                            edit_id.to_string(),
                        ],
                    });
                }
            }
        }
        "appgallery" | "msstore" => {
            // Handled via `publish_artifact_with_env` in `run()`.
            let _ = req_input(inputs, "path")?;
        }
        other => {
            return Err(WorkflowError::Other(format!(
                "unsupported store `{other}` (expected `testflight`, `appstore`, `googleplay`, `appgallery`, or `msstore`)"
            )));
        }
    }

    Ok(steps)
}

#[async_trait]
impl Action for FastforgeStoreReleaseAction {
    fn id(&self) -> &'static str {
        "fastforgedev/actions/store-release"
    }

    fn validate(&self, ctx: &ActionContext) -> Result<(), WorkflowError> {
        let _ = build_store_release_plan(&ctx.inputs)?;
        Ok(())
    }

    async fn run(&self, ctx: &ActionContext) -> Result<ActionOutput, WorkflowError> {
        let store = ctx.inputs["store"].trim().to_ascii_lowercase();
        let merged_env = merge_action_env(ctx);
        let work_dir = ctx
            .working_directory
            .clone()
            .unwrap_or_else(|| ctx.workspace.clone());

        if store == "appgallery" || store == "msstore" {
            let path = req_input(&ctx.inputs, "path")?;
            let mut pub_args = HashMap::new();
            for (k, v) in &ctx.inputs {
                if k != "store" && k != "path" && k != "action" {
                    pub_args.insert(k.clone(), v.clone());
                }
            }
            let message =
                super::publish::publish_artifact_with_env(path, &store, pub_args, merged_env)
                    .map_err(|e| {
                        WorkflowError::Other(format!("store-release ({store}) failed: {e}"))
                    })?;
            return Ok(ActionOutput {
                success: true,
                conclusion: StepConclusion::Success,
                outputs: HashMap::from([("message".to_string(), message)]),
                artifacts: vec![],
            });
        }

        let steps = build_store_release_plan(&ctx.inputs)?;
        let exe = std::env::current_exe().map_err(WorkflowError::IoError)?;
        let mut last_stdout = String::new();

        for step in steps {
            tracing::info!("[fastforgedev/actions/store-release] {}", step.description);
            let output = Command::new(&exe)
                .args(&step.argv)
                .current_dir(&work_dir)
                .envs(&merged_env)
                .output()
                .map_err(WorkflowError::IoError)?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let stdout = String::from_utf8_lossy(&output.stdout);
                let detail = if !stderr.trim().is_empty() {
                    stderr.trim()
                } else {
                    stdout.trim()
                };
                return Err(WorkflowError::Other(format!(
                    "store-release step '{}' failed: {}",
                    step.description, detail
                )));
            }
            last_stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        }

        Ok(ActionOutput {
            success: true,
            conclusion: StepConclusion::Success,
            outputs: HashMap::from([("message".to_string(), last_stdout)]),
            artifacts: vec![],
        })
    }
}

fn opt_input<'a>(inputs: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    inputs
        .get(key)
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn req_input<'a>(inputs: &'a HashMap<String, String>, key: &str) -> Result<&'a str, WorkflowError> {
    opt_input(inputs, key).ok_or_else(|| {
        WorkflowError::Other(format!(
            "fastforgedev/actions/store-release requires `{key}` input"
        ))
    })
}

fn resolve_rel_path(base: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() { p } else { base.join(p) }
}

fn default_android_properties_path(work_dir: &Path) -> PathBuf {
    let android_dir = work_dir.join("android");
    if android_dir.is_dir() {
        android_dir.join("key.properties")
    } else {
        work_dir.join("key.properties")
    }
}

fn canonical_clean_path(path: &Path) -> PathBuf {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let text = resolved.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        resolved
    }
}

fn normalize_gradle_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    }
}

fn escape_java_property(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut leading_ws = true;
    for ch in value.chars() {
        match ch {
            '\\' => {
                leading_ws = false;
                out.push_str("\\\\");
            }
            '\n' => {
                leading_ws = false;
                out.push_str("\\n");
            }
            '\r' => {
                leading_ws = false;
                out.push_str("\\r");
            }
            '\t' => {
                leading_ws = false;
                out.push_str("\\t");
            }
            '=' | ':' | '#' | '!' => {
                leading_ws = false;
                out.push('\\');
                out.push(ch);
            }
            ' ' if leading_ws => out.push_str("\\ "),
            other => {
                leading_ws = false;
                out.push(other);
            }
        }
    }
    out
}

fn write_restricted_file(path: &Path, bytes: &[u8]) -> Result<(), WorkflowError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(WorkflowError::IoError)?;
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path).map_err(WorkflowError::IoError)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(WorkflowError::IoError)?;
    }
    file.write_all(bytes)
        .and_then(|()| file.flush())
        .map_err(WorkflowError::IoError)
}

fn secure_delete_file(path: &Path) -> Result<(), WorkflowError> {
    if !path.exists() {
        return Ok(());
    }
    if let Ok(meta) = fs::metadata(path)
        && meta.len() > 0
        && let Ok(mut file) = OpenOptions::new().write(true).open(path)
    {
        let _ = file.seek(SeekFrom::Start(0));
        let zeros = [0u8; 4096];
        let mut remaining = meta.len();
        while remaining > 0 {
            let chunk = remaining.min(zeros.len() as u64) as usize;
            if file.write_all(&zeros[..chunk]).is_err() {
                break;
            }
            remaining -= chunk as u64;
        }
        let _ = file.flush();
    }
    fs::remove_file(path).map_err(WorkflowError::IoError)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use minact_core::WorkflowParser;

    #[test]
    fn parses_dotenv_secrets_and_masks_single_and_multiline_values() {
        let parsed = parse_dotenv(
            r#"
# Comment
export API_TOKEN="secret=value\nline2"
SINGLE='raw # not comment'
PLAIN=hello-world # inline comment
EMPTY=
"#,
        );
        assert_eq!(parsed.len(), 4);
        assert_eq!(
            parsed[0],
            ("API_TOKEN".into(), "secret=value\nline2".into())
        );
        assert_eq!(parsed[1], ("SINGLE".into(), "raw # not comment".into()));
        assert_eq!(parsed[2], ("PLAIN".into(), "hello-world".into()));

        let mut secrets = WorkflowSecrets::new();
        for (k, v) in parsed {
            secrets.insert(k, v);
        }
        // Debug output must redact all values.
        let dbg = format!("{secrets:?}");
        assert!(!dbg.contains("secret=value"));
        assert!(!dbg.contains("hello-world"));

        let masker = SecretMasker::from_secrets(&secrets);
        let masked = masker.mask("token=secret=value and line2 and hello-world");
        assert_eq!(masked, "token=*** and *** and ***");
    }

    #[test]
    fn injects_secrets_across_expressions_while_ignoring_quoted_literals() {
        let yaml = r#"
name: Secret test
on: workflow_dispatch
env:
  TOP_SECRET: ${{ secrets.API_KEY }}
jobs:
  deploy:
    if: secrets.API_KEY != ''
    env:
      AUTH: "Bearer ${{ secrets.API_KEY }}"
    steps:
      - name: Check literal
        run: echo "${{ 'secrets.API_KEY' }}" "${{ secrets['OTHER_KEY'] }}" "${{ secrets.UNSET }}"
"#;
        let mut wf = WorkflowParser::parse_yaml(yaml, None).unwrap();
        let mut secrets = WorkflowSecrets::new();
        secrets.insert("API_KEY", "super-secret-123");
        secrets.insert("OTHER_KEY", "other-456");

        inject_secrets_into_workflow(&mut wf, &secrets);

        assert_eq!(
            wf.env.get("TOP_SECRET").map(String::as_str),
            Some("super-secret-123")
        );
        assert_eq!(
            wf.env.get("__FASTFORGE_SECRET_API_KEY").map(String::as_str),
            Some("super-secret-123")
        );
        assert_eq!(
            wf.env
                .get("__FASTFORGE_SECRET_OTHER_KEY")
                .map(String::as_str),
            Some("other-456")
        );

        let job = &wf.jobs["deploy"];
        assert_eq!(
            job.if_condition.as_deref(),
            Some("env.__FASTFORGE_SECRET_API_KEY != ''")
        );
        assert_eq!(
            job.env.get("AUTH").map(String::as_str),
            Some("Bearer ${{ env.__FASTFORGE_SECRET_API_KEY }}")
        );
        let run = job.steps[0].run.as_deref().unwrap();
        assert!(run.contains("'secrets.API_KEY'"));
        assert!(run.contains("env.__FASTFORGE_SECRET_OTHER_KEY"));
        assert!(run.contains(MISSING_SECRET_ENV));
    }

    #[test]
    fn rewrites_secrets_in_non_ascii_utf8_expressions_without_corruption() {
        let yaml = r#"
name: UTF-8 secret test
on: workflow_dispatch
jobs:
  deploy:
    if: inputs.note != '中文说明' && secrets.TOKEN != ''
    steps:
      - name: Non-ASCII literals and text
        if: >-
          "发布：${{ secrets.TOKEN }}" != '中文'
        run: echo "${{ format('版本 {0} / 密钥 {1}', '测试版', secrets.TOKEN) }}" "${{ 中文 && secrets.TOKEN }}"
"#;
        let mut wf = WorkflowParser::parse_yaml(yaml, None).unwrap();
        let mut secrets = WorkflowSecrets::new();
        secrets.insert("TOKEN", "tok-utf8-secret");

        inject_secrets_into_workflow(&mut wf, &secrets);

        let job = &wf.jobs["deploy"];
        assert_eq!(
            job.if_condition.as_deref(),
            Some("inputs.note != '中文说明' && env.__FASTFORGE_SECRET_TOKEN != ''")
        );
        assert_eq!(
            job.steps[0].if_condition.as_deref(),
            Some("\"发布：${{ env.__FASTFORGE_SECRET_TOKEN }}\" != '中文'")
        );
        let run = job.steps[0].run.as_deref().unwrap();
        assert!(run.contains("'版本 {0} / 密钥 {1}'"));
        assert!(run.contains("'测试版'"));
        assert!(run.contains("env.__FASTFORGE_SECRET_TOKEN"));
        assert!(run.contains("中文 && env.__FASTFORGE_SECRET_TOKEN"));
    }

    #[test]
    fn builds_store_release_plans_for_testflight_appstore_and_googleplay() {
        use clap::Parser;

        let parse_plan = |steps: &[StoreReleaseStep]| {
            for step in steps {
                let mut full = vec!["fastforge".to_string()];
                full.extend(step.argv.iter().cloned());
                crate::Cli::try_parse_from(&full).unwrap_or_else(|err| {
                    panic!(
                        "planned CLI argv `{}` failed clap parsing: {err}",
                        step.argv.join(" ")
                    )
                });
            }
        };

        let tf_inputs: HashMap<String, String> = [
            ("store", "testflight"),
            ("app", "com.example.app"),
            ("path", "dist/app.ipa"),
            ("groups", "Internal, External QA"),
            ("changelog", "Bug fixes"),
            ("notify", "false"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let tf_plan = build_store_release_plan(&tf_inputs).unwrap();
        assert_eq!(tf_plan.len(), 2);
        parse_plan(&tf_plan);
        assert!(tf_plan[0].argv.windows(2).any(|w| w == ["build", "upload"]));
        assert!(
            tf_plan[1]
                .argv
                .windows(2)
                .any(|w| w == ["testflight", "distribute"])
        );
        assert!(
            tf_plan[1]
                .argv
                .windows(2)
                .any(|w| w == ["--group", "Internal"])
        );
        assert!(
            tf_plan[1]
                .argv
                .windows(2)
                .any(|w| w == ["--group", "External QA"])
        );
        assert!(tf_plan[1].argv.contains(&"--no-notify".to_string()));

        let asc_inputs: HashMap<String, String> = [
            ("store", "appstore"),
            ("app", "com.example.app"),
            ("version", "2.1.0"),
            ("build", "42"),
            ("wait", "true"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let asc_plan = build_store_release_plan(&asc_inputs).unwrap();
        assert_eq!(asc_plan.len(), 1);
        parse_plan(&asc_plan);
        assert!(
            asc_plan[0]
                .argv
                .windows(3)
                .any(|w| w == ["version", "submit", "2.1.0"])
        );

        let gp_inputs: HashMap<String, String> = [
            ("store", "googleplay"),
            ("package-name", "com.example.app"),
            ("path", "dist/app.aab"),
            ("track", "beta"),
            ("status", "inProgress"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let gp_plan = build_store_release_plan(&gp_inputs).unwrap();
        assert_eq!(gp_plan.len(), 1);
        parse_plan(&gp_plan);
        assert!(
            gp_plan[0]
                .argv
                .windows(2)
                .any(|w| w == ["bundle", "upload"])
        );
        assert!(gp_plan[0].argv.contains(&"--commit".to_string()));

        let gp_track_inputs: HashMap<String, String> = [
            ("store", "googleplay"),
            ("package-name", "com.example.app"),
            ("track", "production"),
            ("version-code", "105"),
            ("edit-id", "edit-99"),
            ("status", "completed"),
            ("release-name", "2.1.0"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let gp_track_plan = build_store_release_plan(&gp_track_inputs).unwrap();
        assert_eq!(gp_track_plan.len(), 2);
        parse_plan(&gp_track_plan);
        assert!(
            gp_track_plan[0]
                .argv
                .windows(3)
                .any(|w| w == ["track", "update", "production"])
        );
        assert!(
            gp_track_plan[1]
                .argv
                .windows(2)
                .any(|w| w == ["edit", "commit"])
        );
        assert!(
            gp_track_plan[1]
                .argv
                .windows(2)
                .any(|w| w == ["--edit-id", "edit-99"])
        );
        assert!(
            gp_track_plan[1]
                .argv
                .windows(2)
                .any(|w| w == ["--package-name", "com.example.app"])
        );
    }

    #[test]
    fn installs_provisioning_profile_using_embedded_uuid() {
        let temp = tempfile::tempdir().unwrap();
        let profiles_dir = temp.path().join("profiles");
        let fake_cms = b"\x30\x82fake<?xml version=\"1.0\"?><plist><dict><key>UUID</key>\n\t<string>11111111-2222-3333-4444-555555555555</string><key>Platform</key><array><string>iOS</string></array></dict></plist>tail";
        let inputs: HashMap<String, String> = [
            ("platform", "ios"),
            ("provisioning-profile-base64", &STANDARD.encode(fake_cms)),
            ("provisioning-profiles-dir", &profiles_dir.to_string_lossy()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

        let out = run_apple_signing_setup(temp.path(), &inputs, &HashMap::new()).unwrap();
        assert!(out.success);
        let expected = profiles_dir.join("11111111-2222-3333-4444-555555555555.mobileprovision");
        assert!(expected.is_file());
        assert_eq!(
            out.outputs.get("profile-uuids").map(String::as_str),
            Some("11111111-2222-3333-4444-555555555555")
        );
    }
}
