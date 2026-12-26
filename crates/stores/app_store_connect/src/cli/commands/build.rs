use crate::artifact::{ArtifactIdentity, extract_artifact_identity};
use crate::cli::GlobalArgs;
use crate::cli::commands::app::resolve_app;
use crate::{AppStoreConnectContext, print_json, print_table};
use anyhow::{Context as _, Result, anyhow};
use clap::{Args, Subcommand};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Args, Debug)]
pub struct BuildArgs {
    #[command(subcommand)]
    pub command: BuildCommand,
}

#[derive(Subcommand, Debug)]
pub enum BuildCommand {
    List(BuildListArgs),
    View(BuildViewArgs),
    Upload(BuildUploadArgs),
    Wait(BuildWaitArgs),
}

#[derive(Args, Debug)]
pub struct BuildListArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "version")]
    pub version: Option<String>,
}

#[derive(Args, Debug)]
pub struct BuildViewArgs {
    #[arg(value_name = "BUILD_ID")]
    pub build_id: String,
}

#[derive(Args, Debug)]
pub struct BuildUploadArgs {
    #[arg(value_name = "IPA_OR_PKG")]
    pub path: String,
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "wait", default_value_t = false)]
    pub wait: bool,
    /// Maximum time to wait when `--wait` is set (for example `30m` or `600s`).
    #[arg(long = "timeout", default_value = "30m")]
    pub timeout: String,
}

#[derive(Args, Debug)]
pub struct BuildWaitArgs {
    #[arg(value_name = "BUILD_ID")]
    pub build_id: String,
    #[arg(long = "timeout", default_value = "30m")]
    pub timeout: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct BuildRow {
    pub id: String,
    pub version: String,
    #[serde(rename = "buildNumber")]
    pub build_number: String,
    pub platform: String,
    #[serde(rename = "processingState")]
    pub processing_state: String,
    #[serde(rename = "uploadedDate")]
    pub uploaded_date: String,
}

pub async fn execute(args: &BuildArgs, global: &GlobalArgs) -> Result<()> {
    let ctx = AppStoreConnectContext::from_env()?;
    match &args.command {
        BuildCommand::List(args) => list(&ctx, args, global).await,
        BuildCommand::View(args) => view(&ctx, args, global).await,
        BuildCommand::Upload(args) => upload(&ctx, args, global).await,
        BuildCommand::Wait(args) => wait_command(&ctx, args, global).await,
    }
}

async fn list(
    ctx: &AppStoreConnectContext,
    args: &BuildListArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let app = resolve_app(ctx, &args.app).await?;
    let builds = list_builds(ctx, &app.id, args.version.as_deref(), global.limit).await?;
    print_builds(builds, global)
}

async fn view(
    ctx: &AppStoreConnectContext,
    args: &BuildViewArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let build = get_build(ctx, &args.build_id).await?;
    print_builds(vec![build], global)
}

async fn upload(
    ctx: &AppStoreConnectContext,
    args: &BuildUploadArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let artifact = Path::new(&args.path);
    if !artifact.exists() {
        return Err(anyhow!("artifact does not exist: {}", args.path));
    }
    let timeout = parse_duration(&args.timeout)?;
    let identity = if args.wait {
        Some(extract_artifact_identity(artifact)?)
    } else {
        None
    };

    let app = resolve_app(ctx, &args.app).await?;
    upload_with_altool(ctx, artifact)?;
    println!("Uploaded {} for {}", artifact.display(), app.bundle_id);

    if let Some(identity) = identity {
        let build = wait_for_uploaded_build(ctx, &app.id, &identity, timeout).await?;
        return print_builds(vec![build], global);
    }

    Ok(())
}

async fn wait_command(
    ctx: &AppStoreConnectContext,
    args: &BuildWaitArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let timeout = parse_duration(&args.timeout)?;
    let build = wait_for_build(ctx, &args.build_id, timeout).await?;
    print_builds(vec![build], global)
}

pub async fn list_builds(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    version: Option<&str>,
    limit: Option<i64>,
) -> Result<Vec<BuildRow>> {
    let mut request = ctx.http.get(ctx.url("/v1/builds")).query(&[
        ("filter[app]", app_id),
        ("include", "preReleaseVersion"),
        ("sort", "-uploadedDate"),
    ]);
    if let Some(version) = version {
        request = request.query(&[("filter[preReleaseVersion.version]", version)]);
    }
    if let Some(limit) = limit {
        request = request.query(&[("limit", limit)]);
    }
    let response: Value = request.send().await?.error_for_status()?.json().await?;
    parse_builds_response(&response)
}

pub async fn latest_build(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    version: Option<&str>,
) -> Result<BuildRow> {
    list_builds(ctx, app_id, version, Some(1))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("no build found for app {app_id}"))
}

