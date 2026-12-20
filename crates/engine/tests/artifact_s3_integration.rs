use fastforge_engine::artifact::{
    ArtifactError, DownloadOptions, IfNoFilesFound, UploadOptions, download_artifact,
    upload_artifact,
};
use fastforge_engine::s3::{S3Client, S3Config};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug)]
struct StoredObject {
    data: Vec<u8>,
    metadata: BTreeMap<String, String>,
    etag: String,
}

struct InProgressUpload {
    key: String,
    metadata: BTreeMap<String, String>,
    parts: BTreeMap<u32, Vec<u8>>,
}

#[derive(Default)]
struct MockS3State {
    objects: BTreeMap<String, StoredObject>,
    multipart_uploads: HashMap<String, InProgressUpload>,
    aborted_uploads: Vec<String>,
    next_upload_seq: usize,
    list_page_size: usize,
    fail_next_requests_503: usize,
    fail_part_number_400: Option<u32>,
}

struct MockS3Server {
    endpoint: String,
    state: Arc<Mutex<MockS3State>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockS3Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock S3");
        let addr = listener.local_addr().unwrap();
        listener
            .set_nonblocking(true)
            .expect("set nonblocking listener");

        let state = Arc::new(Mutex::new(MockS3State {
            list_page_size: 2,
            ..Default::default()
        }));
        let shutdown = Arc::new(AtomicBool::new(false));

        let state_clone = Arc::clone(&state);
        let shutdown_clone = Arc::clone(&shutdown);
        let handle = thread::spawn(move || {
            while !shutdown_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let state = Arc::clone(&state_clone);
                        thread::spawn(move || {
                            handle_connection(stream, &state);
                        });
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
            state,
            shutdown,
            handle: Some(handle),
        }
    }

    fn client(&self) -> S3Client {
        let config = S3Config {
            endpoint: self.endpoint.clone(),
            region: "us-east-1".to_string(),
            access_key: "test-ak".to_string(),
            secret_key: "test-sk".to_string(),
            session_token: Some("test-session".to_string()),
            bucket: "test-bucket".to_string(),
            key_prefix: Some("artifacts".to_string()),
            public_base_url: None,
            force_path_style: true,
        };
        S3Client::new(config)
            .unwrap()
            .with_base_retry_delay(Duration::from_millis(10))
    }
}

