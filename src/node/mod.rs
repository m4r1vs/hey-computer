//! Workstation Host Node daemon (`hey-computer node`): maintains a single
//! outbound mandatory-mTLS WSS connection to the centralized server, exposes a
//! local compatibility Unix socket (`0600`) that proxies CLI/viewer requests
//! with origin provenance and inline attachments, reports presence heartbeats,
//! handles server-issued typed capability RPCs, and renews client certificates
//! proactively before expiry.
//!
//! One loop (`run_ws_session`) serves the link. While it waits for something
//! it neither reads nor answers a ping, and the server takes a node that does
//! not answer for gone. So nothing in it waits without a limit: sends go
//! through [`ServerLink`], which gives up on a silent server (`liveness`), and
//! a local client that does not read its replies is dropped. The exception is
//! the renewal of the certificate, which must never be cut short.

pub mod agent;
pub mod coding;
pub mod exec;
pub mod files;
pub mod handlers;
pub mod presence;

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use rand::Rng;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc::error::SendTimeoutError;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;

use crate::attachments;
use crate::card_tools::Tools;
use crate::config::Config;
use crate::daemon;
use crate::ipc;
use crate::lines::{self, Line};
use crate::liveness::{Activity, LinkTiming, Pulse, SendError, Watch, send_watched};
use crate::node::agent::NodeAgentPool;
use crate::node::coding::NodeCodingPool;
use crate::node::handlers::{NodePlatform, SystemNodePlatform, dispatch_node_rpc_with_pools};
use crate::policy::Policy;
use crate::protocol::{
    MAX_REQUEST_LINE, NodeCapabilities, Reply, Request, WS_TURN_SEEN_VERSION, WsClientFrame,
    WsServerFrame,
};
use crate::store;
use crate::transport::{self, EnrolledCredentials, RemoteClient};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const RENEW_RETRY_COOLDOWN: Duration = Duration::from_secs(5);
const RENEW_MISCONFIG_COOLDOWN: Duration = Duration::from_secs(3600);
const MS_PER_DAY: i64 = 86_400_000;
/// How long a goodbye may take. The other end may be gone already.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
/// What a local client reads while there is no link to the server.
pub(crate) const NOT_CONNECTED: &str = "not connected to server";
/// What a local client reads whose request was with the server when the link
/// ended.
pub(crate) const LOST_IN_FLIGHT: &str = "lost the connection to the server; the request may have run, check \
                              before repeating";

/// Observable state handle returned by [`serve_node_with_ready`] for tests.
#[derive(Clone, Debug)]
pub struct NodeHandle {
    pub connected: watch::Receiver<bool>,
    pub cert_renewals: watch::Receiver<u64>,
}

struct ProxyEntry {
    tx: mpsc::Sender<Reply>,
    acknowledged: bool,
}

/// The durations of a node's link. Tests shorten them with
/// [`serve_node_with_timing`].
#[derive(Debug, Clone, Copy)]
pub struct NodeTiming {
    pub link: LinkTiming,
    /// How long a local client may leave a reply unread once its queue is
    /// full. The link is not served meanwhile, so this has to stay well below
    /// what the server takes for silence.
    pub client_stall: Duration,
}

impl Default for NodeTiming {
    fn default() -> Self {
        Self {
            link: LinkTiming::default(),
            client_stall: Duration::from_secs(5),
        }
    }
}

#[derive(Default)]
struct ActiveLink {
    ws_out_tx: Option<mpsc::Sender<String>>,
    /// What the server said in its `hello`.
    server_version: u32,
    proxies: HashMap<String, ProxyEntry>,
}

impl ActiveLink {
    fn clear_disconnected(&mut self) {
        self.ws_out_tx = None;
        let drained: Vec<_> = self.proxies.drain().collect();
        for (_, entry) in drained {
            let _ = entry.tx.try_send(Reply::Error {
                message: LOST_IN_FLIGHT.to_string(),
            });
        }
    }

    fn fail_unacknowledged(&mut self, message: &str) -> Vec<mpsc::Sender<Reply>> {
        let keys: Vec<String> = self
            .proxies
            .iter()
            .filter(|(_, e)| !e.acknowledged)
            .map(|(k, _)| k.clone())
            .collect();
        let mut failed = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(entry) = self.proxies.remove(&key) {
                failed.push(entry.tx);
            }
        }
        let _ = message;
        failed
    }
}

/// Run the Host Node daemon until SIGTERM or SIGINT.
pub async fn run(config: Config, explicit_socket: Option<&Path>) -> Result<()> {
    exec::apply_no_new_privs()
        .context("failed to apply PR_SET_NO_NEW_PRIVS on host node daemon")?;
    let socket = if let Some(p) = explicit_socket {
        p.to_path_buf()
    } else if !config.node.socket.as_os_str().is_empty() {
        config.node.socket.clone()
    } else {
        ipc::socket_path(None)?
    };
    let platform = Arc::new(SystemNodePlatform::from_config(&config));
    serve_node(config, Some(socket), platform, termination()).await
}

