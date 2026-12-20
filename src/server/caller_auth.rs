//! Scoped `Caller`-lane token registry and dedicated Unix-socket HTTP server
//! (`sandbox.caller_socket`) for server-side coding sandboxes.
//!
//! Security invariants:
//! - `SEC-1`: `<api-domain>` remains 100% mandatory mTLS. Sandbox `Caller`-lane
//!   callbacks are served exclusively on `sandbox.caller_socket` (Unix socket,
//!   mode `0660`, symlinks rejected).
//! - `SEC-7`: Tokens are stored strictly as SHA-256 hashes, verified in constant
//!   time, scoped to a single `(session_id, sandbox_id)`, and dispatched under
//!   [`CallerTrust::SandboxCaller`] with a fail-closed request allowlist.
//! - `SEC-10`: Raw tokens and `Authorization` headers are NEVER logged or stored
//!   in `audit_log`.

use std::collections::{HashMap, HashSet};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL};
use axum::http::{HeaderMap, HeaderValue, Request as HttpRequest, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as HyperAutoBuilder;
use hyper_util::service::TowerToHyperService;
use serde::Deserialize;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};
use tower::Service;

use crate::daemon::{self, CallerTrust, DaemonServices};
use crate::protocol::{MAX_REQUEST_LINE, Reply, Request};
use crate::server::auth::{constant_time_eq, generate_secret_token, sha256_hex};
use crate::store::{self, AuditOutcome, NewAuditEvent};

/// Token prefix for sandbox `Caller`-lane bearer tokens (`hc_ct_<32B base64url>`).
pub const CALLER_TOKEN_PREFIX: &str = "hc_ct_";

/// Active grant associated with a sandbox `Caller`-lane bearer token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerTokenGrant {
    pub session_id: String,
    pub sandbox_id: String,
    pub project_slug: Option<String>,
    pub cwd: PathBuf,
    pub expires_at_ms: i64,
}

#[derive(Default)]
struct RegistryInner {
    grants: HashMap<String, CallerTokenGrant>,
    /// Turn IDs issued by each active sandbox `session_id` so `SandboxCaller`
    /// `reply_to` requests can only target turns owned by that exact session (`SEC-7`).
    session_turns: HashMap<String, HashSet<u64>>,
}

impl RegistryInner {
    fn sweep_expired(&mut self, now_ms: i64) {
        self.grants.retain(|_, g| g.expires_at_ms > now_ms);
        let active_sessions: HashSet<&str> = self
            .grants
            .values()
            .map(|g| g.session_id.as_str())
            .collect();
        self.session_turns
            .retain(|sid, _| active_sessions.contains(sid.as_str()));
    }
}

/// In-memory registry of active sandbox `Caller`-lane tokens.
///
/// Stores ONLY the lowercase hex SHA-256 hash of each issued token; raw tokens
/// are returned once at issuance and never retained or logged.
#[derive(Default)]
pub struct CallerTokenRegistry {
    inner: Mutex<RegistryInner>,
}

