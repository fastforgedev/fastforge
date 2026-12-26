use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::signing::android::AndroidSigningError;
use crate::signing::android::properties::{
    KeyProperties, normalize_gradle_path, secure_remove_file, strip_windows_verbatim_prefix,
    write_secret_file,
};
use crate::signing::android::tools::{AndroidTools, run_tool};
use crate::signing::{Redacted, SecretInput};

const KEYTOOL_STORE_PASS_ENV: &str = "FASTFORGE_ANDROID_KEYTOOL_PASS";

/// Options for configuring an Android keystore and writing `key.properties`.
#[derive(Debug, Clone)]
pub struct KeystoreSetupOptions {
    /// Keystore source (local path or Base64 payload).
    pub keystore: SecretInput,
    /// Destination path when decoding a Base64/inline keystore or copying an
    /// existing keystore into the project. When `None` and `keystore` is a
    /// [`SecretInput::Path`], `key.properties` points directly to that path;
    /// when `keystore` is Base64/inline, defaults to `<props_dir>/upload-keystore.jks`.
    pub keystore_output: Option<PathBuf>,
    /// Output path for `key.properties`. Defaults to `<project_dir>/android/key.properties`
    /// when `<project_dir>/android` exists, otherwise `<project_dir>/key.properties`.
    pub properties_path: Option<PathBuf>,
    /// Project root used to derive default paths when explicit paths are omitted.
    pub project_dir: PathBuf,
    pub store_password: Redacted<String>,
    pub key_alias: String,
    pub key_password: Option<Redacted<String>>,
    /// Overwrite existing keystore / `key.properties` files when true.
    pub force: bool,
    /// Run `keytool` verification immediately after configuring the keystore.
    pub verify: bool,
    /// Optional minimum remaining validity days checked when `verify` is true.
    pub min_validity_days: Option<i64>,
    /// Write `storeFile` in `key.properties` relative to this directory when set.
    pub relative_to: Option<PathBuf>,
}

/// Result returned by [`setup_keystore`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeystoreSetupResult {
    pub keystore_path: PathBuf,
    pub keystore_written: bool,
    pub properties_path: PathBuf,
    pub store_file_value: String,
    pub key_alias: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inspection: Option<KeystoreInfo>,
}

/// Options for inspecting / validating an Android keystore via `keytool`.
#[derive(Debug, Clone)]
pub struct KeystoreInspectOptions {
    pub keystore: SecretInput,
    pub store_password: Redacted<String>,
    pub alias: Option<String>,
    /// Fail if the matched certificate (or any private key entry when `alias`
    /// is omitted) is expired or expires within fewer than this many days.
    pub min_validity_days: Option<i64>,
    /// Wall-clock timestamp used to compute expiration status.
    pub now: SystemTime,
}

impl KeystoreInspectOptions {
    pub fn new(keystore: SecretInput, store_password: Redacted<String>) -> Self {
        Self {
            keystore,
            store_password,
            alias: None,
            min_validity_days: None,
            now: SystemTime::now(),
        }
    }
}

/// Certificate fingerprints extracted from `keytool -list -v`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeystoreFingerprints {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub md5: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// One entry inside an Android keystore (`.jks`, `.keystore`, `.p12`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeystoreEntry {
    pub alias: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creation_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_until_unix: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expired: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_in_days: Option<i64>,
    pub fingerprints: KeystoreFingerprints,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature_algorithm: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_key_algorithm: Option<String>,
}

/// Structured output from inspecting an Android keystore.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeystoreInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keystore_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keystore_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keystore_provider: Option<String>,
    pub entries: Vec<KeystoreEntry>,
}

/// Result of securely removing CI keystore / `key.properties` files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeystoreCleanResult {
    pub removed: Vec<PathBuf>,
    pub not_found: Vec<PathBuf>,
}

/// Resolves the default `key.properties` path for a project directory.
pub fn default_properties_path(project_dir: &Path) -> PathBuf {
    let android_dir = project_dir.join("android");
    if android_dir.is_dir() {
        android_dir.join("key.properties")
    } else {
        project_dir.join("key.properties")
    }
}

