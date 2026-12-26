use crate::AppStoreConnectContext;
use crate::cli::GlobalArgs;
use anyhow::{Context as _, Result, anyhow};
use clap::{Args, Subcommand};
use serde_json::Value;
use std::fs;

#[derive(Args, Debug)]
pub struct ApiArgs {
    #[command(subcommand)]
    pub command: ApiCommand,
}

#[derive(Subcommand, Debug)]
pub enum ApiCommand {
    Get(ApiRequestArgs),
    Post(ApiBodyRequestArgs),
    Patch(ApiBodyRequestArgs),
    Delete(ApiRequestArgs),
}

#[derive(Args, Debug)]
pub struct ApiRequestArgs {
    #[arg(value_name = "PATH")]
    pub path: String,
    #[arg(long = "query", value_name = "KEY=VALUE")]
    pub query: Vec<String>,
}

#[derive(Args, Debug)]
pub struct ApiBodyRequestArgs {
    #[arg(value_name = "PATH")]
    pub path: String,
    #[arg(long = "query", value_name = "KEY=VALUE")]
    pub query: Vec<String>,
    #[arg(long = "input")]
    pub input: Option<String>,
}

pub async fn execute(args: &ApiArgs, global: &GlobalArgs) -> Result<()> {
    let ctx = AppStoreConnectContext::from_env()?;
    match &args.command {
        ApiCommand::Get(args) => send_without_body(&ctx, reqwest::Method::GET, args, global).await,
        ApiCommand::Delete(args) => {
            send_without_body(&ctx, reqwest::Method::DELETE, args, global).await
        }
        ApiCommand::Post(args) => send_with_body(&ctx, reqwest::Method::POST, args, global).await,
        ApiCommand::Patch(args) => send_with_body(&ctx, reqwest::Method::PATCH, args, global).await,
    }
}

async fn send_without_body(
    ctx: &AppStoreConnectContext,
    method: reqwest::Method,
    args: &ApiRequestArgs,
    global: &GlobalArgs,
) -> Result<()> {
    validate_path(&args.path)?;
    let url = ctx.url(&args.path);
    if global.is_verbose() {
        eprintln!("{method} {url}");
    }
    let mut request = ctx.http.request(method.clone(), url);
    for (key, value) in parse_query(&args.query)? {
        request = request.query(&[(key, value)]);
    }
    let response = request.send().await?;
    if method == reqwest::Method::GET && global.paginate {
        return print_paginated_response(ctx, response, global).await;
    }
    print_response(response, global).await
}

async fn send_with_body(
    ctx: &AppStoreConnectContext,
    method: reqwest::Method,
    args: &ApiBodyRequestArgs,
    global: &GlobalArgs,
) -> Result<()> {
    validate_path(&args.path)?;
    let url = ctx.url(&args.path);
    if global.is_verbose() {
        eprintln!("{method} {url}");
    }
    let mut request = ctx.http.request(method, url);
    for (key, value) in parse_query(&args.query)? {
        request = request.query(&[(key, value)]);
    }
    if let Some(input) = &args.input {
        let content = fs::read_to_string(input)
            .with_context(|| format!("failed to read input JSON file: {input}"))?;
        let body: Value = serde_json::from_str(&content)
            .with_context(|| format!("failed to parse input JSON file: {input}"))?;
        request = request.json(&body);
    }
    print_response(request.send().await?, global).await
}

async fn print_paginated_response(
    ctx: &AppStoreConnectContext,
    response: reqwest::Response,
    global: &GlobalArgs,
) -> Result<()> {
    let status = response.status();
    let text = response.text().await?;
    if global.debug {
        eprintln!("status={status} bytes={}", text.len());
    }
    if !status.is_success() {
        return Err(anyhow!(
            "App Store Connect API request failed: {status}\n{text}"
        ));
    }
    if text.trim().is_empty() {
        return Ok(());
    }
    let Ok(mut value) = serde_json::from_str::<Value>(&text) else {
        println!("{text}");
        return Ok(());
    };
    if value.get("data").and_then(Value::as_array).is_some()
        && value
            .get("links")
            .and_then(|links| links.get("next"))
            .and_then(Value::as_str)
            .is_some()
    {
        let merged = super::collect_json_pages(ctx, value.clone(), true).await?;
        if let Some(obj) = value.as_object_mut() {
            obj.insert("data".to_string(), Value::Array(merged));
            if let Some(links) = obj.get_mut("links").and_then(Value::as_object_mut) {
                links.remove("next");
            }
        }
    }
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}

async fn print_response(response: reqwest::Response, global: &GlobalArgs) -> Result<()> {
    let status = response.status();
    let text = response.text().await?;
    if global.debug {
        eprintln!("status={status} bytes={}", text.len());
    }
    if !status.is_success() {
        return Err(anyhow!(
            "App Store Connect API request failed: {status}\n{text}"
        ));
    }
    if text.trim().is_empty() {
        return Ok(());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(value) => println!("{}", serde_json::to_string_pretty(&value)?),
        Err(_) => println!("{text}"),
    }
    Ok(())
}

fn validate_path(path: &str) -> Result<()> {
    if !path.starts_with("/v1/") {
        return Err(anyhow!("API path must start with /v1/"));
    }
    Ok(())
}

fn parse_query(items: &[String]) -> Result<Vec<(&str, &str)>> {
    items
        .iter()
        .map(|item| {
            item.split_once('=')
                .ok_or_else(|| anyhow!("invalid --query item `{item}`; expected KEY=VALUE"))
        })
        .collect()
}
