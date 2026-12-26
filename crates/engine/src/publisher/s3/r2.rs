//! Cloudflare R2 publisher: S3-compatible object storage preset using
//! `https://<account-id>.r2.cloudflarestorage.com` with `region = "auto"`,
//! path-style URLs, and optional public domain (`r2.dev` or custom domain)
//! URL assembly.

use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};

use super::{S3PublishOptions, optional_value, parse_bool, required_value, upload_artifact};

pub struct R2Publisher;

const PUBLISHER_NAME: &str = "r2";
const DEFAULT_REGION: &str = "auto";

const ENV_R2_ACCOUNT_ID: &str = "R2_ACCOUNT_ID";
const ENV_CLOUDFLARE_ACCOUNT_ID: &str = "CLOUDFLARE_ACCOUNT_ID";
const ENV_R2_ENDPOINT: &str = "R2_ENDPOINT";
const ENV_R2_ACCESS_KEY_ID: &str = "R2_ACCESS_KEY_ID";
const ENV_R2_ACCESS_KEY: &str = "R2_ACCESS_KEY";
const ENV_R2_SECRET_ACCESS_KEY: &str = "R2_SECRET_ACCESS_KEY";
const ENV_R2_SECRET_KEY: &str = "R2_SECRET_KEY";
const ENV_R2_BUCKET: &str = "R2_BUCKET";
const ENV_R2_REGION: &str = "R2_REGION";
const ENV_R2_JURISDICTION: &str = "R2_JURISDICTION";
const ENV_R2_KEY_PREFIX: &str = "R2_KEY_PREFIX";
const ENV_R2_PUBLIC_BASE_URL: &str = "R2_PUBLIC_BASE_URL";
const ENV_R2_PUBLIC_DOMAIN: &str = "R2_PUBLIC_DOMAIN";
const ENV_R2_FORCE_PATH_STYLE: &str = "R2_FORCE_PATH_STYLE";

impl AppPublisher for R2Publisher {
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
        let artifact_path = config
            .artifact_path
            .as_deref()
            .ok_or_else(|| PublishError::MissingArgument("artifact_path".to_string()))?;
        let options = build_options(config)?;
        upload_artifact(&options, artifact_path, on_progress)
    }
}

fn build_options(config: &PublishConfig) -> Result<S3PublishOptions, PublishError> {
    let access_key = required_value(
        config,
        &[
            "access-key-id",
            "access-key",
            "r2-access-key-id",
            "r2-access-key",
        ],
        &[ENV_R2_ACCESS_KEY_ID, ENV_R2_ACCESS_KEY],
        "R2 access key",
    )?;
    let secret_key = required_value(
        config,
        &[
            "secret-access-key",
            "secret-key",
            "r2-secret-access-key",
            "r2-secret-key",
        ],
        &[ENV_R2_SECRET_ACCESS_KEY, ENV_R2_SECRET_KEY],
        "R2 secret key",
    )?;
    let bucket = required_value(
        config,
        &["bucket", "r2-bucket"],
        &[ENV_R2_BUCKET],
        "R2 bucket",
    )?;

    let endpoint = match optional_value(config, &["endpoint", "r2-endpoint"], &[ENV_R2_ENDPOINT]) {
        Some(endpoint) => endpoint,
        None => {
            let account_id = required_value(
                config,
                &["account-id", "r2-account-id"],
                &[ENV_R2_ACCOUNT_ID, ENV_CLOUDFLARE_ACCOUNT_ID],
                "Cloudflare account ID",
            )?;
            let jurisdiction = optional_value(
                config,
                &["jurisdiction", "r2-jurisdiction"],
                &[ENV_R2_JURISDICTION],
            )
            .map(|j| j.trim().to_ascii_lowercase())
            .filter(|j| !j.is_empty());
            match jurisdiction.as_deref() {
                None | Some("default") => format!("https://{account_id}.r2.cloudflarestorage.com"),
                Some("eu") | Some("fedramp") => {
                    let j = jurisdiction.unwrap();
                    format!("https://{account_id}.{j}.r2.cloudflarestorage.com")
                }
                Some(other) => {
                    return Err(PublishError::General(format!(
                        "Unsupported R2 jurisdiction `{other}`: expected `eu`, `fedramp`, or omit for default."
                    )));
                }
            }
        }
    };

    let region = optional_value(config, &["region", "r2-region"], &[ENV_R2_REGION])
        .unwrap_or_else(|| DEFAULT_REGION.to_string());
    let key_prefix = optional_value(
        config,
        &["savekey-prefix", "key-prefix", "r2-key-prefix"],
        &[ENV_R2_KEY_PREFIX],
    );
    let public_base_url = optional_value(
        config,
        &[
            "public-base-url",
            "public-domain",
            "bucket-domain",
            "r2-public-base-url",
            "r2-public-domain",
        ],
        &[ENV_R2_PUBLIC_BASE_URL, ENV_R2_PUBLIC_DOMAIN],
    )
    .map(|url| normalize_public_domain(&url));
    let force_path_style = optional_value(
        config,
        &["force-path-style", "r2-force-path-style"],
        &[ENV_R2_FORCE_PATH_STYLE],
    )
    .map(|v| parse_bool(&v))
    .transpose()?
    .unwrap_or(true);

    Ok(S3PublishOptions {
        endpoint,
        region,
        access_key,
        secret_key,
        session_token: None,
        bucket,
        key_prefix,
        public_base_url,
        force_path_style,
    })
}

