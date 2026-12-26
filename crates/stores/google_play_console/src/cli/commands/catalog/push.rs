use crate::GooglePlayContext;
use crate::cli::GlobalArgs;
use crate::cli::commands::edit::{commit_edit, create_edit, delete_edit};
use crate::client::types::{Image, Listing, Track};
use anyhow::{Context, Result, anyhow};
use clap::Args;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Google Play API 图片类型枚举（本地目录名 → API 参数值）
const IMAGE_TYPES: &[(&str, &str)] = &[
    ("phone_screenshots", "phoneScreenshots"),
    ("seven_inch_screenshots", "sevenInchScreenshots"),
    ("ten_inch_screenshots", "tenInchScreenshots"),
    ("tv_screenshots", "tvScreenshots"),
    ("wear_screenshots", "wearScreenshots"),
    ("feature_graphic", "featureGraphic"),
    ("tv_banner", "tvBanner"),
    ("icon", "icon"),
];

#[derive(Args, Debug)]
pub struct PushArgs {
    /// Package name of the app (e.g. "com.example.app")
    #[arg(long = "package-name")]
    pub package_name: String,

    /// Input directory root. Defaults to `.fastforge/stores/googleplay/{package_name}/`
    #[arg(long = "input")]
    pub input: Option<String>,

    /// Dry-run mode: compare local catalog with remote Google Play state without committing
    #[arg(long = "dry-run", default_value_t = false)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct PushAction {
    resource_type: String,
    language: Option<String>,
    action: &'static str,
    details: String,
    fields: Vec<&'static str>,
}

impl PushAction {
    fn is_mutation(&self) -> bool {
        self.action != "unchanged"
    }
}

/// Read a YAML file and deserialize it.
fn read_yaml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    serde_yaml::from_str(&content).with_context(|| format!("failed to parse {}", path.display()))
}

