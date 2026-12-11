use crate::cli::GlobalArgs;
use crate::cli::commands::app::resolve_app;
use crate::cli::commands::build::{parse_duration, wait_for_build};
use crate::{AppStoreConnectContext, print_json, print_table};
use anyhow::{Result, anyhow};
use clap::{Args, Subcommand};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::cmp::Ordering;
use std::collections::HashMap;

const PLATFORMS: [&str; 4] = ["IOS", "MAC_OS", "TV_OS", "VISION_OS"];

#[derive(Args, Debug)]
pub struct TestFlightArgs {
    #[command(subcommand)]
    pub command: TestFlightCommand,
}

#[derive(Subcommand, Debug)]
pub enum TestFlightCommand {
    #[command(
        name = "latest-build",
        about = "Query the latest TestFlight build number for an app"
    )]
    LatestBuild(LatestBuildArgs),
    #[command(about = "Distribute a build to TestFlight beta groups")]
    Distribute(DistributeArgs),
    #[command(about = "Manage TestFlight beta groups, testers, and group builds")]
    Group(GroupArgs),
}

#[derive(Args, Debug)]
pub struct LatestBuildArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "version")]
    pub version: Option<String>,
    #[arg(long = "platform", value_parser = PLATFORMS)]
    pub platform: Option<String>,
    /// Fallback build number when no builds exist yet (for example `0`).
    #[arg(long = "initial")]
    pub initial: Option<String>,
    /// Print the incremented next build number for CI workflows.
    #[arg(long = "next", default_value_t = false)]
    pub next: bool,
}

#[derive(Args, Debug)]
pub struct DistributeArgs {
    #[arg(long = "app")]
    pub app: String,
    /// Build ID or `latest` (default).
    #[arg(long = "build", default_value = "latest")]
    pub build: String,
    /// Filter marketing version when resolving `--build latest`.
    #[arg(long = "version")]
    pub version: Option<String>,
    /// Filter platform when resolving `--build latest`.
    #[arg(long = "platform", value_parser = PLATFORMS)]
    pub platform: Option<String>,
    /// Beta group name or ID to distribute the build to (repeatable).
    #[arg(long = "group", value_name = "GROUP")]
    pub groups: Vec<String>,
    /// TestFlight "What's New" release notes for the build.
    #[arg(long = "changelog", alias = "whats-new")]
    pub changelog: Option<String>,
    /// Locale for `--changelog` (for example `en-US` or `zh-Hans`).
    #[arg(long = "locale", default_value = "en-US")]
    pub locale: String,
    /// Enable automatic TestFlight notifications to testers.
    #[arg(long = "notify", default_value_t = false, overrides_with = "no_notify")]
    pub notify: bool,
    /// Disable automatic TestFlight notifications to testers.
    #[arg(long = "no-notify", default_value_t = false, overrides_with = "notify")]
    pub no_notify: bool,
    /// Submit the build for TestFlight Beta App Review.
    #[arg(long = "submit-review", default_value_t = false)]
    pub submit_review: bool,
    /// Set export compliance (`usesNonExemptEncryption`) on the build.
    #[arg(long = "uses-non-exempt-encryption")]
    pub uses_non_exempt_encryption: Option<bool>,
    /// Wait for the build to finish processing before distributing.
    #[arg(long = "wait", default_value_t = false)]
    pub wait: bool,
    /// Maximum time to wait when `--wait` is set (for example `30m` or `600s`).
    #[arg(long = "timeout", default_value = "30m")]
    pub timeout: String,
}

impl DistributeArgs {
    fn auto_notify(&self) -> Option<bool> {
        if self.notify {
            Some(true)
        } else if self.no_notify {
            Some(false)
        } else {
            None
        }
    }
}

#[derive(Args, Debug)]
pub struct GroupArgs {
    #[command(subcommand)]
    pub command: GroupCommand,
}

#[derive(Subcommand, Debug)]
pub enum GroupCommand {
    #[command(about = "List TestFlight beta groups for an app")]
    List(GroupListArgs),
    #[command(about = "View a TestFlight beta group")]
    View(GroupViewArgs),
    #[command(about = "Create a TestFlight beta group")]
    Create(GroupCreateArgs),
    #[command(about = "Delete a TestFlight beta group")]
    Delete(GroupDeleteArgs),
    #[command(about = "List beta testers in a TestFlight beta group")]
    Testers(GroupTestersArgs),
    #[command(name = "add-tester", about = "Add a tester to a TestFlight beta group")]
    AddTester(GroupAddTesterArgs),
    #[command(
        name = "remove-tester",
        about = "Remove a tester from a TestFlight beta group"
    )]
    RemoveTester(GroupRemoveTesterArgs),
    #[command(name = "add-build", about = "Add a build to a TestFlight beta group")]
    AddBuild(GroupBuildArgs),
    #[command(
        name = "remove-build",
        about = "Remove a build from a TestFlight beta group"
    )]
    RemoveBuild(GroupBuildArgs),
}

#[derive(Args, Debug)]
pub struct GroupListArgs {
    #[arg(long = "app")]
    pub app: String,
}

#[derive(Args, Debug)]
pub struct GroupViewArgs {
    #[arg(value_name = "GROUP")]
    pub group: String,
    #[arg(long = "app")]
    pub app: Option<String>,
}

#[derive(Args, Debug)]
pub struct GroupCreateArgs {
    #[arg(long = "app")]
    pub app: String,
    #[arg(long = "name")]
    pub name: String,
    #[arg(long = "internal", default_value_t = false)]
    pub internal: bool,
    #[arg(long = "public-link", default_value_t = false)]
    pub public_link: bool,
    #[arg(long = "public-link-limit")]
    pub public_link_limit: Option<i64>,
    #[arg(
        long = "feedback",
        default_value_t = false,
        overrides_with = "no_feedback"
    )]
    pub feedback: bool,
    #[arg(
        long = "no-feedback",
        default_value_t = false,
        overrides_with = "feedback"
    )]
    pub no_feedback: bool,
}

impl GroupCreateArgs {
    fn feedback_enabled(&self) -> Option<bool> {
        if self.feedback {
            Some(true)
        } else if self.no_feedback {
            Some(false)
        } else {
            None
        }
    }
}

#[derive(Args, Debug)]
pub struct GroupDeleteArgs {
    #[arg(value_name = "GROUP")]
    pub group: String,
    #[arg(long = "app")]
    pub app: Option<String>,
}

#[derive(Args, Debug)]
pub struct GroupTestersArgs {
    #[arg(value_name = "GROUP")]
    pub group: String,
    #[arg(long = "app")]
    pub app: Option<String>,
}

#[derive(Args, Debug)]
pub struct GroupAddTesterArgs {
    #[arg(value_name = "GROUP")]
    pub group: String,
    #[arg(long = "email")]
    pub email: String,
    #[arg(long = "first-name")]
    pub first_name: Option<String>,
    #[arg(long = "last-name")]
    pub last_name: Option<String>,
    #[arg(long = "app")]
    pub app: Option<String>,
}

