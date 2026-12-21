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
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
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

use crate::config::OAuthProviderConfig;
use crate::daemon::DaemonServices;
use crate::protocol::DashboardEvent;
use crate::server::auth;
use crate::store::{self, AuditOutcome, NewAuditEvent};

const MAX_PENDING_OAUTH: usize = 32;
const OAUTH_STATE_TTL_MS: i64 = 5 * 60 * 1000;
const OAUTH_EXCHANGE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_SECRET_FILE_BYTES: u64 = 64 * 1024;
const MAX_OAUTH_TOKEN_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_OAUTH_PARAM_LEN: usize = 4096;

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

/// Pending single-use OAuth PKCE authorization state bound to one web session.
pub struct PendingOAuth {
    pub provider: OAuthProvider,
    pub session_hash: String,
    pub code_verifier: String,
    pub redirect_uri: String,
    pub expires_at_ms: i64,
}

impl Drop for PendingOAuth {
    fn drop(&mut self) {
        wipe_string(&mut self.code_verifier);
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
        }
    }

    /// Create a store with a custom TTL in milliseconds (for unit/integration tests).
    pub fn with_ttl_ms(ttl_ms: i64) -> Self {
        Self {
            ttl_ms: ttl_ms.max(1),
            entries: Mutex::new(HashMap::new()),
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

    /// Create and insert a new CSPRNG `state` and PKCE S256 verifier/challenge
    /// bound to `session_hash`. Returns `(state, code_challenge)`.
    pub fn create(
        &self,
        provider: OAuthProvider,
        session_hash: String,
        redirect_uri: String,
        now_ms: i64,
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

#[derive(Debug, Serialize)]
pub struct StartOAuthResponse {
    pub authorize_url: String,
    pub state: String,
}

/// Start a PKCE S256 OAuth flow for `provider` bound to `session_hash`.
pub(crate) fn start_oauth(
    svc: &DaemonServices,
    rp_origin: &str,
    provider: OAuthProvider,
    session_hash: &str,
) -> std::result::Result<StartOAuthResponse, (StatusCode, String)> {
    let Some(cfg) = provider.lookup_config(&svc.config.server.oauth) else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("OAuth provider `{}` is not configured", provider.as_str()),
        ));
    };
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

    Ok(StartOAuthResponse {
        authorize_url: url.to_string(),
        state,
    })
}

/// Query parameters delivered on `GET /api/v1/oauth/{provider}/callback`.
#[derive(Debug, Default, Deserialize)]
pub struct OAuthCallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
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
    const finResp = await fetch("/api/v1/oauth/" + encodeURIComponent(data.provider) + "/finish", {{
      method: "POST",
      credentials: "same-origin",
      cache: "no-store",
      headers: {{
        "Content-Type": "application/json",
        "X-HC-CSRF": st.csrf_token
      }},
      body: JSON.stringify({{ code: data.code, state: data.state }})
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
}

#[derive(Debug, Serialize)]
pub struct FinishOAuthResponse {
    pub ok: bool,
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
}

/// Complete an OAuth PKCE flow on `POST /api/v1/oauth/{provider}/finish`.
pub(crate) async fn finish_oauth(
    svc: &DaemonServices,
    provider: OAuthProvider,
    session_hash: &str,
    req: FinishOAuthRequest,
) -> std::result::Result<FinishOAuthResponse, (StatusCode, String)> {
    let now_ms = store::unix_timestamp_ms();
    let code = req.code.trim();
    let state = req.state.trim();
    if code.is_empty()
        || state.is_empty()
        || code.len() > MAX_OAUTH_PARAM_LEN
        || state.len() > MAX_OAUTH_PARAM_LEN
        || code.chars().any(char::is_control)
        || state.chars().any(char::is_control)
    {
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

    let Some(cfg) = provider.lookup_config(&svc.config.server.oauth).cloned() else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("OAuth provider `{}` is not configured", provider.as_str()),
        ));
    };

    let pending = match svc.oauth.take(state, provider, session_hash, now_ms) {
        Ok(p) => p,
        Err(OAuthStateError::SessionMismatch) => {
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

    let secret_path = cfg.client_secret_file.clone().ok_or_else(|| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "OAuth client_secret_file not configured".to_string(),
        )
    })?;
    let token_path = cfg.token_file.clone().ok_or_else(|| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "OAuth token_file not configured".to_string(),
        )
    })?;

    let mut client_secret = tokio::task::spawn_blocking(move || read_secret_trimmed(&secret_path))
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to read client secret".to_string(),
            )
        })?
        .map_err(|_| {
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
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to build OAuth HTTP client".to_string(),
            )
        })?;

    let form_params = [
        ("grant_type", "authorization_code"),
        ("code", code),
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
}
