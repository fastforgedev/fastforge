//! Automatic download, SHA-256 verification, and local caching for prebuilt
//! `crossxcodebuild` releases from `crossswift/crossswift`.

use fastforge_core::BuildError;
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// GitHub repository hosting prebuilt `crossxcodebuild` releases.
pub const CROSSXCODEBUILD_REPO: &str = "crossswift/crossswift";

const GITHUB_RELEASE_BASE: &str = "https://github.com";
const USER_AGENT: &str = concat!("fastforge/", env!("CARGO_PKG_VERSION"));

/// Returns the prebuilt release archive filename for `(os, arch)`.
pub fn release_asset_for_host(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("macos", "aarch64" | "x86_64") => Some("crossxcodebuild-macos-universal.tar.gz"),
        ("linux", "x86_64") => Some("crossxcodebuild-linux-x86_64.tar.gz"),
        ("windows", "x86_64") => Some("crossxcodebuild-windows-x86_64.zip"),
        _ => None,
    }
}

/// Binary filename inside the release archive and cache directory.
pub fn crossxcodebuild_binary_name() -> &'static str {
    if cfg!(windows) {
        "crossxcodebuild.exe"
    } else {
        "crossxcodebuild"
    }
}

/// Normalizes a user-supplied version string (`0.0.1`, `v0.0.1`, `latest`) to a
/// GitHub release tag (`Some("v0.0.1")`) or `None` for latest.
pub fn normalize_release_tag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("latest") {
        return None;
    }
    if trimmed.starts_with('v') {
        Some(trimmed.to_string())
    } else {
        Some(format!("v{trimmed}"))
    }
}

fn lookup_env(key: &str, environment: Option<&HashMap<String, String>>) -> Option<String> {
    environment
        .and_then(|env| env.get(key))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| {
            std::env::var(key)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        })
}

/// Local cache directory for downloaded `crossxcodebuild` binaries.
///
/// Uses `$FASTFORGE_TOOLS_DIR/crossxcodebuild` when set, otherwise
/// `~/.fastforge/tools/crossxcodebuild`.
pub fn tools_cache_dir(environment: Option<&HashMap<String, String>>) -> Option<PathBuf> {
    if let Some(root) = lookup_env("FASTFORGE_TOOLS_DIR", environment) {
        return Some(PathBuf::from(root).join("crossxcodebuild"));
    }
    dirs::home_dir().map(|home| {
        home.join(".fastforge")
            .join("tools")
            .join("crossxcodebuild")
    })
}

/// Returns whether automatic download is disabled via `CROSSXCODEBUILD_NO_DOWNLOAD`.
pub fn is_auto_download_disabled(environment: Option<&HashMap<String, String>>) -> bool {
    lookup_env("CROSSXCODEBUILD_NO_DOWNLOAD", environment)
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Looks up a previously cached `crossxcodebuild` binary in `cache_dir`.
///
/// When `tag` is `Some`, checks `<cache_dir>/<tag>/<binary>`.
/// When `tag` is `None`, returns the most recently modified cached binary.
pub fn find_cached_binary(cache_dir: &Path, tag: Option<&str>) -> Option<PathBuf> {
    let bin_name = crossxcodebuild_binary_name();
    if let Some(tag) = tag {
        let candidate = cache_dir.join(tag).join(bin_name);
        return candidate.is_file().then_some(candidate);
    }

    let entries = std::fs::read_dir(cache_dir).ok()?;
    let mut candidates: Vec<(Option<std::time::SystemTime>, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_dir() {
                return None;
            }
            let bin = path.join(bin_name);
            if !bin.is_file() {
                return None;
            }
            let modified = bin.metadata().and_then(|m| m.modified()).ok();
            Some((modified, bin))
        })
        .collect();

    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    candidates.into_iter().next().map(|(_, path)| path)
}

