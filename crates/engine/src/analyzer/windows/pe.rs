//! Pure-Rust PE/COFF parser for Windows `.exe` binaries.
//!
//! Reads the DOS/PE headers, COFF machine type, Optional Header subsystem,
//! `RT_VERSION` (`VS_VERSION_INFO`) strings and fixed version info, the PE
//! Certificate Table (`IMAGE_DIRECTORY_ENTRY_SECURITY`) for Authenticode
//! signatures, and common Windows installer signatures (Inno Setup, NSIS, WiX).

use crate::analyzer::der_util;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const RT_VERSION: u32 = 16;
const VS_FFI_SIGNATURE: u32 = 0xFEEF_04BD;
const WIN_CERT_TYPE_PKCS_SIGNED_DATA: u16 = 0x0002;
/// Upper bound for reading `.rsrc` or Authenticode certificate blobs.
const MAX_SECTION_READ: usize = 8 * 1024 * 1024;
/// Bytes scanned from the file tail/overlay when detecting installer wrappers.
const INSTALLER_PROBE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct PeInfo {
    pub architecture: String,
    pub machine: u16,
    pub format: &'static str,
    pub subsystem: &'static str,
    pub section_count: u16,
    pub timestamp: Option<u32>,
    pub fixed_file_version: Option<(u16, u16, u16, u16)>,
    pub fixed_product_version: Option<(u16, u16, u16, u16)>,
    pub version_strings: BTreeMap<String, String>,
    pub installer_type: Option<&'static str>,
    pub authenticode: Option<AuthenticodeInfo>,
}

#[derive(Debug, Clone)]
pub struct AuthenticodeInfo {
    pub size_bytes: u32,
    pub revision: u16,
    pub certificate_type: u16,
    pub authorities: Vec<String>,
}

#[derive(Debug, Clone)]
struct Section {
    virtual_size: u32,
    virtual_address: u32,
    raw_size: u32,
    raw_offset: u32,
}