/// Serve the Host Node daemon with an injectable platform and shutdown signal.
pub async fn serve_node(
    config: Config,
    socket: Option<PathBuf>,
    platform: Arc<dyn NodePlatform>,
    shutdown: impl Future<Output = ()>,
) -> Result<()> {
    serve_node_with_ready(config, socket, platform, shutdown, None).await
}

/// Like [`serve_node`], optionally emitting a [`NodeHandle`] once initialized.
pub async fn serve_node_with_ready(
    config: Config,
    socket: Option<PathBuf>,
    platform: Arc<dyn NodePlatform>,
    shutdown: impl Future<Output = ()>,
    ready_tx: Option<oneshot::Sender<NodeHandle>>,
) -> Result<()> {
    serve_node_with_timing(
        config,
        socket,
        platform,
        shutdown,
        ready_tx,
        NodeTiming::default(),
    )
    .await
}

/// Like [`serve_node_with_ready`], with the durations of the link.
#[doc(hidden)]
pub async fn serve_node_with_timing(
    config: Config,
    socket: Option<PathBuf>,
    platform: Arc<dyn NodePlatform>,
    shutdown: impl Future<Output = ()>,
    ready_tx: Option<oneshot::Sender<NodeHandle>>,
    timing: NodeTiming,
) -> Result<()> {
    config.validate()?;
    let api_url = transport::effective_api_url(&config);
    if api_url.is_empty() {
        bail!("hey-computer node requires [client].api_url or HEY_COMPUTER_API_URL");
    }
    let state_dir = config.state_dir()?;
    let cert_dir = config.client.effective_cert_dir(&state_dir);
    let mut creds = transport::load_enrolled_credentials(&cert_dir).with_context(|| {
        format!(
            "missing enrolled credentials in {} — run `hey-computer enroll` first",
            cert_dir.display()
        )
    })?;
    let mut client =
        RemoteClient::new(&api_url, &cert_dir, config.client.server_ca_cert.as_deref())?;

    let listener = match &socket {
        Some(path) => {
            let l = daemon::bind(path).await?;
            tracing::info!(socket = %path.display(), "host node compatibility socket listening");
            Some(l)
        }
        None => None,
    };

    let config = Arc::new(config);
    let policy = Arc::new(Policy::new(&config.permissions.deny).with_mandatory_node_exec_deny());
    let coding_pool = Arc::new(NodeCodingPool::new(
        config.coding.clone(),
        (*policy).clone(),
    ));
    let agent_pool = Arc::new(NodeAgentPool::new((*config).clone()));
    let link = Arc::new(Mutex::new(ActiveLink::default()));
    let (connected_tx, connected_rx) = watch::channel(false);
    let (renewals_tx, renewals_rx) = watch::channel(0u64);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    if let Some(tx) = ready_tx {
        let _ = tx.send(NodeHandle {
            connected: connected_rx,
            cert_renewals: renewals_rx,
        });
    }

    let sock_task = listener.map(|l| {
        tokio::spawn(accept_loop(
            l,
            Arc::clone(&config),
            Arc::clone(&platform),
            Arc::clone(&link),
            shutdown_rx.clone(),
        ))
    });

    let coding_pool_ws = Arc::clone(&coding_pool);
    let agent_pool_ws = Arc::clone(&agent_pool);
    let ws_task = tokio::spawn(async move {
        let mut backoff_ms = config.node.reconnect_base_ms;
        let max_backoff_ms = config.node.reconnect_max_ms.max(backoff_ms);
        let mut renew_state = CertRenewState::default();
        let mut sd = shutdown_rx;

        loop {
            if *sd.borrow() {
                break;
            }

            if maybe_renew_cert(
                &config,
                &api_url,
                &cert_dir,
                &mut creds,
                &mut client,
                &renewals_tx,
                &mut renew_state,
            )
            .await
            {
                // Rebuilt client with freshly renewed certificate.
                backoff_ms = config.node.reconnect_base_ms;
            }

            let session_res = run_ws_session(
                &config,
                &api_url,
                &cert_dir,
                &mut creds,
                &mut client,
                &platform,
                &policy,
                &coding_pool_ws,
                &agent_pool_ws,
                &link,
                &connected_tx,
                &renewals_tx,
                &mut renew_state,
                &mut sd,
                timing,
            )
            .await;

            coding_pool_ws.link_down();
            agent_pool_ws.set_ws_out_tx(None);
            {
                let mut guard = link.lock().expect("node link mutex poisoned");
                guard.clear_disconnected();
            }
            let _ = connected_tx.send(false);

            let session_end = session_res.unwrap_or_else(|lost| {
                tracing::info!(
                    device_id = %creds.device_id,
                    reason = %lost.reason,
                    connected_secs = lost.after.as_secs(),
                    "lost the connection to the server"
                );
                SessionExit::Disconnected {
                    was_connected: true,
                }
            });
            match session_end {
                SessionExit::Shutdown => break,
                SessionExit::RenewedReconnect => {
                    backoff_ms = config.node.reconnect_base_ms;
                    continue;
                }
                SessionExit::Disconnected { was_connected } => {
                    if was_connected {
                        backoff_ms = config.node.reconnect_base_ms;
                    }
                    let jitter_max = (backoff_ms / 4).max(1);
                    let jitter = rand::thread_rng().gen_range(0..=jitter_max);
                    let sleep_for = Duration::from_millis(backoff_ms.saturating_add(jitter));
                    tokio::select! {
                        _ = tokio::time::sleep(sleep_for) => {}
                        _ = wait_shutdown(&mut sd) => break,
                    }
                    backoff_ms = backoff_ms.saturating_mul(2).min(max_backoff_ms);
                }
            }
        }
    });

    shutdown.await;
    let _ = shutdown_tx.send(true);
    if let Some(t) = sock_task {
        let _ = t.await;
    }
    let _ = ws_task.await;
    tokio::join!(coding_pool.shutdown_all(), agent_pool.shutdown());
    if let Some(path) = socket {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

enum SessionExit {
    Shutdown,
    RenewedReconnect,
    Disconnected { was_connected: bool },
}

/// The end of a link that was up.
struct Lost {
    reason: LostReason,
    after: Duration,
}

#[derive(Clone, Copy)]
enum LostReason {
    /// The server said nothing for as long as `liveness` allows.
    Silent,
    /// The server closed the connection, with this code.
    Closed(Option<u16>),
    /// The connection broke.
    Broken,
}

impl std::fmt::Display for LostReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Silent => f.write_str("the server went silent"),
            Self::Closed(Some(code)) => write!(f, "closed by the server with code {code}"),
            Self::Closed(None) => f.write_str("closed by the server"),
            Self::Broken => f.write_str("the connection broke"),
        }
    }
}