impl CallerTokenRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Issue a fresh `hc_ct_<32B base64url>` token bound to `grant`, sweeping any expired grants.
    pub fn issue(&self, grant: CallerTokenGrant) -> String {
        let raw = format!("{CALLER_TOKEN_PREFIX}{}", generate_secret_token());
        let hash = sha256_hex(raw.as_bytes());
        let now_ms = store::unix_timestamp_ms();
        if let Ok(mut inner) = self.inner.lock() {
            inner.sweep_expired(now_ms);
            inner.grants.insert(hash, grant);
        }
        raw
    }

    /// Verify `raw_token` in constant time against stored SHA-256 digests and expiry.
    ///
    /// Never logs `raw_token`.
    pub fn verify(&self, raw_token: &str) -> Option<CallerTokenGrant> {
        if !raw_token.starts_with(CALLER_TOKEN_PREFIX)
            || raw_token.len() < CALLER_TOKEN_PREFIX.len() + 16
            || raw_token.len() > 160
        {
            return None;
        }
        let candidate_hash = sha256_hex(raw_token.as_bytes());
        let now_ms = store::unix_timestamp_ms();
        let mut inner = self.inner.lock().ok()?;
        let mut matched_key: Option<String> = None;
        for stored_hash in inner.grants.keys() {
            if constant_time_eq(stored_hash, &candidate_hash) {
                matched_key = Some(stored_hash.clone());
            }
        }
        let key = matched_key?;
        let grant = inner.grants.get(&key)?.clone();
        if grant.expires_at_ms <= now_ms {
            inner.grants.remove(&key);
            inner.sweep_expired(now_ms);
            return None;
        }
        Some(grant)
    }

    /// Record a daemon `turn_id` created by sandbox `session_id` so subsequent
    /// `reply_to` follow-ups from that session are authorized (`SEC-7`).
    pub fn record_turn_id(&self, session_id: &str, turn_id: u64) {
        if turn_id == 0 {
            return;
        }
        if let Ok(mut inner) = self.inner.lock() {
            inner
                .session_turns
                .entry(session_id.to_string())
                .or_default()
                .insert(turn_id);
        }
    }

    /// Return true strictly when `turn_id` was created by `session_id` (`SEC-7`).
    pub fn owns_turn_id(&self, session_id: &str, turn_id: u64) -> bool {
        if turn_id == 0 {
            return false;
        }
        self.inner.lock().ok().is_some_and(|inner| {
            inner
                .session_turns
                .get(session_id)
                .is_some_and(|set| set.contains(&turn_id))
        })
    }

    /// Revoke all tokens and owned turn IDs for `session_id`, returning the token count removed.
    pub fn revoke_for_session(&self, session_id: &str) -> usize {
        let Ok(mut inner) = self.inner.lock() else {
            return 0;
        };
        let before = inner.grants.len();
        inner.grants.retain(|_, g| g.session_id != session_id);
        inner.session_turns.remove(session_id);
        before.saturating_sub(inner.grants.len())
    }

    /// Revoke all tokens and owned turn IDs for `sandbox_id`, returning the token count removed.
    pub fn revoke_for_sandbox(&self, sandbox_id: &str) -> usize {
        let Ok(mut inner) = self.inner.lock() else {
            return 0;
        };
        let before = inner.grants.len();
        let removed_sessions: HashSet<String> = inner
            .grants
            .values()
            .filter(|g| g.sandbox_id == sandbox_id)
            .map(|g| g.session_id.clone())
            .collect();
        inner.grants.retain(|_, g| g.sandbox_id != sandbox_id);
        for sid in removed_sessions {
            let still_has_grant = inner.grants.values().any(|g| g.session_id == sid);
            if !still_has_grant {
                inner.session_turns.remove(&sid);
            }
        }
        before.saturating_sub(inner.grants.len())
    }

    /// Number of currently stored (unexpired) grants.
    pub fn len(&self) -> usize {
        let now_ms = store::unix_timestamp_ms();
        let Ok(mut inner) = self.inner.lock() else {
            return 0;
        };
        inner.sweep_expired(now_ms);
        inner.grants.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone)]
struct CallerSocketState {
    svc: DaemonServices,
}

fn caller_router(state: CallerSocketState) -> Router {
    Router::new()
        .route("/v1/caller/ask", post(caller_ask))
        .route("/v1/caller/status", post(caller_status))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_LINE))
        .layer(middleware::from_fn(caller_security_headers))
        .with_state(state)
}

async fn caller_security_headers(req: HttpRequest<Body>, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn json_error(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(serde_json::json!({ "type": "error", "message": message.into() })),
    )
        .into_response()
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let val = headers.get(AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, rest) = val.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = rest.trim();
    if token.is_empty() { None } else { Some(token) }
}

