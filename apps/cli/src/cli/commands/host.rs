use anyhow::{Result, anyhow};
use clap::{Args, Subcommand, ValueEnum};
use fastforge_core::host::{
    DEFAULT_DOCKER_BINARY, DEFAULT_REMOTE_WORKSPACE, HostEntry, HostHealthReport, HostProbeOptions,
    HostTransport, HostsConfig, exec_on_host, parse_ssh_destination, probe_host,
};
use fastforge_core::model::Platform;
use minact_core::RunnerSpec;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Manage remote SSH, Docker, and local build hosts (`~/.fastforge/hosts.yaml`).
#[derive(Args, Debug)]
pub struct HostArgs {
    /// Path to hosts configuration file (default: `~/.fastforge/hosts.yaml` or `$FASTFORGE_HOSTS_FILE`).
    #[arg(long = "config", global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    #[command(subcommand)]
    pub command: HostCommand,
}

#[derive(Subcommand, Debug)]
pub enum HostCommand {
    /// Register or update a build host (SSH, Docker, or local)
    Add(Box<HostAddArgs>),
    /// List registered build hosts
    #[command(visible_alias = "ls")]
    List(HostListArgs),
    /// Show detailed configuration for one build host
    #[command(visible_aliases = ["get", "info"])]
    Show(HostShowArgs),
    /// Remove a registered build host
    #[command(visible_aliases = ["rm", "delete"])]
    Remove(HostRemoveArgs),
    /// Check connectivity, OS/arch, disk space, and build toolchains on host(s)
    #[command(visible_aliases = ["doctor", "test", "ping"])]
    Check(HostCheckArgs),
    /// Execute a one-off command on a registered build host
    Exec(HostExecArgs),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum HostTransportArg {
    Ssh,
    Docker,
    Local,
}

#[derive(Args, Debug)]
pub struct HostAddArgs {
    /// Unique host alias (e.g. `mac-mini`, `win-box`, `linux-ci`).
    #[arg(value_name = "NAME")]
    pub name: String,

    /// Transport type (`ssh`, `docker`, or `local`); inferred from `--ssh`/`--docker`/`--local` when omitted.
    #[arg(long = "type", value_enum)]
    pub transport_type: Option<HostTransportArg>,

    /// Shorthand SSH destination `[ssh://][user@]host[:port]` (implies `--type ssh`).
    #[arg(long = "ssh", value_name = "DEST")]
    pub ssh: Option<String>,

    /// SSH hostname or IP address (for `--type ssh`).
    #[arg(long = "host", value_name = "HOST")]
    pub host: Option<String>,

    /// SSH username or Docker container user.
    #[arg(short = 'u', long = "user", value_name = "USER")]
    pub user: Option<String>,

    /// SSH port (default: 22).
    #[arg(short = 'p', long = "port", value_name = "PORT")]
    pub port: Option<u16>,

    /// SSH private key path (`-i`).
    #[arg(short = 'i', long = "identity-file", value_name = "PATH")]
    pub identity_file: Option<PathBuf>,

    /// Remote workspace directory on SSH host (default: `~/fastforge-workspace`).
    #[arg(long = "remote-workspace", value_name = "DIR")]
    pub remote_workspace: Option<String>,

    /// Disable automatic workspace sync on SSH host (`sync: false`).
    #[arg(long = "no-sync")]
    pub no_sync: bool,

    /// Extra `ssh` command-line arguments (repeatable).
    #[arg(long = "ssh-arg", value_name = "ARG")]
    pub ssh_args: Vec<String>,

    /// Remote POSIX shell executable for SSH execution (auto-detected when omitted).
    #[arg(long = "shell", value_name = "SHELL")]
    pub shell: Option<String>,

    /// Path pattern excluded from bidirectional workspace sync (repeatable).
    #[arg(long = "exclude", value_name = "PATTERN")]
    pub exclude: Vec<String>,

    /// Shorthand Docker image (implies `--type docker`), e.g. `ubuntu:24.04`.
    #[arg(long = "docker", alias = "image", value_name = "IMAGE")]
    pub docker_image: Option<String>,

    /// Container CLI binary (default: `docker`; `podman` is also compatible).
    #[arg(long = "docker-binary", value_name = "BIN")]
    pub docker_binary: Option<String>,

    /// Always pull the Docker image before running a job.
    #[arg(long = "pull")]
    pub pull: bool,

