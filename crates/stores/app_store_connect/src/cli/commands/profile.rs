use crate::cli::GlobalArgs;
use crate::cli::commands::{decode_base64_content, ensure_success, sanitize_filename_stem};
use crate::{AppStoreConnectContext, print_json, print_table};
use anyhow::{Context as _, Result, anyhow};
use clap::{Args, Subcommand};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const PROFILE_TYPES: [&str; 14] = [
    "IOS_APP_DEVELOPMENT",
    "IOS_APP_STORE",
    "IOS_APP_ADHOC",
    "IOS_APP_INHOUSE",
    "MAC_APP_DEVELOPMENT",
    "MAC_APP_STORE",
    "MAC_APP_DIRECT",
    "TVOS_APP_DEVELOPMENT",
    "TVOS_APP_STORE",
    "TVOS_APP_ADHOC",
    "TVOS_APP_INHOUSE",
    "MAC_CATALYST_APP_DEVELOPMENT",
    "MAC_CATALYST_APP_STORE",
    "MAC_CATALYST_APP_DIRECT",
];

pub const PROFILE_STATES: [&str; 2] = ["ACTIVE", "INVALID"];

#[derive(Args, Debug)]
pub struct ProfileArgs {
    #[command(subcommand)]
    pub command: ProfileCommand,
}

#[derive(Subcommand, Debug)]
pub enum ProfileCommand {
    #[command(about = "List provisioning profiles")]
    List(ProfileListArgs),
    #[command(about = "View a provisioning profile")]
    View(ProfileViewArgs),
    #[command(about = "Download and optionally install provisioning profiles")]
    Download(ProfileDownloadArgs),
    #[command(about = "Create a provisioning profile")]
    Create(ProfileCreateArgs),
    #[command(about = "Delete a provisioning profile")]
    Delete(ProfileDeleteArgs),
}

#[derive(Args, Debug)]
pub struct ProfileListArgs {
    /// Filter by bundle identifier (for example `com.example.myapp`) or bundle ID resource ID.
    #[arg(long = "bundle-id")]
    pub bundle_id: Option<String>,
    /// Filter by provisioning profile type (for example `IOS_APP_STORE`).
    #[arg(long = "type", value_parser = PROFILE_TYPES)]
    pub profile_type: Option<String>,
    /// Filter by provisioning profile state (`ACTIVE` or `INVALID`).
    #[arg(long = "state", value_parser = PROFILE_STATES)]
    pub state: Option<String>,
    /// Filter by provisioning profile name.
    #[arg(long = "name")]
    pub name: Option<String>,
}

#[derive(Args, Debug)]
pub struct ProfileViewArgs {
    /// Provisioning profile ID or exact name.
    #[arg(value_name = "PROFILE")]
    pub profile: String,
}

#[derive(Args, Debug)]
pub struct ProfileDownloadArgs {
    /// Provisioning profile ID or exact name (omit when filtering by `--bundle-id`).
    #[arg(value_name = "PROFILE")]
    pub profile: Option<String>,
    /// Download matching profiles for a bundle identifier or bundle ID resource ID.
    #[arg(long = "bundle-id")]
    pub bundle_id: Option<String>,
    /// Filter by provisioning profile type when downloading by `--bundle-id`.
    #[arg(long = "type", value_parser = PROFILE_TYPES)]
    pub profile_type: Option<String>,
    /// Filter by provisioning profile state (defaults to `ACTIVE` when using `--bundle-id`).
    #[arg(long = "state", value_parser = PROFILE_STATES)]
    pub state: Option<String>,
    /// Output file path (single profile) or directory.
    #[arg(long = "output", short = 'o')]
    pub output: Option<PathBuf>,
    /// Install downloaded profile(s) into Xcode's Provisioning Profiles directories.
    #[arg(long = "install", default_value_t = false)]
    pub install: bool,
}

#[derive(Args, Debug)]
pub struct ProfileCreateArgs {
    /// Name for the new provisioning profile.
    #[arg(long = "name")]
    pub name: String,
    /// Bundle identifier (for example `com.example.myapp`) or bundle ID resource ID.
    #[arg(long = "bundle-id")]
    pub bundle_id: String,
    /// Provisioning profile type (for example `IOS_APP_STORE`, `IOS_APP_DEVELOPMENT`).
    #[arg(long = "type", value_parser = PROFILE_TYPES)]
    pub profile_type: String,
    /// App Store Connect signing certificate ID to include (repeatable).
    #[arg(long = "certificate", value_name = "CERT_ID", required = true)]
    pub certificates: Vec<String>,
    /// App Store Connect device ID to include for development or ad-hoc profiles (repeatable).
    #[arg(long = "device", value_name = "DEVICE_ID")]
    pub devices: Vec<String>,
    /// Include all enabled devices for the profile's platform (for development or ad-hoc profiles).
    #[arg(long = "all-devices", default_value_t = false)]
    pub all_devices: bool,
    /// Optional output file path or directory to save the created profile.
    #[arg(long = "output", short = 'o')]
    pub output: Option<PathBuf>,
    /// Install the created profile into Xcode's Provisioning Profiles directories.
    #[arg(long = "install", default_value_t = false)]
    pub install: bool,
}

