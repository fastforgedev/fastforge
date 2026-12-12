use super::{CatalogListing, DEFAULT_CATALOG_ROOT, image_type_to_slug};
use crate::MicrosoftStoreContext;
use crate::cli::GlobalArgs;
use crate::cli::commands::submission::resolve_submission_id;
use anyhow::{Context, Result};
use clap::Args;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Args, Debug)]
pub struct PullArgs {
    /// Partner Center Store ID (e.g. "9NBLGGH4R315")
    #[arg(long = "app")]
    pub app: String,

    /// Specific submission ID to pull (defaults to pending, then last published)
    #[arg(long = "submission-id")]
    pub submission_id: Option<String>,

    /// Output directory root. Defaults to `.fastforge/stores/msstore`
    #[arg(long = "output")]
    pub output: Option<String>,
}

pub async fn execute(args: &PullArgs, _global: &GlobalArgs) -> Result<()> {
    let context = MicrosoftStoreContext::from_env().await?;
    execute_with_context(args, &context).await
}

pub async fn execute_with_context(args: &PullArgs, context: &MicrosoftStoreContext) -> Result<()> {
    let app = context.client.get_application(&args.app).await?;
    let submission_id = resolve_submission_id(
        context,
        &args.app,
        args.submission_id.as_deref(),
        false,
        false,
    )
    .await?;
    let submission = context
        .client
        .get_submission(&args.app, &submission_id)
        .await?;

    let root_base = args
        .output
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CATALOG_ROOT));
    std::fs::create_dir_all(&root_base)
        .with_context(|| format!("failed to create catalog root {}", root_base.display()))?;

    let final_dir = root_base.join(&args.app);
    let staging_dir = create_staging_dir(&root_base, &args.app)?;

    let pull_result = stage_catalog(context, &app, &submission, &staging_dir).await;
    if let Err(err) = pull_result {
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    replace_dir_atomically(&staging_dir, &final_dir)?;
    eprintln!("Pulled Microsoft Store catalog to {}", final_dir.display());
    Ok(())
}

async fn stage_catalog(
    context: &MicrosoftStoreContext,
    app: &crate::types::Application,
    submission: &crate::types::AppSubmission,
    staging_dir: &Path,
) -> Result<()> {
    let app_yaml = serde_json::json!({
        "id": app.id,
        "primaryName": app.primary_name,
        "packageFamilyName": app.package_family_name,
        "submissionId": submission.id,
    });
    write_yaml(&staging_dir.join("app.yaml"), &app_yaml)?;

    let listings_dir = staging_dir.join("listings");
    std::fs::create_dir_all(&listings_dir)
        .with_context(|| format!("failed to create {}", listings_dir.display()))?;

    for (locale, resource) in &submission.listings {
        let listing = CatalogListing::from_base_listing(&resource.base_listing);
        write_yaml(&listings_dir.join(format!("{locale}.yaml")), &listing)?;

        let mut counters: HashMap<String, usize> = HashMap::new();
        for image in &resource.base_listing.images {
            if image.file_status.eq_ignore_ascii_case("PendingDelete") {
                continue;
            }
            if !image.file_name.starts_with("http://") && !image.file_name.starts_with("https://") {
                eprintln!(
                    "  ! skipping non-URL image `{}` in locale `{locale}` (status: {})",
                    image.file_name, image.file_status
                );
                continue;
            }
            let slug = image_type_to_slug(&image.image_type);
            let count = counters.entry(slug.clone()).or_insert(0);
            *count += 1;

            let ext = ext_from_url(&image.file_name);
            let id_suffix = image
                .id
                .as_deref()
                .filter(|v| !v.trim().is_empty())
                .map(|id| format!("_{}", sanitize_filename_part(id)))
                .unwrap_or_default();
            let dest_dir = staging_dir.join("images").join(locale).join(&slug);
            std::fs::create_dir_all(&dest_dir)
                .with_context(|| format!("failed to create {}", dest_dir.display()))?;
            let dest_file = dest_dir.join(format!("{:03}{id_suffix}.{ext}", *count));
            download_image(&context.blob_http, &image.file_name, &dest_file).await?;
        }
    }

    Ok(())
}

fn create_staging_dir(root_base: &Path, app_id: &str) -> Result<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let staging = root_base.join(format!(
        ".msstore-pull-{}-{}-{nanos}",
        sanitize_filename_part(app_id),
        std::process::id()
    ));
    std::fs::create_dir_all(&staging)
        .with_context(|| format!("failed to create staging directory {}", staging.display()))?;
    Ok(staging)
}

fn replace_dir_atomically(staging_dir: &Path, final_dir: &Path) -> Result<()> {
    if !final_dir.exists() {
        std::fs::rename(staging_dir, final_dir).with_context(|| {
            format!(
                "failed to move staged catalog {} into {}",
                staging_dir.display(),
                final_dir.display()
            )
        })?;
        return Ok(());
    }

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let backup_dir =
        final_dir.with_file_name(format!(".msstore-backup-{}-{nanos}", std::process::id()));
    std::fs::rename(final_dir, &backup_dir).with_context(|| {
        format!(
            "failed to move existing catalog {} aside",
            final_dir.display()
        )
    })?;

    if let Err(err) = std::fs::rename(staging_dir, final_dir) {
        let _ = std::fs::rename(&backup_dir, final_dir);
        return Err(err).with_context(|| {
            format!(
                "failed to swap staged catalog {} into {}",
                staging_dir.display(),
                final_dir.display()
            )
        });
    }

    let _ = std::fs::remove_dir_all(&backup_dir);
    Ok(())
}

async fn download_image(http: &reqwest::Client, url: &str, dest: &Path) -> Result<()> {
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
        .with_context(|| format!("failed to write image {}", dest.display()))?;
    Ok(())
}

fn write_yaml<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let content = serde_yaml::to_string(value).context("failed to serialize catalog YAML")?;
    std::fs::write(path, content).with_context(|| format!("failed to write {}", path.display()))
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

fn sanitize_filename_part(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}
