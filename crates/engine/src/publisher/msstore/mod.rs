use crate::publisher::common::{
    argument, argument_or_env, artifact_path, file_body, file_name, http_client, missing_env,
    to_publish_error,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};
use tempfile::NamedTempFile;
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

pub struct MicrosoftStorePublisher;

const PUBLISHER_NAME: &str = "msstore";
const ENV_TENANT_ID: &str = "MICROSOFT_STORE_TENANT_ID";
const ENV_CLIENT_ID: &str = "MICROSOFT_STORE_CLIENT_ID";
const ENV_CLIENT_SECRET: &str = "MICROSOFT_STORE_CLIENT_SECRET";
const ENV_CREDENTIALS: &str = "MICROSOFT_STORE_CREDENTIALS";

const DEFAULT_API_BASE: &str = "https://manage.devcenter.microsoft.com";
const DEFAULT_RESOURCE: &str = "https://manage.devcenter.microsoft.com";
const PARTNER_CENTER_PRODUCTS_URL: &str = "https://partner.microsoft.com/dashboard/products";

const SUPPORTED_EXTENSIONS: &[&str] = &[
    "msix",
    "msixbundle",
    "msixupload",
    "appx",
    "appxbundle",
    "appxupload",
    "zip",
];

const SINGLE_PUT_THRESHOLD: u64 = 64 * 1024 * 1024;
const BLOCK_SIZE: usize = 8 * 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
struct MsStorePublishOptions {
    tenant_id: String,
    client_id: String,
    client_secret: String,
    token_endpoint: Option<String>,
    app_id: String,
    flight_id: Option<String>,
    commit: bool,
    wait: bool,
    timeout: Duration,
    replace_pending: bool,
    keep_existing_packages: bool,
    rollout_percentage: Option<f64>,
    release_notes: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CredentialsJson {
    #[serde(alias = "tenantId")]
    tenant_id: String,
    #[serde(alias = "clientId")]
    client_id: String,
    #[serde(alias = "clientSecret")]
    client_secret: String,
    #[serde(default, alias = "tokenEndpoint")]
    token_endpoint: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
}

impl AppPublisher for MicrosoftStorePublisher {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        PUBLISHER_NAME
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_publish(
        &self,
        config: &PublishConfig,
        on_progress: Option<&PublishProgressCallback>,
    ) -> Result<PublishResult, PublishError> {
        let artifact = artifact_path(config)?;
        ensure_supported_package(artifact)?;
        let options = MsStorePublishOptions::from_config(config)?;
        let client = http_client()?;
        publish_with_base(
            &client,
            DEFAULT_API_BASE,
            POLL_INTERVAL,
            SINGLE_PUT_THRESHOLD,
            BLOCK_SIZE,
            artifact,
            &options,
            on_progress,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn publish_with_base(
    client: &Client,
    api_base: &str,
    poll_interval: Duration,
    single_put_threshold: u64,
    block_size: usize,
    artifact: &str,
    options: &MsStorePublishOptions,
    on_progress: Option<&PublishProgressCallback>,
) -> Result<PublishResult, PublishError> {
    let api_base = api_base.trim_end_matches('/');
    let package_file_name = file_name(artifact)?;
    let token = fetch_access_token(client, options)?;

    let submission_id = if let Some(flight_id) = options.flight_id.as_deref() {
        publish_flight(
            client,
            api_base,
            &token,
            artifact,
            &package_file_name,
            options,
            flight_id,
            poll_interval,
            single_put_threshold,
            block_size,
            on_progress,
        )?
    } else {
        publish_main_submission(
            client,
            api_base,
            &token,
            artifact,
            &package_file_name,
            options,
            poll_interval,
            single_put_threshold,
            block_size,
            on_progress,
        )?
    };

    let url = if let Some(flight_id) = options.flight_id.as_deref() {
        format!(
            "{PARTNER_CENTER_PRODUCTS_URL}/{}/flights/{flight_id}/submissions/{submission_id}",
            options.app_id
        )
    } else {
        format!(
            "{PARTNER_CENTER_PRODUCTS_URL}/{}/submissions/{submission_id}",
            options.app_id
        )
    };

    Ok(PublishResult {
        success: true,
        message: url,
    })
}

#[allow(clippy::too_many_arguments)]
fn publish_main_submission(
    client: &Client,
    api_base: &str,
    token: &str,
    artifact: &str,
    package_file_name: &str,
    options: &MsStorePublishOptions,
    poll_interval: Duration,
    single_put_threshold: u64,
    block_size: usize,
    on_progress: Option<&PublishProgressCallback>,
) -> Result<String, PublishError> {
    let app_url = format!("{api_base}/v1.0/my/applications/{}", options.app_id);
    let app: Value = send_json(client.get(&app_url).bearer_auth(token), "get application")?;

    if let Some(pending_id) = app
        .get("pendingApplicationSubmission")
        .and_then(|v| v.get("id"))
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
    {
        if !options.replace_pending {
            return Err(PublishError::General(format!(
                "Microsoft Store app `{}` already has a pending submission (`{pending_id}`). Pass `--publish-arg replace-pending=true` to replace it.",
                options.app_id
            )));
        }
        let delete_url = format!(
            "{api_base}/v1.0/my/applications/{}/submissions/{pending_id}",
            options.app_id
        );
        send_empty(
            client.delete(&delete_url).bearer_auth(token),
            "delete pending submission",
        )?;
    }

    let create_url = format!(
        "{api_base}/v1.0/my/applications/{}/submissions",
        options.app_id
    );
    let mut submission: Value = send_json(
        client.post(&create_url).bearer_auth(token),
        "create submission",
    )?;
    let submission_id = submission
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| {
            PublishError::General("Partner Center create submission response missing id".into())
        })?
        .to_string();

    patch_packages_array(
        &mut submission,
        "applicationPackages",
        package_file_name,
        options.keep_existing_packages,
    );

    if let Some(notes) = options.release_notes.as_deref()
        && let Some(listings) = submission
            .get_mut("listings")
            .and_then(Value::as_object_mut)
    {
        for listing in listings.values_mut() {
            if let Some(base) = listing
                .get_mut("baseListing")
                .and_then(Value::as_object_mut)
            {
                base.insert("releaseNotes".to_string(), Value::String(notes.to_string()));
            }
        }
    }

    if let Some(percentage) = options.rollout_percentage {
        let obj = submission.as_object_mut().ok_or_else(|| {
            PublishError::General("Partner Center submission payload must be a JSON object".into())
        })?;
        let delivery = obj
            .entry("packageDeliveryOptions".to_string())
            .or_insert_with(|| json!({}));
        if let Some(delivery_obj) = delivery.as_object_mut() {
            let rollout = delivery_obj
                .entry("packageRollout".to_string())
                .or_insert_with(|| json!({}));
            if let Some(rollout_obj) = rollout.as_object_mut() {
                rollout_obj.insert("isPackageRollout".to_string(), Value::Bool(true));
                rollout_obj.insert("packageRolloutPercentage".to_string(), json!(percentage));
            }
        }
    }

    let submission_url = format!(
        "{api_base}/v1.0/my/applications/{}/submissions/{submission_id}",
        options.app_id
    );
    let updated: Value = send_json(
        client
            .put(&submission_url)
            .bearer_auth(token)
            .json(&submission),
        "update submission",
    )?;
    let upload_url = updated
        .get("fileUploadUrl")
        .and_then(Value::as_str)
        .or_else(|| submission.get("fileUploadUrl").and_then(Value::as_str))
        .filter(|url| !url.trim().is_empty())
        .ok_or_else(|| {
            PublishError::General(format!(
                "Partner Center submission `{submission_id}` missing fileUploadUrl"
            ))
        })?;

    let zip_file = build_single_entry_zip(artifact, package_file_name)?;
    upload_zip_to_blob(
        client,
        upload_url,
        zip_file.path(),
        single_put_threshold,
        block_size,
        on_progress,
    )?;

    if options.commit {
        let commit_url = format!("{submission_url}/commit");
        send_empty(
            client.post(&commit_url).bearer_auth(token),
            "commit submission",
        )?;
        if options.wait {
            let status_url = format!("{submission_url}/status");
            poll_submission_status(
                client,
                token,
                &status_url,
                &submission_id,
                options.timeout,
                poll_interval,
            )?;
        }
    }

    Ok(submission_id)
}

#[allow(clippy::too_many_arguments)]
fn publish_flight(
    client: &Client,
    api_base: &str,
    token: &str,
    artifact: &str,
    package_file_name: &str,
    options: &MsStorePublishOptions,
    flight_id: &str,
    poll_interval: Duration,
    single_put_threshold: u64,
    block_size: usize,
    on_progress: Option<&PublishProgressCallback>,
) -> Result<String, PublishError> {
    let flight_url = format!(
        "{api_base}/v1.0/my/applications/{}/flights/{flight_id}",
        options.app_id
    );
    let flight: Value = send_json(client.get(&flight_url).bearer_auth(token), "get flight")?;

    if let Some(pending_id) = flight
        .get("pendingFlightSubmission")
        .and_then(|v| v.get("id"))
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
    {
        if !options.replace_pending {
            return Err(PublishError::General(format!(
                "Microsoft Store flight `{flight_id}` already has a pending submission (`{pending_id}`). Pass `--publish-arg replace-pending=true` to replace it."
            )));
        }
        let delete_url = format!("{flight_url}/submissions/{pending_id}");
        send_empty(
            client.delete(&delete_url).bearer_auth(token),
            "delete pending flight submission",
        )?;
    }

    let create_url = format!("{flight_url}/submissions");
    let mut submission: Value = send_json(
        client.post(&create_url).bearer_auth(token),
        "create flight submission",
    )?;
    let submission_id = submission
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| {
            PublishError::General(
                "Partner Center create flight submission response missing id".into(),
            )
        })?
        .to_string();

    patch_packages_array(
        &mut submission,
        "flightPackages",
        package_file_name,
        options.keep_existing_packages,
    );

    let submission_url = format!("{flight_url}/submissions/{submission_id}");
    let updated: Value = send_json(
        client
            .put(&submission_url)
            .bearer_auth(token)
            .json(&submission),
        "update flight submission",
    )?;
    let upload_url = updated
        .get("fileUploadUrl")
        .and_then(Value::as_str)
        .or_else(|| submission.get("fileUploadUrl").and_then(Value::as_str))
        .filter(|url| !url.trim().is_empty())
        .ok_or_else(|| {
            PublishError::General(format!(
                "Partner Center flight submission `{submission_id}` missing fileUploadUrl"
            ))
        })?;

    let zip_file = build_single_entry_zip(artifact, package_file_name)?;
    upload_zip_to_blob(
        client,
        upload_url,
        zip_file.path(),
        single_put_threshold,
        block_size,
        on_progress,
    )?;

    if options.commit {
        let commit_url = format!("{submission_url}/commit");
        send_empty(
            client.post(&commit_url).bearer_auth(token),
            "commit flight submission",
        )?;
        if options.wait {
            let status_url = format!("{submission_url}/status");
            poll_submission_status(
                client,
                token,
                &status_url,
                &submission_id,
                options.timeout,
                poll_interval,
            )?;
        }
    }

    Ok(submission_id)
}

fn patch_packages_array(
    submission: &mut Value,
    field: &str,
    package_file_name: &str,
    keep_existing: bool,
) {
    let Some(obj) = submission.as_object_mut() else {
        return;
    };
    let packages = obj
        .entry(field.to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    let Some(arr) = packages.as_array_mut() else {
        return;
    };
    if !keep_existing {
        for pkg in arr.iter_mut() {
            if let Some(pkg_obj) = pkg.as_object_mut() {
                pkg_obj.insert(
                    "fileStatus".to_string(),
                    Value::String("PendingDelete".to_string()),
                );
            }
        }
    }
    arr.push(json!({
        "fileName": package_file_name,
        "fileStatus": "PendingUpload",
        "minimumDirectXVersion": "None",
        "minimumSystemRam": "None",
    }));
}

fn fetch_access_token(
    client: &Client,
    options: &MsStorePublishOptions,
) -> Result<String, PublishError> {
    let token_url = options.token_endpoint.clone().unwrap_or_else(|| {
        format!(
            "https://login.microsoftonline.com/{}/oauth2/token",
            options.tenant_id
        )
    });
    let response = client
        .post(&token_url)
        .form(&[
            ("grant_type", "client_credentials"),
            ("client_id", options.client_id.as_str()),
            ("client_secret", options.client_secret.as_str()),
            ("resource", DEFAULT_RESOURCE),
        ])
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Microsoft Store token request failed: status={status} {body}"
        )));
    }
    let body: TokenResponse = response.json().map_err(to_publish_error)?;
    if body.access_token.trim().is_empty() {
        return Err(PublishError::General(
            "Microsoft Entra ID returned an empty access_token".into(),
        ));
    }
    Ok(body.access_token)
}

