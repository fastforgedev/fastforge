use crate::cli::GlobalArgs;
use crate::cli::commands::edit::{commit_edit, create_edit, delete_edit};
use crate::cli::commands::ensure_success;
use crate::{GooglePlayContext, print_json, print_table};
use anyhow::{Context as _, Result, anyhow};
use clap::{Args, Subcommand};
use serde::Serialize;
use serde_json::Value;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

#[derive(Args, Debug)]
pub struct DeobfuscationArgs {
    #[command(subcommand)]
    pub command: DeobfuscationCommand,
}

#[derive(Subcommand, Debug)]
pub enum DeobfuscationCommand {
    #[command(about = "Upload a ProGuard/R8 mapping file or native debug symbols archive")]
    Upload(DeobfuscationUploadArgs),
}

#[derive(Args, Debug)]
pub struct DeobfuscationUploadArgs {
    /// Path to ProGuard/R8 `mapping.txt`, native debug symbols `.zip`, or a native symbols directory.
    #[arg(value_name = "FILE_OR_DIR")]
    pub path: PathBuf,
    #[arg(long = "package-name")]
    pub package_name: String,
    /// Target APK/AAB version code on Google Play.
    #[arg(long = "version-code")]
    pub version_code: i64,
    /// Symbol type: `proguard` (alias `mapping`) or `nativeCode` (aliases `native`, `native-code`). Auto-inferred from file/directory if omitted.
    #[arg(long = "type")]
    pub file_type: Option<String>,
    /// Optional edit ID; creates a new edit if omitted.
    #[arg(long = "edit-id")]
    pub edit_id: Option<String>,
    /// Commit the edit after uploading.
    #[arg(long = "commit", default_value_t = false)]
    pub commit: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeobfuscationFileType {
    Proguard,
    NativeCode,
}

impl DeobfuscationFileType {
    pub fn as_api_str(self) -> &'static str {
        match self {
            Self::Proguard => "proguard",
            Self::NativeCode => "nativeCode",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value.trim() {
            "proguard" | "mapping" => Ok(Self::Proguard),
            "nativeCode" | "native" | "native-code" | "native_code" => Ok(Self::NativeCode),
            other => Err(anyhow!(
                "unsupported deobfuscation file type `{other}`; expected `proguard` or `nativeCode`"
            )),
        }
    }

