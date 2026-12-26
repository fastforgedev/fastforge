use crate::cli::GlobalArgs;
use crate::cli::commands::edit::{commit_edit, create_edit};
use crate::cli::commands::ensure_success;
use crate::cli::commands::track::{
    RELEASE_STATUSES, ReleaseNotesArgs, ReleaseUpdateOptions, resolve_release_status_and_fraction,
    update_track_with_options,
};
use crate::{GooglePlayContext, print_json, print_table};
use anyhow::{Context as _, Result, anyhow};
use clap::{Args, Subcommand};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;
use tokio::fs;

#[derive(Args, Debug)]
pub struct BundleArgs {
    #[command(subcommand)]
    pub command: BundleCommand,
}

#[derive(Subcommand, Debug)]
pub enum BundleCommand {
    Upload(BundleUploadArgs),
}

#[derive(Args, Debug)]
pub struct BundleUploadArgs {
    #[arg(value_name = "AAB")]
    pub path: String,
    #[arg(long = "package-name")]
    pub package_name: String,
    #[arg(long = "edit-id")]
    pub edit_id: Option<String>,
    #[arg(long = "track")]
    pub track: Option<String>,
    #[arg(long = "release-name")]
    pub release_name: Option<String>,
    /// Release status (`completed`, `inProgress`, `halted`, `draft`). Defaults to `inProgress` when `--rollout < 1`, otherwise `completed`.
    #[arg(long = "status", value_parser = RELEASE_STATUSES)]
    pub status: Option<String>,
    /// Staged rollout user fraction between `0` (exclusive) and `1` (inclusive), for example `0.1` for 10%.
    #[arg(long = "rollout", alias = "user-fraction")]
    pub rollout: Option<f64>,
    /// In-app update priority (`0` to `5`).
    #[arg(long = "in-app-update-priority", value_parser = clap::value_parser!(u8).range(0..=5))]
    pub in_app_update_priority: Option<u8>,
    #[command(flatten)]
    pub notes: ReleaseNotesArgs,
    #[arg(long = "commit", default_value_t = false)]
    pub commit: bool,
}

#[derive(Serialize)]
struct BundleUploadRow {
    #[serde(rename = "packageName")]
    package_name: String,
    #[serde(rename = "editId")]
    edit_id: String,
    #[serde(rename = "versionCode")]
    version_code: i64,
    track: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    status: String,
    #[serde(rename = "userFraction", skip_serializing_if = "Option::is_none")]
    user_fraction: Option<f64>,
    committed: bool,
}

pub async fn execute(args: &BundleArgs, global: &GlobalArgs) -> Result<()> {
    let ctx = GooglePlayContext::from_env().await?;
    execute_with_context(&ctx, args, global).await
}

pub(crate) async fn execute_with_context(
    ctx: &GooglePlayContext,
    args: &BundleArgs,
    global: &GlobalArgs,
) -> Result<()> {
    match &args.command {
        BundleCommand::Upload(args) => upload(ctx, args, global).await,
    }
}

async fn upload(
    ctx: &GooglePlayContext,
    args: &BundleUploadArgs,
    global: &GlobalArgs,
) -> Result<()> {
    ensure_bundle(&args.path)?;

    if args.track.is_none()
        && (args.rollout.is_some()
            || !args.notes.is_empty()
            || args.in_app_update_priority.is_some())
    {
        return Err(anyhow!(
            "`--rollout`, release notes, and `--in-app-update-priority` require `--track`"
        ));
    }

    let track_plan = if args.track.is_some() {
        let (status, user_fraction) =
            resolve_release_status_and_fraction(args.status.as_deref(), args.rollout)?;
        let release_notes = args.notes.load()?;
        Some((status, user_fraction, release_notes))
    } else {
        None
    };

    let edit_id = match &args.edit_id {
        Some(edit_id) => edit_id.clone(),
        None => create_edit(ctx, &args.package_name).await?,
    };
    let version_code = upload_bundle(ctx, &args.package_name, &edit_id, &args.path).await?;

    let mut applied_status = String::new();
    let mut applied_fraction = None;
    if let (Some(track), Some((status, user_fraction, release_notes))) = (&args.track, track_plan) {
        let release_name = args
            .release_name
            .clone()
            .unwrap_or_else(|| build_release_name(&args.path, version_code));
        applied_status = status.clone();
        applied_fraction = user_fraction;
        let options = ReleaseUpdateOptions {
            release_name,
            version_codes: vec![version_code],
            status,
            user_fraction,
            release_notes,
            in_app_update_priority: args.in_app_update_priority,
        };
        update_track_with_options(ctx, &args.package_name, &edit_id, track, &options).await?;
    }

    if args.commit {
        commit_edit(ctx, &args.package_name, &edit_id).await?;
    }

    let row = BundleUploadRow {
        package_name: args.package_name.clone(),
        edit_id,
        version_code,
        track: args.track.clone().unwrap_or_default(),
        status: applied_status,
        user_fraction: applied_fraction,
        committed: args.commit,
    };
    print_bundle_upload(row, global)
}

