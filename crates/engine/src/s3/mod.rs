//! Lightweight SigV4 S3-compatible client shared by publishers and artifact commands.

use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::StatusCode;
use reqwest::blocking::{Body, Client, Response};
use reqwest::header::HeaderMap;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::thread;
use std::time::Duration;

const S3_SERVICE: &str = "s3";
const S3_REQUEST: &str = "aws4_request";
const DEFAULT_REGION: &str = "us-east-1";
const DEFAULT_ARTIFACT_KEY_PREFIX: &str = "artifacts";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// Payload hash value used to avoid double-reading large files or parts.
pub const UNSIGNED_PAYLOAD: &str = "UNSIGNED-PAYLOAD";

/// Default threshold (64 MiB) above which `put_object_file` switches to multipart upload.
pub const DEFAULT_MULTIPART_THRESHOLD: u64 = 64 * 1024 * 1024;

/// Default minimum multipart chunk size (16 MiB).
pub const DEFAULT_MIN_PART_SIZE: u64 = 16 * 1024 * 1024;

/// Maximum number of parts allowed by S3 multipart upload.
const MAX_MULTIPART_PARTS: u64 = 10_000;

/// Default number of retries for transient errors (429, 5xx, network glitches).
const DEFAULT_MAX_RETRIES: usize = 3;
const DEFAULT_BASE_RETRY_DELAY: Duration = Duration::from_millis(250);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(10);

// Artifact-specific env vars (highest priority)
pub const ENV_ARTIFACT_S3_ENDPOINT: &str = "FASTFORGE_ARTIFACT_S3_ENDPOINT";
pub const ENV_ARTIFACT_S3_BUCKET: &str = "FASTFORGE_ARTIFACT_S3_BUCKET";
pub const ENV_ARTIFACT_S3_REGION: &str = "FASTFORGE_ARTIFACT_S3_REGION";
pub const ENV_ARTIFACT_S3_ACCESS_KEY: &str = "FASTFORGE_ARTIFACT_S3_ACCESS_KEY";
pub const ENV_ARTIFACT_S3_SECRET_KEY: &str = "FASTFORGE_ARTIFACT_S3_SECRET_KEY";
pub const ENV_ARTIFACT_S3_SESSION_TOKEN: &str = "FASTFORGE_ARTIFACT_S3_SESSION_TOKEN";
pub const ENV_ARTIFACT_S3_KEY_PREFIX: &str = "FASTFORGE_ARTIFACT_S3_KEY_PREFIX";
pub const ENV_ARTIFACT_S3_FORCE_PATH_STYLE: &str = "FASTFORGE_ARTIFACT_S3_FORCE_PATH_STYLE";
pub const ENV_ARTIFACT_S3_PUBLIC_BASE_URL: &str = "FASTFORGE_ARTIFACT_S3_PUBLIC_BASE_URL";

// Generic S3 / AWS fallback env vars
pub const ENV_S3_ENDPOINT: &str = "S3_ENDPOINT";
pub const ENV_S3_BUCKET: &str = "S3_BUCKET";
pub const ENV_S3_REGION: &str = "S3_REGION";
pub const ENV_S3_ACCESS_KEY: &str = "S3_ACCESS_KEY";
pub const ENV_S3_SECRET_KEY: &str = "S3_SECRET_KEY";
pub const ENV_S3_KEY_PREFIX: &str = "S3_KEY_PREFIX";
pub const ENV_S3_FORCE_PATH_STYLE: &str = "S3_FORCE_PATH_STYLE";
pub const ENV_S3_PUBLIC_BASE_URL: &str = "S3_PUBLIC_BASE_URL";
pub const ENV_AWS_ENDPOINT_URL_S3: &str = "AWS_ENDPOINT_URL_S3";
pub const ENV_AWS_ENDPOINT_URL: &str = "AWS_ENDPOINT_URL";
pub const ENV_AWS_REGION: &str = "AWS_REGION";
pub const ENV_AWS_ACCESS_KEY_ID: &str = "AWS_ACCESS_KEY_ID";
pub const ENV_AWS_SECRET_ACCESS_KEY: &str = "AWS_SECRET_ACCESS_KEY";
pub const ENV_AWS_SESSION_TOKEN: &str = "AWS_SESSION_TOKEN";

type HmacSha256 = Hmac<Sha256>;

/// RFC 3986 unreserved characters are left unencoded; everything else is percent-encoded.
const AWS_URI_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

#[derive(Debug)]
pub enum S3Error {
    Config(String),
    Http { status: StatusCode, message: String },
    NotFound(String),
    Io(io::Error),
    Request(String),
    Xml(String),
    Signing(String),
}

impl fmt::Display for S3Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            S3Error::Config(msg) => write!(f, "{msg}"),
            S3Error::Http { status, message } => {
                if message.is_empty() {
                    write!(f, "S3 request failed with status {status}")
                } else {
                    write!(f, "S3 request failed with status {status}: {message}")
                }
            }
            S3Error::NotFound(key) => write!(f, "S3 object not found: {key}"),
            S3Error::Io(err) => write!(f, "I/O error: {err}"),
            S3Error::Request(msg) => write!(f, "HTTP request error: {msg}"),
            S3Error::Xml(msg) => write!(f, "S3 XML parse error: {msg}"),
            S3Error::Signing(msg) => write!(f, "SigV4 signing error: {msg}"),
        }
    }
}

impl std::error::Error for S3Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            S3Error::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for S3Error {
    fn from(err: io::Error) -> Self {
        S3Error::Io(err)
    }
}

/// Connection and namespace configuration for an S3-compatible bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3Config {
    pub endpoint: String,
    pub region: String,
    pub access_key: String,
    pub secret_key: String,
    pub session_token: Option<String>,
    pub bucket: String,
    pub key_prefix: Option<String>,
    pub public_base_url: Option<String>,
    pub force_path_style: bool,
}

impl S3Config {
    /// Load artifact S3 configuration from process environment variables with precedence:
    /// `FASTFORGE_ARTIFACT_S3_*` -> `S3_*` -> `AWS_*`.
    pub fn from_artifact_env() -> Result<Self, S3Error> {
        Self::from_artifact_env_with(|key| std::env::var(key).ok())
    }

