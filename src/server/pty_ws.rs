//! Binary + JSON-control WebSocket PTY bridge for `/v1/coding/{id}/pty` (mTLS)
//! and `/api/v1/coding/{id}/pty` (Passkey session + fresh step-up).
//!
//! Protocol:
//! - Binary frames (<= 64 KiB): raw PTY stdin (client -> server) and stdout
//!   (server -> client). Oversized frames are rejected with `{"op":"error",...}`
//!   and closed with WebSocket code `1009`.
//! - Text frames: JSON control messages:
//!   - Client -> Server: `{"op":"resize","cols":u16,"rows":u16}`
//!   - Server -> Client: `{"op":"exit","code":i32}` or `{"op":"error","message":"..."}`
//! - Instant mTLS revocation kill: subscribes to `revoked_device_tx` and closes
//!   immediately with WebSocket code `4403`.
//! - `SEC-10`: PTY bytes are NEVER logged or written to `audit_log`.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use axum::extract::ws::{CloseFrame, Message, WebSocket};
use axum::http::StatusCode;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::coding::pty::{PtySession, clamp_pty_size};
use crate::coding::sandbox::FakeSandboxBackend;
use crate::daemon::DaemonServices;
use crate::server::auth;
use crate::store::{self, AuditOutcome, NewAuditEvent};

/// Boxed `Send` future alias for [`PtyAttachBackend`].
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Maximum binary or text WebSocket frame size accepted on PTY endpoints (64 KiB).
pub const MAX_PTY_FRAME_BYTES: usize = 64 * 1024;
/// WebSocket close code sent immediately when an authenticated web session is revoked or expired.
pub const WS_CLOSE_SESSION_INVALID: u16 = 4401;
/// WebSocket close code sent immediately when an authenticated mTLS device is revoked.
pub const WS_CLOSE_REVOKED: u16 = 4403;
/// RFC 6455 close code for oversized frames (`Message Too Big`).
pub const WS_CLOSE_MESSAGE_TOO_BIG: u16 = 1009;

const PTY_READ_CHUNK_BYTES: usize = 16 * 1024;
const PTY_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const PTY_EXIT_WAIT_GRACE: Duration = Duration::from_secs(2);
const SESSION_EXPIRY_POLL_CAP: Duration = Duration::from_secs(3600);

fn duration_until_expiry(expires_at_ms: i64, now_ms: i64) -> Duration {
    let rem_ms = expires_at_ms.saturating_sub(now_ms).max(0) as u64;
    Duration::from_millis(rem_ms).min(SESSION_EXPIRY_POLL_CAP)
}

async fn lookup_valid_web_session(
    svc: &DaemonServices,
    session_hash: &str,
    now_ms: i64,
) -> Option<store::WebSessionRecord> {
    let sd = svc.state_dir.clone();
    let hash = session_hash.to_string();
    tokio::task::spawn_blocking(move || store::get_valid_web_session(&sd, &hash, now_ms))
        .await
        .ok()
        .and_then(Result::ok)
        .flatten()
}

/// Classification for pre-upgrade PTY attach failures so HTTP handlers return exact
/// status codes (`400`, `404`, `409`, `503`, `502`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PtyAttachErrorKind {
    BadRequest,
    NotFound,
    Conflict,
    Unavailable,
    BackendError,
}

/// Structured pre-upgrade PTY attach error.
#[derive(Debug)]
pub struct PtyAttachError {
    pub kind: PtyAttachErrorKind,
    pub message: String,
}

