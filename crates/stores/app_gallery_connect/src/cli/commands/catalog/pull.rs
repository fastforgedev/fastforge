use super::{AppCatalogInfo, DEFAULT_CATALOG_ROOT, LanguageCatalogInfo};
use crate::AppGalleryContext;
use crate::cli::GlobalArgs;
use crate::cli::commands::app::{ensure_success, resolve_app_id};
use crate::types::{DeviceMaterialScreenShots, LanguageInfo};
use anyhow::{Context, Result, anyhow};
use clap::Args;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Args, Debug)]
pub struct PullArgs {
    /// AppGallery app ID or package name
    #[arg(long = "app")]
    pub app: String,

    /// Release type (1 = official release, 3 = open testing)
    #[arg(long = "release-type", default_value_t = 1)]
    pub release_type: i32,

    /// Output directory root. Defaults to `.fastforge/stores/appgallery`
    #[arg(long = "output")]
    pub output: Option<String>,
}

pub async fn execute(args: &PullArgs, _global: &GlobalArgs) -> Result<()> {
    let context = AppGalleryContext::from_env().await?;
    execute_with_context(args, &context).await
}

pub async fn execute_with_context(args: &PullArgs, context: &AppGalleryContext) -> Result<()> {
    let start = std::time::Instant::now();
    let app_id = resolve_app_id(context, &args.app).await?;

    let output_root = args
        .output
        .as_deref()
        .map(Path::new)
        .unwrap_or_else(|| Path::new(DEFAULT_CATALOG_ROOT))
        .join(&app_id);

    let staged = StagedCatalog::new(&output_root)?;
    let pulled_count = pull_into_directory(context, &app_id, args.release_type, staged.path())
        .await
        .with_context(|| {
            format!(
                "AppGallery catalog pull failed; discarded the incomplete snapshot and left {} unchanged",
                output_root.display()
            )
        })?;
    staged.commit()?;

    let elapsed = start.elapsed();
    eprintln!(
        "\n✅ Pull complete: {pulled_count} resources synced to {} in {elapsed:?}",
        output_root.display()
    );
    Ok(())
}

async fn pull_into_directory(
    context: &AppGalleryContext,
    app_id: &str,
    release_type: i32,
    output_root: &Path,
) -> Result<u64> {
    let mut pulled_count = 0u64;

    eprintln!("📦 Fetching AppGallery app info for {app_id}...");
    let response = context
        .client
        .get_app_info(app_id, None, Some(release_type), None)
        .await
        .map_err(|e| anyhow!("failed to fetch AppGallery app info: {e}"))?
        .into_inner();
    ensure_success(response.ret.code, &response.ret.msg)?;

    let app_catalog = match response.app_info.as_ref() {
        Some(info) => AppCatalogInfo::from_remote(app_id, info),
        None => AppCatalogInfo {
            app_id: Some(app_id.to_string()),
            ..Default::default()
        },
    };
    write_yaml(&output_root.join("app.yaml"), &app_catalog)?;
    eprintln!("  ✓ app.yaml");
    pulled_count += 1;

    let languages_dir = output_root.join("languages");
    ensure_dir(&languages_dir)?;
    for language in &response.languages {
        let lang = language
            .lang
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or("unknown");
        let catalog_lang = LanguageCatalogInfo::from_remote(language);
        write_yaml(&languages_dir.join(format!("{lang}.yaml")), &catalog_lang)?;
        eprintln!("  ✓ languages/{lang}.yaml");
        pulled_count += 1;

        pulled_count += download_language_images(context, output_root, lang, language).await?;
    }

    Ok(pulled_count)
}

async fn download_language_images(
    context: &AppGalleryContext,
    output_root: &Path,
    lang: &str,
    language: &LanguageInfo,
) -> Result<u64> {
    let mut count = 0u64;
    let download_client = reqwest::Client::new();
    let _ = context;

    if let Some(icon_url) = language.icon.as_deref().filter(|u| is_http_url(u)) {
        let dir = output_root.join("images").join(lang).join("icon");
        ensure_dir(&dir)?;
        let ext = ext_from_url(icon_url);
        let dest = dir.join(format!("001.{ext}"));
        download_file(&download_client, icon_url, &dest).await?;
        eprintln!("  ✓ images/{lang}/icon/001.{ext}");
        count += 1;
    }

    for material in &language.device_materials {
        let device_dir = format!("device_{}", material.device_type);
        if let Some(shots) = &material.screen_shots {
            let urls: Vec<&str> = match shots {
                DeviceMaterialScreenShots::String(single) => single
                    .split(',')
                    .map(str::trim)
                    .filter(|u| is_http_url(u))
                    .collect(),
                DeviceMaterialScreenShots::Array(list) => list
                    .iter()
                    .map(String::as_str)
                    .filter(|u| is_http_url(u))
                    .collect(),
            };
            if !urls.is_empty() {
                let dir = output_root
                    .join("images")
                    .join(lang)
                    .join(&device_dir)
                    .join("screenshots");
                ensure_dir(&dir)?;
                for (idx, url) in urls.iter().enumerate() {
                    let ext = ext_from_url(url);
                    let filename = format!("{:03}.{ext}", idx + 1);
                    download_file(&download_client, url, &dir.join(&filename)).await?;
                    eprintln!("  ✓ images/{lang}/{device_dir}/screenshots/{filename}");
                    count += 1;
                }
            }
        }
    }

    Ok(count)
}

