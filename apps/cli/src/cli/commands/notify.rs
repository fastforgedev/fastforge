use anyhow::{Result, anyhow};
use clap::Args;
use fastforge_engine::publisher::notify::{
    NotifyChannel, ReleaseNotification, resolve_endpoint, send_notification,
};
use std::collections::HashMap;
use std::path::Path;

use crate::config::DistributeOptions;
use crate::utils::{bright_green, global_variables};

/// Send release notification cards to Feishu, DingTalk, WeCom, Slack, or Discord webhooks.
#[derive(Args, Default)]
pub struct NotifyArgs {
    /// Comma-separated notification channel(s): feishu, dingtalk, wecom, slack, discord.
    #[arg(
        short = 'c',
        long = "channels",
        alias = "channel",
        value_name = "feishu,dingtalk,wecom,slack,discord"
    )]
    pub channels: String,
    /// Card title (defaults to "<app-name> v<version> Released").
    #[arg(long = "title")]
    pub title: Option<String>,
    /// Application name displayed in the card.
    #[arg(long = "app-name")]
    pub app_name: Option<String>,
    /// Application version displayed in the card.
    #[arg(long = "app-version", alias = "version")]
    pub app_version: Option<String>,
    /// Publish target label (e.g., github, appstore, s3).
    #[arg(long = "target")]
    pub target: Option<String>,
    /// Platform label (e.g., macos, windows, android, ios, linux).
    #[arg(long = "platform")]
    pub platform: Option<String>,
    /// Download URL linked from the notification card.
    #[arg(long = "download-url")]
    pub download_url: Option<String>,
    /// Optional local artifact path used to derive filename and file size.
    #[arg(long = "path")]
    pub path: Option<String>,
    /// Inline release changelog text.
    #[arg(long = "changelog")]
    pub changelog: Option<String>,
    /// Path to a file containing release changelog notes.
    #[arg(long = "changelog-file")]
    pub changelog_file: Option<String>,
    /// Explicit webhook URL (used when notifying a single channel).
    #[arg(long = "webhook-url")]
    pub webhook_url: Option<String>,
    /// Explicit webhook signing secret (Feishu or DingTalk, when notifying a single channel).
    #[arg(long = "secret")]
    pub secret: Option<String>,
    #[arg(long = "feishu-webhook-url", help_heading = "Channels")]
    pub feishu_webhook_url: Option<String>,
    #[arg(long = "feishu-secret", help_heading = "Channels")]
    pub feishu_secret: Option<String>,
    #[arg(long = "dingtalk-webhook-url", help_heading = "Channels")]
    pub dingtalk_webhook_url: Option<String>,
    #[arg(long = "dingtalk-secret", help_heading = "Channels")]
    pub dingtalk_secret: Option<String>,
    #[arg(long = "wecom-webhook-url", help_heading = "Channels")]
    pub wecom_webhook_url: Option<String>,
    #[arg(long = "slack-webhook-url", help_heading = "Channels")]
    pub slack_webhook_url: Option<String>,
    #[arg(long = "discord-webhook-url", help_heading = "Channels")]
    pub discord_webhook_url: Option<String>,
}

pub fn parse_channels(raw: &str) -> Result<Vec<NotifyChannel>> {
    let mut channels = Vec::new();
    for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let ch = NotifyChannel::parse(part).map_err(|e| anyhow!(e.to_string()))?;
        if !channels.contains(&ch) {
            channels.push(ch);
        }
    }
    if channels.is_empty() {
        return Err(anyhow!(
            "At least one notification channel must be specified (feishu, dingtalk, wecom, slack, discord)."
        ));
    }
    Ok(channels)
}

pub fn load_changelog(inline: Option<&str>, file_path: Option<&str>) -> Result<Option<String>> {
    if let Some(text) = inline.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(Some(text.to_string()));
    }
    if let Some(path) = file_path.map(str::trim).filter(|s| !s.is_empty()) {
        let content = std::fs::read_to_string(path)
            .map_err(|e| anyhow!("Failed to read changelog file `{path}`: {e}"))?;
        let trimmed = content.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_string()));
        }
    }
    Ok(None)
}

