use crate::cli::GlobalArgs;
use crate::cli::commands::app::resolve_app;
use crate::cli::commands::build::{get_build, latest_build, parse_duration};
use crate::cli::commands::submission::{
    add_submission_item, create_submission, submit_submission, wait_for_submission,
};
use crate::{AppStoreConnectContext, print_json, print_table};
use anyhow::{Result, anyhow};
use clap::{Args, Subcommand};
use serde::Serialize;
use serde_json::{Map, Value, json};

const PLATFORMS: [&str; 4] = ["IOS", "MAC_OS", "TV_OS", "VISION_OS"];
const RELEASE_TYPES: [&str; 3] = ["MANUAL", "AFTER_APPROVAL", "SCHEDULED"];

#[derive(Args, Debug)]
pub struct VersionArgs {
    #[command(subcommand)]
    pub command: VersionCommand,
}

#[derive(Subcommand, Debug)]
pub enum VersionCommand {
    #[command(about = "List App Store versions for an app")]
    List(VersionListArgs),
    #[command(about = "View an App Store version")]
    View(VersionViewArgs),
    #[command(about = "Create a new App Store version")]
    Create(VersionCreateArgs),
    #[command(about = "Submit an App Store version for review")]
    Submit(VersionSubmitArgs),
    #[command(
        name = "phased-release",
        about = "Manage 7-day phased release for an App Store version"
    )]
    PhasedRelease(PhasedReleaseArgs),
}

#[derive(Args, Debug)]
pub struct VersionListArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "platform", value_parser = PLATFORMS)]
    pub platform: Option<String>,
}

#[derive(Args, Debug)]
pub struct VersionViewArgs {
    #[arg(value_name = "VERSION")]
    pub version: String,
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "platform", value_parser = PLATFORMS)]
    pub platform: Option<String>,
}

#[derive(Args, Debug)]
pub struct VersionCreateArgs {
    /// Marketing version string (for example `1.2.0`).
    #[arg(value_name = "VERSION")]
    pub version: String,
    #[arg(long = "app")]
    pub app: String,
    /// Target App Store platform.
    #[arg(long = "platform", default_value = "IOS", value_parser = PLATFORMS)]
    pub platform: String,
    /// Release strategy (`MANUAL`, `AFTER_APPROVAL`, or `SCHEDULED`).
    #[arg(long = "release-type", value_parser = RELEASE_TYPES)]
    pub release_type: Option<String>,
    /// RFC 3339 release date/time for `SCHEDULED` release (for example `2026-12-31T10:00:00Z`).
    #[arg(long = "earliest-release-date")]
    pub earliest_release_date: Option<String>,
    /// Copyright text for this version.
    #[arg(long = "copyright")]
    pub copyright: Option<String>,
    /// Optional build ID (or `latest`) to associate with the new version.
    #[arg(long = "build")]
    pub build: Option<String>,
    /// Enable 7-day phased release for this version after creation.
    #[arg(long = "phased-release", default_value_t = false)]
    pub phased_release: bool,
}

#[derive(Args, Debug)]
pub struct VersionSubmitArgs {
    #[arg(value_name = "VERSION")]
    pub version: String,
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "build")]
    pub build: String,
    #[arg(long = "platform", value_parser = PLATFORMS)]
    pub platform: Option<String>,
    #[arg(long = "wait", default_value_t = false)]
    pub wait: bool,
    #[arg(long = "timeout", default_value = "30m")]
    pub timeout: String,
}

#[derive(Args, Debug)]
pub struct PhasedReleaseArgs {
    #[command(subcommand)]
    pub command: PhasedReleaseCommand,
}

#[derive(Subcommand, Debug)]
pub enum PhasedReleaseCommand {
    #[command(about = "View phased release status for an App Store version")]
    View(PhasedReleaseTargetArgs),
    #[command(about = "Enable 7-day phased release for an App Store version")]
    Enable(PhasedReleaseTargetArgs),
    #[command(about = "Pause an active phased release")]
    Pause(PhasedReleaseTargetArgs),
    #[command(about = "Resume a paused phased release")]
    Resume(PhasedReleaseTargetArgs),
    #[command(about = "Complete a phased release and roll out to 100% of users")]
    Complete(PhasedReleaseTargetArgs),
    #[command(about = "Remove phased release from an App Store version")]
    Delete(PhasedReleaseTargetArgs),
}

#[derive(Args, Debug)]
pub struct PhasedReleaseTargetArgs {
    /// Version string or App Store version ID.
    #[arg(value_name = "VERSION")]
    pub version: String,
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "platform", value_parser = PLATFORMS)]
    pub platform: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct VersionRow {
    pub id: String,
    pub version: String,
    pub platform: String,
    pub state: String,
    #[serde(rename = "releaseType", skip_serializing_if = "String::is_empty")]
    pub release_type: String,
    #[serde(
        rename = "earliestReleaseDate",
        skip_serializing_if = "String::is_empty"
    )]
    pub earliest_release_date: String,
    #[serde(rename = "phasedReleaseState", skip_serializing_if = "Option::is_none")]
    pub phased_release_state: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct PhasedReleaseRow {
    pub id: String,
    #[serde(rename = "versionId")]
    pub version_id: String,
    pub version: String,
    pub platform: String,
    pub state: String,
    #[serde(rename = "currentDayNumber", skip_serializing_if = "Option::is_none")]
    pub current_day_number: Option<i64>,
    #[serde(rename = "startDate", skip_serializing_if = "String::is_empty")]
    pub start_date: String,
    #[serde(rename = "totalPauseDuration", skip_serializing_if = "Option::is_none")]
    pub total_pause_duration: Option<i64>,
}

