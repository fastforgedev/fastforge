//! Shared helpers for publishers that generate package-manager manifests and
//! update a Git / GitHub repository (directly, via Pull Request, via `git` CLI,
//! or locally in dry-run mode).

use crate::publisher::common::{argument, to_publish_error};
use crate::publisher::github::encode_uri_component;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use fastforge_core::{PublishConfig, PublishError};
use reqwest::StatusCode;
use reqwest::blocking::{Client, RequestBuilder};
use reqwest::header::{ACCEPT, AUTHORIZATION, USER_AGENT};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
const GITHUB_ACCEPT: &str = "application/vnd.github+json";
const GITHUB_API_VERSION: &str = "2022-11-28";

/// A file to write inside a target repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepoFile {
    /// Relative POSIX path inside the repository (e.g. `bucket/app.json`).
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitHubDelivery {
    /// Target repository where commits/branches are pushed (`owner/repo`).
    pub repo: String,
    /// Optional upstream repository to open a cross-repo PR against
    /// (e.g. `microsoft/winget-pkgs` when `repo` is a user fork).
    pub upstream_repo: Option<String>,
    pub token: String,
    pub api_base: String,
    pub branch: Option<String>,
    pub create_pr: bool,
    pub pr_branch: Option<String>,
    pub pr_title: Option<String>,
    pub pr_body: Option<String>,
    pub commit_message: String,
    pub author_name: Option<String>,
    pub author_email: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitCliDelivery {
    pub git_url: String,
    pub branch: Option<String>,
    pub push: bool,
    pub commit_message: String,
    pub author_name: Option<String>,
    pub author_email: Option<String>,
}

// ── Shared Parsing / Validation Helpers ───────────────────────────────────────

pub(crate) fn trimmed_arg(config: &PublishConfig, keys: &[&str]) -> Option<String> {
    argument(config, keys)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub(crate) fn csv_arg(config: &PublishConfig, keys: &[&str]) -> Vec<String> {
    argument(config, keys)
        .map(|v| {
            v.split(',')
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn parse_commit_author(
    config: &PublishConfig,
) -> Result<(Option<String>, Option<String>), PublishError> {
    let name = trimmed_arg(config, &["commit-author-name"]);
    let email = trimmed_arg(config, &["commit-author-email"]);
    if name.is_some() ^ email.is_some() {
        return Err(PublishError::General(
            "Both `commit-author-name` and `commit-author-email` must be provided together."
                .to_string(),
        ));
    }
    Ok((name, email))
}

pub(crate) fn sha256_file_hex(path: &Path) -> Result<String, PublishError> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)?;
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

pub(crate) fn normalize_hex_sha256(
    field: &str,
    value: &str,
    uppercase: bool,
) -> Result<String, PublishError> {
    let trimmed = value.trim();
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(if uppercase {
            trimmed.to_ascii_uppercase()
        } else {
            trimmed.to_ascii_lowercase()
        });
    }
    Err(PublishError::General(format!(
        "Invalid `{field}` value `{trimmed}`: expected 64 hexadecimal characters."
    )))
}

pub(crate) fn validate_http_url(field: &str, url: &str) -> Result<(), PublishError> {
    let valid_scheme = url.starts_with("https://") || url.starts_with("http://");
    let scheme_len = if url.starts_with("https://") { 8 } else { 7 };
    if !valid_scheme || url.len() <= scheme_len || url.chars().any(char::is_whitespace) {
        return Err(PublishError::General(format!(
            "Invalid `{field}` URL `{url}`: expected an `https://` or `http://` URL without whitespace."
        )));
    }
    validate_single_line(field, url)
}

pub(crate) fn validate_single_line(field: &str, value: &str) -> Result<(), PublishError> {
    if value.chars().any(|c| c == '\n' || c == '\r' || c == '\0') {
        return Err(PublishError::General(format!(
            "Invalid `{field}` value: control characters and newlines are not allowed."
        )));
    }
    Ok(())
}

pub(crate) fn sanitize_repo_directory(raw: &str) -> Result<String, PublishError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "." {
        return Ok(String::new());
    }
    if trimmed.starts_with('/') || trimmed.contains('\\') {
        return Err(PublishError::General(format!(
            "Invalid `directory` value `{trimmed}`: must be a relative POSIX path inside the repository."
        )));
    }
    let mut segments = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(PublishError::General(format!(
                "Invalid `directory` value `{trimmed}`: path traversal (`..`) is not allowed."
            )));
        }
        segments.push(segment);
    }
    Ok(segments.join("/"))
}

