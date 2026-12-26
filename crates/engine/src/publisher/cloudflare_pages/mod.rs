//! Cloudflare Pages publisher: deploys a static web directory or `.zip`
//! bundle directly to Cloudflare Pages via the Direct Upload REST API.

use crate::publisher::common::{
    argument, argument_or_env, artifact_path, http_client, to_publish_error,
};
use crate::publisher::github::{encode_uri_component, flag};
use crate::publisher::web_assets::{WebAsset, collect_web_assets};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use reqwest::blocking::multipart::Form;
use reqwest::blocking::{Client, RequestBuilder};
use reqwest::header::{AUTHORIZATION, USER_AGENT};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub struct CloudflarePagesPublisher;

const PUBLISHER_NAME: &str = "cloudflare-pages";
const DEFAULT_API_BASE: &str = "https://api.cloudflare.com/client/v4";

const ENV_CLOUDFLARE_API_TOKEN: &str = "CLOUDFLARE_API_TOKEN";
const ENV_CLOUDFLARE_ACCOUNT_ID: &str = "CLOUDFLARE_ACCOUNT_ID";
const ENV_CLOUDFLARE_PAGES_PROJECT_NAME: &str = "CLOUDFLARE_PAGES_PROJECT_NAME";
const ENV_CLOUDFLARE_PAGES_BRANCH: &str = "CLOUDFLARE_PAGES_BRANCH";
const ENV_CLOUDFLARE_API_BASE: &str = "CLOUDFLARE_API_BASE";

/// Maximum files per `/pages/assets/upload` batch.
const UPLOAD_BATCH_MAX_FILES: usize = 100;
/// Maximum raw payload bytes per `/pages/assets/upload` batch (~15 MiB raw -> ~20 MiB base64).
const UPLOAD_BATCH_MAX_BYTES: usize = 15 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
struct CloudflarePagesConfig {
    api_token: String,
    account_id: String,
    project_name: String,
    branch: Option<String>,
    commit_hash: Option<String>,
    commit_message: Option<String>,
    commit_dirty: Option<bool>,
    api_base: String,
}

