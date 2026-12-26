use anyhow::{Context as _, Result, anyhow};
use flate2::read::{GzDecoder, ZlibDecoder};
use plist::{Dictionary, Value as PlistValue};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use zip::ZipArchive;

/// Upper bound when reading metadata files (`Info.plist`, `PackageInfo`, `Distribution`).
const MAX_METADATA_BYTES: u64 = 16 * 1024 * 1024;
/// Upper bound for XAR Table of Contents size (compressed or uncompressed).
const MAX_XAR_TOC_BYTES: u64 = 64 * 1024 * 1024;
const XAR_MAGIC: &[u8; 4] = b"xar!";
const XAR_MIN_HEADER_SIZE: u16 = 28;

/// Build identity extracted from an `.ipa` or `.pkg` artifact before uploading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactIdentity {
    /// Marketing version (`CFBundleShortVersionString`).
    pub version: String,
    /// Build number (`CFBundleVersion`).
    pub build_number: String,
    /// App Store Connect platform (`IOS`, `MAC_OS`, `TV_OS`, `VISION_OS`), if known.
    pub platform: Option<String>,
}

/// Extracts `CFBundleShortVersionString` and `CFBundleVersion` from an `.ipa` or `.pkg`.
pub fn extract_artifact_identity(path: &Path) -> Result<ArtifactIdentity> {
    if !path.is_file() {
        return Err(anyhow!("artifact does not exist: {}", path.display()));
    }
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase());
    match ext.as_deref() {
        Some("ipa") => extract_ipa_identity(path),
        Some("pkg") => extract_pkg_identity(path),
        _ => Err(anyhow!(
            "unsupported artifact format for `{}`: expected `.ipa` or `.pkg`",
            path.display()
        )),
    }
}

/// Reads `Payload/<App>.app/Info.plist` inside an `.ipa` archive, mirroring
/// `crates/engine/src/analyzer/ios/bundle.rs`.
fn extract_ipa_identity(path: &Path) -> Result<ArtifactIdentity> {
    let file = File::open(path)
        .with_context(|| format!("failed to open IPA artifact: {}", path.display()))?;
    let mut archive = ZipArchive::new(file)
        .with_context(|| format!("failed to open IPA as zip archive: {}", path.display()))?;
    archive
        .validate_header_consistency()
        .with_context(|| format!("inconsistent ZIP headers in IPA: {}", path.display()))?;

    let mut plist_entry: Option<String> = None;
    for index in 0..archive.len() {
        let entry = archive
            .by_index_raw(index)
            .with_context(|| format!("failed to read IPA entry #{index}"))?;
        if !entry.is_file() {
            continue;
        }
        let name = entry
            .name()
            .with_context(|| format!("invalid IPA entry name at index #{index}"))?;
        let Some((bundle, rest)) = name.split_once(".app/") else {
            continue;
        };
        if rest == "Info.plist" && bundle.starts_with("Payload/") && !bundle[8..].contains('/') {
            let candidate = name.into_owned();
            if plist_entry
                .as_ref()
                .is_none_or(|current| candidate < *current)
            {
                plist_entry = Some(candidate);
            }
        }
    }

    let plist_path = plist_entry.ok_or_else(|| {
        anyhow!(
            "failed to find Payload/*.app/Info.plist inside IPA: {}",
            path.display()
        )
    })?;

    let mut entry = archive
        .by_name(&plist_path)
        .with_context(|| format!("failed to read {plist_path} inside IPA"))?;
    let mut bytes = Vec::with_capacity(entry.size().min(MAX_METADATA_BYTES) as usize);
    entry
        .by_ref()
        .take(MAX_METADATA_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("failed to decompress {plist_path} inside IPA"))?;
    if bytes.len() as u64 > MAX_METADATA_BYTES {
        return Err(anyhow!(
            "{plist_path} inside IPA exceeds {} bytes",
            MAX_METADATA_BYTES
        ));
    }

    let dict = PlistValue::from_reader(Cursor::new(&bytes))
        .with_context(|| format!("failed to parse {plist_path} inside IPA"))?
        .into_dictionary()
        .ok_or_else(|| anyhow!("{plist_path} root is not a dictionary"))?;

    let version = require_plist_text(&dict, "CFBundleShortVersionString")?;
    let build_number = require_plist_text(&dict, "CFBundleVersion")?;
    let platform = infer_ipa_platform(&dict);

    Ok(ArtifactIdentity {
        version,
        build_number,
        platform,
    })
}

