//! Minimal pure-Rust ELF binary header & section reader.
//!
//! Used by Linux analyzers (`.deb`, `.AppImage`) to identify CPU architectures,
//! locate appended payloads (SquashFS in Type 2 AppImages), and inspect ELF
//! signature sections (`.sha256_sig`, `.sig_key`, `.upd_info`).

const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElfInfo {
    /// `"ELF32"` or `"ELF64"`.
    pub class: &'static str,
    /// `"little"` or `"big"`.
    pub endianness: &'static str,
    /// Canonical architecture name (e.g. `"x86_64"`, `"aarch64"`, `"loongarch64"`).
    pub architecture: String,
    /// ELF object type (e.g. `"executable"`, `"shared"`, `"relocatable"`).
    pub object_type: &'static str,
    /// Computed byte offset right past the ELF headers, segments, and sections.
    pub end_offset: u64,
    /// Names of ELF sections, if the section header string table is present within `bytes`.
    pub sections: Vec<ElfSection>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElfSection {
    pub name: String,
    pub offset: u64,
    pub size: u64,
}

/// Parses an ELF header (and optional section table) from `bytes`.
pub fn parse(bytes: &[u8]) -> Option<ElfInfo> {
    if bytes.len() < 52 || bytes[0..4] != ELF_MAGIC {
        return None;
    }

    let is_64 = match bytes[4] {
        1 => false,
        2 => true,
        _ => return None,
    };
    let little = match bytes[5] {
        1 => true,
        2 => false,
        _ => return None,
    };

    if is_64 && bytes.len() < 64 {
        return None;
    }

    let e_type = read_u16(bytes, 16, little)?;
    let e_machine = read_u16(bytes, 18, little)?;

    let (e_phoff, e_shoff, e_phentsize, e_phnum, e_shentsize, e_shnum, e_shstrndx) = if is_64 {
        (
            read_u64(bytes, 32, little)?,
            read_u64(bytes, 40, little)?,
            read_u16(bytes, 54, little)? as u64,
            read_u16(bytes, 56, little)? as u64,
            read_u16(bytes, 58, little)? as u64,
            read_u16(bytes, 60, little)? as u64,
            read_u16(bytes, 62, little)? as usize,
        )
    } else {
        (
            read_u32(bytes, 28, little)? as u64,
            read_u32(bytes, 32, little)? as u64,
            read_u16(bytes, 42, little)? as u64,
            read_u16(bytes, 44, little)? as u64,
            read_u16(bytes, 46, little)? as u64,
            read_u16(bytes, 48, little)? as u64,
            read_u16(bytes, 50, little)? as usize,
        )
    };

    let mut end_offset = if is_64 { 64u64 } else { 52u64 };

    if e_phoff > 0 && e_phnum > 0 && e_phentsize >= if is_64 { 56 } else { 32 } {
        end_offset = end_offset.max(e_phoff.saturating_add(e_phnum.saturating_mul(e_phentsize)));
        for index in 0..e_phnum.min(256) {
            let base = e_phoff.saturating_add(index.saturating_mul(e_phentsize)) as usize;
            let (p_offset, p_filesz) = if is_64 {
                let Some(off) = read_u64(bytes, base + 8, little) else {
                    break;
                };
                let Some(sz) = read_u64(bytes, base + 32, little) else {
                    break;
                };
                (off, sz)
            } else {
                let Some(off) = read_u32(bytes, base + 4, little) else {
                    break;
                };
                let Some(sz) = read_u32(bytes, base + 16, little) else {
                    break;
                };
                (off as u64, sz as u64)
            };
            end_offset = end_offset.max(p_offset.saturating_add(p_filesz));
        }
    }

    let mut raw_sections: Vec<(u32, u32, u64, u64)> = Vec::new();
    if e_shoff > 0 && e_shnum > 0 && e_shentsize >= if is_64 { 64 } else { 40 } {
        end_offset = end_offset.max(e_shoff.saturating_add(e_shnum.saturating_mul(e_shentsize)));
        for index in 0..e_shnum.min(4096) {
            let base = e_shoff.saturating_add(index.saturating_mul(e_shentsize)) as usize;
            let Some(sh_name) = read_u32(bytes, base, little) else {
                break;
            };
            let Some(sh_type) = read_u32(bytes, base + 4, little) else {
                break;
            };
            let (sh_offset, sh_size) = if is_64 {
                let Some(off) = read_u64(bytes, base + 24, little) else {
                    break;
                };
                let Some(sz) = read_u64(bytes, base + 32, little) else {
                    break;
                };
                (off, sz)
            } else {
                let Some(off) = read_u32(bytes, base + 16, little) else {
                    break;
                };
                let Some(sz) = read_u32(bytes, base + 20, little) else {
                    break;
                };
                (off as u64, sz as u64)
            };
            // SHT_NOBITS (8) occupies no file bytes.
            if sh_type != 8 {
                end_offset = end_offset.max(sh_offset.saturating_add(sh_size));
            }
            raw_sections.push((sh_name, sh_type, sh_offset, sh_size));
        }
    }

    let strtab = raw_sections
        .get(e_shstrndx)
        .and_then(|&(_, _, off, sz)| slice_range(bytes, off, sz));

    let sections = if let Some(strtab) = strtab {
        raw_sections
            .into_iter()
            .filter_map(|(name_off, _, offset, size)| {
                let name = read_c_string(strtab, name_off as usize)?;
                (!name.is_empty()).then_some(ElfSection { name, offset, size })
            })
            .collect()
    } else {
        Vec::new()
    };

    Some(ElfInfo {
        class: if is_64 { "ELF64" } else { "ELF32" },
        endianness: if little { "little" } else { "big" },
        architecture: machine_name(e_machine, is_64, little),
        object_type: object_type_name(e_type),
        end_offset,
        sections,
    })
}

/// Extracts raw bytes for a named ELF section if present in `bytes`.
pub fn section_bytes<'a>(info: &ElfInfo, bytes: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let section = info.sections.iter().find(|section| section.name == name)?;
    slice_range(bytes, section.offset, section.size)
}

