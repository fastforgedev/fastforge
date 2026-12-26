//! Minimal, zero-dependency XML tree parser used to inspect package manifests
//! (`AppxManifest.xml`, XAR TOC, macOS `Distribution` and `PackageInfo`).

/// A parsed XML element node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlNode {
    pub name: String,
    pub local_name: String,
    pub attributes: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<XmlNode>,
}

impl XmlNode {
    /// Returns the first attribute whose full name or local name matches `key`.
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(name, _)| name == key || local_name_of(name) == key)
            .map(|(_, value)| value.as_str())
    }

    /// Returns the trimmed text content if non-empty.
    pub fn trimmed_text(&self) -> Option<String> {
        let trimmed = self.text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }

    /// Returns the first direct child matching `local_name`.
    pub fn child(&self, local_name: &str) -> Option<&XmlNode> {
        self.children
            .iter()
            .find(|node| node.local_name == local_name)
    }

    /// Returns the trimmed text of the first direct child matching `local_name`.
    pub fn child_text(&self, local_name: &str) -> Option<String> {
        self.child(local_name).and_then(XmlNode::trimmed_text)
    }

    /// Returns all direct children matching `local_name`.
    pub fn children_named<'a>(&'a self, local_name: &'a str) -> Vec<&'a XmlNode> {
        self.children
            .iter()
            .filter(|node| node.local_name == local_name)
            .collect()
    }

    /// Finds the first descendant (including `self`) matching `local_name`.
    pub fn find_first(&self, local_name: &str) -> Option<&XmlNode> {
        if self.local_name == local_name {
            return Some(self);
        }
        for child in &self.children {
            if let Some(found) = child.find_first(local_name) {
                return Some(found);
            }
        }
        None
    }

    /// Collects all descendants (including `self`) matching `local_name` in document order.
    pub fn find_all<'a>(&'a self, local_name: &str, out: &mut Vec<&'a XmlNode>) {
        if self.local_name == local_name {
            out.push(self);
        }
        for child in &self.children {
            child.find_all(local_name, out);
        }
    }
}

/// Parses an XML document into its root element.
pub fn parse(input: &str) -> Option<XmlNode> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut parser = Parser::new(input);
    parser.parse_root()
}

/// Unescapes standard XML entities and numeric character references.
pub fn unescape(value: &str) -> String {
    if !value.contains('&') {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        let Some(semi) = rest.find(';') else {
            out.push('&');
            out.push_str(rest);
            return out;
        };
        let entity = &rest[..semi];
        rest = &rest[semi + 1..];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Some(ch) = u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    out.push(ch);
                }
            }
            _ if entity.starts_with('#') => {
                if let Some(ch) = entity[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            other => {
                out.push('&');
                out.push_str(other);
                out.push(';');
            }
        }
    }
    out.push_str(rest);
    out
}