pub fn parse(path: &Path) -> Result<PeInfo, String> {
    let mut file = File::open(path).map_err(|e| format!("Failed to open PE file: {}", e))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("Failed to stat PE file: {}", e))?
        .len();
    if file_len < 64 {
        return Err("File is too small to be a Windows PE executable".to_string());
    }

    let mut dos = [0u8; 64];
    file.read_exact(&mut dos)
        .map_err(|e| format!("Failed to read DOS header: {}", e))?;
    if &dos[0..2] != b"MZ" {
        return Err("Not a valid Windows PE executable (missing MZ signature)".to_string());
    }
    let pe_offset = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]) as u64;
    if pe_offset + 24 > file_len {
        return Err("Invalid PE header offset".to_string());
    }

    file.seek(SeekFrom::Start(pe_offset))
        .map_err(|e| format!("Failed to seek to PE header: {}", e))?;
    let mut pe_head = [0u8; 24];
    file.read_exact(&mut pe_head)
        .map_err(|e| format!("Failed to read PE header: {}", e))?;
    if &pe_head[0..4] != b"PE\0\0" {
        return Err("Not a valid Windows PE executable (missing PE\\0\\0 signature)".to_string());
    }

    let machine = u16::from_le_bytes([pe_head[4], pe_head[5]]);
    let section_count = u16::from_le_bytes([pe_head[6], pe_head[7]]);
    let timestamp_raw = u32::from_le_bytes([pe_head[8], pe_head[9], pe_head[10], pe_head[11]]);
    let opt_size = u16::from_le_bytes([pe_head[20], pe_head[21]]) as usize;

    let mut opt = vec![0u8; opt_size];
    if opt_size > 0 {
        file.read_exact(&mut opt)
            .map_err(|e| format!("Failed to read PE optional header: {}", e))?;
    }

    let OptionalHeader {
        format,
        subsystem: subsystem_code,
        data_dirs,
    } = parse_optional_header(&opt)?;

    let mut sections = Vec::with_capacity(section_count as usize);
    let mut section_names = Vec::with_capacity(section_count as usize);
    for _ in 0..section_count {
        let mut sh = [0u8; 40];
        if file.read_exact(&mut sh).is_err() {
            break;
        }
        let name_end = sh[0..8].iter().position(|&b| b == 0).unwrap_or(8);
        section_names.push(String::from_utf8_lossy(&sh[..name_end]).into_owned());
        sections.push(Section {
            virtual_size: u32::from_le_bytes([sh[8], sh[9], sh[10], sh[11]]),
            virtual_address: u32::from_le_bytes([sh[12], sh[13], sh[14], sh[15]]),
            raw_size: u32::from_le_bytes([sh[16], sh[17], sh[18], sh[19]]),
            raw_offset: u32::from_le_bytes([sh[20], sh[21], sh[22], sh[23]]),
        });
    }

    // Parse RT_VERSION from Resource Directory (Data Directory #2).
    let mut fixed_file_version = None;
    let mut fixed_product_version = None;
    let mut version_strings = BTreeMap::new();
    if let Some(&(rsrc_rva, rsrc_size)) = data_dirs.get(2)
        && rsrc_rva != 0
        && rsrc_size != 0
        && let Some((rsrc_file_off, rsrc_section_rva)) = find_section_for_rva(&sections, rsrc_rva)
    {
        let read_len = (rsrc_size as usize).min(MAX_SECTION_READ);
        if let Some(rsrc_bytes) = read_slice(&mut file, file_len, rsrc_file_off as u64, read_len)
            && let Some((data_rva, data_size)) = find_version_resource(&rsrc_bytes)
        {
            let version_bytes = if let Some(rel) = data_rva.checked_sub(rsrc_section_rva)
                && (rel as usize)
                    .checked_add(data_size as usize)
                    .is_some_and(|end| end <= rsrc_bytes.len())
            {
                Some(rsrc_bytes[rel as usize..(rel + data_size) as usize].to_vec())
            } else if let Some(off) = rva_to_offset(&sections, data_rva) {
                read_slice(
                    &mut file,
                    file_len,
                    off as u64,
                    (data_size as usize).min(MAX_SECTION_READ),
                )
            } else {
                None
            };
            if let Some(version_bytes) = version_bytes {
                parse_version_info(
                    &version_bytes,
                    &mut fixed_file_version,
                    &mut fixed_product_version,
                    &mut version_strings,
                );
            }
        }
    }

    // Parse Certificate Table (Data Directory #4). Per the PE spec, the first
    // field is a FILE OFFSET (not an RVA).
    let authenticode = data_dirs
        .get(4)
        .copied()
        .filter(|&(offset, size)| offset != 0 && size >= 8)
        .and_then(|(offset, size)| {
            let read_len = (size as usize).min(MAX_SECTION_READ);
            let blob = read_slice(&mut file, file_len, offset as u64, read_len)?;
            parse_authenticode(&blob, size)
        });

    let installer_type = detect_installer(
        &mut file,
        file_len,
        &sections,
        &section_names,
        &version_strings,
    );

    Ok(PeInfo {
        architecture: machine_architecture(machine),
        machine,
        format,
        subsystem: subsystem_name(subsystem_code),
        section_count,
        timestamp: (timestamp_raw != 0).then_some(timestamp_raw),
        fixed_file_version,
        fixed_product_version,
        version_strings,
        installer_type,
        authenticode,
    })
}

struct OptionalHeader {
    format: &'static str,
    subsystem: u16,
    data_dirs: Vec<(u32, u32)>,
}

fn parse_optional_header(opt: &[u8]) -> Result<OptionalHeader, String> {
    if opt.len() < 2 {
        return Err("PE optional header is missing".to_string());
    }
    let magic = u16::from_le_bytes([opt[0], opt[1]]);
    let (format, dd_count_offset, dd_start) = match magic {
        0x010B => ("PE32", 92usize, 96usize),
        0x020B => ("PE32+", 108usize, 112usize),
        other => {
            return Err(format!(
                "Unsupported PE optional header magic: 0x{:04x}",
                other
            ));
        }
    };
    let subsystem = if opt.len() >= 70 {
        u16::from_le_bytes([opt[68], opt[69]])
    } else {
        0
    };
    let mut dirs = Vec::new();
    if opt.len() >= dd_count_offset + 4 {
        let count = u32::from_le_bytes([
            opt[dd_count_offset],
            opt[dd_count_offset + 1],
            opt[dd_count_offset + 2],
            opt[dd_count_offset + 3],
        ])
        .min(16) as usize;
        for i in 0..count {
            let off = dd_start + i * 8;
            if off + 8 > opt.len() {
                break;
            }
            let rva = u32::from_le_bytes([opt[off], opt[off + 1], opt[off + 2], opt[off + 3]]);
            let size = u32::from_le_bytes([opt[off + 4], opt[off + 5], opt[off + 6], opt[off + 7]]);
            dirs.push((rva, size));
        }
    }
    Ok(OptionalHeader {
        format,
        subsystem,
        data_dirs: dirs,
    })
}