#[derive(Args, Debug)]
pub struct GroupRemoveTesterArgs {
    #[arg(value_name = "GROUP")]
    pub group: String,
    /// Tester email address or App Store Connect beta tester ID.
    #[arg(long = "tester")]
    pub tester: String,
    #[arg(long = "app")]
    pub app: Option<String>,
}

#[derive(Args, Debug)]
pub struct GroupBuildArgs {
    #[arg(value_name = "GROUP")]
    pub group: String,
    #[arg(long = "build")]
    pub build: String,
    #[arg(long = "app")]
    pub app: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct LatestBuildRow {
    pub id: String,
    pub version: String,
    #[serde(rename = "buildNumber")]
    pub build_number: String,
    #[serde(rename = "nextBuildNumber", skip_serializing_if = "Option::is_none")]
    pub next_build_number: Option<String>,
    pub platform: String,
    #[serde(rename = "processingState")]
    pub processing_state: String,
    #[serde(rename = "uploadedDate")]
    pub uploaded_date: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct DistributeSummary {
    pub app: String,
    #[serde(rename = "buildId")]
    pub build_id: String,
    pub version: String,
    #[serde(rename = "buildNumber")]
    pub build_number: String,
    pub groups: Vec<String>,
    #[serde(rename = "changelogLocale", skip_serializing_if = "Option::is_none")]
    pub changelog_locale: Option<String>,
    #[serde(rename = "autoNotify", skip_serializing_if = "Option::is_none")]
    pub auto_notify: Option<bool>,
    #[serde(rename = "betaReviewState", skip_serializing_if = "Option::is_none")]
    pub beta_review_state: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct BetaGroupRow {
    pub id: String,
    pub name: String,
    #[serde(rename = "isInternalGroup")]
    pub is_internal: bool,
    #[serde(rename = "publicLinkEnabled")]
    pub public_link_enabled: bool,
    #[serde(rename = "publicLink")]
    pub public_link: String,
    #[serde(rename = "createdDate")]
    pub created_date: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct BetaTesterRow {
    pub id: String,
    pub email: String,
    #[serde(rename = "firstName")]
    pub first_name: String,
    #[serde(rename = "lastName")]
    pub last_name: String,
    pub state: String,
    #[serde(rename = "inviteType")]
    pub invite_type: String,
}

pub async fn execute(args: &TestFlightArgs, global: &GlobalArgs) -> Result<()> {
    let ctx = AppStoreConnectContext::from_env()?;
    execute_with_context(&ctx, args, global).await
}

pub(crate) async fn execute_with_context(
    ctx: &AppStoreConnectContext,
    args: &TestFlightArgs,
    global: &GlobalArgs,
) -> Result<()> {
    match &args.command {
        TestFlightCommand::LatestBuild(args) => latest_build_command(ctx, args, global).await,
        TestFlightCommand::Distribute(args) => distribute_command(ctx, args, global).await,
        TestFlightCommand::Group(args) => execute_group(ctx, args, global).await,
    }
}

async fn execute_group(
    ctx: &AppStoreConnectContext,
    args: &GroupArgs,
    global: &GlobalArgs,
) -> Result<()> {
    match &args.command {
        GroupCommand::List(args) => group_list_command(ctx, args, global).await,
        GroupCommand::View(args) => group_view_command(ctx, args, global).await,
        GroupCommand::Create(args) => group_create_command(ctx, args, global).await,
        GroupCommand::Delete(args) => group_delete_command(ctx, args).await,
        GroupCommand::Testers(args) => group_testers_command(ctx, args, global).await,
        GroupCommand::AddTester(args) => group_add_tester_command(ctx, args, global).await,
        GroupCommand::RemoveTester(args) => group_remove_tester_command(ctx, args).await,
        GroupCommand::AddBuild(args) => group_add_build_command(ctx, args).await,
        GroupCommand::RemoveBuild(args) => group_remove_build_command(ctx, args).await,
    }
}

async fn latest_build_command(
    ctx: &AppStoreConnectContext,
    args: &LatestBuildArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let app = resolve_app(ctx, &args.app).await?;
    let row = fetch_latest_testflight_build(
        ctx,
        &app.id,
        args.version.as_deref(),
        args.platform.as_deref(),
        args.initial.as_deref(),
        global.paginate,
    )
    .await?;

    if args.next {
        let next = increment_build_number(&row.build_number)?;
        if global.json.is_some() {
            let mut row = row;
            row.next_build_number = Some(next);
            return print_json(&row, global.json.as_deref());
        }
        println!("{next}");
        return Ok(());
    }

    if global.json.is_some() {
        return print_json(&row, global.json.as_deref());
    }
    print_table(
        &["ID", "VERSION", "BUILD", "PLATFORM", "STATE", "UPLOADED"],
        &[vec![
            row.id,
            row.version,
            row.build_number,
            row.platform,
            row.processing_state,
            row.uploaded_date,
        ]],
    );
    Ok(())
}

async fn distribute_command(
    ctx: &AppStoreConnectContext,
    args: &DistributeArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let auto_notify = args.auto_notify();
    if args.groups.is_empty()
        && args.changelog.is_none()
        && !args.submit_review
        && args.uses_non_exempt_encryption.is_none()
        && auto_notify.is_none()
    {
        return Err(anyhow!(
            "specify at least one distribution action (for example `--group`, `--changelog`, or `--submit-review`)"
        ));
    }

    let app = resolve_app(ctx, &args.app).await?;
    let mut build = if args.build == "latest" {
        fetch_latest_testflight_build(
            ctx,
            &app.id,
            args.version.as_deref(),
            args.platform.as_deref(),
            None,
            global.paginate,
        )
        .await?
    } else {
        get_testflight_build(ctx, &args.build).await?
    };

    if args.wait {
        let timeout = parse_duration(&args.timeout)?;
        let waited = wait_for_build(ctx, &build.id, timeout).await?;
        build.processing_state = waited.processing_state;
    }

    if let Some(uses_encryption) = args.uses_non_exempt_encryption {
        set_build_encryption(ctx, &build.id, uses_encryption).await?;
    }

    let changelog_locale = if let Some(changelog) = args.changelog.as_deref() {
        upsert_beta_build_localization(ctx, &build.id, &args.locale, changelog).await?;
        Some(args.locale.clone())
    } else {
        None
    };

    if let Some(enabled) = auto_notify {
        set_build_auto_notify(ctx, &build.id, enabled).await?;
    }

    let mut resolved_groups = Vec::new();
    if !args.groups.is_empty() {
        for group_ref in &args.groups {
            let group = resolve_beta_group(ctx, Some(&app.id), group_ref).await?;
            resolved_groups.push(group);
        }
        let group_ids = resolved_groups
            .iter()
            .map(|group| group.id.as_str())
            .collect::<Vec<_>>();
        add_build_to_beta_groups(ctx, &build.id, &group_ids).await?;
    }

    let beta_review_state = if args.submit_review {
        Some(submit_beta_app_review(ctx, &build.id).await?)
    } else {
        None
    };

    let summary = DistributeSummary {
        app: app.bundle_id,
        build_id: build.id,
        version: build.version,
        build_number: build.build_number,
        groups: resolved_groups.into_iter().map(|g| g.name).collect(),
        changelog_locale,
        auto_notify,
        beta_review_state,
    };

    if global.json.is_some() {
        return print_json(&summary, global.json.as_deref());
    }

    println!(
        "Distributed build {} ({}) for {}",
        summary.build_number, summary.build_id, summary.app
    );
    if !summary.groups.is_empty() {
        println!("Groups: {}", summary.groups.join(", "));
    }
    if let Some(locale) = &summary.changelog_locale {
        println!("Changelog updated ({locale})");
    }
    if let Some(enabled) = summary.auto_notify {
        println!("Auto-notify: {enabled}");
    }
    if let Some(state) = &summary.beta_review_state {
        println!("Beta review state: {state}");
    }
    Ok(())
}

async fn group_list_command(
    ctx: &AppStoreConnectContext,
    args: &GroupListArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let app = resolve_app(ctx, &args.app).await?;
    let groups = list_beta_groups(ctx, &app.id, global.limit, global.paginate).await?;
    print_beta_groups(groups, global)
}

async fn group_view_command(
    ctx: &AppStoreConnectContext,
    args: &GroupViewArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let app_id = resolve_optional_app_id(ctx, args.app.as_deref()).await?;
    let group = resolve_beta_group(ctx, app_id.as_deref(), &args.group).await?;
    print_beta_groups(vec![group], global)
}

async fn group_create_command(
    ctx: &AppStoreConnectContext,
    args: &GroupCreateArgs,
    global: &GlobalArgs,
) -> Result<()> {
    if args.internal && (args.public_link || args.public_link_limit.is_some()) {
        return Err(anyhow!(
            "`--public-link` and `--public-link-limit` cannot be used with `--internal`"
        ));
    }
    let app = resolve_app(ctx, &args.app).await?;
    let group = create_beta_group(
        ctx,
        &app.id,
        &args.name,
        args.internal,
        args.public_link,
        args.public_link_limit,
        args.feedback_enabled(),
    )
    .await?;
    print_beta_groups(vec![group], global)
}

async fn group_delete_command(ctx: &AppStoreConnectContext, args: &GroupDeleteArgs) -> Result<()> {
    let app_id = resolve_optional_app_id(ctx, args.app.as_deref()).await?;
    let group = resolve_beta_group(ctx, app_id.as_deref(), &args.group).await?;
    delete_beta_group(ctx, &group.id).await?;
    println!("Deleted beta group {} ({})", group.name, group.id);
    Ok(())
}

async fn group_testers_command(
    ctx: &AppStoreConnectContext,
    args: &GroupTestersArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let app_id = resolve_optional_app_id(ctx, args.app.as_deref()).await?;
    let group = resolve_beta_group(ctx, app_id.as_deref(), &args.group).await?;
    let testers = list_beta_group_testers(ctx, &group.id, global.limit, global.paginate).await?;
    print_beta_testers(testers, global)
}

async fn group_add_tester_command(
    ctx: &AppStoreConnectContext,
    args: &GroupAddTesterArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let app_id = resolve_optional_app_id(ctx, args.app.as_deref()).await?;
    let group = resolve_beta_group(ctx, app_id.as_deref(), &args.group).await?;
    let tester = add_tester_to_beta_group(
        ctx,
        &group.id,
        &args.email,
        args.first_name.as_deref(),
        args.last_name.as_deref(),
    )
    .await?;
    print_beta_testers(vec![tester], global)
}

async fn group_remove_tester_command(
    ctx: &AppStoreConnectContext,
    args: &GroupRemoveTesterArgs,
) -> Result<()> {
    let app_id = resolve_optional_app_id(ctx, args.app.as_deref()).await?;
    let group = resolve_beta_group(ctx, app_id.as_deref(), &args.group).await?;
    let tester_id = resolve_beta_tester_id(ctx, &args.tester).await?;
    remove_tester_from_beta_group(ctx, &group.id, &tester_id).await?;
    println!(
        "Removed tester {} from beta group {} ({})",
        args.tester, group.name, group.id
    );
    Ok(())
}

async fn group_add_build_command(
    ctx: &AppStoreConnectContext,
    args: &GroupBuildArgs,
) -> Result<()> {
    let app_id = resolve_optional_app_id(ctx, args.app.as_deref()).await?;
    let group = resolve_beta_group(ctx, app_id.as_deref(), &args.group).await?;
    add_build_to_beta_group(ctx, &group.id, &args.build).await?;
    println!(
        "Added build {} to beta group {} ({})",
        args.build, group.name, group.id
    );
    Ok(())
}

async fn group_remove_build_command(
    ctx: &AppStoreConnectContext,
    args: &GroupBuildArgs,
) -> Result<()> {
    let app_id = resolve_optional_app_id(ctx, args.app.as_deref()).await?;
    let group = resolve_beta_group(ctx, app_id.as_deref(), &args.group).await?;
    remove_build_from_beta_group(ctx, &group.id, &args.build).await?;
    println!(
        "Removed build {} from beta group {} ({})",
        args.build, group.name, group.id
    );
    Ok(())
}

async fn resolve_optional_app_id(
    ctx: &AppStoreConnectContext,
    app: Option<&str>,
) -> Result<Option<String>> {
    match app {
        Some(app) => Ok(Some(resolve_app(ctx, app).await?.id)),
        None => Ok(None),
    }
}

pub async fn fetch_latest_testflight_build(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    version: Option<&str>,
    platform: Option<&str>,
    initial: Option<&str>,
    paginate: bool,
) -> Result<LatestBuildRow> {
    let mut query: Vec<(&str, String)> = vec![
        ("filter[app]", app_id.to_string()),
        ("include", "preReleaseVersion".to_string()),
        ("sort", "-uploadedDate".to_string()),
        ("limit", "200".to_string()),
    ];
    if let Some(version) = version {
        query.push(("filter[preReleaseVersion.version]", version.to_string()));
    }
    if let Some(platform) = platform {
        query.push(("filter[preReleaseVersion.platform]", platform.to_string()));
    }

    let mut builds = Vec::new();
    let mut next_url: Option<String> = None;
    loop {
        let response = if let Some(url) = next_url.take() {
            ctx.http.get(url).send().await?
        } else {
            ctx.http
                .get(ctx.url("/v1/builds"))
                .query(&query)
                .send()
                .await?
        };
        let value: Value = ensure_success(response).await?.json().await?;
        builds.extend(parse_builds_response(&value)?);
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

    if let Some(best) = select_latest_build(builds) {
        return Ok(best);
    }

    if let Some(initial) = initial {
        return Ok(LatestBuildRow {
            id: String::new(),
            version: version.unwrap_or_default().to_string(),
            build_number: initial.to_string(),
            next_build_number: increment_build_number(initial).ok(),
            platform: platform.unwrap_or_default().to_string(),
            processing_state: String::new(),
            uploaded_date: String::new(),
        });
    }

    Err(anyhow!("no TestFlight build found for app {app_id}"))
}

async fn get_testflight_build(
    ctx: &AppStoreConnectContext,
    build_id: &str,
) -> Result<LatestBuildRow> {
    let response = ctx
        .http
        .get(ctx.url(&format!("/v1/builds/{build_id}")))
        .query(&[("include", "preReleaseVersion")])
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    let included = extract_prerelease_versions(&value);
    let data = value
        .get("data")
        .ok_or_else(|| anyhow!("missing build data for `{build_id}`"))?;
    parse_build_item(data, &included)
}

async fn set_build_encryption(
    ctx: &AppStoreConnectContext,
    build_id: &str,
    uses_non_exempt_encryption: bool,
) -> Result<()> {
    let body = json!({
        "data": {
            "type": "builds",
            "id": build_id,
            "attributes": {
                "usesNonExemptEncryption": uses_non_exempt_encryption
            }
        }
    });
    let response = ctx
        .http
        .patch(ctx.url(&format!("/v1/builds/{build_id}")))
        .json(&body)
        .send()
        .await?;
    ensure_success(response).await?;
    Ok(())
}

async fn upsert_beta_build_localization(
    ctx: &AppStoreConnectContext,
    build_id: &str,
    locale: &str,
    whats_new: &str,
) -> Result<()> {
    let response = ctx
        .http
        .get(ctx.url(&format!("/v1/builds/{build_id}/betaBuildLocalizations")))
        .query(&[("limit", "200")])
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    let existing_id = value
        .get("data")
        .and_then(Value::as_array)
        .and_then(|items| {
            items.iter().find_map(|item| {
                let item_locale = item.pointer("/attributes/locale").and_then(Value::as_str)?;
                if item_locale == locale {
                    item.get("id").and_then(Value::as_str).map(str::to_string)
                } else {
                    None
                }
            })
        });

    if let Some(localization_id) = existing_id {
        let body = json!({
            "data": {
                "type": "betaBuildLocalizations",
                "id": localization_id,
                "attributes": {
                    "whatsNew": whats_new
                }
            }
        });
        let response = ctx
            .http
            .patch(ctx.url(&format!("/v1/betaBuildLocalizations/{localization_id}")))
            .json(&body)
            .send()
            .await?;
        ensure_success(response).await?;
    } else {
        let body = json!({
            "data": {
                "type": "betaBuildLocalizations",
                "attributes": {
                    "locale": locale,
                    "whatsNew": whats_new
                },
                "relationships": {
                    "build": {
                        "data": {
                            "type": "builds",
                            "id": build_id
                        }
                    }
                }
            }
        });
        let response = ctx
            .http
            .post(ctx.url("/v1/betaBuildLocalizations"))
            .json(&body)
            .send()
            .await?;
        ensure_success(response).await?;
    }
    Ok(())
}

async fn set_build_auto_notify(
    ctx: &AppStoreConnectContext,
    build_id: &str,
    enabled: bool,
) -> Result<()> {
    let response = ctx
        .http
        .get(ctx.url(&format!("/v1/builds/{build_id}/buildBetaDetail")))
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    let detail_id = value
        .pointer("/data/id")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("missing buildBetaDetail id for build `{build_id}`"))?;

    let body = json!({
        "data": {
            "type": "buildBetaDetails",
            "id": detail_id,
            "attributes": {
                "autoNotifyEnabled": enabled
            }
        }
    });
    let response = ctx
        .http
        .patch(ctx.url(&format!("/v1/buildBetaDetails/{detail_id}")))
        .json(&body)
        .send()
        .await?;
    ensure_success(response).await?;
    Ok(())
}

async fn add_build_to_beta_groups(
    ctx: &AppStoreConnectContext,
    build_id: &str,
    group_ids: &[&str],
) -> Result<()> {
    let data = group_ids
        .iter()
        .map(|id| json!({ "type": "betaGroups", "id": id }))
        .collect::<Vec<_>>();
    let body = json!({ "data": data });
    let response = ctx
        .http
        .post(ctx.url(&format!("/v1/builds/{build_id}/relationships/betaGroups")))
        .json(&body)
        .send()
        .await?;
    ensure_success(response).await?;
    Ok(())
}

async fn submit_beta_app_review(ctx: &AppStoreConnectContext, build_id: &str) -> Result<String> {
    let body = json!({
        "data": {
            "type": "betaAppReviewSubmissions",
            "relationships": {
                "build": {
                    "data": {
                        "type": "builds",
                        "id": build_id
                    }
                }
            }
        }
    });
    let response = ctx
        .http
        .post(ctx.url("/v1/betaAppReviewSubmissions"))
        .json(&body)
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    Ok(value
        .pointer("/data/attributes/betaReviewState")
        .and_then(Value::as_str)
        .unwrap_or("WAITING_FOR_REVIEW")
        .to_string())
}

pub async fn list_beta_groups(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    limit: Option<i64>,
    paginate: bool,
) -> Result<Vec<BetaGroupRow>> {
    let mut groups = Vec::new();
    let mut next_url: Option<String> = None;
    loop {
        let response = if let Some(url) = next_url.take() {
            ctx.http.get(url).send().await?
        } else {
            let mut request = ctx
                .http
                .get(ctx.url(&format!("/v1/apps/{app_id}/betaGroups")));
            if let Some(limit) = limit {
                request = request.query(&[("limit", limit)]);
            }
            request.send().await?
        };
        let value: Value = ensure_success(response).await?.json().await?;
        let items = value
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for item in &items {
            groups.push(beta_group_row(item)?);
        }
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
    Ok(groups)
}

async fn resolve_beta_group(
    ctx: &AppStoreConnectContext,
    app_id: Option<&str>,
    group_ref: &str,
) -> Result<BetaGroupRow> {
    if looks_like_asc_id(group_ref) {
        let response = ctx
            .http
            .get(ctx.url(&format!("/v1/betaGroups/{group_ref}")))
            .send()
            .await?;
        if response.status().is_success() {
            let value: Value = response.json().await?;
            return beta_group_row(
                value
                    .get("data")
                    .ok_or_else(|| anyhow!("missing beta group data"))?,
            );
        }
    }

    let Some(app_id) = app_id else {
        return Err(anyhow!(
            "beta group `{group_ref}` not found by ID; pass `--app` to resolve groups by name"
        ));
    };

    let groups = list_beta_groups(ctx, app_id, Some(200), true).await?;
    let matches = groups
        .into_iter()
        .filter(|group| group.name == group_ref || group.id == group_ref)
        .collect::<Vec<_>>();
    match matches.len() {
        0 => Err(anyhow!("beta group `{group_ref}` not found")),
        1 => Ok(matches.into_iter().next().unwrap()),
        _ => Err(anyhow!(
            "beta group `{group_ref}` matched multiple records; pass the group ID instead"
        )),
    }
}

async fn create_beta_group(
    ctx: &AppStoreConnectContext,
    app_id: &str,
    name: &str,
    is_internal: bool,
    public_link_enabled: bool,
    public_link_limit: Option<i64>,
    feedback_enabled: Option<bool>,
) -> Result<BetaGroupRow> {
    let mut attributes = Map::new();
    attributes.insert("name".to_string(), json!(name));
    if is_internal {
        attributes.insert("isInternalGroup".to_string(), json!(true));
    }
    if public_link_enabled {
        attributes.insert("publicLinkEnabled".to_string(), json!(true));
    }
    if let Some(limit) = public_link_limit {
        attributes.insert("publicLinkLimitEnabled".to_string(), json!(true));
        attributes.insert("publicLinkLimit".to_string(), json!(limit));
    }
    if let Some(feedback) = feedback_enabled {
        attributes.insert("feedbackEnabled".to_string(), json!(feedback));
    }

    let body = json!({
        "data": {
            "type": "betaGroups",
            "attributes": Value::Object(attributes),
            "relationships": {
                "app": {
                    "data": {
                        "type": "apps",
                        "id": app_id
                    }
                }
            }
        }
    });
    let response = ctx
        .http
        .post(ctx.url("/v1/betaGroups"))
        .json(&body)
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    beta_group_row(
        value
            .get("data")
            .ok_or_else(|| anyhow!("missing created beta group data"))?,
    )
}

async fn delete_beta_group(ctx: &AppStoreConnectContext, group_id: &str) -> Result<()> {
    let response = ctx
        .http
        .delete(ctx.url(&format!("/v1/betaGroups/{group_id}")))
        .send()
        .await?;
    ensure_success(response).await?;
    Ok(())
}

async fn list_beta_group_testers(
    ctx: &AppStoreConnectContext,
    group_id: &str,
    limit: Option<i64>,
    paginate: bool,
) -> Result<Vec<BetaTesterRow>> {
    let mut testers = Vec::new();
    let mut next_url: Option<String> = None;
    loop {
        let response = if let Some(url) = next_url.take() {
            ctx.http.get(url).send().await?
        } else {
            let mut request = ctx
                .http
                .get(ctx.url(&format!("/v1/betaGroups/{group_id}/betaTesters")));
            if let Some(limit) = limit {
                request = request.query(&[("limit", limit)]);
            }
            request.send().await?
        };
        let value: Value = ensure_success(response).await?.json().await?;
        let items = value
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for item in &items {
            testers.push(beta_tester_row(item)?);
        }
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
    Ok(testers)
}

async fn find_beta_tester_by_email(
    ctx: &AppStoreConnectContext,
    email: &str,
) -> Result<Option<BetaTesterRow>> {
    let response = ctx
        .http
        .get(ctx.url("/v1/betaTesters"))
        .query(&[("filter[email]", email), ("limit", "2")])
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    let items = value
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    match items.len() {
        0 => Ok(None),
        1 => Ok(Some(beta_tester_row(&items[0])?)),
        _ => Err(anyhow!("email `{email}` matched multiple beta testers")),
    }
}

async fn add_tester_to_beta_group(
    ctx: &AppStoreConnectContext,
    group_id: &str,
    email: &str,
    first_name: Option<&str>,
    last_name: Option<&str>,
) -> Result<BetaTesterRow> {
    if let Some(existing) = find_beta_tester_by_email(ctx, email).await? {
        let body = json!({
            "data": [
                {
                    "type": "betaTesters",
                    "id": existing.id
                }
            ]
        });
        let response = ctx
            .http
            .post(ctx.url(&format!(
                "/v1/betaGroups/{group_id}/relationships/betaTesters"
            )))
            .json(&body)
            .send()
            .await?;
        ensure_success(response).await?;
        return Ok(existing);
    }

    let mut attributes = Map::new();
    attributes.insert("email".to_string(), json!(email));
    if let Some(first_name) = first_name {
        attributes.insert("firstName".to_string(), json!(first_name));
    }
    if let Some(last_name) = last_name {
        attributes.insert("lastName".to_string(), json!(last_name));
    }

    let body = json!({
        "data": {
            "type": "betaTesters",
            "attributes": Value::Object(attributes),
            "relationships": {
                "betaGroups": {
                    "data": [
                        {
                            "type": "betaGroups",
                            "id": group_id
                        }
                    ]
                }
            }
        }
    });
    let response = ctx
        .http
        .post(ctx.url("/v1/betaTesters"))
        .json(&body)
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    beta_tester_row(
        value
            .get("data")
            .ok_or_else(|| anyhow!("missing created beta tester data"))?,
    )
}

async fn resolve_beta_tester_id(ctx: &AppStoreConnectContext, tester: &str) -> Result<String> {
    if tester.contains('@') {
        let found = find_beta_tester_by_email(ctx, tester)
            .await?
            .ok_or_else(|| anyhow!("beta tester `{tester}` not found"))?;
        return Ok(found.id);
    }
    Ok(tester.to_string())
}

async fn remove_tester_from_beta_group(
    ctx: &AppStoreConnectContext,
    group_id: &str,
    tester_id: &str,
) -> Result<()> {
    let body = json!({
        "data": [
            {
                "type": "betaTesters",
                "id": tester_id
            }
        ]
    });
    let response = ctx
        .http
        .delete(ctx.url(&format!(
            "/v1/betaGroups/{group_id}/relationships/betaTesters"
        )))
        .json(&body)
        .send()
        .await?;
    ensure_success(response).await?;
    Ok(())
}

async fn add_build_to_beta_group(
    ctx: &AppStoreConnectContext,
    group_id: &str,
    build_id: &str,
) -> Result<()> {
    let body = json!({
        "data": [
            {
                "type": "builds",
                "id": build_id
            }
        ]
    });
    let response = ctx
        .http
        .post(ctx.url(&format!("/v1/betaGroups/{group_id}/relationships/builds")))
        .json(&body)
        .send()
        .await?;
    ensure_success(response).await?;
    Ok(())
}

async fn remove_build_from_beta_group(
    ctx: &AppStoreConnectContext,
    group_id: &str,
    build_id: &str,
) -> Result<()> {
    let body = json!({
        "data": [
            {
                "type": "builds",
                "id": build_id
            }
        ]
    });
    let response = ctx
        .http
        .delete(ctx.url(&format!("/v1/betaGroups/{group_id}/relationships/builds")))
        .json(&body)
        .send()
        .await?;
    ensure_success(response).await?;
    Ok(())
}

fn print_beta_groups(groups: Vec<BetaGroupRow>, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(&groups, global.json.as_deref());
    }
    let rows = groups
        .into_iter()
        .map(|group| {
            vec![
                group.id,
                group.name,
                if group.is_internal {
                    "internal".to_string()
                } else {
                    "external".to_string()
                },
                if group.public_link_enabled {
                    "enabled".to_string()
                } else {
                    "disabled".to_string()
                },
                group.public_link,
                group.created_date,
            ]
        })
        .collect::<Vec<_>>();
    print_table(
        &["ID", "NAME", "TYPE", "PUBLIC_LINK", "URL", "CREATED"],
        &rows,
    );
    Ok(())
}

fn print_beta_testers(testers: Vec<BetaTesterRow>, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(&testers, global.json.as_deref());
    }
    let rows = testers
        .into_iter()
        .map(|tester| {
            let full_name = [tester.first_name.as_str(), tester.last_name.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            vec![
                tester.id,
                tester.email,
                full_name,
                tester.state,
                tester.invite_type,
            ]
        })
        .collect::<Vec<_>>();
    print_table(&["ID", "EMAIL", "NAME", "STATE", "INVITE_TYPE"], &rows);
    Ok(())
}

fn parse_builds_response(value: &Value) -> Result<Vec<LatestBuildRow>> {
    let included = extract_prerelease_versions(value);
    value
        .get("data")
        .and_then(Value::as_array)
        .unwrap_or(&Vec::new())
        .iter()
        .map(|item| parse_build_item(item, &included))
        .collect()
}

fn extract_prerelease_versions(value: &Value) -> HashMap<String, (String, String)> {
    let mut map = HashMap::new();
    let Some(included) = value.get("included").and_then(Value::as_array) else {
        return map;
    };
    for item in included {
        if item.get("type").and_then(Value::as_str) != Some("preReleaseVersions") {
            continue;
        }
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(attrs) = item.get("attributes").and_then(Value::as_object) else {
            continue;
        };
        let version = attr_string(attrs, "version");
        let platform = attr_string(attrs, "platform");
        map.insert(id.to_string(), (version, platform));
    }
    map
}

fn parse_build_item(
    value: &Value,
    prerelease_versions: &HashMap<String, (String, String)>,
) -> Result<LatestBuildRow> {
    let attrs = value
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("missing build attributes"))?;
    let prerelease_id = value
        .pointer("/relationships/preReleaseVersion/data/id")
        .and_then(Value::as_str);
    let (marketing_version, prerelease_platform) = prerelease_id
        .and_then(|id| prerelease_versions.get(id))
        .cloned()
        .unwrap_or_default();

    let explicit_build_number = attr_string(attrs, "buildNumber");
    let attr_version = attr_string(attrs, "version");
    let (version, build_number) = if !explicit_build_number.is_empty() {
        (
            if !marketing_version.is_empty() {
                marketing_version
            } else {
                attr_version
            },
            explicit_build_number,
        )
    } else {
        (marketing_version, attr_version)
    };

    let platform = if !prerelease_platform.is_empty() {
        prerelease_platform
    } else {
        attr_string(attrs, "platform")
    };

    Ok(LatestBuildRow {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        version,
        next_build_number: increment_build_number(&build_number).ok(),
        build_number,
        platform,
        processing_state: attr_string(attrs, "processingState"),
        uploaded_date: attr_string(attrs, "uploadedDate"),
    })
}

fn select_latest_build(builds: Vec<LatestBuildRow>) -> Option<LatestBuildRow> {
    builds.into_iter().max_by(|left, right| {
        compare_build_numbers(&left.build_number, &right.build_number)
            .then_with(|| left.uploaded_date.cmp(&right.uploaded_date))
    })
}

fn compare_build_numbers(left: &str, right: &str) -> Ordering {
    match (parse_numeric_segments(left), parse_numeric_segments(right)) {
        (Some(left_parts), Some(right_parts)) => {
            let len = left_parts.len().max(right_parts.len());
            for index in 0..len {
                let l = left_parts.get(index).copied().unwrap_or(0);
                let r = right_parts.get(index).copied().unwrap_or(0);
                match l.cmp(&r) {
                    Ordering::Equal => continue,
                    ord => return ord,
                }
            }
            Ordering::Equal
        }
        _ => Ordering::Equal,
    }
}

fn parse_numeric_segments(value: &str) -> Option<Vec<u64>> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect()
}

pub fn increment_build_number(value: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("cannot increment an empty build number"));
    }
    let mut parts = trimmed
        .split('.')
        .map(str::to_string)
        .collect::<Vec<String>>();
    let last = parts
        .last_mut()
        .ok_or_else(|| anyhow!("cannot increment build number `{value}`"))?;
    let number = last
        .parse::<u64>()
        .map_err(|_| anyhow!("build number `{value}` is not numeric and cannot be incremented"))?;
    let next = number
        .checked_add(1)
        .ok_or_else(|| anyhow!("build number `{value}` overflowed u64"))?;
    *last = next.to_string();
    Ok(parts.join("."))
}

fn beta_group_row(value: &Value) -> Result<BetaGroupRow> {
    let attrs = value
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("missing beta group attributes"))?;
    Ok(BetaGroupRow {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        name: attr_string(attrs, "name"),
        is_internal: attr_bool(attrs, "isInternalGroup"),
        public_link_enabled: attr_bool(attrs, "publicLinkEnabled"),
        public_link: attr_string(attrs, "publicLink"),
        created_date: attr_string(attrs, "createdDate"),
    })
}

