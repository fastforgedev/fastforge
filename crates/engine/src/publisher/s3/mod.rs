use crate::publisher::common::{
    argument_or_env, artifact_path, file_body, file_name, http_client, to_publish_error,
};
use crate::s3::{
    S3Config, build_object_path, build_object_url, build_public_url as s3_build_public_url,
    compose_object_key, normalize_endpoint, parse_bool as s3_parse_bool, sha256_file_hex,
    sign_request,
};
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use reqwest::StatusCode;
use std::path::Path;

mod cos;
mod oss;
mod qiniu;
mod r2;

pub use cos::CosPublisher;
pub use oss::OssPublisher;
pub use qiniu::QiniuPublisher;
pub use r2::R2Publisher;

pub struct S3Publisher;

/// The `minio` target: the S3 upload with Dart's `PublishMinioConfig`
/// variable precedence and error messages.
pub struct MinioPublisher;

const PUBLISHER_NAME: &str = "s3";
const MINIO_PUBLISHER_NAME: &str = "minio";
const ENV_S3_ENDPOINT: &str = "S3_ENDPOINT";
const ENV_S3_REGION: &str = "S3_REGION";
const ENV_S3_ACCESS_KEY: &str = "S3_ACCESS_KEY";
const ENV_S3_SECRET_KEY: &str = "S3_SECRET_KEY";
const ENV_S3_BUCKET: &str = "S3_BUCKET";
const ENV_S3_KEY_PREFIX: &str = "S3_KEY_PREFIX";
const ENV_S3_PUBLIC_BASE_URL: &str = "S3_PUBLIC_BASE_URL";
const ENV_S3_FORCE_PATH_STYLE: &str = "S3_FORCE_PATH_STYLE";
const ENV_AWS_REGION: &str = "AWS_REGION";
const ENV_AWS_ACCESS_KEY_ID: &str = "AWS_ACCESS_KEY_ID";
const ENV_AWS_SECRET_ACCESS_KEY: &str = "AWS_SECRET_ACCESS_KEY";
const ENV_AWS_SESSION_TOKEN: &str = "AWS_SESSION_TOKEN";
// MinIO aliases (mirror Dart's `AppPackagePublisherMinio` configuration)
const ENV_MINIO_ENDPOINT: &str = "MINIO_ENDPOINT";
const ENV_MINIO_ACCESS_KEY: &str = "MINIO_ACCESS_KEY";
const ENV_MINIO_SECRET_KEY: &str = "MINIO_SECRET_KEY";
const DEFAULT_REGION: &str = "us-east-1";

impl AppPublisher for S3Publisher {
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
        let artifact_path = artifact_path(config)?;
        let options = S3PublishOptions::from_config(config, Flavor::S3)?;
        upload_artifact(&options, artifact_path, on_progress)
    }
}