fn machine_architecture(machine: u16) -> String {
    match machine {
        0x8664 => "x64".to_string(),
        0x014C => "x86".to_string(),
        0xAA64 => "arm64".to_string(),
        0x01C0 | 0x01C4 => "arm".to_string(),
        0x0200 => "ia64".to_string(),
        other => format!("machine-0x{:04x}", other),
    }
}

fn subsystem_name(code: u16) -> &'static str {
    match code {
        1 => "native",
        2 => "windows-gui",
        3 => "windows-cui",
        7 => "posix-cui",
        9 => "windows-ce-gui",
        10 => "efi-application",
        11 => "efi-boot-service-driver",
        12 => "efi-runtime-driver",
        14 => "xbox",
        _ => "unknown",
    }
}

fn find_section_for_rva(sections: &[Section], rva: u32) -> Option<(u32, u32)> {
    for section in sections {
        let span = section.virtual_size.max(section.raw_size);
        if rva >= section.virtual_address && rva < section.virtual_address.saturating_add(span) {
            let delta = rva - section.virtual_address;
            return Some((section.raw_offset.saturating_add(delta), rva));
        }
    }
    None
}

fn rva_to_offset(sections: &[Section], rva: u32) -> Option<u32> {
    find_section_for_rva(sections, rva).map(|(off, _)| off)
}

fn read_slice(file: &mut File, file_len: u64, offset: u64, len: usize) -> Option<Vec<u8>> {
    if offset >= file_len || len == 0 {
        return None;
    }
    let clamped = (file_len - offset).min(len as u64) as usize;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; clamped];
    file.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// Walks the 3-level PE resource directory (Type -> Name -> Language) to locate
/// `RT_VERSION` (type ID 16) and returns its `(data_rva, data_size)`.
fn find_version_resource(rsrc: &[u8]) -> Option<(u32, u32)> {
    let type_dir = find_resource_entry(rsrc, 0, Some(RT_VERSION))?;
    let name_dir = find_resource_entry(rsrc, type_dir, None)?;
    let lang_entry = find_resource_data_offset(rsrc, name_dir)?;
    let rva = read_u32_le(rsrc, lang_entry)?;
    let size = read_u32_le(rsrc, lang_entry + 4)?;
    Some((rva, size))
}

fn find_resource_entry(rsrc: &[u8], dir_offset: usize, wanted_id: Option<u32>) -> Option<usize> {
    let named = read_u16_le(rsrc, dir_offset + 12)? as usize;
    let id_entries = read_u16_le(rsrc, dir_offset + 14)? as usize;
    let total = named.saturating_add(id_entries).min(512);
    for i in 0..total {
        let entry_off = dir_offset + 16 + i * 8;
        let name_or_id = read_u32_le(rsrc, entry_off)?;
        let offset_to_data = read_u32_le(rsrc, entry_off + 4)?;
        let is_subdir = (offset_to_data & 0x8000_0000) != 0;
        let target = (offset_to_data & 0x7FFF_FFFF) as usize;
        if let Some(wanted) = wanted_id {
            if (name_or_id & 0x8000_0000) == 0 && name_or_id == wanted && is_subdir {
                return Some(target);
            }
        } else if is_subdir {
            return Some(target);
        }
    }
    None
}

fn find_resource_data_offset(rsrc: &[u8], dir_offset: usize) -> Option<usize> {
    let named = read_u16_le(rsrc, dir_offset + 12)? as usize;
    let id_entries = read_u16_le(rsrc, dir_offset + 14)? as usize;
    let total = named.saturating_add(id_entries).min(512);
    for i in 0..total {
        let entry_off = dir_offset + 16 + i * 8;
        let offset_to_data = read_u32_le(rsrc, entry_off + 4)?;
        if (offset_to_data & 0x8000_0000) == 0 {
            return Some(offset_to_data as usize);
        }
    }
    None
}

