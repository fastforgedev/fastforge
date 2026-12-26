use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Instant;

use crate::host::HostError;
use crate::host::config::{HostEntry, HostTransport};
use crate::model::Platform;

/// Options controlling a host connectivity and toolchain probe.
#[derive(Debug, Clone)]
pub struct HostProbeOptions {
    /// SSH connection timeout in seconds (passed to `-o ConnectTimeout=<N>`).
    pub connect_timeout_secs: u64,
    /// Optional explicit `ssh` binary path (primarily for testing).
    pub ssh_binary: Option<PathBuf>,
    /// When `true` and a Docker image is already present locally, inspect
    /// toolchains inside an ephemeral container.
    pub inspect_container: bool,
}

impl Default for HostProbeOptions {
    fn default() -> Self {
        Self {
            connect_timeout_secs: 10,
            ssh_binary: None,
            inspect_container: false,
        }
    }
}

/// Availability and version info for a single toolchain binary on a host.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolProbeResult {
    pub name: String,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Structured connectivity and toolchain readiness report for a registered host.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostHealthReport {
    pub name: String,
    pub transport: String,
    pub target: String,
    pub reachable: bool,
    pub latency_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fastforge_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync_method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_free_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolProbeResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// POSIX shell probe script fed over stdin to `sh -s` on macOS/Linux SSH hosts
/// (and optionally inside Docker containers).
const POSIX_PROBE_SCRIPT: &str = r#"
printf 'OS=%s\n' "$(uname -s 2>/dev/null || echo unknown)"
printf 'ARCH=%s\n' "$(uname -m 2>/dev/null || echo unknown)"
printf 'HOSTNAME=%s\n' "$(hostname 2>/dev/null || echo unknown)"
if command -v sw_vers >/dev/null 2>&1; then
  printf 'OS_VERSION=%s\n' "$(sw_vers -productVersion 2>/dev/null)"
elif [ -r /etc/os-release ]; then
  os_ver=$(grep '^PRETTY_NAME=' /etc/os-release | head -n 1 | cut -d= -f2- | tr -d '"')
  printf 'OS_VERSION=%s\n' "$os_ver"
fi
df_kb=$(df -Pk "${HOME:-/}" 2>/dev/null | awk 'NR==2 {print $4}')
if [ -n "$df_kb" ]; then
  printf 'DISK_FREE_KB=%s\n' "$df_kb"
fi
probe_tool() {
  name="$1"
  shift
  if path=$(command -v "$name" 2>/dev/null); then
    ver=$("$@" 2>&1 | head -n 1 | tr '\r\n' ' ')
    printf 'TOOL_%s_PATH=%s\n' "$name" "$path"
    printf 'TOOL_%s_VER=%s\n' "$name" "$ver"
  fi
}
probe_tool fastforge fastforge --version
probe_tool git git --version
probe_tool rsync rsync --version
probe_tool tar tar --version
probe_tool flutter flutter --version
probe_tool cargo cargo --version
probe_tool go go version
probe_tool java java -version
probe_tool node node --version
probe_tool xcodebuild xcodebuild -version
probe_tool codesign codesign --help
probe_tool docker docker --version
probe_tool dpkg-deb dpkg-deb --version
probe_tool rpmbuild rpmbuild --version
"#;

/// PowerShell probe command for Windows SSH hosts.
const WINDOWS_POWERSHELL_PROBE: &str = r#"powershell -NoProfile -NonInteractive -Command "Write-Output 'OS=Windows'; Write-Output ('ARCH=' + $env:PROCESSOR_ARCHITECTURE); Write-Output ('HOSTNAME=' + $env:COMPUTERNAME); Write-Output ('OS_VERSION=' + [System.Environment]::OSVersion.VersionString); $drive = Get-PSDrive -Name C -ErrorAction SilentlyContinue; if ($drive) { Write-Output ('DISK_FREE_KB=' + [math]::Floor($drive.Free / 1024)) }; foreach ($t in @(@('fastforge','--version'),@('git','--version'),@('tar','--version'),@('flutter','--version'),@('cargo','--version'),@('dotnet','--version'),@('go','version'),@('java','-version'),@('node','--version'),@('signtool','/?'))) { $cmd = Get-Command $t[0] -ErrorAction SilentlyContinue; if ($cmd) { Write-Output ('TOOL_' + $t[0] + '_PATH=' + $cmd.Source); $ver = (& $cmd.Source $t[1] 2>&1 | Select-Object -First 1); Write-Output ('TOOL_' + $t[0] + '_VER=' + $ver) } }""#;

/// Runs a connectivity and toolchain health probe against `entry`.
pub fn probe_host(name: &str, entry: &HostEntry, options: &HostProbeOptions) -> HostHealthReport {
    let started = Instant::now();
    let mut report = match &entry.transport {
        HostTransport::Local => probe_local(name, entry),
        HostTransport::Docker {
            image,
            user,
            run_args,
            binary,
            ..
        } => probe_docker(
            name,
            entry,
            binary,
            image,
            user.as_deref(),
            run_args,
            options,
        ),
        HostTransport::Ssh { .. } => probe_ssh(name, entry, options),
    };
    report.latency_ms = started.elapsed().as_millis() as u64;
    report
}

/// Runs an arbitrary command on a registered host (`ssh`, `docker`, or `local`),
/// inheriting stdio and returning the process exit code.
pub fn exec_on_host(
    entry: &HostEntry,
    command: &[String],
    options: &HostProbeOptions,
) -> Result<i32, HostError> {
    if command.is_empty() {
        return Err(HostError::InvalidConfig {
            name: entry.target_summary(),
            reason: "command must not be empty".to_string(),
        });
    }

    let (program, args) = match &entry.transport {
        HostTransport::Local => (command[0].clone(), command[1..].to_vec()),
        HostTransport::Docker {
            image,
            user,
            run_args,
            binary,
            ..
        } => {
            let mut args = vec!["run".to_string(), "--rm".to_string()];
            if let Some(u) = user.as_deref().filter(|s| !s.is_empty()) {
                args.push("--user".to_string());
                args.push(u.to_string());
            }
            args.extend(run_args.iter().cloned());
            args.push(image.clone());
            args.extend(command.iter().cloned());
            (binary.clone(), args)
        }
        HostTransport::Ssh { .. } => {
            let ssh = options
                .ssh_binary
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "ssh".to_string());
            let mut args = entry
                .ssh_base_args(options.connect_timeout_secs)
                .unwrap_or_default();
            args.extend(command.iter().cloned());
            (ssh, args)
        }
    };

    let status = Command::new(&program)
        .args(&args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|source| HostError::Spawn { program, source })?;

    Ok(status.code().unwrap_or(-1))
}

