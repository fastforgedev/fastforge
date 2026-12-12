use super::{CatalogListing, DEFAULT_CATALOG_ROOT, slug_to_image_type};
use crate::MicrosoftStoreContext;
use crate::cli::GlobalArgs;
use crate::cli::commands::submission::{create_submission_handling_pending, resolve_submission_id};
use crate::types::{AppSubmission, ListingImage};
use crate::upload::{ZipEntry, build_submission_zip, upload_zip_to_blob};
use anyhow::{Context, Result, anyhow};
use clap::Args;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const SUPPORTED_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg"];

#[derive(Args, Debug)]
pub struct PushArgs {
    /// Partner Center Store ID (e.g. "9NBLGGH4R315")
    #[arg(long = "app")]
    pub app: String,

    /// Input directory root. Defaults to `.fastforge/stores/msstore`
    #[arg(long = "input")]
    pub input: Option<String>,

    /// Target an existing pending submission ID
    #[arg(long = "submission-id")]
    pub submission_id: Option<String>,

    /// Replace an existing uncommitted pending submission before pushing
    #[arg(long = "replace-pending", default_value_t = false)]
    pub replace_pending: bool,

    /// Commit the submission immediately after updating listings and images
    #[arg(long = "commit", default_value_t = false)]
    pub commit: bool,