async fn authenticate_caller_token(
    svc: &DaemonServices,
    headers: &HeaderMap,
) -> std::result::Result<CallerTokenGrant, Response> {
    let Some(token) = extract_bearer_token(headers) else {
        record_token_denied(svc, "missing_bearer_token").await;
        return Err(json_error(
            StatusCode::UNAUTHORIZED,
            "missing or invalid caller bearer token",
        ));
    };
    match svc.caller_tokens.verify(token) {
        Some(grant) => Ok(grant),
        None => {
            record_token_denied(svc, "invalid_or_expired_token").await;
            Err(json_error(
                StatusCode::UNAUTHORIZED,
                "invalid, expired, or revoked caller token",
            ))
        }
    }
}

async fn record_token_denied(svc: &DaemonServices, reason: &str) {
    let _ = svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: store::unix_timestamp_ms(),
            actor: "sandbox_caller".to_string(),
            device_id: None,
            turn_id: None,
            event_type: "sandbox_caller_denied".to_string(),
            summary: format!("sandbox caller authentication denied ({reason})"),
            outcome: AuditOutcome::Denied,
            meta: serde_json::json!({ "reason": reason }),
        })
        .await;
}

async fn run_caller_rpc(
    svc: &DaemonServices,
    request: Request,
    trust: CallerTrust,
    forbidden_on_error: bool,
) -> Response {
    let (tx, mut rx) = mpsc::channel(32);
    let svc_c = svc.clone();
    let task = tokio::spawn(async move {
        daemon::dispatch_request(&svc_c, request, trust, tx).await;
    });
    let mut last_reply: Option<Reply> = None;
    while let Some(reply) = rx.recv().await {
        last_reply = Some(reply);
    }
    let _ = task.await;
    match last_reply {
        Some(Reply::Error { message }) if forbidden_on_error => {
            json_error(StatusCode::FORBIDDEN, message)
        }
        Some(reply) => (StatusCode::OK, Json(reply)).into_response(),
        None => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "daemon produced no reply",
        ),
    }
}

async fn caller_ask(
    State(state): State<CallerSocketState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let grant = match authenticate_caller_token(&state.svc, &headers).await {
        Ok(g) => g,
        Err(r) => return r,
    };
    let mut request = match serde_json::from_slice::<Request>(&body) {
        Ok(req) => req,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid caller request JSON: {e}"),
            );
        }
    };

    let trust = CallerTrust::SandboxCaller {
        session_id: grant.session_id.clone(),
        sandbox_id: grant.sandbox_id.clone(),
        project_slug: grant.project_slug.clone(),
    };

    match &mut request {
        Request::Ask {
            stream,
            wait,
            attachments,
            reply_to,
            ..
        } => {
            if *stream {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "streaming is not supported on /v1/caller/ask",
                );
            }
            let has_path_attachment = attachments.iter().any(|a| !a.path.as_os_str().is_empty());
            let invalid_reply_to = reply_to
                .is_some_and(|tid| !state.svc.caller_tokens.owns_turn_id(&grant.session_id, tid));
            *wait = true;
            run_caller_rpc(
                &state.svc,
                request,
                trust,
                has_path_attachment || invalid_reply_to,
            )
            .await
        }
        // Any non-Ask request still goes through `dispatch_request` under
        // `CallerTrust::SandboxCaller` so the fail-closed allowlist denies it
        // and records `sandbox_caller_denied` in `audit_log`.
        _ => run_caller_rpc(&state.svc, request, trust, true).await,
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CallerStatusBody {
    #[serde(default)]
    id: Option<String>,
}

