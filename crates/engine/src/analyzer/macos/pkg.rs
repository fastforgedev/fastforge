use crate::analyzer::{artifact_fields, command, der_util, json_util, xml_util};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use fastforge_core::{AnalyzeConfig, AnalyzeError, AnalyzeResult, AppAnalyzer};
use flate2::read::{GzDecoder, ZlibDecoder};
use serde_json::{Map, Value, json};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const XAR_MAGIC: [u8; 4] = *b"xar!";
const MAX_TOC_BYTES: u64 = 16 * 1024 * 1024;
const MAX_METADATA_ENTRY_BYTES: u64 = 4 * 1024 * 1024;
const LARGEST_ENTRY_LIMIT: usize = 10;

pub struct MacOSPkgAnalyzer;

impl AppAnalyzer for MacOSPkgAnalyzer {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        "macos-pkg"
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_analyze(&self, config: &AnalyzeConfig) -> Result<AnalyzeResult, AnalyzeError> {
        let pkg_path = Path::new(&config.path);
        if !pkg_path.is_file() {
            return Err(AnalyzeError::NotFound(format!(
                "macOS installer package not found: {}",
                config.path
            )));
        }

        let xar = parse_xar(pkg_path)?;

        let distribution_entry = xar
            .files
            .iter()
            .find(|entry| entry.path.eq_ignore_ascii_case("Distribution"))
            .cloned();
        let distribution = distribution_entry
            .as_ref()
            .and_then(|entry| read_xar_text(pkg_path, xar.heap_offset, entry))
            .and_then(|xml| parse_distribution(&xml));

        let mut package_infos = Vec::new();
        for entry in &xar.files {
            let file_name = entry.path.rsplit('/').next().unwrap_or(&entry.path);
            if file_name == "PackageInfo"
                && let Some(xml) = read_xar_text(pkg_path, xar.heap_offset, entry)
                && let Some(info) = parse_package_info(&entry.path, &xml)
            {
                package_infos.push(info);
            }
        }

        let primary_info = package_infos.first();
        let primary_dist_ref = distribution.as_ref().and_then(|dist| dist.pkg_refs.first());

        let identifier = primary_info
            .and_then(|info| info.identifier.clone())
            .or_else(|| primary_dist_ref.and_then(|r| r.id.clone()));

        let primary_bundle = primary_info.and_then(|info| info.bundles.first());
        let stem = pkg_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned());
        let name = distribution
            .as_ref()
            .and_then(|dist| dist.title.clone())
            .or_else(|| {
                primary_bundle
                    .and_then(|b| b.path.as_deref())
                    .map(|p| {
                        p.trim_end_matches('/')
                            .rsplit('/')
                            .next()
                            .unwrap_or(p)
                            .trim_end_matches(".app")
                            .to_string()
                    })
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| identifier.clone())
            .or(stem);

        let version = primary_bundle
            .and_then(|b| b.short_version.clone())
            .or_else(|| primary_info.and_then(|info| info.version.clone()))
            .or_else(|| primary_dist_ref.and_then(|r| r.version.clone()));
        let build_number = primary_bundle.and_then(|b| b.bundle_version.clone());
        let min_os_version = distribution
            .as_ref()
            .and_then(|dist| dist.min_os_version.clone());

        let mut pkg_meta = Map::new();
        pkg_meta.insert(
            "archiveType".to_string(),
            Value::String(
                if distribution.is_some() {
                    "product"
                } else {
                    "component"
                }
                .to_string(),
            ),
        );
        if let Some(info) = primary_info {
            json_util::insert_text(
                &mut pkg_meta,
                "installLocation",
                info.install_location.clone(),
            );
            json_util::insert_text(&mut pkg_meta, "auth", info.auth.clone());
            json_util::insert_flag(&mut pkg_meta, "relocatable", info.relocatable);
            json_util::insert_number(&mut pkg_meta, "numberOfFiles", info.number_of_files);
            json_util::insert_number(&mut pkg_meta, "installKBytes", info.install_kbytes);
            if !info.scripts.is_empty() {
                pkg_meta.insert("hasScripts".to_string(), Value::Bool(true));
                json_util::insert_text_array(&mut pkg_meta, "scripts", Some(info.scripts.clone()));
            }
        }
        if let Some(dist) = distribution {
            json_util::insert_object(&mut pkg_meta, "domains", dist.domains);
            if !dist.pkg_refs.is_empty() {
                let refs: Vec<Value> = dist
                    .pkg_refs
                    .into_iter()
                    .map(|r| {
                        let mut item = Map::new();
                        json_util::insert_text(&mut item, "id", r.id);
                        json_util::insert_text(&mut item, "version", r.version);
                        json_util::insert_number(&mut item, "installKBytes", r.install_kbytes);
                        Value::Object(item)
                    })
                    .collect();
                json_util::insert_array(&mut pkg_meta, "packageRefs", refs);
            }
        }
        if !package_infos.is_empty() {
            let components: Vec<Value> = package_infos
                .into_iter()
                .map(|info| {
                    let mut item = Map::new();
                    json_util::insert_text(&mut item, "path", Some(info.source_path));
                    json_util::insert_text(&mut item, "identifier", info.identifier);
                    json_util::insert_text(&mut item, "version", info.version);
                    json_util::insert_text(&mut item, "installLocation", info.install_location);
                    json_util::insert_number(&mut item, "numberOfFiles", info.number_of_files);
                    json_util::insert_number(&mut item, "installKBytes", info.install_kbytes);
                    let bundles: Vec<Value> = info
                        .bundles
                        .into_iter()
                        .map(|b| {
                            let mut bm = Map::new();
                            json_util::insert_text(&mut bm, "id", b.id);
                            json_util::insert_text(&mut bm, "path", b.path);
                            json_util::insert_text(&mut bm, "version", b.short_version);
                            json_util::insert_text(&mut bm, "buildNumber", b.bundle_version);
                            Value::Object(bm)
                        })
                        .collect();
                    json_util::insert_array(&mut item, "bundles", bundles);
                    Value::Object(item)
                })
                .collect();
            json_util::insert_array(&mut pkg_meta, "components", components);
        }

        let code_signature = inspect_signature(pkg_path, &xar.signature);
        let contents = summarize_xar(&xar.files);

        let mut data = Map::new();
        data.insert("platform".to_string(), Value::String("macos".to_string()));
        data.insert("format".to_string(), Value::String("pkg".to_string()));
        json_util::insert_text(&mut data, "identifier", identifier);
        json_util::insert_text(&mut data, "name", name);
        json_util::insert_text(&mut data, "version", version);
        json_util::insert_text(&mut data, "buildNumber", build_number);
        data.append(&mut artifact_fields(pkg_path));
        json_util::insert_text(&mut data, "minOSVersion", min_os_version);
        json_util::insert_object(&mut data, "pkg", pkg_meta);
        json_util::insert_object(&mut data, "contents", contents);
        json_util::insert_object(&mut data, "codeSignature", code_signature);

        log::info!("macOS PKG analysis completed for {}", config.path);
        Ok(AnalyzeResult::new(true, Value::Object(data)))
    }
}

