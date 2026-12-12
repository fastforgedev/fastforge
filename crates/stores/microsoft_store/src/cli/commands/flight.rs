use crate::cli::GlobalArgs;
use crate::cli::commands::submission::{apply_package_updates, print_status};
use crate::types::{
    CreateFlightRequest, Flight, FlightSubmission, SubmissionStatusResponse, parse_timeout,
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
pub struct FlightArgs {
    #[command(subcommand)]
    pub command: FlightCommand,
}

#[derive(Subcommand, Debug)]
pub enum FlightCommand {
    #[command(about = "List package flights for an app")]
    List(FlightListArgs),
    #[command(about = "View details of a package flight")]
    View(FlightViewArgs),
    #[command(about = "Create a new package flight")]
    Create(FlightCreateArgs),
    #[command(about = "Delete a package flight")]
    Delete(FlightDeleteArgs),
    #[command(about = "Manage submissions within a package flight")]
    Submission(FlightSubmissionArgs),
}

#[derive(Args, Debug)]
pub struct FlightListArgs {
    #[arg(long = "app")]
    pub app: String,
}

#[derive(Args, Debug)]
pub struct FlightViewArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(value_name = "FLIGHT_ID")]
    pub flight_id: String,
}

#[derive(Args, Debug)]
pub struct FlightCreateArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "friendly-name")]
    pub friendly_name: String,
    #[arg(long = "group-id", num_args = 1..)]
    pub group_ids: Vec<String>,
    #[arg(long = "rank-higher-than")]
    pub rank_higher_than: Option<String>,
}

#[derive(Args, Debug)]
pub struct FlightDeleteArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(value_name = "FLIGHT_ID")]
    pub flight_id: String,
}

#[derive(Args, Debug)]
pub struct FlightSubmissionArgs {
    #[command(subcommand)]
    pub command: FlightSubmissionCommand,
}

#[derive(Subcommand, Debug)]
pub enum FlightSubmissionCommand {
    #[command(about = "View a flight submission")]
    View(FlightSubmissionViewArgs),
    #[command(about = "Create a draft flight submission")]
    Create(FlightSubmissionCreateArgs),
    #[command(about = "Delete an uncommitted flight submission")]
    Delete(FlightSubmissionDeleteArgs),
    #[command(about = "Upload package(s) into a flight submission")]
    Upload(FlightSubmissionUploadArgs),
    #[command(about = "Commit a draft flight submission")]
    Commit(FlightSubmissionCommitArgs),
    #[command(about = "Check or poll a flight submission's status")]
    Status(FlightSubmissionStatusArgs),
}

#[derive(Args, Debug)]
pub struct FlightSubmissionViewArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "flight")]
    pub flight: String,
    #[arg(value_name = "SUBMISSION_ID")]
    pub submission_id: Option<String>,
}

#[derive(Args, Debug)]
pub struct FlightSubmissionCreateArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "flight")]
    pub flight: String,
    #[arg(long = "replace-pending", default_value_t = false)]
    pub replace_pending: bool,
}

#[derive(Args, Debug)]
pub struct FlightSubmissionDeleteArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "flight")]
    pub flight: String,
    #[arg(value_name = "SUBMISSION_ID")]
    pub submission_id: String,
}

#[derive(Args, Debug)]
pub struct FlightSubmissionUploadArgs {
    #[arg(value_name = "PACKAGE", num_args = 1..)]
    pub packages: Vec<PathBuf>,
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "flight")]
    pub flight: String,
    #[arg(long = "submission-id")]
    pub submission_id: Option<String>,
    #[arg(long = "replace-pending", default_value_t = false)]
    pub replace_pending: bool,
    #[arg(long = "keep-existing-packages", default_value_t = false)]
    pub keep_existing_packages: bool,
    #[arg(long = "commit", default_value_t = false)]
    pub commit: bool,
    #[arg(long = "wait", default_value_t = false)]
    pub wait: bool,
    #[arg(long = "timeout", default_value = "30m")]
    pub timeout: String,
}

#[derive(Args, Debug)]
pub struct FlightSubmissionCommitArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "flight")]
    pub flight: String,
    #[arg(value_name = "SUBMISSION_ID")]
    pub submission_id: String,
    #[arg(long = "wait", default_value_t = false)]
    pub wait: bool,
    #[arg(long = "timeout", default_value = "30m")]
    pub timeout: String,
}