impl AppPublisher for MinioPublisher {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        MINIO_PUBLISHER_NAME
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_publish(
        &self,
        config: &PublishConfig,
        on_progress: Option<&PublishProgressCallback>,
    ) -> Result<PublishResult, PublishError> {
        let artifact_path = artifact_path(config)?;
        let options = S3PublishOptions::from_config(config, Flavor::Minio)?;
        upload_artifact(&options, artifact_path, on_progress)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flavor {
    S3,
    Minio,
}

fn upload_artifact(
    options: &S3PublishOptions,
    artifact_path: &str,
    on_progress: Option<&PublishProgressCallback>,
) -> Result<PublishResult, PublishError> {
    let artifact_name = file_name(artifact_path)?;
    let key = compose_object_key(options.key_prefix.as_deref(), &artifact_name);
    let payload_hash = sha256_file_hex(Path::new(artifact_path)).map_err(to_publish_error)?;
    let s3_config = options.to_s3_config();
    let endpoint = normalize_endpoint(&options.endpoint);
    let object_path = build_object_path(options.force_path_style, &options.bucket, &key);
    let url = build_object_url(&endpoint, options.force_path_style, &options.bucket, &key)
        .map_err(to_publish_error)?;
    let signed = sign_request(&s3_config, "PUT", &object_path, &[], &[], &payload_hash)
        .map_err(to_publish_error)?;

    let body = file_body(artifact_path, on_progress)?;

    let client = http_client()?;
    let mut request = client
        .put(&url)
        .header("host", signed.host)
        .header("x-amz-content-sha256", signed.content_sha256)
        .header("x-amz-date", signed.amz_date)
        .header("authorization", signed.authorization)
        .body(body);

    if let Some(session_token) = &signed.security_token {
        request = request.header("x-amz-security-token", session_token);
    }

    let response = request.send().map_err(to_publish_error)?;
    if response.status() != StatusCode::OK && response.status() != StatusCode::NO_CONTENT {
        return Err(PublishError::HttpError(format!(
            "S3 upload failed with status {}",
            response.status()
        )));
    }

    let url = s3_build_public_url(&s3_config, &key).map_err(to_publish_error)?;
    Ok(PublishResult {
        success: true,
        message: url,
    })
}

struct S3PublishOptions {
    endpoint: String,
    region: String,
    access_key: String,
    secret_key: String,
    session_token: Option<String>,
    bucket: String,
    key_prefix: Option<String>,
    public_base_url: Option<String>,
    force_path_style: bool,
}

impl S3PublishOptions {
    fn from_config(config: &PublishConfig, flavor: Flavor) -> Result<Self, PublishError> {
        let minio = flavor == Flavor::Minio;
        let missing = |s3_field: &str, minio_message: &str| {
            if minio {
                PublishError::General(minio_message.to_string())
            } else {
                PublishError::MissingArgument(s3_field.to_string())
            }
        };
        // Dart's MinIO config reads `MINIO_*`; those win for the `minio` target.
        let envs = |s3: &'static [&'static str], minio_env: &'static str| -> Vec<&'static str> {
            if minio {
                std::iter::once(minio_env)
                    .chain(s3.iter().copied().filter(|key| *key != minio_env))
                    .collect()
            } else {
                s3.to_vec()
            }
        };

        let endpoint = non_blank_value(
            config,
            &["endpoint", "s3-endpoint", "minio-endpoint"],
            &envs(&[ENV_S3_ENDPOINT, ENV_MINIO_ENDPOINT], ENV_MINIO_ENDPOINT),
        )
        .ok_or_else(|| {
            missing(
                "S3 endpoint",
                "Minio endpoint is required. Please provide it via `--minio-endpoint` argument or `MINIO_ENDPOINT` environment variable.",
            )
        })?;
        let region = optional_value(
            config,
            &["region", "s3-region", "minio-region"],
            &[ENV_S3_REGION, ENV_AWS_REGION],
        )
        .unwrap_or_else(|| DEFAULT_REGION.to_string());
        let access_key = non_blank_value(
            config,
            &["access-key", "s3-access-key", "minio-access-key"],
            &envs(
                &[ENV_S3_ACCESS_KEY, ENV_AWS_ACCESS_KEY_ID, ENV_MINIO_ACCESS_KEY],
                ENV_MINIO_ACCESS_KEY,
            ),
        )
        .ok_or_else(|| {
            missing(
                "S3 access key",
                "Minio access key is required. Please provide it via `--minio-access-key` argument or `MINIO_ACCESS_KEY` environment variable.",
            )
        })?;
        let secret_key = non_blank_value(
            config,
            &["secret-key", "s3-secret-key", "minio-secret-key"],
            &envs(
                &[ENV_S3_SECRET_KEY, ENV_AWS_SECRET_ACCESS_KEY, ENV_MINIO_SECRET_KEY],
                ENV_MINIO_SECRET_KEY,
            ),
        )
        .ok_or_else(|| {
            missing(
                "S3 secret key",
                "Minio secret key is required. Please provide it via `--minio-secret-key` argument or `MINIO_SECRET_KEY` environment variable.",
            )
        })?;
        let bucket = non_blank_value(
            config,
            &["bucket", "s3-bucket", "minio-bucket"],
            &[ENV_S3_BUCKET],
        )
        .ok_or_else(|| {
            missing(
                "S3 bucket",
                "Minio bucket is required. Please provide it via `--minio-bucket` argument.",
            )
        })?;
        let key_prefix = optional_value(
            config,
            &[
                "savekey-prefix",
                "key-prefix",
                "s3-key-prefix",
                "minio-savekey-prefix",
            ],
            &[ENV_S3_KEY_PREFIX],
        );
        let public_base_url = optional_value(
            config,
            &["public-base-url", "bucket-domain", "s3-public-base-url"],
            &[ENV_S3_PUBLIC_BASE_URL],
        );
        let force_path_style = optional_value(
            config,
            &["force-path-style", "s3-force-path-style"],
            &[ENV_S3_FORCE_PATH_STYLE],
        )
        .map(|v| parse_bool(&v))
        .transpose()?
        .unwrap_or(true);
        let session_token = optional_value(
            config,
            &["session-token", "s3-session-token"],
            &[ENV_AWS_SESSION_TOKEN],
        );

        Ok(Self {
            endpoint,
            region,
            access_key,
            secret_key,
            session_token,
            bucket,
            key_prefix,
            public_base_url,
            force_path_style,
        })
    }

    fn to_s3_config(&self) -> S3Config {
        S3Config {
            endpoint: self.endpoint.clone(),
            region: self.region.clone(),
            access_key: self.access_key.clone(),
            secret_key: self.secret_key.clone(),
            session_token: self.session_token.clone(),
            bucket: self.bucket.clone(),
            key_prefix: self.key_prefix.clone(),
            public_base_url: self.public_base_url.clone(),
            force_path_style: self.force_path_style,
        }
    }
}

/// Like [`optional_value`], but blank values count as missing.
fn non_blank_value(
    config: &PublishConfig,
    argument_keys: &[&str],
    env_keys: &[&str],
) -> Option<String> {
    optional_value(config, argument_keys, env_keys).filter(|value| !value.trim().is_empty())
}

fn required_value(
    config: &PublishConfig,
    argument_keys: &[&str],
    env_keys: &[&str],
    field_name: &str,
) -> Result<String, PublishError> {
    non_blank_value(config, argument_keys, env_keys)
        .ok_or_else(|| PublishError::MissingArgument(field_name.to_string()))
}

/// First non-empty publish argument, then the first non-empty variable
/// (read through [`PublishConfig::env_var`]). An argument that is present
/// but empty falls back to the variable, like Dart's `PublishMinioConfig`.
fn optional_value(
    config: &PublishConfig,
    argument_keys: &[&str],
    env_keys: &[&str],
) -> Option<String> {
    argument_or_env(config, argument_keys, env_keys)
}

fn parse_bool(value: &str) -> Result<bool, PublishError> {
    s3_parse_bool(value).map_err(to_publish_error)
}

#[cfg(test)]
fn build_upload_url(
    endpoint: &str,
    force_path_style: bool,
    bucket: &str,
    key: &str,
) -> Result<String, PublishError> {
    build_object_url(endpoint, force_path_style, bucket, key).map_err(to_publish_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_object_key_without_prefix_uses_file_name() {
        let key = compose_object_key(None, "app.apk");
        assert_eq!(key, "app.apk");
    }

    #[test]
    fn compose_object_key_with_prefix_trims_slashes() {
        let key = compose_object_key(Some("/release/android/"), "app.apk");
        assert_eq!(key, "release/android/app.apk");
    }

    #[test]
    fn normalize_endpoint_adds_https_scheme() {
        let endpoint = normalize_endpoint("s3.us-east-1.amazonaws.com");
        assert_eq!(endpoint, "https://s3.us-east-1.amazonaws.com");
    }

    #[test]
    fn normalize_endpoint_keeps_existing_scheme() {
        let endpoint = normalize_endpoint("http://127.0.0.1:9000");
        assert_eq!(endpoint, "http://127.0.0.1:9000");
    }

    #[test]
    fn build_upload_url_supports_path_style() {
        let url = build_upload_url(
            "https://s3.us-east-1.amazonaws.com",
            true,
            "my-bucket",
            "release/app.apk",
        )
        .expect("path-style url should be built");
        assert_eq!(
            url,
            "https://s3.us-east-1.amazonaws.com/my-bucket/release/app.apk"
        );
    }

    #[test]
    fn build_upload_url_supports_virtual_host_style() {
        let url = build_upload_url(
            "https://s3.us-east-1.amazonaws.com",
            false,
            "my-bucket",
            "release/app.apk",
        )
        .expect("virtual-host-style url should be built");
        assert_eq!(
            url,
            "https://my-bucket.s3.us-east-1.amazonaws.com/release/app.apk"
        );
    }

    #[test]
    fn parse_bool_supports_common_values() {
        assert!(parse_bool("true").expect("true should parse"));
        assert!(parse_bool("1").expect("1 should parse"));
        assert!(!parse_bool("false").expect("false should parse"));
        assert!(!parse_bool("0").expect("0 should parse"));
    }

    #[test]
    fn minio_uses_dart_messages_and_env_fallback_for_empty_arguments() {
        let arguments = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect::<std::collections::HashMap<_, _>>()
        };
        let config = PublishConfig {
            publish_arguments: Some(arguments(&[("endpoint", ""), ("bucket", "apps")])),
            environment: arguments(&[
                (ENV_MINIO_ENDPOINT, "play.min.io"),
                (ENV_MINIO_ACCESS_KEY, "ak"),
                (ENV_MINIO_SECRET_KEY, "sk"),
            ]),
            ..Default::default()
        };
        let options = S3PublishOptions::from_config(&config, Flavor::Minio).unwrap();
        assert_eq!(options.endpoint, "play.min.io");
        assert_eq!(options.access_key, "ak");

        let config = PublishConfig {
            publish_arguments: Some(arguments(&[("bucket", "")])),
            environment: arguments(&[
                (ENV_MINIO_ENDPOINT, "play.min.io"),
                (ENV_MINIO_ACCESS_KEY, "ak"),
                (ENV_MINIO_SECRET_KEY, "sk"),
            ]),
            ..Default::default()
        };
        if std::env::var(ENV_S3_BUCKET).is_err() {
            let error = S3PublishOptions::from_config(&config, Flavor::Minio)
                .err()
                .unwrap();
            assert_eq!(
                error.to_string(),
                "Minio bucket is required. Please provide it via `--minio-bucket` argument."
            );
        }
    }

    #[test]
    fn parse_bool_rejects_invalid_value() {
        let error = parse_bool("maybe").expect_err("invalid bool should fail");
        assert_eq!(error.to_string(), "Invalid boolean value: `maybe`");
    }
}
