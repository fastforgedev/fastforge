use crate::cli::GlobalArgs;
use crate::{MicrosoftStoreContext, print_json, print_table};
use anyhow::Result;
use clap::{Args, Subcommand};
use serde::Serialize;

#[derive(Args, Debug)]
pub struct AppArgs {
    #[command(subcommand)]
    pub command: AppCommand,
}

#[derive(Subcommand, Debug)]
pub enum AppCommand {
    #[command(about = "List applications registered in Partner Center")]
    List,
    #[command(about = "View details for a Microsoft Store application")]
    View(AppViewArgs),
}

#[derive(Args, Debug)]
pub struct AppViewArgs {
    #[arg(value_name = "APP_ID")]
    pub app_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppRow {
    id: String,
    primary_name: String,
    package_family_name: String,
    last_published_submission: String,
    pending_submission: String,
}

pub async fn execute(args: &AppArgs, global: &GlobalArgs) -> Result<()> {
    let context = MicrosoftStoreContext::from_env().await?;
    execute_with_context(args, global, &context).await
}

pub async fn execute_with_context(
    args: &AppArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    match &args.command {
        AppCommand::List => list(global, context).await,
        AppCommand::View(view_args) => view(view_args, global, context).await,
    }
}

async fn list(global: &GlobalArgs, context: &MicrosoftStoreContext) -> Result<()> {
    if global.is_verbose() {
        eprintln!("Fetching Microsoft Store applications...");
    }
    let apps = context.client.list_applications(global.limit).await?;
    if global.json.is_some() {
        return print_json(&apps, global.json.as_deref());
    }
    let rows = apps
        .iter()
        .map(|app| {
            vec![
                app.id.clone(),
                app.primary_name.clone().unwrap_or_else(|| "-".to_string()),
                app.package_family_name
                    .clone()
                    .unwrap_or_else(|| "-".to_string()),
                app.last_published_application_submission
                    .as_ref()
                    .map(|s| s.id.clone())
                    .unwrap_or_else(|| "-".to_string()),
                app.pending_application_submission
                    .as_ref()
                    .map(|s| s.id.clone())
                    .unwrap_or_else(|| "-".to_string()),
            ]
        })
        .collect::<Vec<_>>();
    print_table(
        &[
            "APP_ID",
            "NAME",
            "PACKAGE_FAMILY_NAME",
            "LAST_PUBLISHED",
            "PENDING",
        ],
        &rows,
    );
    Ok(())
}

async fn view(
    args: &AppViewArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    if global.is_verbose() {
        eprintln!("Fetching Microsoft Store application {}...", args.app_id);
    }
    let app = context.client.get_application(&args.app_id).await?;
    if global.json.is_some() {
        return print_json(&app, global.json.as_deref());
    }
    let row = AppRow {
        id: app.id,
        primary_name: app.primary_name.unwrap_or_else(|| "-".to_string()),
        package_family_name: app.package_family_name.unwrap_or_else(|| "-".to_string()),
        last_published_submission: app
            .last_published_application_submission
            .map(|s| s.id)
            .unwrap_or_else(|| "-".to_string()),
        pending_submission: app
            .pending_application_submission
            .map(|s| s.id)
            .unwrap_or_else(|| "-".to_string()),
    };
    print_table(
        &["FIELD", "VALUE"],
        &[
            vec!["id".to_string(), row.id],
            vec!["primaryName".to_string(), row.primary_name],
            vec!["packageFamilyName".to_string(), row.package_family_name],
            vec![
                "lastPublishedSubmission".to_string(),
                row.last_published_submission,
            ],
            vec!["pendingSubmission".to_string(), row.pending_submission],
        ],
    );
    Ok(())
}