/// The WebSocket to the server together with the watch over it. Everything
/// the node sends goes through here, because a send to a dead link can wait
/// for as long as TCP hopes.
struct ServerLink {
    ws: transport::WsLink,
    watch: Watch,
    since: Instant,
}

impl ServerLink {
    fn new(ws: transport::WsLink, activity: Activity, timing: LinkTiming) -> Self {
        Self {
            ws,
            watch: Watch::new(activity, timing),
            since: Instant::now(),
        }
    }

    fn lost(&self, reason: LostReason) -> Lost {
        Lost {
            reason,
            after: self.since.elapsed(),
        }
    }

    async fn send(&mut self, message: WsMessage) -> std::result::Result<(), Lost> {
        send_watched(&mut self.ws, message, &mut self.watch)
            .await
            .map_err(|e| {
                self.lost(match e {
                    SendError::Silent => LostReason::Silent,
                    SendError::Failed(_) => LostReason::Broken,
                })
            })
    }

    async fn send_frame(&mut self, frame: &WsClientFrame) -> std::result::Result<(), Lost> {
        match serde_json::to_string(frame) {
            Ok(encoded) => self.send(WsMessage::Text(encoded.into())).await,
            Err(_) => Ok(()),
        }
    }

    /// Write the coding events that wait, and a ping whose answer confirms
    /// them.
    async fn send_coding_events(&mut self, pool: &NodeCodingPool) -> std::result::Result<(), Lost> {
        let mut written = false;
        while let Some(encoded) = pool.next_event() {
            self.send(WsMessage::Text(encoded.into())).await?;
            written = true;
        }
        if written {
            self.ping(pool).await?;
        }
        Ok(())
    }

    async fn ping(&mut self, pool: &NodeCodingPool) -> std::result::Result<(), Lost> {
        self.send(WsMessage::Ping(pool.ping_payload().into())).await
    }

    async fn close(&mut self) {
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, self.ws.close(None)).await;
    }
}

#[derive(Default)]
struct CertRenewState {
    next_allowed_at: Option<Instant>,
    last_expires_at_ms: Option<i64>,
}

