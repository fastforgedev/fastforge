//! Compares two analyzed artifact payloads (`base` vs `head`) across size,
//! breakdown, dependencies, permissions/capabilities, architectures, and
//! signing state, and evaluates optional CI threshold gates.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Built-in high-risk / sensitive permissions across Android, Apple, Windows,
/// and OpenHarmony platforms.
const SENSITIVE_PERMISSIONS: &[&str] = &[
    // Android
    "android.permission.CAMERA",
    "android.permission.RECORD_AUDIO",
    "android.permission.ACCESS_FINE_LOCATION",
    "android.permission.ACCESS_COARSE_LOCATION",
    "android.permission.ACCESS_BACKGROUND_LOCATION",
    "android.permission.READ_CONTACTS",
    "android.permission.WRITE_CONTACTS",
    "android.permission.READ_CALL_LOG",
    "android.permission.WRITE_CALL_LOG",
    "android.permission.READ_PHONE_STATE",
    "android.permission.CALL_PHONE",
    "android.permission.SEND_SMS",
    "android.permission.READ_SMS",
    "android.permission.RECEIVE_SMS",
    "android.permission.READ_EXTERNAL_STORAGE",
    "android.permission.WRITE_EXTERNAL_STORAGE",
    "android.permission.MANAGE_EXTERNAL_STORAGE",
    "android.permission.SYSTEM_ALERT_WINDOW",
    "android.permission.REQUEST_INSTALL_PACKAGES",
    "android.permission.QUERY_ALL_PACKAGES",
    "android.permission.BODY_SENSORS",
    "android.permission.READ_CALENDAR",
    "android.permission.WRITE_CALENDAR",
    // Apple privacy usage descriptions
    "NSCameraUsageDescription",
    "NSMicrophoneUsageDescription",
    "NSLocationAlwaysUsageDescription",
    "NSLocationAlwaysAndWhenInUseUsageDescription",
    "NSLocationWhenInUseUsageDescription",
    "NSContactsUsageDescription",
    "NSPhotoLibraryUsageDescription",
    "NSPhotoLibraryAddUsageDescription",
    "NSUserTrackingUsageDescription",
    "NSHealthShareUsageDescription",
    "NSHealthUpdateUsageDescription",
    "NSBluetoothAlwaysUsageDescription",
    "NSCalendarsUsageDescription",
    "NSFaceIDUsageDescription",
    // OpenHarmony
    "ohos.permission.CAMERA",
    "ohos.permission.MICROPHONE",
    "ohos.permission.LOCATION",
    "ohos.permission.APPROXIMATELY_LOCATION",
    "ohos.permission.LOCATION_IN_BACKGROUND",
    "ohos.permission.READ_CONTACTS",
    "ohos.permission.WRITE_CONTACTS",
    "ohos.permission.READ_MEDIA",
    "ohos.permission.WRITE_MEDIA",
    "ohos.permission.SEND_MESSAGES",
    // Windows MSIX restricted/device capabilities
    "runFullTrust",
    "broadFileSystemAccess",
    "webcam",
    "microphone",
    "location",
    "contacts",
];

/// CI threshold rules evaluated against a [`DiffReport`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffThresholds {
    /// Fail when `size.deltaBytes` exceeds this many bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_size_increase_bytes: Option<u64>,
    /// Fail when `size.deltaPercent` exceeds this percentage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_size_increase_percent: Option<f64>,
    /// Fail when any new permission/capability is added.
    #[serde(default)]
    pub fail_on_new_permissions: bool,
    /// Fail when any newly added permission is classified as sensitive.
    #[serde(default)]
    pub fail_on_sensitive_permissions: bool,
    /// Fail when any newly added permission matches one of these names (case-insensitive).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden_permissions: Vec<String>,
    /// Fail when the number of newly added dependencies exceeds this count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_new_dependencies: Option<usize>,
    /// Fail when code signing regresses (e.g. signed -> unsigned, verified -> unverified).
    #[serde(default)]
    pub fail_on_signing_downgrade: bool,
}

impl DiffThresholds {
    pub fn is_empty(&self) -> bool {
        self.max_size_increase_bytes.is_none()
            && self.max_size_increase_percent.is_none()
            && !self.fail_on_new_permissions
            && !self.fail_on_sensitive_permissions
            && self.forbidden_permissions.is_empty()
            && self.max_new_dependencies.is_none()
            && !self.fail_on_signing_downgrade
    }
}

