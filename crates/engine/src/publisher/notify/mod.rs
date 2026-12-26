//! Multi-channel release webhook notifications for Feishu (Lark), DingTalk,
//! WeCom (Enterprise WeChat), Slack, and Discord.

use crate::publisher::common::{
    argument, argument_or_env, http_client, resolve_app_version, to_publish_error,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::{SecondsFormat, Utc};
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use hmac::{Hmac, Mac};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};
use sha2::Sha256;
use std::collections::HashMap;
use std::path::Path;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotifyChannel {
    Feishu,
    DingTalk,
    WeCom,
    Slack,
    Discord,
}

impl NotifyChannel {
    pub fn parse(raw: &str) -> Result<Self, PublishError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "feishu" | "lark" => Ok(Self::Feishu),
            "dingtalk" | "ding" => Ok(Self::DingTalk),
            "wecom" | "wechat-work" | "wxwork" => Ok(Self::WeCom),
            "slack" => Ok(Self::Slack),
            "discord" => Ok(Self::Discord),
            other => Err(PublishError::General(format!(
                "Unsupported notification channel `{other}`. Supported channels: feishu, dingtalk, wecom, slack, discord."
            ))),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Feishu => "feishu",
            Self::DingTalk => "dingtalk",
            Self::WeCom => "wecom",
            Self::Slack => "slack",
            Self::Discord => "discord",
        }
    }

    pub fn webhook_env_keys(&self) -> &'static [&'static str] {
        match self {
            Self::Feishu => &["FEISHU_WEBHOOK_URL", "LARK_WEBHOOK_URL"],
            Self::DingTalk => &["DINGTALK_WEBHOOK_URL"],
            Self::WeCom => &["WECOM_WEBHOOK_URL"],
            Self::Slack => &["SLACK_WEBHOOK_URL"],
            Self::Discord => &["DISCORD_WEBHOOK_URL"],
        }
    }

    pub fn secret_env_keys(&self) -> &'static [&'static str] {
        match self {
            Self::Feishu => &["FEISHU_WEBHOOK_SECRET", "LARK_WEBHOOK_SECRET"],
            Self::DingTalk => &["DINGTALK_WEBHOOK_SECRET"],
            Self::WeCom | Self::Slack | Self::Discord => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookEndpoint {
    pub channel: NotifyChannel,
    pub webhook_url: String,
    pub secret: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReleaseNotification {
    pub title: Option<String>,
    pub app_name: Option<String>,
    pub version: Option<String>,
    pub target: Option<String>,
    pub platform: Option<String>,
    pub download_url: Option<String>,
    pub artifact_name: Option<String>,
    pub artifact_size: Option<u64>,
    pub changelog: Option<String>,
    pub extra_fields: Vec<(String, String)>,
}

impl ReleaseNotification {
    pub fn effective_title(&self) -> String {
        if let Some(title) = self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return title.to_string();
        }
        match (
            self.app_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            self.version
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        ) {
            (Some(name), Some(ver)) => format!("{name} v{ver} Released"),
            (Some(name), None) => format!("{name} Released"),
            (None, Some(ver)) => format!("Release v{ver} Published"),
            (None, None) => "New Release Published".to_string(),
        }
    }

    pub fn summary_fields(&self) -> Vec<(String, String)> {
        let mut fields = Vec::new();
        if let Some(app_name) = non_empty(&self.app_name) {
            fields.push(("App".to_string(), app_name.to_string()));
        }
        if let Some(version) = non_empty(&self.version) {
            fields.push(("Version".to_string(), version.to_string()));
        }
        if let Some(platform) = non_empty(&self.platform) {
            fields.push(("Platform".to_string(), platform.to_string()));
        }
        if let Some(target) = non_empty(&self.target) {
            fields.push(("Target".to_string(), target.to_string()));
        }
        if let Some(artifact) = non_empty(&self.artifact_name) {
            fields.push(("Artifact".to_string(), artifact.to_string()));
        }
        if let Some(size) = self.artifact_size {
            fields.push(("Size".to_string(), format_size(size)));
        }
        for (k, v) in &self.extra_fields {
            if !k.trim().is_empty() && !v.trim().is_empty() {
                fields.push((k.clone(), v.clone()));
            }
        }
        fields
    }

    /// Populates `artifact_name` and `artifact_size` from a local file path if
    /// those fields are not already set.
    pub fn enrich_from_artifact_path(&mut self, path: &Path) {
        if self.artifact_name.is_none()
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
        {
            self.artifact_name = Some(name.to_string());
        }
        if self.artifact_size.is_none()
            && let Ok(meta) = std::fs::metadata(path)
            && meta.is_file()
        {
            self.artifact_size = Some(meta.len());
        }
    }
}

pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn non_empty(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// Computes Feishu / Lark custom bot HMAC-SHA256 signature:
/// `base64(HMAC-SHA256(key = "{timestamp_secs}\n{secret}", msg = ""))`.
pub fn feishu_sign(timestamp_secs: i64, secret: &str) -> String {
    let string_to_sign = format!("{timestamp_secs}\n{secret}");
    let mut mac =
        HmacSha256::new_from_slice(string_to_sign.as_bytes()).expect("HMAC accepts any key size");
    mac.update(b"");
    BASE64.encode(mac.finalize().into_bytes())
}

/// Computes DingTalk custom bot signed webhook URL:
/// appends `timestamp={ms}&sign={urlencode(base64(HMAC-SHA256(key = secret, msg = "{ms}\n{secret}")))}`.
pub fn dingtalk_signed_url(base_url: &str, timestamp_ms: i64, secret: &str) -> String {
    let string_to_sign = format!("{timestamp_ms}\n{secret}");
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key size");
    mac.update(string_to_sign.as_bytes());
    let b64 = BASE64.encode(mac.finalize().into_bytes());
    let encoded = utf8_percent_encode(&b64, NON_ALPHANUMERIC).to_string();
    let sep = if base_url.contains('?') { '&' } else { '?' };
    format!("{base_url}{sep}timestamp={timestamp_ms}&sign={encoded}")
}

pub fn build_feishu_payload(
    notification: &ReleaseNotification,
    timestamp_secs: i64,
    secret: Option<&str>,
) -> Value {
    let title = notification.effective_title();
    let mut elements: Vec<Value> = Vec::new();

    let fields = notification.summary_fields();
    if !fields.is_empty() {
        let card_fields: Vec<Value> = fields
            .iter()
            .map(|(k, v)| {
                json!({
                    "is_short": true,
                    "text": {
                        "tag": "lark_md",
                        "content": format!("**{k}**\n{v}")
                    }
                })
            })
            .collect();
        elements.push(json!({
            "tag": "div",
            "fields": card_fields
        }));
    }

    if let Some(changelog) = non_empty(&notification.changelog) {
        elements.push(json!({ "tag": "hr" }));
        elements.push(json!({
            "tag": "div",
            "text": {
                "tag": "lark_md",
                "content": format!("**Changelog**\n{changelog}")
            }
        }));
    }

    if let Some(url) = non_empty(&notification.download_url) {
        elements.push(json!({
            "tag": "action",
            "actions": [{
                "tag": "button",
                "text": {
                    "tag": "plain_text",
                    "content": "Download Release"
                },
                "type": "primary",
                "url": url
            }]
        }));
    }

    let mut payload = json!({
        "msg_type": "interactive",
        "card": {
            "config": { "wide_screen_mode": true },
            "header": {
                "title": { "tag": "plain_text", "content": title },
                "template": "green"
            },
            "elements": elements
        }
    });

    if let Some(secret) = secret.map(str::trim).filter(|s| !s.is_empty())
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("timestamp".to_string(), json!(timestamp_secs.to_string()));
        obj.insert(
            "sign".to_string(),
            json!(feishu_sign(timestamp_secs, secret)),
        );
    }

    payload
}

pub fn build_dingtalk_payload(notification: &ReleaseNotification) -> Value {
    let title = notification.effective_title();
    let mut md = format!("### {title}\n\n");
    for (k, v) in notification.summary_fields() {
        md.push_str(&format!("- **{k}**: {v}\n"));
    }
    if let Some(changelog) = non_empty(&notification.changelog) {
        md.push_str(&format!("\n**Changelog**\n\n{changelog}\n"));
    }

    if let Some(url) = non_empty(&notification.download_url) {
        json!({
            "msgtype": "actionCard",
            "actionCard": {
                "title": title,
                "text": md,
                "singleTitle": "Download Release",
                "singleURL": url
            }
        })
    } else {
        json!({
            "msgtype": "markdown",
            "markdown": {
                "title": title,
                "text": md
            }
        })
    }
}

pub fn build_wecom_payload(notification: &ReleaseNotification) -> Value {
    let title = notification.effective_title();
    let mut md = format!("### {title}\n");
    for (k, v) in notification.summary_fields() {
        md.push_str(&format!("> **{k}**: {v}\n"));
    }
    if let Some(url) = non_empty(&notification.download_url) {
        let label = non_empty(&notification.artifact_name).unwrap_or("Download Release");
        md.push_str(&format!("> **Download**: [{label}]({url})\n"));
    }
    if let Some(changelog) = non_empty(&notification.changelog) {
        md.push_str(&format!("\n**Changelog**\n{changelog}\n"));
    }

    json!({
        "msgtype": "markdown",
        "markdown": {
            "content": md
        }
    })
}

pub fn build_slack_payload(notification: &ReleaseNotification) -> Value {
    let title = notification.effective_title();
    let mut blocks: Vec<Value> = vec![json!({
        "type": "header",
        "text": {
            "type": "plain_text",
            "text": title,
            "emoji": true
        }
    })];

    let fields = notification.summary_fields();
    if !fields.is_empty() {
        let slack_fields: Vec<Value> = fields
            .iter()
            .map(|(k, v)| {
                json!({
                    "type": "mrkdwn",
                    "text": format!("*{k}:*\n{v}")
                })
            })
            .collect();
        blocks.push(json!({
            "type": "section",
            "fields": slack_fields
        }));
    }

    if let Some(changelog) = non_empty(&notification.changelog) {
        blocks.push(json!({ "type": "divider" }));
        blocks.push(json!({
            "type": "section",
            "text": {
                "type": "mrkdwn",
                "text": format!("*Changelog*\n{changelog}")
            }
        }));
    }

    if let Some(url) = non_empty(&notification.download_url) {
        blocks.push(json!({
            "type": "actions",
            "elements": [{
                "type": "button",
                "text": {
                    "type": "plain_text",
                    "text": "Download Release",
                    "emoji": true
                },
                "style": "primary",
                "url": url
            }]
        }));
    }

    let mut fallback = title;
    if let Some(url) = non_empty(&notification.download_url) {
        fallback.push_str(&format!(" — {url}"));
    }

    json!({
        "text": fallback,
        "blocks": blocks
    })
}

pub fn build_discord_payload(notification: &ReleaseNotification) -> Value {
    let title = notification.effective_title();
    let fields: Vec<Value> = notification
        .summary_fields()
        .into_iter()
        .map(|(name, value)| {
            json!({
                "name": name,
                "value": value,
                "inline": true
            })
        })
        .collect();

    let mut embed = json!({
        "title": title,
        "color": 0x2ecc71,
        "fields": fields,
        "timestamp": Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
    });

    if let Some(obj) = embed.as_object_mut() {
        if let Some(url) = non_empty(&notification.download_url) {
            obj.insert("url".to_string(), json!(url));
        }
        if let Some(changelog) = non_empty(&notification.changelog) {
            obj.insert("description".to_string(), json!(changelog));
        }
    }

    json!({ "embeds": [embed] })
}

pub fn send_notification(
    endpoint: &WebhookEndpoint,
    notification: &ReleaseNotification,
) -> Result<String, PublishError> {
    let url = endpoint.webhook_url.trim();
    if url.is_empty() {
        return Err(PublishError::General(format!(
            "Webhook URL for `{}` cannot be empty.",
            endpoint.channel.as_str()
        )));
    }

    let now = Utc::now();
    let (request_url, payload) = match endpoint.channel {
        NotifyChannel::Feishu => (
            url.to_string(),
            build_feishu_payload(notification, now.timestamp(), endpoint.secret.as_deref()),
        ),
        NotifyChannel::DingTalk => {
            let final_url = match endpoint
                .secret
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(secret) => dingtalk_signed_url(url, now.timestamp_millis(), secret),
                None => url.to_string(),
            };
            (final_url, build_dingtalk_payload(notification))
        }
        NotifyChannel::WeCom => (url.to_string(), build_wecom_payload(notification)),
        NotifyChannel::Slack => (url.to_string(), build_slack_payload(notification)),
        NotifyChannel::Discord => (url.to_string(), build_discord_payload(notification)),
    };

    let client = http_client()?;
    let response = client
        .post(&request_url)
        .json(&payload)
        .send()
        .map_err(to_publish_error)?;

    let status = response.status();
    let body = response.text().unwrap_or_default();
    if !status.is_success() {
        return Err(PublishError::HttpError(format!(
            "{} webhook request failed: status={} {}",
            endpoint.channel.as_str(),
            status,
            body
        )));
    }

    validate_webhook_response(endpoint.channel, &body)?;
    Ok(format!(
        "Sent {} release notification",
        endpoint.channel.as_str()
    ))
}

fn validate_webhook_response(channel: NotifyChannel, body: &str) -> Result<(), PublishError> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let Ok(parsed) = serde_json::from_str::<Value>(trimmed) else {
        return Ok(());
    };
    match channel {
        NotifyChannel::Feishu => {
            let code = parsed
                .get("code")
                .or_else(|| parsed.get("StatusCode"))
                .and_then(Value::as_i64);
            if let Some(code) = code
                && code != 0
            {
                let msg = parsed
                    .get("msg")
                    .or_else(|| parsed.get("StatusMessage"))
                    .and_then(Value::as_str)
                    .unwrap_or(trimmed);
                return Err(PublishError::HttpError(format!(
                    "feishu webhook returned error code {code}: {msg}"
                )));
            }
        }
        NotifyChannel::DingTalk | NotifyChannel::WeCom => {
            if let Some(errcode) = parsed.get("errcode").and_then(Value::as_i64)
                && errcode != 0
            {
                let errmsg = parsed
                    .get("errmsg")
                    .and_then(Value::as_str)
                    .unwrap_or(trimmed);
                return Err(PublishError::HttpError(format!(
                    "{} webhook returned errcode {errcode}: {errmsg}",
                    channel.as_str()
                )));
            }
        }
        NotifyChannel::Slack | NotifyChannel::Discord => {}
    }
    Ok(())
}

