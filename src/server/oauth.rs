//! `SameSite=Strict`-compatible OAuth2 PKCE S256 backend for dashboard
//! integrations (`google_workspace`, `linear`, `spotify`).
//!
//! Security model:
//! - `POST /api/v1/oauth/{provider}/start` requires Passkey session + Origin +
//!   `X-HC-CSRF` + fresh step-up; creates a single-use CSPRNG `state` and PKCE
//!   S256 `code_verifier` bound to `session_hash` (5-min TTL, max 32 pending).
//! - `GET /api/v1/oauth/{provider}/callback` NEVER exchanges tokens or mutates
//!   state; it renders a minimal CSP-nonced HTML interstitial that strips the
//!   URL query string, fetches `csrf_token` via same-origin `GET /api/v1/auth/status`
//!   (which automatically carries `__Host-hc_session` with `SameSite=Strict`),
//!   and submits `POST /api/v1/oauth/{provider}/finish`.
//! - `POST /api/v1/oauth/{provider}/finish` validates session + Origin +
//!   `X-HC-CSRF` + single-use `state` + `session_hash` + TTL, exchanges the code
//!   server-side, atomically persists `0600` tokens, invalidates `HealthCache`,
//!   emits `DashboardEvent::HealthChanged`, and writes metadata-only `audit_log`.
//! - Zero tokens, codes, `code_verifier`, or `client_secret` values are ever logged.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use reqwest::redirect::Policy as RedirectPolicy;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::{
    DEFAULT_GOOGLE_WORKSPACE_REDIRECT_URI, DEFAULT_GOOGLE_WORKSPACE_SCOPES, OAuthProviderConfig,
};
use crate::daemon::DaemonServices;
use crate::protocol::DashboardEvent;
use crate::server::{auth, health, push};
use crate::store::{self, AuditOutcome, NewAuditEvent};

const MAX_PENDING_OAUTH: usize = 32;
const OAUTH_STATE_TTL_MS: i64 = 5 * 60 * 1000;
const OAUTH_EXCHANGE_TIMEOUT: Duration = Duration::from_secs(15);
const DNS_CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_SECRET_FILE_BYTES: u64 = 64 * 1024;
const MAX_OAUTH_TOKEN_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_OAUTH_PARAM_LEN: usize = 4096;
const MAX_CALLBACK_URL_LEN: usize = 8192;
const MAX_MCP_TOKENS_FILE_BYTES: u64 = 2 * 1024 * 1024;
const DEFAULT_GOOGLE_AUTH_URI: &str = "https://accounts.google.com/o/oauth2/auth";
const DEFAULT_GOOGLE_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
const DEFAULT_GOOGLE_USERINFO_URI: &str = "https://openidconnect.googleapis.com/v1/userinfo";

/// Supported dashboard OAuth2 providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthProvider {
    GoogleWorkspace,
    Linear,
    Spotify,
}

impl OAuthProvider {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "google_workspace" | "google-workspace" => Some(Self::GoogleWorkspace),
            "linear" => Some(Self::Linear),
            "spotify" => Some(Self::Spotify),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::GoogleWorkspace => "google_workspace",
            Self::Linear => "linear",
            Self::Spotify => "spotify",
        }
    }

    pub fn lookup_config(
        self,
        map: &BTreeMap<String, OAuthProviderConfig>,
    ) -> Option<&OAuthProviderConfig> {
        if let Some(cfg) = map.get(self.as_str()) {
            return Some(cfg);
        }
        if self == Self::GoogleWorkspace {
            return map.get("google-workspace");
        }
        None
    }
}

/// Flow mode chosen for Google Workspace OAuth based on client secret JSON type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoogleWorkspaceOAuthMode {
    WebCallback,
    PasteRedirect,
}

/// Flow-specific context stored alongside a pending PKCE state.
pub(crate) enum PendingOAuthKind {
    Static,
    GoogleWorkspace {
        client_id: String,
        client_secret: String,
        token_uri: String,
        userinfo_uri: String,
        scopes: Vec<String>,
        credentials_dir: PathBuf,
        mode: GoogleWorkspaceOAuthMode,
    },
    McpDcr {
        server_url: String,
        client_id: String,
        client_secret: Option<String>,
        token_url: String,
        expected_issuer: Option<String>,
        require_iss: bool,
        resource: String,
    },
}

/// Pending single-use OAuth PKCE authorization state bound to one web session.
pub struct PendingOAuth {
    pub provider: OAuthProvider,
    pub session_hash: String,
    pub code_verifier: String,
    pub redirect_uri: String,
    pub expires_at_ms: i64,
    pub(crate) kind: PendingOAuthKind,
}

impl Drop for PendingOAuth {
    fn drop(&mut self) {
        wipe_string(&mut self.code_verifier);
        match &mut self.kind {
            PendingOAuthKind::Static => {}
            PendingOAuthKind::GoogleWorkspace { client_secret, .. } => {
                wipe_string(client_secret);
            }
            PendingOAuthKind::McpDcr { client_secret, .. } => {
                if let Some(cs) = client_secret.as_mut() {
                    wipe_string(cs);
                }
            }
        }
    }
}

impl std::fmt::Debug for PendingOAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingOAuth")
            .field("provider", &self.provider)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthStateError {
    NotFoundOrExpired,
    SessionMismatch,
    ProviderMismatch,
}

/// Bounded in-memory store for in-flight OAuth PKCE handshakes (max 32, 5-min TTL).
pub struct PendingOAuthStore {
    ttl_ms: i64,
    entries: Mutex<HashMap<String, PendingOAuth>>,
    mcp_tokens_lock: Arc<tokio::sync::Mutex<()>>,
    test_google_userinfo_url: Mutex<Option<String>>,
    allow_loopback_mcp_discovery: AtomicBool,
}

impl Default for PendingOAuthStore {
    fn default() -> Self {
        Self::new()
    }
}

impl PendingOAuthStore {
    pub fn new() -> Self {
        Self {
            ttl_ms: OAUTH_STATE_TTL_MS,
            entries: Mutex::new(HashMap::new()),
            mcp_tokens_lock: Arc::new(tokio::sync::Mutex::new(())),
            test_google_userinfo_url: Mutex::new(None),
            allow_loopback_mcp_discovery: AtomicBool::new(false),
        }
    }

    /// Create a store with a custom TTL in milliseconds (for unit/integration tests).
    pub fn with_ttl_ms(ttl_ms: i64) -> Self {
        Self {
            ttl_ms: ttl_ms.max(1),
            entries: Mutex::new(HashMap::new()),
            mcp_tokens_lock: Arc::new(tokio::sync::Mutex::new(())),
            test_google_userinfo_url: Mutex::new(None),
            allow_loopback_mcp_discovery: AtomicBool::new(false),
        }
    }

    /// Expire all currently stored OAuth states (for deterministic tests).
    #[doc(hidden)]
    pub fn expire_all(&self) {
        if let Ok(mut map) = self.entries.lock() {
            for entry in map.values_mut() {
                entry.expires_at_ms = 0;
            }
        }
    }

    /// Override Google's OpenID Connect userinfo URL strictly for offline loopback tests.
    #[doc(hidden)]
    pub fn set_google_userinfo_url(&self, url: String) {
        if let Ok(parsed) = url::Url::parse(url.trim())
            && parsed.scheme() == "http"
            && is_loopback_host(parsed.host())
            && let Ok(mut slot) = self.test_google_userinfo_url.lock()
        {
            *slot = Some(parsed.to_string());
        }
    }

    /// Permit loopback HTTP discovery/DCR strictly for offline integration tests.
    #[doc(hidden)]
    pub fn set_allow_loopback_mcp_discovery(&self, allow: bool) {
        self.allow_loopback_mcp_discovery
            .store(allow, Ordering::Relaxed);
    }

    fn effective_google_userinfo_url(&self) -> String {
        self.test_google_userinfo_url
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| DEFAULT_GOOGLE_USERINFO_URI.to_string())
    }

    fn allow_loopback_mcp_discovery(&self) -> bool {
        self.allow_loopback_mcp_discovery.load(Ordering::Relaxed)
    }

    /// Create and insert a new CSPRNG `state` and PKCE S256 verifier/challenge
    /// bound to `session_hash`. Returns `(state, code_challenge)`.
    pub fn create(
        &self,
        provider: OAuthProvider,
        session_hash: String,
        redirect_uri: String,
        now_ms: i64,
    ) -> (String, String) {
        self.create_with_kind(
            provider,
            session_hash,
            redirect_uri,
            now_ms,
            PendingOAuthKind::Static,
        )
    }

    pub(crate) fn create_with_kind(
        &self,
        provider: OAuthProvider,
        session_hash: String,
        redirect_uri: String,
        now_ms: i64,
        kind: PendingOAuthKind,
    ) -> (String, String) {
        let state = auth::generate_secret_token();
        let code_verifier = auth::generate_secret_token();
        let code_challenge = pkce_s256_challenge(&code_verifier);
        let pending = PendingOAuth {
            provider,
            session_hash,
            code_verifier,
            redirect_uri,
            expires_at_ms: now_ms.saturating_add(self.ttl_ms),
            kind,
        };
        if let Ok(mut map) = self.entries.lock() {
            map.retain(|_, v| v.expires_at_ms > now_ms);
            while map.len() >= MAX_PENDING_OAUTH {
                let Some(oldest_key) = map
                    .iter()
                    .min_by_key(|(_, v)| v.expires_at_ms)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                map.remove(&oldest_key);
            }
            map.insert(state.clone(), pending);
        }
        (state, code_challenge)
    }

    /// Validate and atomically consume a single-use `state`.
    pub fn take(
        &self,
        state: &str,
        provider: OAuthProvider,
        session_hash: &str,
        now_ms: i64,
    ) -> std::result::Result<PendingOAuth, OAuthStateError> {
        let mut map = self
            .entries
            .lock()
            .map_err(|_| OAuthStateError::NotFoundOrExpired)?;
        map.retain(|_, v| v.expires_at_ms > now_ms);
        let Some(existing) = map.get(state) else {
            return Err(OAuthStateError::NotFoundOrExpired);
        };
        if existing.provider != provider {
            return Err(OAuthStateError::ProviderMismatch);
        }
        if !auth::constant_time_eq(&existing.session_hash, session_hash) {
            return Err(OAuthStateError::SessionMismatch);
        }
        map.remove(state).ok_or(OAuthStateError::NotFoundOrExpired)
    }
}

pub fn pkce_s256_challenge(code_verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()))
}

fn is_loopback_host(host: Option<url::Host<&str>>) -> bool {
    match host {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(v4)) => v4.is_loopback(),
        Some(url::Host::Ipv6(v6)) => v6.is_loopback(),
        None => false,
    }
}

#[derive(Debug, Serialize)]
pub struct StartOAuthResponse {
    pub authorize_url: String,
    pub state: String,
}

