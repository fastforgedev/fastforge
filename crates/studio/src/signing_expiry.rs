//! Local signing asset discovery and expiration scanning for Studio.
//!
//! Scans Apple provisioning profiles (`.mobileprovision` / `.provisionprofile`),
//! macOS Keychain code-signing certificates, and Android Keystores configured via
//! `android/key.properties` or `ANDROID_KEYSTORE_PATH`.
//!
//! Security invariant: raw private keys, keystore bytes, and passwords are NEVER
//! returned in any field of [`SigningAssetExpiry`].

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::{DateTime, NaiveDateTime, Utc};
use fastforge_engine::analyzer::provisioning;

use crate::dto::{ExpiryStatus, SigningAssetExpiry, SigningAssetKind, SigningExpirySummary};

pub const EXPIRY_WARNING_THRESHOLD_DAYS: i64 = 30;
const ENV_PROVISIONING_PROFILES_DIR: &str = "FASTFORGE_PROVISIONING_PROFILES_DIR";

pub fn classify_expiry(
    expires_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    threshold_days: i64,
) -> (Option<i64>, ExpiryStatus) {
    let Some(exp) = expires_at else {
        return (None, ExpiryStatus::Unknown);
    };
    let secs = (exp - now).num_seconds();
    if secs < 0 {
        // Negative days remaining (at least -1 for already-expired assets).
        let days = (secs / 86_400).min(-1);
        (Some(days), ExpiryStatus::Expired)
    } else {
        let days = secs / 86_400;
        let status = if days < threshold_days {
            ExpiryStatus::ExpiringSoon
        } else {
            ExpiryStatus::Valid
        };
        (Some(days), status)
    }
}

pub fn summarize_assets(assets: &[SigningAssetExpiry]) -> SigningExpirySummary {
    let mut valid = 0usize;
    let mut expiring_soon = 0usize;
    let mut expired = 0usize;
    for asset in assets {
        match asset.status {
            ExpiryStatus::Valid => valid += 1,
            ExpiryStatus::ExpiringSoon => expiring_soon += 1,
            ExpiryStatus::Expired => expired += 1,
            ExpiryStatus::Unknown => {}
        }
    }
    SigningExpirySummary {
        total: assets.len(),
        valid,
        expiring_soon,
        expired,
        warning_threshold_days: EXPIRY_WARNING_THRESHOLD_DAYS,
    }
}

/// Scans local signing assets relevant to `project_root` and returns them sorted
/// by urgency (`Expired` -> `ExpiringSoon` -> `Valid` -> `Unknown`, soonest first).
pub fn scan_signing_assets(project_root: &Path) -> (Vec<SigningAssetExpiry>, SigningExpirySummary) {
    scan_signing_assets_at(project_root, Utc::now())
}

pub fn scan_signing_assets_at(
    project_root: &Path,
    now: DateTime<Utc>,
) -> (Vec<SigningAssetExpiry>, SigningExpirySummary) {
    let mut assets = Vec::new();
    assets.extend(scan_apple_provisioning_profiles(project_root, now));
    assets.extend(scan_macos_keychain_certificates(now));
    assets.extend(scan_android_keystores(project_root, now));

    assets.sort_by(|a, b| {
        status_rank(a.status)
            .cmp(&status_rank(b.status))
            .then_with(|| {
                a.days_remaining
                    .unwrap_or(i64::MAX)
                    .cmp(&b.days_remaining.unwrap_or(i64::MAX))
            })
            .then_with(|| a.name.cmp(&b.name))
    });

    let summary = summarize_assets(&assets);
    (assets, summary)
}

fn status_rank(status: ExpiryStatus) -> u8 {
    match status {
        ExpiryStatus::Expired => 0,
        ExpiryStatus::ExpiringSoon => 1,
        ExpiryStatus::Valid => 2,
        ExpiryStatus::Unknown => 3,
    }
}

