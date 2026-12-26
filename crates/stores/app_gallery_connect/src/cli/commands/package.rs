use crate::cli::GlobalArgs;
use crate::cli::commands::app::{ensure_success, resolve_app_id};
use crate::types::PackageState;
use crate::{AppGalleryContext, print_json, print_table};
use anyhow::{Context as _, Result, anyhow};
use clap::{Args, Subcommand};
use reqwest::header::CONTENT_LENGTH;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Args, Debug)]
pub struct PackageArgs {
    #[command(subcommand)]
    pub command: PackageCommand,
}

#[derive(Subcommand, Debug)]
pub enum PackageCommand {
    #[command(about = "List packages associated with an AppGallery app")]
    List(PackageListArgs),
    #[command(about = "Query an AAB package compilation status")]
    Status(PackageStatusArgs),
    #[command(about = "Upload an APK or AAB package to AppGallery Connect")]
    Upload(PackageUploadArgs),
}

#[derive(Args, Debug)]
pub struct PackageListArgs {
    #[arg(value_name = "APP_ID")]
    pub app_id: String,
    #[arg(long, default_value_t = 0)]
    pub offset: i32,
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(i32).range(1..=100))]
    pub limit: i32,
}

#[derive(Args, Debug)]
pub struct PackageStatusArgs {
    #[arg(value_name = "APP_ID")]
    pub app_id: String,
    #[arg(value_name = "PACKAGE_ID", num_args = 1..)]
    pub package_id: Vec<String>,
}