async fn caller_status(
    State(state): State<CallerSocketState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let grant = match authenticate_caller_token(&state.svc, &headers).await {
        Ok(g) => g,
        Err(r) => return r,
    };

    let trimmed = std::str::from_utf8(&body).map(str::trim).unwrap_or("");
    let request = if trimmed.is_empty() || trimmed == "{}" {
        Request::CodingStatus {
            id: Some(grant.session_id.clone()),
        }
    } else if let Ok(req) = serde_json::from_slice::<Request>(&body) {
        req
    } else if let Ok(parsed) = serde_json::from_slice::<CallerStatusBody>(&body) {
        Request::CodingStatus { id: parsed.id }
    } else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid caller status request JSON",
        );
    };

    let trust = CallerTrust::SandboxCaller {
        session_id: grant.session_id.clone(),
        sandbox_id: grant.sandbox_id.clone(),
        project_slug: grant.project_slug.clone(),
    };
    let is_own_status = matches!(
        &request,
        Request::CodingStatus { id: Some(sid) } if sid == &grant.session_id
    );
    run_caller_rpc(&state.svc, request, trust, !is_own_status).await
}

async fn bind_caller_socket(socket_path: &Path) -> Result<UnixListener> {
    if socket_path.as_os_str().is_empty() || !socket_path.is_absolute() {
        bail!("caller socket path must be absolute");
    }
    if socket_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        bail!("caller socket path must not contain `..`");
    }
    if let Some(parent) = socket_path.parent() {
        if let Ok(meta) = std::fs::symlink_metadata(parent)
            && meta.file_type().is_symlink()
        {
            bail!(
                "refusing symlinked caller socket parent directory {}",
                parent.display()
            );
        }
        if !parent.exists() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o750)
                .create(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o750))
            .with_context(|| format!("setting 0750 on {}", parent.display()))?;
    }
    match std::fs::symlink_metadata(socket_path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            bail!(
                "refusing to bind caller socket over symlink {}",
                socket_path.display()
            );
        }
        Ok(meta) if meta.file_type().is_socket() => {
            if UnixStream::connect(socket_path).await.is_ok() {
                bail!(
                    "another caller socket server is already listening on {}",
                    socket_path.display()
                );
            }
            std::fs::remove_file(socket_path).with_context(|| {
                format!("removing stale caller socket {}", socket_path.display())
            })?;
        }
        Ok(_) => {
            bail!(
                "{} exists and is not a socket; refusing to replace it",
                socket_path.display()
            );
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("checking {}", socket_path.display())),
    }
    let listener = UnixListener::bind(socket_path)
        .with_context(|| format!("binding caller socket {}", socket_path.display()))?;
    std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o660))
        .with_context(|| format!("setting 0660 on {}", socket_path.display()))?;
    Ok(listener)
}