/// Decodes/installs an Android keystore (when Base64 or copied) and writes a
/// Gradle-compatible `key.properties` file with restrictive permissions.
pub fn setup_keystore(
    options: &KeystoreSetupOptions,
    tools: &AndroidTools,
) -> Result<KeystoreSetupResult, AndroidSigningError> {
    if options.key_alias.trim().is_empty() {
        return Err(AndroidSigningError::MissingCredential("key alias"));
    }
    if options.store_password.is_empty() {
        return Err(AndroidSigningError::MissingCredential("store password"));
    }

    let properties_path = options
        .properties_path
        .clone()
        .unwrap_or_else(|| default_properties_path(&options.project_dir));
    if properties_path.exists() && !options.force {
        return Err(AndroidSigningError::FileExists(properties_path));
    }
    let props_dir = properties_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(&options.project_dir);

    let (keystore_path, keystore_written) = match (&options.keystore, &options.keystore_output) {
        (SecretInput::Path(existing), None) => {
            if !existing.is_file() {
                return Err(AndroidSigningError::KeystoreNotFound(existing.clone()));
            }
            let resolved = existing
                .canonicalize()
                .map(strip_windows_verbatim_prefix)
                .unwrap_or_else(|_| existing.clone());
            (resolved, false)
        }
        (secret, maybe_out) => {
            let dest = maybe_out
                .clone()
                .unwrap_or_else(|| props_dir.join("upload-keystore.jks"));
            let bytes = secret.load_bytes()?;
            write_secret_file(&dest, bytes.expose_bytes(), options.force)?;
            let resolved = dest
                .canonicalize()
                .map(strip_windows_verbatim_prefix)
                .unwrap_or(dest);
            (resolved, true)
        }
    };

    let store_file_path = if let Some(base) = &options.relative_to {
        let base_canon = base
            .canonicalize()
            .map(strip_windows_verbatim_prefix)
            .unwrap_or_else(|_| base.clone());
        keystore_path
            .strip_prefix(&base_canon)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| keystore_path.clone())
    } else {
        keystore_path.clone()
    };

    let key_password = options
        .key_password
        .clone()
        .unwrap_or_else(|| options.store_password.clone());

    let props = KeyProperties {
        store_file: store_file_path.clone(),
        store_password: options.store_password.clone(),
        key_alias: options.key_alias.clone(),
        key_password,
    };

    props.write_to(&properties_path, options.force)?;

    let inspection = if options.verify {
        let mut inspect_opts = KeystoreInspectOptions::new(
            SecretInput::from_path(&keystore_path),
            options.store_password.clone(),
        );
        inspect_opts.alias = Some(options.key_alias.clone());
        inspect_opts.min_validity_days = options.min_validity_days;
        Some(inspect_keystore(&inspect_opts, tools)?)
    } else {
        None
    };

    Ok(KeystoreSetupResult {
        keystore_path,
        keystore_written,
        properties_path,
        store_file_value: normalize_gradle_path(&store_file_path),
        key_alias: options.key_alias.clone(),
        inspection,
    })
}