fn provisioning_profile_dirs(project_root: &Path) -> Vec<(String, PathBuf)> {
    let mut dirs_to_scan = Vec::new();
    if let Ok(override_dir) = std::env::var(ENV_PROVISIONING_PROFILES_DIR) {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            dirs_to_scan.push((
                format!("env:{ENV_PROVISIONING_PROFILES_DIR}"),
                PathBuf::from(trimmed),
            ));
        }
    }
    if let Some(home) = dirs::home_dir() {
        // Xcode 16+
        dirs_to_scan.push((
            "~/Library/Developer/Xcode/UserData/Provisioning Profiles".to_string(),
            home.join("Library")
                .join("Developer")
                .join("Xcode")
                .join("UserData")
                .join("Provisioning Profiles"),
        ));
        // Xcode <= 15
        dirs_to_scan.push((
            "~/Library/MobileDevice/Provisioning Profiles".to_string(),
            home.join("Library")
                .join("MobileDevice")
                .join("Provisioning Profiles"),
        ));
    }
    for rel in [".fastforge/signing", "ios", "macos"] {
        dirs_to_scan.push((rel.to_string(), project_root.join(rel)));
    }
    dirs_to_scan
}

pub fn scan_apple_provisioning_profiles(
    project_root: &Path,
    now: DateTime<Utc>,
) -> Vec<SigningAssetExpiry> {
    let mut results = Vec::new();
    let mut seen_uuids = HashSet::new();

    for (source_label, dir) in provisioning_profile_dirs(project_root) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("mobileprovision")
                            || ext.eq_ignore_ascii_case("provisionprofile")
                    })
            })
            .collect();
        paths.sort();

        for path in paths {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if let Some(asset) = parse_provisioning_profile_asset(&bytes, &path, &source_label, now)
            {
                let dedup_key = asset
                    .identifier
                    .clone()
                    .unwrap_or_else(|| path.to_string_lossy().into_owned());
                if seen_uuids.insert(dedup_key) {
                    results.push(asset);
                }
            }
        }
    }

    results
}

pub fn parse_provisioning_profile_asset(
    bytes: &[u8],
    path: &Path,
    source_label: &str,
    now: DateTime<Utc>,
) -> Option<SigningAssetExpiry> {
    let parsed = provisioning::parse(bytes)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("profile");
    let name = parsed
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(file_name)
        .to_string();
    let uuid = parsed
        .get("uuid")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let team_name = parsed
        .get("teamName")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let team_id = parsed
        .get("teamIdentifier")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let dist_type = parsed
        .get("distributionType")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    let expires_at_dt = parsed
        .get("expirationDate")
        .and_then(|v| v.as_str())
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|dt| dt.with_timezone(&Utc));

    let (days_remaining, status) =
        classify_expiry(expires_at_dt, now, EXPIRY_WARNING_THRESHOLD_DAYS);

    let mut details = Vec::new();
    if let Some(dt) = dist_type {
        details.push(format!("Type: {dt}"));
    }
    if let Some(tid) = &team_id {
        details.push(format!("Team ID: {tid}"));
    }
    if let Some(app_id) = parsed.get("appIdName").and_then(|v| v.as_str()) {
        details.push(format!("App ID: {app_id}"));
    }

    Some(SigningAssetExpiry {
        id: format!("apple-profile-{}", uuid.as_deref().unwrap_or(file_name)),
        kind: SigningAssetKind::AppleProvisioningProfile,
        platform: "apple".to_string(),
        name,
        identifier: uuid,
        issuer: team_name.or(team_id),
        source: format!("{source_label}/{file_name}"),
        expires_at: expires_at_dt.map(|d| d.to_rfc3339()),
        days_remaining,
        status,
        warning_threshold_days: EXPIRY_WARNING_THRESHOLD_DAYS,
        details,
    })
}