async fn upload_bundle(
    ctx: &GooglePlayContext,
    package_name: &str,
    edit_id: &str,
    path: &str,
) -> Result<i64> {
    let bytes = fs::read(path)
        .await
        .with_context(|| format!("failed to read bundle: {path}"))?;
    let response = ctx
        .http
        .post(ctx.upload_url(&format!(
            "/applications/{package_name}/edits/{edit_id}/bundles?uploadType=media"
        )))
        .header("content-type", "application/octet-stream")
        .body(bytes)
        .send()
        .await?;
    let response: Value = ensure_success(response).await?.json().await?;
    response
        .get("versionCode")
        .and_then(Value::as_i64)
        .ok_or_else(|| anyhow!("missing versionCode in bundle upload response"))
}

fn print_bundle_upload(row: BundleUploadRow, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(&row, global.json.as_deref());
    }
    print_table(
        &[
            "PACKAGE_NAME",
            "EDIT_ID",
            "VERSION_CODE",
            "TRACK",
            "COMMITTED",
        ],
        &[vec![
            row.package_name,
            row.edit_id,
            row.version_code.to_string(),
            row.track,
            row.committed.to_string(),
        ]],
    );
    Ok(())
}

fn ensure_bundle(path: &str) -> Result<()> {
    let path = Path::new(path);
    if !path.exists() {
        return Err(anyhow!("bundle does not exist: {}", path.display()));
    }
    if path.extension().and_then(|ext| ext.to_str()) != Some("aab") {
        return Err(anyhow!("Google Play bundle upload only supports .aab"));
    }
    Ok(())
}

