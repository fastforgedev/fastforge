use crate::cli::GlobalArgs;
use crate::cli::commands::edit::{commit_edit, create_edit, delete_edit};
use crate::cli::commands::ensure_success;
use crate::{GooglePlayContext, print_json, print_table};
use anyhow::{Context as _, Result, anyhow};
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const RELEASE_STATUSES: [&str; 4] = ["completed", "inProgress", "halted", "draft"];

#[derive(Args, Debug)]
pub struct TrackArgs {
    #[command(subcommand)]
    pub command: TrackCommand,
}

#[derive(Subcommand, Debug)]
pub enum TrackCommand {
    #[command(about = "List tracks for an app")]
    List(TrackListArgs),
    #[command(about = "View a track")]
    View(TrackViewArgs),
    #[command(about = "Update a track release with optional rollout and release notes")]
    Update(TrackUpdateArgs),
    #[command(about = "Promote a release from one track to another")]
    Promote(TrackPromoteArgs),
    #[command(about = "Halt an in-progress staged rollout on a track")]
    Halt(TrackHaltArgs),
    #[command(about = "Resume a halted rollout or update rollout fraction on a track")]
    Resume(TrackResumeArgs),
    #[command(about = "Complete a staged rollout to 100% of users on a track")]
    Complete(TrackCompleteArgs),
}

#[derive(Args, Debug, Clone, Default)]
pub struct ReleaseNotesArgs {
    /// Localized release note in `LOCALE=TEXT` or `LOCALE=@FILE` format (repeatable).
    #[arg(long = "release-note", alias = "changelog", value_name = "LOCALE=TEXT")]
    pub release_notes: Vec<String>,
    /// Directory containing `<locale>.txt` localized release note files.
    #[arg(long = "release-notes-dir", value_name = "DIR")]
    pub release_notes_dir: Option<PathBuf>,
    /// YAML or JSON file containing localized release notes.
    #[arg(long = "release-notes-file", value_name = "FILE")]
    pub release_notes_file: Option<PathBuf>,
}

impl ReleaseNotesArgs {
    pub fn is_empty(&self) -> bool {
        self.release_notes.is_empty()
            && self.release_notes_dir.is_none()
            && self.release_notes_file.is_none()
    }

