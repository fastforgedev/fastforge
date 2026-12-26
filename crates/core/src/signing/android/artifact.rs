use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::Builder;

use crate::signing::android::AndroidSigningError;
use crate::signing::android::keystore::{KeystoreInspectOptions, inspect_keystore};
use crate::signing::android::tools::{AndroidTools, run_tool};
use crate::signing::{Redacted, SecretInput};

const KS_PASS_ENV: &str = "FASTFORGE_ANDROID_KS_PASS";
const KEY_PASS_ENV: &str = "FASTFORGE_ANDROID_KEY_PASS";

/// Supported Android release artifact formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AndroidArtifactFormat {
    Apk,
    Aab,
}

impl AndroidArtifactFormat {
    pub fn from_path(path: &Path) -> Result<Self, AndroidSigningError> {
        match path.extension().and_then(|e| e.to_str()) {
            Some(ext) if ext.eq_ignore_ascii_case("apk") => Ok(Self::Apk),
            Some(ext) if ext.eq_ignore_ascii_case("aab") => Ok(Self::Aab),
            _ => Err(AndroidSigningError::UnknownArtifactFormat(
                path.to_path_buf(),
            )),
        }
    }
}

/// Optional APK Signature Scheme toggles forwarded to `apksigner sign`.
#[derive(Debug, Clone, Default)]
pub struct SigningSchemeConfig {
    pub v1: Option<bool>,
    pub v2: Option<bool>,
    pub v3: Option<bool>,
    pub v4: Option<bool>,
    pub min_sdk_version: Option<u32>,
}

/// Options for signing an Android `.apk` or `.aab` artifact.
#[derive(Debug, Clone)]
pub struct AndroidSignOptions {
    pub input: PathBuf,
    /// Destination path. When `None`, defaults to `<stem>-signed.<ext>` unless
    /// `in_place` is true.
    pub output: Option<PathBuf>,
    /// Replace `input` in place (staged via a temporary file in the same
    /// directory so a failure never corrupts the original artifact).
    pub in_place: bool,
    pub format: Option<AndroidArtifactFormat>,
    pub keystore: SecretInput,
    pub store_password: Redacted<String>,
    pub key_alias: Option<String>,
    pub key_password: Option<Redacted<String>>,
    /// Run `zipalign` before `apksigner` when signing APKs (default: `true`).
    pub align: bool,
    /// Optional `-P <KiB>` page alignment passed to `zipalign` (e.g. `16` for
    /// Android 15+ 16 KB shared-library alignment).
    pub page_size_kb: Option<u32>,
    /// APK signing scheme overrides (`apksigner`).
    pub schemes: SigningSchemeConfig,
    /// Optional signature algorithm for AAB `jarsigner -sigalg`. When omitted,
    /// `jarsigner` selects an algorithm matching the private key type (RSA, EC, DSA, EdDSA).
    pub sig_alg: Option<String>,
    /// Digest algorithm for AAB `jarsigner` (default: `SHA-256`).
    pub digest_alg: Option<String>,
    /// Optional RFC 3161 TSA URL for AAB `jarsigner -tsa`.
    pub tsa_url: Option<String>,
    /// Verify the signed artifact immediately after signing (default: `true`).
    pub verify: bool,
}

/// Signer certificate details parsed from `apksigner verify --print-certs`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApkSignerCert {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub md5: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_algorithm: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_size_bits: Option<u32>,
}

