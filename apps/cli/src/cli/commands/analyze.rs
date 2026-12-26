use anyhow::{Result, anyhow};
use clap::{Args, Subcommand, ValueEnum};
use fastforge_engine::analyzer::{
    AnalyzeConfig, AndroidAabAnalyzer, AndroidApkAnalyzer, AppAnalyzer, DiffThresholds,
    IOSIpaAnalyzer, MacOSAppAnalyzer, MacOSDmgAnalyzer, diff,
};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Artifact formats the analyzers understand. `.app` is a directory rather
/// than a file, which is why scanning has to know about it too.
const SUPPORTED_EXTENSIONS: &[&str] = &["apk", "aab", "ipa", "dmg", "app"];

/// Guards against walking a pathological directory tree forever.
const MAX_SCAN_DEPTH: usize = 16;

/// Ceiling on concurrent analyses, so scanning a big directory does not spawn
/// an unbounded number of helper processes.
const MAX_ANALYSIS_THREADS: usize = 8;

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
pub struct AnalyzeArgs {
    #[command(subcommand)]
    pub command: Option<AnalyzeCommand>,
    /// Artifacts to analyze. A directory is scanned for supported packages.
    #[arg(value_name = "PATH", required = true, num_args = 1..)]
    pub paths: Vec<String>,
    #[arg(short, long = "output")]
    pub output: Option<String>,
    /// Output format. Defaults to the one implied by `--output`, else JSON.
    #[arg(long, value_enum)]
    pub format: Option<ReportFormat>,
}

#[derive(Subcommand)]
pub enum AnalyzeCommand {
    /// Compare size, dependencies, permissions and signing between two artifacts or analysis JSON files
    Diff(AnalyzeDiffArgs),
}