fn probe_ssh(name: &str, entry: &HostEntry, options: &HostProbeOptions) -> HostHealthReport {
    let ssh_bin = options
        .ssh_binary
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ssh".to_string());
    let base_args = entry
        .ssh_base_args(options.connect_timeout_secs)
        .unwrap_or_default();

    let mut report = empty_report(name, entry);

    // If explicitly configured as Windows, probe via PowerShell first;
    // otherwise probe POSIX `sh -s` first and fall back to Windows PowerShell
    // if `sh` is unavailable on a stock Windows OpenSSH server.
    let prefer_windows = entry.platform == Some(Platform::Windows);

    let probe_output = if prefer_windows {
        run_ssh_windows_probe(&ssh_bin, &base_args)
    } else {
        match run_ssh_posix_probe(&ssh_bin, &base_args) {
            Ok(out) if out.success && out.stdout.contains("OS=") => Ok(out),
            Ok(posix_out) => {
                // Retry Windows probe if SSH connected (not an SSH auth/network
                // error 255) and `sh` simply wasn't found on Windows.
                if posix_out.exit_code != 255 {
                    match run_ssh_windows_probe(&ssh_bin, &base_args) {
                        Ok(win_out) if win_out.success && win_out.stdout.contains("OS=") => {
                            Ok(win_out)
                        }
                        _ => Ok(posix_out),
                    }
                } else {
                    Ok(posix_out)
                }
            }
            Err(err) => Err(err),
        }
    };

    match probe_output {
        Err(err) => {
            report.error = Some(err.to_string());
            report
        }
        Ok(out) if !out.success => {
            let reason = first_non_empty_lines(&out.stderr, &out.stdout)
                .unwrap_or_else(|| format!("ssh exited with status {}", out.exit_code));
            report.error = Some(reason);
            report
        }
        Ok(out) => {
            apply_probe_kv(&mut report, &out.stdout);
            report.reachable = true;
            finalize_warnings(&mut report, entry);
            report
        }
    }
}