/// Start a PKCE S256 OAuth flow for `provider` bound to `session_hash`.
///
/// For `OAuthProvider::Linear` when `[server.oauth.linear]` is unset, performs
/// RFC 9728 + RFC 8414 discovery and RFC 7591 Dynamic Client Registration
/// against the enabled `config.mcp["linear"].url`.
pub(crate) async fn start_oauth(
    svc: &DaemonServices,
    rp_origin: &str,
    provider: OAuthProvider,
    session_hash: &str,
) -> std::result::Result<StartOAuthResponse, (StatusCode, String)> {
    if let Some(cfg) = provider.lookup_config(&svc.config.server.oauth) {
        let redirect_uri = format!(
            "{}/api/v1/oauth/{}/callback",
            rp_origin.trim_end_matches('/'),
            provider.as_str()
        );
        let now_ms = store::unix_timestamp_ms();
        let (state, code_challenge) = svc.oauth.create(
            provider,
            session_hash.to_string(),
            redirect_uri.clone(),
            now_ms,
        );

        let mut url = url::Url::parse(cfg.authorize_url.trim()).map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "configured OAuth authorize_url is invalid".to_string(),
            )
        })?;
        {
            let mut qp = url.query_pairs_mut();
            qp.append_pair("response_type", "code");
            qp.append_pair("client_id", cfg.client_id.trim());
            qp.append_pair("redirect_uri", &redirect_uri);
            qp.append_pair("state", &state);
            qp.append_pair("code_challenge", &code_challenge);
            qp.append_pair("code_challenge_method", "S256");
            if !cfg.scopes.is_empty() {
                qp.append_pair("scope", &cfg.scopes.join(" "));
            }
            if provider == OAuthProvider::GoogleWorkspace {
                qp.append_pair("access_type", "offline");
                qp.append_pair("prompt", "consent");
            }
        }

        return Ok(StartOAuthResponse {
            authorize_url: url.to_string(),
            state,
        });
    }

    if provider == OAuthProvider::Linear
        && let Some((_, server)) = health::find_enabled_linear_mcp_server(&svc.config)
        && !server.url.trim().is_empty()
    {
        return start_linear_mcp_dcr_oauth(svc, rp_origin, session_hash, server.url.trim()).await;
    }

    Err((
        StatusCode::NOT_FOUND,
        format!("OAuth provider `{}` is not configured", provider.as_str()),
    ))
}

/// Query parameters delivered on `GET /api/v1/oauth/{provider}/callback`.
#[derive(Debug, Default, Deserialize)]
pub struct OAuthCallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub iss: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub error_description: Option<String>,
}

/// Escape JSON for safe inline embedding inside HTML `<script>` elements.
pub fn escape_json_for_html(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for ch in json.chars() {
        match ch {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(ch),
        }
    }
    out
}

/// Render the minimal `SameSite=Strict` callback interstitial HTML page.
///
/// Performs ZERO token exchange on GET. Uses a per-response CSPRNG CSP nonce
/// so inline completion script fetches `GET /api/v1/auth/status` (same-origin,
/// carrying `__Host-hc_session`) to obtain `csrf_token` and then POSTs
/// `{ code, state }` to `/api/v1/oauth/{provider}/finish`.
pub fn render_callback_interstitial(
    provider: OAuthProvider,
    query: OAuthCallbackQuery,
) -> Response {
    let mut nonce_bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = URL_SAFE_NO_PAD.encode(nonce_bytes);

    let safe_error = query.error.as_deref().map(|err| {
        let desc = query
            .error_description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let combined = match desc {
            Some(d) => format!("{}: {d}", err.trim()),
            None => err.trim().to_string(),
        };
        combined.chars().take(256).collect::<String>()
    });

    let payload_json = serde_json::json!({
        "provider": provider.as_str(),
        "code": query.code.map(|s| s.chars().take(MAX_OAUTH_PARAM_LEN).collect::<String>()),
        "state": query.state.map(|s| s.chars().take(MAX_OAUTH_PARAM_LEN).collect::<String>()),
        "iss": query.iss.map(|s| s.chars().take(MAX_OAUTH_PARAM_LEN).collect::<String>()),
        "error": safe_error,
    })
    .to_string();
    let escaped_json = escape_json_for_html(&payload_json);

    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>Completing Authorization</title>
<style nonce="{nonce}">
body {{ font-family: system-ui, sans-serif; background: #100f0f; color: #cecdc3; display: flex; align-items: center; justify-content: center; min-height: 100vh; margin: 0; padding: 1.5rem; }}
main {{ max-width: 28rem; width: 100%; background: #1c1b1a; border: 1px solid #343331; border-radius: 10px; padding: 1.5rem; }}
h1 {{ font-size: 1.1rem; margin: 0 0 0.75rem; }}
p {{ margin: 0 0 1rem; color: #878580; line-height: 1.4; word-break: break-word; }}
a {{ color: #4385be; }}
</style>
</head>
<body>
<main>
<h1>Completing authorization…</h1>
<p id="status">Verifying session and finishing OAuth handshake.</p>
<p><a href="/#/connections">Return to Connections</a></p>
</main>
<script id="oauth-data" type="application/json" nonce="{nonce}">{escaped_json}</script>
<script nonce="{nonce}">
(async function () {{
  try {{
    history.replaceState(null, "", location.pathname);
  }} catch (_) {{}}
  const statusEl = document.getElementById("status");
  function showError(msg) {{
    if (statusEl) statusEl.textContent = msg;
  }}
  let data;
  try {{
    data = JSON.parse(document.getElementById("oauth-data").textContent || "{{}}");
  }} catch (_) {{
    showError("Invalid OAuth callback payload.");
    return;
  }}
  if (data.error) {{
    showError("Authorization denied: " + data.error);
    return;
  }}
  if (!data.code || !data.state) {{
    showError("Missing authorization code or state.");
    return;
  }}
  try {{
    const stResp = await fetch("/api/v1/auth/status", {{
      method: "GET",
      credentials: "same-origin",
      cache: "no-store"
    }});
    if (!stResp.ok) {{
      showError("Unable to verify dashboard session (HTTP " + stResp.status + ").");
      return;
    }}
    const st = await stResp.json();
    if (!st.authenticated || !st.csrf_token) {{
      showError("Dashboard session not active. Sign in with your Passkey and retry.");
      return;
    }}
    const finPayload = data.iss
      ? {{ code: data.code, state: data.state, iss: data.iss }}
      : {{ code: data.code, state: data.state }};
    const finResp = await fetch("/api/v1/oauth/" + encodeURIComponent(data.provider) + "/finish", {{
      method: "POST",
      credentials: "same-origin",
      cache: "no-store",
      headers: {{
        "Content-Type": "application/json",
        "X-HC-CSRF": st.csrf_token
      }},
      body: JSON.stringify(finPayload)
    }});
    if (!finResp.ok) {{
      let errMsg = "Authorization exchange failed (HTTP " + finResp.status + ").";
      try {{
        const body = await finResp.json();
        if (body && typeof body.message === "string") errMsg = body.message;
      }} catch (_) {{}}
      showError(errMsg);
      return;
    }}
    location.replace("/#/connections?oauth=ok&provider=" + encodeURIComponent(data.provider));
  }} catch (_) {{
    showError("Network error while completing OAuth exchange.");
  }}
}})();
</script>
</body>
</html>"#
    );

    let csp = format!(
        "default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'"
    );
    let mut resp = (StatusCode::OK, html).into_response();
    let headers = resp.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        axum::http::HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(
        CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    if let Ok(csp_val) = axum::http::HeaderValue::from_str(&csp) {
        headers.insert(CONTENT_SECURITY_POLICY, csp_val);
    }
    resp
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinishOAuthRequest {
    pub code: String,
    pub state: String,
    #[serde(default)]
    pub iss: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct FinishOAuthResponse {
    pub ok: bool,
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StartGoogleWorkspaceOAuthRequest {
    #[serde(default)]
    pub login_hint: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct StartGoogleWorkspaceOAuthResponse {
    pub authorize_url: String,
    pub state: String,
    pub mode: GoogleWorkspaceOAuthMode,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FinishGoogleWorkspaceOAuthRequest {
    #[serde(default)]
    pub callback_url: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
}

struct ParsedGoogleClientSecret {
    is_web: bool,
    client_id: String,
    client_secret: String,
    auth_uri: String,
    token_uri: String,
    redirect_uris: Vec<String>,
}

impl Drop for ParsedGoogleClientSecret {
    fn drop(&mut self) {
        wipe_string(&mut self.client_secret);
    }
}

#[derive(Deserialize)]
struct GoogleClientSecretInner {
    client_id: String,
    client_secret: String,
    #[serde(default)]
    auth_uri: Option<String>,
    #[serde(default)]
    token_uri: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
}

#[derive(Deserialize)]
struct GoogleClientSecretEnvelope {
    #[serde(default)]
    web: Option<GoogleClientSecretInner>,
    #[serde(default)]
    installed: Option<GoogleClientSecretInner>,
}

fn validate_oauth_endpoint_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        bail!("OAuth endpoint URL must be non-empty without control characters");
    }
    let parsed = url::Url::parse(trimmed).context("parsing OAuth endpoint URL")?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("OAuth endpoint URL must not embed credentials");
    }
    match parsed.scheme() {
        "https" if parsed.host().is_some() => Ok(parsed.to_string()),
        "http" if is_loopback_host(parsed.host()) => Ok(parsed.to_string()),
        _ => bail!("OAuth endpoint URL must use https (or loopback http)"),
    }
}

/// Read and parse a Google Cloud OAuth client secret JSON file supporting both
/// `"web"` and `"installed"` (Desktop) formats. Strictly enforces regular
/// non-symlink file (`O_NOFOLLOW`), 64 KiB cap, and immediate buffer wiping.
fn parse_google_client_secret_file(path: &Path) -> Result<ParsedGoogleClientSecret> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .context("opening Google Workspace client secret file")?;
    let meta = file
        .metadata()
        .context("checking Google Workspace client secret file metadata")?;
    if !meta.is_file() {
        bail!("Google Workspace client secret path is not a regular file");
    }
    if meta.len() == 0 || meta.len() > MAX_SECRET_FILE_BYTES {
        bail!("Google Workspace client secret file size out of bounds");
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(MAX_SECRET_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .context("reading Google Workspace client secret file")?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_SECRET_FILE_BYTES {
        wipe_bytes(&mut bytes);
        bail!("Google Workspace client secret file size out of bounds");
    }
    let parsed: Result<GoogleClientSecretEnvelope, _> = serde_json::from_slice(&bytes);
    wipe_bytes(&mut bytes);
    let envelope = parsed.context("parsing Google Workspace client secret JSON")?;
    let (is_web, inner) = if let Some(web) = envelope.web {
        (true, web)
    } else if let Some(installed) = envelope.installed {
        (false, installed)
    } else {
        bail!("Google Workspace client secret JSON must contain a `web` or `installed` section");
    };
    let client_id = inner.client_id.trim().to_string();
    let client_secret = inner.client_secret.trim().to_string();
    if client_id.is_empty()
        || client_secret.is_empty()
        || client_id.chars().any(char::is_control)
        || client_secret.chars().any(char::is_control)
    {
        bail!("Google Workspace client_id and client_secret must be non-empty printable strings");
    }
    let auth_uri = validate_oauth_endpoint_url(
        inner
            .auth_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_GOOGLE_AUTH_URI),
    )?;
    let token_uri = validate_oauth_endpoint_url(
        inner
            .token_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_GOOGLE_TOKEN_URI),
    )?;
    Ok(ParsedGoogleClientSecret {
        is_web,
        client_id,
        client_secret,
        auth_uri,
        token_uri,
        redirect_uris: inner.redirect_uris,
    })
}

/// Strictly validate and normalize an email address safe to use as a credential
/// filename (`<email>.json`), refusing `/`, `\`, `..`, whitespace, control chars,
/// and invalid characters.
pub(crate) fn validate_canonical_email(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.len() < 3 || trimmed.len() > 254 {
        bail!("email length out of bounds");
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        bail!("email contains forbidden characters");
    }
    let lower = trimmed.to_ascii_lowercase();
    let mut parts = lower.split('@');
    let Some(local) = parts.next() else {
        bail!("missing email local part");
    };
    let Some(domain) = parts.next() else {
        bail!("missing email domain part");
    };
    if parts.next().is_some() {
        bail!("email must contain exactly one `@`");
    }
    if local.is_empty()
        || local.len() > 64
        || local.starts_with('.')
        || local.ends_with('.')
        || !local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
    {
        bail!("email local part contains invalid characters");
    }
    if domain.is_empty()
        || domain.len() > 253
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.starts_with('-')
        || domain.ends_with('-')
        || !domain
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        bail!("email domain part is invalid");
    }
    Ok(lower)
}

fn format_naive_utc_iso(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let sub_ms = ms.rem_euclid(1000) as u32;
    if let Ok(dt) = time::OffsetDateTime::from_unix_timestamp(secs) {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}",
            dt.year(),
            u8::from(dt.month()),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second(),
            sub_ms.saturating_mul(1000)
        )
    } else {
        String::new()
    }
}

fn format_rfc3339_utc(ms: i64) -> Option<String> {
    let secs = ms.div_euclid(1000);
    let dt = time::OffsetDateTime::from_unix_timestamp(secs).ok()?;
    dt.format(&time::format_description::well_known::Rfc3339)
        .ok()
}

/// Start Google Workspace OAuth supporting both `"web"` 1-click callback AND
/// `"installed"` Desktop loopback-paste fallback.
pub(crate) async fn start_google_workspace_oauth(
    svc: &DaemonServices,
    rp_origin: &str,
    session_hash: &str,
    mut req: StartGoogleWorkspaceOAuthRequest,
) -> std::result::Result<StartGoogleWorkspaceOAuthResponse, (StatusCode, String)> {
    let mut login_hint = match req.login_hint.take() {
        Some(mut raw) => {
            let trimmed = raw.trim().to_string();
            wipe_string(&mut raw);
            if trimmed.is_empty() {
                None
            } else {
                match validate_canonical_email(&trimmed) {
                    Ok(valid) => Some(valid),
                    Err(_) => {
                        return Err((
                            StatusCode::BAD_REQUEST,
                            "login_hint must be a valid email address".to_string(),
                        ));
                    }
                }
            }
        }
        None => None,
    };

    let Some(secret_path) = svc.config.resolve_google_workspace_client_secret_file() else {
        if let Some(ref mut h) = login_hint {
            wipe_string(h);
        }
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "Google Workspace client_secret_file is not configured".to_string(),
        ));
    };

    let parsed = tokio::task::spawn_blocking(move || parse_google_client_secret_file(&secret_path))
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to read Google Workspace client secret".to_string(),
            )
        })?
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Google Workspace client secret file is missing, unreadable, or invalid"
                    .to_string(),
            )
        })?;

    let web_callback_uri = format!(
        "{}/api/v1/oauth/google_workspace/callback",
        rp_origin.trim_end_matches('/')
    );
    let (mode, redirect_uri) = if parsed.is_web
        || parsed
            .redirect_uris
            .iter()
            .any(|u| u.trim() == web_callback_uri)
    {
        (GoogleWorkspaceOAuthMode::WebCallback, web_callback_uri)
    } else {
        let desktop_uri = svc
            .config
            .server
            .integrations
            .google_workspace_redirect_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_GOOGLE_WORKSPACE_REDIRECT_URI)
            .to_string();
        (GoogleWorkspaceOAuthMode::PasteRedirect, desktop_uri)
    };

    let mut scopes: Vec<String> = if !svc
        .config
        .server
        .integrations
        .google_workspace_scopes
        .is_empty()
    {
        svc.config
            .server
            .integrations
            .google_workspace_scopes
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        DEFAULT_GOOGLE_WORKSPACE_SCOPES
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    };
    for required in ["openid", "https://www.googleapis.com/auth/userinfo.email"] {
        if !scopes.iter().any(|s| s == required) {
            scopes.push(required.to_string());
        }
    }

    let (credentials_dir, _) =
        health::resolve_google_workspace_credentials_dir(&svc.config, &svc.state_dir);
    let userinfo_uri = svc.oauth.effective_google_userinfo_url();
    let now_ms = store::unix_timestamp_ms();

    let auth_uri = parsed.auth_uri.clone();
    let client_id = parsed.client_id.clone();
    let (state, code_challenge) = svc.oauth.create_with_kind(
        OAuthProvider::GoogleWorkspace,
        session_hash.to_string(),
        redirect_uri.clone(),
        now_ms,
        PendingOAuthKind::GoogleWorkspace {
            client_id: parsed.client_id.clone(),
            client_secret: parsed.client_secret.clone(),
            token_uri: parsed.token_uri.clone(),
            userinfo_uri,
            scopes: scopes.clone(),
            credentials_dir,
            mode,
        },
    );
    drop(parsed);

    let mut url = url::Url::parse(&auth_uri).map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Google Workspace auth_uri is invalid".to_string(),
        )
    })?;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("response_type", "code");
        qp.append_pair("client_id", &client_id);
        qp.append_pair("redirect_uri", &redirect_uri);
        qp.append_pair("state", &state);
        qp.append_pair("code_challenge", &code_challenge);
        qp.append_pair("code_challenge_method", "S256");
        qp.append_pair("scope", &scopes.join(" "));
        qp.append_pair("access_type", "offline");
        qp.append_pair("prompt", "consent");
        if let Some(ref hint) = login_hint {
            qp.append_pair("login_hint", hint);
        }
    }
    if let Some(ref mut h) = login_hint {
        wipe_string(h);
    }

    Ok(StartGoogleWorkspaceOAuthResponse {
        authorize_url: url.to_string(),
        state,
        mode,
    })
}