    /// Extra `docker run` arguments (repeatable), e.g. `--run-arg=--platform --run-arg=linux/amd64`.
    #[arg(long = "run-arg", value_name = "ARG")]
    pub run_args: Vec<String>,

    /// Register this local machine (implies `--type local`).
    #[arg(long = "local")]
    pub local: bool,

    /// Target platform hint (`macos`, `windows`, `linux`, `ios`, `android`, ...).
    #[arg(long = "platform", value_name = "PLATFORM")]
    pub platform: Option<String>,

    /// Runner labels for workflow `runs-on` matching (repeatable or comma-separated, e.g. `macos-latest,macos-arm64`).
    #[arg(long = "label", value_name = "LABEL", value_delimiter = ',')]
    pub labels: Vec<String>,

    /// Optional human-readable description.
    #[arg(long = "description", value_name = "TEXT")]
    pub description: Option<String>,

    /// Overwrite an existing host with the same name.
    #[arg(long = "force")]
    pub force: bool,

    /// Run a connectivity & toolchain check immediately after saving.
    #[arg(long = "check")]
    pub check: bool,

    /// SSH connection timeout in seconds when `--check` is set.
    #[arg(long = "timeout", default_value_t = 10, value_name = "SECS")]
    pub timeout: u64,

    /// Emit machine-readable JSON output.
    #[arg(long = "json")]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct HostListArgs {
    /// Filter by runner label (case-insensitive).
    #[arg(long = "label", value_name = "LABEL")]
    pub label: Option<String>,

    /// Filter by configured platform (`macos`, `windows`, `linux`, ...).
    #[arg(long = "platform", value_name = "PLATFORM")]
    pub platform: Option<String>,

    /// Emit machine-readable JSON output.
    #[arg(long = "json")]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct HostShowArgs {
    /// Registered host name or runner label.
    #[arg(value_name = "NAME")]
    pub name: String,

    /// Emit machine-readable JSON output.
    #[arg(long = "json")]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct HostRemoveArgs {
    /// Registered host name to remove.
    #[arg(value_name = "NAME")]
    pub name: String,

    /// Emit machine-readable JSON output.
    #[arg(long = "json")]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct HostCheckArgs {
    /// Host name (or label) to check; checks all registered hosts when omitted.
    #[arg(value_name = "NAME")]
    pub name: Option<String>,

    /// SSH connection timeout in seconds (default: 10).
    #[arg(long = "timeout", default_value_t = 10, value_name = "SECS")]
    pub timeout: u64,

    /// For Docker hosts with a locally present image, run a quick container probe to inspect toolchains.
    #[arg(long = "inspect-container")]
    pub inspect_container: bool,

    /// Emit machine-readable JSON output.
    #[arg(long = "json")]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct HostExecArgs {
    /// Registered host name or runner label.
    #[arg(value_name = "NAME")]
    pub name: String,

    /// SSH connection timeout in seconds (default: 10).
    #[arg(long = "timeout", default_value_t = 10, value_name = "SECS")]
    pub timeout: u64,

