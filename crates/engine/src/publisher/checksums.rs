//! Checksum (`SHA256SUMS.txt`) generation, incremental merging, and optional
//! cryptographic signing via Cosign (Sigstore keyless OIDC or key-based) or GPG.

use crate::publisher::common::{argument, argument_or_env, cli_command, file_name};
use crate::publisher::github::flag;
use fastforge_core::{PublishConfig, PublishError};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

pub const DEFAULT_CHECKSUMS_FILENAME: &str = "SHA256SUMS.txt";
const ENV_COSIGN_KEY: &str = "COSIGN_KEY";
const ENV_GPG_KEY: &str = "GPG_KEY";
const ENV_FASTFORGE_GPG_KEY: &str = "FASTFORGE_GPG_KEY";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SigningMode {
    None,
    Cosign {
        /// Optional key path/KMS URI; `None` uses Sigstore keyless OIDC signing.
        key: Option<String>,
        /// Emit only `<file>.bundle` instead of also writing `.sig`/`.pem`.
        bundle_only: bool,
    },
    Gpg {
        key: Option<String>,
        armor: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksumSigningOptions {
    pub checksums: bool,
    pub checksums_name: String,
    pub sign: SigningMode,
    /// When `true`, also sign the artifact itself (in addition to `SHA256SUMS.txt`).
    /// When `checksums` is `false` and `sign` is enabled, the artifact is always signed.
    pub sign_artifact: bool,
}

impl ChecksumSigningOptions {
    pub fn parse(config: &PublishConfig) -> Result<Self, PublishError> {
        let checksums = flag(config, &["checksums"]);
        let checksums_name = argument(config, &["checksums-name"])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_CHECKSUMS_FILENAME.to_string());
        validate_filename(&checksums_name)?;

        let sign = match argument(config, &["sign"])
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty())
            .as_deref()
        {
            None | Some("none") | Some("false") => SigningMode::None,
            Some("cosign") => SigningMode::Cosign {
                key: argument_or_env(config, &["cosign-key"], &[ENV_COSIGN_KEY])
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty()),
                bundle_only: flag(config, &["cosign-bundle-only"]),
            },
            Some("gpg") => {
                let no_armor = flag(config, &["gpg-no-armor"])
                    || argument(config, &["gpg-armor"]).is_some_and(|v| v == "false" || v == "0");
                SigningMode::Gpg {
                    key: argument_or_env(
                        config,
                        &["gpg-key"],
                        &[ENV_GPG_KEY, ENV_FASTFORGE_GPG_KEY],
                    )
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty()),
                    armor: !no_armor,
                }
            }
            Some(other) => {
                return Err(PublishError::General(format!(
                    "Unsupported `sign` mode `{other}`: expected `cosign`, `gpg`, or `none`."
                )));
            }
        };

        let sign_artifact = flag(config, &["sign-artifact"]);

        Ok(Self {
            checksums,
            checksums_name,
            sign,
            sign_artifact,
        })
    }

    pub fn is_active(&self) -> bool {
        self.checksums || !matches!(self.sign, SigningMode::None)
    }
}

/// Generated checksum and signature files stored in a temporary directory that
/// stays alive until dropped.
pub struct ChecksumSidecars {
    _temp_dir: TempDir,
    pub files: Vec<PathBuf>,
}

/// Abstracts invoking external signing CLIs (`cosign`, `gpg`) for unit testing.
pub trait SignatureRunner {
    fn run(&self, program: &str, args: &[String]) -> Result<(), PublishError>;
}

pub struct SystemSignatureRunner;

impl SignatureRunner for SystemSignatureRunner {
    fn run(&self, program: &str, args: &[String]) -> Result<(), PublishError> {
        let output = cli_command(program)
            .args(args)
            .output()
            .map_err(|e| PublishError::CommandFailed(format!("Failed to run `{program}`: {e}")))?;
        if !output.status.success() {
            return Err(PublishError::CommandFailed(format!(
                "`{program}` failed ({}): {}{}",
                output.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&output.stderr).trim(),
                String::from_utf8_lossy(&output.stdout).trim()
            )));
        }
        Ok(())
    }
}

fn validate_filename(name: &str) -> Result<(), PublishError> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return Err(PublishError::General(format!(
            "Invalid checksums filename `{name}`: must be a plain filename without path separators."
        )));
    }
    Ok(())
}

/// Computes lowercase hex SHA-256 of a local file.
pub fn compute_sha256_file(path: &Path) -> Result<String, PublishError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