fn extract_code_and_state_from_paste(
    req: &mut FinishGoogleWorkspaceOAuthRequest,
) -> std::result::Result<(String, String), String> {
    let maybe_callback = req.callback_url.take();
    let mut maybe_code = req.code.take();
    let maybe_state = req.state.take();

    let res = if let Some(mut raw_url) = maybe_callback {
        let mut trimmed = raw_url.trim().to_string();
        wipe_string(&mut raw_url);
        if trimmed.is_empty() {
            wipe_string(&mut trimmed);
            Err("callback_url must not be empty".to_string())
        } else if trimmed.len() > MAX_CALLBACK_URL_LEN || trimmed.chars().any(char::is_control) {
            wipe_string(&mut trimmed);
            Err("callback_url exceeds length bounds or contains control characters".to_string())
        } else {
            let parsed_res = url::Url::parse(&trimmed);
            wipe_string(&mut trimmed);
            match parsed_res {
                Err(_) => Err("callback_url must be a valid redirect URL".to_string()),
                Ok(parsed) => {
                    let mut url_code: Option<String> = None;
                    let mut url_state: Option<String> = None;
                    let mut url_error = false;
                    for (k, v) in parsed.query_pairs() {
                        match k.as_ref() {
                            "code" => {
                                if let Some(ref mut prev) = url_code {
                                    wipe_string(prev);
                                }
                                url_code = Some(v.into_owned());
                            }
                            "state" => url_state = Some(v.into_owned()),
                            "error" => url_error = true,
                            _ => {}
                        }
                    }
                    let outcome = if url_error {
                        Err("Google authorization was denied".to_string())
                    } else {
                        let st_res =
                            match url_state.as_deref().map(str::trim) {
                                Some(u) if !u.is_empty() => {
                                    if let Some(expected) = maybe_state
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        && !auth::constant_time_eq(u, expected)
                                    {
                                        Err("callback_url state does not match pending state"
                                            .to_string())
                                    } else {
                                        Ok(u.to_string())
                                    }
                                }
                                _ => Err("callback_url must include a non-empty state parameter"
                                    .to_string()),
                            };
                        match st_res {
                            Ok(st) => {
                                let code = url_code.as_deref().unwrap_or("").trim().to_string();
                                Ok((code, st))
                            }
                            Err(msg) => Err(msg),
                        }
                    };
                    if let Some(ref mut c) = url_code {
                        wipe_string(c);
                    }
                    outcome
                }
            }
        }
    } else {
        let code = maybe_code.as_deref().unwrap_or("").trim().to_string();
        let st = maybe_state.as_deref().unwrap_or("").trim().to_string();
        Ok((code, st))
    };

    if let Some(ref mut c) = maybe_code {
        wipe_string(c);
    }
    res
}

/// Complete Google Workspace OAuth from the Desktop paste-redirect modal
/// (`POST /api/v1/integrations/google-workspace/oauth/finish`).
pub(crate) async fn finish_google_workspace_oauth(
    svc: &DaemonServices,
    session_hash: &str,
    mut req: FinishGoogleWorkspaceOAuthRequest,
) -> std::result::Result<FinishOAuthResponse, (StatusCode, String)> {
    let now_ms = store::unix_timestamp_ms();
    let (mut code, state) = match extract_code_and_state_from_paste(&mut req) {
        Ok(pair) => pair,
        Err(msg) => {
            record_oauth_audit(
                svc,
                OAuthProvider::GoogleWorkspace,
                AuditOutcome::Denied,
                "invalid google_workspace oauth finish parameters",
                now_ms,
            )
            .await;
            return Err((StatusCode::BAD_REQUEST, msg));
        }
    };

    if code.is_empty()
        || state.is_empty()
        || code.len() > MAX_OAUTH_PARAM_LEN
        || state.len() > MAX_OAUTH_PARAM_LEN
        || code.chars().any(char::is_control)
        || state.chars().any(char::is_control)
    {
        wipe_string(&mut code);
        record_oauth_audit(
            svc,
            OAuthProvider::GoogleWorkspace,
            AuditOutcome::Denied,
            "invalid google_workspace oauth finish parameters",
            now_ms,
        )
        .await;
        return Err((
            StatusCode::BAD_REQUEST,
            "valid authorization code and state are required".to_string(),
        ));
    }

    let pending = match svc
        .oauth
        .take(&state, OAuthProvider::GoogleWorkspace, session_hash, now_ms)
    {
        Ok(p) => p,
        Err(OAuthStateError::SessionMismatch) => {
            wipe_string(&mut code);
            record_oauth_audit(
                svc,
                OAuthProvider::GoogleWorkspace,
                AuditOutcome::Denied,
                "oauth state session mismatch",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::FORBIDDEN,
                "OAuth state does not belong to this session".to_string(),
            ));
        }
        Err(OAuthStateError::ProviderMismatch) | Err(OAuthStateError::NotFoundOrExpired) => {
            wipe_string(&mut code);
            record_oauth_audit(
                svc,
                OAuthProvider::GoogleWorkspace,
                AuditOutcome::Denied,
                "invalid or expired oauth state",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::BAD_REQUEST,
                "invalid, expired, or already-used OAuth state".to_string(),
            ));
        }
    };

    let res = complete_google_workspace_oauth(svc, pending, &code, now_ms).await;
    wipe_string(&mut code);
    res
}

async fn read_bounded_http_body(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> std::result::Result<(StatusCode, Vec<u8>), &'static str> {
    let status = resp.status();
    if resp
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        return Err("response exceeded size limit");
    }
    let mut body_bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| {
        wipe_bytes(&mut body_bytes);
        "failed reading response body"
    })? {
        if body_bytes.len().saturating_add(chunk.len()) > max_bytes {
            wipe_bytes(&mut body_bytes);
            return Err("response exceeded size limit");
        }
        body_bytes.extend_from_slice(&chunk);
    }
    Ok((status, body_bytes))
}