pub async fn execute(args: &NotifyArgs) -> Result<()> {
    let channels = parse_channels(&args.channels)?;
    let environment = global_variables(&DistributeOptions::load()?);

    let changelog = load_changelog(args.changelog.as_deref(), args.changelog_file.as_deref())?;

    let mut notification = ReleaseNotification {
        title: args.title.clone(),
        app_name: args.app_name.clone(),
        version: args.app_version.clone(),
        target: args.target.clone(),
        platform: args.platform.clone(),
        download_url: args.download_url.clone(),
        artifact_name: None,
        artifact_size: None,
        changelog,
        extra_fields: Vec::new(),
    };
    if let Some(path) = args.path.as_deref().filter(|s| !s.trim().is_empty()) {
        notification.enrich_from_artifact_path(Path::new(path));
    }

    let mut url_overrides: HashMap<NotifyChannel, String> = HashMap::new();
    let mut secret_overrides: HashMap<NotifyChannel, String> = HashMap::new();
    if channels.len() == 1 {
        if let Some(u) = &args.webhook_url {
            url_overrides.insert(channels[0], u.clone());
        }
        if let Some(s) = &args.secret {
            secret_overrides.insert(channels[0], s.clone());
        }
    }
    if let Some(u) = &args.feishu_webhook_url {
        url_overrides.insert(NotifyChannel::Feishu, u.clone());
    }
    if let Some(s) = &args.feishu_secret {
        secret_overrides.insert(NotifyChannel::Feishu, s.clone());
    }
    if let Some(u) = &args.dingtalk_webhook_url {
        url_overrides.insert(NotifyChannel::DingTalk, u.clone());
    }
    if let Some(s) = &args.dingtalk_secret {
        secret_overrides.insert(NotifyChannel::DingTalk, s.clone());
    }
    if let Some(u) = &args.wecom_webhook_url {
        url_overrides.insert(NotifyChannel::WeCom, u.clone());
    }
    if let Some(u) = &args.slack_webhook_url {
        url_overrides.insert(NotifyChannel::Slack, u.clone());
    }
    if let Some(u) = &args.discord_webhook_url {
        url_overrides.insert(NotifyChannel::Discord, u.clone());
    }

    dispatch_notifications(
        &channels,
        &notification,
        &url_overrides,
        &secret_overrides,
        &environment,
    )
}

pub fn dispatch_notifications(
    channels: &[NotifyChannel],
    notification: &ReleaseNotification,
    url_overrides: &HashMap<NotifyChannel, String>,
    secret_overrides: &HashMap<NotifyChannel, String>,
    environment: &HashMap<String, String>,
) -> Result<()> {
    let mut errors = Vec::new();
    for &channel in channels {
        let explicit_url = url_overrides.get(&channel).map(String::as_str);
        let explicit_secret = secret_overrides.get(&channel).map(String::as_str);
        let endpoint = match resolve_endpoint(channel, explicit_url, explicit_secret, environment) {
            Ok(ep) => ep,
            Err(e) => {
                errors.push(format!("{}: {e}", channel.as_str()));
                continue;
            }
        };

        let send = || send_notification(&endpoint, notification);
        let result = match tokio::runtime::Handle::try_current() {
            Ok(_) => tokio::task::block_in_place(send),
            Err(_) => send(),
        };
        match result {
            Ok(msg) => println!("{}", bright_green(&msg)),
            Err(e) => errors.push(format!("{}: {e}", channel.as_str())),
        }
    }

    if !errors.is_empty() {
        return Err(anyhow!(
            "Failed to send one or more notifications:\n  - {}",
            errors.join("\n  - ")
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_deduplicates_channel_aliases() {
        let channels = parse_channels("feishu, lark, dingtalk, wxwork, slack, discord").unwrap();
        assert_eq!(
            channels,
            vec![
                NotifyChannel::Feishu,
                NotifyChannel::DingTalk,
                NotifyChannel::WeCom,
                NotifyChannel::Slack,
                NotifyChannel::Discord,
            ]
        );
    }

    #[test]
    fn loads_changelog_inline_or_from_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.md");
        std::fs::write(&file, "- Fixed bug\n").unwrap();

        assert_eq!(
            load_changelog(Some("Inline notes"), Some(&file.to_string_lossy())).unwrap(),
            Some("Inline notes".to_string())
        );
        assert_eq!(
            load_changelog(None, Some(&file.to_string_lossy())).unwrap(),
            Some("- Fixed bug".to_string())
        );
    }
}
