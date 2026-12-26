//! Generates standards-compliant Software Bill of Materials (SBOM) documents
//! in **CycloneDX 1.5 JSON** and **SPDX 2.3 JSON** formats from `fastforge
//! analyze` output payloads.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Target SBOM specification format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SbomFormat {
    /// CycloneDX 1.5 JSON (`bomFormat: "CycloneDX"`).
    CycloneDx,
    /// SPDX 2.3 JSON (`spdxVersion: "SPDX-2.3"`).
    Spdx,
}

/// Options controlling SBOM generation.
#[derive(Debug, Clone, Default)]
pub struct SbomOptions {
    /// Optional organization or supplier name recorded in document metadata.
    pub supplier: Option<String>,
    /// Include Apple OS system frameworks (`Foundation`, `UIKit`, etc.) when present.
    pub include_system_frameworks: bool,
    /// Override creation timestamp (RFC 3339 UTC). Defaults to current UTC time.
    pub timestamp: Option<String>,
}

/// Normalized software inventory extracted from an analyzed artifact payload.
#[derive(Debug, Clone)]
pub struct SbomInventory {
    pub root: RootPackage,
    pub components: Vec<SbomComponent>,
}

#[derive(Debug, Clone)]
pub struct RootPackage {
    pub name: String,
    pub identifier: Option<String>,
    pub version: Option<String>,
    pub build_number: Option<String>,
    pub platform: Option<String>,
    pub format: Option<String>,
    pub file_name: Option<String>,
    pub sha256: Option<String>,
    pub runtime: Option<String>,
    pub architectures: Vec<String>,
    pub purl: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbomComponent {
    pub kind: &'static str,
    pub group: Option<String>,
    pub name: String,
    pub version: Option<String>,
    pub purl: String,
    pub source: &'static str,
    pub category: Option<String>,
}

/// Generates an SBOM JSON document (`CycloneDX 1.5` or `SPDX 2.3`) directly
/// from an artifact analysis payload.
pub fn generate_sbom(analysis: &Value, format: SbomFormat, options: &SbomOptions) -> Value {
    let inventory = extract_inventory(analysis, options);
    let timestamp = options
        .timestamp
        .clone()
        .unwrap_or_else(|| chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    match format {
        SbomFormat::CycloneDx => render_cyclonedx(&inventory, &timestamp, options),
        SbomFormat::Spdx => render_spdx(&inventory, &timestamp, options),
    }
}

/// Extracts the normalized root package and deduplicated component inventory
/// from an analysis JSON payload.
pub fn extract_inventory(analysis: &Value, options: &SbomOptions) -> SbomInventory {
    let detail = detail_of(analysis);
    let text = |v: &Value, key: &str| {
        v.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    let platform = text(analysis, "platform");
    let format = text(analysis, "format");
    let identifier = text(analysis, "identifier").or_else(|| text(detail, "identifier"));
    let file_name = text(analysis, "fileName");
    let name = text(analysis, "name")
        .or_else(|| identifier.clone())
        .or_else(|| file_name.clone())
        .unwrap_or_else(|| "application".to_string());
    let version = text(analysis, "version").or_else(|| text(detail, "version"));
    let build_number = analysis.get("buildNumber").and_then(|v| match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    });
    let sha256 = text(analysis, "sha256");
    let runtime = detail
        .get("techStack")
        .and_then(|s| s.get("runtime"))
        .and_then(Value::as_str)
        .map(str::to_string);

    let mut architectures = Vec::new();
    for source in [detail, analysis] {
        for key in ["architectures", "abis"] {
            if let Some(arr) = source.get(key).and_then(Value::as_array) {
                for item in arr.iter().filter_map(Value::as_str) {
                    if !architectures.iter().any(|a| a == item) {
                        architectures.push(item.to_string());
                    }
                }
            }
        }
    }

    let root_id = identifier.as_deref().unwrap_or(&name);
    let root_purl = build_generic_purl(
        platform.as_deref(),
        root_id,
        version.as_deref(),
        format.as_deref(),
    );

    let root = RootPackage {
        name,
        identifier,
        version,
        build_number,
        platform,
        format,
        file_name,
        sha256,
        runtime,
        architectures,
        purl: root_purl,
    };

    // Deduplicate components keyed by `(canonical_source_key, lowercase_name)` so
    // richer entries (e.g. Maven coords with version or component bundles with
    // Info.plist version) win over bare names.
    let mut table: BTreeMap<String, SbomComponent> = BTreeMap::new();

    if let Some(stack) = detail.get("techStack") {
        // 1. Maven / structured dependencies & libraries (`techStack.dependencies` / `libraries`)
        for key in ["dependencies", "libraries"] {
            if let Some(arr) = stack.get(key).and_then(Value::as_array) {
                for item in arr {
                    if let Some(obj) = item.as_object()
                        && let Some(raw_name) = obj.get("name").and_then(Value::as_str)
                    {
                        let ver = obj
                            .get("version")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let comp = maven_or_generic_component(raw_name, ver, "techStack");
                        insert_component(&mut table, comp);
                    }
                }
            }
        }

        // 2. Flutter plugins (`techStack.flutter.plugins`)
        if let Some(plugins) = stack
            .get("flutter")
            .and_then(|f| f.get("plugins"))
            .and_then(Value::as_array)
        {
            for plugin in plugins.iter().filter_map(Value::as_str) {
                if !plugin.is_empty() {
                    insert_component(
                        &mut table,
                        SbomComponent {
                            kind: "library",
                            group: None,
                            name: plugin.to_string(),
                            version: None,
                            purl: build_purl("pub", None, plugin, None),
                            source: "flutter-plugin",
                            category: None,
                        },
                    );
                }
            }
        }

        // 3. Electron runtime & npm package dependencies (`techStack.electron`)
        if let Some(electron) = stack.get("electron") {
            if let Some(ver) = electron
                .get("version")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                insert_component(
                    &mut table,
                    SbomComponent {
                        kind: "framework",
                        group: None,
                        name: "electron".to_string(),
                        version: Some(ver.to_string()),
                        purl: build_purl("npm", None, "electron", Some(ver)),
                        source: "electron-runtime",
                        category: None,
                    },
                );
            }
            if let Some(deps) = electron
                .get("package")
                .and_then(|p| p.get("dependencies"))
                .and_then(Value::as_object)
            {
                for (pkg_name, pkg_ver) in deps {
                    let ver = pkg_ver
                        .as_str()
                        .map(clean_npm_version)
                        .filter(|s| !s.is_empty());
                    let (group, short_name) = split_npm_name(pkg_name);
                    let purl = build_purl("npm", group.as_deref(), &short_name, ver.as_deref());
                    insert_component(
                        &mut table,
                        SbomComponent {
                            kind: "library",
                            group,
                            name: short_name,
                            version: ver,
                            purl,
                            source: "electron-npm",
                            category: None,
                        },
                    );
                }
            }
        }

        // 4. Native shared libraries (`techStack.nativeLibraries`)
        if let Some(libs) = stack.get("nativeLibraries").and_then(Value::as_array) {
            for lib in libs.iter().filter_map(Value::as_str) {
                if !lib.is_empty() {
                    insert_component(
                        &mut table,
                        SbomComponent {
                            kind: "library",
                            group: None,
                            name: lib.to_string(),
                            version: None,
                            purl: build_purl("generic", Some("native"), lib, None),
                            source: "native-library",
                            category: None,
                        },
                    );
                }
            }
        }

        // 5. Embedded frameworks & libraries (`techStack.embeddedFrameworks` / `embeddedLibraries`)
        for (key, kind, source) in [
            ("embeddedFrameworks", "framework", "embedded-framework"),
            ("embeddedLibraries", "library", "embedded-library"),
        ] {
            if let Some(items) = stack.get(key).and_then(Value::as_array) {
                for item in items.iter().filter_map(Value::as_str) {
                    if !item.is_empty() {
                        insert_component(
                            &mut table,
                            SbomComponent {
                                kind,
                                group: None,
                                name: item.to_string(),
                                version: None,
                                purl: build_purl("generic", Some("apple"), item, None),
                                source,
                                category: None,
                            },
                        );
                    }
                }
            }
        }

        // 6. Optional Apple system frameworks
        if options.include_system_frameworks
            && let Some(items) = stack.get("systemFrameworks").and_then(Value::as_array)
        {
            for item in items.iter().filter_map(Value::as_str) {
                if !item.is_empty() {
                    insert_component(
                        &mut table,
                        SbomComponent {
                            kind: "framework",
                            group: Some("apple-system".to_string()),
                            name: item.to_string(),
                            version: None,
                            purl: build_purl("generic", Some("apple-system"), item, None),
                            source: "system-framework",
                            category: None,
                        },
                    );
                }
            }
        }

        // 7. Recognized third-party SDKs (`techStack.thirdPartySdks`)
        if let Some(sdks) = stack.get("thirdPartySdks").and_then(Value::as_array) {
            for sdk in sdks {
                if let Some(sdk_name) = sdk.get("name").and_then(Value::as_str)
                    && !sdk_name.is_empty()
                {
                    let category = sdk
                        .get("category")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    insert_component(
                        &mut table,
                        SbomComponent {
                            kind: "library",
                            group: None,
                            name: sdk_name.to_string(),
                            version: None,
                            purl: build_purl("generic", Some("sdk"), sdk_name, None),
                            source: "third-party-sdk",
                            category,
                        },
                    );
                }
            }
        }
    }

    // 8. Apple nested bundles (iOS & macOS `components.*`)
    if let Some(components) = detail.get("components").and_then(Value::as_object) {
        for (key, kind, source) in [
            ("frameworks", "framework", "bundle-framework"),
            ("libraries", "library", "bundle-library"),
            ("plugins", "library", "bundle-plugin"),
            ("appExtensions", "application", "bundle-app-extension"),
            ("watchApps", "application", "bundle-watch-app"),
            ("helperApps", "application", "bundle-helper-app"),
            ("xpcServices", "application", "bundle-xpc-service"),
            ("extensions", "application", "bundle-extension"),
        ] {
            if let Some(arr) = components.get(key).and_then(Value::as_array) {
                for item in arr {
                    let (raw_name, version, group) = if let Some(name) = item.as_str() {
                        (name, None, None)
                    } else {
                        let Some(name) = item.get("name").and_then(Value::as_str) else {
                            continue;
                        };
                        let version = item
                            .get("version")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let group = item
                            .get("identifier")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        (name, version, group)
                    };
                    if raw_name.is_empty() {
                        continue;
                    }
                    let clean_name = raw_name
                        .strip_suffix(".framework")
                        .unwrap_or(raw_name)
                        .to_string();
                    let purl =
                        build_purl("generic", Some("apple"), &clean_name, version.as_deref());
                    insert_component(
                        &mut table,
                        SbomComponent {
                            kind,
                            group,
                            name: clean_name,
                            version,
                            purl,
                            source,
                            category: None,
                        },
                    );
                }
            }
        }
    }

    // 9. Linux DEB `debian.depends`
    if let Some(deps) = analysis
        .get("debian")
        .and_then(|d| d.get("depends"))
        .and_then(Value::as_array)
    {
        for raw in deps.iter().filter_map(Value::as_str) {
            let (pkg_name, ver) = split_deb_dep(raw);
            if !pkg_name.is_empty() {
                let purl = build_purl("deb", Some("debian"), &pkg_name, ver.as_deref());
                insert_component(
                    &mut table,
                    SbomComponent {
                        kind: "library",
                        group: Some("debian".to_string()),
                        name: pkg_name,
                        version: ver,
                        purl,
                        source: "debian-depends",
                        category: None,
                    },
                );
            }
        }
    }

    // 10. Linux RPM `rpm.requires`
    if let Some(reqs) = analysis
        .get("rpm")
        .and_then(|r| r.get("requires"))
        .and_then(Value::as_array)
    {
        for raw in reqs.iter().filter_map(Value::as_str) {
            let (pkg_name, ver) = split_rpm_dep(raw);
            if !pkg_name.is_empty() {
                let purl = build_purl("rpm", Some("generic"), &pkg_name, ver.as_deref());
                insert_component(
                    &mut table,
                    SbomComponent {
                        kind: "library",
                        group: Some("rpm".to_string()),
                        name: pkg_name,
                        version: ver,
                        purl,
                        source: "rpm-requires",
                        category: None,
                    },
                );
            }
        }
    }

    SbomInventory {
        root,
        components: table.into_values().collect(),
    }
}

// ── CycloneDX 1.5 JSON ────────────────────────────────────────────────────────

fn render_cyclonedx(inventory: &SbomInventory, timestamp: &str, options: &SbomOptions) -> Value {
    let root_ref = format!("pkg-root-{}", sanitize_id(&inventory.root.name));
    let mut root_component = Map::new();
    root_component.insert("type".to_string(), Value::String("application".to_string()));
    root_component.insert("bom-ref".to_string(), Value::String(root_ref.clone()));
    root_component.insert(
        "name".to_string(),
        Value::String(inventory.root.name.clone()),
    );
    if let Some(ref version) = inventory.root.version {
        root_component.insert("version".to_string(), Value::String(version.clone()));
    }
    root_component.insert(
        "purl".to_string(),
        Value::String(inventory.root.purl.clone()),
    );
    if let Some(ref sha256) = inventory.root.sha256 {
        root_component.insert(
            "hashes".to_string(),
            json!([{ "alg": "SHA-256", "content": sha256 }]),
        );
    }
    let mut root_props = Vec::new();
    for (prop, val) in [
        ("fastforge:platform", inventory.root.platform.as_deref()),
        ("fastforge:format", inventory.root.format.as_deref()),
        ("fastforge:identifier", inventory.root.identifier.as_deref()),
        (
            "fastforge:buildNumber",
            inventory.root.build_number.as_deref(),
        ),
        ("fastforge:runtime", inventory.root.runtime.as_deref()),
    ] {
        if let Some(val) = val {
            root_props.push(json!({ "name": prop, "value": val }));
        }
    }
    if !inventory.root.architectures.is_empty() {
        root_props.push(json!({
            "name": "fastforge:architectures",
            "value": inventory.root.architectures.join(",")
        }));
    }
    if !root_props.is_empty() {
        root_component.insert("properties".to_string(), Value::Array(root_props));
    }

    let mut metadata = Map::new();
    metadata.insert(
        "timestamp".to_string(),
        Value::String(timestamp.to_string()),
    );
    metadata.insert(
        "tools".to_string(),
        json!({
            "components": [{
                "type": "application",
                "name": "fastforge",
                "version": env!("CARGO_PKG_VERSION")
            }]
        }),
    );
    metadata.insert("component".to_string(), Value::Object(root_component));
    if let Some(ref supplier) = options.supplier {
        metadata.insert("supplier".to_string(), json!({ "name": supplier }));
    }

    let mut cdx_components = Vec::with_capacity(inventory.components.len());
    let mut depends_on = Vec::with_capacity(inventory.components.len());
    for (idx, comp) in inventory.components.iter().enumerate() {
        let bom_ref = format!("comp-{}-{}", idx + 1, sanitize_id(&comp.name));
        depends_on.push(Value::String(bom_ref.clone()));

        let mut item = Map::new();
        item.insert("type".to_string(), Value::String(comp.kind.to_string()));
        item.insert("bom-ref".to_string(), Value::String(bom_ref));
        if let Some(ref group) = comp.group {
            item.insert("group".to_string(), Value::String(group.clone()));
        }
        item.insert("name".to_string(), Value::String(comp.name.clone()));
        if let Some(ref version) = comp.version {
            item.insert("version".to_string(), Value::String(version.clone()));
        }
        item.insert("purl".to_string(), Value::String(comp.purl.clone()));
        let mut props = vec![json!({ "name": "fastforge:source", "value": comp.source })];
        if let Some(ref category) = comp.category {
            props.push(json!({ "name": "fastforge:category", "value": category }));
        }
        item.insert("properties".to_string(), Value::Array(props));
        cdx_components.push(Value::Object(item));
    }

    let serial_seed = format!(
        "{}|{}|{}|{}",
        inventory.root.purl,
        inventory.root.sha256.as_deref().unwrap_or(""),
        timestamp,
        inventory.components.len()
    );
    let serial_number = format!("urn:uuid:{}", deterministic_uuid(&serial_seed));

    json!({
        "$schema": "http://cyclonedx.org/schema/bom-1.5.schema.json",
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "serialNumber": serial_number,
        "version": 1,
        "metadata": Value::Object(metadata),
        "components": cdx_components,
        "dependencies": [{
            "ref": root_ref,
            "dependsOn": depends_on
        }]
    })
}

// ── SPDX 2.3 JSON ─────────────────────────────────────────────────────────────

fn render_spdx(inventory: &SbomInventory, timestamp: &str, options: &SbomOptions) -> Value {
    let root_spdx_id = format!("SPDXRef-Package-{}", sanitize_id(&inventory.root.name));
    let doc_name = match &inventory.root.version {
        Some(ver) => format!("{}-{}-sbom", inventory.root.name, ver),
        None => format!("{}-sbom", inventory.root.name),
    };
    let ns_seed = format!(
        "{}|{}|{}",
        inventory.root.purl,
        inventory.root.sha256.as_deref().unwrap_or(""),
        timestamp
    );
    let document_namespace = format!(
        "https://fastforge.dev/spdx/{}-{}",
        sanitize_id(&doc_name),
        deterministic_uuid(&ns_seed)
    );

    let mut creators = vec![Value::String(format!(
        "Tool: fastforge-{}",
        env!("CARGO_PKG_VERSION")
    ))];
    if let Some(ref supplier) = options.supplier {
        creators.push(Value::String(format!("Organization: {}", supplier)));
    }

    let mut root_pkg = Map::new();
    root_pkg.insert("SPDXID".to_string(), Value::String(root_spdx_id.clone()));
    root_pkg.insert(
        "name".to_string(),
        Value::String(inventory.root.name.clone()),
    );
    if let Some(ref version) = inventory.root.version {
        root_pkg.insert("versionInfo".to_string(), Value::String(version.clone()));
    }
    root_pkg.insert(
        "downloadLocation".to_string(),
        Value::String("NOASSERTION".to_string()),
    );
    root_pkg.insert("filesAnalyzed".to_string(), Value::Bool(false));
    root_pkg.insert(
        "primaryPackagePurpose".to_string(),
        Value::String("APPLICATION".to_string()),
    );
    if let Some(ref supplier) = options.supplier {
        root_pkg.insert(
            "supplier".to_string(),
            Value::String(format!("Organization: {}", supplier)),
        );
    }
    if let Some(ref sha256) = inventory.root.sha256 {
        root_pkg.insert(
            "checksums".to_string(),
            json!([{ "algorithm": "SHA256", "checksumValue": sha256 }]),
        );
    }
    root_pkg.insert(
        "externalRefs".to_string(),
        json!([{
            "referenceCategory": "PACKAGE-MANAGER",
            "referenceType": "purl",
            "referenceLocator": inventory.root.purl
        }]),
    );
    root_pkg.insert(
        "licenseConcluded".to_string(),
        Value::String("NOASSERTION".to_string()),
    );
    root_pkg.insert(
        "licenseDeclared".to_string(),
        Value::String("NOASSERTION".to_string()),
    );
    root_pkg.insert(
        "copyrightText".to_string(),
        Value::String("NOASSERTION".to_string()),
    );

    let mut packages = Vec::with_capacity(inventory.components.len() + 1);
    packages.push(Value::Object(root_pkg));

    let mut relationships = Vec::with_capacity(inventory.components.len() + 1);
    relationships.push(json!({
        "spdxElementId": "SPDXRef-DOCUMENT",
        "relationshipType": "DESCRIBES",
        "relatedSpdxElement": root_spdx_id
    }));

    for (idx, comp) in inventory.components.iter().enumerate() {
        let pkg_id = format!("SPDXRef-Comp-{}-{}", idx + 1, sanitize_id(&comp.name));
        let full_name = match &comp.group {
            Some(group) if comp.purl.starts_with("pkg:maven/") => {
                format!("{}:{}", group, comp.name)
            }
            Some(group) if comp.purl.starts_with("pkg:npm/") => format!("{}/{}", group, comp.name),
            _ => comp.name.clone(),
        };

        let mut pkg = Map::new();
        pkg.insert("SPDXID".to_string(), Value::String(pkg_id.clone()));
        pkg.insert("name".to_string(), Value::String(full_name));
        if let Some(ref version) = comp.version {
            pkg.insert("versionInfo".to_string(), Value::String(version.clone()));
        }
        pkg.insert(
            "downloadLocation".to_string(),
            Value::String("NOASSERTION".to_string()),
        );
        pkg.insert("filesAnalyzed".to_string(), Value::Bool(false));
        pkg.insert(
            "primaryPackagePurpose".to_string(),
            Value::String(
                if comp.kind == "application" {
                    "APPLICATION"
                } else {
                    "LIBRARY"
                }
                .to_string(),
            ),
        );
        pkg.insert(
            "externalRefs".to_string(),
            json!([{
                "referenceCategory": "PACKAGE-MANAGER",
                "referenceType": "purl",
                "referenceLocator": comp.purl
            }]),
        );
        pkg.insert(
            "licenseConcluded".to_string(),
            Value::String("NOASSERTION".to_string()),
        );
        pkg.insert(
            "licenseDeclared".to_string(),
            Value::String("NOASSERTION".to_string()),
        );
        pkg.insert(
            "copyrightText".to_string(),
            Value::String("NOASSERTION".to_string()),
        );
        packages.push(Value::Object(pkg));

        relationships.push(json!({
            "spdxElementId": root_spdx_id,
            "relationshipType": "DEPENDS_ON",
            "relatedSpdxElement": pkg_id
        }));
    }

    json!({
        "spdxVersion": "SPDX-2.3",
        "dataLicense": "CC0-1.0",
        "SPDXID": "SPDXRef-DOCUMENT",
        "name": doc_name,
        "documentNamespace": document_namespace,
        "creationInfo": {
            "created": timestamp,
            "creators": creators
        },
        "documentDescribes": [root_spdx_id],
        "packages": packages,
        "relationships": relationships
    })
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn detail_of(payload: &Value) -> &Value {
    payload
        .get("app")
        .filter(|v| v.is_object())
        .unwrap_or(payload)
}

fn insert_component(table: &mut BTreeMap<String, SbomComponent>, comp: SbomComponent) {
    let key = match &comp.group {
        Some(group) if comp.purl.starts_with("pkg:maven/") || comp.purl.starts_with("pkg:npm/") => {
            format!(
                "{}:{}:{}",
                comp.kind,
                group.to_ascii_lowercase(),
                comp.name.to_ascii_lowercase()
            )
        }
        _ => format!("{}:{}", comp.kind, comp.name.to_ascii_lowercase()),
    };

    match table.get_mut(&key) {
        Some(existing) => {
            // Prefer the richer entry (versioned or carrying group/category).
            if existing.version.is_none() && comp.version.is_some() {
                existing.version = comp.version;
                existing.purl = comp.purl;
            }
            if existing.group.is_none() && comp.group.is_some() {
                existing.group = comp.group;
            }
            if existing.category.is_none() && comp.category.is_some() {
                existing.category = comp.category;
            }
        }
        None => {
            table.insert(key, comp);
        }
    }
}

fn maven_or_generic_component(
    raw_name: &str,
    version: Option<String>,
    source: &'static str,
) -> SbomComponent {
    if let Some((group, artifact)) = raw_name.split_once(':')
        && !group.is_empty()
        && !artifact.is_empty()
    {
        let purl = build_purl("maven", Some(group), artifact, version.as_deref());
        return SbomComponent {
            kind: "library",
            group: Some(group.to_string()),
            name: artifact.to_string(),
            version,
            purl,
            source,
            category: None,
        };
    }

    let purl = build_purl("generic", None, raw_name, version.as_deref());
    SbomComponent {
        kind: "library",
        group: None,
        name: raw_name.to_string(),
        version,
        purl,
        source,
        category: None,
    }
}

fn split_npm_name(raw: &str) -> (Option<String>, String) {
    if raw.starts_with('@')
        && let Some((scope, name)) = raw.split_once('/')
    {
        return (Some(scope.to_string()), name.to_string());
    }
    (None, raw.to_string())
}

fn clean_npm_version(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['^', '~', '=', '>', '<', ' '])
        .trim()
        .to_string()
}

/// Parses a Debian dependency entry such as `"libgtk-3-0 (>= 3.20)"` or `"libc6"`.
fn split_deb_dep(spec: &str) -> (String, Option<String>) {
    let trimmed = spec.trim();
    if let Some((head, rest)) = trimmed.split_once(" (")
        && let Some(ver_expr) = rest.strip_suffix(')')
        && !ver_expr.contains(['(', ')'])
    {
        let name = head.trim().to_string();
        let ver = ver_expr
            .trim()
            .trim_start_matches(['>', '<', '=', ' '])
            .trim()
            .to_string();
        if !name.is_empty() {
            return (name, (!ver.is_empty()).then_some(ver));
        }
    }
    (trimmed.to_string(), None)
}

/// Parses an RPM `Requires` entry without corrupting capability parentheses
/// like `libgtk-3.so.0()(64bit)` or `libc.so.6(GLIBC_2.34)(64bit)`.
///
/// Supports both standard operator constraints (`glibc >= 2.34`,
/// `rpmlib(CompressedFileNames) <= 3.0.4-1`) and `name (ver)` formatting.
fn split_rpm_dep(spec: &str) -> (String, Option<String>) {
    let trimmed = spec.trim();
    for op in [" >= ", " <= ", " = ", " > ", " < "] {
        if let Some((name, ver)) = trimmed.split_once(op) {
            let name = name.trim();
            let ver = ver.trim();
            if !name.is_empty() && !ver.is_empty() {
                return (name.to_string(), Some(ver.to_string()));
            }
        }
    }
    if let Some((head, rest)) = trimmed.rsplit_once(" (")
        && let Some(ver_expr) = rest.strip_suffix(')')
        && !ver_expr.is_empty()
        && !ver_expr.contains(['(', ')'])
    {
        let name = head.trim();
        let ver = ver_expr
            .trim()
            .trim_start_matches(['>', '<', '=', ' '])
            .trim();
        if !name.is_empty() && !ver.is_empty() {
            return (name.to_string(), Some(ver.to_string()));
        }
    }
    (trimmed.to_string(), None)
}

fn build_generic_purl(
    platform: Option<&str>,
    name: &str,
    version: Option<&str>,
    format: Option<&str>,
) -> String {
    let mut purl = build_purl("generic", platform, name, version);
    if let Some(fmt) = format {
        purl.push_str("?format=");
        purl.push_str(&encode_purl_segment(fmt));
    }
    purl
}

fn build_purl(kind: &str, namespace: Option<&str>, name: &str, version: Option<&str>) -> String {
    let mut out = format!("pkg:{}/", kind);
    if let Some(ns) = namespace.filter(|s| !s.is_empty()) {
        out.push_str(&encode_purl_segment(ns));
        out.push('/');
    }
    out.push_str(&encode_purl_segment(name));
    if let Some(ver) = version.filter(|s| !s.is_empty()) {
        out.push('@');
        out.push_str(&encode_purl_segment(ver));
    }
    out
}

fn encode_purl_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

/// Sanitizes an identifier so it is valid for both CycloneDX `bom-ref` and
/// SPDX `SPDXID` (which allows only ASCII letters, digits, `.`, and `-`).
fn sanitize_id(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '.' || ch == '-' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "item".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Derives a deterministic RFC 4122 v5-like UUID string from `seed` via SHA-256.
fn deterministic_uuid(seed: &str) -> String {
    let digest = Sha256::digest(seed.as_bytes());
    let mut b = [0u8; 16];
    b.copy_from_slice(&digest[..16]);
    b[6] = (b[6] & 0x0F) | 0x50; // version 5
    b[8] = (b[8] & 0x3F) | 0x80; // RFC 4122 variant
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0],
        b[1],
        b[2],
        b[3],
        b[4],
        b[5],
        b[6],
        b[7],
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_android_analysis() -> Value {
        json!({
            "platform": "android",
            "format": "aab",
            "identifier": "com.example.demo",
            "name": "Demo App",
            "version": "2.1.0",
            "buildNumber": 42,
            "fileName": "demo-2.1.0.aab",
            "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "abis": ["arm64-v8a", "armeabi-v7a"],
            "techStack": {
                "runtime": "flutter",
                "flutter": { "plugins": ["url_launcher_android", "path_provider_android"] },
                "dependencies": [
                    { "name": "androidx.core:core", "version": "1.17.0" },
                    { "name": "com.squareup.okhttp3:okhttp", "version": "4.12.0" }
                ],
                "nativeLibraries": ["libflutter.so", "libapp.so"]
            }
        })
    }

    fn sample_macos_electron_dmg() -> Value {
        json!({
            "platform": "macos",
            "format": "dmg",
            "identifier": "com.example.desktop",
            "name": "DesktopApp",
            "version": "3.0.0",
            "buildNumber": "300",
            "sha256": "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789",
            "app": {
                "architectures": ["arm64", "x86_64"],
                "components": {
                    "frameworks": [
                        { "name": "Sparkle.framework", "identifier": "org.sparkle-project.Sparkle", "version": "2.6.4" }
                    ]
                },
                "techStack": {
                    "runtime": "electron",
                    "electron": {
                        "version": "33.2.0",
                        "package": {
                            "dependencies": {
                                "@sentry/electron": "^5.4.0",
                                "lodash": "~4.17.21"
                            }
                        }
                    },
                    "embeddedFrameworks": ["Sparkle"],
                    "systemFrameworks": ["Foundation", "AppKit"],
                    "thirdPartySdks": [{ "name": "Sparkle", "category": "updater" }]
                }
            }
        })
    }

    #[test]
    fn generates_valid_cyclonedx_1_5_for_android_aab() {
        let opts = SbomOptions {
            supplier: Some("Example Corp".to_string()),
            include_system_frameworks: false,
            timestamp: Some("2026-08-04T12:00:00Z".to_string()),
        };
        let bom = generate_sbom(&sample_android_analysis(), SbomFormat::CycloneDx, &opts);

        assert_eq!(bom["bomFormat"], "CycloneDX");
        assert_eq!(bom["specVersion"], "1.5");
        assert!(
            bom["serialNumber"]
                .as_str()
                .unwrap()
                .starts_with("urn:uuid:")
        );
        assert_eq!(bom["metadata"]["timestamp"], "2026-08-04T12:00:00Z");
        assert_eq!(bom["metadata"]["supplier"]["name"], "Example Corp");
        assert_eq!(bom["metadata"]["component"]["name"], "Demo App");
        assert_eq!(bom["metadata"]["component"]["version"], "2.1.0");
        assert_eq!(
            bom["metadata"]["component"]["purl"],
            "pkg:generic/android/com.example.demo@2.1.0?format=aab"
        );

        let components = bom["components"].as_array().unwrap();
        let purls: Vec<&str> = components
            .iter()
            .filter_map(|c| c["purl"].as_str())
            .collect();
        assert!(purls.contains(&"pkg:maven/androidx.core/core@1.17.0"));
        assert!(purls.contains(&"pkg:maven/com.squareup.okhttp3/okhttp@4.12.0"));
        assert!(purls.contains(&"pkg:pub/url_launcher_android"));
        assert!(purls.contains(&"pkg:generic/native/libflutter.so"));

        let deps = bom["dependencies"][0]["dependsOn"].as_array().unwrap();
        assert_eq!(deps.len(), components.len());
    }

    #[test]
    fn generates_valid_spdx_2_3_for_macos_electron_dmg_and_deduplicates_frameworks() {
        let opts = SbomOptions {
            supplier: Some("Example Corp".to_string()),
            include_system_frameworks: false,
            timestamp: Some("2026-08-04T12:00:00Z".to_string()),
        };
        let spdx = generate_sbom(&sample_macos_electron_dmg(), SbomFormat::Spdx, &opts);

        assert_eq!(spdx["spdxVersion"], "SPDX-2.3");
        assert_eq!(spdx["dataLicense"], "CC0-1.0");
        assert_eq!(spdx["SPDXID"], "SPDXRef-DOCUMENT");
        assert_eq!(spdx["name"], "DesktopApp-3.0.0-sbom");

        let packages = spdx["packages"].as_array().unwrap();
        let purls: Vec<&str> = packages
            .iter()
            .filter_map(|p| p["externalRefs"][0]["referenceLocator"].as_str())
            .collect();
        assert!(purls.contains(&"pkg:npm/electron@33.2.0"));
        assert!(purls.contains(&"pkg:npm/%40sentry/electron@5.4.0"));
        assert!(purls.contains(&"pkg:npm/lodash@4.17.21"));
        assert!(purls.contains(&"pkg:generic/apple/Sparkle@2.6.4"));
        // System frameworks excluded by default
        assert!(!purls.iter().any(|p| p.contains("Foundation")));

        // Verify SPDXID format (only ASCII alnum, `.`, `-`)
        for pkg in packages {
            let id = pkg["SPDXID"].as_str().unwrap();
            assert!(id.starts_with("SPDXRef-"));
            assert!(
                id.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'),
                "invalid SPDXID: {id}"
            );
        }

        // System frameworks included when opted in
        let with_sys = generate_sbom(
            &sample_macos_electron_dmg(),
            SbomFormat::Spdx,
            &SbomOptions {
                include_system_frameworks: true,
                ..opts
            },
        );
        let sys_purls: Vec<&str> = with_sys["packages"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p["externalRefs"][0]["referenceLocator"].as_str())
            .collect();
        assert!(sys_purls.contains(&"pkg:generic/apple-system/Foundation"));
    }

    #[test]
    fn extracts_linux_deb_and_rpm_dependencies() {
        let deb = json!({
            "platform": "linux",
            "format": "deb",
            "identifier": "demo-app",
            "version": "1.0.0",
            "debian": { "depends": ["libgtk-3-0 (>= 3.20)", "libc6"] }
        });
        let bom = generate_sbom(&deb, SbomFormat::CycloneDx, &SbomOptions::default());
        let purls: Vec<&str> = bom["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["purl"].as_str())
            .collect();
        assert!(purls.contains(&"pkg:deb/debian/libgtk-3-0@3.20"));
        assert!(purls.contains(&"pkg:deb/debian/libc6"));

        let rpm = json!({
            "platform": "linux",
            "format": "rpm",
            "identifier": "demo-rpm",
            "version": "1.0.0",
            "rpm": {
                "requires": [
                    "libgtk-3.so.0()(64bit)",
                    "libc.so.6(GLIBC_2.34)(64bit)",
                    "glibc >= 2.34",
                    "rpmlib(CompressedFileNames) <= 3.0.4-1",
                    "gtk3 (3.24)"
                ]
            }
        });
        let rpm_bom = generate_sbom(&rpm, SbomFormat::CycloneDx, &SbomOptions::default());
        let rpm_comps = rpm_bom["components"].as_array().unwrap();
        let find_comp = |name: &str| {
            rpm_comps
                .iter()
                .find(|c| c["name"].as_str() == Some(name))
                .unwrap_or_else(|| panic!("missing component {name} in {rpm_comps:?}"))
        };

        let gtk_cap = find_comp("libgtk-3.so.0()(64bit)");
        assert!(gtk_cap.get("version").is_none());
        assert!(!gtk_cap["purl"].as_str().unwrap().contains('@'));

        let glibc_cap = find_comp("libc.so.6(GLIBC_2.34)(64bit)");
        assert!(glibc_cap.get("version").is_none());

        let glibc = find_comp("glibc");
        assert_eq!(glibc["version"], "2.34");
        assert_eq!(glibc["purl"], "pkg:rpm/generic/glibc@2.34");

        let rpmlib = find_comp("rpmlib(CompressedFileNames)");
        assert_eq!(rpmlib["version"], "3.0.4-1");

        let gtk3 = find_comp("gtk3");
        assert_eq!(gtk3["version"], "3.24");
        assert_eq!(gtk3["purl"], "pkg:rpm/generic/gtk3@3.24");
    }

    #[test]
    fn extracts_ios_and_macos_bundle_components_including_string_libraries() {
        let ios = json!({
            "platform": "ios",
            "format": "ipa",
            "identifier": "com.example.ios",
            "name": "ExampleIOS",
            "version": "1.0.0",
            "components": {
                "frameworks": [
                    { "name": "Flutter.framework", "identifier": "io.flutter.flutter", "version": "1.0" }
                ],
                "libraries": ["libfoo.dylib", "libbar.dylib"],
                "appExtensions": [
                    { "name": "ShareExtension.appex", "identifier": "com.example.ios.share", "version": "1.0.0" }
                ],
                "watchApps": [
                    { "name": "CompanionWatch.app", "identifier": "com.example.ios.watch", "version": "1.0.0" }
                ]
            }
        });
        let ios_bom = generate_sbom(&ios, SbomFormat::CycloneDx, &SbomOptions::default());
        let ios_names: Vec<&str> = ios_bom["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["name"].as_str())
            .collect();
        assert!(ios_names.contains(&"Flutter"));
        assert!(ios_names.contains(&"libfoo.dylib"));
        assert!(ios_names.contains(&"libbar.dylib"));
        assert!(ios_names.contains(&"ShareExtension.appex"));
        assert!(ios_names.contains(&"CompanionWatch.app"));

        let macos = json!({
            "platform": "macos",
            "format": "app",
            "identifier": "com.example.mac",
            "name": "ExampleMac",
            "version": "1.0.0",
            "components": {
                "libraries": [{ "name": "libcrypto.dylib", "sizeBytes": 1234 }],
                "helperApps": [{ "name": "Example Helper.app", "identifier": "com.example.mac.helper", "version": "1.0.0" }],
                "xpcServices": [{ "name": "com.example.mac.xpc", "identifier": "com.example.mac.xpc", "version": "1.0.0" }]
            }
        });
        let mac_bom = generate_sbom(&macos, SbomFormat::CycloneDx, &SbomOptions::default());
        let mac_names: Vec<&str> = mac_bom["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["name"].as_str())
            .collect();
        assert!(mac_names.contains(&"libcrypto.dylib"));
        assert!(mac_names.contains(&"Example Helper.app"));
        assert!(mac_names.contains(&"com.example.mac.xpc"));
    }
}