fn read_existing_google_refresh_token(path: &Path) -> Option<String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SECRET_FILE_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(MAX_SECRET_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_SECRET_FILE_BYTES {
        wipe_bytes(&mut bytes);
        return None;
    }
    let parsed: Result<serde_json::Value, _> = serde_json::from_slice(&bytes);
    wipe_bytes(&mut bytes);
    let val = parsed.ok()?;
    let rt = val
        .get("refresh_token")
        .and_then(serde_json::Value::as_str)?
        .trim()
        .to_string();
    drop(val);
    if rt.is_empty() { None } else { Some(rt) }
}

async fn complete_google_workspace_oauth(
    svc: &DaemonServices,
    pending: PendingOAuth,
    code: &str,
    now_ms: i64,
) -> std::result::Result<FinishOAuthResponse, (StatusCode, String)> {
    let (
        client_id,
        client_secret,
        token_uri,
        userinfo_uri,
        requested_scopes,
        credentials_dir,
        mode,
    ) = match &pending.kind {
        PendingOAuthKind::GoogleWorkspace {
            client_id,
            client_secret,
            token_uri,
            userinfo_uri,
            scopes,
            credentials_dir,
            mode,
        } => (
            client_id.clone(),
            client_secret.clone(),
            token_uri.clone(),
            userinfo_uri.clone(),
            scopes.clone(),
            credentials_dir.clone(),
            *mode,
        ),
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                "pending OAuth state is not a Google Workspace handshake".to_string(),
            ));
        }
    };

    let client = reqwest::Client::builder()
        .timeout(OAUTH_EXCHANGE_TIMEOUT)
        .redirect(RedirectPolicy::none())
        .build()
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to build OAuth HTTP client".to_string(),
            )
        })?;

    let mut client_secret_exchange = client_secret;
    let form_params = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", pending.redirect_uri.as_str()),
        ("client_id", client_id.as_str()),
        ("client_secret", client_secret_exchange.as_str()),
        ("code_verifier", pending.code_verifier.as_str()),
    ];

    let exchange_res = client.post(&token_uri).form(&form_params).send().await;
    let resp = match exchange_res {
        Ok(r) => r,
        Err(_) => {
            wipe_string(&mut client_secret_exchange);
            record_oauth_audit(
                svc,
                OAuthProvider::GoogleWorkspace,
                AuditOutcome::Error,
                "google_workspace token endpoint transport error",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::BAD_GATEWAY,
                "Google OAuth token exchange request failed".to_string(),
            ));
        }
    };

    let (status, mut body_bytes) =
        match read_bounded_http_body(resp, MAX_OAUTH_TOKEN_RESPONSE_BYTES).await {
            Ok(pair) => pair,
            Err(_) => {
                wipe_string(&mut client_secret_exchange);
                record_oauth_audit(
                    svc,
                    OAuthProvider::GoogleWorkspace,
                    AuditOutcome::Error,
                    "google_workspace token response exceeded size limit",
                    now_ms,
                )
                .await;
                return Err((
                    StatusCode::BAD_GATEWAY,
                    "Google OAuth token response exceeded 64 KiB limit".to_string(),
                ));
            }
        };

    if !status.is_success() {
        wipe_bytes(&mut body_bytes);
        wipe_string(&mut client_secret_exchange);
        record_oauth_audit(
            svc,
            OAuthProvider::GoogleWorkspace,
            AuditOutcome::Error,
            &format!(
                "google_workspace token endpoint returned HTTP {}",
                status.as_u16()
            ),
            now_ms,
        )
        .await;
        return Err((
            StatusCode::BAD_GATEWAY,
            format!(
                "Google rejected OAuth token exchange (HTTP {})",
                status.as_u16()
            ),
        ));
    }

    let parse_res: std::result::Result<serde_json::Value, _> = serde_json::from_slice(&body_bytes);
    wipe_bytes(&mut body_bytes);
    let token_val = match parse_res {
        Ok(v) => v,
        Err(_) => {
            wipe_string(&mut client_secret_exchange);
            return Err((
                StatusCode::BAD_GATEWAY,
                "Google returned non-JSON OAuth token response".to_string(),
            ));
        }
    };

    let mut access_token = match token_val
        .get("access_token")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(t) => t.to_string(),
        None => {
            drop(token_val);
            wipe_string(&mut client_secret_exchange);
            return Err((
                StatusCode::BAD_GATEWAY,
                "Google OAuth response missing access_token".to_string(),
            ));
        }
    };

    let mut refresh_token = token_val
        .get("refresh_token")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let expires_in_secs = token_val
        .get("expires_in")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(3600)
        .clamp(60, 86_400 * 365);
    let expires_at_ms = now_ms.saturating_add(expires_in_secs.saturating_mul(1000));
    let expiry_naive_utc = format_naive_utc_iso(expires_at_ms);

    let granted_scopes: Vec<String> = token_val
        .get("scope")
        .and_then(serde_json::Value::as_str)
        .map(|s| s.split_whitespace().map(str::to_string).collect::<Vec<_>>())
        .filter(|v| !v.is_empty())
        .unwrap_or(requested_scopes);
    drop(token_val);

    // Resolve canonical email from Google OpenID Connect userinfo endpoint.
    let userinfo_res = client
        .get(&userinfo_uri)
        .header(
            reqwest::header::AUTHORIZATION,
            format!("Bearer {access_token}"),
        )
        .send()
        .await;
    let userinfo_resp = match userinfo_res {
        Ok(r) => r,
        Err(_) => {
            wipe_string(&mut access_token);
            if let Some(ref mut rt) = refresh_token {
                wipe_string(rt);
            }
            wipe_string(&mut client_secret_exchange);
            record_oauth_audit(
                svc,
                OAuthProvider::GoogleWorkspace,
                AuditOutcome::Error,
                "google_workspace userinfo transport error",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::BAD_GATEWAY,
                "failed to fetch Google userinfo".to_string(),
            ));
        }
    };

    let (ui_status, mut ui_bytes) =
        match read_bounded_http_body(userinfo_resp, MAX_OAUTH_TOKEN_RESPONSE_BYTES).await {
            Ok(pair) => pair,
            Err(_) => {
                wipe_string(&mut access_token);
                if let Some(ref mut rt) = refresh_token {
                    wipe_string(rt);
                }
                wipe_string(&mut client_secret_exchange);
                return Err((
                    StatusCode::BAD_GATEWAY,
                    "Google userinfo response exceeded 64 KiB limit".to_string(),
                ));
            }
        };

    if !ui_status.is_success() {
        wipe_bytes(&mut ui_bytes);
        wipe_string(&mut access_token);
        if let Some(ref mut rt) = refresh_token {
            wipe_string(rt);
        }
        wipe_string(&mut client_secret_exchange);
        return Err((
            StatusCode::BAD_GATEWAY,
            format!("Google userinfo failed (HTTP {})", ui_status.as_u16()),
        ));
    }

    let ui_val: serde_json::Value = match serde_json::from_slice(&ui_bytes) {
        Ok(v) => {
            wipe_bytes(&mut ui_bytes);
            v
        }
        Err(_) => {
            wipe_bytes(&mut ui_bytes);
            wipe_string(&mut access_token);
            if let Some(ref mut rt) = refresh_token {
                wipe_string(rt);
            }
            wipe_string(&mut client_secret_exchange);
            return Err((
                StatusCode::BAD_GATEWAY,
                "Google userinfo returned non-JSON response".to_string(),
            ));
        }
    };

    if ui_val
        .get("email_verified")
        .and_then(serde_json::Value::as_bool)
        != Some(true)
    {
        drop(ui_val);
        wipe_string(&mut access_token);
        if let Some(ref mut rt) = refresh_token {
            wipe_string(rt);
        }
        wipe_string(&mut client_secret_exchange);
        return Err((
            StatusCode::BAD_REQUEST,
            "Google account email is not verified".to_string(),
        ));
    }

    let raw_email = ui_val
        .get("email")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let mut canonical_email = match validate_canonical_email(raw_email) {
        Ok(e) => e,
        Err(_) => {
            drop(ui_val);
            wipe_string(&mut access_token);
            if let Some(ref mut rt) = refresh_token {
                wipe_string(rt);
            }
            wipe_string(&mut client_secret_exchange);
            return Err((
                StatusCode::BAD_GATEWAY,
                "Google userinfo did not return a valid canonical email".to_string(),
            ));
        }
    };
    drop(ui_val);

    let target_path = credentials_dir.join(format!("{canonical_email}.json"));
    wipe_string(&mut canonical_email);
    if target_path.parent() != Some(credentials_dir.as_path()) {
        wipe_string(&mut access_token);
        if let Some(ref mut rt) = refresh_token {
            wipe_string(rt);
        }
        wipe_string(&mut client_secret_exchange);
        return Err((
            StatusCode::BAD_REQUEST,
            "resolved credential path escaped credentials directory".to_string(),
        ));
    }

    // Preserve existing refresh_token if Google omitted it on re-consent.
    let mut final_refresh_token = if let Some(rt) = refresh_token.take() {
        rt
    } else {
        let existing_path = target_path.clone();
        match tokio::task::spawn_blocking(move || {
            read_existing_google_refresh_token(&existing_path)
        })
        .await
        .ok()
        .flatten()
        {
            Some(rt) => rt,
            None => {
                wipe_string(&mut access_token);
                wipe_string(&mut client_secret_exchange);
                record_oauth_audit(
                    svc,
                    OAuthProvider::GoogleWorkspace,
                    AuditOutcome::Error,
                    "google_workspace response lacked refresh_token",
                    now_ms,
                )
                .await;
                return Err((
                    StatusCode::BAD_GATEWAY,
                    "Google did not return a refresh_token; revoke prior app consent and retry"
                        .to_string(),
                ));
            }
        }
    };

    let cred_json = serde_json::json!({
        "token": access_token,
        "refresh_token": final_refresh_token,
        "token_uri": token_uri,
        "client_id": client_id,
        "client_secret": client_secret_exchange,
        "scopes": granted_scopes,
        "expiry": expiry_naive_utc,
    });
    wipe_string(&mut access_token);
    wipe_string(&mut final_refresh_token);
    wipe_string(&mut client_secret_exchange);

    let mut serialized = serde_json::to_vec_pretty(&cred_json).map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to serialize Google Workspace credentials".to_string(),
        )
    })?;
    drop(cred_json);

    let write_res = tokio::task::spawn_blocking(move || {
        let res = atomic_write_0600(&target_path, &serialized);
        wipe_bytes(&mut serialized);
        res
    })
    .await;

    match write_res {
        Ok(Ok(())) => {}
        _ => {
            record_oauth_audit(
                svc,
                OAuthProvider::GoogleWorkspace,
                AuditOutcome::Error,
                "failed to persist google_workspace credential file",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to persist Google Workspace credentials".to_string(),
            ));
        }
    }

    svc.health_cache.invalidate();
    let _ = svc.dashboard_events_tx.send(DashboardEvent::HealthChanged);
    let mode_str = match mode {
        GoogleWorkspaceOAuthMode::WebCallback => "web_callback",
        GoogleWorkspaceOAuthMode::PasteRedirect => "paste_redirect",
    };
    let _ = svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: now_ms,
            actor: "webauthn".to_string(),
            device_id: None,
            turn_id: None,
            event_type: "oauth_finish".to_string(),
            summary: "completed google_workspace oauth".to_string(),
            outcome: AuditOutcome::Ok,
            meta: serde_json::json!({ "provider": "google_workspace", "mode": mode_str }),
        })
        .await;

    Ok(FinishOAuthResponse {
        ok: true,
        provider: OAuthProvider::GoogleWorkspace.as_str().to_string(),
        expires_at_ms: Some(expires_at_ms),
    })
}