/// Resolves a [`WebhookEndpoint`] from explicit CLI/action overrides or environment variables.
pub fn resolve_endpoint(
    channel: NotifyChannel,
    explicit_url: Option<&str>,
    explicit_secret: Option<&str>,
    env: &HashMap<String, String>,
) -> Result<WebhookEndpoint, PublishError> {
    let lookup_env = |keys: &[&str]| -> Option<String> {
        for key in keys {
            if let Some(val) = env.get(*key).filter(|v| !v.trim().is_empty()) {
                return Some(val.clone());
            }
            if let Ok(val) = std::env::var(key)
                && !val.trim().is_empty()
            {
                return Some(val);
            }
        }
        None
    };

    let webhook_url = explicit_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| lookup_env(channel.webhook_env_keys()))
        .ok_or_else(|| {
            PublishError::General(format!(
                "Webhook URL for `{}` is required. Set `{}` or pass the webhook URL explicitly.",
                channel.as_str(),
                channel.webhook_env_keys().join("` / `")
            ))
        })?;

    let secret = explicit_secret
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| lookup_env(channel.secret_env_keys()));

    Ok(WebhookEndpoint {
        channel,
        webhook_url,
        secret,
    })
}

/// Exposes any [`NotifyChannel`] as a standard [`AppPublisher`] target
/// (`feishu`, `dingtalk`, `wecom`, `slack`, `discord`).
pub struct WebhookNotifyPublisher {
    channel: NotifyChannel,
}