pub async fn get_build(ctx: &AppStoreConnectContext, build_id: &str) -> Result<BuildRow> {
    let response: Value = ctx
        .http
        .get(ctx.url(&format!("/v1/builds/{build_id}")))
        .query(&[("include", "preReleaseVersion")])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let included = extract_prerelease_versions(&response);
    build_row_with_included(
        response
            .get("data")
            .ok_or_else(|| anyhow!("missing build data"))?,
        &included,
    )
}

pub async fn find_matching_build(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    identity: &ArtifactIdentity,
) -> Result<Option<BuildRow>> {
    let mut query: Vec<(&str, &str)> = vec![
        ("filter[app]", app_id),
        ("filter[preReleaseVersion.version]", &identity.version),
        ("filter[version]", &identity.build_number),
        ("include", "preReleaseVersion"),
        ("sort", "-uploadedDate"),
        ("limit", "20"),
    ];
    if let Some(platform) = identity.platform.as_deref() {
        query.push(("filter[preReleaseVersion.platform]", platform));
    }

    let response: Value = ctx
        .http
        .get(ctx.url("/v1/builds"))
        .query(&query)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let builds = parse_builds_response(&response)?;
    Ok(builds
        .into_iter()
        .find(|build| matches_artifact_identity(build, identity)))
}

fn matches_artifact_identity(build: &BuildRow, identity: &ArtifactIdentity) -> bool {
    if build.version != identity.version || build.build_number != identity.build_number {
        return false;
    }
    if let Some(expected_platform) = identity.platform.as_deref()
        && !build.platform.is_empty()
        && build.platform != expected_platform
    {
        return false;
    }
    true
}

pub(crate) async fn wait_for_uploaded_build(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    identity: &ArtifactIdentity,
    timeout: Duration,
) -> Result<BuildRow> {
    wait_for_uploaded_build_with_interval(ctx, app_id, identity, timeout, DEFAULT_POLL_INTERVAL)
        .await
}

async fn wait_for_uploaded_build_with_interval(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    identity: &ArtifactIdentity,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<BuildRow> {
    let start = Instant::now();
    let matched_build = loop {
        if let Some(build) = find_matching_build(ctx, app_id, identity).await? {
            match build.processing_state.as_str() {
                "VALID" => return Ok(build),
                "FAILED" | "INVALID" => {
                    return Err(anyhow!(
                        "build {} (version {}, build {}) processing failed with state {}",
                        build.id,
                        identity.version,
                        identity.build_number,
                        build.processing_state
                    ));
                }
                _ => break build,
            }
        }

        let remaining = timeout.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Err(anyhow!(
                "failed to find uploaded build (version {}, build {}) for app {app_id}: timed out after {:?}",
                identity.version,
                identity.build_number,
                timeout
            ));
        }
        tokio::time::sleep(poll_interval.min(remaining)).await;
    };

    let remaining = timeout.saturating_sub(start.elapsed());
    if remaining.is_zero() {
        return Err(anyhow!(
            "failed to wait for build {} (version {}, build {}): timed out after {:?} (last state: {})",
            matched_build.id,
            identity.version,
            identity.build_number,
            timeout,
            matched_build.processing_state
        ));
    }
    tokio::time::sleep(poll_interval.min(remaining)).await;

    wait_for_build_until(ctx, &matched_build.id, start, timeout, poll_interval).await
}