#[derive(Serialize)]
struct SubmissionRow {
    app: String,
    version: String,
    #[serde(rename = "buildId")]
    build_id: String,
    state: String,
}

#[derive(Serialize)]
struct PhasedReleaseDeleteRow {
    id: String,
    #[serde(rename = "versionId")]
    version_id: String,
    version: String,
    deleted: bool,
}

pub async fn execute(args: &VersionArgs, global: &GlobalArgs) -> Result<()> {
    let ctx = AppStoreConnectContext::from_env()?;
    execute_with_context(&ctx, args, global).await
}

pub(crate) async fn execute_with_context(
    ctx: &AppStoreConnectContext,
    args: &VersionArgs,
    global: &GlobalArgs,
) -> Result<()> {
    match &args.command {
        VersionCommand::List(args) => list(ctx, args, global).await,
        VersionCommand::View(args) => view(ctx, args, global).await,
        VersionCommand::Create(args) => create(ctx, args, global).await,
        VersionCommand::Submit(args) => submit(ctx, args, global).await,
        VersionCommand::PhasedRelease(args) => phased_release(ctx, args, global).await,
    }
}

async fn list(
    ctx: &AppStoreConnectContext,
    args: &VersionListArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let app = resolve_app(ctx, &args.app).await?;
    let versions = list_versions_for_platform(
        ctx,
        &app.id,
        args.platform.as_deref(),
        global.limit,
        global.paginate,
    )
    .await?;
    print_versions(versions, global)
}

async fn view(
    ctx: &AppStoreConnectContext,
    args: &VersionViewArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let app = resolve_app(ctx, &args.app).await?;
    let version =
        resolve_version_for_platform(ctx, &app.id, &args.version, args.platform.as_deref()).await?;
    print_versions(vec![version], global)
}

async fn create(
    ctx: &AppStoreConnectContext,
    args: &VersionCreateArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let version_string = args.version.trim();
    if version_string.is_empty() {
        return Err(anyhow!("version string cannot be empty"));
    }
    let (release_type, earliest_release_date) = resolve_release_options(
        args.release_type.as_deref(),
        args.earliest_release_date.as_deref(),
    )?;

    let app = resolve_app(ctx, &args.app).await?;
    let build_id = match args.build.as_deref() {
        Some("latest") => Some(latest_build(ctx, &app.id, Some(version_string)).await?.id),
        Some(id) => Some(get_build(ctx, id).await?.id),
        None => None,
    };

    let mut created = create_version(
        ctx,
        &app.id,
        version_string,
        &args.platform,
        release_type.as_deref(),
        earliest_release_date.as_deref(),
        args.copyright.as_deref(),
        build_id.as_deref(),
    )
    .await?;

    if args.phased_release {
        let phased = enable_phased_release(ctx, &created).await?;
        created.phased_release_state = Some(phased.state);
    }

    print_versions(vec![created], global)
}

async fn submit(
    ctx: &AppStoreConnectContext,
    args: &VersionSubmitArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let timeout = parse_duration(&args.timeout)?;
    let app = resolve_app(ctx, &args.app).await?;
    let version =
        resolve_version_for_platform(ctx, &app.id, &args.version, args.platform.as_deref()).await?;
    let build = if args.build == "latest" {
        latest_build(ctx, &app.id, Some(&version.version)).await?
    } else {
        get_build(ctx, &args.build).await?
    };

    set_version_build(ctx, &version.id, &build.id).await?;
    let platform = (!version.platform.is_empty()).then_some(version.platform.as_str());
    let submission = create_submission(ctx, &app.id, platform).await?;
    add_submission_item(ctx, &submission.id, "appStoreVersions", &version.id).await?;
    let submitted = submit_submission(ctx, &submission.id).await?;

    let mut row = SubmissionRow {
        app: app.bundle_id,
        version: version.version,
        build_id: build.id,
        state: submitted.state,
    };

    if args.wait {
        row.state = wait_for_submission(ctx, &submission.id, timeout)
            .await?
            .state;
    }

    if global.json.is_some() {
        return print_json(&row, global.json.as_deref());
    }
    println!(
        "Submitted version {} for {} with build {}",
        row.version, row.app, row.build_id
    );
    println!("State: {}", row.state);
    Ok(())
}