pub(crate) fn infer_github_repo_url(download_url: &str) -> Option<String> {
    let rest = download_url.strip_prefix("https://github.com/")?;
    let mut parts = rest.split('/');
    let owner = parts.next().filter(|s| !s.is_empty())?;
    let repo = parts.next().filter(|s| !s.is_empty())?;
    let section = parts.next()?;
    if matches!(section, "releases" | "archive" | "raw") {
        Some(format!("https://github.com/{owner}/{repo}"))
    } else {
        None
    }
}

pub(crate) fn infer_github_release_notes_url(download_url: &str) -> Option<String> {
    let rest = download_url.strip_prefix("https://github.com/")?;
    let mut parts = rest.split('/');
    let owner = parts.next().filter(|s| !s.is_empty())?;
    let repo = parts.next().filter(|s| !s.is_empty())?;
    let section = parts.next()?;
    let download = parts.next()?;
    let tag = parts.next().filter(|s| !s.is_empty())?;
    if section == "releases" && download == "download" {
        Some(format!(
            "https://github.com/{owner}/{repo}/releases/tag/{tag}"
        ))
    } else {
        None
    }
}

pub(crate) fn sanitize_git_ref_segment(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    cleaned
        .replace("..", "-")
        .trim_matches(['-', '.'])
        .to_string()
}