async fn validate_mcp_endpoint_url(
    raw: &str,
    allow_loopback: bool,
) -> std::result::Result<url::Url, (StatusCode, String)> {
    let parsed = push::validate_push_endpoint(raw, allow_loopback).map_err(|_| {
        (
            StatusCode::BAD_GATEWAY,
            "MCP OAuth endpoint URL failed security validation".to_string(),
        )
    })?;
    if !allow_loopback {
        match tokio::time::timeout(DNS_CHECK_TIMEOUT, push::validate_push_endpoint_dns(&parsed))
            .await
        {
            Ok(Ok(_)) => {}
            Ok(Err(_)) => {
                return Err((
                    StatusCode::BAD_GATEWAY,
                    "MCP OAuth endpoint resolved to a forbidden IP address".to_string(),
                ));
            }
            Err(_) => {
                return Err((
                    StatusCode::GATEWAY_TIMEOUT,
                    "MCP OAuth endpoint DNS validation timed out".to_string(),
                ));
            }
        }
    }
    Ok(parsed)
}

fn build_mcp_http_client(
    allow_loopback: bool,
) -> std::result::Result<reqwest::Client, (StatusCode, String)> {
    let mut builder = reqwest::Client::builder()
        .timeout(OAUTH_EXCHANGE_TIMEOUT)
        .redirect(RedirectPolicy::none());
    if !allow_loopback {
        builder = builder.dns_resolver(Arc::new(push::PublicIpDnsResolver));
    }
    builder.build().map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to build MCP OAuth HTTP client".to_string(),
        )
    })
}

fn origin_string(url: &url::Url) -> Result<String> {
    let scheme = url.scheme();
    let host = url.host_str().context("URL missing host")?;
    match url.port() {
        Some(port) => Ok(format!("{scheme}://{host}:{port}")),
        None => Ok(format!("{scheme}://{host}")),
    }
}

async fn fetch_json_metadata(
    client: &reqwest::Client,
    url: &str,
    allow_loopback: bool,
) -> std::result::Result<Option<serde_json::Value>, (StatusCode, String)> {
    let validated = validate_mcp_endpoint_url(url, allow_loopback).await?;
    let resp = client.get(validated).send().await.map_err(|_| {
        (
            StatusCode::BAD_GATEWAY,
            "MCP OAuth metadata discovery request failed".to_string(),
        )
    })?;
    let (status, mut bytes) = read_bounded_http_body(resp, MAX_OAUTH_TOKEN_RESPONSE_BYTES)
        .await
        .map_err(|_| {
            (
                StatusCode::BAD_GATEWAY,
                "MCP OAuth metadata response exceeded 64 KiB limit".to_string(),
            )
        })?;
    if status == reqwest::StatusCode::NOT_FOUND {
        wipe_bytes(&mut bytes);
        return Ok(None);
    }
    if !status.is_success() {
        wipe_bytes(&mut bytes);
        return Err((
            StatusCode::BAD_GATEWAY,
            format!(
                "MCP OAuth metadata endpoint returned HTTP {}",
                status.as_u16()
            ),
        ));
    }
    let val = serde_json::from_slice::<serde_json::Value>(&bytes).map_err(|_| {
        (
            StatusCode::BAD_GATEWAY,
            "MCP OAuth metadata endpoint returned invalid JSON".to_string(),
        )
    });
    wipe_bytes(&mut bytes);
    val.map(Some)
}

#[derive(Deserialize)]
struct ProtectedResourceMetadata {
    #[serde(default)]
    resource: Option<String>,
    #[serde(default)]
    authorization_servers: Vec<String>,
    #[serde(default)]
    scopes_supported: Vec<String>,
}

#[derive(Deserialize)]
struct AuthServerMetadata {
    #[serde(default)]
    issuer: Option<String>,
    authorization_endpoint: String,
    token_endpoint: String,
    #[serde(default)]
    registration_endpoint: Option<String>,
    #[serde(default)]
    code_challenge_methods_supported: Vec<String>,
    #[serde(default)]
    authorization_response_iss_parameter_supported: bool,
}

#[derive(Deserialize)]
struct DynamicClientRegistrationResponse {
    client_id: String,
    #[serde(default)]
    client_secret: Option<String>,
}

async fn start_linear_mcp_dcr_oauth(
    svc: &DaemonServices,
    rp_origin: &str,
    session_hash: &str,
    raw_server_url: &str,
) -> std::result::Result<StartOAuthResponse, (StatusCode, String)> {
    let allow_loopback = svc.oauth.allow_loopback_mcp_discovery();
    let server_url = raw_server_url.trim().trim_end_matches('/').to_string();
    let parsed_server = validate_mcp_endpoint_url(&server_url, allow_loopback).await?;
    let server_origin = origin_string(&parsed_server).map_err(|_| {
        (
            StatusCode::BAD_GATEWAY,
            "Linear MCP URL missing origin".to_string(),
        )
    })?;
    let server_path = parsed_server.path().trim_end_matches('/');

    let client = build_mcp_http_client(allow_loopback)?;

    // 1. RFC 9728 Protected Resource Metadata discovery.
    let mut prm_candidates = Vec::new();
    if !server_path.is_empty() && server_path != "/" {
        prm_candidates.push(format!(
            "{server_origin}/.well-known/oauth-protected-resource{server_path}"
        ));
    }
    prm_candidates.push(format!(
        "{server_origin}/.well-known/oauth-protected-resource"
    ));

    let mut prm: Option<ProtectedResourceMetadata> = None;
    for candidate in &prm_candidates {
        if let Some(val) = fetch_json_metadata(&client, candidate, allow_loopback).await? {
            let parsed_prm: ProtectedResourceMetadata =
                serde_json::from_value(val).map_err(|_| {
                    (
                        StatusCode::BAD_GATEWAY,
                        "invalid RFC 9728 protected resource metadata".to_string(),
                    )
                })?;
            prm = Some(parsed_prm);
            break;
        }
    }

    let (auth_server_url, resource, scopes) = match prm {
        Some(meta) => {
            let auth_srv = meta
                .authorization_servers
                .into_iter()
                .map(|s| s.trim().to_string())
                .find(|s| !s.is_empty())
                .unwrap_or_else(|| server_origin.clone());
            let res = meta
                .resource
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.trim_end_matches('/').to_string())
                .unwrap_or_else(|| server_url.clone());
            let sc: Vec<String> = meta
                .scopes_supported
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
                .collect();
            (auth_srv, res, sc)
        }
        None => (server_origin.clone(), server_url.clone(), Vec::new()),
    };

    // 2. RFC 8414 Authorization Server Metadata discovery.
    let parsed_as = validate_mcp_endpoint_url(&auth_server_url, allow_loopback).await?;
    let as_origin = origin_string(&parsed_as).map_err(|_| {
        (
            StatusCode::BAD_GATEWAY,
            "authorization server URL missing origin".to_string(),
        )
    })?;
    let as_path = parsed_as.path().trim_end_matches('/');

    let mut asm_candidates = Vec::new();
    if !as_path.is_empty() && as_path != "/" {
        asm_candidates.push(format!(
            "{as_origin}/.well-known/oauth-authorization-server{as_path}"
        ));
    }
    asm_candidates.push(format!(
        "{as_origin}/.well-known/oauth-authorization-server"
    ));

    let mut asm: Option<AuthServerMetadata> = None;
    for candidate in &asm_candidates {
        if let Some(val) = fetch_json_metadata(&client, candidate, allow_loopback).await? {
            let parsed_asm: AuthServerMetadata = serde_json::from_value(val).map_err(|_| {
                (
                    StatusCode::BAD_GATEWAY,
                    "invalid RFC 8414 authorization server metadata".to_string(),
                )
            })?;
            asm = Some(parsed_asm);
            break;
        }
    }
    let asm = asm.ok_or_else(|| {
        (
            StatusCode::BAD_GATEWAY,
            "Linear MCP OAuth authorization server metadata not found".to_string(),
        )
    })?;

    let expected_issuer = asm
        .issuer
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    // RFC 8414 §3.3: when `issuer` is present in authorization server metadata,
    // it MUST identically match the authorization server identifier used to
    // construct the metadata URL (modulo trailing slash normalization).
    if let Some(ref iss) = expected_issuer
        && iss.trim_end_matches('/') != auth_server_url.trim().trim_end_matches('/')
    {
        return Err((
            StatusCode::BAD_GATEWAY,
            "OAuth authorization server metadata issuer mismatch (RFC 8414)".to_string(),
        ));
    }

    let require_iss = asm.authorization_response_iss_parameter_supported;
    if require_iss && expected_issuer.is_none() {
        return Err((
            StatusCode::BAD_GATEWAY,
            "OAuth authorization server advertises RFC 9207 iss without issuer metadata"
                .to_string(),
        ));
    }

    if !asm.code_challenge_methods_supported.is_empty()
        && !asm
            .code_challenge_methods_supported
            .iter()
            .any(|m| m.eq_ignore_ascii_case("S256"))
    {
        return Err((
            StatusCode::BAD_GATEWAY,
            "Linear OAuth authorization server does not advertise PKCE S256".to_string(),
        ));
    }

    let authorize_url_base =
        validate_mcp_endpoint_url(&asm.authorization_endpoint, allow_loopback).await?;
    let token_url = validate_mcp_endpoint_url(&asm.token_endpoint, allow_loopback)
        .await?
        .to_string();
    let reg_url_raw = asm.registration_endpoint.as_deref().ok_or_else(|| {
        (
            StatusCode::BAD_GATEWAY,
            "Linear OAuth server does not advertise RFC 7591 registration_endpoint".to_string(),
        )
    })?;
    let registration_url = validate_mcp_endpoint_url(reg_url_raw, allow_loopback).await?;

    let redirect_uri = format!(
        "{}/api/v1/oauth/linear/callback",
        rp_origin.trim_end_matches('/')
    );

    // 3. RFC 7591 Dynamic Client Registration (public PKCE client).
    let dcr_body = serde_json::json!({
        "client_name": "Hey Computer",
        "token_endpoint_auth_method": "none",
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "redirect_uris": [&redirect_uri],
    });
    let dcr_resp = client
        .post(registration_url)
        .json(&dcr_body)
        .send()
        .await
        .map_err(|_| {
            (
                StatusCode::BAD_GATEWAY,
                "Linear RFC 7591 client registration request failed".to_string(),
            )
        })?;
    let (dcr_status, mut dcr_bytes) =
        read_bounded_http_body(dcr_resp, MAX_OAUTH_TOKEN_RESPONSE_BYTES)
            .await
            .map_err(|_| {
                (
                    StatusCode::BAD_GATEWAY,
                    "Linear RFC 7591 registration response exceeded 64 KiB limit".to_string(),
                )
            })?;
    if !dcr_status.is_success() {
        wipe_bytes(&mut dcr_bytes);
        return Err((
            StatusCode::BAD_GATEWAY,
            format!(
                "Linear RFC 7591 client registration failed (HTTP {})",
                dcr_status.as_u16()
            ),
        ));
    }
    let dcr_parsed: std::result::Result<DynamicClientRegistrationResponse, _> =
        serde_json::from_slice(&dcr_bytes);
    wipe_bytes(&mut dcr_bytes);
    let dcr = dcr_parsed.map_err(|_| {
        (
            StatusCode::BAD_GATEWAY,
            "Linear RFC 7591 registration returned invalid JSON".to_string(),
        )
    })?;
    let client_id = dcr.client_id.trim().to_string();
    if client_id.is_empty() || client_id.chars().any(char::is_control) {
        return Err((
            StatusCode::BAD_GATEWAY,
            "Linear RFC 7591 registration returned empty client_id".to_string(),
        ));
    }
    let client_secret = dcr
        .client_secret
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let now_ms = store::unix_timestamp_ms();
    let (state, code_challenge) = svc.oauth.create_with_kind(
        OAuthProvider::Linear,
        session_hash.to_string(),
        redirect_uri.clone(),
        now_ms,
        PendingOAuthKind::McpDcr {
            server_url,
            client_id: client_id.clone(),
            client_secret,
            token_url,
            expected_issuer,
            require_iss,
            resource: resource.clone(),
        },
    );

    let mut url = authorize_url_base;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("response_type", "code");
        qp.append_pair("client_id", &client_id);
        qp.append_pair("redirect_uri", &redirect_uri);
        qp.append_pair("state", &state);
        qp.append_pair("code_challenge", &code_challenge);
        qp.append_pair("code_challenge_method", "S256");
        qp.append_pair("resource", &resource);
        if !scopes.is_empty() {
            qp.append_pair("scope", &scopes.join(" "));
        }
    }

    Ok(StartOAuthResponse {
        authorize_url: url.to_string(),
        state,
    })
}

