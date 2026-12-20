//! Multiplexed JSON-frame WebSocket handler shared by `/v1/ws` (mTLS) and
//! `/api/v1/ws` (Passkey session).

use std::collections::HashMap;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::daemon::{self, CallerTrust, DaemonServices};
use crate::protocol::{MAX_REQUEST_LINE, WS_PROTOCOL_VERSION, WsClientFrame, WsServerFrame};

const MAX_CONCURRENT_WS_REQUESTS: usize = 32;
const WS_CLOSE_REVOKED: u16 = 4403;

/// Run one multiplexed WebSocket session until the peer disconnects or the
/// authenticated device is revoked.
pub(crate) async fn handle_socket(socket: WebSocket, svc: DaemonServices, trust: CallerTrust) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (out_tx, mut out_rx) = mpsc::channel::<WsServerFrame>(128);

    let (device_id, role) = match &trust {
        CallerTrust::MtlsDevice(dev) => (Some(dev.id.clone()), Some(dev.role)),
        CallerTrust::WebSession { .. } => (None, Some(crate::store::DeviceRole::Web)),
        CallerTrust::LocalUnix => (None, None),
    };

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

    let mut revoked_rx = svc.revoked_device_tx.subscribe();
    let mut inflight: HashMap<String, (mpsc::Sender<()>, JoinHandle<()>)> = HashMap::new();
    let mut revoked = false;

    loop {
        // Reap completed request tasks opportunistically.
        inflight.retain(|_, (_, jh)| !jh.is_finished());

        tokio::select! {
            maybe_revoked = revoked_rx.recv(), if device_id.is_some() => {
                if let Ok(rev_id) = maybe_revoked
                    && device_id.as_deref() == Some(rev_id.as_str())
                {
                    tracing::info!(device_id = %rev_id, "closing WebSocket after device revocation");
                    revoked = true;
                    break;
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
                                if let Some((cancel_tx, jh)) = inflight.remove(&req_id) {
                                    drop(cancel_tx);
                                    jh.abort();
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
                                let svc_c = svc.clone();
                                let trust_c = trust.clone();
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
                                                    drop(reply_rx);
                                                    disp.abort();
                                                    return;
                                                }
                                            }
                                            _ = cancel_rx.recv() => {
                                                drop(reply_rx);
                                                disp.abort();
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

    for (_, (cancel_tx, jh)) in inflight.drain() {
        drop(cancel_tx);
        jh.abort();
    }
    drop(out_tx);
    if let Ok(mut ws_tx) = writer.await
        && revoked
    {
        let _ = ws_tx
            .send(Message::Close(Some(CloseFrame {
                code: WS_CLOSE_REVOKED,
                reason: "device revoked".into(),
            })))
            .await;
    }
}