#[derive(Args, Debug)]
pub struct FlightSubmissionStatusArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "flight")]
    pub flight: String,
    #[arg(value_name = "SUBMISSION_ID")]
    pub submission_id: String,
    #[arg(long = "wait", default_value_t = false)]
    pub wait: bool,
    #[arg(long = "timeout", default_value = "30m")]
    pub timeout: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FlightUploadRow {
    app_id: String,
    flight_id: String,
    submission_id: String,
    packages: Vec<String>,
    committed: bool,
    status: String,
}

pub async fn execute(args: &FlightArgs, global: &GlobalArgs) -> Result<()> {
    let context = MicrosoftStoreContext::from_env().await?;
    execute_with_context(args, global, &context).await
}

pub async fn execute_with_context(
    args: &FlightArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    match &args.command {
        FlightCommand::List(list_args) => list_flights(list_args, global, context).await,
        FlightCommand::View(view_args) => view_flight(view_args, global, context).await,
        FlightCommand::Create(create_args) => create_flight(create_args, global, context).await,
        FlightCommand::Delete(delete_args) => delete_flight(delete_args, global, context).await,
        FlightCommand::Submission(sub_args) => {
            execute_flight_submission(sub_args, global, context).await
        }
    }
}

async fn list_flights(
    args: &FlightListArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    let flights = context.client.list_flights(&args.app, global.limit).await?;
    if global.json.is_some() {
        return print_json(&flights, global.json.as_deref());
    }
    let rows = flights
        .iter()
        .map(|flight| {
            vec![
                flight.flight_id.clone(),
                flight.friendly_name.clone(),
                flight.group_ids.join(", "),
                flight
                    .last_published_flight_submission
                    .as_ref()
                    .map(|s| s.id.clone())
                    .unwrap_or_else(|| "-".to_string()),
                flight
                    .pending_flight_submission
                    .as_ref()
                    .map(|s| s.id.clone())
                    .unwrap_or_else(|| "-".to_string()),
            ]
        })
        .collect::<Vec<_>>();
    print_table(
        &[
            "FLIGHT_ID",
            "NAME",
            "GROUP_IDS",
            "LAST_PUBLISHED",
            "PENDING",
        ],
        &rows,
    );
    Ok(())
}

async fn view_flight(
    args: &FlightViewArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    let flight = context
        .client
        .get_flight(&args.app, &args.flight_id)
        .await?;
    print_flight(&flight, global)
}

async fn create_flight(
    args: &FlightCreateArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    if args.group_ids.is_empty() {
        return Err(anyhow!("at least one --group-id is required"));
    }
    let flight = context
        .client
        .create_flight(
            &args.app,
            &CreateFlightRequest {
                friendly_name: args.friendly_name.clone(),
                group_ids: args.group_ids.clone(),
                rank_higher_than: args.rank_higher_than.clone(),
            },
        )
        .await?;
    print_flight(&flight, global)
}

async fn delete_flight(
    args: &FlightDeleteArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    context
        .client
        .delete_flight(&args.app, &args.flight_id)
        .await?;
    if global.json.is_some() {
        return print_json(
            &serde_json::json!({
                "appId": args.app,
                "flightId": args.flight_id,
                "deleted": true,
            }),
            global.json.as_deref(),
        );
    }
    println!("Deleted flight {} for app {}", args.flight_id, args.app);
    Ok(())
}

