use laravel::container::Inject;
use laravel::http::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
    ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_MAX_AGE, HeaderName, HeaderValue, ORIGIN, VARY,
};
use laravel::http::{
    HeaderMap, IntoResponse, Method, Next, Request, Response, StatusCode, middleware,
};

use crate::error::ApiError;
use crate::state::AppState;

const ACCESS_CONTROL_ALLOW_PRIVATE_NETWORK: HeaderName =
    HeaderName::from_static("access-control-allow-private-network");

/// Default origins permitted to call the local Studio API server.
pub const DEFAULT_ALLOWED_ORIGINS: &[&str] = &["https://studio.fastforge.dev"];

/// Checks whether a request `Origin` header is allowed to access the local API.
pub fn is_origin_allowed(origin: &str, extra_origins: &[String]) -> bool {
    if DEFAULT_ALLOWED_ORIGINS.contains(&origin) {
        return true;
    }
    if extra_origins.iter().any(|o| o == origin) {
        return true;
    }
    // Allow local development servers on loopback interfaces.
    origin.starts_with("http://localhost:")
        || origin == "http://localhost"
        || origin.starts_with("http://127.0.0.1:")
        || origin == "http://127.0.0.1"
        || origin.starts_with("http://[::1]:")
        || origin == "http://[::1]"
}

fn apply_cors_headers(headers: &mut HeaderMap, origin: &str) {
    if let Ok(val) = HeaderValue::from_str(origin) {
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, val);
    }
    headers.insert(
        ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE, OPTIONS"),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Authorization, Content-Type, Accept, Last-Event-ID"),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_CREDENTIALS,
        HeaderValue::from_static("true"),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_PRIVATE_NETWORK,
        HeaderValue::from_static("true"),
    );
    headers.insert(ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
    headers.insert(VARY, HeaderValue::from_static("Origin"));
}

/// Global Laravel middleware enforcing CORS, Private Network Access, Origin
/// allowlisting, and Bearer/query token authentication.
#[middleware]
pub async fn cors_and_auth(state: Inject<AppState>, request: Request, next: Next) -> Response {
    let origin = request.header(ORIGIN).map(str::to_string);

    if let Some(ref origin_val) = origin
        && !is_origin_allowed(origin_val, &state.allowed_origins)
    {
        return ApiError::unauthorized(format!("Origin '{origin_val}' is not allowed"))
            .into_response();
    }

    // Handle CORS preflight requests immediately without requiring auth.
    if *request.method() == Method::OPTIONS {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        if let Some(ref origin_val) = origin {
            apply_cors_headers(resp.headers_mut(), origin_val);
        }
        return resp;
    }

    // Public endpoints exempt from token verification.
    let path = request.path();
    let is_public = matches!(path, "/health" | "/openapi.json" | "/openapi.yaml");

    if !is_public
        && let Some(expected_token) = state.auth_token.as_deref()
        && !expected_token.is_empty()
    {
        let provided = extract_token(&request);
        if provided.as_deref() != Some(expected_token) {
            let mut resp = ApiError::unauthorized("Missing or invalid Studio authorization token")
                .into_response();
            if let Some(ref origin_val) = origin {
                apply_cors_headers(resp.headers_mut(), origin_val);
            }
            return resp;
        }
    }

    let mut resp = next.run(request).await;
    if let Some(ref origin_val) = origin {
        apply_cors_headers(resp.headers_mut(), origin_val);
    }
    resp
}

fn extract_token(request: &Request) -> Option<String> {
    if let Some(token) = request.bearer_token() {
        let trimmed = token.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    // Support `?token=...` for EventSource SSE and direct artifact downloads.
    if let Some(query) = request.uri().query() {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=')
                && k == "token"
                && !v.is_empty()
            {
                return Some(v.to_string());
            }
        }
    }
    None
}