    /// Command and arguments to execute on the host.
    #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
    pub command: Vec<String>,
}

/// Converts a registered [`HostEntry`] into a `minact-core` [`RunnerSpec`] for
/// workflow `runs-on` and remote execution integration.
#[allow(dead_code)]
pub fn host_entry_to_runner_spec(entry: &HostEntry) -> RunnerSpec {
    match &entry.transport {
        HostTransport::Local => RunnerSpec::Local,
        HostTransport::Docker {
            image,
            user,
            pull,
            run_args,
            binary,
        } => RunnerSpec::Docker {
            image: image.clone(),
            user: user.clone(),
            pull: *pull,
            run_args: run_args.clone(),
            binary: binary.clone(),
        },
        HostTransport::Ssh {
            host,
            user,
            port,
            identity_file,
            remote_workspace,
            sync,
            ssh_args,
            shell,
            exclude,
        } => RunnerSpec::Ssh {
            host: host.clone(),
            user: user.clone(),
            port: *port,
            identity_file: identity_file.clone(),
            remote_workspace: remote_workspace.clone(),
            sync: *sync,
            ssh_args: ssh_args.clone(),
            shell: shell.clone(),
            exclude: exclude.clone(),
        },
    }
}

pub async fn execute(args: &HostArgs) -> Result<()> {
    let config_path = resolve_config_path(args.config.as_ref())?;
    match &args.command {
        HostCommand::Add(add) => cmd_add(&config_path, add),
        HostCommand::List(list) => cmd_list(&config_path, list),
        HostCommand::Show(show) => cmd_show(&config_path, show),
        HostCommand::Remove(remove) => cmd_remove(&config_path, remove),
        HostCommand::Check(check) => cmd_check(&config_path, check),
        HostCommand::Exec(exec) => cmd_exec(&config_path, exec),
    }
}

fn resolve_config_path(explicit: Option<&PathBuf>) -> Result<PathBuf> {
    match explicit {
        Some(path) => Ok(path.clone()),
        None => Ok(HostsConfig::default_path()?),
    }
}

fn build_host_entry(args: &HostAddArgs) -> Result<HostEntry> {
    let transport_kind = match args.transport_type {
        Some(kind) => kind,
        None if args.local => HostTransportArg::Local,
        None if args.docker_image.is_some() => HostTransportArg::Docker,
        None if args.ssh.is_some() || args.host.is_some() => HostTransportArg::Ssh,
        None => {
            return Err(anyhow!(
                "specify a host transport: pass --ssh <[user@]host[:port]>, --docker <image>, --local, or --type <ssh|docker|local>"
            ));
        }
    };

    let transport = match transport_kind {
        HostTransportArg::Local => HostTransport::Local,
        HostTransportArg::Docker => {
            let image = args
                .docker_image
                .clone()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("docker host requires `--docker <IMAGE>` (or `--image`)"))?;
            HostTransport::Docker {
                image,
                user: args.user.clone(),
                pull: args.pull,
                run_args: args.run_args.clone(),
                binary: args
                    .docker_binary
                    .clone()
                    .unwrap_or_else(|| DEFAULT_DOCKER_BINARY.to_string()),
            }
        }
        HostTransportArg::Ssh => {
            let (parsed_user, parsed_host, parsed_port) = match args.ssh.as_deref() {
                Some(dest) => parse_ssh_destination(dest)?,
                None => (None, String::new(), None),
            };
            let host = args
                .host
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| (!parsed_host.is_empty()).then_some(parsed_host))
                .ok_or_else(|| {
                    anyhow!("ssh host requires `--ssh <[user@]host[:port]>` or `--host <HOST>`")
                })?;
            let user = args.user.clone().or(parsed_user);
            let port = args.port.or(parsed_port);

            HostTransport::Ssh {
                host,
                user,
                port,
                identity_file: args.identity_file.clone(),
                remote_workspace: args
                    .remote_workspace
                    .clone()
                    .unwrap_or_else(|| DEFAULT_REMOTE_WORKSPACE.to_string()),
                sync: !args.no_sync,
                ssh_args: args.ssh_args.clone(),
                shell: args.shell.clone(),
                exclude: args.exclude.clone(),
            }
        }
    };

    let platform = match args.platform.as_deref() {
        Some(raw) => Some(
            Platform::from_str(raw.trim()).map_err(|e| anyhow!("invalid platform `{raw}`: {e}"))?,
        ),
        None => None,
    };

    let mut labels = Vec::new();
    for raw in &args.labels {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && !labels
                .iter()
                .any(|l: &String| l.eq_ignore_ascii_case(trimmed))
        {
            labels.push(trimmed.to_string());
        }
    }

    Ok(HostEntry {
        transport,
        platform,
        labels,
        description: args.description.clone(),
    })
}

#[derive(Serialize)]
struct HostAddOutput<'a> {
    name: &'a str,
    config_path: &'a Path,
    host: &'a HostEntry,
    #[serde(skip_serializing_if = "Option::is_none")]
    health: Option<HostHealthReport>,
}

fn cmd_add(config_path: &Path, args: &HostAddArgs) -> Result<()> {
    let entry = build_host_entry(args)?;
    let mut cfg = HostsConfig::load_or_default(config_path)?;
    cfg.upsert(args.name.clone(), entry.clone(), args.force)?;
    cfg.save(config_path)?;

    let health = if args.check {
        let opts = HostProbeOptions {
            connect_timeout_secs: args.timeout,
            ..Default::default()
        };
        Some(probe_host(&args.name, &entry, &opts))
    } else {
        None
    };

    if args.json {
        let payload = HostAddOutput {
            name: &args.name,
            config_path,
            host: &entry,
            health: health.clone(),
        };
        println!("{}", serde_json::to_string_pretty(&payload)?);
    } else {
        println!(
            "Saved host `{}` ({}) to {}",
            args.name,
            entry.target_summary(),
            config_path.display()
        );
        if let Some(report) = &health {
            println!();
            print_health_report(report);
        }
    }

    if let Some(report) = health
        && !report.reachable
    {
        return Err(anyhow!(
            "host `{}` was saved but connectivity check failed: {}",
            args.name,
            report.error.as_deref().unwrap_or("unreachable")
        ));
    }

    Ok(())
}

