use crate::analyzer::{artifact_fields, command, elf, json_util};
use fastforge_core::{AnalyzeConfig, AnalyzeError, AnalyzeResult, AppAnalyzer};
use flate2::read::GzDecoder;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::path::Path;

const AR_MAGIC: &[u8; 8] = b"!<arch>\n";
const LARGEST_ENTRY_LIMIT: usize = 10;

pub struct LinuxDebAnalyzer;

impl AppAnalyzer for LinuxDebAnalyzer {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        "linux-deb"
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_analyze(&self, config: &AnalyzeConfig) -> Result<AnalyzeResult, AnalyzeError> {
        let deb_path = Path::new(&config.path);
        if !deb_path.is_file() {
            return Err(AnalyzeError::NotFound(format!(
                "Debian package not found: {}",
                config.path
            )));
        }

        let raw = std::fs::read(deb_path).map_err(AnalyzeError::Io)?;
        let members = parse_ar(&raw).map_err(AnalyzeError::Parse)?;

        let debian_binary = members
            .iter()
            .find(|m| m.name == "debian-binary")
            .and_then(|m| String::from_utf8(m.data.to_vec()).ok())
            .map(|s| s.trim().to_string());

        let control_member = members
            .iter()
            .find(|m| m.name == "control.tar" || m.name.starts_with("control.tar."))
            .ok_or_else(|| {
                AnalyzeError::Parse("Missing control.tar archive in .deb package".to_string())
            })?;
        let control_compression = compression_label(&control_member.name);
        let control_tar = decompress_member(&control_member.name, control_member.data)?;
        let control_info = parse_control_tar(&control_tar)?;

        let package = control_info
            .fields
            .get("package")
            .cloned()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AnalyzeError::Parse("Missing Package field in DEBIAN/control".to_string())
            })?;
        let version = control_info.fields.get("version").cloned();
        let control_arch = control_info.fields.get("architecture").cloned();

        let data_member = members
            .iter()
            .find(|m| m.name == "data.tar" || m.name.starts_with("data.tar."));
        let data_compression = data_member.map(|m| compression_label(&m.name).to_string());
        let data_summary = data_member
            .and_then(|m| decompress_member(&m.name, m.data).ok())
            .and_then(|tar_bytes| inspect_data_tar(&tar_bytes).ok());

        let gpg_members: Vec<String> = members
            .iter()
            .filter(|m| m.name.starts_with("_gpg"))
            .map(|m| m.name.clone())
            .collect();

        let mut architectures = Vec::new();
        if let Some(arch) = control_arch.clone().filter(|s| !s.is_empty()) {
            architectures.push(arch);
        }
        if let Some(ref summary) = data_summary {
            for arch in &summary.elf_architectures {
                if !architectures.iter().any(|existing| existing == arch) {
                    architectures.push(arch.clone());
                }
            }
        }

        let mut debian = Map::new();
        json_util::insert_text(&mut debian, "debianBinaryVersion", debian_binary);
        json_util::insert_text(&mut debian, "architecture", control_arch);
        json_util::insert_text(
            &mut debian,
            "section",
            control_info.fields.get("section").cloned(),
        );
        json_util::insert_text(
            &mut debian,
            "priority",
            control_info.fields.get("priority").cloned(),
        );
        json_util::insert_text(
            &mut debian,
            "maintainer",
            control_info.fields.get("maintainer").cloned(),
        );
        json_util::insert_text(
            &mut debian,
            "homepage",
            control_info.fields.get("homepage").cloned(),
        );
        json_util::insert_text(
            &mut debian,
            "description",
            control_info.fields.get("description").cloned(),
        );
        if let Some(kib) = control_info
            .fields
            .get("installed-size")
            .and_then(|v| v.trim().parse::<u64>().ok())
        {
            debian.insert("installedSizeKiB".to_string(), json!(kib));
        }
        for (deb_key, json_key) in [
            ("depends", "depends"),
            ("pre-depends", "preDepends"),
            ("recommends", "recommends"),
            ("suggests", "suggests"),
            ("conflicts", "conflicts"),
            ("provides", "provides"),
            ("replaces", "replaces"),
        ] {
            if let Some(raw_list) = control_info.fields.get(deb_key) {
                json_util::insert_text_array(&mut debian, json_key, Some(split_deb_list(raw_list)));
            }
        }
        json_util::insert_text_array(
            &mut debian,
            "maintainerScripts",
            Some(control_info.maintainer_scripts),
        );
        debian.insert(
            "controlCompression".to_string(),
            Value::String(control_compression.to_string()),
        );
        json_util::insert_text(&mut debian, "dataCompression", data_compression);

        let mut display_name = package.clone();
        if let Some(ref summary) = data_summary {
            json_util::insert_text_array(
                &mut debian,
                "elfArchitectures",
                Some(summary.elf_architectures.clone()),
            );
            if let Some(ref uos) = summary.uos_info {
                debian.insert("layout".to_string(), Value::String("uos".to_string()));
                debian.insert("uosInfo".to_string(), uos.clone());
                if let Some(uos_name) = uos.get("name").and_then(Value::as_str)
                    && !uos_name.is_empty()
                {
                    display_name = uos_name.to_string();
                }
            }
        }

        let mut code_signature = Map::new();
        if gpg_members.is_empty() {
            code_signature.insert("signed".to_string(), Value::Bool(false));
        } else {
            code_signature.insert("signed".to_string(), Value::Bool(true));
            code_signature.insert("format".to_string(), Value::String("debsig".to_string()));
            json_util::insert_text_array(&mut code_signature, "members", Some(gpg_members));
        }

        let mut data = Map::new();
        data.insert("platform".to_string(), Value::String("linux".to_string()));
        data.insert("format".to_string(), Value::String("deb".to_string()));
        data.insert("identifier".to_string(), Value::String(package));
        data.insert("name".to_string(), Value::String(display_name));
        json_util::insert_text(&mut data, "version", version);
        data.append(&mut artifact_fields(deb_path));
        json_util::insert_text_array(&mut data, "architectures", Some(architectures));
        json_util::insert_object(&mut data, "debian", debian);
        if let Some(summary) = data_summary {
            let paths: Vec<&str> = summary.paths.iter().map(String::as_str).collect();
            json_util::insert_object(
                &mut data,
                "techStack",
                super::detect_tech_stack_from_paths(paths),
            );
            json_util::insert_object(&mut data, "contents", summary.contents);
        }
        json_util::insert_object(&mut data, "codeSignature", code_signature);

        log::info!("Debian package analysis completed for {}", config.path);
        Ok(AnalyzeResult::new(true, Value::Object(data)))
    }
}

