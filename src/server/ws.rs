//! Multiplexed JSON-frame WebSocket handler shared by `/v1/ws` (mTLS) and
//! `/api/v1/ws` (Passkey session).

use std::collections::HashMap;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::daemon::{self, CallerTrust, DaemonServices};
use crate::protocol::{MAX_REQUEST_LINE, Reply, WS_PROTOCOL_VERSION, WsClientFrame, WsServerFrame};
use crate::server::auth;
use crate::store;

const MAX_CONCURRENT_WS_REQUESTS: usize = 32;
const WS_CLOSE_SESSION_INVALID: u16 = 4401;
const WS_CLOSE_REVOKED: u16 = 4403;
const DISPATCH_SHUTDOWN_GRACE: Duration = Duration::from_millis(250);
const SESSION_EXPIRY_POLL_CAP: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WsCloseReason {
    Normal,
    DeviceRevoked,
    SessionInvalid,
}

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

/// Drop `reply_rx` first so `dispatch_request` observes `reply_tx.closed()` and
/// runs its clean detach/cancel path, falling back to `disp.abort()` only if it
/// does not finish within `DISPATCH_SHUTDOWN_GRACE`.
async fn shutdown_dispatch(reply_rx: mpsc::Receiver<Reply>, mut disp: JoinHandle<()>) {
    drop(reply_rx);
    if tokio::time::timeout(DISPATCH_SHUTDOWN_GRACE, &mut disp)
        .await
        .is_err()
    {
        disp.abort();
    }
}

