use clap::{Parser, Subcommand, ValueEnum};

mod cli;
mod config;
mod utils;

use cli::{
    AnalyzeArgs, ArtifactArgs, BuildArgs, DoctorArgs, InitArgs, PackageArgs, PublishArgs,
    ReleaseArgs, StoreArgs, StudioArgs, UpgradeArgs, VersionCheckArgs, WorkflowArgs,
};
use fastforge_app_gallery_connect::cli::AppGalleryConnectArgs;
use fastforge_app_store_connect::cli::AppStoreConnectArgs;
use fastforge_google_play_console::cli::GooglePlayConsoleArgs;
use fastforge_microsoft_store::cli::MicrosoftStoreArgs;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum OutputFormatArg {
    Text,
    Json,
}

#[derive(Parser)]
#[command(name = "fastforge")]
#[command(about = "Package and publish your apps with ease.")]
#[command(version = env!("FASTFORGE_BUILD_VERSION"))]
struct Cli {
    /// Check for updates when this command runs (default: on).
    #[arg(
        long = "version-check",
        global = true,
        overrides_with = "no_version_check"
    )]
    version_check: bool,
    /// Do not check for updates when this command runs.
    #[arg(
        long = "no-version-check",
        global = true,
        overrides_with = "version_check"
    )]
    no_version_check: bool,
    /// Output format for commands supporting structured output (`text` or `json`).
    #[arg(long = "output-format", value_enum, global = true)]
    output_format: Option<OutputFormatArg>,
    #[command(subcommand)]
    command: Commands,
}

impl Cli {
    fn json_mode(&self) -> bool {
        if self.output_format == Some(OutputFormatArg::Json) {
            return true;
        }
        match &self.command {
            Commands::Build(args) => args.json,
            Commands::Package(args) => args.json,
            Commands::Publish(args) => args.json,
            Commands::Workflow(args) => args.json,
            _ => false,
        }
    }
}

#[derive(Subcommand)]
enum Commands {
    #[command(about = "Analyze your project")]
    Analyze(AnalyzeArgs),
    #[command(about = "Upload and download build artifacts via S3-compatible storage")]
    Artifact(ArtifactArgs),
    #[command(about = "Build your project")]
    Build(BuildArgs),
    #[command(about = "Check environment and toolchain readiness")]
    Doctor(DoctorArgs),
    #[command(about = "Initialize .fastforge configuration and workflow files")]
    Init(InitArgs),
    #[command(
        about = "Package an application for distribution",
        long_about = "Package an application for distribution.\n\n\
                      Use --input-dir for a prebuilt Windows or Linux application.\n\
                      Flutter build options are described in the 'flutter build' documentation."
    )]
    Package(Box<PackageArgs>),
    #[command(
        about = "Publish built application artifacts to distribution platforms",
        long_about = "Publish built application artifacts to distribution platforms\n\n\
                      This command uploads your application bundle to specified target providers\n\
                      Use --targets to specify one or more distribution platforms"
    )]
    Publish(Box<PublishArgs>),
    #[command(about = "Release the current application")]
    Release(ReleaseArgs),
    #[command(about = "Manage distribution store configuration")]
    Store(StoreArgs),
    #[command(about = "Start the local Fastforge Studio API server and open the web UI")]
    Studio(StudioArgs),
    #[command(about = "Update Fastforge to the latest version.")]
    Upgrade(UpgradeArgs),
    #[command(
        name = "version-check",
        about = "Check for a newer version of fastforge"
    )]
    VersionCheck(VersionCheckArgs),
    #[command(about = "Execute workflows locally")]
    Workflow(WorkflowArgs),
    #[command(name = "appstore", about = "Use App Store Connect")]
    AppStore(AppStoreConnectArgs),
    #[command(name = "appgallery", about = "Use Huawei AppGallery Connect")]
    AppGallery(AppGalleryConnectArgs),
    #[command(name = "googleplay", about = "Use Google Play Console")]
    GooglePlay(GooglePlayConsoleArgs),
    #[command(name = "msstore", about = "Use Microsoft Store (Partner Center)")]
    MsStore(MicrosoftStoreArgs),
}

/// Prints the rename notice when the binary is invoked under the legacy
/// `flutter_distributor` name (mirrors the Dart CLI's banner).
fn print_rename_notice_if_needed() {
    let invoked_as = std::env::args()
        .next()
        .map(std::path::PathBuf::from)
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .unwrap_or_default();
    if invoked_as.starts_with("flutter_distributor") {
        eprintln!(
            "\x1b[1;33m╔════════════════════════════════════════════════════════════════════════════╗\n\
             ║ Important Notice: flutter_distributor has been renamed to fastforge.       ║\n\
             ║ You can continue to use flutter_distributor, but we recommend migrating to ║\n\
             ║ fastforge for the latest features and updates.                             ║\n\
             ║                                                                            ║\n\
             ║ Please visit https://fastforge.dev for more information.                   ║\n\
             ╚════════════════════════════════════════════════════════════════════════════╝\x1b[0m\n"
        );
    }
}