/// Parses a `VS_VERSION_INFO` resource block for `VS_FIXEDFILEINFO` and
/// `StringFileInfo` key-value pairs.
fn parse_version_info(
    bytes: &[u8],
    fixed_file: &mut Option<(u16, u16, u16, u16)>,
    fixed_product: &mut Option<(u16, u16, u16, u16)>,
    strings: &mut BTreeMap<String, String>,
) {
    // Locate VS_FIXEDFILEINFO by its 4-byte signature 0xFEEF04BD.
    if let Some(sig_pos) = bytes
        .windows(4)
        .position(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]) == VS_FFI_SIGNATURE)
        && sig_pos + 24 <= bytes.len()
    {
        let file_ms = read_u32_le(bytes, sig_pos + 8).unwrap_or(0);
        let file_ls = read_u32_le(bytes, sig_pos + 12).unwrap_or(0);
        let prod_ms = read_u32_le(bytes, sig_pos + 16).unwrap_or(0);
        let prod_ls = read_u32_le(bytes, sig_pos + 20).unwrap_or(0);
        *fixed_file = Some((
            (file_ms >> 16) as u16,
            (file_ms & 0xFFFF) as u16,
            (file_ls >> 16) as u16,
            (file_ls & 0xFFFF) as u16,
        ));
        *fixed_product = Some((
            (prod_ms >> 16) as u16,
            (prod_ms & 0xFFFF) as u16,
            (prod_ls >> 16) as u16,
            (prod_ls & 0xFFFF) as u16,
        ));
    }

    // Walk the root VS_VERSION_INFO node and its StringFileInfo children.
    let Some((root_len, root_val_len, root_key, after_key)) = read_version_node_header(bytes, 0)
    else {
        return;
    };
    if root_key != "VS_VERSION_INFO" {
        return;
    }
    let root_end = (root_len as usize).min(bytes.len());
    let mut cursor = align4(align4(after_key).saturating_add(root_val_len as usize));

    while cursor + 6 <= root_end {
        let Some((child_len, _, child_key, child_after_key)) =
            read_version_node_header(bytes, cursor)
        else {
            break;
        };
        if child_len < 6 {
            break;
        }
        let child_end = cursor.saturating_add(child_len as usize).min(root_end);
        if child_key == "StringFileInfo" {
            parse_string_file_info(bytes, align4(child_after_key), child_end, strings);
        }
        cursor = align4(child_end);
    }
}

fn parse_string_file_info(
    bytes: &[u8],
    mut cursor: usize,
    end: usize,
    strings: &mut BTreeMap<String, String>,
) {
    while cursor + 6 <= end {
        let Some((table_len, _, _, table_after_key)) = read_version_node_header(bytes, cursor)
        else {
            break;
        };
        if table_len < 6 {
            break;
        }
        let table_end = cursor.saturating_add(table_len as usize).min(end);
        let mut entry_cursor = align4(table_after_key);
        while entry_cursor + 6 <= table_end {
            let Some((str_len, val_words, key, after_key)) =
                read_version_node_header(bytes, entry_cursor)
            else {
                break;
            };
            if str_len < 6 {
                break;
            }
            let entry_end = entry_cursor.saturating_add(str_len as usize).min(table_end);
            let val_start = align4(after_key);
            if val_words > 0 && val_start < entry_end {
                let max_bytes = (val_words as usize)
                    .saturating_mul(2)
                    .min(entry_end - val_start);
                if let Some(value) = read_utf16le_slice(&bytes[val_start..val_start + max_bytes]) {
                    let trimmed = value.trim();
                    if !key.is_empty() && !trimmed.is_empty() {
                        strings.entry(key).or_insert_with(|| trimmed.to_string());
                    }
                }
            }
            entry_cursor = align4(entry_end);
        }
        cursor = align4(table_end);
    }
}

fn read_version_node_header(bytes: &[u8], offset: usize) -> Option<(u16, u16, String, usize)> {
    let w_length = read_u16_le(bytes, offset)?;
    let w_value_length = read_u16_le(bytes, offset + 2)?;
    let _w_type = read_u16_le(bytes, offset + 4)?;
    let (key, next) = read_utf16le_z(bytes, offset + 6)?;
    Some((w_length, w_value_length, key, next))
}

