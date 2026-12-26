use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::signing::Redacted;
use crate::signing::android::AndroidSigningError;

/// Parsed contents of an Android `key.properties` file.
///
/// Passwords are stored inside [`Redacted`] wrappers so they are never exposed
/// in `Debug` output or logs.
#[derive(Debug, Clone)]
pub struct KeyProperties {
    pub store_file: PathBuf,
    pub store_password: Redacted<String>,
    pub key_alias: String,
    pub key_password: Redacted<String>,
}

impl KeyProperties {
    /// Renders `key.properties` in standard Java `.properties` format.
    ///
    /// Uses forward slashes in `storeFile` so Gradle's `file(...)` works
    /// consistently across Windows, macOS, and Linux without backslash escaping
    /// surprises.
    pub fn render(&self) -> String {
        let store_file_str = normalize_gradle_path(&self.store_file);
        format!(
            "storePassword={}\nkeyPassword={}\nkeyAlias={}\nstoreFile={}\n",
            escape_property_value(self.store_password.expose_str()),
            escape_property_value(self.key_password.expose_str()),
            escape_property_value(&self.key_alias),
            escape_property_value(&store_file_str),
        )
    }

    /// Writes `key.properties` to `path` with restrictive `0600` permissions
    /// on Unix.
    pub fn write_to(&self, path: &Path, force: bool) -> Result<(), AndroidSigningError> {
        write_secret_file(path, self.render().as_bytes(), force)
    }

    /// Reads and parses an existing `key.properties` file from `path`.
    ///
    /// Relative `storeFile` entries are resolved relative to the `key.properties`
    /// parent directory (falling back to `app/` sibling if needed).
    pub fn load(path: &Path) -> Result<Self, AndroidSigningError> {
        let content = fs::read_to_string(path).map_err(|source| AndroidSigningError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut parsed = Self::parse(&content, path)?;
        if parsed.store_file.is_relative()
            && let Some(parent) = path.parent()
        {
            let direct = parent.join(&parsed.store_file);
            let in_app = parent.join("app").join(&parsed.store_file);
            if direct.is_file() || !in_app.is_file() {
                parsed.store_file = direct;
            } else {
                parsed.store_file = in_app;
            }
        }
        Ok(parsed)
    }

    /// Parses Java `.properties` text into [`KeyProperties`].
    pub fn parse(content: &str, source_path: &Path) -> Result<Self, AndroidSigningError> {
        let entries = parse_properties_map(content);

        let store_file = entries
            .get("storeFile")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AndroidSigningError::InvalidKeyProperties {
                path: source_path.to_path_buf(),
                message: "missing `storeFile` entry".to_string(),
            })?;
        let store_password = entries
            .get("storePassword")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AndroidSigningError::InvalidKeyProperties {
                path: source_path.to_path_buf(),
                message: "missing `storePassword` entry".to_string(),
            })?;
        let key_alias = entries
            .get("keyAlias")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AndroidSigningError::InvalidKeyProperties {
                path: source_path.to_path_buf(),
                message: "missing `keyAlias` entry".to_string(),
            })?;
        let key_password = entries
            .get("keyPassword")
            .filter(|v| !v.is_empty())
            .unwrap_or(store_password);

        Ok(Self {
            store_file: PathBuf::from(store_file),
            store_password: Redacted::new(store_password.clone()),
            key_alias: key_alias.clone(),
            key_password: Redacted::new(key_password.clone()),
        })
    }
}

/// Escapes a value according to `java.util.Properties.store` rules so special
/// characters (`\`, `=`, `:`, `#`, `!`, leading spaces, control chars) round-trip
/// cleanly in Gradle.
pub fn escape_property_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut leading_whitespace = true;

    for ch in value.chars() {
        match ch {
            '\\' => {
                leading_whitespace = false;
                out.push_str("\\\\");
            }
            '\t' => {
                leading_whitespace = false;
                out.push_str("\\t");
            }
            '\n' => {
                leading_whitespace = false;
                out.push_str("\\n");
            }
            '\r' => {
                leading_whitespace = false;
                out.push_str("\\r");
            }
            '\u{000C}' => {
                leading_whitespace = false;
                out.push_str("\\f");
            }
            '=' | ':' | '#' | '!' => {
                leading_whitespace = false;
                out.push('\\');
                out.push(ch);
            }
            ' ' if leading_whitespace => {
                out.push_str("\\ ");
            }
            other => {
                leading_whitespace = false;
                out.push(other);
            }
        }
    }

    out
}

