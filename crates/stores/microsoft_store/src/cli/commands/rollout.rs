use crate::cli::GlobalArgs;
use crate::{MicrosoftStoreContext, PackageRollout, print_json, print_table};
use anyhow::{Result, anyhow};
use clap::{Args, Subcommand};

#[derive(Args, Debug)]
pub struct RolloutArgs {
    #[command(subcommand)]
    pub command: RolloutCommand,
}

#[derive(Subcommand, Debug)]
pub enum RolloutCommand {
    #[command(about = "Update the gradual package rollout percentage")]
    Update(RolloutUpdateArgs),
    #[command(about = "Halt an in-progress gradual package rollout")]
    Halt(RolloutTargetArgs),
    #[command(about = "Finalize a gradual package rollout to 100% of users")]
    Finalize(RolloutTargetArgs),
}

#[derive(Args, Debug)]
pub struct RolloutUpdateArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(value_name = "SUBMISSION_ID")]
    pub submission_id: String,
    #[arg(long = "percentage")]
    pub percentage: f64,
}

#[derive(Args, Debug)]
pub struct RolloutTargetArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(value_name = "SUBMISSION_ID")]
    pub submission_id: String,
}

pub async fn execute(args: &RolloutArgs, global: &GlobalArgs) -> Result<()> {
    let context = MicrosoftStoreContext::from_env().await?;
    execute_with_context(args, global, &context).await
}

pub async fn execute_with_context(
    args: &RolloutArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    let rollout = match &args.command {
        RolloutCommand::Update(update) => {
            validate_percentage(update.percentage)?;
            if global.is_verbose() {
                eprintln!(
                    "Updating package rollout for submission {} to {}%...",
                    update.submission_id, update.percentage
                );
            }
            context
                .client
                .update_package_rollout_percentage(
                    &update.app,
                    &update.submission_id,
                    update.percentage,
                )
                .await?
        }
        RolloutCommand::Halt(target) => {
            if global.is_verbose() {
                eprintln!(
                    "Halting package rollout for submission {}...",
                    target.submission_id
                );
            }
            context
                .client
                .halt_package_rollout(&target.app, &target.submission_id)
                .await?
        }
        RolloutCommand::Finalize(target) => {
            if global.is_verbose() {
                eprintln!(
                    "Finalizing package rollout for submission {}...",
                    target.submission_id
                );
            }
            context
                .client
                .finalize_package_rollout(&target.app, &target.submission_id)
                .await?
        }
    };

    print_rollout(&rollout, global)
}

pub fn validate_percentage(percentage: f64) -> Result<()> {
    if !percentage.is_finite() || !(0.0..=100.0).contains(&percentage) {
        return Err(anyhow!(
            "rollout percentage must be between 0 and 100, got {percentage}"
        ));
    }
    Ok(())
}

fn print_rollout(rollout: &PackageRollout, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(rollout, global.json.as_deref());
    }
    print_table(
        &["ENABLED", "PERCENTAGE", "STATUS", "FALLBACK_SUBMISSION"],
        &[vec![
            rollout.is_package_rollout.to_string(),
            format!("{:.1}%", rollout.package_rollout_percentage),
            rollout
                .package_rollout_status
                .clone()
                .unwrap_or_else(|| "-".to_string()),
            rollout
                .fallback_submission_id
                .clone()
                .unwrap_or_else(|| "-".to_string()),
        ]],
    );
    Ok(())
}