fn machine_name(machine: u16, is_64: bool, little: bool) -> String {
    match machine {
        0x03 => "x86".to_string(),
        0x08 => if is_64 { "mips64" } else { "mips" }.to_string(),
        0x14 => "ppc".to_string(),
        0x15 => if little { "ppc64le" } else { "ppc64" }.to_string(),
        0x16 => "s390x".to_string(),
        0x28 => "arm".to_string(),
        0x3E => "x86_64".to_string(),
        0xB7 => "aarch64".to_string(),
        0xF3 => if is_64 { "riscv64" } else { "riscv32" }.to_string(),
        0x102 => if is_64 { "loongarch64" } else { "loongarch32" }.to_string(),
        other => format!("machine-0x{:x}", other),
    }
}

fn object_type_name(object_type: u16) -> &'static str {
    match object_type {
        1 => "relocatable",
        2 => "executable",
        3 => "shared",
        4 => "core",
        _ => "unknown",
    }
}

fn slice_range(bytes: &[u8], offset: u64, size: u64) -> Option<&[u8]> {
    let start = usize::try_from(offset).ok()?;
    let len = usize::try_from(size).ok()?;
    let end = start.checked_add(len)?;
    bytes.get(start..end)
}

fn read_c_string(table: &[u8], offset: usize) -> Option<String> {
    let slice = table.get(offset..)?;
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8(slice[..end].to_vec()).ok()
}

fn read_u16(bytes: &[u8], offset: usize, little: bool) -> Option<u16> {
    let chunk: [u8; 2] = bytes.get(offset..offset + 2)?.try_into().ok()?;
    Some(if little {
        u16::from_le_bytes(chunk)
    } else {
        u16::from_be_bytes(chunk)
    })
}

fn read_u32(bytes: &[u8], offset: usize, little: bool) -> Option<u32> {
    let chunk: [u8; 4] = bytes.get(offset..offset + 4)?.try_into().ok()?;
    Some(if little {
        u32::from_le_bytes(chunk)
    } else {
        u32::from_be_bytes(chunk)
    })
}

fn read_u64(bytes: &[u8], offset: usize, little: bool) -> Option<u64> {
    let chunk: [u8; 8] = bytes.get(offset..offset + 8)?.try_into().ok()?;
    Some(if little {
        u64::from_le_bytes(chunk)
    } else {
        u64::from_be_bytes(chunk)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_minimal_elf64_x86_64_header() {
        let mut buf = vec![0u8; 64];
        buf[0..4].copy_from_slice(&ELF_MAGIC);
        buf[4] = 2; // ELF64
        buf[5] = 1; // little endian
        buf[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        buf[18..20].copy_from_slice(&0x3Eu16.to_le_bytes()); // EM_X86_64

        let info = parse(&buf).expect("valid elf");
        assert_eq!(info.class, "ELF64");
        assert_eq!(info.endianness, "little");
        assert_eq!(info.architecture, "x86_64");
        assert_eq!(info.object_type, "executable");
        assert_eq!(info.end_offset, 64);
    }

    #[test]
    fn parses_loongarch64_and_aarch64() {
        for (machine, expected) in [(0xB7u16, "aarch64"), (0x102u16, "loongarch64")] {
            let mut buf = vec![0u8; 64];
            buf[0..4].copy_from_slice(&ELF_MAGIC);
            buf[4] = 2;
            buf[5] = 1;
            buf[16..18].copy_from_slice(&3u16.to_le_bytes()); // ET_DYN
            buf[18..20].copy_from_slice(&machine.to_le_bytes());
            let info = parse(&buf).expect("valid elf");
            assert_eq!(info.architecture, expected);
            assert_eq!(info.object_type, "shared");
        }
    }
}