/// Parses a standard `SHA256SUMS.txt` file (`<64-hex>  <filename>` or
/// `<64-hex> *<filename>`) into a deterministic `filename -> lowercase_hex` map.
pub fn parse_sha256sums(content: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((hash, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let name = rest
            .trim_start()
            .strip_prefix('*')
            .unwrap_or(rest.trim_start());
        let name = name.trim();
        if !name.is_empty() {
            map.insert(name.to_string(), hash.to_ascii_lowercase());
        }
    }
    map
}

/// Formats a `filename -> sha256` map in standard GNU `sha256sum -c` format
/// (`<64-hex>  <filename>\n`, sorted by filename).
pub fn format_sha256sums(entries: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    for (name, hash) in entries {
        out.push_str(&format!("{}  {name}\n", hash.to_ascii_lowercase()));
    }
    out
}

/// Generates (or incrementally merges) a `SHA256SUMS.txt` file for `files`.
pub fn generate_or_merge_sha256sums(
    files: &[PathBuf],
    existing: Option<&str>,
) -> Result<String, PublishError> {
    let mut entries = existing.map(parse_sha256sums).unwrap_or_default();
    for path in files {
        let name = file_name(&path.display().to_string())?;
        let digest = compute_sha256_file(path)?;
        entries.insert(name, digest);
    }
    Ok(format_sha256sums(&entries))
}

/// Verifies every entry in `content` against files located inside `dir`
/// (equivalent to `sha256sum -c`).
pub fn verify_sha256sums(content: &str, dir: &Path) -> Result<(), PublishError> {
    let entries = parse_sha256sums(content);
    if entries.is_empty() {
        return Err(PublishError::General(
            "SHA256SUMS content contains no valid checksum entries.".to_string(),
        ));
    }
    for (name, expected) in entries {
        let target = dir.join(&name);
        let actual = compute_sha256_file(&target)?;
        if actual != expected {
            return Err(PublishError::General(format!(
                "Checksum mismatch for `{name}`: expected {expected}, got {actual}"
            )));
        }
    }
    Ok(())
}

/// Signs `target_file` with `mode`, writing detached signature/bundle artifacts
/// into `out_dir`, and returns the paths of generated signature files.
pub fn sign_file_with_runner(
    target_file: &Path,
    mode: &SigningMode,
    out_dir: &Path,
    runner: &dyn SignatureRunner,
) -> Result<Vec<PathBuf>, PublishError> {
    let name = file_name(&target_file.display().to_string())?;
    match mode {
        SigningMode::None => Ok(Vec::new()),
        SigningMode::Cosign { key, bundle_only } => {
            let bundle_path = out_dir.join(format!("{name}.bundle"));
            let sig_path = out_dir.join(format!("{name}.sig"));
            let cert_path = out_dir.join(format!("{name}.pem"));

            let mut args = vec!["sign-blob".to_string(), "--yes".to_string()];
            if let Some(k) = key {
                args.push("--key".to_string());
                args.push(k.clone());
            }
            args.push("--bundle".to_string());
            args.push(bundle_path.display().to_string());
            if !bundle_only {
                args.push("--output-signature".to_string());
                args.push(sig_path.display().to_string());
                if key.is_none() {
                    args.push("--output-certificate".to_string());
                    args.push(cert_path.display().to_string());
                }
            }
            args.push(target_file.display().to_string());

            runner.run("cosign", &args)?;

            let mut outputs = Vec::new();
            for candidate in [bundle_path, sig_path, cert_path] {
                if candidate.is_file() {
                    outputs.push(candidate);
                }
            }
            if outputs.is_empty() {
                return Err(PublishError::CommandFailed(
                    "cosign sign-blob completed but produced no signature or bundle files."
                        .to_string(),
                ));
            }
            Ok(outputs)
        }
        SigningMode::Gpg { key, armor } => {
            let ext = if *armor { "asc" } else { "sig" };
            let sig_path = out_dir.join(format!("{name}.{ext}"));
            let mut args = vec![
                "--batch".to_string(),
                "--yes".to_string(),
                "--detach-sign".to_string(),
            ];
            if *armor {
                args.push("--armor".to_string());
            }
            if let Some(k) = key {
                args.push("--local-user".to_string());
                args.push(k.clone());
            }
            args.push("--output".to_string());
            args.push(sig_path.display().to_string());
            args.push(target_file.display().to_string());

            runner.run("gpg", &args)?;

            if !sig_path.is_file() {
                return Err(PublishError::CommandFailed(format!(
                    "gpg --detach-sign completed but did not create {}",
                    sig_path.display()
                )));
            }
            Ok(vec![sig_path])
        }
    }
}

/// Generates `SHA256SUMS.txt` (optionally merged with `existing_checksums`) and
/// optional Cosign/GPG signature sidecars for a published artifact.
pub fn prepare_sidecars_with_runner(
    artifact_path: &Path,
    options: &ChecksumSigningOptions,
    existing_checksums: Option<&str>,
    runner: &dyn SignatureRunner,
) -> Result<ChecksumSidecars, PublishError> {
    let temp_dir = TempDir::new()?;
    let mut files = Vec::new();

    if options.checksums {
        let content =
            generate_or_merge_sha256sums(&[artifact_path.to_path_buf()], existing_checksums)?;
        let sums_path = temp_dir.path().join(&options.checksums_name);
        std::fs::write(&sums_path, content)?;
        files.push(sums_path.clone());

        if !matches!(options.sign, SigningMode::None) {
            let sigs = sign_file_with_runner(&sums_path, &options.sign, temp_dir.path(), runner)?;
            files.extend(sigs);
        }
    }

    let should_sign_artifact =
        !matches!(options.sign, SigningMode::None) && (!options.checksums || options.sign_artifact);
    if should_sign_artifact {
        let sigs = sign_file_with_runner(artifact_path, &options.sign, temp_dir.path(), runner)?;
        files.extend(sigs);
    }

    Ok(ChecksumSidecars {
        _temp_dir: temp_dir,
        files,
    })
}

pub fn prepare_sidecars(
    artifact_path: &Path,
    options: &ChecksumSigningOptions,
    existing_checksums: Option<&str>,
) -> Result<ChecksumSidecars, PublishError> {
    prepare_sidecars_with_runner(
        artifact_path,
        options,
        existing_checksums,
        &SystemSignatureRunner,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use tempfile::tempdir;

    struct FakeSigner {
        calls: RefCell<Vec<(String, Vec<String>)>>,
    }

    impl FakeSigner {
        fn new() -> Self {
            Self {
                calls: RefCell::new(Vec::new()),
            }
        }
    }

    impl SignatureRunner for FakeSigner {
        fn run(&self, program: &str, args: &[String]) -> Result<(), PublishError> {
            self.calls
                .borrow_mut()
                .push((program.to_string(), args.to_vec()));
            for pair in args.windows(2) {
                if matches!(
                    pair[0].as_str(),
                    "--bundle" | "--output-signature" | "--output-certificate" | "--output"
                ) {
                    std::fs::write(&pair[1], format!("fake-{program}-output"))?;
                }
            }
            Ok(())
        }
    }

    #[test]
    fn generates_merges_and_verifies_sha256sums() {
        let dir = tempdir().unwrap();
        let mac = dir.path().join("app-1.0.0-macos.dmg");
        let win = dir.path().join("app-1.0.0-windows.exe");
        std::fs::write(&mac, b"macos build").unwrap();
        std::fs::write(&win, b"windows build").unwrap();

        let first = generate_or_merge_sha256sums(std::slice::from_ref(&mac), None).unwrap();
        let merged =
            generate_or_merge_sha256sums(std::slice::from_ref(&win), Some(&first)).unwrap();

        let lines: Vec<&str> = merged.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with("  app-1.0.0-macos.dmg"));
        assert!(lines[1].ends_with("  app-1.0.0-windows.exe"));

        verify_sha256sums(&merged, dir.path()).unwrap();

        // Tampering fails verification.
        std::fs::write(&win, b"tampered").unwrap();
        assert!(verify_sha256sums(&merged, dir.path()).is_err());
    }

    #[test]
    fn cosign_keyless_signs_checksums_and_optional_artifact() {
        let dir = tempdir().unwrap();
        let artifact = dir.path().join("hello-1.0.0.tar.gz");
        std::fs::write(&artifact, b"tarball").unwrap();

        let opts = ChecksumSigningOptions {
            checksums: true,
            checksums_name: DEFAULT_CHECKSUMS_FILENAME.to_string(),
            sign: SigningMode::Cosign {
                key: None,
                bundle_only: false,
            },
            sign_artifact: true,
        };
        let signer = FakeSigner::new();
        let sidecars = prepare_sidecars_with_runner(&artifact, &opts, None, &signer).unwrap();

        let names: Vec<String> = sidecars
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec![
                "SHA256SUMS.txt",
                "SHA256SUMS.txt.bundle",
                "SHA256SUMS.txt.sig",
                "SHA256SUMS.txt.pem",
                "hello-1.0.0.tar.gz.bundle",
                "hello-1.0.0.tar.gz.sig",
                "hello-1.0.0.tar.gz.pem",
            ]
        );
        let calls = signer.calls.borrow();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, "cosign");
        assert!(calls[0].1.contains(&"sign-blob".to_string()));
        assert!(calls[0].1.contains(&"--yes".to_string()));
        assert!(!calls[0].1.contains(&"--key".to_string()));
    }

    #[test]
    fn gpg_signs_checksums_with_armor_and_key() {
        let dir = tempdir().unwrap();
        let artifact = dir.path().join("hello-1.0.0.deb");
        std::fs::write(&artifact, b"deb").unwrap();

        let opts = ChecksumSigningOptions {
            checksums: true,
            checksums_name: DEFAULT_CHECKSUMS_FILENAME.to_string(),
            sign: SigningMode::Gpg {
                key: Some("ABCD1234".to_string()),
                armor: true,
            },
            sign_artifact: false,
        };
        let signer = FakeSigner::new();
        let sidecars = prepare_sidecars_with_runner(&artifact, &opts, None, &signer).unwrap();

        let names: Vec<String> = sidecars
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["SHA256SUMS.txt", "SHA256SUMS.txt.asc"]);

        let calls = signer.calls.borrow();
        assert_eq!(calls[0].0, "gpg");
        assert!(calls[0].1.contains(&"--detach-sign".to_string()));
        assert!(calls[0].1.contains(&"--armor".to_string()));
        assert!(calls[0].1.contains(&"--local-user".to_string()));
        assert!(calls[0].1.contains(&"ABCD1234".to_string()));
    }
}