fn build_single_entry_zip(
    artifact: &str,
    archive_name: &str,
) -> Result<NamedTempFile, PublishError> {
    let temp = NamedTempFile::new().map_err(to_publish_error)?;
    let file = temp.reopen().map_err(to_publish_error)?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    writer
        .start_file(archive_name, options)
        .map_err(to_publish_error)?;
    let mut src = File::open(artifact).map_err(to_publish_error)?;
    io::copy(&mut src, &mut writer).map_err(to_publish_error)?;
    writer.finish().map_err(to_publish_error)?;
    Ok(temp)
}

fn upload_zip_to_blob(
    client: &Client,
    sas_url: &str,
    zip_path: &Path,
    single_put_threshold: u64,
    block_size: usize,
    on_progress: Option<&PublishProgressCallback>,
) -> Result<(), PublishError> {
    let total_size = std::fs::metadata(zip_path).map_err(to_publish_error)?.len();
    if total_size <= single_put_threshold {
        let zip_str = zip_path.to_str().ok_or_else(|| {
            PublishError::General("Temporary zip path is not valid UTF-8".to_string())
        })?;
        let body = file_body(zip_str, on_progress)?;
        let response = client
            .put(sas_url)
            .header("x-ms-blob-type", "BlockBlob")
            .header("content-type", "application/zip")
            .body(body)
            .send()
            .map_err(to_publish_error)?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            return Err(PublishError::HttpError(format!(
                "Azure Blob Storage upload failed: status={status} {text}"
            )));
        }
        return Ok(());
    }

    if let Some(cb) = on_progress {
        cb(0, total_size);
    }
    let effective_block_size = block_size.max(1);
    let mut file = File::open(zip_path).map_err(to_publish_error)?;
    let mut block_ids = Vec::new();
    let mut sent = 0u64;
    let mut index = 0usize;

    loop {
        let mut buffer = vec![0u8; effective_block_size];
        let mut filled = 0usize;
        while filled < effective_block_size {
            let n = file.read(&mut buffer[filled..]).map_err(to_publish_error)?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }
        buffer.truncate(filled);

        let block_id = BASE64_STANDARD.encode(format!("block-{index:06}"));
        let block_url = append_sas_query(
            sas_url,
            &[("comp", "block".to_string()), ("blockid", block_id.clone())],
        );
        let response = client
            .put(&block_url)
            .header("content-type", "application/octet-stream")
            .body(buffer)
            .send()
            .map_err(to_publish_error)?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            return Err(PublishError::HttpError(format!(
                "Azure Blob Storage Put Block #{index} failed: status={status} {text}"
            )));
        }

        block_ids.push(block_id);
        index += 1;
        sent += filled as u64;
        if let Some(cb) = on_progress {
            cb(sent, total_size);
        }
    }

    let block_list_url = append_sas_query(sas_url, &[("comp", "blocklist".to_string())]);
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><BlockList>");
    for id in &block_ids {
        xml.push_str("<Latest>");
        xml.push_str(id);
        xml.push_str("</Latest>");
    }
    xml.push_str("</BlockList>");

    let response = client
        .put(&block_list_url)
        .header("content-type", "application/xml")
        .header("x-ms-blob-content-type", "application/zip")
        .body(xml)
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Azure Blob Storage Put Block List failed: status={status} {text}"
        )));
    }

    Ok(())
}

