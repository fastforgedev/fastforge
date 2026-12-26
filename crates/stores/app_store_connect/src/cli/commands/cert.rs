use crate::cli::GlobalArgs;
use crate::cli::commands::{decode_base64_content, ensure_success, sanitize_filename_stem};
use crate::{AppStoreConnectContext, print_json, print_table};
use anyhow::{Context as _, Result, anyhow};
use clap::{Args, Subcommand};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub const CERTIFICATE_TYPES: [&str; 18] = [
    "IOS_DEVELOPMENT",
    "IOS_DISTRIBUTION",
    "MAC_APP_DISTRIBUTION",
    "MAC_INSTALLER_DISTRIBUTION",
    "MAC_APP_DEVELOPMENT",
    "DEVELOPER_ID_KEXT",
    "DEVELOPER_ID_KEXT_G2",
    "DEVELOPER_ID_APPLICATION",
    "DEVELOPER_ID_APPLICATION_G2",
    "DEVELOPMENT",
    "DISTRIBUTION",
    "PASS_TYPE_ID",
    "PASS_TYPE_ID_WITH_NFC",
    "APPLE_PAY",
    "APPLE_PAY_MERCHANT_IDENTITY",
    "APPLE_PAY_PSP_IDENTITY",
    "APPLE_PAY_RSA",
    "IDENTITY_ACCESS",
];

#[derive(Args, Debug)]
pub struct CertArgs {
    #[command(subcommand)]
    pub command: CertCommand,
}

#[derive(Subcommand, Debug)]
pub enum CertCommand {
    #[command(about = "List signing certificates")]
    List(CertListArgs),
    #[command(about = "View a signing certificate")]
    View(CertViewArgs),
    #[command(about = "Download a signing certificate (.cer)")]
    Download(CertDownloadArgs),
    #[command(about = "Create a signing certificate from a CSR")]
    Create(CertCreateArgs),
    #[command(about = "Revoke a signing certificate", alias = "delete")]
    Revoke(CertRevokeArgs),
}

#[derive(Args, Debug)]
pub struct CertListArgs {
    /// Filter by App Store Connect certificate type (for example `DISTRIBUTION` or `IOS_DISTRIBUTION`).
    #[arg(long = "type", value_parser = CERTIFICATE_TYPES)]
    pub certificate_type: Option<String>,
    /// Filter by certificate display name.
    #[arg(long = "display-name")]
    pub display_name: Option<String>,
    /// Filter by certificate serial number.
    #[arg(long = "serial")]
    pub serial_number: Option<String>,
}

#[derive(Args, Debug)]
pub struct CertViewArgs {
    #[arg(value_name = "CERT_ID")]
    pub certificate_id: String,
}

