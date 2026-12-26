//! Sparkle 2 `appcast.xml` generator with pure-Rust Ed25519 (EdDSA) signing
//! and incremental historical item merging.

use crate::packager::windows::appxmanifest::xml_escape;
use crate::publisher::feed::validate_http_url;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use chrono::Utc;
use fastforge_core::PublishError;
use std::path::PathBuf;

pub const ENV_SPARKLE_ED_PRIVATE_KEY: &str = "SPARKLE_ED_PRIVATE_KEY";
pub const ENV_SPARKLE_PRIVATE_KEY: &str = "SPARKLE_PRIVATE_KEY";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SparkleKeypair {
    /// Base64-encoded 32-byte Ed25519 seed (Sparkle 2 private key format).
    pub private_key_base64: String,
    /// Base64-encoded 32-byte Ed25519 public key (`SUPublicEDKey`).
    pub public_key_base64: String,
}

#[derive(Debug, Clone)]
pub struct SparkleAppcastOptions {
    pub artifact_path: PathBuf,
    pub download_url: String,
    /// Machine-comparable version (`sparkle:version`, e.g. build number `45` or `1.2.3`).
    pub version: String,
    /// Human-readable version (`sparkle:shortVersionString`, e.g. `1.2.3`).
    pub short_version_string: Option<String>,
    pub channel_title: Option<String>,
    pub channel_link: Option<String>,
    pub channel_description: Option<String>,
    pub language: Option<String>,
    pub item_title: Option<String>,
    pub pub_date: Option<String>,
    pub release_notes: Option<String>,
    pub release_notes_link: Option<String>,
    pub minimum_system_version: Option<String>,
    pub os: Option<String>,
    pub channel: Option<String>,
    pub critical_update: bool,
    /// Optional Sparkle Ed25519 private key (base64 32-byte seed, 64-byte seed+pub, or PKCS#8 PEM).
    pub ed_private_key: Option<String>,
    /// Existing `appcast.xml` content to merge historical `<item>` entries from.
    pub existing_xml: Option<String>,
    /// Optional cap on total `<item>` entries kept in the merged feed.
    pub max_items: Option<usize>,
}

/// Generates a new Sparkle 2 compatible Ed25519 keypair.
pub fn generate_sparkle_keypair() -> Result<SparkleKeypair, PublishError> {
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
        .map_err(|e| PublishError::General(format!("Failed to generate Ed25519 keypair: {e}")))?;
    let keypair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
        .map_err(|e| PublishError::General(format!("Failed to load generated keypair: {e}")))?;
    let seed = extract_seed_from_pkcs8(pkcs8.as_ref())?;
    Ok(SparkleKeypair {
        private_key_base64: BASE64_STANDARD.encode(seed),
        public_key_base64: BASE64_STANDARD.encode(keypair.public_key().as_ref()),
    })
}

/// Loads an Ed25519 private key from Sparkle's base64 32-byte seed, 64-byte
/// `seed || pubkey`, or PKCS#8 PEM format.
fn parse_ed25519_keypair(raw: &str) -> Result<Ed25519KeyPair, PublishError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PublishError::General(
            "Ed25519 private key cannot be empty.".to_string(),
        ));
    }

    if trimmed.contains("-----BEGIN") {
        let b64: String = trimmed
            .lines()
            .filter(|line| !line.trim().starts_with("-----"))
            .collect::<Vec<_>>()
            .join("");
        let der = BASE64_STANDARD
            .decode(b64.trim())
            .map_err(|e| PublishError::General(format!("Invalid PEM Ed25519 private key: {e}")))?;
        return Ed25519KeyPair::from_pkcs8(&der)
            .or_else(|_| Ed25519KeyPair::from_pkcs8_maybe_unchecked(&der))
            .map_err(|e| {
                PublishError::General(format!("Failed to parse PKCS#8 Ed25519 private key: {e}"))
            });
    }

    let cleaned: String = trimmed
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    let bytes = BASE64_STANDARD
        .decode(&cleaned)
        .map_err(|e| PublishError::General(format!("Invalid Base64 Ed25519 private key: {e}")))?;

    match bytes.len() {
        32 => Ed25519KeyPair::from_seed_unchecked(&bytes)
            .map_err(|e| PublishError::General(format!("Invalid 32-byte Ed25519 seed: {e}"))),
        64 => {
            let keypair = Ed25519KeyPair::from_seed_unchecked(&bytes[..32]).map_err(|e| {
                PublishError::General(format!("Invalid 64-byte Ed25519 keypair: {e}"))
            })?;
            if keypair.public_key().as_ref() != &bytes[32..64] {
                return Err(PublishError::General(
                    "Invalid 64-byte Ed25519 key: public key suffix does not match seed."
                        .to_string(),
                ));
            }
            Ok(keypair)
        }
        other => Err(PublishError::General(format!(
            "Unsupported Ed25519 private key length ({other} bytes): expected a 32-byte base64 seed, 64-byte base64 keypair, or PKCS#8 PEM."
        ))),
    }
}