async fn execute_flight_submission(
    args: &FlightSubmissionArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    match &args.command {
        FlightSubmissionCommand::View(view_args) => {
            let sub_id = match view_args.submission_id.as_deref() {
                Some(id) => id.to_string(),
                None => {
                    let flight = context
                        .client
                        .get_flight(&view_args.app, &view_args.flight)
                        .await?;
                    flight
                        .pending_flight_submission
                        .or(flight.last_published_flight_submission)
                        .map(|s| s.id)
                        .ok_or_else(|| {
                            anyhow!(
                                "flight `{}` has no pending or published submission",
                                view_args.flight
                            )
                        })?
                }
            };
            let submission = context
                .client
                .get_flight_submission(&view_args.app, &view_args.flight, &sub_id)
                .await?;
            print_flight_submission(&submission, global)
        }
        FlightSubmissionCommand::Create(create_args) => {
            let submission = create_flight_submission_handling_pending(
                context,
                &create_args.app,
                &create_args.flight,
                create_args.replace_pending,
                global,
            )
            .await?;
            print_flight_submission(&submission, global)
        }
        FlightSubmissionCommand::Delete(delete_args) => {
            context
                .client
                .delete_flight_submission(
                    &delete_args.app,
                    &delete_args.flight,
                    &delete_args.submission_id,
                )
                .await?;
            if global.json.is_some() {
                return print_json(
                    &serde_json::json!({
                        "appId": delete_args.app,
                        "flightId": delete_args.flight,
                        "submissionId": delete_args.submission_id,
                        "deleted": true,
                    }),
                    global.json.as_deref(),
                );
            }
            println!(
                "Deleted flight submission {} for flight {}",
                delete_args.submission_id, delete_args.flight
            );
            Ok(())
        }
        FlightSubmissionCommand::Upload(upload_args) => {
            upload_flight_submission(upload_args, global, context).await
        }
        FlightSubmissionCommand::Commit(commit_args) => {
            let timeout = parse_timeout(&commit_args.timeout)?;
            context
                .client
                .commit_flight_submission(
                    &commit_args.app,
                    &commit_args.flight,
                    &commit_args.submission_id,
                )
                .await?;
            if commit_args.wait {
                let status = wait_for_flight_submission(
                    context,
                    &commit_args.app,
                    &commit_args.flight,
                    &commit_args.submission_id,
                    timeout,
                    DEFAULT_POLL_INTERVAL,
                    global,
                )
                .await?;
                return print_status(&status, global);
            }
            if global.json.is_some() {
                return print_json(
                    &serde_json::json!({
                        "appId": commit_args.app,
                        "flightId": commit_args.flight,
                        "submissionId": commit_args.submission_id,
                        "status": "CommitStarted",
                    }),
                    global.json.as_deref(),
                );
            }
            println!(
                "Committed flight submission {} for flight {}",
                commit_args.submission_id, commit_args.flight
            );
            Ok(())
        }
        FlightSubmissionCommand::Status(status_args) => {
            let timeout = parse_timeout(&status_args.timeout)?;
            let status = if status_args.wait {
                wait_for_flight_submission(
                    context,
                    &status_args.app,
                    &status_args.flight,
                    &status_args.submission_id,
                    timeout,
                    DEFAULT_POLL_INTERVAL,
                    global,
                )
                .await?
            } else {
                context
                    .client
                    .get_flight_submission_status(
                        &status_args.app,
                        &status_args.flight,
                        &status_args.submission_id,
                    )
                    .await?
            };
            print_status(&status, global)
        }
    }
}

async fn upload_flight_submission(
    args: &FlightSubmissionUploadArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    if args.packages.is_empty() {
        return Err(anyhow!("at least one package path is required"));
    }
    let timeout = parse_timeout(&args.timeout)?;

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
        Some(id) => {
            context
                .client
                .get_flight_submission(&args.app, &args.flight, id)
                .await?
        }
        None => {
            create_flight_submission_handling_pending(
                context,
                &args.app,
                &args.flight,
                args.replace_pending,
                global,
            )
            .await?
        }
    };
    let submission_id = submission.id.clone();

    apply_package_updates(
        &mut submission.flight_packages,
        &file_names,
        args.keep_existing_packages,
    );

    let updated = context
        .client
        .update_flight_submission(&args.app, &args.flight, &submission_id, &submission)
        .await?;
    let upload_url = updated
        .file_upload_url
        .as_deref()
        .or(submission.file_upload_url.as_deref())
        .filter(|u| !u.trim().is_empty())
        .ok_or_else(|| {
            anyhow!("Partner Center flight submission `{submission_id}` missing fileUploadUrl")
        })?;

    let zip_file = build_submission_zip(&entries)?;
    upload_zip_to_blob(&context.blob_http, upload_url, zip_file.path(), None).await?;

    let mut final_status = updated
        .status
        .unwrap_or_else(|| "PendingCommit".to_string());
    if args.commit {
        context
            .client
            .commit_flight_submission(&args.app, &args.flight, &submission_id)
            .await?;
        final_status = "CommitStarted".to_string();
        if args.wait {
            let status = wait_for_flight_submission(
                context,
                &args.app,
                &args.flight,
                &submission_id,
                timeout,
                DEFAULT_POLL_INTERVAL,
                global,
            )
            .await?;
            final_status = status.status;
        }
    }

    let row = FlightUploadRow {
        app_id: args.app.clone(),
        flight_id: args.flight.clone(),
        submission_id,
        packages: file_names,
        committed: args.commit,
        status: final_status,
    };
    if global.json.is_some() {
        return print_json(&row, global.json.as_deref());
    }
    print_table(
        &[
            "APP_ID",
            "FLIGHT_ID",
            "SUBMISSION_ID",
            "PACKAGES",
            "COMMITTED",
            "STATUS",
        ],
        &[vec![
            row.app_id,
            row.flight_id,
            row.submission_id,
            row.packages.join(", "),
            row.committed.to_string(),
            row.status,
        ]],
    );
    Ok(())
}