impl CloudflarePagesConfig {
    fn parse(config: &PublishConfig) -> Result<Self, PublishError> {
        let api_token = argument_or_env(
            config,
            &["api-token", "cloudflare-api-token"],
            &[ENV_CLOUDFLARE_API_TOKEN],
        )
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            PublishError::General(format!(
                "Missing `{ENV_CLOUDFLARE_API_TOKEN}` environment variable."
            ))
        })?;

        let account_id = argument_or_env(
            config,
            &["account-id", "cloudflare-account-id"],
            &[ENV_CLOUDFLARE_ACCOUNT_ID],
        )
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            PublishError::General(format!(
                "Cloudflare account ID is required. Provide `account-id` or `{ENV_CLOUDFLARE_ACCOUNT_ID}`."
            ))
        })?;

        let project_name = argument_or_env(
            config,
            &["project-name", "project", "cloudflare-pages-project-name"],
            &[ENV_CLOUDFLARE_PAGES_PROJECT_NAME],
        )
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            PublishError::General(format!(
                "Cloudflare Pages project name is required. Provide `project-name` or `{ENV_CLOUDFLARE_PAGES_PROJECT_NAME}`."
            ))
        })?;

        let branch = argument_or_env(
            config,
            &["branch", "cloudflare-pages-branch"],
            &[ENV_CLOUDFLARE_PAGES_BRANCH],
        )
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

        let commit_hash = argument(config, &["commit-hash"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let commit_message = argument(config, &["commit-message"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let commit_dirty =
            argument(config, &["commit-dirty"]).map(|_| flag(config, &["commit-dirty"]));

        let api_base = argument_or_env(config, &["api-base"], &[ENV_CLOUDFLARE_API_BASE])
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_API_BASE.to_string());

        Ok(Self {
            api_token,
            account_id,
            project_name,
            branch,
            commit_hash,
            commit_message,
            commit_dirty,
            api_base,
        })
    }
}

#[derive(Debug, Deserialize)]
struct ApiEnvelope<T> {
    success: bool,
    result: Option<T>,
    #[serde(default)]
    errors: Vec<Value>,
}

#[derive(Debug, Deserialize)]
struct UploadTokenResult {
    jwt: String,
}

#[derive(Debug, Deserialize)]
struct DeploymentResult {
    url: Option<String>,
    id: Option<String>,
}

fn cf_request(builder: RequestBuilder, bearer: &str) -> RequestBuilder {
    builder
        .header(AUTHORIZATION, format!("Bearer {bearer}"))
        .header(USER_AGENT, "fastforge")
}

/// Deterministic 32-hex-char asset hash keyed by base64 payload + extension,
/// matching Cloudflare Pages Direct Upload key expectations.
fn asset_hash(asset: &WebAsset) -> String {
    let ext = asset
        .web_path
        .rsplit('.')
        .next()
        .filter(|e| !e.contains('/'))
        .unwrap_or("");
    let encoded = BASE64_STANDARD.encode(&asset.bytes);
    let mut hasher = Sha256::new();
    hasher.update(encoded.as_bytes());
    hasher.update(ext.as_bytes());
    let full = hex::encode(hasher.finalize());
    full[..32].to_string()
}

impl AppPublisher for CloudflarePagesPublisher {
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
        let artifact = Path::new(artifact_path(config)?);
        let cf = CloudflarePagesConfig::parse(config)?;
        let assets = collect_web_assets(artifact)?;

        let mut manifest = Map::new();
        let mut by_hash: HashMap<String, &WebAsset> = HashMap::new();
        let mut all_hashes: Vec<String> = Vec::new();
        let mut seen_hashes: HashSet<String> = HashSet::new();

        for asset in &assets {
            let hash = asset_hash(asset);
            manifest.insert(asset.web_path.clone(), Value::String(hash.clone()));
            if seen_hashes.insert(hash.clone()) {
                by_hash.insert(hash.clone(), asset);
                all_hashes.push(hash);
            }
        }

        let client = http_client()?;

        // 1. Obtain Direct Upload JWT.
        let jwt = fetch_upload_jwt(&client, &cf)?;

        // 2. Check which hashes need uploading.
        let missing = check_missing_hashes(&client, &cf.api_base, &jwt, &all_hashes)?;

        // 3. Upload missing assets in bounded batches.
        let total_bytes: u64 = missing
            .iter()
            .filter_map(|h| by_hash.get(h))
            .map(|a| a.bytes.len() as u64)
            .sum();
        let mut sent_bytes: u64 = 0;
        if let Some(cb) = on_progress {
            cb(0, total_bytes);
        }

        if !missing.is_empty() {
            let mut batch: Vec<(&str, &WebAsset)> = Vec::new();
            let mut batch_bytes = 0usize;

            for hash in &missing {
                let Some(&asset) = by_hash.get(hash) else {
                    continue;
                };
                if !batch.is_empty()
                    && (batch.len() >= UPLOAD_BATCH_MAX_FILES
                        || batch_bytes + asset.bytes.len() > UPLOAD_BATCH_MAX_BYTES)
                {
                    upload_asset_batch(&client, &cf.api_base, &jwt, &batch)?;
                    sent_bytes += batch_bytes as u64;
                    if let Some(cb) = on_progress {
                        cb(sent_bytes, total_bytes);
                    }
                    batch.clear();
                    batch_bytes = 0;
                }
                batch_bytes += asset.bytes.len();
                batch.push((hash.as_str(), asset));
            }
            if !batch.is_empty() {
                upload_asset_batch(&client, &cf.api_base, &jwt, &batch)?;
                sent_bytes += batch_bytes as u64;
                if let Some(cb) = on_progress {
                    cb(sent_bytes, total_bytes);
                }
            }
        }

        // 4. Upsert all asset hashes.
        upsert_hashes(&client, &cf.api_base, &jwt, &all_hashes)?;

        // 5. Create deployment with manifest.
        let manifest_json = Value::Object(manifest).to_string();
        let deploy_url = create_deployment(&client, &cf, &manifest_json)?;

        Ok(PublishResult {
            success: true,
            message: deploy_url,
        })
    }
}