struct ArMember<'a> {
    name: String,
    data: &'a [u8],
}

fn parse_ar(bytes: &[u8]) -> Result<Vec<ArMember<'_>>, String> {
    if bytes.len() < 8 || &bytes[0..8] != AR_MAGIC {
        return Err("Not a valid Debian .deb archive (missing ar magic !<arch>)".to_string());
    }
    let mut members = Vec::new();
    let mut offset = 8usize;
    while offset + 60 <= bytes.len() {
        let header = &bytes[offset..offset + 60];
        if &header[58..60] != b"`\n" {
            return Err("Corrupt ar member header in .deb archive".to_string());
        }
        let raw_name = std::str::from_utf8(&header[0..16])
            .map_err(|_| "Invalid UTF-8 ar member name".to_string())?
            .trim();
        let size_str = std::str::from_utf8(&header[48..58])
            .map_err(|_| "Invalid ar member size".to_string())?
            .trim();
        let size: usize = size_str
            .parse()
            .map_err(|_| format!("Invalid ar member size '{}'", size_str))?;

        let data_start = offset + 60;
        let data_end = data_start
            .checked_add(size)
            .filter(|&end| end <= bytes.len())
            .ok_or_else(|| "Truncated ar member in .deb archive".to_string())?;

        let (name, payload) = if let Some(ext_len_str) = raw_name.strip_prefix("#1/") {
            let ext_len: usize = ext_len_str.parse().unwrap_or(0).min(size);
            let name = String::from_utf8_lossy(&bytes[data_start..data_start + ext_len])
                .trim_end_matches('\0')
                .to_string();
            (name, &bytes[data_start + ext_len..data_end])
        } else {
            (
                raw_name.trim_end_matches('/').to_string(),
                &bytes[data_start..data_end],
            )
        };

        members.push(ArMember {
            name,
            data: payload,
        });

        // ar members are aligned to 2-byte boundaries.
        offset = data_end + (size % 2);
    }
    Ok(members)
}