#[derive(Args, Debug)]
pub struct PackageUploadArgs {
    /// Path to the APK or AAB package file
    #[arg(value_name = "FILE")]
    pub file: PathBuf,
    /// AppGallery app ID or package name
    #[arg(long = "app-id")]
    pub app_id: String,
    /// Release type (1 = official release, 3 = open testing)
    #[arg(long = "release-type", default_value_t = 1)]
    pub release_type: i32,
    /// Release phase (0 = full release, 1 = phased release)
    #[arg(long = "release-phase", default_value_t = 0)]
    pub release_phase: i32,
    /// Wait for AppGallery package compilation/processing to finish
    #[arg(long = "wait", default_value_t = false)]
    pub wait: bool,
    /// Maximum wait duration when --wait is enabled (e.g. 30m, 120s, 1h)
    #[arg(long = "timeout", default_value = "30m")]
    pub timeout: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PackageUploadResult {
    #[serde(rename = "appId")]
    pub app_id: String,
    #[serde(rename = "fileName")]
    pub file_name: String,
    #[serde(rename = "objectId")]
    pub object_id: String,
    #[serde(rename = "packageId", skip_serializing_if = "Option::is_none")]
    pub package_id: Option<String>,
    #[serde(rename = "successStatus", skip_serializing_if = "Option::is_none")]
    pub success_status: Option<i32>,
    #[serde(rename = "aabCompileStatus", skip_serializing_if = "Option::is_none")]
    pub aab_compile_status: Option<i32>,
}

#[derive(Debug, Deserialize)]
struct UploadHeaderItem {
    name: String,
    value: String,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum UploadHeaders {
    Map(BTreeMap<String, Value>),
    List(Vec<UploadHeaderItem>),
}

impl UploadHeaders {
    fn pairs(&self) -> Vec<(String, String)> {
        match self {
            Self::Map(map) => map
                .iter()
                .map(|(name, value)| {
                    let value = match value {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    (name.clone(), value)
                })
                .collect(),
            Self::List(list) => list
                .iter()
                .map(|item| (item.name.clone(), item.value.clone()))
                .collect(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct RetCode {
    code: i64,
    #[serde(default)]
    msg: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UploadUrlInfo {
    url: String,
    #[serde(rename = "objectId")]
    object_id: String,
    headers: Option<UploadHeaders>,
}

#[derive(Debug, Deserialize)]
struct UploadUrlResponse {
    ret: RetCode,
    #[serde(rename = "urlInfo")]
    url_info: Option<UploadUrlInfo>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum PkgVersionField {
    List(Vec<String>),
    Single(String),
}

impl PkgVersionField {
    fn first(&self) -> Option<&str> {
        match self {
            Self::List(items) => items.first().map(String::as_str),
            Self::Single(item) if !item.trim().is_empty() => Some(item.as_str()),
            Self::Single(_) => None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ApplyPackageResponse {
    ret: RetCode,
    #[serde(rename = "pkgVersion", default)]
    pkg_version: Option<PkgVersionField>,
}

pub async fn execute(args: &PackageArgs, global: &GlobalArgs) -> Result<()> {
    let context = AppGalleryContext::from_env().await?;
    match &args.command {
        PackageCommand::List(args) => list(args, global, &context).await,
        PackageCommand::Status(args) => status(args, global, &context).await,
        PackageCommand::Upload(args) => upload(args, global, &context).await,
    }
}

async fn list(
    args: &PackageListArgs,
    global: &GlobalArgs,
    context: &AppGalleryContext,
) -> Result<()> {
    let response = context
        .client
        .get_package_list(&args.app_id, Some(args.offset), Some(args.limit), None)
        .await?
        .into_inner();
    ensure_success(response.ret.code, &response.ret.msg)?;
    if global.json.is_some() {
        return print_json(&response.pkg_list, global.json.as_deref());
    }
    let rows = response
        .pkg_list
        .into_iter()
        .map(|package| {
            vec![
                package.file_name,
                package.version_name.unwrap_or_else(|| "-".to_string()),
                package.version_code.to_string(),
                package.pkg_version,
                package.package_size.to_string(),
            ]
        })
        .collect::<Vec<_>>();
    print_table(
        &["FILE", "VERSION", "VERSION_CODE", "PACKAGE_ID", "SIZE"],
        &rows,
    );
    Ok(())
}

async fn status(
    args: &PackageStatusArgs,
    global: &GlobalArgs,
    context: &AppGalleryContext,
) -> Result<()> {
    if args.package_id.is_empty() {
        anyhow::bail!("at least one PACKAGE_ID is required");
    }
    let package_ids = args.package_id.join(",");
    let response = context
        .client
        .get_package_compile_status(&args.app_id, &package_ids, None)
        .await?
        .into_inner();
    ensure_success(response.ret.code, &response.ret.msg)?;
    if global.json.is_some() {
        return print_json(&response, global.json.as_deref());
    }
    let rows = response
        .pkg_state_list
        .into_iter()
        .map(|state| {
            vec![
                state.pkg_id,
                state.success_status.to_string(),
                state
                    .aab_compile_status
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "-".to_string()),
                state
                    .fail_reason
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "-".to_string()),
            ]
        })
        .collect::<Vec<_>>();
    print_table(
        &["PACKAGE_ID", "STATUS", "AAB_COMPILE_STATUS", "FAIL_REASON"],
        &rows,
    );
    Ok(())
}

async fn upload(
    args: &PackageUploadArgs,
    global: &GlobalArgs,
    context: &AppGalleryContext,
) -> Result<()> {
    let result = upload_with_poll_interval(args, context, DEFAULT_POLL_INTERVAL).await?;
    if global.json.is_some() {
        return print_json(&result, global.json.as_deref());
    }
    print_table(
        &["APP_ID", "FILE", "OBJECT_ID", "PACKAGE_ID", "STATUS"],
        &[vec![
            result.app_id,
            result.file_name,
            result.object_id,
            result.package_id.unwrap_or_else(|| "-".to_string()),
            result
                .success_status
                .map(|status| status.to_string())
                .unwrap_or_else(|| "uploaded".to_string()),
        ]],
    );
    Ok(())
}

pub async fn upload_with_poll_interval(
    args: &PackageUploadArgs,
    context: &AppGalleryContext,
    poll_interval: Duration,
) -> Result<PackageUploadResult> {
    if !args.file.is_file() {
        return Err(anyhow!(
            "package file does not exist: {}",
            args.file.display()
        ));
    }
    let file_name = args
        .file
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| anyhow!("invalid package filename: {}", args.file.display()))?
        .to_string();
    let bytes = tokio::fs::read(&args.file)
        .await
        .with_context(|| format!("failed to read package file {}", args.file.display()))?;
    let file_size = bytes.len() as u64;

    let app_id = resolve_app_id(context, &args.app_id).await?;
    let timeout = if args.wait {
        Some(parse_duration(&args.timeout)?)
    } else {
        None
    };

    // Snapshot existing package IDs before upload so --wait can identify the new
    // package even if applyUploadedPackage does not return pkgVersion.
    let existing_pkg_ids: HashSet<String> = if args.wait {
        snapshot_package_ids(context, &app_id)
            .await
            .unwrap_or_default()
    } else {
        HashSet::new()
    };

    crate::output::log_verbose(&format!(
        "Requesting OBS upload URL for {file_name} ({file_size} bytes) on app {app_id}"
    ));
    let url_info = request_upload_url(context, &app_id, &file_name, file_size).await?;

    crate::output::log_verbose(&format!("Uploading {file_name} to {}", url_info.url));
    upload_bytes_to_obs(&url_info, bytes).await?;

    crate::output::log_verbose(&format!(
        "Applying uploaded package {file_name} (objectId={})",
        url_info.object_id
    ));
    let applied_pkg_id = apply_uploaded_package(
        context,
        &app_id,
        args.release_type,
        args.release_phase,
        &file_name,
        &url_info.object_id,
    )
    .await?;

    let mut result = PackageUploadResult {
        app_id: app_id.clone(),
        file_name: file_name.clone(),
        object_id: url_info.object_id,
        package_id: applied_pkg_id,
        success_status: None,
        aab_compile_status: None,
    };

    if let Some(timeout) = timeout {
        let start = Instant::now();
        let pkg_id = match result.package_id.clone() {
            Some(id) => id,
            None => {
                discover_uploaded_package_id(
                    context,
                    &app_id,
                    &file_name,
                    &existing_pkg_ids,
                    start,
                    timeout,
                    poll_interval,
                )
                .await?
            }
        };
        result.package_id = Some(pkg_id.clone());
        let state =
            wait_for_compile_status(context, &app_id, &pkg_id, start, timeout, poll_interval)
                .await?;
        result.success_status = Some(state.success_status);
        result.aab_compile_status = state.aab_compile_status;
    }

    Ok(result)
}

async fn snapshot_package_ids(
    context: &AppGalleryContext,
    app_id: &str,
) -> Result<HashSet<String>> {
    let response = context
        .client
        .get_package_list(app_id, Some(0), Some(100), None)
        .await?
        .into_inner();
    ensure_success(response.ret.code, &response.ret.msg)?;
    Ok(response
        .pkg_list
        .into_iter()
        .map(|pkg| pkg.pkg_version)
        .collect())
}

async fn request_upload_url(
    context: &AppGalleryContext,
    app_id: &str,
    file_name: &str,
    content_length: u64,
) -> Result<UploadUrlInfo> {
    let url = context.api_url("/api/publish/v2/upload-url/for-obs");
    let response = context
        .http
        .get(&url)
        .query(&[
            ("appId", app_id),
            ("fileName", file_name),
            ("contentLength", &content_length.to_string()),
        ])
        .send()
        .await
        .context("AppGallery upload-url request failed")?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "AppGallery upload-url request failed with status {status}: {body}"
        ));
    }
    let parsed: UploadUrlResponse = response
        .json()
        .await
        .context("failed to decode AppGallery upload-url response")?;
    ensure_success(
        parsed.ret.code,
        parsed.ret.msg.as_deref().unwrap_or_default(),
    )?;
    parsed
        .url_info
        .ok_or_else(|| anyhow!("AppGallery upload-url response missing urlInfo"))
}

async fn upload_bytes_to_obs(url_info: &UploadUrlInfo, bytes: Vec<u8>) -> Result<()> {
    // Use a clean HTTP client without AppGallery Authorization/client_id headers
    // so OBS presigned URL signatures remain valid.
    let obs_client = reqwest::Client::new();
    let mut request = obs_client.put(&url_info.url);
    for (name, value) in url_info
        .headers
        .as_ref()
        .map(UploadHeaders::pairs)
        .unwrap_or_default()
    {
        if !name.eq_ignore_ascii_case(CONTENT_LENGTH.as_str()) {
            request = request.header(name, value);
        }
    }
    let response = request
        .body(bytes)
        .send()
        .await
        .context("AppGallery OBS package upload failed")?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "AppGallery OBS package upload failed with status {status}: {body}"
        ));
    }
    Ok(())
}

async fn apply_uploaded_package(
    context: &AppGalleryContext,
    app_id: &str,
    release_type: i32,
    release_phase: i32,
    file_name: &str,
    object_id: &str,
) -> Result<Option<String>> {
    let url = context.api_url("/api/publish/v3/app-package-info");
    let response = context
        .http
        .put(&url)
        .query(&[
            ("appId", app_id),
            ("releaseType", &release_type.to_string()),
            ("releasePhase", &release_phase.to_string()),
        ])
        .json(&json!({
            "fileName": file_name,
            "objectId": object_id,
        }))
        .send()
        .await
        .context("AppGallery apply-uploaded-package request failed")?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "AppGallery apply-uploaded-package failed with status {status}: {body}"
        ));
    }
    let parsed: ApplyPackageResponse = response
        .json()
        .await
        .context("failed to decode AppGallery apply-uploaded-package response")?;
    ensure_success(
        parsed.ret.code,
        parsed.ret.msg.as_deref().unwrap_or_default(),
    )?;
    Ok(parsed
        .pkg_version
        .as_ref()
        .and_then(PkgVersionField::first)
        .map(str::to_owned))
}