#[derive(Args)]
pub struct AnalyzeDiffArgs {
    /// Baseline artifact or pre-generated analysis JSON file
    #[arg(value_name = "BASE")]
    pub base: String,
    /// Target (new) artifact or pre-generated analysis JSON file
    #[arg(value_name = "HEAD")]
    pub head: String,
    /// Write the diff report to a file instead of stdout
    #[arg(short, long = "output")]
    pub output: Option<String>,
    /// Output format. Defaults to the one implied by `--output`, else JSON.
    #[arg(long, value_enum)]
    pub format: Option<DiffOutputFormat>,
    /// Fail when package size grows by more than this amount (e.g. 500KB, 2MB, 1.5MiB)
    #[arg(long = "max-size-increase", value_name = "SIZE")]
    pub max_size_increase: Option<String>,
    /// Fail when package size grows by more than this percentage (e.g. 5 or 5.0)
    #[arg(long = "max-size-increase-percent", value_name = "PERCENT")]
    pub max_size_increase_percent: Option<String>,
    /// Fail when any new permission or capability is added
    #[arg(long = "fail-on-new-permissions")]
    pub fail_on_new_permissions: bool,
    /// Fail when any newly added permission is classified as sensitive
    #[arg(long = "fail-on-sensitive-permissions")]
    pub fail_on_sensitive_permissions: bool,
    /// Fail if a specific permission is newly added (repeatable)
    #[arg(long = "forbid-permission", value_name = "PERMISSION")]
    pub forbid_permission: Vec<String>,
    /// Fail when more than N new dependencies are added
    #[arg(long = "max-new-dependencies", value_name = "COUNT")]
    pub max_new_dependencies: Option<usize>,
    /// Fail when code signing regresses (e.g. signed -> unsigned)
    #[arg(long = "fail-on-signing-downgrade")]
    pub fail_on_signing_downgrade: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ReportFormat {
    Json,
    Html,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum DiffOutputFormat {
    Json,
    #[value(alias = "md")]
    Markdown,
    Text,
}

/// An artifact to analyze, and whether the user named it directly.
struct Artifact {
    path: PathBuf,
    explicit: bool,
}

/// One analyzed artifact, or the reason it could not be analyzed.
struct Analysis {
    path: PathBuf,
    result: Result<Value>,
}

pub async fn execute(args: &AnalyzeArgs) -> Result<()> {
    if let Some(AnalyzeCommand::Diff(diff_args)) = &args.command {
        return execute_diff(diff_args);
    }

    log::info!("Executing analyze command");

    let artifacts = discover(&args.paths)?;
    if artifacts.is_empty() {
        return Err(anyhow!(
            "No supported packages found. Supported formats: {}",
            SUPPORTED_EXTENSIONS
                .iter()
                .map(|extension| format!(".{}", extension))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    let analyses = analyze_all(&artifacts)?;
    let format = resolve_format(args);
    let rendered = match format {
        // The report always carries the whole result set; the flat shape below
        // exists only for the JSON contract.
        ReportFormat::Html => render_report(&Value::Object(full_payload(&analyses))),
        ReportFormat::Json => serde_json::to_string_pretty(&json_payload(&artifacts, &analyses))?,
    };

    match &args.output {
        Some(output) => {
            std::fs::write(output, &rendered)?;
            if format == ReportFormat::Html {
                eprintln!("Report written to {}", output);
            }
        }
        None => println!("{}", rendered),
    }

    Ok(())
}

// ── Diff ──────────────────────────────────────────────────────────────────────

fn execute_diff(args: &AnalyzeDiffArgs) -> Result<()> {
    log::info!(
        "Executing analyze diff command: {} -> {}",
        args.base,
        args.head
    );

    let thresholds = build_thresholds(args)?;
    let base_payload = load_or_analyze_input(&args.base)?;
    let head_payload = load_or_analyze_input(&args.head)?;

    let report = diff::diff_analyses(&base_payload, &head_payload, &thresholds);
    let format = resolve_diff_format(args);
    let rendered = match format {
        DiffOutputFormat::Json => serde_json::to_string_pretty(&report)?,
        DiffOutputFormat::Markdown => diff::render_markdown(&report),
        DiffOutputFormat::Text => diff::render_text(&report),
    };

    match &args.output {
        Some(output) => {
            std::fs::write(output, &rendered)?;
            eprintln!("Diff report written to {}", output);
        }
        None => {
            if rendered.ends_with('\n') {
                print!("{}", rendered);
            } else {
                println!("{}", rendered);
            }
        }
    }

    if !report.gate.passed {
        let summary = report
            .gate
            .violations
            .iter()
            .map(|v| format!("[{}] {}", v.rule, v.message))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(anyhow!(
            "Analysis diff gate failed ({} violation(s)): {}",
            report.gate.violations.len(),
            summary
        ));
    }

    Ok(())
}

fn build_thresholds(args: &AnalyzeDiffArgs) -> Result<DiffThresholds> {
    let max_size_increase_bytes = match args.max_size_increase.as_deref() {
        Some(raw) => Some(diff::parse_byte_size(raw).map_err(|e| anyhow!(e))?),
        None => None,
    };
    let max_size_increase_percent = match args.max_size_increase_percent.as_deref() {
        Some(raw) => Some(parse_percent(raw)?),
        None => None,
    };

    Ok(DiffThresholds {
        max_size_increase_bytes,
        max_size_increase_percent,
        fail_on_new_permissions: args.fail_on_new_permissions,
        fail_on_sensitive_permissions: args.fail_on_sensitive_permissions,
        forbidden_permissions: args.forbid_permission.clone(),
        max_new_dependencies: args.max_new_dependencies,
        fail_on_signing_downgrade: args.fail_on_signing_downgrade,
    })
}

fn parse_percent(raw: &str) -> Result<f64> {
    let cleaned = raw.trim().trim_end_matches('%').trim();
    let value: f64 = cleaned
        .parse()
        .map_err(|_| anyhow!("Invalid percentage value: '{}'", raw))?;
    if !value.is_finite() || value < 0.0 {
        return Err(anyhow!("Percentage value must be non-negative: '{}'", raw));
    }
    Ok(value)
}

fn resolve_diff_format(args: &AnalyzeDiffArgs) -> DiffOutputFormat {
    if let Some(format) = args.format {
        return format;
    }
    let extension = args
        .output
        .as_deref()
        .and_then(|output| Path::new(output).extension())
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("md" | "markdown") => DiffOutputFormat::Markdown,
        Some("txt" | "text") => DiffOutputFormat::Text,
        _ => DiffOutputFormat::Json,
    }
}

/// Loads a pre-generated analysis JSON file or runs the artifact analyzer
/// directly when pointed at an application package.
fn load_or_analyze_input(raw_path: &str) -> Result<Value> {
    let path = Path::new(raw_path.trim());
    if !path.exists() {
        return Err(anyhow!("Path not found: {}", path.display()));
    }
    let is_json = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
    if is_json {
        let text = std::fs::read_to_string(path)?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| anyhow!("Failed to parse analysis JSON {}: {}", path.display(), e))?;
        return unwrap_single_artifact_json(value, path);
    }
    analyze_artifact(path)
}

fn unwrap_single_artifact_json(value: Value, path: &Path) -> Result<Value> {
    if let Some(artifacts) = value.get("artifacts").and_then(Value::as_array) {
        return match artifacts.as_slice() {
            [only] => Ok(only.clone()),
            [] => Err(anyhow!(
                "Analysis JSON {} contains no artifacts",
                path.display()
            )),
            _ => Err(anyhow!(
                "Analysis JSON {} contains {} artifacts; pass a single-artifact report or package file",
                path.display(),
                artifacts.len()
            )),
        };
    }
    if value.is_object() {
        Ok(value)
    } else {
        Err(anyhow!(
            "Analysis JSON {} must be a JSON object",
            path.display()
        ))
    }
}

/// Falls back to the format implied by the output file's extension, so
/// `--output report.html` does the obvious thing.
fn resolve_format(args: &AnalyzeArgs) -> ReportFormat {
    if let Some(format) = args.format {
        return format;
    }
    let extension = args
        .output
        .as_deref()
        .and_then(|output| Path::new(output).extension())
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("html" | "htm") => ReportFormat::Html,
        _ => ReportFormat::Json,
    }
}

fn analyze_all(artifacts: &[Artifact]) -> Result<Vec<Analysis>> {
    let results = match artifacts {
        [artifact] => vec![analyze_artifact(&artifact.path)],
        artifacts => analyze_in_parallel(artifacts),
    };

    let analyses: Vec<Analysis> = artifacts
        .iter()
        .zip(results)
        .map(|(artifact, result)| Analysis {
            path: artifact.path.clone(),
            result,
        })
        .collect();

    // A path the user named has to work; one that merely turned up during a
    // scan is reported as a failure so the rest of the run still completes.
    for (artifact, analysis) in artifacts.iter().zip(&analyses) {
        if artifact.explicit
            && let Err(error) = &analysis.result
        {
            return Err(anyhow!("{}: {}", artifact.path.display(), error));
        }
    }

    Ok(analyses)
}

/// Analyzing an artifact is mostly spent waiting — on `codesign`, `spctl`,
/// `aapt2`, or on walking a bundle — so a directory full of them is worth
/// spreading across threads. Results stay in the order the artifacts were
/// discovered; only the progress lines arrive as each one finishes.
fn analyze_in_parallel(artifacts: &[Artifact]) -> Vec<Result<Value>> {
    let total = artifacts.len();
    let workers = std::thread::available_parallelism()
        .map(|parallelism| parallelism.get())
        .unwrap_or(4)
        .min(MAX_ANALYSIS_THREADS)
        .min(total);

    let next = AtomicUsize::new(0);
    let completed = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Result<Value>>>> = Mutex::new((0..total).map(|_| None).collect());

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(artifact) = artifacts.get(index) else {
                        break;
                    };

                    let result = analyze_artifact(&artifact.path);
                    let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
                    eprintln!("[{}/{}] {}", done, total, artifact.path.display());
                    results.lock().expect("results lock")[index] = Some(result);
                }
            });
        }
    });

    results
        .into_inner()
        .expect("results lock")
        .into_iter()
        .map(|result| result.expect("every artifact is analyzed exactly once"))
        .collect()
}