    /// Load artifact S3 configuration using a custom environment lookup function.
    pub fn from_artifact_env_with<F>(lookup: F) -> Result<Self, S3Error>
    where
        F: Fn(&str) -> Option<String>,
    {
        let first_non_blank = |keys: &[&str]| -> Option<String> {
            keys.iter()
                .find_map(|k| lookup(k).filter(|v| !v.trim().is_empty()))
                .map(|v| v.trim().to_string())
        };

        let endpoint = first_non_blank(&[
            ENV_ARTIFACT_S3_ENDPOINT,
            ENV_S3_ENDPOINT,
            ENV_AWS_ENDPOINT_URL_S3,
            ENV_AWS_ENDPOINT_URL,
        ])
        .ok_or_else(|| {
            S3Error::Config(format!(
                "Missing S3 endpoint. Set {ENV_ARTIFACT_S3_ENDPOINT}, {ENV_S3_ENDPOINT}, \
                 {ENV_AWS_ENDPOINT_URL_S3}, or {ENV_AWS_ENDPOINT_URL}."
            ))
        })?;

        let bucket =
            first_non_blank(&[ENV_ARTIFACT_S3_BUCKET, ENV_S3_BUCKET]).ok_or_else(|| {
                S3Error::Config(format!(
                    "Missing S3 bucket. Set {ENV_ARTIFACT_S3_BUCKET} or {ENV_S3_BUCKET}."
                ))
            })?;

        let region = first_non_blank(&[ENV_ARTIFACT_S3_REGION, ENV_S3_REGION, ENV_AWS_REGION])
            .unwrap_or_else(|| DEFAULT_REGION.to_string());

        let access_key = first_non_blank(&[
            ENV_ARTIFACT_S3_ACCESS_KEY,
            ENV_S3_ACCESS_KEY,
            ENV_AWS_ACCESS_KEY_ID,
        ])
        .ok_or_else(|| {
            S3Error::Config(format!(
                "Missing S3 access key. Set {ENV_ARTIFACT_S3_ACCESS_KEY}, {ENV_S3_ACCESS_KEY}, \
                 or {ENV_AWS_ACCESS_KEY_ID}."
            ))
        })?;

        let secret_key = first_non_blank(&[
            ENV_ARTIFACT_S3_SECRET_KEY,
            ENV_S3_SECRET_KEY,
            ENV_AWS_SECRET_ACCESS_KEY,
        ])
        .ok_or_else(|| {
            S3Error::Config(format!(
                "Missing S3 secret key. Set {ENV_ARTIFACT_S3_SECRET_KEY}, {ENV_S3_SECRET_KEY}, \
                 or {ENV_AWS_SECRET_ACCESS_KEY}."
            ))
        })?;

        let session_token =
            first_non_blank(&[ENV_ARTIFACT_S3_SESSION_TOKEN, ENV_AWS_SESSION_TOKEN]);

        // Key prefix defaults to "artifacts", but if explicitly set to an empty string, no prefix is used.
        let key_prefix =
            match lookup(ENV_ARTIFACT_S3_KEY_PREFIX).or_else(|| lookup(ENV_S3_KEY_PREFIX)) {
                Some(raw) => {
                    let trimmed = raw.trim().trim_matches('/');
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    }
                }
                None => Some(DEFAULT_ARTIFACT_KEY_PREFIX.to_string()),
            };

        let force_path_style =
            first_non_blank(&[ENV_ARTIFACT_S3_FORCE_PATH_STYLE, ENV_S3_FORCE_PATH_STYLE])
                .map(|v| parse_bool(&v))
                .transpose()?
                .unwrap_or(true);

        let public_base_url =
            first_non_blank(&[ENV_ARTIFACT_S3_PUBLIC_BASE_URL, ENV_S3_PUBLIC_BASE_URL]);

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

    pub fn normalized_endpoint(&self) -> String {
        normalize_endpoint(&self.endpoint)
    }

    pub fn public_url_for_key(&self, key: &str) -> Result<String, S3Error> {
        build_public_url(self, key)
    }
}

/// Headers produced by SigV4 signing.
#[derive(Debug, Clone)]
pub struct SignedHeaders {
    pub host: String,
    pub amz_date: String,
    pub content_sha256: String,
    pub authorization: String,
    pub security_token: Option<String>,
    /// Extra headers (lowercased name, trimmed value) that were included in the signature.
    pub extra_headers: Vec<(String, String)>,
}

/// Metadata returned by `HEAD` on an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectHead {
    pub content_length: Option<u64>,
    pub etag: Option<String>,
    /// Custom `x-amz-meta-*` headers with the `x-amz-meta-` prefix stripped.
    pub metadata: BTreeMap<String, String>,
}

/// Result returned by `PUT` or multipart upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PutObjectResult {
    pub etag: Option<String>,
    pub url: String,
}

/// Result returned by `GET` streaming to a local file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetObjectResult {
    pub content_length: Option<u64>,
    pub etag: Option<String>,
    /// Custom `x-amz-meta-*` headers with the `x-amz-meta-` prefix stripped.
    pub metadata: BTreeMap<String, String>,
}

/// One object entry returned by `ListObjectsV2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3Object {
    pub key: String,
    pub size: Option<u64>,
    pub etag: Option<String>,
}

/// Blocking S3-compatible client with SigV4 signing, retries, streaming downloads,
/// multipart uploads, and `ListObjectsV2` pagination.
pub struct S3Client {
    config: S3Config,
    http: Client,
    multipart_threshold: u64,
    min_part_size: u64,
    max_retries: usize,
    base_retry_delay: Duration,
}

impl S3Client {
    pub fn new(config: S3Config) -> Result<Self, S3Error> {
        let http = Client::builder()
            .timeout(None)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(|e| S3Error::Request(e.to_string()))?;
        Ok(Self {
            config,
            http,
            multipart_threshold: DEFAULT_MULTIPART_THRESHOLD,
            min_part_size: DEFAULT_MIN_PART_SIZE,
            max_retries: DEFAULT_MAX_RETRIES,
            base_retry_delay: DEFAULT_BASE_RETRY_DELAY,
        })
    }

    pub fn config(&self) -> &S3Config {
        &self.config
    }

