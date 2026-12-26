use crate::GooglePlayContext;
use crate::cli::GlobalArgs;
use crate::cli::commands::edit::{create_edit, delete_edit};
use anyhow::{Context, Result, anyhow};
use clap::Args;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);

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
pub struct PullArgs {
    /// Package name of the app (e.g. "com.example.app")
    #[arg(long = "package-name")]
    pub package_name: String,

    /// Output directory root. Defaults to `.fastforge/stores/googleplay/{package_name}/`
    #[arg(long = "output")]
    pub output: Option<String>,
}

/// Ensure a directory exists.
fn ensure_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)
        .with_context(|| format!("failed to create directory {}", path.display()))
}

/// Write a YAML value to a file.
fn write_yaml<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let content = serde_yaml::to_string(value).context("failed to serialize YAML")?;
    std::fs::write(path, &content).with_context(|| format!("failed to write {}", path.display()))
}

/// Download a file from a URL and save it to disk.
async fn download_file(http: &reqwest::Client, url: &str, dest: &Path) -> Result<()> {
    let response = http
        .get(url)
        .send()
        .await
        .context("failed to download image")?
        .error_for_status()
        .context("download returned error")?;
    let bytes = response
        .bytes()
        .await
        .context("failed to read response body")?;
    tokio::fs::write(dest, &bytes)
        .await
        .with_context(|| format!("failed to write {}", dest.display()))?;
    Ok(())
}

/// Infer a file extension from a download URL.
fn ext_from_url(url: &str) -> &str {
    if url.contains(".png") || url.ends_with(".png") {
        "png"
    } else if url.contains(".jpg") || url.contains(".jpeg") || url.ends_with("jpg") {
        "jpg"
    } else if url.contains(".webp") || url.ends_with("webp") {
        "webp"
    } else {
        "png"
    }
}

pub async fn execute(args: &PullArgs, _global: &GlobalArgs) -> Result<()> {
    let ctx = GooglePlayContext::from_env().await?;
    execute_with_context(args, &ctx).await
}

/// Pull catalog data using an existing Google Play context.
pub async fn execute_with_context(args: &PullArgs, ctx: &GooglePlayContext) -> Result<()> {
    let start = std::time::Instant::now();
    let package_name = &args.package_name;

    let output_root = args
        .output
        .as_deref()
        .map(Path::new)
        .unwrap_or_else(|| Path::new(".fastforge/stores/googleplay"))
        .join(package_name);

    let staged = StagedCatalog::new(&output_root)?;

    // Create a temporary edit for reading and always delete it before returning.
    eprintln!("📦 Creating temporary edit...");
    let edit_id = create_edit(ctx, package_name)
        .await
        .context("failed to create edit for reading")?;

    let pull_result = pull_into_directory(ctx, package_name, &edit_id, staged.path()).await;
    let cleanup_result = delete_edit(ctx, package_name, &edit_id)
        .await
        .context("failed to clean up temporary edit");

    let pulled_count = match (pull_result, cleanup_result) {
        (Ok(count), Ok(())) => count,
        (Err(err), _) => {
            return Err(err).with_context(|| {
                format!(
                    "catalog pull failed; discarded the incomplete snapshot and left {} unchanged",
                    output_root.display()
                )
            });
        }
        (Ok(_), Err(cleanup_err)) => return Err(cleanup_err),
    };

    staged.commit()?;

    let elapsed = start.elapsed();
    eprintln!(
        "\n✅ Pull complete: {pulled_count} resources synced to {} in {elapsed:?}",
        output_root.display()
    );
    Ok(())
}