fn scan_macos_keychain_certificates(now: DateTime<Utc>) -> Vec<SigningAssetExpiry> {
    #[cfg(target_os = "macos")]
    {
        // Omit `-v` ("valid identities only") so expired (`CSSMERR_TP_CERT_EXPIRED`)
        // code-signing identities are still discovered and classified as `Expired`.
        let Ok(id_out) = Command::new("security")
            .args(["find-identity", "-p", "codesigning"])
            .output()
        else {
            return Vec::new();
        };
        if !id_out.status.success() {
            return Vec::new();
        }
        let candidate_sha1s: HashSet<String> = String::from_utf8_lossy(&id_out.stdout)
            .lines()
            .filter(|line| !line.contains("CSSMERR_TP_CERT_REVOKED"))
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let first = parts.next()?;
                if !first.ends_with(')') {
                    return None;
                }
                let sha1 = parts.next()?;
                if sha1.len() == 40 && sha1.chars().all(|c| c.is_ascii_hexdigit()) {
                    Some(sha1.to_ascii_uppercase())
                } else {
                    None
                }
            })
            .collect();
        if candidate_sha1s.is_empty() {
            return Vec::new();
        }

        let Ok(certs_out) = Command::new("security")
            .args(["find-certificate", "-a", "-p"])
            .output()
        else {
            return Vec::new();
        };
        if !certs_out.status.success() {
            return Vec::new();
        }

        let pem_bundle = String::from_utf8_lossy(&certs_out.stdout);
        let mut results = Vec::new();
        let mut seen = HashSet::new();
        for pem_block in split_pem_certificates(&pem_bundle) {
            let Ok(mut child) = Command::new("openssl")
                .args([
                    "x509",
                    "-noout",
                    "-subject",
                    "-issuer",
                    "-enddate",
                    "-fingerprint",
                    "-sha1",
                ])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
            else {
                continue;
            };
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(pem_block.as_bytes());
            }
            let Ok(out) = child.wait_with_output() else {
                continue;
            };
            if !out.status.success() {
                continue;
            }
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(asset) = parse_openssl_x509_metadata(&text, now)
                && let Some(fp) = &asset.identifier
                && candidate_sha1s.contains(fp)
                && seen.insert(fp.clone())
            {
                results.push(asset);
            }
        }
        results
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = now;
        Vec::new()
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn split_pem_certificates(bundle: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current = String::new();
    let mut inside = false;
    for line in bundle.lines() {
        if line.contains("BEGIN CERTIFICATE") {
            inside = true;
            current.clear();
        }
        if inside {
            current.push_str(line);
            current.push('\n');
        }
        if inside && line.contains("END CERTIFICATE") {
            inside = false;
            blocks.push(current.clone());
        }
    }
    blocks
}

/// Parses `openssl x509 -noout -subject -issuer -enddate -fingerprint -sha1`
/// output into a redacted [`SigningAssetExpiry`].
pub fn parse_openssl_x509_metadata(stdout: &str, now: DateTime<Utc>) -> Option<SigningAssetExpiry> {
    let mut subject_cn: Option<String> = None;
    let mut issuer_cn: Option<String> = None;
    let mut enddate_raw: Option<String> = None;
    let mut sha1_fp: Option<String> = None;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("subject=") {
            subject_cn = extract_x509_cn(rest).or_else(|| Some(rest.trim().to_string()));
        } else if let Some(rest) = trimmed.strip_prefix("issuer=") {
            issuer_cn = extract_x509_cn(rest).or_else(|| Some(rest.trim().to_string()));
        } else if let Some(rest) = trimmed.strip_prefix("notAfter=") {
            enddate_raw = Some(rest.trim().to_string());
        } else if let Some((_, fp)) = trimmed.split_once("Fingerprint=") {
            let clean = fp.trim().replace(':', "").to_ascii_uppercase();
            if !clean.is_empty() {
                sha1_fp = Some(clean);
            }
        }
    }

    let name = subject_cn?;
    let expires_at = enddate_raw.as_deref().and_then(parse_openssl_date);
    let (days_remaining, status) = classify_expiry(expires_at, now, EXPIRY_WARNING_THRESHOLD_DAYS);

    let mut details = Vec::new();
    if let Some(fp) = &sha1_fp {
        details.push(format!("SHA-1: {fp}"));
    }

    Some(SigningAssetExpiry {
        id: format!("apple-cert-{}", sha1_fp.as_deref().unwrap_or(name.as_str())),
        kind: SigningAssetKind::AppleCertificate,
        platform: "apple".to_string(),
        name,
        identifier: sha1_fp,
        issuer: issuer_cn,
        source: "macos:keychain".to_string(),
        expires_at: expires_at.map(|d| d.to_rfc3339()),
        days_remaining,
        status,
        warning_threshold_days: EXPIRY_WARNING_THRESHOLD_DAYS,
        details,
    })
}

