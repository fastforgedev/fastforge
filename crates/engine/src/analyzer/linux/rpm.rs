use crate::analyzer::{artifact_fields, json_util};
use fastforge_core::{AnalyzeConfig, AnalyzeError, AnalyzeResult, AppAnalyzer};
use serde_json::{Map, Value, json};
use std::path::Path;

const RPM_LEAD_MAGIC: [u8; 4] = [0xED, 0xAB, 0xEE, 0xDB];
const RPM_HEADER_MAGIC: [u8; 4] = [0x8E, 0xAD, 0xE8, 0x01];
const LARGEST_ENTRY_LIMIT: usize = 10;

// RPM header value types
const RPM_INT32_TYPE: u32 = 4;
const RPM_STRING_TYPE: u32 = 6;
const RPM_STRING_ARRAY_TYPE: u32 = 8;
const RPM_I18NSTRING_TYPE: u32 = 9;

// Signature header tags
const SIGTAG_DSA: u32 = 267;
const SIGTAG_RSA: u32 = 268;
const SIGTAG_SHA1: u32 = 269;
const SIGTAG_SHA256: u32 = 273;
const SIGTAG_PGP: u32 = 1002;
const SIGTAG_GPG: u32 = 1005;

// Main header tags
const TAG_NAME: u32 = 1000;
const TAG_VERSION: u32 = 1001;
const TAG_RELEASE: u32 = 1002;
const TAG_EPOCH: u32 = 1003;
const TAG_SUMMARY: u32 = 1004;
const TAG_DESCRIPTION: u32 = 1005;
const TAG_BUILDTIME: u32 = 1006;
const TAG_SIZE: u32 = 1009;
const TAG_LICENSE: u32 = 1014;
const TAG_PACKAGER: u32 = 1015;
const TAG_GROUP: u32 = 1016;
const TAG_URL: u32 = 1020;
const TAG_OS: u32 = 1021;
const TAG_ARCH: u32 = 1022;
const TAG_FILESIZES: u32 = 1028;
const TAG_PROVIDENAME: u32 = 1047;
const TAG_REQUIRENAME: u32 = 1049;
const TAG_REQUIREVERSION: u32 = 1050;
const TAG_DIRINDEXES: u32 = 1116;
const TAG_BASENAMES: u32 = 1117;
const TAG_DIRNAMES: u32 = 1118;
const TAG_PAYLOADFORMAT: u32 = 1124;
const TAG_PAYLOADCOMPRESSOR: u32 = 1125;

pub struct LinuxRpmAnalyzer;

