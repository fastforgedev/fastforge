use crate::analyzer::{artifact_fields, command, elf, json_util};
use fastforge_core::{AnalyzeConfig, AnalyzeError, AnalyzeResult, AppAnalyzer};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;

const APPIMAGE_TYPE1_MAGIC: [u8; 3] = [0x41, 0x49, 0x01]; // "AI\x01"
const APPIMAGE_TYPE2_MAGIC: [u8; 3] = [0x41, 0x49, 0x02]; // "AI\x02"
const SQUASHFS_MAGIC_LE: [u8; 4] = *b"hsqs";
/// Maximum bytes scanned from an AppImage when searching for SquashFS superblock
/// and embedded desktop entries without external tools.
const MAX_PROBE_BYTES: usize = 8 * 1024 * 1024;

pub struct LinuxAppImageAnalyzer;

impl AppAnalyzer for LinuxAppImageAnalyzer {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        "linux-appimage"
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_analyze(&self, config: &AnalyzeConfig) -> Result<AnalyzeResult, AnalyzeError> {
        let appimage_path = Path::new(&config.path);
        if !appimage_path.is_file() {
            return Err(AnalyzeError::NotFound(format!(
                "AppImage not found: {}",
                config.path
            )));
        }

        let probe = read_prefix(appimage_path, MAX_PROBE_BYTES).map_err(AnalyzeError::Io)?;
        let elf_info = elf::parse(&probe).ok_or_else(|| {
            AnalyzeError::Parse("Not a valid AppImage (missing ELF header)".to_string())
        })?;

        let appimage_type = detect_type(&probe);
        let squashfs_offset = find_squashfs_offset(&probe, elf_info.end_offset as usize);
        let squashfs = squashfs_offset.and_then(|offset| parse_squashfs_superblock(&probe, offset));

        if appimage_type.is_none() && squashfs.is_none() {
            return Err(AnalyzeError::Parse(
                "ELF binary does not carry AppImage magic or a SquashFS payload".to_string(),
            ));
        }

        let desktop_text = extract_desktop_entry(appimage_path, &probe, squashfs_offset);
        let desktop = desktop_text.as_deref().map(parse_desktop_entry);

        let stem = appimage_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned());
        let desktop_field = |key: &str| {
            desktop
                .as_ref()
                .and_then(|map| map.get(key))
                .cloned()
                .filter(|v| !v.is_empty())
        };

        let identifier = desktop_field("StartupWMClass")
            .or_else(|| desktop_field("X-AppImage-Name"))
            .or_else(|| desktop_field("Name"))
            .or_else(|| stem.clone());
        let name = desktop_field("Name").or(stem);
        let version = desktop_field("X-AppImage-Version").or_else(|| desktop_field("Version"));

        let update_info =
            elf::section_bytes(&elf_info, &probe, ".upd_info").and_then(read_nonempty_c_string);

        let sig_section = elf::section_bytes(&elf_info, &probe, ".sha256_sig");
        let sig_has_data = sig_section.is_some_and(|bytes| bytes.iter().any(|&b| b != 0));
        let key_section = elf::section_bytes(&elf_info, &probe, ".sig_key");
        let has_public_key = key_section.is_some_and(|bytes| bytes.iter().any(|&b| b != 0));

        let mut appimage_meta = Map::new();
        let resolved_type = appimage_type.unwrap_or(2);
        appimage_meta.insert("type".to_string(), json!(resolved_type));
        appimage_meta.insert(
            "elfClass".to_string(),
            Value::String(elf_info.class.to_string()),
        );
        appimage_meta.insert(
            "elfType".to_string(),
            Value::String(elf_info.object_type.to_string()),
        );
        json_util::insert_number(
            &mut appimage_meta,
            "payloadOffset",
            squashfs_offset.map(|off| off as u64),
        );
        json_util::insert_text(&mut appimage_meta, "updateInfo", update_info);
        if let Some(sq) = squashfs {
            appimage_meta.insert("squashfs".to_string(), sq);
        }
        if let Some(desktop_map) = desktop {
            let obj: Map<String, Value> = desktop_map
                .into_iter()
                .map(|(k, v)| (k, Value::String(v)))
                .collect();
            json_util::insert_object(&mut appimage_meta, "desktopEntry", obj);
        }

