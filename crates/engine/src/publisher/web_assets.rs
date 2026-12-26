//! Static Web asset collection helpers shared by Web hosting publishers
//! (Cloudflare Pages Direct Upload and Netlify Sites Deploy API).

use fastforge_core::PublishError;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// A single static file collected from a web build directory or `.zip` bundle.
#[derive(Debug, Clone)]
pub(crate) struct WebAsset {
    /// Leading-slash POSIX path (e.g. `/index.html`, `/assets/app.js`).
    pub web_path: String,
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

/// Collects all static assets from either a directory or a `.zip` archive.
pub(crate) fn collect_web_assets(path: &Path) -> Result<Vec<WebAsset>, PublishError> {
    if path.is_dir() {
        let mut assets = Vec::new();
        walk_dir(path, path, &mut assets)?;
        assets.sort_by(|a, b| a.web_path.cmp(&b.web_path));
        if assets.is_empty() {
            return Err(PublishError::General(format!(
                "Directory \"{}\" contains no files to deploy.",
                path.display()
            )));
        }
        return Ok(assets);
    }

    if path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        return collect_from_zip(path);
    }

    Err(PublishError::General(format!(
        "Web hosting publisher expects a build directory or `.zip` archive, not \"{}\".",
        path.display()
    )))
}

fn walk_dir(root: &Path, current: &Path, out: &mut Vec<WebAsset>) -> Result<(), PublishError> {
    let mut entries: Vec<PathBuf> = fs::read_dir(current)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort();

    for entry in entries {
        let file_type = fs::symlink_metadata(&entry)?.file_type();
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            walk_dir(root, &entry, out)?;
        } else if file_type.is_file() {
            let rel = entry.strip_prefix(root).map_err(|e| {
                PublishError::General(format!("Failed to compute relative asset path: {e}"))
            })?;
            let web_path = normalize_web_path(rel)?;
            let bytes = fs::read(&entry)?;
            let content_type = guess_content_type(&web_path);
            out.push(WebAsset {
                web_path,
                bytes,
                content_type,
            });
        }
    }
    Ok(())
}

fn collect_from_zip(zip_path: &Path) -> Result<Vec<WebAsset>, PublishError> {
    let file = File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| PublishError::General(format!("Failed to open zip archive: {e}")))?;
    let mut assets = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| PublishError::General(format!("Failed to read zip entry: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|e| PublishError::General(format!("Invalid zip entry name: {e}")))?
            .into_owned();
        if name.starts_with("__MACOSX/") {
            continue;
        }
        let web_path = sanitize_zip_web_path(&name)?;
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut bytes)?;
        let content_type = guess_content_type(&web_path);
        assets.push(WebAsset {
            web_path,
            bytes,
            content_type,
        });
    }
    assets.sort_by(|a, b| a.web_path.cmp(&b.web_path));
    if assets.is_empty() {
        return Err(PublishError::General(format!(
            "Zip archive \"{}\" contains no files to deploy.",
            zip_path.display()
        )));
    }
    Ok(assets)
}

fn normalize_web_path(rel: &Path) -> Result<String, PublishError> {
    let mut parts = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(os) => parts.push(os.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => {
                return Err(PublishError::General(format!(
                    "Unsafe relative asset path: {}",
                    rel.display()
                )));
            }
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

fn sanitize_zip_web_path(raw: &str) -> Result<String, PublishError> {
    if raw.contains('\\') || raw.starts_with('/') {
        return Err(PublishError::General(format!(
            "Unsafe zip entry path `{raw}`."
        )));
    }
    let mut parts = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(PublishError::General(format!(
                "Zip path traversal detected in entry `{raw}`."
            )));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(PublishError::General(format!(
            "Invalid empty zip entry path `{raw}`."
        )));
    }
    Ok(format!("/{}", parts.join("/")))
}

pub(crate) fn guess_content_type(web_path: &str) -> &'static str {
    let ext = web_path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    #[test]
    fn collects_directory_assets_with_leading_slash_paths() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        fs::write(dir.path().join("index.html"), b"<h1>hi</h1>").unwrap();
        fs::write(dir.path().join("assets").join("app.js"), b"console.log(1)").unwrap();

        let assets = collect_web_assets(dir.path()).unwrap();
        assert_eq!(assets.len(), 2);
        assert_eq!(assets[0].web_path, "/assets/app.js");
        assert_eq!(
            assets[0].content_type,
            "application/javascript; charset=utf-8"
        );
        assert_eq!(assets[1].web_path, "/index.html");
        assert_eq!(assets[1].content_type, "text/html; charset=utf-8");
    }

    #[test]
    fn rejects_zip_slip_entries() {
        let dir = tempdir().unwrap();
        let zip_path = dir.path().join("evil.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut zip = ZipWriter::new(file);
            zip.start_file("../escape.txt", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"evil").unwrap();
            zip.finish().unwrap();
        }
        let err = collect_web_assets(&zip_path).unwrap_err();
        assert!(err.to_string().contains("traversal"));
    }
}
