use super::SigningStorage;
use crate::signing::SigningError;
use chrono::Utc;
use fastforge_core::signing::Redacted;
use hmac::{Hmac, Mac};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::StatusCode;
use reqwest::blocking::Client;
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

const S3_SERVICE: &str = "s3";
const S3_REQUEST: &str = "aws4_request";
const AWS_URI_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Configuration for the S3-compatible encrypted signing vault.
#[derive(Debug, Clone)]
pub struct S3StorageConfig {
    pub bucket: String,
    pub region: String,
    pub endpoint: Option<String>,
    pub prefix: String,
    pub access_key: Redacted<String>,
    pub secret_key: Redacted<String>,
    pub session_token: Option<Redacted<String>>,
    pub force_path_style: bool,
    pub readonly: bool,
}

/// Pure-Rust AWS SigV4 S3-compatible storage backend (AWS S3, Cloudflare R2, MinIO, OSS, etc.).
pub struct S3Storage {
    config: S3StorageConfig,
    client: Client,
}

impl S3Storage {
    pub fn new(config: S3StorageConfig) -> Result<Self, SigningError> {
        if config.bucket.trim().is_empty() {
            return Err(SigningError::Config("S3 bucket cannot be empty".into()));
        }
        if config.access_key.expose().trim().is_empty()
            || config.secret_key.expose().trim().is_empty()
        {
            return Err(SigningError::Config(
                "S3 access key and secret key are required (set S3_ACCESS_KEY/S3_SECRET_KEY or AWS_ACCESS_KEY_ID/AWS_SECRET_ACCESS_KEY)".into(),
            ));
        }

        let region = if config.region.trim().is_empty() {
            "us-east-1".to_string()
        } else {
            config.region.trim().to_string()
        };
        let prefix = config.prefix.trim_matches('/').to_string();
        let client = Client::builder()
            .build()
            .map_err(|e| SigningError::Storage(format!("failed to create HTTP client: {e}")))?;

        Ok(Self {
            config: S3StorageConfig {
                region,
                prefix,
                ..config
            },
            client,
        })
    }

    fn full_key(&self, key: &str) -> String {
        let clean = key.trim_start_matches('/');
        if self.config.prefix.is_empty() {
            clean.to_string()
        } else if clean.is_empty() {
            format!("{}/", self.config.prefix)
        } else {
            format!("{}/{}", self.config.prefix, clean)
        }
    }