impl PtyAttachError {
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self {
            kind: PtyAttachErrorKind::BadRequest,
            message: message.into(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            kind: PtyAttachErrorKind::NotFound,
            message: message.into(),
        }
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self {
            kind: PtyAttachErrorKind::Conflict,
            message: message.into(),
        }
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            kind: PtyAttachErrorKind::Unavailable,
            message: message.into(),
        }
    }

    pub fn backend(message: impl Into<String>) -> Self {
        Self {
            kind: PtyAttachErrorKind::BackendError,
            message: message.into(),
        }
    }

    pub fn status_code(&self) -> StatusCode {
        match self.kind {
            PtyAttachErrorKind::BadRequest => StatusCode::BAD_REQUEST,
            PtyAttachErrorKind::NotFound => StatusCode::NOT_FOUND,
            PtyAttachErrorKind::Conflict => StatusCode::CONFLICT,
            PtyAttachErrorKind::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            PtyAttachErrorKind::BackendError => StatusCode::BAD_GATEWAY,
        }
    }
}

impl fmt::Display for PtyAttachError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PtyAttachError {}

/// RAII pre-upgrade reservation returned by [`PtyAttachBackend::reserve_pty`].
///
/// If the HTTP upgrade fails before `on_upgrade` executes, dropping this struct
/// automatically releases the reserved PTY slot without ever mutating SQLite or
/// closing an active ACP driver.
#[derive(Default)]
pub struct PtyReservation {
    pub cancel_rx: Option<watch::Receiver<bool>>,
    pub guard: Option<Box<dyn Send + Sync>>,
}

/// Pluggable backend attaching a live [`PtySession`] for a managed coding session ID.
pub trait PtyAttachBackend: Send + Sync {
    /// Lightweight pre-upgrade validation & atomic slot reservation (zero DB/ACP mutation).
    fn reserve_pty<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, std::result::Result<PtyReservation, PtyAttachError>> {
        let sid = session_id.to_string();
        Box::pin(async move {
            crate::coding::validate_managed_session_id(&sid)
                .map_err(|e| PtyAttachError::bad_request(format!("{e:#}")))?;
            Ok(PtyReservation::default())
        })
    }

    /// Perform stateful attach (ACP flush + PTY spawn) inside `on_upgrade`, consuming
    /// `reservation` so its RAII guard remains armed for the full lifetime of `PtySession`.
    fn attach_pty<'a>(
        &'a self,
        session_id: &'a str,
        cols: u16,
        rows: u16,
        reservation: PtyReservation,
    ) -> BoxFuture<'a, Result<PtySession>>;
}

impl PtyAttachBackend for FakeSandboxBackend {
    fn attach_pty<'a>(
        &'a self,
        session_id: &'a str,
        cols: u16,
        rows: u16,
        reservation: PtyReservation,
    ) -> BoxFuture<'a, Result<PtySession>> {
        let res = self
            .spawn_test_pty(session_id, cols, rows)
            .map(|pty| pty.with_cancel_and_guard(reservation.cancel_rx, reservation.guard));
        Box::pin(async move { res })
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum PtyClientControl {
    Resize { cols: u16, rows: u16 },
}

#[derive(Debug, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum PtyServerControl {
    Exit { code: i32 },
    Error { message: String },
}

async fn send_control(
    ws_tx: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    ctrl: &PtyServerControl,
) -> bool {
    let Ok(text) = serde_json::to_string(ctrl) else {
        return false;
    };
    ws_tx.send(Message::Text(text.into())).await.is_ok()
}

/// Perform the stateful PTY attach inside an upgraded WebSocket handler, sending a clean
/// JSON error + Close frame if attach/spawn fails so pre-upgrade HTTP failures never mutate state.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_reserved_pty_socket(
    mut socket: WebSocket,
    backend: Arc<dyn PtyAttachBackend>,
    reservation: PtyReservation,
    session_id: String,
    svc: DaemonServices,
    actor: &'static str,
    device_id: Option<String>,
    web_session_hash: Option<String>,
    cols: u16,
    rows: u16,
) {
    let pty = match backend
        .attach_pty(&session_id, cols, rows, reservation)
        .await
    {
        Ok(pty) => pty,
        Err(err) => {
            if let Ok(text) = serde_json::to_string(&PtyServerControl::Error {
                message: format!("failed to attach coding PTY: {err:#}"),
            }) {
                let _ = socket.send(Message::Text(text.into())).await;
            }
            let _ = socket
                .send(Message::Close(Some(CloseFrame {
                    code: 1011,
                    reason: "pty attach failed".into(),
                })))
                .await;
            return;
        }
    };
    handle_pty_socket(
        socket,
        pty,
        session_id,
        svc,
        actor,
        device_id,
        web_session_hash,
        cols,
        rows,
    )
    .await;
}