async fn complete_mcp_dcr_oauth(
    svc: &DaemonServices,
    provider: OAuthProvider,
    pending: PendingOAuth,
    code: &str,
    returned_iss: Option<&str>,
    now_ms: i64,
) -> std::result::Result<FinishOAuthResponse, (StatusCode, String)> {
    let (
        server_url,
        client_id,
        mut client_secret,
        token_url,
        expected_issuer,
        require_iss,
        resource,
    ) = match &pending.kind {
        PendingOAuthKind::McpDcr {
            server_url,
            client_id,
            client_secret,
            token_url,
            expected_issuer,
            require_iss,
            resource,
        } => (
            server_url.clone(),
            client_id.clone(),
            client_secret.clone(),
            token_url.clone(),
            expected_issuer.clone(),
            *require_iss,
            resource.clone(),
        ),
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                "pending OAuth state is not an MCP DCR handshake".to_string(),
            ));
        }
    };

    // RFC 9207 issuer verification: fail closed when the server advertises
    // `authorization_response_iss_parameter_supported = true` (rejecting
    // omitted or mismatched `iss`), and verify whenever `iss` is present.
    let clean_iss = returned_iss.map(str::trim).filter(|s| !s.is_empty());
    if require_iss {
        match (clean_iss, expected_issuer.as_deref()) {
            (Some(iss), Some(exp)) if iss == exp => {}
            _ => {
                if let Some(ref mut cs) = client_secret {
                    wipe_string(cs);
                }
                record_oauth_audit(
                    svc,
                    provider,
                    AuditOutcome::Denied,
                    "missing or mismatched oauth issuer (RFC 9207)",
                    now_ms,
                )
                .await;
                return Err((
                    StatusCode::BAD_REQUEST,
                    "missing or mismatched OAuth authorization server issuer".to_string(),
                ));
            }
        }
    } else if let Some(iss) = clean_iss
        && let Some(ref exp) = expected_issuer
        && iss != exp.as_str()
    {
        if let Some(ref mut cs) = client_secret {
            wipe_string(cs);
        }
        record_oauth_audit(
            svc,
            provider,
            AuditOutcome::Denied,
            "oauth issuer mismatch (RFC 9207)",
            now_ms,
        )
        .await;
        return Err((
            StatusCode::BAD_REQUEST,
            "OAuth authorization server issuer mismatch".to_string(),
        ));
    }

    let allow_loopback = svc.oauth.allow_loopback_mcp_discovery();
    let validated_token_url = match validate_mcp_endpoint_url(&token_url, allow_loopback).await {
        Ok(u) => u,
        Err(e) => {
            if let Some(ref mut cs) = client_secret {
                wipe_string(cs);
            }
            return Err(e);
        }
    };
    let client = match build_mcp_http_client(allow_loopback) {
        Ok(c) => c,
        Err(e) => {
            if let Some(ref mut cs) = client_secret {
                wipe_string(cs);
            }
            return Err(e);
        }
    };

    let mut form_params: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", pending.redirect_uri.as_str()),
        ("client_id", client_id.as_str()),
        ("code_verifier", pending.code_verifier.as_str()),
        ("resource", resource.as_str()),
    ];
    if let Some(ref cs) = client_secret {
        form_params.push(("client_secret", cs.as_str()));
    }

    let exchange_res = client
        .post(validated_token_url)
        .form(&form_params)
        .send()
        .await;
    let resp = match exchange_res {
        Ok(r) => r,
        Err(_) => {
            if let Some(ref mut cs) = client_secret {
                wipe_string(cs);
            }
            record_oauth_audit(
                svc,
                provider,
                AuditOutcome::Error,
                "mcp oauth token endpoint transport error",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::BAD_GATEWAY,
                "MCP OAuth token exchange request failed".to_string(),
            ));
        }
    };

    let (status, mut body_bytes) =
        match read_bounded_http_body(resp, MAX_OAUTH_TOKEN_RESPONSE_BYTES).await {
            Ok(pair) => pair,
            Err(_) => {
                if let Some(ref mut cs) = client_secret {
                    wipe_string(cs);
                }
                record_oauth_audit(
                    svc,
                    provider,
                    AuditOutcome::Error,
                    "mcp oauth token response exceeded size limit",
                    now_ms,
                )
                .await;
                return Err((
                    StatusCode::BAD_GATEWAY,
                    "MCP OAuth token response exceeded 64 KiB limit".to_string(),
                ));
            }
        };

    if !status.is_success() {
        wipe_bytes(&mut body_bytes);
        if let Some(ref mut cs) = client_secret {
            wipe_string(cs);
        }
        record_oauth_audit(
            svc,
            provider,
            AuditOutcome::Error,
            &format!("mcp oauth token endpoint returned HTTP {}", status.as_u16()),
            now_ms,
        )
        .await;
        return Err((
            StatusCode::BAD_GATEWAY,
            format!(
                "MCP OAuth provider rejected token exchange (HTTP {})",
                status.as_u16()
            ),
        ));
    }

    let parse_res: std::result::Result<serde_json::Value, _> = serde_json::from_slice(&body_bytes);
    wipe_bytes(&mut body_bytes);
    let token_val = match parse_res {
        Ok(v) => v,
        Err(_) => {
            if let Some(ref mut cs) = client_secret {
                wipe_string(cs);
            }
            return Err((
                StatusCode::BAD_GATEWAY,
                "MCP OAuth provider returned non-JSON token response".to_string(),
            ));
        }
    };

    let mut access_token = match token_val
        .get("access_token")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(t) => t.to_string(),
        None => {
            drop(token_val);
            if let Some(ref mut cs) = client_secret {
                wipe_string(cs);
            }
            return Err((
                StatusCode::BAD_GATEWAY,
                "MCP OAuth response missing access_token".to_string(),
            ));
        }
    };
    let mut refresh_token = token_val
        .get("refresh_token")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let token_type = token_val
        .get("token_type")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Bearer")
        .to_string();
    let expires_at_ms = token_val
        .get("expires_in")
        .and_then(serde_json::Value::as_i64)
        .map(|sec| now_ms.saturating_add(sec.clamp(1, 86_400 * 365).saturating_mul(1000)));
    let expiry_rfc3339 = expires_at_ms.and_then(format_rfc3339_utc);
    drop(token_val);

    let mut token_obj = serde_json::Map::new();
    token_obj.insert(
        "access_token".to_string(),
        serde_json::Value::String(access_token.clone()),
    );
    wipe_string(&mut access_token);
    if let Some(mut rt) = refresh_token.take() {
        token_obj.insert(
            "refresh_token".to_string(),
            serde_json::Value::String(rt.clone()),
        );
        wipe_string(&mut rt);
    }
    token_obj.insert(
        "token_type".to_string(),
        serde_json::Value::String(token_type),
    );
    if let Some(exp_str) = expiry_rfc3339 {
        token_obj.insert("expiry".to_string(), serde_json::Value::String(exp_str));
    }

    let mut entry = serde_json::Map::new();
    entry.insert(
        "client_id".to_string(),
        serde_json::Value::String(client_id),
    );
    if let Some(mut cs) = client_secret.take() {
        entry.insert(
            "client_secret".to_string(),
            serde_json::Value::String(cs.clone()),
        );
        wipe_string(&mut cs);
    }
    entry.insert(
        "token_url".to_string(),
        serde_json::Value::String(token_url),
    );
    entry.insert("token".to_string(), serde_json::Value::Object(token_obj));

    // Serialize read-modify-write on `mcp_oauth_tokens.json` with a dedicated
    // async mutex so concurrent OAuth completions cannot clobber sibling entries.
    let _lock_guard = svc.oauth.mcp_tokens_lock.lock().await;
    let target_path =
        crate::environment::resolve_mcp_oauth_tokens_path(&svc.config, &svc.state_dir);
    let cfg_clone = svc.config.clone();
    let state_dir_clone = svc.state_dir.clone();

    let persist_res = tokio::task::spawn_blocking(move || -> Result<()> {
        let mut root = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(&target_path)
        {
            Ok(mut file) => {
                let meta = file
                    .metadata()
                    .context("checking existing mcp_oauth_tokens.json metadata")?;
                if !meta.is_file() {
                    bail!(
                        "refusing to modify non-regular mcp_oauth_tokens.json at {}",
                        target_path.display()
                    );
                }
                if meta.len() > MAX_MCP_TOKENS_FILE_BYTES {
                    bail!("existing mcp_oauth_tokens.json exceeds size limit");
                }
                let mut existing_bytes = Vec::new();
                if let Err(e) = Read::by_ref(&mut file)
                    .take(MAX_MCP_TOKENS_FILE_BYTES + 1)
                    .read_to_end(&mut existing_bytes)
                {
                    wipe_bytes(&mut existing_bytes);
                    return Err(e).context("reading existing mcp_oauth_tokens.json");
                }
                if existing_bytes.len() as u64 > MAX_MCP_TOKENS_FILE_BYTES {
                    wipe_bytes(&mut existing_bytes);
                    bail!("existing mcp_oauth_tokens.json exceeds size limit");
                }
                if existing_bytes.is_empty() {
                    serde_json::Map::new()
                } else {
                    let parsed = serde_json::from_slice::<serde_json::Value>(&existing_bytes);
                    wipe_bytes(&mut existing_bytes);
                    match parsed {
                        Ok(serde_json::Value::Object(map)) => map,
                        _ => bail!("existing mcp_oauth_tokens.json is not a valid JSON object"),
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
            Err(e) => return Err(e).context("opening existing mcp_oauth_tokens.json"),
        };

        root.insert(server_url, serde_json::Value::Object(entry));
        let mut serialized = serde_json::to_vec_pretty(&serde_json::Value::Object(root))
            .context("serializing mcp_oauth_tokens.json")?;
        let write_result = atomic_write_0600(&target_path, &serialized);
        wipe_bytes(&mut serialized);
        write_result?;
        crate::environment::ensure_mcp_oauth_tokens_linked(&cfg_clone, &state_dir_clone)?;
        Ok(())
    })
    .await;
    drop(_lock_guard);

    match persist_res {
        Ok(Ok(())) => {}
        _ => {
            record_oauth_audit(
                svc,
                provider,
                AuditOutcome::Error,
                "failed to persist mcp_oauth_tokens.json",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to persist MCP OAuth token".to_string(),
            ));
        }
    }

    svc.health_cache.invalidate();
    let _ = svc.dashboard_events_tx.send(DashboardEvent::HealthChanged);
    let _ = svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: now_ms,
            actor: "webauthn".to_string(),
            device_id: None,
            turn_id: None,
            event_type: "oauth_finish".to_string(),
            summary: format!("completed mcp oauth for {}", provider.as_str()),
            outcome: AuditOutcome::Ok,
            meta: serde_json::json!({ "provider": provider.as_str(), "mode": "mcp_dcr" }),
        })
        .await;

    Ok(FinishOAuthResponse {
        ok: true,
        provider: provider.as_str().to_string(),
        expires_at_ms,
    })
}

