//! Multiplexed JSON-frame WebSocket handler for `/v1/ws`. Only mTLS devices
//! reach it: the browser dashboard has no WebSocket and cannot send requests.
//!
//! A host node's connection is watched for silence (`liveness`). The writer
//! task does it, as it owns the sending half that the pings need. When it
//! gives up it returns, which closes its channel, and the reader takes that
//! for the end of the connection: the node is unregistered, and calls that
//! wait for it fail as `Offline`.

use std::collections::HashMap;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::daemon::{self, CallerTrust, DaemonServices};
use crate::liveness::{Activity, Pulse, SendError, Watch, send_watched};
use crate::protocol::{MAX_REQUEST_LINE, Reply, WS_PROTOCOL_VERSION, WsClientFrame, WsServerFrame};
use crate::store::DeviceRole;

const MAX_CONCURRENT_WS_REQUESTS: usize = 32;
const WS_CLOSE_REVOKED: u16 = 4403;
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const DISPATCH_SHUTDOWN_GRACE: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WsCloseReason {
    Normal,
    DeviceRevoked,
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

/// Whether the peer has to show that it is alive. Only a host node: calls wait
/// for its answers, and it is awake for as long as it is connected. A phone is
/// silent while it sleeps and gets what was sent when it wakes; a ping would
/// wake its radio. A client asks and waits itself.
fn is_watched(trust: &CallerTrust) -> bool {
    match trust {
        CallerTrust::MtlsDevice(dev) => match dev.role {
            DeviceRole::HostNode => true,
            DeviceRole::Mobile | DeviceRole::Cli | DeviceRole::Web => false,
        },
        CallerTrust::LocalUnix | CallerTrust::SandboxCaller { .. } => false,
    }
}

/// The next tick of the watch. Without one it never comes.
async fn tick(watch: &mut Option<Watch>) -> Pulse {
    match watch {
        Some(watch) => watch.tick().await,
        None => std::future::pending().await,
    }
}

fn log_silence(device_id: Option<&str>) {
    tracing::info!(
        device_id = device_id.unwrap_or_default(),
        "closing the WebSocket of a silent host node"
    );
}

/// Run one multiplexed WebSocket session until the peer disconnects or the
/// authenticated device is revoked, or until a host node goes silent.
/// `activity` counts the signs of life on the connection below `socket`.
/// The request that a frame is about that could not be read: its sender then ends this one and no
/// other.
fn req_id_of_unread(text: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct OnlyId {
        req_id: String,
    }
    serde_json::from_str::<OnlyId>(text).ok().map(|f| f.req_id)
}

pub(crate) async fn handle_socket(
    socket: WebSocket,
    svc: DaemonServices,
    trust: CallerTrust,
    activity: Activity,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();

    let (device_id, role) = match &trust {
        CallerTrust::MtlsDevice(dev) => (Some(dev.id.clone()), Some(dev.role)),
        CallerTrust::LocalUnix | CallerTrust::SandboxCaller { .. } => (None, None),
    };

    let mut revoked_rx = svc.revoked_device_tx.subscribe();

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

    let mut watch = is_watched(&trust).then(|| Watch::new(activity, svc.nodes.link_timing()));
    let watched_device = device_id.clone();
    let writer = tokio::spawn(async move {
        loop {
            let message = tokio::select! {
                frame = out_rx.recv() => match frame {
                    Some(frame) => match serde_json::to_string(&frame) {
                        Ok(text) => Message::Text(text.into()),
                        Err(_) => continue,
                    },
                    None => break,
                },
                pulse = tick(&mut watch) => match pulse {
                    Pulse::Ping => Message::Ping(Vec::new().into()),
                    Pulse::Silent => {
                        log_silence(watched_device.as_deref());
                        break;
                    }
                },
            };
            let sent = match &mut watch {
                Some(watch) => send_watched(&mut ws_tx, message, watch).await,
                None => ws_tx.send(message).await.map_err(SendError::Failed),
            };
            match sent {
                Ok(()) => {}
                Err(SendError::Silent) => {
                    log_silence(watched_device.as_deref());
                    break;
                }
                Err(SendError::Failed(_)) => break,
            }
        }
        ws_tx
    });

    let mut node_session: Option<(
        String,
        DeviceRole,
        u64,
        tokio::sync::oneshot::Receiver<crate::server::nodes::DisconnectReason>,
    )> = match &trust {
        CallerTrust::MtlsDevice(dev)
            if matches!(dev.role, DeviceRole::HostNode | DeviceRole::Mobile) =>
        {
            let (conn_id, replace_rx) = svc.nodes.register(dev, out_tx.clone()).await;
            Some((dev.id.clone(), dev.role, conn_id, replace_rx))
        }
        CallerTrust::MtlsDevice(_) | CallerTrust::LocalUnix | CallerTrust::SandboxCaller { .. } => {
            None
        }
    };
    let mut inflight: HashMap<String, (mpsc::Sender<()>, JoinHandle<()>)> = HashMap::new();
    let mut close_reason = WsCloseReason::Normal;

    loop {
        // Reap completed request tasks opportunistically.
        inflight.retain(|_, (_, jh)| !jh.is_finished());

        tokio::select! {
            reason = async {
                if let Some((_, _, _, rx)) = node_session.as_mut() {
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
            // The writer has given up: nothing can be answered any more.
            () = out_tx.closed() => break,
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
                                        req_id: req_id_of_unread(&text),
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
                                let trust_c = trust.clone();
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
                                let Some((ref dev_id, _, conn_id, _)) = node_session else {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: None,
                                            message: "node_presence requires host_node or mobile role"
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
                                let Some((ref dev_id, _, conn_id, _)) = node_session else {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: None,
                                            message: "node_rpc_response requires host_node or mobile role"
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
                                let Some((ref dev_id, session_role, _, _)) = node_session else {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: None,
                                            message: "dismiss_event requires host_node role"
                                                .to_string(),
                                        })
                                        .await;
                                    continue;
                                };
                                if session_role != DeviceRole::HostNode {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: None,
                                            message: "dismiss_event requires host_node role"
                                                .to_string(),
                                        })
                                        .await;
                                    continue;
                                }
                                svc.nodes.broadcast_dismiss(
                                    conversation_id,
                                    turn_id,
                                    &reason,
                                    Some(dev_id),
                                );
                            }
                            WsClientFrame::CodingEvent { session_id, event } => {
                                let Some((ref dev_id, session_role, _, _)) = node_session else {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: None,
                                            message: "coding_event requires host_node role"
                                                .to_string(),
                                        })
                                        .await;
                                    continue;
                                };
                                if session_role != DeviceRole::HostNode {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: None,
                                            message: "coding_event requires host_node role"
                                                .to_string(),
                                        })
                                        .await;
                                    continue;
                                }
                                svc.nodes
                                    .dispatch_coding_event(dev_id, session_id, *event)
                                    .await;
                            }
                            WsClientFrame::HostAgentEvent { task_id, event } => {
                                let Some((dev_id, DeviceRole::HostNode, _, _)) =
                                    &node_session
                                else {
                                    let _ = out_tx
                                        .send(WsServerFrame::Error {
                                            req_id: None,
                                            message: "host_agent_event requires host_node role"
                                                .to_string(),
                                        })
                                        .await;
                                    continue;
                                };
                                svc.nodes
                                    .dispatch_host_agent_event(dev_id, task_id, *event)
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

    if let Some((dev_id, _, conn_id, _)) = node_session.take() {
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
                let close = Message::Close(Some(CloseFrame {
                    code: WS_CLOSE_REVOKED,
                    reason: "device revoked".into(),
                }));
                // Nobody watches the peer any more, and it may be gone.
                let _ = tokio::time::timeout(CLOSE_TIMEOUT, ws_tx.send(close)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::req_id_of_unread;

    #[test]
    fn an_error_names_the_request_that_was_not_understood() {
        let newer = r#"{"op":"request","req_id":"r-7","request":{"type":"of_tomorrow","id":1}}"#;
        assert_eq!(req_id_of_unread(newer).as_deref(), Some("r-7"));
        for without in [r#"{"op":"of_tomorrow"}"#, r#"{"req_id":7}"#, "no JSON"] {
            assert_eq!(req_id_of_unread(without), None);
        }
    }
}
