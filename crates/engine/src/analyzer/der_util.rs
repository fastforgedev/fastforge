//! Lightweight ASN.1 DER scanner for extracting X.509 certificate signer
//! names (Common Name `2.5.4.3` and Organization `2.5.4.10`) from embedded
//! PKCS#7 / CMS blobs (Authenticode `.exe`/`.msix`, macOS `.pkg` XAR certs).

/// OID 2.5.4.3 (`id-at-commonName`) encoded in DER: `06 03 55 04 03`.
const OID_COMMON_NAME: &[u8] = &[0x06, 0x03, 0x55, 0x04, 0x03];

/// Scans raw DER / PKCS#7 bytes for X.509 Common Name (`CN`) attributes and
/// returns deduplicated signer/authority names in order of appearance.
pub fn extract_common_names(der: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut i = 0;
    while i + OID_COMMON_NAME.len() + 2 <= der.len() {
        if &der[i..i + OID_COMMON_NAME.len()] == OID_COMMON_NAME {
            let value_pos = i + OID_COMMON_NAME.len();
            if let Some((text, next_pos)) = read_der_string(der, value_pos) {
                let trimmed = text.trim();
                if !trimmed.is_empty() && !names.iter().any(|existing| existing == trimmed) {
                    names.push(trimmed.to_string());
                }
                i = next_pos;
                continue;
            }
        }
        i += 1;
    }
    names
}

fn read_der_string(der: &[u8], pos: usize) -> Option<(String, usize)> {
    let tag = *der.get(pos)?;
    // UTF8String (0x0C), PrintableString (0x13), TeletexString (0x14), IA5String (0x16), BMPString (0x1E)
    if !matches!(tag, 0x0C | 0x13 | 0x14 | 0x16 | 0x1E) {
        return None;
    }
    let (len, header_len) = read_der_length(der, pos + 1)?;
    let start = pos + 1 + header_len;
    let end = start.checked_add(len)?;
    let raw = der.get(start..end)?;
    if len == 0 || len > 512 {
        return None;
    }

    let text = if tag == 0x1E {
        if !len.is_multiple_of(2) {
            return None;
        }
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&chunk| u16::from_be_bytes(chunk))
            .collect();
        String::from_utf16(&units).ok()?
    } else {
        String::from_utf8(raw.to_vec()).ok()?
    };

    if text.chars().all(|ch| !ch.is_control()) {
        Some((text, end))
    } else {
        None
    }
}

fn read_der_length(der: &[u8], pos: usize) -> Option<(usize, usize)> {
    let first = *der.get(pos)?;
    if first & 0x80 == 0 {
        return Some((first as usize, 1));
    }
    let count = (first & 0x7F) as usize;
    if count == 0 || count > 4 {
        return None;
    }
    let bytes = der.get(pos + 1..pos + 1 + count)?;
    let mut len = 0usize;
    for &b in bytes {
        len = (len << 8) | (b as usize);
    }
    Some((len, 1 + count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_utf8_and_printable_common_names() {
        let mut blob = Vec::new();
        // CN=Developer ID Installer: Acme Corp
        blob.extend_from_slice(&[0x30, 0x20]);
        blob.extend_from_slice(OID_COMMON_NAME);
        let cn1 = b"Developer ID Installer: Acme Corp";
        blob.push(0x0C); // UTF8String
        blob.push(cn1.len() as u8);
        blob.extend_from_slice(cn1);
        // CN=Apple Root CA
        blob.extend_from_slice(OID_COMMON_NAME);
        let cn2 = b"Apple Root CA";
        blob.push(0x13); // PrintableString
        blob.push(cn2.len() as u8);
        blob.extend_from_slice(cn2);

        let names = extract_common_names(&blob);
        assert_eq!(
            names,
            vec!["Developer ID Installer: Acme Corp", "Apple Root CA"]
        );
    }
}