fn is_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn ext_from_url(url: &str) -> &'static str {
    let without_query = url.split('?').next().unwrap_or(url);
    let lower = without_query.to_ascii_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "jpg"
    } else if lower.ends_with(".webp") {
        "webp"
    } else {
        "png"
    }
}

async fn download_file(http: &reqwest::Client, url: &str, dest: &Path) -> Result<()> {
    let response = http
        .get(url)
        .send()
        .await
        .with_context(|| format!("failed to download image {url}"))?
        .error_for_status()
        .with_context(|| format!("image download returned error for {url}"))?;
    let bytes = response
        .bytes()
        .await
        .with_context(|| format!("failed to read image body from {url}"))?;
    tokio::fs::write(dest, &bytes)
        .await
        .with_context(|| format!("failed to write {}", dest.display()))?;
    Ok(())
}

fn ensure_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)
        .with_context(|| format!("failed to create directory {}", path.display()))
}

fn write_yaml<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let content = serde_yaml::to_string(value).context("failed to serialize YAML")?;
    std::fs::write(path, content).with_context(|| format!("failed to write {}", path.display()))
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
            let _ = std::fs::rename(&backup, &self.target);
            return Err(error).with_context(|| {
                format!(
                    "failed to replace catalog {}; previous snapshot was restored",
                    self.target.display()
                )
            });
        }
        self.active = false;
        let _ = std::fs::remove_dir_all(&backup);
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

    async fn spawn_mock_agc(
        handler: impl Fn(&str, &str) -> (u16, &'static str, Vec<u8>) + Send + Sync + 'static,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);

        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first = req.lines().next().unwrap_or_default();
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_string();
                    let target = parts.next().unwrap_or_default().to_string();
                    let (status, content_type, body) = handler(&method, &target);
                    let reason = if status == 200 { "OK" } else { "Error" };
                    let header = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                });
            }
        });

        format!("http://{addr}")
    }

    #[tokio::test]
    async fn pull_stages_atomically_writes_yaml_and_downloads_images() {
        let base_holder = Arc::new(Mutex::new(String::new()));
        let base_ref = base_holder.clone();
        let base_url = spawn_mock_agc(move |_method, target| {
            let base = base_ref.lock().unwrap().clone();
            if target.starts_with("/api/publish/v2/app-info") {
                (
                    200,
                    "application/json",
                    json!({
                        "ret": {"code": 0, "msg": "ok"},
                        "appInfo": {
                            "defaultLang": "en-US",
                            "privacyPolicy": "https://example.com/privacy"
                        },
                        "languages": [{
                            "lang": "en-US",
                            "appName": "Demo App",
                            "appDesc": "Full description",
                            "briefInfo": "Short intro",
                            "newFeatures": "Initial release",
                            "icon": format!("{base}/cdn/icon.png"),
                            "deviceMaterials": [{
                                "deviceType": 4,
                                "screenShots": [format!("{base}/cdn/shot1.png")]
                            }]
                        }]
                    })
                    .to_string()
                    .into_bytes(),
                )
            } else if target.starts_with("/cdn/") {
                (200, "image/png", b"png-data".to_vec())
            } else {
                (404, "application/json", b"{}".to_vec())
            }
        })
        .await;
        *base_holder.lock().unwrap() = base_url.clone();

        let root = std::env::temp_dir().join(format!("fastforge-agc-pull-{}", unique_suffix()));
        let stale = root.join("100200300/languages/obsolete.yaml");
        std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
        std::fs::write(&stale, "stale").unwrap();

        let ctx = AppGalleryContext::for_test(base_url);
        execute_with_context(
            &PullArgs {
                app: "100200300".into(),
                release_type: 1,
                output: Some(root.to_string_lossy().into_owned()),
            },
            &ctx,
        )
        .await
        .unwrap();

        assert!(!stale.exists(), "stale language file must be removed");
        assert!(root.join("100200300/app.yaml").exists());
        assert!(root.join("100200300/languages/en-US.yaml").exists());
        assert!(root.join("100200300/images/en-US/icon/001.png").exists());
        assert!(
            root.join("100200300/images/en-US/device_4/screenshots/001.png")
                .exists()
        );

        std::fs::remove_dir_all(root).unwrap();
    }
}
