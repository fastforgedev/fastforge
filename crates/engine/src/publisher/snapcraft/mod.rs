//! Publishes `.snap` artifacts to the Ubuntu Snap Store via `snapcraft upload`.

use std::path::Path;

use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};

use crate::publisher::common::{argument, argument_or_env, artifact_path, cli_command, file_name};

pub struct SnapcraftPublisher;

const PUBLISHER_NAME: &str = "snapcraft";
const ENV_STORE_CREDENTIALS: &str = "SNAPCRAFT_STORE_CREDENTIALS";
const ENV_RELEASE_CHANNEL: &str = "SNAPCRAFT_RELEASE_CHANNEL";
const ENV_SNAPCRAFT_BIN: &str = "SNAPCRAFT_BIN";

#[derive(Debug, PartialEq, Eq)]
struct SnapcraftConfig {
    channel: Option<String>,
    snap_name: Option<String>,
    snapcraft_bin: String,
    credentials: Option<String>,
    dry_run: bool,
}

impl SnapcraftConfig {
    fn parse(config: &PublishConfig) -> Result<Self, PublishError> {
        let channel = argument_or_env(config, &["channel", "release"], &[ENV_RELEASE_CHANNEL])
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());
        if let Some(ref ch) = channel {
            validate_channel(ch)?;
        }

        let credentials = match argument(config, &["credentials-file"]) {
            Some(path) => {
                let content = std::fs::read_to_string(&path).map_err(|e| {
                    PublishError::General(format!(
                        "Failed to read Snapcraft credentials file `{path}`: {e}"
                    ))
                })?;
                let trimmed = content.trim().to_string();
                if trimmed.is_empty() {
                    return Err(PublishError::General(format!(
                        "Snapcraft credentials file `{path}` is empty."
                    )));
                }
                Some(trimmed)
            }
            None => config
                .env_var(ENV_STORE_CREDENTIALS)
                .filter(|v| !v.trim().is_empty()),
        };

        let snapcraft_bin = argument_or_env(config, &["snapcraft-bin"], &[ENV_SNAPCRAFT_BIN])
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "snapcraft".to_string());

        let snap_name = argument(config, &["snap-name", "package", "name"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let dry_run = argument(config, &["dry-run"]).is_some_and(|v| {
            matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
        });

        Ok(Self {
            channel,
            snap_name,
            snapcraft_bin,
            credentials,
            dry_run,
        })
    }
}

/// Validates a Snap Store channel specification (e.g. `stable`, `latest/edge`,
/// `2.0/beta,candidate`).
fn validate_channel(channel: &str) -> Result<(), PublishError> {
    let parts: Vec<&str> = channel.split(',').collect();
    if parts.is_empty() {
        return Err(PublishError::General(
            "Snapcraft release channel cannot be empty.".into(),
        ));
    }
    for part in parts {
        let trimmed = part.trim();
        let valid = !trimmed.is_empty()
            && !trimmed.starts_with('-')
            && !trimmed.starts_with('/')
            && !trimmed.ends_with('/')
            && !trimmed.contains("//")
            && trimmed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'));
        if !valid {
            return Err(PublishError::General(format!(
                "Invalid Snapcraft release channel `{channel}`. Expected values such as `stable`, `beta`, `latest/edge`, or comma-separated channels."
            )));
        }
    }
    Ok(())
}

/// Builds `snapcraft upload [--release=<channel>] <artifact>` arguments.
fn upload_arguments(artifact: &str, channel: Option<&str>) -> Vec<String> {
    let mut args = vec!["upload".to_string()];
    if let Some(ch) = channel {
        args.push(format!("--release={ch}"));
    }
    args.push(artifact.to_string());
    args
}

/// Best-effort extraction of `(snap_name, revision)` from `snapcraft upload`
/// stdout/stderr (e.g. `Revision 42 of 'hello-world' created.`).
fn parse_upload_output(output: &str) -> (Option<String>, Option<String>) {
    let mut snap_name = None;
    let mut revision = None;
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(idx) = lower.find("revision ") {
            let rest = &line[idx + "revision ".len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                revision = Some(digits);
            }
        }
        if snap_name.is_none()
            && let Some(first_quote) = line.find('\'')
        {
            let rest = &line[first_quote + 1..];
            if let Some(end_quote) = rest.find('\'') {
                let candidate = rest[..end_quote].trim();
                if !candidate.is_empty()
                    && candidate
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                {
                    snap_name = Some(candidate.to_string());
                }
            }
        }
    }
    (snap_name, revision)
}

fn infer_snap_name_from_filename(file: &str) -> Option<String> {
    let stem = file
        .strip_suffix(".snap")
        .or_else(|| file.strip_suffix(".SNAP"))?;
    let base = stem.split('_').next().unwrap_or(stem);
    let normalized = base.trim().to_ascii_lowercase();
    (!normalized.is_empty()).then_some(normalized)
}