impl Drop for MockS3Server {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

static ETAG_COUNTER: AtomicUsize = AtomicUsize::new(1);

fn handle_connection(mut stream: TcpStream, state: &Arc<Mutex<MockS3State>>) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0].to_string();
    let target = parts[1].to_string();

    let mut headers: HashMap<String, String> = HashMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_length: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body).is_err() {
        return;
    }

    let (raw_path, raw_query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target.as_str(), ""),
    };
    let query = parse_query(raw_query);
    let key = raw_path
        .strip_prefix("/test-bucket/")
        .map(percent_decode)
        .unwrap_or_default();

    let mut amz_meta = BTreeMap::new();
    for (k, v) in &headers {
        if let Some(mk) = k.strip_prefix("x-amz-meta-") {
            amz_meta.insert(mk.to_string(), v.clone());
        }
    }

    let mut guard = state.lock().unwrap();
    if guard.fail_next_requests_503 > 0 {
        guard.fail_next_requests_503 -= 1;
        drop(guard);
        write_response(
            &mut stream,
            "503 Service Unavailable",
            &[],
            b"<Error><Message>SlowDown</Message></Error>",
        );
        return;
    }

    match method.as_str() {
        "HEAD" => {
            if let Some(obj) = guard.objects.get(&key).cloned() {
                drop(guard);
                let mut resp_headers = vec![
                    ("Content-Length".to_string(), obj.data.len().to_string()),
                    ("ETag".to_string(), format!("\"{}\"", obj.etag)),
                ];
                for (mk, mv) in obj.metadata {
                    resp_headers.push((format!("x-amz-meta-{mk}"), mv));
                }
                write_response(&mut stream, "200 OK", &resp_headers, &[]);
            } else {
                drop(guard);
                write_response(&mut stream, "404 Not Found", &[], &[]);
            }
        }
        "GET" => {
            if query.get("list-type").map(String::as_str) == Some("2") {
                let prefix = query.get("prefix").cloned().unwrap_or_default();
                let start_idx: usize = query
                    .get("continuation-token")
                    .and_then(|t| t.parse().ok())
                    .unwrap_or(0);
                let page_size = guard.list_page_size.max(1);
                let matched: Vec<(String, StoredObject)> = guard
                    .objects
                    .iter()
                    .filter(|(k, _)| k.starts_with(&prefix))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                drop(guard);

                let slice = if start_idx < matched.len() {
                    let end = (start_idx + page_size).min(matched.len());
                    (&matched[start_idx..end], end < matched.len(), end)
                } else {
                    (&[][..], false, start_idx)
                };

                let mut xml = String::from(
                    r#"<?xml version="1.0" encoding="UTF-8"?><ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">"#,
                );
                xml.push_str(&format!(
                    "<IsTruncated>{}</IsTruncated>",
                    if slice.1 { "true" } else { "false" }
                ));
                if slice.1 {
                    xml.push_str(&format!(
                        "<NextContinuationToken>{}</NextContinuationToken>",
                        slice.2
                    ));
                }
                for (k, obj) in slice.0 {
                    xml.push_str(&format!(
                        "<Contents><Key>{}</Key><Size>{}</Size><ETag>&quot;{}&quot;</ETag></Contents>",
                        k,
                        obj.data.len(),
                        obj.etag
                    ));
                }
                xml.push_str("</ListBucketResult>");
                write_response(
                    &mut stream,
                    "200 OK",
                    &[("Content-Type".to_string(), "application/xml".to_string())],
                    xml.as_bytes(),
                );
            } else if let Some(obj) = guard.objects.get(&key).cloned() {
                drop(guard);
                let mut resp_headers = vec![("ETag".to_string(), format!("\"{}\"", obj.etag))];
                for (mk, mv) in obj.metadata {
                    resp_headers.push((format!("x-amz-meta-{mk}"), mv));
                }
                write_response(&mut stream, "200 OK", &resp_headers, &obj.data);
            } else {
                drop(guard);
                write_response(
                    &mut stream,
                    "404 Not Found",
                    &[],
                    b"<Error><Code>NoSuchKey</Code><Message>Not found</Message></Error>",
                );
            }
        }
        "POST" => {
            if query.contains_key("uploads") {
                guard.next_upload_seq += 1;
                let upload_id = format!("upload-{}", guard.next_upload_seq);
                guard.multipart_uploads.insert(
                    upload_id.clone(),
                    InProgressUpload {
                        key,
                        metadata: amz_meta,
                        parts: BTreeMap::new(),
                    },
                );
                drop(guard);
                let xml = format!(
                    "<InitiateMultipartUploadResult><UploadId>{upload_id}</UploadId></InitiateMultipartUploadResult>"
                );
                write_response(
                    &mut stream,
                    "200 OK",
                    &[("Content-Type".to_string(), "application/xml".to_string())],
                    xml.as_bytes(),
                );
            } else if let Some(upload_id) = query.get("uploadId") {
                if let Some(upload) = guard.multipart_uploads.remove(upload_id) {
                    let mut combined = Vec::new();
                    for (_, chunk) in upload.parts {
                        combined.extend_from_slice(&chunk);
                    }
                    let etag = format!("mp-etag-{}", ETAG_COUNTER.fetch_add(1, Ordering::Relaxed));
                    guard.objects.insert(
                        upload.key,
                        StoredObject {
                            data: combined,
                            metadata: upload.metadata,
                            etag: etag.clone(),
                        },
                    );
                    drop(guard);
                    let xml = format!(
                        "<CompleteMultipartUploadResult><ETag>&quot;{etag}&quot;</ETag></CompleteMultipartUploadResult>"
                    );
                    write_response(
                        &mut stream,
                        "200 OK",
                        &[("Content-Type".to_string(), "application/xml".to_string())],
                        xml.as_bytes(),
                    );
                } else {
                    drop(guard);
                    write_response(&mut stream, "404 Not Found", &[], b"unknown uploadId");
                }
            } else {
                drop(guard);
                write_response(&mut stream, "400 Bad Request", &[], b"unsupported POST");
            }
        }
        "PUT" => {
            if let (Some(upload_id), Some(part_num_str)) =
                (query.get("uploadId"), query.get("partNumber"))
            {
                let part_num: u32 = part_num_str.parse().unwrap_or(0);
                if guard.fail_part_number_400 == Some(part_num) {
                    drop(guard);
                    write_response(
                        &mut stream,
                        "400 Bad Request",
                        &[],
                        b"<Error><Message>Injected part failure</Message></Error>",
                    );
                    return;
                }
                if let Some(upload) = guard.multipart_uploads.get_mut(upload_id) {
                    upload.parts.insert(part_num, body);
                    drop(guard);
                    let etag = format!("part-{part_num}-etag");
                    write_response(
                        &mut stream,
                        "200 OK",
                        &[("ETag".to_string(), format!("\"{etag}\""))],
                        &[],
                    );
                } else {
                    drop(guard);
                    write_response(&mut stream, "404 Not Found", &[], b"unknown uploadId");
                }
            } else {
                let etag = format!("etag-{}", ETAG_COUNTER.fetch_add(1, Ordering::Relaxed));
                guard.objects.insert(
                    key,
                    StoredObject {
                        data: body,
                        metadata: amz_meta,
                        etag: etag.clone(),
                    },
                );
                drop(guard);
                write_response(
                    &mut stream,
                    "200 OK",
                    &[("ETag".to_string(), format!("\"{etag}\""))],
                    &[],
                );
            }
        }
        "DELETE" => {
            if let Some(upload_id) = query.get("uploadId") {
                guard.multipart_uploads.remove(upload_id);
                guard.aborted_uploads.push(upload_id.clone());
                drop(guard);
                write_response(&mut stream, "204 No Content", &[], &[]);
            } else {
                drop(guard);
                write_response(&mut stream, "204 No Content", &[], &[]);
            }
        }
        _ => {
            drop(guard);
            write_response(&mut stream, "405 Method Not Allowed", &[], &[]);
        }
    }
}