/// Unescapes a `java.util.Properties` value string.
pub fn unescape_property_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('f') => out.push('\u{000C}'),
            Some('u') => {
                let mut hex = String::with_capacity(4);
                for _ in 0..4 {
                    if let Some(h) = chars.next() {
                        hex.push(h);
                    }
                }
                if let Ok(code) = u32::from_str_radix(&hex, 16)
                    && let Some(decoded) = char::from_u32(code)
                {
                    out.push(decoded);
                } else {
                    out.push_str("\\u");
                    out.push_str(&hex);
                }
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }

    out
}

fn parse_properties_map(content: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let logical_lines = join_continued_lines(content);

    for line in logical_lines {
        let trimmed = line.trim_start_matches([' ', '\t', '\u{000C}']);
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
            continue;
        }

        let Some((raw_key, raw_val)) = split_property_entry(trimmed) else {
            continue;
        };
        let key = unescape_property_value(raw_key.trim_end_matches([' ', '\t', '\u{000C}']));
        let val = unescape_property_value(raw_val);
        if !key.is_empty() {
            map.insert(key, val);
        }
    }

    map
}

fn join_continued_lines(content: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut continuing = false;

    for raw_line in content.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let chunk = if continuing {
            line.trim_start_matches([' ', '\t', '\u{000C}'])
        } else {
            line
        };

        let trailing_backslashes = chunk.chars().rev().take_while(|&c| c == '\\').count();
        if trailing_backslashes % 2 == 1 {
            current.push_str(&chunk[..chunk.len() - 1]);
            continuing = true;
        } else {
            current.push_str(chunk);
            lines.push(std::mem::take(&mut current));
            continuing = false;
        }
    }

    if !current.is_empty() {
        lines.push(current);
    }

    lines
}

fn split_property_entry(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if b == b'\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if b == b'=' || b == b':' || b == b' ' || b == b'\t' {
            let key = &line[..i];
            let mut val_start = i;
            while val_start < bytes.len() && matches!(bytes[val_start], b' ' | b'\t') {
                val_start += 1;
            }
            if val_start < bytes.len() && matches!(bytes[val_start], b'=' | b':') {
                val_start += 1;
                while val_start < bytes.len() && matches!(bytes[val_start], b' ' | b'\t') {
                    val_start += 1;
                }
            }
            return Some((key, &line[val_start..]));
        }
        i += 1;
    }
    Some((line, ""))
}

pub(crate) fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path
    }
}

pub(crate) fn normalize_gradle_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    let stripped = if let Some(unc) = text
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| text.strip_prefix("//?/UNC/"))
    {
        format!("//{unc}")
    } else if let Some(rest) = text
        .strip_prefix(r"\\?\")
        .or_else(|| text.strip_prefix("//?/"))
    {
        rest.to_string()
    } else {
        text.into_owned()
    };

    if cfg!(windows) {
        stripped.replace('\\', "/")
    } else {
        stripped
    }
}

/// Writes sensitive bytes (keystore or `key.properties`) to `path`, enforcing
/// `0600` permissions on Unix and refusing to overwrite unless `force` is true.
pub(crate) fn write_secret_file(
    path: &Path,
    bytes: &[u8],
    force: bool,
) -> Result<(), AndroidSigningError> {
    if path.exists() && !force {
        return Err(AndroidSigningError::FileExists(path.to_path_buf()));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| AndroidSigningError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts.open(path).map_err(|source| AndroidSigningError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|source| AndroidSigningError::Io {
                path: path.to_path_buf(),
                source,
            })?;
    }

    file.write_all(bytes)
        .and_then(|()| file.flush())
        .map_err(|source| AndroidSigningError::Io {
            path: path.to_path_buf(),
            source,
        })
}

