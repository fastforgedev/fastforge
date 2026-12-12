use clap::Parser;
use fastforge_microsoft_store::auth::{MicrosoftStoreAuth, MicrosoftStoreCredentials};
use fastforge_microsoft_store::cli::commands::{
    app::{AppArgs, AppCommand, AppViewArgs},
    catalog::{pull as catalog_pull, push as catalog_push},
    flight::{
        FlightArgs, FlightCommand, FlightCreateArgs, FlightListArgs, FlightSubmissionArgs,
        FlightSubmissionCommand, FlightSubmissionUploadArgs,
    },
    rollout::{RolloutArgs, RolloutCommand, RolloutTargetArgs, RolloutUpdateArgs},
    submission::{SubmissionArgs, SubmissionCommand, SubmissionUploadArgs},
};
use fastforge_microsoft_store::cli::{GlobalArgs, MicrosoftStoreArgs, MicrosoftStoreCommand};
use fastforge_microsoft_store::context::MicrosoftStoreContext;
use fastforge_microsoft_store::upload::{
    ZipEntry, build_submission_zip, upload_zip_to_blob_with_options,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zip::ZipArchive;

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

type Handler = Box<dyn Fn(&RecordedRequest, &str) -> (u16, String, Vec<u8>) + Send + Sync>;

struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl MockServer {
    async fn start(handler: Handler) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");
        let base_clone = base_url.clone();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_clone = Arc::clone(&requests);
        let handler = Arc::new(handler);

        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let requests = Arc::clone(&requests_clone);
                let handler = Arc::clone(&handler);
                let base = base_clone.clone();
                tokio::spawn(async move {
                    if let Some(req) = read_http_request(&mut socket).await {
                        let (status, content_type, body) = handler(&req, &base);
                        requests.lock().unwrap().push(req);
                        let reason = match status {
                            200 => "OK",
                            201 => "Created",
                            202 => "Accepted",
                            204 => "No Content",
                            400 => "Bad Request",
                            404 => "Not Found",
                            409 => "Conflict",
                            _ => "Status",
                        };
                        let header = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(&body).await;
                    }
                });
            }
        });

        Self {
            base_url,
            requests,
            handle,
        }
    }

    fn recorded(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn read_http_request(socket: &mut tokio::net::TcpStream) -> Option<RecordedRequest> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = socket.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_header_end(&buf) {
            header_end = pos;
            break;
        }
    }

    let header_bytes = &buf[..header_end];
    let header_str = String::from_utf8_lossy(header_bytes);
    let mut lines = header_str.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut headers = HashMap::new();
    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }

    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < content_length {
        let n = socket.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);

    Some(RecordedRequest {
        method,
        path,
        headers,
        body,
    })
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

async fn make_context(base_url: &str) -> MicrosoftStoreContext {
    let auth = MicrosoftStoreAuth::new(MicrosoftStoreCredentials {
        tenant_id: "tenant-1".to_string(),
        client_id: "client-1".to_string(),
        client_secret: "secret-1".to_string(),
        token_endpoint: Some(format!("{base_url}/oauth2/token")),
    })
    .unwrap();
    MicrosoftStoreContext::new_with_base(auth, base_url)
        .await
        .unwrap()
}