/// Collect listing YAML files from a directory.
fn listing_files(listings_dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    if !listings_dir.exists() {
        return Ok(files);
    }
    for entry in std::fs::read_dir(listings_dir).context("reading listings")? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("yaml") {
            let language = path
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if !language.is_empty() {
                files.push((language, path));
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

/// Collect track YAML files from a directory.
fn track_files(tracks_dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    if !tracks_dir.exists() {
        return Ok(files);
    }
    for entry in std::fs::read_dir(tracks_dir).context("reading tracks")? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("yaml") {
            let track_name = path
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if !track_name.is_empty() {
                files.push((track_name, path));
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

/// Collect screenshot/image files for a given type directory.
fn screenshot_files(screenshots_type_dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    if !screenshots_type_dir.exists() {
        return Ok(files);
    }
    for entry in std::fs::read_dir(screenshots_type_dir).context("reading screenshots")? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file()
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
            && !name.starts_with('.')
        {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

struct LocalImageSet {
    language: String,
    dir_name: &'static str,
    api_type: &'static str,
    files: Vec<PathBuf>,
}

/// Collect sorted local image sets present in the catalog directory.
fn discover_local_image_sets(base_dir: &Path) -> Result<Vec<LocalImageSet>> {
    let screenshots_dir = base_dir.join("screenshots");
    if !screenshots_dir.exists() {
        return Ok(Vec::new());
    }

    let mut lang_entries = std::fs::read_dir(&screenshots_dir)
        .context("reading screenshots")?
        .collect::<std::io::Result<Vec<_>>>()?;
    lang_entries.sort_by_key(|entry| entry.file_name());

    let mut sets = Vec::new();
    for lang_entry in lang_entries {
        let lang_path = lang_entry.path();
        if !lang_path.is_dir() {
            continue;
        }
        let language = lang_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        if language.is_empty() {
            continue;
        }
        for (dir_name, api_type) in IMAGE_TYPES {
            let type_dir = lang_path.join(dir_name);
            let files = screenshot_files(&type_dir)?;
            if !files.is_empty() {
                sets.push(LocalImageSet {
                    language: language.clone(),
                    dir_name,
                    api_type,
                    files,
                });
            }
        }
    }
    Ok(sets)
}

/// Infer MIME type from file extension.
fn infer_mime_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => "image/png",
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn changed_listing_fields(local: &Listing, remote: &Listing) -> Vec<&'static str> {
    let mut fields = Vec::new();
    if local.title != remote.title {
        fields.push("title");
    }
    if local.short_description != remote.short_description {
        fields.push("shortDescription");
    }
    if local.full_description != remote.full_description {
        fields.push("fullDescription");
    }
    if local.video != remote.video {
        fields.push("video");
    }
    fields
}

fn present_listing_fields(local: &Listing) -> Vec<&'static str> {
    [
        ("title", local.title.is_some()),
        ("shortDescription", local.short_description.is_some()),
        ("fullDescription", local.full_description.is_some()),
        ("video", local.video.is_some()),
    ]
    .into_iter()
    .filter_map(|(name, present)| present.then_some(name))
    .collect()
}

fn track_changed(local: &Track, remote: &Track) -> Result<bool> {
    let local_val = serde_json::to_value(local)?;
    let remote_val = serde_json::to_value(remote)?;
    Ok(local_val.get("releases") != remote_val.get("releases"))
}

fn diff_image_set(
    language: &str,
    dir_name: &str,
    local_hashes: &[String],
    remote_images: &[Image],
) -> PushAction {
    let remote_hashes: Vec<Option<String>> = remote_images
        .iter()
        .map(|img| img.sha256.as_deref().map(str::to_ascii_lowercase))
        .collect();

    let exact_match = local_hashes.len() == remote_hashes.len()
        && local_hashes
            .iter()
            .zip(remote_hashes.iter())
            .all(|(local, remote)| remote.as_deref() == Some(local.as_str()));

    if exact_match {
        return PushAction {
            resource_type: "images".into(),
            language: Some(language.to_string()),
            action: "unchanged",
            details: format!(
                "screenshots/{language}/{dir_name}/ ({} files)",
                local_hashes.len()
            ),
            fields: Vec::new(),
        };
    }

    let remote_set: HashSet<&str> = remote_hashes.iter().filter_map(|h| h.as_deref()).collect();
    let local_set: HashSet<&str> = local_hashes.iter().map(String::as_str).collect();
    let added = local_hashes
        .iter()
        .filter(|h| !remote_set.contains(h.as_str()))
        .count();
    let removed = remote_hashes
        .iter()
        .filter(|h| h.as_deref().is_none_or(|hash| !local_set.contains(hash)))
        .count();

    PushAction {
        resource_type: "images".into(),
        language: Some(language.to_string()),
        action: "replace",
        details: format!(
            "screenshots/{language}/{dir_name}/ (local: {}, remote: {}; +{added} new, -{removed} removed)",
            local_hashes.len(),
            remote_images.len()
        ),
        fields: Vec::new(),
    }
}

/// Build a remote-compared dry-run plan inside a temporary edit (always deleted, never committed).
async fn build_dry_run_plan(
    ctx: &GooglePlayContext,
    package_name: &str,
    base_dir: &Path,
) -> Result<Vec<PushAction>> {
    let listings_dir = base_dir.join("listings");
    let local_listings = listing_files(&listings_dir)?;
    let local_image_sets = discover_local_image_sets(base_dir)?;
    let tracks_dir = base_dir.join("tracks");
    let local_tracks = track_files(&tracks_dir)?;

    if local_listings.is_empty() && local_image_sets.is_empty() && local_tracks.is_empty() {
        return Ok(Vec::new());
    }

    let edit_id = create_edit(ctx, package_name)
        .await
        .context("failed to create temporary edit for dry-run")?;

    let plan_result = async {
        let mut actions = Vec::new();

        // Compare listings
        if !local_listings.is_empty() {
            let remote_listings = ctx
                .client
                .androidpublisher_edits_listings_list(
                    package_name,
                    &edit_id,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
                .await
                .map_err(|e| anyhow!("failed to fetch remote listings: {e}"))?
                .into_inner()
                .listings;
            let remote_by_lang: HashMap<String, Listing> = remote_listings
                .into_iter()
                .filter_map(|listing| listing.language.clone().map(|lang| (lang, listing)))
                .collect();

            for (language, path) in &local_listings {
                let mut local: Listing = read_yaml(path)?;
                local.language = Some(language.clone());
                if let Some(remote) = remote_by_lang.get(language) {
                    let changed = changed_listing_fields(&local, remote);
                    actions.push(PushAction {
                        resource_type: "listings".into(),
                        language: Some(language.clone()),
                        action: if changed.is_empty() {
                            "unchanged"
                        } else {
                            "update"
                        },
                        details: format!("listings/{language}.yaml"),
                        fields: changed,
                    });
                } else {
                    actions.push(PushAction {
                        resource_type: "listings".into(),
                        language: Some(language.clone()),
                        action: "create",
                        details: format!("listings/{language}.yaml"),
                        fields: present_listing_fields(&local),
                    });
                }
            }
        }

        // Compare images
        for set in &local_image_sets {
            let mut local_hashes = Vec::with_capacity(set.files.len());
            for file in &set.files {
                let bytes = tokio::fs::read(file)
                    .await
                    .with_context(|| format!("failed to read {}", file.display()))?;
                local_hashes.push(sha256_hex(&bytes));
            }
            let remote_images = match ctx
                .client
                .androidpublisher_edits_images_list(
                    package_name,
                    &edit_id,
                    &set.language,
                    set.api_type,
                )
                .await
            {
                Ok(resp) => resp.into_inner().images,
                Err(ref e) if format!("{e}").contains("404") => Vec::new(),
                Err(e) => {
                    return Err(anyhow!(
                        "failed to fetch remote images for {}/{}: {e}",
                        set.language,
                        set.api_type
                    ));
                }
            };
            actions.push(diff_image_set(
                &set.language,
                set.dir_name,
                &local_hashes,
                &remote_images,
            ));
        }

        // Compare tracks
        if !local_tracks.is_empty() {
            let remote_tracks = ctx
                .client
                .androidpublisher_edits_tracks_list(
                    package_name,
                    &edit_id,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
                .await
                .map_err(|e| anyhow!("failed to fetch remote tracks: {e}"))?
                .into_inner()
                .tracks;
            let remote_by_track: HashMap<String, Track> = remote_tracks
                .into_iter()
                .filter_map(|track| track.track.clone().map(|name| (name, track)))
                .collect();

            for (track_name, path) in &local_tracks {
                let local: Track = read_yaml(path)?;
                let actual_track = local.track.as_deref().unwrap_or(track_name);
                if let Some(remote) = remote_by_track.get(actual_track) {
                    let changed = track_changed(&local, remote)?;
                    actions.push(PushAction {
                        resource_type: "tracks".into(),
                        language: None,
                        action: if changed { "update" } else { "unchanged" },
                        details: format!("tracks/{track_name}.yaml (track: {actual_track})"),
                        fields: if changed {
                            vec!["releases"]
                        } else {
                            Vec::new()
                        },
                    });
                } else {
                    actions.push(PushAction {
                        resource_type: "tracks".into(),
                        language: None,
                        action: "create",
                        details: format!("tracks/{track_name}.yaml (track: {actual_track})"),
                        fields: vec!["releases"],
                    });
                }
            }
        }

        Ok(actions)
    }
    .await;

    let cleanup_result = delete_edit(ctx, package_name, &edit_id)
        .await
        .context("failed to delete temporary dry-run edit");

    match (plan_result, cleanup_result) {
        (Ok(plan), Ok(())) => Ok(plan),
        (Err(err), _) => Err(err),
        (Ok(_), Err(cleanup_err)) => Err(cleanup_err),
    }
}

fn print_dry_run_plan(actions: &[PushAction]) {
    let changes = actions.iter().filter(|a| a.is_mutation()).count();
    let unchanged = actions.len() - changes;
    eprintln!("\n📋 Dry run — {changes} change(s), {unchanged} unchanged (remote diff):");
    for a in actions {
        let fields = if a.fields.is_empty() {
            String::new()
        } else {
            format!(" [fields: {}]", a.fields.join(", "))
        };
        eprintln!(
            "  [{:>9}] {} {} {}{}",
            a.action,
            a.resource_type,
            a.language.as_deref().unwrap_or(""),
            a.details,
            fields
        );
    }
}

/// Execute screenshot/images push using the generated client.
/// Returns an error if deleting existing images or uploading ANY single image fails.
async fn push_images(
    ctx: &GooglePlayContext,
    package_name: &str,
    edit_id: &str,
    language: &str,
    dir_name: &str,
    api_type: &str,
    files: &[PathBuf],
) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }

    // Delete existing images for this language/type via generated client
    eprintln!("    deleting existing {language}/{dir_name}...");
    match ctx
        .client
        .androidpublisher_edits_images_deleteall(package_name, edit_id, language, api_type)
        .await
    {
        Ok(_) => {}
        Err(ref e) if format!("{e}").contains("404") => {
            // 404 means no images to delete — fine
        }
        Err(e) => {
            return Err(anyhow!(
                "failed to delete images for {language}/{dir_name}: {e}"
            ));
        }
    }

    // Upload local images via generated client; fail immediately if any single upload fails.
    for file_path in files {
        let filename = file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("image");
        let image_bytes = tokio::fs::read(file_path)
            .await
            .with_context(|| format!("failed to read {}", file_path.display()))?;
        let mime_type = infer_mime_type(file_path);

        ctx.client
            .androidpublisher_edits_images_upload(
                package_name,
                edit_id,
                language,
                api_type,
                &image_bytes,
                mime_type,
            )
            .await
            .map_err(|e| anyhow!("failed to upload image {language}/{dir_name}/{filename}: {e}"))?;
        eprintln!("    ✓ {filename}");
    }
    Ok(())
}

pub async fn execute(args: &PushArgs, _global: &GlobalArgs) -> Result<()> {
    let ctx = GooglePlayContext::from_env().await?;
    execute_with_context(args, &ctx).await
}

/// Push catalog data using an existing Google Play context.
pub async fn execute_with_context(args: &PushArgs, ctx: &GooglePlayContext) -> Result<()> {
    let package_name = &args.package_name;

    let base_dir = args
        .input
        .as_deref()
        .map(Path::new)
        .unwrap_or_else(|| Path::new(".fastforge/stores/googleplay"))
        .join(package_name);
    eprintln!("📂 Reading sync directory: {}", base_dir.display());

    if args.dry_run {
        let actions = build_dry_run_plan(ctx, package_name, &base_dir).await?;
        if actions.is_empty() {
            eprintln!("⚠ No changes to push. Nothing to do.");
            return Ok(());
        }
        print_dry_run_plan(&actions);
        return Ok(());
    }

    let listings_dir = base_dir.join("listings");
    let local_listings = listing_files(&listings_dir)?;
    let local_image_sets = discover_local_image_sets(&base_dir)?;
    let tracks_dir = base_dir.join("tracks");
    let local_tracks = track_files(&tracks_dir)?;

    let total_resources = local_listings.len() + local_image_sets.len() + local_tracks.len();
    if total_resources == 0 {
        eprintln!("⚠ No changes to push. Nothing to do.");
        return Ok(());
    }

    // Execute phase
    eprintln!("\n🚀 Creating edit...");
    let edit_id = create_edit(ctx, package_name).await?;
    eprintln!("  ✓ Edit created: {edit_id}");

    let push_result: Result<()> = async {
        // Push listings (generated client)
        for (language, path) in &local_listings {
            let mut listing: Listing = read_yaml(path)?;
            listing.language = Some(language.clone());

            ctx.client
                .androidpublisher_edits_listings_update(
                    package_name,
                    &edit_id,
                    language,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    &listing,
                )
                .await
                .map_err(|e| anyhow!("failed to upsert listing '{language}': {e}"))?;
            eprintln!("  ✓ listings/{language}.yaml");
        }

        // Push screenshots & images (generated client)
        if !local_image_sets.is_empty() {
            eprintln!("🖼️  Pushing screenshots and images...");
            for set in &local_image_sets {
                eprintln!(
                    "  pushing {}/{} ({} files)...",
                    set.language,
                    set.dir_name,
                    set.files.len()
                );
                push_images(
                    ctx,
                    package_name,
                    &edit_id,
                    &set.language,
                    set.dir_name,
                    set.api_type,
                    &set.files,
                )
                .await?;
            }
        }

        // Push tracks (generated client)
        for (track_name, path) in &local_tracks {
            let track: Track = read_yaml(path)?;
            let actual_track = track.track.as_deref().unwrap_or(track_name).to_string();

            ctx.client
                .androidpublisher_edits_tracks_update(
                    package_name,
                    &edit_id,
                    &actual_track,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    &track,
                )
                .await
                .map_err(|e| anyhow!("failed to update track '{actual_track}': {e}"))?;
            eprintln!("  ✓ tracks/{track_name}.yaml (track: {actual_track})");
        }

        // Commit the edit
        eprintln!("  💾 Committing edit...");
        commit_edit(ctx, package_name, &edit_id).await?;
        eprintln!("  ✓ Edit committed: {edit_id}");
        Ok(())
    }
    .await;

    if let Err(err) = push_result {
        let _ = delete_edit(ctx, package_name, &edit_id).await;
        return Err(err);
    }

    eprintln!("\n✅ Push complete. {total_resources} resources pushed.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn temp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()))
    }

    async fn spawn_mock_gp(
        handler: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static,
    ) -> (String, Arc<Mutex<Vec<(String, String)>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let handler = Arc::new(handler);

        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let recorded = recorded.clone();
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16 * 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first = req.lines().next().unwrap_or_default();
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_string();
                    let target = parts.next().unwrap_or_default().to_string();
                    recorded
                        .lock()
                        .unwrap()
                        .push((method.clone(), target.clone()));
                    let (status, body) = handler(&method, &target);
                    let reason = match status {
                        200 => "OK",
                        204 => "No Content",
                        404 => "Not Found",
                        _ => "Internal Server Error",
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        (format!("http://{addr}"), calls)
    }

    #[tokio::test]
    async fn dry_run_diffs_remote_state_and_deletes_edit_without_committing() {
        let same_img = b"same-image-bytes";
        let same_hash = sha256_hex(same_img);
        let same_hash_clone = same_hash.clone();

        let (base_url, calls) = spawn_mock_gp(move |method, target| {
            if method == "POST" && target.ends_with("/edits") {
                (200, json!({"id": "dry-edit-1"}).to_string())
            } else if method == "DELETE" && target.ends_with("/edits/dry-edit-1") {
                (204, String::new())
            } else if method == "GET" && target.ends_with("/listings") {
                (
                    200,
                    json!({
                        "listings": [
                            {
                                "language": "en-US",
                                "title": "Old Title",
                                "shortDescription": "Same Short",
                                "fullDescription": "Same Full"
                            },
                            {
                                "language": "ja-JP",
                                "title": "Same JA"
                            }
                        ]
                    })
                    .to_string(),
                )
            } else if method == "GET" && target.ends_with("/listings/en-US/phoneScreenshots") {
                (
                    200,
                    json!({"images": [{"id": "img-1", "sha256": same_hash_clone}]}).to_string(),
                )
            } else if method == "GET" && target.ends_with("/listings/en-US/icon") {
                (
                    200,
                    json!({"images": [{"id": "icon-old", "sha256": "deadbeef"}]}).to_string(),
                )
            } else if method == "GET" && target.ends_with("/tracks") {
                (
                    200,
                    json!({
                        "tracks": [{
                            "track": "production",
                            "releases": [{"name": "1.0", "status": "completed"}]
                        }]
                    })
                    .to_string(),
                )
            } else {
                (404, "{}".to_string())
            }
        })
        .await;

        let root = temp_dir("fastforge-gp-dryrun");
        let app_dir = root.join("com.example.app");
        std::fs::create_dir_all(app_dir.join("listings")).unwrap();
        std::fs::create_dir_all(app_dir.join("screenshots/en-US/phone_screenshots")).unwrap();
        std::fs::create_dir_all(app_dir.join("screenshots/en-US/icon")).unwrap();
        std::fs::create_dir_all(app_dir.join("tracks")).unwrap();

        std::fs::write(
            app_dir.join("listings/en-US.yaml"),
            "title: New Title\nshortDescription: Same Short\nfullDescription: Same Full\n",
        )
        .unwrap();
        std::fs::write(app_dir.join("listings/ja-JP.yaml"), "title: Same JA\n").unwrap();
        std::fs::write(app_dir.join("listings/fr-FR.yaml"), "title: Nouveau\n").unwrap();
        std::fs::write(
            app_dir.join("screenshots/en-US/phone_screenshots/001.png"),
            same_img,
        )
        .unwrap();
        std::fs::write(app_dir.join("screenshots/en-US/icon/001.png"), b"new-icon").unwrap();
        std::fs::write(
            app_dir.join("tracks/production.yaml"),
            "track: production\nreleases:\n  - name: '1.0'\n    status: completed\n",
        )
        .unwrap();

        let ctx = GooglePlayContext::for_test(base_url);
        let plan = build_dry_run_plan(&ctx, "com.example.app", &app_dir)
            .await
            .unwrap();

        assert!(plan.iter().any(|a| a.resource_type == "listings"
            && a.language.as_deref() == Some("en-US")
            && a.action == "update"
            && a.fields == vec!["title"]));
        assert!(plan.iter().any(|a| a.resource_type == "listings"
            && a.language.as_deref() == Some("ja-JP")
            && a.action == "unchanged"));
        assert!(plan.iter().any(|a| a.resource_type == "listings"
            && a.language.as_deref() == Some("fr-FR")
            && a.action == "create"));
        assert!(plan.iter().any(|a| a.resource_type == "images"
            && a.details.contains("phone_screenshots")
            && a.action == "unchanged"));
        assert!(plan.iter().any(|a| a.resource_type == "images"
            && a.details.contains("icon")
            && a.action == "replace"
            && a.details.contains("+1 new")));
        assert!(
            plan.iter()
                .any(|a| a.resource_type == "tracks" && a.action == "unchanged")
        );

        let recorded = calls.lock().unwrap();
        assert!(
            recorded
                .iter()
                .any(|(m, t)| m == "DELETE" && t.ends_with("/edits/dry-edit-1"))
        );
        assert!(!recorded.iter().any(|(_, t)| t.contains(":commit")));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn push_returns_error_and_deletes_edit_when_any_image_upload_fails() {
        let upload_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let upload_counter = upload_count.clone();

        let (base_url, calls) = spawn_mock_gp(move |method, target| {
            if method == "POST" && target.ends_with("/edits") {
                (200, json!({"id": "push-edit-1"}).to_string())
            } else if method == "DELETE" && target.ends_with("/edits/push-edit-1") {
                (204, String::new())
            } else if method == "DELETE" && target.ends_with("/listings/en-US/phoneScreenshots") {
                (200, json!({"deleted": []}).to_string())
            } else if method == "POST" && target.ends_with("/listings/en-US/phoneScreenshots") {
                let idx = upload_counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if idx == 0 {
                    (200, json!({"image": {"id": "ok-1"}}).to_string())
                } else {
                    (500, json!({"error": "upload failed"}).to_string())
                }
            } else {
                (200, "{}".to_string())
            }
        })
        .await;

        let root = temp_dir("fastforge-gp-imgfail");
        let ss_dir = root.join("com.example.app/screenshots/en-US/phone_screenshots");
        std::fs::create_dir_all(&ss_dir).unwrap();
        std::fs::write(ss_dir.join("001.png"), b"first").unwrap();
        std::fs::write(ss_dir.join("002.png"), b"second").unwrap();

        let ctx = GooglePlayContext::for_test(base_url);
        let err = execute_with_context(
            &PushArgs {
                package_name: "com.example.app".into(),
                input: Some(root.to_string_lossy().into_owned()),
                dry_run: false,
            },
            &ctx,
        )
        .await
        .unwrap_err();

        assert!(err.to_string().contains("failed to upload image"));
        assert!(err.to_string().contains("002.png"));

        let recorded = calls.lock().unwrap();
        assert!(!recorded.iter().any(|(_, t)| t.contains(":commit")));
        assert!(
            recorded
                .iter()
                .any(|(m, t)| m == "DELETE" && t.ends_with("/edits/push-edit-1"))
        );

        std::fs::remove_dir_all(root).unwrap();
    }
}