pub(crate) fn scratch_dir(prefix: &str) -> Result<PathBuf, PublishError> {
    let dir = std::env::temp_dir().join(format!(
        "fastforge-{prefix}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

// ── GitHub REST API Delivery ──────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct RepoInfoResponse {
    default_branch: String,
}

#[derive(Debug, Deserialize)]
struct ContentGetResponse {
    sha: String,
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ContentPutResponse {
    content: Option<ContentPutFile>,
}

#[derive(Debug, Deserialize)]
struct ContentPutFile {
    html_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitRefResponse {
    object: GitRefObject,
}

#[derive(Debug, Deserialize)]
struct GitRefObject {
    sha: String,
}

#[derive(Debug, Deserialize)]
struct PullRequestResponse {
    html_url: String,
}

struct ExistingGitHubFile {
    sha: String,
    decoded_content: Option<String>,
}

fn github_request(builder: RequestBuilder, token: &str) -> RequestBuilder {
    builder
        .header(AUTHORIZATION, format!("Bearer {token}"))
        .header(ACCEPT, GITHUB_ACCEPT)
        .header("X-GitHub-Api-Version", GITHUB_API_VERSION)
        .header(USER_AGENT, "fastforge")
}

fn encode_repo_path(path: &str) -> String {
    path.split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) fn publish_files_via_github_api(
    client: &Client,
    delivery: &GitHubDelivery,
    files: &[RepoFile],
    label: &str,
    default_branch_name: &str,
    default_pr_body: &str,
) -> Result<String, PublishError> {
    let create_pr = delivery.create_pr || delivery.upstream_repo.is_some();
    let pr_target_repo = delivery.upstream_repo.as_deref().unwrap_or(&delivery.repo);

    if create_pr {
        let base_branch = match delivery.branch.as_deref() {
            Some(b) => b.to_string(),
            None => {
                get_default_branch(client, &delivery.api_base, pr_target_repo, &delivery.token)?
            }
        };

        let mut all_match_base = true;
        for file in files {
            let existing = get_file_content(
                client,
                &delivery.api_base,
                pr_target_repo,
                &file.path,
                Some(&base_branch),
                &delivery.token,
            )?;
            if existing.as_ref().and_then(|e| e.decoded_content.as_deref())
                != Some(file.content.as_str())
            {
                all_match_base = false;
                break;
            }
        }
        if all_match_base {
            return Ok(format!("{label} is already up to date"));
        }

        let head_branch = delivery
            .pr_branch
            .clone()
            .unwrap_or_else(|| default_branch_name.to_string());

        let base_sha = get_branch_sha(
            client,
            &delivery.api_base,
            &delivery.repo,
            &base_branch,
            &delivery.token,
        )?;
        ensure_branch_exists(
            client,
            &delivery.api_base,
            &delivery.repo,
            &head_branch,
            &base_sha,
            &delivery.token,
        )?;

        for file in files {
            let existing_on_head = get_file_content(
                client,
                &delivery.api_base,
                &delivery.repo,
                &file.path,
                Some(&head_branch),
                &delivery.token,
            )?;
            if existing_on_head
                .as_ref()
                .and_then(|e| e.decoded_content.as_deref())
                == Some(file.content.as_str())
            {
                continue;
            }
            put_file_content(
                client,
                &delivery.api_base,
                &delivery.repo,
                &file.path,
                &file.content,
                &delivery.commit_message,
                Some(&head_branch),
                existing_on_head.as_ref().map(|e| e.sha.as_str()),
                delivery.author_name.as_deref(),
                delivery.author_email.as_deref(),
                &delivery.token,
            )?;
        }

        let title = delivery
            .pr_title
            .as_deref()
            .unwrap_or(&delivery.commit_message);
        let body = delivery.pr_body.as_deref().unwrap_or(default_pr_body);

        let pr_head = if delivery.upstream_repo.is_some() {
            let fork_owner = delivery.repo.split('/').next().unwrap_or(&delivery.repo);
            format!("{fork_owner}:{head_branch}")
        } else {
            head_branch.clone()
        };

        let query_head = if pr_head.contains(':') {
            pr_head.clone()
        } else {
            let owner = pr_target_repo.split('/').next().unwrap_or(pr_target_repo);
            format!("{owner}:{pr_head}")
        };

        create_or_find_pr(
            client,
            &delivery.api_base,
            pr_target_repo,
            title,
            &pr_head,
            &query_head,
            &base_branch,
            body,
            &delivery.token,
        )
    } else {
        let mut existing_files = Vec::with_capacity(files.len());
        let mut any_changed = false;
        for file in files {
            let existing = get_file_content(
                client,
                &delivery.api_base,
                &delivery.repo,
                &file.path,
                delivery.branch.as_deref(),
                &delivery.token,
            )?;
            if existing.as_ref().and_then(|e| e.decoded_content.as_deref())
                != Some(file.content.as_str())
            {
                any_changed = true;
            }
            existing_files.push(existing);
        }

        if !any_changed {
            return Ok(format!("{label} is already up to date"));
        }

        let mut last_html_url = None;
        for (file, existing) in files.iter().zip(existing_files.iter()) {
            if existing.as_ref().and_then(|e| e.decoded_content.as_deref())
                == Some(file.content.as_str())
            {
                continue;
            }
            let html_url = put_file_content(
                client,
                &delivery.api_base,
                &delivery.repo,
                &file.path,
                &file.content,
                &delivery.commit_message,
                delivery.branch.as_deref(),
                existing.as_ref().map(|e| e.sha.as_str()),
                delivery.author_name.as_deref(),
                delivery.author_email.as_deref(),
                &delivery.token,
            )?;
            if html_url.is_some() {
                last_html_url = html_url;
            }
        }

        Ok(last_html_url.unwrap_or_else(|| {
            let target_ref = delivery.branch.as_deref().unwrap_or("HEAD");
            let first_path = files.first().map(|f| f.path.as_str()).unwrap_or_default();
            format!(
                "https://github.com/{}/blob/{target_ref}/{first_path}",
                delivery.repo
            )
        }))
    }
}

fn get_default_branch(
    client: &Client,
    api_base: &str,
    repo: &str,
    token: &str,
) -> Result<String, PublishError> {
    let url = format!("{api_base}/repos/{repo}");
    let response = github_request(client.get(&url), token)
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Failed to fetch repository `{repo}` ({status}): {text}"
        )));
    }
    let parsed: RepoInfoResponse = response.json().map_err(to_publish_error)?;
    Ok(parsed.default_branch)
}

fn get_file_content(
    client: &Client,
    api_base: &str,
    repo: &str,
    repo_path: &str,
    branch: Option<&str>,
    token: &str,
) -> Result<Option<ExistingGitHubFile>, PublishError> {
    let encoded_path = encode_repo_path(repo_path);
    let url = match branch {
        Some(b) => format!(
            "{api_base}/repos/{repo}/contents/{encoded_path}?ref={}",
            encode_uri_component(b)
        ),
        None => format!("{api_base}/repos/{repo}/contents/{encoded_path}"),
    };
    let response = github_request(client.get(&url), token)
        .send()
        .map_err(to_publish_error)?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Failed to read `{repo_path}` in `{repo}` ({status}): {text}"
        )));
    }
    let parsed: ContentGetResponse = response.json().map_err(to_publish_error)?;
    let decoded_content = parsed.content.and_then(|encoded| {
        let cleaned: String = encoded
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        BASE64_STANDARD
            .decode(cleaned)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
    });
    Ok(Some(ExistingGitHubFile {
        sha: parsed.sha,
        decoded_content,
    }))
}