/// Extracts the 32-byte raw seed from a standard RFC 8410 Ed25519 PKCS#8 DER
/// document (`OCTET STRING` containing a 34-byte inner `0x04 0x20 <32-byte-seed>`).
fn extract_seed_from_pkcs8(der: &[u8]) -> Result<[u8; 32], PublishError> {
    // RFC 8410 Ed25519 PKCS#8 v1 has OID 1.3.101.112 followed by 0x04 0x22 0x04 0x20 <32 bytes>.
    const MARKER: &[u8] = &[0x04, 0x22, 0x04, 0x20];
    if let Some(pos) = der.windows(MARKER.len()).position(|w| w == MARKER) {
        let start = pos + MARKER.len();
        if start + 32 <= der.len() {
            let mut seed = [0u8; 32];
            seed.copy_from_slice(&der[start..start + 32]);
            return Ok(seed);
        }
    }
    Err(PublishError::General(
        "Failed to extract 32-byte seed from generated PKCS#8 Ed25519 key.".to_string(),
    ))
}

/// Signs `bytes` with an Ed25519 private key and returns `(signature_base64, public_key_base64)`.
pub fn sign_ed25519_bytes(
    bytes: &[u8],
    private_key: &str,
) -> Result<(String, String), PublishError> {
    let keypair = parse_ed25519_keypair(private_key)?;
    let sig = keypair.sign(bytes);
    Ok((
        BASE64_STANDARD.encode(sig.as_ref()),
        BASE64_STANDARD.encode(keypair.public_key().as_ref()),
    ))
}

/// Verifies a Sparkle 2 Base64 Ed25519 signature against raw file bytes and a Base64 `SUPublicEDKey`.
pub fn verify_ed25519_bytes(
    bytes: &[u8],
    signature_base64: &str,
    public_key_base64: &str,
) -> Result<(), PublishError> {
    let sig = BASE64_STANDARD
        .decode(signature_base64.trim())
        .map_err(|e| PublishError::General(format!("Invalid Base64 signature: {e}")))?;
    let pubkey = BASE64_STANDARD
        .decode(public_key_base64.trim())
        .map_err(|e| PublishError::General(format!("Invalid Base64 public key: {e}")))?;
    UnparsedPublicKey::new(&ED25519, pubkey)
        .verify(bytes, &sig)
        .map_err(|_| PublishError::General("Ed25519 signature verification failed.".to_string()))
}