#[derive(Serialize)]
struct HostListItem<'a> {
    name: &'a str,
    transport: &'static str,
    target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    platform: Option<Platform>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    labels: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
}

fn cmd_list(config_path: &Path, args: &HostListArgs) -> Result<()> {
    let cfg = HostsConfig::load_or_default(config_path)?;
    let platform_filter = match args.platform.as_deref() {
        Some(raw) => Some(
            Platform::from_str(raw.trim()).map_err(|e| anyhow!("invalid platform `{raw}`: {e}"))?,
        ),
        None => None,
    };

    let items: Vec<HostListItem<'_>> = cfg
        .hosts
        .iter()
        .filter(|(_, entry)| {
            if let Some(label) = args.label.as_deref()
                && !entry.has_label(label)
            {
                return false;
            }
            if let Some(plat) = platform_filter
                && entry.platform != Some(plat)
            {
                return false;
            }
            true
        })
        .map(|(name, entry)| HostListItem {
            name: name.as_str(),
            transport: entry.kind(),
            target: entry.target_summary(),
            platform: entry.platform,
            labels: entry.labels.clone(),
            description: entry.description.as_deref(),
        })
        .collect();

    if args.json {
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }

    if items.is_empty() {
        println!(
            "No hosts configured in {}. Add one with `fastforge host add <name> --ssh user@host`.",
            config_path.display()
        );
        return Ok(());
    }

    println!(
        "{:<18} {:<8} {:<30} {:<10} LABELS",
        "NAME", "TYPE", "TARGET", "PLATFORM"
    );
    for item in items {
        let plat = item
            .platform
            .map(|p| p.as_str().to_string())
            .unwrap_or_else(|| "-".to_string());
        let labels = if item.labels.is_empty() {
            "-".to_string()
        } else {
            item.labels.join(", ")
        };
        println!(
            "{:<18} {:<8} {:<30} {:<10} {}",
            item.name, item.transport, item.target, plat, labels
        );
    }

    Ok(())
}

fn cmd_show(config_path: &Path, args: &HostShowArgs) -> Result<()> {
    let cfg = HostsConfig::load_or_default(config_path)?;
    let Some((name, entry)) = cfg.resolve(&args.name) else {
        return Err(anyhow!(
            "host `{}` not found in {}",
            args.name,
            config_path.display()
        ));
    };

    if args.json {
        #[derive(Serialize)]
        struct ShowOutput<'a> {
            name: &'a str,
            host: &'a HostEntry,
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&ShowOutput { name, host: entry })?
        );
    } else {
        println!("Name:        {name}");
        println!("Type:        {}", entry.kind());
        println!("Target:      {}", entry.target_summary());
        if let Some(platform) = entry.platform {
            println!("Platform:    {}", platform.as_str());
        }
        if !entry.labels.is_empty() {
            println!("Labels:      {}", entry.labels.join(", "));
        }
        if let Some(desc) = &entry.description {
            println!("Description: {desc}");
        }
        match &entry.transport {
            HostTransport::Ssh {
                identity_file,
                remote_workspace,
                sync,
                shell,
                exclude,
                ssh_args,
                ..
            } => {
                println!("Workspace:   {remote_workspace}");
                println!("Sync:        {sync}");
                if let Some(id) = identity_file {
                    println!("Identity:    {}", id.display());
                }
                if let Some(sh) = shell {
                    println!("Shell:       {sh}");
                }
                if !exclude.is_empty() {
                    println!("Exclude:     {}", exclude.join(", "));
                }
                if !ssh_args.is_empty() {
                    println!("SSH args:    {}", ssh_args.join(" "));
                }
            }
            HostTransport::Docker {
                image,
                user,
                pull,
                run_args,
                binary,
            } => {
                println!("Image:       {image}");
                println!("Binary:      {binary}");
                println!("Pull:        {pull}");
                if let Some(u) = user {
                    println!("User:        {u}");
                }
                if !run_args.is_empty() {
                    println!("Run args:    {}", run_args.join(" "));
                }
            }
            HostTransport::Local => {}
        }
    }

    Ok(())
}

