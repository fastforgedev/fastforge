use super::{AppCatalogInfo, DEFAULT_CATALOG_ROOT, LanguageCatalogInfo};
use crate::AppGalleryContext;
use crate::cli::GlobalArgs;
use crate::cli::commands::app::{ensure_success, resolve_app_id};
use crate::types::{AppInfo, LanguageInfo};
use anyhow::{Context, Result, anyhow};
use clap::Args;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Args, Debug)]
pub struct PushArgs {
    /// AppGallery app ID or package name
    #[arg(long = "app")]
    pub app: String,

    /// Release type (1 = official release, 3 = open testing)
    #[arg(long = "release-type", default_value_t = 1)]
    pub release_type: i32,

    /// Input directory root. Defaults to `.fastforge/stores/appgallery`
    #[arg(long = "input")]
    pub input: Option<String>,

    /// Preview field-level changes against remote AppGallery state without mutating
    #[arg(long = "dry-run", default_value_t = false)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct PushAction {
    resource_type: &'static str,
    lang: Option<String>,
    action: &'static str,
    details: String,
    fields: Vec<&'static str>,
}

impl PushAction {
    fn is_mutation(&self) -> bool {
        self.action != "unchanged"
    }
}

struct PushPlan {
    actions: Vec<PushAction>,
    app_update: Option<AppCatalogInfo>,
    language_updates: Vec<(String, LanguageCatalogInfo, &'static str)>,
}

pub async fn execute(args: &PushArgs, _global: &GlobalArgs) -> Result<()> {
    let context = AppGalleryContext::from_env().await?;
    execute_with_context(args, &context).await
}

pub async fn execute_with_context(args: &PushArgs, context: &AppGalleryContext) -> Result<()> {
    let app_id = resolve_app_id(context, &args.app).await?;
    let base_dir = args
        .input
        .as_deref()
        .map(Path::new)
        .unwrap_or_else(|| Path::new(DEFAULT_CATALOG_ROOT))
        .join(&app_id);

    if !base_dir.is_dir() {
        return Err(anyhow!(
            "AppGallery catalog directory does not exist: {}",
            base_dir.display()
        ));
    }

    eprintln!(
        "📂 Reading AppGallery catalog directory: {}",
        base_dir.display()
    );
    let plan = build_push_plan(context, &app_id, args.release_type, &base_dir).await?;

    if plan.actions.is_empty() {
        eprintln!("⚠ No AppGallery catalog files found. Nothing to do.");
        return Ok(());
    }

    if args.dry_run {
        print_dry_run_plan(&plan.actions);
        return Ok(());
    }

    if plan.app_update.is_none() && plan.language_updates.is_empty() {
        eprintln!("No AppGallery catalog changes detected for {app_id}.");
        return Ok(());
    }

    eprintln!("\n🚀 Executing AppGallery push...");
    let mut pushed = 0usize;

    if let Some(app_info) = &plan.app_update {
        let update = app_info.to_update();
        let response = context
            .client
            .update_app_info(&app_id, Some(args.release_type), None, &update)
            .await
            .map_err(|e| anyhow!("failed to update AppGallery app info: {e}"))?
            .into_inner();
        ensure_success(response.ret.code, &response.ret.msg)?;
        eprintln!("  ✓ app.yaml");
        pushed += 1;
    }

    for (lang, info, verb) in &plan.language_updates {
        let update = info.to_update(lang);
        let response = context
            .client
            .update_app_language_info(&app_id, Some(args.release_type), None, &update)
            .await
            .map_err(|e| anyhow!("failed to update AppGallery language `{lang}`: {e}"))?
            .into_inner();
        ensure_success(response.ret.code, &response.ret.msg)?;
        eprintln!("  ✓ languages/{lang}.yaml ({verb})");
        pushed += 1;
    }

    eprintln!("\n✅ Push complete. {pushed} resource(s) updated.");
    Ok(())
}

async fn build_push_plan(
    context: &AppGalleryContext,
    app_id: &str,
    release_type: i32,
    base_dir: &Path,
) -> Result<PushPlan> {
    let response = context
        .client
        .get_app_info(app_id, None, Some(release_type), None)
        .await
        .map_err(|e| anyhow!("failed to fetch remote AppGallery app info: {e}"))?
        .into_inner();
    ensure_success(response.ret.code, &response.ret.msg)?;

    let remote_app = response.app_info.unwrap_or_else(empty_app_info);
    let remote_langs: HashMap<String, LanguageInfo> = response
        .languages
        .into_iter()
        .filter_map(|info| info.lang.clone().map(|lang| (lang, info)))
        .collect();

    let mut actions = Vec::new();
    let mut app_update = None;

    let app_yaml_path = base_dir.join("app.yaml");
    if app_yaml_path.exists() {
        let local_app: AppCatalogInfo = read_yaml(&app_yaml_path)?;
        let changed = local_app.changed_fields(&remote_app);
        if changed.is_empty() {
            actions.push(PushAction {
                resource_type: "appInfo",
                lang: None,
                action: "unchanged",
                details: "app.yaml".into(),
                fields: Vec::new(),
            });
        } else {
            actions.push(PushAction {
                resource_type: "appInfo",
                lang: None,
                action: "update",
                details: "app.yaml".into(),
                fields: changed,
            });
            app_update = Some(local_app);
        }
    }

    let mut language_updates = Vec::new();
    for (lang, path) in language_files(&base_dir.join("languages"))? {
        let mut local_lang: LanguageCatalogInfo = read_yaml(&path)?;
        local_lang.lang = Some(lang.clone());
        if let Some(remote) = remote_langs.get(&lang) {
            let changed = local_lang.changed_fields(remote);
            if changed.is_empty() {
                actions.push(PushAction {
                    resource_type: "languages",
                    lang: Some(lang.clone()),
                    action: "unchanged",
                    details: format!("languages/{lang}.yaml"),
                    fields: Vec::new(),
                });
            } else {
                actions.push(PushAction {
                    resource_type: "languages",
                    lang: Some(lang.clone()),
                    action: "update",
                    details: format!("languages/{lang}.yaml"),
                    fields: changed,
                });
                language_updates.push((lang, local_lang, "updated"));
            }
        } else {
            actions.push(PushAction {
                resource_type: "languages",
                lang: Some(lang.clone()),
                action: "create",
                details: format!("languages/{lang}.yaml"),
                fields: local_lang.present_fields(),
            });
            language_updates.push((lang, local_lang, "created"));
        }
    }

    Ok(PushPlan {
        actions,
        app_update,
        language_updates,
    })
}

fn empty_app_info() -> AppInfo {
    serde_json::from_value(serde_json::json!({})).expect("empty AppInfo must deserialize")
}

fn read_yaml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    serde_yaml::from_str(&content).with_context(|| format!("failed to parse {}", path.display()))
}