#[derive(Clone)]
struct XarFile {
    path: String,
    offset: u64,
    length: u64,
    size: u64,
    encoding: Option<String>,
}

struct XarSignature {
    present: bool,
    style: Option<String>,
    authorities: Vec<String>,
}

struct XarArchive {
    heap_offset: u64,
    files: Vec<XarFile>,
    signature: XarSignature,
}

fn parse_xar(path: &Path) -> Result<XarArchive, AnalyzeError> {
    let mut file = File::open(path).map_err(AnalyzeError::Io)?;
    let file_len = file.metadata().map_err(AnalyzeError::Io)?.len();
    if file_len < 28 {
        return Err(AnalyzeError::Parse(
            "Not a valid macOS .pkg (file smaller than XAR header)".to_string(),
        ));
    }

    let mut header = [0u8; 28];
    file.read_exact(&mut header).map_err(AnalyzeError::Io)?;
    if header[0..4] != XAR_MAGIC {
        return Err(AnalyzeError::Parse(
            "Not a valid macOS .pkg (missing XAR magic)".to_string(),
        ));
    }
    let header_size = u16::from_be_bytes([header[4], header[5]]) as u64;
    let toc_len_compressed = u64::from_be_bytes([
        header[8], header[9], header[10], header[11], header[12], header[13], header[14],
        header[15],
    ]);
    let toc_len_uncompressed = u64::from_be_bytes([
        header[16], header[17], header[18], header[19], header[20], header[21], header[22],
        header[23],
    ]);

    if header_size < 28
        || toc_len_compressed == 0
        || toc_len_compressed > MAX_TOC_BYTES
        || toc_len_uncompressed > MAX_TOC_BYTES
        || header_size.saturating_add(toc_len_compressed) > file_len
    {
        return Err(AnalyzeError::Parse(
            "Invalid XAR TOC header in macOS .pkg".to_string(),
        ));
    }

    file.seek(SeekFrom::Start(header_size))
        .map_err(AnalyzeError::Io)?;
    let mut compressed_toc = vec![0u8; toc_len_compressed as usize];
    file.read_exact(&mut compressed_toc)
        .map_err(AnalyzeError::Io)?;

    let decoder = ZlibDecoder::new(compressed_toc.as_slice());
    let mut toc_xml = String::new();
    decoder
        .take(MAX_TOC_BYTES)
        .read_to_string(&mut toc_xml)
        .map_err(|e| AnalyzeError::Parse(format!("Failed to decompress XAR TOC: {}", e)))?;

    let root = xml_util::parse(&toc_xml)
        .ok_or_else(|| AnalyzeError::Parse("Failed to parse XAR TOC XML".to_string()))?;
    let toc = root
        .find_first("toc")
        .ok_or_else(|| AnalyzeError::Parse("Missing <toc> element in XAR header".to_string()))?;

    let mut files = Vec::new();
    for node in toc.children_named("file") {
        collect_xar_files(node, "", &mut files);
    }

    let signature = parse_xar_signature(toc);

    Ok(XarArchive {
        heap_offset: header_size + toc_len_compressed,
        files,
        signature,
    })
}