fn extract_x509_cn(dn: &str) -> Option<String> {
    let trimmed = dn.trim();
    if trimmed.starts_with('/') {
        // LibreSSL / OpenSSL legacy slash-delimited DN:
        //   /UID=TEAM123/CN=Apple Distribution: Acme, Inc. (TEAM123)/OU=TEAM123
        for segment in split_escaped(trimmed.trim_start_matches('/'), '/') {
            let seg = segment.trim();
            if let Some(val) = seg
                .strip_prefix("CN=")
                .or_else(|| seg.strip_prefix("CN = "))
            {
                let cn = val.trim().trim_matches('"');
                if !cn.is_empty() {
                    return Some(cn.to_string());
                }
            }
        }
        return None;
    }

    // RFC 2253 / OpenSSL 3 comma-delimited DN:
    //   UID = TEAM123, CN = "Apple Distribution: Acme, Inc. (TEAM123)", OU = TEAM123
    //   UID = TEAM123, CN = Apple Distribution: Acme\, Inc. (TEAM123), OU = TEAM123
    for segment in split_comma_rdns(trimmed) {
        let seg = segment.trim();
        if let Some(val) = seg
            .strip_prefix("CN = ")
            .or_else(|| seg.strip_prefix("CN="))
        {
            let cn = val.trim().trim_matches('"');
            if !cn.is_empty() {
                return Some(cn.to_string());
            }
        }
    }
    None
}

fn split_escaped(input: &str, delim: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == delim {
            parts.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    parts.push(current);
    parts
}

fn split_comma_rdns(input: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == ',' && !in_quotes {
            parts.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    parts.push(current);
    parts
}

fn parse_openssl_date(raw: &str) -> Option<DateTime<Utc>> {
    // OpenSSL formats dates like "May 12 23:59:59 2026 GMT" or "May  2 23:59:59 2026 GMT".
    let normalized = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let without_tz = normalized
        .strip_suffix(" GMT")
        .or_else(|| normalized.strip_suffix(" UTC"))
        .unwrap_or(&normalized);
    NaiveDateTime::parse_from_str(without_tz, "%b %e %H:%M:%S %Y")
        .or_else(|_| NaiveDateTime::parse_from_str(without_tz, "%b %d %H:%M:%S %Y"))
        .ok()
        .map(|ndt| ndt.and_utc())
}

fn parse_java_properties(content: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some((k, v)) = line.split_once('=').or_else(|| line.split_once(':')) else {
            continue;
        };
        let key = k.trim().to_string();
        let val = unescape_java_property(v.trim());
        map.insert(key, val);
    }
    map
}

fn unescape_java_property(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn scan_android_keystores(project_root: &Path, now: DateTime<Utc>) -> Vec<SigningAssetExpiry> {
    let mut candidates: Vec<(String, PathBuf, Option<String>, Option<String>)> = Vec::new();

    let key_props_path = project_root.join("android").join("key.properties");
    if key_props_path.is_file()
        && let Ok(raw) = std::fs::read_to_string(&key_props_path)
    {
        let props = parse_java_properties(&raw);
        if let Some(store_file) = props.get("storeFile").filter(|s| !s.trim().is_empty()) {
            let p = PathBuf::from(store_file);
            let resolved = if p.is_absolute() {
                p
            } else {
                // Gradle resolves relative storeFile from android/app or android/.
                let app_rel = project_root.join("android").join("app").join(&p);
                let android_rel = project_root.join("android").join(&p);
                if app_rel.is_file() {
                    app_rel
                } else if android_rel.is_file() {
                    android_rel
                } else {
                    project_root.join(&p)
                }
            };
            candidates.push((
                "android/key.properties".to_string(),
                resolved,
                props.get("keyAlias").cloned().filter(|s| !s.is_empty()),
                props
                    .get("storePassword")
                    .cloned()
                    .filter(|s| !s.is_empty())
                    .or_else(|| std::env::var("ANDROID_KEYSTORE_PASSWORD").ok()),
            ));
        }
    }

    if let Ok(env_ks) = std::env::var("ANDROID_KEYSTORE_PATH") {
        let trimmed = env_ks.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            let already = candidates.iter().any(|(_, existing, _, _)| existing == &p);
            if !already {
                candidates.push((
                    "env:ANDROID_KEYSTORE_PATH".to_string(),
                    p,
                    std::env::var("ANDROID_KEY_ALIAS")
                        .ok()
                        .filter(|s| !s.trim().is_empty()),
                    std::env::var("ANDROID_KEYSTORE_PASSWORD")
                        .ok()
                        .filter(|s| !s.trim().is_empty()),
                ));
            }
        }
    }

    let mut results = Vec::new();
    for (source, keystore_path, alias, store_password) in candidates {
        let file_name = keystore_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("keystore")
            .to_string();

        if !keystore_path.is_file() {
            results.push(SigningAssetExpiry {
                id: format!("android-keystore-{file_name}"),
                kind: SigningAssetKind::AndroidKeystore,
                platform: "android".to_string(),
                name: alias.clone().unwrap_or_else(|| file_name.clone()),
                identifier: alias,
                issuer: None,
                source,
                expires_at: None,
                days_remaining: None,
                status: ExpiryStatus::Unknown,
                warning_threshold_days: EXPIRY_WARNING_THRESHOLD_DAYS,
                details: vec![
                    "Keystore file referenced in configuration was not found on disk".to_string(),
                ],
            });
            continue;
        }

        let Some(password) = store_password else {
            results.push(SigningAssetExpiry {
                id: format!("android-keystore-{file_name}"),
                kind: SigningAssetKind::AndroidKeystore,
                platform: "android".to_string(),
                name: alias.clone().unwrap_or_else(|| file_name.clone()),
                identifier: alias,
                issuer: None,
                source,
                expires_at: None,
                days_remaining: None,
                status: ExpiryStatus::Unknown,
                warning_threshold_days: EXPIRY_WARNING_THRESHOLD_DAYS,
                details: vec![
                    "Set storePassword in android/key.properties or ANDROID_KEYSTORE_PASSWORD to inspect certificate expiry"
                        .to_string(),
                ],
            });
            continue;
        };

        let mut cmd = Command::new("keytool");
        cmd.args([
            "-J-Duser.timezone=UTC",
            "-J-Duser.language=en",
            "-list",
            "-v",
            "-keystore",
        ])
        .arg(&keystore_path)
        .args(["-storepass:env", "FASTFORGE_STUDIO_KS_PASS"]);
        if let Some(a) = &alias {
            cmd.args(["-alias", a]);
        }
        cmd.env("FASTFORGE_STUDIO_KS_PASS", &password);

        match cmd.output() {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout);
                let parsed = parse_keytool_entries(&text, &source, now);
                if parsed.is_empty() {
                    results.push(SigningAssetExpiry {
                        id: format!("android-keystore-{file_name}"),
                        kind: SigningAssetKind::AndroidKeystore,
                        platform: "android".to_string(),
                        name: alias.clone().unwrap_or_else(|| file_name.clone()),
                        identifier: alias,
                        issuer: None,
                        source,
                        expires_at: None,
                        days_remaining: None,
                        status: ExpiryStatus::Unknown,
                        warning_threshold_days: EXPIRY_WARNING_THRESHOLD_DAYS,
                        details: vec![
                            "No certificate validity dates found in keytool output".to_string(),
                        ],
                    });
                } else {
                    results.extend(parsed);
                }
            }
            _ => {
                results.push(SigningAssetExpiry {
                    id: format!("android-keystore-{file_name}"),
                    kind: SigningAssetKind::AndroidKeystore,
                    platform: "android".to_string(),
                    name: alias.clone().unwrap_or_else(|| file_name.clone()),
                    identifier: alias,
                    issuer: None,
                    source,
                    expires_at: None,
                    days_remaining: None,
                    status: ExpiryStatus::Unknown,
                    warning_threshold_days: EXPIRY_WARNING_THRESHOLD_DAYS,
                    details: vec![
                        "Unable to inspect keystore via `keytool` (verify JDK is installed and store password is valid)"
                            .to_string(),
                    ],
                });
            }
        }
    }

    results
}