#[derive(Args, Debug)]
pub struct CertDownloadArgs {
    #[arg(value_name = "CERT_ID")]
    pub certificate_id: String,
    /// Output `.cer` file path or directory (defaults to `<CERT_ID>.cer` in the current directory).
    #[arg(long = "output", short = 'o')]
    pub output: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct CertCreateArgs {
    /// App Store Connect certificate type (for example `DISTRIBUTION`, `DEVELOPMENT`, `IOS_DISTRIBUTION`).
    #[arg(long = "type", value_parser = CERTIFICATE_TYPES)]
    pub certificate_type: String,
    /// Path to a PEM-encoded Certificate Signing Request (`.csr`).
    #[arg(long = "csr")]
    pub csr: PathBuf,
    /// Optional `.cer` output file path or directory to save the created certificate.
    #[arg(long = "output", short = 'o')]
    pub output: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct CertRevokeArgs {
    #[arg(value_name = "CERT_ID")]
    pub certificate_id: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct CertificateRow {
    pub id: String,
    pub name: String,
    #[serde(rename = "certificateType")]
    pub certificate_type: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
    pub platform: String,
    #[serde(rename = "serialNumber")]
    pub serial_number: String,
    #[serde(rename = "expirationDate")]
    pub expiration_date: String,
    #[serde(skip_serializing)]
    pub certificate_content: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct CertificateDownloadRow {
    pub id: String,
    pub name: String,
    #[serde(rename = "certificateType")]
    pub certificate_type: String,
    #[serde(rename = "serialNumber")]
    pub serial_number: String,
    #[serde(rename = "expirationDate")]
    pub expiration_date: String,
    #[serde(rename = "outputPath")]
    pub output_path: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
struct CertificateRevokeRow {
    id: String,
    revoked: bool,
}

pub async fn execute(args: &CertArgs, global: &GlobalArgs) -> Result<()> {
    let ctx = AppStoreConnectContext::from_env()?;
    execute_with_context(&ctx, args, global).await
}

pub(crate) async fn execute_with_context(
    ctx: &AppStoreConnectContext,
    args: &CertArgs,
    global: &GlobalArgs,
) -> Result<()> {
    match &args.command {
        CertCommand::List(args) => list_command(ctx, args, global).await,
        CertCommand::View(args) => view_command(ctx, args, global).await,
        CertCommand::Download(args) => download_command(ctx, args, global).await,
        CertCommand::Create(args) => create_command(ctx, args, global).await,
        CertCommand::Revoke(args) => revoke_command(ctx, args, global).await,
    }
}

async fn list_command(
    ctx: &AppStoreConnectContext,
    args: &CertListArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let certs = list_certificates(
        ctx,
        args.certificate_type.as_deref(),
        args.display_name.as_deref(),
        args.serial_number.as_deref(),
        global.limit,
        global.paginate,
    )
    .await?;
    print_certificates(certs, global)
}

async fn view_command(
    ctx: &AppStoreConnectContext,
    args: &CertViewArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let cert = get_certificate(ctx, &args.certificate_id).await?;
    print_certificates(vec![cert], global)
}

async fn download_command(
    ctx: &AppStoreConnectContext,
    args: &CertDownloadArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let cert = get_certificate(ctx, &args.certificate_id).await?;
    let output_path = write_certificate_file(&cert, args.output.as_deref())?;
    let row = CertificateDownloadRow {
        id: cert.id,
        name: cert.name,
        certificate_type: cert.certificate_type,
        serial_number: cert.serial_number,
        expiration_date: cert.expiration_date,
        output_path: output_path.display().to_string(),
    };
    if global.json.is_some() {
        return print_json(&row, global.json.as_deref());
    }
    println!(
        "Downloaded certificate {} ({}) to {}",
        row.id, row.certificate_type, row.output_path
    );
    Ok(())
}

async fn create_command(
    ctx: &AppStoreConnectContext,
    args: &CertCreateArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let csr_content = std::fs::read_to_string(&args.csr)
        .with_context(|| format!("failed to read CSR file: {}", args.csr.display()))?;
    let csr_content = csr_content.trim();
    if csr_content.is_empty() {
        return Err(anyhow!("CSR file is empty: {}", args.csr.display()));
    }

    let cert = create_certificate(ctx, &args.certificate_type, csr_content).await?;
    if let Some(output) = args.output.as_deref() {
        let output_path = write_certificate_file(&cert, Some(output))?;
        let row = CertificateDownloadRow {
            id: cert.id,
            name: cert.name,
            certificate_type: cert.certificate_type,
            serial_number: cert.serial_number,
            expiration_date: cert.expiration_date,
            output_path: output_path.display().to_string(),
        };
        if global.json.is_some() {
            return print_json(&row, global.json.as_deref());
        }
        println!(
            "Created certificate {} ({}) and saved to {}",
            row.id, row.certificate_type, row.output_path
        );
        return Ok(());
    }

    print_certificates(vec![cert], global)
}

async fn revoke_command(
    ctx: &AppStoreConnectContext,
    args: &CertRevokeArgs,
    global: &GlobalArgs,
) -> Result<()> {
    revoke_certificate(ctx, &args.certificate_id).await?;
    if global.json.is_some() {
        return print_json(
            &CertificateRevokeRow {
                id: args.certificate_id.clone(),
                revoked: true,
            },
            global.json.as_deref(),
        );
    }
    println!("Revoked certificate {}", args.certificate_id);
    Ok(())
}

pub async fn list_certificates(
    ctx: &AppStoreConnectContext,
    certificate_type: Option<&str>,
    display_name: Option<&str>,
    serial_number: Option<&str>,
    limit: Option<i64>,
    paginate: bool,
) -> Result<Vec<CertificateRow>> {
    let mut query: Vec<(&str, String)> = Vec::new();
    if let Some(certificate_type) = certificate_type {
        query.push(("filter[certificateType]", certificate_type.to_string()));
    }
    if let Some(display_name) = display_name {
        query.push(("filter[displayName]", display_name.to_string()));
    }
    if let Some(serial_number) = serial_number {
        query.push(("filter[serialNumber]", serial_number.to_string()));
    }
    if let Some(limit) = limit {
        query.push(("limit", limit.to_string()));
    }

    let mut certs = Vec::new();
    let mut next_url: Option<String> = None;
    loop {
        let response = if let Some(url) = next_url.take() {
            ctx.http.get(url).send().await?
        } else {
            ctx.http
                .get(ctx.url("/v1/certificates"))
                .query(&query)
                .send()
                .await?
        };
        let value: Value = ensure_success(response).await?.json().await?;
        let page = value
            .get("data")
            .and_then(Value::as_array)
            .unwrap_or(&Vec::new())
            .iter()
            .map(certificate_row)
            .collect::<Result<Vec<_>>>()?;
        certs.extend(page);

        if !paginate {
            break;
        }
        next_url = value
            .pointer("/links/next")
            .and_then(Value::as_str)
            .map(str::to_string);
        if next_url.is_none() {
            break;
        }
    }

    Ok(certs)
}

pub async fn get_certificate(
    ctx: &AppStoreConnectContext,
    certificate_id: &str,
) -> Result<CertificateRow> {
    let response = ctx
        .http
        .get(ctx.url(&format!("/v1/certificates/{certificate_id}")))
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    certificate_row(
        value
            .get("data")
            .ok_or_else(|| anyhow!("missing certificate data for `{certificate_id}`"))?,
    )
}

pub async fn create_certificate(
    ctx: &AppStoreConnectContext,
    certificate_type: &str,
    csr_content: &str,
) -> Result<CertificateRow> {
    let body = json!({
        "data": {
            "type": "certificates",
            "attributes": {
                "certificateType": certificate_type,
                "csrContent": csr_content,
            }
        }
    });
    let response = ctx
        .http
        .post(ctx.url("/v1/certificates"))
        .json(&body)
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    certificate_row(
        value
            .get("data")
            .ok_or_else(|| anyhow!("missing created certificate data"))?,
    )
}

pub async fn revoke_certificate(ctx: &AppStoreConnectContext, certificate_id: &str) -> Result<()> {
    let response = ctx
        .http
        .delete(ctx.url(&format!("/v1/certificates/{certificate_id}")))
        .send()
        .await?;
    ensure_success(response).await?;
    Ok(())
}

pub fn write_certificate_file(cert: &CertificateRow, output: Option<&Path>) -> Result<PathBuf> {
    let der_bytes = decode_base64_content(&cert.certificate_content, "certificate")?;
    let stem = sanitize_filename_stem(&cert.id, "certificate");
    let default_name = format!("{stem}.cer");

    let target = match output {
        Some(path) if path.is_dir() => path.join(&default_name),
        Some(path) => path.to_path_buf(),
        None => PathBuf::from(&default_name),
    };

    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory: {}", parent.display()))?;
    }
    std::fs::write(&target, &der_bytes)
        .with_context(|| format!("failed to write certificate file: {}", target.display()))?;
    Ok(target)
}

fn print_certificates(certs: Vec<CertificateRow>, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(&certs, global.json.as_deref());
    }
    let rows = certs
        .into_iter()
        .map(|cert| {
            vec![
                cert.id,
                cert.name,
                cert.certificate_type,
                cert.platform,
                cert.serial_number,
                cert.expiration_date,
            ]
        })
        .collect::<Vec<_>>();
    print_table(
        &["ID", "NAME", "TYPE", "PLATFORM", "SERIAL", "EXPIRES"],
        &rows,
    );
    Ok(())
}

fn certificate_row(value: &Value) -> Result<CertificateRow> {
    let attrs = value
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("missing certificate attributes"))?;
    Ok(CertificateRow {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        name: attr_string(attrs, "name"),
        certificate_type: attr_string(attrs, "certificateType"),
        display_name: attr_string(attrs, "displayName"),
        platform: attr_string(attrs, "platform"),
        serial_number: attr_string(attrs, "serialNumber"),
        expiration_date: attr_string(attrs, "expirationDate"),
        certificate_content: attr_string(attrs, "certificateContent"),
    })
}

fn attr_string(attrs: &Map<String, Value>, key: &str) -> String {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use clap::Parser;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        args: CertArgs,
    }

    #[derive(Debug, Clone)]
    struct RecordedRequest {
        method: String,
        target: String,
        body: String,
    }

    struct MockResponse {
        status: u16,
        body: String,
    }

    impl MockResponse {
        fn json(status: u16, value: Value) -> Self {
            Self {
                status,
                body: value.to_string(),
            }
        }

        fn no_content() -> Self {
            Self {
                status: 204,
                body: String::new(),
            }
        }
    }

    async fn spawn_mock_server<F>(handler: F) -> (String, Arc<Mutex<Vec<RecordedRequest>>>)
    where
        F: Fn(&RecordedRequest) -> MockResponse + Send + Sync + 'static,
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
                    let resp = handler(&req);
                    recorded.lock().unwrap().push(req);

                    let reason = match resp.status {
                        200 => "OK",
                        201 => "Created",
                        204 => "No Content",
                        400 => "Bad Request",
                        404 => "Not Found",
                        _ => "Error",
                    };
                    let raw = format!(
                        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp.status,
                        reason,
                        resp.body.len(),
                        resp.body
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
            paginate: false,
            verbose: false,
            debug: false,
            no_color: false,
        }
    }