fn build_release_name(path: &str, version_code: i64) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|name| name.to_str())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("release {version_code}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        args: BundleArgs,
    }

    #[derive(Debug, Clone)]
    struct RecordedRequest {
        method: String,
        target: String,
        body: String,
    }

    async fn spawn_mock_server<F>(handler: F) -> (String, Arc<Mutex<Vec<RecordedRequest>>>)
    where
        F: Fn(&RecordedRequest) -> (u16, Value) + Send + Sync + 'static,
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
                    let header_end;
                    loop {
                        let n = stream.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = pos + 4;
                            break;
                        }
                    }

                    let headers_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let content_length = headers_str
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-length") {
                                v.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);

                    while buf.len() < header_end + content_length {
                        let n = stream.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }

                    let first_line = headers_str.lines().next().unwrap_or_default();
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_string();
                    let target = parts.next().unwrap_or_default().to_string();
                    let body =
                        String::from_utf8_lossy(&buf[header_end..header_end + content_length])
                            .to_string();

                    let req = RecordedRequest {
                        method,
                        target,
                        body,
                    };
                    let (status, resp_json) = handler(&req);
                    recorded.lock().unwrap().push(req);

                    let body_str = resp_json.to_string();
                    let raw = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_str}",
                        body_str.len()
                    );
                    let _ = stream.write_all(raw.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });

        (format!("http://{addr}"), recorded)
    }

    fn default_global() -> GlobalArgs {
        GlobalArgs {
            json: None,
            limit: None,
            verbose: false,
            debug: false,
            no_color: false,
        }
    }

    #[test]
    fn parses_bundle_upload_with_rollout_and_notes() {
        let cli = TestCli::try_parse_from([
            "test",
            "upload",
            "dist/app.aab",
            "--package-name",
            "com.example.app",
            "--track",
            "production",
            "--rollout",
            "0.15",
            "--release-note",
            "en-US=Bug fixes",
            "--release-note",
            "zh-CN=修复问题",
            "--in-app-update-priority",
            "2",
            "--commit",
        ])
        .unwrap();
        let BundleCommand::Upload(args) = cli.args.command;
        assert_eq!(args.rollout, Some(0.15));
        assert_eq!(args.notes.release_notes.len(), 2);
        assert_eq!(args.in_app_update_priority, Some(2));
        assert!(args.commit);
    }

    #[tokio::test]
    async fn bundle_upload_applies_rollout_and_release_notes_and_validates_track_requirement() {
        let dir = tempfile::tempdir().unwrap();
        let aab = dir.path().join("app-release.aab");
        std::fs::write(&aab, b"FAKE-AAB-BYTES").unwrap();

        // Rejects --rollout without --track before hitting the API.
        let err = execute_with_context(
            &GooglePlayContext::for_test("http://127.0.0.1:1"),
            &BundleArgs {
                command: BundleCommand::Upload(BundleUploadArgs {
                    path: aab.to_string_lossy().into_owned(),
                    package_name: "com.example.app".to_string(),
                    edit_id: None,
                    track: None,
                    release_name: None,
                    status: None,
                    rollout: Some(0.1),
                    in_app_update_priority: None,
                    notes: ReleaseNotesArgs::default(),
                    commit: false,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("require `--track`"), "{err}");

        let (base_url, recorded) = spawn_mock_server(|req| {
            match (req.method.as_str(), req.target.as_str()) {
                ("POST", "/androidpublisher/v3/applications/com.example.app/edits") => {
                    (200, json!({ "id": "edit-99" }))
                }
                (
                    "POST",
                    "/upload/androidpublisher/v3/applications/com.example.app/edits/edit-99/bundles?uploadType=media",
                ) => (200, json!({ "versionCode": 108 })),
                (
                    "PUT",
                    "/androidpublisher/v3/applications/com.example.app/edits/edit-99/tracks/production",
                ) => (200, serde_json::from_str(&req.body).unwrap()),
                (
                    "POST",
                    "/androidpublisher/v3/applications/com.example.app/edits/edit-99:commit",
                ) => (200, json!({ "id": "edit-99" })),
                _ => (404, json!({})),
            }
        })
        .await;

        let ctx = GooglePlayContext::for_test(base_url);
        execute_with_context(
            &ctx,
            &BundleArgs {
                command: BundleCommand::Upload(BundleUploadArgs {
                    path: aab.to_string_lossy().into_owned(),
                    package_name: "com.example.app".to_string(),
                    edit_id: None,
                    track: Some("production".to_string()),
                    release_name: Some("1.5.0 (108)".to_string()),
                    status: None,
                    rollout: Some(0.1),
                    in_app_update_priority: Some(3),
                    notes: ReleaseNotesArgs {
                        release_notes: vec![
                            "en-US=Staged rollout".to_string(),
                            "zh-CN=分阶段发布".to_string(),
                        ],
                        ..Default::default()
                    },
                    commit: true,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        let requests = recorded.lock().unwrap();
        let put = requests.iter().find(|r| r.method == "PUT").unwrap();
        let body: Value = serde_json::from_str(&put.body).unwrap();
        let release = &body["releases"][0];
        assert_eq!(release["status"], "inProgress");
        assert_eq!(release["userFraction"], 0.1);
        assert_eq!(release["inAppUpdatePriority"], 3);
        assert_eq!(release["versionCodes"][0], "108");
        assert_eq!(release["releaseNotes"][0]["language"], "en-US");
        assert_eq!(release["releaseNotes"][1]["language"], "zh-CN");
    }
}