/// Generates (or incrementally updates) a Sparkle 2 `appcast.xml` document.
pub fn generate_sparkle_appcast(options: &SparkleAppcastOptions) -> Result<String, PublishError> {
    if !options.artifact_path.is_file() {
        return Err(PublishError::General(format!(
            "Artifact file does not exist: {}",
            options.artifact_path.display()
        )));
    }
    validate_http_url("download-url", &options.download_url)?;
    if let Some(ref link) = options.channel_link {
        validate_http_url("link", link)?;
    }
    if let Some(ref notes_link) = options.release_notes_link {
        validate_http_url("release-notes-link", notes_link)?;
    }
    if options.version.trim().is_empty() {
        return Err(PublishError::General(
            "Sparkle `version` cannot be empty.".to_string(),
        ));
    }

    let bytes = std::fs::read(&options.artifact_path)?;
    let length = bytes.len() as u64;
    let ed_signature = match &options.ed_private_key {
        Some(key) => Some(sign_ed25519_bytes(&bytes, key)?.0),
        None => None,
    };

    let existing_meta = options
        .existing_xml
        .as_deref()
        .map(parse_existing_channel_meta)
        .unwrap_or_default();

    let title = options
        .channel_title
        .clone()
        .or(existing_meta.title)
        .unwrap_or_else(|| "App Updates".to_string());
    let link = options.channel_link.clone().or(existing_meta.link);
    let description = options
        .channel_description
        .clone()
        .or(existing_meta.description)
        .unwrap_or_else(|| "Most recent changes with links to updates.".to_string());
    let language = options
        .language
        .clone()
        .or(existing_meta.language)
        .unwrap_or_else(|| "en".to_string());

    let pub_date = options
        .pub_date
        .clone()
        .unwrap_or_else(|| Utc::now().to_rfc2822());

    let new_item_key = ItemIdentity {
        version: options.version.trim().to_string(),
        short_version: options
            .short_version_string
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        os: options
            .os
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        channel: options
            .channel
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
    };

    let new_item = render_item(options, length, ed_signature.as_deref(), &pub_date);

    let mut items = vec![new_item];
    if let Some(ref existing) = options.existing_xml {
        for raw_item in extract_items(existing) {
            if parse_item_identity(&raw_item) == new_item_key {
                continue;
            }
            items.push(indent_item(&raw_item));
        }
    }
    if let Some(max) = options.max_items
        && max > 0
        && items.len() > max
    {
        items.truncate(max);
    }

    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    out.push_str("<rss version=\"2.0\" xmlns:sparkle=\"http://www.andymatuschak.org/xml-namespaces/sparkle\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n");
    out.push_str("  <channel>\n");
    out.push_str(&format!("    <title>{}</title>\n", xml_escape(&title)));
    if let Some(ref link) = link {
        out.push_str(&format!("    <link>{}</link>\n", xml_escape(link)));
    }
    out.push_str(&format!(
        "    <description>{}</description>\n",
        xml_escape(&description)
    ));
    out.push_str(&format!(
        "    <language>{}</language>\n",
        xml_escape(&language)
    ));
    for item in items {
        out.push_str(&item);
        if !item.ends_with('\n') {
            out.push('\n');
        }
    }
    out.push_str("  </channel>\n");
    out.push_str("</rss>\n");
    Ok(out)
}

fn render_item(
    options: &SparkleAppcastOptions,
    length: u64,
    ed_signature: Option<&str>,
    pub_date: &str,
) -> String {
    let display_version = options
        .short_version_string
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&options.version);
    let item_title = options
        .item_title
        .clone()
        .unwrap_or_else(|| format!("Version {display_version}"));

    let mut lines = Vec::new();
    lines.push("    <item>".to_string());
    lines.push(format!("      <title>{}</title>", xml_escape(&item_title)));
    lines.push(format!("      <pubDate>{}</pubDate>", xml_escape(pub_date)));
    lines.push(format!(
        "      <sparkle:version>{}</sparkle:version>",
        xml_escape(options.version.trim())
    ));
    if let Some(ref short_ver) = options.short_version_string
        && !short_ver.trim().is_empty()
    {
        lines.push(format!(
            "      <sparkle:shortVersionString>{}</sparkle:shortVersionString>",
            xml_escape(short_ver.trim())
        ));
    }
    if let Some(ref channel) = options.channel
        && !channel.trim().is_empty()
    {
        lines.push(format!(
            "      <sparkle:channel>{}</sparkle:channel>",
            xml_escape(channel.trim())
        ));
    }
    if let Some(ref min_sys) = options.minimum_system_version
        && !min_sys.trim().is_empty()
    {
        lines.push(format!(
            "      <sparkle:minimumSystemVersion>{}</sparkle:minimumSystemVersion>",
            xml_escape(min_sys.trim())
        ));
    }
    if options.critical_update {
        lines.push("      <sparkle:tags><sparkle:criticalUpdate/></sparkle:tags>".to_string());
    }
    if let Some(ref notes_link) = options.release_notes_link
        && !notes_link.trim().is_empty()
    {
        lines.push(format!(
            "      <sparkle:releaseNotesLink>{}</sparkle:releaseNotesLink>",
            xml_escape(notes_link.trim())
        ));
    }
    if let Some(ref notes) = options.release_notes
        && !notes.trim().is_empty()
    {
        let safe_cdata = notes.replace("]]>", "]]]]><![CDATA[>");
        lines.push(format!(
            "      <description><![CDATA[{safe_cdata}]]></description>"
        ));
    }

    let mut attrs = vec![
        format!("url=\"{}\"", xml_escape(options.download_url.trim())),
        format!("length=\"{length}\""),
        "type=\"application/octet-stream\"".to_string(),
    ];
    if let Some(sig) = ed_signature {
        attrs.push(format!("sparkle:edSignature=\"{}\"", xml_escape(sig)));
    }
    if let Some(ref os) = options.os
        && !os.trim().is_empty()
    {
        attrs.push(format!("sparkle:os=\"{}\"", xml_escape(os.trim())));
    }
    lines.push(format!("      <enclosure {} />", attrs.join(" ")));
    lines.push("    </item>".to_string());
    lines.join("\n") + "\n"
}