/// Prints a one-line notice when the binary was not produced by the GitHub
/// Actions release pipeline, i.e. it was built/installed locally from source.
///
/// `GITHUB_ACTIONS` is set in every GitHub Actions step and captured here at
/// compile time, so official (Actions-built) binaries stay silent.
fn print_local_build_notice_if_needed() {
    if option_env!("GITHUB_ACTIONS").is_none() {
        eprintln!(
            "\x1b[1;30;43m ⚠ UNOFFICIAL BUILD \x1b[0m \x1b[1;33mbuilt locally; official releases: https://fastforge.dev\x1b[0m\n"
        );
    }
}

/// Routes `log`/`tracing` records to stderr. Quiet by default (warnings and
/// errors); set `RUST_LOG=info` (or `debug`) for more detail.
fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .without_time()
        .try_init();
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_logging();
    print_rename_notice_if_needed();
    print_local_build_notice_if_needed();
    let cli = Cli::parse();

    let json_mode = cli.json_mode();
    fastforge_core::set_json_output_enabled(json_mode);

    // Mirrors the Dart CLI's `--[no-]version-check` (default on). The
    // `upgrade` / `version-check` commands perform their own check.
    let checks_itself = matches!(
        cli.command,
        Commands::Upgrade(_) | Commands::VersionCheck(_)
    );
    if !cli.no_version_check && !checks_itself && !json_mode {
        cli::version_check::run_startup_check().await;
    }

    match &cli.command {
        Commands::Analyze(args) => {
            cli::analyze::execute(args).await?;
        }
        Commands::Artifact(args) => {
            cli::artifact::execute(args).await?;
        }
        Commands::Build(args) => {
            cli::build::execute(args, json_mode).await?;
        }
        Commands::Doctor(args) => {
            cli::doctor::execute(args).await?;
        }
        Commands::Init(args) => {
            cli::init::execute(args).await?;
        }
        Commands::Package(args) => {
            cli::package::execute(args, json_mode).await?;
        }
        Commands::Publish(args) => {
            cli::publish::execute(args, json_mode).await?;
        }
        Commands::Release(args) => {
            cli::release::execute(args).await?;
        }
        Commands::Store(args) => {
            cli::store::execute(args).await?;
        }
        Commands::Studio(args) => {
            cli::studio::execute(args).await?;
        }
        Commands::Upgrade(args) => {
            cli::upgrade::execute(args).await?;
        }
        Commands::VersionCheck(args) => {
            cli::version_check::execute(args).await?;
        }
        Commands::Workflow(args) => {
            cli::workflow::execute(args, json_mode).await?;
        }
        Commands::AppStore(args) => {
            fastforge_app_store_connect::cli::execute(args).await?;
        }
        Commands::AppGallery(args) => {
            fastforge_app_gallery_connect::cli::execute(args).await?;
        }
        Commands::GooglePlay(args) => {
            fastforge_google_play_console::cli::execute(args).await?;
        }
        Commands::MsStore(args) => {
            fastforge_microsoft_store::cli::execute(args).await?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_has_no_flag_conflicts() {
        Cli::command().debug_assert();
    }

    #[test]
    fn unified_json_and_output_format_flags_parse() {
        let cli = Cli::try_parse_from(["fastforge", "package", "--targets", "zip", "--json"])
            .expect("package --json should parse");
        assert!(cli.json_mode());

        let cli = Cli::try_parse_from([
            "fastforge",
            "--output-format",
            "json",
            "build",
            "--platform",
            "linux",
        ])
        .expect("--output-format json build should parse");
        assert!(cli.json_mode());

        let cli = Cli::try_parse_from([
            "fastforge",
            "publish",
            "--path",
            "app.zip",
            "--targets",
            "github",
            "--output-format",
            "json",
        ])
        .expect("publish --output-format json should parse");
        assert!(cli.json_mode());

        let cli = Cli::try_parse_from(["fastforge", "workflow", "list", "--json"])
            .expect("workflow list --json should parse");
        assert!(cli.json_mode());

        let cli = Cli::try_parse_from(["fastforge", "workflow", "--json", "validate", "ci.yml"])
            .expect("workflow --json validate should parse");
        assert!(cli.json_mode());

        let cli = Cli::try_parse_from(["fastforge", "appstore", "--json", "id", "app", "list"])
            .expect("appstore --json <FIELDS> should continue to parse without conflict");
        assert!(!cli.json_mode());
    }
}