fn compression_label(member_name: &str) -> &'static str {
    if member_name.ends_with(".gz") {
        "gzip"
    } else if member_name.ends_with(".xz") {
        "xz"
    } else if member_name.ends_with(".zst") {
        "zstd"
    } else if member_name.ends_with(".bz2") {
        "bzip2"
    } else {
        "none"
    }
}

fn decompress_member(name: &str, data: &[u8]) -> Result<Vec<u8>, AnalyzeError> {
    if name.ends_with(".tar") {
        return Ok(data.to_vec());
    }
    if name.ends_with(".gz") {
        let mut decoder = GzDecoder::new(Cursor::new(data));
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| AnalyzeError::Parse(format!("Failed to decompress {}: {}", name, e)))?;
        return Ok(out);
    }

    let tool = if name.ends_with(".xz") {
        "xz"
    } else if name.ends_with(".zst") {
        "zstd"
    } else if name.ends_with(".bz2") {
        "bzip2"
    } else {
        return Err(AnalyzeError::Parse(format!(
            "Unsupported .deb archive compression: {}",
            name
        )));
    };

    let temp = tempfile::NamedTempFile::new().map_err(AnalyzeError::Io)?;
    std::fs::write(temp.path(), data).map_err(AnalyzeError::Io)?;
    let path_str = temp.path().to_string_lossy().into_owned();
    let output = command::run(tool, &["-dc", &path_str]).ok_or_else(|| {
        AnalyzeError::Parse(format!(
            "Decompressing {} requires `{}` in PATH",
            name, tool
        ))
    })?;
    if !output.success {
        return Err(AnalyzeError::Parse(format!(
            "Failed to decompress {} with {}: {}",
            name,
            tool,
            output.stderr_text().trim()
        )));
    }
    Ok(output.stdout)
}

struct ControlInfo {
    fields: BTreeMap<String, String>,
    maintainer_scripts: Vec<String>,
}

fn parse_control_tar(tar_bytes: &[u8]) -> Result<ControlInfo, AnalyzeError> {
    let mut archive = tar::Archive::new(Cursor::new(tar_bytes));
    let mut control_text = None;
    let mut maintainer_scripts = Vec::new();

    for entry in archive
        .entries()
        .map_err(|e| AnalyzeError::Parse(format!("Failed to read control.tar: {}", e)))?
    {
        let mut entry =
            entry.map_err(|e| AnalyzeError::Parse(format!("Invalid control.tar entry: {}", e)))?;
        let path = entry
            .path()
            .map_err(|e| AnalyzeError::Parse(format!("Invalid control.tar path: {}", e)))?
            .to_string_lossy()
            .into_owned();
        let trimmed = path.trim_start_matches("./").trim_start_matches('/');
        if trimmed == "control" {
            let mut text = String::new();
            entry.read_to_string(&mut text).map_err(|e| {
                AnalyzeError::Parse(format!("Failed to read DEBIAN/control: {}", e))
            })?;
            control_text = Some(text);
        } else if matches!(
            trimmed,
            "preinst" | "postinst" | "prerm" | "postrm" | "conffiles" | "triggers" | "shlibs"
        ) {
            maintainer_scripts.push(trimmed.to_string());
        }
    }

    maintainer_scripts.sort();
    let control_text = control_text.ok_or_else(|| {
        AnalyzeError::Parse("Missing control file inside control.tar".to_string())
    })?;
    Ok(ControlInfo {
        fields: parse_rfc822_control(&control_text),
        maintainer_scripts,
    })
}