fn analyze_artifact(path: &Path) -> Result<Value> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);

    let config = AnalyzeConfig::new(path.to_string_lossy().into_owned());
    let result = match extension.as_deref() {
        Some("apk") => AndroidApkAnalyzer::new().analyze(config)?,
        Some("aab") => AndroidAabAnalyzer::new().analyze(config)?,
        Some("ipa") => IOSIpaAnalyzer::new().analyze(config)?,
        Some("dmg") => MacOSDmgAnalyzer::new().analyze(config)?,
        Some("app") => MacOSAppAnalyzer::new().analyze(config)?,
        Some(extension) => return Err(anyhow!("Unsupported file extension: .{}", extension)),
        None => return Err(anyhow!("Unable to determine file extension")),
    };
    Ok(result.data)
}

/// Analyzing one named file keeps returning just that artifact's payload;
/// anything else is wrapped so the results stay distinguishable.
fn json_payload(artifacts: &[Artifact], analyses: &[Analysis]) -> Value {
    if let [artifact] = artifacts
        && artifact.explicit
        && let [analysis] = analyses
        && let Ok(data) = &analysis.result
    {
        return data.clone();
    }
    Value::Object(full_payload(analyses))
}

/// Every analyzed artifact plus whatever failed, which is what the HTML report
/// renders from and what the JSON output carries for a multi-artifact run.
fn full_payload(analyses: &[Analysis]) -> Map<String, Value> {
    let mut succeeded = Vec::new();
    let mut failures = Vec::new();
    for analysis in analyses {
        match &analysis.result {
            Ok(data) => succeeded.push(data.clone()),
            Err(error) => failures.push(json!({
                "path": analysis.path.to_string_lossy(),
                "error": error.to_string(),
            })),
        }
    }

    let mut payload = Map::new();
    payload.insert(
        "generatedAt".to_string(),
        Value::String(chrono::Local::now().to_rfc3339()),
    );
    payload.insert("artifactCount".to_string(), json!(succeeded.len()));
    payload.insert("artifacts".to_string(), Value::Array(succeeded));
    if !failures.is_empty() {
        payload.insert("failures".to_string(), Value::Array(failures));
    }
    payload
}

