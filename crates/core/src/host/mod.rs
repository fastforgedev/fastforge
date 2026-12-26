//! Remote build host registry (`~/.fastforge/hosts.yaml`) and health/toolchain
//! probing for SSH, Docker/Podman, and local build machines.
//!
//! The YAML schema is intentionally aligned with `minact-core`'s `RunnerSpec`
//! (`local`, `docker`, `ssh`) so workflow `runs-on` routing and remote
//! `fastforge package --host` commands can convert [`HostEntry`] directly into
//! a runner specification without translation loss.

pub mod config;
pub mod probe;

use std::path::PathBuf;
use thiserror::Error;

pub use config::{
    DEFAULT_DOCKER_BINARY, DEFAULT_HOSTS_FILE_ENV, DEFAULT_REMOTE_WORKSPACE, HostEntry,
    HostTransport, HostsConfig, parse_ssh_destination,
};
pub use probe::{
    HostHealthReport, HostProbeOptions, ToolProbeResult, exec_on_host, parse_probe_kv_output,
    probe_host,
};

/// Errors returned while reading, validating, persisting, or probing build
/// hosts.
#[derive(Debug, Error)]
pub enum HostError {
    #[error("invalid host name `{0}`: use letters, digits, `.`, `_`, or `-`")]
    InvalidName(String),

    #[error("host `{0}` already exists (pass --force to overwrite)")]
    AlreadyExists(String),

    #[error("host `{0}` was not found in `{1}`")]
    NotFound(String, PathBuf),

    #[error("cannot determine home directory for default hosts file (~/.fastforge/hosts.yaml)")]
    HomeDirUnavailable,

    #[error("invalid SSH destination `{0}` (expected `[user@]host[:port]`)")]
    InvalidSshDestination(String),

    #[error("host `{name}` configuration is invalid: {reason}")]
    InvalidConfig { name: String, reason: String },

    #[error("failed to parse hosts configuration `{path}`: {source}")]
    ParseYaml {
        path: PathBuf,
        #[source]
        source: serde_yaml::Error,
    },

    #[error("failed to serialize hosts configuration: {0}")]
    SerializeYaml(#[from] serde_yaml::Error),

    #[error("I/O error for `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to spawn `{program}`: {source}")]
    Spawn {
        program: String,
        #[source]
        source: std::io::Error,
    },
}