#[derive(Args, Debug)]
pub struct ProfileDeleteArgs {
    /// Provisioning profile ID or exact name.
    #[arg(value_name = "PROFILE")]
    pub profile: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct ProfileRow {
    pub id: String,
    pub name: String,
    #[serde(rename = "bundleId")]
    pub bundle_id: String,
    #[serde(rename = "profileType")]
    pub profile_type: String,
    #[serde(rename = "profileState")]
    pub profile_state: String,
    pub platform: String,
    pub uuid: String,
    #[serde(rename = "expirationDate")]
    pub expiration_date: String,
    #[serde(skip_serializing)]
    pub profile_content: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct ProfileDownloadRow {
    pub id: String,
    pub name: String,
    #[serde(rename = "bundleId")]
    pub bundle_id: String,
    #[serde(rename = "profileType")]
    pub profile_type: String,
    #[serde(rename = "profileState")]
    pub profile_state: String,
    pub uuid: String,
    #[serde(rename = "expirationDate")]
    pub expiration_date: String,
    #[serde(rename = "outputPath", skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
    #[serde(rename = "installedPaths", skip_serializing_if = "Vec::is_empty")]
    pub installed_paths: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
struct ProfileDeleteRow {
    id: String,
    name: String,
    deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BundleIdRecord {
    id: String,
    identifier: String,
    platform: String,
}

pub async fn execute(args: &ProfileArgs, global: &GlobalArgs) -> Result<()> {
    let ctx = AppStoreConnectContext::from_env()?;
    let install_dirs = default_xcode_profile_dirs()?;
    execute_with_context(&ctx, args, global, &install_dirs).await
}

pub(crate) async fn execute_with_context(
    ctx: &AppStoreConnectContext,
    args: &ProfileArgs,
    global: &GlobalArgs,
    install_dirs: &[PathBuf],
) -> Result<()> {
    match &args.command {
        ProfileCommand::List(args) => list_command(ctx, args, global).await,
        ProfileCommand::View(args) => view_command(ctx, args, global).await,
        ProfileCommand::Download(args) => download_command(ctx, args, global, install_dirs).await,
        ProfileCommand::Create(args) => create_command(ctx, args, global, install_dirs).await,
        ProfileCommand::Delete(args) => delete_command(ctx, args, global).await,
    }
}

async fn list_command(
    ctx: &AppStoreConnectContext,
    args: &ProfileListArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let profiles = list_profiles(
        ctx,
        args.bundle_id.as_deref(),
        args.profile_type.as_deref(),
        args.state.as_deref(),
        args.name.as_deref(),
        global.limit,
        global.paginate,
    )
    .await?;
    print_profiles(profiles, global)
}

async fn view_command(
    ctx: &AppStoreConnectContext,
    args: &ProfileViewArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let profile = resolve_profile(ctx, &args.profile).await?;
    print_profiles(vec![profile], global)
}

async fn download_command(
    ctx: &AppStoreConnectContext,
    args: &ProfileDownloadArgs,
    global: &GlobalArgs,
    install_dirs: &[PathBuf],
) -> Result<()> {
    if args.profile.is_none() && args.bundle_id.is_none() {
        return Err(anyhow!(
            "specify a profile ID/name or pass `--bundle-id <BUNDLE_ID>`"
        ));
    }

    let profiles = if let Some(profile) = args.profile.as_deref() {
        vec![resolve_profile(ctx, profile).await?]
    } else {
        let state = args.state.as_deref().unwrap_or("ACTIVE");
        let matched = list_profiles(
            ctx,
            args.bundle_id.as_deref(),
            args.profile_type.as_deref(),
            Some(state),
            None,
            global.limit,
            true,
        )
        .await?;
        if matched.is_empty() {
            return Err(anyhow!(
                "no provisioning profiles matched bundle ID `{}`",
                args.bundle_id.as_deref().unwrap_or_default()
            ));
        }
        matched
    };

    let multiple = profiles.len() > 1;
    let write_to_cwd = args.output.is_none() && !args.install;
    let mut rows = Vec::with_capacity(profiles.len());

    for profile in profiles {
        let output_path = if let Some(output) = args.output.as_deref() {
            Some(write_profile_file(&profile, Some(output), multiple)?)
        } else if write_to_cwd {
            Some(write_profile_file(&profile, None, multiple)?)
        } else {
            None
        };

        let installed_paths = if args.install {
            install_profile_to_dirs(&profile, install_dirs)?
                .into_iter()
                .map(|path| path.display().to_string())
                .collect()
        } else {
            Vec::new()
        };

        rows.push(ProfileDownloadRow {
            id: profile.id,
            name: profile.name,
            bundle_id: profile.bundle_id,
            profile_type: profile.profile_type,
            profile_state: profile.profile_state,
            uuid: profile.uuid,
            expiration_date: profile.expiration_date,
            output_path: output_path.map(|path| path.display().to_string()),
            installed_paths,
        });
    }

    if global.json.is_some() {
        return print_json(&rows, global.json.as_deref());
    }
    for row in &rows {
        let destinations = row
            .output_path
            .iter()
            .chain(row.installed_paths.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "Saved profile {} ({}, {}) to {}",
            row.name, row.id, row.profile_type, destinations
        );
    }
    Ok(())
}

async fn create_command(
    ctx: &AppStoreConnectContext,
    args: &ProfileCreateArgs,
    global: &GlobalArgs,
    install_dirs: &[PathBuf],
) -> Result<()> {
    let requires_devices = profile_type_requires_devices(&args.profile_type);
    if requires_devices && args.devices.is_empty() && !args.all_devices {
        return Err(anyhow!(
            "profile type `{}` requires devices: pass `--device <ID>` or `--all-devices`",
            args.profile_type
        ));
    }

    let expected_platform = profile_type_platform(&args.profile_type);
    let bundle = resolve_bundle_id(ctx, &args.bundle_id, Some(expected_platform)).await?;

    let device_ids = if args.all_devices {
        let devices = list_enabled_device_ids(ctx, expected_platform).await?;
        if devices.is_empty() {
            return Err(anyhow!(
                "no enabled devices found for platform `{expected_platform}`"
            ));
        }
        devices
    } else {
        args.devices.clone()
    };

    let mut profile = create_profile(
        ctx,
        &args.name,
        &args.profile_type,
        &bundle.id,
        &args.certificates,
        &device_ids,
    )
    .await?;
    if profile.bundle_id.is_empty() {
        profile.bundle_id = bundle.identifier;
    }

    if args.output.is_some() || args.install {
        let output_path = if let Some(output) = args.output.as_deref() {
            Some(write_profile_file(&profile, Some(output), false)?)
        } else {
            None
        };
        let installed_paths = if args.install {
            install_profile_to_dirs(&profile, install_dirs)?
                .into_iter()
                .map(|path| path.display().to_string())
                .collect()
        } else {
            Vec::new()
        };
        let row = ProfileDownloadRow {
            id: profile.id,
            name: profile.name,
            bundle_id: profile.bundle_id,
            profile_type: profile.profile_type,
            profile_state: profile.profile_state,
            uuid: profile.uuid,
            expiration_date: profile.expiration_date,
            output_path: output_path.map(|path| path.display().to_string()),
            installed_paths,
        };
        if global.json.is_some() {
            return print_json(&row, global.json.as_deref());
        }
        let destinations = row
            .output_path
            .iter()
            .chain(row.installed_paths.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "Created profile {} ({}, {}) and saved to {}",
            row.name, row.id, row.profile_type, destinations
        );
        return Ok(());
    }

    print_profiles(vec![profile], global)
}

async fn delete_command(
    ctx: &AppStoreConnectContext,
    args: &ProfileDeleteArgs,
    global: &GlobalArgs,
) -> Result<()> {
    let profile = resolve_profile(ctx, &args.profile).await?;
    delete_profile(ctx, &profile.id).await?;
    if global.json.is_some() {
        return print_json(
            &ProfileDeleteRow {
                id: profile.id,
                name: profile.name,
                deleted: true,
            },
            global.json.as_deref(),
        );
    }
    println!("Deleted profile {} ({})", profile.name, profile.id);
    Ok(())
}

pub async fn list_profiles(
    ctx: &AppStoreConnectContext,
    bundle_id: Option<&str>,
    profile_type: Option<&str>,
    state: Option<&str>,
    name: Option<&str>,
    limit: Option<i64>,
    paginate: bool,
) -> Result<Vec<ProfileRow>> {
    if let Some(bundle_id) = bundle_id {
        let expected_platform = profile_type.map(profile_type_platform);
        let bundle = resolve_bundle_id(ctx, bundle_id, expected_platform).await?;
        let mut profiles = Vec::new();
        let mut next_url: Option<String> = None;
        let query: Vec<(&str, String)> = vec![("limit", limit.unwrap_or(200).to_string())];

        loop {
            let response = if let Some(url) = next_url.take() {
                ctx.http.get(url).send().await?
            } else {
                ctx.http
                    .get(ctx.url(&format!("/v1/bundleIds/{}/profiles", bundle.id)))
                    .query(&query)
                    .send()
                    .await?
            };
            let value: Value = ensure_success(response).await?.json().await?;
            let mut page = parse_profiles_response(&value)?;
            for item in &mut page {
                if item.bundle_id.is_empty() {
                    item.bundle_id = bundle.identifier.clone();
                }
            }
            profiles.extend(page);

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

        let filtered = profiles
            .into_iter()
            .filter(|item| profile_type.is_none_or(|expected| item.profile_type == expected))
            .filter(|item| state.is_none_or(|expected| item.profile_state == expected))
            .filter(|item| name.is_none_or(|expected| item.name == expected))
            .collect();
        return Ok(filtered);
    }

    let mut query: Vec<(&str, String)> = vec![("include", "bundleId".to_string())];
    if let Some(profile_type) = profile_type {
        query.push(("filter[profileType]", profile_type.to_string()));
    }
    if let Some(state) = state {
        query.push(("filter[profileState]", state.to_string()));
    }
    if let Some(name) = name {
        query.push(("filter[name]", name.to_string()));
    }
    if let Some(limit) = limit {
        query.push(("limit", limit.to_string()));
    }

    let mut profiles = Vec::new();
    let mut next_url: Option<String> = None;
    loop {
        let response = if let Some(url) = next_url.take() {
            ctx.http.get(url).send().await?
        } else {
            ctx.http
                .get(ctx.url("/v1/profiles"))
                .query(&query)
                .send()
                .await?
        };
        let value: Value = ensure_success(response).await?.json().await?;
        profiles.extend(parse_profiles_response(&value)?);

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

    Ok(profiles)
}

pub async fn resolve_profile(ctx: &AppStoreConnectContext, profile: &str) -> Result<ProfileRow> {
    if !profile.is_empty() && !profile.chars().any(char::is_whitespace) {
        let response = ctx
            .http
            .get(ctx.url(&format!("/v1/profiles/{profile}")))
            .query(&[("include", "bundleId")])
            .send()
            .await?;
        if response.status().is_success() {
            let value: Value = response.json().await?;
            let included = extract_bundle_ids(&value);
            let data = value
                .get("data")
                .ok_or_else(|| anyhow!("missing profile data for `{profile}`"))?;
            return parse_profile_item(data, &included);
        }
        let status = response.status().as_u16();
        if status != 400 && status != 404 {
            ensure_success(response).await?;
        }
    }

    let profiles = list_profiles(ctx, None, None, None, Some(profile), Some(200), true).await?;
    let matches: Vec<ProfileRow> = profiles
        .into_iter()
        .filter(|item| item.name == profile)
        .collect();
    match matches.len() {
        0 => Err(anyhow!("provisioning profile `{profile}` not found")),
        1 => Ok(matches.into_iter().next().unwrap()),
        _ => Err(anyhow!(
            "provisioning profile `{profile}` matched multiple records; pass the profile ID instead"
        )),
    }
}

async fn resolve_bundle_id(
    ctx: &AppStoreConnectContext,
    value: &str,
    expected_platform: Option<&str>,
) -> Result<BundleIdRecord> {
    let response = ctx
        .http
        .get(ctx.url("/v1/bundleIds"))
        .query(&[("filter[identifier]", value), ("limit", "200")])
        .send()
        .await?;
    let body: Value = ensure_success(response).await?.json().await?;
    let exact: Vec<BundleIdRecord> = body
        .get("data")
        .and_then(Value::as_array)
        .unwrap_or(&Vec::new())
        .iter()
        .filter_map(parse_bundle_id_item)
        .filter(|item| item.identifier == value)
        .collect();

    if exact.len() == 1 {
        return Ok(exact.into_iter().next().unwrap());
    }
    if exact.len() > 1 {
        if let Some(platform) = expected_platform {
            let platform_matches: Vec<BundleIdRecord> = exact
                .into_iter()
                .filter(|item| item.platform == platform || item.platform == "UNIVERSAL")
                .collect();
            if platform_matches.len() == 1 {
                return Ok(platform_matches.into_iter().next().unwrap());
            }
        }
        return Err(anyhow!(
            "bundle ID `{value}` matched multiple records; pass the bundle ID resource ID instead"
        ));
    }

    if !value.contains('.') && !value.chars().any(char::is_whitespace) {
        let response = ctx
            .http
            .get(ctx.url(&format!("/v1/bundleIds/{value}")))
            .send()
            .await?;
        if response.status().is_success() {
            let body: Value = response.json().await?;
            if let Some(record) = body.get("data").and_then(parse_bundle_id_item) {
                return Ok(record);
            }
        }
    }

    Err(anyhow!("bundle ID `{value}` not found"))
}

async fn list_enabled_device_ids(
    ctx: &AppStoreConnectContext,
    platform: &str,
) -> Result<Vec<String>> {
    let query = vec![
        ("filter[status]", "ENABLED".to_string()),
        ("filter[platform]", platform.to_string()),
        ("limit", "200".to_string()),
    ];
    let mut ids = Vec::new();
    let mut next_url: Option<String> = None;
    loop {
        let response = if let Some(url) = next_url.take() {
            ctx.http.get(url).send().await?
        } else {
            ctx.http
                .get(ctx.url("/v1/devices"))
                .query(&query)
                .send()
                .await?
        };
        let value: Value = ensure_success(response).await?.json().await?;
        for item in value
            .get("data")
            .and_then(Value::as_array)
            .unwrap_or(&Vec::new())
        {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                ids.push(id.to_string());
            }
        }
        next_url = value
            .pointer("/links/next")
            .and_then(Value::as_str)
            .map(str::to_string);
        if next_url.is_none() {
            break;
        }
    }
    Ok(ids)
}

pub async fn create_profile(
    ctx: &AppStoreConnectContext,
    name: &str,
    profile_type: &str,
    bundle_id_resource: &str,
    certificate_ids: &[String],
    device_ids: &[String],
) -> Result<ProfileRow> {
    let certs: Vec<Value> = certificate_ids
        .iter()
        .map(|id| json!({ "type": "certificates", "id": id }))
        .collect();
    let mut relationships = Map::new();
    relationships.insert(
        "bundleId".to_string(),
        json!({
            "data": {
                "type": "bundleIds",
                "id": bundle_id_resource,
            }
        }),
    );
    relationships.insert("certificates".to_string(), json!({ "data": certs }));
    if !device_ids.is_empty() {
        let devices: Vec<Value> = device_ids
            .iter()
            .map(|id| json!({ "type": "devices", "id": id }))
            .collect();
        relationships.insert("devices".to_string(), json!({ "data": devices }));
    }

    let body = json!({
        "data": {
            "type": "profiles",
            "attributes": {
                "name": name,
                "profileType": profile_type,
            },
            "relationships": relationships,
        }
    });

    let response = ctx
        .http
        .post(ctx.url("/v1/profiles"))
        .json(&body)
        .send()
        .await?;
    let value: Value = ensure_success(response).await?.json().await?;
    let included = extract_bundle_ids(&value);
    let data = value
        .get("data")
        .ok_or_else(|| anyhow!("missing created profile data"))?;
    parse_profile_item(data, &included)
}

pub async fn delete_profile(ctx: &AppStoreConnectContext, profile_id: &str) -> Result<()> {
    let response = ctx
        .http
        .delete(ctx.url(&format!("/v1/profiles/{profile_id}")))
        .send()
        .await?;
    ensure_success(response).await?;
    Ok(())
}

pub fn profile_file_extension(profile: &ProfileRow) -> &'static str {
    if profile.profile_type.starts_with("MAC_") || profile.platform == "MAC_OS" {
        "provisionprofile"
    } else {
        "mobileprovision"
    }
}

pub fn profile_default_filename(profile: &ProfileRow) -> String {
    let stem = if !profile.uuid.trim().is_empty() {
        sanitize_filename_stem(
            &profile.uuid,
            &sanitize_filename_stem(&profile.id, "profile"),
        )
    } else {
        sanitize_filename_stem(&profile.id, "profile")
    };
    format!("{stem}.{}", profile_file_extension(profile))
}

pub fn write_profile_file(
    profile: &ProfileRow,
    output: Option<&Path>,
    multiple: bool,
) -> Result<PathBuf> {
    let bytes = decode_base64_content(&profile.profile_content, "provisioning profile")?;
    let default_name = profile_default_filename(profile);
    let target = match output {
        Some(path) if multiple || path.is_dir() => path.join(&default_name),
        Some(path) => path.to_path_buf(),
        None => PathBuf::from(&default_name),
    };

    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory: {}", parent.display()))?;
    }
    std::fs::write(&target, &bytes).with_context(|| {
        format!(
            "failed to write provisioning profile file: {}",
            target.display()
        )
    })?;
    Ok(target)
}

pub fn install_profile_to_dirs(profile: &ProfileRow, dirs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let bytes = decode_base64_content(&profile.profile_content, "provisioning profile")?;
    let filename = profile_default_filename(profile);
    let mut installed = Vec::with_capacity(dirs.len());
    for dir in dirs {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("failed to create profile directory: {}", dir.display()))?;
        let target = dir.join(&filename);
        std::fs::write(&target, &bytes).with_context(|| {
            format!(
                "failed to install provisioning profile to: {}",
                target.display()
            )
        })?;
        installed.push(target);
    }
    Ok(installed)
}

fn default_xcode_profile_dirs() -> Result<Vec<PathBuf>> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("unable to determine home directory for `--install`"))?;
    Ok(vec![
        home.join("Library")
            .join("MobileDevice")
            .join("Provisioning Profiles"),
        home.join("Library")
            .join("Developer")
            .join("Xcode")
            .join("UserData")
            .join("Provisioning Profiles"),
    ])
}

