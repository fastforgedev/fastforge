pub mod api;
pub mod app;
pub mod bundle;
pub mod catalog;
pub mod deobfuscation;
pub mod edit;
pub mod track;

use anyhow::{Result, anyhow};
use serde_json::Value;

pub(crate) async fn ensure_success(response: reqwest::Response) -> Result<reqwest::Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.text().await.unwrap_or_default();
    if let Ok(value) = serde_json::from_str::<Value>(&body)
        && let Some(message) = value.pointer("/error/message").and_then(Value::as_str)
        && !message.trim().is_empty()
    {
        return Err(anyhow!(
            "Google Play API error ({status}): {}",
            message.trim()
        ));
    }
    if body.trim().is_empty() {
        Err(anyhow!("Google Play API error ({status})"))
    } else {
        Err(anyhow!("Google Play API error ({status}): {}", body.trim()))
    }
}