impl AppPublisher for SnapcraftPublisher {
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
        _on_progress: Option<&PublishProgressCallback>,
    ) -> Result<PublishResult, PublishError> {
        let artifact = artifact_path(config)?;
        let path = Path::new(artifact);
        if !path.is_file() {
            return Err(PublishError::General(format!(
                "The provided path \"{artifact}\" is not a valid file."
            )));
        }
        let fname = file_name(artifact)?;
        if !fname.to_ascii_lowercase().ends_with(".snap") {
            return Err(PublishError::General(format!(
                "snapcraft publishes `.snap` packages, not `{fname}`."
            )));
        }

        let snap_cfg = SnapcraftConfig::parse(config)?;
        let args = upload_arguments(artifact, snap_cfg.channel.as_deref());

        if snap_cfg.dry_run {
            let mut preview = format!("{} {}", snap_cfg.snapcraft_bin, args.join(" "));
            if snap_cfg.credentials.is_some() {
                preview.push_str(" (SNAPCRAFT_STORE_CREDENTIALS configured)");
            }
            return Ok(PublishResult {
                success: true,
                message: format!("Dry run: {preview}"),
            });
        }

        let mut cmd = cli_command(&snap_cfg.snapcraft_bin);
        cmd.args(&args);
        cmd.envs(&config.environment);
        if let Some(creds) = &snap_cfg.credentials {
            cmd.env(ENV_STORE_CREDENTIALS, creds);
        }

        let output = cmd.output().map_err(|e| {
            PublishError::CommandFailed(format!(
                "Failed to invoke `{}`: {e}. Install Snapcraft (`sudo snap install snapcraft --classic`) and authenticate with `snapcraft login` or `SNAPCRAFT_STORE_CREDENTIALS`.",
                snap_cfg.snapcraft_bin
            ))
        })?;

        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout).trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
        if !output.status.success() {
            return Err(PublishError::CommandFailed(format!(
                "snapcraft upload failed: {}",
                combined.trim()
            )));
        }

        let (parsed_name, revision) = parse_upload_output(&combined);
        let snap_name = snap_cfg
            .snap_name
            .or(parsed_name)
            .or_else(|| infer_snap_name_from_filename(&fname));

        let mut message = match snap_name {
            Some(name) => format!("https://snapcraft.io/{name}"),
            None => format!("Uploaded {fname} to Snap Store"),
        };
        let mut notes = Vec::new();
        if let Some(rev) = revision {
            notes.push(format!("revision {rev}"));
        }
        if let Some(ch) = snap_cfg.channel {
            notes.push(format!("channel {ch}"));
        }
        if !notes.is_empty() {
            message.push_str(&format!(" ({})", notes.join(", ")));
        }

        Ok(PublishResult {
            success: true,
            message,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn parses_config_and_builds_upload_arguments() {
        let mut args = HashMap::new();
        args.insert("channel".into(), "latest/candidate,edge".into());
        args.insert("snap-name".into(), "hello-world".into());
        let mut env = HashMap::new();
        env.insert(ENV_STORE_CREDENTIALS.into(), "secret-macaroon".into());

        let config = PublishConfig {
            app_version: None,
            artifact_path: Some("dist/hello-world_1.0.0_amd64.snap".into()),
            publish_arguments: Some(args),
            environment: env,
        };

        let parsed = SnapcraftConfig::parse(&config).unwrap();
        assert_eq!(parsed.channel.as_deref(), Some("latest/candidate,edge"));
        assert_eq!(parsed.snap_name.as_deref(), Some("hello-world"));
        assert_eq!(parsed.credentials.as_deref(), Some("secret-macaroon"));

        let cmd_args = upload_arguments(
            "dist/hello-world_1.0.0_amd64.snap",
            parsed.channel.as_deref(),
        );
        assert_eq!(
            cmd_args,
            vec![
                "upload",
                "--release=latest/candidate,edge",
                "dist/hello-world_1.0.0_amd64.snap",
            ]
        );
    }

    #[test]
    fn rejects_invalid_channel_and_non_snap_artifact() {
        assert!(validate_channel("--evil").is_err());
        assert!(validate_channel("stable,,edge").is_err());
        assert!(validate_channel("latest//edge").is_err());
        assert!(validate_channel("2.0/beta").is_ok());

        let tmp = tempfile::tempdir().unwrap();
        let deb = tmp.path().join("hello.deb");
        std::fs::write(&deb, b"not-a-snap").unwrap();
        let config = PublishConfig {
            app_version: None,
            artifact_path: Some(deb.display().to_string()),
            publish_arguments: None,
            environment: HashMap::new(),
        };
        let err = SnapcraftPublisher::new().publish(config, None).unwrap_err();
        assert!(err.to_string().contains(".snap"));
    }

    #[test]
    fn parses_revision_and_snap_name_from_snapcraft_output() {
        let output = "Uploading hello-world_1.2.3_amd64.snap\nRevision 17 of 'hello-world' created.\nRelease of 'hello-world' revision 17 to 'stable' succeeded.\n";
        let (name, rev) = parse_upload_output(output);
        assert_eq!(name.as_deref(), Some("hello-world"));
        assert_eq!(rev.as_deref(), Some("17"));
        assert_eq!(
            infer_snap_name_from_filename("hello-world_1.2.3_amd64.snap").as_deref(),
            Some("hello-world")
        );
    }

    #[test]
    fn dry_run_validates_snap_file_without_invoking_cli() {
        let tmp = tempfile::tempdir().unwrap();
        let snap = tmp.path().join("demo_1.0.0_amd64.snap");
        std::fs::write(&snap, b"squashfs-bytes").unwrap();

        let mut args = HashMap::new();
        args.insert("channel".into(), "beta".into());
        args.insert("dry-run".into(), "true".into());

        let config = PublishConfig {
            app_version: None,
            artifact_path: Some(snap.display().to_string()),
            publish_arguments: Some(args),
            environment: HashMap::new(),
        };
        let result = SnapcraftPublisher::new().publish(config, None).unwrap();
        assert!(result.success);
        assert!(
            result
                .message
                .contains("Dry run: snapcraft upload --release=beta")
        );
    }
}