/// Complete an OAuth PKCE flow on `POST /api/v1/oauth/{provider}/finish`.
pub(crate) async fn finish_oauth(
    svc: &DaemonServices,
    provider: OAuthProvider,
    session_hash: &str,
    mut req: FinishOAuthRequest,
) -> std::result::Result<FinishOAuthResponse, (StatusCode, String)> {
    let now_ms = store::unix_timestamp_ms();
    let code = req.code.trim().to_string();
    wipe_string(&mut req.code);
    let mut code = code;
    let state = req.state.trim();
    let iss = req.iss.as_deref().map(str::trim);
    if code.is_empty()
        || state.is_empty()
        || code.len() > MAX_OAUTH_PARAM_LEN
        || state.len() > MAX_OAUTH_PARAM_LEN
        || code.chars().any(char::is_control)
        || state.chars().any(char::is_control)
        || iss.is_some_and(|i| i.len() > MAX_OAUTH_PARAM_LEN || i.chars().any(char::is_control))
    {
        wipe_string(&mut code);
        record_oauth_audit(
            svc,
            provider,
            AuditOutcome::Denied,
            "invalid oauth finish parameters",
            now_ms,
        )
        .await;
        return Err((
            StatusCode::BAD_REQUEST,
            "valid authorization code and state are required".to_string(),
        ));
    }

    let pending = match svc.oauth.take(state, provider, session_hash, now_ms) {
        Ok(p) => p,
        Err(OAuthStateError::SessionMismatch) => {
            wipe_string(&mut code);
            record_oauth_audit(
                svc,
                provider,
                AuditOutcome::Denied,
                "oauth state session mismatch",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::FORBIDDEN,
                "OAuth state does not belong to this session".to_string(),
            ));
        }
        Err(OAuthStateError::ProviderMismatch) | Err(OAuthStateError::NotFoundOrExpired) => {
            wipe_string(&mut code);
            record_oauth_audit(
                svc,
                provider,
                AuditOutcome::Denied,
                "invalid or expired oauth state",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::BAD_REQUEST,
                "invalid, expired, or already-used OAuth state".to_string(),
            ));
        }
    };

    match pending.kind {
        PendingOAuthKind::GoogleWorkspace { .. } => {
            let res = complete_google_workspace_oauth(svc, pending, &code, now_ms).await;
            wipe_string(&mut code);
            return res;
        }
        PendingOAuthKind::McpDcr { .. } => {
            let res = complete_mcp_dcr_oauth(svc, provider, pending, &code, iss, now_ms).await;
            wipe_string(&mut code);
            return res;
        }
        PendingOAuthKind::Static => {}
    }

    let Some(cfg) = provider.lookup_config(&svc.config.server.oauth).cloned() else {
        wipe_string(&mut code);
        return Err((
            StatusCode::NOT_FOUND,
            format!("OAuth provider `{}` is not configured", provider.as_str()),
        ));
    };

    let secret_path = cfg.client_secret_file.clone().ok_or_else(|| {
        wipe_string(&mut code);
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "OAuth client_secret_file not configured".to_string(),
        )
    })?;
    let token_path = cfg.token_file.clone().ok_or_else(|| {
        wipe_string(&mut code);
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "OAuth token_file not configured".to_string(),
        )
    })?;

    let mut client_secret = tokio::task::spawn_blocking(move || read_secret_trimmed(&secret_path))
        .await
        .map_err(|_| {
            wipe_string(&mut code);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to read client secret".to_string(),
            )
        })?
        .map_err(|_| {
            wipe_string(&mut code);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "configured OAuth client_secret_file could not be read".to_string(),
            )
        })?;

    let client = reqwest::Client::builder()
        .timeout(OAUTH_EXCHANGE_TIMEOUT)
        .redirect(RedirectPolicy::none())
        .build()
        .map_err(|_| {
            wipe_string(&mut code);
            wipe_string(&mut client_secret);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to build OAuth HTTP client".to_string(),
            )
        })?;

    let form_params = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", pending.redirect_uri.as_str()),
        ("client_id", cfg.client_id.trim()),
        ("client_secret", client_secret.as_str()),
        ("code_verifier", pending.code_verifier.as_str()),
    ];

    let exchange_res = client
        .post(cfg.token_url.trim())
        .form(&form_params)
        .send()
        .await;
    wipe_string(&mut code);
    wipe_string(&mut client_secret);

    let resp = match exchange_res {
        Ok(r) => r,
        Err(_) => {
            record_oauth_audit(
                svc,
                provider,
                AuditOutcome::Error,
                "oauth token endpoint transport error",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::BAD_GATEWAY,
                "OAuth token exchange request failed".to_string(),
            ));
        }
    };

    let status = resp.status();
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_OAUTH_TOKEN_RESPONSE_BYTES as u64)
    {
        record_oauth_audit(
            svc,
            provider,
            AuditOutcome::Error,
            "oauth token endpoint response exceeded size limit",
            now_ms,
        )
        .await;
        return Err((
            StatusCode::BAD_GATEWAY,
            "OAuth provider token response exceeded 64 KiB limit".to_string(),
        ));
    }
    let mut body_bytes = Vec::new();
    let mut resp = resp;
    while let Some(chunk) = resp.chunk().await.map_err(|_| {
        wipe_bytes(&mut body_bytes);
        (
            StatusCode::BAD_GATEWAY,
            "failed reading OAuth token response".to_string(),
        )
    })? {
        if body_bytes.len().saturating_add(chunk.len()) > MAX_OAUTH_TOKEN_RESPONSE_BYTES {
            wipe_bytes(&mut body_bytes);
            record_oauth_audit(
                svc,
                provider,
                AuditOutcome::Error,
                "oauth token endpoint response exceeded size limit",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::BAD_GATEWAY,
                "OAuth provider token response exceeded 64 KiB limit".to_string(),
            ));
        }
        body_bytes.extend_from_slice(&chunk);
    }
    if !status.is_success() {
        wipe_bytes(&mut body_bytes);
        record_oauth_audit(
            svc,
            provider,
            AuditOutcome::Error,
            &format!("oauth token endpoint returned HTTP {}", status.as_u16()),
            now_ms,
        )
        .await;
        return Err((
            StatusCode::BAD_GATEWAY,
            format!(
                "OAuth provider rejected token exchange (HTTP {})",
                status.as_u16()
            ),
        ));
    }

    let parse_res: std::result::Result<serde_json::Value, _> = serde_json::from_slice(&body_bytes);
    wipe_bytes(&mut body_bytes);
    let mut token_val = parse_res.map_err(|_| {
        (
            StatusCode::BAD_GATEWAY,
            "OAuth provider returned non-JSON token response".to_string(),
        )
    })?;
    let Some(obj) = token_val.as_object_mut() else {
        return Err((
            StatusCode::BAD_GATEWAY,
            "OAuth provider returned unexpected token structure".to_string(),
        ));
    };

    let expires_at_ms = if let Some(exp) = obj.get("expires_at_ms").and_then(|v| v.as_i64()) {
        Some(exp)
    } else if let Some(expires_in) = obj.get("expires_in").and_then(|v| v.as_i64()) {
        let computed = now_ms.saturating_add(expires_in.saturating_mul(1000));
        obj.insert("obtained_at_ms".to_string(), serde_json::json!(now_ms));
        obj.insert("expires_at_ms".to_string(), serde_json::json!(computed));
        Some(computed)
    } else {
        obj.insert("obtained_at_ms".to_string(), serde_json::json!(now_ms));
        None
    };

    let mut serialized = serde_json::to_vec_pretty(&token_val).map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to serialize token payload".to_string(),
        )
    })?;
    drop(token_val);

    let write_res = tokio::task::spawn_blocking(move || {
        let res = atomic_write_0600(&token_path, &serialized);
        wipe_bytes(&mut serialized);
        res
    })
    .await;

    match write_res {
        Ok(Ok(())) => {}
        _ => {
            record_oauth_audit(
                svc,
                provider,
                AuditOutcome::Error,
                "failed to persist oauth token file",
                now_ms,
            )
            .await;
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to persist OAuth token file".to_string(),
            ));
        }
    }

    svc.health_cache.invalidate();
    let _ = svc.dashboard_events_tx.send(DashboardEvent::HealthChanged);
    record_oauth_audit(
        svc,
        provider,
        AuditOutcome::Ok,
        &format!("completed oauth for {}", provider.as_str()),
        now_ms,
    )
    .await;

    Ok(FinishOAuthResponse {
        ok: true,
        provider: provider.as_str().to_string(),
        expires_at_ms,
    })
}

async fn record_oauth_audit(
    svc: &DaemonServices,
    provider: OAuthProvider,
    outcome: AuditOutcome,
    summary: &str,
    created_at: i64,
) {
    let _ = svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at,
            actor: "webauthn".to_string(),
            device_id: None,
            turn_id: None,
            event_type: "oauth_finish".to_string(),
            summary: summary.to_string(),
            outcome,
            meta: serde_json::json!({ "provider": provider.as_str() }),
        })
        .await;
}

fn read_secret_trimmed(path: &Path) -> Result<String> {
    let meta = fs::metadata(path).context("checking OAuth client_secret_file")?;
    if !meta.is_file() {
        bail!("OAuth client_secret_file is not a regular file");
    }
    if meta.len() == 0 || meta.len() > MAX_SECRET_FILE_BYTES {
        bail!("OAuth client_secret_file size out of bounds");
    }
    let raw = fs::read_to_string(path).context("reading OAuth client_secret_file")?;
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        bail!("OAuth client_secret_file is empty");
    }
    Ok(trimmed)
}

struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Ok(meta) = fs::symlink_metadata(&self.path)
            && meta.file_type().is_file()
            && let Ok(mut f) = OpenOptions::new().write(true).open(&self.path)
        {
            let mut rem = meta.len() as usize;
            if rem > 0 {
                let zeros = vec![0u8; rem.min(64 * 1024)];
                while rem > 0 {
                    let chunk = rem.min(zeros.len());
                    if f.write_all(&zeros[..chunk]).is_err() {
                        break;
                    }
                    rem -= chunk;
                }
                let _ = f.sync_all();
            }
        }
        let _ = fs::remove_file(&self.path);
    }
}