fn collect_xar_files(node: &xml_util::XmlNode, prefix: &str, out: &mut Vec<XarFile>) {
    let Some(name) = node.child_text("name") else {
        return;
    };
    let path = if prefix.is_empty() {
        name
    } else {
        format!("{}/{}", prefix, name)
    };
    let kind = node.child_text("type");
    if kind.as_deref() == Some("directory") {
        for child in node.children_named("file") {
            collect_xar_files(child, &path, out);
        }
        return;
    }

    if let Some(data) = node.child("data") {
        let offset = data
            .child_text("offset")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let length = data
            .child_text("length")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let size = data
            .child_text("size")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(length);
        let encoding = data
            .child("encoding")
            .and_then(|enc| enc.attr("style"))
            .map(str::to_string);
        out.push(XarFile {
            path,
            offset,
            length,
            size,
            encoding,
        });
    }
}

fn parse_xar_signature(toc: &xml_util::XmlNode) -> XarSignature {
    let sig_node = toc.child("x-signature").or_else(|| toc.child("signature"));
    let Some(sig_node) = sig_node else {
        return XarSignature {
            present: false,
            style: None,
            authorities: Vec::new(),
        };
    };

    let style = sig_node.attr("style").map(str::to_string);
    let mut cert_nodes = Vec::new();
    sig_node.find_all("X509Certificate", &mut cert_nodes);

    let mut authorities = Vec::new();
    for cert_node in cert_nodes {
        let cleaned: String = cert_node
            .text
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        if let Ok(der) = BASE64.decode(cleaned.as_bytes()) {
            for cn in der_util::extract_common_names(&der) {
                if !authorities.iter().any(|existing| existing == &cn) {
                    authorities.push(cn);
                }
            }
        }
    }

    XarSignature {
        present: true,
        style,
        authorities,
    }
}

