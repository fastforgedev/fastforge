//! Regression checks for the root installer/uninstaller scripts.
//!
//! PowerShell's `iwr <url> | iex` decodes UTF-8 HTTP responses without stripping
//! a leading BOM (`EF BB BF`), so `Invoke-Expression` receives `\uFEFF#` and
//! tries to execute it as a command name instead of a comment (issue #446).
//! Keeping `.ps1` scripts BOM-free and pure ASCII also avoids Windows PowerShell
//! 5.1 local-file ANSI code-page mojibake without reintroducing a BOM.

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("apps/cli is two levels under repository root")
        .to_path_buf()
}

#[test]
fn install_and_uninstall_scripts_have_no_bom() {
    let root = repo_root();
    for name in ["install.ps1", "uninstall.ps1", "install.sh", "uninstall.sh"] {
        let path = root.join(name);
        let bytes = fs::read(&path).unwrap_or_else(|e| panic!("failed to read {name}: {e}"));
        assert!(
            !bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
            "{name} must not start with a UTF-8 BOM (breaks `iwr ... | iex`)"
        );
        assert!(
            !bytes.starts_with(&[0xFF, 0xFE]) && !bytes.starts_with(&[0xFE, 0xFF]),
            "{name} must not start with a UTF-16 BOM"
        );
    }
}

#[test]
fn powershell_scripts_are_pure_ascii() {
    let root = repo_root();
    for name in ["install.ps1", "uninstall.ps1"] {
        let path = root.join(name);
        let bytes = fs::read(&path).unwrap_or_else(|e| panic!("failed to read {name}: {e}"));
        if let Some((idx, byte)) = bytes.iter().enumerate().find(|(_, b)| !b.is_ascii()) {
            panic!(
                "{name} contains non-ASCII byte 0x{byte:02X} at offset {idx}; keep PowerShell scripts ASCII-only so they work cleanly with both `iwr | iex` and local Windows PowerShell 5.1 without a BOM"
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn powershell_scripts_parse_cleanly_as_iex_utf8_input() {
    use std::process::Command;

    let root = repo_root();
    let check_script = r#"
$ErrorActionPreference = 'Stop'
$bytes = [System.IO.File]::ReadAllBytes($env:FASTFORGE_TEST_SCRIPT_PATH)
$text = [System.Text.Encoding]::UTF8.GetString($bytes)
$tokens = $null
$errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseInput($text, [ref]$tokens, [ref]$errors)
if ($errors.Count -gt 0) {
  $messages = ($errors | ForEach-Object { $_.Message }) -join '; '
  throw "Parse errors: $messages"
}
$firstStmt = $ast.EndBlock.Statements[0]
if ($firstStmt.GetType().Name -ne 'AssignmentStatementAst' -or $firstStmt.Extent.Text -ne "`$ErrorActionPreference = 'Stop'") {
  throw "Unexpected first statement (possible BOM or leading non-comment): $($firstStmt.GetType().Name): $($firstStmt.Extent.Text)"
}
"#;

    let shells: Vec<&str> = ["powershell", "pwsh"]
        .into_iter()
        .filter(|shell| {
            Command::new(shell)
                .args(["-NoProfile", "-Command", "exit 0"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        })
        .collect();
    assert!(
        !shells.is_empty(),
        "expected powershell or pwsh to be available on Windows"
    );

    for shell in shells {
        for name in ["install.ps1", "uninstall.ps1"] {
            let path = root.join(name);
            let output = Command::new(shell)
                .env("FASTFORGE_TEST_SCRIPT_PATH", &path)
                .args(["-NoProfile", "-NonInteractive", "-Command", check_script])
                .output()
                .unwrap_or_else(|e| panic!("failed to invoke {shell} for {name}: {e}"));
            assert!(
                output.status.success(),
                "{shell} failed to validate {name}:\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}