impl AppAnalyzer for LinuxRpmAnalyzer {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        "linux-rpm"
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_analyze(&self, config: &AnalyzeConfig) -> Result<AnalyzeResult, AnalyzeError> {
        let rpm_path = Path::new(&config.path);
        if !rpm_path.is_file() {
            return Err(AnalyzeError::NotFound(format!(
                "RPM package not found: {}",
                config.path
            )));
        }

        // Only the lead + signature header + main header are needed; cap reads at 16 MiB.
        let bytes = read_prefix(rpm_path, 16 * 1024 * 1024).map_err(AnalyzeError::Io)?;
        if bytes.len() < 96 || bytes[0..4] != RPM_LEAD_MAGIC {
            return Err(AnalyzeError::Parse(
                "Not a valid RPM package (missing RPM lead magic)".to_string(),
            ));
        }

        let pkg_type = u16::from_be_bytes([bytes[6], bytes[7]]);
        let (sig_header, sig_end) = parse_header(&bytes, 96)
            .map_err(|e| AnalyzeError::Parse(format!("Invalid RPM signature header: {}", e)))?;
        // RPM pads the signature header to an 8-byte boundary before the main header.
        let main_offset = align8(sig_end);
        let (main_header, _) = parse_header(&bytes, main_offset)
            .map_err(|e| AnalyzeError::Parse(format!("Invalid RPM main header: {}", e)))?;

        let name = main_header
            .get_string(TAG_NAME)
            .ok_or_else(|| AnalyzeError::Parse("Missing NAME tag in RPM header".to_string()))?;
        let version = main_header.get_string(TAG_VERSION);
        let release = main_header.get_string(TAG_RELEASE);
        let arch = main_header.get_string(TAG_ARCH);

        let mut rpm = Map::new();
        rpm.insert(
            "packageType".to_string(),
            Value::String(if pkg_type == 1 { "source" } else { "binary" }.to_string()),
        );
        json_util::insert_number(&mut rpm, "epoch", main_header.get_u32(TAG_EPOCH));
        json_util::insert_text(&mut rpm, "release", release.clone());
        json_util::insert_text(&mut rpm, "summary", main_header.get_string(TAG_SUMMARY));
        json_util::insert_text(
            &mut rpm,
            "description",
            main_header.get_string(TAG_DESCRIPTION),
        );
        json_util::insert_text(&mut rpm, "license", main_header.get_string(TAG_LICENSE));
        json_util::insert_text(&mut rpm, "url", main_header.get_string(TAG_URL));
        json_util::insert_text(&mut rpm, "packager", main_header.get_string(TAG_PACKAGER));
        json_util::insert_text(&mut rpm, "group", main_header.get_string(TAG_GROUP));
        json_util::insert_text(&mut rpm, "os", main_header.get_string(TAG_OS));
        json_util::insert_number(&mut rpm, "buildTime", main_header.get_u32(TAG_BUILDTIME));
        json_util::insert_number(
            &mut rpm,
            "installedSizeBytes",
            main_header.get_u32(TAG_SIZE),
        );
        json_util::insert_text(
            &mut rpm,
            "payloadFormat",
            main_header.get_string(TAG_PAYLOADFORMAT),
        );
        json_util::insert_text(
            &mut rpm,
            "payloadCompressor",
            main_header.get_string(TAG_PAYLOADCOMPRESSOR),
        );
        json_util::insert_text(
            &mut rpm,
            "headerSha256",
            sig_header.get_string(SIGTAG_SHA256),
        );
        json_util::insert_text(&mut rpm, "headerSha1", sig_header.get_string(SIGTAG_SHA1));

        let requires = format_requires(
            main_header.get_string_array(TAG_REQUIRENAME),
            main_header.get_string_array(TAG_REQUIREVERSION),
        );
        json_util::insert_text_array(&mut rpm, "requires", Some(requires));
        json_util::insert_text_array(
            &mut rpm,
            "provides",
            Some(main_header.get_string_array(TAG_PROVIDENAME)),
        );

        let files = collect_files(&main_header);
        let contents = summarize_files(&files);
        let tech_stack = if files.is_empty() {
            Map::new()
        } else {
            let paths: Vec<&str> = files.iter().map(|(path, _)| path.as_str()).collect();
            super::detect_tech_stack_from_paths(paths)
        };

        let code_signature = inspect_signature(&sig_header);

        let mut data = Map::new();
        data.insert("platform".to_string(), Value::String("linux".to_string()));
        data.insert("format".to_string(), Value::String("rpm".to_string()));
        data.insert("identifier".to_string(), Value::String(name.clone()));
        data.insert("name".to_string(), Value::String(name));
        json_util::insert_text(&mut data, "version", version);
        json_util::insert_text(&mut data, "buildNumber", release);
        data.append(&mut artifact_fields(rpm_path));
        if let Some(arch) = arch {
            json_util::insert_text_array(&mut data, "architectures", Some(vec![arch]));
        }
        json_util::insert_object(&mut data, "rpm", rpm);
        json_util::insert_object(&mut data, "techStack", tech_stack);
        json_util::insert_object(&mut data, "contents", contents);
        json_util::insert_object(&mut data, "codeSignature", code_signature);

        log::info!("RPM package analysis completed for {}", config.path);
        Ok(AnalyzeResult::new(true, Value::Object(data)))
    }
}

struct RpmHeader<'a> {
    entries: Vec<IndexEntry>,
    store: &'a [u8],
}

#[derive(Clone, Copy)]
struct IndexEntry {
    tag: u32,
    entry_type: u32,
    offset: usize,
    count: usize,
}

impl<'a> RpmHeader<'a> {
    fn find(&self, tag: u32) -> Option<IndexEntry> {
        self.entries.iter().copied().find(|e| e.tag == tag)
    }

    fn has_tag(&self, tag: u32) -> bool {
        self.find(tag).is_some()
    }

    fn get_u32(&self, tag: u32) -> Option<u32> {
        let entry = self.find(tag)?;
        if entry.entry_type != RPM_INT32_TYPE || entry.count == 0 {
            return None;
        }
        let chunk: [u8; 4] = self
            .store
            .get(entry.offset..entry.offset + 4)?
            .try_into()
            .ok()?;
        Some(u32::from_be_bytes(chunk))
    }

