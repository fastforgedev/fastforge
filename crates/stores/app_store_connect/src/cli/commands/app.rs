use crate::cli::GlobalArgs;
use crate::{AppStoreConnectContext, print_json, print_table};
use anyhow::{Result, anyhow};
use clap::{Args, Subcommand};
use serde::Serialize;
use serde_json::Value;

#[derive(Args, Debug)]
pub struct AppArgs {
    #[command(subcommand)]
    pub command: AppCommand,
}

#[derive(Subcommand, Debug)]
pub enum AppCommand {
    List,
    View(AppViewArgs),
}

#[derive(Args, Debug)]
pub struct AppViewArgs {
    #[arg(value_name = "APP")]
    pub app: String,
}

#[derive(Serialize)]
pub struct AppRow {
    pub id: String,
    pub name: String,
    #[serde(rename = "bundleId")]
    pub bundle_id: String,
    pub sku: String,
    pub locale: String,
}

pub async fn execute(args: &AppArgs, global: &GlobalArgs) -> Result<()> {
    let ctx = AppStoreConnectContext::from_env()?;
    match &args.command {
        AppCommand::List => list(&ctx, global).await,
        AppCommand::View(args) => view(&ctx, args, global).await,
    }
}

async fn list(ctx: &AppStoreConnectContext, global: &GlobalArgs) -> Result<()> {
    let apps = list_apps(ctx, global.limit, global.paginate).await?;
    print_apps(apps, global)
}

pub async fn list_apps(
    ctx: &AppStoreConnectContext,
    limit: Option<i64>,
    paginate: bool,
) -> Result<Vec<AppRow>> {
    let url = ctx.url("/v1/apps");
    crate::output::log_debug(&format!("GET {url} (paginate={paginate})"));
    let mut request = ctx.http.get(url);
    if let Some(limit) = limit {
        request = request.query(&[("limit", limit)]);
    }
    let response: Value = request.send().await?.error_for_status()?.json().await?;
    let items = super::collect_json_pages(ctx, response, paginate).await?;
    app_rows(&items)
}

async fn view(ctx: &AppStoreConnectContext, args: &AppViewArgs, global: &GlobalArgs) -> Result<()> {
    let app = resolve_app(ctx, &args.app).await?;
    print_apps(vec![app], global)
}

pub async fn resolve_app(ctx: &AppStoreConnectContext, app: &str) -> Result<AppRow> {
    if app.chars().all(|c| c.is_ascii_digit()) {
        let response = ctx
            .http
            .get(ctx.url(&format!("/v1/apps/{app}")))
            .send()
            .await?;
        if response.status().is_success() {
            let value: Value = response.json().await?;
            return app_row(
                value
                    .get("data")
                    .ok_or_else(|| anyhow!("missing app data"))?,
            );
        }
    }

    for filter in ["filter[bundleId]", "filter[sku]", "filter[name]"] {
        let response: Value = ctx
            .http
            .get(ctx.url("/v1/apps"))
            .query(&[(filter, app), ("limit", "2")])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let data = response
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("missing apps data"))?;
        if data.len() == 1 {
            return app_row(&data[0]);
        }
        if data.len() > 1 {
            return Err(anyhow!("app `{app}` matched multiple records"));
        }
    }

    Err(anyhow!("app `{app}` not found"))
}

fn print_apps(apps: Vec<AppRow>, global: &GlobalArgs) -> Result<()> {
    if global.json.is_some() {
        return print_json(&apps, global.json.as_deref());
    }
    let rows = apps
        .into_iter()
        .map(|app| vec![app.id, app.name, app.bundle_id, app.sku, app.locale])
        .collect::<Vec<_>>();
    print_table(&["ID", "NAME", "BUNDLE_ID", "SKU", "LOCALE"], &rows);
    Ok(())
}

fn app_rows(values: &[Value]) -> Result<Vec<AppRow>> {
    values.iter().map(app_row).collect()
}

fn app_row(value: &Value) -> Result<AppRow> {
    let attrs = value
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("missing app attributes"))?;
    Ok(AppRow {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        name: attr_string(attrs, "name"),
        bundle_id: attr_string(attrs, "bundleId"),
        sku: attr_string(attrs, "sku"),
        locale: attr_string(attrs, "primaryLocale"),
    })
}

fn attr_string(attrs: &serde_json::Map<String, Value>, key: &str) -> String {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn list_apps_follows_next_links_when_paginate_enabled() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");
        let page2_url = format!("{base_url}/v1/apps?cursor=page2");

        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let page2_url = page2_url.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let target = req
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or_default();
                    let body = if target.contains("cursor=page2") {
                        json!({
                            "data": [{
                                "id": "2",
                                "attributes": {
                                    "name": "App Two",
                                    "bundleId": "com.example.two",
                                    "sku": "TWO",
                                    "primaryLocale": "en-US"
                                }
                            }]
                        })
                    } else {
                        json!({
                            "data": [{
                                "id": "1",
                                "attributes": {
                                    "name": "App One",
                                    "bundleId": "com.example.one",
                                    "sku": "ONE",
                                    "primaryLocale": "en-US"
                                }
                            }],
                            "links": { "next": page2_url }
                        })
                    };
                    let body_str = serde_json::to_string(&body).unwrap();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_str}",
                        body_str.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let ctx = AppStoreConnectContext::for_test(base_url);
        let single_page = list_apps(&ctx, Some(1), false).await.unwrap();
        assert_eq!(single_page.len(), 1);
        assert_eq!(single_page[0].id, "1");

        let all_pages = list_apps(&ctx, Some(1), true).await.unwrap();
        assert_eq!(all_pages.len(), 2);
        assert_eq!(all_pages[0].id, "1");
        assert_eq!(all_pages[1].id, "2");
    }
}