#[tokio::test]
async fn lists_paginated_apps_and_uploads_submission_end_to_end() {
    let status_counter = Arc::new(Mutex::new(0usize));
    let status_counter_clone = Arc::clone(&status_counter);

    let server = MockServer::start(Box::new(move |req, base| {
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/oauth2/token") => {
                let form = String::from_utf8_lossy(&req.body);
                assert!(form.contains("grant_type=client_credentials"));
                assert!(form.contains("client_id=client-1"));
                (
                    200,
                    "application/json".into(),
                    br#"{"access_token":"tok-123"}"#.to_vec(),
                )
            }
            ("GET", "/v1.0/my/applications") => {
                assert_eq!(
                    req.headers.get("authorization").map(String::as_str),
                    Some("Bearer tok-123")
                );
                let body = json!({
                    "value": [{"id": "9APP001", "primaryName": "App One"}],
                    "@nextLink": format!("{base}/v1.0/my/applications?page=2")
                });
                (200, "application/json".into(), body.to_string().into_bytes())
            }
            ("GET", "/v1.0/my/applications?page=2") => {
                let body = json!({
                    "value": [{"id": "9APP002", "primaryName": "App Two"}]
                });
                (200, "application/json".into(), body.to_string().into_bytes())
            }
            ("GET", "/v1.0/my/applications/9APP001") => {
                let body = json!({
                    "id": "9APP001",
                    "primaryName": "App One",
                    "pendingApplicationSubmission": {"id": "sub-old"}
                });
                (200, "application/json".into(), body.to_string().into_bytes())
            }
            ("DELETE", "/v1.0/my/applications/9APP001/submissions/sub-old") => {
                (200, "application/json".into(), Vec::new())
            }
            ("POST", "/v1.0/my/applications/9APP001/submissions") => {
                let body = json!({
                    "id": "sub-new",
                    "status": "PendingCommit",
                    "fileUploadUrl": format!("{base}/blob/sub-new?sig=abc"),
                    "applicationPackages": [
                        {"fileName": "v1.msix", "fileStatus": "Uploaded"}
                    ],
                    "listings": {
                        "en-us": {"baseListing": {"title": "App One", "releaseNotes": "v1"}}
                    },
                    "pricing": {"priceId": "Free"}
                });
                (201, "application/json".into(), body.to_string().into_bytes())
            }
            ("PUT", "/v1.0/my/applications/9APP001/submissions/sub-new") => {
                let parsed: Value = serde_json::from_slice(&req.body).unwrap();
                assert_eq!(parsed["pricing"]["priceId"], "Free");
                assert_eq!(parsed["applicationPackages"][0]["fileStatus"], "PendingDelete");
                assert_eq!(parsed["applicationPackages"][1]["fileName"], "v2.msix");
                assert_eq!(parsed["applicationPackages"][1]["fileStatus"], "PendingUpload");
                assert_eq!(
                    parsed["listings"]["en-us"]["baseListing"]["releaseNotes"],
                    "v2 notes"
                );
                assert_eq!(
                    parsed["packageDeliveryOptions"]["packageRollout"]["packageRolloutPercentage"],
                    15.0
                );
                (200, "application/json".into(), req.body.clone())
            }
            ("PUT", "/blob/sub-new?sig=abc") => {
                assert_eq!(
                    req.headers.get("x-ms-blob-type").map(String::as_str),
                    Some("BlockBlob")
                );
                // Azure SAS upload must NOT carry Partner Center Bearer token.
                assert!(!req.headers.contains_key("authorization"));
                let cursor = std::io::Cursor::new(&req.body);
                let mut zip = ZipArchive::new(cursor).unwrap();
                let mut content = Vec::new();
                zip.by_name("v2.msix")
                    .unwrap()
                    .read_to_end(&mut content)
                    .unwrap();
                assert_eq!(content, b"msix-v2-bytes");
                (201, "application/octet-stream".into(), Vec::new())
            }
            ("POST", "/v1.0/my/applications/9APP001/submissions/sub-new/commit") => {
                (202, "application/json".into(), Vec::new())
            }
            ("GET", "/v1.0/my/applications/9APP001/submissions/sub-new/status") => {
                let mut count = status_counter_clone.lock().unwrap();
                *count += 1;
                let body = json!({"id": "sub-new", "status": "Published"});
                (200, "application/json".into(), body.to_string().into_bytes())
            }
            ("POST", "/v1.0/my/applications/9APP001/submissions/sub-new/updatepackagerolloutpercentage?percentage=50.0") => {
                let body = json!({
                    "isPackageRollout": true,
                    "packageRolloutPercentage": 50.0,
                    "packageRolloutStatus": "PackageRolloutInProgress"
                });
                (200, "application/json".into(), body.to_string().into_bytes())
            }
            ("POST", "/v1.0/my/applications/9APP001/submissions/sub-new/finalizepackagerollout") => {
                let body = json!({
                    "isPackageRollout": true,
                    "packageRolloutPercentage": 100.0,
                    "packageRolloutStatus": "PackageRolloutCompleted"
                });
                (200, "application/json".into(), body.to_string().into_bytes())
            }
            other => panic!("unexpected request: {other:?}"),
        }
    }))
    .await;

    let ctx = make_context(&server.base_url).await;
    let apps = ctx.client.list_applications(None).await.unwrap();
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].id, "9APP001");
    assert_eq!(apps[1].id, "9APP002");

    // Exercise CLI commands through execute_with_context
    let global = GlobalArgs::default();
    fastforge_microsoft_store::cli::commands::app::execute_with_context(
        &AppArgs {
            command: AppCommand::View(AppViewArgs {
                app_id: "9APP001".to_string(),
            }),
        },
        &global,
        &ctx,
    )
    .await
    .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("v2.msix");
    std::fs::write(&pkg, b"msix-v2-bytes").unwrap();

    fastforge_microsoft_store::cli::commands::submission::execute_with_context(
        &SubmissionArgs {
            command: SubmissionCommand::Upload(SubmissionUploadArgs {
                packages: vec![pkg],
                app: "9APP001".to_string(),
                submission_id: None,
                replace_pending: true,
                keep_existing_packages: false,
                release_notes: Some("v2 notes".to_string()),
                rollout_percentage: Some(15.0),
                commit: true,
                wait: true,
                timeout: "10s".to_string(),
            }),
        },
        &global,
        &ctx,
    )
    .await
    .unwrap();

    fastforge_microsoft_store::cli::commands::rollout::execute_with_context(
        &RolloutArgs {
            command: RolloutCommand::Update(RolloutUpdateArgs {
                app: "9APP001".to_string(),
                submission_id: "sub-new".to_string(),
                percentage: 50.0,
            }),
        },
        &global,
        &ctx,
    )
    .await
    .unwrap();

    fastforge_microsoft_store::cli::commands::rollout::execute_with_context(
        &RolloutArgs {
            command: RolloutCommand::Finalize(RolloutTargetArgs {
                app: "9APP001".to_string(),
                submission_id: "sub-new".to_string(),
            }),
        },
        &global,
        &ctx,
    )
    .await
    .unwrap();

    assert_eq!(*status_counter.lock().unwrap(), 1);
}