fn read_xar_text(pkg_path: &Path, heap_offset: u64, entry: &XarFile) -> Option<String> {
    if entry.length == 0 || entry.length > MAX_METADATA_ENTRY_BYTES {
        return None;
    }
    let mut file = File::open(pkg_path).ok()?;
    file.seek(SeekFrom::Start(heap_offset.checked_add(entry.offset)?))
        .ok()?;
    let mut raw = vec![0u8; entry.length as usize];
    file.read_exact(&mut raw).ok()?;

    let decoded = match entry.encoding.as_deref() {
        Some("application/x-gzip") => {
            let mut out = Vec::new();
            if ZlibDecoder::new(raw.as_slice())
                .take(MAX_METADATA_ENTRY_BYTES)
                .read_to_end(&mut out)
                .is_ok()
                && !out.is_empty()
            {
                out
            } else {
                out.clear();
                GzDecoder::new(raw.as_slice())
                    .take(MAX_METADATA_ENTRY_BYTES)
                    .read_to_end(&mut out)
                    .ok()?;
                out
            }
        }
        _ => raw,
    };

    String::from_utf8(decoded).ok()
}

struct DistributionInfo {
    title: Option<String>,
    min_os_version: Option<String>,
    domains: Map<String, Value>,
    pkg_refs: Vec<PkgRef>,
}

struct PkgRef {
    id: Option<String>,
    version: Option<String>,
    install_kbytes: Option<u64>,
}

fn parse_distribution(xml: &str) -> Option<DistributionInfo> {
    let root = xml_util::parse(xml)?;
    let title = root
        .find_first("title")
        .and_then(xml_util::XmlNode::trimmed_text);
    let min_os_version = root
        .find_first("os-version")
        .and_then(|node| node.attr("min"))
        .map(str::to_string);

    let mut domains = Map::new();
    if let Some(node) = root.find_first("domains") {
        for (attr, key) in [
            ("enable_anywhere", "anywhere"),
            ("enable_currentUserHome", "currentUserHome"),
            ("enable_localSystem", "localSystem"),
        ] {
            if let Some(val) = node.attr(attr) {
                domains.insert(
                    key.to_string(),
                    Value::Bool(val.eq_ignore_ascii_case("true")),
                );
            }
        }
    }

    let mut pkg_ref_nodes = Vec::new();
    root.find_all("pkg-ref", &mut pkg_ref_nodes);
    let mut pkg_refs: Vec<PkgRef> = Vec::new();
    for node in pkg_ref_nodes {
        let id = node.attr("id").map(str::to_string);
        let version = node.attr("version").map(str::to_string);
        let install_kbytes = node
            .attr("installKBytes")
            .and_then(|v| v.parse::<u64>().ok());
        if id.is_none() && version.is_none() {
            continue;
        }
        // Distribution files often list multiple `<pkg-ref>` elements for the same id
        // (one with version/installKBytes and one with the payload path); merge them.
        if let Some(ref id_val) = id
            && let Some(existing) = pkg_refs
                .iter_mut()
                .find(|r| r.id.as_deref() == Some(id_val))
        {
            if existing.version.is_none() {
                existing.version = version;
            }
            if existing.install_kbytes.is_none() {
                existing.install_kbytes = install_kbytes;
            }
            continue;
        }
        pkg_refs.push(PkgRef {
            id,
            version,
            install_kbytes,
        });
    }

    Some(DistributionInfo {
        title,
        min_os_version,
        domains,
        pkg_refs,
    })
}

struct PackageInfo {
    source_path: String,
    identifier: Option<String>,
    version: Option<String>,
    install_location: Option<String>,
    auth: Option<String>,
    relocatable: Option<bool>,
    number_of_files: Option<u64>,
    install_kbytes: Option<u64>,
    scripts: Vec<String>,
    bundles: Vec<PkgBundle>,
}

struct PkgBundle {
    id: Option<String>,
    path: Option<String>,
    short_version: Option<String>,
    bundle_version: Option<String>,
}