async fn create_flight_submission_handling_pending(
    context: &MicrosoftStoreContext,
    app_id: &str,
    flight_id: &str,
    replace_pending: bool,
    global: &GlobalArgs,
) -> Result<FlightSubmission> {
    let flight = context.client.get_flight(app_id, flight_id).await?;
    if let Some(pending) = flight.pending_flight_submission {
        if !replace_pending {
            return Err(anyhow!(
                "flight `{flight_id}` already has a pending submission (`{}`). Pass `--replace-pending` to delete it first, or `--submission-id {}` to reuse it.",
                pending.id,
                pending.id
            ));
        }
        if global.is_verbose() {
            eprintln!(
                "Deleting existing pending flight submission {}...",
                pending.id
            );
        }
        context
            .client
            .delete_flight_submission(app_id, flight_id, &pending.id)
            .await?;
    }
    context
        .client
        .create_flight_submission(app_id, flight_id)
        .await
}

async fn wait_for_flight_submission(
    context: &MicrosoftStoreContext,
    app_id: &str,
    flight_id: &str,
    submission_id: &str,
    timeout: Duration,
    poll_interval: Duration,
    global: &GlobalArgs,
) -> Result<SubmissionStatusResponse> {
    let started = Instant::now();
    loop {
        let status = context
            .client
            .get_flight_submission_status(app_id, flight_id, submission_id)
            .await?;
        if global.is_verbose() {
            eprintln!(
                "Flight submission {submission_id} status: {}",
                status.status
            );
        }
        if status.is_success() {
            return Ok(status);
        }
        if status.is_failure() {
            return Err(anyhow!(
                "Microsoft Store flight submission `{submission_id}` failed: {}",
                status.error_summary()
            ));
        }
        if started.elapsed() >= timeout {
            return Err(anyhow!(
                "timed out waiting for flight submission `{submission_id}` (last status: {})",
                status.status
            ));
        }
        tokio::time::sleep(poll_interval).await;
    }
}

fn print_flight(flight: &Flight, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(flight, global.json.as_deref());
    }
    print_table(
        &["FIELD", "VALUE"],
        &[
            vec!["flightId".to_string(), flight.flight_id.clone()],
            vec!["friendlyName".to_string(), flight.friendly_name.clone()],
            vec!["groupIds".to_string(), flight.group_ids.join(", ")],
            vec![
                "lastPublishedSubmission".to_string(),
                flight
                    .last_published_flight_submission
                    .as_ref()
                    .map(|s| s.id.clone())
                    .unwrap_or_else(|| "-".to_string()),
            ],
            vec![
                "pendingSubmission".to_string(),
                flight
                    .pending_flight_submission
                    .as_ref()
                    .map(|s| s.id.clone())
                    .unwrap_or_else(|| "-".to_string()),
            ],
        ],
    );
    Ok(())
}

fn print_flight_submission(submission: &FlightSubmission, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(submission, global.json.as_deref());
    }
    let packages = submission
        .flight_packages
        .iter()
        .map(|p| format!("{} ({})", p.file_name, p.file_status))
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
                "packages".to_string(),
                if packages.is_empty() {
                    "-".to_string()
                } else {
                    packages
                },
            ],
        ],
    );
    Ok(())
}