fn profile_type_requires_devices(profile_type: &str) -> bool {
    profile_type.ends_with("_DEVELOPMENT") || profile_type.ends_with("_ADHOC")
}

fn profile_type_platform(profile_type: &str) -> &'static str {
    if profile_type.starts_with("MAC_") {
        "MAC_OS"
    } else {
        "IOS"
    }
}

fn print_profiles(profiles: Vec<ProfileRow>, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(&profiles, global.json.as_deref());
    }
    let rows = profiles
        .into_iter()
        .map(|profile| {
            vec![
                profile.id,
                profile.name,
                profile.bundle_id,
                profile.profile_type,
                profile.profile_state,
                profile.uuid,
                profile.expiration_date,
            ]
        })
        .collect::<Vec<_>>();
    print_table(
        &[
            "ID",
            "NAME",
            "BUNDLE_ID",
            "TYPE",
            "STATE",
            "UUID",
            "EXPIRES",
        ],
        &rows,
    );
    Ok(())
}

fn parse_profiles_response(value: &Value) -> Result<Vec<ProfileRow>> {
    let included = extract_bundle_ids(value);
    value
        .get("data")
        .and_then(Value::as_array)
        .unwrap_or(&Vec::new())
        .iter()
        .map(|item| parse_profile_item(item, &included))
        .collect()
}