async fn discover_uploaded_package_id(
    context: &AppGalleryContext,
    app_id: &str,
    file_name: &str,
    existing_ids: &HashSet<String>,
    start: Instant,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<String> {
    loop {
        let response = context
            .client
            .get_package_list(app_id, Some(0), Some(100), None)
            .await?
            .into_inner();
        ensure_success(response.ret.code, &response.ret.msg)?;

        let mut candidates: Vec<_> = response
            .pkg_list
            .into_iter()
            .filter(|pkg| !existing_ids.contains(&pkg.pkg_version))
            .collect();
        candidates.sort_by_key(|pkg| std::cmp::Reverse(pkg.upload_time));

        if let Some(found) = candidates
            .iter()
            .find(|pkg| pkg.file_name == file_name)
            .or_else(|| candidates.first())
        {
            return Ok(found.pkg_version.clone());
        }

        if start.elapsed() >= timeout {
            return Err(anyhow!(
                "timed out after {timeout:?} waiting for uploaded package `{file_name}` to appear in AppGallery package list"
            ));
        }
        tokio::time::sleep(poll_interval).await;
    }
}

async fn wait_for_compile_status(
    context: &AppGalleryContext,
    app_id: &str,
    pkg_id: &str,
    start: Instant,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<PackageState> {
    loop {
        let response = context
            .client
            .get_package_compile_status(app_id, pkg_id, None)
            .await?
            .into_inner();
        ensure_success(response.ret.code, &response.ret.msg)?;

        let state = response
            .pkg_state_list
            .into_iter()
            .find(|item| item.pkg_id == pkg_id);

        if let Some(state) = state {
            crate::output::log_verbose(&format!(
                "Package {pkg_id} compile status: successStatus={} aabCompileStatus={:?}",
                state.success_status, state.aab_compile_status
            ));
            match state.success_status {
                0 => return Ok(state),
                1 => {
                    // Still compiling / processing
                }
                other => {
                    return Err(anyhow!(
                        "AppGallery package {pkg_id} compilation failed (successStatus={other}, aabCompileStatus={:?}, failReason={:?})",
                        state.aab_compile_status,
                        state.fail_reason
                    ));
                }
            }
        }

        if start.elapsed() >= timeout {
            return Err(anyhow!(
                "timed out after {timeout:?} waiting for AppGallery package {pkg_id} to compile"
            ));
        }
        tokio::time::sleep(poll_interval).await;
    }
}

fn parse_duration(value: &str) -> Result<Duration> {
    let trimmed = value.trim();
    if let Some(secs) = trimmed.strip_suffix('s') {
        let n: u64 = secs
            .parse()
            .with_context(|| format!("invalid timeout duration `{value}`"))?;
        return Ok(Duration::from_secs(n));
    }
    if let Some(mins) = trimmed.strip_suffix('m') {
        let n: u64 = mins
            .parse()
            .with_context(|| format!("invalid timeout duration `{value}`"))?;
        return Ok(Duration::from_secs(n * 60));
    }
    if let Some(hours) = trimmed.strip_suffix('h') {
        let n: u64 = hours
            .parse()
            .with_context(|| format!("invalid timeout duration `{value}`"))?;
        return Ok(Duration::from_secs(n * 3600));
    }
    let n: u64 = trimmed
        .parse()
        .with_context(|| format!("invalid timeout duration `{value}`; expected e.g. 30m, 120s"))?;
    Ok(Duration::from_secs(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_agc(
        handler: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static,
    ) -> (String, Arc<Mutex<Vec<(String, String)>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let handler = Arc::new(handler);

        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let recorded = recorded.clone();
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16 * 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first = req.lines().next().unwrap_or_default();
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_string();
                    let target = parts.next().unwrap_or_default().to_string();
                    recorded
                        .lock()
                        .unwrap()
                        .push((method.clone(), target.clone()));
                    let (status, body) = handler(&method, &target);
                    let reason = if status == 200 { "OK" } else { "Error" };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        (format!("http://{addr}"), calls)
    }

    #[tokio::test]
    async fn package_upload_with_wait_polls_until_compiled() {
        let base_holder = Arc::new(Mutex::new(String::new()));
        let base_ref = base_holder.clone();
        let status_polls = Arc::new(AtomicUsize::new(0));
        let polls_ref = status_polls.clone();

        let (base_url, calls) = spawn_mock_agc(move |method, target| {
            let base = base_ref.lock().unwrap().clone();
            if method == "GET" && target.starts_with("/api/publish/v2/package-list") {
                (
                    200,
                    json!({"ret": {"code": 0, "msg": "ok"}, "pkgList": []}).to_string(),
                )
            } else if method == "GET" && target.starts_with("/api/publish/v2/upload-url/for-obs") {
                (
                    200,
                    json!({
                        "ret": {"code": 0, "msg": "ok"},
                        "urlInfo": {
                            "url": format!("{base}/obs/upload"),
                            "objectId": "obj-123",
                            "headers": {"x-amz-test": "1"}
                        }
                    })
                    .to_string(),
                )
            } else if method == "PUT" && target == "/obs/upload" {
                (200, "{}".to_string())
            } else if method == "PUT" && target.starts_with("/api/publish/v3/app-package-info") {
                (
                    200,
                    json!({"ret": {"code": 0, "msg": "ok"}, "pkgVersion": ["pkg-999"]}).to_string(),
                )
            } else if method == "GET"
                && target.starts_with("/api/publish/v2/package/compile/status")
            {
                let n = polls_ref.fetch_add(1, Ordering::SeqCst);
                let success_status = if n == 0 { 1 } else { 0 };
                (
                    200,
                    json!({
                        "ret": {"code": 0, "msg": "ok"},
                        "pkgStateList": [{
                            "pkgId": "pkg-999",
                            "successStatus": success_status,
                            "aabCompileStatus": if success_status == 0 { 2 } else { 1 }
                        }]
                    })
                    .to_string(),
                )
            } else {
                (
                    404,
                    json!({"ret": {"code": 404, "msg": "not found"}}).to_string(),
                )
            }
        })
        .await;
        *base_holder.lock().unwrap() = base_url.clone();

        let pkg_file =
            std::env::temp_dir().join(format!("fastforge-agc-test-{}.aab", std::process::id()));
        std::fs::write(&pkg_file, b"fake-aab-content").unwrap();

        let ctx = AppGalleryContext::for_test(base_url);
        let result = upload_with_poll_interval(
            &PackageUploadArgs {
                file: pkg_file.clone(),
                app_id: "100200300".into(),
                release_type: 1,
                release_phase: 0,
                wait: true,
                timeout: "10s".into(),
            },
            &ctx,
            Duration::from_millis(5),
        )
        .await
        .unwrap();

        assert_eq!(result.object_id, "obj-123");
        assert_eq!(result.package_id.as_deref(), Some("pkg-999"));
        assert_eq!(result.success_status, Some(0));
        assert_eq!(status_polls.load(Ordering::SeqCst), 2);
        assert!(
            calls
                .lock()
                .unwrap()
                .iter()
                .any(|(m, t)| m == "PUT" && t == "/obs/upload")
        );

        let _ = std::fs::remove_file(pkg_file);
    }

    #[tokio::test]
    async fn package_upload_wait_fails_when_compilation_fails() {
        let base_holder = Arc::new(Mutex::new(String::new()));
        let base_ref = base_holder.clone();

        let (base_url, _) = spawn_mock_agc(move |method, target| {
            let base = base_ref.lock().unwrap().clone();
            if method == "GET" && target.starts_with("/api/publish/v2/package-list") {
                (
                    200,
                    json!({"ret": {"code": 0, "msg": "ok"}, "pkgList": []}).to_string(),
                )
            } else if method == "GET" && target.starts_with("/api/publish/v2/upload-url/for-obs") {
                (
                    200,
                    json!({
                        "ret": {"code": 0, "msg": "ok"},
                        "urlInfo": {
                            "url": format!("{base}/obs/upload"),
                            "objectId": "obj-fail",
                            "headers": []
                        }
                    })
                    .to_string(),
                )
            } else if method == "PUT" && target == "/obs/upload" {
                (200, "{}".to_string())
            } else if method == "PUT" && target.starts_with("/api/publish/v3/app-package-info") {
                (
                    200,
                    json!({"ret": {"code": 0, "msg": "ok"}, "pkgVersion": ["pkg-bad"]}).to_string(),
                )
            } else if method == "GET"
                && target.starts_with("/api/publish/v2/package/compile/status")
            {
                (
                    200,
                    json!({
                        "ret": {"code": 0, "msg": "ok"},
                        "pkgStateList": [{
                            "pkgId": "pkg-bad",
                            "successStatus": 2,
                            "failReason": 5
                        }]
                    })
                    .to_string(),
                )
            } else {
                (404, "{}".to_string())
            }
        })
        .await;
        *base_holder.lock().unwrap() = base_url.clone();

        let pkg_file =
            std::env::temp_dir().join(format!("fastforge-agc-fail-{}.aab", std::process::id()));
        std::fs::write(&pkg_file, b"bad-aab").unwrap();

        let ctx = AppGalleryContext::for_test(base_url);
        let err = upload_with_poll_interval(
            &PackageUploadArgs {
                file: pkg_file.clone(),
                app_id: "100200300".into(),
                release_type: 1,
                release_phase: 0,
                wait: true,
                timeout: "10s".into(),
            },
            &ctx,
            Duration::from_millis(5),
        )
        .await
        .unwrap_err();

        assert!(err.to_string().contains("compilation failed"));
        assert!(err.to_string().contains("failReason=Some(5)"));

        let _ = std::fs::remove_file(pkg_file);
    }

    #[test]
    fn parse_duration_supports_seconds_minutes_hours() {
        assert_eq!(parse_duration("45s").unwrap(), Duration::from_secs(45));
        assert_eq!(parse_duration("30m").unwrap(), Duration::from_secs(1800));
        assert_eq!(parse_duration("2h").unwrap(), Duration::from_secs(7200));
        assert_eq!(parse_duration("90").unwrap(), Duration::from_secs(90));
        assert!(parse_duration("abc").is_err());
    }
}
