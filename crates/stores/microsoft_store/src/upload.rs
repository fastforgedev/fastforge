use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use tempfile::NamedTempFile;
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

pub const SUPPORTED_PACKAGE_EXTENSIONS: &[&str] = &[
    "msix",
    "msixbundle",
    "msixupload",
    "appx",
    "appxbundle",
    "appxupload",
    "zip",
];

/// Blobs up to 64 MiB use a single Azure Put Blob request; larger blobs switch
/// to Put Block + Put Block List.
pub const DEFAULT_SINGLE_PUT_THRESHOLD: u64 = 64 * 1024 * 1024;
/// Default Azure Put Block chunk size (8 MiB).
pub const DEFAULT_BLOCK_SIZE: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub archive_name: String,
    pub source_path: PathBuf,
}

pub fn validate_package_path(path: &Path) -> Result<String> {
    if !path.is_file() {
        return Err(anyhow!("package file does not exist: {}", path.display()));
    }
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !SUPPORTED_PACKAGE_EXTENSIONS.contains(&ext.as_str()) {
        return Err(anyhow!(
            "unsupported Microsoft Store package extension `.{ext}` for `{}`; expected one of: {}",
            path.display(),
            SUPPORTED_PACKAGE_EXTENSIONS.join(", ")
        ));
    }
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow!("cannot determine file name for {}", path.display()))?;
    validate_zip_entry_name(file_name)?;
    Ok(file_name.to_string())
}

pub fn validate_zip_entry_name(name: &str) -> Result<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("zip entry name cannot be empty"));
    }
    let path = Path::new(trimmed);
    for component in path.components() {
        match component {
            Component::Normal(_) => {}
            _ => {
                return Err(anyhow!(
                    "unsafe zip entry name `{name}`; path traversal and absolute paths are not allowed"
                ));
            }
        }
    }
    Ok(())
}

/// Builds a temporary ZIP archive containing all `entries` for Partner Center
/// Azure Blob upload. Uses `Stored` (no re-compression) because MSIX, AppX,
/// PNG, and JPEG assets are already compressed.
pub fn build_submission_zip(entries: &[ZipEntry]) -> Result<NamedTempFile> {
    if entries.is_empty() {
        return Err(anyhow!("cannot create an empty submission zip archive"));
    }
    let temp = NamedTempFile::new().context("failed to create temporary submission zip file")?;
    let file = temp
        .reopen()
        .context("failed to open temporary submission zip file")?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    for entry in entries {
        validate_zip_entry_name(&entry.archive_name)?;
        let normalized_name = entry.archive_name.replace('\\', "/");
        writer
            .start_file(&normalized_name, options)
            .with_context(|| format!("failed to add `{normalized_name}` to submission zip"))?;
        let mut src = File::open(&entry.source_path).with_context(|| {
            format!(
                "failed to open file for submission zip: {}",
                entry.source_path.display()
            )
        })?;
        io::copy(&mut src, &mut writer).with_context(|| {
            format!(
                "failed to copy `{}` into submission zip",
                entry.source_path.display()
            )
        })?;
    }

    writer
        .finish()
        .context("failed to finalize submission zip archive")?;
    Ok(temp)
}

/// Appends query parameters to a SAS URL (preserving any existing query string).
pub fn append_sas_query(sas_url: &str, params: &[(&str, String)]) -> String {
    let mut out = sas_url.to_string();
    let mut has_query = sas_url.contains('?');
    for (key, value) in params {
        out.push(if has_query { '&' } else { '?' });
        has_query = true;
        out.push_str(key);
        out.push('=');
        out.push_str(&utf8_percent_encode(value, NON_ALPHANUMERIC).to_string());
    }
    out
}

pub fn encode_block_id(index: usize) -> String {
    BASE64_STANDARD.encode(format!("block-{index:06}"))
}

pub fn build_block_list_xml(block_ids: &[String]) -> String {
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><BlockList>");
    for id in block_ids {
        xml.push_str("<Latest>");
        xml.push_str(id);
        xml.push_str("</Latest>");
    }
    xml.push_str("</BlockList>");
    xml
}

pub type ProgressFn<'a> = &'a mut (dyn FnMut(u64, u64) + Send);

pub async fn upload_zip_to_blob(
    http: &reqwest::Client,
    sas_url: &str,
    zip_path: &Path,
    on_progress: Option<ProgressFn<'_>>,
) -> Result<()> {
    upload_zip_to_blob_with_options(
        http,
        sas_url,
        zip_path,
        DEFAULT_SINGLE_PUT_THRESHOLD,
        DEFAULT_BLOCK_SIZE,
        on_progress,
    )
    .await
}