/// Parses `keytool -list -v` stdout into redacted [`SigningAssetExpiry`] items.
pub fn parse_keytool_entries(
    stdout: &str,
    source: &str,
    now: DateTime<Utc>,
) -> Vec<SigningAssetExpiry> {
    let mut entries = Vec::new();
    let mut current_alias: Option<String> = None;
    let mut current_owner: Option<String> = None;
    let mut current_issuer: Option<String> = None;
    let mut current_until: Option<DateTime<Utc>> = None;
    let mut current_sha256: Option<String> = None;

    let flush = |entries: &mut Vec<SigningAssetExpiry>,
                 alias: &mut Option<String>,
                 owner: &mut Option<String>,
                 issuer: &mut Option<String>,
                 until: &mut Option<DateTime<Utc>>,
                 sha256: &mut Option<String>| {
        let Some(alias_name) = alias.take() else {
            return;
        };
        let exp = until.take();
        let (days_remaining, status) = classify_expiry(exp, now, EXPIRY_WARNING_THRESHOLD_DAYS);
        let mut details = Vec::new();
        if let Some(o) = owner.take() {
            details.push(format!("Owner: {o}"));
        }
        if let Some(fp) = sha256.take() {
            details.push(format!("SHA-256: {fp}"));
        }
        entries.push(SigningAssetExpiry {
            id: format!("android-keystore-{alias_name}"),
            kind: SigningAssetKind::AndroidKeystore,
            platform: "android".to_string(),
            name: format!("Android Keystore ({alias_name})"),
            identifier: Some(alias_name),
            issuer: issuer.take(),
            source: source.to_string(),
            expires_at: exp.map(|d| d.to_rfc3339()),
            days_remaining,
            status,
            warning_threshold_days: EXPIRY_WARNING_THRESHOLD_DAYS,
            details,
        });
    };

    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Alias name:") {
            flush(
                &mut entries,
                &mut current_alias,
                &mut current_owner,
                &mut current_issuer,
                &mut current_until,
                &mut current_sha256,
            );
            current_alias = Some(rest.trim().to_string());
        } else if current_alias.is_some() {
            if let Some(rest) = trimmed.strip_prefix("Owner:") {
                if current_owner.is_none() {
                    current_owner = Some(rest.trim().to_string());
                }
            } else if let Some(rest) = trimmed.strip_prefix("Issuer:") {
                if current_issuer.is_none() {
                    current_issuer = Some(rest.trim().to_string());
                }
            } else if let Some(rest) = trimmed.strip_prefix("Valid from:") {
                if current_until.is_none()
                    && let Some((_, until_str)) = rest.split_once("until:")
                {
                    current_until = parse_keytool_date(until_str.trim());
                }
            } else if let Some(rest) = trimmed.strip_prefix("SHA256:")
                && current_sha256.is_none()
            {
                current_sha256 = Some(rest.trim().to_string());
            }
        }
    }

    flush(
        &mut entries,
        &mut current_alias,
        &mut current_owner,
        &mut current_issuer,
        &mut current_until,
        &mut current_sha256,
    );

    entries
}