fn parse_rfc822_control(text: &str) -> BTreeMap<String, String> {
    let mut fields: BTreeMap<String, String> = BTreeMap::new();
    let mut current_key: Option<String> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            if !fields.is_empty() {
                break;
            }
            continue;
        }
        if (line.starts_with(' ') || line.starts_with('\t'))
            && let Some(ref key) = current_key
        {
            let continuation = line.trim();
            if let Some(existing) = fields.get_mut(key) {
                existing.push('\n');
                if continuation != "." {
                    existing.push_str(continuation);
                }
            }
            continue;
        }
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim().to_string();
            fields.insert(key.clone(), value);
            current_key = Some(key);
        }
    }
    fields
}

fn split_deb_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

struct DataSummary {
    contents: Map<String, Value>,
    elf_architectures: Vec<String>,
    paths: Vec<String>,
    uos_info: Option<Value>,
}

fn inspect_data_tar(tar_bytes: &[u8]) -> Result<DataSummary, AnalyzeError> {
    let mut archive = tar::Archive::new(Cursor::new(tar_bytes));
    let mut entries: Vec<(String, u64)> = Vec::new();
    let mut elf_architectures: Vec<String> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    let mut uos_info: Option<Value> = None;

    for entry in archive
        .entries()
        .map_err(|e| AnalyzeError::Parse(format!("Failed to read data.tar: {}", e)))?
    {
        let Ok(mut entry) = entry else {
            continue;
        };
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let Ok(path) = entry.path() else {
            continue;
        };
        let normalized = path
            .to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches("./")
            .trim_start_matches('/')
            .to_string();
        let size = entry.size();
        entries.push((normalized.clone(), size));
        paths.push(normalized.clone());

        // Check UOS app store metadata: opt/apps/<appid>/info
        if uos_info.is_none()
            && normalized.starts_with("opt/apps/")
            && normalized.ends_with("/info")
            && normalized.matches('/').count() == 3
            && size <= 256 * 1024
        {
            let mut text = String::new();
            if entry.read_to_string(&mut text).is_ok()
                && let Ok(parsed) = serde_json::from_str::<Value>(&text)
            {
                uos_info = Some(parsed);
            }
            continue;
        }

        // Probe first 64 bytes for ELF magic to collect native architectures.
        if size >= 52 {
            let mut head = [0u8; 64];
            let read = entry.read(&mut head).unwrap_or(0);
            if read >= 52
                && let Some(info) = elf::parse(&head[..read])
                && !elf_architectures
                    .iter()
                    .any(|existing| existing == &info.architecture)
            {
                elf_architectures.push(info.architecture);
            }
        }
    }

    elf_architectures.sort();

    let mut contents = Map::new();
    if !entries.is_empty() {
        contents.insert("entryCount".to_string(), json!(entries.len()));
        contents.insert(
            "uncompressedSizeBytes".to_string(),
            json!(entries.iter().map(|(_, sz)| *sz).sum::<u64>()),
        );

        let mut breakdown: Vec<(String, u64)> = Vec::new();
        for (name, size) in &entries {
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

        entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let largest: Vec<Value> = entries
            .into_iter()
            .take(LARGEST_ENTRY_LIMIT)
            .map(|(path, size)| json!({ "path": path, "sizeBytes": size }))
            .collect();
        json_util::insert_array(&mut contents, "largestEntries", largest);
    }

    Ok(DataSummary {
        contents,
        elf_architectures,
        paths,
        uos_info,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    fn make_ar_member(name: &str, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let header = format!(
            "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
            name,
            0,
            0,
            0,
            "100644",
            data.len()
        );
        assert_eq!(header.len(), 60);
        out.extend_from_slice(header.as_bytes());
        out.extend_from_slice(data);
        if !data.len().is_multiple_of(2) {
            out.push(b'\n');
        }
        out
    }

    fn make_tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        {
            let mut tar = tar::Builder::new(&mut gz);
            for (path, content) in files {
                let mut header = tar::Header::new_gnu();
                header.set_size(content.len() as u64);
                header.set_mode(0o755);
                header.set_cksum();
                tar.append_data(&mut header, path, *content).unwrap();
            }
            tar.finish().unwrap();
        }
        gz.finish().unwrap()
    }

    fn minimal_elf64_x86_64() -> Vec<u8> {
        let mut buf = vec![0u8; 64];
        buf[0..4].copy_from_slice(&[0x7f, b'E', b'L', b'F']);
        buf[4] = 2;
        buf[5] = 1;
        buf[16..18].copy_from_slice(&2u16.to_le_bytes());
        buf[18..20].copy_from_slice(&0x3Eu16.to_le_bytes());
        buf
    }

    #[test]
    fn analyzes_synthetic_deb_with_control_elf_and_uos_info() {
        let control = concat!(
            "Package: com.example.demo\n",
            "Version: 1.4.2-1\n",
            "Architecture: amd64\n",
            "Maintainer: Example Team <dev@example.com>\n",
            "Section: utils\n",
            "Priority: optional\n",
            "Installed-Size: 2048\n",
            "Depends: libgtk-3-0 (>= 3.20), libstdc++6\n",
            "Homepage: https://example.com\n",
            "Description: Demo Linux app\n",
            " Extended description line.\n"
        );
        let control_tar_gz = make_tar_gz(&[
            ("./control", control.as_bytes()),
            ("./postinst", b"#!/bin/sh\nexit 0\n"),
        ]);

        let elf = minimal_elf64_x86_64();
        let uos_info = r#"{"appid":"com.example.demo","name":"Demo UOS App","version":"1.4.2","arch":["amd64"]}"#;
        let data_tar_gz = make_tar_gz(&[
            ("./opt/apps/com.example.demo/info", uos_info.as_bytes()),
            ("./opt/apps/com.example.demo/files/bin/demo", &elf),
            (
                "./opt/apps/com.example.demo/files/lib/libflutter_linux_gtk.so",
                &elf,
            ),
        ]);

        let mut deb = Vec::new();
        deb.extend_from_slice(AR_MAGIC);
        deb.extend_from_slice(&make_ar_member("debian-binary", b"2.0\n"));
        deb.extend_from_slice(&make_ar_member("control.tar.gz", &control_tar_gz));
        deb.extend_from_slice(&make_ar_member("data.tar.gz", &data_tar_gz));

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("demo_1.4.2_amd64.deb");
        std::fs::write(&path, deb).unwrap();

        let result = LinuxDebAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        let data = &result.data;

        assert_eq!(data["platform"], "linux");
        assert_eq!(data["format"], "deb");
        assert_eq!(data["identifier"], "com.example.demo");
        assert_eq!(data["name"], "Demo UOS App");
        assert_eq!(data["version"], "1.4.2-1");
        assert_eq!(data["architectures"], json!(["amd64", "x86_64"]));
        assert_eq!(data["debian"]["installedSizeKiB"], 2048);
        assert_eq!(
            data["debian"]["depends"],
            json!(["libgtk-3-0 (>= 3.20)", "libstdc++6"])
        );
        assert_eq!(data["debian"]["maintainerScripts"], json!(["postinst"]));
        assert_eq!(data["debian"]["layout"], "uos");
        assert_eq!(data["techStack"]["runtime"], "flutter");
        assert_eq!(data["contents"]["entryCount"], 3);
        assert_eq!(data["codeSignature"]["signed"], false);
    }
}
