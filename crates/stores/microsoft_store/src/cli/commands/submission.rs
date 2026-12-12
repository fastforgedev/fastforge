use crate::cli::GlobalArgs;
use crate::cli::commands::rollout::validate_percentage;
use crate::types::{
    AppSubmission, ApplicationPackage, PackageDeliveryOptions, PackageRollout,
    SubmissionStatusResponse, parse_timeout,
};
use crate::upload::{ZipEntry, build_submission_zip, upload_zip_to_blob, validate_package_path};
use crate::{MicrosoftStoreContext, print_json, print_table};
use anyhow::{Result, anyhow};
use clap::{Args, Subcommand};
use serde::Serialize;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Args, Debug)]
pub struct SubmissionArgs {
    #[command(subcommand)]
    pub command: SubmissionCommand,
}

#[derive(Subcommand, Debug)]
pub enum SubmissionCommand {
    #[command(about = "Show pending and last published submissions for an app")]
    List(SubmissionListArgs),
    #[command(about = "View details of an app submission")]
    View(SubmissionViewArgs),
    #[command(about = "Create a new draft app submission")]
    Create(SubmissionCreateArgs),
    #[command(about = "Delete an uncommitted app submission")]
    Delete(SubmissionDeleteArgs),
    #[command(about = "Upload package(s) into a submission and optionally commit")]
    Upload(SubmissionUploadArgs),
    #[command(about = "Commit a draft submission for certification")]
    Commit(SubmissionCommitArgs),
    #[command(about = "Check or poll the status of an app submission")]
    Status(SubmissionStatusArgs),
}

#[derive(Args, Debug)]
pub struct SubmissionListArgs {
    #[arg(long = "app")]
    pub app: String,
}

#[derive(Args, Debug)]
pub struct SubmissionViewArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(value_name = "SUBMISSION_ID")]
    pub submission_id: Option<String>,
    #[arg(
        long = "pending",
        default_value_t = false,
        conflicts_with = "last_published"
    )]
    pub pending: bool,
    #[arg(
        long = "last-published",
        default_value_t = false,
        conflicts_with = "pending"
    )]
    pub last_published: bool,
}

#[derive(Args, Debug)]
pub struct SubmissionCreateArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "replace-pending", default_value_t = false)]
    pub replace_pending: bool,
}

#[derive(Args, Debug)]
pub struct SubmissionDeleteArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(value_name = "SUBMISSION_ID")]
    pub submission_id: String,
}

#[derive(Args, Debug)]
pub struct SubmissionUploadArgs {
    #[arg(value_name = "PACKAGE", num_args = 1..)]
    pub packages: Vec<PathBuf>,
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "submission-id")]
    pub submission_id: Option<String>,
    #[arg(long = "replace-pending", default_value_t = false)]
    pub replace_pending: bool,
    #[arg(long = "keep-existing-packages", default_value_t = false)]
    pub keep_existing_packages: bool,
    #[arg(long = "release-notes")]
    pub release_notes: Option<String>,
    #[arg(long = "rollout-percentage")]
    pub rollout_percentage: Option<f64>,
    #[arg(long = "commit", default_value_t = false)]
    pub commit: bool,
    #[arg(long = "wait", default_value_t = false)]
    pub wait: bool,
    #[arg(long = "timeout", default_value = "30m")]
    pub timeout: String,
}

#[derive(Args, Debug)]
pub struct SubmissionCommitArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(value_name = "SUBMISSION_ID")]
    pub submission_id: String,
    #[arg(long = "wait", default_value_t = false)]
    pub wait: bool,
    #[arg(long = "timeout", default_value = "30m")]
    pub timeout: String,
}