fn parse_keytool_date(raw: &str) -> Option<DateTime<Utc>> {
    // Typical keytool dates:
    //   "Thu May 14 10:20:30 UTC 2026"
    //   "Mon Jan 05 08:00:00 GMT 2027"
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    if tokens.len() >= 6 {
        // Strip timezone token (index 4) when format is "Dow Mon DD HH:MM:SS TZ YYYY".
        let normalized = format!(
            "{} {} {} {} {}",
            tokens[0], tokens[1], tokens[2], tokens[3], tokens[5]
        );
        if let Ok(ndt) = NaiveDateTime::parse_from_str(&normalized, "%a %b %e %H:%M:%S %Y") {
            return Some(ndt.and_utc());
        }
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Some(dt.with_timezone(&Utc));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use tempfile::tempdir;

    fn sample_profile_plist(name: &str, uuid: &str, expires_iso: &str) -> Vec<u8> {
        format!(
            r#"CMS-PREFIX<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Name</key><string>{name}</string>
  <key>UUID</key><string>{uuid}</string>
  <key>TeamName</key><string>Acme Corp</string>
  <key>TeamIdentifier</key><array><string>TEAM123456</string></array>
  <key>AppIDName</key><string>Acme App</string>
  <key>ExpirationDate</key><date>{expires_iso}</date>
  <key>Platform</key><array><string>iOS</string></array>
</dict>
</plist>CMS-SUFFIX"#
        )
        .into_bytes()
    }

    #[test]
    fn scans_provisioning_profiles_and_flags_expiring_within_30_days() {
        let dir = tempdir().unwrap();
        let signing_dir = dir.path().join(".fastforge").join("signing");
        std::fs::create_dir_all(&signing_dir).unwrap();

        let now = Utc.with_ymd_and_hms(2026, 6, 1, 0, 0, 0).unwrap();

        std::fs::write(
            signing_dir.join("expired.mobileprovision"),
            sample_profile_plist("Old AdHoc", "uuid-expired", "2026-05-20T00:00:00Z"),
        )
        .unwrap();
        std::fs::write(
            signing_dir.join("soon.mobileprovision"),
            sample_profile_plist("Release Store", "uuid-soon", "2026-06-15T00:00:00Z"),
        )
        .unwrap();
        std::fs::write(
            signing_dir.join("healthy.mobileprovision"),
            sample_profile_plist("Long Valid", "uuid-valid", "2027-01-01T00:00:00Z"),
        )
        .unwrap();

        let (assets, summary) = scan_signing_assets_at(dir.path(), now);
        assert!(assets.len() >= 3);

        let expired = assets
            .iter()
            .find(|a| a.identifier.as_deref() == Some("uuid-expired"))
            .unwrap();
        assert_eq!(expired.status, ExpiryStatus::Expired);
        assert_eq!(expired.days_remaining, Some(-12));

        let soon = assets
            .iter()
            .find(|a| a.identifier.as_deref() == Some("uuid-soon"))
            .unwrap();
        assert_eq!(soon.status, ExpiryStatus::ExpiringSoon);
        assert_eq!(soon.days_remaining, Some(14));

        let valid = assets
            .iter()
            .find(|a| a.identifier.as_deref() == Some("uuid-valid"))
            .unwrap();
        assert_eq!(valid.status, ExpiryStatus::Valid);
        assert!(valid.days_remaining.unwrap() > 30);

        assert!(summary.expired >= 1);
        assert!(summary.expiring_soon >= 1);
        assert!(summary.valid >= 1);
        assert_eq!(summary.warning_threshold_days, 30);
    }

    #[test]
    fn parses_openssl_x509_certificate_metadata() {
        let now = Utc.with_ymd_and_hms(2026, 5, 1, 0, 0, 0).unwrap();
        let output = "\
subject=UID = TEAM123, CN = \"Apple Distribution: Acme, Inc. (TEAM123)\", OU = TEAM123, O = Acme Corp, C = US
issuer=CN = Apple Worldwide Developer Relations Certification Authority, OU = G3, O = Apple Inc., C = US
notAfter=May 20 23:59:59 2026 GMT
SHA1 Fingerprint=AA:BB:CC:DD:EE:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE
";
        let asset = parse_openssl_x509_metadata(output, now).unwrap();
        assert_eq!(asset.kind, SigningAssetKind::AppleCertificate);
        assert_eq!(asset.name, "Apple Distribution: Acme, Inc. (TEAM123)");
        assert_eq!(asset.status, ExpiryStatus::ExpiringSoon);
        assert_eq!(asset.days_remaining, Some(19));
        assert_eq!(
            asset.identifier.as_deref(),
            Some("AABBCCDDEE00112233445566778899AABBCCDDEE")
        );

        // LibreSSL slash-delimited DN with comma in CN and expired date
        let libressl_output = "\
subject= /UID=TEAM123/CN=Developer ID Application: Acme, Inc. (TEAM123)/OU=TEAM123/O=Acme, Inc./C=US
issuer= /C=US/O=Apple Inc./OU=Apple Certification Authority/CN=Developer ID Certification Authority
notAfter=Apr 15 12:00:00 2026 GMT
SHA1 Fingerprint=11:22:33:44:55:66:77:88:99:00:11:22:33:44:55:66:77:88:99:00
";
        let expired_asset = parse_openssl_x509_metadata(libressl_output, now).unwrap();
        assert_eq!(
            expired_asset.name,
            "Developer ID Application: Acme, Inc. (TEAM123)"
        );
        assert_eq!(
            expired_asset.issuer.as_deref(),
            Some("Developer ID Certification Authority")
        );
        assert_eq!(expired_asset.status, ExpiryStatus::Expired);
        assert_eq!(expired_asset.days_remaining, Some(-15));
    }

    #[test]
    fn parses_keytool_validity_without_leaking_secrets() {
        let now = Utc.with_ymd_and_hms(2026, 5, 1, 0, 0, 0).unwrap();
        let keytool_out = "\
Alias name: upload
Creation date: May 1, 2020
Entry type: PrivateKeyEntry
Owner: CN=Acme Release, O=Acme
Issuer: CN=Acme Release, O=Acme
Valid from: Fri May 01 00:00:00 UTC 2020 until: Mon May 11 00:00:00 UTC 2026
Certificate fingerprints:
         SHA256: 11:22:33:44
";
        let items = parse_keytool_entries(keytool_out, "android/key.properties", now);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, SigningAssetKind::AndroidKeystore);
        assert_eq!(items[0].identifier.as_deref(), Some("upload"));
        assert_eq!(items[0].status, ExpiryStatus::ExpiringSoon);
        assert_eq!(items[0].days_remaining, Some(10));
        assert_eq!(items[0].source, "android/key.properties");
    }
}