    pub fn with_multipart_threshold(mut self, bytes: u64) -> Self {
        self.multipart_threshold = bytes;
        self
    }

    pub fn with_min_part_size(mut self, bytes: u64) -> Self {
        self.min_part_size = bytes.max(1);
        self
    }

    pub fn with_max_retries(mut self, retries: usize) -> Self {
        self.max_retries = retries;
        self
    }

    pub fn with_base_retry_delay(mut self, delay: Duration) -> Self {
        self.base_retry_delay = delay;
        self
    }

    /// Check whether an object exists and fetch its metadata (`404` -> `Ok(None)`).
    pub fn head_object(&self, key: &str) -> Result<Option<ObjectHead>, S3Error> {
        let endpoint = self.config.normalized_endpoint();
        let canonical_uri =
            build_object_path(self.config.force_path_style, &self.config.bucket, key);
        let url = build_object_url(
            &endpoint,
            self.config.force_path_style,
            &self.config.bucket,
            key,
        )?;
        let empty_hash = sha256_hex(&[]);

        let response = self.send_with_retry(|| {
            let signed = sign_request(&self.config, "HEAD", &canonical_uri, &[], &[], &empty_hash)?;
            let req = apply_signed_headers(self.http.head(&url), &signed);
            Ok(req)
        })?;

        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(http_error_from_response(response));
        }