fn poll_submission_status(
    client: &Client,
    token: &str,
    status_url: &str,
    submission_id: &str,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<(), PublishError> {
    let started = Instant::now();
    loop {
        let payload: Value = send_json(
            client.get(status_url).bearer_auth(token),
            "get submission status",
        )?;
        let status = payload
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match status {
            "Published" => return Ok(()),
            "CommitFailed"
            | "PreProcessingFailed"
            | "CertificationFailed"
            | "ReleaseFailed"
            | "Canceled"
            | "Cancelled"
            | "Deleted" => {
                return Err(PublishError::ApiError {
                    status: status.to_string(),
                    message: format_status_errors(&payload),
                });
            }
            _ => {}
        }
        if started.elapsed() >= timeout {
            return Err(PublishError::General(format!(
                "Timed out waiting for Microsoft Store submission `{submission_id}` (last status: {status})"
            )));
        }
        thread::sleep(poll_interval);
    }
}

fn format_status_errors(payload: &Value) -> String {
    let Some(errors) = payload
        .get("statusDetails")
        .and_then(|v| v.get("errors"))
        .and_then(Value::as_array)
    else {
        return String::new();
    };
    errors
        .iter()
        .filter_map(|item| {
            let code = item.get("code").and_then(Value::as_str).unwrap_or_default();
            let details = item
                .get("details")
                .and_then(Value::as_str)
                .unwrap_or_default();
            match (code.is_empty(), details.is_empty()) {
                (false, false) => Some(format!("{code}: {details}")),
                (true, false) => Some(details.to_string()),
                (false, true) => Some(code.to_string()),
                (true, true) => None,
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn send_json(
    request: reqwest::blocking::RequestBuilder,
    action: &str,
) -> Result<Value, PublishError> {
    let response = request.send().map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Microsoft Store {action} failed: status={status} {body}"
        )));
    }
    response.json().map_err(to_publish_error)
}

fn send_empty(
    request: reqwest::blocking::RequestBuilder,
    action: &str,
) -> Result<(), PublishError> {
    let response = request.send().map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Microsoft Store {action} failed: status={status} {body}"
        )));
    }
    Ok(())
}