        let mut code_signature = Map::new();
        code_signature.insert("signed".to_string(), Value::Bool(sig_has_data));
        if sig_has_data {
            code_signature.insert(
                "format".to_string(),
                Value::String("appimage-elf-section".to_string()),
            );
            code_signature.insert("hasPublicKey".to_string(), Value::Bool(has_public_key));
        }

        let mut data = Map::new();
        data.insert("platform".to_string(), Value::String("linux".to_string()));
        data.insert("format".to_string(), Value::String("appimage".to_string()));
        json_util::insert_text(&mut data, "identifier", identifier);
        json_util::insert_text(&mut data, "name", name);
        json_util::insert_text(&mut data, "version", version);
        data.append(&mut artifact_fields(appimage_path));
        json_util::insert_text_array(
            &mut data,
            "architectures",
            Some(vec![elf_info.architecture]),
        );
        json_util::insert_object(&mut data, "appImage", appimage_meta);
        json_util::insert_object(&mut data, "codeSignature", code_signature);

        log::info!("AppImage analysis completed for {}", config.path);
        Ok(AnalyzeResult::new(true, Value::Object(data)))
    }
}

fn detect_type(bytes: &[u8]) -> Option<u8> {
    if bytes.len() < 11 {
        return None;
    }
    if bytes[8..11] == APPIMAGE_TYPE2_MAGIC {
        Some(2)
    } else if bytes[8..11] == APPIMAGE_TYPE1_MAGIC {
        Some(1)
    } else {
        None
    }
}

fn find_squashfs_offset(bytes: &[u8], elf_end: usize) -> Option<usize> {
    if elf_end + 96 <= bytes.len() && bytes[elf_end..elf_end + 4] == SQUASHFS_MAGIC_LE {
        return Some(elf_end);
    }
    let search_start = elf_end.min(bytes.len());
    bytes[search_start..]
        .windows(4)
        .position(|w| w == SQUASHFS_MAGIC_LE)
        .map(|pos| search_start + pos)
}

fn parse_squashfs_superblock(bytes: &[u8], offset: usize) -> Option<Value> {
    let sb = bytes.get(offset..offset + 96)?;
    if sb[0..4] != SQUASHFS_MAGIC_LE {
        return None;
    }
    let inode_count = u32::from_le_bytes([sb[4], sb[5], sb[6], sb[7]]);
    let block_size = u32::from_le_bytes([sb[12], sb[13], sb[14], sb[15]]);
    let compression_id = u16::from_le_bytes([sb[20], sb[21]]);
    let major = u16::from_le_bytes([sb[28], sb[29]]);
    let minor = u16::from_le_bytes([sb[30], sb[31]]);
    let bytes_used = u64::from_le_bytes([
        sb[40], sb[41], sb[42], sb[43], sb[44], sb[45], sb[46], sb[47],
    ]);

    let compression = match compression_id {
        1 => "gzip",
        2 => "lzma",
        3 => "lzo",
        4 => "xz",
        5 => "lz4",
        6 => "zstd",
        _ => "unknown",
    };

    Some(json!({
        "version": format!("{}.{}", major, minor),
        "compression": compression,
        "inodeCount": inode_count,
        "blockSize": block_size,
        "bytesUsed": bytes_used,
    }))
}

fn extract_desktop_entry(
    appimage_path: &Path,
    probe: &[u8],
    squashfs_offset: Option<usize>,
) -> Option<String> {
    // 1. Scan raw payload bytes for an uncompressed `[Desktop Entry]` block
    //    (covers uncompressed SquashFS images and synthetic payloads).
    let start = squashfs_offset.unwrap_or(0).min(probe.len());
    if let Some(desktop) = scan_desktop_text(&probe[start..]) {
        return Some(desktop);
    }

    // 2. If `unsquashfs` is available on the host, list & extract the root `.desktop` file.
    if let Some(offset) = squashfs_offset {
        return extract_desktop_with_unsquashfs(appimage_path, offset);
    }
    None
}