        Ok(Some(ObjectHead {
            content_length: parse_content_length(response.headers()),
            etag: extract_etag(response.headers()),
            metadata: extract_amz_metadata(response.headers()),
        }))
    }

    /// Upload a local file to `key`. Automatically switches to multipart upload when
    /// `file_size >= multipart_threshold`.
    pub fn put_object_file(
        &self,
        key: &str,
        path: &Path,
        metadata: &BTreeMap<String, String>,
    ) -> Result<PutObjectResult, S3Error> {
        let file_size = std::fs::metadata(path)?.len();
        if file_size >= self.multipart_threshold && file_size > 0 {
            return self.multipart_upload_file(key, path, metadata);
        }

        let endpoint = self.config.normalized_endpoint();
        let canonical_uri =
            build_object_path(self.config.force_path_style, &self.config.bucket, key);
        let url = build_object_url(
            &endpoint,
            self.config.force_path_style,
            &self.config.bucket,
            key,
        )?;
        let extra_headers = metadata_to_headers(metadata);

        let response = self.send_with_retry(|| {
            let file = File::open(path)?;
            let body = Body::sized(file, file_size);
            let signed = sign_request(
                &self.config,
                "PUT",
                &canonical_uri,
                &[],
                &extra_headers,
                UNSIGNED_PAYLOAD,
            )?;
            let req = apply_signed_headers(self.http.put(&url), &signed).body(body);
            Ok(req)
        })?;

        if !response.status().is_success() {
            return Err(http_error_from_response(response));
        }

        Ok(PutObjectResult {
            etag: extract_etag(response.headers()),
            url: self.config.public_url_for_key(key)?,
        })
    }

    /// Upload a local file using S3 Multipart Upload (`CreateMultipartUpload` ->
    /// `UploadPart` -> `CompleteMultipartUpload`, with `AbortMultipartUpload` on failure).
    pub fn multipart_upload_file(
        &self,
        key: &str,
        path: &Path,
        metadata: &BTreeMap<String, String>,
    ) -> Result<PutObjectResult, S3Error> {
        let file_size = std::fs::metadata(path)?.len();
        let upload_id = self.create_multipart_upload(key, metadata)?;

        match self.upload_parts_and_complete(key, path, file_size, &upload_id) {
            Ok(result) => Ok(result),
            Err(err) => {
                if let Err(abort_err) = self.abort_multipart_upload(key, &upload_id) {
                    log::warn!(
                        "Failed to abort multipart upload '{upload_id}' for key '{key}': {abort_err}"
                    );
                }
                Err(err)
            }
        }
    }

    fn create_multipart_upload(
        &self,
        key: &str,
        metadata: &BTreeMap<String, String>,
    ) -> Result<String, S3Error> {
        let endpoint = self.config.normalized_endpoint();
        let canonical_uri =
            build_object_path(self.config.force_path_style, &self.config.bucket, key);
        let base_url = build_object_url(
            &endpoint,
            self.config.force_path_style,
            &self.config.bucket,
            key,
        )?;
        let query = vec![("uploads".to_string(), String::new())];
        let url = append_query_string(&base_url, &query);
        let extra_headers = metadata_to_headers(metadata);
        let empty_hash = sha256_hex(&[]);

        let response = self.send_with_retry(|| {
            let signed = sign_request(
                &self.config,
                "POST",
                &canonical_uri,
                &query,
                &extra_headers,
                &empty_hash,
            )?;
            let req = apply_signed_headers(self.http.post(&url), &signed);
            Ok(req)
        })?;

        if !response.status().is_success() {
            return Err(http_error_from_response(response));
        }

        let xml = response
            .text()
            .map_err(|e| S3Error::Request(e.to_string()))?;
        parse_create_multipart_upload_xml(&xml)
    }

    fn upload_parts_and_complete(
        &self,
        key: &str,
        path: &Path,
        file_size: u64,
        upload_id: &str,
    ) -> Result<PutObjectResult, S3Error> {
        let part_size = calculate_part_size(file_size, self.min_part_size);
        let mut file = File::open(path)?;
        let mut parts: Vec<(u32, String)> = Vec::new();
        let mut part_number: u32 = 1;
        let mut buffer = vec![0u8; part_size as usize];

        loop {
            let n = read_full_chunk(&mut file, &mut buffer)?;
            if n == 0 {
                break;
            }
            let chunk = &buffer[..n];
            let etag = self.upload_part(key, upload_id, part_number, chunk)?;
            parts.push((part_number, etag));
            part_number += 1;
        }

        let etag = self.complete_multipart_upload(key, upload_id, &parts)?;
        Ok(PutObjectResult {
            etag,
            url: self.config.public_url_for_key(key)?,
        })
    }

    fn upload_part(
        &self,
        key: &str,
        upload_id: &str,
        part_number: u32,
        chunk: &[u8],
    ) -> Result<String, S3Error> {
        let endpoint = self.config.normalized_endpoint();
        let canonical_uri =
            build_object_path(self.config.force_path_style, &self.config.bucket, key);
        let base_url = build_object_url(
            &endpoint,
            self.config.force_path_style,
            &self.config.bucket,
            key,
        )?;
        let query = vec![
            ("partNumber".to_string(), part_number.to_string()),
            ("uploadId".to_string(), upload_id.to_string()),
        ];
        let url = append_query_string(&base_url, &query);

        let response = self.send_with_retry(|| {
            let signed = sign_request(
                &self.config,
                "PUT",
                &canonical_uri,
                &query,
                &[],
                UNSIGNED_PAYLOAD,
            )?;
            let req = apply_signed_headers(self.http.put(&url), &signed).body(chunk.to_vec());
            Ok(req)
        })?;

        if !response.status().is_success() {
            return Err(http_error_from_response(response));
        }

        extract_etag(response.headers()).ok_or_else(|| {
            S3Error::Xml(format!(
                "UploadPart response for part {part_number} missing ETag header"
            ))
        })
    }

    fn complete_multipart_upload(
        &self,
        key: &str,
        upload_id: &str,
        parts: &[(u32, String)],
    ) -> Result<Option<String>, S3Error> {
        let endpoint = self.config.normalized_endpoint();
        let canonical_uri =
            build_object_path(self.config.force_path_style, &self.config.bucket, key);
        let base_url = build_object_url(
            &endpoint,
            self.config.force_path_style,
            &self.config.bucket,
            key,
        )?;
        let query = vec![("uploadId".to_string(), upload_id.to_string())];
        let url = append_query_string(&base_url, &query);

        let xml_body = build_complete_multipart_xml(parts);
        let payload_hash = sha256_hex(xml_body.as_bytes());
        let extra_headers = vec![("content-type".to_string(), "application/xml".to_string())];

        let response = self.send_with_retry(|| {
            let signed = sign_request(
                &self.config,
                "POST",
                &canonical_uri,
                &query,
                &extra_headers,
                &payload_hash,
            )?;
            let req = apply_signed_headers(self.http.post(&url), &signed).body(xml_body.clone());
            Ok(req)
        })?;

        if !response.status().is_success() {
            return Err(http_error_from_response(response));
        }

        let header_etag = extract_etag(response.headers());
        let body = response
            .text()
            .map_err(|e| S3Error::Request(e.to_string()))?;
        if body.contains("<Error>") {
            let msg = extract_xml_tag(&body, "Message").unwrap_or(body);
            return Err(S3Error::Http {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("CompleteMultipartUpload returned error: {msg}"),
            });
        }
        let xml_etag = extract_xml_tag(&body, "ETag").map(|s| trim_quotes(&s));
        Ok(xml_etag.or(header_etag))
    }

    fn abort_multipart_upload(&self, key: &str, upload_id: &str) -> Result<(), S3Error> {
        let endpoint = self.config.normalized_endpoint();
        let canonical_uri =
            build_object_path(self.config.force_path_style, &self.config.bucket, key);
        let base_url = build_object_url(
            &endpoint,
            self.config.force_path_style,
            &self.config.bucket,
            key,
        )?;
        let query = vec![("uploadId".to_string(), upload_id.to_string())];
        let url = append_query_string(&base_url, &query);
        let empty_hash = sha256_hex(&[]);

        let signed = sign_request(
            &self.config,
            "DELETE",
            &canonical_uri,
            &query,
            &[],
            &empty_hash,
        )?;
        let response = apply_signed_headers(self.http.delete(&url), &signed)
            .send()
            .map_err(|e| S3Error::Request(e.to_string()))?;

        if !response.status().is_success() && response.status() != StatusCode::NOT_FOUND {
            return Err(http_error_from_response(response));
        }
        Ok(())
    }

    /// Stream an object directly to `dest_path`, returning its headers and `x-amz-meta-*` metadata.
    pub fn get_object_to_file(
        &self,
        key: &str,
        dest_path: &Path,
    ) -> Result<GetObjectResult, S3Error> {
        let endpoint = self.config.normalized_endpoint();
        let canonical_uri =
            build_object_path(self.config.force_path_style, &self.config.bucket, key);
        let url = build_object_url(
            &endpoint,
            self.config.force_path_style,
            &self.config.bucket,
            key,
        )?;
        let empty_hash = sha256_hex(&[]);

        let mut last_err: Option<S3Error> = None;
        for attempt in 0..=self.max_retries {
            let signed = sign_request(&self.config, "GET", &canonical_uri, &[], &[], &empty_hash)?;
            let send_result = apply_signed_headers(self.http.get(&url), &signed).send();
            match send_result {
                Ok(mut response) => {
                    let status = response.status();
                    if status == StatusCode::NOT_FOUND {
                        return Err(S3Error::NotFound(key.to_string()));
                    }
                    if is_retryable_status(status) && attempt < self.max_retries {
                        last_err = Some(http_error_from_response(response));
                        self.sleep_backoff(attempt);
                        continue;
                    }
                    if !status.is_success() {
                        return Err(http_error_from_response(response));
                    }

                    let content_length = parse_content_length(response.headers());
                    let etag = extract_etag(response.headers());
                    let metadata = extract_amz_metadata(response.headers());

                    let mut file = File::create(dest_path)?;
                    if let Err(copy_err) = io::copy(&mut response, &mut file) {
                        if attempt < self.max_retries {
                            last_err = Some(S3Error::Io(copy_err));
                            self.sleep_backoff(attempt);
                            continue;
                        }
                        return Err(S3Error::Io(copy_err));
                    }

                    return Ok(GetObjectResult {
                        content_length,
                        etag,
                        metadata,
                    });
                }
                Err(err) => {
                    if is_retryable_reqwest_error(&err) && attempt < self.max_retries {
                        last_err = Some(S3Error::Request(err.to_string()));
                        self.sleep_backoff(attempt);
                        continue;
                    }
                    return Err(S3Error::Request(err.to_string()));
                }
            }
        }

        Err(last_err.unwrap_or_else(|| S3Error::Request("GET failed after retries".to_string())))
    }

    /// List all objects under `prefix` using `ListObjectsV2` with automatic
    /// `continuation-token` pagination.
    pub fn list_objects_v2(&self, prefix: &str) -> Result<Vec<S3Object>, S3Error> {
        let endpoint = self.config.normalized_endpoint();
        let canonical_uri = build_bucket_path(self.config.force_path_style, &self.config.bucket);
        let base_url =
            build_bucket_url(&endpoint, self.config.force_path_style, &self.config.bucket)?;
        let empty_hash = sha256_hex(&[]);

        let mut all_objects = Vec::new();
        let mut continuation_token: Option<String> = None;

        loop {
            let mut query = vec![("list-type".to_string(), "2".to_string())];
            if !prefix.is_empty() {
                query.push(("prefix".to_string(), prefix.to_string()));
            }
            if let Some(ref token) = continuation_token {
                query.push(("continuation-token".to_string(), token.clone()));
            }
            let url = append_query_string(&base_url, &query);

            let response = self.send_with_retry(|| {
                let signed = sign_request(
                    &self.config,
                    "GET",
                    &canonical_uri,
                    &query,
                    &[],
                    &empty_hash,
                )?;
                let req = apply_signed_headers(self.http.get(&url), &signed);
                Ok(req)
            })?;

            if !response.status().is_success() {
                return Err(http_error_from_response(response));
            }

            let xml = response
                .text()
                .map_err(|e| S3Error::Request(e.to_string()))?;
            let page = parse_list_objects_v2_xml(&xml)?;
            all_objects.extend(page.objects);

            if page.is_truncated {
                match page.next_continuation_token {
                    Some(next) if Some(&next) != continuation_token.as_ref() => {
                        continuation_token = Some(next);
                    }
                    _ => break,
                }
            } else {
                break;
            }
        }

        Ok(all_objects)
    }

    fn send_with_retry<F>(&self, mut build_request: F) -> Result<Response, S3Error>
    where
        F: FnMut() -> Result<reqwest::blocking::RequestBuilder, S3Error>,
    {
        let mut last_err: Option<S3Error> = None;
        for attempt in 0..=self.max_retries {
            let req = build_request()?;
            match req.send() {
                Ok(response) => {
                    if is_retryable_status(response.status()) && attempt < self.max_retries {
                        last_err = Some(http_error_from_response(response));
                        self.sleep_backoff(attempt);
                        continue;
                    }
                    return Ok(response);
                }
                Err(err) => {
                    if is_retryable_reqwest_error(&err) && attempt < self.max_retries {
                        last_err = Some(S3Error::Request(err.to_string()));
                        self.sleep_backoff(attempt);
                        continue;
                    }
                    return Err(S3Error::Request(err.to_string()));
                }
            }
        }
        Err(last_err
            .unwrap_or_else(|| S3Error::Request("Request failed after retries".to_string())))
    }

    fn sleep_backoff(&self, attempt: usize) {
        let factor = 1u32.checked_shl(attempt as u32).unwrap_or(u32::MAX);
        let delay = self
            .base_retry_delay
            .saturating_mul(factor)
            .min(MAX_RETRY_DELAY);
        if !delay.is_zero() {
            thread::sleep(delay);
        }
    }
}