async fn pull_into_directory(
    ctx: &GooglePlayContext,
    package_name: &str,
    edit_id: &str,
    output_root: &Path,
) -> Result<u64> {
    let mut pulled_count = 0u64;

    // 1. Write app.yaml
    let app_yaml = serde_json::json!({
        "packageName": package_name,
    });
    write_yaml(&output_root.join("app.yaml"), &app_yaml)?;
    eprintln!("  ✓ app.yaml");
    pulled_count += 1;

    // 2. Fetch listings
    eprintln!("📝 Fetching store listings...");
    let listings_resp = ctx
        .client
        .androidpublisher_edits_listings_list(
            package_name,
            edit_id,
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
        .map_err(|e| anyhow!("failed to fetch listings: {e}"))?;
    let listings = listings_resp.into_inner().listings;

    let listings_dir = output_root.join("listings");
    ensure_dir(&listings_dir)?;

    let mut listing_languages: Vec<String> = Vec::new();
    for listing in &listings {
        let language = listing
            .language
            .clone()
            .unwrap_or_else(|| "unknown".to_string());
        let listing_path = listings_dir.join(format!("{language}.yaml"));
        write_yaml(&listing_path, listing)?;
        eprintln!("  ✓ listings/{language}.yaml");
        listing_languages.push(language);
        pulled_count += 1;
    }

    eprintln!(
        "  Found {} languages: {:?}",
        listing_languages.len(),
        listing_languages
    );

    // 3. Fetch screenshots & images for each listing language
    eprintln!("🖼️  Fetching screenshots and images...");
    for language in &listing_languages {
        for (dir_name, api_type) in IMAGE_TYPES {
            let images_resp = ctx
                .client
                .androidpublisher_edits_images_list(package_name, edit_id, language, api_type)
                .await;

            let images = match images_resp {
                Ok(resp) => resp.into_inner().images,
                Err(ref e) if format!("{e}").contains("404") => continue,
                Err(e) => {
                    return Err(anyhow!(
                        "failed to list images for {language}/{api_type}: {e}"
                    ));
                }
            };

            if images.is_empty() {
                continue;
            }

            let image_dir = output_root
                .join("screenshots")
                .join(language)
                .join(dir_name);
            ensure_dir(&image_dir)?;

            for (idx, image) in images.iter().enumerate() {
                let image_id = image.id.as_deref().unwrap_or("unknown");
                let image_url = image.url.as_deref().unwrap_or("");
                if image_url.is_empty() {
                    continue;
                }

                let ext = ext_from_url(image_url);
                let filename = format!("{:03}_{}.{}", idx + 1, image_id, ext);
                let dest = image_dir.join(&filename);

                download_file(&ctx.http, image_url, &dest)
                    .await
                    .with_context(|| {
                        format!("failed to download image {language}/{dir_name}/{image_id}")
                    })?;
                eprintln!("  ✓ screenshots/{language}/{dir_name}/{filename}");
                pulled_count += 1;
            }
        }
    }

    // 4. Fetch tracks
    eprintln!("📦 Fetching tracks...");
    let tracks_resp = ctx
        .client
        .androidpublisher_edits_tracks_list(
            package_name,
            edit_id,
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
        .map_err(|e| anyhow!("failed to fetch tracks: {e}"))?;
    let tracks = tracks_resp.into_inner().tracks;

    let tracks_dir = output_root.join("tracks");
    ensure_dir(&tracks_dir)?;

    for track in &tracks {
        let track_name = track.track.clone().unwrap_or_else(|| "unknown".to_string());
        // Sanitize track name for filename (e.g. "wear:production" -> "wear_production")
        let filename = track_name.replace(':', "_");
        let track_path = tracks_dir.join(format!("{filename}.yaml"));
        write_yaml(&track_path, track)?;
        eprintln!("  ✓ tracks/{filename}.yaml");
        pulled_count += 1;
    }

    Ok(pulled_count)
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}-{nanos}-{seq}", std::process::id())
}

struct StagedCatalog {
    target: PathBuf,
    staging: PathBuf,
    active: bool,
}

impl StagedCatalog {
    fn new(target: &Path) -> Result<Self> {
        let parent = target.parent().unwrap_or_else(|| Path::new("."));
        ensure_dir(parent)?;
        let name = target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("catalog");
        let staging = parent.join(format!(".{name}.pull-{}.tmp", unique_suffix()));
        ensure_dir(&staging)?;
        Ok(Self {
            target: target.to_path_buf(),
            staging,
            active: true,
        })
    }

    fn path(&self) -> &Path {
        &self.staging
    }

    fn commit(mut self) -> Result<()> {
        if !self.target.exists() {
            std::fs::rename(&self.staging, &self.target).with_context(|| {
                format!(
                    "failed to move completed catalog into {}",
                    self.target.display()
                )
            })?;
            self.active = false;
            return Ok(());
        }

        let parent = self.target.parent().unwrap_or_else(|| Path::new("."));
        let name = self
            .target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("catalog");
        let backup = parent.join(format!(".{name}.pull-{}.backup", unique_suffix()));
        std::fs::rename(&self.target, &backup).with_context(|| {
            format!(
                "failed to preserve existing catalog {}",
                self.target.display()
            )
        })?;
        if let Err(error) = std::fs::rename(&self.staging, &self.target) {
            let restore = std::fs::rename(&backup, &self.target);
            return match restore {
                Ok(()) => Err(error).with_context(|| {
                    format!(
                        "failed to replace catalog {}; the previous snapshot was restored",
                        self.target.display()
                    )
                }),
                Err(restore_error) => Err(anyhow!(
                    "failed to replace catalog {} ({error}) and restore backup {} ({restore_error})",
                    self.target.display(),
                    backup.display()
                )),
            };
        }
        self.active = false;
        if let Err(error) = std::fs::remove_dir_all(&backup) {
            eprintln!(
                "  ⚠ completed catalog installed, but failed to remove backup {}: {error}",
                backup.display()
            );
        }
        Ok(())
    }
}

impl Drop for StagedCatalog {
    fn drop(&mut self) {
        if self.active && self.staging.exists() {
            let _ = std::fs::remove_dir_all(&self.staging);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_gp(
        handler: impl Fn(&str, &str) -> (u16, &'static str, Vec<u8>) + Send + Sync + 'static,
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
                    let mut buf = vec![0u8; 8192];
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
                    let (status, content_type, body) = handler(&method, &target);
                    let reason = match status {
                        200 => "OK",
                        204 => "No Content",
                        404 => "Not Found",
                        _ => "Internal Server Error",
                    };
                    let header = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                });
            }
        });

        (format!("http://{addr}"), calls)
    }

    #[tokio::test]
    async fn pull_stages_atomically_and_removes_remotely_deleted_images() {
        let listener_url = Arc::new(Mutex::new(String::new()));
        let url_holder = listener_url.clone();
        let (base_url, calls) = spawn_mock_gp(move |method, target| {
            let base = url_holder.lock().unwrap().clone();
            if method == "POST" && target.ends_with("/edits") {
                (
                    200,
                    "application/json",
                    json!({"id": "edit-1"}).to_string().into_bytes(),
                )
            } else if method == "DELETE" && target.ends_with("/edits/edit-1") {
                (204, "application/json", Vec::new())
            } else if target.ends_with("/listings") {
                (
                    200,
                    "application/json",
                    json!({"listings": [{"language": "en-US", "title": "My App"}]})
                        .to_string()
                        .into_bytes(),
                )
            } else if target.ends_with("/listings/en-US/phoneScreenshots") {
                (
                    200,
                    "application/json",
                    json!({"images": [{"id": "img-new", "url": format!("{base}/img/new.png")}]})
                        .to_string()
                        .into_bytes(),
                )
            } else if target.contains("/listings/en-US/") {
                (
                    200,
                    "application/json",
                    json!({"images": []}).to_string().into_bytes(),
                )
            } else if target == "/img/new.png" {
                (200, "image/png", b"new-png-bytes".to_vec())
            } else if target.ends_with("/tracks") {
                (
                    200,
                    "application/json",
                    json!({"tracks": [{"track": "production", "releases": []}]})
                        .to_string()
                        .into_bytes(),
                )
            } else {
                (404, "application/json", b"{}".to_vec())
            }
        })
        .await;
        *listener_url.lock().unwrap() = base_url.clone();

        let root = std::env::temp_dir().join(format!("fastforge-gp-pull-{}", unique_suffix()));
        let stale_img =
            root.join("com.example.app/screenshots/en-US/phone_screenshots/001_deleted.png");
        std::fs::create_dir_all(stale_img.parent().unwrap()).unwrap();
        std::fs::write(&stale_img, b"stale").unwrap();

        let ctx = GooglePlayContext::for_test(base_url);
        execute_with_context(
            &PullArgs {
                package_name: "com.example.app".into(),
                output: Some(root.to_string_lossy().into_owned()),
            },
            &ctx,
        )
        .await
        .unwrap();

        assert!(
            !stale_img.exists(),
            "remotely deleted image must not linger"
        );
        assert!(
            root.join("com.example.app/screenshots/en-US/phone_screenshots/001_img-new.png")
                .exists()
        );
        assert!(
            calls
                .lock()
                .unwrap()
                .iter()
                .any(|(m, t)| m == "DELETE" && t.ends_with("/edits/edit-1"))
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn failed_pull_preserves_existing_snapshot_and_cleans_up_edit() {
        let (base_url, calls) = spawn_mock_gp(|method, target| {
            if method == "POST" && target.ends_with("/edits") {
                (
                    200,
                    "application/json",
                    json!({"id": "edit-fail"}).to_string().into_bytes(),
                )
            } else if method == "DELETE" && target.ends_with("/edits/edit-fail") {
                (204, "application/json", Vec::new())
            } else {
                (500, "application/json", b"{\"error\":\"boom\"}".to_vec())
            }
        })
        .await;

        let root = std::env::temp_dir().join(format!("fastforge-gp-pull-fail-{}", unique_suffix()));
        let existing = root.join("com.example.app/app.yaml");
        std::fs::create_dir_all(existing.parent().unwrap()).unwrap();
        std::fs::write(&existing, "packageName: preserved\n").unwrap();

        let ctx = GooglePlayContext::for_test(base_url);
        let err = execute_with_context(
            &PullArgs {
                package_name: "com.example.app".into(),
                output: Some(root.to_string_lossy().into_owned()),
            },
            &ctx,
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("discarded the incomplete snapshot")
        );
        assert_eq!(
            std::fs::read_to_string(&existing).unwrap(),
            "packageName: preserved\n"
        );
        assert!(
            calls
                .lock()
                .unwrap()
                .iter()
                .any(|(m, t)| m == "DELETE" && t.ends_with("/edits/edit-fail"))
        );

        std::fs::remove_dir_all(root).unwrap();
    }
}