#[allow(clippy::too_many_arguments)]
fn put_file_content(
    client: &Client,
    api_base: &str,
    repo: &str,
    repo_path: &str,
    content: &str,
    commit_message: &str,
    branch: Option<&str>,
    existing_sha: Option<&str>,
    author_name: Option<&str>,
    author_email: Option<&str>,
    token: &str,
) -> Result<Option<String>, PublishError> {
    let encoded_path = encode_repo_path(repo_path);
    let url = format!("{api_base}/repos/{repo}/contents/{encoded_path}");
    let mut payload = json!({
        "message": commit_message,
        "content": BASE64_STANDARD.encode(content.as_bytes()),
    });
    if let Some(obj) = payload.as_object_mut() {
        if let Some(b) = branch {
            obj.insert("branch".to_string(), Value::String(b.to_string()));
        }
        if let Some(sha) = existing_sha {
            obj.insert("sha".to_string(), Value::String(sha.to_string()));
        }
        if let (Some(name), Some(email)) = (author_name, author_email) {
            let person = json!({ "name": name, "email": email });
            obj.insert("committer".to_string(), person.clone());
            obj.insert("author".to_string(), person);
        }
    }

    let response = github_request(client.put(&url), token)
        .json(&payload)
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Failed to update `{repo_path}` in `{repo}` ({status}): {text}"
        )));
    }
    let parsed: ContentPutResponse = response.json().map_err(to_publish_error)?;
    Ok(parsed.content.and_then(|c| c.html_url))
}

fn get_branch_sha(
    client: &Client,
    api_base: &str,
    repo: &str,
    branch: &str,
    token: &str,
) -> Result<String, PublishError> {
    let encoded_branch = encode_repo_path(branch);
    let url = format!("{api_base}/repos/{repo}/git/ref/heads/{encoded_branch}");
    let response = github_request(client.get(&url), token)
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().unwrap_or_default();
        return Err(PublishError::HttpError(format!(
            "Failed to resolve branch `{branch}` in `{repo}` ({status}): {text}"
        )));
    }
    let parsed: GitRefResponse = response.json().map_err(to_publish_error)?;
    Ok(parsed.object.sha)
}

fn ensure_branch_exists(
    client: &Client,
    api_base: &str,
    repo: &str,
    branch: &str,
    base_sha: &str,
    token: &str,
) -> Result<(), PublishError> {
    let url = format!("{api_base}/repos/{repo}/git/refs");
    let body = json!({
        "ref": format!("refs/heads/{branch}"),
        "sha": base_sha,
    });
    let response = github_request(client.post(&url), token)
        .json(&body)
        .send()
        .map_err(to_publish_error)?;
    if response.status().is_success() || response.status() == StatusCode::UNPROCESSABLE_ENTITY {
        return Ok(());
    }
    let status = response.status();
    let text = response.text().unwrap_or_default();
    Err(PublishError::HttpError(format!(
        "Failed to create branch `{branch}` in `{repo}` ({status}): {text}"
    )))
}

#[allow(clippy::too_many_arguments)]
fn create_or_find_pr(
    client: &Client,
    api_base: &str,
    repo: &str,
    title: &str,
    head: &str,
    query_head: &str,
    base: &str,
    body: &str,
    token: &str,
) -> Result<String, PublishError> {
    let url = format!("{api_base}/repos/{repo}/pulls");
    let payload = json!({
        "title": title,
        "head": head,
        "base": base,
        "body": body,
    });
    let response = github_request(client.post(&url), token)
        .json(&payload)
        .send()
        .map_err(to_publish_error)?;

    if response.status().is_success() {
        let pr: PullRequestResponse = response.json().map_err(to_publish_error)?;
        return Ok(pr.html_url);
    }

    let status = response.status();
    let text = response.text().unwrap_or_default();
    if status == StatusCode::UNPROCESSABLE_ENTITY {
        let query_url = format!(
            "{api_base}/repos/{repo}/pulls?state=open&head={}&base={}",
            encode_uri_component(query_head),
            encode_uri_component(base)
        );
        let list_response = github_request(client.get(&query_url), token)
            .send()
            .map_err(to_publish_error)?;
        if list_response.status().is_success() {
            let prs: Vec<PullRequestResponse> = list_response.json().map_err(to_publish_error)?;
            if let Some(existing) = prs.into_iter().next() {
                return Ok(existing.html_url);
            }
        }
    }

    Err(PublishError::HttpError(format!(
        "Failed to create pull request in `{repo}` ({status}): {text}"
    )))
}

