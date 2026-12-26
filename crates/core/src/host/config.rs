use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::host::HostError;
use crate::model::Platform;
use crate::path_expansion::path_expansion;

/// Environment variable overriding the default `~/.fastforge/hosts.yaml` path.
pub const DEFAULT_HOSTS_FILE_ENV: &str = "FASTFORGE_HOSTS_FILE";

/// Default container runtime CLI binary for `type: docker` hosts.
pub const DEFAULT_DOCKER_BINARY: &str = "docker";

/// Default workspace path on remote SSH build hosts.
pub const DEFAULT_REMOTE_WORKSPACE: &str = "~/fastforge-workspace";

/// Transport configuration for a build host, aligned with `minact-core`'s
/// `RunnerSpec` (`local`, `docker`, `ssh`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum HostTransport {
    /// This machine.
    Local,
    /// A container runtime (`docker` or `podman`).
    Docker {
        image: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        pull: bool,
        #[serde(
            default,
            rename = "run-args",
            alias = "run_args",
            skip_serializing_if = "Vec::is_empty"
        )]
        run_args: Vec<String>,
        #[serde(default = "default_docker_binary")]
        binary: String,
    },
    /// A remote machine reachable over SSH.
    Ssh {
        host: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
        #[serde(
            default,
            rename = "identity-file",
            alias = "identity_file",
            skip_serializing_if = "Option::is_none"
        )]
        identity_file: Option<PathBuf>,
        #[serde(
            default = "default_remote_workspace",
            rename = "remote-workspace",
            alias = "remote_workspace"
        )]
        remote_workspace: String,
        #[serde(default = "default_true")]
        sync: bool,
        #[serde(
            default,
            rename = "ssh-args",
            alias = "ssh_args",
            skip_serializing_if = "Vec::is_empty"
        )]
        ssh_args: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shell: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        exclude: Vec<String>,
    },
}

/// One registered build host entry in `hosts.yaml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostEntry {
    #[serde(flatten)]
    pub transport: HostTransport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<Platform>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl HostEntry {
    /// Returns the transport kind (`"ssh"`, `"docker"`, or `"local"`).
    pub fn kind(&self) -> &'static str {
        match &self.transport {
            HostTransport::Local => "local",
            HostTransport::Docker { .. } => "docker",
            HostTransport::Ssh { .. } => "ssh",
        }
    }

    /// Returns a concise human-readable target summary.
    pub fn target_summary(&self) -> String {
        match &self.transport {
            HostTransport::Local => "local".to_string(),
            HostTransport::Docker { image, binary, .. } => {
                if binary == DEFAULT_DOCKER_BINARY {
                    format!("docker://{image}")
                } else {
                    format!("{binary}://{image}")
                }
            }
            HostTransport::Ssh {
                host, user, port, ..
            } => {
                let mut out = String::from("ssh://");
                if let Some(u) = user.as_deref().filter(|s| !s.is_empty()) {
                    out.push_str(u);
                    out.push('@');
                }
                out.push_str(host);
                if let Some(p) = port {
                    out.push(':');
                    out.push_str(&p.to_string());
                }
                out
            }
        }
    }

    /// Validates required fields for this entry.
    pub fn validate(&self, name: &str) -> Result<(), HostError> {
        match &self.transport {
            HostTransport::Local => Ok(()),
            HostTransport::Docker { image, binary, .. } => {
                if image.trim().is_empty() {
                    return Err(HostError::InvalidConfig {
                        name: name.to_string(),
                        reason: "docker host requires a non-empty `image`".to_string(),
                    });
                }
                if binary.trim().is_empty() {
                    return Err(HostError::InvalidConfig {
                        name: name.to_string(),
                        reason: "docker host requires a non-empty `binary`".to_string(),
                    });
                }
                Ok(())
            }
            HostTransport::Ssh { host, port, .. } => {
                if host.trim().is_empty() {
                    return Err(HostError::InvalidConfig {
                        name: name.to_string(),
                        reason: "ssh host requires a non-empty `host` address".to_string(),
                    });
                }
                if *port == Some(0) {
                    return Err(HostError::InvalidConfig {
                        name: name.to_string(),
                        reason: "ssh `port` must be between 1 and 65535".to_string(),
                    });
                }
                Ok(())
            }
        }
    }

    /// Builds base `ssh` command arguments for non-interactive batch connections
    /// (excluding the remote command itself). Returns `None` for non-SSH hosts.
    pub fn ssh_base_args(&self, connect_timeout_secs: u64) -> Option<Vec<String>> {
        let HostTransport::Ssh {
            host,
            user,
            port,
            identity_file,
            ssh_args,
            ..
        } = &self.transport
        else {
            return None;
        };

        let mut args = vec![
            "-o".to_string(),
            "BatchMode=yes".to_string(),
            "-o".to_string(),
            format!("ConnectTimeout={connect_timeout_secs}"),
        ];
        if let Some(port) = port {
            args.push("-p".to_string());
            args.push(port.to_string());
        }
        if let Some(identity) = identity_file {
            args.push("-i".to_string());
            args.push(expand_host_path(identity).to_string_lossy().into_owned());
        }
        args.extend(ssh_args.iter().cloned());

        let destination = match user.as_deref().filter(|u| !u.is_empty()) {
            Some(u) => format!("{u}@{host}"),
            None => host.clone(),
        };
        args.push(destination);
        Some(args)
    }

    /// Returns `true` if `label` matches any configured label (case-insensitive).
    pub fn has_label(&self, label: &str) -> bool {
        self.labels.iter().any(|l| l.eq_ignore_ascii_case(label))
    }
}

