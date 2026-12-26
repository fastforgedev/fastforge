//! Netlify publisher: deploys a static web directory or `.zip` bundle to
//! Netlify using the Sites File Digest Deploy REST API.

use crate::publisher::common::{
    argument, argument_or_env, artifact_path, http_client, to_publish_error,
};
use crate::publisher::github::{encode_uri_component, flag};
use crate::publisher::web_assets::collect_web_assets;
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use reqwest::blocking::RequestBuilder;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::path::Path;

pub struct NetlifyPublisher;

const PUBLISHER_NAME: &str = "netlify";
const DEFAULT_API_BASE: &str = "https://api.netlify.com/api/v1";

const ENV_NETLIFY_AUTH_TOKEN: &str = "NETLIFY_AUTH_TOKEN";
const ENV_NETLIFY_SITE_ID: &str = "NETLIFY_SITE_ID";
const ENV_NETLIFY_API_BASE: &str = "NETLIFY_API_BASE";

#[derive(Debug, Clone, PartialEq, Eq)]
struct NetlifyConfig {
    auth_token: String,
    site_id: String,
    title: Option<String>,
    branch: Option<String>,
    draft: bool,
    api_base: String,
}

impl NetlifyConfig {
    fn parse(config: &PublishConfig) -> Result<Self, PublishError> {
        let auth_token = argument_or_env(
            config,
            &["auth-token", "netlify-auth-token"],
            &[ENV_NETLIFY_AUTH_TOKEN],
        )
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            PublishError::General(format!(
                "Missing `{ENV_NETLIFY_AUTH_TOKEN}` environment variable."
            ))
        })?;

        let site_id = argument_or_env(
            config,
            &["site-id", "netlify-site-id"],
            &[ENV_NETLIFY_SITE_ID],
        )
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            PublishError::General(format!(
                "Netlify site ID is required. Provide `site-id` or `{ENV_NETLIFY_SITE_ID}`."
            ))
        })?;

        let title = argument(config, &["title", "message", "netlify-title"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let branch = argument(config, &["branch", "netlify-branch"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let draft = flag(config, &["draft", "netlify-draft"]);

        let api_base = argument_or_env(config, &["api-base"], &[ENV_NETLIFY_API_BASE])
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_API_BASE.to_string());

        Ok(Self {
            auth_token,
            site_id,
            title,
            branch,
            draft,
            api_base,
        })
    }
}

#[derive(Debug, Deserialize)]
struct DeployResponse {
    id: String,
    #[serde(default)]
    required: Vec<String>,
    ssl_url: Option<String>,
    deploy_ssl_url: Option<String>,
    deploy_url: Option<String>,
    url: Option<String>,
}

fn netlify_request(builder: RequestBuilder, token: &str) -> RequestBuilder {
    builder
        .header(AUTHORIZATION, format!("Bearer {token}"))
        .header(USER_AGENT, "fastforge")
}

fn sha1_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn encode_deploy_file_path(web_path: &str) -> String {
    web_path
        .trim_start_matches('/')
        .split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/")
}

impl AppPublisher for NetlifyPublisher {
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
        let cfg = NetlifyConfig::parse(config)?;
        let assets = collect_web_assets(artifact)?;

        let mut files_map = Map::new();
        let mut digested: Vec<(String, _)> = Vec::with_capacity(assets.len());
        for asset in assets {
            let digest = sha1_hex(&asset.bytes);
            files_map.insert(asset.web_path.clone(), Value::String(digest.clone()));
            digested.push((digest, asset));
        }

        let mut payload = json!({
            "files": Value::Object(files_map),
            "draft": cfg.draft,
        });
        if let Some(obj) = payload.as_object_mut() {
            if let Some(ref title) = cfg.title {
                obj.insert("title".to_string(), Value::String(title.clone()));
            }
            if let Some(ref branch) = cfg.branch {
                obj.insert("branch".to_string(), Value::String(branch.clone()));
            }
        }

        let client = http_client()?;
        let create_url = format!(
            "{}/sites/{}/deploys",
            cfg.api_base,
            encode_uri_component(&cfg.site_id)
        );
        let create_resp = netlify_request(client.post(&create_url), &cfg.auth_token)
            .json(&payload)
            .send()
            .map_err(to_publish_error)?;
        let status = create_resp.status();
        let text = create_resp.text().unwrap_or_default();
        if !status.is_success() {
            return Err(PublishError::HttpError(format!(
                "Netlify deploy creation failed ({status}): {text}"
            )));
        }
        let deploy: DeployResponse = serde_json::from_str(&text).map_err(to_publish_error)?;

        let required: HashSet<String> = deploy.required.into_iter().collect();
        let to_upload: Vec<_> = digested
            .iter()
            .filter(|(digest, _)| required.contains(digest))
            .collect();

        let total_bytes: u64 = to_upload.iter().map(|(_, a)| a.bytes.len() as u64).sum();
        let mut sent_bytes: u64 = 0;
        if let Some(cb) = on_progress {
            cb(0, total_bytes);
        }

        for (_, asset) in to_upload {
            let encoded_path = encode_deploy_file_path(&asset.web_path);
            let upload_url = format!(
                "{}/deploys/{}/files/{encoded_path}",
                cfg.api_base,
                encode_uri_component(&deploy.id)
            );
            let resp = netlify_request(client.put(&upload_url), &cfg.auth_token)
                .header(CONTENT_TYPE, "application/octet-stream")
                .body(asset.bytes.clone())
                .send()
                .map_err(to_publish_error)?;
            if !resp.status().is_success() {
                let st = resp.status();
                let body = resp.text().unwrap_or_default();
                return Err(PublishError::HttpError(format!(
                    "Netlify file upload failed for `{}` ({st}): {body}",
                    asset.web_path
                )));
            }
            sent_bytes += asset.bytes.len() as u64;
            if let Some(cb) = on_progress {
                cb(sent_bytes, total_bytes);
            }
        }

        let live_url = if cfg.draft {
            deploy
                .deploy_ssl_url
                .or(deploy.deploy_url)
                .or(deploy.ssl_url)
                .or(deploy.url)
        } else {
            deploy
                .ssl_url
                .or(deploy.deploy_ssl_url)
                .or(deploy.url)
                .or(deploy.deploy_url)
        }
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| deploy.id.clone());

        Ok(PublishResult {
            success: true,
            message: live_url,
        })
    }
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
        body: Vec<u8>,
    }

    fn spawn_mock_netlify(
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
                    body: req_body,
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
    fn deploys_static_dir_uploading_only_required_files() {
        let dir = tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("js")).unwrap();
        std::fs::write(dir.path().join("index.html"), b"<html>netlify</html>").unwrap();
        std::fs::write(dir.path().join("js").join("app.js"), b"alert(1)").unwrap();

        let index_sha = sha1_hex(b"<html>netlify</html>");
        let js_sha = sha1_hex(b"alert(1)");

        let (api_base, recorded, handle) = spawn_mock_netlify(vec![
            (
                200,
                json!({
                    "id": "dep-777",
                    "required": [index_sha],
                    "ssl_url": "https://demo-app.netlify.app",
                    "deploy_ssl_url": "https://dep-777--demo-app.netlify.app",
                })
                .to_string(),
            ),
            (200, r#"{}"#.to_string()),
        ]);

        let cfg = PublishConfig {
            artifact_path: Some(dir.path().display().to_string()),
            publish_arguments: Some(
                [
                    ("api-base".to_string(), api_base),
                    ("title".to_string(), "Release 1.0".to_string()),
                ]
                .into(),
            ),
            environment: [
                ("NETLIFY_AUTH_TOKEN".to_string(), "nfp-secret".to_string()),
                ("NETLIFY_SITE_ID".to_string(), "site-123".to_string()),
            ]
            .into(),
            ..Default::default()
        };

        let result = NetlifyPublisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();
        assert!(result.success);
        assert_eq!(result.message, "https://demo-app.netlify.app");

        let reqs = recorded.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        for req in reqs.iter() {
            assert_eq!(req.authorization.as_deref(), Some("Bearer nfp-secret"));
        }
        assert_eq!(reqs[0].method, "POST");
        assert_eq!(reqs[0].target, "/sites/site-123/deploys");
        let create_json: Value = serde_json::from_slice(&reqs[0].body).unwrap();
        assert_eq!(create_json["files"]["/index.html"], index_sha);
        assert_eq!(create_json["files"]["/js/app.js"], js_sha);
        assert_eq!(create_json["draft"], false);
        assert_eq!(create_json["title"], "Release 1.0");

        assert_eq!(reqs[1].method, "PUT");
        assert_eq!(reqs[1].target, "/deploys/dep-777/files/index.html");
        assert_eq!(reqs[1].body, b"<html>netlify</html>");
    }

    #[test]
    fn draft_deploy_returns_preview_url() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), b"draft").unwrap();

        let (api_base, _recorded, handle) = spawn_mock_netlify(vec![(
            200,
            json!({
                "id": "dep-draft",
                "required": [],
                "ssl_url": "https://prod.netlify.app",
                "deploy_ssl_url": "https://dep-draft--prod.netlify.app",
            })
            .to_string(),
        )]);

        let cfg = PublishConfig {
            artifact_path: Some(dir.path().display().to_string()),
            publish_arguments: Some(
                [
                    ("api-base".to_string(), api_base),
                    ("draft".to_string(), "true".to_string()),
                ]
                .into(),
            ),
            environment: [
                ("NETLIFY_AUTH_TOKEN".to_string(), "nfp-secret".to_string()),
                ("NETLIFY_SITE_ID".to_string(), "site-123".to_string()),
            ]
            .into(),
            ..Default::default()
        };

        let result = NetlifyPublisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();
        assert_eq!(result.message, "https://dep-draft--prod.netlify.app");
    }
}