fn ws_server_frame_kind(frame: &WsServerFrame) -> &'static str {
    match frame {
        WsServerFrame::Hello { .. } => "hello",
        WsServerFrame::Reply { .. } => "reply",
        WsServerFrame::Done { .. } => "done",
        WsServerFrame::Error { .. } => "error",
        WsServerFrame::Pong { .. } => "pong",
        WsServerFrame::NodeRpcRequest { .. } => "node_rpc_request",
        WsServerFrame::PushEvent { .. } => "push_event",
    }
}

fn needs_cert_renewal(creds: &EnrolledCredentials, renew_before_days: u32, now_ms: i64) -> bool {
    let threshold_ms = i64::from(renew_before_days).saturating_mul(MS_PER_DAY);
    creds.expires_at_ms.saturating_sub(now_ms) < threshold_ms
}

async fn maybe_renew_cert(
    config: &Config,
    api_url: &str,
    cert_dir: &Path,
    creds: &mut EnrolledCredentials,
    client: &mut RemoteClient,
    renewals_tx: &watch::Sender<u64>,
    state: &mut CertRenewState,
) -> bool {
    let now_ms = store::unix_timestamp_ms();
    if !needs_cert_renewal(creds, config.node.cert_renew_before_days, now_ms) {
        return false;
    }
    if state.next_allowed_at.is_some_and(|t| Instant::now() < t) {
        return false;
    }
    let prev_expires_at_ms = creds.expires_at_ms;
    state.next_allowed_at = Some(Instant::now() + RENEW_RETRY_COOLDOWN);

    tracing::info!(
        device_id = %creds.device_id,
        "client certificate near expiry; attempting renewal"
    );
    match client.renew_cert().await {
        Ok(new_creds) => {
            if new_creds.expires_at_ms <= prev_expires_at_ms
                || state
                    .last_expires_at_ms
                    .is_some_and(|last| new_creds.expires_at_ms <= last)
            {
                tracing::warn!(
                    device_id = %creds.device_id,
                    prev_expires_at_ms,
                    new_expires_at_ms = new_creds.expires_at_ms,
                    "renewed client certificate did not advance expiry; backing off renewal"
                );
                state.next_allowed_at = Some(Instant::now() + RENEW_MISCONFIG_COOLDOWN);
                return false;
            }
            match RemoteClient::new(api_url, cert_dir, config.client.server_ca_cert.as_deref()) {
                Ok(new_client) => {
                    let new_exp = new_creds.expires_at_ms;
                    *creds = new_creds;
                    *client = new_client;
                    let next = renewals_tx.borrow().saturating_add(1);
                    let _ = renewals_tx.send(next);
                    state.last_expires_at_ms = Some(new_exp);
                    if needs_cert_renewal(
                        creds,
                        config.node.cert_renew_before_days,
                        store::unix_timestamp_ms(),
                    ) {
                        tracing::warn!(
                            device_id = %creds.device_id,
                            renew_before_days = config.node.cert_renew_before_days,
                            "renewed certificate still falls inside cert_renew_before_days; backing off to prevent renew loop"
                        );
                        state.next_allowed_at = Some(Instant::now() + RENEW_MISCONFIG_COOLDOWN);
                    } else {
                        state.next_allowed_at = None;
                    }
                    tracing::info!(device_id = %creds.device_id, "client certificate renewed");
                    true
                }
                Err(e) => {
                    tracing::warn!("reloading client TLS config after cert renewal failed: {e:#}");
                    false
                }
            }
        }
        Err(e) => {
            tracing::warn!("client certificate renewal failed: {e:#}");
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_ws_session(
    config: &Arc<Config>,
    api_url: &str,
    cert_dir: &Path,
    creds: &mut EnrolledCredentials,
    client: &mut RemoteClient,
    platform: &Arc<dyn NodePlatform>,
    policy: &Arc<Policy>,
    coding_pool: &Arc<NodeCodingPool>,
    agent_pool: &Arc<NodeAgentPool>,
    link: &Arc<Mutex<ActiveLink>>,
    connected_tx: &watch::Sender<bool>,
    renewals_tx: &watch::Sender<u64>,
    renew_state: &mut CertRenewState,
    shutdown: &mut watch::Receiver<bool>,
    timing: NodeTiming,
) -> std::result::Result<SessionExit, Lost> {
    let (mut ws, activity) = tokio::select! {
        res = client.connect_ws() => match res {
            Ok(connected) => connected,
            Err(e) => {
                tracing::debug!("node WebSocket connect failed: {e:#}");
                return Ok(SessionExit::Disconnected { was_connected: false });
            }
        },
        _ = wait_shutdown(shutdown) => return Ok(SessionExit::Shutdown),
    };

    let (device_id, server_version) = match tokio::select! {
        res = tokio::time::timeout(CONNECT_TIMEOUT, ws.next()) => res,
        _ = wait_shutdown(shutdown) => return Ok(SessionExit::Shutdown),
    } {
        Ok(Some(Ok(WsMessage::Text(text)))) => match serde_json::from_str::<WsServerFrame>(&text) {
            Ok(WsServerFrame::Hello {
                device_id,
                protocol_version,
                ..
            }) => (
                device_id.unwrap_or_else(|| creds.device_id.clone()),
                protocol_version,
            ),
            Ok(other) => {
                tracing::warn!(
                    frame = ws_server_frame_kind(&other),
                    "unexpected initial WS frame"
                );
                return Ok(SessionExit::Disconnected {
                    was_connected: false,
                });
            }
            Err(e) => {
                tracing::warn!("failed to decode server Hello frame: {e}");
                return Ok(SessionExit::Disconnected {
                    was_connected: false,
                });
            }
        },
        _ => {
            return Ok(SessionExit::Disconnected {
                was_connected: false,
            });
        }
    };

    let mut server = ServerLink::new(ws, activity, timing.link);
    let (ws_out_tx, mut ws_out_rx) = mpsc::channel::<String>(256);
    coding_pool.link_up();
    agent_pool.set_ws_out_tx(Some(ws_out_tx.clone()));
    {
        let mut guard = link.lock().expect("node link mutex poisoned");
        guard.ws_out_tx = Some(ws_out_tx.clone());
        guard.server_version = server_version;
    }
    let _ = connected_tx.send(true);
    tracing::info!(device_id = %device_id, "host node connected to server");

    // Before the presence: only after that does the server send requests, and a
    // new turn must not find the end of the last one behind it.
    server.send_coding_events(coding_pool).await?;

    // Send initial presence immediately on connect.
    let mut initial_presence = platform
        .collect_presence(&config.node, &config.client)
        .await;
    initial_presence.capabilities.agent = agent_pool.available();
    without_missing_tools(&mut initial_presence.capabilities, &config.card_tools);
    server
        .send_frame(&WsClientFrame::NodePresence {
            presence: initial_presence,
        })
        .await?;

    let mut heartbeat = tokio::time::interval(Duration::from_secs(config.node.heartbeat_secs));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await; // consume immediate first tick

    loop {
        tokio::select! {
            _ = wait_shutdown(shutdown) => {
                server.close().await;
                return Ok(SessionExit::Shutdown);
            }
            _ = heartbeat.tick() => {
                let mut presence = platform.collect_presence(&config.node, &config.client).await;
                presence.capabilities.agent = agent_pool.available();
                without_missing_tools(&mut presence.capabilities, &config.card_tools);
                server
                    .send_frame(&WsClientFrame::NodePresence { presence })
                    .await?;
                // Never cut short, also not by the watch: when the answer is
                // lost, the server knows a certificate that this node has
                // not, and it has to be enrolled again.
                if maybe_renew_cert(
                    config,
                    api_url,
                    cert_dir,
                    creds,
                    client,
                    renewals_tx,
                    renew_state,
                )
                .await
                {
                    server.close().await;
                    return Ok(SessionExit::RenewedReconnect);
                }
            }
            // An arm of the loop and not a wrapper around it, so that it can
            // cut nothing short that has to finish.
            pulse = server.watch.tick() => match pulse {
                Pulse::Ping => server.ping(coding_pool).await?,
                Pulse::Silent => return Err(server.lost(LostReason::Silent)),
            },
            () = coding_pool.event_waiting() => {
                server.send_coding_events(coding_pool).await?;
            }
            maybe_out = ws_out_rx.recv() => {
                let Some(encoded) = maybe_out else {
                    break;
                };
                // An answer that follows from an event must not overtake it.
                server.send_coding_events(coding_pool).await?;
                server.send(WsMessage::Text(encoded.into())).await?;
            }
            maybe_in = server.ws.next() => {
                let Some(Ok(msg)) = maybe_in else {
                    return Err(server.lost(LostReason::Broken));
                };
                match msg {
                    WsMessage::Text(text) => {
                        let frame = match serde_json::from_str::<WsServerFrame>(&text) {
                            Ok(f) => f,
                            Err(e) => {
                                tracing::warn!("ignoring malformed server WS frame: {e}");
                                continue;
                            }
                        };
                        match frame {
                            WsServerFrame::Reply { req_id, reply } => {
                                let tx = {
                                    let mut guard = link.lock().expect("node link mutex poisoned");
                                    guard.proxies.get_mut(&req_id).map(|e| {
                                        e.acknowledged = true;
                                        e.tx.clone()
                                    })
                                };
                                if let Some(tx) = tx
                                    && let Err(SendTimeoutError::Timeout(_)) =
                                        tx.send_timeout(*reply, timing.client_stall).await
                                {
                                    // As if it had hung up: it would hold up the
                                    // link and every other client.
                                    tracing::info!(
                                        req_id = %req_id,
                                        "dropping a local client that does not read its replies"
                                    );
                                    link.lock()
                                        .expect("node link mutex poisoned")
                                        .proxies
                                        .remove(&req_id);
                                    server
                                        .send_frame(&WsClientFrame::CancelRequest { req_id })
                                        .await?;
                                }
                            }
                            WsServerFrame::Done { req_id } => {
                                let mut guard = link.lock().expect("node link mutex poisoned");
                                guard.proxies.remove(&req_id);
                            }
                            WsServerFrame::Error { req_id: Some(req_id), message } => {
                                let tx = {
                                    let mut guard = link.lock().expect("node link mutex poisoned");
                                    guard.proxies.remove(&req_id).map(|e| e.tx)
                                };
                                if let Some(tx) = tx {
                                    let _ = tx
                                        .send_timeout(Reply::Error { message }, timing.client_stall)
                                        .await;
                                }
                            }
                            WsServerFrame::Error { req_id: None, message } => {
                                tracing::warn!("server WS error: {message}");
                                let failed = {
                                    let mut guard = link.lock().expect("node link mutex poisoned");
                                    guard.fail_unacknowledged(&message)
                                };
                                for tx in failed {
                                    // No reply has gone to it, so there is room.
                                    let _ = tx.try_send(Reply::Error {
                                        message: message.clone(),
                                    });
                                }
                            }
                            WsServerFrame::NodeRpcRequest { rpc_id, rpc } => {
                                let platform_c = Arc::clone(platform);
                                let cfg_c = Arc::clone(config);
                                let policy_c = Arc::clone(policy);
                                let coding_c = Arc::clone(coding_pool);
                                let agent_c = Arc::clone(agent_pool);
                                let dev_id_c = device_id.clone();
                                let out_c = ws_out_tx.clone();
                                tokio::spawn(async move {
                                    let result = dispatch_node_rpc_with_pools(
                                        platform_c.as_ref(),
                                        Some(&coding_c),
                                        Some(&agent_c),
                                        *rpc,
                                        cfg_c.as_ref(),
                                        policy_c.as_ref(),
                                        &dev_id_c,
                                    )
                                    .await;
                                    if let Ok(encoded) = serde_json::to_string(
                                        &WsClientFrame::NodeRpcResponse {
                                            rpc_id,
                                            result: Box::new(result),
                                        },
                                    ) {
                                        let _ = out_c.send(encoded).await;
                                    }
                                });
                            }
                            WsServerFrame::PushEvent { event } => {
                                let platform_c = Arc::clone(platform);
                                let cfg_c = Arc::clone(config);
                                tokio::spawn(async move {
                                    platform_c
                                        .on_push_event(*event, &cfg_c.node.capabilities)
                                        .await;
                                });
                            }
                            WsServerFrame::Hello { .. } | WsServerFrame::Pong { .. } => {}
                        }
                    }
                    WsMessage::Ping(payload) => {
                        server.send(WsMessage::Pong(payload)).await?;
                    }
                    WsMessage::Close(frame) => {
                        let code = frame.map(|f| u16::from(f.code));
                        return Err(server.lost(LostReason::Closed(code)));
                    }
                    WsMessage::Pong(payload) => coding_pool.on_pong(&payload),
                    WsMessage::Binary(_) | WsMessage::Frame(_) => {}
                }
            }
        }
    }

    Err(server.lost(LostReason::Broken))
}

/// Looked up each time, because a program can be installed while the node runs.
fn without_missing_tools(capabilities: &mut NodeCapabilities, tools: &Tools) {
    capabilities.play_album &= tools.can_play_album();
    capabilities.lights &= tools.can_set_lights();
}

async fn accept_loop(
    listener: UnixListener,
    config: Arc<Config>,
    platform: Arc<dyn NodePlatform>,
    link: Arc<Mutex<ActiveLink>>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let cfg_c = Arc::clone(&config);
                        let plat_c = Arc::clone(&platform);
                        let link_c = Arc::clone(&link);
                        tokio::spawn(async move {
                            if let Err(e) = handle_local_client(stream, cfg_c, plat_c, link_c).await {
                                tracing::debug!("local node socket client ended: {e:#}");
                            }
                        });
                    }
                    Err(e) => {
                        tracing::warn!("node socket accept failed: {e}");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
            _ = wait_shutdown(&mut shutdown) => break,
        }
    }
}

async fn handle_local_client(
    stream: UnixStream,
    config: Arc<Config>,
    platform: Arc<dyn NodePlatform>,
    link: Arc<Mutex<ActiveLink>>,
) -> Result<()> {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);

    let line = tokio::time::timeout(REQUEST_TIMEOUT, lines::read(&mut reader, MAX_REQUEST_LINE))
        .await
        .context("local client sent no request")??;
    let mut request = match line {
        Line::Eof => return Ok(()),
        Line::Text(line) => match serde_json::from_str::<Request>(&line) {
            Ok(req) => req,
            Err(e) => {
                return write_reply(
                    &mut write,
                    &Reply::Error {
                        message: format!("not a request: {e}"),
                    },
                )
                .await;
            }
        },
        Line::TooLong(n) => {
            return write_reply(
                &mut write,
                &Reply::Error {
                    message: format!(
                        "the request is {n} bytes, more than the {MAX_REQUEST_LINE} allowed"
                    ),
                },
            )
            .await;
        }
        Line::NotUtf8 => {
            return write_reply(
                &mut write,
                &Reply::Error {
                    message: "the request is not UTF-8".to_string(),
                },
            )
            .await;
        }
    };

    let (ws_out_tx, server_version) = {
        let guard = link.lock().expect("node link mutex poisoned");
        (guard.ws_out_tx.clone(), guard.server_version)
    };
    let Some(ws_out_tx) = ws_out_tx else {
        return write_reply(
            &mut write,
            &Reply::Error {
                message: NOT_CONNECTED.to_string(),
            },
        )
        .await;
    };

    // Every client sends this by itself, whenever an answer is looked at. A server that cannot
    // read it does not say which request it means, and then each request that it has not answered
    // yet ends with its error.
    if matches!(request, Request::TurnSeen { .. }) && server_version < WS_TURN_SEEN_VERSION {
        return write_reply(
            &mut write,
            &Reply::Error {
                message: "the server is too old to know what was seen".to_string(),
            },
        )
        .await;
    }

    if let Request::Ask {
        ref mut origin,
        ref mut attachments,
        ..
    } = request
    {
        let ambient = match origin.as_ref().and_then(|o| o.ambient_context.as_deref()) {
            Some(_) => None,
            None => {
                platform
                    .gather_context(config.context.browser, &config.context)
                    .await
            }
        };
        let default_origin = transport::build_origin_context(&config, ambient.clone());
        let mut merged = origin.take().unwrap_or_default();
        if merged.host.is_none() {
            merged.host = default_origin.host;
        }
        if merged.platform.is_none() {
            merged.platform = default_origin.platform;
        }
        if merged.location.is_none() {
            let loc = config.node.effective_location_tag(&config.client);
            merged.location = (!loc.is_empty()).then_some(loc).or(default_origin.location);
        }
        if merged.ambient_context.is_none() {
            merged.ambient_context = ambient;
        }
        *origin = Some(merged);

        if !attachments.is_empty() {
            let raw = std::mem::take(attachments);
            let inlined = tokio::task::spawn_blocking(move || attachments::inline_all(&raw))
                .await
                .context("attachment inlining task panicked")?;
            match inlined {
                Ok(list) => *attachments = list,
                Err(e) => {
                    return write_reply(
                        &mut write,
                        &Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await;
                }
            }
        }
    }

    let req_id = Uuid::new_v4().to_string();
    let encoded = match serde_json::to_string(&WsClientFrame::Request {
        req_id: req_id.clone(),
        request: Box::new(request),
    }) {
        Ok(s) => s,
        Err(e) => {
            return write_reply(
                &mut write,
                &Reply::Error {
                    message: format!("encoding request failed: {e}"),
                },
            )
            .await;
        }
    };
    if encoded.len() > MAX_REQUEST_LINE {
        return write_reply(
            &mut write,
            &Reply::Error {
                message: format!(
                    "the request is {} bytes, more than the {MAX_REQUEST_LINE} allowed",
                    encoded.len()
                ),
            },
        )
        .await;
    }

    let (reply_tx, mut reply_rx) = mpsc::channel::<Reply>(64);
    let registered = {
        let mut guard = link.lock().expect("node link mutex poisoned");
        if guard.ws_out_tx.is_none() {
            false
        } else {
            guard.proxies.insert(
                req_id.clone(),
                ProxyEntry {
                    tx: reply_tx,
                    acknowledged: false,
                },
            );
            true
        }
    };
    if !registered {
        return write_reply(
            &mut write,
            &Reply::Error {
                message: NOT_CONNECTED.to_string(),
            },
        )
        .await;
    }

    if ws_out_tx.send(encoded).await.is_err() {
        {
            let mut guard = link.lock().expect("node link mutex poisoned");
            guard.proxies.remove(&req_id);
        }
        return write_reply(
            &mut write,
            &Reply::Error {
                message: NOT_CONNECTED.to_string(),
            },
        )
        .await;
    }

    let mut eof_buf = [0u8; 1];
    let mut disconnected = false;
    loop {
        tokio::select! {
            maybe_reply = reply_rx.recv() => {
                let Some(reply) = maybe_reply else {
                    break;
                };
                if write_reply(&mut write, &reply).await.is_err() {
                    disconnected = true;
                    break;
                }
            }
            read_res = reader.read(&mut eof_buf) => {
                match read_res {
                    Ok(0) | Err(_) => {
                        disconnected = true;
                        break;
                    }
                    Ok(_) => continue,
                }
            }
        }
    }

    if disconnected {
        {
            let mut guard = link.lock().expect("node link mutex poisoned");
            guard.proxies.remove(&req_id);
        }
        if let Ok(cancel_encoded) = serde_json::to_string(&WsClientFrame::CancelRequest { req_id })
        {
            let _ = ws_out_tx.send(cancel_encoded).await;
        }
    }
    Ok(())
}

async fn write_reply(write: &mut tokio::net::unix::OwnedWriteHalf, reply: &Reply) -> Result<()> {
    let mut line = serde_json::to_vec(reply).context("encoding reply")?;
    line.push(b'\n');
    write.write_all(&line).await.context("writing reply")?;
    write.flush().await.context("flushing reply")?;
    Ok(())
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn termination() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = term => {}
    }
}