async fn phased_release(
    ctx: &AppStoreConnectContext,
    args: &PhasedReleaseArgs,
    global: &GlobalArgs,
) -> Result<()> {
    match &args.command {
        PhasedReleaseCommand::View(target) => {
            let version = resolve_target_version(ctx, target).await?;
            let phased = get_phased_release(ctx, &version).await?.ok_or_else(|| {
                anyhow!(
                    "phased release is not enabled for version {} ({})",
                    version.version,
                    version.id
                )
            })?;
            print_phased_release(&phased, global)
        }
        PhasedReleaseCommand::Enable(target) => {
            let version = resolve_target_version(ctx, target).await?;
            let phased = enable_phased_release(ctx, &version).await?;
            print_phased_release(&phased, global)
        }
        PhasedReleaseCommand::Pause(target) => {
            let version = resolve_target_version(ctx, target).await?;
            let existing = require_phased_release(ctx, &version).await?;
            let updated =
                update_phased_release_state(ctx, &existing.id, &version, "PAUSED").await?;
            print_phased_release(&updated, global)
        }
        PhasedReleaseCommand::Resume(target) => {
            let version = resolve_target_version(ctx, target).await?;
            let existing = require_phased_release(ctx, &version).await?;
            let updated =
                update_phased_release_state(ctx, &existing.id, &version, "ACTIVE").await?;
            print_phased_release(&updated, global)
        }
        PhasedReleaseCommand::Complete(target) => {
            let version = resolve_target_version(ctx, target).await?;
            let existing = require_phased_release(ctx, &version).await?;
            let updated =
                update_phased_release_state(ctx, &existing.id, &version, "COMPLETE").await?;
            print_phased_release(&updated, global)
        }
        PhasedReleaseCommand::Delete(target) => {
            let version = resolve_target_version(ctx, target).await?;
            let existing = require_phased_release(ctx, &version).await?;
            delete_phased_release(ctx, &existing.id).await?;
            if global.json.is_some() {
                return print_json(
                    &PhasedReleaseDeleteRow {
                        id: existing.id,
                        version_id: version.id,
                        version: version.version,
                        deleted: true,
                    },
                    global.json.as_deref(),
                );
            }
            println!(
                "Removed phased release {} from version {} ({})",
                existing.id, version.version, version.id
            );
            Ok(())
        }
    }
}

async fn resolve_target_version(
    ctx: &AppStoreConnectContext,
    target: &PhasedReleaseTargetArgs,
) -> Result<VersionRow> {
    let app = resolve_app(ctx, &target.app).await?;
    resolve_version_for_platform(ctx, &app.id, &target.version, target.platform.as_deref()).await
}

async fn require_phased_release(
    ctx: &AppStoreConnectContext,
    version: &VersionRow,
) -> Result<PhasedReleaseRow> {
    get_phased_release(ctx, version).await?.ok_or_else(|| {
        anyhow!(
            "phased release is not enabled for version {} ({})",
            version.version,
            version.id
        )
    })
}