    #[test]
    fn parses_cert_commands_and_rejects_invalid_type() {
        let cli = TestCli::try_parse_from([
            "test",
            "list",
            "--type",
            "DISTRIBUTION",
            "--display-name",
            "Acme",
            "--serial",
            "1234ABCD",
        ])
        .unwrap();
        let CertCommand::List(args) = cli.args.command else {
            panic!("expected list command");
        };
        assert_eq!(args.certificate_type.as_deref(), Some("DISTRIBUTION"));
        assert_eq!(args.display_name.as_deref(), Some("Acme"));
        assert_eq!(args.serial_number.as_deref(), Some("1234ABCD"));

        let cli = TestCli::try_parse_from([
            "test",
            "create",
            "--type",
            "IOS_DISTRIBUTION",
            "--csr",
            "cert.csr",
            "--output",
            "out/dist.cer",
        ])
        .unwrap();
        let CertCommand::Create(args) = cli.args.command else {
            panic!("expected create command");
        };
        assert_eq!(args.certificate_type, "IOS_DISTRIBUTION");
        assert_eq!(args.csr, PathBuf::from("cert.csr"));
        assert_eq!(args.output, Some(PathBuf::from("out/dist.cer")));

        let cli = TestCli::try_parse_from(["test", "delete", "CERT123"]).unwrap();
        assert!(matches!(cli.args.command, CertCommand::Revoke(_)));

        assert!(TestCli::try_parse_from(["test", "list", "--type", "UNKNOWN_TYPE"]).is_err());
    }