impl WebhookNotifyPublisher {
    pub fn for_channel(channel: NotifyChannel) -> Self {
        Self { channel }
    }
}

impl AppPublisher for WebhookNotifyPublisher {
    fn new() -> Self {
        Self {
            channel: NotifyChannel::Slack,
        }
    }

    fn name(&self) -> &str {
        self.channel.as_str()
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_publish(
        &self,
        config: &PublishConfig,
        _on_progress: Option<&PublishProgressCallback>,
    ) -> Result<PublishResult, PublishError> {
        let webhook_url = argument_or_env(
            config,
            &["webhook-url", "webhook", "url"],
            self.channel.webhook_env_keys(),
        )
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| {
            PublishError::General(format!(
                "Webhook URL for `{}` is required. Set `{}` or pass `--publish-arg webhook-url=...`.",
                self.channel.as_str(),
                self.channel.webhook_env_keys().join("` / `")
            ))
        })?;

        let secret = argument_or_env(
            config,
            &["secret", "webhook-secret"],
            self.channel.secret_env_keys(),
        )
        .filter(|v| !v.trim().is_empty());

        let changelog = match (
            argument(config, &["changelog"]),
            argument(config, &["changelog-file"]),
        ) {
            (Some(text), _) if !text.trim().is_empty() => Some(text),
            (_, Some(path)) if !path.trim().is_empty() => {
                let text = std::fs::read_to_string(&path).map_err(|e| {
                    PublishError::General(format!("Failed to read changelog file `{path}`: {e}"))
                })?;
                Some(text)
            }
            _ => None,
        };

        let mut notification = ReleaseNotification {
            title: argument(config, &["title"]),
            app_name: argument(config, &["app-name"]),
            version: resolve_app_version(config)?.map(|v| v.text),
            target: argument(config, &["release-target", "source-target"]),
            platform: argument(config, &["platform"]),
            download_url: argument(config, &["download-url"]),
            artifact_name: argument(config, &["artifact-name"]),
            artifact_size: None,
            changelog,
            extra_fields: Vec::new(),
        };

        if let Some(path) = config
            .artifact_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            notification.enrich_from_artifact_path(Path::new(path));
        }