fn fetch_upload_jwt(client: &Client, cf: &CloudflarePagesConfig) -> Result<String, PublishError> {
    let url = format!(
        "{}/accounts/{}/pages/projects/{}/upload-token",
        cf.api_base,
        encode_uri_component(&cf.account_id),
        encode_uri_component(&cf.project_name)
    );
    let resp = cf_request(client.get(&url), &cf.api_token)
        .send()
        .map_err(to_publish_error)?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(PublishError::HttpError(format!(
            "Cloudflare Pages upload-token request failed ({status}): {text}"
        )));
    }
    let env: ApiEnvelope<UploadTokenResult> =
        serde_json::from_str(&text).map_err(to_publish_error)?;
    if !env.success {
        return Err(PublishError::ApiError {
            status: status.to_string(),
            message: format!("Cloudflare Pages upload-token failed: {:?}", env.errors),
        });
    }
    env.result
        .map(|r| r.jwt)
        .filter(|j| !j.is_empty())
        .ok_or_else(|| PublishError::General("Cloudflare Pages returned empty upload JWT.".into()))
}

fn check_missing_hashes(
    client: &Client,
    api_base: &str,
    jwt: &str,
    hashes: &[String],
) -> Result<Vec<String>, PublishError> {
    let url = format!("{api_base}/pages/assets/check-missing");
    let resp = cf_request(client.post(&url), jwt)
        .json(&json!({ "hashes": hashes }))
        .send()
        .map_err(to_publish_error)?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(PublishError::HttpError(format!(
            "Cloudflare Pages check-missing failed ({status}): {text}"
        )));
    }
    let env: ApiEnvelope<Vec<String>> = serde_json::from_str(&text).map_err(to_publish_error)?;
    if !env.success {
        return Err(PublishError::ApiError {
            status: status.to_string(),
            message: format!("Cloudflare Pages check-missing error: {:?}", env.errors),
        });
    }
    Ok(env.result.unwrap_or_default())
}

fn upload_asset_batch(
    client: &Client,
    api_base: &str,
    jwt: &str,
    batch: &[(&str, &WebAsset)],
) -> Result<(), PublishError> {
    let url = format!("{api_base}/pages/assets/upload");
    let payload: Vec<Value> = batch
        .iter()
        .map(|(hash, asset)| {
            json!({
                "key": hash,
                "value": BASE64_STANDARD.encode(&asset.bytes),
                "metadata": {
                    "contentType": asset.content_type,
                },
                "base64": true,
            })
        })
        .collect();

    let resp = cf_request(client.post(&url), jwt)
        .json(&payload)
        .send()
        .map_err(to_publish_error)?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(PublishError::HttpError(format!(
            "Cloudflare Pages asset upload failed ({status}): {text}"
        )));
    }
    let env: ApiEnvelope<Value> = serde_json::from_str(&text).map_err(to_publish_error)?;
    if !env.success {
        return Err(PublishError::ApiError {
            status: status.to_string(),
            message: format!("Cloudflare Pages asset upload error: {:?}", env.errors),
        });
    }
    Ok(())
}

fn upsert_hashes(
    client: &Client,
    api_base: &str,
    jwt: &str,
    hashes: &[String],
) -> Result<(), PublishError> {
    let url = format!("{api_base}/pages/assets/upsert-hashes");
    let resp = cf_request(client.post(&url), jwt)
        .json(&json!({ "hashes": hashes }))
        .send()
        .map_err(to_publish_error)?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(PublishError::HttpError(format!(
            "Cloudflare Pages upsert-hashes failed ({status}): {text}"
        )));
    }
    let env: ApiEnvelope<Value> = serde_json::from_str(&text).map_err(to_publish_error)?;
    if !env.success {
        return Err(PublishError::ApiError {
            status: status.to_string(),
            message: format!("Cloudflare Pages upsert-hashes error: {:?}", env.errors),
        });
    }
    Ok(())
}

