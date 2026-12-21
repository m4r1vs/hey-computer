//! Axum HTTP/WSS routers for the mandatory-mTLS API listener and the
//! Passkey-gated dashboard listener.

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State, WebSocketUpgrade};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, Request as HttpRequest, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use futures_util::stream;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use uuid::Uuid;
use webauthn_rs::prelude::{PublicKeyCredential, RegisterPublicKeyCredential};

use crate::bridge::protocol::Platform;
use crate::daemon::{self, CallerTrust, DaemonServices};
use crate::protocol::{MAX_REQUEST_LINE, Reply, Request};
use crate::server::auth::{
    self, AuthenticatedDevice, PeerClientCertDer, PendingChallenge, RateLimiter, WebAuthnState,
};
use crate::server::ca::PrivateCa;
use crate::server::oauth::{
    FinishGoogleWorkspaceOAuthRequest, FinishOAuthRequest, OAuthCallbackQuery, OAuthProvider,
    StartGoogleWorkspaceOAuthRequest,
};
use crate::server::push::PushPayload;
use crate::server::{assets, oauth, pairing, pty_ws, push, ws};
use crate::store::{
    self, AuditOutcome, DeviceRole, NewAuditEvent, NewDevice, NewEnrollmentToken,
    WebAuthnCredentialRecord, WebPushSubscription, WebSessionRecord,
};

/// Shared state mounted on the mTLS API router.
#[derive(Clone)]
pub struct ApiState {
    pub(crate) svc: DaemonServices,
    pub ca: Arc<PrivateCa>,
}

/// Shared state mounted on the Passkey-gated dashboard router.
#[derive(Clone)]
pub struct DashboardState {
    pub(crate) svc: DaemonServices,
    pub ca: Arc<PrivateCa>,
    pub webauthn: Arc<WebAuthnState>,
    pub rate_limiter: Arc<RateLimiter>,
}

/// Build the mandatory-mTLS API router.
pub fn api_router(state: ApiState) -> Router {
    Router::new()
        .route("/v1/rpc", post(api_rpc))
        .route("/v1/rpc/ndjson", post(api_rpc_ndjson))
        .route("/v1/ws", get(api_ws))
        .route("/v1/coding/{id}/pty", get(api_coding_pty))
        .route("/v1/cert/renew", post(api_cert_renew))
        .route("/v1/whoami", get(api_whoami))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_LINE))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

/// Build the Passkey-gated dashboard router.
pub fn dashboard_router(state: DashboardState) -> Router {
    Router::new()
        .route("/api/v1/enroll", post(dashboard_enroll))
        .route("/api/v1/auth/status", get(auth_status))
        .route("/api/v1/auth/register/start", post(auth_register_start))
        .route("/api/v1/auth/register/finish", post(auth_register_finish))
        .route("/api/v1/auth/login/start", post(auth_login_start))
        .route("/api/v1/auth/login/finish", post(auth_login_finish))
        .route("/api/v1/auth/step-up/start", post(auth_step_up_start))
        .route("/api/v1/auth/step-up/finish", post(auth_step_up_finish))
        .route("/api/v1/auth/logout", post(auth_logout))
        .route("/api/v1/rpc", post(dashboard_rpc))
        .route("/api/v1/rpc/ndjson", post(dashboard_rpc_ndjson))
        .route("/api/v1/ws", get(dashboard_ws))
        .route("/api/v1/coding/{id}/pty", get(dashboard_coding_pty))
        .route("/api/v1/devices", get(dashboard_devices))
        .route(
            "/api/v1/devices/enroll-token",
            post(dashboard_create_enroll_token),
        )
        .route("/api/v1/devices/{id}/revoke", post(dashboard_revoke_device))
        .route("/api/v1/audit", get(dashboard_audit))
        .route(
            "/api/v1/integrations/health",
            get(dashboard_integrations_health),
        )
        .route(
            "/api/v1/integrations/agy/login/start",
            post(dashboard_agy_login_start),
        )
        .route(
            "/api/v1/integrations/agy/login/finish",
            post(dashboard_agy_login_finish),
        )
        .route(
            "/api/v1/integrations/agy/login/cancel",
            post(dashboard_agy_login_cancel),
        )
        .route(
            "/api/v1/integrations/claude/token",
            post(dashboard_claude_token),
        )
        .route(
            "/api/v1/integrations/{platform}/pair/start",
            post(dashboard_pair_start),
        )
        .route(
            "/api/v1/integrations/{platform}/pair/stream",
            get(dashboard_pair_stream),
        )
        .route(
            "/api/v1/integrations/{platform}/pair/cancel",
            post(dashboard_pair_cancel),
        )
        .route(
            "/api/v1/integrations/google-workspace/oauth/start",
            post(dashboard_google_workspace_oauth_start),
        )
        .route(
            "/api/v1/integrations/google-workspace/oauth/finish",
            post(dashboard_google_workspace_oauth_finish),
        )
        .route(
            "/api/v1/integrations/spotify/credentials",
            post(dashboard_spotify_credentials),
        )
        .route(
            "/api/v1/integrations/tablet/pair-code",
            post(dashboard_tablet_pair_code),
        )
        .route(
            "/api/v1/integrations/tablet/register",
            post(dashboard_tablet_register),
        )
        .route(
            "/api/v1/integrations/vpn-gitlab/login/start",
            post(dashboard_vpn_gitlab_login_start),
        )
        .route(
            "/api/v1/oauth/{provider}/start",
            post(dashboard_oauth_start),
        )
        .route(
            "/api/v1/oauth/{provider}/callback",
            get(dashboard_oauth_callback),
        )
        .route(
            "/api/v1/oauth/{provider}/finish",
            post(dashboard_oauth_finish),
        )
        .route("/api/v1/push/vapid-key", get(dashboard_push_vapid_key))
        .route(
            "/api/v1/push/subscribe",
            post(dashboard_push_subscribe).delete(dashboard_push_unsubscribe),
        )
        .route("/api/v1/push/test", post(dashboard_push_test))
        .fallback(assets::serve_dashboard_asset)
        .layer(DefaultBodyLimit::max(MAX_REQUEST_LINE))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

/// Resolve the client IP used by [`RateLimiter`].
///
/// Honors proxy forwarding headers ONLY when `trust_proxy` is enabled AND the
/// direct TCP peer `connect_ip` is loopback:
/// 1. If any `X-Forwarded-For` header is present, inspects the LAST header
///    value and extracts strictly its rightmost comma-separated token as an
///    `IpAddr` (never walking left past loopback or malformed entries).
/// 2. Only when no `X-Forwarded-For` header is present, accepts `X-Real-IP`
///    strictly if there is a single unambiguous valid `IpAddr` value.
///
/// Otherwise falls back to `connect_ip`.
pub fn client_rate_limit_ip(connect_ip: IpAddr, headers: &HeaderMap, trust_proxy: bool) -> IpAddr {
    if !trust_proxy || !connect_ip.is_loopback() {
        return connect_ip;
    }
    let mut xff_iter = headers.get_all("x-forwarded-for").iter();
    if let Some(first_xff) = xff_iter.next() {
        let last_xff = xff_iter.next_back().unwrap_or(first_xff);
        if let Some(rightmost_bytes) = last_xff.as_bytes().rsplit(|&b| b == b',').next()
            && let Ok(rightmost) = std::str::from_utf8(rightmost_bytes)
            && let Ok(ip) = rightmost.trim().parse::<IpAddr>()
        {
            return ip;
        }
        return connect_ip;
    }
    let mut real_ip_iter = headers.get_all("x-real-ip").iter();
    if let Some(first) = real_ip_iter.next()
        && real_ip_iter.next().is_none()
        && let Ok(raw) = first.to_str()
        && let Ok(ip) = raw.trim().parse::<IpAddr>()
    {
        return ip;
    }
    connect_ip
}

async fn security_headers(req: HttpRequest<Body>, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers
        .entry(CACHE_CONTROL)
        .or_insert_with(|| HeaderValue::from_static("no-store"));
    resp
}

fn json_error(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(serde_json::json!({ "type": "error", "message": message.into() })),
    )
        .into_response()
}

