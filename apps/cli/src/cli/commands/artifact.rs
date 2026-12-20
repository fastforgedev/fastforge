use anyhow::{Context, Result, anyhow};
use clap::{Args, Subcommand, ValueEnum};
use fastforge_engine::artifact::{
    DownloadOptions, IfNoFilesFound, UploadOptions, download_artifact, resolve_scope,
    upload_artifact,
};
use fastforge_engine::s3::{S3Client, S3Config};
use std::path::PathBuf;

/// Upload and download build artifacts using S3-compatible object storage.
#[derive(Args)]
pub struct ArtifactArgs {
    #[command(subcommand)]
    pub command: ArtifactCommand,
}

#[derive(Subcommand)]
pub enum ArtifactCommand {
    /// Package files into a zip archive and upload them as an artifact to S3
    Upload(ArtifactUploadArgs),
    /// Download and extract one or more artifacts from S3
    Download(ArtifactDownloadArgs),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum IfNoFilesFoundArg {
    Warn,
    Error,
    Ignore,
}

impl From<IfNoFilesFoundArg> for IfNoFilesFound {
    fn from(value: IfNoFilesFoundArg) -> Self {
        match value {
            IfNoFilesFoundArg::Warn => IfNoFilesFound::Warn,
            IfNoFilesFoundArg::Error => IfNoFilesFound::Error,
            IfNoFilesFoundArg::Ignore => IfNoFilesFound::Ignore,
        }
    }
}

#[derive(Args)]
pub struct ArtifactUploadArgs {
    /// Name of the artifact to upload.
    #[arg(long = "name", default_value = "artifact")]
    pub name: String,

    /// File, directory, glob pattern, or `!` exclusion pattern (repeatable, supports multi-line values).
    #[arg(long = "path", value_name = "PATH_OR_GLOB")]
    pub paths: Vec<String>,

    /// Path to a UTF-8 file containing newline-separated paths/globs/exclusions.
    #[arg(long = "path-file", value_name = "FILE")]
    pub path_file: Option<PathBuf>,

    /// Behavior when no files match the provided paths.
    #[arg(long = "if-no-files-found", value_enum, default_value_t = IfNoFilesFoundArg::Warn)]
    pub if_no_files_found: IfNoFilesFoundArg,

    /// Zip compression level (0 = store without compression, 1..=9 = deflate).
    #[arg(
        long = "compression-level",
        default_value_t = 6,
        value_parser = clap::value_parser!(u8).range(0..=9)
    )]
    pub compression_level: u8,

    /// Overwrite an existing artifact with the same name in the same scope.
    #[arg(long = "overwrite", default_value_t = false)]
    pub overwrite: bool,

    /// Include hidden files and directories (entries starting with `.`).
    #[arg(long = "include-hidden-files", default_value_t = false)]
    pub include_hidden_files: bool,

    /// Optional retention hint in days (recorded as object metadata; configure bucket lifecycle for cleanup).
    #[arg(long = "retention-days", value_name = "DAYS")]
    pub retention_days: Option<u32>,

    /// Explicit artifact namespace scope (defaults to FASTFORGE_ARTIFACT_SCOPE or <repository>/<run_id>).
    #[arg(long = "scope", value_name = "SCOPE")]
    pub scope: Option<String>,

    /// Repository (`owner/repo`) used to derive the scope when `--scope` is not provided.
    #[arg(long = "repository", value_name = "OWNER/REPO")]
    pub repository: Option<String>,

    /// Workflow run ID used to derive the scope when `--scope` is not provided.
    #[arg(long = "run-id", value_name = "RUN_ID")]
    pub run_id: Option<String>,

    /// Emit machine-readable JSON to stdout (all diagnostics go to stderr).
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub struct ArtifactDownloadArgs {
    /// Exact name of a single artifact to download.
    #[arg(long = "name", value_name = "NAME")]
    pub name: Option<String>,

    /// Destination directory to extract downloaded artifacts into.
    #[arg(long = "path", value_name = "DEST_DIR", default_value = ".")]
    pub path: PathBuf,

    /// Glob pattern matching multiple artifact names in the scope (e.g. `macos-*`).
    #[arg(long = "pattern", value_name = "GLOB")]
    pub pattern: Option<String>,

    /// Merge multiple downloaded artifacts directly into `--path` instead of `<path>/<name>/`.
    #[arg(long = "merge-multiple", default_value_t = false)]
    pub merge_multiple: bool,

    /// Explicit artifact namespace scope (defaults to FASTFORGE_ARTIFACT_SCOPE or <repository>/<run_id>).
    #[arg(long = "scope", value_name = "SCOPE")]
    pub scope: Option<String>,

    /// Repository (`owner/repo`) used to derive the scope when `--scope` is not provided.
    #[arg(long = "repository", value_name = "OWNER/REPO")]
    pub repository: Option<String>,

    /// Workflow run ID used to derive the scope when `--scope` is not provided.
    #[arg(long = "run-id", value_name = "RUN_ID")]
    pub run_id: Option<String>,

    /// Emit machine-readable JSON to stdout (all diagnostics go to stderr).
    #[arg(long = "json", default_value_t = false)]
    pub json: bool,
}