fn append_sas_query(sas_url: &str, params: &[(&str, String)]) -> String {
    let mut out = sas_url.to_string();
    let mut has_query = sas_url.contains('?');
    for (key, value) in params {
        out.push(if has_query { '&' } else { '?' });
        has_query = true;
        out.push_str(key);
        out.push('=');
        out.push_str(&utf8_percent_encode(value, NON_ALPHANUMERIC).to_string());
    }
    out
}

fn ensure_supported_package(path: &str) -> Result<(), PublishError> {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !SUPPORTED_EXTENSIONS.contains(&ext.as_str()) {
        return Err(PublishError::General(format!(
            "Microsoft Store publisher supports {} packages, got `{path}`.",
            SUPPORTED_EXTENSIONS
                .iter()
                .map(|e| format!(".{e}"))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    Ok(())
}

impl MsStorePublishOptions {
    fn from_config(config: &PublishConfig) -> Result<Self, PublishError> {
        let creds_from_file = argument_or_env(
            config,
            &["credentials-file", "msstore-credentials-file"],
            &[ENV_CREDENTIALS],
        )
        .map(|raw| load_credentials_json(&raw))
        .transpose()?;

        let tenant_id = argument_or_env(
            config,
            &["tenant-id", "msstore-tenant-id"],
            &[ENV_TENANT_ID],
        )
        .or_else(|| creds_from_file.as_ref().map(|c| c.tenant_id.clone()))
        .ok_or_else(|| missing_env(ENV_TENANT_ID))?;
        let client_id = argument_or_env(
            config,
            &["client-id", "msstore-client-id"],
            &[ENV_CLIENT_ID],
        )
        .or_else(|| creds_from_file.as_ref().map(|c| c.client_id.clone()))
        .ok_or_else(|| missing_env(ENV_CLIENT_ID))?;
        let client_secret = argument_or_env(
            config,
            &["client-secret", "msstore-client-secret"],
            &[ENV_CLIENT_SECRET],
        )
        .or_else(|| creds_from_file.as_ref().map(|c| c.client_secret.clone()))
        .ok_or_else(|| missing_env(ENV_CLIENT_SECRET))?;
        let token_endpoint = creds_from_file.and_then(|c| c.token_endpoint);

        let app_id = argument(config, &["app-id", "msstore-app-id"])
            .ok_or_else(|| PublishError::MissingArgument("Microsoft Store app-id".to_string()))?;
        let flight_id = argument(config, &["flight-id", "msstore-flight-id"]);
        let commit = parse_bool_arg(config, &["commit", "msstore-commit"], true)?;
        let wait = parse_bool_arg(config, &["wait", "msstore-wait"], false)?;
        let timeout = match argument(config, &["timeout", "msstore-timeout"]) {
            Some(raw) => parse_duration(&raw)?,
            None => Duration::from_secs(30 * 60),
        };
        let replace_pending = parse_bool_arg(
            config,
            &["replace-pending", "msstore-replace-pending"],
            false,
        )?;
        let keep_existing_packages = parse_bool_arg(
            config,
            &["keep-existing-packages", "msstore-keep-existing-packages"],
            false,
        )?;
        let rollout_percentage = match argument(
            config,
            &["rollout-percentage", "msstore-rollout-percentage"],
        ) {
            Some(raw) => {
                let value: f64 = raw.trim().parse().map_err(|_| {
                        PublishError::General(format!(
                            "Invalid `rollout-percentage` value `{raw}`: expected a number between 0 and 100"
                        ))
                    })?;
                if !value.is_finite() || !(0.0..=100.0).contains(&value) {
                    return Err(PublishError::General(format!(
                        "`rollout-percentage` must be between 0 and 100, got {value}"
                    )));
                }
                Some(value)
            }
            None => None,
        };
        let release_notes = argument(config, &["release-notes", "msstore-release-notes"]);

        Ok(Self {
            tenant_id,
            client_id,
            client_secret,
            token_endpoint,
            app_id,
            flight_id,
            commit,
            wait,
            timeout,
            replace_pending,
            keep_existing_packages,
            rollout_percentage,
            release_notes,
        })
    }
}

fn load_credentials_json(raw: &str) -> Result<CredentialsJson, PublishError> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        serde_json::from_str(trimmed).map_err(to_publish_error)
    } else {
        let content = std::fs::read_to_string(trimmed).map_err(to_publish_error)?;
        serde_json::from_str(&content).map_err(to_publish_error)
    }
}

fn parse_bool_arg(
    config: &PublishConfig,
    keys: &[&str],
    default: bool,
) -> Result<bool, PublishError> {
    let Some(raw) = argument(config, keys) else {
        return Ok(default);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        other => Err(PublishError::General(format!(
            "Invalid boolean value `{other}` for `{}`; expected true or false",
            keys[0]
        ))),
    }
}

fn parse_duration(raw: &str) -> Result<Duration, PublishError> {
    let trimmed = raw.trim();
    if let Some(h) = trimmed.strip_suffix('h') {
        let v: u64 = h
            .trim()
            .parse()
            .map_err(|_| PublishError::General(format!("Invalid timeout `{raw}`")))?;
        return Ok(Duration::from_secs(v.saturating_mul(3600)));
    }
    if let Some(m) = trimmed.strip_suffix('m') {
        let v: u64 = m
            .trim()
            .parse()
            .map_err(|_| PublishError::General(format!("Invalid timeout `{raw}`")))?;
        return Ok(Duration::from_secs(v.saturating_mul(60)));
    }
    if let Some(s) = trimmed.strip_suffix('s') {
        let v: u64 = s
            .trim()
            .parse()
            .map_err(|_| PublishError::General(format!("Invalid timeout `{raw}`")))?;
        return Ok(Duration::from_secs(v));
    }
    let v: u64 = trimmed
        .parse()
        .map_err(|_| PublishError::General(format!("Invalid timeout `{raw}`")))?;
    Ok(Duration::from_secs(v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn validates_package_extensions() {
        assert!(ensure_supported_package("dist/app.msix").is_ok());
        assert!(ensure_supported_package("dist/app.msixbundle").is_ok());
        assert!(ensure_supported_package("dist/app.msixupload").is_ok());
        assert!(ensure_supported_package("dist/app.appx").is_ok());
        assert!(ensure_supported_package("dist/app.zip").is_ok());
        assert!(ensure_supported_package("dist/setup.exe").is_err());
        assert!(ensure_supported_package("dist/app.dmg").is_err());
    }

    #[test]
    fn resolves_options_from_env_and_args() {
        let config = PublishConfig {
            artifact_path: Some("dist/app.msix".to_string()),
            publish_arguments: Some(HashMap::from([
                ("app-id".to_string(), "9NBLGGH4R315".to_string()),
                ("commit".to_string(), "false".to_string()),
                ("replace-pending".to_string(), "true".to_string()),
                ("rollout-percentage".to_string(), "25".to_string()),
                ("release-notes".to_string(), "v1.2 fixes".to_string()),
            ])),
            environment: HashMap::from([
                (ENV_TENANT_ID.to_string(), "tenant-1".to_string()),
                (ENV_CLIENT_ID.to_string(), "client-1".to_string()),
                (ENV_CLIENT_SECRET.to_string(), "secret-1".to_string()),
            ]),
            ..Default::default()
        };

        let opts = MsStorePublishOptions::from_config(&config).unwrap();
        assert_eq!(opts.app_id, "9NBLGGH4R315");
        assert_eq!(opts.tenant_id, "tenant-1");
        assert!(!opts.commit);
        assert!(opts.replace_pending);
        assert_eq!(opts.rollout_percentage, Some(25.0));
        assert_eq!(opts.release_notes.as_deref(), Some("v1.2 fixes"));
    }

    #[test]
    fn rejects_invalid_rollout_percentage() {
        let config = PublishConfig {
            publish_arguments: Some(HashMap::from([
                ("app-id".to_string(), "9NBLGGH4R315".to_string()),
                ("rollout-percentage".to_string(), "150".to_string()),
            ])),
            environment: HashMap::from([
                (ENV_TENANT_ID.to_string(), "t".to_string()),
                (ENV_CLIENT_ID.to_string(), "c".to_string()),
                (ENV_CLIENT_SECRET.to_string(), "s".to_string()),
            ]),
            ..Default::default()
        };
        assert!(MsStorePublishOptions::from_config(&config).is_err());
    }

    #[test]
    fn publishes_end_to_end_against_mock_partner_center() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let log_server = Arc::clone(&log);
        let base_server = base.clone();

        let server = thread::spawn(move || {
            let mut status_polls = 0usize;
            for stream in listener.incoming().take(9) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or_default().to_string();
                let path = parts.next().unwrap_or_default().to_string();

                let mut content_length = 0usize;
                let mut blob_type = String::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = trimmed.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            content_length = v.trim().parse().unwrap_or(0);
                        } else if k.eq_ignore_ascii_case("x-ms-blob-type") {
                            blob_type = v.trim().to_string();
                        }
                    }
                }
                let mut body = vec![0u8; content_length];
                if content_length > 0 {
                    reader.read_exact(&mut body).unwrap();
                }

                log_server.lock().unwrap().push(format!("{method} {path}"));

                let (status_line, resp_body) = match (method.as_str(), path.as_str()) {
                    ("POST", "/oauth2/token") => (
                        "HTTP/1.1 200 OK",
                        r#"{"access_token":"mock-token","expires_in":3600}"#.to_string(),
                    ),
                    ("GET", "/v1.0/my/applications/9NBLGGH4R315") => (
                        "HTTP/1.1 200 OK",
                        r#"{"id":"9NBLGGH4R315","pendingApplicationSubmission":{"id":"old-sub"}}"#
                            .to_string(),
                    ),
                    ("DELETE", "/v1.0/my/applications/9NBLGGH4R315/submissions/old-sub") => {
                        ("HTTP/1.1 200 OK", String::new())
                    }
                    ("POST", "/v1.0/my/applications/9NBLGGH4R315/submissions") => (
                        "HTTP/1.1 201 Created",
                        format!(
                            r#"{{"id":"new-sub","status":"PendingCommit","fileUploadUrl":"{base_server}/blob/upload?sig=ok","applicationPackages":[{{"fileName":"prev.msix","fileStatus":"Uploaded"}}],"listings":{{"en-us":{{"baseListing":{{"title":"App","releaseNotes":"old"}}}}}},"pricing":{{"priceId":"Free"}}}}"#
                        ),
                    ),
                    ("PUT", "/v1.0/my/applications/9NBLGGH4R315/submissions/new-sub") => {
                        let parsed: Value = serde_json::from_slice(&body).unwrap();
                        // Verify unknown field preserved and packages updated
                        assert_eq!(parsed["pricing"]["priceId"], "Free");
                        assert_eq!(
                            parsed["applicationPackages"][0]["fileStatus"],
                            "PendingDelete"
                        );
                        assert_eq!(parsed["applicationPackages"][1]["fileName"], "demo.msix");
                        assert_eq!(
                            parsed["applicationPackages"][1]["fileStatus"],
                            "PendingUpload"
                        );
                        assert_eq!(
                            parsed["listings"]["en-us"]["baseListing"]["releaseNotes"],
                            "Release 2.0"
                        );
                        (
                            "HTTP/1.1 200 OK",
                            format!(
                                r#"{{"id":"new-sub","status":"PendingCommit","fileUploadUrl":"{base_server}/blob/upload?sig=ok"}}"#
                            ),
                        )
                    }
                    ("PUT", "/blob/upload?sig=ok") => {
                        assert_eq!(blob_type, "BlockBlob");
                        assert!(!body.is_empty());
                        ("HTTP/1.1 201 Created", String::new())
                    }
                    ("POST", "/v1.0/my/applications/9NBLGGH4R315/submissions/new-sub/commit") => {
                        ("HTTP/1.1 202 Accepted", String::new())
                    }
                    ("GET", "/v1.0/my/applications/9NBLGGH4R315/submissions/new-sub/status") => {
                        status_polls += 1;
                        let st = if status_polls == 1 {
                            "PreProcessing"
                        } else {
                            "Published"
                        };
                        (
                            "HTTP/1.1 200 OK",
                            format!(r#"{{"id":"new-sub","status":"{st}"}}"#),
                        )
                    }
                    other => panic!("unexpected mock request: {other:?}"),
                };

                let response = format!(
                    "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("demo.msix");
        std::fs::write(&pkg, b"fake-msix-contents").unwrap();

        let options = MsStorePublishOptions {
            tenant_id: "tenant".to_string(),
            client_id: "client".to_string(),
            client_secret: "secret".to_string(),
            token_endpoint: Some(format!("{base}/oauth2/token")),
            app_id: "9NBLGGH4R315".to_string(),
            flight_id: None,
            commit: true,
            wait: true,
            timeout: Duration::from_secs(10),
            replace_pending: true,
            keep_existing_packages: false,
            rollout_percentage: Some(20.0),
            release_notes: Some("Release 2.0".to_string()),
        };

        let progress_calls = Arc::new(Mutex::new(Vec::<(u64, u64)>::new()));
        let progress_capture = Arc::clone(&progress_calls);
        let cb: PublishProgressCallback = Arc::new(move |sent, total| {
            progress_capture.lock().unwrap().push((sent, total));
        });

        let client = http_client().unwrap();
        let result = publish_with_base(
            &client,
            &base,
            Duration::from_millis(10),
            SINGLE_PUT_THRESHOLD,
            BLOCK_SIZE,
            pkg.to_str().unwrap(),
            &options,
            Some(&cb),
        )
        .unwrap();

        server.join().unwrap();
        assert!(result.success);
        assert_eq!(
            result.message,
            "https://partner.microsoft.com/dashboard/products/9NBLGGH4R315/submissions/new-sub"
        );
        assert!(!progress_calls.lock().unwrap().is_empty());
        assert_eq!(log.lock().unwrap().len(), 9);
    }
}