// ── Discovery ─────────────────────────────────────────────────────────────────

/// Resolves the given paths into artifacts, scanning any directory for the
/// supported package formats.
fn discover(paths: &[String]) -> Result<Vec<Artifact>> {
    let mut artifacts = Vec::new();
    let mut seen = HashSet::new();

    for path in paths {
        let path = path.trim();
        if path.is_empty() {
            return Err(anyhow!("Analyze path cannot be empty"));
        }
        let path = PathBuf::from(path);

        if !path.exists() {
            return Err(anyhow!("Path not found: {}", path.display()));
        }
        if is_artifact(&path) {
            push_unique(&mut artifacts, &mut seen, path, true);
            continue;
        }
        if path.is_dir() {
            let mut found = Vec::new();
            scan(&path, 0, &mut found);
            found.sort();
            for artifact in found {
                push_unique(&mut artifacts, &mut seen, artifact, false);
            }
            continue;
        }

        // A named file the analyzers cannot handle is a mistake worth reporting.
        return Err(
            match path.extension().and_then(|extension| extension.to_str()) {
                Some(extension) => anyhow!("Unsupported file extension: .{}", extension),
                None => anyhow!("Unable to determine file extension"),
            },
        );
    }

    Ok(artifacts)
}

fn push_unique(
    artifacts: &mut Vec<Artifact>,
    seen: &mut HashSet<PathBuf>,
    path: PathBuf,
    explicit: bool,
) {
    let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    if seen.insert(key) {
        artifacts.push(Artifact { path, explicit });
    }
}

/// Collects artifacts under `dir`, skipping hidden entries so a scan does not
/// wander into `.git` and the like.
fn scan(dir: &Path, depth: usize, artifacts: &mut Vec<PathBuf>) {
    if depth >= MAX_SCAN_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if is_hidden(&path) {
            continue;
        }

        // A symlinked artifact is worth analyzing — `/Applications/Safari.app`
        // is one. Symlinked directories are never descended into, which is
        // what keeps a scan from looping.
        if file_type.is_symlink() {
            if is_artifact(&path) {
                artifacts.push(path);
            }
            continue;
        }

        if is_artifact(&path) {
            // A `.app` bundle is an artifact, not a directory to descend into.
            artifacts.push(path);
        } else if file_type.is_dir() {
            scan(&path, depth + 1, artifacts);
        }
    }
}