fn write_response(stream: &mut TcpStream, status: &str, headers: &[(String, String)], body: &[u8]) {
    let mut resp = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
    let has_cl = headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-length"));
    if !has_cl {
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

fn parse_query(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if raw.is_empty() {
        return map;
    }
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(pair), String::new()),
        };
        map.insert(k, v);
    }
    map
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

#[test]
fn upload_overwrite_false_rejects_and_overwrite_true_replaces() {
    let server = MockS3Server::start();
    let client = server.client();
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("hello.txt");
    fs::write(&src, "v1").unwrap();

    let first = upload_artifact(
        &client,
        &UploadOptions {
            name: "my-art".to_string(),
            paths: vec!["hello.txt".to_string()],
            if_no_files_found: IfNoFilesFound::Error,
            compression_level: 6,
            overwrite: false,
            include_hidden_files: false,
            retention_days: Some(7),
            scope: "owner/repo/100".to_string(),
            base_dir: Some(tmp.path().to_path_buf()),
        },
    )
    .unwrap();
    assert!(first.uploaded);
    assert_eq!(first.key, "artifacts/owner/repo/100/my-art.zip");
    assert_eq!(first.id, first.key);
    assert!(first.digest.starts_with("sha256:"));
    assert_eq!(first.file_count, 1);

    // Second upload with overwrite=false must fail with AlreadyExists
    fs::write(&src, "v2").unwrap();
    let err = upload_artifact(
        &client,
        &UploadOptions {
            name: "my-art".to_string(),
            paths: vec!["hello.txt".to_string()],
            if_no_files_found: IfNoFilesFound::Error,
            compression_level: 6,
            overwrite: false,
            include_hidden_files: false,
            retention_days: None,
            scope: "owner/repo/100".to_string(),
            base_dir: Some(tmp.path().to_path_buf()),
        },
    )
    .unwrap_err();
    assert!(matches!(err, ArtifactError::AlreadyExists { .. }));

    // Upload with overwrite=true replaces the artifact
    let second = upload_artifact(
        &client,
        &UploadOptions {
            name: "my-art".to_string(),
            paths: vec!["hello.txt".to_string()],
            if_no_files_found: IfNoFilesFound::Error,
            compression_level: 6,
            overwrite: true,
            include_hidden_files: false,
            retention_days: None,
            scope: "owner/repo/100".to_string(),
            base_dir: Some(tmp.path().to_path_buf()),
        },
    )
    .unwrap();
    assert!(second.uploaded);
    assert_ne!(first.digest, second.digest);

    // Download and verify replaced contents
    let out_dir = tmp.path().join("downloaded");
    let dl = download_artifact(
        &client,
        &DownloadOptions {
            name: Some("my-art".to_string()),
            path: out_dir.clone(),
            pattern: None,
            merge_multiple: false,
            scope: "owner/repo/100".to_string(),
        },
    )
    .unwrap();
    assert_eq!(dl.artifacts.len(), 1);
    assert_eq!(dl.artifacts[0].digest, second.digest);
    assert_eq!(fs::read_to_string(out_dir.join("hello.txt")).unwrap(), "v2");
}