/// Overwrites `path` with zeroes (best-effort) before deleting it from disk.
/// Returns `Ok(true)` if the file existed and was removed, `Ok(false)` if it
/// did not exist.
pub(crate) fn secure_remove_file(path: &Path) -> Result<bool, AndroidSigningError> {
    if !path.exists() {
        return Ok(false);
    }

    if let Ok(meta) = fs::metadata(path) {
        let len = meta.len();
        if len > 0
            && let Ok(mut file) = OpenOptions::new().write(true).open(path)
        {
            let _ = file.seek(SeekFrom::Start(0));
            let zeros = [0u8; 4096];
            let mut remaining = len;
            while remaining > 0 {
                let chunk = remaining.min(zeros.len() as u64) as usize;
                if file.write_all(&zeros[..chunk]).is_err() {
                    break;
                }
                remaining -= chunk as u64;
            }
            let _ = file.flush();
        }
    }

    fs::remove_file(path).map_err(|source| AndroidSigningError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_properties_round_trip_with_special_password_characters() {
        let temp = tempfile::tempdir().unwrap();
        let props_path = temp.path().join("android").join("key.properties");

        let original = KeyProperties {
            store_file: temp.path().join("android").join("upload-keystore.jks"),
            store_password: Redacted::new("  p@ss=w0rd:#!\\end".to_string()),
            key_alias: "upload:key#1".to_string(),
            key_password: Redacted::new("k3y=pass\\word!".to_string()),
        };

        original.write_to(&props_path, false).unwrap();

        // Refuses overwrite without --force.
        assert!(matches!(
            original.write_to(&props_path, false),
            Err(AndroidSigningError::FileExists(_))
        ));

        // Debug output must redact passwords.
        let debug = format!("{original:?}");
        assert!(!debug.contains("p@ss"));
        assert!(!debug.contains("k3y"));
        assert!(debug.contains("[REDACTED]"));

        // Reload and verify exact round-trip.
        let loaded = KeyProperties::load(&props_path).unwrap();
        assert_eq!(loaded.key_alias, original.key_alias);
        assert_eq!(
            loaded.store_password.expose_str(),
            original.store_password.expose_str()
        );
        assert_eq!(
            loaded.key_password.expose_str(),
            original.key_password.expose_str()
        );
        assert_eq!(
            normalize_gradle_path(&loaded.store_file),
            normalize_gradle_path(&original.store_file)
        );
    }

    #[test]
    fn resolves_relative_store_file_against_properties_parent_and_app_dir() {
        let temp = tempfile::tempdir().unwrap();
        let android_dir = temp.path().join("android");
        let app_dir = android_dir.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let ks = app_dir.join("upload-keystore.jks");
        fs::write(&ks, b"dummy").unwrap();

        let props_path = android_dir.join("key.properties");
        fs::write(
            &props_path,
            "# Comment line\nstorePassword=secret\nkeyAlias=upload\nstoreFile=upload-keystore.jks\n",
        )
        .unwrap();

        let loaded = KeyProperties::load(&props_path).unwrap();
        assert_eq!(loaded.store_file, ks);
        // Missing keyPassword falls back to storePassword.
        assert_eq!(loaded.key_password.expose_str(), "secret");
    }

    #[test]
    fn strips_windows_verbatim_prefix_for_gradle_store_file() {
        let verbatim_local = Path::new(r"\\?\C:\Users\ci\project\android\upload.jks");
        let normalized = normalize_gradle_path(verbatim_local);
        assert!(!normalized.starts_with("//?/"));
        assert!(!normalized.starts_with(r"\\?\"));
        assert!(normalized.ends_with("upload.jks"));

        let stripped_local = strip_windows_verbatim_prefix(verbatim_local.to_path_buf());
        assert_eq!(
            stripped_local,
            PathBuf::from(r"C:\Users\ci\project\android\upload.jks")
        );

        let verbatim_unc = PathBuf::from(r"\\?\UNC\server\share\upload.jks");
        assert_eq!(
            strip_windows_verbatim_prefix(verbatim_unc),
            PathBuf::from(r"\\server\share\upload.jks")
        );
    }
}
