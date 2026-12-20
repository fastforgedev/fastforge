use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone)]
struct StoredObject {
    data: Vec<u8>,
    metadata: BTreeMap<String, String>,
}

struct MockS3 {
    endpoint: String,
    shutdown: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockS3 {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock S3");
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();

        let store: Arc<Mutex<BTreeMap<String, StoredObject>>> =
            Arc::new(Mutex::new(BTreeMap::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_clone = Arc::clone(&shutdown);

        let handle = thread::spawn(move || {
            while !shutdown_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let store = Arc::clone(&store);
                        thread::spawn(move || handle_req(stream, &store));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            endpoint: format!("http://{addr}"),
            shutdown,
            handle: Some(handle),
        }
    }
}

impl Drop for MockS3 {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn handle_req(mut stream: TcpStream, store: &Arc<Mutex<BTreeMap<String, StoredObject>>>) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0].to_string();
    let target = parts[1].to_string();

    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = h.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    if len > 0 && reader.read_exact(&mut body).is_err() {
        return;
    }

    let (raw_path, raw_query) = target.split_once('?').unwrap_or((&target, ""));
    let key = raw_path
        .strip_prefix("/cli-bucket/")
        .unwrap_or("")
        .to_string();

    let mut amz_meta = BTreeMap::new();
    for (k, v) in &headers {
        if let Some(mk) = k.strip_prefix("x-amz-meta-") {
            amz_meta.insert(mk.to_string(), v.clone());
        }
    }

    let mut guard = store.lock().unwrap();
    match method.as_str() {
        "HEAD" => {
            if let Some(obj) = guard.get(&key).cloned() {
                drop(guard);
                let mut rh = vec![("Content-Length".to_string(), obj.data.len().to_string())];
                for (mk, mv) in obj.metadata {
                    rh.push((format!("x-amz-meta-{mk}"), mv));
                }
                send_resp(&mut stream, "200 OK", &rh, &[]);
            } else {
                drop(guard);
                send_resp(&mut stream, "404 Not Found", &[], &[]);
            }
        }
        "PUT" => {
            guard.insert(
                key,
                StoredObject {
                    data: body,
                    metadata: amz_meta,
                },
            );
            drop(guard);
            send_resp(
                &mut stream,
                "200 OK",
                &[("ETag".to_string(), "\"cli-etag\"".to_string())],
                &[],
            );
        }
        "GET" => {
            if raw_query.contains("list-type=2") {
                let prefix = raw_query
                    .split('&')
                    .find_map(|p| p.strip_prefix("prefix="))
                    .map(percent_decode)
                    .unwrap_or_default();
                let items: Vec<(String, usize)> = guard
                    .iter()
                    .filter(|(k, _)| k.starts_with(&prefix))
                    .map(|(k, v)| (k.clone(), v.data.len()))
                    .collect();
                drop(guard);
                let mut xml = String::from(
                    r#"<?xml version="1.0" encoding="UTF-8"?><ListBucketResult><IsTruncated>false</IsTruncated>"#,
                );
                for (k, sz) in items {
                    xml.push_str(&format!(
                        "<Contents><Key>{k}</Key><Size>{sz}</Size></Contents>"
                    ));
                }
                xml.push_str("</ListBucketResult>");
                send_resp(&mut stream, "200 OK", &[], xml.as_bytes());
            } else if let Some(obj) = guard.get(&key).cloned() {
                drop(guard);
                let mut rh = Vec::new();
                for (mk, mv) in obj.metadata {
                    rh.push((format!("x-amz-meta-{mk}"), mv));
                }
                send_resp(&mut stream, "200 OK", &rh, &obj.data);
            } else {
                drop(guard);
                send_resp(&mut stream, "404 Not Found", &[], b"not found");
            }
        }
        _ => {
            drop(guard);
            send_resp(&mut stream, "405 Method Not Allowed", &[], &[]);
        }
    }
}

fn send_resp(stream: &mut TcpStream, status: &str, headers: &[(String, String)], body: &[u8]) {
    let mut resp = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
    if !headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-length"))
    {
        resp.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    for (k, v) in headers {
        resp.push_str(&format!("{k}: {v}\r\n"));
    }
    resp.push_str("\r\n");
    let _ = stream.write_all(resp.as_bytes());
    if !body.is_empty() {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex_str, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn cli_cmd(endpoint: &str, cwd: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fastforge"));
    cmd.current_dir(cwd)
        .arg("--no-version-check")
        .env("FASTFORGE_ARTIFACT_S3_ENDPOINT", endpoint)
        .env("FASTFORGE_ARTIFACT_S3_BUCKET", "cli-bucket")
        .env("FASTFORGE_ARTIFACT_S3_REGION", "us-east-1")
        .env("FASTFORGE_ARTIFACT_S3_ACCESS_KEY", "ak")
        .env("FASTFORGE_ARTIFACT_S3_SECRET_KEY", "sk")
        .env("FASTFORGE_ARTIFACT_S3_FORCE_PATH_STYLE", "true");
    cmd
}

#[test]
fn cli_artifact_upload_and_download_json_roundtrip() {
    let server = MockS3::start();
    let tmp = tempfile::tempdir().unwrap();

    fs::create_dir_all(tmp.path().join("dist")).unwrap();
    fs::write(tmp.path().join("dist/app.txt"), "hello cli").unwrap();
    fs::write(tmp.path().join("dist/skip.tmp"), "ignore me").unwrap();

    let path_file = tmp.path().join("paths.txt");
    fs::write(&path_file, "dist/**\n!dist/*.tmp\n").unwrap();

    // 1. Upload with --path-file and --json
    let up_out = cli_cmd(&server.endpoint, tmp.path())
        .args([
            "artifact",
            "upload",
            "--name",
            "cli-art",
            "--path-file",
            path_file.to_str().unwrap(),
            "--scope",
            "fastforgedev/fastforge/9001",
            "--json",
        ])
        .output()
        .expect("run fastforge artifact upload");
    assert!(
        up_out.status.success(),
        "upload failed: stderr={}",
        String::from_utf8_lossy(&up_out.stderr)
    );
    let up_json: Value = serde_json::from_slice(&up_out.stdout)
        .expect("stdout must be pure JSON when --json is set");
    assert_eq!(up_json["uploaded"], Value::Bool(true));
    assert_eq!(up_json["name"], "cli-art");
    assert_eq!(
        up_json["key"],
        "artifacts/fastforgedev/fastforge/9001/cli-art.zip"
    );
    assert_eq!(up_json["id"], up_json["key"]);
    assert!(up_json["digest"].as_str().unwrap().starts_with("sha256:"));
    assert!(up_json["size"].as_u64().unwrap() > 0);
    assert_eq!(up_json["file_count"], 1);

    // 2. Upload with 0 matching files and --if-no-files-found warn --json
    let empty_up = cli_cmd(&server.endpoint, tmp.path())
        .args([
            "artifact",
            "upload",
            "--name",
            "empty-art",
            "--path",
            "does-not-exist/**",
            "--if-no-files-found",
            "warn",
            "--scope",
            "fastforgedev/fastforge/9001",
            "--json",
        ])
        .output()
        .expect("run empty upload");
    assert!(empty_up.status.success());
    let empty_json: Value =
        serde_json::from_slice(&empty_up.stdout).expect("stdout must be pure JSON on empty upload");
    assert_eq!(empty_json["uploaded"], Value::Bool(false));
    assert_eq!(empty_json["name"], "empty-art");
    assert_eq!(empty_json["key"], "");
    assert_eq!(empty_json["id"], "");
    assert_eq!(empty_json["url"], "");
    assert_eq!(empty_json["digest"], "");
    assert_eq!(empty_json["size"], 0);
    assert_eq!(empty_json["file_count"], 0);

    // 3. Download by --name with --json
    let dl_dir = tmp.path().join("downloaded");
    let dl_out = cli_cmd(&server.endpoint, tmp.path())
        .args([
            "artifact",
            "download",
            "--name",
            "cli-art",
            "--path",
            dl_dir.to_str().unwrap(),
            "--scope",
            "fastforgedev/fastforge/9001",
            "--json",
        ])
        .output()
        .expect("run fastforge artifact download");
    assert!(
        dl_out.status.success(),
        "download failed: stderr={}",
        String::from_utf8_lossy(&dl_out.stderr)
    );
    let dl_json: Value =
        serde_json::from_slice(&dl_out.stdout).expect("stdout must be pure JSON on download");
    assert_eq!(dl_json["artifacts"].as_array().unwrap().len(), 1);
    assert_eq!(dl_json["artifacts"][0]["name"], "cli-art");
    assert_eq!(dl_json["artifacts"][0]["digest"], up_json["digest"]);
    assert_eq!(
        fs::read_to_string(dl_dir.join("app.txt")).unwrap(),
        "hello cli"
    );
    assert!(!dl_dir.join("skip.tmp").exists());

    // 4. Download by --pattern matching 0 artifacts succeeds with empty list
    let miss_dir = tmp.path().join("miss");
    let miss_out = cli_cmd(&server.endpoint, tmp.path())
        .args([
            "artifact",
            "download",
            "--pattern",
            "nope-*",
            "--path",
            miss_dir.to_str().unwrap(),
            "--scope",
            "fastforgedev/fastforge/9001",
            "--json",
        ])
        .output()
        .expect("run pattern miss download");
    assert!(miss_out.status.success());
    let miss_json: Value = serde_json::from_slice(&miss_out.stdout)
        .expect("stdout must be pure JSON on empty pattern download");
    assert_eq!(miss_json["artifacts"].as_array().unwrap().len(), 0);
}