    fn strip_prefix<'a>(&self, full_key: &'a str) -> Option<&'a str> {
        if self.config.prefix.is_empty() {
            Some(full_key.trim_start_matches('/'))
        } else {
            let p = format!("{}/", self.config.prefix);
            full_key.strip_prefix(&p)
        }
    }

    fn resolve_host_and_path(
        &self,
        object_key: Option<&str>,
    ) -> Result<(String, String, String), SigningError> {
        let encoded_key = object_key
            .map(|k| {
                k.split('/')
                    .map(|seg| utf8_percent_encode(seg, AWS_URI_ENCODE_SET).to_string())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .unwrap_or_default();

        if let Some(ep) = &self.config.endpoint {
            let trimmed = ep.trim().trim_end_matches('/');
            let (scheme, host) = if let Some(rest) = trimmed.strip_prefix("https://") {
                ("https", rest)
            } else if let Some(rest) = trimmed.strip_prefix("http://") {
                ("http", rest)
            } else {
                ("https", trimmed)
            };
            let host_only = host.split('/').next().unwrap_or(host);
            let canonical_uri = if encoded_key.is_empty() {
                format!("/{}", self.config.bucket)
            } else {
                format!("/{}/{}", self.config.bucket, encoded_key)
            };
            let url = format!("{scheme}://{host_only}{canonical_uri}");
            Ok((host_only.to_string(), canonical_uri, url))
        } else if self.config.force_path_style {
            let host = format!("s3.{}.amazonaws.com", self.config.region);
            let canonical_uri = if encoded_key.is_empty() {
                format!("/{}", self.config.bucket)
            } else {
                format!("/{}/{}", self.config.bucket, encoded_key)
            };
            let url = format!("https://{host}{canonical_uri}");
            Ok((host, canonical_uri, url))
        } else {
            let host = format!(
                "{}.s3.{}.amazonaws.com",
                self.config.bucket, self.config.region
            );
            let canonical_uri = if encoded_key.is_empty() {
                "/".to_string()
            } else {
                format!("/{encoded_key}")
            };
            let url = format!("https://{host}{canonical_uri}");
            Ok((host, canonical_uri, url))
        }
    }

    fn signed_request(
        &self,
        method: &str,
        object_key: Option<&str>,
        query: &[(&str, String)],
        payload: &[u8],
    ) -> Result<reqwest::blocking::Response, SigningError> {
        let (host, canonical_uri, base_url) = self.resolve_host_and_path(object_key)?;
        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let payload_hash = hex_sha256(payload);

        let mut sorted_query: Vec<(String, String)> = query
            .iter()
            .map(|(k, v)| {
                (
                    utf8_percent_encode(k, AWS_URI_ENCODE_SET).to_string(),
                    utf8_percent_encode(v, AWS_URI_ENCODE_SET).to_string(),
                )
            })
            .collect();
        sorted_query.sort();
        let canonical_query = sorted_query
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("&");

        let mut headers = vec![
            ("host".to_string(), host.clone()),
            ("x-amz-content-sha256".to_string(), payload_hash.clone()),
            ("x-amz-date".to_string(), amz_date.clone()),
        ];
        if let Some(ref token) = self.config.session_token {
            headers.push(("x-amz-security-token".to_string(), token.expose().clone()));
        }
        headers.sort_by(|a, b| a.0.cmp(&b.0));

        let canonical_headers = headers
            .iter()
            .map(|(k, v)| format!("{k}:{v}\n"))
            .collect::<String>();
        let signed_headers = headers
            .iter()
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>()
            .join(";");

        let canonical_request = format!(
            "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
        );
        let scope = format!(
            "{date_stamp}/{}/{S3_SERVICE}/{S3_REQUEST}",
            self.config.region
        );
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            hex_sha256(canonical_request.as_bytes())
        );

        let signing_key = derive_signing_key(
            self.config.secret_key.expose(),
            &date_stamp,
            &self.config.region,
        )?;
        let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes())?);
        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.config.access_key.expose()
        );

        let full_url = if canonical_query.is_empty() {
            base_url
        } else {
            format!("{base_url}?{canonical_query}")
        };

        let req_method = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|e| SigningError::Storage(format!("invalid HTTP method: {e}")))?;
        let mut builder = self
            .client
            .request(req_method, &full_url)
            .header("x-amz-date", &amz_date)
            .header("x-amz-content-sha256", &payload_hash)
            .header("Authorization", authorization);

        if let Some(ref token) = self.config.session_token {
            builder = builder.header("x-amz-security-token", token.expose());
        }
        if !payload.is_empty() {
            builder = builder.body(payload.to_vec());
        }

        builder
            .send()
            .map_err(|e| SigningError::Storage(format!("S3 {method} request failed: {e}")))
    }
}