fn extract_bundle_ids(value: &Value) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(included) = value.get("included").and_then(Value::as_array) else {
        return map;
    };
    for item in included {
        if item.get("type").and_then(Value::as_str) != Some("bundleIds") {
            continue;
        }
        if let Some(record) = parse_bundle_id_item(item) {
            map.insert(record.id, record.identifier);
        }
    }
    map
}

fn parse_bundle_id_item(value: &Value) -> Option<BundleIdRecord> {
    let id = value.get("id")?.as_str()?.to_string();
    let attrs = value.get("attributes")?.as_object()?;
    let identifier = attr_string(attrs, "identifier");
    let platform = attr_string(attrs, "platform");
    Some(BundleIdRecord {
        id,
        identifier,
        platform,
    })
}

fn parse_profile_item(value: &Value, bundle_ids: &HashMap<String, String>) -> Result<ProfileRow> {
    let attrs = value
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("missing profile attributes"))?;
    let bundle_id = value
        .pointer("/relationships/bundleId/data/id")
        .and_then(Value::as_str)
        .and_then(|id| bundle_ids.get(id))
        .cloned()
        .unwrap_or_default();

    Ok(ProfileRow {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        name: attr_string(attrs, "name"),
        bundle_id,
        profile_type: attr_string(attrs, "profileType"),
        profile_state: attr_string(attrs, "profileState"),
        platform: attr_string(attrs, "platform"),
        uuid: attr_string(attrs, "uuid"),
        expiration_date: attr_string(attrs, "expirationDate"),
        profile_content: attr_string(attrs, "profileContent"),
    })
}