fn create_deployment(
    client: &Client,
    cf: &CloudflarePagesConfig,
    manifest_json: &str,
) -> Result<String, PublishError> {
    let url = format!(
        "{}/accounts/{}/pages/projects/{}/deployments",
        cf.api_base,
        encode_uri_component(&cf.account_id),
        encode_uri_component(&cf.project_name)
    );
    let mut form = Form::new().text("manifest", manifest_json.to_string());
    if let Some(ref branch) = cf.branch {
        form = form.text("branch", branch.clone());
    }
    if let Some(ref hash) = cf.commit_hash {
        form = form.text("commit_hash", hash.clone());
    }
    if let Some(ref msg) = cf.commit_message {
        form = form.text("commit_message", msg.clone());
    }
    if let Some(dirty) = cf.commit_dirty {
        form = form.text("commit_dirty", if dirty { "true" } else { "false" });
    }

    let resp = cf_request(client.post(&url), &cf.api_token)
        .multipart(form)
        .send()
        .map_err(to_publish_error)?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(PublishError::HttpError(format!(
            "Cloudflare Pages deployment failed ({status}): {text}"
        )));
    }
    let env: ApiEnvelope<DeploymentResult> =
        serde_json::from_str(&text).map_err(to_publish_error)?;
    if !env.success {
        return Err(PublishError::ApiError {
            status: status.to_string(),
            message: format!("Cloudflare Pages deployment error: {:?}", env.errors),
        });
    }
    let result = env.result.ok_or_else(|| {
        PublishError::General("Cloudflare Pages returned empty deployment.".into())
    })?;
    Ok(result
        .url
        .filter(|u| !u.is_empty())
        .or(result.id)
        .unwrap_or_else(|| format!("https://{}.pages.dev", cf.project_name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use tempfile::tempdir;

    #[derive(Debug, Clone)]
    struct Req {
        method: String,
        target: String,
        authorization: Option<String>,
        body: String,
    }

    fn spawn_mock_cf(
        responses: Vec<(u16, String)>,
    ) -> (String, Arc<Mutex<Vec<Req>>>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let rec = Arc::clone(&recorded);

        let handle = thread::spawn(move || {
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let mut parts = line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let target = parts.next().unwrap_or("").to_string();

                let mut len = 0usize;
                let mut authorization = None;
                loop {
                    let mut h = String::new();
                    reader.read_line(&mut h).unwrap();
                    if h == "\r\n" || h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            len = v.trim().parse().unwrap_or(0);
                        } else if k.eq_ignore_ascii_case("authorization") {
                            authorization = Some(v.trim().to_string());
                        }
                    }
                }
                let mut req_body = vec![0u8; len];
                if len > 0 {
                    reader.read_exact(&mut req_body).unwrap();
                }
                rec.lock().unwrap().push(Req {
                    method,
                    target,
                    authorization,
                    body: String::from_utf8_lossy(&req_body).into_owned(),
                });
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });
        (format!("http://{addr}"), recorded, handle)
    }

    #[test]
    fn deploys_directory_via_cloudflare_pages_direct_upload_api() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), b"<html>hello</html>").unwrap();
        let assets = collect_web_assets(dir.path()).unwrap();
        let expected_hash = asset_hash(&assets[0]);

        let (api_base, recorded, handle) = spawn_mock_cf(vec![
            (
                200,
                r#"{"success":true,"result":{"jwt":"upload-jwt-123"}}"#.to_string(),
            ),
            (
                200,
                json!({ "success": true, "result": [expected_hash] }).to_string(),
            ),
            (200, r#"{"success":true,"result":null}"#.to_string()),
            (200, r#"{"success":true,"result":true}"#.to_string()),
            (
                200,
                r#"{"success":true,"result":{"id":"dep-1","url":"https://abc123.my-site.pages.dev"}}"#
                    .to_string(),
            ),
        ]);

        let cfg = PublishConfig {
            artifact_path: Some(dir.path().display().to_string()),
            publish_arguments: Some(
                [
                    ("api-base".to_string(), api_base),
                    ("branch".to_string(), "main".to_string()),
                ]
                .into(),
            ),
            environment: [
                ("CLOUDFLARE_API_TOKEN".to_string(), "cf-secret".to_string()),
                ("CLOUDFLARE_ACCOUNT_ID".to_string(), "acc-42".to_string()),
                (
                    "CLOUDFLARE_PAGES_PROJECT_NAME".to_string(),
                    "my-site".to_string(),
                ),
            ]
            .into(),
            ..Default::default()
        };

        let result = CloudflarePagesPublisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();

        assert!(result.success);
        assert_eq!(result.message, "https://abc123.my-site.pages.dev");

        let reqs = recorded.lock().unwrap();
        assert_eq!(reqs.len(), 5);
        assert_eq!(reqs[0].method, "GET");
        assert_eq!(
            reqs[0].target,
            "/accounts/acc-42/pages/projects/my-site/upload-token"
        );
        assert_eq!(reqs[0].authorization.as_deref(), Some("Bearer cf-secret"));

        assert_eq!(reqs[1].method, "POST");
        assert_eq!(reqs[1].target, "/pages/assets/check-missing");
        assert_eq!(
            reqs[1].authorization.as_deref(),
            Some("Bearer upload-jwt-123")
        );

        assert_eq!(reqs[2].method, "POST");
        assert_eq!(reqs[2].target, "/pages/assets/upload");
        let uploaded: Vec<Value> = serde_json::from_str(&reqs[2].body).unwrap();
        assert_eq!(uploaded.len(), 1);
        assert_eq!(uploaded[0]["key"], expected_hash);
        assert_eq!(uploaded[0]["base64"], true);
        assert_eq!(
            uploaded[0]["metadata"]["contentType"],
            "text/html; charset=utf-8"
        );

        assert_eq!(reqs[3].method, "POST");
        assert_eq!(reqs[3].target, "/pages/assets/upsert-hashes");

        assert_eq!(reqs[4].method, "POST");
        assert_eq!(
            reqs[4].target,
            "/accounts/acc-42/pages/projects/my-site/deployments"
        );
        assert_eq!(reqs[4].authorization.as_deref(), Some("Bearer cf-secret"));
        assert!(reqs[4].body.contains("/index.html"));
        assert!(reqs[4].body.contains("main"));
    }

    #[test]
    fn skips_upload_when_no_missing_hashes() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), b"cached").unwrap();

        let (api_base, recorded, handle) = spawn_mock_cf(vec![
            (
                200,
                r#"{"success":true,"result":{"jwt":"upload-jwt-999"}}"#.to_string(),
            ),
            (200, r#"{"success":true,"result":[]}"#.to_string()),
            (200, r#"{"success":true,"result":true}"#.to_string()),
            (
                200,
                r#"{"success":true,"result":{"id":"dep-2","url":"https://cached.my-site.pages.dev"}}"#
                    .to_string(),
            ),
        ]);

        let cfg = PublishConfig {
            artifact_path: Some(dir.path().display().to_string()),
            publish_arguments: Some([("api-base".to_string(), api_base)].into()),
            environment: [
                ("CLOUDFLARE_API_TOKEN".to_string(), "cf-secret".to_string()),
                ("CLOUDFLARE_ACCOUNT_ID".to_string(), "acc-42".to_string()),
                (
                    "CLOUDFLARE_PAGES_PROJECT_NAME".to_string(),
                    "my-site".to_string(),
                ),
            ]
            .into(),
            ..Default::default()
        };

        let result = CloudflarePagesPublisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();
        assert_eq!(result.message, "https://cached.my-site.pages.dev");
        assert_eq!(recorded.lock().unwrap().len(), 4);
    }
}