#[test]
fn multipart_upload_and_download_roundtrip() {
    let server = MockS3Server::start();
    // Force multipart upload with a small threshold & part size
    let client = server
        .client()
        .with_multipart_threshold(512)
        .with_min_part_size(512);

    let tmp = tempfile::tempdir().unwrap();
    // Uncompressible-ish payload stored at level 0 so zip is > 2 KiB (multiple parts)
    let payload: Vec<u8> = (0..4096u32).map(|i| ((i * 31 + 7) % 251) as u8).collect();
    fs::write(tmp.path().join("blob.bin"), &payload).unwrap();

    let up = upload_artifact(
        &client,
        &UploadOptions {
            name: "big-blob".to_string(),
            paths: vec!["blob.bin".to_string()],
            if_no_files_found: IfNoFilesFound::Error,
            compression_level: 0,
            overwrite: false,
            include_hidden_files: false,
            retention_days: None,
            scope: "owner/repo/200".to_string(),
            base_dir: Some(tmp.path().to_path_buf()),
        },
    )
    .unwrap();
    assert!(up.uploaded);
    assert!(up.size >= 4096);

    let out_dir = tmp.path().join("out");
    let dl = download_artifact(
        &client,
        &DownloadOptions {
            name: Some("big-blob".to_string()),
            path: out_dir.clone(),
            pattern: None,
            merge_multiple: false,
            scope: "owner/repo/200".to_string(),
        },
    )
    .unwrap();
    assert_eq!(dl.artifacts.len(), 1);
    assert_eq!(dl.artifacts[0].digest, up.digest);
    assert_eq!(fs::read(out_dir.join("blob.bin")).unwrap(), payload);
}

