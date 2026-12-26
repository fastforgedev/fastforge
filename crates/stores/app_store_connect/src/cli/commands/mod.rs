pub mod api;
pub mod app;
pub mod build;
pub mod catalog;
pub mod submission;
pub mod testflight;
pub mod version;

use crate::AppStoreConnectContext;
use crate::output::log_debug;
use anyhow::Result;
use serde_json::Value;

/// Collect `data` items from a JSON:API list page, following `links.next` when `paginate` is true.
pub(crate) async fn collect_json_pages(
    ctx: &AppStoreConnectContext,
    mut page: Value,
    paginate: bool,
) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    let mut page_num = 1usize;
    loop {
        if let Some(data) = page.get("data").and_then(Value::as_array) {
            items.extend(data.iter().cloned());
        }
        if !paginate {
            break;
        }
        let Some(next_url) = page
            .get("links")
            .and_then(|links| links.get("next"))
            .and_then(Value::as_str)
            .filter(|url| !url.trim().is_empty())
        else {
            break;
        };
        page_num += 1;
        log_debug(&format!("GET page {page_num}: {next_url}"));
        page = ctx
            .http
            .get(ctx.url(next_url))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
    }
    Ok(items)
}
