use crate::MicrosoftStoreContext;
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
    Put(ApiBodyRequestArgs),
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
    let context = MicrosoftStoreContext::from_env().await?;
    execute_with_context(args, global, &context).await
}

pub async fn execute_with_context(
    args: &ApiArgs,
    global: &GlobalArgs,
    context: &MicrosoftStoreContext,
) -> Result<()> {
    match &args.command {
        ApiCommand::Get(req) => send_without_body(context, reqwest::Method::GET, req, global).await,
        ApiCommand::Delete(req) => {
            send_without_body(context, reqwest::Method::DELETE, req, global).await
        }
        ApiCommand::Post(req) => send_with_body(context, reqwest::Method::POST, req, global).await,
        ApiCommand::Put(req) => send_with_body(context, reqwest::Method::PUT, req, global).await,
        ApiCommand::Patch(req) => {
            send_with_body(context, reqwest::Method::PATCH, req, global).await
        }
    }
}

async fn send_without_body(
    context: &MicrosoftStoreContext,
    method: reqwest::Method,
    args: &ApiRequestArgs,
    global: &GlobalArgs,
) -> Result<()> {
    validate_path(&args.path)?;
    let url = context.api_url(&args.path);
    if global.is_verbose() {
        eprintln!("{method} {url}");
    }
    let mut request = context.http.request(method, url);
    for (key, value) in parse_query(&args.query)? {
        request = request.query(&[(key, value)]);
    }
    print_response(request.send().await?, global).await
}

async fn send_with_body(
    context: &MicrosoftStoreContext,
    method: reqwest::Method,
    args: &ApiBodyRequestArgs,
    global: &GlobalArgs,
) -> Result<()> {
    validate_path(&args.path)?;
    let url = context.api_url(&args.path);
    if global.is_verbose() {
        eprintln!("{method} {url}");
    }
    let mut request = context.http.request(method, url);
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

async fn print_response(response: reqwest::Response, global: &GlobalArgs) -> Result<()> {
    let status = response.status();
    let text = response.text().await?;
    if global.debug {
        eprintln!("status={status} bytes={}", text.len());
    }
    if !status.is_success() {
        return Err(anyhow!(
            "Microsoft Store API request failed: {status}\n{text}"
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

pub fn validate_path(path: &str) -> Result<()> {
    if !path.starts_with("/v1.0/my/") || path.contains("://") {
        return Err(anyhow!("API path must start with /v1.0/my/"));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accepts_partner_center_relative_paths() {
        assert!(validate_path("/v1.0/my/applications").is_ok());
        assert!(validate_path("/v1.0/my/applications/9NBLGGH4R315/submissions").is_ok());
        assert!(
            validate_path("https://manage.devcenter.microsoft.com/v1.0/my/applications").is_err()
        );
        assert!(validate_path("/applications").is_err());
    }
}