/// Inspects an Android keystore via `keytool -list -v`, returning structured
/// metadata, SHA-1/SHA-256 fingerprints, and optional validity enforcement.
pub fn inspect_keystore(
    options: &KeystoreInspectOptions,
    tools: &AndroidTools,
) -> Result<KeystoreInfo, AndroidSigningError> {
    if options.store_password.is_empty() {
        return Err(AndroidSigningError::MissingCredential("store password"));
    }

    let keytool = tools.resolve_keytool()?;

    let _temp_guard;
    let (ks_path, report_path) = match &options.keystore {
        SecretInput::Path(path) => {
            if !path.is_file() {
                return Err(AndroidSigningError::KeystoreNotFound(path.clone()));
            }
            _temp_guard = None;
            (path.clone(), Some(path.clone()))
        }
        other => {
            let temp = other.materialize(Some(".jks"))?;
            let path = temp.path().to_path_buf();
            _temp_guard = Some(temp);
            (path, None)
        }
    };

    let args = vec![
        "-J-Duser.language=en".to_string(),
        "-J-Duser.country=US".to_string(),
        "-J-Duser.timezone=UTC".to_string(),
        "-list".to_string(),
        "-v".to_string(),
        "-keystore".to_string(),
        ks_path.to_string_lossy().into_owned(),
        "-storepass:env".to_string(),
        KEYTOOL_STORE_PASS_ENV.to_string(),
    ];

    let output = run_tool(
        "keytool",
        &keytool,
        &args,
        &[(KEYTOOL_STORE_PASS_ENV, options.store_password.expose_str())],
    )?;

    if !output.success {
        return Err(AndroidSigningError::ToolFailed {
            tool: "keytool",
            code: output.exit_code,
            message: output.summary_line(),
        });
    }

    let mut info = parse_keytool_output(&output.stdout, options.now);
    info.keystore_path = report_path;

    if let Some(target_alias) = options.alias.as_deref() {
        let matched: Vec<KeystoreEntry> = info
            .entries
            .iter()
            .filter(|entry| entry.alias.eq_ignore_ascii_case(target_alias))
            .cloned()
            .collect();
        if matched.is_empty() {
            let available = if info.entries.is_empty() {
                "<none>".to_string()
            } else {
                info.entries
                    .iter()
                    .map(|e| e.alias.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            return Err(AndroidSigningError::AliasNotFound {
                alias: target_alias.to_string(),
                available,
            });
        }
        info.entries = matched;
    }

    if let Some(min_days) = options.min_validity_days {
        for entry in &info.entries {
            if entry.expired == Some(true) {
                return Err(AndroidSigningError::CertificateExpired {
                    alias: entry.alias.clone(),
                    valid_until: entry.valid_until.clone().unwrap_or_default(),
                });
            }
            if let Some(days) = entry.expires_in_days
                && days < min_days
            {
                return Err(AndroidSigningError::CertificateExpiringSoon {
                    alias: entry.alias.clone(),
                    days_remaining: days,
                    min_days,
                    valid_until: entry.valid_until.clone().unwrap_or_default(),
                });
            }
        }
    }

    Ok(info)
}

/// Securely overwrites with zeroes and removes generated `key.properties`
/// and/or keystore files (for CI cleanup steps).
pub fn clean_keystore_files(paths: &[PathBuf]) -> Result<KeystoreCleanResult, AndroidSigningError> {
    let mut removed = Vec::new();
    let mut not_found = Vec::new();
    for path in paths {
        if secure_remove_file(path)? {
            removed.push(path.clone());
        } else {
            not_found.push(path.clone());
        }
    }
    Ok(KeystoreCleanResult { removed, not_found })
}

/// Parses `keytool -list -v` stdout (under English locale) into [`KeystoreInfo`].
pub fn parse_keytool_output(stdout: &str, now: SystemTime) -> KeystoreInfo {
    let mut keystore_type = None;
    let mut keystore_provider = None;
    let mut entries: Vec<KeystoreEntry> = Vec::new();
    let mut current: Option<KeystoreEntry> = None;
    let mut in_extra_cert = false;

    let now_unix = now
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(val) = line.strip_prefix("Keystore type:") {
            keystore_type = non_empty_trimmed(val);
            continue;
        }
        if let Some(val) = line.strip_prefix("Keystore provider:") {
            keystore_provider = non_empty_trimmed(val);
            continue;
        }

        if let Some(val) = line.strip_prefix("Alias name:") {
            if let Some(prev) = current.take() {
                entries.push(prev);
            }
            in_extra_cert = false;
            current = Some(KeystoreEntry {
                alias: val.trim().to_string(),
                entry_type: None,
                creation_date: None,
                owner: None,
                issuer: None,
                serial_number: None,
                valid_from: None,
                valid_until: None,
                valid_until_unix: None,
                expired: None,
                expires_in_days: None,
                fingerprints: KeystoreFingerprints::default(),
                signature_algorithm: None,
                public_key_algorithm: None,
            });
            continue;
        }

        let Some(entry) = current.as_mut() else {
            continue;
        };

        // In multi-certificate chains (`Certificate[1]:`, `Certificate[2]:`),
        // only record fields from the leaf certificate (`Certificate[1]`).
        if let Some(rest) = line.strip_prefix("Certificate[")
            && let Some((idx, _)) = rest.split_once(']')
        {
            in_extra_cert = idx.trim() != "1";
            continue;
        }
        if in_extra_cert {
            continue;
        }

        if let Some(val) = line.strip_prefix("Creation date:") {
            entry.creation_date = non_empty_trimmed(val);
        } else if let Some(val) = line.strip_prefix("Entry type:") {
            entry.entry_type = non_empty_trimmed(val);
        } else if let Some(val) = line.strip_prefix("Owner:") {
            if entry.owner.is_none() {
                entry.owner = non_empty_trimmed(val);
            }
        } else if let Some(val) = line.strip_prefix("Issuer:") {
            if entry.issuer.is_none() {
                entry.issuer = non_empty_trimmed(val);
            }
        } else if let Some(val) = line.strip_prefix("Serial number:") {
            if entry.serial_number.is_none() {
                entry.serial_number = non_empty_trimmed(val);
            }
        } else if let Some(val) = line.strip_prefix("Valid from:") {
            if entry.valid_from.is_none() {
                if let Some((from, until)) = val.split_once(" until:") {
                    entry.valid_from = non_empty_trimmed(from);
                    entry.valid_until = non_empty_trimmed(until);
                } else {
                    entry.valid_from = non_empty_trimmed(val);
                }
                if let Some(until_str) = entry.valid_until.as_deref()
                    && let Some(until_unix) = parse_java_date_unix(until_str)
                {
                    entry.valid_until_unix = Some(until_unix);
                    entry.expired = Some(until_unix <= now_unix);
                    entry.expires_in_days = Some((until_unix - now_unix).div_euclid(86_400));
                }
            }
        } else if let Some(val) = line.strip_prefix("MD5:") {
            if entry.fingerprints.md5.is_none() {
                entry.fingerprints.md5 = non_empty_trimmed(val);
            }
        } else if let Some(val) = line.strip_prefix("SHA1:") {
            if entry.fingerprints.sha1.is_none() {
                entry.fingerprints.sha1 = non_empty_trimmed(val);
            }
        } else if let Some(val) = line.strip_prefix("SHA256:") {
            if entry.fingerprints.sha256.is_none() {
                entry.fingerprints.sha256 = non_empty_trimmed(val);
            }
        } else if let Some(val) = line.strip_prefix("Signature algorithm name:") {
            if entry.signature_algorithm.is_none() {
                entry.signature_algorithm = non_empty_trimmed(val);
            }
        } else if let Some(val) = line.strip_prefix("Subject Public Key Algorithm:")
            && entry.public_key_algorithm.is_none()
        {
            entry.public_key_algorithm = non_empty_trimmed(val);
        }
    }

    if let Some(last) = current {
        entries.push(last);
    }

    KeystoreInfo {
        keystore_path: None,
        keystore_type,
        keystore_provider,
        entries,
    }
}

fn non_empty_trimmed(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Parses Java `Date.toString()` output (e.g. `Thu Jan 09 10:00:00 UTC 2049`)
/// into Unix epoch seconds.
fn parse_java_date_unix(raw: &str) -> Option<i64> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() < 6 {
        return None;
    }
    let month: u32 = match parts[1] {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let day: u32 = parts[2].parse().ok()?;
    let time_parts: Vec<&str> = parts[3].split(':').collect();
    if time_parts.len() != 3 {
        return None;
    }
    let hour: i64 = time_parts[0].parse().ok()?;
    let minute: i64 = time_parts[1].parse().ok()?;
    let second: i64 = time_parts[2].parse().ok()?;
    let year: i64 = parts.last()?.parse().ok()?;

    let tz_offset_secs = parse_tz_offset(parts[4]);
    let days = days_from_civil(year, month, day)?;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second - tz_offset_secs)
}

fn parse_tz_offset(tz: &str) -> i64 {
    if let Some(rest) = tz
        .strip_prefix("GMT")
        .or_else(|| tz.strip_prefix("UTC"))
        .filter(|r| !r.is_empty())
    {
        let sign = if rest.starts_with('-') { -1 } else { 1 };
        let digits = rest.trim_start_matches(['+', '-']);
        if let Some((h, m)) = digits.split_once(':')
            && let (Ok(hh), Ok(mm)) = (h.parse::<i64>(), m.parse::<i64>())
        {
            return sign * (hh * 3_600 + mm * 60);
        }
    }
    match tz {
        "UTC" | "GMT" | "Z" => 0,
        "PST" => -8 * 3_600,
        "PDT" => -7 * 3_600,
        "MST" => -7 * 3_600,
        "MDT" => -6 * 3_600,
        "EST" => -5 * 3_600,
        "EDT" => -4 * 3_600,
        "CET" => 3_600,
        "CEST" => 2 * 3_600,
        "JST" => 9 * 3_600,
        _ => 0,
    }
}

/// Howard Hinnant's civil-to-days algorithm (days since 1970-01-01).
fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe as i64 - 719_468)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use std::fs;
    use std::time::Duration;

    const SAMPLE_KEYTOOL_OUTPUT: &str = "\
Keystore type: PKCS12
Keystore provider: SUN

