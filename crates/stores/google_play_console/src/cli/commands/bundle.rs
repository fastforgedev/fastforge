use crate::cli::GlobalArgs;
use crate::cli::commands::deobfuscation::{
    DeobfuscationFileType, prepare_deobfuscation_payload, upload_deobfuscation_bytes,
};
use crate::cli::commands::edit::{commit_edit, create_edit, delete_edit};
use crate::cli::commands::ensure_success;
use crate::cli::commands::track::update_track;
use crate::{GooglePlayContext, print_json, print_table};
use anyhow::{Context as _, Result, anyhow};
use clap::{Args, Subcommand};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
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
    #[arg(long = "status", default_value = "completed")]
    pub status: String,
    /// Optional ProGuard/R8 `mapping.txt` to upload alongside this bundle.
    #[arg(long = "mapping", alias = "proguard-mapping", value_name = "FILE")]
    pub mapping: Option<PathBuf>,
    /// Optional native debug symbols `.zip` (or directory) to upload alongside this bundle.
    #[arg(
        long = "native-symbols",
        alias = "debug-symbols",
        value_name = "ZIP_OR_DIR"
    )]
    pub native_symbols: Option<PathBuf>,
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
    #[serde(rename = "uploadedSymbols", skip_serializing_if = "Vec::is_empty")]
    uploaded_symbols: Vec<String>,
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

    let mapping_bytes = args
        .mapping
        .as_deref()
        .map(|path| prepare_deobfuscation_payload(path, DeobfuscationFileType::Proguard))
        .transpose()?;
    let native_bytes = args
        .native_symbols
        .as_deref()
        .map(|path| prepare_deobfuscation_payload(path, DeobfuscationFileType::NativeCode))
        .transpose()?;

    let (edit_id, created) = match &args.edit_id {
        Some(edit_id) => (edit_id.clone(), false),
        None => (create_edit(ctx, &args.package_name).await?, true),
    };

    let outcome: Result<(i64, Vec<String>)> = async {
        let version_code = upload_bundle(ctx, &args.package_name, &edit_id, &args.path).await?;
        let mut uploaded_symbols = Vec::new();

        if let Some(bytes) = mapping_bytes {
            let symbol_type = upload_deobfuscation_bytes(
                ctx,
                &args.package_name,
                &edit_id,
                version_code,
                DeobfuscationFileType::Proguard,
                bytes,
            )
            .await?;
            uploaded_symbols.push(symbol_type);
        }
        if let Some(bytes) = native_bytes {
            let symbol_type = upload_deobfuscation_bytes(
                ctx,
                &args.package_name,
                &edit_id,
                version_code,
                DeobfuscationFileType::NativeCode,
                bytes,
            )
            .await?;
            uploaded_symbols.push(symbol_type);
        }

        if let Some(track) = &args.track {
            let release_name = args
                .release_name
                .clone()
                .unwrap_or_else(|| build_release_name(&args.path, version_code));
            update_track(
                ctx,
                &args.package_name,
                &edit_id,
                track,
                &release_name,
                version_code,
                &args.status,
            )
            .await?;
        }

        if args.commit {
            commit_edit(ctx, &args.package_name, &edit_id).await?;
        }

        Ok((version_code, uploaded_symbols))
    }
    .await;

    let (version_code, uploaded_symbols) = match outcome {
        Ok(res) => res,
        Err(err) => {
            if created {
                let _ = delete_edit(ctx, &args.package_name, &edit_id).await;
            }
            return Err(err);
        }
    };

    let row = BundleUploadRow {
        package_name: args.package_name.clone(),
        edit_id,
        version_code,
        track: args.track.clone().unwrap_or_default(),
        uploaded_symbols,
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

                    let req = RecordedRequest { method, target };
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
    fn parses_bundle_upload_symbol_flags() {
        let cli = TestCli::try_parse_from([
            "test",
            "upload",
            "dist/app.aab",
            "--package-name",
            "com.example.app",
            "--mapping",
            "mapping.txt",
            "--native-symbols",
            "symbols.zip",
            "--commit",
        ])
        .unwrap();
        let BundleCommand::Upload(args) = cli.args.command;
        assert_eq!(args.mapping, Some(PathBuf::from("mapping.txt")));
        assert_eq!(args.native_symbols, Some(PathBuf::from("symbols.zip")));
    }

    #[tokio::test]
    async fn bundle_upload_uploads_mapping_and_native_symbols_in_same_edit() {
        let dir = tempfile::tempdir().unwrap();
        let aab = dir.path().join("app-release.aab");
        let mapping = dir.path().join("mapping.txt");
        let symbols_zip = dir.path().join("native-debug-symbols.zip");
        std::fs::write(&aab, b"AAB").unwrap();
        std::fs::write(&mapping, b"com.example.A -> a:\n").unwrap();
        std::fs::write(
            &symbols_zip,
            b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
        )
        .unwrap();

        let (base_url, recorded) = spawn_mock_server(|req| {
            match (req.method.as_str(), req.target.as_str()) {
                ("POST", "/androidpublisher/v3/applications/com.example.app/edits") => {
                    (200, json!({ "id": "edit-77" }))
                }
                (
                    "POST",
                    "/upload/androidpublisher/v3/applications/com.example.app/edits/edit-77/bundles?uploadType=media",
                ) => (200, json!({ "versionCode": 205 })),
                (
                    "POST",
                    "/upload/androidpublisher/v3/applications/com.example.app/edits/edit-77/apks/205/deobfuscationFiles/proguard?uploadType=media",
                ) => (200, json!({ "deobfuscationFile": { "symbolType": "proguard" } })),
                (
                    "POST",
                    "/upload/androidpublisher/v3/applications/com.example.app/edits/edit-77/apks/205/deobfuscationFiles/nativeCode?uploadType=media",
                ) => (200, json!({ "deobfuscationFile": { "symbolType": "nativeCode" } })),
                (
                    "PUT",
                    "/androidpublisher/v3/applications/com.example.app/edits/edit-77/tracks/internal",
                ) => (
                    200,
                    json!({
                        "track": "internal",
                        "releases": [{ "versionCodes": ["205"], "status": "completed", "name": "app-release" }]
                    }),
                ),
                (
                    "POST",
                    "/androidpublisher/v3/applications/com.example.app/edits/edit-77:commit",
                ) => (200, json!({ "id": "edit-77" })),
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
                    track: Some("internal".to_string()),
                    release_name: None,
                    status: "completed".to_string(),
                    mapping: Some(mapping),
                    native_symbols: Some(symbols_zip),
                    commit: true,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        let requests = recorded.lock().unwrap();
        let targets: Vec<&str> = requests.iter().map(|r| r.target.as_str()).collect();
        assert!(
            targets
                .iter()
                .any(|t| t.contains("/apks/205/deobfuscationFiles/proguard"))
        );
        assert!(
            targets
                .iter()
                .any(|t| t.contains("/apks/205/deobfuscationFiles/nativeCode"))
        );
        assert!(targets.iter().any(|t| t.ends_with("/edits/edit-77:commit")));
    }
}
