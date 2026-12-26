use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;

fn fastforge_bin() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fastforge"));
    cmd.arg("--no-version-check");
    cmd
}

fn parse_stdout_json(output: &std::process::Output) -> Value {
    let stdout = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(&stdout).unwrap_or_else(|err| {
        panic!(
            "stdout was not valid JSON ({err}):\n--- stdout ---\n{stdout}\n--- stderr ---\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn package_prebuilt_zip_emits_pure_json_envelope() {
    let temp = tempfile::tempdir().unwrap();
    let input_dir = temp.path().join("prebuilt");
    let output_dir = temp.path().join("dist");
    fs::create_dir_all(&input_dir).unwrap();
    fs::write(input_dir.join("demo"), b"#!/bin/sh\necho hi\n").unwrap();

    let output = fastforge_bin()
        .current_dir(temp.path())
        .args([
            "package",
            "--input-dir",
            input_dir.to_str().unwrap(),
            "--app-name",
            "demo",
            "--app-binary",
            "demo",
            "--app-version",
            "1.2.3",
            "--platform",
            "linux",
            "--targets",
            "zip",
            "--output",
            output_dir.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("failed to run fastforge package");

    assert!(
        output.status.success(),
        "expected exit 0, stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let json = parse_stdout_json(&output);
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "package");
    assert!(json["durationMs"].is_u64());
    assert_eq!(json["published"], serde_json::json!([]));
    assert!(json.get("error").is_none());

    let artifacts = json["artifacts"]
        .as_array()
        .expect("artifacts should be an array");
    assert_eq!(artifacts.len(), 1);
    let path = artifacts[0]["path"]
        .as_str()
        .expect("artifact path should be a string");
    assert!(
        Path::new(path).is_file(),
        "artifact path should exist on disk: {path}"
    );
    assert!(artifacts[0]["size"].as_u64().unwrap_or(0) > 0);
    assert_eq!(
        artifacts[0]["sha256"].as_str().unwrap_or("").len(),
        64,
        "sha256 should be 64 hex chars"
    );
}

#[test]
fn package_error_with_global_output_format_json_emits_error_envelope() {
    let temp = tempfile::tempdir().unwrap();
    let output = fastforge_bin()
        .current_dir(temp.path())
        .args(["--output-format", "json", "package", "--targets", "zip"])
        .output()
        .expect("failed to run fastforge package");

    assert!(!output.status.success(), "expected non-zero exit");
    let json = parse_stdout_json(&output);
    assert_eq!(json["ok"], false);
    assert_eq!(json["command"], "package");
    assert_eq!(json["error"]["code"], "package_failed");
    assert!(
        !json["error"]["message"]
            .as_str()
            .unwrap_or("")
            .trim()
            .is_empty()
    );
}

#[test]
fn build_error_emits_json_envelope() {
    let temp = tempfile::tempdir().unwrap();
    let output = fastforge_bin()
        .current_dir(temp.path())
        .args(["build", "--platform", "nonexistent-os", "--json"])
        .output()
        .expect("failed to run fastforge build");

    assert!(!output.status.success(), "expected non-zero exit");
    let json = parse_stdout_json(&output);
    assert_eq!(json["ok"], false);
    assert_eq!(json["command"], "build");
    assert_eq!(json["error"]["code"], "build_failed");
}

#[test]
fn publish_error_emits_json_envelope() {
    let temp = tempfile::tempdir().unwrap();
    let output = fastforge_bin()
        .current_dir(temp.path())
        .args([
            "publish",
            "--path",
            "missing.zip",
            "--targets",
            "unknown-target",
            "--json",
        ])
        .output()
        .expect("failed to run fastforge publish");

    assert!(!output.status.success(), "expected non-zero exit");
    let json = parse_stdout_json(&output);
    assert_eq!(json["ok"], false);
    assert_eq!(json["command"], "publish");
    assert_eq!(json["error"]["code"], "publish_failed");
}

#[test]
fn workflow_validate_and_list_emit_pure_json_envelope() {
    let temp = tempfile::tempdir().unwrap();
    let wf_dir = temp.path().join(".fastforge/workflows");
    fs::create_dir_all(&wf_dir).unwrap();

    let valid_wf = wf_dir.join("release.yml");
    fs::write(
        &valid_wf,
        r#"name: Release
on:
  workflow_dispatch:
jobs:
  setup:
    runs-on: ubuntu-latest
    steps:
      - name: Setup Fastforge
        uses: fastforgedev/actions/setup@main
"#,
    )
    .unwrap();

    let validate_ok = fastforge_bin()
        .current_dir(temp.path())
        .args(["workflow", "validate", valid_wf.to_str().unwrap(), "--json"])
        .output()
        .expect("failed to run workflow validate");
    assert!(validate_ok.status.success());
    let json = parse_stdout_json(&validate_ok);
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "workflow validate");
    assert_eq!(json["data"]["valid"], true);
    assert_eq!(json["data"]["name"], "Release");

    let list_ok = fastforge_bin()
        .current_dir(temp.path())
        .args([
            "workflow",
            "list",
            "--dir",
            temp.path().to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("failed to run workflow list");
    assert!(list_ok.status.success());
    let json = parse_stdout_json(&list_ok);
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "workflow list");
    let workflows = json["data"]["workflows"].as_array().unwrap();
    assert_eq!(workflows.len(), 1);
    assert_eq!(workflows[0]["name"], "Release");

    let invalid_wf = temp.path().join("broken.yml");
    fs::write(&invalid_wf, "not: [valid: yaml").unwrap();
    let validate_err = fastforge_bin()
        .current_dir(temp.path())
        .args([
            "--output-format",
            "json",
            "workflow",
            "validate",
            invalid_wf.to_str().unwrap(),
        ])
        .output()
        .expect("failed to run workflow validate on invalid file");
    assert!(!validate_err.status.success());
    let json = parse_stdout_json(&validate_err);
    assert_eq!(json["ok"], false);
    assert_eq!(json["command"], "workflow validate");
    assert_eq!(json["data"]["valid"], false);
    assert_eq!(json["error"]["code"], "workflow_invalid");
}

#[test]
fn workflow_run_emits_pure_json_envelope_with_packaged_artifacts() {
    let temp = tempfile::tempdir().unwrap();
    let input_dir = temp.path().join("prebuilt");
    let output_dir = temp.path().join("dist");
    fs::create_dir_all(&input_dir).unwrap();
    fs::write(input_dir.join("demo"), b"demo binary payload").unwrap();

    let wf_file = temp.path().join("package.yml");
    fs::write(
        &wf_file,
        format!(
            r#"name: Package Demo
on:
  workflow_dispatch:
jobs:
  pkg:
    runs-on: ubuntu-latest
    steps:
      - name: Setup
        uses: fastforgedev/actions/setup@main
      - name: Package zip
        uses: fastforgedev/actions/package@main
        with:
          input-dir: "{}"
          app-name: demo
          app-binary: demo
          app-version: 1.0.0
          platform: linux
          target: zip
          output: "{}"
"#,
            input_dir.display().to_string().replace('\\', "/"),
            output_dir.display().to_string().replace('\\', "/"),
        ),
    )
    .unwrap();

    let output = fastforge_bin()
        .current_dir(temp.path())
        .args([
            "workflow",
            "run",
            "--file",
            wf_file.to_str().unwrap(),
            "--workspace",
            temp.path().to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("failed to run workflow run");

    assert!(
        output.status.success(),
        "expected exit 0, stderr:\n{}\nstdout:\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );

    let json = parse_stdout_json(&output);
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "workflow run");
    assert_eq!(json["data"]["workflow"], "Package Demo");
    assert_eq!(json["data"]["jobs"][0]["jobId"], "pkg");
    assert_eq!(json["data"]["jobs"][0]["conclusion"], "success");

    let artifacts = json["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 1);
    let path = artifacts[0]["path"].as_str().unwrap();
    assert!(Path::new(path).is_file());
    assert!(artifacts[0]["size"].as_u64().unwrap_or(0) > 0);
    assert_eq!(artifacts[0]["sha256"].as_str().unwrap_or("").len(), 64);
}

#[cfg(unix)]
#[test]
fn package_hooks_stdout_is_routed_to_stderr_in_json_mode() {
    let temp = tempfile::tempdir().unwrap();
    let input_dir = temp.path().join("prebuilt");
    let output_dir = temp.path().join("dist");
    fs::create_dir_all(&input_dir).unwrap();
    fs::write(input_dir.join("demo"), b"demo").unwrap();

    let output = fastforge_bin()
        .current_dir(temp.path())
        .args([
            "package",
            "--input-dir",
            input_dir.to_str().unwrap(),
            "--app-name",
            "demo",
            "--app-binary",
            "demo",
            "--app-version",
            "1.0.0",
            "--platform",
            "linux",
            "--targets",
            "zip",
            "--output",
            output_dir.to_str().unwrap(),
            "--hook-pre",
            "echo pre-hook-banner",
            "--hook-post",
            "echo post-hook-banner",
            "--json",
        ])
        .output()
        .expect("failed to run fastforge package with hooks");

    assert!(
        output.status.success(),
        "expected exit 0, stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json = parse_stdout_json(&output);
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "package");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("pre-hook-banner"));
    assert!(stderr.contains("post-hook-banner"));
}

#[test]
fn workflow_run_shell_step_stdout_is_routed_to_stderr_in_json_mode() {
    let temp = tempfile::tempdir().unwrap();
    let wf_file = temp.path().join("echo.yml");
    let shell = if cfg!(windows) { "cmd" } else { "sh" };
    fs::write(
        &wf_file,
        format!(
            r#"name: Echo Step
on:
  workflow_dispatch:
jobs:
  say:
    runs-on: ubuntu-latest
    steps:
      - name: Print banner
        shell: {shell}
        run: echo noisy-step-stdout
"#
        ),
    )
    .unwrap();

    let output = fastforge_bin()
        .current_dir(temp.path())
        .args([
            "workflow",
            "run",
            "--file",
            wf_file.to_str().unwrap(),
            "--workspace",
            temp.path().to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("failed to run workflow run");

    assert!(
        output.status.success(),
        "expected exit 0, stderr:\n{}\nstdout:\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let json = parse_stdout_json(&output);
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "workflow run");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("noisy-step-stdout"),
        "expected step stdout to be routed to stderr, got:\n{stderr}"
    );
}