#[derive(Args, Debug)]
pub struct SubmissionStatusArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(value_name = "SUBMISSION_ID")]
    pub submission_id: String,
    #[arg(long = "wait", default_value_t = false)]
    pub wait: bool,
    #[arg(long = "timeout", default_value = "30m")]
    pub timeout: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SubmissionSummaryRow {
    kind: String,
    id: String,
    resource_location: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UploadResultRow {
    app_id: String,
    submission_id: String,
    packages: Vec<String>,
    committed: bool,
    status: String,
}

pub async fn execute(args: &SubmissionArgs, global: &GlobalArgs) -> Result<()> {
    let context = MicrosoftStoreContext::from_env().await?;
    execute_with_context(args, global, &context).await
}

pub async fn execute_with_context(
    args: &SubmissionArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    match &args.command {
        SubmissionCommand::List(list_args) => list(list_args, global, context).await,
        SubmissionCommand::View(view_args) => view(view_args, global, context).await,
        SubmissionCommand::Create(create_args) => create(create_args, global, context).await,
        SubmissionCommand::Delete(delete_args) => delete(delete_args, global, context).await,
        SubmissionCommand::Upload(upload_args) => upload(upload_args, global, context).await,
        SubmissionCommand::Commit(commit_args) => commit(commit_args, global, context).await,
        SubmissionCommand::Status(status_args) => status(status_args, global, context).await,
    }
}

async fn list(
    args: &SubmissionListArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    let app = context.client.get_application(&args.app).await?;
    let mut rows = Vec::new();
    if let Some(pending) = app.pending_application_submission {
        rows.push(SubmissionSummaryRow {
            kind: "pending".to_string(),
            id: pending.id,
            resource_location: pending.resource_location.unwrap_or_default(),
        });
    }
    if let Some(published) = app.last_published_application_submission {
        rows.push(SubmissionSummaryRow {
            kind: "lastPublished".to_string(),
            id: published.id,
            resource_location: published.resource_location.unwrap_or_default(),
        });
    }

    if global.json.is_some() {
        return print_json(&rows, global.json.as_deref());
    }
    let table_rows = rows
        .iter()
        .map(|row| {
            vec![
                row.kind.clone(),
                row.id.clone(),
                if row.resource_location.is_empty() {
                    "-".to_string()
                } else {
                    row.resource_location.clone()
                },
            ]
        })
        .collect::<Vec<_>>();
    print_table(&["KIND", "SUBMISSION_ID", "RESOURCE_LOCATION"], &table_rows);
    Ok(())
}

async fn view(
    args: &SubmissionViewArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    let submission_id = resolve_submission_id(
        context,
        &args.app,
        args.submission_id.as_deref(),
        args.pending,
        args.last_published,
    )
    .await?;
    let submission = context
        .client
        .get_submission(&args.app, &submission_id)
        .await?;
    print_submission(&submission, global)
}

async fn create(
    args: &SubmissionCreateArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    let submission =
        create_submission_handling_pending(context, &args.app, args.replace_pending, global)
            .await?;
    print_submission(&submission, global)
}

async fn delete(
    args: &SubmissionDeleteArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    context
        .client
        .delete_submission(&args.app, &args.submission_id)
        .await?;
    if global.json.is_some() {
        return print_json(
            &serde_json::json!({
                "appId": args.app,
                "submissionId": args.submission_id,
                "deleted": true,
            }),
            global.json.as_deref(),
        );
    }
    println!(
        "Deleted submission {} for app {}",
        args.submission_id, args.app
    );
    Ok(())
}

async fn upload(
    args: &SubmissionUploadArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    if args.packages.is_empty() {
        return Err(anyhow!("at least one package path is required"));
    }
    if let Some(percentage) = args.rollout_percentage {
        validate_percentage(percentage)?;
    }
    let timeout = parse_timeout(&args.timeout)?;

    // Validate package paths before mutating Partner Center state.
    let mut entries = Vec::with_capacity(args.packages.len());
    let mut file_names = Vec::with_capacity(args.packages.len());
    for path in &args.packages {
        let name = validate_package_path(path)?;
        entries.push(ZipEntry {
            archive_name: name.clone(),
            source_path: path.clone(),
        });
        file_names.push(name);
    }

    let mut submission = match args.submission_id.as_deref() {
        Some(id) => context.client.get_submission(&args.app, id).await?,
        None => {
            create_submission_handling_pending(context, &args.app, args.replace_pending, global)
                .await?
        }
    };
    let submission_id = submission.id.clone();

    apply_package_updates(
        &mut submission.application_packages,
        &file_names,
        args.keep_existing_packages,
    );

    if let Some(notes) = args.release_notes.as_deref() {
        for listing in submission.listings.values_mut() {
            listing.base_listing.release_notes = Some(notes.to_string());
        }
    }

    if let Some(percentage) = args.rollout_percentage {
        let delivery = submission
            .package_delivery_options
            .get_or_insert_with(PackageDeliveryOptions::default);
        let rollout = delivery
            .package_rollout
            .get_or_insert_with(PackageRollout::default);
        rollout.is_package_rollout = true;
        rollout.package_rollout_percentage = percentage;
    }

    let updated = context
        .client
        .update_submission(&args.app, &submission_id, &submission)
        .await?;
    let upload_url = updated
        .file_upload_url
        .as_deref()
        .or(submission.file_upload_url.as_deref())
        .filter(|u| !u.trim().is_empty())
        .ok_or_else(|| {
            anyhow!("Partner Center submission `{submission_id}` did not return a fileUploadUrl")
        })?;

    if global.is_verbose() {
        eprintln!(
            "Packing {} package(s) and uploading to Azure Blob Storage...",
            entries.len()
        );
    }
    let zip_file = build_submission_zip(&entries)?;
    upload_zip_to_blob(&context.blob_http, upload_url, zip_file.path(), None).await?;

    let mut final_status = updated
        .status
        .unwrap_or_else(|| "PendingCommit".to_string());
    if args.commit {
        if global.is_verbose() {
            eprintln!("Committing submission {submission_id}...");
        }
        context
            .client
            .commit_submission(&args.app, &submission_id)
            .await?;
        final_status = "CommitStarted".to_string();
        if args.wait {
            let status_resp = wait_for_submission(
                context,
                &args.app,
                &submission_id,
                timeout,
                DEFAULT_POLL_INTERVAL,
                global,
            )
            .await?;
            final_status = status_resp.status;
        }
    }

    let result = UploadResultRow {
        app_id: args.app.clone(),
        submission_id,
        packages: file_names,
        committed: args.commit,
        status: final_status,
    };
    if global.json.is_some() {
        return print_json(&result, global.json.as_deref());
    }
    print_table(
        &["APP_ID", "SUBMISSION_ID", "PACKAGES", "COMMITTED", "STATUS"],
        &[vec![
            result.app_id,
            result.submission_id,
            result.packages.join(", "),
            result.committed.to_string(),
            result.status,
        ]],
    );
    Ok(())
}

async fn commit(
    args: &SubmissionCommitArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    let timeout = parse_timeout(&args.timeout)?;
    context
        .client
        .commit_submission(&args.app, &args.submission_id)
        .await?;
    if args.wait {
        let status_resp = wait_for_submission(
            context,
            &args.app,
            &args.submission_id,
            timeout,
            DEFAULT_POLL_INTERVAL,
            global,
        )
        .await?;
        return print_status(&status_resp, global);
    }
    if global.json.is_some() {
        return print_json(
            &serde_json::json!({
                "appId": args.app,
                "submissionId": args.submission_id,
                "status": "CommitStarted",
            }),
            global.json.as_deref(),
        );
    }
    println!(
        "Committed submission {} for app {}",
        args.submission_id, args.app
    );
    Ok(())
}

async fn status(
    args: &SubmissionStatusArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    let timeout = parse_timeout(&args.timeout)?;
    let status_resp = if args.wait {
        wait_for_submission(
            context,
            &args.app,
            &args.submission_id,
            timeout,
            DEFAULT_POLL_INTERVAL,
            global,
        )
        .await?
    } else {
        context
            .client
            .get_submission_status(&args.app, &args.submission_id)
            .await?
    };
    print_status(&status_resp, global)
}

pub async fn resolve_submission_id(
    context: &MicrosoftStoreContext,
    app_id: &str,
    explicit: Option<&str>,
    prefer_pending: bool,
    prefer_last_published: bool,
) -> Result<String> {
    if let Some(id) = explicit {
        return Ok(id.to_string());
    }
    let app = context.client.get_application(app_id).await?;
    if prefer_pending {
        return app
            .pending_application_submission
            .map(|s| s.id)
            .ok_or_else(|| anyhow!("app `{app_id}` has no pending submission"));
    }
    if prefer_last_published {
        return app
            .last_published_application_submission
            .map(|s| s.id)
            .ok_or_else(|| anyhow!("app `{app_id}` has no published submission"));
    }
    app.pending_application_submission
        .or(app.last_published_application_submission)
        .map(|s| s.id)
        .ok_or_else(|| anyhow!("app `{app_id}` has no pending or published submission"))
}

pub async fn create_submission_handling_pending(
    context: &MicrosoftStoreContext,
    app_id: &str,
    replace_pending: bool,
    global: &GlobalArgs,
) -> Result<AppSubmission> {
    let app = context.client.get_application(app_id).await?;
    if let Some(pending) = app.pending_application_submission {
        if !replace_pending {
            return Err(anyhow!(
                "app `{app_id}` already has a pending submission (`{}`). Pass `--replace-pending` to delete it first, or `--submission-id {}` to reuse it.",
                pending.id,
                pending.id
            ));
        }
        if global.is_verbose() {
            eprintln!("Deleting existing pending submission {}...", pending.id);
        }
        context
            .client
            .delete_submission(app_id, &pending.id)
            .await?;
    }
    context.client.create_submission(app_id).await
}

pub fn apply_package_updates(
    packages: &mut Vec<ApplicationPackage>,
    new_file_names: &[String],
    keep_existing: bool,
) {
    if !keep_existing {
        for pkg in packages.iter_mut() {
            if pkg.file_status != "PendingDelete" {
                pkg.file_status = "PendingDelete".to_string();
            }
        }
    }
    for name in new_file_names {
        packages.push(ApplicationPackage::pending_upload(name.clone()));
    }
}

pub async fn wait_for_submission(
    context: &MicrosoftStoreContext,
    app_id: &str,
    submission_id: &str,
    timeout: Duration,
    poll_interval: Duration,
    global: &GlobalArgs,
) -> Result<SubmissionStatusResponse> {
    let started = Instant::now();
    loop {
        let status = context
            .client
            .get_submission_status(app_id, submission_id)
            .await?;
        if global.is_verbose() {
            eprintln!("Submission {submission_id} status: {}", status.status);
        }
        if status.is_success() {
            return Ok(status);
        }
        if status.is_failure() {
            return Err(anyhow!(
                "Microsoft Store submission `{submission_id}` failed: {}",
                status.error_summary()
            ));
        }
        if started.elapsed() >= timeout {
            return Err(anyhow!(
                "timed out waiting for Microsoft Store submission `{submission_id}` (last status: {})",
                status.status
            ));
        }
        tokio::time::sleep(poll_interval).await;
    }
}

pub fn print_submission(submission: &AppSubmission, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(submission, global.json.as_deref());
    }
    let packages = submission
        .application_packages
        .iter()
        .map(|p| format!("{} ({})", p.file_name, p.file_status))
        .collect::<Vec<_>>()
        .join(", ");
    let locales = submission
        .listings
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    print_table(
        &["FIELD", "VALUE"],
        &[
            vec!["id".to_string(), submission.id.clone()],
            vec![
                "status".to_string(),
                submission.status.clone().unwrap_or_else(|| "-".to_string()),
            ],
            vec![
                "friendlyName".to_string(),
                submission
                    .friendly_name
                    .clone()
                    .unwrap_or_else(|| "-".to_string()),
            ],
            vec![
                "targetPublishMode".to_string(),
                submission
                    .target_publish_mode
                    .clone()
                    .unwrap_or_else(|| "-".to_string()),
            ],
            vec![
                "packages".to_string(),
                if packages.is_empty() {
                    "-".to_string()
                } else {
                    packages
                },
            ],
            vec![
                "listings".to_string(),
                if locales.is_empty() {
                    "-".to_string()
                } else {
                    locales
                },
            ],
        ],
    );
    Ok(())
}