fn is_artifact(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
        return false;
    };
    let extension = extension.to_ascii_lowercase();
    if !SUPPORTED_EXTENSIONS.contains(&extension.as_str()) {
        return false;
    }
    // `.app` is a bundle directory; every other format is a plain file.
    if extension == "app" {
        path.is_dir()
    } else {
        path.is_file()
    }
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with('.'))
}

// ── Report ────────────────────────────────────────────────────────────────────

/// The report is a static page that renders itself from the analysis embedded
/// in it: the summary, the charts, sorting and the expandable rows all read the
/// same JSON. Generating it is therefore splicing one value into one template —
/// no markup is assembled here, and the page can be edited as a page.
const TEMPLATE: &str = include_str!("../../../assets/report.html");

/// Where the analysis is spliced in. It appears exactly once in the template
/// (enforced by a test), so a stray second occurrence cannot swallow the data.
const DATA_PLACEHOLDER: &str = "__FASTFORGE_ANALYSIS_DATA__";

/// Renders a standalone HTML report for the analyzed artifacts.
fn render_report(payload: &Value) -> String {
    let data = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    TEMPLATE.replacen(DATA_PLACEHOLDER, &escape_for_script(&data), 1)
}

/// Keeps the embedded JSON from ending the `<script>` block that carries it.
///
/// Every `<` in serialized JSON sits inside a string, so escaping it to `<`
/// leaves the value identical while making `</script>` — and the `<!--` that
/// would open an HTML comment — impossible to write, whether by accident or
/// through a crafted app name.
fn escape_for_script(json: &str) -> String {
    json.replace('<', "\\u003c")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn template_carries_exactly_one_placeholder() {
        assert_eq!(
            TEMPLATE.matches(DATA_PLACEHOLDER).count(),
            1,
            "a second placeholder would be replaced by the analysis too, breaking the page"
        );
    }

    #[test]
    fn rendering_embeds_the_payload_and_consumes_the_placeholder() {
        let html = render_report(&json!({ "artifacts": [{ "name": "Example" }] }));

        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains(r#"{"artifacts":[{"name":"Example"}]}"#));
        assert!(!html.contains(DATA_PLACEHOLDER));
    }

    #[test]
    fn embedded_data_cannot_end_the_script_block() {
        // An app name is read out of a third-party package, so it is exactly the
        // kind of value that could try to close the tag carrying it.
        let html = render_report(&json!({ "artifacts": [{ "name": "</script><img src=x>" }] }));

        assert!(!html.contains("</script><img"));
        // One block for the data, one for the page's own script.
        assert_eq!(html.matches("<script").count(), 2);
    }

    #[test]
    fn clap_parses_analyze_paths_and_diff_subcommand() {
        use clap::Parser;

        #[derive(Parser)]
        struct Harness {
            #[command(flatten)]
            analyze: AnalyzeArgs,
        }

        let single = Harness::try_parse_from(["analyze", "dist/app.apk", "-o", "out.json"])
            .expect("parse single artifact");
        assert!(single.analyze.command.is_none());
        assert_eq!(single.analyze.paths, vec!["dist/app.apk"]);
        assert_eq!(single.analyze.output.as_deref(), Some("out.json"));

        let diff_cmd = Harness::try_parse_from([
            "analyze",
            "diff",
            "base.json",
            "head.json",
            "--max-size-increase",
            "1.5MB",
            "--max-size-increase-percent",
            "5%",
            "--fail-on-new-permissions",
            "--fail-on-sensitive-permissions",
            "--forbid-permission",
            "android.permission.CAMERA",
            "--max-new-dependencies",
            "2",
            "--fail-on-signing-downgrade",
            "--format",
            "md",
            "--output",
            "diff.md",
        ])
        .expect("parse diff subcommand");

        let Some(AnalyzeCommand::Diff(args)) = diff_cmd.analyze.command else {
            panic!("expected diff subcommand");
        };
        assert_eq!(args.base, "base.json");
        assert_eq!(args.head, "head.json");
        assert_eq!(args.format, Some(DiffOutputFormat::Markdown));
        let thresholds = build_thresholds(&args).expect("build thresholds");
        assert_eq!(thresholds.max_size_increase_bytes, Some(1_500_000));
        assert_eq!(thresholds.max_size_increase_percent, Some(5.0));
        assert!(thresholds.fail_on_new_permissions);
        assert!(thresholds.fail_on_sensitive_permissions);
        assert_eq!(
            thresholds.forbidden_permissions,
            vec!["android.permission.CAMERA"]
        );
        assert_eq!(thresholds.max_new_dependencies, Some(2));
        assert!(thresholds.fail_on_signing_downgrade);
    }

    #[test]
    fn execute_diff_writes_markdown_report_even_when_gate_fails() {
        let dir = tempfile::tempdir().unwrap();
        let base_path = dir.path().join("base.json");
        let head_path = dir.path().join("head.json");
        let out_path = dir.path().join("diff.md");

        std::fs::write(
            &base_path,
            json!({
                "platform": "android",
                "format": "apk",
                "name": "Demo",
                "version": "1.0.0",
                "sizeBytes": 1_000_000,
                "manifest": { "permissions": ["android.permission.INTERNET"] },
                "signature": { "verified": true }
            })
            .to_string(),
        )
        .unwrap();
        // Wrapped single-artifact JSON should unwrap cleanly too.
        std::fs::write(
            &head_path,
            json!({
                "artifactCount": 1,
                "artifacts": [{
                    "platform": "android",
                    "format": "apk",
                    "name": "Demo",
                    "version": "1.1.0",
                    "sizeBytes": 1_500_000,
                    "manifest": {
                        "permissions": [
                            "android.permission.INTERNET",
                            "android.permission.CAMERA"
                        ]
                    },
                    "signature": { "verified": true }
                }]
            })
            .to_string(),
        )
        .unwrap();

        let args = AnalyzeDiffArgs {
            base: base_path.to_string_lossy().into_owned(),
            head: head_path.to_string_lossy().into_owned(),
            output: Some(out_path.to_string_lossy().into_owned()),
            format: None,
            max_size_increase: Some("200KB".to_string()),
            max_size_increase_percent: None,
            fail_on_new_permissions: false,
            fail_on_sensitive_permissions: true,
            forbid_permission: Vec::new(),
            max_new_dependencies: None,
            fail_on_signing_downgrade: false,
        };

        let err = execute_diff(&args).unwrap_err();
        assert!(err.to_string().contains("Analysis diff gate failed"));
        assert!(err.to_string().contains("max-size-increase"));
        assert!(err.to_string().contains("fail-on-sensitive-permissions"));

        let written = std::fs::read_to_string(&out_path).unwrap();
        assert!(written.contains("## Package Diff: Demo"));
        assert!(written.contains("Threshold Violations"));
        assert!(written.contains("android.permission.CAMERA"));
    }

    #[test]
    fn execute_diff_passes_and_writes_json_when_within_thresholds() {
        let dir = tempfile::tempdir().unwrap();
        let base_path = dir.path().join("base.json");
        let head_path = dir.path().join("head.json");
        let out_path = dir.path().join("diff.json");

        std::fs::write(
            &base_path,
            json!({ "platform": "ios", "format": "ipa", "name": "Demo", "sizeBytes": 5_000_000 })
                .to_string(),
        )
        .unwrap();
        std::fs::write(
            &head_path,
            json!({ "platform": "ios", "format": "ipa", "name": "Demo", "sizeBytes": 5_100_000 })
                .to_string(),
        )
        .unwrap();

        let args = AnalyzeDiffArgs {
            base: base_path.to_string_lossy().into_owned(),
            head: head_path.to_string_lossy().into_owned(),
            output: Some(out_path.to_string_lossy().into_owned()),
            format: None,
            max_size_increase: Some("500KB".to_string()),
            max_size_increase_percent: Some("5".to_string()),
            fail_on_new_permissions: true,
            fail_on_sensitive_permissions: true,
            forbid_permission: Vec::new(),
            max_new_dependencies: Some(0),
            fail_on_signing_downgrade: true,
        };

        execute_diff(&args).expect("within thresholds");
        let parsed: Value =
            serde_json::from_str(&std::fs::read_to_string(&out_path).unwrap()).unwrap();
        assert_eq!(parsed["gate"]["passed"], true);
        assert_eq!(parsed["size"]["deltaBytes"], 100_000);
    }
}