/// Bridge one upgraded PTY WebSocket to an attached [`PtySession`].
///
/// Records strictly metadata-only `coding_pty_attach` and `coding_pty_detach`
/// entries in `audit_log` and never logs PTY payloads (`SEC-10`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_pty_socket(
    socket: WebSocket,
    pty: PtySession,
    session_id: String,
    svc: DaemonServices,
    actor: &'static str,
    device_id: Option<String>,
    web_session_hash: Option<String>,
    cols: u16,
    rows: u16,
) {
    let (clamped_cols, clamped_rows) = clamp_pty_size(cols, rows);
    let _ = svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: store::unix_timestamp_ms(),
            actor: actor.to_string(),
            device_id: device_id.clone(),
            turn_id: None,
            event_type: "coding_pty_attach".to_string(),
            summary: format!("attached PTY for coding session {session_id}"),
            outcome: AuditOutcome::Ok,
            meta: serde_json::json!({
                "session_id": session_id,
                "cols": clamped_cols,
                "rows": clamped_rows,
            }),
        })
        .await;

    let (mut pty_reader, mut pty_writer, mut pty_ctrl) = pty.split();
    let (mut ws_tx, mut ws_rx) = socket.split();
    let mut revoked_rx = svc.revoked_device_tx.subscribe();
    let mut revoked_web_session_rx = svc.revoked_web_session_tx.subscribe();
    let mut read_buf = vec![0u8; PTY_READ_CHUNK_BYTES];

    let initial_expiry_dur = if let Some(ref sess_hash) = web_session_hash {
        let now_ms = store::unix_timestamp_ms();
        match lookup_valid_web_session(&svc, sess_hash, now_ms).await {
            Some(sess) => duration_until_expiry(sess.expires_at, now_ms),
            None => {
                pty_ctrl.terminate().await;
                let exit_code = pty_ctrl.try_exit_code();
                let _ = ws_tx
                    .send(Message::Close(Some(CloseFrame {
                        code: WS_CLOSE_SESSION_INVALID,
                        reason: "session revoked/expired".into(),
                    })))
                    .await;
                let _ = svc
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: store::unix_timestamp_ms(),
                        actor: actor.to_string(),
                        device_id,
                        turn_id: None,
                        event_type: "coding_pty_detach".to_string(),
                        summary: format!("detached PTY for coding session {session_id}"),
                        outcome: AuditOutcome::Ok,
                        meta: serde_json::json!({
                            "session_id": session_id,
                            "reason": "session_revoked",
                            "exit_code": exit_code,
                        }),
                    })
                    .await;
                return;
            }
        }
    } else {
        SESSION_EXPIRY_POLL_CAP
    };
    let mut session_expiry_sleep = Box::pin(tokio::time::sleep(initial_expiry_dur));

    let detach_reason;
    let mut exit_code: Option<i32> = None;

    loop {
        tokio::select! {
            maybe_revoked = revoked_rx.recv(), if device_id.is_some() => {
                if let Ok(rev_id) = maybe_revoked
                    && device_id.as_deref() == Some(rev_id.as_str())
                {
                    tracing::info!(
                        device_id = %rev_id,
                        session_id = %session_id,
                        "closing PTY WebSocket after device revocation"
                    );
                    detach_reason = "revoked";
                    pty_ctrl.terminate().await;
                    exit_code = pty_ctrl.try_exit_code();
                    let _ = ws_tx
                        .send(Message::Close(Some(CloseFrame {
                            code: WS_CLOSE_REVOKED,
                            reason: "device revoked".into(),
                        })))
                        .await;
                    break;
                }
            }
            maybe_revoked_sess = revoked_web_session_rx.recv(), if web_session_hash.is_some() => {
                let Some(ref sess_hash) = web_session_hash else {
                    continue;
                };
                let should_close = match maybe_revoked_sess {
                    Ok(rev_hash) => auth::constant_time_eq(sess_hash, &rev_hash),
                    Err(
                        tokio::sync::broadcast::error::RecvError::Lagged(_)
                        | tokio::sync::broadcast::error::RecvError::Closed,
                    ) => lookup_valid_web_session(&svc, sess_hash, store::unix_timestamp_ms())
                        .await
                        .is_none(),
                };
                if should_close {
                    tracing::info!(
                        session_id = %session_id,
                        "closing PTY WebSocket after web session logout"
                    );
                    detach_reason = "session_revoked";
                    pty_ctrl.terminate().await;
                    exit_code = pty_ctrl.try_exit_code();
                    let _ = ws_tx
                        .send(Message::Close(Some(CloseFrame {
                            code: WS_CLOSE_SESSION_INVALID,
                            reason: "session revoked/expired".into(),
                        })))
                        .await;
                    break;
                }
            }
            () = &mut session_expiry_sleep, if web_session_hash.is_some() => {
                let Some(ref sess_hash) = web_session_hash else {
                    continue;
                };
                let now_ms = store::unix_timestamp_ms();
                if let Some(sess) = lookup_valid_web_session(&svc, sess_hash, now_ms).await {
                    let next_dur = duration_until_expiry(sess.expires_at, now_ms);
                    session_expiry_sleep
                        .as_mut()
                        .reset(tokio::time::Instant::now() + next_dur);
                } else {
                    tracing::info!(
                        session_id = %session_id,
                        "closing PTY WebSocket after web session expiry"
                    );
                    detach_reason = "session_expired";
                    pty_ctrl.terminate().await;
                    exit_code = pty_ctrl.try_exit_code();
                    let _ = ws_tx
                        .send(Message::Close(Some(CloseFrame {
                            code: WS_CLOSE_SESSION_INVALID,
                            reason: "session revoked/expired".into(),
                        })))
                        .await;
                    break;
                }
            }
            _ = pty_ctrl.cancelled() => {
                tracing::info!(
                    session_id = %session_id,
                    "closing PTY WebSocket after coding session stop/shutdown"
                );
                detach_reason = "session_stopped";
                pty_ctrl.terminate().await;
                exit_code = pty_ctrl.try_exit_code();
                let _ = ws_tx
                    .send(Message::Close(Some(CloseFrame {
                        code: 1000,
                        reason: "session stopped".into(),
                    })))
                    .await;
                break;
            }
            read_res = pty_reader.read(&mut read_buf) => {
                match read_res {
                    Ok(0) => {
                        let code = tokio::time::timeout(PTY_EXIT_WAIT_GRACE, pty_ctrl.wait_exit())
                            .await
                            .unwrap_or(-1);
                        exit_code = Some(code);
                        detach_reason = "pty_exit";
                        let _ = send_control(&mut ws_tx, &PtyServerControl::Exit { code }).await;
                        let _ = ws_tx
                            .send(Message::Close(Some(CloseFrame {
                                code: 1000,
                                reason: "pty exited".into(),
                            })))
                            .await;
                        break;
                    }
                    Ok(n) => {
                        // SEC-10: relay raw bytes directly without ever logging them.
                        if ws_tx
                            .send(Message::Binary(read_buf[..n].to_vec().into()))
                            .await
                            .is_err()
                        {
                            detach_reason = "client_disconnected";
                            break;
                        }
                    }
                    Err(_) => {
                        detach_reason = "pty_read_error";
                        let _ = send_control(
                            &mut ws_tx,
                            &PtyServerControl::Error {
                                message: "PTY read error".to_string(),
                            },
                        )
                        .await;
                        let _ = ws_tx.send(Message::Close(None)).await;
                        break;
                    }
                }
            }
            maybe_msg = ws_rx.next() => {
                let Some(msg_res) = maybe_msg else {
                    detach_reason = "client_closed";
                    break;
                };
                let msg = match msg_res {
                    Ok(m) => m,
                    Err(_) => {
                        detach_reason = "ws_protocol_error";
                        break;
                    }
                };
                match msg {
                    Message::Binary(data) => {
                        if data.len() > MAX_PTY_FRAME_BYTES {
                            detach_reason = "oversized_frame";
                            let _ = send_control(
                                &mut ws_tx,
                                &PtyServerControl::Error {
                                    message: format!(
                                        "PTY frame exceeds {MAX_PTY_FRAME_BYTES} bytes"
                                    ),
                                },
                            )
                            .await;
                            let _ = ws_tx
                                .send(Message::Close(Some(CloseFrame {
                                    code: WS_CLOSE_MESSAGE_TOO_BIG,
                                    reason: "frame too large".into(),
                                })))
                                .await;
                            break;
                        }
                        // SEC-10: write raw stdin bytes directly without logging.
                        match tokio::time::timeout(
                            PTY_WRITE_TIMEOUT,
                            pty_writer.write_all(&data),
                        )
                        .await
                        {
                            Ok(Ok(())) => {}
                            Ok(Err(_)) | Err(_) => {
                                detach_reason = "pty_write_error";
                                let _ = send_control(
                                    &mut ws_tx,
                                    &PtyServerControl::Error {
                                        message: "PTY write failed".to_string(),
                                    },
                                )
                                .await;
                                break;
                            }
                        }
                    }
                    Message::Text(text) => {
                        if text.len() > MAX_PTY_FRAME_BYTES {
                            detach_reason = "oversized_frame";
                            let _ = send_control(
                                &mut ws_tx,
                                &PtyServerControl::Error {
                                    message: format!(
                                        "PTY control frame exceeds {MAX_PTY_FRAME_BYTES} bytes"
                                    ),
                                },
                            )
                            .await;
                            let _ = ws_tx
                                .send(Message::Close(Some(CloseFrame {
                                    code: WS_CLOSE_MESSAGE_TOO_BIG,
                                    reason: "frame too large".into(),
                                })))
                                .await;
                            break;
                        }
                        match serde_json::from_str::<PtyClientControl>(&text) {
                            Ok(PtyClientControl::Resize { cols, rows }) => {
                                if pty_ctrl.resize(cols, rows).is_err() {
                                    let _ = send_control(
                                        &mut ws_tx,
                                        &PtyServerControl::Error {
                                            message: "PTY resize failed".to_string(),
                                        },
                                    )
                                    .await;
                                }
                            }
                            Err(_) => {
                                let _ = send_control(
                                    &mut ws_tx,
                                    &PtyServerControl::Error {
                                        message: "invalid PTY control frame".to_string(),
                                    },
                                )
                                .await;
                            }
                        }
                    }
                    Message::Ping(_) | Message::Pong(_) => {}
                    Message::Close(_) => {
                        detach_reason = "client_closed";
                        break;
                    }
                }
            }
        }
    }

    if exit_code.is_none() {
        pty_ctrl.terminate().await;
        exit_code = pty_ctrl.try_exit_code();
    }

    let _ = svc
        .store
        .append_audit_event(NewAuditEvent {
            created_at: store::unix_timestamp_ms(),
            actor: actor.to_string(),
            device_id,
            turn_id: None,
            event_type: "coding_pty_detach".to_string(),
            summary: format!("detached PTY for coding session {session_id}"),
            outcome: AuditOutcome::Ok,
            meta: serde_json::json!({
                "session_id": session_id,
                "reason": detach_reason,
                "exit_code": exit_code,
            }),
        })
        .await;
}