fn probe_docker(
    name: &str,
    entry: &HostEntry,
    binary: &str,
    image: &str,
    user: Option<&str>,
    run_args: &[String],
    options: &HostProbeOptions,
) -> HostHealthReport {
    let mut report = empty_report(name, entry);

    let info_out = Command::new(binary)
        .args([
            "info",
            "--format",
            "{{.OSType}}|{{.Architecture}}|{{.ServerVersion}}",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();

    let info_out = match info_out {
        Ok(out) => out,
        Err(err) => {
            report.error = Some(format!("failed to execute `{binary}`: {err}"));
            return report;
        }
    };

    if !info_out.status.success() {
        let stderr = String::from_utf8_lossy(&info_out.stderr);
        let stdout = String::from_utf8_lossy(&info_out.stdout);
        report.error = Some(
            first_non_empty_lines(&stderr, &stdout)
                .unwrap_or_else(|| format!("`{binary} info` failed")),
        );
        return report;
    }

    report.reachable = true;
    let info_line = String::from_utf8_lossy(&info_out.stdout).trim().to_string();
    let parts: Vec<&str> = info_line.split('|').collect();
    if parts.len() >= 3 {
        if !parts[0].is_empty() {
            report.os = Some(parts[0].to_string());
        }
        if !parts[1].is_empty() {
            report.arch = Some(parts[1].to_string());
        }
        if !parts[2].is_empty() {
            report.os_version = Some(format!("{binary} {}", parts[2]));
        }
    }

    // Check whether the configured image is available locally.
    let inspect = Command::new(binary)
        .args(["image", "inspect", image])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let image_present = inspect.is_ok_and(|s| s.success());
    if !image_present {
        report.warnings.push(format!(
            "Docker image `{image}` is not pulled locally yet (run `{binary} pull {image}` or set `pull: true`)"
        ));
    } else if options.inspect_container {
        let mut cmd = Command::new(binary);
        cmd.args(["run", "--rm", "-i"]);
        if let Some(u) = user.filter(|s| !s.is_empty()) {
            cmd.args(["--user", u]);
        }
        cmd.args(run_args);
        cmd.args(["--entrypoint", "sh", image, "-s"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Ok(mut child) = cmd.spawn() {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(POSIX_PROBE_SCRIPT.as_bytes());
            }
            if let Ok(out) = child.wait_with_output()
                && out.status.success()
            {
                let stdout = String::from_utf8_lossy(&out.stdout);
                apply_probe_kv(&mut report, &stdout);
            }
        }
    }

    report
}

fn probe_local(name: &str, entry: &HostEntry) -> HostHealthReport {
    let mut report = empty_report(name, entry);
    report.reachable = true;
    report.os = Some(std::env::consts::OS.to_string());
    report.arch = Some(std::env::consts::ARCH.to_string());

    let tool_specs: &[(&str, &[&str])] = &[
        ("fastforge", &["--version"]),
        ("git", &["--version"]),
        ("flutter", &["--version"]),
        ("cargo", &["--version"]),
        ("go", &["version"]),
        ("docker", &["--version"]),
    ];

    for (tool, args) in tool_specs {
        let output = Command::new(tool)
            .args(*args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output();
        match output {
            Ok(out) if out.status.success() => {
                let first = first_non_empty_lines(
                    &String::from_utf8_lossy(&out.stdout),
                    &String::from_utf8_lossy(&out.stderr),
                );
                if *tool == "fastforge" {
                    report.fastforge_version = first.clone();
                }
                report.tools.push(ToolProbeResult {
                    name: (*tool).to_string(),
                    available: true,
                    version: first,
                    path: None,
                });
            }
            _ => {
                report.tools.push(ToolProbeResult {
                    name: (*tool).to_string(),
                    available: false,
                    version: None,
                    path: None,
                });
            }
        }
    }

    report
}

struct CmdResult {
    success: bool,
    exit_code: i32,
    stdout: String,
    stderr: String,
}

fn run_ssh_posix_probe(ssh_bin: &str, base_args: &[String]) -> Result<CmdResult, HostError> {
    let mut args = base_args.to_vec();
    args.push("sh".to_string());
    args.push("-s".to_string());

    let mut child = Command::new(ssh_bin)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| HostError::Spawn {
            program: ssh_bin.to_string(),
            source,
        })?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(POSIX_PROBE_SCRIPT.as_bytes());
    }

    let output = child
        .wait_with_output()
        .map_err(|source| HostError::Spawn {
            program: ssh_bin.to_string(),
            source,
        })?;

    Ok(CmdResult {
        success: output.status.success(),
        exit_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn run_ssh_windows_probe(ssh_bin: &str, base_args: &[String]) -> Result<CmdResult, HostError> {
    let mut args = base_args.to_vec();
    args.push(WINDOWS_POWERSHELL_PROBE.to_string());

    let output = Command::new(ssh_bin)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|source| HostError::Spawn {
            program: ssh_bin.to_string(),
            source,
        })?;

    Ok(CmdResult {
        success: output.status.success(),
        exit_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Parses `KEY=VALUE` lines emitted by the POSIX or Windows remote probe script.
pub fn parse_probe_kv_output(stdout: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for raw in stdout.lines() {
        let line = raw.trim();
        if let Some((key, val)) = line.split_once('=') {
            let k = key.trim();
            let v = val.trim();
            if !k.is_empty() && !v.is_empty() {
                map.insert(k.to_string(), v.to_string());
            }
        }
    }
    map
}

fn apply_probe_kv(report: &mut HostHealthReport, stdout: &str) {
    let kv = parse_probe_kv_output(stdout);

    if let Some(os) = kv.get("OS") {
        report.os = Some(os.clone());
    }
    if let Some(ver) = kv.get("OS_VERSION") {
        report.os_version = Some(ver.clone());
    }
    if let Some(arch) = kv.get("ARCH") {
        report.arch = Some(arch.clone());
    }
    if let Some(hostname) = kv.get("HOSTNAME") {
        report.hostname = Some(hostname.clone());
    }
    if let Some(kb) = kv.get("DISK_FREE_KB").and_then(|s| s.parse::<u64>().ok()) {
        report.disk_free_mb = Some(kb / 1024);
    }

    let mut tools_by_name: BTreeMap<String, ToolProbeResult> = BTreeMap::new();
    for (k, v) in &kv {
        if let Some(rest) = k.strip_prefix("TOOL_") {
            if let Some(name) = rest.strip_suffix("_PATH") {
                let entry =
                    tools_by_name
                        .entry(name.to_string())
                        .or_insert_with(|| ToolProbeResult {
                            name: name.to_string(),
                            available: true,
                            version: None,
                            path: None,
                        });
                entry.available = true;
                entry.path = Some(v.clone());
            } else if let Some(name) = rest.strip_suffix("_VER") {
                let entry =
                    tools_by_name
                        .entry(name.to_string())
                        .or_insert_with(|| ToolProbeResult {
                            name: name.to_string(),
                            available: true,
                            version: None,
                            path: None,
                        });
                entry.available = true;
                entry.version = Some(v.clone());
            }
        }
    }

    if let Some(ff) = tools_by_name.get("fastforge") {
        report.fastforge_version = ff.version.clone().or_else(|| ff.path.clone());
    }
    if tools_by_name.contains_key("rsync") {
        report.sync_method = Some("rsync".to_string());
    } else if tools_by_name.contains_key("tar") {
        report.sync_method = Some("tar".to_string());
    }

    report.tools = tools_by_name.into_values().collect();
}

fn finalize_warnings(report: &mut HostHealthReport, entry: &HostEntry) {
    if report.fastforge_version.is_none() {
        report.warnings.push(
            "fastforge CLI was not found on remote PATH (needed for remote `package` / `build`)"
                .to_string(),
        );
    }
    if let HostTransport::Ssh { sync: true, .. } = &entry.transport
        && report.sync_method.is_none()
    {
        report.warnings.push(
            "neither `rsync` nor `tar` was found on the remote host (workspace sync requires one)"
                .to_string(),
        );
    }
    if let Some(mb) = report.disk_free_mb
        && mb < 2048
    {
        report.warnings.push(format!(
            "low free disk space on remote host ({mb} MiB available)"
        ));
    }
}

fn empty_report(name: &str, entry: &HostEntry) -> HostHealthReport {
    HostHealthReport {
        name: name.to_string(),
        transport: entry.kind().to_string(),
        target: entry.target_summary(),
        reachable: false,
        latency_ms: 0,
        os: None,
        os_version: None,
        arch: None,
        hostname: None,
        fastforge_version: None,
        sync_method: None,
        disk_free_mb: None,
        tools: Vec::new(),
        warnings: Vec::new(),
        error: None,
    }
}

fn first_non_empty_lines(primary: &str, fallback: &str) -> Option<String> {
    let pick = |text: &str| {
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(3)
            .collect();
        (!lines.is_empty()).then(|| lines.join(" | "))
    };
    pick(primary).or_else(|| pick(fallback))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn parses_posix_probe_kv_output_and_flags_sync_and_disk_warnings() {
        let entry = HostEntry {
            transport: HostTransport::Ssh {
                host: "mac-mini.local".to_string(),
                user: Some("builder".to_string()),
                port: Some(22),
                identity_file: None,
                remote_workspace: "~/fastforge-workspace".to_string(),
                sync: true,
                ssh_args: vec![],
                shell: None,
                exclude: vec![],
            },
            platform: Some(Platform::MacOS),
            labels: vec!["macos-latest".to_string()],
            description: None,
        };

        let sample = "\
OS=Darwin
ARCH=arm64
HOSTNAME=mac-mini
OS_VERSION=15.3
DISK_FREE_KB=1048576
TOOL_fastforge_PATH=/opt/homebrew/bin/fastforge
TOOL_fastforge_VER=fastforge 0.7.6
TOOL_rsync_PATH=/usr/bin/rsync
TOOL_rsync_VER=openrsync
TOOL_xcodebuild_PATH=/usr/bin/xcodebuild
TOOL_xcodebuild_VER=Xcode 16.2
";

        let mut report = empty_report("mac-mini", &entry);
        apply_probe_kv(&mut report, sample);
        report.reachable = true;
        finalize_warnings(&mut report, &entry);

        assert_eq!(report.os.as_deref(), Some("Darwin"));
        assert_eq!(report.arch.as_deref(), Some("arm64"));
        assert_eq!(report.os_version.as_deref(), Some("15.3"));
        assert_eq!(report.fastforge_version.as_deref(), Some("fastforge 0.7.6"));
        assert_eq!(report.sync_method.as_deref(), Some("rsync"));
        assert_eq!(report.disk_free_mb, Some(1024));
        assert_eq!(report.tools.len(), 3);
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("low free disk space"))
        );
    }

    #[test]
    fn probes_ssh_host_with_fake_ssh_binary_and_reports_unreachable() {
        let temp = tempfile::tempdir().unwrap();
        let probe_file = temp.path().join("probe.txt");
        let args_log = temp.path().join("ssh_args.txt");
        fs::write(
            &probe_file,
            "OS=Linux\nARCH=x86_64\nHOSTNAME=build-linux\nDISK_FREE_KB=10485760\n\
             TOOL_fastforge_PATH=/usr/local/bin/fastforge\n\
             TOOL_fastforge_VER=fastforge 0.7.6\n\
             TOOL_tar_PATH=/usr/bin/tar\n",
        )
        .unwrap();

        let ok_ssh = create_fake_ssh(temp.path(), "ssh-ok", 0, &probe_file, &args_log);
        let fail_ssh = create_fake_ssh(temp.path(), "ssh-fail", 255, &probe_file, &args_log);

        let entry = HostEntry {
            transport: HostTransport::Ssh {
                host: "10.0.0.5".to_string(),
                user: Some("ci".to_string()),
                port: Some(2222),
                identity_file: None,
                remote_workspace: "~/work".to_string(),
                sync: true,
                ssh_args: vec![],
                shell: None,
                exclude: vec![],
            },
            platform: Some(Platform::Linux),
            labels: vec!["ubuntu-latest".to_string()],
            description: None,
        };

        let report = probe_host(
            "linux-box",
            &entry,
            &HostProbeOptions {
                connect_timeout_secs: 7,
                ssh_binary: Some(ok_ssh),
                inspect_container: false,
            },
        );
        assert!(report.reachable);
        assert_eq!(report.os.as_deref(), Some("Linux"));
        assert_eq!(report.sync_method.as_deref(), Some("tar"));
        assert!(report.warnings.is_empty());

        let recorded_args = fs::read_to_string(&args_log).unwrap();
        assert!(recorded_args.contains("BatchMode=yes"));
        assert!(recorded_args.contains("ConnectTimeout=7"));
        assert!(recorded_args.contains("ci@10.0.0.5"));

        let bad_report = probe_host(
            "linux-box",
            &entry,
            &HostProbeOptions {
                connect_timeout_secs: 5,
                ssh_binary: Some(fail_ssh),
                inspect_container: false,
            },
        );
        assert!(!bad_report.reachable);
        assert!(bad_report.error.is_some());
    }

    fn create_fake_ssh(
        dir: &Path,
        name: &str,
        exit_code: i32,
        output_file: &Path,
        args_log: &Path,
    ) -> PathBuf {
        #[cfg(windows)]
        {
            let script = dir.join(format!("{name}.bat"));
            if exit_code == 0 {
                fs::write(
                    &script,
                    format!(
                        "@echo off\r\necho %* > \"{}\"\r\ntype \"{}\"\r\nexit /b 0\r\n",
                        args_log.display(),
                        output_file.display()
                    ),
                )
                .unwrap();
            } else {
                fs::write(
                    &script,
                    format!("@echo off\r\necho Permission denied (publickey) 1>&2\r\nexit /b {exit_code}\r\n"),
                )
                .unwrap();
            }
            script
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = dir.join(name);
            if exit_code == 0 {
                fs::write(
                    &script,
                    format!(
                        "#!/bin/sh\necho \"$@\" > \"{}\"\ncat \"{}\"\nexit 0\n",
                        args_log.display(),
                        output_file.display()
                    ),
                )
                .unwrap();
            } else {
                fs::write(
                    &script,
                    format!(
                        "#!/bin/sh\necho \"Permission denied (publickey)\" >&2\nexit {exit_code}\n"
                    ),
                )
                .unwrap();
            }
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            script
        }
    }
}