pub async fn execute(args: &ArtifactArgs) -> Result<()> {
    match &args.command {
        ArtifactCommand::Upload(upload_args) => execute_upload(upload_args).await,
        ArtifactCommand::Download(download_args) => execute_download(download_args).await,
    }
}

async fn execute_upload(args: &ArtifactUploadArgs) -> Result<()> {
    let mut paths = args.paths.clone();
    if let Some(ref path_file) = args.path_file {
        let content = std::fs::read_to_string(path_file).with_context(|| {
            format!("Failed to read `--path-file` at `{}`", path_file.display())
        })?;
        paths.push(content);
    }

    if paths.is_empty() {
        return Err(anyhow!(
            "At least one `--path` or `--path-file` must be provided."
        ));
    }

    let scope = resolve_scope(
        args.scope.as_deref(),
        args.repository.as_deref(),
        args.run_id.as_deref(),
    )?;
    let s3_config = S3Config::from_artifact_env()?;
    let options = UploadOptions {
        name: args.name.clone(),
        paths,
        if_no_files_found: args.if_no_files_found.into(),
        compression_level: args.compression_level,
        overwrite: args.overwrite,
        include_hidden_files: args.include_hidden_files,
        retention_days: args.retention_days,
        scope,
        base_dir: None,
    };

    let result = tokio::task::spawn_blocking(move || -> Result<_> {
        let client = S3Client::new(s3_config)?;
        Ok(upload_artifact(&client, &options)?)
    })
    .await
    .context("Artifact upload task panicked")??;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else if result.uploaded {
        println!(
            "Uploaded artifact `{}` ({} file(s), {} bytes)\n  key: {}\n  url: {}\n  digest: {}",
            result.name, result.file_count, result.size, result.key, result.url, result.digest
        );
    } else {
        eprintln!("No artifact uploaded for `{}`.", result.name);
    }

    Ok(())
}

async fn execute_download(args: &ArtifactDownloadArgs) -> Result<()> {
    let scope = resolve_scope(
        args.scope.as_deref(),
        args.repository.as_deref(),
        args.run_id.as_deref(),
    )?;
    let s3_config = S3Config::from_artifact_env()?;
    let options = DownloadOptions {
        name: args.name.clone(),
        path: args.path.clone(),
        pattern: args.pattern.clone(),
        merge_multiple: args.merge_multiple,
        scope,
    };

    let result = tokio::task::spawn_blocking(move || -> Result<_> {
        let client = S3Client::new(s3_config)?;
        Ok(download_artifact(&client, &options)?)
    })
    .await
    .context("Artifact download task panicked")??;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else if result.artifacts.is_empty() {
        eprintln!("No artifacts downloaded to `{}`.", result.download_path);
    } else {
        println!(
            "Downloaded {} artifact(s) to `{}`:",
            result.artifacts.len(),
            result.download_path
        );
        for item in &result.artifacts {
            println!("  - {} -> {} ({})", item.name, item.path, item.digest);
        }
    }

    Ok(())
}