/// Parses a `SHA256SUMS.txt` file and returns the lowercase hex digest for
/// `asset_name`.
pub fn parse_sha256sums(contents: &str, asset_name: &str) -> Option<String> {
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let clean_name = name.trim_start_matches('*');
        if clean_name == asset_name
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Extracts `crossxcodebuild` (or `crossxcodebuild.exe`) from a `.tar.gz` or
/// `.zip` release archive into `dest_dir`, returning the path to the binary.
pub fn extract_crossxcodebuild_binary(
    archive_path: &Path,
    dest_dir: &Path,
) -> Result<PathBuf, BuildError> {
    let bin_name = crossxcodebuild_binary_name();
    std::fs::create_dir_all(dest_dir).map_err(|e| {
        BuildError::Io(format!(
            "Failed to create cache directory '{}': {e}",
            dest_dir.display()
        ))
    })?;

    let is_zip = archive_path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));

    let staged_path = dest_dir.join(format!(".{bin_name}.tmp-{}", std::process::id()));
    let final_path = dest_dir.join(bin_name);

    let extracted = if is_zip {
        extract_binary_from_zip(archive_path, bin_name, &staged_path)
    } else {
        extract_binary_from_tar_gz(archive_path, bin_name, &staged_path)
    };

    if let Err(err) = extracted {
        let _ = std::fs::remove_file(&staged_path);
        return Err(err);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged_path, std::fs::Permissions::from_mode(0o755)).map_err(
            |e| {
                let _ = std::fs::remove_file(&staged_path);
                BuildError::Io(format!(
                    "Failed to set executable permissions on '{}': {e}",
                    staged_path.display()
                ))
            },
        )?;
    }

    if let Err(e) = std::fs::rename(&staged_path, &final_path) {
        let _ = std::fs::remove_file(&staged_path);
        return Err(BuildError::Io(format!(
            "Failed to install '{}' to '{}': {e}",
            staged_path.display(),
            final_path.display()
        )));
    }

    Ok(final_path)
}

fn extract_binary_from_tar_gz(
    archive_path: &Path,
    bin_name: &str,
    dest_file: &Path,
) -> Result<(), BuildError> {
    let file = std::fs::File::open(archive_path).map_err(|e| {
        BuildError::Io(format!(
            "Failed to open archive '{}': {e}",
            archive_path.display()
        ))
    })?;
    let decoder = GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive.entries().map_err(|e| {
        BuildError::Io(format!(
            "Failed to read tar.gz archive '{}': {e}",
            archive_path.display()
        ))
    })?;

    for entry in entries {
        let mut entry = entry.map_err(|e| {
            BuildError::Io(format!(
                "Failed to read entry from '{}': {e}",
                archive_path.display()
            ))
        })?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().map_err(|e| {
            BuildError::Io(format!(
                "Invalid entry path in '{}': {e}",
                archive_path.display()
            ))
        })?;
        if path.file_name().and_then(|n| n.to_str()) == Some(bin_name) {
            let mut out = std::fs::File::create(dest_file).map_err(|e| {
                BuildError::Io(format!("Failed to create '{}': {e}", dest_file.display()))
            })?;
            std::io::copy(&mut entry, &mut out).map_err(|e| {
                BuildError::Io(format!(
                    "Failed to extract '{bin_name}' from '{}': {e}",
                    archive_path.display()
                ))
            })?;
            out.flush().map_err(|e| {
                BuildError::Io(format!("Failed to flush '{}': {e}", dest_file.display()))
            })?;
            return Ok(());
        }
    }

    Err(BuildError::Io(format!(
        "Archive '{}' did not contain '{bin_name}'",
        archive_path.display()
    )))
}

fn extract_binary_from_zip(
    archive_path: &Path,
    bin_name: &str,
    dest_file: &Path,
) -> Result<(), BuildError> {
    let file = std::fs::File::open(archive_path).map_err(|e| {
        BuildError::Io(format!(
            "Failed to open archive '{}': {e}",
            archive_path.display()
        ))
    })?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| {
        BuildError::Io(format!(
            "Failed to read zip archive '{}': {e}",
            archive_path.display()
        ))
    })?;

    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| {
            BuildError::Io(format!(
                "Failed to read zip entry {i} from '{}': {e}",
                archive_path.display()
            ))
        })?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let Some(rel_path) = entry.enclosed_name() else {
            continue;
        };
        if rel_path.file_name().and_then(|n| n.to_str()) == Some(bin_name) {
            let mut out = std::fs::File::create(dest_file).map_err(|e| {
                BuildError::Io(format!("Failed to create '{}': {e}", dest_file.display()))
            })?;
            std::io::copy(&mut entry, &mut out).map_err(|e| {
                BuildError::Io(format!(
                    "Failed to extract '{bin_name}' from '{}': {e}",
                    archive_path.display()
                ))
            })?;
            out.flush().map_err(|e| {
                BuildError::Io(format!("Failed to flush '{}': {e}", dest_file.display()))
            })?;
            return Ok(());
        }
    }

    Err(BuildError::Io(format!(
        "Archive '{}' did not contain '{bin_name}'",
        archive_path.display()
    )))
}