fn is_retryable_status(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

fn is_retryable_reqwest_error(err: &reqwest::Error) -> bool {
    err.is_timeout() || err.is_connect() || err.is_request() || err.is_body()
}

fn http_error_from_response(response: Response) -> S3Error {
    let status = response.status();
    let body = response.text().unwrap_or_default();
    let message = extract_xml_tag(&body, "Message")
        .or_else(|| {
            let trimmed = body.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.chars().take(512).collect())
            }
        })
        .unwrap_or_default();
    S3Error::Http { status, message }
}

fn apply_signed_headers(
    mut req: reqwest::blocking::RequestBuilder,
    signed: &SignedHeaders,
) -> reqwest::blocking::RequestBuilder {
    req = req
        .header("host", &signed.host)
        .header("x-amz-content-sha256", &signed.content_sha256)
        .header("x-amz-date", &signed.amz_date)
        .header("authorization", &signed.authorization);
    if let Some(ref token) = signed.security_token {
        req = req.header("x-amz-security-token", token);
    }
    for (name, value) in &signed.extra_headers {
        req = req.header(name.as_str(), value.as_str());
    }
    req
}

fn metadata_to_headers(metadata: &BTreeMap<String, String>) -> Vec<(String, String)> {
    metadata
        .iter()
        .map(|(k, v)| {
            let lower = k.trim().to_ascii_lowercase();
            let header_name = if lower.starts_with("x-amz-meta-") {
                lower
            } else {
                format!("x-amz-meta-{lower}")
            };
            (header_name, v.trim().to_string())
        })
        .collect()
}

fn extract_amz_metadata(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        if let Some(meta_key) = lower.strip_prefix("x-amz-meta-")
            && let Ok(val) = value.to_str()
        {
            map.insert(meta_key.to_string(), val.to_string());
        }
    }
    map
}

fn extract_etag(headers: &HeaderMap) -> Option<String> {
    headers
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(trim_quotes)
}

fn trim_quotes(value: &str) -> String {
    value.trim().trim_matches('"').to_string()
}

fn parse_content_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
}

fn calculate_part_size(file_size: u64, min_part_size: u64) -> u64 {
    let min_for_limit = file_size.div_ceil(MAX_MULTIPART_PARTS);
    min_part_size.max(min_for_limit).max(1)
}