fn read_utf16le_z(bytes: &[u8], offset: usize) -> Option<(String, usize)> {
    let mut units = Vec::new();
    let mut pos = offset;
    while pos + 2 <= bytes.len() {
        let unit = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
        pos += 2;
        if unit == 0 {
            return Some((String::from_utf16_lossy(&units), pos));
        }
        units.push(unit);
    }
    None
}

fn read_utf16le_slice(slice: &[u8]) -> Option<String> {
    let mut units = Vec::with_capacity(slice.len() / 2);
    for &chunk in slice.as_chunks::<2>().0 {
        let unit = u16::from_le_bytes(chunk);
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    Some(String::from_utf16_lossy(&units))
}

fn parse_authenticode(blob: &[u8], table_size: u32) -> Option<AuthenticodeInfo> {
    if blob.len() < 8 {
        return None;
    }
    let dw_length = read_u32_le(blob, 0)?;
    let w_revision = read_u16_le(blob, 4)?;
    let w_cert_type = read_u16_le(blob, 6)?;
    if dw_length < 8 {
        return None;
    }
    let pkcs7_end = (dw_length as usize).min(blob.len());
    let authorities = if w_cert_type == WIN_CERT_TYPE_PKCS_SIGNED_DATA {
        der_util::extract_common_names(&blob[8..pkcs7_end])
    } else {
        Vec::new()
    };
    Some(AuthenticodeInfo {
        size_bytes: table_size,
        revision: w_revision,
        certificate_type: w_cert_type,
        authorities,
    })
}

fn detect_installer(
    file: &mut File,
    file_len: u64,
    sections: &[Section],
    section_names: &[String],
    version_strings: &BTreeMap<String, String>,
) -> Option<&'static str> {
    if section_names.iter().any(|name| name == ".wixburn") {
        return Some("wix-burn");
    }
    if section_names.iter().any(|name| name == ".ndata") {
        return Some("nsis");
    }
    if let Some(desc) = version_strings.get("FileDescription") {
        let lower = desc.to_ascii_lowercase();
        if lower.contains("inno setup") {
            return Some("inno-setup");
        }
        if lower.contains("nullsoft") || lower.contains("nsis") {
            return Some("nsis");
        }
        if lower.contains("squirrel") {
            return Some("squirrel");
        }
    }

    // Probe the PE overlay (bytes after the last section) and tail for well-known
    // installer magic strings.
    let overlay_start = sections
        .iter()
        .map(|s| s.raw_offset as u64 + s.raw_size as u64)
        .max()
        .unwrap_or(0);
    let probes: [Option<Vec<u8>>; 2] = [
        read_slice(file, file_len, overlay_start, INSTALLER_PROBE_BYTES),
        (file_len > INSTALLER_PROBE_BYTES as u64).then(|| {
            read_slice(
                file,
                file_len,
                file_len.saturating_sub(INSTALLER_PROBE_BYTES as u64),
                INSTALLER_PROBE_BYTES,
            )
            .unwrap_or_default()
        }),
    ];
    for buf in probes.into_iter().flatten() {
        if contains_bytes(&buf, b"Inno Setup Setup Data")
            || contains_bytes(&buf, b"Inno Setup Messages")
        {
            return Some("inno-setup");
        }
        if contains_bytes(&buf, b"NullsoftInst") {
            return Some("nsis");
        }
        if contains_bytes(&buf, b".wixburn") {
            return Some("wix-burn");
        }
    }
    None
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn align4(offset: usize) -> usize {
    (offset + 3) & !3
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Option<u16> {
    let chunk: [u8; 2] = bytes.get(offset..offset + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(chunk))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let chunk: [u8; 4] = bytes.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(chunk))
}

#[cfg(test)]
pub(crate) mod test_helpers {
    use super::*;

    /// Builds a minimal valid PE32+ executable with an optional `VS_VERSION_INFO`
    /// resource and optional Authenticode PKCS#7 certificate table.
    pub fn build_synthetic_pe(
        machine: u16,
        version: (u16, u16, u16, u16),
        strings: &[(&str, &str)],
        signer_cn: Option<&str>,
        overlay_marker: Option<&[u8]>,
    ) -> Vec<u8> {
        let mut buf = vec![0u8; 0x400];
        // DOS header
        buf[0..2].copy_from_slice(b"MZ");
        let pe_offset: u32 = 0x80;
        buf[60..64].copy_from_slice(&pe_offset.to_le_bytes());

        // PE signature + COFF header (24 bytes at 0x80)
        let p = pe_offset as usize;
        buf[p..p + 4].copy_from_slice(b"PE\0\0");
        buf[p + 4..p + 6].copy_from_slice(&machine.to_le_bytes());
        buf[p + 6..p + 8].copy_from_slice(&1u16.to_le_bytes()); // 1 section (.rsrc)
        buf[p + 8..p + 12].copy_from_slice(&1_700_000_000u32.to_le_bytes());
        let opt_size: u16 = 240; // PE32+ with 16 data directories
        buf[p + 20..p + 22].copy_from_slice(&opt_size.to_le_bytes());

        // Optional header PE32+ at p + 24
        let opt = p + 24;
        buf[opt..opt + 2].copy_from_slice(&0x020Bu16.to_le_bytes()); // PE32+
        buf[opt + 68..opt + 70].copy_from_slice(&2u16.to_le_bytes()); // WINDOWS_GUI
        buf[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes()); // NumberOfRvaAndSizes

        // Build .rsrc section containing RT_VERSION
        let rsrc_rva: u32 = 0x2000;
        let rsrc_raw_off: u32 = 0x400;
        let rsrc = build_rsrc_section(rsrc_rva, version, strings);
        let rsrc_size = rsrc.len() as u32;

        // Data Directory #2 (Resource Table)
        let dd2 = opt + 112 + 2 * 8;
        buf[dd2..dd2 + 4].copy_from_slice(&rsrc_rva.to_le_bytes());
        buf[dd2 + 4..dd2 + 8].copy_from_slice(&rsrc_size.to_le_bytes());

        // Section header #0 (.rsrc) immediately after optional header
        let sh = opt + opt_size as usize;
        buf[sh..sh + 5].copy_from_slice(b".rsrc");
        buf[sh + 8..sh + 12].copy_from_slice(&rsrc_size.to_le_bytes());
        buf[sh + 12..sh + 16].copy_from_slice(&rsrc_rva.to_le_bytes());
        buf[sh + 16..sh + 20].copy_from_slice(&rsrc_size.to_le_bytes());
        buf[sh + 20..sh + 24].copy_from_slice(&rsrc_raw_off.to_le_bytes());

        buf.extend_from_slice(&rsrc);

        if let Some(marker) = overlay_marker {
            buf.extend_from_slice(marker);
        }

        if let Some(cn) = signer_cn {
            // Align to 8 bytes before Certificate Table
            while !buf.len().is_multiple_of(8) {
                buf.push(0);
            }
            let cert_offset = buf.len() as u32;
            let mut der = Vec::new();
            der.extend_from_slice(&[0x30, 0x80]);
            der.extend_from_slice(&[0x06, 0x03, 0x55, 0x04, 0x03]); // OID CN
            der.push(0x0C);
            der.push(cn.len() as u8);
            der.extend_from_slice(cn.as_bytes());
            let total_len = (8 + der.len()) as u32;
            buf.extend_from_slice(&total_len.to_le_bytes());
            buf.extend_from_slice(&0x0200u16.to_le_bytes()); // WIN_CERT_REVISION_2_0
            buf.extend_from_slice(&WIN_CERT_TYPE_PKCS_SIGNED_DATA.to_le_bytes());
            buf.extend_from_slice(&der);

            let dd4 = opt + 112 + 4 * 8;
            buf[dd4..dd4 + 4].copy_from_slice(&cert_offset.to_le_bytes());
            buf[dd4 + 4..dd4 + 8].copy_from_slice(&total_len.to_le_bytes());
        }

        buf
    }

    fn build_rsrc_section(
        rsrc_rva: u32,
        version: (u16, u16, u16, u16),
        strings: &[(&str, &str)],
    ) -> Vec<u8> {
        // Layout:
        // 0x00: Root dir (16 + 8 = 24 bytes) -> entry ID 16 -> subdir at 0x18
        // 0x18: Name dir (16 + 8 = 24 bytes) -> entry ID 1 -> subdir at 0x30
        // 0x30: Lang dir (16 + 8 = 24 bytes) -> entry ID 1033 -> data entry at 0x48
        // 0x48: IMAGE_RESOURCE_DATA_ENTRY (16 bytes) -> RVA rsrc_rva + 0x58
        // 0x58: VS_VERSION_INFO blob
        let version_blob = build_vs_version_info(version, strings);
        let mut rsrc = vec![0u8; 0x58];

        // Root dir
        rsrc[14..16].copy_from_slice(&1u16.to_le_bytes());
        rsrc[16..20].copy_from_slice(&RT_VERSION.to_le_bytes());
        rsrc[20..24].copy_from_slice(&(0x8000_0000u32 | 0x18).to_le_bytes());

        // Name dir
        rsrc[0x18 + 14..0x18 + 16].copy_from_slice(&1u16.to_le_bytes());
        rsrc[0x18 + 16..0x18 + 20].copy_from_slice(&1u32.to_le_bytes());
        rsrc[0x18 + 20..0x18 + 24].copy_from_slice(&(0x8000_0000u32 | 0x30).to_le_bytes());

        // Lang dir
        rsrc[0x30 + 14..0x30 + 16].copy_from_slice(&1u16.to_le_bytes());
        rsrc[0x30 + 16..0x30 + 20].copy_from_slice(&1033u32.to_le_bytes());
        rsrc[0x30 + 20..0x30 + 24].copy_from_slice(&0x48u32.to_le_bytes());

        // Data entry
        rsrc[0x48..0x4C].copy_from_slice(&(rsrc_rva + 0x58).to_le_bytes());
        rsrc[0x4C..0x50].copy_from_slice(&(version_blob.len() as u32).to_le_bytes());

        rsrc.extend_from_slice(&version_blob);
        rsrc
    }

    fn build_vs_version_info(version: (u16, u16, u16, u16), strings: &[(&str, &str)]) -> Vec<u8> {
        let mut string_entries = Vec::new();
        for (k, v) in strings {
            pad4(&mut string_entries);
            let mut node = Vec::new();
            let val_units: Vec<u16> = v.encode_utf16().chain(std::iter::once(0)).collect();
            push_node_header(&mut node, val_units.len() as u16, 1, k);
            pad4(&mut node);
            for u in val_units {
                node.extend_from_slice(&u.to_le_bytes());
            }
            patch_len(&mut node);
            string_entries.extend_from_slice(&node);
        }

        let mut string_table = Vec::new();
        push_node_header(&mut string_table, 0, 1, "040904b0");
        pad4(&mut string_table);
        string_table.extend_from_slice(&string_entries);
        patch_len(&mut string_table);

        let mut sfi = Vec::new();
        push_node_header(&mut sfi, 0, 1, "StringFileInfo");
        pad4(&mut sfi);
        sfi.extend_from_slice(&string_table);
        patch_len(&mut sfi);

        // VS_FIXEDFILEINFO (52 bytes)
        let mut ffi = vec![0u8; 52];
        ffi[0..4].copy_from_slice(&VS_FFI_SIGNATURE.to_le_bytes());
        let ms = ((version.0 as u32) << 16) | (version.1 as u32);
        let ls = ((version.2 as u32) << 16) | (version.3 as u32);
        ffi[8..12].copy_from_slice(&ms.to_le_bytes());
        ffi[12..16].copy_from_slice(&ls.to_le_bytes());
        ffi[16..20].copy_from_slice(&ms.to_le_bytes());
        ffi[20..24].copy_from_slice(&ls.to_le_bytes());

        let mut root = Vec::new();
        push_node_header(&mut root, ffi.len() as u16, 0, "VS_VERSION_INFO");
        pad4(&mut root);
        root.extend_from_slice(&ffi);
        pad4(&mut root);
        root.extend_from_slice(&sfi);
        patch_len(&mut root);
        root
    }

    fn push_node_header(buf: &mut Vec<u8>, value_len: u16, node_type: u16, key: &str) {
        buf.extend_from_slice(&0u16.to_le_bytes()); // placeholder wLength
        buf.extend_from_slice(&value_len.to_le_bytes());
        buf.extend_from_slice(&node_type.to_le_bytes());
        for u in key.encode_utf16().chain(std::iter::once(0)) {
            buf.extend_from_slice(&u.to_le_bytes());
        }
    }

    fn pad4(buf: &mut Vec<u8>) {
        while !buf.len().is_multiple_of(4) {
            buf.push(0);
        }
    }

    fn patch_len(buf: &mut [u8]) {
        let len = buf.len() as u16;
        buf[0..2].copy_from_slice(&len.to_le_bytes());
    }
}
