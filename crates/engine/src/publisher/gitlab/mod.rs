//! GitLab Releases publisher: uploads an artifact to the GitLab Generic
//! Packages Registry and creates or updates the corresponding GitLab Release
//! with a linked asset. Supports both `gitlab.com` and self-hosted GitLab.

use crate::publisher::common::{
    argument, argument_or_env, artifact_path, file_body, file_name, http_client,
    resolve_app_version, to_publish_error,
};
use crate::publisher::github::{encode_uri_component, release_title_for};
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use reqwest::StatusCode;
use reqwest::blocking::{Client, RequestBuilder};
use reqwest::header::{ACCEPT, CONTENT_TYPE, USER_AGENT};
use serde_json::{Value, json};
use std::path::Path;

pub struct GitLabPublisher;

const PUBLISHER_NAME: &str = "gitlab";
const DEFAULT_GITLAB_SERVER: &str = "https://gitlab.com";

const ENV_GITLAB_TOKEN: &str = "GITLAB_TOKEN";
const ENV_CI_JOB_TOKEN: &str = "CI_JOB_TOKEN";
const ENV_GITLAB_SERVER_URL: &str = "GITLAB_SERVER_URL";
const ENV_CI_SERVER_URL: &str = "CI_SERVER_URL";
const ENV_GITLAB_PROJECT_ID: &str = "GITLAB_PROJECT_ID";
const ENV_CI_PROJECT_ID: &str = "CI_PROJECT_ID";
const ENV_CI_PROJECT_PATH: &str = "CI_PROJECT_PATH";
const ENV_CI_COMMIT_SHA: &str = "CI_COMMIT_SHA";
const ENV_CI_COMMIT_REF_NAME: &str = "CI_COMMIT_REF_NAME";

const VALID_LINK_TYPES: &[&str] = &["package", "other", "image", "runbook"];

#[derive(Debug, Clone, PartialEq, Eq)]
enum GitLabAuth {
    PrivateToken(String),
    JobToken(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GitLabConfig {
    auth: GitLabAuth,
    api_base: String,
    project: String,
    package_name: String,
    package_version: String,
    release_tag: String,
    release_title: String,
    release_description: Option<String>,
    release_ref: Option<String>,
    asset_name: Option<String>,
    link_type: String,
}

impl GitLabConfig {
    fn parse(config: &PublishConfig) -> Result<Self, PublishError> {
        let auth = if let Some(token) =
            argument_or_env(config, &["gitlab-token", "auth-token"], &[ENV_GITLAB_TOKEN])
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        {
            GitLabAuth::PrivateToken(token)
        } else if let Some(job_token) = config
            .env_var(ENV_CI_JOB_TOKEN)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
        {
            GitLabAuth::JobToken(job_token)
        } else {
            return Err(PublishError::General(format!(
                "Missing `{ENV_GITLAB_TOKEN}` (or `{ENV_CI_JOB_TOKEN}`) environment variable."
            )));
        };

        let server = argument_or_env(
            config,
            &["server", "gitlab-server"],
            &[ENV_GITLAB_SERVER_URL, ENV_CI_SERVER_URL],
        )
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_GITLAB_SERVER.to_string());
        if !(server.starts_with("https://") || server.starts_with("http://")) {
            return Err(PublishError::General(format!(
                "Invalid GitLab server URL `{server}`: expected an `https://` or `http://` URL."
            )));
        }

        let project = argument_or_env(
            config,
            &["project", "project-id", "repo", "gitlab-project"],
            &[ENV_GITLAB_PROJECT_ID, ENV_CI_PROJECT_ID, ENV_CI_PROJECT_PATH],
        )
        .map(|v| v.trim().trim_matches('/').to_string())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            PublishError::General(format!(
                "GitLab project is required. Provide `project` (numeric ID or `group/project`) or `{ENV_GITLAB_PROJECT_ID}` / `{ENV_CI_PROJECT_ID}`."
            ))
        })?;