fn parse_package_info(source_path: &str, xml: &str) -> Option<PackageInfo> {
    let root = xml_util::parse(xml)?;
    let pkg_info = root.find_first("pkg-info")?;

    let payload = pkg_info.find_first("payload");
    let number_of_files = payload
        .and_then(|p| p.attr("numberOfFiles"))
        .and_then(|v| v.parse::<u64>().ok());
    let install_kbytes = payload
        .and_then(|p| p.attr("installKBytes"))
        .and_then(|v| v.parse::<u64>().ok());

    let mut scripts = Vec::new();
    if let Some(scripts_node) = pkg_info.find_first("scripts") {
        for child in &scripts_node.children {
            if !child.local_name.is_empty() {
                scripts.push(child.local_name.clone());
            }
        }
    }

    let mut bundle_nodes = Vec::new();
    pkg_info.find_all("bundle", &mut bundle_nodes);
    let bundles = bundle_nodes
        .into_iter()
        .map(|b| PkgBundle {
            id: b.attr("id").map(str::to_string),
            path: b.attr("path").map(str::to_string),
            short_version: b.attr("CFBundleShortVersionString").map(str::to_string),
            bundle_version: b.attr("CFBundleVersion").map(str::to_string),
        })
        .collect();

    Some(PackageInfo {
        source_path: source_path.to_string(),
        identifier: pkg_info.attr("identifier").map(str::to_string),
        version: pkg_info.attr("version").map(str::to_string),
        install_location: pkg_info.attr("install-location").map(str::to_string),
        auth: pkg_info.attr("auth").map(str::to_string),
        relocatable: pkg_info
            .attr("relocatable")
            .map(|v| v.eq_ignore_ascii_case("true")),
        number_of_files,
        install_kbytes,
        scripts,
        bundles,
    })
}

fn inspect_signature(pkg_path: &Path, xar_sig: &XarSignature) -> Map<String, Value> {
    let mut sig = Map::new();
    sig.insert("signed".to_string(), Value::Bool(xar_sig.present));
    if !xar_sig.present {
        return sig;
    }

    let format = match xar_sig.style.as_deref() {
        Some(style) => format!("xar-{}", style.to_ascii_lowercase()),
        None => "xar".to_string(),
    };
    sig.insert("format".to_string(), Value::String(format));
    sig.insert(
        "signingType".to_string(),
        Value::String(installer_signing_type(xar_sig.authorities.first()).to_string()),
    );
    json_util::insert_text_array(&mut sig, "authorities", Some(xar_sig.authorities.clone()));

    #[cfg(target_os = "macos")]
    enrich_macos_pkg_signature(pkg_path, &mut sig);
    #[cfg(not(target_os = "macos"))]
    let _ = (pkg_path, command::DEFAULT_TIMEOUT);

    sig
}

fn installer_signing_type(authority: Option<&String>) -> &'static str {
    let Some(authority) = authority.map(String::as_str) else {
        return "unknown";
    };
    if authority.starts_with("Developer ID Installer") {
        "developer-id"
    } else if authority.starts_with("3rd Party Mac Developer Installer")
        || authority.starts_with("Mac Installer Distribution")
    {
        "app-store-distribution"
    } else if authority.starts_with("Software Signing")
        || authority.starts_with("Apple Code Signing")
    {
        "apple-system"
    } else {
        "other"
    }
}

#[cfg(target_os = "macos")]
fn enrich_macos_pkg_signature(pkg_path: &Path, sig: &mut Map<String, Value>) {
    let path_str = pkg_path.to_string_lossy().into_owned();
    if let Some(output) = command::run("pkgutil", &["--check-signature", &path_str]) {
        let report = output.combined_text();
        if let Some(status_line) = report
            .lines()
            .map(str::trim)
            .find_map(|line| line.strip_prefix("Status:"))
        {
            json_util::insert_text(sig, "status", Some(status_line.trim().to_string()));
        }
    }
    if let Some(output) = command::run("xcrun", &["stapler", "validate", &path_str]) {
        let message = output
            .combined_text()
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty() && !line.starts_with("Processing:"))
            .map(str::to_string);
        let mut notarization = Map::new();
        notarization.insert("stapled".to_string(), Value::Bool(output.success));
        json_util::insert_text(&mut notarization, "message", message);
        sig.insert("notarization".to_string(), Value::Object(notarization));
    }
    if let Some(output) = command::run(
        "spctl",
        &["--assess", "--verbose=4", "--type", "install", &path_str],
    ) {
        let report = output.combined_text();
        let mut gatekeeper = Map::new();
        gatekeeper.insert("accepted".to_string(), Value::Bool(output.success));
        for (prefix, key) in [("source=", "source"), ("origin=", "origin")] {
            let value = report
                .lines()
                .map(str::trim)
                .find_map(|line| line.strip_prefix(prefix))
                .map(str::to_string);
            json_util::insert_text(&mut gatekeeper, key, value);
        }
        sig.insert("gatekeeper".to_string(), Value::Object(gatekeeper));
    }
}