pub(crate) fn atomic_write_0600(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .context("token file path has no parent directory")?;
    match fs::symlink_metadata(parent) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                bail!(
                    "refusing atomic write into symlink or non-directory parent {}",
                    parent.display()
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
            let created_meta = fs::symlink_metadata(parent)
                .with_context(|| format!("checking created parent {}", parent.display()))?;
            if created_meta.file_type().is_symlink() || !created_meta.file_type().is_dir() {
                bail!(
                    "refusing atomic write into symlink or non-directory parent {}",
                    parent.display()
                );
            }
        }
        Err(e) => {
            return Err(e).with_context(|| format!("checking parent {}", parent.display()));
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                bail!(
                    "refusing atomic write over symlink or non-regular target {}",
                    path.display()
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("checking target {}", path.display())),
    }

    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("token");
    let tmp_path = parent.join(format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp_path)
        .with_context(|| format!("creating temp file {}", tmp_path.display()))?;
    let mut guard = TempFileGuard::new(tmp_path.clone());
    file.write_all(data)
        .with_context(|| format!("writing temp file {}", tmp_path.display()))?;
    file.sync_all()
        .with_context(|| format!("fsyncing temp file {}", tmp_path.display()))?;
    drop(file);
    fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("setting mode 0600 on {}", tmp_path.display()))?;
    fs::rename(&tmp_path, path)
        .with_context(|| format!("renaming temp file to {}", path.display()))?;
    guard.disarm();
    Ok(())
}

pub(crate) fn wipe_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` is a valid mutable pointer to initialized memory inside `buf`.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn wipe_string(s: &mut String) {
    // SAFETY: Writing all ASCII NUL bytes maintains valid UTF-8.
    let bytes = unsafe { s.as_bytes_mut() };
    wipe_bytes(bytes);
    s.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_oauth_store_enforces_single_use_ttl_and_session_binding() {
        let store = PendingOAuthStore::with_ttl_ms(1000);
        let (state, challenge) = store.create(
            OAuthProvider::Linear,
            "sess-a".to_string(),
            "https://hc.example.com/api/v1/oauth/linear/callback".to_string(),
            100,
        );
        assert!(!challenge.is_empty());

        // Cross-session mismatch rejected.
        assert_eq!(
            store
                .take(&state, OAuthProvider::Linear, "sess-b", 200)
                .unwrap_err(),
            OAuthStateError::SessionMismatch
        );
        // Provider mismatch rejected.
        assert_eq!(
            store
                .take(&state, OAuthProvider::Spotify, "sess-a", 200)
                .unwrap_err(),
            OAuthStateError::ProviderMismatch
        );
        // Valid take succeeds once.
        let taken = store
            .take(&state, OAuthProvider::Linear, "sess-a", 200)
            .unwrap();
        assert_eq!(pkce_s256_challenge(&taken.code_verifier), challenge);
        // Replay fails.
        assert_eq!(
            store
                .take(&state, OAuthProvider::Linear, "sess-a", 200)
                .unwrap_err(),
            OAuthStateError::NotFoundOrExpired
        );

        // Expired state rejected.
        let (state2, _) = store.create(
            OAuthProvider::Spotify,
            "sess-a".to_string(),
            "https://hc.example.com/api/v1/oauth/spotify/callback".to_string(),
            100,
        );
        assert_eq!(
            store
                .take(&state2, OAuthProvider::Spotify, "sess-a", 1200)
                .unwrap_err(),
            OAuthStateError::NotFoundOrExpired
        );
    }

    #[test]
    fn escape_json_for_html_neutralizes_script_breakouts() {
        let raw = r#"{"error":"</script><img src=x>&\u2028\u2029"}"#;
        let escaped = escape_json_for_html(raw);
        assert!(!escaped.contains('<'));
        assert!(!escaped.contains('>'));
        assert!(!escaped.contains('&'));
    }

    #[test]
    fn atomic_write_0600_refuses_symlink_target_and_parent_with_zero_tmp_leftovers() {
        use std::os::unix::fs::symlink;

        let dir = std::env::temp_dir().join(format!(
            "hc-oauth-atomic-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let _ = fs::remove_dir_all(&dir);
        let real_parent = dir.join("real");
        let outside = dir.join("outside.secret");
        fs::create_dir_all(&real_parent).unwrap();
        fs::write(&outside, "DO-NOT-TOUCH").unwrap();

        // 1. Symlink target is refused without touching outside file.
        let sym_target = real_parent.join("token.json");
        symlink(&outside, &sym_target).unwrap();
        assert!(atomic_write_0600(&sym_target, b"SECRET_OVERWRITE").is_err());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "DO-NOT-TOUCH");

        // 2. Symlink parent is refused.
        let sym_parent = dir.join("sym-dir");
        symlink(&real_parent, &sym_parent).unwrap();
        assert!(atomic_write_0600(&sym_parent.join("fresh.json"), b"SECRET").is_err());
        assert!(!real_parent.join("fresh.json").exists());

        // 3. Non-regular target (directory) is refused.
        let dir_target = real_parent.join("subdir");
        fs::create_dir_all(&dir_target).unwrap();
        assert!(atomic_write_0600(&dir_target, b"SECRET").is_err());

        // 4. TempFileGuard cleans up and zeroes temp file on drop.
        let tmp_test = real_parent.join(".guard.tmp-test");
        fs::write(&tmp_test, b"SUPER_SECRET_BYTES").unwrap();
        {
            let _guard = TempFileGuard::new(tmp_test.clone());
        }
        assert!(!tmp_test.exists());

        // Verify zero `.tmp-` leftovers anywhere in real_parent.
        for entry in fs::read_dir(&real_parent).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().to_string();
            assert!(!name.contains(".tmp-"), "leftover temp file: {name}");
        }

        // 5. Legitimate regular write succeeds with mode 0600.
        let ok_target = real_parent.join("valid.json");
        atomic_write_0600(&ok_target, b"{\"ok\":true}").unwrap();
        assert_eq!(fs::read_to_string(&ok_target).unwrap(), "{\"ok\":true}");
        assert_eq!(
            fs::metadata(&ok_target).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn google_client_secret_parser_supports_web_and_installed_and_rejects_symlinks() {
        use std::os::unix::fs::symlink;

        let dir = std::env::temp_dir().join(format!(
            "hc-oauth-gw-secret-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        fs::create_dir_all(&dir).unwrap();

        let web_path = dir.join("web.json");
        fs::write(
            &web_path,
            serde_json::json!({
                "web": {
                    "client_id": "web-client-id",
                    "client_secret": "web-secret-123",
                    "auth_uri": "https://accounts.google.com/o/oauth2/auth",
                    "token_uri": "https://oauth2.googleapis.com/token",
                    "redirect_uris": ["https://hc.example.com/api/v1/oauth/google_workspace/callback"]
                }
            })
            .to_string(),
        )
        .unwrap();
        let web = parse_google_client_secret_file(&web_path).unwrap();
        assert!(web.is_web);
        assert_eq!(web.client_id, "web-client-id");

        let inst_path = dir.join("installed.json");
        fs::write(
            &inst_path,
            serde_json::json!({
                "installed": {
                    "client_id": "desktop-client-id",
                    "client_secret": "desktop-secret-456",
                    "redirect_uris": ["http://localhost"]
                }
            })
            .to_string(),
        )
        .unwrap();
        let inst = parse_google_client_secret_file(&inst_path).unwrap();
        assert!(!inst.is_web);
        assert_eq!(inst.auth_uri, DEFAULT_GOOGLE_AUTH_URI);
        assert_eq!(inst.token_uri, DEFAULT_GOOGLE_TOKEN_URI);

        // Symlink target must be rejected via O_NOFOLLOW.
        let sym_path = dir.join("sym.json");
        symlink(&web_path, &sym_path).unwrap();
        assert!(parse_google_client_secret_file(&sym_path).is_err());

        // Oversized (> 64 KiB) file must be rejected.
        let big_path = dir.join("big.json");
        fs::write(&big_path, vec![b'a'; (MAX_SECRET_FILE_BYTES as usize) + 16]).unwrap();
        assert!(parse_google_client_secret_file(&big_path).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn canonical_email_and_paste_extraction_validation() {
        assert_eq!(
            validate_canonical_email("Alice.Smith+work@Example.COM").unwrap(),
            "alice.smith+work@example.com"
        );
        for bad in [
            "../evil@example.com",
            "alice/bob@example.com",
            "alice\\bob@example.com",
            "alice@sub..example.com",
            "alice@localhost",
            "alice\n@example.com",
            "alice @example.com",
            "not-an-email",
            "@example.com",
        ] {
            assert!(
                validate_canonical_email(bad).is_err(),
                "expected invalid email `{bad}` to be rejected"
            );
        }

        // Full callback URL parsing.
        let mut req = FinishGoogleWorkspaceOAuthRequest {
            callback_url: Some(
                "http://127.0.0.1:18766/oauth2callback?code=AUTH_CODE_1&state=STATE_1".to_string(),
            ),
            code: None,
            state: Some("STATE_1".to_string()),
        };
        assert_eq!(
            extract_code_and_state_from_paste(&mut req).unwrap(),
            ("AUTH_CODE_1".to_string(), "STATE_1".to_string())
        );

        // State mismatch between pasted URL and body rejected.
        let mut bad_state = FinishGoogleWorkspaceOAuthRequest {
            callback_url: Some(
                "http://127.0.0.1:18766/oauth2callback?code=AUTH_CODE_1&state=STATE_A".to_string(),
            ),
            code: None,
            state: Some("STATE_B".to_string()),
        };
        assert!(extract_code_and_state_from_paste(&mut bad_state).is_err());

        // Pasted callback_url missing `state` or with empty `state=` MUST be rejected
        // even when `state` is supplied in the JSON body (prevents CSRF state bypass).
        let mut missing_url_state = FinishGoogleWorkspaceOAuthRequest {
            callback_url: Some(
                "http://127.0.0.1:18766/oauth2callback?code=AUTH_CODE_1".to_string(),
            ),
            code: None,
            state: Some("STATE_1".to_string()),
        };
        assert!(extract_code_and_state_from_paste(&mut missing_url_state).is_err());

        let mut empty_url_state = FinishGoogleWorkspaceOAuthRequest {
            callback_url: Some(
                "http://127.0.0.1:18766/oauth2callback?code=AUTH_CODE_1&state=".to_string(),
            ),
            code: None,
            state: Some("STATE_1".to_string()),
        };
        assert!(extract_code_and_state_from_paste(&mut empty_url_state).is_err());

        // Error parameter rejected.
        let mut denied = FinishGoogleWorkspaceOAuthRequest {
            callback_url: Some(
                "http://127.0.0.1:18766/oauth2callback?error=access_denied".to_string(),
            ),
            code: None,
            state: None,
        };
        assert!(extract_code_and_state_from_paste(&mut denied).is_err());

        // Naive UTC ISO formatting matches python google-auth expectations.
        assert_eq!(
            format_naive_utc_iso(1_700_000_000_500),
            "2023-11-14T22:13:20.500000"
        );
        assert_eq!(
            format_rfc3339_utc(1_700_000_000_000).as_deref(),
            Some("2023-11-14T22:13:20Z")
        );
    }
}