/// Top-level `~/.fastforge/hosts.yaml` (or project `.fastforge/hosts.yaml`)
/// configuration document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostsConfig {
    #[serde(default)]
    pub hosts: BTreeMap<String, HostEntry>,
}

impl HostsConfig {
    /// Returns the default user-level hosts file path:
    /// `$FASTFORGE_HOSTS_FILE` if set, otherwise `~/.fastforge/hosts.yaml`.
    pub fn default_path() -> Result<PathBuf, HostError> {
        if let Ok(override_path) = std::env::var(DEFAULT_HOSTS_FILE_ENV)
            && !override_path.trim().is_empty()
        {
            return Ok(expand_host_path(Path::new(&override_path)));
        }
        let home = user_home_dir().ok_or(HostError::HomeDirUnavailable)?;
        Ok(home.join(".fastforge").join("hosts.yaml"))
    }

    /// Loads hosts from `path`. Fails if `path` does not exist or cannot be parsed.
    pub fn load(path: &Path) -> Result<Self, HostError> {
        let raw = fs::read_to_string(path).map_err(|source| HostError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if raw.trim().is_empty() {
            return Ok(Self::default());
        }
        let cfg: Self = serde_yaml::from_str(&raw).map_err(|source| HostError::ParseYaml {
            path: path.to_path_buf(),
            source,
        })?;
        for (name, entry) in &cfg.hosts {
            Self::validate_name(name)?;
            entry.validate(name)?;
        }
        Ok(cfg)
    }

    /// Loads hosts from `path`, returning an empty registry if the file does
    /// not yet exist.
    pub fn load_or_default(path: &Path) -> Result<Self, HostError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        Self::load(path)
    }

    /// Loads user-level hosts (`~/.fastforge/hosts.yaml`) and overlays any
    /// project-level `.fastforge/hosts.yaml` (or `.fastforge/hosts.yml`) found
    /// under `project_dir`. Project entries win on duplicate host names.
    pub fn load_merged(project_dir: Option<&Path>) -> Result<Self, HostError> {
        let mut merged = match Self::default_path() {
            Ok(path) => Self::load_or_default(&path)?,
            Err(HostError::HomeDirUnavailable) => Self::default(),
            Err(err) => return Err(err),
        };

        if let Some(dir) = project_dir {
            for rel in [".fastforge/hosts.yaml", ".fastforge/hosts.yml"] {
                let candidate = dir.join(rel);
                if candidate.is_file() {
                    let project_cfg = Self::load(&candidate)?;
                    for (name, entry) in project_cfg.hosts {
                        merged.hosts.insert(name, entry);
                    }
                    break;
                }
            }
        }

        Ok(merged)
    }

