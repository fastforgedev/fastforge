use std::path::PathBuf;
use std::process::Command;

use anyhow::Result;
use clap::Args;
use fastforge_studio::{
    StudioServerConfig, bind_listener, build_app_state, ensure_project_registered,
    generate_auth_token, resolve_studio_home, serve,
};

#[derive(Args, Debug, Clone)]
pub struct StudioArgs {
    /// Interface to bind the local Studio API server on.
    #[arg(long, default_value = "127.0.0.1")]
    pub host: String,

    /// Port to bind the local Studio API server on.
    #[arg(long, default_value_t = 7391)]
    pub port: u16,

    /// Studio web UI URL to open in the browser.
    #[arg(long = "web-url", default_value = "https://studio.fastforge.dev")]
    pub web_url: String,

    /// Do not automatically open the browser after starting the server.
    #[arg(long = "no-open")]
    pub no_open: bool,

    /// Optional project directory to register and open automatically.
    #[arg(value_name = "DIR")]
    pub dir: Option<PathBuf>,
}

pub async fn execute(args: &StudioArgs) -> Result<()> {
    let studio_home = resolve_studio_home();
    let token = generate_auth_token();
    let cwd = std::env::current_dir().ok();

    let mut allowed_origins = Vec::new();
    if let Some(origin) = extract_origin(&args.web_url) {
        allowed_origins.push(origin);
    }

    let config = StudioServerConfig {
        host: args.host.clone(),
        port: args.port,
        studio_home: studio_home.clone(),
        auth_token: Some(token.clone()),
        allowed_origins,
        fastforge_version: env!("FASTFORGE_BUILD_VERSION").to_string(),
        default_cwd: cwd.clone(),
    };

    let state = build_app_state(&config)?;

    let registered_project_id = if let Some(dir) = &args.dir {
        ensure_project_registered(&state, dir, false)?
    } else if let Some(current_dir) = &cwd {
        ensure_project_registered(&state, current_dir, true)?
    } else {
        None
    };

    let (listener, local_addr) = bind_listener(&args.host, args.port).await?;
    let server_url = format!("http://{}:{}", args.host, local_addr.port());
    let launch_url = build_launch_url(
        &args.web_url,
        &server_url,
        &token,
        registered_project_id.as_deref(),
    );

    println!("Fastforge Studio API server listening on {server_url}");
    println!("Studio home:  {}", studio_home.display());
    println!("Auth token:   {token}");
    println!("Studio URL:   {launch_url}");
    if let Some(ref project_id) = registered_project_id {
        println!("Project ID:   {project_id}");
    }
    println!("Press Ctrl+C to stop.");

    if !args.no_open
        && let Err(err) = open_in_browser(&launch_url)
    {
        eprintln!("Failed to open browser automatically: {err}");
        eprintln!("Open this URL manually: {launch_url}");
    }

    serve(listener, state).await
}

fn build_launch_url(
    web_url: &str,
    server_url: &str,
    token: &str,
    project_id: Option<&str>,
) -> String {
    let base = web_url.split('#').next().unwrap_or(web_url);
    let mut fragment = format!("server={server_url}&token={token}");
    if let Some(id) = project_id {
        fragment.push_str(&format!("&project={id}"));
    }
    format!("{base}#{fragment}")
}

fn extract_origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{authority}"))
}

fn open_in_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn()?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open").arg(url).spawn()?;
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        Command::new("cmd").args(["/C", "start", "", url]).spawn()?;
        Ok(())
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = url;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{build_launch_url, extract_origin};

    #[test]
    fn builds_launch_url_with_and_without_project() {
        assert_eq!(
            build_launch_url(
                "https://studio.fastforge.dev",
                "http://127.0.0.1:7391",
                "tok123",
                None
            ),
            "https://studio.fastforge.dev#server=http://127.0.0.1:7391&token=tok123"
        );
        assert_eq!(
            build_launch_url(
                "https://studio.fastforge.dev#old",
                "http://127.0.0.1:7391",
                "tok123",
                Some("proj-1")
            ),
            "https://studio.fastforge.dev#server=http://127.0.0.1:7391&token=tok123&project=proj-1"
        );
    }

    #[test]
    fn extracts_origin_from_web_url() {
        assert_eq!(
            extract_origin("https://studio.fastforge.dev/app?foo=1"),
            Some("https://studio.fastforge.dev".to_string())
        );
        assert_eq!(
            extract_origin("http://127.0.0.1:5173/"),
            Some("http://127.0.0.1:5173".to_string())
        );
        assert_eq!(extract_origin("not-a-url"), None);
    }
}