fn resolve_release_options(
    release_type: Option<&str>,
    earliest_release_date: Option<&str>,
) -> Result<(Option<String>, Option<String>)> {
    let normalized_date = earliest_release_date
        .map(str::trim)
        .filter(|value| !value.is_empty());

    if let Some(date) = normalized_date {
        chrono::DateTime::parse_from_rfc3339(date).map_err(|err| {
            anyhow!(
                "invalid `--earliest-release-date` `{date}`: expected RFC 3339 timestamp ({err})"
            )
        })?;
    }

    match (release_type, normalized_date) {
        (Some("SCHEDULED"), None) => Err(anyhow!(
            "`--earliest-release-date` is required when `--release-type` is `SCHEDULED`"
        )),
        (Some(other), Some(_)) if other != "SCHEDULED" => Err(anyhow!(
            "`--earliest-release-date` can only be used with `--release-type SCHEDULED` (got `{other}`)"
        )),
        (None, Some(date)) => Ok((Some("SCHEDULED".to_string()), Some(date.to_string()))),
        (Some(rt), date) => Ok((Some(rt.to_string()), date.map(str::to_string))),
        (None, None) => Ok((None, None)),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn create_version(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    version_string: &str,
    platform: &str,
    release_type: Option<&str>,
    earliest_release_date: Option<&str>,
    copyright: Option<&str>,
    build_id: Option<&str>,
) -> Result<VersionRow> {
    let mut attributes = Map::new();
    attributes.insert("platform".to_string(), Value::String(platform.to_string()));
    attributes.insert(
        "versionString".to_string(),
        Value::String(version_string.to_string()),
    );
    if let Some(release_type) = release_type {
        attributes.insert(
            "releaseType".to_string(),
            Value::String(release_type.to_string()),
        );
    }
    if let Some(earliest_release_date) = earliest_release_date {
        attributes.insert(
            "earliestReleaseDate".to_string(),
            Value::String(earliest_release_date.to_string()),
        );
    }
    if let Some(copyright) = copyright {
        attributes.insert(
            "copyright".to_string(),
            Value::String(copyright.to_string()),
        );
    }

    let mut relationships = Map::new();
    relationships.insert(
        "app".to_string(),
        json!({
            "data": {
                "type": "apps",
                "id": app_id,
            }
        }),
    );
    if let Some(build_id) = build_id {
        relationships.insert(
            "build".to_string(),
            json!({
                "data": {
                    "type": "builds",
                    "id": build_id,
                }
            }),
        );
    }

    let body = json!({
        "data": {
            "type": "appStoreVersions",
            "attributes": attributes,
            "relationships": relationships,
        }
    });

    let response = ctx
        .http
        .post(ctx.url("/v1/appStoreVersions"))
        .json(&body)
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    version_row(
        value
            .get("data")
            .ok_or_else(|| anyhow!("missing created version data"))?,
    )
}

pub async fn get_phased_release(
    ctx: &AppStoreConnectContext,
    version: &VersionRow,
) -> Result<Option<PhasedReleaseRow>> {
    let response = ctx
        .http
        .get(ctx.url(&format!(
            "/v1/appStoreVersions/{}/appStoreVersionPhasedRelease",
            version.id
        )))
        .send()
        .await?;
    if response.status().as_u16() == 404 {
        return Ok(None);
    }
    let value: Value = ensure_success(response).await?.json().await?;
    let Some(data) = value.get("data") else {
        return Ok(None);
    };
    if data.is_null() {
        return Ok(None);
    }
    Ok(Some(phased_release_row(data, version)?))
}

pub async fn enable_phased_release(
    ctx: &AppStoreConnectContext,
    version: &VersionRow,
) -> Result<PhasedReleaseRow> {
    let body = json!({
        "data": {
            "type": "appStoreVersionPhasedReleases",
            "attributes": {
                "phasedReleaseState": "INACTIVE"
            },
            "relationships": {
                "appStoreVersion": {
                    "data": {
                        "type": "appStoreVersions",
                        "id": version.id
                    }
                }
            }
        }
    });
    let response = ctx
        .http
        .post(ctx.url("/v1/appStoreVersionPhasedReleases"))
        .json(&body)
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    phased_release_row(
        value
            .get("data")
            .ok_or_else(|| anyhow!("missing phased release data"))?,
        version,
    )
}

pub async fn update_phased_release_state(
    ctx: &AppStoreConnectContext,
    phased_release_id: &str,
    version: &VersionRow,
    state: &str,
) -> Result<PhasedReleaseRow> {
    let body = json!({
        "data": {
            "type": "appStoreVersionPhasedReleases",
            "id": phased_release_id,
            "attributes": {
                "phasedReleaseState": state
            }
        }
    });
    let response = ctx
        .http
        .patch(ctx.url(&format!(
            "/v1/appStoreVersionPhasedReleases/{phased_release_id}"
        )))
        .json(&body)
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    phased_release_row(
        value
            .get("data")
            .ok_or_else(|| anyhow!("missing updated phased release data"))?,
        version,
    )
}

pub async fn delete_phased_release(
    ctx: &AppStoreConnectContext,
    phased_release_id: &str,
) -> Result<()> {
    let response = ctx
        .http
        .delete(ctx.url(&format!(
            "/v1/appStoreVersionPhasedReleases/{phased_release_id}"
        )))
        .send()
        .await?;
    ensure_success(response).await?;
    Ok(())
}

pub async fn list_versions(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    limit: Option<i64>,
) -> Result<Vec<VersionRow>> {
    list_versions_for_platform(ctx, app_id, None, limit, false).await
}

pub async fn list_versions_for_platform(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    platform: Option<&str>,
    limit: Option<i64>,
    paginate: bool,
) -> Result<Vec<VersionRow>> {
    let mut query: Vec<(&str, String)> = vec![("sort", "-createdDate".to_string())];
    if let Some(platform) = platform {
        query.push(("filter[platform]", platform.to_string()));
    }
    if let Some(limit) = limit {
        query.push(("limit", limit.to_string()));
    }

    let mut versions = Vec::new();
    let mut next_url: Option<String> = None;
    loop {
        let response = if let Some(url) = next_url.take() {
            ctx.http.get(url).send().await?
        } else {
            ctx.http
                .get(ctx.url(&format!("/v1/apps/{app_id}/appStoreVersions")))
                .query(&query)
                .send()
                .await?
        };
        let value: Value = ensure_success(response).await?.json().await?;
        let page = value
            .get("data")
            .and_then(Value::as_array)
            .unwrap_or(&Vec::new())
            .iter()
            .map(version_row)
            .collect::<Result<Vec<_>>>()?;
        versions.extend(page);

        if !paginate {
            break;
        }
        next_url = value
            .pointer("/links/next")
            .and_then(Value::as_str)
            .map(str::to_string);
        if next_url.is_none() {
            break;
        }
    }
    Ok(versions)
}

pub async fn resolve_version(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    version: &str,
) -> Result<VersionRow> {
    resolve_version_for_platform(ctx, app_id, version, None).await
}

pub async fn resolve_version_for_platform(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    version: &str,
    platform: Option<&str>,
) -> Result<VersionRow> {
    if looks_like_version_id(version) {
        let response = ctx
            .http
            .get(ctx.url(&format!("/v1/appStoreVersions/{version}")))
            .send()
            .await?;
        if response.status().is_success() {
            let value: Value = response.json().await?;
            return version_row(
                value
                    .get("data")
                    .ok_or_else(|| anyhow!("missing version data"))?,
            );
        }
    }

    let versions = list_versions_for_platform(ctx, app_id, platform, Some(200), true).await?;
    let matches = versions
        .into_iter()
        .filter(|row| row.version == version)
        .filter(|row| platform.is_none_or(|expected| row.platform == expected))
        .collect::<Vec<_>>();
    match matches.len() {
        0 => Err(anyhow!("version `{version}` not found")),
        1 => Ok(matches.into_iter().next().unwrap()),
        _ => Err(anyhow!(
            "version `{version}` matched multiple records; pass `--platform` or a version ID"
        )),
    }
}

fn looks_like_version_id(value: &str) -> bool {
    !value.is_empty()
        && (value.chars().all(|c| c.is_ascii_digit()) || uuid::Uuid::parse_str(value).is_ok())
}

async fn set_version_build(
    ctx: &AppStoreConnectContext,
    version_id: &str,
    build_id: &str,
) -> Result<()> {
    let body = json!({
        "data": {
            "type": "builds",
            "id": build_id
        }
    });
    let response = ctx
        .http
        .patch(ctx.url(&format!(
            "/v1/appStoreVersions/{version_id}/relationships/build"
        )))
        .json(&body)
        .send()
        .await?;
    ensure_success(response).await?;
    Ok(())
}

fn print_versions(versions: Vec<VersionRow>, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(&versions, global.json.as_deref());
    }
    let has_phased = versions.iter().any(|v| v.phased_release_state.is_some());
    if has_phased {
        let rows = versions
            .into_iter()
            .map(|version| {
                vec![
                    version.id,
                    version.version,
                    version.platform,
                    version.state,
                    version.release_type,
                    version.phased_release_state.unwrap_or_default(),
                ]
            })
            .collect::<Vec<_>>();
        print_table(
            &[
                "ID",
                "VERSION",
                "PLATFORM",
                "STATE",
                "RELEASE_TYPE",
                "PHASED_RELEASE",
            ],
            &rows,
        );
    } else {
        let rows = versions
            .into_iter()
            .map(|version| {
                vec![
                    version.id,
                    version.version,
                    version.platform,
                    version.state,
                    version.release_type,
                ]
            })
            .collect::<Vec<_>>();
        print_table(
            &["ID", "VERSION", "PLATFORM", "STATE", "RELEASE_TYPE"],
            &rows,
        );
    }
    Ok(())
}

fn print_phased_release(phased: &PhasedReleaseRow, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(phased, global.json.as_deref());
    }
    let rows = vec![vec![
        phased.id.clone(),
        phased.version.clone(),
        phased.platform.clone(),
        phased.state.clone(),
        phased
            .current_day_number
            .map(|day| day.to_string())
            .unwrap_or_default(),
        phased.start_date.clone(),
    ]];
    print_table(
        &["ID", "VERSION", "PLATFORM", "STATE", "DAY", "START"],
        &rows,
    );
    Ok(())
}

