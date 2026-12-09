use laravel::Application;
use laravel::config::Env;
use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::TrustHosts;

use crate::http::middleware::cors_and_auth;
use crate::routes;
use crate::state::AppState;

/// Configures the Laravel Rust [`ApplicationBuilder`] for Fastforge Studio.
///
/// Uses an isolated environment so host `.env` files in arbitrary user project
/// directories never interfere with the embedded Studio API server.
pub fn configure(state: AppState) -> ApplicationBuilder {
    Application::configure()
        .replace_env(Env::from_iter([
            ("APP_NAME", "Fastforge Studio"),
            ("APP_ENV", "local"),
            ("APP_DEBUG", "false"),
        ]))
        .with_services(move |app| {
            app.instance(state);
        })
        .with_middleware(|middleware, _| {
            middleware.remove::<TrustHosts>().prepend(cors_and_auth);
        })
        .with_routing(|routing, _| {
            routing.routes(routes::api::routes);
        })
}