/// Verification report for an APK (`apksigner verify` + optional `zipalign -c`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApkSignatureVerification {
    pub verified: bool,
    pub schemes: Vec<String>,
    pub signers: Vec<ApkSignerCert>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aligned: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Verification report for an AAB (`jarsigner -verify`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AabSignatureVerification {
    pub verified: bool,
    pub signers: Vec<String>,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Unified verification result for APK or AAB artifacts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AndroidVerifyResult {
    pub path: PathBuf,
    pub format: AndroidArtifactFormat,
    pub verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apk: Option<ApkSignatureVerification>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aab: Option<AabSignatureVerification>,
}

/// Options for verifying a signed `.apk` or `.aab`.
#[derive(Debug, Clone)]
pub struct AndroidVerifyOptions {
    pub artifact: PathBuf,
    pub format: Option<AndroidArtifactFormat>,
    /// Also verify 4-byte (or `-P <page_size_kb>`) zip alignment on APKs.
    pub check_alignment: bool,
    pub page_size_kb: Option<u32>,
}

/// Result returned by [`sign_artifact`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AndroidSignResult {
    pub input: PathBuf,
    pub output: PathBuf,
    pub format: AndroidArtifactFormat,
    pub aligned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_alias: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification: Option<AndroidVerifyResult>,
}

/// Signs an Android `.apk` (via `zipalign` + `apksigner`) or `.aab` (via
/// `jarsigner`), keeping all passwords out of process command lines.
pub fn sign_artifact(
    options: &AndroidSignOptions,
    tools: &AndroidTools,
) -> Result<AndroidSignResult, AndroidSigningError> {
    if !options.input.is_file() {
        return Err(AndroidSigningError::ArtifactNotFound(options.input.clone()));
    }
    if options.store_password.is_empty() {
        return Err(AndroidSigningError::MissingCredential("store password"));
    }

    let format = match options.format {
        Some(fmt) => fmt,
        None => AndroidArtifactFormat::from_path(&options.input)?,
    };

    let output_path =
        resolve_output_path(&options.input, options.output.as_deref(), options.in_place);
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| AndroidSigningError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let _ks_temp;
    let ks_path = match &options.keystore {
        SecretInput::Path(path) => {
            if !path.is_file() {
                return Err(AndroidSigningError::KeystoreNotFound(path.clone()));
            }
            _ks_temp = None;
            path.clone()
        }
        other => {
            let temp = other.materialize(Some(".jks"))?;
            let path = temp.path().to_path_buf();
            _ks_temp = Some(temp);
            path
        }
    };

    let key_password = options
        .key_password
        .clone()
        .unwrap_or_else(|| options.store_password.clone());

    match format {
        AndroidArtifactFormat::Apk => {
            sign_apk(options, &ks_path, &key_password, &output_path, tools)
        }
        AndroidArtifactFormat::Aab => {
            sign_aab(options, &ks_path, &key_password, &output_path, tools)
        }
    }
}

/// Verifies a signed `.apk` (`apksigner verify` + optional `zipalign -c`) or
/// `.aab` (`jarsigner -verify`).
pub fn verify_artifact(
    options: &AndroidVerifyOptions,
    tools: &AndroidTools,
) -> Result<AndroidVerifyResult, AndroidSigningError> {
    if !options.artifact.is_file() {
        return Err(AndroidSigningError::ArtifactNotFound(
            options.artifact.clone(),
        ));
    }

    let format = match options.format {
        Some(fmt) => fmt,
        None => AndroidArtifactFormat::from_path(&options.artifact)?,
    };

    match format {
        AndroidArtifactFormat::Apk => {
            let apksigner = tools.resolve_apksigner()?;
            let args = vec![
                "verify".to_string(),
                "-v".to_string(),
                "--print-certs".to_string(),
                options.artifact.to_string_lossy().into_owned(),
            ];
            let output = run_tool("apksigner", &apksigner, &args, &[])?;
            let report = output.combined();

            let mut apk_report = parse_apksigner_verify(&report, output.success);

            if options.check_alignment {
                let zipalign = tools.resolve_zipalign()?;
                let mut align_args = vec!["-c".to_string()];
                if let Some(page_kb) = options.page_size_kb {
                    align_args.push("-P".to_string());
                    align_args.push(page_kb.to_string());
                }
                align_args.push("-v".to_string());
                align_args.push("4".to_string());
                align_args.push(options.artifact.to_string_lossy().into_owned());
                let align_out = run_tool("zipalign", &zipalign, &align_args, &[])?;
                apk_report.aligned = Some(align_out.success);
            }

            let verified = apk_report.verified && apk_report.aligned.unwrap_or(true);
            Ok(AndroidVerifyResult {
                path: options.artifact.clone(),
                format,
                verified,
                apk: Some(apk_report),
                aab: None,
            })
        }
        AndroidArtifactFormat::Aab => {
            let jarsigner = tools.resolve_jarsigner()?;
            let args = vec![
                "-J-Duser.language=en".to_string(),
                "-J-Duser.country=US".to_string(),
                "-verify".to_string(),
                "-verbose".to_string(),
                "-certs".to_string(),
                options.artifact.to_string_lossy().into_owned(),
            ];
            let output = run_tool("jarsigner", &jarsigner, &args, &[])?;
            let report = output.combined();
            let aab_report = parse_jarsigner_verify(&report, output.success);
            Ok(AndroidVerifyResult {
                path: options.artifact.clone(),
                format,
                verified: aab_report.verified,
                apk: None,
                aab: Some(aab_report),
            })
        }
    }
}

fn sign_apk(
    options: &AndroidSignOptions,
    ks_path: &Path,
    key_password: &Redacted<String>,
    output_path: &Path,
    tools: &AndroidTools,
) -> Result<AndroidSignResult, AndroidSigningError> {
    let apksigner = tools.resolve_apksigner()?;
    let staging_dir = output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    // Optional zipalign step into a temporary file before apksigner.
    let mut _aligned_temp = None;
    let source_for_sign = if options.align {
        let zipalign = tools.resolve_zipalign()?;
        let aligned = Builder::new()
            .prefix("fastforge-aligned-")
            .suffix(".apk")
            .tempfile_in(staging_dir)
            .map_err(|source| AndroidSigningError::Io {
                path: staging_dir.to_path_buf(),
                source,
            })?;
        let aligned_path = aligned.into_temp_path();
        let aligned_path_buf = aligned_path.to_path_buf();

        let mut align_args = vec!["-f".to_string()];
        if let Some(page_kb) = options.page_size_kb {
            align_args.push("-P".to_string());
            align_args.push(page_kb.to_string());
        }
        align_args.push("4".to_string());
        align_args.push(options.input.to_string_lossy().into_owned());
        align_args.push(aligned_path_buf.to_string_lossy().into_owned());

        let out = run_tool("zipalign", &zipalign, &align_args, &[])?;
        if !out.success {
            return Err(AndroidSigningError::ToolFailed {
                tool: "zipalign",
                code: out.exit_code,
                message: out.summary_line(),
            });
        }
        _aligned_temp = Some(aligned_path);
        aligned_path_buf
    } else {
        options.input.clone()
    };

    // Always stage signed output through a sibling temp file when modifying in place
    // so an apksigner failure cannot corrupt the input APK.
    let same_file = paths_refer_to_same_target(&options.input, output_path);
    let (staged_out, staged_guard) = if same_file {
        let temp = Builder::new()
            .prefix("fastforge-signed-")
            .suffix(".apk")
            .tempfile_in(staging_dir)
            .map_err(|source| AndroidSigningError::Io {
                path: staging_dir.to_path_buf(),
                source,
            })?;
        let temp_path = temp.into_temp_path();
        (temp_path.to_path_buf(), Some(temp_path))
    } else {
        (output_path.to_path_buf(), None)
    };

    let mut args = vec![
        "sign".to_string(),
        "--ks".to_string(),
        ks_path.to_string_lossy().into_owned(),
        "--ks-pass".to_string(),
        format!("env:{KS_PASS_ENV}"),
        "--key-pass".to_string(),
        format!("env:{KEY_PASS_ENV}"),
    ];
    if let Some(alias) = options
        .key_alias
        .as_deref()
        .filter(|a| !a.trim().is_empty())
    {
        args.push("--ks-key-alias".to_string());
        args.push(alias.to_string());
    }
    if let Some(v1) = options.schemes.v1 {
        args.push("--v1-signing-enabled".to_string());
        args.push(v1.to_string());
    }
    if let Some(v2) = options.schemes.v2 {
        args.push("--v2-signing-enabled".to_string());
        args.push(v2.to_string());
    }
    if let Some(v3) = options.schemes.v3 {
        args.push("--v3-signing-enabled".to_string());
        args.push(v3.to_string());
    }
    if let Some(v4) = options.schemes.v4 {
        args.push("--v4-signing-enabled".to_string());
        args.push(v4.to_string());
    }
    if let Some(min_sdk) = options.schemes.min_sdk_version {
        args.push("--min-sdk-version".to_string());
        args.push(min_sdk.to_string());
    }
    args.push("--out".to_string());
    args.push(staged_out.to_string_lossy().into_owned());
    args.push(source_for_sign.to_string_lossy().into_owned());

    let out = run_tool(
        "apksigner",
        &apksigner,
        &args,
        &[
            (KS_PASS_ENV, options.store_password.expose_str()),
            (KEY_PASS_ENV, key_password.expose_str()),
        ],
    )?;
    if !out.success {
        return Err(AndroidSigningError::ToolFailed {
            tool: "apksigner",
            code: out.exit_code,
            message: out.summary_line(),
        });
    }

    if let Some(guard) = staged_guard {
        replace_file_from_staged(&staged_out, output_path)?;
        // Also move accompanying `.idsig` file if v4 signing generated one.
        let staged_idsig = append_idsig_suffix(&staged_out);
        if staged_idsig.is_file() {
            let final_idsig = append_idsig_suffix(output_path);
            let _ = replace_file_from_staged(&staged_idsig, &final_idsig);
        }
        let _ = guard.keep();
    }

    let verification = if options.verify {
        let verified = verify_artifact(
            &AndroidVerifyOptions {
                artifact: output_path.to_path_buf(),
                format: Some(AndroidArtifactFormat::Apk),
                check_alignment: false,
                page_size_kb: options.page_size_kb,
            },
            tools,
        )?;
        if !verified.verified {
            let reason = verified
                .apk
                .as_ref()
                .and_then(|a| a.reason.clone())
                .unwrap_or_else(|| "apksigner verify returned failure".to_string());
            return Err(AndroidSigningError::VerificationFailed {
                path: output_path.to_path_buf(),
                reason,
            });
        }
        Some(verified)
    } else {
        None
    };

    Ok(AndroidSignResult {
        input: options.input.clone(),
        output: output_path.to_path_buf(),
        format: AndroidArtifactFormat::Apk,
        aligned: options.align,
        key_alias: options.key_alias.clone(),
        verification,
    })
}

fn sign_aab(
    options: &AndroidSignOptions,
    ks_path: &Path,
    key_password: &Redacted<String>,
    output_path: &Path,
    tools: &AndroidTools,
) -> Result<AndroidSignResult, AndroidSigningError> {
    let jarsigner = tools.resolve_jarsigner()?;

    // jarsigner requires an explicit alias; auto-discover if the keystore has
    // a single PrivateKeyEntry.
    let alias = match options
        .key_alias
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
    {
        Some(a) => a.to_string(),
        None => {
            let info = inspect_keystore(
                &KeystoreInspectOptions::new(
                    SecretInput::from_path(ks_path),
                    options.store_password.clone(),
                ),
                tools,
            )?;
            let priv_entries: Vec<&str> = info
                .entries
                .iter()
                .filter(|e| {
                    e.entry_type
                        .as_deref()
                        .is_none_or(|t| t.eq_ignore_ascii_case("PrivateKeyEntry"))
                })
                .map(|e| e.alias.as_str())
                .collect();
            if priv_entries.len() == 1 {
                priv_entries[0].to_string()
            } else {
                let available = if priv_entries.is_empty() {
                    "<none>".to_string()
                } else {
                    priv_entries.join(", ")
                };
                return Err(AndroidSigningError::AmbiguousAlias {
                    count: priv_entries.len(),
                    available,
                });
            }
        }
    };

    let staging_dir = output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temp = Builder::new()
        .prefix("fastforge-signed-")
        .suffix(".aab")
        .tempfile_in(staging_dir)
        .map_err(|source| AndroidSigningError::Io {
            path: staging_dir.to_path_buf(),
            source,
        })?;
    let temp_path = temp.into_temp_path();
    let staged_out = temp_path.to_path_buf();

    fs::copy(&options.input, &staged_out).map_err(|source| AndroidSigningError::Io {
        path: staged_out.clone(),
        source,
    })?;

    let digest_alg = options.digest_alg.as_deref().unwrap_or("SHA-256");

    let mut args = vec![
        "-J-Duser.language=en".to_string(),
        "-J-Duser.country=US".to_string(),
        "-keystore".to_string(),
        ks_path.to_string_lossy().into_owned(),
        "-storepass:env".to_string(),
        KS_PASS_ENV.to_string(),
        "-keypass:env".to_string(),
        KEY_PASS_ENV.to_string(),
        "-digestalg".to_string(),
        digest_alg.to_string(),
    ];
    if let Some(sig_alg) = options.sig_alg.as_deref().filter(|s| !s.trim().is_empty()) {
        args.push("-sigalg".to_string());
        args.push(sig_alg.to_string());
    }
    if let Some(tsa) = options.tsa_url.as_deref().filter(|u| !u.trim().is_empty()) {
        args.push("-tsa".to_string());
        args.push(tsa.to_string());
    }
    args.push(staged_out.to_string_lossy().into_owned());
    args.push(alias.clone());

    let out = run_tool(
        "jarsigner",
        &jarsigner,
        &args,
        &[
            (KS_PASS_ENV, options.store_password.expose_str()),
            (KEY_PASS_ENV, key_password.expose_str()),
        ],
    )?;
    if !out.success {
        return Err(AndroidSigningError::ToolFailed {
            tool: "jarsigner",
            code: out.exit_code,
            message: out.summary_line(),
        });
    }

    replace_file_from_staged(&staged_out, output_path)?;
    let _ = temp_path.keep();

    let verification = if options.verify {
        let verified = verify_artifact(
            &AndroidVerifyOptions {
                artifact: output_path.to_path_buf(),
                format: Some(AndroidArtifactFormat::Aab),
                check_alignment: false,
                page_size_kb: None,
            },
            tools,
        )?;
        if !verified.verified {
            let reason = verified
                .aab
                .as_ref()
                .and_then(|a| a.reason.clone())
                .unwrap_or_else(|| "jarsigner -verify returned failure".to_string());
            return Err(AndroidSigningError::VerificationFailed {
                path: output_path.to_path_buf(),
                reason,
            });
        }
        Some(verified)
    } else {
        None
    };

    Ok(AndroidSignResult {
        input: options.input.clone(),
        output: output_path.to_path_buf(),
        format: AndroidArtifactFormat::Aab,
        aligned: false,
        key_alias: Some(alias),
        verification,
    })
}

fn resolve_output_path(input: &Path, output: Option<&Path>, in_place: bool) -> PathBuf {
    if let Some(out) = output {
        return out.to_path_buf();
    }
    if in_place {
        return input.to_path_buf();
    }
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("artifact");
    let ext = input.extension().and_then(|e| e.to_str()).unwrap_or("apk");
    let file_name = format!("{stem}-signed.{ext}");
    match input.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(file_name),
        _ => PathBuf::from(file_name),
    }
}