#[tokio::test]
async fn uploads_large_zip_using_azure_put_block_and_block_list() {
    let blocks: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let blocks_srv = Arc::clone(&blocks);
    let blocklist_xml: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let xml_srv = Arc::clone(&blocklist_xml);

    let server = MockServer::start(Box::new(move |req, _base| {
        if req.method == "PUT" && req.path.contains("comp=block&") {
            blocks_srv.lock().unwrap().push(req.body.clone());
            (201, "application/octet-stream".into(), Vec::new())
        } else if req.method == "PUT" && req.path.contains("comp=blocklist") {
            *xml_srv.lock().unwrap() = String::from_utf8_lossy(&req.body).to_string();
            (201, "application/xml".into(), Vec::new())
        } else {
            panic!("unexpected blob request: {} {}", req.method, req.path);
        }
    }))
    .await;

    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("big.msix");
    std::fs::write(&pkg, vec![0x5Au8; 2500]).unwrap();
    let zip_file = build_submission_zip(&[ZipEntry {
        archive_name: "big.msix".to_string(),
        source_path: pkg,
    }])
    .unwrap();
    let zip_bytes = std::fs::read(zip_file.path()).unwrap();

    let mut progress = Vec::new();
    let sas_url = format!("{}/container/blob.zip?sv=2020&sig=xyz", server.base_url);
    upload_zip_to_blob_with_options(
        &reqwest::Client::new(),
        &sas_url,
        zip_file.path(),
        512,  // force chunking
        1000, // 1000-byte blocks
        Some(&mut |sent, total| progress.push((sent, total))),
    )
    .await
    .unwrap();

    let reassembled: Vec<u8> = blocks.lock().unwrap().iter().flatten().copied().collect();
    assert_eq!(reassembled, zip_bytes);
    assert!(blocks.lock().unwrap().len() >= 3);
    assert!(blocklist_xml.lock().unwrap().contains("<BlockList>"));
    assert_eq!(
        progress.last().copied(),
        Some((zip_bytes.len() as u64, zip_bytes.len() as u64))
    );
}