    fn get_u32_array(&self, tag: u32) -> Vec<u32> {
        let Some(entry) = self.find(tag) else {
            return Vec::new();
        };
        if entry.entry_type != RPM_INT32_TYPE {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(entry.count.min(65536));
        for i in 0..entry.count.min(65536) {
            let start = entry.offset + i * 4;
            let Some(chunk) = self.store.get(start..start + 4) else {
                break;
            };
            out.push(u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        out
    }

    fn get_string(&self, tag: u32) -> Option<String> {
        let entry = self.find(tag)?;
        if !matches!(entry.entry_type, RPM_STRING_TYPE | RPM_I18NSTRING_TYPE) {
            return None;
        }
        read_c_string(self.store, entry.offset)
    }

    fn get_string_array(&self, tag: u32) -> Vec<String> {
        let Some(entry) = self.find(tag) else {
            return Vec::new();
        };
        if !matches!(
            entry.entry_type,
            RPM_STRING_ARRAY_TYPE | RPM_I18NSTRING_TYPE
        ) {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(entry.count.min(65536));
        let mut cursor = entry.offset;
        for _ in 0..entry.count.min(65536) {
            let Some(slice) = self.store.get(cursor..) else {
                break;
            };
            let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
            out.push(String::from_utf8_lossy(&slice[..end]).into_owned());
            cursor = cursor.saturating_add(end).saturating_add(1);
            if cursor >= self.store.len() {
                break;
            }
        }
        out
    }
}

fn parse_header(bytes: &[u8], offset: usize) -> Result<(RpmHeader<'_>, usize), String> {
    if offset + 16 > bytes.len() {
        return Err("Unexpected EOF before RPM header".to_string());
    }
    if bytes[offset..offset + 4] != RPM_HEADER_MAGIC {
        return Err("Missing RPM header magic".to_string());
    }
    let nindex = u32::from_be_bytes([
        bytes[offset + 8],
        bytes[offset + 9],
        bytes[offset + 10],
        bytes[offset + 11],
    ]) as usize;
    let hsize = u32::from_be_bytes([
        bytes[offset + 12],
        bytes[offset + 13],
        bytes[offset + 14],
        bytes[offset + 15],
    ]) as usize;

    let index_start = offset + 16;
    let index_bytes = nindex
        .checked_mul(16)
        .ok_or_else(|| "RPM header index overflow".to_string())?;
    let store_start = index_start
        .checked_add(index_bytes)
        .ok_or_else(|| "RPM header offset overflow".to_string())?;
    let store_end = store_start
        .checked_add(hsize)
        .filter(|&end| end <= bytes.len())
        .ok_or_else(|| "Truncated RPM header data store".to_string())?;

    let mut entries = Vec::with_capacity(nindex.min(4096));
    for i in 0..nindex {
        let base = index_start + i * 16;
        let tag = u32::from_be_bytes([
            bytes[base],
            bytes[base + 1],
            bytes[base + 2],
            bytes[base + 3],
        ]);
        let entry_type = u32::from_be_bytes([
            bytes[base + 4],
            bytes[base + 5],
            bytes[base + 6],
            bytes[base + 7],
        ]);
        let entry_offset = u32::from_be_bytes([
            bytes[base + 8],
            bytes[base + 9],
            bytes[base + 10],
            bytes[base + 11],
        ]) as usize;
        let count = u32::from_be_bytes([
            bytes[base + 12],
            bytes[base + 13],
            bytes[base + 14],
            bytes[base + 15],
        ]) as usize;
        entries.push(IndexEntry {
            tag,
            entry_type,
            offset: entry_offset,
            count,
        });
    }

    Ok((
        RpmHeader {
            entries,
            store: &bytes[store_start..store_end],
        },
        store_end,
    ))
}

fn inspect_signature(sig: &RpmHeader<'_>) -> Map<String, Value> {
    let mut schemes = Vec::new();
    if sig.has_tag(SIGTAG_RSA) {
        schemes.push("rsa".to_string());
    }
    if sig.has_tag(SIGTAG_DSA) {
        schemes.push("dsa".to_string());
    }
    if sig.has_tag(SIGTAG_PGP) {
        schemes.push("pgp".to_string());
    }
    if sig.has_tag(SIGTAG_GPG) {
        schemes.push("gpg".to_string());
    }

    let mut out = Map::new();
    let signed = !schemes.is_empty();
    out.insert("signed".to_string(), Value::Bool(signed));
    if signed {
        out.insert("format".to_string(), Value::String("rpm-pgp".to_string()));
        json_util::insert_text_array(&mut out, "schemes", Some(schemes));
    }
    out
}

fn format_requires(names: Vec<String>, versions: Vec<String>) -> Vec<String> {
    names
        .into_iter()
        .enumerate()
        .filter(|(_, name)| !name.is_empty())
        .map(|(i, name)| match versions.get(i).map(String::as_str) {
            Some(ver) if !ver.is_empty() => format!("{} ({})", name, ver),
            _ => name,
        })
        .collect()
}

fn collect_files(header: &RpmHeader<'_>) -> Vec<(String, u64)> {
    let basenames = header.get_string_array(TAG_BASENAMES);
    let dirnames = header.get_string_array(TAG_DIRNAMES);
    let dirindexes = header.get_u32_array(TAG_DIRINDEXES);
    let sizes = header.get_u32_array(TAG_FILESIZES);

    basenames
        .into_iter()
        .enumerate()
        .map(|(i, base)| {
            let dir = dirindexes
                .get(i)
                .and_then(|&idx| dirnames.get(idx as usize))
                .map(String::as_str)
                .unwrap_or("");
            let full = format!("{}{}", dir, base);
            let normalized = full.trim_start_matches('/').to_string();
            let size = sizes.get(i).copied().unwrap_or(0) as u64;
            (normalized, size)
        })
        .collect()
}

fn summarize_files(files: &[(String, u64)]) -> Map<String, Value> {
    if files.is_empty() {
        return Map::new();
    }
    let mut contents = Map::new();
    contents.insert("entryCount".to_string(), json!(files.len()));
    contents.insert(
        "uncompressedSizeBytes".to_string(),
        json!(files.iter().map(|(_, s)| *s).sum::<u64>()),
    );

    let mut breakdown: Vec<(String, u64)> = Vec::new();
    for (name, size) in files {
        let group = name.split_once('/').map_or(name.as_str(), |(h, _)| h);
        match breakdown.iter_mut().find(|(k, _)| k == group) {
            Some((_, total)) => *total += *size,
            None => breakdown.push((group.to_string(), *size)),
        }
    }
    breakdown.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let breakdown_map: Map<String, Value> =
        breakdown.into_iter().map(|(k, v)| (k, json!(v))).collect();
    json_util::insert_object(&mut contents, "sizeBreakdown", breakdown_map);

    let mut sorted = files.to_vec();
    sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let largest: Vec<Value> = sorted
        .into_iter()
        .take(LARGEST_ENTRY_LIMIT)
        .map(|(path, size)| json!({ "path": path, "sizeBytes": size }))
        .collect();
    json_util::insert_array(&mut contents, "largestEntries", largest);
    contents
}

fn read_c_string(store: &[u8], offset: usize) -> Option<String> {
    let slice = store.get(offset..)?;
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    let text = String::from_utf8_lossy(&slice[..end]).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn align8(offset: usize) -> usize {
    (offset + 7) & !7
}

fn read_prefix(path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take(limit as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
pub(crate) mod test_helpers {
    use super::*;

    struct HeaderBuilder {
        entries: Vec<(u32, u32, usize, usize)>,
        store: Vec<u8>,
    }

    impl HeaderBuilder {
        fn new() -> Self {
            Self {
                entries: Vec::new(),
                store: Vec::new(),
            }
        }

        fn add_string(&mut self, tag: u32, value: &str) {
            let offset = self.store.len();
            self.store.extend_from_slice(value.as_bytes());
            self.store.push(0);
            self.entries.push((tag, RPM_STRING_TYPE, offset, 1));
        }

        fn add_string_array(&mut self, tag: u32, values: &[&str]) {
            let offset = self.store.len();
            for value in values {
                self.store.extend_from_slice(value.as_bytes());
                self.store.push(0);
            }
            self.entries
                .push((tag, RPM_STRING_ARRAY_TYPE, offset, values.len()));
        }

        fn add_u32_array(&mut self, tag: u32, values: &[u32]) {
            while !self.store.len().is_multiple_of(4) {
                self.store.push(0);
            }
            let offset = self.store.len();
            for v in values {
                self.store.extend_from_slice(&v.to_be_bytes());
            }
            self.entries
                .push((tag, RPM_INT32_TYPE, offset, values.len()));
        }

        fn add_bin(&mut self, tag: u32, bytes: &[u8]) {
            let offset = self.store.len();
            self.store.extend_from_slice(bytes);
            self.entries.push((tag, 7, offset, bytes.len()));
        }

        fn finish(self) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(&RPM_HEADER_MAGIC);
            out.extend_from_slice(&[0u8; 4]);
            out.extend_from_slice(&(self.entries.len() as u32).to_be_bytes());
            out.extend_from_slice(&(self.store.len() as u32).to_be_bytes());
            for (tag, ty, off, count) in self.entries {
                out.extend_from_slice(&tag.to_be_bytes());
                out.extend_from_slice(&ty.to_be_bytes());
                out.extend_from_slice(&(off as u32).to_be_bytes());
                out.extend_from_slice(&(count as u32).to_be_bytes());
            }
            out.extend_from_slice(&self.store);
            out
        }
    }

    pub fn build_synthetic_rpm(signed: bool) -> Vec<u8> {
        let mut out = vec![0u8; 96];
        out[0..4].copy_from_slice(&RPM_LEAD_MAGIC);
        out[4] = 3; // major
        out[5] = 0; // minor

        let mut sig = HeaderBuilder::new();
        sig.add_string(SIGTAG_SHA256, "deadbeef");
        if signed {
            sig.add_bin(SIGTAG_RSA, &[0xAA, 0xBB, 0xCC, 0xDD]);
        }
        out.extend_from_slice(&sig.finish());
        while !out.len().is_multiple_of(8) {
            out.push(0);
        }

        let mut main = HeaderBuilder::new();
        main.add_string(TAG_NAME, "fastforge-demo");
        main.add_string(TAG_VERSION, "2.3.0");
        main.add_string(TAG_RELEASE, "1.fc40");
        main.add_string(TAG_SUMMARY, "Demo RPM application");
        main.add_string(TAG_LICENSE, "MIT");
        main.add_string(TAG_URL, "https://example.com");
        main.add_string(TAG_OS, "linux");
        main.add_string(TAG_ARCH, "x86_64");
        main.add_u32_array(TAG_SIZE, &[4096]);
        main.add_string(TAG_PAYLOADFORMAT, "cpio");
        main.add_string(TAG_PAYLOADCOMPRESSOR, "zstd");
        main.add_string_array(TAG_REQUIRENAME, &["gtk3", "libc.so.6"]);
        main.add_string_array(TAG_REQUIREVERSION, &["3.24", ""]);
        main.add_string_array(TAG_PROVIDENAME, &["fastforge-demo"]);
        main.add_string_array(TAG_DIRNAMES, &["/usr/bin/", "/usr/lib64/"]);
        main.add_string_array(TAG_BASENAMES, &["demo", "libQt6Core.so.6"]);
        main.add_u32_array(TAG_DIRINDEXES, &[0, 1]);
        main.add_u32_array(TAG_FILESIZES, &[1024, 3072]);
        out.extend_from_slice(&main.finish());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyzes_signed_rpm_header_dependencies_and_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fastforge-demo-2.3.0-1.fc40.x86_64.rpm");
        std::fs::write(&path, test_helpers::build_synthetic_rpm(true)).unwrap();

        let result = LinuxRpmAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        let data = &result.data;

        assert_eq!(data["platform"], "linux");
        assert_eq!(data["format"], "rpm");
        assert_eq!(data["identifier"], "fastforge-demo");
        assert_eq!(data["name"], "fastforge-demo");
        assert_eq!(data["version"], "2.3.0");
        assert_eq!(data["buildNumber"], "1.fc40");
        assert_eq!(data["architectures"], json!(["x86_64"]));
        assert_eq!(data["rpm"]["license"], "MIT");
        assert_eq!(data["rpm"]["payloadCompressor"], "zstd");
        assert_eq!(data["rpm"]["requires"], json!(["gtk3 (3.24)", "libc.so.6"]));
        assert_eq!(data["techStack"]["runtime"], "qt");
        assert_eq!(data["contents"]["entryCount"], 2);
        assert_eq!(data["contents"]["uncompressedSizeBytes"], 4096);
        assert_eq!(data["codeSignature"]["signed"], true);
        assert_eq!(data["codeSignature"]["schemes"], json!(["rsa"]));
    }

    #[test]
    fn analyzes_unsigned_rpm() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unsigned.rpm");
        std::fs::write(&path, test_helpers::build_synthetic_rpm(false)).unwrap();

        let result = LinuxRpmAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        assert_eq!(result.data["codeSignature"]["signed"], false);
    }
}