fn cmd_remove(config_path: &Path, args: &HostRemoveArgs) -> Result<()> {
    let mut cfg = HostsConfig::load_or_default(config_path)?;
    if cfg.remove(&args.name).is_none() {
        return Err(anyhow!(
            "host `{}` not found in {}",
            args.name,
            config_path.display()
        ));
    }
    cfg.save(config_path)?;

    if args.json {
        #[derive(Serialize)]
        struct RemoveOutput<'a> {
            removed: &'a str,
            config_path: &'a Path,
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&RemoveOutput {
                removed: &args.name,
                config_path,
            })?
        );
    } else {
        println!(
            "Removed host `{}` from {}",
            args.name,
            config_path.display()
        );
    }

    Ok(())
}

fn cmd_check(config_path: &Path, args: &HostCheckArgs) -> Result<()> {
    let cfg = HostsConfig::load_or_default(config_path)?;
    let targets: Vec<(String, HostEntry)> = if let Some(name) = args.name.as_deref() {
        let Some((resolved_name, entry)) = cfg.resolve(name) else {
            return Err(anyhow!(
                "host `{name}` not found in {}",
                config_path.display()
            ));
        };
        vec![(resolved_name.to_string(), entry.clone())]
    } else {
        if cfg.hosts.is_empty() {
            return Err(anyhow!(
                "no hosts configured in {}; add one with `fastforge host add`",
                config_path.display()
            ));
        }
        cfg.hosts
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };

    let probe_opts = HostProbeOptions {
        connect_timeout_secs: args.timeout,
        ssh_binary: None,
        inspect_container: args.inspect_container,
    };

    let reports: Vec<HostHealthReport> = targets
        .iter()
        .map(|(name, entry)| probe_host(name, entry, &probe_opts))
        .collect();

    if args.json {
        if args.name.is_some() && reports.len() == 1 {
            println!("{}", serde_json::to_string_pretty(&reports[0])?);
        } else {
            println!("{}", serde_json::to_string_pretty(&reports)?);
        }
    } else {
        for (idx, report) in reports.iter().enumerate() {
            if idx > 0 {
                println!();
            }
            print_health_report(report);
        }
    }

    let failed: Vec<&str> = reports
        .iter()
        .filter(|r| !r.reachable)
        .map(|r| r.name.as_str())
        .collect();
    if !failed.is_empty() {
        return Err(anyhow!(
            "host connectivity check failed for: {}",
            failed.join(", ")
        ));
    }

    Ok(())
}

