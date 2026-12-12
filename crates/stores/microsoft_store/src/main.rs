use anyhow::Result;
use clap::Parser;
use fastforge_microsoft_store::cli::{self, MicrosoftStoreArgs};

#[derive(Parser)]
#[command(name = "fastforge_microsoft_store")]
#[command(about = "Microsoft Store (Partner Center) command line tool.")]
#[command(version = env!("CARGO_PKG_VERSION"))]
struct Cli {
    #[command(flatten)]
    command: MicrosoftStoreArgs,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    cli::execute(&cli.command).await
}