    /// Persists the hosts registry to `path` (creating parent directories and
    /// setting `0600` permissions on Unix).
    pub fn save(&self, path: &Path) -> Result<(), HostError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|source| HostError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let yaml = serde_yaml::to_string(self)?;
        let mut opts = OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }

        let mut file = opts.open(path).map_err(|source| HostError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|source| HostError::Io {
                    path: path.to_path_buf(),
                    source,
                })?;
        }

        file.write_all(yaml.as_bytes())
            .and_then(|()| file.flush())
            .map_err(|source| HostError::Io {
                path: path.to_path_buf(),
                source,
            })
    }

    /// Validates a host alias name.
    pub fn validate_name(name: &str) -> Result<(), HostError> {
        let valid = !name.is_empty()
            && !name.starts_with('-')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if !valid {
            return Err(HostError::InvalidName(name.to_string()));
        }
        Ok(())
    }

    /// Inserts or updates a host entry after validating its name and fields.
    pub fn upsert(&mut self, name: String, entry: HostEntry, force: bool) -> Result<(), HostError> {
        Self::validate_name(&name)?;
        entry.validate(&name)?;
        if self.hosts.contains_key(&name) && !force {
            return Err(HostError::AlreadyExists(name));
        }
        self.hosts.insert(name, entry);
        Ok(())
    }

    /// Removes a host by name, returning the removed entry if found.
    pub fn remove(&mut self, name: &str) -> Option<HostEntry> {
        self.hosts.remove(name)
    }

    /// Looks up a host by exact name first, then by case-insensitive label
    /// match (useful for workflow `runs-on` resolution).
    pub fn resolve(&self, name_or_label: &str) -> Option<(&str, &HostEntry)> {
        if let Some((k, v)) = self.hosts.get_key_value(name_or_label) {
            return Some((k.as_str(), v));
        }
        self.hosts
            .iter()
            .find(|(_, entry)| entry.has_label(name_or_label))
            .map(|(k, v)| (k.as_str(), v))
    }
}

/// Parses an SSH destination string of the form `[ssh://][user@]host[:port]`
/// (supporting bracketed IPv6 like `[::1]:2222`).
pub fn parse_ssh_destination(
    raw: &str,
) -> Result<(Option<String>, String, Option<u16>), HostError> {
    let trimmed = raw.trim();
    let without_scheme = trimmed.strip_prefix("ssh://").unwrap_or(trimmed);
    if without_scheme.is_empty() {
        return Err(HostError::InvalidSshDestination(raw.to_string()));
    }

    let (user, host_port) = match without_scheme.rsplit_once('@') {
        Some((u, hp)) => {
            if u.trim().is_empty() || hp.trim().is_empty() {
                return Err(HostError::InvalidSshDestination(raw.to_string()));
            }
            (Some(u.trim().to_string()), hp.trim())
        }
        None => (None, without_scheme),
    };

    let (host, port) = if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((ipv6, rest)) = after_open.split_once(']') else {
            return Err(HostError::InvalidSshDestination(raw.to_string()));
        };
        if ipv6.is_empty() {
            return Err(HostError::InvalidSshDestination(raw.to_string()));
        }
        let port = if rest.is_empty() {
            None
        } else if let Some(p_str) = rest.strip_prefix(':') {
            let p: u16 = p_str
                .parse()
                .map_err(|_| HostError::InvalidSshDestination(raw.to_string()))?;
            if p == 0 {
                return Err(HostError::InvalidSshDestination(raw.to_string()));
            }
            Some(p)
        } else {
            return Err(HostError::InvalidSshDestination(raw.to_string()));
        };
        (ipv6.to_string(), port)
    } else if let Some((h, p_str)) = host_port.rsplit_once(':') {
        // Distinguish host:port from bare IPv6 without brackets.
        if h.contains(':') {
            (host_port.to_string(), None)
        } else {
            if h.is_empty() {
                return Err(HostError::InvalidSshDestination(raw.to_string()));
            }
            let p: u16 = p_str
                .parse()
                .map_err(|_| HostError::InvalidSshDestination(raw.to_string()))?;
            if p == 0 {
                return Err(HostError::InvalidSshDestination(raw.to_string()));
            }
            (h.to_string(), Some(p))
        }
    } else {
        (host_port.to_string(), None)
    };

    if host.is_empty() || host.chars().any(char::is_whitespace) {
        return Err(HostError::InvalidSshDestination(raw.to_string()));
    }

    Ok((user, host, port))
}

fn default_docker_binary() -> String {
    DEFAULT_DOCKER_BINARY.to_string()
}

fn default_remote_workspace() -> String {
    DEFAULT_REMOTE_WORKSPACE.to_string()
}

fn default_true() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn user_home_dir() -> Option<PathBuf> {
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Some(PathBuf::from(home));
    }
    if let Ok(profile) = std::env::var("USERPROFILE")
        && !profile.trim().is_empty()
    {
        return Some(PathBuf::from(profile));
    }
    None
}