fn cmd_exec(config_path: &Path, args: &HostExecArgs) -> Result<()> {
    let cfg = HostsConfig::load_or_default(config_path)?;
    let Some((_, entry)) = cfg.resolve(&args.name) else {
        return Err(anyhow!(
            "host `{}` not found in {}",
            args.name,
            config_path.display()
        ));
    };

    let probe_opts = HostProbeOptions {
        connect_timeout_secs: args.timeout,
        ..Default::default()
    };
    let code = exec_on_host(entry, &args.command, &probe_opts)?;
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

fn print_health_report(report: &HostHealthReport) {
    let status = if report.reachable {
        "OK"
    } else {
        "UNREACHABLE"
    };
    println!(
        "[{}] {} ({}) — {}ms",
        status, report.name, report.target, report.latency_ms
    );
    if let Some(err) = &report.error {
        println!("  Error:     {err}");
        return;
    }
    if let Some(os) = &report.os {
        let mut sys = os.clone();
        if let Some(ver) = &report.os_version {
            sys.push(' ');
            sys.push_str(ver);
        }
        if let Some(arch) = &report.arch {
            sys.push_str(&format!(" ({arch})"));
        }
        println!("  System:    {sys}");
    }
    if let Some(hostname) = &report.hostname {
        println!("  Hostname:  {hostname}");
    }
    if let Some(ff) = &report.fastforge_version {
        println!("  Fastforge: {ff}");
    }
    if let Some(sync) = &report.sync_method {
        println!("  Sync:      {sync}");
    }
    if let Some(mb) = report.disk_free_mb {
        println!("  Disk free: {mb} MiB");
    }
    let available_tools: Vec<&str> = report
        .tools
        .iter()
        .filter(|t| t.available)
        .map(|t| t.name.as_str())
        .collect();
    if !available_tools.is_empty() {
        println!("  Tools:     {}", available_tools.join(", "));
    }
    for warning in &report.warnings {
        println!("  Warning:   {warning}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser, Debug)]
    struct TestCli {
        #[command(flatten)]
        host: HostArgs,
    }

    #[test]
    fn parses_host_subcommands_and_shorthands() {
        let parsed = TestCli::try_parse_from([
            "host",
            "--config",
            "custom-hosts.yaml",
            "add",
            "mac-mini",
            "--ssh",
            "builder@192.168.1.20:2222",
            "--identity-file",
            "~/.ssh/id_ed25519",
            "--platform",
            "macos",
            "--label",
            "macos-latest,macos-arm64",
            "--exclude",
            ".git",
            "--exclude",
            "target",
        ])
        .unwrap();
        assert_eq!(parsed.host.config, Some(PathBuf::from("custom-hosts.yaml")));
        match parsed.host.command {
            HostCommand::Add(add) => {
                let entry = build_host_entry(&add).unwrap();
                assert_eq!(entry.kind(), "ssh");
                assert_eq!(entry.platform, Some(Platform::MacOS));
                assert_eq!(entry.labels, vec!["macos-latest", "macos-arm64"]);

                // Verify direct conversion into minact-core RunnerSpec.
                match host_entry_to_runner_spec(&entry) {
                    RunnerSpec::Ssh {
                        host,
                        user,
                        port,
                        exclude,
                        ..
                    } => {
                        assert_eq!(host, "192.168.1.20");
                        assert_eq!(user.as_deref(), Some("builder"));
                        assert_eq!(port, Some(2222));
                        assert_eq!(exclude, vec![".git", "target"]);
                    }
                    other => panic!("expected RunnerSpec::Ssh, got {other:?}"),
                }
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let docker_cli = TestCli::try_parse_from([
            "host",
            "add",
            "linux-ci",
            "--docker",
            "ubuntu:24.04",
            "--pull",
            "--run-arg=--platform",
            "--run-arg=linux/amd64",
        ])
        .unwrap();
        if let HostCommand::Add(add) = docker_cli.host.command {
            let entry = build_host_entry(&add).unwrap();
            assert!(matches!(
                host_entry_to_runner_spec(&entry),
                RunnerSpec::Docker { pull: true, .. }
            ));
        } else {
            panic!("expected add command");
        }

        let check_cli =
            TestCli::try_parse_from(["host", "doctor", "mac-mini", "--timeout", "5", "--json"])
                .unwrap();
        assert!(matches!(check_cli.host.command, HostCommand::Check(_)));
    }

    #[test]
    fn cli_add_list_show_check_local_and_remove_round_trip() {
        let temp = tempfile::tempdir().unwrap();
        let cfg_path = temp.path().join("hosts.yaml");

        let add = HostAddArgs {
            name: "this-machine".to_string(),
            transport_type: None,
            ssh: None,
            host: None,
            user: None,
            port: None,
            identity_file: None,
            remote_workspace: None,
            no_sync: false,
            ssh_args: vec![],
            shell: None,
            exclude: vec![],
            docker_image: None,
            docker_binary: None,
            pull: false,
            run_args: vec![],
            local: true,
            platform: Platform::current().map(|p| p.as_str().to_string()),
            labels: vec!["local-dev".to_string()],
            description: Some("Local workstation".to_string()),
            force: false,
            check: true,
            timeout: 5,
            json: true,
        };
        cmd_add(&cfg_path, &add).unwrap();
        assert!(cfg_path.is_file());

        cmd_list(
            &cfg_path,
            &HostListArgs {
                label: Some("local-dev".to_string()),
                platform: None,
                json: true,
            },
        )
        .unwrap();

        cmd_show(
            &cfg_path,
            &HostShowArgs {
                name: "local-dev".to_string(),
                json: true,
            },
        )
        .unwrap();

        cmd_check(
            &cfg_path,
            &HostCheckArgs {
                name: Some("this-machine".to_string()),
                timeout: 5,
                inspect_container: false,
                json: true,
            },
        )
        .unwrap();

        cmd_remove(
            &cfg_path,
            &HostRemoveArgs {
                name: "this-machine".to_string(),
                json: true,
            },
        )
        .unwrap();

        let loaded = HostsConfig::load(&cfg_path).unwrap();
        assert!(loaded.hosts.is_empty());
    }
}