        let endpoint = WebhookEndpoint {
            channel: self.channel,
            webhook_url,
            secret,
        };
        let message = send_notification(&endpoint, &notification)?;
        Ok(PublishResult {
            success: true,
            message,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    fn sample_notification() -> ReleaseNotification {
        ReleaseNotification {
            title: Some("Fastforge v2.0.0 Released".to_string()),
            app_name: Some("Fastforge".to_string()),
            version: Some("2.0.0".to_string()),
            target: Some("github".to_string()),
            platform: Some("macos".to_string()),
            download_url: Some("https://example.com/releases/Fastforge-2.0.0.dmg".to_string()),
            artifact_name: Some("Fastforge-2.0.0.dmg".to_string()),
            artifact_size: Some(45_088_768), // 43.00 MB
            changelog: Some("- Added crash symbol upload\n- Added webhook cards".to_string()),
            extra_fields: Vec::new(),
        }
    }

    #[test]
    fn formats_human_readable_sizes() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2.0 KB");
        assert_eq!(format_size(45_088_768), "43.00 MB");
    }

    #[test]
    fn builds_payloads_for_all_five_channels() {
        let n = sample_notification();

        let feishu = build_feishu_payload(&n, 1700000000, Some("feishu-sec"));
        assert_eq!(feishu["msg_type"], "interactive");
        assert_eq!(feishu["timestamp"], "1700000000");
        assert_eq!(feishu["sign"], feishu_sign(1700000000, "feishu-sec"));
        assert_eq!(
            feishu["card"]["header"]["title"]["content"],
            "Fastforge v2.0.0 Released"
        );

        let ding = build_dingtalk_payload(&n);
        assert_eq!(ding["msgtype"], "actionCard");
        assert_eq!(
            ding["actionCard"]["singleURL"],
            "https://example.com/releases/Fastforge-2.0.0.dmg"
        );
        assert!(
            ding["actionCard"]["text"]
                .as_str()
                .unwrap()
                .contains("43.00 MB")
        );

        let signed_url = dingtalk_signed_url(
            "https://oapi.dingtalk.com/robot/send?access_token=abc",
            1700000000000,
            "SEC123",
        );
        assert!(signed_url.contains("&timestamp=1700000000000&sign="));

        let wecom = build_wecom_payload(&n);
        assert_eq!(wecom["msgtype"], "markdown");
        assert!(
            wecom["markdown"]["content"]
                .as_str()
                .unwrap()
                .contains("Fastforge-2.0.0.dmg")
        );

        let slack = build_slack_payload(&n);
        assert_eq!(slack["blocks"][0]["type"], "header");
        assert!(slack["blocks"].as_array().unwrap().len() >= 4);

        let discord = build_discord_payload(&n);
        assert_eq!(discord["embeds"][0]["title"], "Fastforge v2.0.0 Released");
        assert_eq!(
            discord["embeds"][0]["url"],
            "https://example.com/releases/Fastforge-2.0.0.dmg"
        );
    }

    #[test]
    fn sends_notifications_to_mock_webhooks_and_detects_api_errors() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let received = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let received_server = Arc::clone(&received);

        let handle = thread::spawn(move || {
            for _ in 0..6 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let mut header_end = None;
                let mut content_length = 0usize;
                loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if header_end.is_none()
                        && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let headers_str = String::from_utf8_lossy(&raw[..pos]);
                        for line in headers_str.lines() {
                            if let Some((k, v)) = line.split_once(':')
                                && k.eq_ignore_ascii_case("content-length")
                            {
                                content_length = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && raw.len() >= end + content_length
                    {
                        break;
                    }
                }
                let header_end = header_end.unwrap_or(raw.len());
                let headers = String::from_utf8_lossy(&raw[..header_end]).to_string();
                let body = String::from_utf8_lossy(&raw[header_end..]).to_string();
                let path = headers
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("")
                    .to_string();
                let json_body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                received_server
                    .lock()
                    .unwrap()
                    .push((path.clone(), json_body));

                let (status, resp_body) = if path.starts_with("/feishu-err") {
                    ("200 OK", r#"{"code":19021,"msg":"sign match fail"}"#)
                } else if path.starts_with("/feishu") {
                    ("200 OK", r#"{"code":0,"msg":"success"}"#)
                } else if path.starts_with("/dingtalk") || path.starts_with("/wecom") {
                    ("200 OK", r#"{"errcode":0,"errmsg":"ok"}"#)
                } else if path.starts_with("/slack") {
                    ("200 OK", "ok")
                } else {
                    ("204 No Content", "")
                };

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let n = sample_notification();
        for (channel, path, secret) in [
            (NotifyChannel::Feishu, "/feishu", Some("f-sec")),
            (
                NotifyChannel::DingTalk,
                "/dingtalk?access_token=tok",
                Some("d-sec"),
            ),
            (NotifyChannel::WeCom, "/wecom?key=k", None),
            (NotifyChannel::Slack, "/slack", None),
            (NotifyChannel::Discord, "/discord", None),
        ] {
            let ep = WebhookEndpoint {
                channel,
                webhook_url: format!("http://{addr}{path}"),
                secret: secret.map(ToString::to_string),
            };
            send_notification(&ep, &n).unwrap();
        }

        // Verify Feishu non-zero JSON error code is caught even on HTTP 200
        let err_ep = WebhookEndpoint {
            channel: NotifyChannel::Feishu,
            webhook_url: format!("http://{addr}/feishu-err"),
            secret: None,
        };
        let err = send_notification(&err_ep, &n).unwrap_err();
        assert!(err.to_string().contains("19021"));

        handle.join().unwrap();

        let rec = received.lock().unwrap();
        assert_eq!(rec.len(), 6);
        assert!(rec[0].1["sign"].as_str().is_some());
        assert!(rec[1].0.contains("&timestamp=") && rec[1].0.contains("&sign="));
        assert_eq!(rec[2].1["msgtype"], "markdown");
        assert!(rec[3].1["blocks"].is_array());
        assert!(rec[4].1["embeds"].is_array());
    }
}