pub(crate) async fn wait_for_build(
    ctx: &AppStoreConnectContext,
    build_id: &str,
    timeout: Duration,
) -> Result<BuildRow> {
    wait_for_build_until(
        ctx,
        build_id,
        Instant::now(),
        timeout,
        DEFAULT_POLL_INTERVAL,
    )
    .await
}

async fn wait_for_build_until(
    ctx: &AppStoreConnectContext,
    build_id: &str,
    start: Instant,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<BuildRow> {
    loop {
        let build = get_build(ctx, build_id).await?;
        match build.processing_state.as_str() {
            "VALID" => return Ok(build),
            "FAILED" | "INVALID" => {
                return Err(anyhow!(
                    "build {build_id} processing failed with state {}",
                    build.processing_state
                ));
            }
            _ => {
                let remaining = timeout.saturating_sub(start.elapsed());
                if remaining.is_zero() {
                    return Err(anyhow!(
                        "failed to wait for build {build_id}: timed out after {:?}",
                        timeout
                    ));
                }
                tokio::time::sleep(poll_interval.min(remaining)).await;
            }
        }
    }
}

fn upload_with_altool(ctx: &AppStoreConnectContext, artifact: &Path) -> Result<()> {
    let key_dir = Path::new(&ctx.auth.key_path)
        .parent()
        .ok_or_else(|| anyhow!("APP_STORE_CONNECT_KEY_PATH must include a parent directory"))?;
    let output = Command::new("xcrun")
        .arg("altool")
        .arg("--upload-app")
        .arg("--type")
        .arg(
            if artifact.extension().and_then(|ext| ext.to_str()) == Some("pkg") {
                "macos"
            } else {
                "ios"
            },
        )
        .arg("--file")
        .arg(artifact)
        .arg("--apiKey")
        .arg(&ctx.auth.key_id)
        .arg("--apiIssuer")
        .arg(&ctx.auth.issuer_id)
        .env("API_PRIVATE_KEYS_DIR", key_dir)
        .output()
        .context("failed to run xcrun altool")?;

    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    Err(anyhow!(
        "xcrun altool upload failed\nstdout: {}\nstderr: {}",
        stdout.trim(),
        stderr.trim()
    ))
}

fn print_builds(builds: Vec<BuildRow>, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(&builds, global.json.as_deref());
    }
    let rows = builds
        .into_iter()
        .map(|build| {
            vec![
                build.id,
                build.version,
                build.build_number,
                build.platform,
                build.processing_state,
                build.uploaded_date,
            ]
        })
        .collect::<Vec<_>>();
    print_table(
        &["ID", "VERSION", "BUILD", "PLATFORM", "STATE", "UPLOADED"],
        &rows,
    );
    Ok(())
}

fn parse_builds_response(value: &Value) -> Result<Vec<BuildRow>> {
    let included = extract_prerelease_versions(value);
    value
        .get("data")
        .and_then(Value::as_array)
        .unwrap_or(&Vec::new())
        .iter()
        .map(|item| build_row_with_included(item, &included))
        .collect()
}

fn extract_prerelease_versions(value: &Value) -> HashMap<String, (String, String)> {
    let mut map = HashMap::new();
    let Some(included) = value.get("included").and_then(Value::as_array) else {
        return map;
    };
    for item in included {
        if item.get("type").and_then(Value::as_str) != Some("preReleaseVersions") {
            continue;
        }
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(attrs) = item.get("attributes").and_then(Value::as_object) else {
            continue;
        };
        let version = attr_string(attrs, "version");
        let platform = attr_string(attrs, "platform");
        map.insert(id.to_string(), (version, platform));
    }
    map
}