pub async fn upload_zip_to_blob_with_options(
    http: &reqwest::Client,
    sas_url: &str,
    zip_path: &Path,
    single_put_threshold: u64,
    block_size: usize,
    mut on_progress: Option<ProgressFn<'_>>,
) -> Result<()> {
    let metadata = std::fs::metadata(zip_path)
        .with_context(|| format!("failed to stat submission zip: {}", zip_path.display()))?;
    let total_size = metadata.len();
    if let Some(cb) = on_progress.as_deref_mut() {
        cb(0, total_size);
    }

    if total_size <= single_put_threshold {
        let bytes = tokio::fs::read(zip_path)
            .await
            .with_context(|| format!("failed to read submission zip: {}", zip_path.display()))?;
        let response = http
            .put(sas_url)
            .header("x-ms-blob-type", "BlockBlob")
            .header("content-type", "application/zip")
            .body(bytes)
            .send()
            .await
            .context("failed to upload submission zip to Azure Blob Storage")?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(anyhow!(
                "Azure Blob Storage upload failed: {status}\n{body}"
            ));
        }
        if let Some(cb) = on_progress.as_deref_mut() {
            cb(total_size, total_size);
        }
        return Ok(());
    }

    let effective_block_size = block_size.max(1);
    let mut file = File::open(zip_path)
        .with_context(|| format!("failed to open submission zip: {}", zip_path.display()))?;
    let mut block_ids = Vec::new();
    let mut sent = 0u64;
    let mut index = 0usize;

    loop {
        let mut buffer = vec![0u8; effective_block_size];
        let mut filled = 0usize;
        while filled < effective_block_size {
            let n = file.read(&mut buffer[filled..]).with_context(|| {
                format!(
                    "failed to read submission zip chunk: {}",
                    zip_path.display()
                )
            })?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }
        buffer.truncate(filled);

        let block_id = encode_block_id(index);
        let block_url = append_sas_query(
            sas_url,
            &[("comp", "block".to_string()), ("blockid", block_id.clone())],
        );
        let response = http
            .put(&block_url)
            .header("content-type", "application/octet-stream")
            .body(buffer)
            .send()
            .await
            .with_context(|| format!("failed to upload Azure Blob block #{index}"))?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(anyhow!(
                "Azure Blob Storage Put Block #{index} failed: {status}\n{body}"
            ));
        }

        block_ids.push(block_id);
        index += 1;
        sent += filled as u64;
        if let Some(cb) = on_progress.as_deref_mut() {
            cb(sent, total_size);
        }
    }

    let block_list_url = append_sas_query(sas_url, &[("comp", "blocklist".to_string())]);
    let xml = build_block_list_xml(&block_ids);
    let response = http
        .put(&block_list_url)
        .header("content-type", "application/xml")
        .header("x-ms-blob-content-type", "application/zip")
        .body(xml)
        .send()
        .await
        .context("failed to commit Azure Blob block list")?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "Azure Blob Storage Put Block List failed: {status}\n{body}"
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::ZipArchive;

    #[test]
    fn validates_supported_package_extensions() {
        let dir = tempfile::tempdir().unwrap();
        for ext in SUPPORTED_PACKAGE_EXTENSIONS {
            let path = dir.path().join(format!("app.{ext}"));
            std::fs::write(&path, b"dummy").unwrap();
            assert_eq!(validate_package_path(&path).unwrap(), format!("app.{ext}"));
        }

        let bad = dir.path().join("app.exe");
        std::fs::write(&bad, b"dummy").unwrap();
        assert!(validate_package_path(&bad).is_err());
    }

    #[test]
    fn rejects_path_traversal_in_zip_entry_names() {
        assert!(validate_zip_entry_name("app.msix").is_ok());
        assert!(validate_zip_entry_name("en-us/001.png").is_ok());
        assert!(validate_zip_entry_name("../secret.msix").is_err());
        assert!(validate_zip_entry_name("/abs/path.msix").is_err());
        assert!(validate_zip_entry_name("").is_err());
    }

    #[test]
    fn builds_valid_submission_zip() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("demo.msix");
        std::fs::write(&pkg, b"msix-payload").unwrap();
        let img = dir.path().join("shot.png");
        std::fs::write(&img, b"png-payload").unwrap();

        let archive_file = build_submission_zip(&[
            ZipEntry {
                archive_name: "demo.msix".to_string(),
                source_path: pkg,
            },
            ZipEntry {
                archive_name: "images/en-us/shot.png".to_string(),
                source_path: img,
            },
        ])
        .unwrap();

        let mut archive = ZipArchive::new(archive_file.reopen().unwrap()).unwrap();
        assert_eq!(archive.len(), 2);

        let mut content = Vec::new();
        archive
            .by_name("demo.msix")
            .unwrap()
            .read_to_end(&mut content)
            .unwrap();
        assert_eq!(content, b"msix-payload");

        content.clear();
        archive
            .by_name("images/en-us/shot.png")
            .unwrap()
            .read_to_end(&mut content)
            .unwrap();
        assert_eq!(content, b"png-payload");
    }

    #[test]
    fn formats_sas_urls_and_block_list_xml() {
        let url_with_query = append_sas_query(
            "https://blob.example/container/blob?sv=2020&sig=abc%2Bdef",
            &[
                ("comp", "block".to_string()),
                ("blockid", encode_block_id(0)),
            ],
        );
        assert!(url_with_query.starts_with(
            "https://blob.example/container/blob?sv=2020&sig=abc%2Bdef&comp=block&blockid="
        ));

        let url_without_query = append_sas_query(
            "https://blob.example/container/blob",
            &[("comp", "blocklist".to_string())],
        );
        assert_eq!(
            url_without_query,
            "https://blob.example/container/blob?comp=blocklist"
        );

        let xml = build_block_list_xml(&[encode_block_id(0), encode_block_id(1)]);
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?><BlockList><Latest>"));
        assert!(xml.ends_with("</Latest></BlockList>"));
    }

    #[test]
    fn rejects_empty_zip_entries() {
        assert!(build_submission_zip(&[]).is_err());
    }

    #[test]
    fn builds_large_temp_file_entry() {
        let mut f = NamedTempFile::new().unwrap();
        f.write_all(&vec![0xAB; 1024]).unwrap();
        let zip = build_submission_zip(&[ZipEntry {
            archive_name: "a.msix".to_string(),
            source_path: f.path().to_path_buf(),
        }])
        .unwrap();
        assert!(std::fs::metadata(zip.path()).unwrap().len() >= 1024);
    }
}