#[tokio::test]
async fn manages_flights_and_flight_submissions() {
    let server = MockServer::start(Box::new(|req, base| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/oauth2/token") => (
            200,
            "application/json".into(),
            br#"{"access_token":"tok-flight"}"#.to_vec(),
        ),
        ("GET", "/v1.0/my/applications/9APP001/listflights") => (
            200,
            "application/json".into(),
            json!({"value": [{"flightId": "flt-1", "friendlyName": "Beta", "groupIds": ["grp-1"]}]}).to_string().into_bytes(),
        ),
        ("POST", "/v1.0/my/applications/9APP001/flights") => (
            201,
            "application/json".into(),
            json!({"flightId": "flt-2", "friendlyName": "Canary", "groupIds": ["grp-2"]}).to_string().into_bytes(),
        ),
        ("GET", "/v1.0/my/applications/9APP001/flights/flt-2") => (
            200,
            "application/json".into(),
            json!({"flightId": "flt-2", "friendlyName": "Canary", "groupIds": ["grp-2"]}).to_string().into_bytes(),
        ),
        ("POST", "/v1.0/my/applications/9APP001/flights/flt-2/submissions") => (
            201,
            "application/json".into(),
            json!({
                "id": "fsub-1",
                "status": "PendingCommit",
                "fileUploadUrl": format!("{base}/blob/fsub-1?sig=1"),
                "flightPackages": []
            })
            .to_string()
            .into_bytes(),
        ),
        ("PUT", "/v1.0/my/applications/9APP001/flights/flt-2/submissions/fsub-1") => {
            (200, "application/json".into(), req.body.clone())
        }
        ("PUT", "/blob/fsub-1?sig=1") => (201, "application/octet-stream".into(), Vec::new()),
        ("POST", "/v1.0/my/applications/9APP001/flights/flt-2/submissions/fsub-1/commit") => {
            (202, "application/json".into(), Vec::new())
        }
        ("GET", "/v1.0/my/applications/9APP001/flights/flt-2/submissions/fsub-1/status") => (
            200,
            "application/json".into(),
            json!({"id": "fsub-1", "status": "Published"})
                .to_string()
                .into_bytes(),
        ),
        other => panic!("unexpected flight request: {other:?}"),
    }))
    .await;

    let ctx = make_context(&server.base_url).await;
    let global = GlobalArgs::default();

    fastforge_microsoft_store::cli::commands::flight::execute_with_context(
        &FlightArgs {
            command: FlightCommand::List(FlightListArgs {
                app: "9APP001".to_string(),
            }),
        },
        &global,
        &ctx,
    )
    .await
    .unwrap();

    fastforge_microsoft_store::cli::commands::flight::execute_with_context(
        &FlightArgs {
            command: FlightCommand::Create(FlightCreateArgs {
                app: "9APP001".to_string(),
                friendly_name: "Canary".to_string(),
                group_ids: vec!["grp-2".to_string()],
                rank_higher_than: None,
            }),
        },
        &global,
        &ctx,
    )
    .await
    .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("canary.msix");
    std::fs::write(&pkg, b"canary-msix").unwrap();

    fastforge_microsoft_store::cli::commands::flight::execute_with_context(
        &FlightArgs {
            command: FlightCommand::Submission(FlightSubmissionArgs {
                command: FlightSubmissionCommand::Upload(FlightSubmissionUploadArgs {
                    packages: vec![pkg],
                    app: "9APP001".to_string(),
                    flight: "flt-2".to_string(),
                    submission_id: None,
                    replace_pending: false,
                    keep_existing_packages: false,
                    commit: true,
                    wait: true,
                    timeout: "10s".to_string(),
                }),
            }),
        },
        &global,
        &ctx,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn pulls_and_pushes_catalog_atomically_with_dry_run_support() {
    let server = MockServer::start(Box::new(|req, base| {
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/oauth2/token") => (
                200,
                "application/json".into(),
                br#"{"access_token":"tok-cat"}"#.to_vec(),
            ),
            ("GET", "/v1.0/my/applications/9APP001") => (
                200,
                "application/json".into(),
                json!({
                    "id": "9APP001",
                    "primaryName": "Catalog App",
                    "packageFamilyName": "Example.CatalogApp_abc",
                    "lastPublishedApplicationSubmission": {"id": "sub-pub"}
                })
                .to_string()
                .into_bytes(),
            ),
            ("GET", "/v1.0/my/applications/9APP001/submissions/sub-pub") => (
                200,
                "application/json".into(),
                json!({
                    "id": "sub-pub",
                    "status": "Published",
                    "listings": {
                        "en-us": {
                            "baseListing": {
                                "title": "Catalog App",
                                "description": "Old description",
                                "features": ["Fast"],
                                "images": [{
                                    "id": "img-1",
                                    "fileName": format!("{base}/cdn/shot1.png"),
                                    "fileStatus": "Uploaded",
                                    "imageType": "Screenshot"
                                }]
                            }
                        }
                    }
                })
                .to_string()
                .into_bytes(),
            ),
            ("GET", "/cdn/shot1.png") => (200, "image/png".into(), b"PNGDATA".to_vec()),
            ("POST", "/v1.0/my/applications/9APP001/submissions") => (
                201,
                "application/json".into(),
                json!({
                    "id": "sub-draft",
                    "status": "PendingCommit",
                    "fileUploadUrl": format!("{base}/blob/cat?sig=1"),
                    "listings": {
                        "en-us": {
                            "baseListing": {
                                "title": "Catalog App",
                                "description": "Old description",
                                "features": ["Fast"],
                                "images": [{
                                    "id": "img-1",
                                    "fileName": format!("{base}/cdn/shot1.png"),
                                    "fileStatus": "Uploaded",
                                    "imageType": "Screenshot"
                                }]
                            }
                        }
                    }
                })
                .to_string()
                .into_bytes(),
            ),
            ("PUT", "/v1.0/my/applications/9APP001/submissions/sub-draft") => {
                let parsed: Value = serde_json::from_slice(&req.body).unwrap();
                assert_eq!(
                    parsed["listings"]["en-us"]["baseListing"]["description"],
                    "Updated description"
                );
                let images = parsed["listings"]["en-us"]["baseListing"]["images"]
                    .as_array()
                    .unwrap();
                assert_eq!(images[0]["fileStatus"], "PendingDelete");
                assert_eq!(images[1]["fileStatus"], "PendingUpload");
                assert_eq!(images[1]["imageType"], "Screenshot");
                (200, "application/json".into(), req.body.clone())
            }
            ("PUT", "/blob/cat?sig=1") => {
                let cursor = std::io::Cursor::new(&req.body);
                let zip = ZipArchive::new(cursor).unwrap();
                assert_eq!(zip.len(), 1);
                (201, "application/octet-stream".into(), Vec::new())
            }
            ("POST", "/v1.0/my/applications/9APP001/submissions/sub-draft/commit") => {
                (202, "application/json".into(), Vec::new())
            }
            other => panic!("unexpected catalog request: {other:?}"),
        }
    }))
    .await;

    let ctx = make_context(&server.base_url).await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap().to_string();

    // Seed a stale file that must be removed by atomic pull replacement.
    let stale_file = dir.path().join("9APP001").join("stale.txt");
    std::fs::create_dir_all(stale_file.parent().unwrap()).unwrap();
    std::fs::write(&stale_file, "stale").unwrap();

    catalog_pull::execute_with_context(
        &catalog_pull::PullArgs {
            app: "9APP001".to_string(),
            submission_id: None,
            output: Some(root.clone()),
        },
        &ctx,
    )
    .await
    .unwrap();

    assert!(!stale_file.exists(), "atomic pull must remove stale files");
    let en_listing_path = dir.path().join("9APP001/listings/en-us.yaml");
    assert!(en_listing_path.is_file());
    let pulled_img = dir
        .path()
        .join("9APP001/images/en-us/desktop_screenshots/001_img-1.png");
    assert_eq!(std::fs::read(&pulled_img).unwrap(), b"PNGDATA");

    // Edit listing locally
    let updated_yaml = std::fs::read_to_string(&en_listing_path)
        .unwrap()
        .replace("Old description", "Updated description");
    std::fs::write(&en_listing_path, updated_yaml).unwrap();

    // Dry run must NOT invoke POST /submissions or PUT
    let global = GlobalArgs::default();
    catalog_push::execute_with_context(
        &catalog_push::PushArgs {
            app: "9APP001".to_string(),
            input: Some(root.clone()),
            submission_id: None,
            replace_pending: false,
            commit: true,
            dry_run: true,
        },
        &global,
        &ctx,
    )
    .await
    .unwrap();
    assert!(
        !server
            .recorded()
            .iter()
            .any(|r| r.method == "POST" && r.path.ends_with("/submissions")),
        "dry-run must not create a submission"
    );

    // Live push with commit
    catalog_push::execute_with_context(
        &catalog_push::PushArgs {
            app: "9APP001".to_string(),
            input: Some(root),
            submission_id: None,
            replace_pending: false,
            commit: true,
            dry_run: false,
        },
        &global,
        &ctx,
    )
    .await
    .unwrap();
    assert!(
        server
            .recorded()
            .iter()
            .any(|r| r.method == "POST" && r.path.ends_with("/sub-draft/commit"))
    );
}