    pub fn resolve(explicit: Option<&str>, path: &Path) -> Result<Self> {
        if let Some(value) = explicit {
            return Self::parse(value);
        }
        if path.is_dir() {
            return Ok(Self::NativeCode);
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        match ext.as_deref() {
            Some("txt" | "map") => Ok(Self::Proguard),
            Some("zip") => Ok(Self::NativeCode),
            _ => Err(anyhow!(
                "cannot infer deobfuscation file type from `{}`; pass `--type proguard` or `--type nativeCode`",
                path.display()
            )),
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct DeobfuscationUploadRow {
    #[serde(rename = "packageName")]
    pub package_name: String,
    #[serde(rename = "editId")]
    pub edit_id: String,
    #[serde(rename = "versionCode")]
    pub version_code: i64,
    #[serde(rename = "symbolType")]
    pub symbol_type: String,
    pub file: String,
    #[serde(rename = "sizeBytes")]
    pub size_bytes: usize,
    pub committed: bool,
}

pub async fn execute(args: &DeobfuscationArgs, global: &GlobalArgs) -> Result<()> {
    let ctx = GooglePlayContext::from_env().await?;
    execute_with_context(&ctx, args, global).await
}

pub(crate) async fn execute_with_context(
    ctx: &GooglePlayContext,
    args: &DeobfuscationArgs,
    global: &GlobalArgs,
) -> Result<()> {
    match &args.command {
        DeobfuscationCommand::Upload(args) => upload_command(ctx, args, global).await,
    }
}

async fn upload_command(
    ctx: &GooglePlayContext,
    args: &DeobfuscationUploadArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let file_type = DeobfuscationFileType::resolve(args.file_type.as_deref(), &args.path)?;
    let payload = prepare_deobfuscation_payload(&args.path, file_type)?;
    let size_bytes = payload.len();

    let (edit_id, created) = match args.edit_id.as_deref() {
        Some(edit_id) => (edit_id.to_string(), false),
        None => (create_edit(ctx, &args.package_name).await?, true),
    };

    let outcome: Result<String> = async {
        let symbol_type = upload_deobfuscation_bytes(
            ctx,
            &args.package_name,
            &edit_id,
            args.version_code,
            file_type,
            payload,
        )
        .await?;
        if args.commit {
            commit_edit(ctx, &args.package_name, &edit_id).await?;
        }
        Ok(symbol_type)
    }
    .await;

    let symbol_type = match outcome {
        Ok(symbol_type) => symbol_type,
        Err(err) => {
            if created {
                let _ = delete_edit(ctx, &args.package_name, &edit_id).await;
            }
            return Err(err);
        }
    };

    let row = DeobfuscationUploadRow {
        package_name: args.package_name.clone(),
        edit_id,
        version_code: args.version_code,
        symbol_type,
        file: args.path.display().to_string(),
        size_bytes,
        committed: args.commit,
    };
    print_deobfuscation_upload(row, global)
}

/// Validates and reads (or zips, for native symbol directories) a deobfuscation payload.
pub fn prepare_deobfuscation_payload(
    path: &Path,
    file_type: DeobfuscationFileType,
) -> Result<Vec<u8>> {
    if !path.exists() {
        return Err(anyhow!(
            "deobfuscation file does not exist: {}",
            path.display()
        ));
    }

    match file_type {
        DeobfuscationFileType::Proguard => {
            if !path.is_file() {
                return Err(anyhow!(
                    "ProGuard mapping path must be a regular file: {}",
                    path.display()
                ));
            }
            let bytes = std::fs::read(path)
                .with_context(|| format!("failed to read ProGuard mapping: {}", path.display()))?;
            if bytes.is_empty() {
                return Err(anyhow!(
                    "ProGuard mapping file is empty: {}",
                    path.display()
                ));
            }
            Ok(bytes)
        }
        DeobfuscationFileType::NativeCode => {
            if path.is_dir() {
                return zip_directory_to_bytes(path);
            }
            if !path.is_file() {
                return Err(anyhow!(
                    "native symbols path must be a .zip file or directory: {}",
                    path.display()
                ));
            }
            let is_zip = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
            if !is_zip {
                return Err(anyhow!(
                    "native debug symbols file must have a `.zip` extension (or pass a directory): {}",
                    path.display()
                ));
            }
            let bytes = std::fs::read(path).with_context(|| {
                format!(
                    "failed to read native debug symbols archive: {}",
                    path.display()
                )
            })?;
            if bytes.is_empty() {
                return Err(anyhow!(
                    "native debug symbols archive is empty: {}",
                    path.display()
                ));
            }
            Ok(bytes)
        }
    }
}

pub async fn upload_deobfuscation_bytes(
    ctx: &GooglePlayContext,
    package_name: &str,
    edit_id: &str,
    version_code: i64,
    file_type: DeobfuscationFileType,
    bytes: Vec<u8>,
) -> Result<String> {
    let api_type = file_type.as_api_str();
    let response = ctx
        .http
        .post(ctx.upload_url(&format!(
            "/applications/{package_name}/edits/{edit_id}/apks/{version_code}/deobfuscationFiles/{api_type}?uploadType=media"
        )))
        .header("content-type", "application/octet-stream")
        .body(bytes)
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    Ok(value
        .pointer("/deobfuscationFile/symbolType")
        .and_then(Value::as_str)
        .unwrap_or(api_type)
        .to_string())
}

fn zip_directory_to_bytes(dir: &Path) -> Result<Vec<u8>> {
    let mut files = Vec::new();
    collect_files_recursive(dir, dir, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));
    if files.is_empty() {
        return Err(anyhow!(
            "native debug symbols directory contains no files: {}",
            dir.display()
        ));
    }

    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (relative_name, full_path) in files {
        writer
            .start_file(&relative_name, options)
            .with_context(|| format!("failed to add `{relative_name}` to native symbols zip"))?;
        let data = std::fs::read(&full_path)
            .with_context(|| format!("failed to read symbol file: {}", full_path.display()))?;
        writer.write_all(&data).with_context(|| {
            format!("failed to write `{relative_name}` into native symbols zip")
        })?;
    }
    let cursor = writer
        .finish()
        .context("failed to finalize native debug symbols zip archive")?;
    Ok(cursor.into_inner())
}

fn collect_files_recursive(
    root: &Path,
    current: &Path,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<()> {
    let mut entries = std::fs::read_dir(current)
        .with_context(|| format!("failed to read directory: {}", current.display()))?
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("failed to enumerate directory: {}", current.display()))?;
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let path = entry.path();
        let file_name = entry.file_name();
        if file_name.to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect_files_recursive(root, &path, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .with_context(|| format!("failed to strip prefix from {}", path.display()))?;
            let rel_posix = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push((rel_posix, path));
        }
    }
    Ok(())
}

fn print_deobfuscation_upload(row: DeobfuscationUploadRow, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(&row, global.json.as_deref());
    }
    print_table(
        &[
            "PACKAGE_NAME",
            "EDIT_ID",
            "VERSION_CODE",
            "SYMBOL_TYPE",
            "COMMITTED",
        ],
        &[vec![
            row.package_name,
            row.edit_id,
            row.version_code.to_string(),
            row.symbol_type,
            row.committed.to_string(),
        ]],
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use serde_json::json;
    use std::io::Read;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use zip::ZipArchive;

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        args: DeobfuscationArgs,
    }

    #[derive(Debug, Clone)]
    struct RecordedRequest {
        method: String,
        target: String,
        content_type: String,
        body: Vec<u8>,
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
                    let content_type = headers_str
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-type") {
                                Some(v.trim().to_string())
                            } else {
                                None
                            }
                        })
                        .unwrap_or_default();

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
                    let body = buf[header_end..header_end + content_length].to_vec();