fn attr_string(attrs: &Map<String, Value>, key: &str) -> String {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use clap::Parser;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        args: ProfileArgs,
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
    fn parses_profile_commands_and_rejects_invalid_values() {
        let cli = TestCli::try_parse_from([
            "test",
            "download",
            "--bundle-id",
            "com.example.myapp",
            "--type",
            "IOS_APP_STORE",
            "--install",
        ])
        .unwrap();
        let ProfileCommand::Download(args) = cli.args.command else {
            panic!("expected download command");
        };
        assert!(args.profile.is_none());
        assert_eq!(args.bundle_id.as_deref(), Some("com.example.myapp"));
        assert_eq!(args.profile_type.as_deref(), Some("IOS_APP_STORE"));
        assert!(args.install);

        let cli = TestCli::try_parse_from([
            "test",
            "create",
            "--name",
            "MyApp Dev",
            "--bundle-id",
            "com.example.myapp",
            "--type",
            "IOS_APP_DEVELOPMENT",
            "--certificate",
            "CERT1",
            "--certificate",
            "CERT2",
            "--all-devices",
        ])
        .unwrap();
        let ProfileCommand::Create(args) = cli.args.command else {
            panic!("expected create command");
        };
        assert_eq!(args.certificates, vec!["CERT1", "CERT2"]);
        assert!(args.all_devices);

        assert!(TestCli::try_parse_from(["test", "list", "--type", "BAD_TYPE"]).is_err());
        assert!(TestCli::try_parse_from(["test", "list", "--state", "EXPIRED"]).is_err());
    }

    #[test]
    fn picks_correct_profile_extension_by_platform() {
        let ios = ProfileRow {
            id: "P1".to_string(),
            name: "iOS Store".to_string(),
            bundle_id: "com.example.app".to_string(),
            profile_type: "IOS_APP_STORE".to_string(),
            profile_state: "ACTIVE".to_string(),
            platform: "IOS".to_string(),
            uuid: "11111111-2222-3333-4444-555555555555".to_string(),
            expiration_date: "2027-01-01T00:00:00Z".to_string(),
            profile_content: String::new(),
        };
        assert_eq!(
            profile_default_filename(&ios),
            "11111111-2222-3333-4444-555555555555.mobileprovision"
        );

        let mac = ProfileRow {
            profile_type: "MAC_APP_STORE".to_string(),
            platform: "MAC_OS".to_string(),
            ..ios
        };
        assert_eq!(
            profile_default_filename(&mac),
            "11111111-2222-3333-4444-555555555555.provisionprofile"
        );
    }

    #[tokio::test]
    async fn downloads_and_installs_profiles_by_bundle_id() {
        let profile_bytes = b"FAKE-MOBILEPROVISION-CMS-BYTES";
        let profile_b64 = base64::engine::general_purpose::STANDARD.encode(profile_bytes);
        let profile_b64_clone = profile_b64.clone();

        let (base_url, _) =
            spawn_mock_server(
                move |req| match (req.method.as_str(), req.target.as_str()) {
                    ("GET", t) if t.starts_with("/v1/bundleIds?") => MockResponse::json(
                        200,
                        json!({
                            "data": [
                                {
                                    "id": "BID-WIDGET",
                                    "type": "bundleIds",
                                    "attributes": {
                                        "identifier": "com.example.myapp.widget",
                                        "platform": "IOS"
                                    }
                                },
                                {
                                    "id": "BID-MAIN",
                                    "type": "bundleIds",
                                    "attributes": {
                                        "identifier": "com.example.myapp",
                                        "platform": "IOS"
                                    }
                                }
                            ]
                        }),
                    ),
                    ("GET", t) if t.starts_with("/v1/bundleIds/BID-MAIN/profiles") => {
                        MockResponse::json(
                            200,
                            json!({
                                "data": [
                                    {
                                        "id": "PROF-OLD",
                                        "type": "profiles",
                                        "attributes": {
                                            "name": "MyApp AppStore Old",
                                            "profileType": "IOS_APP_STORE",
                                            "profileState": "INVALID",
                                            "platform": "IOS",
                                            "uuid": "aaaa-old",
                                            "expirationDate": "2026-01-01T00:00:00Z",
                                            "profileContent": profile_b64_clone
                                        }
                                    },
                                    {
                                        "id": "PROF-ACTIVE",
                                        "type": "profiles",
                                        "attributes": {
                                            "name": "MyApp AppStore",
                                            "profileType": "IOS_APP_STORE",
                                            "profileState": "ACTIVE",
                                            "platform": "IOS",
                                            "uuid": "bbbb-active",
                                            "expirationDate": "2027-01-01T00:00:00Z",
                                            "profileContent": profile_b64_clone
                                        }
                                    }
                                ]
                            }),
                        )
                    }
                    _ => MockResponse::json(404, json!({})),
                },
            )
            .await;

        let ctx = AppStoreConnectContext::for_test(base_url);
        let dir = tempfile::tempdir().unwrap();
        let output_dir = dir.path().join("out");
        std::fs::create_dir_all(&output_dir).unwrap();
        let install_dir_1 = dir.path().join("xcode-legacy");
        let install_dir_2 = dir.path().join("xcode-16");

        execute_with_context(
            &ctx,
            &ProfileArgs {
                command: ProfileCommand::Download(ProfileDownloadArgs {
                    profile: None,
                    bundle_id: Some("com.example.myapp".to_string()),
                    profile_type: Some("IOS_APP_STORE".to_string()),
                    state: None,
                    output: Some(output_dir.clone()),
                    install: true,
                }),
            },
            &default_global(),
            &[install_dir_1.clone(), install_dir_2.clone()],
        )
        .await
        .unwrap();

        // Only the ACTIVE profile is downloaded & installed.
        assert_eq!(
            std::fs::read(output_dir.join("bbbb-active.mobileprovision")).unwrap(),
            profile_bytes
        );
        assert!(!output_dir.join("aaaa-old.mobileprovision").exists());
        assert_eq!(
            std::fs::read(install_dir_1.join("bbbb-active.mobileprovision")).unwrap(),
            profile_bytes
        );
        assert_eq!(
            std::fs::read(install_dir_2.join("bbbb-active.mobileprovision")).unwrap(),
            profile_bytes
        );
    }

    #[tokio::test]
    async fn creates_development_profile_with_all_devices_and_deletes_by_name() {
        let profile_bytes = b"DEV-PROFILE-BYTES";
        let profile_b64 = base64::engine::general_purpose::STANDARD.encode(profile_bytes);
        let profile_b64_clone = profile_b64.clone();

        let (base_url, recorded) =
            spawn_mock_server(
                move |req| match (req.method.as_str(), req.target.as_str()) {
                    ("GET", t) if t.starts_with("/v1/bundleIds?") => MockResponse::json(
                        200,
                        json!({
                            "data": [{
                                "id": "BID-1",
                                "type": "bundleIds",
                                "attributes": {
                                    "identifier": "com.example.myapp",
                                    "platform": "IOS"
                                }
                            }]
                        }),
                    ),
                    ("GET", t) if t.starts_with("/v1/devices?") => MockResponse::json(
                        200,
                        json!({
                            "data": [
                                { "id": "DEV-1", "type": "devices" },
                                { "id": "DEV-2", "type": "devices" }
                            ]
                        }),
                    ),
                    ("POST", "/v1/profiles") => MockResponse::json(
                        201,
                        json!({
                            "data": {
                                "id": "PROF-NEW",
                                "type": "profiles",
                                "attributes": {
                                    "name": "MyApp Dev",
                                    "profileType": "IOS_APP_DEVELOPMENT",
                                    "profileState": "ACTIVE",
                                    "platform": "IOS",
                                    "uuid": "cccc-dev",
                                    "expirationDate": "2027-06-01T00:00:00Z",
                                    "profileContent": profile_b64_clone
                                }
                            }
                        }),
                    ),
                    ("GET", t) if t.starts_with("/v1/profiles?") => MockResponse::json(
                        200,
                        json!({
                            "data": [{
                                "id": "PROF-NEW",
                                "type": "profiles",
                                "attributes": {
                                    "name": "MyApp Dev",
                                    "profileType": "IOS_APP_DEVELOPMENT",
                                    "profileState": "ACTIVE",
                                    "platform": "IOS",
                                    "uuid": "cccc-dev",
                                    "expirationDate": "2027-06-01T00:00:00Z",
                                    "profileContent": profile_b64_clone
                                }
                            }]
                        }),
                    ),
                    ("DELETE", "/v1/profiles/PROF-NEW") => MockResponse::no_content(),
                    _ => MockResponse::json(404, json!({})),
                },
            )
            .await;

        let ctx = AppStoreConnectContext::for_test(base_url);
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("dev.mobileprovision");

        // Creating development profile without devices fails upfront.
        let err = execute_with_context(
            &ctx,
            &ProfileArgs {
                command: ProfileCommand::Create(ProfileCreateArgs {
                    name: "MyApp Dev".to_string(),
                    bundle_id: "com.example.myapp".to_string(),
                    profile_type: "IOS_APP_DEVELOPMENT".to_string(),
                    certificates: vec!["CERT-1".to_string()],
                    devices: vec![],
                    all_devices: false,
                    output: None,
                    install: false,
                }),
            },
            &default_global(),
            &[],
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("requires devices"), "{err}");

        // Create with --all-devices and --output
        execute_with_context(
            &ctx,
            &ProfileArgs {
                command: ProfileCommand::Create(ProfileCreateArgs {
                    name: "MyApp Dev".to_string(),
                    bundle_id: "com.example.myapp".to_string(),
                    profile_type: "IOS_APP_DEVELOPMENT".to_string(),
                    certificates: vec!["CERT-1".to_string()],
                    devices: vec![],
                    all_devices: true,
                    output: Some(saved.clone()),
                    install: false,
                }),
            },
            &default_global(),
            &[],
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&saved).unwrap(), profile_bytes);

        // Delete by exact name (with spaces)
        execute_with_context(
            &ctx,
            &ProfileArgs {
                command: ProfileCommand::Delete(ProfileDeleteArgs {
                    profile: "MyApp Dev".to_string(),
                }),
            },
            &default_global(),
            &[],
        )
        .await
        .unwrap();

        let requests = recorded.lock().unwrap();
        assert!(requests.iter().any(|r| {
            r.method == "POST"
                && r.target == "/v1/profiles"
                && r.body.contains("\"id\":\"BID-1\"")
                && r.body.contains("\"id\":\"CERT-1\"")
                && r.body.contains("\"id\":\"DEV-1\"")
                && r.body.contains("\"id\":\"DEV-2\"")
        }));
        assert!(
            requests
                .iter()
                .any(|r| r.method == "DELETE" && r.target == "/v1/profiles/PROF-NEW")
        );
    }

    #[tokio::test]
    async fn lists_profiles_with_included_bundle_id_and_creates_app_store_profile_without_devices()
    {
        let (base_url, recorded) =
            spawn_mock_server(|req| match (req.method.as_str(), req.target.as_str()) {
                ("GET", t) if t.starts_with("/v1/profiles?") => MockResponse::json(
                    200,
                    json!({
                        "data": [{
                            "id": "PROF-1",
                            "type": "profiles",
                            "attributes": {
                                "name": "Store Profile",
                                "profileType": "IOS_APP_STORE",
                                "profileState": "ACTIVE",
                                "platform": "IOS",
                                "uuid": "uuid-1",
                                "expirationDate": "2027-01-01T00:00:00Z"
                            },
                            "relationships": {
                                "bundleId": { "data": { "type": "bundleIds", "id": "BID-1" } }
                            }
                        }],
                        "included": [{
                            "id": "BID-1",
                            "type": "bundleIds",
                            "attributes": { "identifier": "com.example.myapp", "platform": "IOS" }
                        }]
                    }),
                ),
                ("GET", t) if t.starts_with("/v1/bundleIds?") => MockResponse::json(
                    200,
                    json!({
                        "data": [{
                            "id": "BID-1",
                            "type": "bundleIds",
                            "attributes": { "identifier": "com.example.myapp", "platform": "IOS" }
                        }]
                    }),
                ),
                ("POST", "/v1/profiles") => MockResponse::json(
                    201,
                    json!({
                        "data": {
                            "id": "PROF-STORE",
                            "type": "profiles",
                            "attributes": {
                                "name": "MyApp AppStore",
                                "profileType": "IOS_APP_STORE",
                                "profileState": "ACTIVE",
                                "platform": "IOS",
                                "uuid": "uuid-store",
                                "expirationDate": "2027-12-01T00:00:00Z"
                            }
                        }
                    }),
                ),
                _ => MockResponse::json(404, json!({})),
            })
            .await;

        let ctx = AppStoreConnectContext::for_test(base_url);

        let profiles = list_profiles(
            &ctx,
            None,
            Some("IOS_APP_STORE"),
            Some("ACTIVE"),
            None,
            Some(20),
            false,
        )
        .await
        .unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].bundle_id, "com.example.myapp");

        // Download without profile or bundle-id errors cleanly.
        let err = execute_with_context(
            &ctx,
            &ProfileArgs {
                command: ProfileCommand::Download(ProfileDownloadArgs {
                    profile: None,
                    bundle_id: None,
                    profile_type: None,
                    state: None,
                    output: None,
                    install: false,
                }),
            },
            &default_global(),
            &[],
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("--bundle-id"), "{err}");

        // Create IOS_APP_STORE profile omits `devices` relationship.
        execute_with_context(
            &ctx,
            &ProfileArgs {
                command: ProfileCommand::Create(ProfileCreateArgs {
                    name: "MyApp AppStore".to_string(),
                    bundle_id: "com.example.myapp".to_string(),
                    profile_type: "IOS_APP_STORE".to_string(),
                    certificates: vec!["CERT-DIST".to_string()],
                    devices: vec![],
                    all_devices: false,
                    output: None,
                    install: false,
                }),
            },
            &default_global(),
            &[],
        )
        .await
        .unwrap();

        let requests = recorded.lock().unwrap();
        assert!(requests.iter().any(|r| {
            r.method == "GET"
                && r.target.contains("include=bundleId")
                && r.target.contains("filter%5BprofileType%5D=IOS_APP_STORE")
                && r.target.contains("filter%5BprofileState%5D=ACTIVE")
        }));
        let post = requests
            .iter()
            .find(|r| r.method == "POST" && r.target == "/v1/profiles")
            .unwrap();
        assert!(!post.body.contains("\"devices\""), "{}", post.body);
        assert!(post.body.contains("\"id\":\"CERT-DIST\""), "{}", post.body);
    }
}