fn scan_desktop_text(slice: &[u8]) -> Option<String> {
    const MARKER: &[u8] = b"[Desktop Entry]";
    let pos = slice.windows(MARKER.len()).position(|w| w == MARKER)?;
    let tail = &slice[pos..];
    let mut end = 0usize;
    while end < tail.len().min(8192) {
        let b = tail[end];
        if b == 0 {
            break;
        }
        // Stop on non-UTF8 / binary control characters other than whitespace.
        if b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t') {
            break;
        }
        end += 1;
    }
    let text = std::str::from_utf8(&tail[..end]).ok()?.trim().to_string();
    text.contains('=').then_some(text)
}

fn extract_desktop_with_unsquashfs(appimage_path: &Path, offset: usize) -> Option<String> {
    let offset_str = offset.to_string();
    let path_str = appimage_path.to_string_lossy().into_owned();
    let listing = command::run("unsquashfs", &["-o", &offset_str, "-ls", &path_str])?;
    if !listing.success {
        return None;
    }
    let desktop_rel = listing
        .stdout_text()
        .lines()
        .map(str::trim)
        .find(|line| line.ends_with(".desktop") && line.matches('/').count() <= 1)?
        .trim_start_matches("squashfs-root/")
        .to_string();

    let temp = tempfile::tempdir().ok()?;
    let dest = temp.path().join("extract");
    let dest_str = dest.to_string_lossy().into_owned();
    let extracted = command::run(
        "unsquashfs",
        &["-o", &offset_str, "-d", &dest_str, &path_str, &desktop_rel],
    )?;
    if !extracted.success {
        return None;
    }
    std::fs::read_to_string(dest.join(&desktop_rel)).ok()
}

fn parse_desktop_entry(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut in_desktop_section = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_desktop_section = line == "[Desktop Entry]";
            continue;
        }
        if !in_desktop_section {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            let value = value.trim();
            if !key.is_empty() && !value.is_empty() {
                map.entry(key.to_string())
                    .or_insert_with(|| value.to_string());
            }
        }
    }
    map
}