fn normalize_public_domain(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;
    use tempfile::tempdir;

    fn config_with(args: &[(&str, &str)], env: &[(&str, &str)]) -> PublishConfig {
        PublishConfig {
            publish_arguments: Some(
                args.iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect::<HashMap<_, _>>(),
            ),
            environment: env
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect::<HashMap<_, _>>(),
            ..Default::default()
        }
    }

    #[test]
    fn builds_default_r2_endpoint_region_and_public_domain() {
        let cfg = config_with(
            &[("key-prefix", "releases/v1")],
            &[
                ("CLOUDFLARE_ACCOUNT_ID", "acc12345"),
                ("R2_ACCESS_KEY_ID", "ak"),
                ("R2_SECRET_ACCESS_KEY", "sk"),
                ("R2_BUCKET", "fastforge-builds"),
                ("R2_PUBLIC_DOMAIN", "downloads.example.com/"),
            ],
        );
        let opts = build_options(&cfg).unwrap();
        assert_eq!(opts.endpoint, "https://acc12345.r2.cloudflarestorage.com");
        assert_eq!(opts.region, "auto");
        assert!(opts.force_path_style);
        assert_eq!(
            opts.public_base_url.as_deref(),
            Some("https://downloads.example.com")
        );
        assert_eq!(opts.key_prefix.as_deref(), Some("releases/v1"));
    }

    #[test]
    fn supports_eu_jurisdiction_and_rejects_invalid_jurisdiction() {
        let cfg = config_with(
            &[("jurisdiction", "eu")],
            &[
                ("R2_ACCOUNT_ID", "acc12345"),
                ("R2_ACCESS_KEY_ID", "ak"),
                ("R2_SECRET_ACCESS_KEY", "sk"),
                ("R2_BUCKET", "eu-bucket"),
            ],
        );
        let opts = build_options(&cfg).unwrap();
        assert_eq!(
            opts.endpoint,
            "https://acc12345.eu.r2.cloudflarestorage.com"
        );

        let bad = config_with(
            &[("jurisdiction", "mars")],
            &[
                ("R2_ACCOUNT_ID", "acc12345"),
                ("R2_ACCESS_KEY_ID", "ak"),
                ("R2_SECRET_ACCESS_KEY", "sk"),
                ("R2_BUCKET", "eu-bucket"),
            ],
        );
        assert!(build_options(&bad).is_err());
    }

    #[test]
    fn uploads_artifact_to_mock_r2_endpoint_and_returns_public_url() {
        let dir = tempdir().unwrap();
        let artifact = dir.path().join("app-1.0.0.dmg");
        std::fs::write(&artifact, b"r2 artifact payload").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            assert!(request_line.starts_with("PUT /my-bucket/releases/app-1.0.0.dmg "));

            let mut content_length = 0usize;
            let mut has_sigv4 = false;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.eq_ignore_ascii_case("content-length") {
                        content_length = v.trim().parse().unwrap_or(0);
                    } else if k.eq_ignore_ascii_case("authorization")
                        && v.contains("AWS4-HMAC-SHA256")
                        && v.contains("/auto/s3/aws4_request")
                    {
                        has_sigv4 = true;
                    }
                }
            }
            assert!(has_sigv4, "expected SigV4 header with region `auto`");
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            assert_eq!(body, b"r2 artifact payload");

            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
        });

        let endpoint = format!("http://{addr}");
        let mut cfg = config_with(
            &[
                ("endpoint", &endpoint),
                ("key-prefix", "releases"),
                ("public-domain", "pub-demo.r2.dev"),
            ],
            &[
                ("R2_ACCESS_KEY_ID", "test-ak"),
                ("R2_SECRET_ACCESS_KEY", "test-sk"),
                ("R2_BUCKET", "my-bucket"),
            ],
        );
        cfg.artifact_path = Some(artifact.display().to_string());

        let result = R2Publisher::new().publish(cfg, None).unwrap();
        handle.join().unwrap();
        assert!(result.success);
        assert_eq!(
            result.message,
            "https://pub-demo.r2.dev/releases/app-1.0.0.dmg"
        );
    }
}