fn is_streaming_http_rejected(req: &Request) -> bool {
    matches!(
        req,
        Request::Ask { stream: true, .. }
            | Request::Attach { .. }
            | Request::ReadAloud { .. }
            | Request::NotifyHold { .. }
    )
}

async fn run_single_rpc(svc: &DaemonServices, request: Request, trust: CallerTrust) -> Response {
    if is_streaming_http_rejected(&request) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "streaming request requires /rpc/ndjson or WebSocket",
        );
    }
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
        Some(reply) => (StatusCode::OK, Json(reply)).into_response(),
        None => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "daemon produced no reply",
        ),
    }
}

fn run_ndjson_rpc(svc: DaemonServices, request: Request, trust: CallerTrust) -> Response {
    let (tx, rx) = mpsc::channel(32);
    tokio::spawn(async move {
        daemon::dispatch_request(&svc, request, trust, tx).await;
    });
    let body_stream = stream::unfold(rx, |mut rx| async move {
        let reply = rx.recv().await?;
        let mut line = serde_json::to_string(&reply).ok()?;
        line.push('\n');
        Some((Ok::<_, std::io::Error>(line), rx))
    });
    let mut resp = Response::new(Body::from_stream(body_stream));
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson"),
    );
    resp
}

async fn require_mtls(
    state: &ApiState,
    headers: &HeaderMap,
    peer_cert: Option<&PeerClientCertDer>,
) -> std::result::Result<AuthenticatedDevice, Response> {
    auth::authenticate_mtls_request(
        &state.ca,
        &state.svc.config.server,
        &state.svc.state_dir,
        &state.svc.store,
        headers,
        peer_cert,
    )
    .await
    .map_err(|status| json_error(status, "mTLS authentication failed"))
}

async fn api_rpc(
    State(state): State<ApiState>,
    headers: HeaderMap,
    peer_cert: Option<Extension<PeerClientCertDer>>,
    body: axum::body::Bytes,
) -> Response {
    let dev = match require_mtls(&state, &headers, peer_cert.as_ref().map(|e| &e.0)).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let request = match serde_json::from_slice::<Request>(&body) {
        Ok(req) => req,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid request JSON: {e}"),
            );
        }
    };
    run_single_rpc(&state.svc, request, CallerTrust::MtlsDevice(dev)).await
}

async fn api_rpc_ndjson(
    State(state): State<ApiState>,
    headers: HeaderMap,
    peer_cert: Option<Extension<PeerClientCertDer>>,
    body: axum::body::Bytes,
) -> Response {
    let dev = match require_mtls(&state, &headers, peer_cert.as_ref().map(|e| &e.0)).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let request = match serde_json::from_slice::<Request>(&body) {
        Ok(req) => req,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid request JSON: {e}"),
            );
        }
    };
    run_ndjson_rpc(state.svc, request, CallerTrust::MtlsDevice(dev))
}

async fn api_ws(
    State(state): State<ApiState>,
    headers: HeaderMap,
    peer_cert: Option<Extension<PeerClientCertDer>>,
    ws_upgrade: WebSocketUpgrade,
) -> Response {
    let dev = match require_mtls(&state, &headers, peer_cert.as_ref().map(|e| &e.0)).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let svc = state.svc.clone();
    ws_upgrade
        .max_message_size(MAX_REQUEST_LINE)
        .on_upgrade(move |socket| ws::handle_socket(socket, svc, CallerTrust::MtlsDevice(dev)))
}

#[derive(Debug, Deserialize)]
struct PtyQuery {
    #[serde(default)]
    cols: Option<u16>,
    #[serde(default)]
    rows: Option<u16>,
}

async fn api_coding_pty(
    State(state): State<ApiState>,
    headers: HeaderMap,
    peer_cert: Option<Extension<PeerClientCertDer>>,
    Path(id): Path<String>,
    Query(query): Query<PtyQuery>,
    ws_upgrade: WebSocketUpgrade,
) -> Response {
    let dev = match require_mtls(&state, &headers, peer_cert.as_ref().map(|e| &e.0)).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    if let Err(e) = crate::coding::validate_managed_session_id(&id) {
        return json_error(StatusCode::BAD_REQUEST, format!("{e:#}"));
    }
    let Some(backend) = state.svc.pty_backend.as_ref() else {
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "coding PTY backend is not configured",
        );
    };
    let (cols, rows) =
        crate::coding::pty::clamp_pty_size(query.cols.unwrap_or(80), query.rows.unwrap_or(24));
    let reservation = match backend.reserve_pty(&id).await {
        Ok(res) => res,
        Err(err) => return json_error(err.status_code(), err.message),
    };
    let backend_c = Arc::clone(backend);
    let svc = state.svc.clone();
    let device_id = dev.id;
    ws_upgrade
        .max_message_size(pty_ws::MAX_PTY_FRAME_BYTES * 2)
        .on_upgrade(move |socket| {
            pty_ws::handle_reserved_pty_socket(
                socket,
                backend_c,
                reservation,
                id,
                svc,
                "mtls",
                Some(device_id),
                None,
                cols,
                rows,
            )
        })
}

