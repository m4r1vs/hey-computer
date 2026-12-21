//! Static asset serving for the Passkey-gated dashboard PWA.
//!
//! Serves either from a configured `server.integrations.dashboard_dir` (strictly
//! canonicalized within root, refusing traversal and escaping symlinks) or from
//! the compile-time `rust-embed` bundle (`dashboard/dist`).

use std::path::Path;

use axum::body::Body;
use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::http::{HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

use crate::server::http::DashboardState;

#[derive(RustEmbed)]
#[folder = "dashboard/dist"]
struct EmbeddedDashboardAssets;

fn is_valid_csp_host(host: &str) -> bool {
    !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'[' | b']' | b':' | b'-'))
}

/// Build the strict Content-Security-Policy header for dashboard assets.
pub fn build_dashboard_csp(rp_origin: &str) -> HeaderValue {
    let connect_ws = match url::Url::parse(rp_origin.trim()) {
        Ok(u) => match u.host_str() {
            Some(host) if is_valid_csp_host(host) => {
                let host_port = match u.port() {
                    Some(p) => format!("{host}:{p}"),
                    None => host.to_string(),
                };
                if u.scheme() == "http" {
                    format!("wss://{host_port} ws://{host_port}")
                } else if u.scheme() == "https" {
                    format!("wss://{host_port}")
                } else {
                    String::new()
                }
            }
            _ => String::new(),
        },
        _ => String::new(),
    };
    let connect_src = if connect_ws.is_empty() {
        "connect-src 'self'".to_string()
    } else {
        format!("connect-src 'self' {connect_ws}")
    };
    let policy = format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; {connect_src}; font-src 'self'; worker-src 'self'; manifest-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"
    );
    HeaderValue::from_str(&policy).unwrap_or_else(|_| {
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; font-src 'self'; worker-src 'self'; manifest-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        )
    })
}

/// Sanitize a request URI path into a relative asset path, rejecting path
/// traversal attempts (`..`, percent-encoded dots/slashes, backslashes, NUL).
pub fn sanitize_asset_path(raw_path: &str) -> Result<String, StatusCode> {
    let lower = raw_path.to_ascii_lowercase();
    if raw_path.contains("..")
        || raw_path.contains('\\')
        || raw_path.contains('\0')
        || lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
        || lower.contains("%00")
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let trimmed = raw_path.trim_start_matches('/');
    let trimmed = trimmed.strip_suffix('/').unwrap_or(trimmed);
    if trimmed.is_empty() {
        return Ok("index.html".to_string());
    }
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(StatusCode::BAD_REQUEST);
        }
    }
    Ok(trimmed.to_string())
}

fn has_file_extension(rel_path: &str) -> bool {
    rel_path
        .rsplit('/')
        .next()
        .is_some_and(|name| name.contains('.'))
}

fn is_api_namespace(raw_path: &str) -> bool {
    raw_path == "/api"
        || raw_path.starts_with("/api/")
        || raw_path == "/v1"
        || raw_path.starts_with("/v1/")
}

fn content_type_for(rel_path: &str) -> &'static str {
    if rel_path.ends_with(".html") {
        return "text/html; charset=utf-8";
    }
    if rel_path.ends_with(".js") || rel_path.ends_with(".mjs") {
        return "application/javascript; charset=utf-8";
    }
    if rel_path.ends_with(".css") {
        return "text/css; charset=utf-8";
    }
    if rel_path.ends_with(".webmanifest") {
        return "application/manifest+json";
    }
    if rel_path.ends_with(".json") {
        return "application/json; charset=utf-8";
    }
    if rel_path.ends_with(".svg") {
        return "image/svg+xml";
    }
    if rel_path.ends_with(".png") {
        return "image/png";
    }
    if rel_path.ends_with(".ico") {
        return "image/x-icon";
    }
    if rel_path.ends_with(".woff2") {
        return "font/woff2";
    }
    mime_guess::from_path(rel_path)
        .first_raw()
        .unwrap_or("application/octet-stream")
}

fn cache_control_for(served_path: &str) -> HeaderValue {
    if served_path.starts_with("assets/") {
        HeaderValue::from_static("public, max-age=31536000, immutable")
    } else {
        HeaderValue::from_static("no-store")
    }
}

fn read_disk_asset(root: &Path, rel_path: &str) -> Option<(String, Vec<u8>)> {
    let canonical_root = std::fs::canonicalize(root).ok()?;
    let candidate = canonical_root.join(rel_path);
    if let Ok(sym_meta) = std::fs::symlink_metadata(&candidate)
        && (sym_meta.file_type().is_symlink() || sym_meta.is_file())
    {
        return read_confined_file(&canonical_root, rel_path)
            .map(|bytes| (rel_path.to_string(), bytes));
    }
    if !has_file_extension(rel_path)
        && let Some(bytes) = read_confined_file(&canonical_root, "index.html")
    {
        return Some(("index.html".to_string(), bytes));
    }
    None
}

fn read_confined_file(canonical_root: &Path, rel_path: &str) -> Option<Vec<u8>> {
    let candidate = canonical_root.join(rel_path);
    let canonical = std::fs::canonicalize(&candidate).ok()?;
    if !canonical.starts_with(canonical_root) {
        return None;
    }
    let meta = std::fs::metadata(&canonical).ok()?;
    if !meta.is_file() {
        return None;
    }
    std::fs::read(&canonical).ok()
}