#[test]
fn multipart_upload_aborts_on_part_failure() {
    let server = MockS3Server::start();
    server.state.lock().unwrap().fail_part_number_400 = Some(2);
    let client = server
        .client()
        .with_multipart_threshold(256)
        .with_min_part_size(256);

    let tmp = tempfile::tempdir().unwrap();
    let payload = vec![42u8; 1024];
    fs::write(tmp.path().join("data.bin"), &payload).unwrap();

    let err = upload_artifact(
        &client,
        &UploadOptions {
            name: "will-abort".to_string(),
            paths: vec!["data.bin".to_string()],
            if_no_files_found: IfNoFilesFound::Error,
            compression_level: 0,
            overwrite: false,
            include_hidden_files: false,
            retention_days: None,
            scope: "owner/repo/201".to_string(),
            base_dir: Some(tmp.path().to_path_buf()),
        },
    )
    .unwrap_err();
    assert!(matches!(err, ArtifactError::S3(_)));
    let guard = server.state.lock().unwrap();
    assert_eq!(guard.aborted_uploads.len(), 1);
    assert!(guard.multipart_uploads.is_empty());
}

#[test]
fn retry_recovers_from_transient_503() {
    let server = MockS3Server::start();
    server.state.lock().unwrap().fail_next_requests_503 = 2;
    let client = server.client();

    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("retry.txt"), "ok").unwrap();

    let up = upload_artifact(
        &client,
        &UploadOptions {
            name: "retry-art".to_string(),
            paths: vec!["retry.txt".to_string()],
            if_no_files_found: IfNoFilesFound::Error,
            compression_level: 6,
            overwrite: true,
            include_hidden_files: false,
            retention_days: None,
            scope: "owner/repo/202".to_string(),
            base_dir: Some(tmp.path().to_path_buf()),
        },
    )
    .unwrap();
    assert!(up.uploaded);
}

#[test]
fn download_pattern_and_merge_multiple_with_pagination() {
    let server = MockS3Server::start();
    let client = server.client();
    let tmp = tempfile::tempdir().unwrap();

    // Upload 3 artifacts so ListObjectsV2 (page_size=2) must paginate
    for (name, file, content) in [
        ("macos-dmg", "app.dmg", "dmg-data"),
        ("macos-pkg", "app.pkg", "pkg-data"),
        ("linux-deb", "app.deb", "deb-data"),
    ] {
        let dir = tmp.path().join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(file), content).unwrap();
        upload_artifact(
            &client,
            &UploadOptions {
                name: name.to_string(),
                paths: vec![file.to_string()],
                if_no_files_found: IfNoFilesFound::Error,
                compression_level: 6,
                overwrite: false,
                include_hidden_files: false,
                retention_days: None,
                scope: "owner/repo/300".to_string(),
                base_dir: Some(dir),
            },
        )
        .unwrap();
    }

    // merge_multiple = false -> extracts into <path>/<artifact_name>/
    let separate_dir = tmp.path().join("separate");
    let dl_sep = download_artifact(
        &client,
        &DownloadOptions {
            name: None,
            path: separate_dir.clone(),
            pattern: Some("macos-*".to_string()),
            merge_multiple: false,
            scope: "owner/repo/300".to_string(),
        },
    )
    .unwrap();
    let names: Vec<_> = dl_sep.artifacts.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, vec!["macos-dmg", "macos-pkg"]);
    assert_eq!(
        fs::read_to_string(separate_dir.join("macos-dmg/app.dmg")).unwrap(),
        "dmg-data"
    );
    assert_eq!(
        fs::read_to_string(separate_dir.join("macos-pkg/app.pkg")).unwrap(),
        "pkg-data"
    );

    // merge_multiple = true -> extracts all directly into <path>/
    let merged_dir = tmp.path().join("merged");
    let dl_merged = download_artifact(
        &client,
        &DownloadOptions {
            name: None,
            path: merged_dir.clone(),
            pattern: Some("macos-*".to_string()),
            merge_multiple: true,
            scope: "owner/repo/300".to_string(),
        },
    )
    .unwrap();
    assert_eq!(dl_merged.artifacts.len(), 2);
    assert_eq!(
        fs::read_to_string(merged_dir.join("app.dmg")).unwrap(),
        "dmg-data"
    );
    assert_eq!(
        fs::read_to_string(merged_dir.join("app.pkg")).unwrap(),
        "pkg-data"
    );

    // Download all (no name, no pattern) gets all 3 across pages
    let all_dir = tmp.path().join("all");
    let dl_all = download_artifact(
        &client,
        &DownloadOptions {
            name: None,
            path: all_dir,
            pattern: None,
            merge_multiple: false,
            scope: "owner/repo/300".to_string(),
        },
    )
    .unwrap();
    assert_eq!(dl_all.artifacts.len(), 3);

    // Pattern matching 0 artifacts succeeds with empty list
    let empty_dir = tmp.path().join("empty");
    let dl_empty = download_artifact(
        &client,
        &DownloadOptions {
            name: None,
            path: empty_dir,
            pattern: Some("windows-*".to_string()),
            merge_multiple: false,
            scope: "owner/repo/300".to_string(),
        },
    )
    .unwrap();
    assert!(dl_empty.artifacts.is_empty());

    // Explicit --name not found returns error
    let err = download_artifact(
        &client,
        &DownloadOptions {
            name: Some("does-not-exist".to_string()),
            path: tmp.path().join("missing"),
            pattern: None,
            merge_multiple: false,
            scope: "owner/repo/300".to_string(),
        },
    )
    .unwrap_err();
    assert!(matches!(err, ArtifactError::NotFound { .. }));
}