// ── Git CLI Delivery ──────────────────────────────────────────────────────────

pub(crate) fn run_cmd(cmd: &mut Command, what: &str) -> Result<String, PublishError> {
    let output = cmd
        .output()
        .map_err(|e| PublishError::CommandFailed(format!("{what}: {e}")))?;
    if !output.status.success() {
        return Err(PublishError::CommandFailed(format!(
            "{what} failed: {}{}",
            String::from_utf8_lossy(&output.stderr).trim(),
            String::from_utf8_lossy(&output.stdout).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub(crate) fn git_in(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir);
    cmd
}

pub(crate) fn publish_files_via_git(
    delivery: &GitCliDelivery,
    files: &[RepoFile],
    label: &str,
    scratch_prefix: &str,
) -> Result<String, PublishError> {
    let work = scratch_dir(scratch_prefix)?;
    let checkout = work.join("repo");

    let result: Result<String, PublishError> = (|| {
        let mut clone_cmd = Command::new("git");
        clone_cmd.args(["clone", "--depth", "1"]);
        if let Some(ref b) = delivery.branch {
            clone_cmd.args(["--branch", b]);
        }
        clone_cmd.arg(&delivery.git_url).arg(&checkout);
        run_cmd(&mut clone_cmd, "git clone")?;

        let mut rel_paths = Vec::with_capacity(files.len());
        for file in files {
            let target = checkout.join(&file.path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&target, &file.content)?;
            rel_paths.push(file.path.as_str());
        }

        let mut add_cmd = git_in(&checkout);
        add_cmd.args(["add", "--"]).args(&rel_paths);
        run_cmd(&mut add_cmd, "git add")?;

        let changed = !git_in(&checkout)
            .args(["diff", "--cached", "--quiet"])
            .status()?
            .success();
        if !changed {
            return Ok(format!("{label} is already up to date"));
        }

        let author_name = delivery.author_name.as_deref().unwrap_or("fastforge");
        let author_email = delivery
            .author_email
            .as_deref()
            .unwrap_or("fastforge@localhost");
        run_cmd(
            git_in(&checkout)
                .args([
                    "-c",
                    &format!("user.name={author_name}"),
                    "-c",
                    &format!("user.email={author_email}"),
                ])
                .args(["commit", "-m", &delivery.commit_message]),
            "git commit",
        )?;

        if !delivery.push {
            return Ok(checkout.display().to_string());
        }

        let mut push_cmd = git_in(&checkout);
        if let Some(ref b) = delivery.branch {
            push_cmd.args(["push", "origin", &format!("HEAD:{b}")]);
        } else {
            push_cmd.args(["push", "origin", "HEAD"]);
        }
        run_cmd(&mut push_cmd, "git push")?;

        let summary_path = files.first().map(|f| f.path.as_str()).unwrap_or_default();
        Ok(format!("{} ({summary_path})", delivery.git_url))
    })();

    if delivery.push {
        let _ = std::fs::remove_dir_all(&work);
    }

    result
}

// ── Test HTTP Mock Server ─────────────────────────────────────────────────────

#[cfg(test)]
pub(crate) mod test_support {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    #[derive(Debug, Clone)]
    pub(crate) struct RecordedRequest {
        pub method: String,
        pub target: String,
        pub authorization: Option<String>,
        pub body: String,
    }

    pub(crate) fn spawn_mock_server(
        responses: Vec<(u16, String)>,
    ) -> (
        String,
        Arc<Mutex<Vec<RecordedRequest>>>,
        thread::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let recorded_clone = Arc::clone(&recorded);

        let handle = thread::spawn(move || {
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let target = parts.next().unwrap_or("").to_string();

                let mut content_length = 0usize;
                let mut authorization = None;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            content_length = v.trim().parse().unwrap_or(0);
                        } else if k.eq_ignore_ascii_case("authorization") {
                            authorization = Some(v.trim().to_string());
                        }
                    }
                }
                let mut req_body = vec![0u8; content_length];
                if content_length > 0 {
                    reader.read_exact(&mut req_body).unwrap();
                }

                recorded_clone.lock().unwrap().push(RecordedRequest {
                    method,
                    target,
                    authorization,
                    body: String::from_utf8_lossy(&req_body).into_owned(),
                });

                let reason = match status {
                    200 => "OK",
                    201 => "Created",
                    404 => "Not Found",
                    422 => "Unprocessable Entity",
                    _ => "Error",
                };
                let resp = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });

        (format!("http://{addr}"), recorded, handle)
    }
}