Your keystore contains 1 entry

Alias name: upload
Creation date: Jan 15, 2024
Entry type: PrivateKeyEntry
Certificate chain length: 2
Certificate[1]:
Owner: CN=FastForge Release, OU=Mobile, O=FastForge, C=CN
Issuer: CN=FastForge CA, O=FastForge, C=CN
Serial number: 4a1b2c3d
Valid from: Mon Jan 15 10:00:00 UTC 2024 until: Fri Jan 15 10:00:00 UTC 2049
Certificate fingerprints:
         SHA1: AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD
         SHA256: 01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF
Signature algorithm name: SHA256withRSA
Subject Public Key Algorithm: 2048-bit RSA key
Version: 3
Certificate[2]:
Owner: CN=FastForge CA, O=FastForge, C=CN
Issuer: CN=FastForge CA, O=FastForge, C=CN
Serial number: 1
Valid from: Mon Jan 01 00:00:00 UTC 2020 until: Mon Jan 01 00:00:00 UTC 2060
Certificate fingerprints:
         SHA1: FF:FF:FF:FF:FF:FF:FF:FF:FF:FF:FF:FF:FF:FF:FF:FF:FF:FF:FF:FF
";

    #[test]
    fn parses_keytool_output_keeping_leaf_certificate_and_expiry() {
        // 2026-01-15T10:00:00Z
        let now = UNIX_EPOCH + Duration::from_secs(1_768_471_200);
        let info = parse_keytool_output(SAMPLE_KEYTOOL_OUTPUT, now);

        assert_eq!(info.keystore_type.as_deref(), Some("PKCS12"));
        assert_eq!(info.keystore_provider.as_deref(), Some("SUN"));
        assert_eq!(info.entries.len(), 1);

        let entry = &info.entries[0];
        assert_eq!(entry.alias, "upload");
        assert_eq!(entry.entry_type.as_deref(), Some("PrivateKeyEntry"));
        assert_eq!(
            entry.owner.as_deref(),
            Some("CN=FastForge Release, OU=Mobile, O=FastForge, C=CN")
        );
        assert_eq!(
            entry.fingerprints.sha1.as_deref(),
            Some("AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD")
        );
        assert!(entry.fingerprints.sha256.is_some());
        assert_eq!(entry.signature_algorithm.as_deref(), Some("SHA256withRSA"));
        assert_eq!(
            entry.public_key_algorithm.as_deref(),
            Some("2048-bit RSA key")
        );
        assert_eq!(entry.expired, Some(false));
        assert!(entry.expires_in_days.unwrap() > 8000);
    }

    #[test]
    fn setup_decodes_base64_keystore_writes_key_properties_and_cleans_up() {
        let temp = tempfile::tempdir().unwrap();
        let android_dir = temp.path().join("android");
        fs::create_dir_all(&android_dir).unwrap();

        let fake_jks = b"\xfe\xed\xfe\xedfake-jks-payload";
        let options = KeystoreSetupOptions {
            keystore: SecretInput::from_base64(STANDARD.encode(fake_jks)),
            keystore_output: None,
            properties_path: None,
            project_dir: temp.path().to_path_buf(),
            store_password: Redacted::new("store=pass#1".to_string()),
            key_alias: "release".to_string(),
            key_password: None,
            force: false,
            verify: false,
            min_validity_days: None,
            relative_to: None,
        };

        let result = setup_keystore(&options, &AndroidTools::default()).unwrap();
        assert!(result.keystore_written);
        assert_eq!(result.properties_path, android_dir.join("key.properties"));
        assert!(!result.store_file_value.starts_with("//?/"));
        assert!(!result.keystore_path.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(fs::read(&result.keystore_path).unwrap(), fake_jks);

        let loaded = KeyProperties::load(&result.properties_path).unwrap();
        assert!(
            loaded.store_file.is_file(),
            "storeFile from key.properties must resolve to an existing file: {}",
            loaded.store_file.display()
        );
        assert_eq!(loaded.key_alias, "release");
        assert_eq!(loaded.store_password.expose_str(), "store=pass#1");
        assert_eq!(loaded.key_password.expose_str(), "store=pass#1");

        // Refusing to overwrite existing key.properties must not leave a stray keystore.
        let stray_ks = android_dir.join("stray.jks");
        let mut collide_opts = options.clone();
        collide_opts.keystore_output = Some(stray_ks.clone());
        assert!(matches!(
            setup_keystore(&collide_opts, &AndroidTools::default()),
            Err(AndroidSigningError::FileExists(_))
        ));
        assert!(
            !stray_ks.exists(),
            "refused setup must not leave a newly decoded keystore behind"
        );

        let clean = clean_keystore_files(&[
            result.properties_path.clone(),
            result.keystore_path.clone(),
            temp.path().join("nonexistent.jks"),
        ])
        .unwrap();
        assert_eq!(clean.removed.len(), 2);
        assert_eq!(clean.not_found.len(), 1);
        assert!(!result.properties_path.exists());
        assert!(!result.keystore_path.exists());
    }

    #[test]
    fn inspect_keystore_uses_env_password_and_enforces_expiry_gate() {
        let temp = tempfile::tempdir().unwrap();
        let ks_path = temp.path().join("upload.jks");
        fs::write(&ks_path, b"fake-jks").unwrap();
        let out_file = temp.path().join("keytool_out.txt");
        let args_log = temp.path().join("keytool_args.txt");
        fs::write(&out_file, SAMPLE_KEYTOOL_OUTPUT).unwrap();

        let fake_keytool = create_fake_tool(
            temp.path(),
            "keytool",
            &out_file,
            &args_log,
            KEYTOOL_STORE_PASS_ENV,
        );

        let tools = AndroidTools {
            keytool: Some(fake_keytool),
            ..Default::default()
        };

        // 2049-01-10T10:00:00Z -> only 5 days left before 2049-01-15T10:00:00Z
        let near_expiry = UNIX_EPOCH + Duration::from_secs(2_493_885_600);
        let mut opts = KeystoreInspectOptions::new(
            SecretInput::from_path(&ks_path),
            Redacted::new("top-secret-ks-pass".to_string()),
        );
        opts.alias = Some("upload".to_string());
        opts.now = near_expiry;

        let info = inspect_keystore(&opts, &tools).unwrap();
        assert_eq!(info.entries.len(), 1);
        assert_eq!(info.entries[0].expires_in_days, Some(5));

        // Verify password was NEVER passed on the command line.
        let recorded_args = fs::read_to_string(&args_log).unwrap();
        assert!(!recorded_args.contains("top-secret-ks-pass"));
        assert!(recorded_args.contains("-storepass:env"));

        // Requiring >= 30 days validity must fail.
        opts.min_validity_days = Some(30);
        let err = inspect_keystore(&opts, &tools).unwrap_err();
        assert!(matches!(
            err,
            AndroidSigningError::CertificateExpiringSoon {
                days_remaining: 5,
                min_days: 30,
                ..
            }
        ));

        // Missing alias fails with available alias list.
        opts.min_validity_days = None;
        opts.alias = Some("missing".to_string());
        let err = inspect_keystore(&opts, &tools).unwrap_err();
        assert!(
            matches!(err, AndroidSigningError::AliasNotFound { ref available, .. } if available == "upload")
        );
    }

    fn create_fake_tool(
        dir: &Path,
        name: &str,
        output_file: &Path,
        args_log: &Path,
        expected_env: &str,
    ) -> PathBuf {
        #[cfg(windows)]
        {
            let script = dir.join(format!("{name}.bat"));
            fs::write(
                &script,
                format!(
                    "@echo off\r\necho %* > \"{}\"\r\nif \"%{expected_env}%\"==\"\" exit /b 2\r\ntype \"{}\"\r\n",
                    args_log.display(),
                    output_file.display()
                ),
            )
            .unwrap();
            script
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = dir.join(name);
            fs::write(
                &script,
                format!(
                    "#!/bin/sh\necho \"$@\" > \"{}\"\ntest -n \"${expected_env}\" || exit 2\ncat \"{}\"\n",
                    args_log.display(),
                    output_file.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            script
        }
    }
}