async fn api_whoami(
    State(state): State<ApiState>,
    headers: HeaderMap,
    peer_cert: Option<Extension<PeerClientCertDer>>,
) -> Response {
    let dev = match require_mtls(&state, &headers, peer_cert.as_ref().map(|e| &e.0)).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let sd = state.svc.state_dir.clone();
    let id = dev.id;
    match tokio::task::spawn_blocking(move || store::get_device(&sd, &id)).await {
        Ok(Ok(Some(rec))) => (StatusCode::OK, Json(rec)).into_response(),
        Ok(Ok(None)) => json_error(StatusCode::NOT_FOUND, "device not found"),
        _ => json_error(StatusCode::INTERNAL_SERVER_ERROR, "device lookup failed"),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CertRenewRequest {
    csr_pem: String,
}

#[derive(Debug, Serialize)]
struct EnrollResponse {
    device_id: String,
    cert_pem: String,
    ca_cert_pem: String,
    ca_fingerprint: String,
    expires_at_ms: i64,
}

async fn api_cert_renew(
    State(state): State<ApiState>,
    headers: HeaderMap,
    peer_cert: Option<Extension<PeerClientCertDer>>,
    raw_body: axum::body::Bytes,
) -> Response {
    let dev = match require_mtls(&state, &headers, peer_cert.as_ref().map(|e| &e.0)).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let body = match serde_json::from_slice::<CertRenewRequest>(&raw_body) {
        Ok(b) => b,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid request JSON: {e}"),
            );
        }
    };
    let signed = match state.ca.sign_client_csr(
        &body.csr_pem,
        &dev.id,
        dev.role,
        state.svc.config.server.cert_validity_days,
    ) {
        Ok(s) => s,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, format!("invalid CSR: {e:#}")),
    };
    let now_ms = store::unix_timestamp_ms();
    if let Err(e) = state
        .svc
        .store
        .upsert_device(NewDevice {
            id: dev.id.clone(),
            name: dev.name,
            role: dev.role,
            platform: dev.platform,
            cert_serial: Some(signed.serial_hex),
            cert_fingerprint: Some(signed.fingerprint_sha256),
            capabilities: dev.capabilities,
            created_at: now_ms,
        })
        .await
    {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to persist renewed cert: {e:#}"),
        );
    }
    let _ = state
        .svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: now_ms,
            actor: "mtls".to_string(),
            device_id: Some(dev.id.clone()),
            turn_id: None,
            event_type: "cert_renew".to_string(),
            summary: "client certificate renewed".to_string(),
            outcome: AuditOutcome::Ok,
            meta: serde_json::json!({ "expires_at_ms": signed.expires_at_ms }),
        })
        .await;
    (
        StatusCode::OK,
        Json(EnrollResponse {
            device_id: dev.id,
            cert_pem: signed.cert_pem,
            ca_cert_pem: state.ca.ca_cert_pem().to_string(),
            ca_fingerprint: state.ca.ca_fingerprint().to_string(),
            expires_at_ms: signed.expires_at_ms,
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EnrollRequest {
    token: String,
    csr_pem: String,
    #[serde(default)]
    platform: String,
}

async fn dashboard_enroll(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<EnrollRequest>,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let raw_token = body.token.trim();
    if raw_token.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "enrollment token is required");
    }
    let token_hash = auth::sha256_hex(raw_token.as_bytes());
    let device_id = format!("dev-{}", Uuid::new_v4().simple());
    let now_ms = store::unix_timestamp_ms();
    let claimed = match state
        .svc
        .store
        .claim_enrollment_token(token_hash, device_id.clone(), now_ms)
        .await
    {
        Ok(Some(rec)) => rec,
        Ok(None) => {
            let _ = state
                .svc
                .store
                .append_audit_event(NewAuditEvent {
                    created_at: now_ms,
                    actor: "enroll".to_string(),
                    device_id: None,
                    turn_id: None,
                    event_type: "device_enroll".to_string(),
                    summary: "invalid or expired enrollment token".to_string(),
                    outcome: AuditOutcome::Denied,
                    meta: serde_json::json!({}),
                })
                .await;
            return json_error(
                StatusCode::UNAUTHORIZED,
                "invalid or expired enrollment token",
            );
        }
        Err(e) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("enrollment claim failed: {e:#}"),
            );
        }
    };
    if claimed.role == DeviceRole::Web {
        return json_error(
            StatusCode::BAD_REQUEST,
            "passkey bootstrap tokens cannot enroll mTLS devices",
        );
    }
    let signed = match state.ca.sign_client_csr(
        &body.csr_pem,
        &device_id,
        claimed.role,
        state.svc.config.server.cert_validity_days,
    ) {
        Ok(s) => s,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, format!("invalid CSR: {e:#}")),
    };
    let platform = body.platform.trim().chars().take(32).collect::<String>();
    if let Err(e) = state
        .svc
        .store
        .upsert_device(NewDevice {
            id: device_id.clone(),
            name: claimed.device_name.clone(),
            role: claimed.role,
            platform,
            cert_serial: Some(signed.serial_hex),
            cert_fingerprint: Some(signed.fingerprint_sha256),
            capabilities: claimed.capabilities,
            created_at: now_ms,
        })
        .await
    {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to persist device: {e:#}"),
        );
    }
    let _ = state
        .svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: now_ms,
            actor: "enroll".to_string(),
            device_id: Some(device_id.clone()),
            turn_id: None,
            event_type: "device_enroll".to_string(),
            summary: format!("enrolled {}", claimed.device_name),
            outcome: AuditOutcome::Ok,
            meta: serde_json::json!({ "role": claimed.role.as_str() }),
        })
        .await;
    (
        StatusCode::OK,
        Json(EnrollResponse {
            device_id,
            cert_pem: signed.cert_pem,
            ca_cert_pem: state.ca.ca_cert_pem().to_string(),
            ca_fingerprint: state.ca.ca_fingerprint().to_string(),
            expires_at_ms: signed.expires_at_ms,
        }),
    )
        .into_response()
}

async fn require_web_session(
    state: &DashboardState,
    headers: &HeaderMap,
) -> std::result::Result<(String, WebSessionRecord), Response> {
    auth::authenticate_web_session(
        &state.svc.state_dir,
        headers,
        state.svc.config.server.cookie_secure,
    )
    .await
    .ok_or_else(|| json_error(StatusCode::UNAUTHORIZED, "authentication required"))
}

fn require_origin_and_csrf(
    state: &DashboardState,
    headers: &HeaderMap,
    raw_session_token: &str,
) -> std::result::Result<(), Response> {
    if !auth::verify_origin_header(headers, &state.webauthn.rp_origin) {
        return Err(json_error(StatusCode::FORBIDDEN, "invalid request origin"));
    }
    if !auth::verify_csrf_header(headers, raw_session_token) {
        return Err(json_error(StatusCode::FORBIDDEN, "invalid CSRF token"));
    }
    Ok(())
}

fn require_step_up(session: &WebSessionRecord) -> std::result::Result<(), Response> {
    let now_ms = store::unix_timestamp_ms();
    if session.step_up_until <= now_ms {
        return Err(json_error(
            StatusCode::FORBIDDEN,
            "fresh passkey step-up verification required",
        ));
    }
    Ok(())
}

#[derive(Debug, Serialize)]
struct AuthStatusResponse {
    passkey_registered: bool,
    authenticated: bool,
    step_up_active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    step_up_until_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    csrf_token: Option<String>,
    rp_id: String,
}

async fn auth_status(State(state): State<DashboardState>, headers: HeaderMap) -> Response {
    let sd = state.svc.state_dir.clone();
    let passkey_registered = tokio::task::spawn_blocking(move || {
        store::list_webauthn_credentials(&sd).map(|v| !v.is_empty())
    })
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(false);

    let now_ms = store::unix_timestamp_ms();
    let (authenticated, step_up_active, step_up_until_ms, csrf_token) =
        match auth::authenticate_web_session(
            &state.svc.state_dir,
            &headers,
            state.svc.config.server.cookie_secure,
        )
        .await
        {
            Some((raw, sess)) => (
                true,
                sess.step_up_until > now_ms,
                Some(sess.step_up_until),
                Some(auth::csrf_token_for_session(&raw)),
            ),
            None => (false, false, None, None),
        };

    (
        StatusCode::OK,
        Json(AuthStatusResponse {
            passkey_registered,
            authenticated,
            step_up_active,
            step_up_until_ms,
            csrf_token,
            rp_id: state.webauthn.rp_id.clone(),
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegisterStartRequest {
    #[serde(default)]
    bootstrap_token: Option<String>,
    #[serde(default)]
    label: Option<String>,
}

async fn auth_register_start(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<RegisterStartRequest>,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }

    let (label, bootstrap_token_hash, session_hash) = if let Some(raw_tok) = body
        .bootstrap_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let token_hash = auth::sha256_hex(raw_tok.as_bytes());
        let sd = state.svc.state_dir.clone();
        let now_ms = store::unix_timestamp_ms();
        let valid_label = match tokio::task::spawn_blocking(move || {
            store::peek_valid_web_bootstrap_token(&sd, &token_hash, now_ms)
        })
        .await
        {
            Ok(Ok(Some(rec))) => rec.device_name,
            _ => {
                return json_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid or expired passkey bootstrap token",
                );
            }
        };
        let label = body
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&valid_label)
            .chars()
            .take(64)
            .collect::<String>();
        (label, Some(auth::sha256_hex(raw_tok.as_bytes())), None)
    } else {
        let (raw_sess, sess) = match require_web_session(&state, &headers).await {
            Ok(pair) => pair,
            Err(r) => return r,
        };
        if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
            return r;
        }
        if let Err(r) = require_step_up(&sess) {
            return r;
        }
        let label = body
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Passkey")
            .chars()
            .take(64)
            .collect::<String>();
        (label, None, Some(sess.session_hash))
    };

    let sd = state.svc.state_dir.clone();
    let existing =
        match tokio::task::spawn_blocking(move || WebAuthnState::load_passkeys(&sd)).await {
            Ok(Ok(pks)) => pks,
            _ => return json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to load passkeys"),
        };
    let exclude_ids: Vec<_> = existing
        .iter()
        .map(|(_, pk)| pk.cred_id().clone())
        .collect();
    let exclude = if exclude_ids.is_empty() {
        None
    } else {
        Some(exclude_ids)
    };

    let user_id = Uuid::new_v4();
    let (ccr, reg_state) = match state
        .webauthn
        .webauthn
        .start_passkey_registration(user_id, "owner", "Owner", exclude)
    {
        Ok(pair) => pair,
        Err(e) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to start passkey registration: {e}"),
            );
        }
    };
    let challenge_id = state.webauthn.insert_challenge(PendingChallenge::Register {
        state: reg_state,
        label,
        bootstrap_token_hash,
        session_hash,
        expires_at_ms: WebAuthnState::challenge_expiry_ms(),
    });
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "challenge_id": challenge_id,
            "options": ccr,
        })),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegisterFinishRequest {
    challenge_id: String,
    credential: RegisterPublicKeyCredential,
}