    /// Preview field-level and image-level changes without mutating Partner Center
    #[arg(long = "dry-run", default_value_t = false)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListingAction {
    Create { locale: String },
    Update { locale: String, fields: Vec<String> },
    Unchanged { locale: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageChange {
    pub locale: String,
    pub image_type: String,
    pub existing_count: usize,
    pub upload_files: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct PushPlan {
    pub listings: Vec<ListingAction>,
    pub images: Vec<ImageChange>,
}

impl PushPlan {
    pub fn has_changes(&self) -> bool {
        self.listings
            .iter()
            .any(|action| !matches!(action, ListingAction::Unchanged { .. }))
            || !self.images.is_empty()
    }
}

pub async fn execute(args: &PushArgs, global: &GlobalArgs) -> Result<()> {
    let context = MicrosoftStoreContext::from_env().await?;
    execute_with_context(args, global, &context).await
}

pub async fn execute_with_context(
    args: &PushArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    let catalog_dir = args
        .input
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CATALOG_ROOT))
        .join(&args.app);

    if !catalog_dir.is_dir() {
        return Err(anyhow!(
            "catalog directory does not exist: {}",
            catalog_dir.display()
        ));
    }

    let local_listings = read_local_listings(&catalog_dir)?;
    let local_images = read_local_images(&catalog_dir)?;

    if args.dry_run {
        let base_submission_id = resolve_submission_id(
            context,
            &args.app,
            args.submission_id.as_deref(),
            false,
            false,
        )
        .await?;
        let remote_submission = context
            .client
            .get_submission(&args.app, &base_submission_id)
            .await?;
        let plan = build_push_plan(&remote_submission, &local_listings, &local_images);
        print_push_plan(&plan, true);
        return Ok(());
    }

    let mut submission = resolve_writable_submission(context, args, global).await?;
    let submission_id = submission.id.clone();

    let plan = build_push_plan(&submission, &local_listings, &local_images);
    if !plan.has_changes() {
        eprintln!(
            "No Microsoft Store catalog changes detected for {}.",
            args.app
        );
        return Ok(());
    }

    let zip_entries = apply_local_changes(&mut submission, &local_listings, &local_images)?;

    let updated = context
        .client
        .update_submission(&args.app, &submission_id, &submission)
        .await?;

    if !zip_entries.is_empty() {
        let upload_url = updated
            .file_upload_url
            .as_deref()
            .or(submission.file_upload_url.as_deref())
            .filter(|u| !u.trim().is_empty())
            .ok_or_else(|| {
                anyhow!(
                    "Partner Center submission `{submission_id}` did not return a fileUploadUrl"
                )
            })?;
        let zip_file = build_submission_zip(&zip_entries)?;
        upload_zip_to_blob(&context.blob_http, upload_url, zip_file.path(), None).await?;
    }

    if args.commit {
        context
            .client
            .commit_submission(&args.app, &submission_id)
            .await?;
    }

    print_push_plan(&plan, false);
    eprintln!(
        "Updated Microsoft Store submission {} for {}{}.",
        submission_id,
        args.app,
        if args.commit {
            " (committed)"
        } else {
            " (draft)"
        }
    );
    Ok(())
}

async fn resolve_writable_submission(
    context: &MicrosoftStoreContext,
    args: &PushArgs,
    global: &GlobalArgs,
) -> Result<AppSubmission> {
    if let Some(id) = args.submission_id.as_deref() {
        return context.client.get_submission(&args.app, id).await;
    }
    if args.replace_pending {
        return create_submission_handling_pending(context, &args.app, true, global).await;
    }
    let app = context.client.get_application(&args.app).await?;
    if let Some(pending) = app.pending_application_submission {
        return context.client.get_submission(&args.app, &pending.id).await;
    }
    context.client.create_submission(&args.app).await
}

pub fn read_local_listings(catalog_dir: &Path) -> Result<BTreeMap<String, CatalogListing>> {
    let listings_dir = catalog_dir.join("listings");
    let mut result = BTreeMap::new();
    if !listings_dir.is_dir() {
        return Ok(result);
    }

    let mut entries = std::fs::read_dir(&listings_dir)
        .with_context(|| format!("failed to read {}", listings_dir.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if ext != "yaml" && ext != "yml" {
            continue;
        }
        let locale = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow!("invalid listing filename: {}", path.display()))?
            .to_string();
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let listing: CatalogListing = serde_yaml::from_str(&content)
            .with_context(|| format!("failed to parse {}", path.display()))?;
        result.insert(locale, listing);
    }

    Ok(result)
}

/// Returns `locale -> image_type_api_name -> sorted image paths`.
pub fn read_local_images(
    catalog_dir: &Path,
) -> Result<BTreeMap<String, BTreeMap<String, Vec<PathBuf>>>> {
    let images_dir = catalog_dir.join("images");
    let mut result: BTreeMap<String, BTreeMap<String, Vec<PathBuf>>> = BTreeMap::new();
    if !images_dir.is_dir() {
        return Ok(result);
    }

    for locale_entry in sorted_dir_entries(&images_dir)? {
        let locale_path = locale_entry.path();
        if !locale_path.is_dir() {
            continue;
        }
        let Some(locale) = locale_path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if locale.starts_with('.') {
            continue;
        }

        for type_entry in sorted_dir_entries(&locale_path)? {
            let type_path = type_entry.path();
            if !type_path.is_dir() {
                continue;
            }
            let Some(type_slug) = type_path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if type_slug.starts_with('.') {
                continue;
            }

            let mut files = Vec::new();
            for file_entry in sorted_dir_entries(&type_path)? {
                let file_path = file_entry.path();
                if !file_path.is_file() {
                    continue;
                }
                let Some(file_name) = file_path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if file_name.starts_with('.') {
                    continue;
                }
                let ext = file_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                if !SUPPORTED_IMAGE_EXTENSIONS.contains(&ext.as_str()) {
                    return Err(anyhow!(
                        "unsupported catalog image `{}` (expected PNG or JPEG)",
                        file_path.display()
                    ));
                }
                files.push(file_path);
            }

            if !files.is_empty() {
                let api_type = slug_to_image_type(type_slug);
                result
                    .entry(locale.to_string())
                    .or_default()
                    .insert(api_type, files);
            }
        }
    }

    Ok(result)
}

fn sorted_dir_entries(dir: &Path) -> Result<Vec<std::fs::DirEntry>> {
    let mut entries = std::fs::read_dir(dir)
        .with_context(|| format!("failed to read {}", dir.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    Ok(entries)
}

pub fn build_push_plan(
    remote: &AppSubmission,
    local_listings: &BTreeMap<String, CatalogListing>,
    local_images: &BTreeMap<String, BTreeMap<String, Vec<PathBuf>>>,
) -> PushPlan {
    let mut plan = PushPlan::default();

    for (locale, local) in local_listings {
        if let Some(remote_resource) = remote.listings.get(locale) {
            let remote_listing = CatalogListing::from_base_listing(&remote_resource.base_listing);
            let changed = local.diff_fields(&remote_listing);
            if changed.is_empty() {
                plan.listings.push(ListingAction::Unchanged {
                    locale: locale.clone(),
                });
            } else {
                plan.listings.push(ListingAction::Update {
                    locale: locale.clone(),
                    fields: changed,
                });
            }
        } else {
            plan.listings.push(ListingAction::Create {
                locale: locale.clone(),
            });
        }
    }

    for (locale, by_type) in local_images {
        for (image_type, files) in by_type {
            let existing_count = remote
                .listings
                .get(locale)
                .map(|r| {
                    r.base_listing
                        .images
                        .iter()
                        .filter(|img| {
                            img.image_type.eq_ignore_ascii_case(image_type)
                                && !img.file_status.eq_ignore_ascii_case("PendingDelete")
                        })
                        .count()
                })
                .unwrap_or(0);
            plan.images.push(ImageChange {
                locale: locale.clone(),
                image_type: image_type.clone(),
                existing_count,
                upload_files: files.clone(),
            });
        }
    }

    plan
}

pub fn apply_local_changes(
    submission: &mut AppSubmission,
    local_listings: &BTreeMap<String, CatalogListing>,
    local_images: &BTreeMap<String, BTreeMap<String, Vec<PathBuf>>>,
) -> Result<Vec<ZipEntry>> {
    for (locale, local) in local_listings {
        let resource = submission.listings.entry(locale.clone()).or_default();
        local.apply_to_base_listing(&mut resource.base_listing);
    }

    let mut zip_entries = Vec::new();
    for (locale, by_type) in local_images {
        let resource = submission.listings.entry(locale.clone()).or_default();

        for (image_type, files) in by_type {
            for existing in &mut resource.base_listing.images {
                if existing.image_type.eq_ignore_ascii_case(image_type)
                    && !existing.file_status.eq_ignore_ascii_case("PendingDelete")
                {
                    existing.file_status = "PendingDelete".to_string();
                }
            }

            for file_path in files {
                let file_name = file_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| anyhow!("invalid image filename: {}", file_path.display()))?;
                let archive_name = format!("images/{locale}/{image_type}/{file_name}");
                resource.base_listing.images.push(ListingImage {
                    id: None,
                    file_name: archive_name.clone(),
                    file_status: "PendingUpload".to_string(),
                    image_type: image_type.clone(),
                    description: None,
                    extra: BTreeMap::new(),
                });
                zip_entries.push(ZipEntry {
                    archive_name,
                    source_path: file_path.clone(),
                });
            }
        }
    }

    Ok(zip_entries)
}

fn print_push_plan(plan: &PushPlan, dry_run: bool) {
    let prefix = if dry_run { "[dry-run] " } else { "" };
    for action in &plan.listings {
        match action {
            ListingAction::Create { locale } => {
                eprintln!("{prefix}+ listing {locale} (create)");
            }
            ListingAction::Update { locale, fields } => {
                eprintln!("{prefix}~ listing {locale} (update: {})", fields.join(", "));
            }
            ListingAction::Unchanged { locale } => {
                eprintln!("{prefix}= listing {locale} (unchanged)");
            }
        }
    }
    for change in &plan.images {
        eprintln!(
            "{prefix}~ images {}/{} (replace {} existing with {} file(s))",
            change.locale,
            change.image_type,
            change.existing_count,
            change.upload_files.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{BaseListing, ListingResource};

    #[test]
    fn dry_run_plan_detects_create_update_unchanged_and_images() {
        let mut remote = AppSubmission::default();
        remote.listings.insert(
            "en-us".to_string(),
            ListingResource {
                base_listing: BaseListing {
                    title: Some("Demo".to_string()),
                    description: Some("Old".to_string()),
                    images: vec![ListingImage {
                        id: Some("img-1".to_string()),
                        file_name: "https://cdn.example/1.png".to_string(),
                        file_status: "Uploaded".to_string(),
                        image_type: "Screenshot".to_string(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        remote.listings.insert(
            "zh-cn".to_string(),
            ListingResource {
                base_listing: BaseListing {
                    title: Some("示例".to_string()),
                    ..Default::default()
                },
                ..Default::default()
            },
        );

        let local_listings = BTreeMap::from([
            (
                "en-us".to_string(),
                CatalogListing {
                    title: Some("Demo".to_string()),
                    description: Some("New".to_string()),
                    ..Default::default()
                },
            ),
            (
                "zh-cn".to_string(),
                CatalogListing {
                    title: Some("示例".to_string()),
                    ..Default::default()
                },
            ),
            (
                "ja-jp".to_string(),
                CatalogListing {
                    title: Some("デモ".to_string()),
                    ..Default::default()
                },
            ),
        ]);

        let local_images = BTreeMap::from([(
            "en-us".to_string(),
            BTreeMap::from([(
                "Screenshot".to_string(),
                vec![PathBuf::from("001.png"), PathBuf::from("002.png")],
            )]),
        )]);

        let plan = build_push_plan(&remote, &local_listings, &local_images);
        assert!(plan.has_changes());
        assert_eq!(
            plan.listings,
            vec![
                ListingAction::Update {
                    locale: "en-us".to_string(),
                    fields: vec!["description".to_string()],
                },
                ListingAction::Create {
                    locale: "ja-jp".to_string(),
                },
                ListingAction::Unchanged {
                    locale: "zh-cn".to_string(),
                },
            ]
        );
        assert_eq!(plan.images.len(), 1);
        assert_eq!(plan.images[0].existing_count, 1);
        assert_eq!(plan.images[0].upload_files.len(), 2);
    }
}