fn summarize_xar(files: &[XarFile]) -> Map<String, Value> {
    if files.is_empty() {
        return Map::new();
    }
    let mut contents = Map::new();
    contents.insert("entryCount".to_string(), json!(files.len()));
    contents.insert(
        "uncompressedSizeBytes".to_string(),
        json!(files.iter().map(|f| f.size).sum::<u64>()),
    );

    let mut breakdown: Vec<(String, u64)> = Vec::new();
    for file in files {
        let group = file
            .path
            .split_once('/')
            .map_or(file.path.as_str(), |(head, _)| head);
        match breakdown.iter_mut().find(|(k, _)| k == group) {
            Some((_, total)) => *total += file.length,
            None => breakdown.push((group.to_string(), file.length)),
        }
    }
    breakdown.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let breakdown_map: Map<String, Value> =
        breakdown.into_iter().map(|(k, v)| (k, json!(v))).collect();
    json_util::insert_object(&mut contents, "sizeBreakdown", breakdown_map);

    let mut sorted = files.to_vec();
    sorted.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    let largest: Vec<Value> = sorted
        .into_iter()
        .take(LARGEST_ENTRY_LIMIT)
        .map(|f| {
            json!({
                "path": f.path,
                "sizeBytes": f.size,
                "compressedSizeBytes": f.length,
            })
        })
        .collect();
    json_util::insert_array(&mut contents, "largestEntries", largest);
    contents
}

#[cfg(test)]
pub(crate) mod test_helpers {
    use super::*;
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write;

