pub mod commands;

use anyhow::Result;
use clap::{Args, Subcommand};

pub use commands::api::ApiArgs;
pub use commands::app::AppArgs;
pub use commands::catalog::{CatalogArgs, CatalogCommand};
pub use commands::flight::FlightArgs;
pub use commands::rollout::RolloutArgs;
pub use commands::submission::SubmissionArgs;

#[derive(Args, Debug)]
pub struct MicrosoftStoreArgs {
    #[command(flatten)]
    pub global: GlobalArgs,

    #[command(subcommand)]
    pub command: MicrosoftStoreCommand,
}

#[derive(Subcommand, Debug)]
pub enum MicrosoftStoreCommand {
    #[command(about = "List and inspect Microsoft Store applications")]
    App(AppArgs),
    #[command(about = "Create, upload, commit, and track app submissions")]
    Submission(SubmissionArgs),
    #[command(about = "Manage gradual package rollout for a submission")]
    Rollout(RolloutArgs),
    #[command(about = "Manage package flights and flight submissions")]
    Flight(FlightArgs),
    #[command(about = "Manage store listings and images (catalog)")]
    Catalog(CatalogArgs),
    #[command(about = "Call raw Partner Center Submission API endpoints")]
    Api(ApiArgs),
}

pub async fn execute(root: &MicrosoftStoreArgs) -> Result<()> {
    crate::output::configure_output(root.global.verbose, root.global.debug, root.global.no_color);
    match &root.command {
        MicrosoftStoreCommand::App(args) => commands::app::execute(args, &root.global).await,
        MicrosoftStoreCommand::Submission(args) => {
            commands::submission::execute(args, &root.global).await
        }
        MicrosoftStoreCommand::Rollout(args) => {
            commands::rollout::execute(args, &root.global).await
        }
        MicrosoftStoreCommand::Flight(args) => commands::flight::execute(args, &root.global).await,
        MicrosoftStoreCommand::Catalog(args) => {
            commands::catalog::execute(args, &root.global).await
        }
        MicrosoftStoreCommand::Api(args) => commands::api::execute(args, &root.global).await,
    }
}

#[derive(Args, Debug, Clone, Default)]
pub struct GlobalArgs {
    #[arg(long = "json", value_name = "FIELDS", global = true)]
    pub json: Option<String>,
    #[arg(long = "limit", global = true)]
    pub limit: Option<usize>,
    #[arg(long = "verbose", default_value_t = false, global = true)]
    pub verbose: bool,
    #[arg(long = "debug", default_value_t = false, global = true)]
    pub debug: bool,
    #[arg(long = "no-color", default_value_t = false, global = true)]
    pub no_color: bool,
}

impl GlobalArgs {
    pub fn is_verbose(&self) -> bool {
        self.verbose || self.debug
    }
}