async fn auth_register_finish(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<RegisterFinishRequest>,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let Some(PendingChallenge::Register {
        state: reg_state,
        label,
        bootstrap_token_hash,
        session_hash,
        ..
    }) = state.webauthn.take_challenge(body.challenge_id.trim())
    else {
        return json_error(StatusCode::BAD_REQUEST, "invalid or expired challenge");
    };
    if bootstrap_token_hash.is_none() {
        let (raw_sess, sess) = match require_web_session(&state, &headers).await {
            Ok(pair) => pair,
            Err(r) => return r,
        };
        if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
            return r;
        }
        if let Err(r) = require_step_up(&sess) {
            return r;
        }
        let matches = session_hash
            .as_deref()
            .is_some_and(|expected| auth::constant_time_eq(expected, &sess.session_hash));
        if !matches {
            return json_error(
                StatusCode::FORBIDDEN,
                "registration challenge session mismatch",
            );
        }
    }
    let passkey = match state
        .webauthn
        .webauthn
        .finish_passkey_registration(&body.credential, &reg_state)
    {
        Ok(pk) => pk,
        Err(e) => {
            return json_error(
                StatusCode::UNAUTHORIZED,
                format!("passkey registration failed: {e}"),
            );
        }
    };
    let cred_id = auth::sha256_hex(passkey.cred_id().as_slice());
    let now_ms = store::unix_timestamp_ms();
    if let Some(tok_hash) = bootstrap_token_hash {
        match state
            .svc
            .store
            .claim_enrollment_token(tok_hash, cred_id.clone(), now_ms)
            .await
        {
            Ok(Some(_)) => {}
            Ok(None) => {
                return json_error(
                    StatusCode::UNAUTHORIZED,
                    "passkey bootstrap token already used or expired",
                );
            }
            Err(e) => {
                return json_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("failed to consume bootstrap token: {e:#}"),
                );
            }
        }
    }
    let cred_json = match serde_json::to_string(&passkey) {
        Ok(j) => j,
        Err(e) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to serialize passkey: {e}"),
            );
        }
    };
    if let Err(e) = state
        .svc
        .store
        .save_webauthn_credential(WebAuthnCredentialRecord {
            credential_id: cred_id.clone(),
            label: label.clone(),
            credential_json: cred_json,
            created_at: now_ms,
            last_used_at: None,
        })
        .await
    {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to save passkey: {e:#}"),
        );
    }
    let _ = state
        .svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: now_ms,
            actor: "webauthn".to_string(),
            device_id: None,
            turn_id: None,
            event_type: "passkey_register".to_string(),
            summary: format!("registered passkey {label}"),
            outcome: AuditOutcome::Ok,
            meta: serde_json::json!({ "credential_id": cred_id }),
        })
        .await;
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "credential_id": cred_id, "label": label })),
    )
        .into_response()
}

async fn auth_login_start(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let sd = state.svc.state_dir.clone();
    let passkeys: Vec<_> =
        match tokio::task::spawn_blocking(move || WebAuthnState::load_passkeys(&sd)).await {
            Ok(Ok(pks)) => pks.into_iter().map(|(_, pk)| pk).collect(),
            _ => return json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to load passkeys"),
        };
    if passkeys.is_empty() {
        return json_error(StatusCode::NOT_FOUND, "no passkeys registered");
    }
    let (rcr, auth_state) = match state
        .webauthn
        .webauthn
        .start_passkey_authentication(&passkeys)
    {
        Ok(pair) => pair,
        Err(e) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to start passkey login: {e}"),
            );
        }
    };
    let challenge_id = state.webauthn.insert_challenge(PendingChallenge::Login {
        state: auth_state,
        expires_at_ms: WebAuthnState::challenge_expiry_ms(),
    });
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "challenge_id": challenge_id,
            "options": rcr,
        })),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AuthFinishRequest {
    challenge_id: String,
    credential: PublicKeyCredential,
}

async fn auth_login_finish(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<AuthFinishRequest>,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let Some(PendingChallenge::Login {
        state: auth_state, ..
    }) = state.webauthn.take_challenge(body.challenge_id.trim())
    else {
        return json_error(StatusCode::BAD_REQUEST, "invalid or expired challenge");
    };
    let auth_result = match state
        .webauthn
        .webauthn
        .finish_passkey_authentication(&body.credential, &auth_state)
    {
        Ok(res) => res,
        Err(e) => {
            return json_error(
                StatusCode::UNAUTHORIZED,
                format!("passkey verification failed: {e}"),
            );
        }
    };
    let cred_id = auth::sha256_hex(auth_result.cred_id().as_slice());
    let now_ms = store::unix_timestamp_ms();
    update_passkey_counter(&state, &cred_id, &auth_result, now_ms).await;

    let raw_session = auth::generate_secret_token();
    let session_hash = auth::sha256_hex(raw_session.as_bytes());
    let ttl_secs = state.svc.config.server.session_ttl_secs;
    let step_up_secs = state.svc.config.server.step_up_ttl_secs;
    let expires_at = now_ms.saturating_add((ttl_secs as i64).saturating_mul(1000));
    let step_up_until = now_ms.saturating_add((step_up_secs as i64).saturating_mul(1000));

    if let Err(e) = state
        .svc
        .store
        .create_web_session(WebSessionRecord {
            session_hash,
            credential_id: cred_id.clone(),
            created_at: now_ms,
            expires_at,
            step_up_until,
            revoked_at: None,
        })
        .await
    {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to create session: {e:#}"),
        );
    }
    let _ = state
        .svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: now_ms,
            actor: "webauthn".to_string(),
            device_id: None,
            turn_id: None,
            event_type: "web_login".to_string(),
            summary: "dashboard passkey login".to_string(),
            outcome: AuditOutcome::Ok,
            meta: serde_json::json!({ "credential_id": cred_id }),
        })
        .await;

    let csrf_token = auth::csrf_token_for_session(&raw_session);
    let mut resp = (
        StatusCode::OK,
        Json(serde_json::json!({
            "authenticated": true,
            "step_up_active": true,
            "csrf_token": csrf_token,
            "expires_at_ms": expires_at,
            "step_up_until_ms": step_up_until,
        })),
    )
        .into_response();
    auth::insert_set_cookie(
        resp.headers_mut(),
        auth::build_session_cookie(
            &raw_session,
            ttl_secs,
            state.svc.config.server.cookie_secure,
        ),
    );
    resp
}

async fn auth_step_up_start(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    let sd = state.svc.state_dir.clone();
    let passkeys: Vec<_> =
        match tokio::task::spawn_blocking(move || WebAuthnState::load_passkeys(&sd)).await {
            Ok(Ok(pks)) => pks.into_iter().map(|(_, pk)| pk).collect(),
            _ => return json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to load passkeys"),
        };
    if passkeys.is_empty() {
        return json_error(StatusCode::NOT_FOUND, "no passkeys registered");
    }
    let (rcr, auth_state) = match state
        .webauthn
        .webauthn
        .start_passkey_authentication(&passkeys)
    {
        Ok(pair) => pair,
        Err(e) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to start step-up: {e}"),
            );
        }
    };
    let challenge_id = state.webauthn.insert_challenge(PendingChallenge::StepUp {
        state: auth_state,
        session_hash: sess.session_hash,
        expires_at_ms: WebAuthnState::challenge_expiry_ms(),
    });
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "challenge_id": challenge_id,
            "options": rcr,
        })),
    )
        .into_response()
}