fn paths_refer_to_same_target(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn replace_file_from_staged(staged: &Path, dest: &Path) -> Result<(), AndroidSigningError> {
    if cfg!(windows) && dest.exists() {
        fs::remove_file(dest).map_err(|source| AndroidSigningError::Io {
            path: dest.to_path_buf(),
            source,
        })?;
    }
    fs::rename(staged, dest).map_err(|source| AndroidSigningError::Io {
        path: dest.to_path_buf(),
        source,
    })
}

fn append_idsig_suffix(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".idsig");
    PathBuf::from(os)
}

/// Parses `apksigner verify -v --print-certs` output.
pub fn parse_apksigner_verify(report: &str, command_succeeded: bool) -> ApkSignatureVerification {
    if !command_succeeded {
        let reason = report
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string);
        return ApkSignatureVerification {
            verified: false,
            schemes: Vec::new(),
            signers: Vec::new(),
            aligned: None,
            reason,
        };
    }

    let schemes: Vec<String> = report
        .lines()
        .filter_map(|line| line.trim().strip_prefix("Verified using "))
        .filter_map(|line| {
            let (scheme, rest) = line.split_once(' ')?;
            let verified = rest.rsplit(':').next()?.trim();
            (verified == "true").then(|| scheme.to_string())
        })
        .collect();

    let mut grouped: Vec<(String, ApkSignerCert)> = Vec::new();
    for line in report.lines().map(str::trim) {
        if !line.contains("Signer") {
            continue;
        }
        let field = [
            ("certificate DN:", "dn"),
            ("certificate SHA-256 digest:", "sha256"),
            ("certificate SHA-1 digest:", "sha1"),
            ("certificate MD5 digest:", "md5"),
            ("key algorithm:", "alg"),
            ("key size (bits):", "bits"),
        ]
        .into_iter()
        .find_map(|(marker, kind)| {
            let start = line.find(marker)?;
            let label = line[..start]
                .trim()
                .trim_end_matches(':')
                .trim()
                .to_string();
            let value = line[start + marker.len()..].trim().to_string();
            Some((label, kind, value))
        });

        let Some((label, kind, value)) = field else {
            continue;
        };
        let cert = match grouped.iter_mut().find(|(l, _)| l == &label) {
            Some((_, cert)) => cert,
            None => {
                grouped.push((label, ApkSignerCert::default()));
                &mut grouped.last_mut().expect("just pushed").1
            }
        };
        match kind {
            "dn" => cert.subject = Some(value),
            "sha256" => cert.sha256 = Some(value),
            "sha1" => cert.sha1 = Some(value),
            "md5" => cert.md5 = Some(value),
            "alg" => cert.key_algorithm = Some(value),
            "bits" => cert.key_size_bits = value.parse::<u32>().ok(),
            _ => {}
        }
    }

    let mut seen_sha256: Vec<String> = Vec::new();
    let signers = grouped
        .into_iter()
        .filter(|(_, cert)| {
            let Some(sha) = cert.sha256.as_ref() else {
                return true;
            };
            if seen_sha256.iter().any(|existing| existing == sha) {
                false
            } else {
                seen_sha256.push(sha.clone());
                true
            }
        })
        .map(|(_, cert)| cert)
        .collect();

    ApkSignatureVerification {
        verified: true,
        schemes,
        signers,
        aligned: None,
        reason: None,
    }
}