#[derive(Parser)]
struct TestCli {
    #[command(flatten)]
    msstore: MicrosoftStoreArgs,
}

#[test]
fn parses_all_msstore_subcommands() {
    let parsed = TestCli::parse_from(["test", "app", "list", "--json", "id,primaryName"]);
    assert!(matches!(
        parsed.msstore.command,
        MicrosoftStoreCommand::App(_)
    ));
    assert_eq!(
        parsed.msstore.global.json.as_deref(),
        Some("id,primaryName")
    );

    let parsed = TestCli::parse_from([
        "test",
        "submission",
        "upload",
        "app.msix",
        "--app",
        "9APP001",
        "--replace-pending",
        "--commit",
        "--wait",
        "--timeout",
        "20m",
    ]);
    assert!(matches!(
        parsed.msstore.command,
        MicrosoftStoreCommand::Submission(_)
    ));

    let parsed = TestCli::parse_from([
        "test",
        "rollout",
        "update",
        "--app",
        "9APP001",
        "sub-1",
        "--percentage",
        "25",
    ]);
    assert!(matches!(
        parsed.msstore.command,
        MicrosoftStoreCommand::Rollout(_)
    ));

    let parsed = TestCli::parse_from([
        "test",
        "flight",
        "submission",
        "commit",
        "--app",
        "9APP001",
        "--flight",
        "flt-1",
        "fsub-1",
    ]);
    assert!(matches!(
        parsed.msstore.command,
        MicrosoftStoreCommand::Flight(_)
    ));

    let parsed = TestCli::parse_from(["test", "catalog", "push", "--app", "9APP001", "--dry-run"]);
    assert!(matches!(
        parsed.msstore.command,
        MicrosoftStoreCommand::Catalog(_)
    ));

    let parsed = TestCli::parse_from(["test", "api", "get", "/v1.0/my/applications"]);
    assert!(matches!(
        parsed.msstore.command,
        MicrosoftStoreCommand::Api(_)
    ));
}