#[test]
fn upload_if_no_files_found_behaviors() {
    let server = MockS3Server::start();
    let client = server.client();
    let tmp = tempfile::tempdir().unwrap();

    for mode in [IfNoFilesFound::Warn, IfNoFilesFound::Ignore] {
        let res = upload_artifact(
            &client,
            &UploadOptions {
                name: "empty".to_string(),
                paths: vec!["does-not-exist/**".to_string()],
                if_no_files_found: mode,
                compression_level: 6,
                overwrite: false,
                include_hidden_files: false,
                retention_days: None,
                scope: "owner/repo/400".to_string(),
                base_dir: Some(tmp.path().to_path_buf()),
            },
        )
        .unwrap();
        assert!(!res.uploaded);
        assert_eq!(res.key, "");
        assert_eq!(res.id, "");
        assert_eq!(res.url, "");
        assert_eq!(res.digest, "");
        assert_eq!(res.size, 0);
        assert_eq!(res.file_count, 0);
    }

    let err = upload_artifact(
        &client,
        &UploadOptions {
            name: "empty".to_string(),
            paths: vec!["does-not-exist/**".to_string()],
            if_no_files_found: IfNoFilesFound::Error,
            compression_level: 6,
            overwrite: false,
            include_hidden_files: false,
            retention_days: None,
            scope: "owner/repo/400".to_string(),
            base_dir: Some(tmp.path().to_path_buf()),
        },
    )
    .unwrap_err();
    assert!(matches!(err, ArtifactError::NoFilesFound(_)));
}

#[test]
fn download_detects_sha256_corruption() {
    let server = MockS3Server::start();
    let client = server.client();
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("check.txt"), "integrity").unwrap();

    let up = upload_artifact(
        &client,
        &UploadOptions {
            name: "integrity".to_string(),
            paths: vec!["check.txt".to_string()],
            if_no_files_found: IfNoFilesFound::Error,
            compression_level: 6,
            overwrite: false,
            include_hidden_files: false,
            retention_days: None,
            scope: "owner/repo/500".to_string(),
            base_dir: Some(tmp.path().to_path_buf()),
        },
    )
    .unwrap();

    // Corrupt a byte in stored object without changing metadata
    {
        let mut guard = server.state.lock().unwrap();
        let obj = guard.objects.get_mut(&up.key).unwrap();
        obj.data[0] ^= 0xff;
    }

    let err = download_artifact(
        &client,
        &DownloadOptions {
            name: Some("integrity".to_string()),
            path: tmp.path().join("out"),
            pattern: None,
            merge_multiple: false,
            scope: "owner/repo/500".to_string(),
        },
    )
    .unwrap_err();
    assert!(matches!(err, ArtifactError::DigestMismatch { .. }));
}