/// Ensures `crossxcodebuild` is downloaded and cached locally, returning the
/// path to the executable.
///
/// Runs the blocking HTTP client on a dedicated OS thread so it is safe to call
/// from inside an active Tokio runtime.
pub fn ensure_crossxcodebuild_downloaded(
    requested_tag: Option<&str>,
    environment: Option<&HashMap<String, String>>,
) -> Result<PathBuf, BuildError> {
    let asset_name = release_asset_for_host(std::env::consts::OS, std::env::consts::ARCH)
        .ok_or_else(|| {
            BuildError::Io(format!(
                "No prebuilt `crossxcodebuild` release asset is available for {}/{}. \
                 Install `crossxcodebuild` manually or set `crossswift-path` / `CROSS_SWIFTUI_PATH`.",
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
        })?;

    let cache_dir = tools_cache_dir(environment).ok_or_else(|| {
        BuildError::Io(
            "Could not determine home directory for caching `crossxcodebuild`. \
             Set `FASTFORGE_TOOLS_DIR` or install `crossxcodebuild` on PATH."
                .to_string(),
        )
    })?;

    if let Some(tag) = requested_tag
        && let Some(cached) = find_cached_binary(&cache_dir, Some(tag))
    {
        return Ok(cached);
    }

    let token =
        lookup_env("GITHUB_TOKEN", environment).or_else(|| lookup_env("GH_TOKEN", environment));
    let requested_tag_owned = requested_tag.map(ToString::to_string);
    let cache_dir_owned = cache_dir.clone();

    let handle = std::thread::spawn(move || {
        download_in_thread(
            requested_tag_owned.as_deref(),
            asset_name,
            &cache_dir_owned,
            token.as_deref(),
        )
    });

    match handle.join() {
        Ok(Ok(path)) => Ok(path),
        Ok(Err(err)) => {
            // If no specific version was pinned and the network failed, fall back
            // to any previously cached version rather than failing offline builds.
            if requested_tag.is_none()
                && let Some(cached) = find_cached_binary(&cache_dir, None)
            {
                eprintln!(
                    "Warning: could not check latest crossxcodebuild release ({err}); using cached binary at '{}'",
                    cached.display()
                );
                return Ok(cached);
            }
            Err(err)
        }
        Err(_) => Err(BuildError::Io(
            "Internal error: crossxcodebuild download thread panicked".to_string(),
        )),
    }
}

fn build_http_client(token: Option<&str>) -> Result<reqwest::blocking::Client, BuildError> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::USER_AGENT,
        reqwest::header::HeaderValue::from_static(USER_AGENT),
    );
    if let Some(token) = token
        && let Ok(val) = reqwest::header::HeaderValue::from_str(&format!("Bearer {token}"))
    {
        headers.insert(reqwest::header::AUTHORIZATION, val);
    }
    reqwest::blocking::Client::builder()
        .default_headers(headers)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|e| BuildError::Io(format!("Failed to create HTTP client: {e}")))
}

/// Extracts the release tag from a redirected GitHub release URL such as
/// `https://github.com/crossswift/crossswift/releases/tag/v0.0.1`.
fn parse_tag_from_release_url(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("/releases/tag/")?;
    let tag = rest.split(['?', '#']).next()?.trim().trim_end_matches('/');
    (!tag.is_empty()).then(|| tag.to_string())
}

fn fetch_latest_tag(client: &reqwest::blocking::Client) -> Result<String, BuildError> {
    // Follow the public `/releases/latest` redirect instead of hitting
    // `api.github.com` so unauthenticated local builds are not subject to the
    // 60 req/hr GitHub REST API rate limit.
    let url = format!("{GITHUB_RELEASE_BASE}/{CROSSXCODEBUILD_REPO}/releases/latest");
    let resp = client
        .get(&url)
        .send()
        .map_err(|e| {
            BuildError::Io(format!(
                "Failed to query latest crossxcodebuild release: {e}"
            ))
        })?
        .error_for_status()
        .map_err(|e| BuildError::Io(format!("HTTP error querying {url}: {e}")))?;

    let final_url = resp.url().as_str();
    parse_tag_from_release_url(final_url).ok_or_else(|| {
        BuildError::Io(format!(
            "Could not determine latest crossxcodebuild release tag from '{final_url}'"
        ))
    })
}