pub(crate) fn expand_host_path(path: &Path) -> PathBuf {
    match path.to_str() {
        Some(raw) => {
            let env: HashMap<String, String> = std::env::vars().collect();
            PathBuf::from(path_expansion(raw, &env))
        }
        None => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ssh_destinations_with_optional_user_port_scheme_and_ipv6() {
        assert_eq!(
            parse_ssh_destination("mac-mini.local").unwrap(),
            (None, "mac-mini.local".to_string(), None)
        );
        assert_eq!(
            parse_ssh_destination("builder@192.168.1.20:2222").unwrap(),
            (
                Some("builder".to_string()),
                "192.168.1.20".to_string(),
                Some(2222)
            )
        );
        assert_eq!(
            parse_ssh_destination("ssh://ci@[::1]:2200").unwrap(),
            (Some("ci".to_string()), "::1".to_string(), Some(2200))
        );
        assert!(parse_ssh_destination("user@host:0").is_err());
        assert!(parse_ssh_destination("@host").is_err());
        assert!(parse_ssh_destination("").is_err());
    }

    #[test]
    fn hosts_config_round_trip_save_load_upsert_and_label_resolve() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("hosts.yaml");

        let mut cfg = HostsConfig::default();
        cfg.upsert(
            "mac-mini".to_string(),
            HostEntry {
                transport: HostTransport::Ssh {
                    host: "192.168.1.20".to_string(),
                    user: Some("builder".to_string()),
                    port: Some(22),
                    identity_file: Some(PathBuf::from("~/.ssh/id_ed25519")),
                    remote_workspace: "~/fastforge-workspace".to_string(),
                    sync: true,
                    ssh_args: vec![
                        "-o".to_string(),
                        "StrictHostKeyChecking=accept-new".to_string(),
                    ],
                    shell: None,
                    exclude: vec![".git".to_string(), "target".to_string()],
                },
                platform: Some(Platform::MacOS),
                labels: vec!["macos-latest".to_string(), "macos-arm64".to_string()],
                description: Some("Office M2 Mac mini".to_string()),
            },
            false,
        )
        .unwrap();

        cfg.upsert(
            "linux-ci".to_string(),
            HostEntry {
                transport: HostTransport::Docker {
                    image: "ubuntu:24.04".to_string(),
                    user: None,
                    pull: false,
                    run_args: vec!["--platform".to_string(), "linux/amd64".to_string()],
                    binary: "docker".to_string(),
                },
                platform: Some(Platform::Linux),
                labels: vec!["ubuntu-latest".to_string()],
                description: None,
            },
            false,
        )
        .unwrap();

        // Duplicate without --force must fail.
        assert!(matches!(
            cfg.upsert(
                "linux-ci".to_string(),
                HostEntry {
                    transport: HostTransport::Local,
                    platform: None,
                    labels: vec![],
                    description: None,
                },
                false
            ),
            Err(HostError::AlreadyExists(_))
        ));

        cfg.save(&path).unwrap();
        let loaded = HostsConfig::load(&path).unwrap();
        assert_eq!(loaded, cfg);

        // Exact name resolution and case-insensitive label resolution.
        assert_eq!(loaded.resolve("mac-mini").unwrap().0, "mac-mini");
        assert_eq!(loaded.resolve("MACOS-LATEST").unwrap().0, "mac-mini");
        assert_eq!(loaded.resolve("ubuntu-latest").unwrap().0, "linux-ci");
        assert!(loaded.resolve("windows-latest").is_none());
    }

    #[test]
    fn validates_host_names_and_builds_ssh_batch_args() {
        assert!(HostsConfig::validate_name("mac-mini_01.local").is_ok());
        assert!(HostsConfig::validate_name("-bad").is_err());
        assert!(HostsConfig::validate_name("has space").is_err());
        assert!(HostsConfig::validate_name("a/b").is_err());

        let entry = HostEntry {
            transport: HostTransport::Ssh {
                host: "win.local".to_string(),
                user: Some("ci".to_string()),
                port: Some(2222),
                identity_file: Some(PathBuf::from("/keys/id_ed25519")),
                remote_workspace: "C:/work".to_string(),
                sync: true,
                ssh_args: vec!["-J".to_string(), "bastion".to_string()],
                shell: None,
                exclude: vec![],
            },
            platform: Some(Platform::Windows),
            labels: vec![],
            description: None,
        };

        let args = entry.ssh_base_args(10).unwrap();
        assert!(args.windows(2).any(|w| w == ["-o", "BatchMode=yes"]));
        assert!(args.windows(2).any(|w| w == ["-o", "ConnectTimeout=10"]));
        assert!(args.windows(2).any(|w| w == ["-p", "2222"]));
        assert!(args.windows(2).any(|w| w == ["-i", "/keys/id_ed25519"]));
        assert!(args.windows(2).any(|w| w == ["-J", "bastion"]));
        assert_eq!(args.last().map(String::as_str), Some("ci@win.local"));
    }
}