fn plist_text(dict: &Dictionary, key: &str) -> Option<String> {
    let raw = match dict.get(key)? {
        PlistValue::String(value) => value.clone(),
        PlistValue::Integer(value) => value.to_string(),
        PlistValue::Real(value) => value.to_string(),
        PlistValue::Boolean(value) => value.to_string(),
        _ => return None,
    };
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn require_plist_text(dict: &Dictionary, key: &str) -> Result<String> {
    plist_text(dict, key).ok_or_else(|| anyhow!("missing or empty `{key}` in Info.plist"))
}

fn infer_ipa_platform(dict: &Dictionary) -> Option<String> {
    let platforms = dict.get("CFBundleSupportedPlatforms")?.as_array()?;
    for item in platforms {
        let Some(name) = item.as_string() else {
            continue;
        };
        match name {
            "iPhoneOS" | "iPhoneSimulator" => return Some("IOS".to_string()),
            "AppleTVOS" | "AppleTVSimulator" => return Some("TV_OS".to_string()),
            "XROS" | "XRSimulator" => return Some("VISION_OS".to_string()),
            "MacOSX" => return Some("MAC_OS".to_string()),
            _ => {}
        }
    }
    None
}

/// Reads `CFBundleShortVersionString` and `CFBundleVersion` from a macOS `.pkg`
/// (XAR archive) by inspecting `PackageInfo` and `Distribution` XML metadata.
fn extract_pkg_identity(path: &Path) -> Result<ArtifactIdentity> {
    let mut file = File::open(path)
        .with_context(|| format!("failed to open PKG artifact: {}", path.display()))?;
    let (heap_start, entries) = read_xar_toc(&mut file)
        .with_context(|| format!("failed to read PKG archive: {}", path.display()))?;

    let mut package_infos: Vec<&XarFileEntry> = entries
        .iter()
        .filter(|entry| entry.path == "PackageInfo" || entry.path.ends_with("/PackageInfo"))
        .collect();
    package_infos.sort_by(|left, right| {
        left.path
            .matches('/')
            .count()
            .cmp(&right.path.matches('/').count())
            .then_with(|| left.path.cmp(&right.path))
    });

    let mut all_candidates = Vec::new();
    let mut pkg_identifier: Option<String> = None;
    for entry in package_infos {
        let xml = read_xar_entry_text(&mut file, heap_start, entry)?;
        let (entry_pkg_id, mut candidates) =
            collect_pkg_bundle_candidates(&xml, all_candidates.len())?;
        if pkg_identifier.is_none() {
            pkg_identifier = entry_pkg_id;
        }
        all_candidates.append(&mut candidates);
    }
    if let Some(primary) = select_primary_pkg_bundle(all_candidates, pkg_identifier.as_deref()) {
        return Ok(ArtifactIdentity {
            version: primary.version,
            build_number: primary.build_number,
            platform: Some("MAC_OS".to_string()),
        });
    }

    if let Some(distribution) = entries.iter().find(|entry| entry.path == "Distribution") {
        let xml = read_xar_entry_text(&mut file, heap_start, distribution)?;
        if let Some((version, build_number)) = parse_pkg_bundle_versions(&xml)? {
            return Ok(ArtifactIdentity {
                version,
                build_number,
                platform: Some("MAC_OS".to_string()),
            });
        }
    }

    Err(anyhow!(
        "failed to extract CFBundleShortVersionString and CFBundleVersion from PKG: {}",
        path.display()
    ))
}

#[derive(Debug, Clone)]
struct XarFileEntry {
    path: String,
    offset: u64,
    length: u64,
    encoding: Option<String>,
}

#[derive(Debug, Default)]
struct XarNode {
    name: String,
    kind: String,
    offset: Option<u64>,
    length: Option<u64>,
    encoding: Option<String>,
    children: Vec<XarNode>,
}

fn read_xar_toc(file: &mut File) -> Result<(u64, Vec<XarFileEntry>)> {
    let mut header = [0u8; 28];
    file.read_exact(&mut header)
        .context("PKG file is too short to contain a XAR header")?;
    if &header[0..4] != XAR_MAGIC {
        return Err(anyhow!(
            "not a valid PKG/XAR archive (missing `xar!` magic)"
        ));
    }

    let header_size = u16::from_be_bytes([header[4], header[5]]);
    if header_size < XAR_MIN_HEADER_SIZE {
        return Err(anyhow!("invalid XAR header size: {header_size}"));
    }
    let toc_compressed_len = u64::from_be_bytes(header[8..16].try_into().unwrap());
    let toc_uncompressed_len = u64::from_be_bytes(header[16..24].try_into().unwrap());
    if toc_compressed_len > MAX_XAR_TOC_BYTES || toc_uncompressed_len > MAX_XAR_TOC_BYTES {
        return Err(anyhow!(
            "XAR table of contents exceeds maximum supported size"
        ));
    }

    file.seek(SeekFrom::Start(u64::from(header_size)))
        .context("failed to seek to XAR table of contents")?;
    let mut compressed_toc = vec![0u8; toc_compressed_len as usize];
    file.read_exact(&mut compressed_toc)
        .context("failed to read XAR table of contents")?;

    let mut toc_bytes = Vec::with_capacity(toc_uncompressed_len.min(MAX_XAR_TOC_BYTES) as usize);
    ZlibDecoder::new(Cursor::new(&compressed_toc))
        .take(MAX_XAR_TOC_BYTES + 1)
        .read_to_end(&mut toc_bytes)
        .context("failed to decompress XAR table of contents")?;
    if toc_bytes.len() as u64 > MAX_XAR_TOC_BYTES {
        return Err(anyhow!(
            "decompressed XAR table of contents exceeds maximum supported size"
        ));
    }

    let toc_xml =
        String::from_utf8(toc_bytes).context("XAR table of contents is not valid UTF-8")?;
    let entries = parse_xar_toc_xml(&toc_xml)?;
    let heap_start = u64::from(header_size)
        .checked_add(toc_compressed_len)
        .ok_or_else(|| anyhow!("XAR heap offset overflow"))?;
    Ok((heap_start, entries))
}

fn parse_xar_toc_xml(xml: &str) -> Result<Vec<XarFileEntry>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut roots: Vec<XarNode> = Vec::new();
    let mut file_stack: Vec<XarNode> = Vec::new();
    let mut tag_stack: Vec<Vec<u8>> = Vec::new();

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = e.name().as_ref().to_vec();
                if name.as_slice() == b"file" {
                    file_stack.push(XarNode::default());
                } else if name.as_slice() == b"encoding"
                    && ends_with_tags(&tag_stack, &[b"file", b"data"])
                    && let Some(style) = read_xml_attr(&reader, &e, b"style")?
                    && let Some(node) = file_stack.last_mut()
                {
                    node.encoding = Some(style);
                }
                tag_stack.push(name);
            }
            Ok(Event::Empty(e)) => {
                if e.name().as_ref() == b"encoding"
                    && ends_with_tags(&tag_stack, &[b"file", b"data"])
                    && let Some(style) = read_xml_attr(&reader, &e, b"style")?
                    && let Some(node) = file_stack.last_mut()
                {
                    node.encoding = Some(style);
                }
            }
            Ok(Event::Text(e)) => {
                if let Some(node) = file_stack.last_mut() {
                    let raw = String::from_utf8_lossy(e.as_ref());
                    let text = quick_xml::escape::unescape(&raw)
                        .map(|value| value.into_owned())
                        .unwrap_or_else(|_| raw.into_owned());
                    if ends_with_tags(&tag_stack, &[b"file", b"name"]) {
                        node.name.push_str(&text);
                    } else if ends_with_tags(&tag_stack, &[b"file", b"type"]) {
                        node.kind.push_str(&text);
                    } else if ends_with_tags(&tag_stack, &[b"file", b"data", b"offset"]) {
                        if let Ok(val) = text.trim().parse::<u64>() {
                            node.offset = Some(val);
                        }
                    } else if ends_with_tags(&tag_stack, &[b"file", b"data", b"length"])
                        && let Ok(val) = text.trim().parse::<u64>()
                    {
                        node.length = Some(val);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let popped = tag_stack.pop();
                if (popped.as_deref() == Some(b"file".as_slice()) || e.name().as_ref() == b"file")
                    && let Some(node) = file_stack.pop()
                {
                    if let Some(parent) = file_stack.last_mut() {
                        parent.children.push(node);
                    } else {
                        roots.push(node);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(anyhow!("failed to parse XAR TOC XML: {err}")),
            _ => {}
        }
        buf.clear();
    }

    let mut entries = Vec::new();
    flatten_xar_nodes(&roots, "", &mut entries);
    Ok(entries)
}

fn ends_with_tags(stack: &[Vec<u8>], suffix: &[&[u8]]) -> bool {
    if stack.len() < suffix.len() {
        return false;
    }
    stack[stack.len() - suffix.len()..]
        .iter()
        .zip(suffix.iter())
        .all(|(actual, expected)| actual.as_slice() == *expected)
}

fn flatten_xar_nodes(nodes: &[XarNode], prefix: &str, out: &mut Vec<XarFileEntry>) {
    for node in nodes {
        let path = if prefix.is_empty() {
            node.name.clone()
        } else {
            format!("{prefix}/{}", node.name)
        };
        if node.kind == "file"
            && let (Some(offset), Some(length)) = (node.offset, node.length)
        {
            out.push(XarFileEntry {
                path: path.clone(),
                offset,
                length,
                encoding: node.encoding.clone(),
            });
        }
        if !node.children.is_empty() {
            flatten_xar_nodes(&node.children, &path, out);
        }
    }
}

fn read_xar_entry_text(file: &mut File, heap_start: u64, entry: &XarFileEntry) -> Result<String> {
    if entry.length > MAX_METADATA_BYTES {
        return Err(anyhow!(
            "XAR entry `{}` exceeds {} bytes",
            entry.path,
            MAX_METADATA_BYTES
        ));
    }
    let pos = heap_start
        .checked_add(entry.offset)
        .ok_or_else(|| anyhow!("XAR entry offset overflow for `{}`", entry.path))?;
    file.seek(SeekFrom::Start(pos))
        .with_context(|| format!("failed to seek to XAR entry `{}`", entry.path))?;
    let mut raw = vec![0u8; entry.length as usize];
    file.read_exact(&mut raw)
        .with_context(|| format!("failed to read XAR entry `{}`", entry.path))?;

    let decoded = match entry.encoding.as_deref() {
        None | Some("application/octet-stream") => raw,
        Some("application/x-gzip") => {
            let mut out = Vec::new();
            if raw.starts_with(&[0x1f, 0x8b]) {
                GzDecoder::new(Cursor::new(&raw))
                    .take(MAX_METADATA_BYTES + 1)
                    .read_to_end(&mut out)
                    .with_context(|| format!("failed to gunzip XAR entry `{}`", entry.path))?;
            } else {
                ZlibDecoder::new(Cursor::new(&raw))
                    .take(MAX_METADATA_BYTES + 1)
                    .read_to_end(&mut out)
                    .with_context(|| format!("failed to inflate XAR entry `{}`", entry.path))?;
            }
            if out.len() as u64 > MAX_METADATA_BYTES {
                return Err(anyhow!(
                    "decompressed XAR entry `{}` exceeds {} bytes",
                    entry.path,
                    MAX_METADATA_BYTES
                ));
            }
            out
        }
        Some(other) => {
            return Err(anyhow!(
                "unsupported XAR encoding `{other}` for `{}`",
                entry.path
            ));
        }
    };

    String::from_utf8(decoded)
        .with_context(|| format!("XAR entry `{}` is not valid UTF-8", entry.path))
}

#[derive(Debug, Clone)]
struct PkgBundleCandidate {
    path: String,
    id: Option<String>,
    version: String,
    build_number: String,
    order: usize,
}

fn parse_pkg_bundle_versions(xml: &str) -> Result<Option<(String, String)>> {
    let (pkg_identifier, candidates) = collect_pkg_bundle_candidates(xml, 0)?;
    Ok(
        select_primary_pkg_bundle(candidates, pkg_identifier.as_deref())
            .map(|candidate| (candidate.version, candidate.build_number)),
    )
}

fn collect_pkg_bundle_candidates(
    xml: &str,
    start_order: usize,
) -> Result<(Option<String>, Vec<PkgBundleCandidate>)> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut pkg_identifier: Option<String> = None;
    let mut candidates = Vec::new();
    let mut order = start_order;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => match e.name().as_ref() {
                b"pkg-info" => {
                    pkg_identifier = read_xml_attr(&reader, &e, b"identifier")?
                        .filter(|value| !value.trim().is_empty());
                }
                b"bundle" => {
                    let version = read_xml_attr(&reader, &e, b"CFBundleShortVersionString")?
                        .map(|v| v.trim().to_string())
                        .filter(|v| !v.is_empty());
                    let build_number = read_xml_attr(&reader, &e, b"CFBundleVersion")?
                        .map(|v| v.trim().to_string())
                        .filter(|v| !v.is_empty());
                    if let (Some(version), Some(build_number)) = (version, build_number) {
                        let path = read_xml_attr(&reader, &e, b"path")?.unwrap_or_default();
                        let id = read_xml_attr(&reader, &e, b"id")?
                            .map(|v| v.trim().to_string())
                            .filter(|v| !v.is_empty());
                        candidates.push(PkgBundleCandidate {
                            path,
                            id,
                            version,
                            build_number,
                            order,
                        });
                        order += 1;
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(err) => return Err(anyhow!("failed to parse PKG XML metadata: {err}")),
            _ => {}
        }
        buf.clear();
    }

    Ok((pkg_identifier, candidates))
}

fn select_primary_pkg_bundle(
    mut candidates: Vec<PkgBundleCandidate>,
    pkg_identifier: Option<&str>,
) -> Option<PkgBundleCandidate> {
    if candidates.is_empty() {
        return None;
    }

    candidates.sort_by(|left, right| {
        bundle_priority_key(left, pkg_identifier).cmp(&bundle_priority_key(right, pkg_identifier))
    });
    candidates.into_iter().next()
}

fn bundle_priority_key(
    candidate: &PkgBundleCandidate,
    pkg_identifier: Option<&str>,
) -> (u8, u8, usize, usize) {
    let normalized = candidate
        .path
        .trim()
        .trim_start_matches("./")
        .trim_start_matches('/');
    let is_app = normalized.ends_with(".app");
    let is_nested_in_app = normalized
        .strip_suffix(".app")
        .is_some_and(|prefix| prefix.contains(".app/"));
    let kind_rank = if is_app && !is_nested_in_app {
        0
    } else if is_app {
        1
    } else {
        2
    };
    let id_rank = match (pkg_identifier, candidate.id.as_deref()) {
        (Some(expected), Some(actual)) if expected == actual => 0,
        _ => 1,
    };
    let depth = normalized.matches('/').count();
    (kind_rank, id_rank, depth, candidate.order)
}

fn read_xml_attr(
    reader: &Reader<&[u8]>,
    event: &BytesStart<'_>,
    key: &[u8],
) -> Result<Option<String>> {
    for attr in event.attributes().with_checks(false) {
        let attr = attr.map_err(|err| anyhow!("invalid XML attribute: {err}"))?;
        if attr.key.as_ref() == key {
            let value = attr
                .decode_and_unescape_value(reader.decoder())
                .map_err(|err| anyhow!("failed to decode XML attribute: {err}"))?;
            return Ok(Some(value.into_owned()));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::{GzEncoder, ZlibEncoder};
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn write_ipa(path: &Path, files: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        for (name, content) in files {
            writer.start_file(*name, options).unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap();
    }

    enum TestXarEntry<'a> {
        File {
            name: &'a str,
            content: &'a [u8],
            encoding: &'a str,
        },
        Dir {
            name: &'a str,
            children: Vec<TestXarEntry<'a>>,
        },
    }

    fn write_xar(path: &Path, entries: &[TestXarEntry<'_>]) {
        let mut heap = Vec::new();
        let mut next_id = 1usize;
        let mut toc_files = String::new();
        append_xar_entries(entries, &mut heap, &mut next_id, &mut toc_files);

        let toc_xml =
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><xar><toc>{toc_files}</toc></xar>");
        let mut toc_encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        toc_encoder.write_all(toc_xml.as_bytes()).unwrap();
        let compressed_toc = toc_encoder.finish().unwrap();

        let mut out = Vec::new();
        out.extend_from_slice(XAR_MAGIC);
        out.extend_from_slice(&28u16.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&(compressed_toc.len() as u64).to_be_bytes());
        out.extend_from_slice(&(toc_xml.len() as u64).to_be_bytes());
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(&compressed_toc);
        out.extend_from_slice(&heap);
        std::fs::write(path, out).unwrap();
    }

    fn append_xar_entries(
        entries: &[TestXarEntry<'_>],
        heap: &mut Vec<u8>,
        next_id: &mut usize,
        xml: &mut String,
    ) {
        for entry in entries {
            let id = *next_id;
            *next_id += 1;
            match entry {
                TestXarEntry::File {
                    name,
                    content,
                    encoding,
                } => {
                    let encoded = match *encoding {
                        "application/octet-stream" => content.to_vec(),
                        "application/x-gzip" => {
                            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
                            encoder.write_all(content).unwrap();
                            encoder.finish().unwrap()
                        }
                        "gzip-raw" => {
                            let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
                            encoder.write_all(content).unwrap();
                            encoder.finish().unwrap()
                        }
                        other => panic!("unsupported test encoding {other}"),
                    };
                    let style = if *encoding == "gzip-raw" {
                        "application/x-gzip"
                    } else {
                        encoding
                    };
                    let offset = heap.len();
                    let length = encoded.len();
                    heap.extend_from_slice(&encoded);
                    xml.push_str(&format!(
                        "<file id=\"{id}\"><name>{name}</name><type>file</type><data><offset>{offset}</offset><size>{}</size><length>{length}</length><encoding style=\"{style}\"/></data></file>",
                        content.len()
                    ));
                }
                TestXarEntry::Dir { name, children } => {
                    xml.push_str(&format!(
                        "<file id=\"{id}\"><name>{name}</name><type>directory</type>"
                    ));
                    append_xar_entries(children, heap, next_id, xml);
                    xml.push_str("</file>");
                }
            }
        }
    }

    #[test]
    fn extracts_version_and_build_from_ipa_xml_plist() {
        let dir = tempfile::tempdir().unwrap();
        let ipa = dir.path().join("MyApp.ipa");
        let plist = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key>
    <string>com.example.myapp</string>
    <key>CFBundleShortVersionString</key>
    <string>2.4.0</string>
    <key>CFBundleVersion</key>
    <string>128</string>
    <key>CFBundleSupportedPlatforms</key>
    <array>
        <string>iPhoneOS</string>
    </array>
</dict>
</plist>"#;
        let extension_plist = br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
    <key>CFBundleShortVersionString</key><string>9.9.9</string>
    <key>CFBundleVersion</key><string>999</string>
</dict></plist>"#;

        write_ipa(
            &ipa,
            &[
                (
                    "Payload/MyApp.app/PlugIns/Widget.appex/Info.plist",
                    extension_plist,
                ),
                (
                    "Payload/MyApp.app/Watch/WatchApp.app/Info.plist",
                    extension_plist,
                ),
                ("Payload/MyApp.app/Info.plist", plist),
            ],
        );

        let identity = extract_artifact_identity(&ipa).unwrap();
        assert_eq!(
            identity,
            ArtifactIdentity {
                version: "2.4.0".to_string(),
                build_number: "128".to_string(),
                platform: Some("IOS".to_string()),
            }
        );
    }

    #[test]
    fn extracts_version_and_build_from_ipa_binary_plist() {
        let dir = tempfile::tempdir().unwrap();
        let ipa = dir.path().join("Binary.ipa");

        let mut dict = Dictionary::new();
        dict.insert(
            "CFBundleShortVersionString".to_string(),
            PlistValue::String("1.0.3".to_string()),
        );
        dict.insert(
            "CFBundleVersion".to_string(),
            PlistValue::Integer(42.into()),
        );
        let mut bytes = Vec::new();
        PlistValue::Dictionary(dict)
            .to_writer_binary(&mut bytes)
            .unwrap();

        write_ipa(&ipa, &[("Payload/Demo.app/Info.plist", &bytes)]);

        let identity = extract_artifact_identity(&ipa).unwrap();
        assert_eq!(
            identity,
            ArtifactIdentity {
                version: "1.0.3".to_string(),
                build_number: "42".to_string(),
                platform: None,
            }
        );
    }

    #[test]
    fn rejects_ipa_missing_bundle_version() {
        let dir = tempfile::tempdir().unwrap();
        let ipa = dir.path().join("Missing.ipa");
        let plist = br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
    <key>CFBundleShortVersionString</key><string>1.0.0</string>
</dict></plist>"#;
        write_ipa(&ipa, &[("Payload/MyApp.app/Info.plist", plist)]);

        let err = extract_artifact_identity(&ipa).unwrap_err().to_string();
        assert!(err.contains("CFBundleVersion"), "{err}");
    }

    #[test]
    fn extracts_version_and_build_from_product_pkg_package_info() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("MyApp.pkg");
        let package_info = br#"<?xml version="1.0" encoding="utf-8"?>
<pkg-info format-version="2" identifier="com.example.myapp" version="3.1.0" auth="root">
    <bundle path="./MyApp.app/Contents/Frameworks/Foo.framework" id="com.example.foo" CFBundleShortVersionString="0.1.0" CFBundleVersion="1"/>
    <bundle path="./MyApp.app/Contents/Library/LoginItems/Helper.app" id="com.example.helper" CFBundleShortVersionString="1.0.0" CFBundleVersion="2"/>
    <bundle path="./MyApp.app" id="com.example.myapp" CFBundleShortVersionString="3.1.0" CFBundleVersion="55"/>
</pkg-info>"#;
        let distribution = br#"<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <pkg-ref id="com.example.myapp" version="3.1.0">#MyApp.pkg</pkg-ref>
</installer-gui-script>"#;

        write_xar(
            &pkg,
            &[
                TestXarEntry::File {
                    name: "Distribution",
                    content: distribution,
                    encoding: "application/x-gzip",
                },
                TestXarEntry::Dir {
                    name: "MyApp.pkg",
                    children: vec![TestXarEntry::File {
                        name: "PackageInfo",
                        content: package_info,
                        encoding: "application/x-gzip",
                    }],
                },
            ],
        );

        let identity = extract_artifact_identity(&pkg).unwrap();
        assert_eq!(
            identity,
            ArtifactIdentity {
                version: "3.1.0".to_string(),
                build_number: "55".to_string(),
                platform: Some("MAC_OS".to_string()),
            }
        );
    }

    #[test]
    fn extracts_version_and_build_from_component_pkg_and_distribution_fallback() {
        let dir = tempfile::tempdir().unwrap();

        let component_pkg = dir.path().join("Component.pkg");
        let package_info = br#"<?xml version="1.0" encoding="utf-8"?>
<pkg-info format-version="2" identifier="com.example.comp" version="1.5.0">
    <bundle path="./Component.app" id="com.example.comp" CFBundleShortVersionString="1.5.0" CFBundleVersion="19"/>
</pkg-info>"#;
        write_xar(
            &component_pkg,
            &[TestXarEntry::File {
                name: "PackageInfo",
                content: package_info,
                encoding: "application/octet-stream",
            }],
        );
        let identity = extract_artifact_identity(&component_pkg).unwrap();
        assert_eq!(identity.version, "1.5.0");
        assert_eq!(identity.build_number, "19");
        assert_eq!(identity.platform.as_deref(), Some("MAC_OS"));

        let dist_only_pkg = dir.path().join("DistOnly.pkg");
        let distribution = br#"<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <pkg-ref id="com.example.dist">
        <bundle-version>
            <bundle CFBundleShortVersionString="2.0.1" CFBundleVersion="77" id="com.example.dist" path="DistApp.app"/>
        </bundle-version>
    </pkg-ref>
</installer-gui-script>"#;
        write_xar(
            &dist_only_pkg,
            &[TestXarEntry::File {
                name: "Distribution",
                content: distribution,
                encoding: "gzip-raw",
            }],
        );
        let identity = extract_artifact_identity(&dist_only_pkg).unwrap();
        assert_eq!(identity.version, "2.0.1");
        assert_eq!(identity.build_number, "77");
        assert_eq!(identity.platform.as_deref(), Some("MAC_OS"));
    }

    #[test]
    fn xar_toc_ignores_extended_attribute_name_and_offsets() {
        let toc = r#"<?xml version="1.0" encoding="UTF-8"?>
<xar><toc>
  <file id="1">
    <name>MyApp.pkg</name>
    <type>directory</type>
    <ea id="10"><name>com.apple.quarantine</name><offset>999</offset><length>10</length></ea>
    <file id="2">
      <name>PackageInfo</name>
      <type>file</type>
      <ea id="11"><name>com.apple.FinderInfo</name><offset>888</offset><length>32</length></ea>
      <data>
        <offset>0</offset>
        <length>123</length>
        <encoding style="application/x-gzip"/>
      </data>
    </file>
  </file>
</toc></xar>"#;

        let entries = parse_xar_toc_xml(toc).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "MyApp.pkg/PackageInfo");
        assert_eq!(entries[0].offset, 0);
        assert_eq!(entries[0].length, 123);
        assert_eq!(entries[0].encoding.as_deref(), Some("application/x-gzip"));
    }

    #[test]
    fn rejects_invalid_pkg_and_unsupported_extension() {
        let dir = tempfile::tempdir().unwrap();
        let bad_pkg = dir.path().join("Broken.pkg");
        std::fs::write(&bad_pkg, b"not a xar archive").unwrap();
        let err = extract_artifact_identity(&bad_pkg).unwrap_err().to_string();
        assert!(err.contains("failed to read PKG archive"), "{err}");

        let dmg = dir.path().join("App.dmg");
        std::fs::write(&dmg, b"dmg").unwrap();
        let err = extract_artifact_identity(&dmg).unwrap_err().to_string();
        assert!(err.contains("unsupported artifact format"), "{err}");
    }
}