fn download_in_thread(
    requested_tag: Option<&str>,
    asset_name: &str,
    cache_dir: &Path,
    token: Option<&str>,
) -> Result<PathBuf, BuildError> {
    let client = build_http_client(token)?;

    let tag = match requested_tag {
        Some(tag) => tag.to_string(),
        None => fetch_latest_tag(&client)?,
    };

    if let Some(cached) = find_cached_binary(cache_dir, Some(&tag)) {
        return Ok(cached);
    }

    let base_url = format!("{GITHUB_RELEASE_BASE}/{CROSSXCODEBUILD_REPO}/releases/download/{tag}");
    let sums_url = format!("{base_url}/SHA256SUMS.txt");
    let asset_url = format!("{base_url}/{asset_name}");

    eprintln!("Downloading crossxcodebuild {tag} ({asset_name}) from {CROSSXCODEBUILD_REPO}...");

    let sums_text = client
        .get(&sums_url)
        .send()
        .map_err(|e| BuildError::Io(format!("Failed to download {sums_url}: {e}")))?
        .error_for_status()
        .map_err(|e| BuildError::Io(format!("Failed to download {sums_url}: {e}")))?
        .text()
        .map_err(|e| BuildError::Io(format!("Failed to read {sums_url}: {e}")))?;

    let expected_sha = parse_sha256sums(&sums_text, asset_name).ok_or_else(|| {
        BuildError::Io(format!(
            "SHA256SUMS.txt for {CROSSXCODEBUILD_REPO} {tag} does not list `{asset_name}`"
        ))
    })?;

    let mut resp = client
        .get(&asset_url)
        .send()
        .map_err(|e| BuildError::Io(format!("Failed to download {asset_url}: {e}")))?
        .error_for_status()
        .map_err(|e| BuildError::Io(format!("Failed to download {asset_url}: {e}")))?;

    let version_dir = cache_dir.join(&tag);
    std::fs::create_dir_all(&version_dir).map_err(|e| {
        BuildError::Io(format!(
            "Failed to create cache directory '{}': {e}",
            version_dir.display()
        ))
    })?;

    let tmp_archive = version_dir.join(format!(".part-{}-{asset_name}", std::process::id()));
    let download_result = (|| -> Result<String, BuildError> {
        let mut out = std::fs::File::create(&tmp_archive).map_err(|e| {
            BuildError::Io(format!(
                "Failed to create temporary archive '{}': {e}",
                tmp_archive.display()
            ))
        })?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = resp.read(&mut buf).map_err(|e| {
                BuildError::Io(format!("Download interrupted for {asset_url}: {e}"))
            })?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| {
                BuildError::Io(format!(
                    "Failed to write temporary archive '{}': {e}",
                    tmp_archive.display()
                ))
            })?;
            hasher.update(&buf[..n]);
        }
        out.flush().map_err(|e| {
            BuildError::Io(format!(
                "Failed to flush temporary archive '{}': {e}",
                tmp_archive.display()
            ))
        })?;

        let digest = hasher.finalize();
        let mut actual = String::with_capacity(64);
        for byte in digest {
            use std::fmt::Write as _;
            let _ = write!(&mut actual, "{byte:02x}");
        }
        Ok(actual)
    })();

    let actual_sha = match download_result {
        Ok(sha) => sha,
        Err(err) => {
            let _ = std::fs::remove_file(&tmp_archive);
            return Err(err);
        }
    };

    if actual_sha != expected_sha {
        let _ = std::fs::remove_file(&tmp_archive);
        return Err(BuildError::Io(format!(
            "SHA-256 verification failed for {asset_name} ({tag}): expected {expected_sha}, got {actual_sha}"
        )));
    }

    let extracted = extract_crossxcodebuild_binary(&tmp_archive, &version_dir);
    let _ = std::fs::remove_file(&tmp_archive);
    let binary_path = extracted?;

    eprintln!(
        "Installed crossxcodebuild {tag} to '{}'",
        binary_path.display()
    );
    Ok(binary_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    #[test]
    fn release_asset_mapping_covers_published_platforms() {
        assert_eq!(
            release_asset_for_host("macos", "aarch64"),
            Some("crossxcodebuild-macos-universal.tar.gz")
        );
        assert_eq!(
            release_asset_for_host("macos", "x86_64"),
            Some("crossxcodebuild-macos-universal.tar.gz")
        );
        assert_eq!(
            release_asset_for_host("linux", "x86_64"),
            Some("crossxcodebuild-linux-x86_64.tar.gz")
        );
        assert_eq!(
            release_asset_for_host("windows", "x86_64"),
            Some("crossxcodebuild-windows-x86_64.zip")
        );
        assert_eq!(release_asset_for_host("linux", "aarch64"), None);
        assert_eq!(release_asset_for_host("windows", "aarch64"), None);
    }

    #[test]
    fn normalizes_release_tags() {
        assert_eq!(normalize_release_tag("0.0.1").as_deref(), Some("v0.0.1"));
        assert_eq!(normalize_release_tag("v0.0.1").as_deref(), Some("v0.0.1"));
        assert_eq!(
            normalize_release_tag("  v1.2.3  ").as_deref(),
            Some("v1.2.3")
        );
        assert_eq!(normalize_release_tag("latest"), None);
        assert_eq!(normalize_release_tag("LATEST"), None);
        assert_eq!(normalize_release_tag("   "), None);
    }

    #[test]
    fn parses_tag_from_release_redirect_url() {
        assert_eq!(
            parse_tag_from_release_url(
                "https://github.com/crossswift/crossswift/releases/tag/v0.0.1"
            )
            .as_deref(),
            Some("v0.0.1")
        );
        assert_eq!(
            parse_tag_from_release_url(
                "https://github.com/crossswift/crossswift/releases/tag/v0.1.0?foo=1#top"
            )
            .as_deref(),
            Some("v0.1.0")
        );
        assert_eq!(
            parse_tag_from_release_url("https://github.com/crossswift/crossswift/releases"),
            None
        );
    }

    #[test]
    fn parses_sha256sums_entries() {
        let sums = "\
9e9931ea56dcc5ca607c3a4900c2aa0b697fbb3e821918a050c641f4d10a8859  crossxcodebuild-linux-x86_64.tar.gz\n\
E7ECE421A208F2826BEF111511CFC49CB12EDD624ACEE901B5A8DC48343A006F *crossxcodebuild-macos-universal.tar.gz\n\
3be8c377c70d956418200e81e9b6185910ce6ab8b8f9166a4f7c001401d4c040  crossxcodebuild-windows-x86_64.zip\n";

        assert_eq!(
            parse_sha256sums(sums, "crossxcodebuild-linux-x86_64.tar.gz").as_deref(),
            Some("9e9931ea56dcc5ca607c3a4900c2aa0b697fbb3e821918a050c641f4d10a8859")
        );
        assert_eq!(
            parse_sha256sums(sums, "crossxcodebuild-macos-universal.tar.gz").as_deref(),
            Some("e7ece421a208f2826bef111511cfc49cb12edd624acee901b5a8dc48343a006f")
        );
        assert_eq!(parse_sha256sums(sums, "nonexistent.tar.gz"), None);
    }

    #[test]
    fn extracts_binary_from_tar_gz_and_zip() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_name = crossxcodebuild_binary_name();
        let payload = b"#!/bin/sh\necho crossxcodebuild\n";

        // .tar.gz
        let tar_path = tmp.path().join("crossxcodebuild.tar.gz");
        {
            let file = std::fs::File::create(&tar_path).unwrap();
            let enc = GzEncoder::new(file, Compression::default());
            let mut builder = tar::Builder::new(enc);
            let mut header = tar::Header::new_gnu();
            header.set_size(payload.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, bin_name, &payload[..])
                .unwrap();
            builder.finish().unwrap();
        }
        let tar_out = tmp.path().join("out-tar");
        let extracted_tar = extract_crossxcodebuild_binary(&tar_path, &tar_out).unwrap();
        assert_eq!(extracted_tar, tar_out.join(bin_name));
        assert_eq!(std::fs::read(&extracted_tar).unwrap(), payload);

        // .zip
        let zip_path = tmp.path().join("crossxcodebuild.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            writer
                .start_file(bin_name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(payload).unwrap();
            writer.finish().unwrap();
        }
        let zip_out = tmp.path().join("out-zip");
        let extracted_zip = extract_crossxcodebuild_binary(&zip_path, &zip_out).unwrap();
        assert_eq!(extracted_zip, zip_out.join(bin_name));
        assert_eq!(std::fs::read(&extracted_zip).unwrap(), payload);
    }

    #[test]
    fn finds_cached_binary_by_tag_and_latest() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_name = crossxcodebuild_binary_name();
        let v1_dir = tmp.path().join("v0.0.1");
        std::fs::create_dir_all(&v1_dir).unwrap();
        let v1_bin = v1_dir.join(bin_name);
        std::fs::write(&v1_bin, b"v1").unwrap();

        assert_eq!(
            find_cached_binary(tmp.path(), Some("v0.0.1")),
            Some(v1_bin.clone())
        );
        assert_eq!(find_cached_binary(tmp.path(), Some("v9.9.9")), None);
        assert_eq!(find_cached_binary(tmp.path(), None), Some(v1_bin));
    }
}