fn version_row(value: &Value) -> Result<VersionRow> {
    let attrs = value
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("missing version attributes"))?;
    let state = {
        let primary = attr_string(attrs, "appVersionState");
        if !primary.is_empty() {
            primary
        } else {
            attr_string(attrs, "appStoreState")
        }
    };
    Ok(VersionRow {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        version: attr_string(attrs, "versionString"),
        platform: attr_string(attrs, "platform"),
        state,
        release_type: attr_string(attrs, "releaseType"),
        earliest_release_date: attr_string(attrs, "earliestReleaseDate"),
        phased_release_state: None,
    })
}

fn phased_release_row(value: &Value, version: &VersionRow) -> Result<PhasedReleaseRow> {
    let attrs = value
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("missing phased release attributes"))?;
    Ok(PhasedReleaseRow {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        version_id: version.id.clone(),
        version: version.version.clone(),
        platform: version.platform.clone(),
        state: attr_string(attrs, "phasedReleaseState"),
        current_day_number: attrs.get("currentDayNumber").and_then(Value::as_i64),
        start_date: attr_string(attrs, "startDate"),
        total_pause_duration: attrs.get("totalPauseDuration").and_then(Value::as_i64),
    })
}

fn attr_string(attrs: &Map<String, Value>, key: &str) -> String {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

async fn ensure_success(response: reqwest::Response) -> Result<reqwest::Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.text().await.unwrap_or_default();
    if let Ok(value) = serde_json::from_str::<Value>(&body)
        && let Some(errors) = value.get("errors").and_then(Value::as_array)
    {
        let messages = errors
            .iter()
            .filter_map(|err| {
                let detail = err.get("detail").and_then(Value::as_str);
                let title = err.get("title").and_then(Value::as_str);
                match (title, detail) {
                    (Some(t), Some(d)) if !d.is_empty() => Some(format!("{t}: {d}")),
                    (_, Some(d)) if !d.is_empty() => Some(d.to_string()),
                    (Some(t), _) if !t.is_empty() => Some(t.to_string()),
                    _ => None,
                }
            })
            .collect::<Vec<_>>();
        if !messages.is_empty() {
            return Err(anyhow!(
                "App Store Connect API error ({status}): {}",
                messages.join("; ")
            ));
        }
    }
    if body.trim().is_empty() {
        Err(anyhow!("App Store Connect API error ({status})"))
    } else {
        Err(anyhow!(
            "App Store Connect API error ({status}): {}",
            body.trim()
        ))
    }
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
        args: VersionArgs,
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
                        201 => "Created",
                        204 => "No Content",
                        400 => "Bad Request",
                        404 => "Not Found",
                        409 => "Conflict",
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
            paginate: false,
            verbose: false,
            debug: false,
            no_color: false,
        }
    }

    #[test]
    fn parses_version_create_and_phased_release_commands() {
        let cli = TestCli::try_parse_from([
            "test",
            "create",
            "2.1.0",
            "--app",
            "com.example.app",
            "--platform",
            "IOS",
            "--release-type",
            "SCHEDULED",
            "--earliest-release-date",
            "2026-12-31T10:00:00Z",
            "--copyright",
            "2026 Acme Inc.",
            "--build",
            "latest",
            "--phased-release",
        ])
        .unwrap();
        let VersionCommand::Create(args) = cli.args.command else {
            panic!("expected create command");
        };
        assert_eq!(args.version, "2.1.0");
        assert_eq!(args.app, "com.example.app");
        assert_eq!(args.platform, "IOS");
        assert_eq!(args.release_type.as_deref(), Some("SCHEDULED"));
        assert_eq!(
            args.earliest_release_date.as_deref(),
            Some("2026-12-31T10:00:00Z")
        );
        assert_eq!(args.copyright.as_deref(), Some("2026 Acme Inc."));
        assert_eq!(args.build.as_deref(), Some("latest"));
        assert!(args.phased_release);

        let cli = TestCli::try_parse_from([
            "test",
            "phased-release",
            "pause",
            "2.1.0",
            "--app",
            "com.example.app",
            "--platform",
            "IOS",
        ])
        .unwrap();
        assert!(matches!(
            cli.args.command,
            VersionCommand::PhasedRelease(PhasedReleaseArgs {
                command: PhasedReleaseCommand::Pause(_)
            })
        ));

        assert!(
            TestCli::try_parse_from([
                "test",
                "create",
                "2.1.0",
                "--app",
                "com.example.app",
                "--release-type",
                "INVALID",
            ])
            .is_err()
        );
    }

    #[test]
    fn validates_release_type_and_earliest_release_date_combinations() {
        assert_eq!(
            resolve_release_options(Some("MANUAL"), None).unwrap(),
            (Some("MANUAL".to_string()), None)
        );
        assert_eq!(
            resolve_release_options(None, Some("2026-12-31T10:00:00Z")).unwrap(),
            (
                Some("SCHEDULED".to_string()),
                Some("2026-12-31T10:00:00Z".to_string())
            )
        );
        assert!(resolve_release_options(Some("SCHEDULED"), None).is_err());
        assert!(resolve_release_options(Some("MANUAL"), Some("2026-12-31T10:00:00Z")).is_err());
        assert!(resolve_release_options(Some("SCHEDULED"), Some("not-a-date")).is_err());
    }

    #[tokio::test]
    async fn creates_version_with_release_type_build_and_phased_release() {
        let (base_url, recorded) =
            spawn_mock_server(|req| match (req.method.as_str(), req.target.as_str()) {
                ("GET", "/v1/apps/1001") => MockResponse::json(
                    200,
                    json!({
                        "data": {
                            "id": "1001",
                            "type": "apps",
                            "attributes": {
                                "name": "Demo",
                                "bundleId": "com.example.demo",
                                "sku": "DEMO",
                                "primaryLocale": "en-US"
                            }
                        }
                    }),
                ),
                ("GET", "/v1/builds/build-42") => MockResponse::json(
                    200,
                    json!({
                        "data": {
                            "id": "build-42",
                            "type": "builds",
                            "attributes": {
                                "version": "42",
                                "processingState": "VALID",
                                "uploadedDate": "2026-12-05T10:00:00Z"
                            }
                        }
                    }),
                ),
                ("POST", "/v1/appStoreVersions") => MockResponse::json(
                    201,
                    json!({
                        "data": {
                            "id": "ver-210",
                            "type": "appStoreVersions",
                            "attributes": {
                                "platform": "IOS",
                                "versionString": "2.1.0",
                                "appVersionState": "PREPARE_FOR_SUBMISSION",
                                "releaseType": "MANUAL",
                                "copyright": "2026 Acme Inc."
                            }
                        }
                    }),
                ),
                ("POST", "/v1/appStoreVersionPhasedReleases") => MockResponse::json(
                    201,
                    json!({
                        "data": {
                            "id": "pr-210",
                            "type": "appStoreVersionPhasedReleases",
                            "attributes": {
                                "phasedReleaseState": "INACTIVE",
                                "currentDayNumber": 0
                            }
                        }
                    }),
                ),
                _ => MockResponse::json(404, json!({})),
            })
            .await;

        let ctx = AppStoreConnectContext::for_test(base_url);
        let args = VersionArgs {
            command: VersionCommand::Create(VersionCreateArgs {
                version: "2.1.0".to_string(),
                app: "1001".to_string(),
                platform: "IOS".to_string(),
                release_type: Some("MANUAL".to_string()),
                earliest_release_date: None,
                copyright: Some("2026 Acme Inc.".to_string()),
                build: Some("build-42".to_string()),
                phased_release: true,
            }),
        };

        execute_with_context(&ctx, &args, &default_global())
            .await
            .unwrap();

        let requests = recorded.lock().unwrap();
        let create_req = requests
            .iter()
            .find(|r| r.method == "POST" && r.target == "/v1/appStoreVersions")
            .unwrap();
        let create_body: Value = serde_json::from_str(&create_req.body).unwrap();
        assert_eq!(create_body["data"]["attributes"]["versionString"], "2.1.0");
        assert_eq!(create_body["data"]["attributes"]["platform"], "IOS");
        assert_eq!(create_body["data"]["attributes"]["releaseType"], "MANUAL");
        assert_eq!(
            create_body["data"]["attributes"]["copyright"],
            "2026 Acme Inc."
        );
        assert_eq!(
            create_body["data"]["relationships"]["app"]["data"]["id"],
            "1001"
        );
        assert_eq!(
            create_body["data"]["relationships"]["build"]["data"]["id"],
            "build-42"
        );

        let phased_req = requests
            .iter()
            .find(|r| r.method == "POST" && r.target == "/v1/appStoreVersionPhasedReleases")
            .unwrap();
        let phased_body: Value = serde_json::from_str(&phased_req.body).unwrap();
        assert_eq!(
            phased_body["data"]["attributes"]["phasedReleaseState"],
            "INACTIVE"
        );
        assert_eq!(
            phased_body["data"]["relationships"]["appStoreVersion"]["data"]["id"],
            "ver-210"
        );
    }

    #[tokio::test]
    async fn manages_phased_release_lifecycle_pause_resume_complete_delete() {
        let (base_url, recorded) =
            spawn_mock_server(|req| match (req.method.as_str(), req.target.as_str()) {
                ("GET", "/v1/apps/1001") => MockResponse::json(
                    200,
                    json!({
                        "data": {
                            "id": "1001",
                            "type": "apps",
                            "attributes": {
                                "name": "Demo",
                                "bundleId": "com.example.demo",
                                "sku": "DEMO",
                                "primaryLocale": "en-US"
                            }
                        }
                    }),
                ),
                ("GET", t) if t.starts_with("/v1/apps/1001/appStoreVersions") => {
                    MockResponse::json(
                        200,
                        json!({
                            "data": [{
                                "id": "ver-210",
                                "type": "appStoreVersions",
                                "attributes": {
                                    "platform": "IOS",
                                    "versionString": "2.1.0",
                                    "appVersionState": "READY_FOR_SALE",
                                    "releaseType": "AFTER_APPROVAL"
                                }
                            }]
                        }),
                    )
                }
                ("GET", "/v1/appStoreVersions/ver-210/appStoreVersionPhasedRelease") => {
                    MockResponse::json(
                        200,
                        json!({
                            "data": {
                                "id": "pr-210",
                                "type": "appStoreVersionPhasedReleases",
                                "attributes": {
                                    "phasedReleaseState": "ACTIVE",
                                    "currentDayNumber": 3,
                                    "startDate": "2026-12-01T00:00:00Z",
                                    "totalPauseDuration": 0
                                }
                            }
                        }),
                    )
                }
                ("PATCH", "/v1/appStoreVersionPhasedReleases/pr-210") => {
                    let parsed: Value = serde_json::from_str(&req.body).unwrap();
                    let new_state = parsed["data"]["attributes"]["phasedReleaseState"]
                        .as_str()
                        .unwrap_or("ACTIVE");
                    MockResponse::json(
                        200,
                        json!({
                            "data": {
                                "id": "pr-210",
                                "type": "appStoreVersionPhasedReleases",
                                "attributes": {
                                    "phasedReleaseState": new_state,
                                    "currentDayNumber": 3,
                                    "startDate": "2026-12-01T00:00:00Z",
                                    "totalPauseDuration": 1
                                }
                            }
                        }),
                    )
                }
                ("DELETE", "/v1/appStoreVersionPhasedReleases/pr-210") => {
                    MockResponse::no_content()
                }
                _ => MockResponse::json(404, json!({})),
            })
            .await;

        let ctx = AppStoreConnectContext::for_test(base_url);
        let make_target = || PhasedReleaseTargetArgs {
            version: "2.1.0".to_string(),
            app: "1001".to_string(),
            platform: Some("IOS".to_string()),
        };

        for command in [
            PhasedReleaseCommand::View(make_target()),
            PhasedReleaseCommand::Pause(make_target()),
            PhasedReleaseCommand::Resume(make_target()),
            PhasedReleaseCommand::Complete(make_target()),
            PhasedReleaseCommand::Delete(make_target()),
        ] {
            execute_with_context(
                &ctx,
                &VersionArgs {
                    command: VersionCommand::PhasedRelease(PhasedReleaseArgs { command }),
                },
                &default_global(),
            )
            .await
            .unwrap();
        }

        let requests = recorded.lock().unwrap();
        let patch_states: Vec<String> = requests
            .iter()
            .filter(|r| {
                r.method == "PATCH" && r.target == "/v1/appStoreVersionPhasedReleases/pr-210"
            })
            .map(|r| {
                serde_json::from_str::<Value>(&r.body).unwrap()["data"]["attributes"]
                    ["phasedReleaseState"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(patch_states, vec!["PAUSED", "ACTIVE", "COMPLETE"]);
        assert!(requests.iter().any(|r| {
            r.method == "DELETE" && r.target == "/v1/appStoreVersionPhasedReleases/pr-210"
        }));
    }

    #[tokio::test]
    async fn creates_scheduled_version_and_handles_missing_phased_release() {
        let (base_url, recorded) =
            spawn_mock_server(|req| match (req.method.as_str(), req.target.as_str()) {
                ("GET", "/v1/apps/1001") => MockResponse::json(
                    200,
                    json!({
                        "data": {
                            "id": "1001",
                            "type": "apps",
                            "attributes": {
                                "name": "Demo",
                                "bundleId": "com.example.demo",
                                "sku": "DEMO",
                                "primaryLocale": "en-US"
                            }
                        }
                    }),
                ),
                ("POST", "/v1/appStoreVersions") => MockResponse::json(
                    201,
                    json!({
                        "data": {
                            "id": "ver-300",
                            "type": "appStoreVersions",
                            "attributes": {
                                "platform": "MAC_OS",
                                "versionString": "3.0.0",
                                "appVersionState": "PREPARE_FOR_SUBMISSION",
                                "releaseType": "SCHEDULED",
                                "earliestReleaseDate": "2026-12-31T10:00:00Z"
                            }
                        }
                    }),
                ),
                ("GET", "/v1/appStoreVersions/123456") => MockResponse::json(
                    200,
                    json!({
                        "data": {
                            "id": "123456",
                            "type": "appStoreVersions",
                            "attributes": {
                                "platform": "IOS",
                                "versionString": "3.0.0",
                                "appVersionState": "PREPARE_FOR_SUBMISSION"
                            }
                        }
                    }),
                ),
                ("GET", "/v1/appStoreVersions/123456/appStoreVersionPhasedRelease") => {
                    MockResponse::json(404, json!({}))
                }
                ("POST", "/v1/appStoreVersionPhasedReleases") => MockResponse::json(
                    201,
                    json!({
                        "data": {
                            "id": "pr-300",
                            "type": "appStoreVersionPhasedReleases",
                            "attributes": {
                                "phasedReleaseState": "INACTIVE"
                            }
                        }
                    }),
                ),
                _ => MockResponse::json(404, json!({})),
            })
            .await;

        let ctx = AppStoreConnectContext::for_test(base_url);

        // Passing --earliest-release-date without --release-type implies SCHEDULED.
        execute_with_context(
            &ctx,
            &VersionArgs {
                command: VersionCommand::Create(VersionCreateArgs {
                    version: "3.0.0".to_string(),
                    app: "1001".to_string(),
                    platform: "MAC_OS".to_string(),
                    release_type: None,
                    earliest_release_date: Some("2026-12-31T10:00:00Z".to_string()),
                    copyright: None,
                    build: None,
                    phased_release: false,
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        // View phased release when not enabled returns a clear error.
        let err = execute_with_context(
            &ctx,
            &VersionArgs {
                command: VersionCommand::PhasedRelease(PhasedReleaseArgs {
                    command: PhasedReleaseCommand::View(PhasedReleaseTargetArgs {
                        version: "123456".to_string(),
                        app: "1001".to_string(),
                        platform: None,
                    }),
                }),
            },
            &default_global(),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("phased release is not enabled"), "{err}");

        // Enable phased release succeeds.
        execute_with_context(
            &ctx,
            &VersionArgs {
                command: VersionCommand::PhasedRelease(PhasedReleaseArgs {
                    command: PhasedReleaseCommand::Enable(PhasedReleaseTargetArgs {
                        version: "123456".to_string(),
                        app: "1001".to_string(),
                        platform: None,
                    }),
                }),
            },
            &default_global(),
        )
        .await
        .unwrap();

        let requests = recorded.lock().unwrap();
        let create_req = requests
            .iter()
            .find(|r| r.method == "POST" && r.target == "/v1/appStoreVersions")
            .unwrap();
        let body: Value = serde_json::from_str(&create_req.body).unwrap();
        assert_eq!(body["data"]["attributes"]["releaseType"], "SCHEDULED");
        assert_eq!(
            body["data"]["attributes"]["earliestReleaseDate"],
            "2026-12-31T10:00:00Z"
        );
    }
}