async fn auth_step_up_finish(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<AuthFinishRequest>,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    let Some(PendingChallenge::StepUp {
        state: auth_state,
        session_hash,
        ..
    }) = state.webauthn.take_challenge(body.challenge_id.trim())
    else {
        return json_error(StatusCode::BAD_REQUEST, "invalid or expired challenge");
    };
    if !auth::constant_time_eq(&session_hash, &sess.session_hash) {
        return json_error(StatusCode::FORBIDDEN, "step-up challenge session mismatch");
    }
    let auth_result = match state
        .webauthn
        .webauthn
        .finish_passkey_authentication(&body.credential, &auth_state)
    {
        Ok(res) => res,
        Err(e) => {
            return json_error(
                StatusCode::UNAUTHORIZED,
                format!("step-up verification failed: {e}"),
            );
        }
    };
    let now_ms = store::unix_timestamp_ms();
    let cred_id = auth::sha256_hex(auth_result.cred_id().as_slice());
    update_passkey_counter(&state, &cred_id, &auth_result, now_ms).await;

    let step_up_secs = state.svc.config.server.step_up_ttl_secs;
    let step_up_until = now_ms.saturating_add((step_up_secs as i64).saturating_mul(1000));
    if let Err(e) = state
        .svc
        .store
        .bump_web_session_step_up(sess.session_hash, step_up_until)
        .await
    {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to update step-up: {e:#}"),
        );
    }
    let _ = state
        .svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: now_ms,
            actor: "webauthn".to_string(),
            device_id: None,
            turn_id: None,
            event_type: "web_step_up".to_string(),
            summary: "dashboard passkey step-up verified".to_string(),
            outcome: AuditOutcome::Ok,
            meta: serde_json::json!({ "credential_id": cred_id }),
        })
        .await;
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "step_up_active": true,
            "step_up_until_ms": step_up_until,
        })),
    )
        .into_response()
}

async fn update_passkey_counter(
    state: &DashboardState,
    cred_id: &str,
    auth_result: &webauthn_rs::prelude::AuthenticationResult,
    now_ms: i64,
) {
    let sd = state.svc.state_dir.clone();
    let cid = cred_id.to_string();
    let maybe_rec = tokio::task::spawn_blocking(move || {
        store::list_webauthn_credentials(&sd)
            .ok()
            .and_then(|list| list.into_iter().find(|r| r.credential_id == cid))
    })
    .await
    .ok()
    .flatten();
    if let Some(mut rec) = maybe_rec
        && let Ok(mut pk) =
            serde_json::from_str::<webauthn_rs::prelude::Passkey>(&rec.credential_json)
    {
        let _ = pk.update_credential(auth_result);
        if let Ok(json) = serde_json::to_string(&pk) {
            rec.credential_json = json;
            rec.last_used_at = Some(now_ms);
            let _ = state.svc.store.save_webauthn_credential(rec).await;
        }
    }
}

async fn auth_logout(State(state): State<DashboardState>, headers: HeaderMap) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    let _ = state
        .svc
        .store
        .revoke_web_session(sess.session_hash.clone(), store::unix_timestamp_ms())
        .await;
    let _ = state.svc.revoked_web_session_tx.send(sess.session_hash);
    let mut resp = (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response();
    auth::insert_set_cookie(
        resp.headers_mut(),
        auth::build_clear_session_cookie(state.svc.config.server.cookie_secure),
    );
    resp
}

async fn dashboard_rpc(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    let request = match serde_json::from_slice::<Request>(&body) {
        Ok(req) => req,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid request JSON: {e}"),
            );
        }
    };
    let trust = CallerTrust::WebSession {
        credential_id: sess.credential_id,
        session_hash: sess.session_hash,
        step_up_active: sess.step_up_until > store::unix_timestamp_ms(),
    };
    run_single_rpc(&state.svc, request, trust).await
}

async fn dashboard_rpc_ndjson(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    let request = match serde_json::from_slice::<Request>(&body) {
        Ok(req) => req,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid request JSON: {e}"),
            );
        }
    };
    let trust = CallerTrust::WebSession {
        credential_id: sess.credential_id,
        session_hash: sess.session_hash,
        step_up_active: sess.step_up_until > store::unix_timestamp_ms(),
    };
    run_ndjson_rpc(state.svc, request, trust)
}

async fn dashboard_ws(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    ws_upgrade: WebSocketUpgrade,
) -> Response {
    let (_, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if !auth::verify_origin_header(&headers, &state.webauthn.rp_origin) {
        return json_error(StatusCode::FORBIDDEN, "invalid WebSocket origin");
    }
    let trust = CallerTrust::WebSession {
        credential_id: sess.credential_id,
        session_hash: sess.session_hash,
        step_up_active: sess.step_up_until > store::unix_timestamp_ms(),
    };
    let svc = state.svc.clone();
    ws_upgrade
        .max_message_size(MAX_REQUEST_LINE)
        .on_upgrade(move |socket| ws::handle_socket(socket, svc, trust))
}

async fn dashboard_coding_pty(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<PtyQuery>,
    ws_upgrade: WebSocketUpgrade,
) -> Response {
    let (_, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if !auth::verify_origin_header(&headers, &state.webauthn.rp_origin) {
        let _ = state
            .svc
            .store
            .append_audit_event(NewAuditEvent {
                created_at: store::unix_timestamp_ms(),
                actor: "webauthn".to_string(),
                device_id: None,
                turn_id: None,
                event_type: "coding_pty_denied".to_string(),
                summary: "dashboard PTY rejected due to invalid Origin".to_string(),
                outcome: AuditOutcome::Denied,
                meta: serde_json::json!({ "reason": "invalid_origin" }),
            })
            .await;
        return json_error(StatusCode::FORBIDDEN, "invalid WebSocket origin");
    }
    if let Err(r) = require_step_up(&sess) {
        let _ = state
            .svc
            .store
            .append_audit_event(NewAuditEvent {
                created_at: store::unix_timestamp_ms(),
                actor: "webauthn".to_string(),
                device_id: None,
                turn_id: None,
                event_type: "coding_pty_denied".to_string(),
                summary: "dashboard PTY rejected without fresh passkey step-up".to_string(),
                outcome: AuditOutcome::Denied,
                meta: serde_json::json!({ "reason": "step_up_required" }),
            })
            .await;
        return r;
    }
    if let Err(e) = crate::coding::validate_managed_session_id(&id) {
        return json_error(StatusCode::BAD_REQUEST, format!("{e:#}"));
    }
    let Some(backend) = state.svc.pty_backend.as_ref() else {
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "coding PTY backend is not configured",
        );
    };
    let (cols, rows) =
        crate::coding::pty::clamp_pty_size(query.cols.unwrap_or(80), query.rows.unwrap_or(24));
    let reservation = match backend.reserve_pty(&id).await {
        Ok(res) => res,
        Err(err) => return json_error(err.status_code(), err.message),
    };
    let backend_c = Arc::clone(backend);
    let svc = state.svc.clone();
    let session_hash = sess.session_hash;
    ws_upgrade
        .max_message_size(pty_ws::MAX_PTY_FRAME_BYTES * 2)
        .on_upgrade(move |socket| {
            pty_ws::handle_reserved_pty_socket(
                socket,
                backend_c,
                reservation,
                id,
                svc,
                "webauthn",
                None,
                Some(session_hash),
                cols,
                rows,
            )
        })
}

async fn dashboard_devices(State(state): State<DashboardState>, headers: HeaderMap) -> Response {
    if let Err(r) = require_web_session(&state, &headers).await {
        return r;
    }
    let sd = state.svc.state_dir.clone();
    match tokio::task::spawn_blocking(move || store::list_devices(&sd)).await {
        Ok(Ok(devices)) => (StatusCode::OK, Json(devices)).into_response(),
        _ => json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to list devices"),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateEnrollTokenRequest {
    name: String,
    role: DeviceRole,
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default)]
    ttl_secs: Option<u64>,
}