fn beta_tester_row(value: &Value) -> Result<BetaTesterRow> {
    let attrs = value
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("missing beta tester attributes"))?;
    Ok(BetaTesterRow {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        email: attr_string(attrs, "email"),
        first_name: attr_string(attrs, "firstName"),
        last_name: attr_string(attrs, "lastName"),
        state: attr_string(attrs, "state"),
        invite_type: attr_string(attrs, "inviteType"),
    })
}

fn looks_like_asc_id(value: &str) -> bool {
    !value.is_empty()
        && !value.chars().any(char::is_whitespace)
        && (value.chars().all(|c| c.is_ascii_digit()) || uuid::Uuid::parse_str(value).is_ok())
}

fn attr_string(attrs: &Map<String, Value>, key: &str) -> String {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn attr_bool(attrs: &Map<String, Value>, key: &str) -> bool {
    attrs.get(key).and_then(Value::as_bool).unwrap_or(false)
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
        args: TestFlightArgs,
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
    fn parses_latest_build_command() {
        let cli = TestCli::try_parse_from([
            "test",
            "latest-build",
            "--app",
            "com.example.app",
            "--version",
            "1.2.0",
            "--platform",
            "IOS",
            "--initial",
            "0",
            "--next",
        ])
        .unwrap();
        let TestFlightCommand::LatestBuild(args) = cli.args.command else {
            panic!("expected latest-build command");
        };
        assert_eq!(args.app, "com.example.app");
        assert_eq!(args.version.as_deref(), Some("1.2.0"));
        assert_eq!(args.platform.as_deref(), Some("IOS"));
        assert_eq!(args.initial.as_deref(), Some("0"));
        assert!(args.next);
    }

    #[test]
    fn rejects_invalid_platform() {
        assert!(
            TestCli::try_parse_from([
                "test",
                "latest-build",
                "--app",
                "com.example.app",
                "--platform",
                "ANDROID",
            ])
            .is_err()
        );
    }

    #[test]
    fn parses_distribute_command() {
        let cli = TestCli::try_parse_from([
            "test",
            "distribute",
            "--app",
            "com.example.app",
            "--build",
            "build-123",
            "--group",
            "Internal QA",
            "--group",
            "External Beta",
            "--whats-new",
            "Bug fixes",
            "--locale",
            "zh-Hans",
            "--notify",
            "--submit-review",
            "--uses-non-exempt-encryption",
            "false",
            "--wait",
            "--timeout",
            "15m",
        ])
        .unwrap();
        let TestFlightCommand::Distribute(args) = cli.args.command else {
            panic!("expected distribute command");
        };
        assert_eq!(args.app, "com.example.app");
        assert_eq!(args.build, "build-123");
        assert_eq!(args.groups, vec!["Internal QA", "External Beta"]);
        assert_eq!(args.changelog.as_deref(), Some("Bug fixes"));
        assert_eq!(args.locale, "zh-Hans");
        assert_eq!(args.auto_notify(), Some(true));
        assert!(args.submit_review);
        assert_eq!(args.uses_non_exempt_encryption, Some(false));
        assert!(args.wait);
        assert_eq!(args.timeout, "15m");
    }

    #[test]
    fn parses_group_commands() {
        let cli = TestCli::try_parse_from([
            "test",
            "group",
            "create",
            "--app",
            "com.example.app",
            "--name",
            "Beta Testers",
            "--public-link",
            "--public-link-limit",
            "50",
            "--feedback",
        ])
        .unwrap();
        let TestFlightCommand::Group(group_args) = cli.args.command else {
            panic!("expected group command");
        };
        let GroupCommand::Create(args) = group_args.command else {
            panic!("expected group create command");
        };
        assert_eq!(args.name, "Beta Testers");
        assert!(args.public_link);
        assert_eq!(args.public_link_limit, Some(50));
        assert_eq!(args.feedback_enabled(), Some(true));
    }

    #[test]
    fn increments_build_numbers() {
        assert_eq!(increment_build_number("0").unwrap(), "1");
        assert_eq!(increment_build_number("42").unwrap(), "43");
        assert_eq!(increment_build_number("1.2.9").unwrap(), "1.2.10");
        assert!(increment_build_number("").is_err());
        assert!(increment_build_number("1.2.beta").is_err());
    }

    #[test]
    fn selects_highest_numeric_build_number() {
        let response = json!({
            "data": [
                {
                    "id": "build-9",
                    "type": "builds",
                    "attributes": {
                        "version": "9",
                        "processingState": "VALID",
                        "uploadedDate": "2026-12-05T12:00:00Z"
                    },
                    "relationships": {
                        "preReleaseVersion": { "data": { "type": "preReleaseVersions", "id": "prv-1" } }
                    }
                },
                {
                    "id": "build-10",
                    "type": "builds",
                    "attributes": {
                        "version": "10",
                        "processingState": "VALID",
                        "uploadedDate": "2026-12-04T12:00:00Z"
                    },
                    "relationships": {
                        "preReleaseVersion": { "data": { "type": "preReleaseVersions", "id": "prv-1" } }
                    }
                }
            ],
            "included": [
                {
                    "id": "prv-1",
                    "type": "preReleaseVersions",
                    "attributes": {
                        "version": "1.2.0",
                        "platform": "IOS"
                    }
                }
            ]
        });

        let builds = parse_builds_response(&response).unwrap();
        let latest = select_latest_build(builds).unwrap();
        assert_eq!(latest.id, "build-10");
        assert_eq!(latest.version, "1.2.0");
        assert_eq!(latest.build_number, "10");
        assert_eq!(latest.next_build_number.as_deref(), Some("11"));
        assert_eq!(latest.platform, "IOS");
    }

    #[test]
    fn detects_asc_ids() {
        assert!(looks_like_asc_id("123456789"));
        assert!(looks_like_asc_id("550e8400-e29b-41d4-a716-446655440000"));
        assert!(!looks_like_asc_id("Internal QA"));
        assert!(!looks_like_asc_id("beta"));
    }

    #[tokio::test]
    async fn fetches_latest_build_with_initial_fallback() {
        let (base_url, _) = spawn_mock_server(|req| {
            if req.target.starts_with("/v1/builds") {
                MockResponse::json(200, json!({ "data": [] }))
            } else {
                MockResponse::json(404, json!({ "errors": [{ "detail": "not found" }] }))
            }
        })
        .await;
        let ctx = AppStoreConnectContext::for_test(base_url);

        assert!(
            fetch_latest_testflight_build(&ctx, "1001", Some("1.0.0"), Some("IOS"), None, false)
                .await
                .is_err()
        );

        let fallback = fetch_latest_testflight_build(
            &ctx,
            "1001",
            Some("1.0.0"),
            Some("IOS"),
            Some("0"),
            false,
        )
        .await
        .unwrap();
        assert_eq!(fallback.build_number, "0");
        assert_eq!(fallback.next_build_number.as_deref(), Some("1"));
        assert_eq!(fallback.version, "1.0.0");
        assert_eq!(fallback.platform, "IOS");
    }

    #[tokio::test]
    async fn distributes_build_end_to_end() {
        let (base_url, recorded) = spawn_mock_server(|req| match (req.method.as_str(), req.target.as_str()) {
            ("GET", t) if t.starts_with("/v1/apps/1001/betaGroups") => MockResponse::json(
                200,
                json!({
                    "data": [{
                        "id": "group-qa",
                        "type": "betaGroups",
                        "attributes": {
                            "name": "QA",
                            "isInternalGroup": false,
                            "publicLinkEnabled": false,
                            "createdDate": "2026-01-01T00:00:00Z"
                        }
                    }]
                }),
            ),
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
            ("GET", t) if t.starts_with("/v1/builds?") => MockResponse::json(
                200,
                json!({
                    "data": [{
                        "id": "build-42",
                        "type": "builds",
                        "attributes": {
                            "version": "42",
                            "processingState": "VALID",
                            "uploadedDate": "2026-12-05T10:00:00Z"
                        },
                        "relationships": {
                            "preReleaseVersion": { "data": { "type": "preReleaseVersions", "id": "prv-1" } }
                        }
                    }],
                    "included": [{
                        "id": "prv-1",
                        "type": "preReleaseVersions",
                        "attributes": { "version": "2.0.0", "platform": "IOS" }
                    }]
                }),
            ),
            ("PATCH", "/v1/builds/build-42") => MockResponse::json(200, json!({ "data": { "id": "build-42" } })),
            ("GET", t) if t.starts_with("/v1/builds/build-42/betaBuildLocalizations") => MockResponse::json(
                200,
                json!({
                    "data": [{
                        "id": "loc-1",
                        "type": "betaBuildLocalizations",
                        "attributes": { "locale": "en-US", "whatsNew": "Old notes" }
                    }]
                }),
            ),
            ("PATCH", "/v1/betaBuildLocalizations/loc-1") => {
                MockResponse::json(200, json!({ "data": { "id": "loc-1" } }))
            }
            ("GET", "/v1/builds/build-42/buildBetaDetail") => MockResponse::json(
                200,
                json!({
                    "data": {
                        "id": "detail-42",
                        "type": "buildBetaDetails",
                        "attributes": { "autoNotifyEnabled": false }
                    }
                }),
            ),
            ("PATCH", "/v1/buildBetaDetails/detail-42") => {
                MockResponse::json(200, json!({ "data": { "id": "detail-42" } }))
            }
            ("POST", "/v1/builds/build-42/relationships/betaGroups") => MockResponse::no_content(),
            ("POST", "/v1/betaAppReviewSubmissions") => MockResponse::json(
                201,
                json!({
                    "data": {
                        "id": "review-1",
                        "type": "betaAppReviewSubmissions",
                        "attributes": { "betaReviewState": "WAITING_FOR_REVIEW" }
                    }
                }),
            ),
            _ => MockResponse::json(
                404,
                json!({ "errors": [{ "title": "Not Found", "detail": req.target }] }),
            ),
        })
        .await;

        let ctx = AppStoreConnectContext::for_test(base_url);
        let args = TestFlightArgs {
            command: TestFlightCommand::Distribute(DistributeArgs {
                app: "1001".to_string(),
                build: "latest".to_string(),
                version: None,
                platform: None,
                groups: vec!["QA".to_string()],
                changelog: Some("Fixed crash on launch".to_string()),
                locale: "en-US".to_string(),
                notify: true,
                no_notify: false,
                submit_review: true,
                uses_non_exempt_encryption: Some(false),
                wait: false,
                timeout: "30m".to_string(),
            }),
        };

        execute_with_context(&ctx, &args, &default_global())
            .await
            .unwrap();

        let requests = recorded.lock().unwrap();
        assert!(requests.iter().any(|r| {
            r.method == "PATCH"
                && r.target == "/v1/builds/build-42"
                && r.body.contains("\"usesNonExemptEncryption\":false")
        }));
        assert!(requests.iter().any(|r| {
            r.method == "PATCH"
                && r.target == "/v1/betaBuildLocalizations/loc-1"
                && r.body.contains("Fixed crash on launch")
        }));
        assert!(requests.iter().any(|r| {
            r.method == "PATCH"
                && r.target == "/v1/buildBetaDetails/detail-42"
                && r.body.contains("\"autoNotifyEnabled\":true")
        }));
        assert!(requests.iter().any(|r| {
            r.method == "POST"
                && r.target == "/v1/builds/build-42/relationships/betaGroups"
                && r.body.contains("\"id\":\"group-qa\"")
        }));
        assert!(requests.iter().any(|r| {
            r.method == "POST"
                && r.target == "/v1/betaAppReviewSubmissions"
                && r.body.contains("\"id\":\"build-42\"")
        }));
    }

    #[tokio::test]
    async fn distributes_fails_without_actions() {
        let ctx = AppStoreConnectContext::for_test("http://127.0.0.1:1");
        let args = TestFlightArgs {
            command: TestFlightCommand::Distribute(DistributeArgs {
                app: "1001".to_string(),
                build: "latest".to_string(),
                version: None,
                platform: None,
                groups: vec![],
                changelog: None,
                locale: "en-US".to_string(),
                notify: false,
                no_notify: false,
                submit_review: false,
                uses_non_exempt_encryption: None,
                wait: false,
                timeout: "30m".to_string(),
            }),
        };
        let err = execute_with_context(&ctx, &args, &default_global())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("at least one distribution action"));
    }

    #[tokio::test]
    async fn manages_beta_group_testers_for_new_and_existing() {
        let (base_url, recorded) =
            spawn_mock_server(|req| match (req.method.as_str(), req.target.as_str()) {
                ("GET", t) if t.contains("filter%5Bemail%5D=existing%40example.com") => {
                    MockResponse::json(
                        200,
                        json!({
                            "data": [{
                                "id": "tester-existing",
                                "type": "betaTesters",
                                "attributes": {
                                    "email": "existing@example.com",
                                    "firstName": "Existing",
                                    "lastName": "User",
                                    "state": "INSTALLED",
                                    "inviteType": "EMAIL"
                                }
                            }]
                        }),
                    )
                }
                ("GET", t) if t.contains("filter%5Bemail%5D=new%40example.com") => {
                    MockResponse::json(200, json!({ "data": [] }))
                }
                ("POST", "/v1/betaGroups/group-1/relationships/betaTesters") => {
                    MockResponse::no_content()
                }
                ("POST", "/v1/betaTesters") => MockResponse::json(
                    201,
                    json!({
                        "data": {
                            "id": "tester-new",
                            "type": "betaTesters",
                            "attributes": {
                                "email": "new@example.com",
                                "firstName": "New",
                                "lastName": "Tester",
                                "state": "INVITED",
                                "inviteType": "EMAIL"
                            }
                        }
                    }),
                ),
                ("DELETE", "/v1/betaGroups/group-1/relationships/betaTesters") => {
                    MockResponse::no_content()
                }
                _ => MockResponse::json(404, json!({ "errors": [{ "detail": req.target }] })),
            })
            .await;

        let ctx = AppStoreConnectContext::for_test(base_url);

        let existing =
            add_tester_to_beta_group(&ctx, "group-1", "existing@example.com", None, None)
                .await
                .unwrap();
        assert_eq!(existing.id, "tester-existing");

        let created = add_tester_to_beta_group(
            &ctx,
            "group-1",
            "new@example.com",
            Some("New"),
            Some("Tester"),
        )
        .await
        .unwrap();
        assert_eq!(created.id, "tester-new");

        let tester_id = resolve_beta_tester_id(&ctx, "existing@example.com")
            .await
            .unwrap();
        remove_tester_from_beta_group(&ctx, "group-1", &tester_id)
            .await
            .unwrap();

        let requests = recorded.lock().unwrap();
        assert!(requests.iter().any(|r| {
            r.method == "POST"
                && r.target == "/v1/betaGroups/group-1/relationships/betaTesters"
                && r.body.contains("tester-existing")
        }));
        assert!(requests.iter().any(|r| {
            r.method == "POST"
                && r.target == "/v1/betaTesters"
                && r.body.contains("new@example.com")
        }));
        assert!(requests.iter().any(|r| {
            r.method == "DELETE"
                && r.target == "/v1/betaGroups/group-1/relationships/betaTesters"
                && r.body.contains("tester-existing")
        }));
    }

    #[tokio::test]
    async fn rejects_internal_group_with_public_link() {
        let ctx = AppStoreConnectContext::for_test("http://127.0.0.1:1");
        let args = TestFlightArgs {
            command: TestFlightCommand::Group(GroupArgs {
                command: GroupCommand::Create(GroupCreateArgs {
                    app: "1001".to_string(),
                    name: "Internal".to_string(),
                    internal: true,
                    public_link: true,
                    public_link_limit: None,
                    feedback: false,
                    no_feedback: false,
                }),
            }),
        };
        let err = execute_with_context(&ctx, &args, &default_global())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("--internal"));
    }
}