    pub fn build_synthetic_pkg(signed: bool) -> Vec<u8> {
        let distribution = concat!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
            "<installer-gui-script minSpecVersion=\"2\">\n",
            "  <title>Demo Mac App</title>\n",
            "  <domains enable_anywhere=\"false\" enable_currentUserHome=\"false\" enable_localSystem=\"true\"/>\n",
            "  <volume-check><allowed-os-versions><os-version min=\"12.0\"/></allowed-os-versions></volume-check>\n",
            "  <pkg-ref id=\"com.example.demo\" version=\"2.0.0\" installKBytes=\"4096\">Demo.pkg</pkg-ref>\n",
            "</installer-gui-script>\n"
        );
        let package_info = concat!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
            "<pkg-info identifier=\"com.example.demo\" version=\"2.0.0\" install-location=\"/Applications\" auth=\"root\" relocatable=\"false\">\n",
            "  <payload numberOfFiles=\"120\" installKBytes=\"4096\"/>\n",
            "  <bundle path=\"./Demo.app\" id=\"com.example.demo\" CFBundleShortVersionString=\"2.0.0\" CFBundleVersion=\"42\"/>\n",
            "  <scripts><postinstall file=\"./postinstall\"/></scripts>\n",
            "</pkg-info>\n"
        );
        let payload = [0xABu8; 256];

        let mut heap = Vec::new();
        let dist_off = heap.len();
        heap.extend_from_slice(distribution.as_bytes());
        let info_off = heap.len();
        heap.extend_from_slice(package_info.as_bytes());
        let payload_off = heap.len();
        heap.extend_from_slice(&payload);

        let sig_xml = if signed {
            let mut der = Vec::new();
            let cn = b"Developer ID Installer: Example Corp (TEAM123456)";
            der.extend_from_slice(&[
                0x30,
                0x40,
                0x06,
                0x03,
                0x55,
                0x04,
                0x03,
                0x0C,
                cn.len() as u8,
            ]);
            der.extend_from_slice(cn);
            format!(
                "<x-signature style=\"CMS\"><KeyInfo><X509Data><X509Certificate>{}</X509Certificate></X509Data></KeyInfo></x-signature>",
                BASE64.encode(&der)
            )
        } else {
            String::new()
        };

        let toc = format!(
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
                "<xar><toc>",
                "{sig}",
                "<file id=\"1\"><name>Distribution</name><type>file</type>",
                "<data><offset>{dist_off}</offset><length>{dist_len}</length><size>{dist_len}</size>",
                "<encoding style=\"application/octet-stream\"/></data></file>",
                "<file id=\"2\"><name>Demo.pkg</name><type>directory</type>",
                "  <file id=\"3\"><name>PackageInfo</name><type>file</type>",
                "  <data><offset>{info_off}</offset><length>{info_len}</length><size>{info_len}</size>",
                "  <encoding style=\"application/octet-stream\"/></data></file>",
                "  <file id=\"4\"><name>Payload</name><type>file</type>",
                "  <data><offset>{payload_off}</offset><length>{payload_len}</length><size>{payload_len}</size>",
                "  <encoding style=\"application/octet-stream\"/></data></file>",
                "</file>",
                "</toc></xar>"
            ),
            sig = sig_xml,
            dist_off = dist_off,
            dist_len = distribution.len(),
            info_off = info_off,
            info_len = package_info.len(),
            payload_off = payload_off,
            payload_len = payload.len(),
        );

        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(toc.as_bytes()).unwrap();
        let compressed_toc = encoder.finish().unwrap();

        let mut out = Vec::new();
        out.extend_from_slice(&XAR_MAGIC);
        out.extend_from_slice(&28u16.to_be_bytes()); // header_size
        out.extend_from_slice(&1u16.to_be_bytes()); // version
        out.extend_from_slice(&(compressed_toc.len() as u64).to_be_bytes());
        out.extend_from_slice(&(toc.len() as u64).to_be_bytes());
        out.extend_from_slice(&1u32.to_be_bytes()); // SHA1 checksum alg
        out.extend_from_slice(&compressed_toc);
        out.extend_from_slice(&heap);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyzes_signed_product_pkg() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Demo-2.0.0.pkg");
        std::fs::write(&path, test_helpers::build_synthetic_pkg(true)).unwrap();

        let result = MacOSPkgAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        let data = &result.data;

        assert_eq!(data["platform"], "macos");
        assert_eq!(data["format"], "pkg");
        assert_eq!(data["identifier"], "com.example.demo");
        assert_eq!(data["name"], "Demo Mac App");
        assert_eq!(data["version"], "2.0.0");
        assert_eq!(data["buildNumber"], "42");
        assert_eq!(data["minOSVersion"], "12.0");
        assert_eq!(data["pkg"]["archiveType"], "product");
        assert_eq!(data["pkg"]["installLocation"], "/Applications");
        assert_eq!(data["pkg"]["numberOfFiles"], 120);
        assert_eq!(data["pkg"]["installKBytes"], 4096);
        assert_eq!(data["pkg"]["hasScripts"], true);
        assert_eq!(data["pkg"]["scripts"], json!(["postinstall"]));
        assert_eq!(data["pkg"]["domains"]["localSystem"], true);
        assert_eq!(data["contents"]["entryCount"], 3);
        assert_eq!(data["codeSignature"]["signed"], true);
        assert_eq!(data["codeSignature"]["signingType"], "developer-id");
        assert_eq!(
            data["codeSignature"]["authorities"],
            json!(["Developer ID Installer: Example Corp (TEAM123456)"])
        );
    }

    #[test]
    fn analyzes_unsigned_pkg() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Unsigned.pkg");
        std::fs::write(&path, test_helpers::build_synthetic_pkg(false)).unwrap();

        let result = MacOSPkgAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        assert_eq!(result.data["codeSignature"]["signed"], false);
    }
}