    #[tokio::test]
    async fn lists_downloads_creates_and_revokes_certificates() {
        let der_bytes = b"\x30\x82\x01\x0aFAKE-DER-CERT";
        let der_b64 = base64::engine::general_purpose::STANDARD.encode(der_bytes);
        let der_b64_clone = der_b64.clone();

        let (base_url, recorded) =
            spawn_mock_server(
                move |req| match (req.method.as_str(), req.target.as_str()) {
                    ("GET", t) if t.starts_with("/v1/certificates?") || t == "/v1/certificates" => {
                        MockResponse::json(
                            200,
                            json!({
                                "data": [{
                                    "id": "CERT123",
                                    "type": "certificates",
                                    "attributes": {
                                        "name": "Apple Distribution: Acme (TEAM1)",
                                        "certificateType": "DISTRIBUTION",
                                        "displayName": "Acme",
                                        "platform": "IOS",
                                        "serialNumber": "ABCDEF01",
                                        "expirationDate": "2027-01-01T00:00:00Z",
                                        "certificateContent": der_b64_clone
                                    }
                                }]
                            }),
                        )
                    }
                    ("GET", "/v1/certificates/CERT123") => MockResponse::json(
                        200,
                        json!({
                            "data": {
                                "id": "CERT123",
                                "type": "certificates",
                                "attributes": {
                                    "name": "Apple Distribution: Acme (TEAM1)",
                                    "certificateType": "DISTRIBUTION",
                                    "displayName": "Acme",
                                    "platform": "IOS",
                                    "serialNumber": "ABCDEF01",
                                    "expirationDate": "2027-01-01T00:00:00Z",
                                    "certificateContent": der_b64_clone
                                }
                            }
                        }),
                    ),
                    ("POST", "/v1/certificates") => MockResponse::json(
                        201,
                        json!({
                            "data": {
                                "id": "CERT999",
                                "type": "certificates",
                                "attributes": {
                                    "name": "Apple Distribution: Acme (TEAM1)",
                                    "certificateType": "DISTRIBUTION",
                                    "displayName": "Acme",
                                    "platform": "IOS",
                                    "serialNumber": "9999AAAA",
                                    "expirationDate": "2028-01-01T00:00:00Z",
                                    "certificateContent": der_b64_clone
                                }
                            }
                        }),
                    ),
                    ("DELETE", "/v1/certificates/CERT999") => MockResponse::no_content(),
                    _ => MockResponse::json(404, json!({})),
                },
            )
            .await;

        let ctx = AppStoreConnectContext::for_test(base_url);

        // List
        let certs = list_certificates(&ctx, Some("DISTRIBUTION"), None, None, Some(50), false)
            .await
            .unwrap();
        assert_eq!(certs.len(), 1);
        assert_eq!(certs[0].id, "CERT123");
        assert_eq!(certs[0].serial_number, "ABCDEF01");

        // Download
        let dir = tempfile::tempdir().unwrap();
        let downloaded_path = dir.path().join("nested").join("dist.cer");
        execute_with_context(
            &ctx,
            &CertArgs {
                command: CertCommand::Download(CertDownloadArgs {
                    certificate_id: "CERT123".to_string(),
                    output: Some(downloaded_path.clone()),
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&downloaded_path).unwrap(), der_bytes);

        // Create with CSR and --output directory
        let csr_path = dir.path().join("req.csr");
        let csr_pem =
            "-----BEGIN CERTIFICATE REQUEST-----\nMIIB\n-----END CERTIFICATE REQUEST-----";
        std::fs::write(&csr_path, csr_pem).unwrap();
        let out_dir = dir.path().join("created");
        std::fs::create_dir_all(&out_dir).unwrap();
        execute_with_context(
            &ctx,
            &CertArgs {
                command: CertCommand::Create(CertCreateArgs {
                    certificate_type: "DISTRIBUTION".to_string(),
                    csr: csr_path,
                    output: Some(out_dir.clone()),
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();
        assert_eq!(
            std::fs::read(out_dir.join("CERT999.cer")).unwrap(),
            der_bytes
        );

        // Revoke
        execute_with_context(
            &ctx,
            &CertArgs {
                command: CertCommand::Revoke(CertRevokeArgs {
                    certificate_id: "CERT999".to_string(),
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        let requests = recorded.lock().unwrap();
        assert!(requests.iter().any(|r| {
            r.method == "GET"
                && r.target
                    .contains("filter%5BcertificateType%5D=DISTRIBUTION")
        }));
        assert!(requests.iter().any(|r| {
            r.method == "POST"
                && r.target == "/v1/certificates"
                && r.body.contains("\"certificateType\":\"DISTRIBUTION\"")
                && r.body.contains("BEGIN CERTIFICATE REQUEST")
        }));
        assert!(
            requests
                .iter()
                .any(|r| r.method == "DELETE" && r.target == "/v1/certificates/CERT999")
        );
    }

    #[tokio::test]
    async fn cert_create_rejects_empty_csr_and_list_paginates() {
        let dir = tempfile::tempdir().unwrap();
        let empty_csr = dir.path().join("empty.csr");
        std::fs::write(&empty_csr, "   \n").unwrap();

        let err = execute_with_context(
            &AppStoreConnectContext::for_test("http://127.0.0.1:1"),
            &CertArgs {
                command: CertCommand::Create(CertCreateArgs {
                    certificate_type: "DISTRIBUTION".to_string(),
                    csr: empty_csr,
                    output: None,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("CSR file is empty"), "{err}");

        let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let base_clone = Arc::clone(&base_holder);
        let (base_url, _) = spawn_mock_server(move |req| {
            let base = base_clone.lock().unwrap().clone();
            match (req.method.as_str(), req.target.as_str()) {
                ("GET", "/v1/certificates") => MockResponse::json(
                    200,
                    json!({
                        "data": [{
                            "id": "CERT-1",
                            "attributes": { "name": "Cert 1", "certificateType": "DISTRIBUTION" }
                        }],
                        "links": { "next": format!("{base}/v1/certificates?page=2") }
                    }),
                ),
                ("GET", "/v1/certificates?page=2") => MockResponse::json(
                    200,
                    json!({
                        "data": [{
                            "id": "CERT-2",
                            "attributes": { "name": "Cert 2", "certificateType": "DEVELOPMENT" }
                        }]
                    }),
                ),
                _ => MockResponse::json(404, json!({})),
            }
        })
        .await;
        *base_holder.lock().unwrap() = base_url.clone();

        let ctx = AppStoreConnectContext::for_test(base_url);
        let certs = list_certificates(&ctx, None, None, None, None, true)
            .await
            .unwrap();
        let ids: Vec<&str> = certs.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["CERT-1", "CERT-2"]);
    }
}