pub fn print_status(status: &SubmissionStatusResponse, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(status, global.json.as_deref());
    }
    let errors = status
        .status_details
        .as_ref()
        .map(|d| d.errors.len())
        .unwrap_or(0);
    let warnings = status
        .status_details
        .as_ref()
        .map(|d| d.warnings.len())
        .unwrap_or(0);
    print_table(
        &["SUBMISSION_ID", "STATUS", "ERRORS", "WARNINGS"],
        &[vec![
            if status.id.is_empty() {
                "-".to_string()
            } else {
                status.id.clone()
            },
            status.status.clone(),
            errors.to_string(),
            warnings.to_string(),
        ]],
    );
    if let Some(details) = &status.status_details {
        for err in &details.errors {
            eprintln!("error [{}]: {}", err.code, err.details);
        }
        for warn in &details.warnings {
            eprintln!("warning [{}]: {}", warn.code, warn.details);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_or_keeps_existing_packages() {
        let mut existing = vec![ApplicationPackage {
            file_name: "old.msix".to_string(),
            file_status: "Uploaded".to_string(),
            ..Default::default()
        }];
        apply_package_updates(&mut existing, &["new.msix".to_string()], false);
        assert_eq!(existing.len(), 2);
        assert_eq!(existing[0].file_status, "PendingDelete");
        assert_eq!(existing[1].file_name, "new.msix");
        assert_eq!(existing[1].file_status, "PendingUpload");

        let mut kept = vec![ApplicationPackage {
            file_name: "x64.msix".to_string(),
            file_status: "Uploaded".to_string(),
            ..Default::default()
        }];
        apply_package_updates(&mut kept, &["arm64.msix".to_string()], true);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].file_status, "Uploaded");
        assert_eq!(kept[1].file_name, "arm64.msix");
        assert_eq!(kept[1].file_status, "PendingUpload");
    }
}
