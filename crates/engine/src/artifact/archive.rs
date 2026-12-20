//! Zip creation and safe extraction with Unix permission preservation,
//! compression level support, SHA-256 verification, and Zip Slip protection.

use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::ArtifactError;
use super::collector::CollectedFile;
use crate::s3::sha256_file_hex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedArchive {
    pub size: u64,
    /// Lowercase hex SHA-256 of the zip file (without `sha256:` prefix).
    pub sha256_hex: String,
    pub file_count: usize,
}

/// Create a zip archive at `dest_zip` containing all `files` with the given `compression_level`
/// (`0` = Stored, `1..=9` = Deflated).
pub fn create_zip_archive(
    dest_zip: &Path,
    files: &[CollectedFile],
    compression_level: u8,
) -> Result<CreatedArchive, ArtifactError> {
    if compression_level > 9 {
        return Err(ArtifactError::InvalidInput(format!(
            "Invalid compression level {compression_level}: must be between 0 and 9."
        )));
    }

    let file = File::create(dest_zip)?;
    let mut writer = ZipWriter::new(file);

    for item in files {
        let options = if compression_level == 0 {
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
        } else {
            SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .compression_level(Some(i64::from(compression_level)))
        };

        #[cfg(unix)]
        let options = {
            use std::os::unix::fs::PermissionsExt;
            let meta = fs::metadata(&item.abs_path)?;
            options.unix_permissions(meta.permissions().mode())
        };

        writer
            .start_file(&item.archive_path, options)
            .map_err(|e| ArtifactError::Archive(e.to_string()))?;
        let mut src = File::open(&item.abs_path)?;
        io::copy(&mut src, &mut writer)?;
    }

    let mut finished = writer
        .finish()
        .map_err(|e| ArtifactError::Archive(e.to_string()))?;
    io::Write::flush(&mut finished)?;
    drop(finished);

    let size = fs::metadata(dest_zip)?.len();
    let sha256_hex =
        sha256_file_hex(dest_zip).map_err(|e| ArtifactError::General(e.to_string()))?;

    Ok(CreatedArchive {
        size,
        sha256_hex,
        file_count: files.len(),
    })
}

/// Extract `zip_path` into `dest_dir`, verifying SHA-256 when `expected_sha256_hex` is provided,
/// enforcing Zip Slip protection, and restoring Unix file permissions.
/// Returns the actual lowercase hex SHA-256 of `zip_path`.
pub fn extract_zip_archive(
    zip_path: &Path,
    dest_dir: &Path,
    expected_sha256_hex: Option<&str>,
) -> Result<String, ArtifactError> {
    let actual_hex =
        sha256_file_hex(zip_path).map_err(|e| ArtifactError::General(e.to_string()))?;
    if let Some(expected) = expected_sha256_hex {
        let expected_clean = expected
            .trim()
            .strip_prefix("sha256:")
            .unwrap_or(expected.trim());
        if !actual_hex.eq_ignore_ascii_case(expected_clean) {
            return Err(ArtifactError::DigestMismatch {
                expected: expected_clean.to_string(),
                actual: actual_hex,
            });
        }
    }

    fs::create_dir_all(dest_dir)?;
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file).map_err(|e| ArtifactError::Archive(e.to_string()))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| ArtifactError::Archive(e.to_string()))?;
        let raw_name = entry
            .name()
            .map_err(|e| ArtifactError::Archive(e.to_string()))?
            .into_owned();
        let rel_path = sanitize_zip_entry_path(&raw_name)?;
        let out_path = dest_dir.join(&rel_path);

        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
            continue;
        }

        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let mut out_file = File::create(&out_path)?;
        io::copy(&mut entry, &mut out_file)?;
        drop(out_file);

        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let perm_bits = mode & 0o777;
            if perm_bits != 0 {
                let perms = fs::Permissions::from_mode(perm_bits);
                fs::set_permissions(&out_path, perms)?;
            }
        }
    }

    Ok(actual_hex)
}