fn local_name_of(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_whitespace(&mut self) {
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn skip_misc(&mut self) {
        loop {
            self.skip_whitespace();
            let rest = self.rest();
            if rest.starts_with("<!--") {
                if let Some(end) = rest.find("-->") {
                    self.pos += end + 3;
                } else {
                    self.pos = self.src.len();
                    return;
                }
            } else if rest.starts_with("<?") {
                if let Some(end) = rest.find("?>") {
                    self.pos += end + 2;
                } else {
                    self.pos = self.src.len();
                    return;
                }
            } else if rest.starts_with("<!DOCTYPE") || rest.starts_with("<!doctype") {
                self.skip_doctype();
            } else {
                break;
            }
        }
    }

    fn skip_doctype(&mut self) {
        let mut depth = 0usize;
        let bytes = self.src.as_bytes();
        while self.pos < bytes.len() {
            match bytes[self.pos] {
                b'<' => depth += 1,
                b'>' => {
                    self.pos += 1;
                    if depth <= 1 {
                        return;
                    }
                    depth -= 1;
                    continue;
                }
                _ => {}
            }
            self.pos += 1;
        }
    }

    fn parse_root(&mut self) -> Option<XmlNode> {
        self.skip_misc();
        if self.rest().starts_with('<') && !self.rest().starts_with("</") {
            self.parse_element(0)
        } else {
            None
        }
    }

    fn parse_element(&mut self, depth: usize) -> Option<XmlNode> {
        if depth > 128 || !self.rest().starts_with('<') {
            return None;
        }
        self.pos += 1; // '<'

        let name = self.read_name()?;
        let local_name = local_name_of(&name).to_string();
        let mut attributes = Vec::new();
        let mut self_closing = false;

        loop {
            self.skip_whitespace();
            let rest = self.rest();
            if rest.is_empty() {
                return None;
            }
            if rest.starts_with("/>") {
                self.pos += 2;
                self_closing = true;
                break;
            }
            if rest.starts_with('>') {
                self.pos += 1;
                break;
            }
            let Some(attr_name) = self.read_name() else {
                // Advance past unexpected character to avoid stalling.
                let ch = self.rest().chars().next()?;
                self.pos += ch.len_utf8();
                continue;
            };
            self.skip_whitespace();
            if !self.rest().starts_with('=') {
                attributes.push((attr_name, String::new()));
                continue;
            }
            self.pos += 1; // '='
            self.skip_whitespace();
            let value = self.read_attr_value().unwrap_or_default();
            attributes.push((attr_name, unescape(&value)));
        }

        let mut node = XmlNode {
            name: name.clone(),
            local_name,
            attributes,
            text: String::new(),
            children: Vec::new(),
        };

        if self_closing {
            return Some(node);
        }

        loop {
            let rest = self.rest();
            if rest.is_empty() {
                break;
            }
            if rest.starts_with("</") {
                self.pos += 2;
                let _close_name = self.read_name();
                if let Some(gt) = self.rest().find('>') {
                    self.pos += gt + 1;
                } else {
                    self.pos = self.src.len();
                }
                break;
            }
            if rest.starts_with("<!--") {
                if let Some(end) = rest.find("-->") {
                    self.pos += end + 3;
                } else {
                    self.pos = self.src.len();
                }
                continue;
            }
            if rest.starts_with("<![CDATA[") {
                self.pos += 9;
                if let Some(end) = self.rest().find("]]>") {
                    node.text.push_str(&self.rest()[..end]);
                    self.pos += end + 3;
                } else {
                    node.text.push_str(self.rest());
                    self.pos = self.src.len();
                }
                continue;
            }
            if rest.starts_with("<?") {
                if let Some(end) = rest.find("?>") {
                    self.pos += end + 2;
                } else {
                    self.pos = self.src.len();
                }
                continue;
            }
            if rest.starts_with('<') {
                if let Some(child) = self.parse_element(depth + 1) {
                    node.children.push(child);
                } else {
                    // Malformed tag: advance past '<' to avoid infinite loop.
                    self.pos += 1;
                }
                continue;
            }

            let next_lt = rest.find('<').unwrap_or(rest.len());
            node.text.push_str(&unescape(&rest[..next_lt]));
            self.pos += next_lt;
        }

        Some(node)
    }

    fn read_name(&mut self) -> Option<String> {
        let start = self.pos;
        for ch in self.rest().chars() {
            if ch.is_alphanumeric() || matches!(ch, '_' | '-' | ':' | '.') {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        (self.pos > start).then(|| self.src[start..self.pos].to_string())
    }

    fn read_attr_value(&mut self) -> Option<String> {
        let quote = self.rest().chars().next()?;
        if quote != '"' && quote != '\'' {
            let start = self.pos;
            for ch in self.rest().chars() {
                if ch.is_whitespace() || ch == '>' || ch == '/' {
                    break;
                }
                self.pos += ch.len_utf8();
            }
            return Some(self.src[start..self.pos].to_string());
        }
        self.pos += 1;
        let rest = self.rest();
        let end = rest.find(quote)?;
        let value = rest[..end].to_string();
        self.pos += end + 1;
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_namespaced_elements_attributes_and_entities() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- comment -->
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
         xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities">
  <Identity Name="com.example.App" Publisher="CN=Acme &amp; Co" Version="1.2.3.0" ProcessorArchitecture="x64"/>
  <Properties>
    <DisplayName>Acme &lt;Pro&gt;</DisplayName>
  </Properties>
  <Capabilities>
    <Capability Name="internetClient"/>
    <rescap:Capability Name="runFullTrust"/>
  </Capabilities>
</Package>"#;

        let root = parse(xml).expect("parse xml");
        assert_eq!(root.local_name, "Package");
        let id = root.find_first("Identity").expect("Identity");
        assert_eq!(id.attr("Name"), Some("com.example.App"));
        assert_eq!(id.attr("Publisher"), Some("CN=Acme & Co"));
        assert_eq!(id.attr("Version"), Some("1.2.3.0"));
        assert_eq!(
            root.find_first("DisplayName")
                .and_then(XmlNode::trimmed_text),
            Some("Acme <Pro>".to_string())
        );

        let mut caps = Vec::new();
        root.find_all("Capability", &mut caps);
        assert_eq!(caps.len(), 2);
        assert_eq!(caps[0].attr("Name"), Some("internetClient"));
        assert_eq!(caps[1].attr("Name"), Some("runFullTrust"));
    }

    #[test]
    fn parses_cdata_and_numeric_entities() {
        let xml = "<doc><title><![CDATA[Hello <World>]]>&#33;&#x21;</title></doc>";
        let root = parse(xml).expect("parse");
        assert_eq!(root.child_text("title").as_deref(), Some("Hello <World>!!"));
    }
}