fn read_full_chunk(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        match reader.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

// ── SigV4 Signing ─────────────────────────────────────────────────────────────

/// Sign an S3 HTTP request using AWS Signature Version 4 at the current UTC time.
pub fn sign_request(
    config: &S3Config,
    method: &str,
    canonical_uri: &str,
    query_params: &[(String, String)],
    extra_headers: &[(String, String)],
    payload_hash: &str,
) -> Result<SignedHeaders, S3Error> {
    sign_request_at(
        config,
        method,
        canonical_uri,
        query_params,
        extra_headers,
        payload_hash,
        Utc::now(),
    )
}

/// Sign an S3 HTTP request using AWS Signature Version 4 at a specific UTC timestamp.
pub fn sign_request_at(
    config: &S3Config,
    method: &str,
    canonical_uri: &str,
    query_params: &[(String, String)],
    extra_headers: &[(String, String)],
    payload_hash: &str,
    datetime: DateTime<Utc>,
) -> Result<SignedHeaders, S3Error> {
    let endpoint = config.normalized_endpoint();
    let host = build_host(&endpoint, config.force_path_style, &config.bucket)?;
    let amz_date = datetime.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = datetime.format("%Y%m%d").to_string();
    let credential_scope = format!("{date_stamp}/{}/{S3_SERVICE}/{S3_REQUEST}", config.region);

    let mut headers_map: BTreeMap<String, String> = BTreeMap::new();
    headers_map.insert("host".to_string(), host.clone());
    headers_map.insert("x-amz-content-sha256".to_string(), payload_hash.to_string());
    headers_map.insert("x-amz-date".to_string(), amz_date.clone());
    if let Some(ref token) = config.session_token {
        headers_map.insert("x-amz-security-token".to_string(), token.trim().to_string());
    }

    let mut normalized_extra = Vec::with_capacity(extra_headers.len());
    for (k, v) in extra_headers {
        let lower = k.trim().to_ascii_lowercase();
        let trimmed = v.trim().to_string();
        headers_map.insert(lower.clone(), trimmed.clone());
        normalized_extra.push((lower, trimmed));
    }

    let mut canonical_headers = String::new();
    let mut signed_header_names = Vec::with_capacity(headers_map.len());
    for (name, value) in &headers_map {
        canonical_headers.push_str(name);
        canonical_headers.push(':');
        canonical_headers.push_str(value);
        canonical_headers.push('\n');
        signed_header_names.push(name.as_str());
    }
    let signed_headers = signed_header_names.join(";");
    let canonical_query = canonical_query_string(query_params);

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let canonical_request_hash = sha256_hex(canonical_request.as_bytes());
    let string_to_sign =
        format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{canonical_request_hash}");
    let signing_key = derive_signing_key(&config.secret_key, &date_stamp, &config.region)?;
    let signature = hmac_hex(&signing_key, &string_to_sign)?;
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        config.access_key
    );

    Ok(SignedHeaders {
        host,
        amz_date,
        content_sha256: payload_hash.to_string(),
        authorization,
        security_token: config.session_token.clone(),
        extra_headers: normalized_extra,
    })
}

/// Build an AWS SigV4 canonical query string (RFC 3986 encoded, lexicographically sorted).
pub fn canonical_query_string(params: &[(String, String)]) -> String {
    let mut encoded: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (encode_uri_component(k), encode_uri_component(v)))
        .collect();
    encoded.sort();
    encoded
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

fn append_query_string(base_url: &str, params: &[(String, String)]) -> String {
    let query = canonical_query_string(params);
    if query.is_empty() {
        base_url.to_string()
    } else {
        format!("{base_url}?{query}")
    }
}

// ── URL & Key Helpers ─────────────────────────────────────────────────────────

pub fn normalize_endpoint(endpoint: &str) -> String {
    if endpoint.starts_with("http://") || endpoint.starts_with("https://") {
        endpoint.to_string()
    } else {
        format!("https://{endpoint}")
    }
}

pub fn build_host(endpoint: &str, force_path_style: bool, bucket: &str) -> Result<String, S3Error> {
    let parsed = reqwest::Url::parse(endpoint).map_err(|e| S3Error::Config(e.to_string()))?;
    let endpoint_host = parsed
        .host_str()
        .ok_or_else(|| S3Error::Config("Invalid endpoint: missing host.".to_string()))?;
    let host = if force_path_style {
        endpoint_host.to_string()
    } else {
        format!("{bucket}.{endpoint_host}")
    };
    if let Some(port) = parsed.port() {
        Ok(format!("{host}:{port}"))
    } else {
        Ok(host)
    }
}

pub fn build_object_url(
    endpoint: &str,
    force_path_style: bool,
    bucket: &str,
    key: &str,
) -> Result<String, S3Error> {
    let parsed = reqwest::Url::parse(endpoint).map_err(|e| S3Error::Config(e.to_string()))?;
    let scheme = parsed.scheme();
    let host = parsed
        .host_str()
        .ok_or_else(|| S3Error::Config("Invalid endpoint: missing host.".to_string()))?;
    let port_suffix = parsed
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    let encoded_key = encode_object_key(key);
    let url = if force_path_style {
        format!("{scheme}://{host}{port_suffix}/{bucket}/{encoded_key}")
    } else {
        format!("{scheme}://{bucket}.{host}{port_suffix}/{encoded_key}")
    };
    Ok(url)
}

pub fn build_bucket_url(
    endpoint: &str,
    force_path_style: bool,
    bucket: &str,
) -> Result<String, S3Error> {
    let parsed = reqwest::Url::parse(endpoint).map_err(|e| S3Error::Config(e.to_string()))?;
    let scheme = parsed.scheme();
    let host = parsed
        .host_str()
        .ok_or_else(|| S3Error::Config("Invalid endpoint: missing host.".to_string()))?;
    let port_suffix = parsed
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    let url = if force_path_style {
        format!("{scheme}://{host}{port_suffix}/{bucket}")
    } else {
        format!("{scheme}://{bucket}.{host}{port_suffix}/")
    };
    Ok(url)
}

pub fn build_object_path(force_path_style: bool, bucket: &str, key: &str) -> String {
    let encoded_key = encode_object_key(key);
    if force_path_style {
        format!("/{bucket}/{encoded_key}")
    } else {
        format!("/{encoded_key}")
    }
}

pub fn build_bucket_path(force_path_style: bool, bucket: &str) -> String {
    if force_path_style {
        format!("/{bucket}")
    } else {
        "/".to_string()
    }
}

pub fn build_public_url(config: &S3Config, key: &str) -> Result<String, S3Error> {
    if let Some(ref base_url) = config.public_base_url {
        let base = base_url.trim_end_matches('/');
        return Ok(format!("{base}/{}", encode_object_key(key)));
    }
    let endpoint = config.normalized_endpoint();
    build_object_url(&endpoint, config.force_path_style, &config.bucket, key)
}

pub fn compose_object_key(prefix: Option<&str>, name: &str) -> String {
    match prefix {
        Some(prefix) if !prefix.trim().is_empty() => {
            let normalized = prefix.trim_matches('/');
            if normalized.is_empty() {
                name.to_string()
            } else {
                format!("{normalized}/{name}")
            }
        }
        _ => name.to_string(),
    }
}