/// Complete comparison result between two analyzed artifacts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffReport {
    pub base: ArtifactSummary,
    pub head: ArtifactSummary,
    pub size: SizeDiff,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub size_breakdown: Vec<SizeDeltaItem>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub largest_entries: Vec<SizeDeltaItem>,
    pub dependencies: DependenciesDiff,
    #[serde(skip_serializing_if = "StringSetDiff::is_empty")]
    pub native_libraries: StringSetDiff,
    #[serde(skip_serializing_if = "StringSetDiff::is_empty")]
    pub embedded_frameworks: StringSetDiff,
    #[serde(skip_serializing_if = "StringSetDiff::is_empty")]
    pub third_party_sdks: StringSetDiff,
    pub permissions: PermissionsDiff,
    #[serde(skip_serializing_if = "StringSetDiff::is_empty")]
    pub architectures: StringSetDiff,
    pub signing: SigningDiff,
    pub gate: GateResult,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_number: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SizeDiff {
    pub base_bytes: u64,
    pub head_bytes: u64,
    pub delta_bytes: i64,
    pub delta_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uncompressed_base_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uncompressed_head_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uncompressed_delta_bytes: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SizeDeltaItem {
    pub name: String,
    pub base_bytes: u64,
    pub head_bytes: u64,
    pub delta_bytes: i64,
    pub delta_percent: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyEntry {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyVersionChange {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_version: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependenciesDiff {
    pub base_count: usize,
    pub head_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<DependencyEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<DependencyEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<DependencyVersionChange>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StringSetDiff {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
}

impl StringSetDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionsDiff {
    pub base_count: usize,
    pub head_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added_sensitive: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SigningDiff {
    pub base_state: String,
    pub head_state: String,
    pub changed: bool,
    pub downgraded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateResult {
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<GateViolation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateViolation {
    pub rule: String,
    pub message: String,
    pub actual: String,
    pub limit: String,
}

/// Computes the diff between `base` and `head` analysis payloads and evaluates
/// `thresholds`.
pub fn diff_analyses(base: &Value, head: &Value, thresholds: &DiffThresholds) -> DiffReport {
    let base_summary = extract_summary(base);
    let head_summary = extract_summary(head);

    let base_bytes = base_summary.size_bytes;
    let head_bytes = head_summary.size_bytes;
    let delta_bytes = signed_delta(base_bytes, head_bytes);
    let delta_percent = percent_delta(base_bytes, delta_bytes);

    let uncompressed_base_bytes = extract_uncompressed_bytes(base);
    let uncompressed_head_bytes = extract_uncompressed_bytes(head);
    let uncompressed_delta_bytes = match (uncompressed_base_bytes, uncompressed_head_bytes) {
        (Some(b), Some(h)) => Some(signed_delta(b, h)),
        _ => None,
    };

    let size = SizeDiff {
        base_bytes,
        head_bytes,
        delta_bytes,
        delta_percent,
        uncompressed_base_bytes,
        uncompressed_head_bytes,
        uncompressed_delta_bytes,
    };

    let size_breakdown =
        diff_size_map(&extract_size_breakdown(base), &extract_size_breakdown(head));
    let largest_entries = diff_size_map(
        &extract_largest_entries(base),
        &extract_largest_entries(head),
    );

    let dependencies = diff_dependencies(&extract_dependencies(base), &extract_dependencies(head));
    let native_libraries = diff_string_sets(
        &extract_string_array_at(base, &["techStack", "nativeLibraries"]),
        &extract_string_array_at(head, &["techStack", "nativeLibraries"]),
    );
    let embedded_frameworks = diff_string_sets(
        &extract_string_array_at(base, &["techStack", "embeddedFrameworks"]),
        &extract_string_array_at(head, &["techStack", "embeddedFrameworks"]),
    );
    let third_party_sdks = diff_string_sets(
        &extract_third_party_sdks(base),
        &extract_third_party_sdks(head),
    );
    let permissions = diff_permissions(&extract_permissions(base), &extract_permissions(head));
    let architectures =
        diff_string_sets(&extract_architectures(base), &extract_architectures(head));
    let signing = diff_signing(base, head);

    let gate = evaluate_gate(&size, &dependencies, &permissions, &signing, thresholds);

    DiffReport {
        base: base_summary,
        head: head_summary,
        size,
        size_breakdown,
        largest_entries,
        dependencies,
        native_libraries,
        embedded_frameworks,
        third_party_sdks,
        permissions,
        architectures,
        signing,
        gate,
    }
}

/// Parses a human-readable byte size such as `500KB`, `2MB`, `1.5MiB`, or `1048576`.
pub fn parse_byte_size(input: &str) -> Result<u64, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Size value cannot be empty".to_string());
    }
    if trimmed.starts_with('-') {
        return Err(format!("Size value must be non-negative: '{}'", input));
    }

    let split_idx = trimmed
        .find(|ch: char| !(ch.is_ascii_digit() || ch == '.' || ch == '_'))
        .unwrap_or(trimmed.len());
    let num_part = trimmed[..split_idx].replace('_', "");
    let unit_part = trimmed[split_idx..].trim().to_ascii_lowercase();

    let value: f64 = num_part
        .parse()
        .map_err(|_| format!("Invalid size number: '{}'", input))?;
    if !value.is_finite() || value < 0.0 {
        return Err(format!("Invalid size number: '{}'", input));
    }

    let multiplier: f64 = match unit_part.as_str() {
        "" | "b" => 1.0,
        "k" | "kb" => 1_000.0,
        "m" | "mb" => 1_000_000.0,
        "g" | "gb" => 1_000_000_000.0,
        "kib" => 1024.0,
        "mib" => 1024.0 * 1024.0,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        _ => {
            return Err(format!(
                "Unsupported size unit '{}' in '{}' (use B, KB, MB, GB, KiB, MiB, or GiB)",
                trimmed[split_idx..].trim(),
                input
            ));
        }
    };

    let bytes = value * multiplier;
    if bytes > u64::MAX as f64 {
        return Err(format!("Size value overflows u64: '{}'", input));
    }
    Ok(bytes.round() as u64)
}

/// Returns whether a permission or privacy usage key is considered sensitive.
pub fn is_sensitive_permission(permission: &str) -> bool {
    let lower = permission.to_ascii_lowercase();
    SENSITIVE_PERMISSIONS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(permission))
        || lower.contains("camera")
        || lower.contains("microphone")
        || lower.contains("record_audio")
        || lower.contains("location")
        || lower.contains("contacts")
        || lower.contains("sms")
        || lower.contains("call_log")
        || lower.contains("tracking")
}

/// Formats a byte count cleanly (e.g. `1.4 MB`).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0usize;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} B", bytes)
    } else {
        format!("{:.1} {}", size, UNITS[unit])
    }
}

/// Formats a signed byte delta cleanly (e.g. `+256.0 KB` or `-12.5 KB` or `0 B`).
pub fn format_signed_bytes(delta: i64) -> String {
    if delta == 0 {
        return "0 B".to_string();
    }
    let sign = if delta > 0 { "+" } else { "-" };
    format!("{}{}", sign, format_bytes(delta.unsigned_abs()))
}

/// Renders a GitHub PR comment-ready Markdown diff report.
pub fn render_markdown(report: &DiffReport) -> String {
    let mut out = String::new();
    let title_name = report
        .head
        .name
        .as_deref()
        .or(report.head.identifier.as_deref())
        .or(report.head.file_name.as_deref())
        .unwrap_or("Artifact");
    out.push_str(&format!("## Package Diff: {}\n\n", title_name));

    let base_ver = version_label(&report.base);
    let head_ver = version_label(&report.head);
    if base_ver != "—" || head_ver != "—" {
        out.push_str(&format!(
            "- **Version**: `{}` -> `{}`\n",
            base_ver, head_ver
        ));
    }
    if let (Some(p), Some(f)) = (&report.head.platform, &report.head.format) {
        out.push_str(&format!("- **Target**: `{} / {}`\n", p, f));
    }
    out.push_str(&format!(
        "- **CI Gate**: {}\n\n",
        if report.gate.passed {
            "PASSED"
        } else {
            "FAILED"
        }
    ));

    out.push_str("### Summary\n\n");
    out.push_str("| Metric | Base | Head | Delta |\n");
    out.push_str("| --- | ---: | ---: | ---: |\n");
    out.push_str(&format!(
        "| Package size | {} | {} | {} ({:+.2}%) |\n",
        format_bytes(report.size.base_bytes),
        format_bytes(report.size.head_bytes),
        format_signed_bytes(report.size.delta_bytes),
        report.size.delta_percent
    ));
    if let (Some(b), Some(h), Some(d)) = (
        report.size.uncompressed_base_bytes,
        report.size.uncompressed_head_bytes,
        report.size.uncompressed_delta_bytes,
    ) {
        out.push_str(&format!(
            "| Uncompressed size | {} | {} | {} ({:+.2}%) |\n",
            format_bytes(b),
            format_bytes(h),
            format_signed_bytes(d),
            percent_delta(b, d)
        ));
    }
    out.push_str(&format!(
        "| Dependencies | {} | {} | +{} / -{} / ~{} |\n",
        report.dependencies.base_count,
        report.dependencies.head_count,
        report.dependencies.added.len(),
        report.dependencies.removed.len(),
        report.dependencies.changed.len()
    ));
    out.push_str(&format!(
        "| Permissions | {} | {} | +{} / -{} |\n",
        report.permissions.base_count,
        report.permissions.head_count,
        report.permissions.added.len(),
        report.permissions.removed.len()
    ));
    out.push_str(&format!(
        "| Signing | `{}` | `{}` | {} |\n\n",
        report.signing.base_state,
        report.signing.head_state,
        if report.signing.downgraded {
            "downgraded"
        } else if report.signing.changed {
            "changed"
        } else {
            "unchanged"
        }
    ));

    let changed_breakdown: Vec<&SizeDeltaItem> = report
        .size_breakdown
        .iter()
        .filter(|item| item.delta_bytes != 0)
        .take(15)
        .collect();
    if !changed_breakdown.is_empty() {
        out.push_str("### Size Breakdown Changes\n\n");
        out.push_str("| Component | Base | Head | Delta |\n");
        out.push_str("| --- | ---: | ---: | ---: |\n");
        for item in changed_breakdown {
            out.push_str(&format!(
                "| `{}` | {} | {} | {} ({:+.2}%) |\n",
                item.name,
                format_bytes(item.base_bytes),
                format_bytes(item.head_bytes),
                format_signed_bytes(item.delta_bytes),
                item.delta_percent
            ));
        }
        out.push('\n');
    }

    if !report.dependencies.added.is_empty()
        || !report.dependencies.removed.is_empty()
        || !report.dependencies.changed.is_empty()
    {
        out.push_str("### Dependency Changes\n\n");
        for dep in &report.dependencies.added {
            out.push_str(&format!("- Added `{}`\n", format_dep(dep)));
        }
        for dep in &report.dependencies.removed {
            out.push_str(&format!("- Removed `{}`\n", format_dep(dep)));
        }
        for change in &report.dependencies.changed {
            out.push_str(&format!(
                "- Updated `{}`: `{}` -> `{}`\n",
                change.name,
                change.from_version.as_deref().unwrap_or("—"),
                change.to_version.as_deref().unwrap_or("—")
            ));
        }
        out.push('\n');
    }

    if !report.permissions.added.is_empty() || !report.permissions.removed.is_empty() {
        out.push_str("### Permission Changes\n\n");
        for perm in &report.permissions.added {
            if report.permissions.added_sensitive.iter().any(|s| s == perm) {
                out.push_str(&format!("- Added `{}` *(sensitive)*\n", perm));
            } else {
                out.push_str(&format!("- Added `{}`\n", perm));
            }
        }
        for perm in &report.permissions.removed {
            out.push_str(&format!("- Removed `{}`\n", perm));
        }
        out.push('\n');
    }

    if !report.architectures.is_empty() {
        out.push_str("### Architecture Changes\n\n");
        for arch in &report.architectures.added {
            out.push_str(&format!("- Added `{}`\n", arch));
        }
        for arch in &report.architectures.removed {
            out.push_str(&format!("- Removed `{}`\n", arch));
        }
        out.push('\n');
    }

    if !report.gate.violations.is_empty() {
        out.push_str("### Threshold Violations\n\n");
        for v in &report.gate.violations {
            out.push_str(&format!(
                "- **{}**: {} (actual: `{}`, limit: `{}`)\n",
                v.rule, v.message, v.actual, v.limit
            ));
        }
        out.push('\n');
    }

    out
}

/// Renders a concise plain-text diff summary for terminals.
pub fn render_text(report: &DiffReport) -> String {
    let mut out = String::new();
    let name = report
        .head
        .name
        .as_deref()
        .or(report.head.identifier.as_deref())
        .or(report.head.file_name.as_deref())
        .unwrap_or("Artifact");
    out.push_str(&format!(
        "Diff: {} ({} -> {})\n",
        name,
        version_label(&report.base),
        version_label(&report.head)
    ));
    out.push_str(&format!(
        "Size: {} -> {} ({}, {:+.2}%)\n",
        format_bytes(report.size.base_bytes),
        format_bytes(report.size.head_bytes),
        format_signed_bytes(report.size.delta_bytes),
        report.size.delta_percent
    ));
    out.push_str(&format!(
        "Dependencies: {} -> {} (+{}, -{}, ~{})\n",
        report.dependencies.base_count,
        report.dependencies.head_count,
        report.dependencies.added.len(),
        report.dependencies.removed.len(),
        report.dependencies.changed.len()
    ));
    out.push_str(&format!(
        "Permissions: {} -> {} (+{}, -{}, sensitive +{})\n",
        report.permissions.base_count,
        report.permissions.head_count,
        report.permissions.added.len(),
        report.permissions.removed.len(),
        report.permissions.added_sensitive.len()
    ));
    out.push_str(&format!(
        "Signing: {} -> {}{}\n",
        report.signing.base_state,
        report.signing.head_state,
        if report.signing.downgraded {
            " [DOWNGRADED]"
        } else {
            ""
        }
    ));

    let top_movers: Vec<&SizeDeltaItem> = report
        .size_breakdown
        .iter()
        .filter(|item| item.delta_bytes != 0)
        .take(5)
        .collect();
    if !top_movers.is_empty() {
        out.push_str("Top size breakdown changes:\n");
        for item in top_movers {
            out.push_str(&format!(
                "  - {}: {} -> {} ({})\n",
                item.name,
                format_bytes(item.base_bytes),
                format_bytes(item.head_bytes),
                format_signed_bytes(item.delta_bytes)
            ));
        }
    }

    if !report.gate.violations.is_empty() {
        out.push_str("Gate FAILED:\n");
        for v in &report.gate.violations {
            out.push_str(&format!("  - [{}] {}\n", v.rule, v.message));
        }
    } else {
        out.push_str("Gate: PASSED\n");
    }

    out
}

// ── Extraction helpers ────────────────────────────────────────────────────────

/// DMG payloads keep image facts at the top level and app details under `app`.
fn detail_of(payload: &Value) -> &Value {
    payload
        .get("app")
        .filter(|v| v.is_object())
        .unwrap_or(payload)
}

fn extract_summary(payload: &Value) -> ArtifactSummary {
    let text = |key: &str| payload.get(key).and_then(Value::as_str).map(str::to_string);
    ArtifactSummary {
        platform: text("platform"),
        format: text("format"),
        identifier: text("identifier"),
        name: text("name"),
        version: text("version"),
        build_number: payload.get("buildNumber").cloned(),
        file_name: text("fileName"),
        sha256: text("sha256"),
        size_bytes: payload
            .get("sizeBytes")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    }
}

fn extract_uncompressed_bytes(payload: &Value) -> Option<u64> {
    let detail = detail_of(payload);
    detail
        .get("contents")
        .and_then(|c| c.get("uncompressedSizeBytes"))
        .and_then(Value::as_u64)
        .or_else(|| {
            payload
                .get("contents")
                .and_then(|c| c.get("uncompressedSizeBytes"))
                .and_then(Value::as_u64)
        })
}

fn extract_size_breakdown(payload: &Value) -> BTreeMap<String, u64> {
    let detail = detail_of(payload);
    let obj = detail
        .get("sizeBreakdown")
        .and_then(Value::as_object)
        .or_else(|| {
            detail
                .get("contents")
                .and_then(|c| c.get("sizeBreakdown"))
                .and_then(Value::as_object)
        })
        .or_else(|| {
            payload
                .get("contents")
                .and_then(|c| c.get("sizeBreakdown"))
                .and_then(Value::as_object)
        });

    let Some(obj) = obj else {
        return BTreeMap::new();
    };
    obj.iter()
        .filter_map(|(k, v)| Some((k.clone(), v.as_u64()?)))
        .collect()
}

fn extract_largest_entries(payload: &Value) -> BTreeMap<String, u64> {
    let detail = detail_of(payload);
    let arr = detail
        .get("largestFiles")
        .and_then(Value::as_array)
        .or_else(|| {
            detail
                .get("contents")
                .and_then(|c| c.get("largestEntries"))
                .and_then(Value::as_array)
        })
        .or_else(|| {
            payload
                .get("contents")
                .and_then(|c| c.get("largestEntries"))
                .and_then(Value::as_array)
        });

    let Some(arr) = arr else {
        return BTreeMap::new();
    };
    let mut map = BTreeMap::new();
    for item in arr {
        if let Some(path) = item.get("path").and_then(Value::as_str)
            && let Some(size) = item.get("sizeBytes").and_then(Value::as_u64)
        {
            map.insert(path.to_string(), size);
        }
    }
    map
}

fn extract_dependencies(payload: &Value) -> BTreeMap<String, Option<String>> {
    let detail = detail_of(payload);
    let mut deps = BTreeMap::new();

    // 1. Android / cross-platform `techStack.dependencies` or `techStack.libraries`
    if let Some(stack) = detail.get("techStack") {
        for key in ["dependencies", "libraries"] {
            if let Some(arr) = stack.get(key).and_then(Value::as_array) {
                for item in arr {
                    if let Some(obj) = item.as_object() {
                        if let Some(name) = obj.get("name").and_then(Value::as_str) {
                            let version = obj
                                .get("version")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            deps.entry(name.to_string()).or_insert(version);
                        }
                    } else if let Some(raw) = item.as_str() {
                        let (name, ver) = split_package_spec(raw);
                        deps.entry(name).or_insert(ver);
                    }
                }
            }
        }
    }

    // 2. Linux DEB `debian.depends`
    if let Some(arr) = payload
        .get("debian")
        .and_then(|d| d.get("depends"))
        .and_then(Value::as_array)
    {
        for item in arr.iter().filter_map(Value::as_str) {
            let (name, ver) = split_package_spec(item);
            deps.entry(name).or_insert(ver);
        }
    }

    // 3. Linux RPM `rpm.requires`
    if let Some(arr) = payload
        .get("rpm")
        .and_then(|r| r.get("requires"))
        .and_then(Value::as_array)
    {
        for item in arr.iter().filter_map(Value::as_str) {
            let (name, ver) = split_package_spec(item);
            deps.entry(name).or_insert(ver);
        }
    }

    deps
}

/// Splits strings like `"libgtk-3-0 (>= 3.20)"` into `("libgtk-3-0", Some(">= 3.20"))`.
fn split_package_spec(spec: &str) -> (String, Option<String>) {
    let trimmed = spec.trim();
    if let Some((head, rest)) = trimmed.split_once('(')
        && let Some(ver) = rest.strip_suffix(')')
    {
        let name = head.trim();
        let ver = ver.trim();
        if !name.is_empty() {
            return (name.to_string(), (!ver.is_empty()).then(|| ver.to_string()));
        }
    }
    (trimmed.to_string(), None)
}

fn extract_permissions(payload: &Value) -> BTreeSet<String> {
    let detail = detail_of(payload);
    let mut perms = BTreeSet::new();

    // Android & OpenHarmony `manifest.permissions`
    if let Some(arr) = detail
        .get("manifest")
        .and_then(|m| m.get("permissions"))
        .and_then(Value::as_array)
    {
        for item in arr.iter().filter_map(Value::as_str) {
            perms.insert(item.to_string());
        }
    }

    // Windows MSIX `manifest.capabilities` & `manifest.deviceCapabilities`
    if let Some(manifest) = detail.get("manifest") {
        for key in ["capabilities", "deviceCapabilities"] {
            if let Some(arr) = manifest.get(key).and_then(Value::as_array) {
                for item in arr.iter().filter_map(Value::as_str) {
                    perms.insert(item.to_string());
                }
            }
        }
    }

    // iOS `capabilities.privacyUsageDescriptions` + `capabilities.backgroundModes`
    if let Some(caps) = detail.get("capabilities") {
        if let Some(privacy) = caps
            .get("privacyUsageDescriptions")
            .and_then(Value::as_object)
        {
            for key in privacy.keys() {
                perms.insert(key.clone());
            }
        }
        if let Some(bg) = caps.get("backgroundModes").and_then(Value::as_array) {
            for mode in bg.iter().filter_map(Value::as_str) {
                perms.insert(format!("background:{}", mode));
            }
        }
    }

    // macOS `privacyUsageDescriptions`
    if let Some(privacy) = detail
        .get("privacyUsageDescriptions")
        .and_then(Value::as_object)
    {
        for key in privacy.keys() {
            perms.insert(key.clone());
        }
    }

    perms
}

fn extract_architectures(payload: &Value) -> BTreeSet<String> {
    let detail = detail_of(payload);
    let mut out = BTreeSet::new();
    for source in [detail, payload] {
        for key in ["architectures", "abis"] {
            if let Some(arr) = source.get(key).and_then(Value::as_array) {
                for item in arr.iter().filter_map(Value::as_str) {
                    out.insert(item.to_string());
                }
            }
        }
    }
    out
}

fn extract_third_party_sdks(payload: &Value) -> BTreeSet<String> {
    let detail = detail_of(payload);
    let Some(arr) = detail
        .get("techStack")
        .and_then(|s| s.get("thirdPartySdks"))
        .and_then(Value::as_array)
    else {
        return BTreeSet::new();
    };
    arr.iter()
        .filter_map(|item| item.get("name").and_then(Value::as_str).map(str::to_string))
        .collect()
}

fn extract_string_array_at(payload: &Value, path: &[&str]) -> BTreeSet<String> {
    let mut current = detail_of(payload);
    for segment in path {
        let Some(next) = current.get(*segment) else {
            return BTreeSet::new();
        };
        current = next;
    }
    current
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn signing_state_and_rank(payload: &Value) -> (String, u8) {
    let detail = detail_of(payload);
    let sig = detail
        .get("codeSignature")
        .or_else(|| payload.get("codeSignature"));
    if let Some(sig) = sig.and_then(Value::as_object) {
        return classify_code_signature(sig);
    }
    if let Some(android) = payload.get("signature").and_then(Value::as_object) {
        if let Some(verified) = android.get("verified").and_then(Value::as_bool) {
            return if verified {
                ("verified".to_string(), 3)
            } else {
                ("not verified".to_string(), 1)
            };
        }
        if let Some(jar_signed) = android.get("jarSigned").and_then(Value::as_bool) {
            return if jar_signed {
                ("JAR-signed".to_string(), 2)
            } else {
                ("unsigned".to_string(), 0)
            };
        }
    }
    ("unknown".to_string(), 0)
}

fn classify_code_signature(sig: &Map<String, Value>) -> (String, u8) {
    let notarized = sig
        .get("notarization")
        .and_then(|n| n.get("stapled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(signing_type) = sig.get("signingType").and_then(Value::as_str) {
        let label = if notarized {
            format!("{}, notarized", signing_type)
        } else {
            signing_type.to_string()
        };
        let rank = if signing_type == "adhoc" {
            1
        } else if notarized {
            4
        } else {
            3
        };
        return (label, rank);
    }
    if let Some(signed) = sig.get("signed").and_then(Value::as_bool) {
        return if signed {
            ("signed".to_string(), if notarized { 4 } else { 2 })
        } else {
            ("unsigned".to_string(), 0)
        };
    }
    ("unknown".to_string(), 0)
}

// ── Diff computation ──────────────────────────────────────────────────────────

fn diff_size_map(base: &BTreeMap<String, u64>, head: &BTreeMap<String, u64>) -> Vec<SizeDeltaItem> {
    let mut keys = BTreeSet::new();
    keys.extend(base.keys().cloned());
    keys.extend(head.keys().cloned());

    let mut items: Vec<SizeDeltaItem> = keys
        .into_iter()
        .map(|name| {
            let b = base.get(&name).copied().unwrap_or(0);
            let h = head.get(&name).copied().unwrap_or(0);
            let delta = signed_delta(b, h);
            SizeDeltaItem {
                name,
                base_bytes: b,
                head_bytes: h,
                delta_bytes: delta,
                delta_percent: percent_delta(b, delta),
            }
        })
        .collect();

    items.sort_by(|a, b| {
        b.delta_bytes
            .unsigned_abs()
            .cmp(&a.delta_bytes.unsigned_abs())
            .then_with(|| a.name.cmp(&b.name))
    });
    items
}

fn diff_dependencies(
    base: &BTreeMap<String, Option<String>>,
    head: &BTreeMap<String, Option<String>>,
) -> DependenciesDiff {
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();

    for (name, head_ver) in head {
        match base.get(name) {
            None => added.push(DependencyEntry {
                name: name.clone(),
                version: head_ver.clone(),
            }),
            Some(base_ver) if base_ver != head_ver => changed.push(DependencyVersionChange {
                name: name.clone(),
                from_version: base_ver.clone(),
                to_version: head_ver.clone(),
            }),
            Some(_) => {}
        }
    }
    for (name, base_ver) in base {
        if !head.contains_key(name) {
            removed.push(DependencyEntry {
                name: name.clone(),
                version: base_ver.clone(),
            });
        }
    }

    DependenciesDiff {
        base_count: base.len(),
        head_count: head.len(),
        added,
        removed,
        changed,
    }
}

fn diff_string_sets(base: &BTreeSet<String>, head: &BTreeSet<String>) -> StringSetDiff {
    StringSetDiff {
        added: head.difference(base).cloned().collect(),
        removed: base.difference(head).cloned().collect(),
    }
}

fn diff_permissions(base: &BTreeSet<String>, head: &BTreeSet<String>) -> PermissionsDiff {
    let added: Vec<String> = head.difference(base).cloned().collect();
    let removed: Vec<String> = base.difference(head).cloned().collect();
    let added_sensitive: Vec<String> = added
        .iter()
        .filter(|perm| is_sensitive_permission(perm))
        .cloned()
        .collect();
    PermissionsDiff {
        base_count: base.len(),
        head_count: head.len(),
        added,
        removed,
        added_sensitive,
    }
}

fn diff_signing(base: &Value, head: &Value) -> SigningDiff {
    let (base_state, base_rank) = signing_state_and_rank(base);
    let (head_state, head_rank) = signing_state_and_rank(head);
    SigningDiff {
        changed: base_state != head_state,
        downgraded: head_rank < base_rank,
        base_state,
        head_state,
    }
}

fn evaluate_gate(
    size: &SizeDiff,
    dependencies: &DependenciesDiff,
    permissions: &PermissionsDiff,
    signing: &SigningDiff,
    thresholds: &DiffThresholds,
) -> GateResult {
    let mut violations = Vec::new();

    if let Some(max_bytes) = thresholds.max_size_increase_bytes
        && size.delta_bytes > 0
        && size.delta_bytes as u64 > max_bytes
    {
        violations.push(GateViolation {
            rule: "max-size-increase".to_string(),
            message: format!(
                "Package size increased by {}, exceeding limit {}",
                format_bytes(size.delta_bytes as u64),
                format_bytes(max_bytes)
            ),
            actual: format!("{} bytes", size.delta_bytes),
            limit: format!("{} bytes", max_bytes),
        });
    }

    if let Some(max_pct) = thresholds.max_size_increase_percent
        && size.delta_percent > max_pct
    {
        violations.push(GateViolation {
            rule: "max-size-increase-percent".to_string(),
            message: format!(
                "Package size increased by {:.2}%, exceeding limit {:.2}%",
                size.delta_percent, max_pct
            ),
            actual: format!("{:.2}%", size.delta_percent),
            limit: format!("{:.2}%", max_pct),
        });
    }

    if thresholds.fail_on_new_permissions && !permissions.added.is_empty() {
        violations.push(GateViolation {
            rule: "fail-on-new-permissions".to_string(),
            message: format!(
                "{} new permission(s) added: {}",
                permissions.added.len(),
                permissions.added.join(", ")
            ),
            actual: permissions.added.join(", "),
            limit: "0 new permissions".to_string(),
        });
    }

    if thresholds.fail_on_sensitive_permissions && !permissions.added_sensitive.is_empty() {
        violations.push(GateViolation {
            rule: "fail-on-sensitive-permissions".to_string(),
            message: format!(
                "{} new sensitive permission(s) added: {}",
                permissions.added_sensitive.len(),
                permissions.added_sensitive.join(", ")
            ),
            actual: permissions.added_sensitive.join(", "),
            limit: "0 new sensitive permissions".to_string(),
        });
    }

    if !thresholds.forbidden_permissions.is_empty() {
        let matched: Vec<String> = permissions
            .added
            .iter()
            .filter(|perm| {
                thresholds
                    .forbidden_permissions
                    .iter()
                    .any(|f| f.eq_ignore_ascii_case(perm))
            })
            .cloned()
            .collect();
        if !matched.is_empty() {
            violations.push(GateViolation {
                rule: "forbid-permission".to_string(),
                message: format!("Forbidden permission(s) added: {}", matched.join(", ")),
                actual: matched.join(", "),
                limit: format!("forbidden: {}", thresholds.forbidden_permissions.join(", ")),
            });
        }
    }

    if let Some(max_deps) = thresholds.max_new_dependencies
        && dependencies.added.len() > max_deps
    {
        let names: Vec<&str> = dependencies.added.iter().map(|d| d.name.as_str()).collect();
        violations.push(GateViolation {
            rule: "max-new-dependencies".to_string(),
            message: format!(
                "{} new dependenc(ies) added ({}), exceeding limit {}",
                dependencies.added.len(),
                names.join(", "),
                max_deps
            ),
            actual: dependencies.added.len().to_string(),
            limit: max_deps.to_string(),
        });
    }

    if thresholds.fail_on_signing_downgrade && signing.downgraded {
        violations.push(GateViolation {
            rule: "fail-on-signing-downgrade".to_string(),
            message: format!(
                "Code signing regressed from '{}' to '{}'",
                signing.base_state, signing.head_state
            ),
            actual: signing.head_state.clone(),
            limit: signing.base_state.clone(),
        });
    }

    GateResult {
        passed: violations.is_empty(),
        violations,
    }
}

fn signed_delta(base: u64, head: u64) -> i64 {
    if head >= base {
        (head - base).min(i64::MAX as u64) as i64
    } else {
        -((base - head).min(i64::MAX as u64) as i64)
    }
}

fn percent_delta(base: u64, delta: i64) -> f64 {
    if base == 0 {
        return 0.0;
    }
    ((delta as f64 / base as f64) * 10000.0).round() / 100.0
}

fn version_label(summary: &ArtifactSummary) -> String {
    match (&summary.version, &summary.build_number) {
        (Some(v), Some(Value::String(b))) if !b.is_empty() => format!("{} ({})", v, b),
        (Some(v), Some(Value::Number(b))) => format!("{} ({})", v, b),
        (Some(v), _) => v.clone(),
        _ => "—".to_string(),
    }
}

fn format_dep(dep: &DependencyEntry) -> String {
    match &dep.version {
        Some(v) => format!("{} ({})", dep.name, v),
        None => dep.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_android_base() -> Value {
        json!({
            "platform": "android",
            "format": "apk",
            "identifier": "com.example.app",
            "name": "Example",
            "version": "1.0.0",
            "buildNumber": 10,
            "fileName": "app-1.0.0.apk",
            "sizeBytes": 10_000_000u64,
            "abis": ["arm64-v8a"],
            "manifest": {
                "permissions": ["android.permission.INTERNET"]
            },
            "techStack": {
                "runtime": "flutter",
                "dependencies": [
                    { "name": "androidx.core:core", "version": "1.12.0" },
                    { "name": "com.squareup.okhttp3:okhttp", "version": "4.11.0" }
                ],
                "nativeLibraries": ["libflutter.so"]
            },
            "contents": {
                "uncompressedSizeBytes": 20_000_000u64,
                "sizeBreakdown": {
                    "lib": 6_000_000u64,
                    "assets": 3_000_000u64,
                    "classes.dex": 1_000_000u64
                }
            },
            "signature": { "verified": true }
        })
    }

    fn sample_android_head() -> Value {
        json!({
            "platform": "android",
            "format": "apk",
            "identifier": "com.example.app",
            "name": "Example",
            "version": "1.1.0",
            "buildNumber": 11,
            "fileName": "app-1.1.0.apk",
            "sizeBytes": 12_500_000u64,
            "abis": ["arm64-v8a", "x86_64"],
            "manifest": {
                "permissions": [
                    "android.permission.INTERNET",
                    "android.permission.CAMERA",
                    "android.permission.VIBRATE"
                ]
            },
            "techStack": {
                "runtime": "flutter",
                "dependencies": [
                    { "name": "androidx.core:core", "version": "1.13.1" },
                    { "name": "io.sentry:sentry-android", "version": "7.14.0" }
                ],
                "nativeLibraries": ["libflutter.so", "libsentry.so"]
            },
            "contents": {
                "uncompressedSizeBytes": 24_000_000u64,
                "sizeBreakdown": {
                    "lib": 7_500_000u64,
                    "assets": 3_800_000u64,
                    "classes.dex": 1_200_000u64
                }
            },
            "signature": { "verified": false }
        })
    }

    #[test]
    fn parses_byte_sizes() {
        assert_eq!(parse_byte_size("512").unwrap(), 512);
        assert_eq!(parse_byte_size("512B").unwrap(), 512);
        assert_eq!(parse_byte_size("500KB").unwrap(), 500_000);
        assert_eq!(parse_byte_size("2MB").unwrap(), 2_000_000);
        assert_eq!(parse_byte_size("1.5MiB").unwrap(), 1_572_864);
        assert_eq!(parse_byte_size("1KiB").unwrap(), 1024);
        assert!(parse_byte_size("-5MB").is_err());
        assert!(parse_byte_size("10XB").is_err());
        assert!(parse_byte_size("").is_err());
    }

    #[test]
    fn computes_size_dependencies_permissions_and_gate_violations() {
        let thresholds = DiffThresholds {
            max_size_increase_bytes: Some(2_000_000),
            max_size_increase_percent: Some(10.0),
            fail_on_new_permissions: true,
            fail_on_sensitive_permissions: true,
            forbidden_permissions: vec!["android.permission.CAMERA".to_string()],
            max_new_dependencies: Some(0),
            fail_on_signing_downgrade: true,
        };

        let report = diff_analyses(&sample_android_base(), &sample_android_head(), &thresholds);
        assert_eq!(report.size.delta_bytes, 2_500_000);
        assert_eq!(report.size.delta_percent, 25.0);
        assert_eq!(report.size.uncompressed_delta_bytes, Some(4_000_000));
        assert_eq!(report.size_breakdown[0].name, "lib");
        assert_eq!(report.size_breakdown[0].delta_bytes, 1_500_000);

        assert_eq!(report.dependencies.added.len(), 1);
        assert_eq!(
            report.dependencies.added[0].name,
            "io.sentry:sentry-android"
        );
        assert_eq!(report.dependencies.removed.len(), 1);
        assert_eq!(
            report.dependencies.removed[0].name,
            "com.squareup.okhttp3:okhttp"
        );
        assert_eq!(report.dependencies.changed.len(), 1);
        assert_eq!(
            report.dependencies.changed[0].to_version.as_deref(),
            Some("1.13.1")
        );

        assert_eq!(
            report.permissions.added,
            vec!["android.permission.CAMERA", "android.permission.VIBRATE"]
        );
        assert_eq!(
            report.permissions.added_sensitive,
            vec!["android.permission.CAMERA"]
        );
        assert_eq!(report.architectures.added, vec!["x86_64"]);
        assert!(report.signing.downgraded);

        assert!(!report.gate.passed);
        assert_eq!(report.gate.violations.len(), 7);

        let md = render_markdown(&report);
        assert!(md.contains("## Package Diff: Example"));
        assert!(md.contains("CI Gate**: FAILED"));
        assert!(md.contains("*(sensitive)*"));
        assert!(md.contains("Threshold Violations"));

        let text = render_text(&report);
        assert!(text.contains("Gate FAILED:"));
    }

    #[test]
    fn handles_dmg_nested_app_and_linux_desktop_payloads() {
        let base_dmg = json!({
            "platform": "macos",
            "format": "dmg",
            "name": "MacDemo",
            "version": "1.0.0",
            "sizeBytes": 50_000_000u64,
            "app": {
                "architectures": ["arm64"],
                "sizeBreakdown": { "Frameworks": 30_000_000u64, "MacOS": 10_000_000u64 },
                "privacyUsageDescriptions": { "NSCameraUsageDescription": "Camera" },
                "codeSignature": { "signingType": "developer-id", "notarization": { "stapled": true } }
            }
        });
        let head_dmg = json!({
            "platform": "macos",
            "format": "dmg",
            "name": "MacDemo",
            "version": "1.0.1",
            "sizeBytes": 49_000_000u64,
            "app": {
                "architectures": ["arm64", "x86_64"],
                "sizeBreakdown": { "Frameworks": 29_000_000u64, "MacOS": 10_000_000u64 },
                "privacyUsageDescriptions": {
                    "NSCameraUsageDescription": "Camera",
                    "NSMicrophoneUsageDescription": "Mic"
                },
                "codeSignature": { "signingType": "developer-id", "notarization": { "stapled": true } }
            }
        });

        let report = diff_analyses(&base_dmg, &head_dmg, &DiffThresholds::default());
        assert_eq!(report.size.delta_bytes, -1_000_000);
        assert_eq!(
            report.permissions.added_sensitive,
            vec!["NSMicrophoneUsageDescription"]
        );
        assert!(!report.signing.downgraded);
        assert!(report.gate.passed);

        // Linux DEB style payload (compatible with #416 schema)
        let base_deb = json!({
            "platform": "linux",
            "format": "deb",
            "identifier": "demo",
            "sizeBytes": 5_000_000u64,
            "debian": { "depends": ["libgtk-3-0 (>= 3.20)"] }
        });
        let head_deb = json!({
            "platform": "linux",
            "format": "deb",
            "identifier": "demo",
            "sizeBytes": 5_100_000u64,
            "debian": { "depends": ["libgtk-3-0 (>= 3.24)", "libsecret-1-0"] }
        });
        let deb_report = diff_analyses(&base_deb, &head_deb, &DiffThresholds::default());
        assert_eq!(deb_report.dependencies.added.len(), 1);
        assert_eq!(deb_report.dependencies.added[0].name, "libsecret-1-0");
        assert_eq!(deb_report.dependencies.changed.len(), 1);
        assert_eq!(deb_report.dependencies.changed[0].name, "libgtk-3-0");
    }
}