fn read_nonempty_c_string(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let text = String::from_utf8(bytes[..end].to_vec()).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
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

    /// Builds a minimal valid Type 2 AppImage with ELF64 header, optional
    /// `.sha256_sig` / `.upd_info` sections, a SquashFS 4.0 superblock, and an
    /// embedded `.desktop` entry.
    pub fn build_synthetic_appimage(signed: bool) -> Vec<u8> {
        let shstrtab: &[u8] = b"\0.shstrtab\0.sha256_sig\0.sig_key\0.upd_info\0";
        let sig_bytes: &[u8] = if signed {
            b"FAKE_APPIMAGE_PGP_SIGNATURE"
        } else {
            &[0u8; 32]
        };
        let key_bytes: &[u8] = if signed {
            b"FAKE_PUBLIC_KEY"
        } else {
            &[0u8; 16]
        };
        let upd_bytes: &[u8] = b"gh-releases-zsync|example|demo|latest|demo-*.AppImage.zsync\0";

        let shstrtab_off = 64u64;
        let sig_off = shstrtab_off + shstrtab.len() as u64;
        let key_off = sig_off + sig_bytes.len() as u64;
        let upd_off = key_off + key_bytes.len() as u64;
        let sh_table_off = (upd_off + upd_bytes.len() as u64 + 7) & !7;

        let mut buf = vec![0u8; sh_table_off as usize];
        // ELF64 header
        buf[0..4].copy_from_slice(&[0x7f, b'E', b'L', b'F']);
        buf[4] = 2; // ELF64
        buf[5] = 1; // little endian
        buf[6] = 1; // version
        buf[8..11].copy_from_slice(&APPIMAGE_TYPE2_MAGIC);
        buf[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        buf[18..20].copy_from_slice(&0x3Eu16.to_le_bytes()); // x86_64
        buf[40..48].copy_from_slice(&sh_table_off.to_le_bytes()); // e_shoff
        buf[58..60].copy_from_slice(&64u16.to_le_bytes()); // e_shentsize
        buf[60..62].copy_from_slice(&5u16.to_le_bytes()); // e_shnum
        buf[62..64].copy_from_slice(&1u16.to_le_bytes()); // e_shstrndx = 1

        buf[shstrtab_off as usize..shstrtab_off as usize + shstrtab.len()]
            .copy_from_slice(shstrtab);
        buf[sig_off as usize..sig_off as usize + sig_bytes.len()].copy_from_slice(sig_bytes);
        buf[key_off as usize..key_off as usize + key_bytes.len()].copy_from_slice(key_bytes);
        buf[upd_off as usize..upd_off as usize + upd_bytes.len()].copy_from_slice(upd_bytes);

        let push_sh = |buf: &mut Vec<u8>, name_off: u32, sh_type: u32, off: u64, size: u64| {
            let mut sh = [0u8; 64];
            sh[0..4].copy_from_slice(&name_off.to_le_bytes());
            sh[4..8].copy_from_slice(&sh_type.to_le_bytes());
            sh[24..32].copy_from_slice(&off.to_le_bytes());
            sh[32..40].copy_from_slice(&size.to_le_bytes());
            buf.extend_from_slice(&sh);
        };
        push_sh(&mut buf, 0, 0, 0, 0); // null section
        push_sh(&mut buf, 1, 3, shstrtab_off, shstrtab.len() as u64); // .shstrtab
        push_sh(&mut buf, 11, 1, sig_off, sig_bytes.len() as u64); // .sha256_sig
        push_sh(&mut buf, 23, 1, key_off, key_bytes.len() as u64); // .sig_key
        push_sh(&mut buf, 32, 1, upd_off, upd_bytes.len() as u64); // .upd_info

        // SquashFS 4.0 superblock immediately after ELF section table
        let mut sb = [0u8; 96];
        sb[0..4].copy_from_slice(&SQUASHFS_MAGIC_LE);
        sb[4..8].copy_from_slice(&42u32.to_le_bytes()); // inode_count
        sb[12..16].copy_from_slice(&131072u32.to_le_bytes()); // block_size
        sb[20..22].copy_from_slice(&4u16.to_le_bytes()); // xz
        sb[28..30].copy_from_slice(&4u16.to_le_bytes()); // major 4
        sb[30..32].copy_from_slice(&0u16.to_le_bytes()); // minor 0
        sb[40..48].copy_from_slice(&1024u64.to_le_bytes()); // bytes_used
        buf.extend_from_slice(&sb);

        let desktop = concat!(
            "[Desktop Entry]\n",
            "Type=Application\n",
            "Name=Demo AppImage\n",
            "Exec=demo\n",
            "Icon=demo\n",
            "Categories=Utility;\n",
            "StartupWMClass=com.example.demo\n",
            "X-AppImage-Version=1.9.0\n"
        );
        buf.extend_from_slice(desktop.as_bytes());
        buf.push(0);
        buf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyzes_signed_type2_appimage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Demo-1.9.0-x86_64.AppImage");
        std::fs::write(&path, test_helpers::build_synthetic_appimage(true)).unwrap();

        let result = LinuxAppImageAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        let data = &result.data;

        assert_eq!(data["platform"], "linux");
        assert_eq!(data["format"], "appimage");
        assert_eq!(data["identifier"], "com.example.demo");
        assert_eq!(data["name"], "Demo AppImage");
        assert_eq!(data["version"], "1.9.0");
        assert_eq!(data["architectures"], json!(["x86_64"]));
        assert_eq!(data["appImage"]["type"], 2);
        assert_eq!(data["appImage"]["squashfs"]["compression"], "xz");
        assert_eq!(data["appImage"]["squashfs"]["inodeCount"], 42);
        assert_eq!(data["appImage"]["desktopEntry"]["Exec"], "demo");
        assert!(
            data["appImage"]["updateInfo"]
                .as_str()
                .unwrap()
                .starts_with("gh-releases-zsync|")
        );
        assert_eq!(data["codeSignature"]["signed"], true);
        assert_eq!(data["codeSignature"]["hasPublicKey"], true);
    }

    #[test]
    fn treats_zero_filled_sig_section_as_unsigned() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Unsigned.AppImage");
        std::fs::write(&path, test_helpers::build_synthetic_appimage(false)).unwrap();

        let result = LinuxAppImageAnalyzer::new()
            .analyze(AnalyzeConfig::new(path.to_string_lossy().into_owned()))
            .unwrap();
        assert_eq!(result.data["codeSignature"]["signed"], false);
    }
}