pub fn encode_uri_component(value: &str) -> String {
    utf8_percent_encode(value, AWS_URI_ENCODE_SET).to_string()
}

pub fn encode_object_key(key: &str) -> String {
    key.split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/")
}

pub fn parse_bool(value: &str) -> Result<bool, S3Error> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(S3Error::Config(format!("Invalid boolean value: `{value}`"))),
    }
}

// ── Crypto Helpers ────────────────────────────────────────────────────────────

pub fn sha256_file_hex(path: &Path) -> Result<String, S3Error> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 8192];
    loop {
        let bytes_read = file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn sha256_hex(input: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input);
    hex::encode(hasher.finalize())
}

fn derive_signing_key(secret_key: &str, date: &str, region: &str) -> Result<Vec<u8>, S3Error> {
    let k_secret = format!("AWS4{secret_key}");
    let k_date = hmac_bytes(k_secret.as_bytes(), date)?;
    let k_region = hmac_bytes(&k_date, region)?;
    let k_service = hmac_bytes(&k_region, S3_SERVICE)?;
    hmac_bytes(&k_service, S3_REQUEST)
}

fn hmac_bytes(key: &[u8], message: &str) -> Result<Vec<u8>, S3Error> {
    let mut mac = HmacSha256::new_from_slice(key).map_err(|e| S3Error::Signing(e.to_string()))?;
    mac.update(message.as_bytes());
    Ok(mac.finalize().into_bytes().to_vec())
}

fn hmac_hex(key: &[u8], message: &str) -> Result<String, S3Error> {
    Ok(hex::encode(hmac_bytes(key, message)?))
}

// ── Lightweight XML Parsing & Building ────────────────────────────────────────

struct ListObjectsV2Page {
    objects: Vec<S3Object>,
    is_truncated: bool,
    next_continuation_token: Option<String>,
}

fn parse_list_objects_v2_xml(xml: &str) -> Result<ListObjectsV2Page, S3Error> {
    let is_truncated = extract_xml_tag(xml, "IsTruncated")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let next_continuation_token =
        extract_xml_tag(xml, "NextContinuationToken").filter(|s| !s.is_empty());

    let mut objects = Vec::new();
    for block in extract_xml_blocks(xml, "Contents") {
        if let Some(key) = extract_xml_tag(block, "Key") {
            let size = extract_xml_tag(block, "Size").and_then(|s| s.trim().parse::<u64>().ok());
            let etag = extract_xml_tag(block, "ETag").map(|s| trim_quotes(&s));
            objects.push(S3Object { key, size, etag });
        }
    }

    Ok(ListObjectsV2Page {
        objects,
        is_truncated,
        next_continuation_token,
    })
}

fn parse_create_multipart_upload_xml(xml: &str) -> Result<String, S3Error> {
    extract_xml_tag(xml, "UploadId")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| S3Error::Xml("Missing <UploadId> in CreateMultipartUpload response".into()))
}

fn build_complete_multipart_xml(parts: &[(u32, String)]) -> String {
    let mut xml = String::from("<CompleteMultipartUpload>");
    for (part_number, etag) in parts {
        let escaped_etag = escape_xml(&format!("\"{}\"", trim_quotes(etag)));
        xml.push_str(&format!(
            "<Part><PartNumber>{part_number}</PartNumber><ETag>{escaped_etag}</ETag></Part>"
        ));
    }
    xml.push_str("</CompleteMultipartUpload>");
    xml
}

fn extract_xml_blocks<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open_prefix = format!("<{tag}");
    let close_tag = format!("</{tag}>");
    let mut blocks = Vec::new();
    let mut cursor = 0;

    while let Some(rel_start) = xml[cursor..].find(&open_prefix) {
        let start = cursor + rel_start;
        let after_name = start + open_prefix.len();
        // Ensure exact tag name boundary ('>' or whitespace)
        match xml.as_bytes().get(after_name) {
            Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') => {}
            _ => {
                cursor = after_name;
                continue;
            }
        }
        let Some(rel_gt) = xml[after_name..].find('>') else {
            break;
        };
        let content_start = after_name + rel_gt + 1;
        // Skip self-closing tags like <Contents/>
        if xml[after_name..content_start - 1].ends_with('/') {
            cursor = content_start;
            continue;
        }
        let Some(rel_end) = xml[content_start..].find(&close_tag) else {
            break;
        };
        let content_end = content_start + rel_end;
        blocks.push(&xml[content_start..content_end]);
        cursor = content_end + close_tag.len();
    }

    blocks
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    extract_xml_blocks(xml, tag)
        .into_iter()
        .next()
        .map(unescape_xml)
}

fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn unescape_xml(input: &str) -> String {
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::collections::HashMap;

    fn sample_config() -> S3Config {
        S3Config {
            endpoint: "https://s3.us-east-1.amazonaws.com".to_string(),
            region: "us-east-1".to_string(),
            access_key: "AKIAIOSFODNN7EXAMPLE".to_string(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
            session_token: None,
            bucket: "examplebucket".to_string(),
            key_prefix: Some("artifacts".to_string()),
            public_base_url: None,
            force_path_style: true,
        }
    }

    #[test]
    fn canonical_query_string_sorts_and_encodes() {
        let params = vec![
            ("prefix".to_string(), "artifacts/a b/".to_string()),
            ("list-type".to_string(), "2".to_string()),
            ("continuation-token".to_string(), "abc+123/==".to_string()),
        ];
        assert_eq!(
            canonical_query_string(&params),
            "continuation-token=abc%2B123%2F%3D%3D&list-type=2&prefix=artifacts%2Fa%20b%2F"
        );
    }

    #[test]
    fn canonical_query_string_keeps_empty_value_equals() {
        let params = vec![("uploads".to_string(), String::new())];
        assert_eq!(canonical_query_string(&params), "uploads=");
    }

    #[test]
    fn sign_request_is_deterministic_and_includes_metadata_and_session_token() {
        let mut cfg = sample_config();
        cfg.session_token = Some("SESSION_TOKEN_123".to_string());
        let dt = Utc.with_ymd_and_hms(2025, 1, 15, 12, 0, 0).unwrap();
        let signed = sign_request_at(
            &cfg,
            "PUT",
            "/examplebucket/artifacts/demo.zip",
            &[],
            &[(
                "x-amz-meta-fastforge-sha256".to_string(),
                "deadbeef".to_string(),
            )],
            UNSIGNED_PAYLOAD,
            dt,
        )
        .unwrap();

        assert_eq!(signed.amz_date, "20250115T120000Z");
        assert_eq!(signed.host, "s3.us-east-1.amazonaws.com");
        assert!(signed.authorization.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20250115/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-meta-fastforge-sha256;x-amz-security-token, Signature="
        ));
    }

    #[test]
    fn parse_list_objects_v2_xml_handles_pagination_and_entities() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>my-bucket</Name>
  <IsTruncated>true</IsTruncated>
  <NextContinuationToken>token&amp;1</NextContinuationToken>
  <Contents>
    <Key>artifacts/owner/repo/123/a&amp;b.zip</Key>
    <Size>42</Size>
    <ETag>&quot;abc123&quot;</ETag>
  </Contents>
  <Contents>
    <Key>artifacts/owner/repo/123/c.zip</Key>
    <Size>100</Size>
    <ETag>"def456"</ETag>
  </Contents>
</ListBucketResult>"#;

        let page = parse_list_objects_v2_xml(xml).unwrap();
        assert!(page.is_truncated);
        assert_eq!(page.next_continuation_token.as_deref(), Some("token&1"));
        assert_eq!(page.objects.len(), 2);
        assert_eq!(page.objects[0].key, "artifacts/owner/repo/123/a&b.zip");
        assert_eq!(page.objects[0].size, Some(42));
        assert_eq!(page.objects[0].etag.as_deref(), Some("abc123"));
        assert_eq!(page.objects[1].key, "artifacts/owner/repo/123/c.zip");
        assert_eq!(page.objects[1].etag.as_deref(), Some("def456"));
    }

    #[test]
    fn parse_create_multipart_upload_xml_extracts_upload_id() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<InitiateMultipartUploadResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Bucket>example-bucket</Bucket>
  <Key>example-object</Key>
  <UploadId>VXBsb2FkIElEIGZvciA2aWWpbmcncyBteS1tb3ZpZS5tMnRzIHVwbG9hZA</UploadId>
</InitiateMultipartUploadResult>"#;
        let id = parse_create_multipart_upload_xml(xml).unwrap();
        assert_eq!(
            id,
            "VXBsb2FkIElEIGZvciA2aWWpbmcncyBteS1tb3ZpZS5tMnRzIHVwbG9hZA"
        );
    }

    #[test]
    fn env_precedence_prefers_artifact_specific_then_s3_then_aws() {
        let mut env = HashMap::new();
        env.insert(ENV_AWS_ENDPOINT_URL, "https://aws-generic.example.com");
        env.insert(ENV_AWS_ENDPOINT_URL_S3, "https://aws-s3.example.com");
        env.insert(ENV_S3_ENDPOINT, "https://s3.example.com");
        env.insert(ENV_ARTIFACT_S3_ENDPOINT, "https://artifact.example.com");
        env.insert(ENV_S3_BUCKET, "s3-bucket");
        env.insert(ENV_ARTIFACT_S3_BUCKET, "artifact-bucket");
        env.insert(ENV_AWS_REGION, "eu-west-1");
        env.insert(ENV_S3_REGION, "ap-east-1");
        env.insert(ENV_AWS_ACCESS_KEY_ID, "aws-ak");
        env.insert(ENV_S3_ACCESS_KEY, "s3-ak");
        env.insert(ENV_AWS_SECRET_ACCESS_KEY, "aws-sk");
        env.insert(ENV_AWS_SESSION_TOKEN, "aws-token");
        env.insert(ENV_ARTIFACT_S3_SESSION_TOKEN, "artifact-token");
        env.insert(ENV_ARTIFACT_S3_FORCE_PATH_STYLE, "false");
        env.insert(ENV_S3_PUBLIC_BASE_URL, "https://cdn.example.com");

        let cfg = S3Config::from_artifact_env_with(|k| env.get(k).map(|v| (*v).to_string()))
            .expect("config should load");
        assert_eq!(cfg.endpoint, "https://artifact.example.com");
        assert_eq!(cfg.bucket, "artifact-bucket");
        assert_eq!(cfg.region, "ap-east-1");
        assert_eq!(cfg.access_key, "s3-ak");
        assert_eq!(cfg.secret_key, "aws-sk");
        assert_eq!(cfg.session_token.as_deref(), Some("artifact-token"));
        assert_eq!(cfg.key_prefix.as_deref(), Some("artifacts"));
        assert!(!cfg.force_path_style);
        assert_eq!(
            cfg.public_base_url.as_deref(),
            Some("https://cdn.example.com")
        );
    }

    #[test]
    fn env_empty_key_prefix_disables_default_prefix() {
        let mut env = HashMap::new();
        env.insert(ENV_S3_ENDPOINT, "https://s3.example.com");
        env.insert(ENV_S3_BUCKET, "my-bucket");
        env.insert(ENV_S3_ACCESS_KEY, "ak");
        env.insert(ENV_S3_SECRET_KEY, "sk");
        env.insert(ENV_ARTIFACT_S3_KEY_PREFIX, "");

        let cfg = S3Config::from_artifact_env_with(|k| env.get(k).map(|v| (*v).to_string()))
            .expect("config should load");
        assert_eq!(cfg.key_prefix, None);
    }

    #[test]
    fn calculate_part_size_respects_10000_part_limit() {
        assert_eq!(
            calculate_part_size(100 * 1024 * 1024, DEFAULT_MIN_PART_SIZE),
            DEFAULT_MIN_PART_SIZE
        );
        // 200 GiB -> > 16 MiB * 10_000 (160 GiB), so part size scales up
        let huge = 200 * 1024 * 1024 * 1024u64;
        let part_size = calculate_part_size(huge, DEFAULT_MIN_PART_SIZE);
        assert!(part_size > DEFAULT_MIN_PART_SIZE);
        assert!(huge.div_ceil(part_size) <= MAX_MULTIPART_PARTS);
    }
}