/// Parses `jarsigner -verify -verbose -certs` output.
pub fn parse_jarsigner_verify(report: &str, command_succeeded: bool) -> AabSignatureVerification {
    let mut signers = Vec::new();
    let mut warnings = Vec::new();
    let mut saw_verified = false;
    let mut saw_unsigned = false;

    for raw in report.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.eq_ignore_ascii_case("jar verified.") {
            saw_verified = true;
        }
        if line.contains("jar is unsigned") {
            saw_unsigned = true;
        }
        if let Some(cert_dn) = line.strip_prefix("X.509,") {
            let dn = cert_dn.trim().to_string();
            if !dn.is_empty() && !signers.iter().any(|existing| existing == &dn) {
                signers.push(dn);
            }
        }
        if line.starts_with("Warning:") {
            warnings.push(line.to_string());
        }
    }

    let verified = command_succeeded && saw_verified && !saw_unsigned;
    let reason = if verified {
        None
    } else {
        report
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string)
    };

    AabSignatureVerification {
        verified,
        signers,
        warnings,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    #[test]
    fn signs_and_verifies_apk_with_zipalign_and_env_passwords() {
        let temp = tempfile::tempdir().unwrap();
        let input_apk = temp.path().join("app-release-unsigned.apk");
        let output_apk = temp.path().join("app-release-signed.apk");
        fs::write(&input_apk, b"fake-apk-bytes").unwrap();

        let args_log = temp.path().join("apksigner_args.txt");
        let align_log = temp.path().join("zipalign_args.txt");
        let verify_out = temp.path().join("verify_out.txt");
        fs::write(
            &verify_out,
            "Verifies\n\
             Verified using v2 scheme (APK Signature Scheme v2): true\n\
             Verified using v3 scheme (APK Signature Scheme v3): true\n\
             V2 Signer: certificate DN: CN=FastForge, O=FastForge, C=CN\n\
             V2 Signer: certificate SHA-256 digest: deadbeef\n\
             V2 Signer: key algorithm: RSA\n\
             V2 Signer: key size (bits): 2048\n",
        )
        .unwrap();

        let zipalign = create_fake_zipalign(temp.path(), &align_log);
        let apksigner = create_fake_apksigner(temp.path(), &args_log, &verify_out);

        let tools = AndroidTools {
            zipalign: Some(zipalign),
            apksigner: Some(apksigner),
            ..Default::default()
        };

        let opts = AndroidSignOptions {
            input: input_apk.clone(),
            output: Some(output_apk.clone()),
            in_place: false,
            format: None,
            keystore: SecretInput::from_base64(STANDARD.encode(b"fake-keystore")),
            store_password: Redacted::new("ks-super-secret".to_string()),
            key_alias: Some("upload".to_string()),
            key_password: Some(Redacted::new("key-super-secret".to_string())),
            align: true,
            page_size_kb: Some(16),
            schemes: SigningSchemeConfig {
                v2: Some(true),
                v3: Some(true),
                ..Default::default()
            },
            sig_alg: None,
            digest_alg: None,
            tsa_url: None,
            verify: true,
        };

        let result = sign_artifact(&opts, &tools).unwrap();
        assert_eq!(result.format, AndroidArtifactFormat::Apk);
        assert!(result.aligned);
        assert!(output_apk.is_file());

        let verification = result.verification.unwrap();
        assert!(verification.verified);
        let apk_v = verification.apk.unwrap();
        assert_eq!(apk_v.schemes, vec!["v2", "v3"]);
        assert_eq!(apk_v.signers.len(), 1);
        assert_eq!(apk_v.signers[0].sha256.as_deref(), Some("deadbeef"));

        // Confirm zipalign received `-P 16 4` and apksigner NEVER received plaintext passwords.
        let align_args = fs::read_to_string(&align_log).unwrap();
        assert!(align_args.contains("-P 16 4"));
        let sign_args = fs::read_to_string(&args_log).unwrap();
        assert!(sign_args.contains("--ks-pass env:FASTFORGE_ANDROID_KS_PASS"));
        assert!(sign_args.contains("--key-pass env:FASTFORGE_ANDROID_KEY_PASS"));
        assert!(!sign_args.contains("ks-super-secret"));
        assert!(!sign_args.contains("key-super-secret"));
    }

    #[test]
    fn signs_and_verifies_aab_in_place_with_jarsigner() {
        let temp = tempfile::tempdir().unwrap();
        let aab = temp.path().join("app-release.aab");
        let ks = temp.path().join("upload.jks");
        fs::write(&aab, b"fake-aab-bytes").unwrap();
        fs::write(&ks, b"fake-jks").unwrap();

        let args_log = temp.path().join("jarsigner_args.txt");
        let verify_out = temp.path().join("jarsigner_verify.txt");
        fs::write(
            &verify_out,
            "s = signature was verified\n\
             X.509, CN=FastForge, O=FastForge, C=CN\n\
             jar verified.\n",
        )
        .unwrap();

        let jarsigner = create_fake_jarsigner(temp.path(), &args_log, &verify_out);
        let tools = AndroidTools {
            jarsigner: Some(jarsigner),
            ..Default::default()
        };

        let opts = AndroidSignOptions {
            input: aab.clone(),
            output: None,
            in_place: true,
            format: None,
            keystore: SecretInput::from_path(&ks),
            store_password: Redacted::new("aab-secret-pass".to_string()),
            key_alias: Some("upload".to_string()),
            key_password: None,
            align: true,
            page_size_kb: None,
            schemes: SigningSchemeConfig::default(),
            sig_alg: None,
            digest_alg: Some("SHA-256".to_string()),
            tsa_url: None,
            verify: true,
        };

        let result = sign_artifact(&opts, &tools).unwrap();
        assert_eq!(result.format, AndroidArtifactFormat::Aab);
        assert_eq!(result.output, aab);
        assert!(!result.aligned);

        let verification = result.verification.unwrap();
        assert!(verification.verified);
        let aab_v = verification.aab.unwrap();
        assert_eq!(aab_v.signers, vec!["CN=FastForge, O=FastForge, C=CN"]);

        let sign_args = fs::read_to_string(&args_log).unwrap();
        assert!(sign_args.contains("-storepass:env FASTFORGE_ANDROID_KS_PASS"));
        assert!(!sign_args.contains("aab-secret-pass"));
        // Omitting sig_alg must not hardcode -sigalg so EC/DSA/EdDSA keys work.
        assert!(!sign_args.contains("-sigalg"));

        // Explicit sig_alg is forwarded when configured.
        let mut explicit_opts = opts;
        explicit_opts.sig_alg = Some("SHA256withECDSA".to_string());
        sign_artifact(&explicit_opts, &tools).unwrap();
        let explicit_args = fs::read_to_string(&args_log).unwrap();
        assert!(explicit_args.contains("-sigalg SHA256withECDSA"));
    }

    fn create_fake_zipalign(dir: &Path, args_log: &Path) -> PathBuf {
        #[cfg(windows)]
        {
            let script = dir.join("zipalign.bat");
            // Copy penultimate arg to last arg (works for `-f -P 16 4 in out` and `-f 4 in out`).
            fs::write(
                &script,
                format!(
                    "@echo off\r\n\
                     echo %* > \"{}\"\r\n\
                     if \"%1\"==\"-c\" exit /b 0\r\n\
                     setlocal enabledelayedexpansion\r\n\
                     set \"prev=\"\r\n\
                     set \"last=\"\r\n\
                     for %%A in (%*) do (\r\n\
                       set \"prev=!last!\"\r\n\
                       set \"last=%%~A\"\r\n\
                     )\r\n\
                     copy /Y \"!prev!\" \"!last!\" >nul\r\n",
                    args_log.display()
                ),
            )
            .unwrap();
            script
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = dir.join("zipalign");
            fs::write(
                &script,
                format!(
                    "#!/bin/sh\n\
                     echo \"$@\" > \"{}\"\n\
                     if [ \"$1\" = \"-c\" ]; then exit 0; fi\n\
                     prev=\"\"; last=\"\"\n\
                     for a in \"$@\"; do prev=\"$last\"; last=\"$a\"; done\n\
                     cp \"$prev\" \"$last\"\n",
                    args_log.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            script
        }
    }

    fn create_fake_apksigner(dir: &Path, args_log: &Path, verify_out: &Path) -> PathBuf {
        #[cfg(windows)]
        {
            let script = dir.join("apksigner.bat");
            fs::write(
                &script,
                format!(
                    "@echo off\r\n\
                     if \"%1\"==\"verify\" (\r\n\
                       type \"{}\"\r\n\
                       exit /b 0\r\n\
                     )\r\n\
                     echo %* > \"{}\"\r\n\
                     if \"%{KS_PASS_ENV}%\"==\"\" exit /b 2\r\n\
                     if \"%{KEY_PASS_ENV}%\"==\"\" exit /b 3\r\n\
                     setlocal enabledelayedexpansion\r\n\
                     set \"out=\"\r\n\
                     set \"prev=\"\r\n\
                     set \"last=\"\r\n\
                     for %%A in (%*) do (\r\n\
                       if \"!prev!\"==\"--out\" set \"out=%%~A\"\r\n\
                       set \"prev=%%~A\"\r\n\
                       set \"last=%%~A\"\r\n\
                     )\r\n\
                     copy /Y \"!last!\" \"!out!\" >nul\r\n",
                    verify_out.display(),
                    args_log.display()
                ),
            )
            .unwrap();
            script
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = dir.join("apksigner");
            fs::write(
                &script,
                format!(
                    "#!/bin/sh\n\
                     if [ \"$1\" = \"verify\" ]; then cat \"{}\"; exit 0; fi\n\
                     echo \"$@\" > \"{}\"\n\
                     test -n \"${KS_PASS_ENV}\" || exit 2\n\
                     test -n \"${KEY_PASS_ENV}\" || exit 3\n\
                     out=\"\"; prev=\"\"; last=\"\"\n\
                     for a in \"$@\"; do\n\
                       if [ \"$prev\" = \"--out\" ]; then out=\"$a\"; fi\n\
                       prev=\"$a\"; last=\"$a\"\n\
                     done\n\
                     cp \"$last\" \"$out\"\n",
                    verify_out.display(),
                    args_log.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            script
        }
    }

    fn create_fake_jarsigner(dir: &Path, args_log: &Path, verify_out: &Path) -> PathBuf {
        #[cfg(windows)]
        {
            let script = dir.join("jarsigner.bat");
            fs::write(
                &script,
                format!(
                    "@echo off\r\n\
                     echo %* | findstr /C:\"-verify\" >nul && (type \"{}\" & exit /b 0)\r\n\
                     echo %* > \"{}\"\r\n\
                     if \"%{KS_PASS_ENV}%\"==\"\" exit /b 2\r\n\
                     if \"%{KEY_PASS_ENV}%\"==\"\" exit /b 3\r\n\
                     exit /b 0\r\n",
                    verify_out.display(),
                    args_log.display()
                ),
            )
            .unwrap();
            script
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = dir.join("jarsigner");
            fs::write(
                &script,
                format!(
                    "#!/bin/sh\n\
                     case \"$*\" in *-verify*) cat \"{}\"; exit 0 ;; esac\n\
                     echo \"$@\" > \"{}\"\n\
                     test -n \"${KS_PASS_ENV}\" || exit 2\n\
                     test -n \"${KEY_PASS_ENV}\" || exit 3\n\
                     exit 0\n",
                    verify_out.display(),
                    args_log.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            script
        }
    }
}