async fn dashboard_create_enroll_token(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    raw_body: axum::body::Bytes,
) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    let body = match serde_json::from_slice::<CreateEnrollTokenRequest>(&raw_body) {
        Ok(b) => b,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid request JSON: {e}"),
            );
        }
    };
    let name = body.name.trim();
    if name.is_empty() || name.len() > 64 {
        return json_error(StatusCode::BAD_REQUEST, "device name must be 1..=64 bytes");
    }
    let ttl_secs = body
        .ttl_secs
        .unwrap_or(state.svc.config.server.enrollment_ttl_secs)
        .clamp(60, 3600);
    let now_ms = store::unix_timestamp_ms();
    let expires_at = now_ms.saturating_add((ttl_secs as i64).saturating_mul(1000));
    let raw_token = auth::generate_secret_token();
    let token_hash = auth::sha256_hex(raw_token.as_bytes());
    if let Err(e) = state
        .svc
        .store
        .create_enrollment_token(NewEnrollmentToken {
            token_hash,
            device_name: name.to_string(),
            role: body.role,
            capabilities: body.capabilities,
            created_at: now_ms,
            expires_at,
        })
        .await
    {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to create enrollment token: {e:#}"),
        );
    }
    let _ = state
        .svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: now_ms,
            actor: "webauthn".to_string(),
            device_id: None,
            turn_id: None,
            event_type: "enroll_token_create".to_string(),
            summary: format!("created enrollment token for {name}"),
            outcome: AuditOutcome::Ok,
            meta: serde_json::json!({ "role": body.role.as_str(), "expires_at_ms": expires_at }),
        })
        .await;
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "token": raw_token,
            "device_name": name,
            "role": body.role,
            "expires_at_ms": expires_at,
            "ca_fingerprint": state.ca.ca_fingerprint(),
        })),
    )
        .into_response()
}

async fn dashboard_revoke_device(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    let now_ms = store::unix_timestamp_ms();
    let revoked = match state.svc.store.revoke_device(id.clone(), now_ms).await {
        Ok(r) => r,
        Err(e) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to revoke device: {e:#}"),
            );
        }
    };
    if revoked {
        state.svc.nodes.disconnect_revoked(&id).await;
        let _ = state.svc.revoked_device_tx.send(id.clone());
    }
    let _ = state
        .svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: now_ms,
            actor: "webauthn".to_string(),
            device_id: Some(id.clone()),
            turn_id: None,
            event_type: "device_revoke".to_string(),
            summary: if revoked {
                "device revoked".to_string()
            } else {
                "device revoke requested for unknown id".to_string()
            },
            outcome: if revoked {
                AuditOutcome::Ok
            } else {
                AuditOutcome::Error
            },
            meta: serde_json::json!({ "revoked": revoked }),
        })
        .await;
    (
        StatusCode::OK,
        Json(serde_json::json!({ "id": id, "revoked": revoked })),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
struct AuditQuery {
    #[serde(default)]
    limit: Option<usize>,
}

async fn dashboard_audit(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    Query(query): Query<AuditQuery>,
) -> Response {
    if let Err(r) = require_web_session(&state, &headers).await {
        return r;
    }
    let sd = state.svc.state_dir.clone();
    let capped = query.limit.unwrap_or(100).clamp(1, 500);
    match tokio::task::spawn_blocking(move || store::list_audit_events(&sd, capped)).await {
        Ok(Ok(events)) => (StatusCode::OK, Json(events)).into_response(),
        _ => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to list audit log",
        ),
    }
}

#[derive(Debug, Default, Deserialize)]
struct IntegrationsHealthQuery {
    #[serde(default)]
    refresh: Option<String>,
}

async fn dashboard_integrations_health(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    Query(query): Query<IntegrationsHealthQuery>,
) -> Response {
    if let Err(r) = require_web_session(&state, &headers).await {
        return r;
    }
    let force = matches!(
        query.refresh.as_deref().map(str::trim),
        Some("1" | "true" | "yes")
    );
    let integrations = state
        .svc
        .health_cache
        .get_or_probe_force(&state.svc, force)
        .await;
    (
        StatusCode::OK,
        Json(serde_json::json!({ "integrations": integrations })),
    )
        .into_response()
}

async fn dashboard_agy_login_start(
    State(state): State<DashboardState>,
    headers: HeaderMap,
) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    match state.svc.pairing.start_agy_login(&state.svc).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AgyLoginFinishRequest {
    code: String,
}

async fn dashboard_agy_login_finish(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    raw_body: axum::body::Bytes,
) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    let body = match serde_json::from_slice::<AgyLoginFinishRequest>(&raw_body) {
        Ok(b) => b,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid request JSON: {e}"),
            );
        }
    };
    match state
        .svc
        .pairing
        .submit_agy_code(&state.svc, body.code)
        .await
    {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn dashboard_agy_login_cancel(
    State(state): State<DashboardState>,
    headers: HeaderMap,
) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    let cancelled = state.svc.pairing.cancel_agy_login().await;
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "cancelled": cancelled })),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaudeTokenRequest {
    token: String,
}

async fn dashboard_claude_token(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    raw_body: axum::body::Bytes,
) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    let body = match serde_json::from_slice::<ClaudeTokenRequest>(&raw_body) {
        Ok(b) => b,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid request JSON: {e}"),
            );
        }
    };
    match pairing::save_claude_token(&state.svc, body.token).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn dashboard_pair_start(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    Path(platform): Path<String>,
) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    let Some(plat) = Platform::parse(&platform) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "unsupported pairing platform (expected `whatsapp` or `signal`)",
        );
    };
    match state
        .svc
        .pairing
        .start_platform_pair(&state.svc, plat)
        .await
    {
        Ok(job_id) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "platform": plat.as_str(),
                "job_id": job_id,
            })),
        )
            .into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn dashboard_pair_stream(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    Path(platform): Path<String>,
) -> Response {
    let (_, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    let Some(plat) = Platform::parse(&platform) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "unsupported pairing platform (expected `whatsapp` or `signal`)",
        );
    };
    let Some((snapshot, rx)) = state.svc.pairing.subscribe_pair_stream(plat) else {
        return json_error(
            StatusCode::NOT_FOUND,
            format!("no active {plat} pairing session"),
        );
    };

    let event_stream = stream::unfold(
        (snapshot, Some(rx)),
        |(mut pending_snap, mut maybe_rx)| async move {
            if let Some(ev) = pending_snap.take() {
                let terminal = ev.is_terminal();
                let data = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_string());
                let sse = SseEvent::default().event(ev.event_name()).data(data);
                let next_rx = if terminal { None } else { maybe_rx };
                return Some((Ok::<_, Infallible>(sse), (None, next_rx)));
            }
            let mut rx = maybe_rx.take()?;
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let terminal = ev.is_terminal();
                        let data = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_string());
                        let sse = SseEvent::default().event(ev.event_name()).data(data);
                        let next_rx = if terminal { None } else { Some(rx) };
                        return Some((Ok::<_, Infallible>(sse), (None, next_rx)));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                }
            }
        },
    );

    Sse::new(event_stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keep-alive"),
        )
        .into_response()
}