/// `raw` with a leading `~` or `~/` as this user's home. The server's agent
/// writes paths of this machine without knowing where its home is. `None` when
/// the home is needed and there is none.
fn expand_home(raw: &str) -> Option<PathBuf> {
    match raw.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            Some(dirs::home_dir()?.join(rest.trim_start_matches('/')))
        }
        _ => Some(PathBuf::from(raw)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::WS_PROTOCOL_VERSION;

    #[test]
    fn ws_server_frame_kind_covers_all_variants_without_payloads() {
        assert_eq!(
            ws_server_frame_kind(&WsServerFrame::Hello {
                protocol_version: WS_PROTOCOL_VERSION,
                device_id: None,
                role: None,
            }),
            "hello"
        );
        assert_eq!(
            ws_server_frame_kind(&WsServerFrame::Reply {
                req_id: "r1".into(),
                reply: Box::new(Reply::Ok {
                    message: "secret-payload".into(),
                }),
            }),
            "reply"
        );
        assert_eq!(
            ws_server_frame_kind(&WsServerFrame::Error {
                req_id: None,
                message: "err".into(),
            }),
            "error"
        );
    }

    #[tokio::test]
    async fn an_old_server_is_not_told_what_was_seen() {
        let config = Arc::new(Config::default());
        let platform = Arc::new(SystemNodePlatform::from_config(&config));
        for (server_version, told) in [(2, false), (WS_TURN_SEEN_VERSION, true)] {
            let (ws_out_tx, mut ws_out_rx) = mpsc::channel(4);
            let link = Arc::new(Mutex::new(ActiveLink {
                ws_out_tx: Some(ws_out_tx),
                server_version,
                ..ActiveLink::default()
            }));
            let (mut client, served) = UnixStream::pair().unwrap();
            let serving = tokio::spawn(handle_local_client(
                served,
                Arc::clone(&config),
                platform.clone(),
                link,
            ));
            let mut line = serde_json::to_vec(&Request::TurnSeen { id: 7 }).unwrap();
            line.push(b'\n');
            client.write_all(&line).await.unwrap();
            if told {
                let sent = ws_out_rx.recv().await.unwrap();
                assert!(sent.contains("turn_seen"), "{sent}");
                serving.abort();
            } else {
                serving.await.unwrap().unwrap();
                let mut answer = String::new();
                client.read_to_string(&mut answer).await.unwrap();
                let answer: Reply = serde_json::from_str(&answer).unwrap();
                assert!(matches!(answer, Reply::Error { .. }), "{answer:?}");
                assert!(ws_out_rx.try_recv().is_err());
            }
        }
    }

    #[test]
    fn fail_unacknowledged_only_drains_unacknowledged_proxies() {
        let mut link = ActiveLink::default();
        let (tx_ack, mut rx_ack) = mpsc::channel(4);
        let (tx_unack, _rx_unack) = mpsc::channel(4);
        link.proxies.insert(
            "ack".into(),
            ProxyEntry {
                tx: tx_ack,
                acknowledged: true,
            },
        );
        link.proxies.insert(
            "unack".into(),
            ProxyEntry {
                tx: tx_unack,
                acknowledged: false,
            },
        );

        let failed = link.fail_unacknowledged("frame too large");
        assert_eq!(failed.len(), 1);
        assert!(link.proxies.contains_key("ack"));
        assert!(!link.proxies.contains_key("unack"));
        assert!(rx_ack.try_recv().is_err());
    }
}