                    let req = RecordedRequest {
                        method,
                        target,
                        content_type,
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
    fn parses_upload_args_and_infers_symbol_types() {
        let cli = TestCli::try_parse_from([
            "test",
            "upload",
            "build/mapping.txt",
            "--package-name",
            "com.example.app",
            "--version-code",
            "42",
            "--commit",
        ])
        .unwrap();
        let DeobfuscationCommand::Upload(args) = cli.args.command;
        assert_eq!(args.version_code, 42);
        assert!(args.commit);

        assert_eq!(
            DeobfuscationFileType::resolve(None, Path::new("mapping.txt")).unwrap(),
            DeobfuscationFileType::Proguard
        );
        assert_eq!(
            DeobfuscationFileType::resolve(None, Path::new("symbols.zip")).unwrap(),
            DeobfuscationFileType::NativeCode
        );
        assert_eq!(
            DeobfuscationFileType::parse("mapping").unwrap(),
            DeobfuscationFileType::Proguard
        );
        assert_eq!(
            DeobfuscationFileType::parse("native-code").unwrap(),
            DeobfuscationFileType::NativeCode
        );
        assert!(DeobfuscationFileType::parse("dsym").is_err());
    }

    #[test]
    fn zips_native_symbols_directory_with_posix_paths() {
        let dir = tempfile::tempdir().unwrap();
        let arm64 = dir.path().join("arm64-v8a");
        std::fs::create_dir_all(&arm64).unwrap();
        std::fs::write(arm64.join("libapp.so.sym"), b"SYM-DATA").unwrap();
        std::fs::write(dir.path().join(".DS_Store"), b"ignored").unwrap();

        let bytes =
            prepare_deobfuscation_payload(dir.path(), DeobfuscationFileType::NativeCode).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        assert_eq!(archive.len(), 1);
        let mut entry = archive.by_name("arm64-v8a/libapp.so.sym").unwrap();
        let mut content = Vec::new();
        entry.read_to_end(&mut content).unwrap();
        assert_eq!(content, b"SYM-DATA");
    }

    #[tokio::test]
    async fn uploads_proguard_and_native_symbols_and_cleans_up_ephemeral_edit_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let mapping = dir.path().join("mapping.txt");
        std::fs::write(&mapping, b"com.example.A -> a:\n").unwrap();
        let symbols_dir = dir.path().join("native-syms");
        std::fs::create_dir_all(symbols_dir.join("arm64-v8a")).unwrap();
        std::fs::write(symbols_dir.join("arm64-v8a").join("libfoo.so"), b"ELF").unwrap();

        let (base_url, recorded) = spawn_mock_server(|req| {
            match (req.method.as_str(), req.target.as_str()) {
                ("POST", "/androidpublisher/v3/applications/com.example.app/edits") => {
                    (200, json!({ "id": "edit-5" }))
                }
                ("POST", "/androidpublisher/v3/applications/com.example.app/edits/edit-5:commit") => {
                    (200, json!({ "id": "edit-5" }))
                }
                ("DELETE", "/androidpublisher/v3/applications/com.example.app/edits/edit-5") => {
                    (204, json!({}))
                }
                (
                    "POST",
                    "/upload/androidpublisher/v3/applications/com.example.app/edits/edit-5/apks/42/deobfuscationFiles/proguard?uploadType=media",
                ) => (200, json!({ "deobfuscationFile": { "symbolType": "proguard" } })),
                (
                    "POST",
                    "/upload/androidpublisher/v3/applications/com.example.app/edits/edit-5/apks/42/deobfuscationFiles/nativeCode?uploadType=media",
                ) => (200, json!({ "deobfuscationFile": { "symbolType": "nativeCode" } })),
                (
                    "POST",
                    "/upload/androidpublisher/v3/applications/com.example.app/edits/edit-5/apks/999/deobfuscationFiles/proguard?uploadType=media",
                ) => (
                    404,
                    json!({ "error": { "message": "APK version code 999 not found" } }),
                ),
                _ => (404, json!({})),
            }
        })
        .await;

        let ctx = GooglePlayContext::for_test(base_url);

        // 1. Upload ProGuard mapping.txt
        execute_with_context(
            &ctx,
            &DeobfuscationArgs {
                command: DeobfuscationCommand::Upload(DeobfuscationUploadArgs {
                    path: mapping.clone(),
                    package_name: "com.example.app".to_string(),
                    version_code: 42,
                    file_type: None,
                    edit_id: None,
                    commit: true,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        // 2. Upload native symbols directory (auto-zipped)
        execute_with_context(
            &ctx,
            &DeobfuscationArgs {
                command: DeobfuscationCommand::Upload(DeobfuscationUploadArgs {
                    path: symbols_dir,
                    package_name: "com.example.app".to_string(),
                    version_code: 42,
                    file_type: None,
                    edit_id: Some("edit-5".to_string()),
                    commit: false,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        // 3. Failure deletes ephemeral edit and surfaces structured Google Play error message
        let err = execute_with_context(
            &ctx,
            &DeobfuscationArgs {
                command: DeobfuscationCommand::Upload(DeobfuscationUploadArgs {
                    path: mapping,
                    package_name: "com.example.app".to_string(),
                    version_code: 999,
                    file_type: Some("proguard".to_string()),
                    edit_id: None,
                    commit: true,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("APK version code 999 not found"), "{err}");

        let requests = recorded.lock().unwrap();
        let pg = requests
            .iter()
            .find(|r| r.target.contains("/apks/42/deobfuscationFiles/proguard"))
            .unwrap();
        assert_eq!(pg.content_type, "application/octet-stream");
        assert_eq!(pg.body, b"com.example.A -> a:\n");

        let native = requests
            .iter()
            .find(|r| r.target.contains("/apks/42/deobfuscationFiles/nativeCode"))
            .unwrap();
        assert_eq!(native.content_type, "application/octet-stream");
        assert_eq!(&native.body[0..2], b"PK");

        assert!(requests.iter().any(|r| {
            r.method == "DELETE"
                && r.target == "/androidpublisher/v3/applications/com.example.app/edits/edit-5"
        }));
    }
}