async fn dashboard_pair_cancel(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    Path(platform): Path<String>,
) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    let Some(plat) = Platform::parse(&platform) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "unsupported pairing platform (expected `whatsapp` or `signal`)",
        );
    };
    let cancelled = state.svc.pairing.cancel_pair(plat).await;
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "platform": plat.as_str(),
            "cancelled": cancelled,
        })),
    )
        .into_response()
}

const MAX_GW_START_BODY_BYTES: usize = 4 * 1024;
const MAX_GW_FINISH_BODY_BYTES: usize = 16 * 1024;
const MAX_SPOTIFY_BODY_BYTES: usize = 24 * 1024;
const MAX_TABLET_REGISTER_BODY_BYTES: usize = 4 * 1024;
const MAX_EMPTY_BODY_BYTES: usize = 1024;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct EmptyPostRequest {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpotifyCredentialsRequest {
    credentials_json: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TabletRegisterRequest {
    code: String,
}

async fn dashboard_google_workspace_oauth_start(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw_body: axum::body::Bytes,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    if raw_body.len() > MAX_GW_START_BODY_BYTES {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
    }
    let body = if raw_body.is_empty() {
        StartGoogleWorkspaceOAuthRequest::default()
    } else {
        match serde_json::from_slice::<StartGoogleWorkspaceOAuthRequest>(&raw_body) {
            Ok(b) => b,
            Err(_) => {
                return json_error(StatusCode::BAD_REQUEST, "invalid request JSON");
            }
        }
    };
    match oauth::start_google_workspace_oauth(
        &state.svc,
        &state.webauthn.rp_origin,
        &sess.session_hash,
        body,
    )
    .await
    {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn dashboard_google_workspace_oauth_finish(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw_body: axum::body::Bytes,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    if raw_body.len() > MAX_GW_FINISH_BODY_BYTES {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
    }
    let body = match serde_json::from_slice::<FinishGoogleWorkspaceOAuthRequest>(&raw_body) {
        Ok(b) => b,
        Err(_) => {
            return json_error(StatusCode::BAD_REQUEST, "invalid request JSON");
        }
    };
    match oauth::finish_google_workspace_oauth(&state.svc, &sess.session_hash, body).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn dashboard_spotify_credentials(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw_body: axum::body::Bytes,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    if raw_body.len() > MAX_SPOTIFY_BODY_BYTES {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
    }
    let body = match serde_json::from_slice::<SpotifyCredentialsRequest>(&raw_body) {
        Ok(b) => b,
        Err(_) => {
            return json_error(StatusCode::BAD_REQUEST, "invalid request JSON");
        }
    };
    match pairing::save_spotify_credentials(&state.svc, body.credentials_json).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn dashboard_tablet_pair_code(
    State(state): State<DashboardState>,
    headers: HeaderMap,
) -> Response {
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    match pairing::generate_tablet_pair_code(&state.svc).await {
        Ok(code) => (StatusCode::OK, Json(serde_json::json!({ "code": code }))).into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn dashboard_tablet_register(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw_body: axum::body::Bytes,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    if raw_body.len() > MAX_TABLET_REGISTER_BODY_BYTES {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
    }
    let body = match serde_json::from_slice::<TabletRegisterRequest>(&raw_body) {
        Ok(b) => b,
        Err(_) => {
            return json_error(StatusCode::BAD_REQUEST, "invalid request JSON");
        }
    };
    match state
        .svc
        .pairing
        .register_tablet_device(&state.svc, body.code)
        .await
    {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn dashboard_vpn_gitlab_login_start(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw_body: axum::body::Bytes,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    if raw_body.len() > MAX_EMPTY_BODY_BYTES {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
    }
    if !raw_body.is_empty() && serde_json::from_slice::<EmptyPostRequest>(&raw_body).is_err() {
        return json_error(StatusCode::BAD_REQUEST, "invalid request JSON");
    }
    match state.svc.pairing.start_vpn_gitlab_login(&state.svc).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn dashboard_oauth_start(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(provider): Path<String>,
    raw_body: axum::body::Bytes,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if let Err(r) = require_step_up(&sess) {
        return r;
    }
    if raw_body.len() > MAX_EMPTY_BODY_BYTES {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
    }
    if !raw_body.is_empty() && serde_json::from_slice::<EmptyPostRequest>(&raw_body).is_err() {
        return json_error(StatusCode::BAD_REQUEST, "invalid request JSON");
    }
    let Some(prov) = OAuthProvider::parse(&provider) else {
        return json_error(StatusCode::NOT_FOUND, "unknown OAuth provider");
    };
    match oauth::start_oauth(
        &state.svc,
        &state.webauthn.rp_origin,
        prov,
        &sess.session_hash,
    )
    .await
    {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn dashboard_oauth_callback(
    Path(provider): Path<String>,
    Query(query): Query<OAuthCallbackQuery>,
) -> Response {
    let Some(prov) = OAuthProvider::parse(&provider) else {
        return json_error(StatusCode::NOT_FOUND, "unknown OAuth provider");
    };
    oauth::render_callback_interstitial(prov, query)
}

async fn dashboard_oauth_finish(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(provider): Path<String>,
    raw_body: axum::body::Bytes,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let (raw_sess, sess) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if raw_body.len() > MAX_GW_FINISH_BODY_BYTES {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
    }
    let Some(prov) = OAuthProvider::parse(&provider) else {
        return json_error(StatusCode::NOT_FOUND, "unknown OAuth provider");
    };
    let body = match serde_json::from_slice::<FinishOAuthRequest>(&raw_body) {
        Ok(b) => b,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid request JSON: {e}"),
            );
        }
    };
    match oauth::finish_oauth(&state.svc, prov, &sess.session_hash, body).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn dashboard_push_vapid_key(
    State(state): State<DashboardState>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = require_web_session(&state, &headers).await {
        return r;
    }
    match &state.svc.vapid_keys {
        Some(keys) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "enabled": true,
                "public_key": keys.public_key_b64url(),
            })),
        )
            .into_response(),
        None => (
            StatusCode::OK,
            Json(serde_json::json!({
                "enabled": false,
                "public_key": serde_json::Value::Null,
            })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PushSubscribeKeys {
    p256dh: String,
    auth: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PushSubscribeRequest {
    endpoint: String,
    #[serde(default)]
    keys: Option<PushSubscribeKeys>,
    #[serde(default)]
    p256dh: Option<String>,
    #[serde(default)]
    auth: Option<String>,
    #[serde(default)]
    label: String,
}

async fn dashboard_push_subscribe(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    raw_body: axum::body::Bytes,
) -> Response {
    let (raw_sess, _) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    if !state.svc.config.server.web_push.enabled {
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Web Push is not enabled on this server",
        );
    }
    let body = match serde_json::from_slice::<PushSubscribeRequest>(&raw_body) {
        Ok(b) => b,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid request JSON: {e}"),
            );
        }
    };
    let (p256dh, auth_secret) = match (body.keys, body.p256dh, body.auth) {
        (Some(k), _, _) => (k.p256dh, k.auth),
        (None, Some(p), Some(a)) => (p, a),
        _ => {
            return json_error(StatusCode::BAD_REQUEST, "p256dh and auth keys are required");
        }
    };
    let parsed_endpoint = match push::validate_push_endpoint(&body.endpoint, false) {
        Ok(u) => u,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, format!("{e:#}")),
    };
    match tokio::time::timeout(
        Duration::from_secs(5),
        push::validate_push_endpoint_dns(&parsed_endpoint),
    )
    .await
    {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => return json_error(StatusCode::BAD_REQUEST, format!("{e:#}")),
        Err(_) => {
            return json_error(
                StatusCode::GATEWAY_TIMEOUT,
                "push endpoint DNS lookup timed out",
            );
        }
    }
    if let Err(e) = push::validate_subscription_keys(&p256dh, &auth_secret) {
        return json_error(StatusCode::BAD_REQUEST, format!("{e:#}"));
    }
    let label: String = body
        .label
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    let now_ms = store::unix_timestamp_ms();
    if let Err(e) = state
        .svc
        .store
        .upsert_web_push_subscription(WebPushSubscription {
            endpoint: body.endpoint.trim().to_string(),
            p256dh: p256dh.trim().to_string(),
            auth: auth_secret.trim().to_string(),
            label: label.clone(),
            created_at: now_ms,
            last_success_at: None,
            failure_count: 0,
        })
        .await
    {
        let msg = format!("{e:#}");
        if msg.contains(store::WEB_PUSH_LIMIT_ERR) {
            return json_error(StatusCode::TOO_MANY_REQUESTS, msg);
        }
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to persist push subscription: {msg}"),
        );
    }
    let _ = state
        .svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: now_ms,
            actor: "webauthn".to_string(),
            device_id: None,
            turn_id: None,
            event_type: "web_push_subscribe".to_string(),
            summary: "registered web push subscription".to_string(),
            outcome: AuditOutcome::Ok,
            meta: serde_json::json!({ "label": label }),
        })
        .await;
    (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response()
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PushUnsubscribeRequest {
    #[serde(default)]
    endpoint: Option<String>,
}

async fn dashboard_push_unsubscribe(
    State(state): State<DashboardState>,
    headers: HeaderMap,
    Query(query): Query<PushUnsubscribeRequest>,
    raw_body: axum::body::Bytes,
) -> Response {
    let (raw_sess, _) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    let body_endpoint = if raw_body.is_empty() {
        None
    } else {
        match serde_json::from_slice::<PushUnsubscribeRequest>(&raw_body) {
            Ok(b) => b.endpoint,
            Err(e) => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    format!("invalid request JSON: {e}"),
                );
            }
        }
    };
    let Some(endpoint) = body_endpoint
        .or(query.endpoint)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    else {
        return json_error(StatusCode::BAD_REQUEST, "endpoint is required");
    };
    match state.svc.store.delete_web_push_subscription(endpoint).await {
        Ok(deleted) => (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "deleted": deleted })),
        )
            .into_response(),
        Err(e) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to delete push subscription: {e:#}"),
        ),
    }
}

async fn dashboard_push_test(
    State(state): State<DashboardState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let client_ip = client_rate_limit_ip(
        addr.ip(),
        &headers,
        state.svc.config.server.trust_proxy_mtls_headers,
    );
    if !state.rate_limiter.check_and_record(client_ip) {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded");
    }
    let (raw_sess, _) = match require_web_session(&state, &headers).await {
        Ok(pair) => pair,
        Err(r) => return r,
    };
    if let Err(r) = require_origin_and_csrf(&state, &headers, &raw_sess) {
        return r;
    }
    let Some(sink) = state.svc.push_sink.as_ref() else {
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Web Push is not enabled on this server",
        );
    };
    let payload = PushPayload::clamped(
        Uuid::new_v4().to_string(),
        "test",
        "Hey Computer",
        "Push notifications are active.",
        None,
        None,
        "/#/connections",
        "hc-test",
    );
    match sink.send_push(&payload).await {
        Ok(delivered) => (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "delivered": delivered })),
        )
            .into_response(),
        Err(e) => json_error(StatusCode::BAD_GATEWAY, format!("push test failed: {e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_rate_limit_ip_respects_loopback_and_trust_proxy() {
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();
        let remote: IpAddr = "203.0.113.5".parse().unwrap();
        let real_client: IpAddr = "198.51.100.42".parse().unwrap();
        let proxy_xff_client: IpAddr = "198.51.100.99".parse().unwrap();

        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", HeaderValue::from_static("198.51.100.42"));
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("192.0.2.1, 198.51.100.99"),
        );

        // Untrusted proxy ignores forwarded headers even on loopback.
        assert_eq!(client_rate_limit_ip(loopback, &headers, false), loopback);
        // Non-loopback peer ignores spoofed headers even when trust_proxy = true.
        assert_eq!(client_rate_limit_ip(remote, &headers, true), remote);
        // Loopback + trust_proxy prefers rightmost X-Forwarded-For over spoofed X-Real-IP.
        assert_eq!(
            client_rate_limit_ip(loopback, &headers, true),
            proxy_xff_client
        );

        // Multiple X-Forwarded-For headers: MUST inspect ONLY the LAST header's rightmost token.
        let mut multi_xff = HeaderMap::new();
        multi_xff.append(
            "x-forwarded-for",
            HeaderValue::from_static("192.0.2.10, 192.0.2.11"),
        );
        multi_xff.append("x-forwarded-for", HeaderValue::from_static("203.0.113.77"));
        assert_eq!(
            client_rate_limit_ip(loopback, &multi_xff, true),
            "203.0.113.77".parse::<IpAddr>().unwrap()
        );

        // Trailing loopback in X-Forwarded-For MUST NOT walk left to spoofed client IP.
        let mut trailing_loopback = HeaderMap::new();
        trailing_loopback.insert(
            "x-forwarded-for",
            HeaderValue::from_static("192.0.2.99, 127.0.0.1"),
        );
        assert_eq!(
            client_rate_limit_ip(loopback, &trailing_loopback, true),
            loopback
        );

        // Trailing garbage or empty token in X-Forwarded-For falls back to connect_ip
        // (never walks left, never falls back to X-Real-IP).
        let mut trailing_garbage = HeaderMap::new();
        trailing_garbage.insert("x-real-ip", HeaderValue::from_static("198.51.100.42"));
        trailing_garbage.insert(
            "x-forwarded-for",
            HeaderValue::from_static("192.0.2.1, not-an-ip"),
        );
        assert_eq!(
            client_rate_limit_ip(loopback, &trailing_garbage, true),
            loopback
        );
        trailing_garbage.insert("x-forwarded-for", HeaderValue::from_static("192.0.2.1, "));
        assert_eq!(
            client_rate_limit_ip(loopback, &trailing_garbage, true),
            loopback
        );

        // Single loopback XFF entry is respected.
        let mut ipv6_xff = HeaderMap::new();
        ipv6_xff.insert("x-forwarded-for", HeaderValue::from_static("::1"));
        assert_eq!(
            client_rate_limit_ip(loopback, &ipv6_xff, true),
            "::1".parse::<IpAddr>().unwrap()
        );

        // Without X-Forwarded-For, a single unambiguous X-Real-IP is honored.
        let mut only_real = HeaderMap::new();
        only_real.insert("x-real-ip", HeaderValue::from_static("198.51.100.42"));
        assert_eq!(
            client_rate_limit_ip(loopback, &only_real, true),
            real_client
        );

        // Duplicate X-Real-IP headers are ambiguous -> fall back to connect_ip.
        only_real.append("x-real-ip", HeaderValue::from_static("203.0.113.8"));
        assert_eq!(client_rate_limit_ip(loopback, &only_real, true), loopback);

        // Attacker-supplied invalid UTF-8 prefix bytes in X-Forwarded-For must
        // NOT poison rightmost IP extraction (splitting happens on raw bytes).
        let mut non_utf8_prefix = HeaderMap::new();
        non_utf8_prefix.insert(
            "x-forwarded-for",
            HeaderValue::from_bytes(b"\xff, 198.51.100.42").unwrap(),
        );
        assert_eq!(
            client_rate_limit_ip(loopback, &non_utf8_prefix, true),
            real_client
        );

        // Invalid UTF-8 in the rightmost slice itself must fall back to connect_ip
        // (never walking left to an earlier IP).
        let mut non_utf8_rightmost = HeaderMap::new();
        non_utf8_rightmost.insert(
            "x-forwarded-for",
            HeaderValue::from_bytes(b"198.51.100.42, \xff").unwrap(),
        );
        assert_eq!(
            client_rate_limit_ip(loopback, &non_utf8_rightmost, true),
            loopback
        );
    }
}