impl SigningStorage for S3Storage {
    fn list(&self, prefix: &str) -> Result<Vec<String>, SigningError> {
        let full_prefix = self.full_key(prefix);
        let mut keys = Vec::new();
        let mut continuation: Option<String> = None;

        loop {
            let mut query = vec![("list-type", "2".to_string())];
            if !full_prefix.is_empty() {
                query.push(("prefix", full_prefix.clone()));
            }
            if let Some(ref token) = continuation {
                query.push(("continuation-token", token.clone()));
            }

            let resp = self.signed_request("GET", None, &query, &[])?;
            let status = resp.status();
            let body = resp
                .text()
                .map_err(|e| SigningError::Storage(format!("failed to read S3 list body: {e}")))?;
            if !status.is_success() {
                return Err(SigningError::Storage(format!(
                    "S3 list failed (HTTP {}): {}",
                    status.as_u16(),
                    body.trim()
                )));
            }

            for raw_key in parse_xml_tag_values(&body, "Key") {
                if let Some(rel) = self.strip_prefix(&raw_key)
                    && !rel.is_empty()
                {
                    keys.push(rel.to_string());
                }
            }

            let truncated = parse_xml_tag_values(&body, "IsTruncated")
                .first()
                .is_some_and(|v| v.eq_ignore_ascii_case("true"));
            if truncated {
                continuation = parse_xml_tag_values(&body, "NextContinuationToken")
                    .into_iter()
                    .next();
                if continuation.is_none() {
                    break;
                }
            } else {
                break;
            }
        }

        keys.sort();
        Ok(keys)
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, SigningError> {
        let full = self.full_key(key);
        let resp = self.signed_request("GET", Some(&full), &[], &[])?;
        let status = resp.status();
        if status == StatusCode::NOT_FOUND {
            return Err(SigningError::NotFound(key.to_string()));
        }
        if !status.is_success() {
            let body = resp.text().unwrap_or_default();
            return Err(SigningError::Storage(format!(
                "S3 GET `{key}` failed (HTTP {}): {}",
                status.as_u16(),
                body.trim()
            )));
        }
        resp.bytes()
            .map(|b| b.to_vec())
            .map_err(|e| SigningError::Storage(format!("failed to read S3 object `{key}`: {e}")))
    }

    fn put(&self, key: &str, data: &[u8]) -> Result<(), SigningError> {
        if self.config.readonly {
            return Err(SigningError::Readonly);
        }
        let full = self.full_key(key);
        let resp = self.signed_request("PUT", Some(&full), &[], data)?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().unwrap_or_default();
            return Err(SigningError::Storage(format!(
                "S3 PUT `{key}` failed (HTTP {}): {}",
                status.as_u16(),
                body.trim()
            )));
        }
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), SigningError> {
        if self.config.readonly {
            return Err(SigningError::Readonly);
        }
        let full = self.full_key(key);
        let resp = self.signed_request("DELETE", Some(&full), &[], &[])?;
        let status = resp.status();
        if !status.is_success() && status != StatusCode::NO_CONTENT {
            let body = resp.text().unwrap_or_default();
            return Err(SigningError::Storage(format!(
                "S3 DELETE `{key}` failed (HTTP {}): {}",
                status.as_u16(),
                body.trim()
            )));
        }
        Ok(())
    }

    fn commit(&self, _message: &str) -> Result<(), SigningError> {
        Ok(())
    }
}

fn hex_sha256(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<Vec<u8>, SigningError> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|e| SigningError::Storage(format!("HMAC init failed: {e}")))?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn derive_signing_key(
    secret_key: &str,
    date_stamp: &str,
    region: &str,
) -> Result<Vec<u8>, SigningError> {
    let k_date = hmac_sha256(
        format!("AWS4{secret_key}").as_bytes(),
        date_stamp.as_bytes(),
    )?;
    let k_region = hmac_sha256(&k_date, region.as_bytes())?;
    let k_service = hmac_sha256(&k_region, S3_SERVICE.as_bytes())?;
    hmac_sha256(&k_service, S3_REQUEST.as_bytes())
}

/// Minimal XML tag extractor for S3 ListObjectsV2 responses (`<Key>...</Key>`, etc.).
pub(crate) fn parse_xml_tag_values(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut values = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after_open = &rest[start + open.len()..];
        let Some(end) = after_open.find(&close) else {
            break;
        };
        let raw = &after_open[..end];
        values.push(unescape_xml(raw));
        rest = &after_open[end + close.len()..];
    }
    values
}

fn unescape_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_list_objects_v2_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <IsTruncated>false</IsTruncated>
  <Contents><Key>apple/certs/distribution/team.p12.enc</Key></Contents>
  <Contents><Key>apple/profiles/appstore/com.example.app.mobileprovision.enc</Key></Contents>
</ListBucketResult>"#;
        let keys = parse_xml_tag_values(xml, "Key");
        assert_eq!(
            keys,
            vec![
                "apple/certs/distribution/team.p12.enc",
                "apple/profiles/appstore/com.example.app.mobileprovision.enc",
            ]
        );
        assert_eq!(parse_xml_tag_values(xml, "IsTruncated"), vec!["false"]);
    }
}