/// Bind and serve the dedicated sandbox `Caller`-lane HTTP-over-Unix-socket server
/// (`POST /v1/caller/ask`, `POST /v1/caller/status`) until `shutdown` fires.
pub(crate) async fn spawn_caller_socket_server(
    socket_path: PathBuf,
    svc: DaemonServices,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(PathBuf, tokio::task::JoinHandle<()>)> {
    let listener = bind_caller_socket(&socket_path).await?;
    let router = caller_router(CallerSocketState { svc });
    let bound_path = socket_path.clone();

    tracing::info!(
        socket = %bound_path.display(),
        "sandbox caller socket server listening (HTTP over Unix socket)"
    );

    let task = tokio::spawn(async move {
        let mut conns = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (stream, _) = match accepted {
                        Ok(pair) => pair,
                        Err(e) => {
                            tracing::warn!("caller socket accept failed: {e}");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            continue;
                        }
                    };
                    let router_c = router.clone();
                    conns.spawn(async move {
                        let service = tower::service_fn(
                            move |req: axum::http::Request<hyper::body::Incoming>| {
                                let req = req.map(Body::new);
                                let mut r = router_c.clone();
                                async move { r.call(req).await }
                            },
                        );
                        let hyper_svc = TowerToHyperService::new(service);
                        let io = TokioIo::new(stream);
                        let builder = HyperAutoBuilder::new(TokioExecutor::new());
                        if let Err(e) = builder.serve_connection(io, hyper_svc).await {
                            tracing::debug!("caller socket connection ended: {e}");
                        }
                    });
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                Some(_) = conns.join_next(), if !conns.is_empty() => {}
            }
        }
        drop(listener);
        let _ = std::fs::remove_file(&socket_path);
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while conns.join_next().await.is_some() {}
        })
        .await;
    });

    Ok((bound_path, task))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caller_token_registry_issue_verify_expire_and_revoke() {
        let reg = CallerTokenRegistry::new();
        assert!(reg.is_empty());

        let now = store::unix_timestamp_ms();
        let grant = CallerTokenGrant {
            session_id: "sess-1".to_string(),
            sandbox_id: "sb-1".to_string(),
            project_slug: Some("demo".to_string()),
            cwd: PathBuf::from("/workspace"),
            expires_at_ms: now + 60_000,
        };
        let tok = reg.issue(grant.clone());
        assert!(tok.starts_with(CALLER_TOKEN_PREFIX));
        assert_eq!(reg.len(), 1);
        assert_eq!(reg.verify(&tok), Some(grant.clone()));
        assert_eq!(reg.verify("hc_ct_wrong_token_value_1234567890"), None);
        assert_eq!(reg.verify("not-prefixed"), None);

        // Stored map keys must be SHA-256 digests, never raw tokens.
        {
            let inner = reg.inner.lock().unwrap();
            assert!(!inner.grants.contains_key(&tok));
            assert!(inner.grants.contains_key(&sha256_hex(tok.as_bytes())));
        }

        // Owned turn ID tracking is scoped strictly per session and cleaned up on revoke.
        reg.record_turn_id("sess-1", 42);
        assert!(reg.owns_turn_id("sess-1", 42));
        assert!(!reg.owns_turn_id("sess-1", 43));
        assert!(!reg.owns_turn_id("sess-2", 42));
        assert!(!reg.owns_turn_id("sess-1", 0));

        // Expired token is rejected and swept on subsequent issue().
        let expired = reg.issue(CallerTokenGrant {
            session_id: "sess-exp".to_string(),
            sandbox_id: "sb-exp".to_string(),
            project_slug: None,
            cwd: PathBuf::from("/workspace"),
            expires_at_ms: now - 1,
        });
        reg.record_turn_id("sess-exp", 99);
        let _fresh_triggers_sweep = reg.issue(CallerTokenGrant {
            session_id: "sess-fresh".to_string(),
            sandbox_id: "sb-fresh".to_string(),
            project_slug: None,
            cwd: PathBuf::from("/workspace"),
            expires_at_ms: now + 60_000,
        });
        assert_eq!(reg.verify(&expired), None);
        assert!(!reg.owns_turn_id("sess-exp", 99));
        assert_eq!(reg.revoke_for_session("sess-fresh"), 1);

        // Revoke by session removes both token and owned turn IDs.
        assert_eq!(reg.revoke_for_session("sess-1"), 1);
        assert_eq!(reg.verify(&tok), None);
        assert!(!reg.owns_turn_id("sess-1", 42));
        assert!(reg.is_empty());

        // Revoke by sandbox removes both token and owned turn IDs.
        let tok2 = reg.issue(CallerTokenGrant {
            session_id: "sess-2".to_string(),
            sandbox_id: "sb-2".to_string(),
            project_slug: None,
            cwd: PathBuf::from("/workspace"),
            expires_at_ms: now + 60_000,
        });
        reg.record_turn_id("sess-2", 77);
        assert!(reg.verify(&tok2).is_some());
        assert!(reg.owns_turn_id("sess-2", 77));
        assert_eq!(reg.revoke_for_sandbox("sb-2"), 1);
        assert_eq!(reg.verify(&tok2), None);
        assert!(!reg.owns_turn_id("sess-2", 77));
    }
}