fn language_files(languages_dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    if !languages_dir.is_dir() {
        return Ok(files);
    }
    for entry in std::fs::read_dir(languages_dir).context("reading AppGallery languages")? {
        let entry = entry?;
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if ext == "yaml" || ext == "yml" {
            let lang = path
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if !lang.is_empty() {
                files.push((lang, path));
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

fn print_dry_run_plan(actions: &[PushAction]) {
    let changes = actions.iter().filter(|a| a.is_mutation()).count();
    let unchanged = actions.len() - changes;
    eprintln!("\n📋 Dry run — {changes} change(s), {unchanged} unchanged (remote diff):");
    for a in actions {
        let fields = if a.fields.is_empty() {
            String::new()
        } else {
            format!(" [fields: {}]", a.fields.join(", "))
        };
        eprintln!(
            "  [{:>9}] {} {} {}{}",
            a.action,
            a.resource_type,
            a.lang.as_deref().unwrap_or(""),
            a.details,
            fields
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn temp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()))
    }

    async fn spawn_mock_agc(
        handler: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static,
    ) -> (String, Arc<Mutex<Vec<(String, String)>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let handler = Arc::new(handler);

        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let recorded = recorded.clone();
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16 * 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first = req.lines().next().unwrap_or_default();
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_string();
                    let target = parts.next().unwrap_or_default().to_string();
                    recorded
                        .lock()
                        .unwrap()
                        .push((method.clone(), target.clone()));
                    let (status, body) = handler(&method, &target);
                    let reason = if status == 200 { "OK" } else { "Error" };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        (format!("http://{addr}"), calls)
    }

    #[tokio::test]
    async fn dry_run_diffs_app_and_languages_without_mutating() {
        let (base_url, calls) = spawn_mock_agc(|method, target| {
            if method == "GET" && target.starts_with("/api/publish/v2/app-info") {
                (
                    200,
                    json!({
                        "ret": {"code": 0, "msg": "ok"},
                        "appInfo": {
                            "defaultLang": "en-US",
                            "privacyPolicy": "https://old.example.com/privacy"
                        },
                        "languages": [
                            {
                                "lang": "en-US",
                                "appName": "Demo App",
                                "appDesc": "Old desc",
                                "briefInfo": "Same brief"
                            },
                            {
                                "lang": "zh-CN",
                                "appName": "演示应用"
                            }
                        ]
                    })
                    .to_string(),
                )
            } else {
                (200, json!({"ret": {"code": 0, "msg": "ok"}}).to_string())
            }
        })
        .await;

        let root = temp_dir("fastforge-agc-dryrun");
        let app_dir = root.join("100200300");
        std::fs::create_dir_all(app_dir.join("languages")).unwrap();
        std::fs::write(
            app_dir.join("app.yaml"),
            "appId: '100200300'\ndefaultLang: en-US\nprivacyPolicy: https://new.example.com/privacy\n",
        )
        .unwrap();
        std::fs::write(
            app_dir.join("languages/en-US.yaml"),
            "appName: Demo App\nappDesc: New desc\nbriefInfo: Same brief\n",
        )
        .unwrap();
        std::fs::write(app_dir.join("languages/zh-CN.yaml"), "appName: 演示应用\n").unwrap();
        std::fs::write(app_dir.join("languages/ja-JP.yaml"), "appName: デモ\n").unwrap();

        let ctx = AppGalleryContext::for_test(base_url);
        let plan = build_push_plan(&ctx, "100200300", 1, &app_dir)
            .await
            .unwrap();

        assert!(plan.actions.iter().any(|a| a.resource_type == "appInfo"
            && a.action == "update"
            && a.fields == vec!["privacyPolicy"]));
        assert!(
            plan.actions
                .iter()
                .any(|a| a.lang.as_deref() == Some("en-US")
                    && a.action == "update"
                    && a.fields == vec!["appDesc"])
        );
        assert!(
            plan.actions
                .iter()
                .any(|a| a.lang.as_deref() == Some("zh-CN") && a.action == "unchanged")
        );
        assert!(
            plan.actions
                .iter()
                .any(|a| a.lang.as_deref() == Some("ja-JP") && a.action == "create")
        );

        // Verify execute_with_context --dry-run sends zero PUTs
        execute_with_context(
            &PushArgs {
                app: "100200300".into(),
                release_type: 1,
                input: Some(root.to_string_lossy().into_owned()),
                dry_run: true,
            },
            &ctx,
        )
        .await
        .unwrap();
        assert!(calls.lock().unwrap().iter().all(|(m, _)| m == "GET"));

        // Now run live push and verify only changed resources are PUT
        execute_with_context(
            &PushArgs {
                app: "100200300".into(),
                release_type: 1,
                input: Some(root.to_string_lossy().into_owned()),
                dry_run: false,
            },
            &ctx,
        )
        .await
        .unwrap();
        let recorded = calls.lock().unwrap();
        let app_puts = recorded
            .iter()
            .filter(|(m, t)| m == "PUT" && t.starts_with("/api/publish/v2/app-info"))
            .count();
        let lang_puts = recorded
            .iter()
            .filter(|(m, t)| m == "PUT" && t.starts_with("/api/publish/v2/app-language-info"))
            .count();
        assert_eq!(app_puts, 1);
        assert_eq!(lang_puts, 2); // en-US (update) + ja-JP (create); zh-CN skipped!

        std::fs::remove_dir_all(root).unwrap();
    }
}