        let app_version = resolve_app_version(config)?;
        let raw_title = argument(
            config,
            &["release-title", "release-name", "gitlab-release-title"],
        )
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
        let raw_tag = argument(config, &["release-tag", "tag", "gitlab-release-tag"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let (release_title, release_tag, default_pkg_version) = match app_version {
            Some(ref version) => {
                let title = release_title_for(raw_title.as_deref(), version);
                let tag = raw_tag.unwrap_or_else(|| format!("v{}", version.text));
                (title, tag, version.text.clone())
            }
            None => {
                let tag = raw_tag.or_else(|| raw_title.clone()).ok_or_else(|| {
                    PublishError::General(
                        "App version or `release-tag` is required for gitlab releases.".to_string(),
                    )
                })?;
                let title = raw_title.unwrap_or_else(|| tag.clone());
                let pkg_ver = tag.strip_prefix('v').unwrap_or(&tag).to_string();
                (title, tag, pkg_ver)
            }
        };

        let package_version = argument(config, &["package-version", "gitlab-package-version"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or(default_pkg_version);
        if !is_valid_package_segment(&package_version) {
            return Err(PublishError::General(format!(
                "Invalid GitLab generic package version `{package_version}`."
            )));
        }

        let default_pkg_name = if project.chars().all(|c| c.is_ascii_digit()) {
            "app".to_string()
        } else {
            project
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("app")
                .to_string()
        };
        let package_name = argument(config, &["package-name", "gitlab-package-name"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or(default_pkg_name);
        if !is_valid_package_segment(&package_name) {
            return Err(PublishError::General(format!(
                "Invalid GitLab generic package name `{package_name}`: use ASCII alphanumeric, `.`, `_`, or `-`."
            )));
        }

        let release_description = argument(
            config,
            &[
                "release-description",
                "description",
                "release-notes",
                "gitlab-release-description",
            ],
        )
        .filter(|v| !v.trim().is_empty());

        let release_ref = argument_or_env(
            config,
            &["ref", "release-ref", "gitlab-release-ref"],
            &[ENV_CI_COMMIT_SHA, ENV_CI_COMMIT_REF_NAME],
        )
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

        let asset_name = argument(config, &["asset-name", "link-name"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let link_type = argument(config, &["link-type"])
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "package".to_string());
        if !VALID_LINK_TYPES.contains(&link_type.as_str()) {
            return Err(PublishError::General(format!(
                "Invalid GitLab release `link-type` `{link_type}`. Supported: {}",
                VALID_LINK_TYPES.join(", ")
            )));
        }

        Ok(Self {
            auth,
            api_base: api_base(&server),
            project,
            package_name,
            package_version,
            release_tag,
            release_title,
            release_description,
            release_ref,
            asset_name,
            link_type,
        })
    }

    fn encoded_project(&self) -> String {
        encode_uri_component(&self.project)
    }

    fn generic_package_url(&self, file_name: &str) -> String {
        format!(
            "{}/projects/{}/packages/generic/{}/{}/{}",
            self.api_base,
            self.encoded_project(),
            encode_uri_component(&self.package_name),
            encode_uri_component(&self.package_version),
            encode_uri_component(file_name)
        )
    }
}

fn api_base(server: &str) -> String {
    let trimmed = server.trim().trim_end_matches('/');
    let trimmed = trimmed.strip_suffix("/api/v4").unwrap_or(trimmed);
    format!("{trimmed}/api/v4")
}

fn is_valid_package_segment(value: &str) -> bool {
    !value.is_empty()
        && !value.contains("..")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
}

fn gitlab_request(builder: RequestBuilder, auth: &GitLabAuth) -> RequestBuilder {
    let builder = builder
        .header(ACCEPT, "application/json")
        .header(USER_AGENT, "fastforge");
    match auth {
        GitLabAuth::PrivateToken(token) => builder.header("PRIVATE-TOKEN", token),
        GitLabAuth::JobToken(token) => builder.header("JOB-TOKEN", token),
    }
}

impl AppPublisher for GitLabPublisher {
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
        if !Path::new(artifact).is_file() {
            return Err(PublishError::General(format!(
                "The provided path \"{artifact}\" is not a valid file."
            )));
        }
        let file = file_name(artifact)?;
        let gl = GitLabConfig::parse(config)?;
        let client = http_client()?;

        // 1. Upload artifact to GitLab Generic Packages Registry.
        let package_url = gl.generic_package_url(&file);
        let body = file_body(artifact, on_progress)?;
        let upload_resp = gitlab_request(client.put(&package_url), &gl.auth)
            .header(CONTENT_TYPE, "application/octet-stream")
            .body(body)
            .send()
            .map_err(to_publish_error)?;
        if !upload_resp.status().is_success() {
            let status = upload_resp.status();
            let text = upload_resp.text().unwrap_or_default();
            return Err(PublishError::HttpError(format!(
                "GitLab generic package upload failed ({status}): {text}"
            )));
        }

        // 2. Create the Release (with asset link) or attach the link to an existing Release.
        let link_name = gl.asset_name.as_deref().unwrap_or(&file);
        ensure_release_with_asset(&client, &gl, link_name, &package_url)?;

        Ok(PublishResult {
            success: true,
            message: package_url,
        })
    }
}

fn ensure_release_with_asset(
    client: &Client,
    gl: &GitLabConfig,
    link_name: &str,
    asset_url: &str,
) -> Result<(), PublishError> {
    let encoded_project = gl.encoded_project();
    let encoded_tag = encode_uri_component(&gl.release_tag);
    let release_url = format!(
        "{}/projects/{encoded_project}/releases/{encoded_tag}",
        gl.api_base
    );

    let check = gitlab_request(client.get(&release_url), &gl.auth)
        .send()
        .map_err(to_publish_error)?;

    if check.status() == StatusCode::NOT_FOUND {
        let create_url = format!("{}/projects/{encoded_project}/releases", gl.api_base);
        let mut payload = json!({
            "name": gl.release_title,
            "tag_name": gl.release_tag,
            "assets": {
                "links": [
                    {
                        "name": link_name,
                        "url": asset_url,
                        "link_type": gl.link_type,
                    }
                ]
            }
        });
        if let Some(obj) = payload.as_object_mut() {
            if let Some(ref git_ref) = gl.release_ref {
                obj.insert("ref".to_string(), Value::String(git_ref.clone()));
            }
            if let Some(ref desc) = gl.release_description {
                obj.insert("description".to_string(), Value::String(desc.clone()));
            }
        }

        let create_resp = gitlab_request(client.post(&create_url), &gl.auth)
            .json(&payload)
            .send()
            .map_err(to_publish_error)?;
        if !create_resp.status().is_success() {
            let status = create_resp.status();
            let text = create_resp.text().unwrap_or_default();
            return Err(PublishError::HttpError(format!(
                "Failed to create GitLab release `{}` ({status}): {text}",
                gl.release_tag
            )));
        }
        return Ok(());
    }

    if !check.status().is_success() {
        let status = check.status();
        let text = check.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Failed to query GitLab release `{}` ({status}): {text}",
            gl.release_tag
        )));
    }

    // Release exists: attach the asset link (ignore 409 Conflict if identical link exists).
    let links_url = format!(
        "{}/projects/{encoded_project}/releases/{encoded_tag}/assets/links",
        gl.api_base
    );
    let link_payload = json!({
        "name": link_name,
        "url": asset_url,
        "link_type": gl.link_type,
    });
    let link_resp = gitlab_request(client.post(&links_url), &gl.auth)
        .json(&link_payload)
        .send()
        .map_err(to_publish_error)?;
    if link_resp.status().is_success() || link_resp.status() == StatusCode::CONFLICT {
        return Ok(());
    }
    let status = link_resp.status();
    let text = link_resp.text().unwrap_or_default();
    Err(PublishError::HttpError(format!(
        "Failed to attach asset link `{link_name}` to GitLab release `{}` ({status}): {text}",
        gl.release_tag
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use tempfile::tempdir;

    #[derive(Debug, Clone)]
    struct Req {
        method: String,
        target: String,
        private_token: Option<String>,
        job_token: Option<String>,
        body: Vec<u8>,
    }

    fn spawn_server(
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
                let mut private_token = None;
                let mut job_token = None;
                loop {
                    let mut h = String::new();
                    reader.read_line(&mut h).unwrap();
                    if h == "\r\n" || h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            len = v.trim().parse().unwrap_or(0);
                        } else if k.eq_ignore_ascii_case("private-token") {
                            private_token = Some(v.trim().to_string());
                        } else if k.eq_ignore_ascii_case("job-token") {
                            job_token = Some(v.trim().to_string());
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
                    private_token,
                    job_token,
                    body: req_body,
                });
                let reason = match status {
                    200 => "OK",
                    201 => "Created",
                    404 => "Not Found",
                    _ => "Error",
                };
                let resp = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });
        (format!("http://{addr}"), recorded, handle)
    }

    fn make_config(
        artifact: &Path,
        version: Option<&str>,
        args: &[(&str, &str)],
        env: &[(&str, &str)],
    ) -> PublishConfig {
        PublishConfig {
            app_version: version.map(ToOwned::to_owned),
            artifact_path: Some(artifact.display().to_string()),
            publish_arguments: Some(
                args.iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect::<HashMap<_, _>>(),
            ),
            environment: env
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect::<HashMap<_, _>>(),
        }
    }

    #[test]
    fn parses_self_hosted_server_and_ci_job_token_auth() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("app.apk");
        std::fs::write(&file, b"apk").unwrap();

        let cfg = make_config(
            &file,
            Some("1.2.3+4"),
            &[
                ("server", "https://git.corp.example.com/api/v4/"),
                ("project", "team/sub/my-app"),
                ("release-title", "Release v{appVersion}"),
            ],
            &[("CI_JOB_TOKEN", "job-tok")],
        );

        let parsed = GitLabConfig::parse(&cfg).unwrap();
        assert_eq!(parsed.api_base, "https://git.corp.example.com/api/v4");
        assert_eq!(parsed.auth, GitLabAuth::JobToken("job-tok".to_string()));
        assert_eq!(parsed.encoded_project(), "team%2Fsub%2Fmy-app");
        assert_eq!(parsed.package_name, "my-app");
        assert_eq!(parsed.release_title, "Release v1.2.3");
        assert_eq!(parsed.release_tag, "v1.2.3+4");
    }

    #[test]
    fn uploads_generic_package_and_creates_new_release() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("hello-1.0.0.dmg");
        std::fs::write(&file, b"dmg payload").unwrap();

        let (server, recorded, handle) = spawn_server(vec![
            (201, r#"{"message":"201 Created"}"#.to_string()),
            (404, r#"{"message":"404 Not Found"}"#.to_string()),
            (201, r#"{"tag_name":"v1.0.0"}"#.to_string()),
        ]);

        let cfg = make_config(
            &file,
            Some("1.0.0"),
            &[
                ("server", &server),
                ("project", "acme/hello"),
                ("ref", "main"),
                ("release-description", "Initial release"),
            ],
            &[("GITLAB_TOKEN", "glpat-secret")],
        );

        let res = GitLabPublisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();

        assert!(res.success);
        assert_eq!(
            res.message,
            format!(
                "{server}/api/v4/projects/acme%2Fhello/packages/generic/hello/1.0.0/hello-1.0.0.dmg"
            )
        );

        let reqs = recorded.lock().unwrap();
        assert_eq!(reqs.len(), 3);
        for req in reqs.iter() {
            assert_eq!(req.private_token.as_deref(), Some("glpat-secret"));
            assert_eq!(req.job_token, None);
        }
        assert_eq!(reqs[0].method, "PUT");
        assert_eq!(
            reqs[0].target,
            "/api/v4/projects/acme%2Fhello/packages/generic/hello/1.0.0/hello-1.0.0.dmg"
        );
        assert_eq!(reqs[0].body, b"dmg payload");

        assert_eq!(reqs[2].method, "POST");
        assert_eq!(reqs[2].target, "/api/v4/projects/acme%2Fhello/releases");
        let create_body: Value = serde_json::from_slice(&reqs[2].body).unwrap();
        assert_eq!(create_body["tag_name"], "v1.0.0");
        assert_eq!(create_body["ref"], "main");
        assert_eq!(create_body["description"], "Initial release");
        assert_eq!(create_body["assets"]["links"][0]["name"], "hello-1.0.0.dmg");
        assert_eq!(create_body["assets"]["links"][0]["link_type"], "package");
    }

    #[test]
    fn attaches_asset_link_when_release_already_exists() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("hello-1.0.0.exe");
        std::fs::write(&file, b"exe payload").unwrap();

        let (server, recorded, handle) = spawn_server(vec![
            (201, r#"{"message":"201 Created"}"#.to_string()),
            (200, r#"{"tag_name":"v1.0.0"}"#.to_string()),
            (201, r#"{"id":1,"name":"hello-1.0.0.exe"}"#.to_string()),
        ]);

        let cfg = make_config(
            &file,
            Some("1.0.0"),
            &[("server", &server), ("project", "42")],
            &[("CI_JOB_TOKEN", "ci-tok")],
        );

        let res = GitLabPublisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();
        assert!(res.success);

        let reqs = recorded.lock().unwrap();
        assert_eq!(reqs.len(), 3);
        for req in reqs.iter() {
            assert_eq!(req.job_token.as_deref(), Some("ci-tok"));
        }
        assert_eq!(reqs[2].method, "POST");
        assert_eq!(
            reqs[2].target,
            "/api/v4/projects/42/releases/v1.0.0/assets/links"
        );
    }
}