#[derive(Default)]
struct ChannelMeta {
    title: Option<String>,
    link: Option<String>,
    description: Option<String>,
    language: Option<String>,
}

fn parse_existing_channel_meta(xml: &str) -> ChannelMeta {
    let header_slice = xml.split("<item").next().unwrap_or(xml);
    ChannelMeta {
        title: extract_tag_text(header_slice, "title"),
        link: extract_tag_text(header_slice, "link"),
        description: extract_tag_text(header_slice, "description"),
        language: extract_tag_text(header_slice, "language"),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ItemIdentity {
    version: String,
    short_version: Option<String>,
    os: Option<String>,
    channel: Option<String>,
}

fn parse_item_identity(item_xml: &str) -> ItemIdentity {
    let version = extract_tag_text(item_xml, "sparkle:version")
        .or_else(|| extract_attr_value(item_xml, "sparkle:version"))
        .unwrap_or_default();
    let short_version = extract_tag_text(item_xml, "sparkle:shortVersionString")
        .or_else(|| extract_attr_value(item_xml, "sparkle:shortVersionString"));
    let os = extract_attr_value(item_xml, "sparkle:os");
    let channel = extract_tag_text(item_xml, "sparkle:channel");
    ItemIdentity {
        version,
        short_version,
        os,
        channel,
    }
}

fn extract_items(xml: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<item") {
        let after = &rest[start..];
        let Some(end_rel) = after.find("</item>") else {
            break;
        };
        let end = end_rel + "</item>".len();
        items.push(after[..end].to_string());
        rest = &after[end..];
    }
    items
}

fn indent_item(raw: &str) -> String {
    raw.lines()
        .map(|line| {
            let trimmed = line.trim();
            if trimmed == "<item>" || trimmed == "</item>" || trimmed.starts_with("<item ") {
                format!("    {trimmed}")
            } else if trimmed.is_empty() {
                String::new()
            } else {
                format!("      {trimmed}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn extract_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)?;
    let val = xml[start..start + end].trim();
    (!val.is_empty()).then(|| val.to_string())
}

fn extract_attr_value(xml: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = xml.find(&needle)? + needle.len();
    let end = xml[start..].find('"')?;
    let val = xml[start..start + end].trim();
    (!val.is_empty()).then(|| val.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn ed25519_signing_matches_rfc8032_test_vector_1() {
        // RFC 8032 Section 7.1 TEST 1 (empty message)
        let seed = hex::decode("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
            .unwrap();
        let expected_pub =
            hex::decode("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
                .unwrap();
        let expected_sig = hex::decode(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155\
             5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
        )
        .unwrap();

        let seed_b64 = BASE64_STANDARD.encode(&seed);
        let (sig_b64, pub_b64) = sign_ed25519_bytes(b"", &seed_b64).unwrap();
        assert_eq!(pub_b64, BASE64_STANDARD.encode(&expected_pub));
        assert_eq!(sig_b64, BASE64_STANDARD.encode(&expected_sig));
        verify_ed25519_bytes(b"", &sig_b64, &pub_b64).unwrap();
    }

    #[test]
    fn generates_signed_sparkle_appcast_and_verifies_signature() {
        let dir = tempdir().unwrap();
        let dmg = dir.path().join("MyApp-1.2.3.dmg");
        let payload = b"sparkle dmg archive content";
        std::fs::write(&dmg, payload).unwrap();

        let kp = generate_sparkle_keypair().unwrap();
        let xml = generate_sparkle_appcast(&SparkleAppcastOptions {
            artifact_path: dmg,
            download_url: "https://github.com/acme/app/releases/download/v1.2.3/MyApp-1.2.3.dmg"
                .to_string(),
            version: "45".to_string(),
            short_version_string: Some("1.2.3".to_string()),
            channel_title: Some("My App".to_string()),
            channel_link: Some("https://example.com".to_string()),
            channel_description: None,
            language: Some("en".to_string()),
            item_title: None,
            pub_date: Some("Sat, 26 Dec 2026 12:00:00 +0000".to_string()),
            release_notes: Some("<ul><li>Fixed ]]> edge case</li></ul>".to_string()),
            release_notes_link: None,
            minimum_system_version: Some("12.0".to_string()),
            os: Some("macos".to_string()),
            channel: None,
            critical_update: true,
            ed_private_key: Some(kp.private_key_base64),
            existing_xml: None,
            max_items: None,
        })
        .unwrap();

        assert!(xml.contains("<sparkle:version>45</sparkle:version>"));
        assert!(xml.contains("<sparkle:shortVersionString>1.2.3</sparkle:shortVersionString>"));
        assert!(xml.contains("<sparkle:minimumSystemVersion>12.0</sparkle:minimumSystemVersion>"));
        assert!(xml.contains("<sparkle:criticalUpdate/>"));
        assert!(xml.contains("]]]]><![CDATA[>"));
        assert!(xml.contains(&format!("length=\"{}\"", payload.len())));

        let sig = extract_attr_value(&xml, "sparkle:edSignature").expect("edSignature present");
        verify_ed25519_bytes(payload, &sig, &kp.public_key_base64).unwrap();
    }

    #[test]
    fn merges_existing_appcast_and_deduplicates_matching_version() {
        let dir = tempdir().unwrap();
        let dmg1 = dir.path().join("MyApp-1.0.0.dmg");
        let dmg2 = dir.path().join("MyApp-1.1.0.dmg");
        std::fs::write(&dmg1, b"v1").unwrap();
        std::fs::write(&dmg2, b"v2").unwrap();

        let v1_xml = generate_sparkle_appcast(&SparkleAppcastOptions {
            artifact_path: dmg1,
            download_url: "https://example.com/MyApp-1.0.0.dmg".to_string(),
            version: "10".to_string(),
            short_version_string: Some("1.0.0".to_string()),
            channel_title: Some("My App".to_string()),
            channel_link: Some("https://example.com".to_string()),
            channel_description: None,
            language: None,
            item_title: None,
            pub_date: Some("Fri, 25 Dec 2026 12:00:00 +0000".to_string()),
            release_notes: None,
            release_notes_link: None,
            minimum_system_version: None,
            os: None,
            channel: None,
            critical_update: false,
            ed_private_key: None,
            existing_xml: None,
            max_items: None,
        })
        .unwrap();

        let v2_xml = generate_sparkle_appcast(&SparkleAppcastOptions {
            artifact_path: dmg2.clone(),
            download_url: "https://example.com/MyApp-1.1.0.dmg".to_string(),
            version: "11".to_string(),
            short_version_string: Some("1.1.0".to_string()),
            channel_title: None,
            channel_link: None,
            channel_description: None,
            language: None,
            item_title: None,
            pub_date: Some("Sat, 26 Dec 2026 12:00:00 +0000".to_string()),
            release_notes: None,
            release_notes_link: None,
            minimum_system_version: None,
            os: None,
            channel: None,
            critical_update: false,
            ed_private_key: None,
            existing_xml: Some(v1_xml),
            max_items: None,
        })
        .unwrap();

        assert_eq!(extract_items(&v2_xml).len(), 2);
        // Existing channel title preserved when not overridden.
        assert!(v2_xml.contains("<title>My App</title>"));

        // Re-publishing version 11 replaces rather than duplicates.
        let v2_again = generate_sparkle_appcast(&SparkleAppcastOptions {
            artifact_path: dmg2,
            download_url: "https://example.com/MyApp-1.1.0-fixed.dmg".to_string(),
            version: "11".to_string(),
            short_version_string: Some("1.1.0".to_string()),
            channel_title: None,
            channel_link: None,
            channel_description: None,
            language: None,
            item_title: None,
            pub_date: Some("Sat, 26 Dec 2026 13:00:00 +0000".to_string()),
            release_notes: None,
            release_notes_link: None,
            minimum_system_version: None,
            os: None,
            channel: None,
            critical_update: false,
            ed_private_key: None,
            existing_xml: Some(v2_xml),
            max_items: None,
        })
        .unwrap();
        assert_eq!(extract_items(&v2_again).len(), 2);
        assert!(v2_again.contains("MyApp-1.1.0-fixed.dmg"));
        assert!(!v2_again.contains("MyApp-1.1.0.dmg"));
    }
}