/// Validate a zip entry name against Zip Slip (absolute paths, drive prefixes, `..` traversal).
pub fn sanitize_zip_entry_path(raw_name: &str) -> Result<PathBuf, ArtifactError> {
    if raw_name.is_empty() {
        return Err(ArtifactError::ZipSlip(raw_name.to_string()));
    }
    if raw_name.starts_with('/') || raw_name.starts_with('\\') {
        return Err(ArtifactError::ZipSlip(raw_name.to_string()));
    }

    let mut clean = PathBuf::new();
    for segment in raw_name.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(ArtifactError::ZipSlip(raw_name.to_string()));
        }
        // Reject Windows drive letters like `C:` embedded in zip entry names on any OS.
        if segment.len() >= 2 && segment.as_bytes()[1] == b':' {
            return Err(ArtifactError::ZipSlip(raw_name.to_string()));
        }
        clean.push(segment);
    }

    if clean.as_os_str().is_empty() {
        return Err(ArtifactError::ZipSlip(raw_name.to_string()));
    }

    for comp in clean.components() {
        match comp {
            Component::Normal(_) => {}
            _ => return Err(ArtifactError::ZipSlip(raw_name.to_string())),
        }
    }

    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn sanitize_zip_entry_path_rejects_zip_slip_vectors() {
        assert!(sanitize_zip_entry_path("../evil.txt").is_err());
        assert!(sanitize_zip_entry_path("a/../../evil.txt").is_err());
        assert!(sanitize_zip_entry_path("/etc/passwd").is_err());
        assert!(sanitize_zip_entry_path("\\Windows\\System32\\cmd.exe").is_err());
        assert!(sanitize_zip_entry_path("C:\\evil.txt").is_err());
        assert!(sanitize_zip_entry_path("a\\..\\..\\evil.txt").is_err());
        assert!(sanitize_zip_entry_path("").is_err());

        assert_eq!(
            sanitize_zip_entry_path("dir/sub/file.txt").unwrap(),
            PathBuf::from("dir/sub/file.txt")
        );
    }

    #[test]
    fn create_and_extract_zip_preserves_contents_compression_and_permissions() {
        let tmp = tempfile::tempdir().unwrap();
        let src_file = tmp.path().join("run.sh");
        fs::write(&src_file, "#!/bin/sh\necho hi\n").unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&src_file, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let files = vec![CollectedFile {
            abs_path: src_file,
            archive_path: "bin/run.sh".to_string(),
        }];

        // Test Stored (level 0)
        let zip_stored = tmp.path().join("stored.zip");
        let info0 = create_zip_archive(&zip_stored, &files, 0).unwrap();
        assert_eq!(info0.file_count, 1);
        assert!(info0.size > 0);
        {
            let mut archive = ZipArchive::new(File::open(&zip_stored).unwrap()).unwrap();
            let entry = archive.by_index(0).unwrap();
            assert_eq!(entry.compression(), CompressionMethod::Stored);
        }

        // Test Deflated (level 6)
        let zip_deflated = tmp.path().join("deflated.zip");
        let info6 = create_zip_archive(&zip_deflated, &files, 6).unwrap();
        {
            let mut archive = ZipArchive::new(File::open(&zip_deflated).unwrap()).unwrap();
            let entry = archive.by_index(0).unwrap();
            assert_eq!(entry.compression(), CompressionMethod::Deflated);
        }

        // Extract with matching digest
        let out_dir = tmp.path().join("out");
        let actual = extract_zip_archive(&zip_deflated, &out_dir, Some(&info6.sha256_hex)).unwrap();
        assert_eq!(actual, info6.sha256_hex);

        let extracted = out_dir.join("bin/run.sh");
        assert_eq!(
            fs::read_to_string(&extracted).unwrap(),
            "#!/bin/sh\necho hi\n"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&extracted).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o755);
        }

        // Mismatched digest fails
        let bad_out = tmp.path().join("bad_out");
        let err = extract_zip_archive(&zip_deflated, &bad_out, Some("0000deadbeef")).unwrap_err();
        assert!(matches!(err, ArtifactError::DigestMismatch { .. }));
    }

    #[test]
    fn extract_zip_archive_blocks_malicious_traversal_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let malicious_zip = tmp.path().join("evil.zip");
        {
            let file = File::create(&malicious_zip).unwrap();
            let mut writer = ZipWriter::new(file);
            writer
                .start_file("../escaped.txt", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"pwned").unwrap();
            writer.finish().unwrap();
        }

        let extract_dir = tmp.path().join("safe");
        let err = extract_zip_archive(&malicious_zip, &extract_dir, None).unwrap_err();
        assert!(matches!(err, ArtifactError::ZipSlip(_)));
        assert!(!tmp.path().join("escaped.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn extract_zip_archive_strips_special_bits_and_ignores_zero_mode() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("modes.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut writer = ZipWriter::new(file);

            writer
                .start_file(
                    "setuid.sh",
                    SimpleFileOptions::default().unix_permissions(0o4755),
                )
                .unwrap();
            writer.write_all(b"#!/bin/sh\n").unwrap();

            writer
                .start_file(
                    "zero_mode.txt",
                    SimpleFileOptions::default().unix_permissions(0o000),
                )
                .unwrap();
            writer.write_all(b"readable").unwrap();

            writer.finish().unwrap();
        }

        let out_dir = tmp.path().join("out");
        extract_zip_archive(&zip_path, &out_dir, None).unwrap();

        let setuid_mode = fs::metadata(out_dir.join("setuid.sh"))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(setuid_mode, 0o755);

        // Zero-mode entry should keep default readable permissions instead of 0o000
        let zero_path = out_dir.join("zero_mode.txt");
        let zero_mode = fs::metadata(&zero_path).unwrap().permissions().mode() & 0o777;
        assert_ne!(zero_mode, 0);
        assert_eq!(fs::read_to_string(&zero_path).unwrap(), "readable");
    }
}
