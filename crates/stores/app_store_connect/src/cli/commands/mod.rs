pub mod api;
pub mod app;
pub mod build;
pub mod catalog;
pub mod cert;
pub mod profile;
pub mod submission;
pub mod testflight;
pub mod version;

use anyhow::{Result, anyhow};
use base64::Engine as _;
use serde_json::Value;

pub(crate) async fn ensure_success(response: reqwest::Response) -> Result<reqwest::Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.text().await.unwrap_or_default();
    if let Ok(value) = serde_json::from_str::<Value>(&body)
        && let Some(errors) = value.get("errors").and_then(Value::as_array)
    {
        let messages = errors
            .iter()
            .filter_map(|err| {
                let detail = err.get("detail").and_then(Value::as_str);
                let title = err.get("title").and_then(Value::as_str);
                match (title, detail) {
                    (Some(t), Some(d)) if !d.is_empty() => Some(format!("{t}: {d}")),
                    (_, Some(d)) if !d.is_empty() => Some(d.to_string()),
                    (Some(t), _) if !t.is_empty() => Some(t.to_string()),
                    _ => None,
                }
            })
            .collect::<Vec<_>>();
        if !messages.is_empty() {
            return Err(anyhow!(
                "App Store Connect API error ({status}): {}",
                messages.join("; ")
            ));
        }
    }
    if body.trim().is_empty() {
        Err(anyhow!("App Store Connect API error ({status})"))
    } else {
        Err(anyhow!(
            "App Store Connect API error ({status}): {}",
            body.trim()
        ))
    }
}

pub(crate) fn decode_base64_content(raw: &str, label: &str) -> Result<Vec<u8>> {
    let cleaned: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Err(anyhow!("{label} content is empty"));
    }
    base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .map_err(|err| anyhow!("failed to decode base64 {label} content: {err}"))
}

pub(crate) fn sanitize_filename_stem(value: &str, fallback: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}
