use std::process::Command;

fn fastforge_cmd() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fastforge"));
    cmd.arg("--no-version-check");
    cmd
}

#[test]
fn cli_signing_help_surfaces_keychain_subcommands_and_aliases() {
    let signing_help = fastforge_cmd()
        .args(["signing", "--help"])
        .output()
        .expect("run fastforge signing --help");
    assert!(signing_help.status.success());
    let stdout = String::from_utf8_lossy(&signing_help.stdout);
    assert!(stdout.contains("keychain"));

    let kc_help = fastforge_cmd()
        .args(["signing", "keychain", "--help"])
        .output()
        .expect("run fastforge signing keychain --help");
    assert!(kc_help.status.success());
    let kc_stdout = String::from_utf8_lossy(&kc_help.stdout);
    for expected in [
        "init",
        "import",
        "add-certificate",
        "list",
        "identities",
        "delete",
        "cleanup",
    ] {
        assert!(
            kc_stdout.contains(expected),
            "expected `{expected}` in `signing keychain --help`, got:\n{kc_stdout}"
        );
    }

    for sub in ["init", "import", "list", "delete"] {
        let out = fastforge_cmd()
            .args(["signing", "keychain", sub, "--help"])
            .output()
            .expect("run subcommand --help");
        assert!(
            out.status.success(),
            "`signing keychain {sub} --help` failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn cli_signing_keychain_validates_arguments_and_protects_login_keychain() {
    // Conflicting --name and --path
    let conflict = fastforge_cmd()
        .args([
            "signing",
            "keychain",
            "init",
            "--name",
            "ci",
            "--path",
            "/tmp/ci.keychain-db",
        ])
        .output()
        .unwrap();
    assert!(!conflict.status.success());

    // Conflicting --all and --name on delete
    let delete_conflict = fastforge_cmd()
        .args(["signing", "keychain", "delete", "--all", "--name", "ci"])
        .output()
        .unwrap();
    assert!(!delete_conflict.status.success());

    // Import without any certificate fails clearly
    let no_cert = fastforge_cmd()
        .args(["signing", "keychain", "import"])
        .output()
        .unwrap();
    assert!(!no_cert.status.success());
    let stderr = String::from_utf8_lossy(&no_cert.stderr);
    assert!(stderr.contains("--certificate"));

    // Orphan --certificate-password fails without leaking secret value
    let orphan_pw = fastforge_cmd()
        .args([
            "signing",
            "keychain",
            "init",
            "--certificate-password",
            "SUPER_SECRET_ORPHAN_PW",
        ])
        .output()
        .unwrap();
    assert!(!orphan_pw.status.success());
    let orphan_stderr = String::from_utf8_lossy(&orphan_pw.stderr);
    assert!(!orphan_stderr.contains("SUPER_SECRET_ORPHAN_PW"));

    // Invalid traversal keychain name is rejected
    let bad_name = fastforge_cmd()
        .args(["signing", "keychain", "init", "--name", "../escape"])
        .output()
        .unwrap();
    assert!(!bad_name.status.success());
    assert!(String::from_utf8_lossy(&bad_name.stderr).contains("invalid keychain name"));

    // Deleting protected login.keychain-db is always rejected
    let protected = fastforge_cmd()
        .args([
            "signing",
            "keychain",
            "delete",
            "--name",
            "login.keychain-db",
        ])
        .output()
        .unwrap();
    assert!(!protected.status.success());
    assert!(String::from_utf8_lossy(&protected.stderr).contains("protected"));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn cli_signing_keychain_reports_unsupported_platform_on_non_macos() {
    for args in [
        vec!["signing", "keychain", "list"],
        vec!["signing", "keychain", "init"],
        vec!["signing", "keychain", "delete", "--all"],
    ] {
        let out = fastforge_cmd().args(&args).output().unwrap();
        assert!(!out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("only supported on macOS"),
            "expected macOS-only error for {args:?}, got:\n{stderr}"
        );
    }
}