    pub fn load(&self) -> Result<Vec<LocalizedReleaseNote>> {
        let mut by_locale: BTreeMap<String, String> = BTreeMap::new();

        if let Some(dir) = self.release_notes_dir.as_deref() {
            for note in load_release_notes_dir(dir)? {
                by_locale.insert(note.language, note.text);
            }
        }
        if let Some(file) = self.release_notes_file.as_deref() {
            for note in load_release_notes_file(file)? {
                by_locale.insert(note.language, note.text);
            }
        }
        for spec in &self.release_notes {
            let note = parse_release_note_spec(spec)?;
            by_locale.insert(note.language, note.text);
        }

        Ok(by_locale
            .into_iter()
            .map(|(language, text)| LocalizedReleaseNote { language, text })
            .collect())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LocalizedReleaseNote {
    pub language: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReleaseUpdateOptions {
    pub release_name: String,
    pub version_codes: Vec<i64>,
    pub status: String,
    pub user_fraction: Option<f64>,
    pub release_notes: Vec<LocalizedReleaseNote>,
    pub in_app_update_priority: Option<u8>,
}

#[derive(Args, Debug)]
pub struct TrackListArgs {
    #[arg(long = "package-name")]
    pub package_name: String,
    /// Optional edit ID; creates and deletes a temporary edit if omitted.
    #[arg(long = "edit-id")]
    pub edit_id: Option<String>,
}

#[derive(Args, Debug)]
pub struct TrackViewArgs {
    #[arg(value_name = "TRACK")]
    pub track: String,
    #[arg(long = "package-name")]
    pub package_name: String,
    /// Optional edit ID; creates and deletes a temporary edit if omitted.
    #[arg(long = "edit-id")]
    pub edit_id: Option<String>,
}

#[derive(Args, Debug)]
pub struct TrackUpdateArgs {
    #[arg(value_name = "TRACK")]
    pub track: String,
    #[arg(long = "package-name")]
    pub package_name: String,
    /// Optional edit ID; creates a new edit if omitted.
    #[arg(long = "edit-id")]
    pub edit_id: Option<String>,
    /// Version code(s) to include in the release (repeatable).
    #[arg(long = "version-code", required = true)]
    pub version_codes: Vec<i64>,
    /// Release status (`completed`, `inProgress`, `halted`, `draft`). Defaults to `inProgress` when `--rollout < 1`, otherwise `completed`.
    #[arg(long = "status", value_parser = RELEASE_STATUSES)]
    pub status: Option<String>,
    /// Staged rollout user fraction between `0` (exclusive) and `1` (inclusive), for example `0.1` for 10%.
    #[arg(long = "rollout", alias = "user-fraction")]
    pub rollout: Option<f64>,
    #[arg(long = "release-name")]
    pub release_name: Option<String>,
    /// In-app update priority (`0` to `5`).
    #[arg(long = "in-app-update-priority", value_parser = clap::value_parser!(u8).range(0..=5))]
    pub in_app_update_priority: Option<u8>,
    #[command(flatten)]
    pub notes: ReleaseNotesArgs,
    /// Commit the edit after updating the track.
    #[arg(long = "commit", default_value_t = false)]
    pub commit: bool,
}

#[derive(Args, Debug)]
pub struct TrackPromoteArgs {
    #[arg(long = "package-name")]
    pub package_name: String,
    /// Source track to promote from (for example `internal` or `beta`).
    #[arg(long = "from")]
    pub from: String,
    /// Target track to promote to (for example `beta` or `production`).
    #[arg(long = "to")]
    pub to: String,
    /// Optional edit ID; creates a new edit if omitted.
    #[arg(long = "edit-id")]
    pub edit_id: Option<String>,
    /// Optional version code to select a specific release on `--from`.
    #[arg(long = "version-code")]
    pub version_code: Option<i64>,
    /// Target release status (`completed`, `inProgress`, `halted`, `draft`).
    #[arg(long = "status", value_parser = RELEASE_STATUSES)]
    pub status: Option<String>,
    /// Staged rollout user fraction between `0` (exclusive) and `1` (inclusive).
    #[arg(long = "rollout", alias = "user-fraction")]
    pub rollout: Option<f64>,
    /// Override release name (preserves source release name if omitted).
    #[arg(long = "release-name")]
    pub release_name: Option<String>,
    /// Override in-app update priority (`0` to `5`).
    #[arg(long = "in-app-update-priority", value_parser = clap::value_parser!(u8).range(0..=5))]
    pub in_app_update_priority: Option<u8>,
    #[command(flatten)]
    pub notes: ReleaseNotesArgs,
    /// Commit the edit after promoting the track.
    #[arg(long = "commit", default_value_t = false)]
    pub commit: bool,
}

#[derive(Args, Debug)]
pub struct TrackHaltArgs {
    #[arg(value_name = "TRACK")]
    pub track: String,
    #[arg(long = "package-name")]
    pub package_name: String,
    /// Optional edit ID; creates a new edit if omitted.
    #[arg(long = "edit-id")]
    pub edit_id: Option<String>,
    /// Optional version code to disambiguate when multiple releases exist.
    #[arg(long = "version-code")]
    pub version_code: Option<i64>,
    /// Commit the edit after halting the rollout.
    #[arg(long = "commit", default_value_t = false)]
    pub commit: bool,
}

#[derive(Args, Debug)]
pub struct TrackResumeArgs {
    #[arg(value_name = "TRACK")]
    pub track: String,
    #[arg(long = "package-name")]
    pub package_name: String,
    /// Optional edit ID; creates a new edit if omitted.
    #[arg(long = "edit-id")]
    pub edit_id: Option<String>,
    /// Optional updated rollout fraction (`0 < f <= 1`; `1` completes rollout to 100%).
    #[arg(long = "rollout", alias = "user-fraction")]
    pub rollout: Option<f64>,
    /// Optional version code to disambiguate when multiple releases exist.
    #[arg(long = "version-code")]
    pub version_code: Option<i64>,
    /// Commit the edit after resuming the rollout.
    #[arg(long = "commit", default_value_t = false)]
    pub commit: bool,
}

#[derive(Args, Debug)]
pub struct TrackCompleteArgs {
    #[arg(value_name = "TRACK")]
    pub track: String,
    #[arg(long = "package-name")]
    pub package_name: String,
    /// Optional edit ID; creates a new edit if omitted.
    #[arg(long = "edit-id")]
    pub edit_id: Option<String>,
    /// Optional version code to disambiguate when multiple releases exist.
    #[arg(long = "version-code")]
    pub version_code: Option<i64>,
    /// Commit the edit after completing the rollout.
    #[arg(long = "commit", default_value_t = false)]
    pub commit: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct TrackRow {
    pub track: String,
    pub status: String,
    #[serde(rename = "versionCodes")]
    pub version_codes: String,
    pub name: String,
    #[serde(rename = "userFraction", skip_serializing_if = "Option::is_none")]
    pub user_fraction: Option<f64>,
    #[serde(rename = "releaseNotesCount", skip_serializing_if = "Option::is_none")]
    pub release_notes_count: Option<usize>,
    #[serde(rename = "editId", skip_serializing_if = "Option::is_none")]
    pub edit_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committed: Option<bool>,
}

pub async fn execute(args: &TrackArgs, global: &GlobalArgs) -> Result<()> {
    let ctx = GooglePlayContext::from_env().await?;
    execute_with_context(&ctx, args, global).await
}

pub(crate) async fn execute_with_context(
    ctx: &GooglePlayContext,
    args: &TrackArgs,
    global: &GlobalArgs,
) -> Result<()> {
    match &args.command {
        TrackCommand::List(args) => list(ctx, args, global).await,
        TrackCommand::View(args) => view(ctx, args, global).await,
        TrackCommand::Update(args) => update(ctx, args, global).await,
        TrackCommand::Promote(args) => promote(ctx, args, global).await,
        TrackCommand::Halt(args) => halt(ctx, args, global).await,
        TrackCommand::Resume(args) => resume(ctx, args, global).await,
        TrackCommand::Complete(args) => complete(ctx, args, global).await,
    }
}

async fn list(ctx: &GooglePlayContext, args: &TrackListArgs, global: &GlobalArgs) -> Result<()> {
    let (edit_id, ephemeral) = match args.edit_id.as_deref() {
        Some(edit_id) => (edit_id.to_string(), false),
        None => (create_edit(ctx, &args.package_name).await?, true),
    };
    let result = list_tracks(ctx, &args.package_name, &edit_id).await;
    if ephemeral {
        let _ = delete_edit(ctx, &args.package_name, &edit_id).await;
    }
    print_tracks(result?, global)
}

async fn view(ctx: &GooglePlayContext, args: &TrackViewArgs, global: &GlobalArgs) -> Result<()> {
    let (edit_id, ephemeral) = match args.edit_id.as_deref() {
        Some(edit_id) => (edit_id.to_string(), false),
        None => (create_edit(ctx, &args.package_name).await?, true),
    };
    let result = get_track(ctx, &args.package_name, &edit_id, &args.track).await;
    if ephemeral {
        let _ = delete_edit(ctx, &args.package_name, &edit_id).await;
    }
    print_tracks(vec![result?], global)
}

async fn with_write_edit<F, Fut>(
    ctx: &GooglePlayContext,
    package_name: &str,
    explicit_edit_id: Option<&str>,
    commit: bool,
    action: F,
) -> Result<TrackRow>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = Result<TrackRow>>,
{
    let (edit_id, created) = match explicit_edit_id {
        Some(edit_id) => (edit_id.to_string(), false),
        None => (create_edit(ctx, package_name).await?, true),
    };

    let outcome: Result<TrackRow> = async {
        let mut row = action(edit_id.clone()).await?;
        if commit {
            commit_edit(ctx, package_name, &edit_id).await?;
        }
        row.edit_id = Some(edit_id.clone());
        row.committed = Some(commit);
        Ok(row)
    }
    .await;

    if outcome.is_err() && created {
        let _ = delete_edit(ctx, package_name, &edit_id).await;
    }
    outcome
}

async fn update(
    ctx: &GooglePlayContext,
    args: &TrackUpdateArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let (status, user_fraction) =
        resolve_release_status_and_fraction(args.status.as_deref(), args.rollout)?;
    let release_notes = args.notes.load()?;
    let release_name = args
        .release_name
        .clone()
        .unwrap_or_else(|| format!("release {}", args.version_codes[0]));

    let options = ReleaseUpdateOptions {
        release_name,
        version_codes: args.version_codes.clone(),
        status,
        user_fraction,
        release_notes,
        in_app_update_priority: args.in_app_update_priority,
    };

    let row = with_write_edit(
        ctx,
        &args.package_name,
        args.edit_id.as_deref(),
        args.commit,
        |edit_id| async move {
            update_track_with_options(ctx, &args.package_name, &edit_id, &args.track, &options)
                .await
        },
    )
    .await?;
    print_tracks(vec![row], global)
}

async fn promote(
    ctx: &GooglePlayContext,
    args: &TrackPromoteArgs,
    global: &GlobalArgs,
) -> Result<()> {
    if args.from == args.to {
        return Err(anyhow!(
            "source track `{}` and target track `{}` must be different",
            args.from,
            args.to
        ));
    }
    let (status, user_fraction) =
        resolve_release_status_and_fraction(args.status.as_deref(), args.rollout)?;
    let override_notes = args.notes.load()?;

    let row = with_write_edit(
        ctx,
        &args.package_name,
        args.edit_id.as_deref(),
        args.commit,
        |edit_id| async move {
            let source_raw = get_track_raw(ctx, &args.package_name, &edit_id, &args.from).await?;
            let source_release =
                select_promotable_release(&source_raw, args.version_code, &args.from)?;

            let version_codes = extract_version_codes(&source_release)?;
            let release_name = args.release_name.clone().unwrap_or_else(|| {
                source_release
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("release {}", version_codes[0]))
            });
            let in_app_update_priority = args.in_app_update_priority.or_else(|| {
                source_release
                    .get("inAppUpdatePriority")
                    .and_then(Value::as_u64)
                    .and_then(|v| u8::try_from(v).ok())
            });

            let source_notes = extract_release_notes(&source_release);
            let release_notes = merge_release_notes(source_notes, override_notes);

            let options = ReleaseUpdateOptions {
                release_name,
                version_codes,
                status,
                user_fraction,
                release_notes,
                in_app_update_priority,
            };

            update_track_with_options(ctx, &args.package_name, &edit_id, &args.to, &options).await
        },
    )
    .await?;
    print_tracks(vec![row], global)
}

async fn halt(ctx: &GooglePlayContext, args: &TrackHaltArgs, global: &GlobalArgs) -> Result<()> {
    let row = with_write_edit(
        ctx,
        &args.package_name,
        args.edit_id.as_deref(),
        args.commit,
        |edit_id| async move {
            let raw = get_track_raw(ctx, &args.package_name, &edit_id, &args.track).await?;
            let updated_releases =
                mutate_track_releases_for_halt(&raw, args.version_code, &args.track)?;
            put_track_releases(
                ctx,
                &args.package_name,
                &edit_id,
                &args.track,
                updated_releases,
            )
            .await
        },
    )
    .await?;
    print_tracks(vec![row], global)
}

async fn resume(
    ctx: &GooglePlayContext,
    args: &TrackResumeArgs,
    global: &GlobalArgs,
) -> Result<()> {
    if let Some(rollout) = args.rollout {
        validate_rollout_fraction(rollout)?;
    }

    let row = with_write_edit(
        ctx,
        &args.package_name,
        args.edit_id.as_deref(),
        args.commit,
        |edit_id| async move {
            let raw = get_track_raw(ctx, &args.package_name, &edit_id, &args.track).await?;
            let updated_releases = mutate_track_releases_for_resume(
                &raw,
                args.rollout,
                args.version_code,
                &args.track,
            )?;
            put_track_releases(
                ctx,
                &args.package_name,
                &edit_id,
                &args.track,
                updated_releases,
            )
            .await
        },
    )
    .await?;
    print_tracks(vec![row], global)
}

async fn complete(
    ctx: &GooglePlayContext,
    args: &TrackCompleteArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let row = with_write_edit(
        ctx,
        &args.package_name,
        args.edit_id.as_deref(),
        args.commit,
        |edit_id| async move {
            let raw = get_track_raw(ctx, &args.package_name, &edit_id, &args.track).await?;
            let updated_releases =
                mutate_track_releases_for_complete(&raw, args.version_code, &args.track)?;
            put_track_releases(
                ctx,
                &args.package_name,
                &edit_id,
                &args.track,
                updated_releases,
            )
            .await
        },
    )
    .await?;
    print_tracks(vec![row], global)
}

pub fn validate_rollout_fraction(rollout: f64) -> Result<()> {
    if !rollout.is_finite() || rollout <= 0.0 || rollout > 1.0 {
        return Err(anyhow!(
            "`--rollout` must be a number greater than 0 and at most 1 (got `{rollout}`)"
        ));
    }
    Ok(())
}

pub fn resolve_release_status_and_fraction(
    status: Option<&str>,
    rollout: Option<f64>,
) -> Result<(String, Option<f64>)> {
    if let Some(rollout) = rollout {
        validate_rollout_fraction(rollout)?;
    }
    let is_full = rollout.is_some_and(|f| (f - 1.0).abs() < f64::EPSILON);

    match (status, rollout) {
        (None, None) => Ok(("completed".to_string(), None)),
        (None, Some(_)) if is_full => Ok(("completed".to_string(), None)),
        (None, Some(fraction)) => Ok(("inProgress".to_string(), Some(fraction))),
        (Some("completed"), None) => Ok(("completed".to_string(), None)),
        (Some("completed"), Some(_)) if is_full => Ok(("completed".to_string(), None)),
        (Some("completed"), Some(fraction)) => Err(anyhow!(
            "`--status completed` cannot be combined with partial `--rollout {fraction}`; omit `--status` or pass `--status inProgress`"
        )),
        (Some("draft"), None) => Ok(("draft".to_string(), None)),
        (Some("draft"), Some(_)) => {
            Err(anyhow!("`--rollout` cannot be used with `--status draft`"))
        }
        (Some(s @ ("inProgress" | "halted")), Some(fraction)) if !is_full => {
            Ok((s.to_string(), Some(fraction)))
        }
        (Some(s @ ("inProgress" | "halted")), Some(_)) => Err(anyhow!(
            "`--rollout` must be strictly less than 1.0 when `--status` is `{s}` (use `--status completed` for 100%)"
        )),
        (Some(s @ ("inProgress" | "halted")), None) => Err(anyhow!(
            "`--rollout` (0 < fraction < 1) is required when `--status` is `{s}`"
        )),
        (Some(other), _) => Err(anyhow!("unsupported release status `{other}`")),
    }
}

pub async fn update_track(
    ctx: &GooglePlayContext,
    package_name: &str,
    edit_id: &str,
    track: &str,
    release_name: &str,
    version_code: i64,
    status: &str,
) -> Result<TrackRow> {
    let options = ReleaseUpdateOptions {
        release_name: release_name.to_string(),
        version_codes: vec![version_code],
        status: status.to_string(),
        user_fraction: None,
        release_notes: Vec::new(),
        in_app_update_priority: None,
    };
    update_track_with_options(ctx, package_name, edit_id, track, &options).await
}

pub async fn update_track_with_options(
    ctx: &GooglePlayContext,
    package_name: &str,
    edit_id: &str,
    track: &str,
    options: &ReleaseUpdateOptions,
) -> Result<TrackRow> {
    let release = build_release_object(options);
    put_track_releases(ctx, package_name, edit_id, track, vec![release]).await
}

fn build_release_object(options: &ReleaseUpdateOptions) -> Value {
    let mut release = Map::new();
    release.insert(
        "name".to_string(),
        Value::String(options.release_name.clone()),
    );
    release.insert(
        "versionCodes".to_string(),
        Value::Array(
            options
                .version_codes
                .iter()
                .map(|code| Value::String(code.to_string()))
                .collect(),
        ),
    );
    release.insert("status".to_string(), Value::String(options.status.clone()));
    if let Some(fraction) = options.user_fraction {
        release.insert("userFraction".to_string(), json!(fraction));
    }
    if !options.release_notes.is_empty() {
        release.insert("releaseNotes".to_string(), json!(options.release_notes));
    }
    if let Some(priority) = options.in_app_update_priority {
        release.insert("inAppUpdatePriority".to_string(), json!(priority));
    }
    Value::Object(release)
}

async fn put_track_releases(
    ctx: &GooglePlayContext,
    package_name: &str,
    edit_id: &str,
    track: &str,
    releases: Vec<Value>,
) -> Result<TrackRow> {
    let body = json!({
        "track": track,
        "releases": releases,
    });
    let response = ctx
        .http
        .put(ctx.api_url(&format!(
            "/applications/{package_name}/edits/{edit_id}/tracks/{track}"
        )))
        .json(&body)
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    track_row(&value)
}

async fn list_tracks(
    ctx: &GooglePlayContext,
    package_name: &str,
    edit_id: &str,
) -> Result<Vec<TrackRow>> {
    let response = ctx
        .http
        .get(ctx.api_url(&format!(
            "/applications/{package_name}/edits/{edit_id}/tracks"
        )))
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    value
        .get("tracks")
        .and_then(Value::as_array)
        .unwrap_or(&Vec::new())
        .iter()
        .map(track_row)
        .collect()
}

async fn get_track(
    ctx: &GooglePlayContext,
    package_name: &str,
    edit_id: &str,
    track: &str,
) -> Result<TrackRow> {
    let raw = get_track_raw(ctx, package_name, edit_id, track).await?;
    track_row(&raw)
}

async fn get_track_raw(
    ctx: &GooglePlayContext,
    package_name: &str,
    edit_id: &str,
    track: &str,
) -> Result<Value> {
    let response = ctx
        .http
        .get(ctx.api_url(&format!(
            "/applications/{package_name}/edits/{edit_id}/tracks/{track}"
        )))
        .send()
        .await?;
    Ok(ensure_success(response).await?.json().await?)
}

fn select_promotable_release(
    track_value: &Value,
    version_code: Option<i64>,
    track_name: &str,
) -> Result<Value> {
    let releases = track_value
        .get("releases")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("track `{track_name}` has no releases"))?;

    if let Some(target_code) = version_code {
        return releases
            .iter()
            .find(|release| release_has_version_code(release, target_code))
            .cloned()
            .ok_or_else(|| {
                anyhow!(
                    "no release with version code `{target_code}` found on track `{track_name}`"
                )
            });
    }

    for preferred_status in ["completed", "inProgress", "halted", "draft"] {
        if let Some(release) = releases.iter().find(|release| {
            release.get("status").and_then(Value::as_str) == Some(preferred_status)
                && !extract_version_codes_opt(release).is_empty()
        }) {
            return Ok(release.clone());
        }
    }

    releases
        .iter()
        .find(|release| !extract_version_codes_opt(release).is_empty())
        .cloned()
        .ok_or_else(|| {
            anyhow!("no promotable release with version codes found on track `{track_name}`")
        })
}

fn mutate_track_releases_for_halt(
    track_value: &Value,
    version_code: Option<i64>,
    track_name: &str,
) -> Result<Vec<Value>> {
    let mut releases = track_value
        .get("releases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let index = releases
        .iter()
        .position(|release| {
            release.get("status").and_then(Value::as_str) == Some("inProgress")
                && version_code.is_none_or(|code| release_has_version_code(release, code))
        })
        .ok_or_else(|| anyhow!("no inProgress release found on track `{track_name}` to halt"))?;

    if let Some(obj) = releases[index].as_object_mut() {
        obj.insert("status".to_string(), Value::String("halted".to_string()));
    }
    Ok(releases)
}

fn mutate_track_releases_for_resume(
    track_value: &Value,
    rollout: Option<f64>,
    version_code: Option<i64>,
    track_name: &str,
) -> Result<Vec<Value>> {
    let mut releases = track_value
        .get("releases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let halted_idx = releases.iter().position(|release| {
        release.get("status").and_then(Value::as_str) == Some("halted")
            && version_code.is_none_or(|code| release_has_version_code(release, code))
    });
    let target_idx = match halted_idx {
        Some(idx) => idx,
        None if rollout.is_some() => releases
            .iter()
            .position(|release| {
                release.get("status").and_then(Value::as_str) == Some("inProgress")
                    && version_code.is_none_or(|code| release_has_version_code(release, code))
            })
            .ok_or_else(|| {
                anyhow!(
                    "no halted or inProgress release found on track `{track_name}` to resume/update rollout"
                )
            })?,
        None => {
            return Err(anyhow!(
                "no halted release found on track `{track_name}` to resume"
            ));
        }
    };

    let completing = rollout.is_some_and(|f| (f - 1.0).abs() < f64::EPSILON);
    if completing {
        let mut completed = releases.remove(target_idx);
        if let Some(obj) = completed.as_object_mut() {
            obj.insert("status".to_string(), Value::String("completed".to_string()));
            obj.remove("userFraction");
        }
        releases.retain(|r| r.get("status").and_then(Value::as_str) != Some("completed"));
        releases.insert(0, completed);
        return Ok(releases);
    }

    if let Some(obj) = releases[target_idx].as_object_mut() {
        obj.insert(
            "status".to_string(),
            Value::String("inProgress".to_string()),
        );
        if let Some(fraction) = rollout {
            obj.insert("userFraction".to_string(), json!(fraction));
        } else if obj.get("userFraction").and_then(Value::as_f64).is_none() {
            return Err(anyhow!(
                "halted release on track `{track_name}` has no `userFraction`; pass `--rollout <FRACTION>`"
            ));
        }
    }
    Ok(releases)
}

fn mutate_track_releases_for_complete(
    track_value: &Value,
    version_code: Option<i64>,
    track_name: &str,
) -> Result<Vec<Value>> {
    let mut releases = track_value
        .get("releases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let target_idx = releases
        .iter()
        .position(|release| {
            matches!(
                release.get("status").and_then(Value::as_str),
                Some("inProgress" | "halted")
            ) && version_code.is_none_or(|code| release_has_version_code(release, code))
        })
        .ok_or_else(|| {
            anyhow!("no inProgress or halted release found on track `{track_name}` to complete")
        })?;

    let mut completed = releases.remove(target_idx);
    if let Some(obj) = completed.as_object_mut() {
        obj.insert("status".to_string(), Value::String("completed".to_string()));
        obj.remove("userFraction");
    }
    releases.retain(|r| r.get("status").and_then(Value::as_str) != Some("completed"));
    releases.insert(0, completed);
    Ok(releases)
}

fn release_has_version_code(release: &Value, code: i64) -> bool {
    extract_version_codes_opt(release).contains(&code)
}

fn extract_version_codes(release: &Value) -> Result<Vec<i64>> {
    let codes = extract_version_codes_opt(release);
    if codes.is_empty() {
        return Err(anyhow!("source release does not contain any versionCodes"));
    }
    Ok(codes)
}

fn extract_version_codes_opt(release: &Value) -> Vec<i64> {
    release
        .get("versionCodes")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.as_i64()
                        .or_else(|| item.as_str().and_then(|s| s.parse::<i64>().ok()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn extract_release_notes(release: &Value) -> Vec<LocalizedReleaseNote> {
    release
        .get("releaseNotes")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let language = item.get("language")?.as_str()?.trim();
                    let text = item.get("text")?.as_str()?.trim();
                    if language.is_empty() || text.is_empty() {
                        return None;
                    }
                    Some(LocalizedReleaseNote {
                        language: language.to_string(),
                        text: text.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn merge_release_notes(
    base: Vec<LocalizedReleaseNote>,
    overrides: Vec<LocalizedReleaseNote>,
) -> Vec<LocalizedReleaseNote> {
    let mut by_locale = BTreeMap::new();
    for note in base {
        by_locale.insert(note.language, note.text);
    }
    for note in overrides {
        by_locale.insert(note.language, note.text);
    }
    by_locale
        .into_iter()
        .map(|(language, text)| LocalizedReleaseNote { language, text })
        .collect()
}

fn parse_release_note_spec(spec: &str) -> Result<LocalizedReleaseNote> {
    let (language, raw_text) = spec.split_once('=').ok_or_else(|| {
        anyhow!("invalid `--release-note` `{spec}`: expected `LOCALE=TEXT` or `LOCALE=@FILE`")
    })?;
    let language = language.trim();
    if language.is_empty() {
        return Err(anyhow!("empty locale in `--release-note` `{spec}`"));
    }
    let text = if let Some(path) = raw_text.strip_prefix('@') {
        let path = path.trim();
        std::fs::read_to_string(path)
            .with_context(|| format!("failed to read release note file `{path}`"))?
    } else {
        raw_text.to_string()
    };
    let text = text.trim();
    if text.is_empty() {
        return Err(anyhow!(
            "release note text for locale `{language}` is empty"
        ));
    }
    Ok(LocalizedReleaseNote {
        language: language.to_string(),
        text: text.to_string(),
    })
}

fn load_release_notes_dir(dir: &Path) -> Result<Vec<LocalizedReleaseNote>> {
    if !dir.is_dir() {
        return Err(anyhow!(
            "release notes directory does not exist: {}",
            dir.display()
        ));
    }
    let mut notes = Vec::new();
    for entry in std::fs::read_dir(dir)
        .with_context(|| format!("failed to read release notes directory: {}", dir.display()))?
    {
        let path = entry?.path();
        if !path.is_file() {
            continue;
        }
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_none_or(|ext| !ext.eq_ignore_ascii_case("txt"))
        {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let language = stem.trim();
        if language.is_empty() || language.starts_with('.') {
            continue;
        }
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read release note file: {}", path.display()))?;
        let text = content.trim();
        if text.is_empty() {
            continue;
        }
        notes.push(LocalizedReleaseNote {
            language: language.to_string(),
            text: text.to_string(),
        });
    }
    if notes.is_empty() {
        return Err(anyhow!(
            "no non-empty `<locale>.txt` release note files found in {}",
            dir.display()
        ));
    }
    notes.sort_by(|a, b| a.language.cmp(&b.language));
    Ok(notes)
}

fn load_release_notes_file(path: &Path) -> Result<Vec<LocalizedReleaseNote>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read release notes file: {}", path.display()))?;
    let value: Value = serde_yaml::from_str(&raw)
        .with_context(|| format!("failed to parse release notes file: {}", path.display()))?;

    let mut notes = Vec::new();
    match value {
        Value::Object(map) => {
            for (language, text_val) in map {
                let text = text_val
                    .as_str()
                    .ok_or_else(|| {
                        anyhow!(
                            "release note for locale `{language}` in {} must be a string",
                            path.display()
                        )
                    })?
                    .trim();
                let language = language.trim();
                if language.is_empty() || text.is_empty() {
                    return Err(anyhow!(
                        "release note entries in {} must have non-empty locale and text",
                        path.display()
                    ));
                }
                notes.push(LocalizedReleaseNote {
                    language: language.to_string(),
                    text: text.to_string(),
                });
            }
        }
        Value::Array(items) => {
            for item in items {
                let note: LocalizedReleaseNote =
                    serde_json::from_value(item).with_context(|| {
                        format!(
                            "invalid release note entry in {} (expected `language` and `text`)",
                            path.display()
                        )
                    })?;
                if note.language.trim().is_empty() || note.text.trim().is_empty() {
                    return Err(anyhow!(
                        "release note entries in {} must have non-empty language and text",
                        path.display()
                    ));
                }
                notes.push(LocalizedReleaseNote {
                    language: note.language.trim().to_string(),
                    text: note.text.trim().to_string(),
                });
            }
        }
        _ => {
            return Err(anyhow!(
                "unsupported release notes format in {}: expected a locale map or array of {{language, text}}",
                path.display()
            ));
        }
    }

    if notes.is_empty() {
        return Err(anyhow!(
            "release notes file {} contains no entries",
            path.display()
        ));
    }
    notes.sort_by(|a, b| a.language.cmp(&b.language));
    Ok(notes)
}

fn format_rollout(status: &str, user_fraction: Option<f64>) -> String {
    if let Some(fraction) = user_fraction {
        let pct = fraction * 100.0;
        let formatted = format!("{pct:.2}");
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed}%")
    } else if status == "completed" {
        "100%".to_string()
    } else {
        String::new()
    }
}

fn print_tracks(tracks: Vec<TrackRow>, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(&tracks, global.json.as_deref());
    }
    let rows = tracks
        .into_iter()
        .map(|track| {
            let rollout = format_rollout(&track.status, track.user_fraction);
            vec![
                track.track,
                track.status,
                rollout,
                track.version_codes,
                track.name,
            ]
        })
        .collect::<Vec<_>>();
    print_table(
        &["TRACK", "STATUS", "ROLLOUT", "VERSION_CODES", "NAME"],
        &rows,
    );
    Ok(())
}

fn track_row(value: &Value) -> Result<TrackRow> {
    let track = value
        .get("track")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let release = value
        .get("releases")
        .and_then(Value::as_array)
        .and_then(|releases| {
            releases
                .iter()
                .find(|r| {
                    matches!(
                        r.get("status").and_then(Value::as_str),
                        Some("inProgress" | "halted")
                    )
                })
                .or_else(|| releases.first())
        });
    let status = release
        .and_then(|release| release.get("status"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let name = release
        .and_then(|release| release.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let user_fraction = release
        .and_then(|release| release.get("userFraction"))
        .and_then(Value::as_f64);
    let release_notes_count = release
        .and_then(|release| release.get("releaseNotes"))
        .and_then(Value::as_array)
        .filter(|notes| !notes.is_empty())
        .map(Vec::len);
    let version_codes = release
        .and_then(|release| release.get("versionCodes"))
        .and_then(Value::as_array)
        .map(|codes| {
            codes
                .iter()
                .filter_map(|code| {
                    code.as_str()
                        .map(str::to_string)
                        .or_else(|| code.as_i64().map(|n| n.to_string()))
                })
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_default();
    Ok(TrackRow {
        track,
        status,
        version_codes,
        name,
        user_fraction,
        release_notes_count,
        edit_id: None,
        committed: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        args: TrackArgs,
    }

    #[derive(Debug, Clone)]
    struct RecordedRequest {
        method: String,
        target: String,
        body: String,
    }

    struct MockResponse {
        status: u16,
        body: String,
    }

    impl MockResponse {
        fn json(status: u16, value: Value) -> Self {
            Self {
                status,
                body: value.to_string(),
            }
        }

        fn no_content() -> Self {
            Self {
                status: 204,
                body: String::new(),
            }
        }
    }

    async fn spawn_mock_server<F>(handler: F) -> (String, Arc<Mutex<Vec<RecordedRequest>>>)
    where
        F: Fn(&RecordedRequest) -> MockResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let recorded_clone = Arc::clone(&recorded);
        let handler = Arc::new(handler);

        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let recorded = Arc::clone(&recorded_clone);
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let header_end;
                    loop {
                        let n = stream.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = pos + 4;
                            break;
                        }
                    }

                    let headers_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let content_length = headers_str
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-length") {
                                v.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);

                    while buf.len() < header_end + content_length {
                        let n = stream.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }

                    let first_line = headers_str.lines().next().unwrap_or_default();
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_string();
                    let target = parts.next().unwrap_or_default().to_string();
                    let body =
                        String::from_utf8_lossy(&buf[header_end..header_end + content_length])
                            .to_string();

                    let req = RecordedRequest {
                        method,
                        target,
                        body,
                    };
                    let resp = handler(&req);
                    recorded.lock().unwrap().push(req);

                    let reason = match resp.status {
                        200 => "OK",
                        204 => "No Content",
                        400 => "Bad Request",
                        404 => "Not Found",
                        _ => "Error",
                    };
                    let raw = format!(
                        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp.status,
                        reason,
                        resp.body.len(),
                        resp.body
                    );
                    let _ = stream.write_all(raw.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });

        (format!("http://{addr}"), recorded)
    }

    fn default_global() -> GlobalArgs {
        GlobalArgs {
            json: None,
            limit: None,
            verbose: false,
            debug: false,
            no_color: false,
        }
    }

    #[test]
    fn resolves_rollout_and_status_combinations() {
        assert_eq!(
            resolve_release_status_and_fraction(None, None).unwrap(),
            ("completed".to_string(), None)
        );
        assert_eq!(
            resolve_release_status_and_fraction(None, Some(0.1)).unwrap(),
            ("inProgress".to_string(), Some(0.1))
        );
        assert_eq!(
            resolve_release_status_and_fraction(None, Some(1.0)).unwrap(),
            ("completed".to_string(), None)
        );
        assert_eq!(
            resolve_release_status_and_fraction(Some("halted"), Some(0.25)).unwrap(),
            ("halted".to_string(), Some(0.25))
        );
        assert!(resolve_release_status_and_fraction(Some("completed"), Some(0.5)).is_err());
        assert!(resolve_release_status_and_fraction(Some("draft"), Some(0.5)).is_err());
        assert!(resolve_release_status_and_fraction(Some("inProgress"), None).is_err());
        assert!(resolve_release_status_and_fraction(Some("inProgress"), Some(1.0)).is_err());
        assert!(resolve_release_status_and_fraction(None, Some(0.0)).is_err());
        assert!(resolve_release_status_and_fraction(None, Some(1.5)).is_err());
    }

    #[test]
    fn loads_and_merges_localized_release_notes_from_dir_file_and_flags() {
        let dir = tempfile::tempdir().unwrap();
        let notes_dir = dir.path().join("changelogs");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::write(notes_dir.join("en-US.txt"), "From dir EN\n").unwrap();
        std::fs::write(notes_dir.join("ja-JP.txt"), "ディレクトリから").unwrap();

        let notes_file = dir.path().join("notes.yaml");
        std::fs::write(&notes_file, "en-US: From file EN\nzh-CN: 来自文件\n").unwrap();

        let inline_file = dir.path().join("fr.txt");
        std::fs::write(&inline_file, "Notes en français").unwrap();

        let args = ReleaseNotesArgs {
            release_notes: vec![
                "zh-CN=来自参数覆盖".to_string(),
                format!("fr-FR=@{}", inline_file.display()),
            ],
            release_notes_dir: Some(notes_dir),
            release_notes_file: Some(notes_file),
        };
        let notes = args.load().unwrap();
        assert_eq!(
            notes,
            vec![
                LocalizedReleaseNote {
                    language: "en-US".to_string(),
                    text: "From file EN".to_string(),
                },
                LocalizedReleaseNote {
                    language: "fr-FR".to_string(),
                    text: "Notes en français".to_string(),
                },
                LocalizedReleaseNote {
                    language: "ja-JP".to_string(),
                    text: "ディレクトリから".to_string(),
                },
                LocalizedReleaseNote {
                    language: "zh-CN".to_string(),
                    text: "来自参数覆盖".to_string(),
                },
            ]
        );
    }

    #[test]
    fn parses_track_subcommands() {
        let cli = TestCli::try_parse_from([
            "test",
            "update",
            "production",
            "--package-name",
            "com.example.app",
            "--version-code",
            "42",
            "--rollout",
            "0.1",
            "--release-note",
            "en-US=Bug fixes",
            "--in-app-update-priority",
            "3",
            "--commit",
        ])
        .unwrap();
        let TrackCommand::Update(args) = cli.args.command else {
            panic!("expected update command");
        };
        assert_eq!(args.version_codes, vec![42]);
        assert_eq!(args.rollout, Some(0.1));
        assert_eq!(args.in_app_update_priority, Some(3));
        assert!(args.commit);

        let cli = TestCli::try_parse_from([
            "test",
            "promote",
            "--package-name",
            "com.example.app",
            "--from",
            "beta",
            "--to",
            "production",
            "--rollout",
            "0.2",
            "--commit",
        ])
        .unwrap();
        assert!(matches!(cli.args.command, TrackCommand::Promote(_)));
    }

    #[tokio::test]
    async fn track_update_promote_halt_resume_and_complete_end_to_end() {
        let (base_url, recorded) = spawn_mock_server(|req| {
            match (req.method.as_str(), req.target.as_str()) {
                ("POST", "/androidpublisher/v3/applications/com.example.app/edits") => {
                    MockResponse::json(200, json!({ "id": "edit-1" }))
                }
                ("POST", "/androidpublisher/v3/applications/com.example.app/edits/edit-1:commit") => {
                    MockResponse::json(200, json!({ "id": "edit-1" }))
                }
                ("DELETE", "/androidpublisher/v3/applications/com.example.app/edits/edit-1") => {
                    MockResponse::no_content()
                }
                ("GET", "/androidpublisher/v3/applications/com.example.app/edits/edit-1/tracks/beta") => {
                    MockResponse::json(
                        200,
                        json!({
                            "track": "beta",
                            "releases": [{
                                "name": "1.2.0 (42)",
                                "versionCodes": ["42"],
                                "status": "completed",
                                "inAppUpdatePriority": 4,
                                "releaseNotes": [
                                    { "language": "en-US", "text": "Beta notes" }
                                ]
                            }]
                        }),
                    )
                }
                ("GET", "/androidpublisher/v3/applications/com.example.app/edits/edit-1/tracks/production") => {
                    MockResponse::json(
                        200,
                        json!({
                            "track": "production",
                            "releases": [
                                {
                                    "name": "1.2.0 (42)",
                                    "versionCodes": ["42"],
                                    "status": "inProgress",
                                    "userFraction": 0.1
                                },
                                {
                                    "name": "1.1.0 (40)",
                                    "versionCodes": ["40"],
                                    "status": "completed"
                                }
                            ]
                        }),
                    )
                }
                ("GET", "/androidpublisher/v3/applications/com.example.app/edits/edit-1/tracks/production-halted") => {
                    MockResponse::json(
                        200,
                        json!({
                            "track": "production-halted",
                            "releases": [
                                {
                                    "name": "1.2.0 (42)",
                                    "versionCodes": ["42"],
                                    "status": "halted",
                                    "userFraction": 0.1
                                },
                                {
                                    "name": "1.1.0 (40)",
                                    "versionCodes": ["40"],
                                    "status": "completed"
                                }
                            ]
                        }),
                    )
                }
                ("PUT", t) if t.starts_with("/androidpublisher/v3/applications/com.example.app/edits/edit-1/tracks/") => {
                    let body: Value = serde_json::from_str(&req.body).unwrap();
                    MockResponse::json(200, body)
                }
                _ => MockResponse::json(404, json!({})),
            }
        })
        .await;

        let ctx = GooglePlayContext::for_test(base_url);

        // 1. Promote beta -> production at 10% rollout with additional zh-CN note
        execute_with_context(
            &ctx,
            &TrackArgs {
                command: TrackCommand::Promote(TrackPromoteArgs {
                    package_name: "com.example.app".to_string(),
                    from: "beta".to_string(),
                    to: "production".to_string(),
                    edit_id: None,
                    version_code: None,
                    status: None,
                    rollout: Some(0.1),
                    release_name: None,
                    in_app_update_priority: None,
                    notes: ReleaseNotesArgs {
                        release_notes: vec!["zh-CN=正式版灰度".to_string()],
                        ..Default::default()
                    },
                    commit: true,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        // 2. Halt inProgress release on production
        execute_with_context(
            &ctx,
            &TrackArgs {
                command: TrackCommand::Halt(TrackHaltArgs {
                    track: "production".to_string(),
                    package_name: "com.example.app".to_string(),
                    edit_id: Some("edit-1".to_string()),
                    version_code: None,
                    commit: false,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        // 3. Resume halted release with bumped rollout 0.5
        execute_with_context(
            &ctx,
            &TrackArgs {
                command: TrackCommand::Resume(TrackResumeArgs {
                    track: "production-halted".to_string(),
                    package_name: "com.example.app".to_string(),
                    edit_id: Some("edit-1".to_string()),
                    rollout: Some(0.5),
                    version_code: None,
                    commit: false,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        // 4. Complete staged release to 100% (must remove previous completed release)
        execute_with_context(
            &ctx,
            &TrackArgs {
                command: TrackCommand::Complete(TrackCompleteArgs {
                    track: "production-halted".to_string(),
                    package_name: "com.example.app".to_string(),
                    edit_id: Some("edit-1".to_string()),
                    version_code: None,
                    commit: true,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        let requests = recorded.lock().unwrap();
        let puts: Vec<Value> = requests
            .iter()
            .filter(|r| r.method == "PUT")
            .map(|r| serde_json::from_str(&r.body).unwrap())
            .collect();
        assert_eq!(puts.len(), 4);

        // Promote PUT preserved en-US note, merged zh-CN note, preserved priority, set inProgress + 0.1
        let promote_rel = &puts[0]["releases"][0];
        assert_eq!(promote_rel["status"], "inProgress");
        assert_eq!(promote_rel["userFraction"], 0.1);
        assert_eq!(promote_rel["inAppUpdatePriority"], 4);
        assert_eq!(promote_rel["releaseNotes"].as_array().unwrap().len(), 2);

        // Halt PUT changed 42 to halted while keeping 40 completed
        assert_eq!(puts[1]["releases"][0]["status"], "halted");
        assert_eq!(puts[1]["releases"][0]["userFraction"], 0.1);
        assert_eq!(puts[1]["releases"][1]["status"], "completed");

        // Resume PUT changed 42 to inProgress with 0.5 while keeping 40 completed
        assert_eq!(puts[2]["releases"][0]["status"], "inProgress");
        assert_eq!(puts[2]["releases"][0]["userFraction"], 0.5);
        assert_eq!(puts[2]["releases"][1]["status"], "completed");

        // Complete PUT promoted 42 to completed without userFraction and dropped old completed 40
        assert_eq!(puts[3]["releases"].as_array().unwrap().len(), 1);
        assert_eq!(puts[3]["releases"][0]["status"], "completed");
        assert!(puts[3]["releases"][0].get("userFraction").is_none());
        assert_eq!(puts[3]["releases"][0]["versionCodes"][0], "42");
    }

    #[tokio::test]
    async fn deletes_ephemeral_edit_on_read_and_on_write_failure() {
        let (base_url, recorded) = spawn_mock_server(|req| {
            match (req.method.as_str(), req.target.as_str()) {
                ("POST", "/androidpublisher/v3/applications/com.example.app/edits") => {
                    MockResponse::json(200, json!({ "id": "temp-edit" }))
                }
                ("DELETE", "/androidpublisher/v3/applications/com.example.app/edits/temp-edit") => {
                    MockResponse::no_content()
                }
                ("GET", "/androidpublisher/v3/applications/com.example.app/edits/temp-edit/tracks") => {
                    MockResponse::json(200, json!({ "tracks": [] }))
                }
                ("GET", "/androidpublisher/v3/applications/com.example.app/edits/temp-edit/tracks/production") => {
                    MockResponse::json(
                        200,
                        json!({
                            "track": "production",
                            "releases": [{
                                "name": "1.0.0",
                                "versionCodes": ["10"],
                                "status": "completed"
                            }]
                        }),
                    )
                }
                _ => MockResponse::json(404, json!({})),
            }
        })
        .await;

        let ctx = GooglePlayContext::for_test(base_url);

        // Ephemeral read deletes its edit
        execute_with_context(
            &ctx,
            &TrackArgs {
                command: TrackCommand::List(TrackListArgs {
                    package_name: "com.example.app".to_string(),
                    edit_id: None,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        // Failed halt on a track with no inProgress release deletes the newly created edit
        let err = execute_with_context(
            &ctx,
            &TrackArgs {
                command: TrackCommand::Halt(TrackHaltArgs {
                    track: "production".to_string(),
                    package_name: "com.example.app".to_string(),
                    edit_id: None,
                    version_code: None,
                    commit: true,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("no inProgress release"), "{err}");

        let requests = recorded.lock().unwrap();
        let deletes = requests
            .iter()
            .filter(|r| {
                r.method == "DELETE"
                    && r.target
                        == "/androidpublisher/v3/applications/com.example.app/edits/temp-edit"
            })
            .count();
        assert_eq!(deletes, 2);
    }
}