fn build_row_with_included(
    value: &Value,
    prerelease_versions: &HashMap<String, (String, String)>,
) -> Result<BuildRow> {
    let attrs = value
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("missing build attributes"))?;
    let prerelease_id = value
        .pointer("/relationships/preReleaseVersion/data/id")
        .and_then(Value::as_str);
    let (marketing_version, prerelease_platform) = prerelease_id
        .and_then(|id| prerelease_versions.get(id))
        .cloned()
        .unwrap_or_default();

    let explicit_build_number = attr_string(attrs, "buildNumber");
    let attr_version = attr_string(attrs, "version");
    let (version, build_number) = if !explicit_build_number.is_empty() {
        (
            if !marketing_version.is_empty() {
                marketing_version
            } else {
                attr_version
            },
            explicit_build_number,
        )
    } else {
        (marketing_version, attr_version)
    };

    let platform = if !prerelease_platform.is_empty() {
        prerelease_platform
    } else {
        attr_string(attrs, "platform")
    };

    Ok(BuildRow {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        version,
        build_number,
        platform,
        processing_state: attr_string(attrs, "processingState"),
        uploaded_date: attr_string(attrs, "uploadedDate"),
    })
}

fn attr_string(attrs: &serde_json::Map<String, Value>, key: &str) -> String {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

pub(crate) fn parse_duration(value: &str) -> Result<Duration> {
    let value = value.trim();
    let (number, multiplier) = if let Some(number) = value.strip_suffix('m') {
        (number, 60u64)
    } else if let Some(number) = value.strip_suffix('s') {
        (number, 1u64)
    } else {
        (value, 1u64)
    };
    let number: u64 = number
        .parse()
        .with_context(|| format!("invalid duration: {value}"))?;
    let seconds = number
        .checked_mul(multiplier)
        .ok_or_else(|| anyhow!("duration overflow: {value}"))?;
    Ok(Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        args: BuildArgs,
    }

    #[derive(Debug, Clone)]
    struct RecordedRequest {
        method: String,
        target: String,
    }

    struct MockResponse {
        status: u16,
        body: String,
    }

    impl MockResponse {
        fn json(status: u16, value: Value) -> Self {
            Self {
                status,
                body: value.to_string(),
            }
        }
    }

    async fn spawn_mock_server<F>(handler: F) -> (String, Arc<Mutex<Vec<RecordedRequest>>>)
    where
        F: Fn(&RecordedRequest) -> MockResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let recorded_clone = Arc::clone(&recorded);
        let handler = Arc::new(handler);

        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let recorded = Arc::clone(&recorded_clone);
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        let n = stream.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }

                    let headers_str = String::from_utf8_lossy(&buf).to_string();
                    let first_line = headers_str.lines().next().unwrap_or_default();
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_string();
                    let target = parts.next().unwrap_or_default().to_string();

                    let req = RecordedRequest { method, target };
                    let resp = handler(&req);
                    recorded.lock().unwrap().push(req);

                    let reason = match resp.status {
                        200 => "OK",
                        404 => "Not Found",
                        _ => "Error",
                    };
                    let raw = format!(
                        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp.status,
                        reason,
                        resp.body.len(),
                        resp.body
                    );
                    let _ = stream.write_all(raw.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });

        (format!("http://{addr}"), recorded)
    }

    fn build_item_json(
        id: &str,
        build_number: &str,
        state: &str,
        uploaded: &str,
        prv_id: &str,
    ) -> Value {
        json!({
            "id": id,
            "type": "builds",
            "attributes": {
                "version": build_number,
                "processingState": state,
                "uploadedDate": uploaded,
            },
            "relationships": {
                "preReleaseVersion": {
                    "data": { "type": "preReleaseVersions", "id": prv_id }
                }
            }
        })
    }

    fn prerelease_json(id: &str, marketing_version: &str, platform: &str) -> Value {
        json!({
            "id": id,
            "type": "preReleaseVersions",
            "attributes": {
                "version": marketing_version,
                "platform": platform,
            }
        })
    }

    #[test]
    fn parses_upload_args_with_default_and_custom_timeout() {
        let cli = TestCli::try_parse_from([
            "test",
            "upload",
            "dist/MyApp.ipa",
            "--app",
            "com.example.app",
            "--wait",
        ])
        .unwrap();
        let BuildCommand::Upload(args) = cli.args.command else {
            panic!("expected upload command");
        };
        assert_eq!(args.path, "dist/MyApp.ipa");
        assert_eq!(args.app, "com.example.app");
        assert!(args.wait);
        assert_eq!(args.timeout, "30m");

        let cli = TestCli::try_parse_from([
            "test",
            "upload",
            "dist/MyApp.pkg",
            "--app",
            "com.example.app",
            "--wait",
            "--timeout",
            "45m",
        ])
        .unwrap();
        let BuildCommand::Upload(args) = cli.args.command else {
            panic!("expected upload command");
        };
        assert_eq!(args.timeout, "45m");
    }

    #[test]
    fn parses_durations_and_rejects_invalid_values() {
        assert_eq!(parse_duration("30m").unwrap(), Duration::from_secs(1800));
        assert_eq!(parse_duration("90s").unwrap(), Duration::from_secs(90));
        assert_eq!(parse_duration("45").unwrap(), Duration::from_secs(45));
        assert!(parse_duration("bad").is_err());
        assert!(parse_duration("99999999999999999999m").is_err());
    }

    #[test]
    fn parses_builds_from_asc_and_legacy_shapes() {
        let asc_response = json!({
            "data": [
                build_item_json("build-42", "42", "VALID", "2026-12-05T10:00:00Z", "prv-1")
            ],
            "included": [
                prerelease_json("prv-1", "1.2.0", "IOS")
            ]
        });
        let rows = parse_builds_response(&asc_response).unwrap();
        assert_eq!(
            rows,
            vec![BuildRow {
                id: "build-42".to_string(),
                version: "1.2.0".to_string(),
                build_number: "42".to_string(),
                platform: "IOS".to_string(),
                processing_state: "VALID".to_string(),
                uploaded_date: "2026-12-05T10:00:00Z".to_string(),
            }]
        );

        let legacy_response = json!({
            "data": [{
                "id": "build-7",
                "attributes": {
                    "version": "1.0.0",
                    "buildNumber": "7",
                    "platform": "MAC_OS",
                    "processingState": "PROCESSING",
                    "uploadedDate": "2026-12-01T00:00:00Z"
                }
            }]
        });
        let rows = parse_builds_response(&legacy_response).unwrap();
        assert_eq!(rows[0].version, "1.0.0");
        assert_eq!(rows[0].build_number, "7");
        assert_eq!(rows[0].platform, "MAC_OS");
    }

    #[tokio::test]
    async fn wait_for_uploaded_build_ignores_older_build_and_waits_for_exact_match() {
        let list_calls = Arc::new(AtomicUsize::new(0));
        let get_calls = Arc::new(AtomicUsize::new(0));
        let list_calls_clone = Arc::clone(&list_calls);
        let get_calls_clone = Arc::clone(&get_calls);

        let (base_url, recorded) = spawn_mock_server(move |req| match (req.method.as_str(), req.target.as_str()) {
            ("GET", t) if t.starts_with("/v1/builds?") => {
                let attempt = list_calls_clone.fetch_add(1, Ordering::SeqCst);
                if attempt == 0 {
                    // Simulate an older VALID build still returned while the new build
                    // has not appeared yet.
                    MockResponse::json(
                        200,
                        json!({
                            "data": [
                                build_item_json("build-old", "41", "VALID", "2026-12-04T10:00:00Z", "prv-1")
                            ],
                            "included": [
                                prerelease_json("prv-1", "1.2.0", "IOS")
                            ]
                        }),
                    )
                } else {
                    MockResponse::json(
                        200,
                        json!({
                            "data": [
                                build_item_json("build-new", "42", "PROCESSING", "2026-12-05T10:00:00Z", "prv-1")
                            ],
                            "included": [
                                prerelease_json("prv-1", "1.2.0", "IOS")
                            ]
                        }),
                    )
                }
            }
            ("GET", t) if t.starts_with("/v1/builds/build-new") => {
                let attempt = get_calls_clone.fetch_add(1, Ordering::SeqCst);
                let state = if attempt == 0 { "PROCESSING" } else { "VALID" };
                MockResponse::json(
                    200,
                    json!({
                        "data": build_item_json("build-new", "42", state, "2026-12-05T10:00:00Z", "prv-1"),
                        "included": [
                            prerelease_json("prv-1", "1.2.0", "IOS")
                        ]
                    }),
                )
            }
            _ => MockResponse::json(404, json!({})),
        })
        .await;

        let ctx = AppStoreConnectContext::for_test(base_url);
        let identity = ArtifactIdentity {
            version: "1.2.0".to_string(),
            build_number: "42".to_string(),
            platform: Some("IOS".to_string()),
        };

        let build = wait_for_uploaded_build_with_interval(
            &ctx,
            "1001",
            &identity,
            Duration::from_secs(5),
            Duration::from_millis(10),
        )
        .await
        .unwrap();

        assert_eq!(build.id, "build-new");
        assert_eq!(build.version, "1.2.0");
        assert_eq!(build.build_number, "42");
        assert_eq!(build.platform, "IOS");
        assert_eq!(build.processing_state, "VALID");

        let requests = recorded.lock().unwrap();
        let list_target = &requests[0].target;
        assert!(
            list_target.contains("filter%5Bapp%5D=1001"),
            "{list_target}"
        );
        assert!(
            list_target.contains("filter%5BpreReleaseVersion.version%5D=1.2.0"),
            "{list_target}"
        );
        assert!(
            list_target.contains("filter%5Bversion%5D=42"),
            "{list_target}"
        );
        assert!(
            list_target.contains("filter%5BpreReleaseVersion.platform%5D=IOS"),
            "{list_target}"
        );
        assert!(
            list_target.contains("include=preReleaseVersion"),
            "{list_target}"
        );
        assert_eq!(list_calls.load(Ordering::SeqCst), 2);
        assert_eq!(get_calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn wait_for_uploaded_build_ignores_same_version_on_other_platform() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_clone = Arc::clone(&calls);

        let (base_url, _) = spawn_mock_server(move |req| match (req.method.as_str(), req.target.as_str()) {
            ("GET", t) if t.starts_with("/v1/builds?") => {
                let attempt = calls_clone.fetch_add(1, Ordering::SeqCst);
                if attempt == 0 {
                    MockResponse::json(
                        200,
                        json!({
                            "data": [
                                build_item_json("build-ios", "42", "VALID", "2026-12-05T09:00:00Z", "prv-ios")
                            ],
                            "included": [
                                prerelease_json("prv-ios", "1.2.0", "IOS")
                            ]
                        }),
                    )
                } else {
                    MockResponse::json(
                        200,
                        json!({
                            "data": [
                                build_item_json("build-mac", "42", "VALID", "2026-12-05T10:00:00Z", "prv-mac")
                            ],
                            "included": [
                                prerelease_json("prv-mac", "1.2.0", "MAC_OS")
                            ]
                        }),
                    )
                }
            }
            _ => MockResponse::json(404, json!({})),
        })
        .await;

        let ctx = AppStoreConnectContext::for_test(base_url);
        let identity = ArtifactIdentity {
            version: "1.2.0".to_string(),
            build_number: "42".to_string(),
            platform: Some("MAC_OS".to_string()),
        };

        let build = wait_for_uploaded_build_with_interval(
            &ctx,
            "1001",
            &identity,
            Duration::from_secs(5),
            Duration::from_millis(10),
        )
        .await
        .unwrap();

        assert_eq!(build.id, "build-mac");
        assert_eq!(build.platform, "MAC_OS");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn wait_for_uploaded_build_fails_immediately_on_invalid_or_failed_state() {
        for state in ["INVALID", "FAILED"] {
            let (base_url, _) = spawn_mock_server(move |_| {
                MockResponse::json(
                    200,
                    json!({
                        "data": [
                            build_item_json("build-bad", "42", state, "2026-12-05T10:00:00Z", "prv-1")
                        ],
                        "included": [
                            prerelease_json("prv-1", "1.2.0", "IOS")
                        ]
                    }),
                )
            })
            .await;

            let ctx = AppStoreConnectContext::for_test(base_url);
            let identity = ArtifactIdentity {
                version: "1.2.0".to_string(),
                build_number: "42".to_string(),
                platform: Some("IOS".to_string()),
            };

            let err = wait_for_uploaded_build_with_interval(
                &ctx,
                "1001",
                &identity,
                Duration::from_secs(5),
                Duration::from_millis(10),
            )
            .await
            .unwrap_err()
            .to_string();

            assert!(err.contains("build-bad"), "{err}");
            assert!(err.contains(state), "{err}");
        }
    }

    #[tokio::test]
    async fn wait_for_uploaded_build_times_out_when_build_never_appears() {
        let (base_url, _) =
            spawn_mock_server(|_| MockResponse::json(200, json!({ "data": [] }))).await;

        let ctx = AppStoreConnectContext::for_test(base_url);
        let identity = ArtifactIdentity {
            version: "1.2.0".to_string(),
            build_number: "99".to_string(),
            platform: Some("IOS".to_string()),
        };

        let err = wait_for_uploaded_build_with_interval(
            &ctx,
            "1001",
            &identity,
            Duration::from_millis(40),
            Duration::from_millis(15),
        )
        .await
        .unwrap_err()
        .to_string();

        assert!(err.contains("timed out"), "{err}");
        assert!(err.contains("1.2.0"), "{err}");
        assert!(err.contains("99"), "{err}");
    }

    #[tokio::test]
    async fn wait_for_uploaded_build_times_out_when_matched_build_stays_processing() {
        let (base_url, _) = spawn_mock_server(|req| match (req.method.as_str(), req.target.as_str()) {
            ("GET", t) if t.starts_with("/v1/builds?") => MockResponse::json(
                200,
                json!({
                    "data": [
                        build_item_json("build-slow", "42", "PROCESSING", "2026-12-05T10:00:00Z", "prv-1")
                    ],
                    "included": [
                        prerelease_json("prv-1", "1.2.0", "IOS")
                    ]
                }),
            ),
            ("GET", t) if t.starts_with("/v1/builds/build-slow") => MockResponse::json(
                200,
                json!({
                    "data": build_item_json("build-slow", "42", "PROCESSING", "2026-12-05T10:00:00Z", "prv-1"),
                    "included": [
                        prerelease_json("prv-1", "1.2.0", "IOS")
                    ]
                }),
            ),
            _ => MockResponse::json(404, json!({})),
        })
        .await;

        let ctx = AppStoreConnectContext::for_test(base_url);
        let identity = ArtifactIdentity {
            version: "1.2.0".to_string(),
            build_number: "42".to_string(),
            platform: Some("IOS".to_string()),
        };

        let err = wait_for_uploaded_build_with_interval(
            &ctx,
            "1001",
            &identity,
            Duration::from_millis(40),
            Duration::from_millis(15),
        )
        .await
        .unwrap_err()
        .to_string();

        assert!(err.contains("timed out"), "{err}");
        assert!(err.contains("build-slow"), "{err}");
    }

    #[tokio::test]
    async fn upload_wait_validates_timeout_and_artifact_before_uploading() {
        let dir = tempfile::tempdir().unwrap();
        let bad_ipa = dir.path().join("Broken.ipa");
        std::fs::write(&bad_ipa, b"not a zip").unwrap();

        let ctx = AppStoreConnectContext::for_test("http://127.0.0.1:1");
        let global = GlobalArgs {
            json: None,
            limit: None,
            paginate: false,
            verbose: false,
            debug: false,
            no_color: false,
        };

        let bad_timeout_args = BuildUploadArgs {
            path: bad_ipa.to_string_lossy().into_owned(),
            app: "com.example.app".to_string(),
            wait: true,
            timeout: "invalid".to_string(),
        };
        let err = upload(&ctx, &bad_timeout_args, &global)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("invalid duration"), "{err}");

        let bad_artifact_args = BuildUploadArgs {
            path: bad_ipa.to_string_lossy().into_owned(),
            app: "com.example.app".to_string(),
            wait: true,
            timeout: "10m".to_string(),
        };
        let err = upload(&ctx, &bad_artifact_args, &global)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("failed to open IPA as zip archive"), "{err}");
    }
}