/// Run one multiplexed WebSocket session until the peer disconnects, the
/// authenticated device is revoked, or the web session is revoked/expired.
pub(crate) async fn handle_socket(socket: WebSocket, svc: DaemonServices, trust: CallerTrust) {
    let (mut ws_tx, mut ws_rx) = socket.split();

    let (device_id, role, web_session_hash) = match &trust {
        CallerTrust::MtlsDevice(dev) => (Some(dev.id.clone()), Some(dev.role), None),
        CallerTrust::WebSession { session_hash, .. } => (
            None,
            Some(crate::store::DeviceRole::Web),
            Some(session_hash.clone()),
        ),
        CallerTrust::LocalUnix | CallerTrust::SandboxCaller { .. } => (None, None, None),
    };

    // Subscribe BEFORE checking SQLite so a concurrent logout cannot race past us.
    let mut revoked_rx = svc.revoked_device_tx.subscribe();
    let mut revoked_web_session_rx = svc.revoked_web_session_tx.subscribe();

    let initial_expiry_dur = if let Some(ref sess_hash) = web_session_hash {
        let now_ms = store::unix_timestamp_ms();
        match lookup_valid_web_session(&svc, sess_hash, now_ms).await {
            Some(sess) => duration_until_expiry(sess.expires_at, now_ms),
            None => {
                let _ = ws_tx
                    .send(Message::Close(Some(CloseFrame {
                        code: WS_CLOSE_SESSION_INVALID,
                        reason: "session revoked/expired".into(),
                    })))
                    .await;
                return;
            }
        }
    } else {
        SESSION_EXPIRY_POLL_CAP
    };

    let (out_tx, mut out_rx) = mpsc::channel::<WsServerFrame>(128);

    let hello = WsServerFrame::Hello {
        protocol_version: WS_PROTOCOL_VERSION,
        device_id: device_id.clone(),
        role,
    };
    if let Ok(text) = serde_json::to_string(&hello)
        && ws_tx.send(Message::Text(text.into())).await.is_err()
    {
        return;
    }

    let writer = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            let Ok(text) = serde_json::to_string(&frame) else {
                continue;
            };
            if ws_tx.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
        ws_tx
    });

    let mut dash_events_rx = web_session_hash
        .is_some()
        .then(|| svc.dashboard_events_tx.subscribe());
    let mut session_expiry_sleep = Box::pin(tokio::time::sleep(initial_expiry_dur));
    let mut node_session: Option<(
        String,
        u64,
        tokio::sync::oneshot::Receiver<crate::server::nodes::DisconnectReason>,
    )> = match &trust {
        CallerTrust::MtlsDevice(dev) if dev.role == crate::store::DeviceRole::HostNode => {
            let (conn_id, replace_rx) = svc.nodes.register(dev, out_tx.clone()).await;
            Some((dev.id.clone(), conn_id, replace_rx))
        }
        _ => None,
    };
    let mut inflight: HashMap<String, (mpsc::Sender<()>, JoinHandle<()>)> = HashMap::new();
    let mut close_reason = WsCloseReason::Normal;

    loop {
        // Reap completed request tasks opportunistically.
        inflight.retain(|_, (_, jh)| !jh.is_finished());

        tokio::select! {
            reason = async {
                if let Some((_, _, rx)) = node_session.as_mut() {
                    rx.await.ok()
                } else {
                    std::future::pending().await
                }
            }, if node_session.is_some() => {
                if reason == Some(crate::server::nodes::DisconnectReason::Revoked) {
                    tracing::info!("closing revoked host node WebSocket");
                    close_reason = WsCloseReason::DeviceRevoked;
                } else {
                    tracing::info!("closing superseded host node WebSocket");
                }
                break;
            }
            maybe_revoked = revoked_rx.recv(), if device_id.is_some() => {
                if let Ok(rev_id) = maybe_revoked
                    && device_id.as_deref() == Some(rev_id.as_str())
                {
                    tracing::info!(device_id = %rev_id, "closing WebSocket after device revocation");
                    svc.nodes.disconnect_revoked(&rev_id).await;
                    close_reason = WsCloseReason::DeviceRevoked;
                    break;
                }
            }
            maybe_revoked_sess = revoked_web_session_rx.recv(), if web_session_hash.is_some() => {
                let Some(ref sess_hash) = web_session_hash else {
                    continue;
                };
                match maybe_revoked_sess {
                    Ok(rev_hash) => {
                        if auth::constant_time_eq(sess_hash, &rev_hash) {
                            tracing::info!("closing WebSocket after web session logout");
                            close_reason = WsCloseReason::SessionInvalid;
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let now_ms = store::unix_timestamp_ms();
                        if lookup_valid_web_session(&svc, sess_hash, now_ms)
                            .await
                            .is_none()
                        {
                            tracing::info!("closing WebSocket after web session revocation");
                            close_reason = WsCloseReason::SessionInvalid;
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        let now_ms = store::unix_timestamp_ms();
                        if lookup_valid_web_session(&svc, sess_hash, now_ms)
                            .await
                            .is_none()
                        {
                            close_reason = WsCloseReason::SessionInvalid;
                            break;
                        }
                    }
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
                    tracing::info!("closing WebSocket after web session expiry");
                    close_reason = WsCloseReason::SessionInvalid;
                    break;
                }
            }
            maybe_dash = async {
                if let Some(rx) = dash_events_rx.as_mut() {
                    Some(rx.recv().await)
                } else {
                    std::future::pending().await
                }
            }, if dash_events_rx.is_some() => {
                match maybe_dash {
                    Some(Ok(event)) => {
                        if out_tx.send(WsServerFrame::DashboardEvent { event }).await.is_err() {
                            break;
                        }
                    }
                    Some(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                        // Slow consumer skipped stale invalidations; stay connected.
                    }
                    Some(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                        dash_events_rx = None;
                    }
                    None => {}
                }
            }
            maybe_msg = ws_rx.next() => {
                let Some(Ok(msg)) = maybe_msg else {
                    break;
                };
                match msg {
                    Message::Text(text) => {
                        if text.len() > MAX_REQUEST_LINE {
                            let _ = out_tx
                                .send(WsServerFrame::Error {
                                    req_id: None,
                                    message: format!("frame exceeds {MAX_REQUEST_LINE} bytes"),
                                })
                                .await;
                            continue;
                        }
                        let frame = match serde_json::from_str::<WsClientFrame>(&text) {
                            Ok(f) => f,
                            Err(e) => {
                                let _ = out_tx
                                    .send(WsServerFrame::Error {
                                        req_id: None,
                                        message: format!("invalid WebSocket frame: {e}"),
                                    })
                                    .await;
                                continue;
                            }
                        };
                        match frame {
                            WsClientFrame::Ping { ts_ms } => {
                                if out_tx.send(WsServerFrame::Pong { ts_ms }).await.is_err() {
                                    break;
                                }
                            }
                            WsClientFrame::CancelRequest { req_id } => {
                                if let Some((cancel_tx, _jh)) = inflight.remove(&req_id) {
                                    let _ = cancel_tx.try_send(());
                                }
                            }
                            WsClientFrame::Request { req_id, request } => {
                                if req_id.trim().is_empty() || req_id.len() > 128 {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: Some(req_id),
                                            message: "req_id must be 1..=128 bytes".to_string(),
                                        })
                                        .await;
                                    continue;
                                }
                                if inflight.contains_key(&req_id) {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: Some(req_id),
                                            message: "duplicate in-flight req_id".to_string(),
                                        })
                                        .await;
                                    continue;
                                }
                                if inflight.len() >= MAX_CONCURRENT_WS_REQUESTS {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: Some(req_id),
                                            message: "too many concurrent WebSocket requests"
                                                .to_string(),
                                        })
                                        .await;
                                    continue;
                                }
                                let trust_c = if let Some(ref sess_hash) = web_session_hash {
                                    let now_ms = store::unix_timestamp_ms();
                                    let Some(sess) =
                                        lookup_valid_web_session(&svc, sess_hash, now_ms).await
                                    else {
                                        let _ = out_tx
                                            .send(WsServerFrame::Error {
                                                req_id: Some(req_id),
                                                message: "session revoked or expired".to_string(),
                                            })
                                            .await;
                                        close_reason = WsCloseReason::SessionInvalid;
                                        break;
                                    };
                                    CallerTrust::WebSession {
                                        credential_id: sess.credential_id,
                                        session_hash: sess.session_hash,
                                        step_up_active: sess.step_up_until > now_ms,
                                    }
                                } else {
                                    trust.clone()
                                };
                                let svc_c = svc.clone();
                                let out_c = out_tx.clone();
                                let req_id_c = req_id.clone();
                                let (cancel_tx, mut cancel_rx) = mpsc::channel::<()>(1);
                                let jh = tokio::spawn(async move {
                                    let (reply_tx, mut reply_rx) = mpsc::channel(32);
                                    let disp_svc = svc_c.clone();
                                    let disp_trust = trust_c.clone();
                                    let disp = tokio::spawn(async move {
                                        daemon::dispatch_request(
                                            &disp_svc,
                                            *request,
                                            disp_trust,
                                            reply_tx,
                                        )
                                        .await;
                                    });
                                    loop {
                                        tokio::select! {
                                            maybe_reply = reply_rx.recv() => {
                                                let Some(reply) = maybe_reply else {
                                                    break;
                                                };
                                                if out_c
                                                    .send(WsServerFrame::Reply {
                                                        req_id: req_id_c.clone(),
                                                        reply: Box::new(reply),
                                                    })
                                                    .await
                                                    .is_err()
                                                {
                                                    shutdown_dispatch(reply_rx, disp).await;
                                                    return;
                                                }
                                            }
                                            _ = cancel_rx.recv() => {
                                                shutdown_dispatch(reply_rx, disp).await;
                                                let _ = out_c
                                                    .send(WsServerFrame::Done {
                                                        req_id: req_id_c.clone(),
                                                    })
                                                    .await;
                                                return;
                                            }
                                        }
                                    }
                                    let _ = disp.await;
                                    let _ = out_c
                                        .send(WsServerFrame::Done { req_id: req_id_c })
                                        .await;
                                });
                                inflight.insert(req_id, (cancel_tx, jh));
                            }
                            WsClientFrame::NodePresence { presence } => {
                                let Some((ref dev_id, conn_id, _)) = node_session else {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: None,
                                            message: "node_presence requires host_node role"
                                                .to_string(),
                                        })
                                        .await;
                                    continue;
                                };
                                svc.nodes
                                    .update_presence(dev_id, conn_id, presence)
                                    .await;
                            }
                            WsClientFrame::NodeRpcResponse { rpc_id, result } => {
                                let Some((ref dev_id, conn_id, _)) = node_session else {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: None,
                                            message: "node_rpc_response requires host_node role"
                                                .to_string(),
                                        })
                                        .await;
                                    continue;
                                };
                                svc.nodes
                                    .resolve_rpc(dev_id, conn_id, &rpc_id, *result);
                            }
                            WsClientFrame::DismissEvent {
                                conversation_id,
                                turn_id,
                                reason,
                            } => {
                                let Some((ref dev_id, _, _)) = node_session else {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: None,
                                            message: "dismiss_event requires host_node role"
                                                .to_string(),
                                        })
                                        .await;
                                    continue;
                                };
                                svc.nodes.broadcast_dismiss(
                                    conversation_id,
                                    turn_id,
                                    &reason,
                                    Some(dev_id),
                                );
                            }
                            WsClientFrame::CodingEvent { session_id, event } => {
                                let Some((ref dev_id, _, _)) = node_session else {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: None,
                                            message: "coding_event requires host_node role"
                                                .to_string(),
                                        })
                                        .await;
                                    continue;
                                };
                                svc.nodes
                                    .dispatch_coding_event(dev_id, session_id, *event)
                                    .await;
                            }
                        }
                    }
                    Message::Ping(_) | Message::Pong(_) => {}
                    Message::Close(_) => break,
                    Message::Binary(_) => {
                        let _ = out_tx
                            .send(WsServerFrame::Error {
                                req_id: None,
                                message: "binary WebSocket frames are not supported".to_string(),
                            })
                            .await;
                    }
                }
            }
        }
    }

    if let Some((dev_id, conn_id, _)) = node_session.take() {
        svc.nodes.unregister(&dev_id, conn_id).await;
    }
    for (_, (cancel_tx, _jh)) in inflight.drain() {
        // Dropping `cancel_tx` wakes `cancel_rx.recv()` inside each wrapper
        // task so it runs `shutdown_dispatch` cleanly within the grace window.
        drop(cancel_tx);
    }
    drop(out_tx);
    if let Ok(mut ws_tx) = writer.await {
        match close_reason {
            WsCloseReason::Normal => {}
            WsCloseReason::DeviceRevoked => {
                let _ = ws_tx
                    .send(Message::Close(Some(CloseFrame {
                        code: WS_CLOSE_REVOKED,
                        reason: "device revoked".into(),
                    })))
                    .await;
            }
            WsCloseReason::SessionInvalid => {
                let _ = ws_tx
                    .send(Message::Close(Some(CloseFrame {
                        code: WS_CLOSE_SESSION_INVALID,
                        reason: "session revoked/expired".into(),
                    })))
                    .await;
            }
        }
    }
}