fn read_embedded_asset(rel_path: &str) -> Option<(String, Vec<u8>)> {
    if let Some(file) = EmbeddedDashboardAssets::get(rel_path) {
        return Some((rel_path.to_string(), file.data.into_owned()));
    }
    if !has_file_extension(rel_path)
        && let Some(file) = EmbeddedDashboardAssets::get("index.html")
    {
        return Some(("index.html".to_string(), file.data.into_owned()));
    }
    None
}

fn json_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        axum::Json(serde_json::json!({ "type": "error", "message": "not found" })),
    )
        .into_response()
}

/// Fallback handler mounted exclusively on `dashboard_router`.
pub async fn serve_dashboard_asset(
    State(state): State<DashboardState>,
    method: Method,
    uri: Uri,
) -> Response {
    let raw_path = uri.path();

    // Unknown API paths ALWAYS return 404 JSON — never fall back to index.html.
    if is_api_namespace(raw_path) {
        return json_not_found();
    }

    if method != Method::GET && method != Method::HEAD {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            axum::Json(serde_json::json!({ "type": "error", "message": "method not allowed" })),
        )
            .into_response();
    }

    let rel_path = match sanitize_asset_path(raw_path) {
        Ok(p) => p,
        Err(status) => {
            return (
                status,
                axum::Json(serde_json::json!({ "type": "error", "message": "invalid asset path" })),
            )
                .into_response();
        }
    };

    let found = if let Some(ref disk_root) = state.svc.config.server.integrations.dashboard_dir {
        let root = disk_root.clone();
        let rel = rel_path.clone();
        tokio::task::spawn_blocking(move || read_disk_asset(&root, &rel))
            .await
            .ok()
            .flatten()
    } else {
        read_embedded_asset(&rel_path)
    };

    let Some((served_path, bytes)) = found else {
        return json_not_found();
    };

    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        Body::from(bytes)
    };

    let mut resp = Response::new(body);
    *resp.status_mut() = StatusCode::OK;
    let headers = resp.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static(content_type_for(&served_path)),
    );
    headers.insert(CACHE_CONTROL, cache_control_for(&served_path));
    headers.insert(
        CONTENT_SECURITY_POLICY,
        build_dashboard_csp(&state.webauthn.rp_origin),
    );
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_asset_path_rejects_traversal_and_encodings() {
        assert_eq!(sanitize_asset_path("/").unwrap(), "index.html");
        assert_eq!(
            sanitize_asset_path("/assets/app.js").unwrap(),
            "assets/app.js"
        );
        assert_eq!(sanitize_asset_path("/connections").unwrap(), "connections");
        assert_eq!(sanitize_asset_path("/connections/").unwrap(), "connections");
        assert_eq!(sanitize_asset_path("/threads/42/").unwrap(), "threads/42");
        assert!(sanitize_asset_path("/connections//").is_err());
        assert!(sanitize_asset_path("/../../etc/passwd").is_err());
        assert!(sanitize_asset_path("/%2e%2e/etc/passwd").is_err());
        assert!(sanitize_asset_path("/%2E%2E/secret").is_err());
        assert!(sanitize_asset_path("/assets/%2fetc/passwd").is_err());
        assert!(sanitize_asset_path("/assets\\foo").is_err());
        assert!(sanitize_asset_path("/./index.html").is_err());
    }

    #[test]
    fn csp_contains_expected_strict_directives() {
        let csp = build_dashboard_csp("https://hc.example.com");
        let s = csp.to_str().unwrap();
        assert!(s.contains("default-src 'self'"));
        assert!(s.contains("script-src 'self'"));
        assert!(s.contains("connect-src 'self' wss://hc.example.com"));
        assert!(s.contains("frame-ancestors 'none'"));
        assert!(s.contains("base-uri 'none'"));

        // IPv6 host with port is allowed.
        let ipv6_csp = build_dashboard_csp("https://[::1]:8444");
        assert!(
            ipv6_csp
                .to_str()
                .unwrap()
                .contains("connect-src 'self' wss://[::1]:8444")
        );

        // Invalid host charset / directive injection falls back cleanly to `'self'`.
        assert!(!is_valid_csp_host("evil.example;script-src"));
        assert!(!is_valid_csp_host("evil.example/path"));
        assert!(!is_valid_csp_host("evil example"));
        assert!(is_valid_csp_host("[::1]"));
        assert!(is_valid_csp_host("hc-01.example.com"));

        let injected = build_dashboard_csp("https://evil.example;script-src 'unsafe-inline'");
        let injected_s = injected.to_str().unwrap();
        assert!(injected_s.contains("connect-src 'self';"));
        assert!(!injected_s.contains("evil.example"));
        assert!(!injected_s.contains("script-src 'unsafe-inline'"));
    }

    #[test]
    fn cache_control_distinguishes_hashed_assets_from_shell() {
        assert_eq!(
            cache_control_for("assets/main-abc123.js").to_str().unwrap(),
            "public, max-age=31536000, immutable"
        );
        assert_eq!(
            cache_control_for("index.html").to_str().unwrap(),
            "no-store"
        );
        assert_eq!(cache_control_for("sw.js").to_str().unwrap(), "no-store");
        assert_eq!(
            cache_control_for("manifest.webmanifest").to_str().unwrap(),
            "no-store"
        );
    }
}
