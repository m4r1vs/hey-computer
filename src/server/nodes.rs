//! Server-side registry of live connected [`DeviceRole::HostNode`] sessions,
//! typed capability RPC routing, `SEC-4`/`SEC-5` double-enforcement, and
//! metadata-only audit logging.
//!
//! A host node is online while its socket is served. `ws` closes the socket
//! of a node that has gone silent, 45 to 60 seconds after its last sign of
//! life, and until then a call to it ends with its own timeout. A phone is not
//! watched and can count as online for long after it lost its network.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::liveness::LinkTiming;
use crate::policy::Policy;
use crate::protocol::{
    Actor, DIRECT_HUMAN_CODING_TURN_ID, HostSummary, NodeAgentEvent, NodeAgentTaskState,
    NodeCapabilities, NodeCodingEvent, NodeErrorCode, NodeExecAuth, NodePresence, NodeRpc,
    NodeRpcResult, PhoneClockAction, PhoneDeviceAction, PhoneNotificationAction, PhoneUiAction,
    PushEvent, WsServerFrame,
};
use crate::server::auth::AuthenticatedDevice;
use crate::store::{self, AuditOutcome, DeviceRole, Lane, NewAuditEvent, Store};

/// Async callback receiving authenticated `(device_id, session_id, event)`
/// updates emitted by connected Host Nodes over `/v1/ws`.
pub type CodingEventSink = Arc<
    dyn Fn(String, String, NodeCodingEvent) -> Pin<Box<dyn Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

/// Async callback receiving authenticated `(device_id, task_id, event)`
/// updates about tasks of a Host Node's own agent.
pub type HostAgentEventSink = Arc<
    dyn Fn(String, String, NodeAgentEvent) -> Pin<Box<dyn Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

/// What the owner of the host agent tasks has to know about a device's
/// connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostLinkEvent {
    /// The first presence of a connection arrived: the device takes RPCs
    /// again, and may have lost what it was doing.
    Online { device_id: String },
    /// The device's certificate was revoked. Nothing reaches it any more.
    Revoked { device_id: String },
}

/// Called from the reader loop of the device's socket, which also reads the
/// answers to RPCs: it has to return at once and must not wait for an RPC.
pub type HostLinkSink = Arc<dyn Fn(HostLinkEvent) + Send + Sync>;

const MAX_LOCATION_TAG_CHARS: usize = 64;
const MAX_WINDOW_HINT_CHARS: usize = 160;
const MAX_DISMISS_REASON_CHARS: usize = 128;
const MAX_PENDING_MOBILE_PER_DEVICE: usize = 32;
const MAX_RECENT_SCHEDULE_PUSHES: usize = 32;
const MOBILE_PUSH_TTL_MS: i64 = 24 * 3_600_000;

/// Reason a live `HostNode` WebSocket session is being closed by the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectReason {
    Replaced,
    Revoked,
}

struct LiveNode {
    conn_id: u64,
    device_id: String,
    name: String,
    role: DeviceRole,
    platform: String,
    allowed_capabilities: Option<NodeCapabilities>,
    presence: NodePresence,
    last_seen_at_ms: i64,
    tx: mpsc::Sender<WsServerFrame>,
    /// Whether this connection has sent a presence. Until then its
    /// capabilities are unknown and no RPC that needs one is sent.
    presence_seen: bool,
    replace_tx: Option<oneshot::Sender<DisconnectReason>>,
}

impl LiveNode {
    fn summary(&self) -> HostSummary {
        HostSummary {
            device_id: self.device_id.clone(),
            name: self.name.clone(),
            role: self.role,
            platform: self.platform.clone(),
            location_tag: self.presence.location_tag.clone(),
            online: true,
            locked: self.presence.locked,
            idle_secs: self.presence.idle_secs,
            active_window_hint: self.presence.active_window_hint.clone(),
            // No client needs these two, and one that does not know them yet
            // refuses the whole list.
            capabilities: NodeCapabilities {
                play_album: false,
                lights: false,
                ..self.presence.capabilities
            },
            last_seen_at_ms: self.last_seen_at_ms,
        }
    }
}

struct PendingRpc {
    device_id: String,
    conn_id: u64,
    tx: oneshot::Sender<NodeRpcResult>,
}

/// RAII guard that removes an in-flight `rpc_id` from `pending_rpcs` if
/// `NodeRegistry::call_rpc` returns early or its future is dropped/cancelled.
struct PendingRpcGuard {
    inner: Arc<Mutex<RegistryInner>>,
    rpc_id: String,
    active: bool,
}

impl PendingRpcGuard {
    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for PendingRpcGuard {
    fn drop(&mut self) {
        if self.active
            && let Ok(mut guard) = self.inner.lock()
        {
            guard.pending_rpcs.remove(&self.rpc_id);
        }
    }
}

struct PendingMobilePush {
    event: PushEvent,
    conversation_id: Option<u64>,
    turn_id: Option<u64>,
    created_at_ms: i64,
}

struct SequencedMobilePush {
    seq: u64,
    event: PushEvent,
    created_at_ms: i64,
}

#[derive(Default)]
struct RegistryInner {
    by_id: HashMap<String, LiveNode>,
    by_name: HashMap<String, String>,
    pending_rpcs: HashMap<String, PendingRpc>,
    next_conn_id: u64,
    known_mobile_ids: HashSet<String>,
    pending_mobile_by_device: HashMap<String, VecDeque<PendingMobilePush>>,
    recent_schedule_pushes: VecDeque<SequencedMobilePush>,
    next_schedule_seq: u64,
    mobile_schedule_cursor: HashMap<String, u64>,
}

impl RegistryInner {
    fn resolve_id(&self, target: &str) -> Option<&LiveNode> {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(node) = self.by_id.get(trimmed) {
            return Some(node);
        }
        let lower = trimmed.to_ascii_lowercase();
        let dev_id = self.by_name.get(&lower)?;
        self.by_id.get(dev_id)
    }

    /// The connection that carried these calls is gone. Their senders are
    /// dropped, and `call_rpc` returns `Err(Offline)`. An answer made up here
    /// would read like one of the node, and a caller would take a call that
    /// may or may not have arrived for one that the node refused.
    fn fail_pending_for(&mut self, device_id: &str, conn_id: Option<u64>) {
        self.pending_rpcs
            .retain(|_, p| p.device_id != device_id || conn_id.is_some_and(|cid| p.conn_id != cid));
    }

    fn remove_name_if_matches(&mut self, name: &str, device_id: &str) {
        let key = name.to_ascii_lowercase();
        if self.by_name.get(&key).map(String::as_str) == Some(device_id) {
            self.by_name.remove(&key);
        }
    }
}

/// Live registry of connected `HostNode` WebSocket sessions.
#[derive(Clone)]
pub struct NodeRegistry {
    inner: Arc<Mutex<RegistryInner>>,
    store: Store,
    deny_policy: Arc<Policy>,
    coding_event_sink: Arc<Mutex<Option<CodingEventSink>>>,
    host_agent_event_sink: Arc<Mutex<Option<HostAgentEventSink>>>,
    host_link_sink: Arc<Mutex<Option<HostLinkSink>>>,
    desktop_ready: Arc<tokio::sync::Notify>,
    link_timing: Arc<Mutex<LinkTiming>>,
}

impl NodeRegistry {
    pub fn new(store: Store, deny_policy: Policy) -> Self {
        Self {
            inner: Arc::new(Mutex::new(RegistryInner::default())),
            store,
            deny_policy: Arc::new(deny_policy.with_mandatory_node_exec_deny()),
            coding_event_sink: Arc::new(Mutex::new(None)),
            host_agent_event_sink: Arc::new(Mutex::new(None)),
            host_link_sink: Arc::new(Mutex::new(None)),
            desktop_ready: Arc::new(tokio::sync::Notify::new()),
            link_timing: Arc::new(Mutex::new(LinkTiming::default())),
        }
    }

    /// Give up on a silent node sooner (for deterministic tests). Holds for
    /// connections made from then on.
    #[doc(hidden)]
    pub fn set_link_timing(&self, timing: LinkTiming) {
        *self.link_timing.lock().expect("link timing mutex poisoned") = timing;
    }

    pub(crate) fn link_timing(&self) -> LinkTiming {
        *self.link_timing.lock().expect("link timing mutex poisoned")
    }

    /// Resolves when a desktop reports that it is unlocked and shows
    /// notifications. Desktops report that regularly, not only when it changes.
    pub async fn desktop_ready(&self) {
        self.desktop_ready.notified().await;
    }

    /// Register the server-side sink that consumes authenticated Host Node
    /// coding lifecycle events (`WsClientFrame::CodingEvent`).
    pub fn set_coding_event_sink(&self, sink: CodingEventSink) {
        let mut guard = self
            .coding_event_sink
            .lock()
            .expect("coding event sink mutex poisoned");
        *guard = Some(sink);
    }

    /// Dispatch a Host Node coding lifecycle event using the server's
    /// mTLS-authenticated `device_id` (never trusting any client-supplied ID).
    pub async fn dispatch_coding_event(
        &self,
        device_id: &str,
        session_id: String,
        event: NodeCodingEvent,
    ) {
        let sink = self
            .coding_event_sink
            .lock()
            .expect("coding event sink mutex poisoned")
            .clone();
        if let Some(sink) = sink {
            sink(device_id.to_string(), session_id, event).await;
        }
    }

    /// Register the consumer of `WsClientFrame::HostAgentEvent`.
    pub fn set_host_agent_event_sink(&self, sink: HostAgentEventSink) {
        *self
            .host_agent_event_sink
            .lock()
            .expect("host agent event sink mutex poisoned") = Some(sink);
    }

    /// Dispatch news of a Host Node's agent task. `device_id` is the
    /// mTLS-authenticated one: a task id alone does not prove whose task it is.
    pub async fn dispatch_host_agent_event(
        &self,
        device_id: &str,
        task_id: String,
        event: NodeAgentEvent,
    ) {
        let sink = self
            .host_agent_event_sink
            .lock()
            .expect("host agent event sink mutex poisoned")
            .clone();
        match sink {
            Some(sink) => sink(device_id.to_string(), task_id, event).await,
            None => tracing::debug!("dropping a host agent event from {device_id}: no consumer"),
        }
    }

    /// Register the consumer of [`HostLinkEvent`].
    pub fn set_host_link_sink(&self, sink: HostLinkSink) {
        *self
            .host_link_sink
            .lock()
            .expect("host link sink mutex poisoned") = Some(sink);
    }

    fn notify_host_link(&self, event: HostLinkEvent) {
        let sink = self
            .host_link_sink
            .lock()
            .expect("host link sink mutex poisoned")
            .clone();
        if let Some(sink) = sink {
            sink(event);
        }
    }

    /// Register a newly connected `HostNode` WebSocket session, replacing any
    /// stale session for the same `device_id`.
    ///
    /// Returns `(conn_id, replace_rx)`. If a newer connection replaces this
    /// one (or the device is revoked), `replace_rx` fires with the
    /// [`DisconnectReason`] so the stale socket loop exits promptly.
    pub async fn register(
        &self,
        dev: &AuthenticatedDevice,
        tx: mpsc::Sender<WsServerFrame>,
    ) -> (u64, oneshot::Receiver<DisconnectReason>) {
        let now_ms = store::unix_timestamp_ms();
        let allowed_capabilities = if dev.capabilities.is_empty() {
            None
        } else {
            let mut allowed = NodeCapabilities::from_names(&dev.capabilities);
            // The list may be older than these two, and a device that may run
            // any command gains nothing by them.
            allowed.play_album |= allowed.exec;
            allowed.lights |= allowed.exec;
            Some(allowed)
        };
        let (replace_tx, replace_rx) = oneshot::channel();
        let old_replace_tx = {
            let mut guard = self.inner.lock().expect("node registry mutex poisoned");
            guard.next_conn_id = guard.next_conn_id.saturating_add(1);
            let conn_id = guard.next_conn_id;

            let old_tx = if let Some(mut stale) = guard.by_id.remove(&dev.id) {
                guard.remove_name_if_matches(&stale.name, &dev.id);
                guard.fail_pending_for(&dev.id, Some(stale.conn_id));
                stale.replace_tx.take()
            } else {
                None
            };

            guard
                .by_name
                .insert(dev.name.to_ascii_lowercase(), dev.id.clone());
            if dev.role == DeviceRole::Mobile {
                guard.known_mobile_ids.insert(dev.id.clone());
            }
            guard.by_id.insert(
                dev.id.clone(),
                LiveNode {
                    conn_id,
                    device_id: dev.id.clone(),
                    name: dev.name.clone(),
                    role: dev.role,
                    platform: dev.platform.clone(),
                    allowed_capabilities,
                    presence: NodePresence::default(),
                    last_seen_at_ms: now_ms,
                    tx,
                    replace_tx: Some(replace_tx),
                    presence_seen: false,
                },
            );
            (conn_id, old_tx)
        };

        if let Some(old_tx) = old_replace_tx.1 {
            let _ = old_tx.send(DisconnectReason::Replaced);
        }

        if let Err(e) = self
            .store
            .update_device_presence(dev.id.clone(), true, false, String::new(), now_ms)
            .await
        {
            tracing::warn!(device_id = %dev.id, "failed to mark node online in store: {e:#}");
        }

        (old_replace_tx.0, replace_rx)
    }

    /// Unregister a disconnected socket ONLY if it is still the active
    /// `conn_id` for `device_id`. Prevents stale socket teardowns from
    /// clobbering a live reconnect.
    pub async fn unregister(&self, device_id: &str, conn_id: u64) {
        let now_ms = store::unix_timestamp_ms();
        let removed_presence = {
            let mut guard = self.inner.lock().expect("node registry mutex poisoned");
            guard.fail_pending_for(device_id, Some(conn_id));
            let matches = guard
                .by_id
                .get(device_id)
                .is_some_and(|n| n.conn_id == conn_id);
            if matches {
                let node = guard.by_id.remove(device_id).expect("checked present");
                guard.remove_name_if_matches(&node.name, device_id);
                Some((node.presence.locked, node.presence.location_tag))
            } else {
                None
            }
        };

        if let Some((locked, location_tag)) = removed_presence
            && let Err(e) = self
                .store
                .update_device_presence(device_id.to_string(), false, locked, location_tag, now_ms)
                .await
        {
            tracing::warn!(device_id = %device_id, "failed to mark node offline in store: {e:#}");
        }
    }

    /// Update presence metadata for the active `conn_id` of `device_id`.
    /// Sanitizes free-text hints and enforces any enrollment capability allowlist.
    pub async fn update_presence(&self, device_id: &str, conn_id: u64, presence: NodePresence) {
        let now_ms = store::unix_timestamp_ms();
        let sanitized_loc = sanitize_single_line(&presence.location_tag, MAX_LOCATION_TAG_CHARS);
        let sanitized_hint = presence
            .active_window_hint
            .as_deref()
            .map(|h| sanitize_single_line(h, MAX_WINDOW_HINT_CHARS))
            .filter(|h| !h.is_empty());

        let persisted = {
            let mut guard = self.inner.lock().expect("node registry mutex poisoned");
            let Some(node) = guard.by_id.get_mut(device_id) else {
                return;
            };
            if node.conn_id != conn_id {
                return;
            }
            let role_cap = NodeCapabilities::allowed_for_role(node.role);
            let effective_caps = match node.allowed_capabilities {
                Some(allowed) => presence.capabilities.intersect(role_cap).intersect(allowed),
                None => presence.capabilities.intersect(role_cap),
            };
            node.presence = NodePresence {
                locked: presence.locked,
                location_tag: sanitized_loc.clone(),
                idle_secs: presence.idle_secs,
                active_window_hint: sanitized_hint,
                capabilities: effective_caps,
            };
            let first_presence = !std::mem::replace(&mut node.presence_seen, true);
            node.last_seen_at_ms = now_ms;
            let desktop_ready =
                node.role == DeviceRole::HostNode && !presence.locked && effective_caps.present;
            if desktop_ready {
                self.desktop_ready.notify_one();
            }
            let flush_tx = (node.role == DeviceRole::Mobile && effective_caps.phone_notify)
                .then(|| node.tx.clone());
            if let Some(tx) = flush_tx {
                let mut remove_empty = false;
                if let Some(queue) = guard.pending_mobile_by_device.get_mut(device_id) {
                    queue.retain(|e| now_ms.saturating_sub(e.created_at_ms) <= MOBILE_PUSH_TTL_MS);
                    while let Some(entry) = queue.pop_front() {
                        if tx
                            .try_send(WsServerFrame::PushEvent {
                                event: Box::new(entry.event.clone()),
                            })
                            .is_err()
                        {
                            queue.push_front(entry);
                            break;
                        }
                    }
                    remove_empty = queue.is_empty();
                }
                if remove_empty {
                    guard.pending_mobile_by_device.remove(device_id);
                }

                guard
                    .recent_schedule_pushes
                    .retain(|e| now_ms.saturating_sub(e.created_at_ms) <= MOBILE_PUSH_TTL_MS);
                let mut cursor = guard
                    .mobile_schedule_cursor
                    .get(device_id)
                    .copied()
                    .unwrap_or(0);
                for entry in &guard.recent_schedule_pushes {
                    if entry.seq <= cursor {
                        continue;
                    }
                    if tx
                        .try_send(WsServerFrame::PushEvent {
                            event: Box::new(entry.event.clone()),
                        })
                        .is_ok()
                    {
                        cursor = entry.seq;
                    } else {
                        break;
                    }
                }
                if cursor > 0 {
                    guard
                        .mobile_schedule_cursor
                        .insert(device_id.to_string(), cursor);
                }
            }
            Some((presence.locked, sanitized_loc, first_presence))
        };

        if let Some((_, _, true)) = persisted {
            self.notify_host_link(HostLinkEvent::Online {
                device_id: device_id.to_string(),
            });
        }
        if let Some((locked, location_tag, _)) = persisted
            && let Err(e) = self
                .store
                .update_device_presence(device_id.to_string(), true, locked, location_tag, now_ms)
                .await
        {
            tracing::warn!(device_id = %device_id, "failed to persist node presence: {e:#}");
        }
    }

    /// List all currently connected desktop host nodes (`DeviceRole::HostNode`) in deterministic order.
    pub fn list_hosts(&self) -> Vec<HostSummary> {
        let guard = self.inner.lock().expect("node registry mutex poisoned");
        let mut hosts: Vec<HostSummary> = guard
            .by_id
            .values()
            .filter(|n| n.role == DeviceRole::HostNode)
            .map(LiveNode::summary)
            .collect();
        sort_summaries(&mut hosts);
        hosts
    }

    /// List all currently connected mobile nodes (`DeviceRole::Mobile`) in deterministic order.
    pub fn list_mobile(&self) -> Vec<HostSummary> {
        let guard = self.inner.lock().expect("node registry mutex poisoned");
        let mut mobiles: Vec<HostSummary> = guard
            .by_id
            .values()
            .filter(|n| n.role == DeviceRole::Mobile)
            .map(LiveNode::summary)
            .collect();
        sort_summaries(&mut mobiles);
        mobiles
    }

    /// List all currently connected devices (`HostNode` and `Mobile`) in deterministic order.
    pub fn list_all_devices(&self) -> Vec<HostSummary> {
        let guard = self.inner.lock().expect("node registry mutex poisoned");
        let mut devices: Vec<HostSummary> = guard.by_id.values().map(LiveNode::summary).collect();
        sort_summaries(&mut devices);
        devices
    }

    /// Resolve a live desktop host node (`DeviceRole::HostNode`) by exact `device_id`
    /// or case-insensitive `name`.
    pub fn resolve_host(&self, target: &str) -> Result<HostSummary, NodeErrorCode> {
        let guard = self.inner.lock().expect("node registry mutex poisoned");
        guard
            .resolve_id(target)
            .filter(|n| n.role == DeviceRole::HostNode)
            .map(LiveNode::summary)
            .ok_or(NodeErrorCode::Offline)
    }

    /// Resolve any live connected device (`HostNode` or `Mobile`) by exact `device_id`
    /// or case-insensitive `name`.
    pub fn resolve_device(&self, target: &str) -> Result<HostSummary, NodeErrorCode> {
        let guard = self.inner.lock().expect("node registry mutex poisoned");
        guard
            .resolve_id(target)
            .map(LiveNode::summary)
            .ok_or(NodeErrorCode::Offline)
    }

    /// Resolve the device to act on: the named one, or without a name the one the
    /// request came from (`InvalidArgument` when it came from none). An origin that
    /// is offline stays `Offline`: which device to use instead is for the agent to
    /// decide and to say, so it is never picked here.
    pub fn resolve_named_or_origin(
        &self,
        target: Option<&str>,
        origin_device_id: Option<&str>,
    ) -> Result<HostSummary, NodeErrorCode> {
        if let Some(name) = target.map(str::trim).filter(|s| !s.is_empty()) {
            return self.resolve_device(name);
        }
        let origin_id = origin_device_id.ok_or(NodeErrorCode::InvalidArgument)?;
        let guard = self.inner.lock().expect("node registry mutex poisoned");
        guard
            .by_id
            .get(origin_id)
            .map(LiveNode::summary)
            .ok_or(NodeErrorCode::Offline)
    }

    /// Resolve a live mobile device (`DeviceRole::Mobile`):
    /// 1. Explicit non-empty `target` (by `device_id` or case-insensitive `name`).
    /// 2. Originating `origin_device_id` if it matches a connected `Mobile`.
    /// 3. Sole connected `Mobile` device (`InvalidArgument` if multiple, `Offline` if none).
    pub fn resolve_mobile(
        &self,
        target: Option<&str>,
        origin_device_id: Option<&str>,
    ) -> Result<HostSummary, NodeErrorCode> {
        let guard = self.inner.lock().expect("node registry mutex poisoned");
        if let Some(t) = target.map(str::trim).filter(|s| !s.is_empty()) {
            return guard
                .resolve_id(t)
                .filter(|n| n.role == DeviceRole::Mobile)
                .map(LiveNode::summary)
                .ok_or(NodeErrorCode::Offline);
        }
        if let Some(origin_id) = origin_device_id
            && let Some(node) = guard.by_id.get(origin_id)
            && node.role == DeviceRole::Mobile
        {
            return Ok(node.summary());
        }
        let mobiles: Vec<HostSummary> = guard
            .by_id
            .values()
            .filter(|n| n.role == DeviceRole::Mobile)
            .map(LiveNode::summary)
            .collect();
        match mobiles.len() {
            1 => Ok(mobiles.into_iter().next().expect("checked len == 1")),
            0 => Err(NodeErrorCode::Offline),
            _ => Err(NodeErrorCode::InvalidArgument),
        }
    }

    /// Invoke a typed capability RPC on `target`, enforcing `SEC-4` (lane/actor),
    /// `SEC-5` (command deny list), capability availability, timeout, and
    /// metadata-only audit logging.
    ///
    /// `Ok` is what the node itself answered, also when that is its
    /// `NodeRpcResult::Error`. `Err(Offline)` and `Err(Timeout)` are not the
    /// node's word: the call may have arrived there and run all the same, as
    /// when the connection ended while it waited for its answer.
    pub async fn call_rpc(
        &self,
        target: &str,
        rpc: NodeRpc,
        auth_context: Option<&NodeExecAuth>,
        timeout: Duration,
    ) -> Result<NodeRpcResult, NodeErrorCode> {
        let now_ms = store::unix_timestamp_ms();
        let event_type = rpc_event_type(&rpc);

        // Server-side SEC-4: privileged host capabilities require an interactive
        // human Thread turn with a valid turn_id (and Exec and the file RPCs
        // never accept direct non-turn CLI coding auth).
        let auth_check: Option<fn(&NodeExecAuth) -> bool> = match rpc_required_auth(&rpc) {
            RequiredAuth::None => None,
            RequiredAuth::HumanThread => Some(is_human_thread_auth),
            RequiredAuth::HumanExec => Some(is_human_exec_auth),
        };
        if let Some(is_valid) = auth_check {
            let ctx_ok = auth_context.is_some_and(is_valid);
            let embedded_ok = match rpc_embedded_auth(&rpc) {
                Some(auth) => is_valid(auth) && auth_context.is_some_and(|ctx| ctx == auth),
                None => true,
            };
            if !ctx_ok || !embedded_ok {
                let target_device_id = self.resolve_device(target).ok().map(|h| h.device_id);
                let mut meta = rpc_metadata(&rpc);
                meta["reason"] = serde_json::json!("unauthorized_lane");
                if let Some(ctx) = auth_context {
                    meta["lane"] = serde_json::json!(ctx.lane.as_str());
                    meta["actor"] = serde_json::json!(actor_label(ctx.actor));
                }
                self.record_audit(
                    now_ms,
                    auth_context.map_or("unknown", |a| actor_label(a.actor)),
                    target_device_id,
                    audit_turn_id(auth_context),
                    event_type,
                    format!("{event_type} denied (unauthorized_lane)"),
                    AuditOutcome::Denied,
                    meta,
                )
                .await;
                return Err(NodeErrorCode::UnauthorizedLane);
            }
        }

        // Server-side SEC-5 defense-in-depth on Exec command deny list
        // (unconditionally merges MANDATORY_NODE_EXEC_DENY even if deny = []).
        if let NodeRpc::Exec { command, .. } = &rpc
            && let Some(denied_word) = self.deny_policy.denied_node_exec_word(command)
        {
            let target_device_id = self.resolve_host(target).ok().map(|h| h.device_id);
            let mut meta = rpc_metadata(&rpc);
            meta["reason"] = serde_json::json!("denied_command");
            meta["denied_word"] = serde_json::json!(denied_word);
            self.record_audit(
                now_ms,
                auth_context.map_or("unknown", |a| actor_label(a.actor)),
                target_device_id,
                audit_turn_id(auth_context),
                event_type,
                format!("{event_type} denied (policy)"),
                AuditOutcome::Denied,
                meta,
            )
            .await;
            return Err(NodeErrorCode::DeniedCommand);
        }

        let rpc_id = Uuid::new_v4().to_string();
        let (device_id, tx, rx) = {
            let mut guard = self.inner.lock().expect("node registry mutex poisoned");
            let Some(node) = guard.resolve_id(target) else {
                return Err(NodeErrorCode::Offline);
            };
            if !has_capability_for(&node.presence.capabilities, &rpc) {
                return Err(NodeErrorCode::UnsupportedCapability);
            }
            let device_id = node.device_id.clone();
            let conn_id = node.conn_id;
            let tx = node.tx.clone();
            let (resp_tx, resp_rx) = oneshot::channel();
            guard.pending_rpcs.insert(
                rpc_id.clone(),
                PendingRpc {
                    device_id: device_id.clone(),
                    conn_id,
                    tx: resp_tx,
                },
            );
            (device_id, tx, resp_rx)
        };
        let mut pending_guard = PendingRpcGuard {
            inner: Arc::clone(&self.inner),
            rpc_id: rpc_id.clone(),
            active: true,
        };

        let meta_base = rpc_metadata(&rpc);
        let send_frame = WsServerFrame::NodeRpcRequest {
            rpc_id: rpc_id.clone(),
            rpc: Box::new(rpc),
        };
        if tx.send(send_frame).await.is_err() {
            return Err(NodeErrorCode::Offline);
        }

        let outcome = tokio::time::timeout(timeout, rx).await;
        let result = match outcome {
            Ok(Ok(res)) => {
                pending_guard.disarm();
                Ok(res)
            }
            Ok(Err(_)) => Err(NodeErrorCode::Offline),
            Err(_) => Err(NodeErrorCode::Timeout),
        };
        drop(pending_guard);

        let mut meta = meta_base;
        if auth_context.is_some_and(|a| a.turn_id == DIRECT_HUMAN_CODING_TURN_ID) {
            meta["direct_human"] = serde_json::json!(true);
        }
        let (audit_outcome, summary) = match &result {
            Ok(NodeRpcResult::ExecOutput {
                exit_code,
                stdout,
                stderr,
                truncated,
                duration_ms,
            }) => {
                meta["exit_code"] = serde_json::json!(exit_code);
                meta["duration_ms"] = serde_json::json!(duration_ms);
                meta["stdout_bytes"] = serde_json::json!(stdout.len());
                meta["stderr_bytes"] = serde_json::json!(stderr.len());
                meta["truncated"] = serde_json::json!(truncated);
                (AuditOutcome::Ok, format!("{event_type} ok"))
            }
            Ok(NodeRpcResult::FileData { size, .. } | NodeRpcResult::FileWritten { size, .. }) => {
                meta["bytes"] = serde_json::json!(size);
                (AuditOutcome::Ok, format!("{event_type} ok"))
            }
            Ok(NodeRpcResult::CodingStarted { conv_id, .. }) => {
                meta["has_conv_id"] = serde_json::json!(conv_id.is_some());
                (AuditOutcome::Ok, format!("{event_type} ok"))
            }
            Ok(NodeRpcResult::CodingOutput {
                text, truncated, ..
            }) => {
                meta["output_bytes"] = serde_json::json!(text.len());
                meta["truncated"] = serde_json::json!(truncated);
                (AuditOutcome::Ok, format!("{event_type} ok"))
            }
            Ok(NodeRpcResult::CodingSessions { sessions }) => {
                meta["count"] = serde_json::json!(sessions.len());
                (AuditOutcome::Ok, format!("{event_type} ok"))
            }
            Ok(NodeRpcResult::CodingRepoCheck { exists, .. }) => {
                meta["exists"] = serde_json::json!(exists);
                (AuditOutcome::Ok, format!("{event_type} ok"))
            }
            Ok(NodeRpcResult::AgentStarted { reused_session }) => {
                meta["reused_session"] = serde_json::json!(reused_session);
                (AuditOutcome::Ok, format!("{event_type} ok"))
            }
            Ok(NodeRpcResult::AgentStatus { state }) => {
                meta["state"] = serde_json::json!(match state {
                    NodeAgentTaskState::Running { .. } => "running",
                    NodeAgentTaskState::Finished { .. } => "finished",
                    NodeAgentTaskState::Unknown => "unknown",
                });
                (AuditOutcome::Ok, format!("{event_type} ok"))
            }
            Ok(NodeRpcResult::PhoneJson { data }) => {
                meta["payload_bytes"] =
                    serde_json::json!(serde_json::to_string(data).map_or(0, |s| s.len()));
                (AuditOutcome::Ok, format!("{event_type} ok"))
            }
            Ok(NodeRpcResult::PhoneScreenshot {
                mime_type,
                data_base64,
                width,
                height,
                screen_width,
                screen_height,
                ..
            }) => {
                meta["mime_type"] = serde_json::json!(mime_type);
                meta["width"] = serde_json::json!(width);
                meta["height"] = serde_json::json!(height);
                if let Some(sw) = screen_width {
                    meta["screen_width"] = serde_json::json!(sw);
                }
                if let Some(sh) = screen_height {
                    meta["screen_height"] = serde_json::json!(sh);
                }
                meta["b64_bytes"] = serde_json::json!(data_base64.0.len());
                (AuditOutcome::Ok, format!("{event_type} ok"))
            }
            Ok(NodeRpcResult::Error { code, .. }) => {
                meta["error_code"] = serde_json::json!(code);
                let out = match code {
                    NodeErrorCode::UnauthorizedLane | NodeErrorCode::DeniedCommand => {
                        AuditOutcome::Denied
                    }
                    _ => AuditOutcome::Error,
                };
                (out, format!("{event_type} error ({code:?})"))
            }
            Ok(_) => (AuditOutcome::Ok, format!("{event_type} ok")),
            Err(code) => {
                meta["error_code"] = serde_json::json!(code);
                (
                    AuditOutcome::Error,
                    format!("{event_type} error ({code:?})"),
                )
            }
        };

        self.record_audit(
            store::unix_timestamp_ms(),
            auth_context.map_or("system", |a| actor_label(a.actor)),
            Some(device_id),
            audit_turn_id(auth_context),
            event_type,
            summary,
            audit_outcome,
            meta,
        )
        .await;

        result
    }

    /// Deliver a `NodeRpcResponse` frame to its pending waiter ONLY if the
    /// responding `(device_id, conn_id)` owns that `rpc_id`.
    pub fn resolve_rpc(
        &self,
        device_id: &str,
        conn_id: u64,
        rpc_id: &str,
        result: NodeRpcResult,
    ) -> bool {
        let pending = {
            let mut guard = self.inner.lock().expect("node registry mutex poisoned");
            let owned = guard
                .pending_rpcs
                .get(rpc_id)
                .is_some_and(|p| p.device_id == device_id && p.conn_id == conn_id);
            if !owned {
                tracing::warn!(
                    device_id = %device_id,
                    rpc_id = %rpc_id,
                    "dropped unsolicited or cross-node RPC response"
                );
                return false;
            }
            guard.pending_rpcs.remove(rpc_id)
        };
        if let Some(pending) = pending {
            let _ = pending.tx.send(result);
            true
        } else {
            false
        }
    }

    /// Push a [`PushEvent`] to a specific connected desktop host node (`DeviceRole::HostNode`) without blocking.
    pub fn push_event(&self, device_id: &str, event: PushEvent) -> bool {
        let tx = {
            let guard = self.inner.lock().expect("node registry mutex poisoned");
            guard
                .by_id
                .get(device_id)
                .filter(|n| n.role == DeviceRole::HostNode)
                .map(|n| n.tx.clone())
        };
        let Some(tx) = tx else {
            return false;
        };
        tx.try_send(WsServerFrame::PushEvent {
            event: Box::new(event),
        })
        .is_ok()
    }

    /// Broadcast a dismissal event to all connected desktop host nodes (`DeviceRole::HostNode`)
    /// (optionally excluding the node that originated the dismissal).
    pub fn broadcast_dismiss(
        &self,
        conversation_id: u64,
        turn_id: Option<u64>,
        reason: &str,
        exclude_device_id: Option<&str>,
    ) {
        let sanitized_reason = sanitize_single_line(reason, MAX_DISMISS_REASON_CHARS);
        let targets: Vec<mpsc::Sender<WsServerFrame>> = {
            let guard = self.inner.lock().expect("node registry mutex poisoned");
            guard
                .by_id
                .values()
                .filter(|n| {
                    n.role == DeviceRole::HostNode
                        && exclude_device_id.is_none_or(|ex| n.device_id != ex)
                })
                .map(|n| n.tx.clone())
                .collect()
        };
        let event = PushEvent::Dismiss {
            conversation_id,
            turn_id,
            reason: sanitized_reason,
        };
        for tx in targets {
            let _ = tx.try_send(WsServerFrame::PushEvent {
                event: Box::new(event.clone()),
            });
        }
    }

    /// Return `true` if `device_id` has registered as a [`DeviceRole::Mobile`] device.
    pub fn is_known_mobile(&self, device_id: &str) -> bool {
        let guard = self.inner.lock().expect("node registry mutex poisoned");
        guard.known_mobile_ids.contains(device_id)
    }

    /// Deliver a [`PushEvent`] to a specific [`DeviceRole::Mobile`] device advertising
    /// `phone_notify`, or buffer it per-device (bounded, TTL-expiring) until reconnect.
    ///
    /// Returns `true` when queued immediately onto a live WebSocket channel.
    pub fn deliver_to_mobile(&self, device_id: &str, event: PushEvent) -> bool {
        let mut guard = self.inner.lock().expect("node registry mutex poisoned");
        if let Some(node) = guard.by_id.get(device_id)
            && node.role == DeviceRole::Mobile
            && node.presence.capabilities.phone_notify
            && node
                .tx
                .try_send(WsServerFrame::PushEvent {
                    event: Box::new(event.clone()),
                })
                .is_ok()
        {
            return true;
        }
        let now_ms = store::unix_timestamp_ms();
        let (conversation_id, turn_id) = match &event {
            PushEvent::Present {
                conversation_id,
                turn_id,
                ..
            } => (*conversation_id, *turn_id),
            PushEvent::Dismiss {
                conversation_id,
                turn_id,
                ..
            } => (Some(*conversation_id), *turn_id),
            PushEvent::DraftDismiss { .. } | PushEvent::NotifyAck { .. } => (None, None),
        };
        let queue = guard
            .pending_mobile_by_device
            .entry(device_id.to_string())
            .or_default();
        queue.retain(|e| now_ms.saturating_sub(e.created_at_ms) <= MOBILE_PUSH_TTL_MS);
        while queue.len() >= MAX_PENDING_MOBILE_PER_DEVICE {
            queue.pop_front();
        }
        queue.push_back(PendingMobilePush {
            event,
            conversation_id,
            turn_id,
            created_at_ms: now_ms,
        });
        false
    }

    /// Record a scheduled [`PushEvent`] in the bounded replay buffer and push it to
    /// every currently online [`DeviceRole::Mobile`] device advertising `phone_notify`.
    ///
    /// Returns the number of online mobile devices that accepted the frame immediately.
    pub fn deliver_schedule_to_mobile(&self, event: PushEvent) -> usize {
        let mut guard = self.inner.lock().expect("node registry mutex poisoned");
        let now_ms = store::unix_timestamp_ms();
        guard
            .recent_schedule_pushes
            .retain(|e| now_ms.saturating_sub(e.created_at_ms) <= MOBILE_PUSH_TTL_MS);
        guard.next_schedule_seq = guard.next_schedule_seq.saturating_add(1);
        let seq = guard.next_schedule_seq;
        while guard.recent_schedule_pushes.len() >= MAX_RECENT_SCHEDULE_PUSHES {
            guard.recent_schedule_pushes.pop_front();
        }
        guard.recent_schedule_pushes.push_back(SequencedMobilePush {
            seq,
            event: event.clone(),
            created_at_ms: now_ms,
        });

        let mut delivered_ids = Vec::new();
        for (id, node) in &guard.by_id {
            if node.role == DeviceRole::Mobile
                && node.presence.capabilities.phone_notify
                && node
                    .tx
                    .try_send(WsServerFrame::PushEvent {
                        event: Box::new(event.clone()),
                    })
                    .is_ok()
            {
                delivered_ids.push(id.clone());
            }
        }
        let sent = delivered_ids.len();
        for id in delivered_ids {
            guard.mobile_schedule_cursor.insert(id, seq);
        }
        sent
    }

    /// Dismiss matching pending mobile notifications for `device_id`, and emit a
    /// live [`PushEvent::Dismiss`] frame when connected with `phone_notify`.
    pub fn dismiss_on_mobile(
        &self,
        device_id: &str,
        conversation_id: u64,
        turn_id: Option<u64>,
        reason: &str,
    ) {
        let sanitized_reason = sanitize_single_line(reason, MAX_DISMISS_REASON_CHARS);
        let mut guard = self.inner.lock().expect("node registry mutex poisoned");
        let mut remove_empty = false;
        if let Some(queue) = guard.pending_mobile_by_device.get_mut(device_id) {
            queue.retain(|entry| {
                entry.conversation_id != Some(conversation_id)
                    || turn_id.is_some_and(|t| entry.turn_id != Some(t))
            });
            remove_empty = queue.is_empty();
        }
        if remove_empty {
            guard.pending_mobile_by_device.remove(device_id);
        }
        if let Some(node) = guard.by_id.get(device_id)
            && node.role == DeviceRole::Mobile
            && node.presence.capabilities.phone_notify
        {
            let _ = node.tx.try_send(WsServerFrame::PushEvent {
                event: Box::new(PushEvent::Dismiss {
                    conversation_id,
                    turn_id,
                    reason: sanitized_reason,
                }),
            });
        }
    }

    /// Select the most active unlocked connected desktop (`DeviceRole::HostNode`) capable of `present`
    /// (lowest `idle_secs`, tie-breaking on latest `last_seen_at_ms`).
    pub fn active_unlocked_desktop(&self, exclude: &[String]) -> Option<HostSummary> {
        let guard = self.inner.lock().expect("node registry mutex poisoned");
        guard
            .by_id
            .values()
            .filter(|n| {
                n.role == DeviceRole::HostNode
                    && !n.presence.locked
                    && n.presence.capabilities.present
                    && !exclude.contains(&n.device_id)
            })
            .min_by(|a, b| {
                a.presence
                    .idle_secs
                    .cmp(&b.presence.idle_secs)
                    .then_with(|| b.last_seen_at_ms.cmp(&a.last_seen_at_ms))
                    .then_with(|| a.device_id.cmp(&b.device_id))
            })
            .map(LiveNode::summary)
    }

    /// The connected desktops that can do `rpc`: `first` if it is one of them,
    /// then an unlocked one before a locked one, and the one used last first.
    pub fn desktops_for(&self, rpc: &NodeRpc, first: Option<&str>) -> Vec<HostSummary> {
        let guard = self.inner.lock().expect("node registry mutex poisoned");
        let mut able: Vec<&LiveNode> = guard
            .by_id
            .values()
            .filter(|n| {
                n.role == DeviceRole::HostNode && has_capability_for(&n.presence.capabilities, rpc)
            })
            .collect();
        able.sort_by_key(|n| {
            (
                first != Some(n.device_id.as_str()),
                n.presence.locked,
                n.presence.idle_secs,
                std::cmp::Reverse(n.last_seen_at_ms),
                &n.device_id,
            )
        });
        able.into_iter().map(LiveNode::summary).collect()
    }

    /// Select the most active unlocked connected desktop (`DeviceRole::HostNode`) capable of `coding`
    /// (lowest `idle_secs`, tie-breaking on latest `last_seen_at_ms`).
    pub fn active_unlocked_coding_desktop(
        &self,
        exclude_device_id: Option<&str>,
    ) -> Option<HostSummary> {
        let guard = self.inner.lock().expect("node registry mutex poisoned");
        guard
            .by_id
            .values()
            .filter(|n| {
                n.role == DeviceRole::HostNode
                    && !n.presence.locked
                    && n.presence.capabilities.coding
                    && exclude_device_id.is_none_or(|ex| n.device_id != ex)
            })
            .min_by(|a, b| {
                a.presence
                    .idle_secs
                    .cmp(&b.presence.idle_secs)
                    .then_with(|| b.last_seen_at_ms.cmp(&a.last_seen_at_ms))
                    .then_with(|| a.device_id.cmp(&b.device_id))
            })
            .map(LiveNode::summary)
    }

    /// Immediately drop a revoked device from the registry, fail any pending
    /// RPCs, notify its socket to close, and mark `online = false`.
    pub async fn disconnect_revoked(&self, device_id: &str) {
        let now_ms = store::unix_timestamp_ms();
        let removed = {
            let mut guard = self.inner.lock().expect("node registry mutex poisoned");
            guard.fail_pending_for(device_id, None);
            guard.known_mobile_ids.remove(device_id);
            guard.pending_mobile_by_device.remove(device_id);
            guard.mobile_schedule_cursor.remove(device_id);
            if let Some(mut node) = guard.by_id.remove(device_id) {
                guard.remove_name_if_matches(&node.name, device_id);
                Some((
                    node.replace_tx.take(),
                    node.presence.locked,
                    node.presence.location_tag,
                ))
            } else {
                None
            }
        };

        self.notify_host_link(HostLinkEvent::Revoked {
            device_id: device_id.to_string(),
        });

        if let Some((replace_tx, locked, location_tag)) = removed {
            if let Some(tx) = replace_tx {
                let _ = tx.send(DisconnectReason::Revoked);
            }
            if let Err(e) = self
                .store
                .update_device_presence(device_id.to_string(), false, locked, location_tag, now_ms)
                .await
            {
                tracing::warn!(
                    device_id = %device_id,
                    "failed to mark revoked node offline in store: {e:#}"
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn record_audit(
        &self,
        created_at: i64,
        actor: &str,
        device_id: Option<String>,
        turn_id: Option<u64>,
        event_type: &str,
        summary: String,
        outcome: AuditOutcome,
        meta: serde_json::Value,
    ) {
        if let Err(e) = self
            .store
            .append_audit_event(NewAuditEvent {
                created_at,
                actor: actor.to_string(),
                device_id,
                turn_id,
                event_type: event_type.to_string(),
                summary,
                outcome,
                meta,
            })
            .await
        {
            tracing::warn!(event_type, "failed to append node audit event: {e:#}");
        }
    }
}

/// Extract metadata-only `(argv0, cmd_sha256)` for audit logging.
/// Never returns command arguments or full command lines.
pub(crate) fn exec_command_metadata(command: &str) -> (String, String) {
    let argv0 = crate::policy::command_words(command, 0)
        .into_iter()
        .next()
        .unwrap_or_default();
    let argv0_clean = sanitize_single_line(&argv0, 64);
    let sha = hex::encode(Sha256::digest(command.as_bytes()));
    (argv0_clean, sha)
}

/// What audit entries hold instead of a file path.
pub(crate) fn path_sha256(path: &str) -> String {
    hex::encode(Sha256::digest(path.as_bytes()))
}

/// Strip control characters (including newlines), trim, and bound char count.
pub(crate) fn sanitize_single_line(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(max_chars)
        .collect()
}

fn is_human_thread_auth(auth: &NodeExecAuth) -> bool {
    auth.actor == Actor::Human && auth.lane == Lane::Thread && auth.turn_id > 0
}

fn is_human_exec_auth(auth: &NodeExecAuth) -> bool {
    is_human_thread_auth(auth) && auth.turn_id != DIRECT_HUMAN_CODING_TURN_ID
}

fn audit_turn_id(auth: Option<&NodeExecAuth>) -> Option<u64> {
    auth.map(|a| a.turn_id)
        .filter(|&t| t > 0 && t != DIRECT_HUMAN_CODING_TURN_ID)
}

fn sort_summaries(list: &mut [HostSummary]) {
    list.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.device_id.cmp(&b.device_id))
    });
}

/// The auth an RPC carries for the node's own check. No `_` arm here and in
/// [`rpc_required_auth`]: a new RPC must not compile until it is classified,
/// or it would skip `SEC-4` silently.
fn rpc_embedded_auth(rpc: &NodeRpc) -> Option<&NodeExecAuth> {
    match rpc {
        NodeRpc::Exec { auth, .. }
        | NodeRpc::ReadFile { auth, .. }
        | NodeRpc::WriteFile { auth, .. }
        | NodeRpc::CodingStart { auth, .. }
        | NodeRpc::CodingSend { auth, .. }
        | NodeRpc::CodingAnswer { auth, .. }
        | NodeRpc::CodingTakeover { auth, .. }
        | NodeRpc::CodingHandback { auth, .. }
        | NodeRpc::CodingStop { auth, .. }
        | NodeRpc::CodingOutput { auth, .. }
        | NodeRpc::AgentStart { auth, .. }
        | NodeRpc::AgentCancel { auth, .. }
        | NodeRpc::AgentStatus { auth, .. }
        | NodeRpc::PhoneClock { auth, .. }
        | NodeRpc::PhoneDevice { auth, .. }
        | NodeRpc::PhoneNotifications { auth, .. }
        | NodeRpc::PhoneUi { auth, .. } => Some(auth),
        NodeRpc::GatherContext { .. }
        | NodeRpc::Present { .. }
        | NodeRpc::DismissNotification { .. }
        | NodeRpc::ClipboardCopy { .. }
        | NodeRpc::OpenUrl { .. }
        | NodeRpc::PlayAlbum { .. }
        | NodeRpc::SetLights { .. }
        | NodeRpc::OpenViewer { .. }
        | NodeRpc::CodingDiscover { .. }
        | NodeRpc::CodingCheckRepo { .. } => None,
    }
}

fn actor_label(actor: Actor) -> &'static str {
    match actor {
        Actor::Human => "human",
        Actor::Automated => "automated",
    }
}

/// Who may cause an RPC (`SEC-4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequiredAuth {
    /// Anyone who reaches the registry.
    None,
    /// [`is_human_thread_auth`]: also a coding request a person made directly.
    HumanThread,
    /// [`is_human_exec_auth`]: only a running turn.
    HumanExec,
}

fn rpc_required_auth(rpc: &NodeRpc) -> RequiredAuth {
    match rpc {
        // The check looks at the auth's shape, not at whether its turn still
        // runs: a host agent task outlives the turn that started it, and its
        // cancel and status carry that same auth.
        NodeRpc::Exec { .. }
        | NodeRpc::ReadFile { .. }
        | NodeRpc::WriteFile { .. }
        | NodeRpc::AgentStart { .. }
        | NodeRpc::AgentCancel { .. }
        | NodeRpc::AgentStatus { .. } => RequiredAuth::HumanExec,
        NodeRpc::ClipboardCopy { .. }
        | NodeRpc::OpenUrl { .. }
        | NodeRpc::PlayAlbum { .. }
        | NodeRpc::SetLights { .. }
        | NodeRpc::OpenViewer { .. }
        | NodeRpc::CodingStart { .. }
        | NodeRpc::CodingSend { .. }
        | NodeRpc::CodingAnswer { .. }
        | NodeRpc::CodingTakeover { .. }
        | NodeRpc::CodingHandback { .. }
        | NodeRpc::CodingStop { .. }
        | NodeRpc::CodingOutput { .. }
        | NodeRpc::PhoneClock { .. }
        | NodeRpc::PhoneDevice { .. }
        | NodeRpc::PhoneNotifications { .. }
        | NodeRpc::PhoneUi { .. } => RequiredAuth::HumanThread,
        NodeRpc::GatherContext { .. }
        | NodeRpc::Present { .. }
        | NodeRpc::DismissNotification { .. }
        | NodeRpc::CodingDiscover { .. }
        | NodeRpc::CodingCheckRepo { .. } => RequiredAuth::None,
    }
}

fn rpc_event_type(rpc: &NodeRpc) -> &'static str {
    match rpc {
        NodeRpc::GatherContext { .. } => "node.gather_context",
        NodeRpc::Present { .. } => "node.present",
        NodeRpc::DismissNotification { .. } => "node.dismiss",
        NodeRpc::ClipboardCopy { .. } => "node.clipboard_copy",
        NodeRpc::OpenUrl { .. } => "node.open_url",
        NodeRpc::PlayAlbum { .. } => "node.play_album",
        NodeRpc::SetLights { .. } => "node.set_lights",
        NodeRpc::OpenViewer { .. } => "node.open_viewer",
        NodeRpc::Exec { .. } => "node.exec",
        NodeRpc::ReadFile { .. } => "node.read_file",
        NodeRpc::WriteFile { .. } => "node.write_file",
        NodeRpc::CodingStart { .. } => "node.coding_start",
        NodeRpc::CodingSend { .. } => "node.coding_send",
        NodeRpc::CodingAnswer { .. } => "node.coding_answer",
        NodeRpc::CodingTakeover { .. } => "node.coding_takeover",
        NodeRpc::CodingHandback { .. } => "node.coding_handback",
        NodeRpc::CodingStop { .. } => "node.coding_stop",
        NodeRpc::CodingOutput { .. } => "node.coding_output",
        NodeRpc::CodingDiscover { .. } => "node.coding_discover",
        NodeRpc::CodingCheckRepo { .. } => "node.coding_check_repo",
        NodeRpc::AgentStart { .. } => "node.agent_start",
        NodeRpc::AgentCancel { .. } => "node.agent_cancel",
        NodeRpc::AgentStatus { .. } => "node.agent_status",
        NodeRpc::PhoneClock { .. } => "node.phone_clock",
        NodeRpc::PhoneDevice { .. } => "node.phone_device",
        NodeRpc::PhoneNotifications { .. } => "node.phone_notifications",
        NodeRpc::PhoneUi { .. } => "node.phone_ui",
    }
}

fn has_capability_for(caps: &NodeCapabilities, rpc: &NodeRpc) -> bool {
    match rpc {
        NodeRpc::GatherContext { .. } => caps.gather_context,
        NodeRpc::Present { .. } => caps.present,
        NodeRpc::DismissNotification { .. } => caps.dismiss,
        NodeRpc::ClipboardCopy { .. } => caps.clipboard_copy,
        NodeRpc::OpenUrl { .. } => caps.open_url,
        NodeRpc::PlayAlbum { .. } => caps.play_album,
        NodeRpc::SetLights { .. } => caps.lights,
        NodeRpc::OpenViewer { .. } => caps.open_viewer,
        NodeRpc::Exec { .. } => caps.exec,
        NodeRpc::ReadFile { .. } => caps.file_read,
        NodeRpc::WriteFile { .. } => caps.file_write,
        NodeRpc::CodingStart { .. }
        | NodeRpc::CodingSend { .. }
        | NodeRpc::CodingAnswer { .. }
        | NodeRpc::CodingTakeover { .. }
        | NodeRpc::CodingHandback { .. }
        | NodeRpc::CodingStop { .. }
        | NodeRpc::CodingOutput { .. }
        | NodeRpc::CodingDiscover { .. }
        | NodeRpc::CodingCheckRepo { .. } => caps.coding,
        NodeRpc::AgentStart { .. } | NodeRpc::AgentCancel { .. } | NodeRpc::AgentStatus { .. } => {
            caps.agent
        }
        NodeRpc::PhoneClock { action, .. } => {
            caps.phone_clock
                && (!matches!(action, PhoneClockAction::Stopwatch { .. }) || caps.phone_ui)
        }
        NodeRpc::PhoneDevice { .. } => caps.phone_device,
        NodeRpc::PhoneNotifications { .. } => caps.phone_notifications,
        NodeRpc::PhoneUi { .. } => caps.phone_ui,
    }
}

/// Metadata-only JSON summary for `audit_log` (never contains command args,
/// stdout/stderr, file paths or contents, clipboard text, viewer markdown, URL
/// queries, prompts, answers, or coding outputs).
fn rpc_metadata(rpc: &NodeRpc) -> serde_json::Value {
    match rpc {
        NodeRpc::Exec { command, .. } => {
            let (argv0, cmd_sha256) = exec_command_metadata(command);
            serde_json::json!({
                "argv0": argv0,
                "cmd_sha256": cmd_sha256,
            })
        }
        NodeRpc::ReadFile { path, .. } => serde_json::json!({
            "path_sha256": path_sha256(path),
        }),
        NodeRpc::WriteFile {
            path,
            data_base64,
            overwrite,
            create_dirs,
            mode,
            ..
        } => serde_json::json!({
            "path_sha256": path_sha256(path),
            "bytes": data_base64.decoded_len(),
            "overwrite": overwrite,
            "create_dirs": create_dirs,
            "mode": mode.map(|m| format!("{m:04o}")),
        }),
        NodeRpc::OpenUrl { url } => {
            let parsed = url::Url::parse(url).ok();
            serde_json::json!({
                "scheme": parsed.as_ref().map(|u| u.scheme().to_string()).unwrap_or_default(),
                "host": parsed.as_ref().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default(),
            })
        }
        NodeRpc::PlayAlbum { .. } => serde_json::json!({}),
        NodeRpc::SetLights { change } => serde_json::json!({ "what": change.as_str() }),
        NodeRpc::ClipboardCopy { text } => serde_json::json!({ "bytes": text.len() }),
        NodeRpc::OpenViewer { markdown, .. } => serde_json::json!({ "bytes": markdown.len() }),
        NodeRpc::GatherContext { include_browser } => {
            serde_json::json!({ "include_browser": include_browser })
        }
        NodeRpc::Present { item } => serde_json::json!({
            "kind": item.kind,
            "speak": item.speak,
        }),
        NodeRpc::DismissNotification {
            conversation_id,
            turn_id,
            ..
        } => serde_json::json!({
            "conversation_id": conversation_id,
            "turn_id": turn_id,
        }),
        NodeRpc::CodingStart {
            session_id,
            cli,
            prompt,
            resume_conv_id,
            ..
        } => serde_json::json!({
            "session_id": session_id,
            "cli": cli,
            "prompt_bytes": prompt.len(),
            "resume": resume_conv_id.is_some(),
        }),
        NodeRpc::CodingSend {
            session_id, prompt, ..
        } => serde_json::json!({
            "session_id": session_id,
            "prompt_bytes": prompt.len(),
        }),
        NodeRpc::CodingAnswer {
            session_id, action, ..
        } => serde_json::json!({
            "session_id": session_id,
            "action": action,
        }),
        NodeRpc::CodingTakeover {
            session_id, cli, ..
        } => serde_json::json!({
            "session_id": session_id,
            "cli": cli,
        }),
        NodeRpc::CodingHandback {
            session_id,
            cli,
            followup_prompt,
            ..
        } => serde_json::json!({
            "session_id": session_id,
            "cli": cli,
            "has_followup": followup_prompt.as_deref().is_some_and(|s| !s.trim().is_empty()),
        }),
        NodeRpc::CodingStop { session_id, .. } => serde_json::json!({
            "session_id": session_id,
        }),
        NodeRpc::CodingOutput {
            session_id, tail, ..
        } => serde_json::json!({
            "session_id": session_id,
            "tail": tail,
        }),
        NodeRpc::CodingDiscover { limit, query } => serde_json::json!({
            "limit": limit,
            "has_query": query.as_deref().is_some_and(|s| !s.trim().is_empty()),
        }),
        NodeRpc::CodingCheckRepo { path, repo_slug } => serde_json::json!({
            "has_path": path.is_some(),
            "has_repo_slug": repo_slug.is_some(),
        }),
        NodeRpc::AgentStart {
            task_id,
            conversation_id,
            prompt,
            cwd,
            profile,
            new_session,
            ..
        } => serde_json::json!({
            "task_id": task_id,
            "conversation_id": conversation_id,
            "prompt_bytes": prompt.len(),
            "has_cwd": cwd.is_some(),
            "has_profile": profile.is_some(),
            "new_session": new_session,
        }),
        NodeRpc::AgentCancel { task_id, .. } | NodeRpc::AgentStatus { task_id, .. } => {
            serde_json::json!({ "task_id": task_id })
        }
        NodeRpc::PhoneClock { action, .. } => match action {
            PhoneClockAction::SetAlarm { .. } => serde_json::json!({ "op": "set_alarm" }),
            PhoneClockAction::DismissAlarm { .. } => serde_json::json!({ "op": "dismiss_alarm" }),
            PhoneClockAction::SnoozeAlarm => serde_json::json!({ "op": "snooze_alarm" }),
            PhoneClockAction::ShowAlarms => serde_json::json!({ "op": "show_alarms" }),
            PhoneClockAction::SetTimer { length_seconds, .. } => serde_json::json!({
                "op": "set_timer",
                "length_seconds": length_seconds,
            }),
            PhoneClockAction::DismissTimer => serde_json::json!({ "op": "dismiss_timer" }),
            PhoneClockAction::ShowTimers => serde_json::json!({ "op": "show_timers" }),
            PhoneClockAction::Stopwatch { command } => serde_json::json!({
                "op": "stopwatch",
                "command": command,
            }),
        },
        NodeRpc::PhoneDevice { action, .. } => match action {
            PhoneDeviceAction::GetState => serde_json::json!({ "op": "get_state" }),
            PhoneDeviceAction::SetVolume {
                stream,
                level_percent,
                delta_steps,
                mute,
            } => serde_json::json!({
                "op": "set_volume",
                "stream": stream,
                "has_level": level_percent.is_some(),
                "has_delta": delta_steps.is_some(),
                "mute": mute,
            }),
            PhoneDeviceAction::SetRingerMode { mode } => serde_json::json!({
                "op": "set_ringer_mode",
                "mode": mode,
            }),
            PhoneDeviceAction::MediaControl { command } => serde_json::json!({
                "op": "media_control",
                "command": command,
            }),
            PhoneDeviceAction::SetDnd { mode } => serde_json::json!({
                "op": "set_dnd",
                "mode": mode,
            }),
            PhoneDeviceAction::SetFlashlight { enabled } => serde_json::json!({
                "op": "set_flashlight",
                "enabled": enabled,
            }),
            PhoneDeviceAction::SetBrightness {
                level_percent,
                auto,
            } => serde_json::json!({
                "op": "set_brightness",
                "has_level": level_percent.is_some(),
                "auto": auto,
            }),
            PhoneDeviceAction::SetScreenTimeout { seconds } => serde_json::json!({
                "op": "set_screen_timeout",
                "seconds": seconds,
            }),
            PhoneDeviceAction::ListApps { query, limit } => serde_json::json!({
                "op": "list_apps",
                "has_query": query.as_deref().is_some_and(|s| !s.trim().is_empty()),
                "limit": limit,
            }),
            PhoneDeviceAction::LaunchApp {
                package_name,
                app_name,
            } => serde_json::json!({
                "op": "launch_app",
                "has_package": package_name.is_some(),
                "has_app_name": app_name.is_some(),
            }),
            PhoneDeviceAction::OpenIntent {
                action,
                uri,
                package_name,
                mime_type,
                extras,
            } => serde_json::json!({
                "op": "open_intent",
                "action": sanitize_single_line(action, 128),
                "has_uri": uri.is_some(),
                "has_package": package_name.is_some(),
                "has_mime_type": mime_type.is_some(),
                "extras_count": extras.as_ref().map_or(0, |m| m.len()),
            }),
        },
        NodeRpc::PhoneNotifications { action, .. } => match action {
            PhoneNotificationAction::List {
                package_name,
                limit,
            } => serde_json::json!({
                "op": "list",
                "has_package": package_name.is_some(),
                "limit": limit,
            }),
            PhoneNotificationAction::Dismiss { key } => serde_json::json!({
                "op": "dismiss",
                "key_bytes": key.len(),
            }),
            PhoneNotificationAction::DismissAll => serde_json::json!({ "op": "dismiss_all" }),
            PhoneNotificationAction::Reply { key, text } => serde_json::json!({
                "op": "reply",
                "key_bytes": key.len(),
                "text_bytes": text.len(),
            }),
            PhoneNotificationAction::InvokeAction { key, action_index } => serde_json::json!({
                "op": "invoke_action",
                "key_bytes": key.len(),
                "action_index": action_index,
            }),
        },
        NodeRpc::PhoneUi { action, .. } => match action {
            PhoneUiAction::CaptureTree {
                max_nodes,
                include_non_interactive,
            } => serde_json::json!({
                "op": "capture_tree",
                "max_nodes": max_nodes,
                "include_non_interactive": include_non_interactive,
            }),
            PhoneUiAction::ClickNode {
                index,
                long_click,
                return_tree,
                ..
            } => serde_json::json!({
                "op": "click_node",
                "index": index,
                "long_click": long_click,
                "return_tree": return_tree,
            }),
            PhoneUiAction::TapNode {
                index,
                long_click,
                count,
                return_tree,
                ..
            } => serde_json::json!({
                "op": "tap_node",
                "index": index,
                "long_click": long_click,
                "count": count,
                "return_tree": return_tree,
            }),
            PhoneUiAction::SetText {
                index,
                text,
                submit,
                return_tree,
                ..
            } => serde_json::json!({
                "op": "set_text",
                "index": index,
                "text_bytes": text.len(),
                "submit": submit,
                "return_tree": return_tree,
            }),
            PhoneUiAction::ScrollNode {
                index,
                direction,
                return_tree,
                ..
            } => serde_json::json!({
                "op": "scroll_node",
                "index": index,
                "direction": direction,
                "return_tree": return_tree,
            }),
            PhoneUiAction::Tap {
                duration_ms,
                count,
                return_tree,
                ..
            } => serde_json::json!({
                "op": "tap",
                "duration_ms": duration_ms,
                "count": count,
                "return_tree": return_tree,
            }),
            PhoneUiAction::Swipe {
                duration_ms,
                return_tree,
                ..
            } => serde_json::json!({
                "op": "swipe",
                "duration_ms": duration_ms,
                "return_tree": return_tree,
            }),
            PhoneUiAction::GesturePath {
                strokes,
                pause_ms,
                simultaneous,
                return_tree,
                ..
            } => serde_json::json!({
                "op": "gesture_path",
                "stroke_count": strokes.len(),
                "point_count": strokes.iter().map(|s| s.points.len()).sum::<usize>(),
                "pause_ms": pause_ms,
                "simultaneous": simultaneous,
                "return_tree": return_tree,
            }),
            PhoneUiAction::Pinch {
                start_distance,
                end_distance,
                rotation_deg,
                duration_ms,
                return_tree,
                ..
            } => serde_json::json!({
                "op": "pinch",
                "start_distance": start_distance,
                "end_distance": end_distance,
                "rotation_deg": rotation_deg,
                "duration_ms": duration_ms,
                "return_tree": return_tree,
            }),
            PhoneUiAction::GlobalAction {
                action,
                return_tree,
                ..
            } => serde_json::json!({
                "op": "global_action",
                "action": action,
                "return_tree": return_tree,
            }),
            PhoneUiAction::HideKeyboard { return_tree, .. } => serde_json::json!({
                "op": "hide_keyboard",
                "return_tree": return_tree,
            }),
            PhoneUiAction::WaitMs { ms } => serde_json::json!({
                "op": "wait_ms",
                "ms": ms,
            }),
            PhoneUiAction::Screenshot { max_width, quality } => serde_json::json!({
                "op": "screenshot",
                "max_width": max_width,
                "quality": quality,
            }),
            PhoneUiAction::WaitForUi {
                text_contains,
                text_any,
                text_absent,
                package_name,
                ime_visible,
                timeout_ms,
            } => serde_json::json!({
                "op": "wait_for_ui",
                "has_text_filter": text_contains.is_some(),
                "text_any_count": text_any.as_ref().map_or(0, Vec::len),
                "has_text_absent": text_absent.is_some(),
                "has_package": package_name.is_some(),
                "has_ime_visible": ime_visible.is_some(),
                "timeout_ms": timeout_ms,
            }),
            PhoneUiAction::Batch {
                steps,
                stop_on_error,
                return_tree,
                ..
            } => serde_json::json!({
                "op": "batch",
                "step_count": steps.len(),
                "stop_on_error": stop_on_error,
                "return_tree": return_tree,
            }),
            PhoneUiAction::ScrollCollect {
                direction,
                max_swipes,
                swipe_percent,
                settle_ms,
                stop_on_unchanged,
                stop_when_text,
                view_ids,
                return_tree,
                ..
            } => serde_json::json!({
                "op": "scroll_collect",
                "direction": direction,
                "max_swipes": max_swipes,
                "swipe_percent": swipe_percent,
                "settle_ms": settle_ms,
                "stop_on_unchanged": stop_on_unchanged,
                "has_stop_when_text": stop_when_text.is_some(),
                "view_id_count": view_ids.as_ref().map_or(0, Vec::len),
                "return_tree": return_tree,
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::History;
    use crate::store::{DeviceRole, NewDevice};

    async fn test_store() -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!(
            "hc-nodes-unit-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (store, _) = Store::open(&dir, &History::default()).unwrap();
        (dir, store)
    }

    fn test_device(id: &str, name: &str, caps: Vec<String>) -> AuthenticatedDevice {
        AuthenticatedDevice {
            id: id.to_string(),
            name: name.to_string(),
            role: DeviceRole::HostNode,
            platform: "linux".to_string(),
            capabilities: caps,
            cert_serial: format!("serial-{id}"),
            cert_fingerprint: format!("fp-{id}"),
        }
    }

    async fn seed_device(store: &Store, dev: &AuthenticatedDevice) {
        store
            .upsert_device(NewDevice {
                id: dev.id.clone(),
                name: dev.name.clone(),
                role: dev.role,
                platform: dev.platform.clone(),
                cert_serial: Some(dev.cert_serial.clone()),
                cert_fingerprint: Some(dev.cert_fingerprint.clone()),
                capabilities: dev.capabilities.clone(),
                created_at: store::unix_timestamp_ms(),
            })
            .await
            .unwrap();
    }

    fn all_caps() -> NodeCapabilities {
        NodeCapabilities {
            gather_context: true,
            present: true,
            dismiss: true,
            clipboard_copy: true,
            open_url: true,
            open_viewer: true,
            exec: true,
            tts: true,
            coding: true,
            phone_clock: false,
            phone_device: false,
            phone_notifications: false,
            phone_ui: false,
            phone_notify: false,
            file_read: true,
            file_write: true,
            agent: true,
            play_album: true,
            lights: true,
        }
    }

    fn human_auth(turn_id: u64) -> NodeExecAuth {
        NodeExecAuth {
            turn_id,
            conversation_id: 1,
            actor: Actor::Human,
            lane: Lane::Thread,
        }
    }

    #[tokio::test]
    async fn register_replace_unregister_and_presence_sanitization() {
        let (dir, store) = test_store().await;
        let reg = NodeRegistry::new(store.clone(), Policy::new(&["sudo".to_string()]));
        let dev = test_device(
            "dev-a",
            "Workstation",
            vec!["present".into(), "exec".into()],
        );
        seed_device(&store, &dev).await;

        let (tx1, _rx1) = mpsc::channel(8);
        let (conn1, replace1) = reg.register(&dev, tx1).await;
        assert_eq!(reg.list_hosts().len(), 1);
        assert_eq!(reg.resolve_host("workstation").unwrap().device_id, "dev-a");

        let (tx2, _rx2) = mpsc::channel(8);
        let (conn2, _replace2) = reg.register(&dev, tx2).await;
        assert_ne!(conn1, conn2);
        // Old connection received replace signal.
        assert!(replace1.await.is_ok());

        // Stale unregister must NOT drop live conn2.
        reg.unregister("dev-a", conn1).await;
        assert_eq!(reg.list_hosts().len(), 1);
        assert!(store::get_device(&dir, "dev-a").unwrap().unwrap().online);

        // Presence sanitizes control chars and intersects enrollment allowlist.
        reg.update_presence(
            "dev-a",
            conn2,
            NodePresence {
                locked: false,
                location_tag: "office\n\t\r".repeat(20),
                idle_secs: 7,
                active_window_hint: Some("editor\x07title".to_string()),
                capabilities: all_caps(),
            },
        )
        .await;
        let host = reg.resolve_host("dev-a").unwrap();
        assert!(!host.location_tag.contains('\n'));
        assert!(host.location_tag.chars().count() <= MAX_LOCATION_TAG_CHARS);
        assert_eq!(host.active_window_hint.as_deref(), Some("editortitle"));
        assert!(host.capabilities.present);
        assert!(host.capabilities.exec);
        assert!(!host.capabilities.clipboard_copy);

        // Active unregister marks offline.
        reg.unregister("dev-a", conn2).await;
        assert!(reg.list_hosts().is_empty());
        assert!(!store::get_device(&dir, "dev-a").unwrap().unwrap().online);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn sec4_sec5_and_cross_node_rpc_spoofing_guards() {
        let (dir, store) = test_store().await;
        let reg = NodeRegistry::new(store.clone(), Policy::new(&["sudo".to_string()]));
        let dev_a = test_device("dev-a", "alpha", vec![]);
        let dev_b = test_device("dev-b", "beta", vec![]);
        seed_device(&store, &dev_a).await;
        seed_device(&store, &dev_b).await;

        let (tx_a, mut rx_a) = mpsc::channel(8);
        let (conn_a, _) = reg.register(&dev_a, tx_a).await;
        reg.update_presence(
            "dev-a",
            conn_a,
            NodePresence {
                locked: false,
                location_tag: "desk".to_string(),
                idle_secs: 5,
                active_window_hint: None,
                capabilities: all_caps(),
            },
        )
        .await;

        let (tx_b, _rx_b) = mpsc::channel(8);
        let (conn_b, _) = reg.register(&dev_b, tx_b).await;

        // SEC-4: Automated/Restricted/Caller/missing auth denied on privileged RPCs.
        for bad_auth in [
            None,
            Some(NodeExecAuth {
                turn_id: 10,
                conversation_id: 1,
                actor: Actor::Automated,
                lane: Lane::Thread,
            }),
            Some(NodeExecAuth {
                turn_id: 10,
                conversation_id: 1,
                actor: Actor::Human,
                lane: Lane::Restricted,
            }),
            Some(NodeExecAuth {
                turn_id: 0,
                conversation_id: 1,
                actor: Actor::Human,
                lane: Lane::Thread,
            }),
        ] {
            let err = reg
                .call_rpc(
                    "alpha",
                    NodeRpc::Exec {
                        command: "echo secret-arg".to_string(),
                        cwd: None,
                        timeout_secs: Some(5),
                        auth: bad_auth.clone().unwrap_or_else(|| human_auth(10)),
                    },
                    bad_auth.as_ref(),
                    Duration::from_secs(2),
                )
                .await
                .unwrap_err();
            assert_eq!(err, NodeErrorCode::UnauthorizedLane);
        }

        // SEC-5: Deny list blocks `sudo` even for Human Thread turns, without logging args.
        let secret_cmd = "sudo cat /tmp/TOP_SECRET_TOKEN_XYZ";
        let err = reg
            .call_rpc(
                "alpha",
                NodeRpc::Exec {
                    command: secret_cmd.to_string(),
                    cwd: None,
                    timeout_secs: Some(5),
                    auth: human_auth(11),
                },
                Some(&human_auth(11)),
                Duration::from_secs(2),
            )
            .await
            .unwrap_err();
        assert_eq!(err, NodeErrorCode::DeniedCommand);

        let audits = store::list_audit_events(&dir, 20).unwrap();
        assert!(!audits.is_empty());
        let audits_json = serde_json::to_string(&audits).unwrap();
        assert!(!audits_json.contains("TOP_SECRET_TOKEN_XYZ"));
        assert!(!audits_json.contains("secret-arg"));
        assert!(audits.iter().any(|a| a.outcome == AuditOutcome::Denied));

        // Cross-node RPC response spoofing guard.
        let reg_c = reg.clone();
        let auth = human_auth(12);
        let call_task = tokio::spawn(async move {
            reg_c
                .call_rpc(
                    "alpha",
                    NodeRpc::Exec {
                        command: "echo hello".to_string(),
                        cwd: None,
                        timeout_secs: Some(5),
                        auth: auth.clone(),
                    },
                    Some(&auth),
                    Duration::from_secs(5),
                )
                .await
        });

        let rpc_id = match rx_a.recv().await.unwrap() {
            WsServerFrame::NodeRpcRequest { rpc_id, .. } => rpc_id,
            other => panic!("expected NodeRpcRequest, got {other:?}"),
        };

        // dev-b tries to spoof dev-a's response -> rejected.
        assert!(!reg.resolve_rpc(
            "dev-b",
            conn_b,
            &rpc_id,
            NodeRpcResult::ExecOutput {
                exit_code: Some(0),
                stdout: "spoofed".to_string(),
                stderr: String::new(),
                truncated: false,
                duration_ms: 1,
            },
        ));
        // Wrong conn_id for dev-a -> rejected.
        assert!(!reg.resolve_rpc("dev-a", conn_a + 99, &rpc_id, NodeRpcResult::Ok));
        // Legitimate owner resolves cleanly.
        assert!(reg.resolve_rpc(
            "dev-a",
            conn_a,
            &rpc_id,
            NodeRpcResult::ExecOutput {
                exit_code: Some(0),
                stdout: "real".to_string(),
                stderr: String::new(),
                truncated: false,
                duration_ms: 3,
            },
        ));

        match call_task.await.unwrap().unwrap() {
            NodeRpcResult::ExecOutput { stdout, .. } => assert_eq!(stdout, "real"),
            other => panic!("unexpected result: {other:?}"),
        }

        // Verify metadata-only audit does not leak stdout ("real") or full cmd.
        let audits = store::list_audit_events(&dir, 5).unwrap();
        let latest = serde_json::to_string(&audits[0]).unwrap();
        assert!(!latest.contains("echo hello"));
        assert!(!latest.contains("\"real\""));
        assert_eq!(audits[0].meta["argv0"], "echo");
        assert_eq!(audits[0].meta["stdout_bytes"], 4);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn active_unlocked_desktop_selection_and_dismiss_broadcast() {
        let (dir, store) = test_store().await;
        let reg = NodeRegistry::new(store.clone(), Policy::default());
        let d1 = test_device("d1", "one", vec![]);
        let d2 = test_device("d2", "two", vec![]);
        let d3 = test_device("d3", "three", vec![]);
        for d in [&d1, &d2, &d3] {
            seed_device(&store, d).await;
        }
        let (tx1, mut rx1) = mpsc::channel(8);
        let (tx2, mut rx2) = mpsc::channel(8);
        let (tx3, mut rx3) = mpsc::channel(8);
        let (c1, _) = reg.register(&d1, tx1).await;
        let (c2, _) = reg.register(&d2, tx2).await;
        let (c3, _) = reg.register(&d3, tx3).await;

        reg.update_presence(
            "d1",
            c1,
            NodePresence {
                locked: true,
                idle_secs: 0,
                capabilities: all_caps(),
                ..Default::default()
            },
        )
        .await;
        reg.update_presence(
            "d2",
            c2,
            NodePresence {
                locked: false,
                idle_secs: 30,
                capabilities: all_caps(),
                ..Default::default()
            },
        )
        .await;
        reg.update_presence(
            "d3",
            c3,
            NodePresence {
                locked: false,
                idle_secs: 10,
                capabilities: all_caps(),
                ..Default::default()
            },
        )
        .await;

        assert_eq!(reg.active_unlocked_desktop(&[]).unwrap().device_id, "d3");
        assert_eq!(
            reg.active_unlocked_desktop(&["d3".to_string()])
                .unwrap()
                .device_id,
            "d2"
        );

        reg.broadcast_dismiss(42, Some(7), "read\nnow", Some("d3"));
        assert!(rx3.try_recv().is_err());
        assert!(matches!(
            rx1.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Dismiss { conversation_id: 42, turn_id: Some(7), ref reason } if reason == "readnow")
        ));
        assert!(matches!(
            rx2.try_recv().unwrap(),
            WsServerFrame::PushEvent { .. }
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn pending_rpc_guard_cleans_up_on_cancelled_future() {
        let (dir, store) = test_store().await;
        let reg = NodeRegistry::new(store.clone(), Policy::default());
        let dev = test_device("d1", "box1", Vec::new());
        seed_device(&store, &dev).await;
        let (tx, mut rx) = mpsc::channel(8);
        let (c1, _) = reg.register(&dev, tx).await;
        reg.update_presence(
            "d1",
            c1,
            NodePresence {
                capabilities: all_caps(),
                ..Default::default()
            },
        )
        .await;

        let reg_c = reg.clone();
        let handle = tokio::spawn(async move {
            let _ = reg_c
                .call_rpc(
                    "d1",
                    NodeRpc::GatherContext {
                        include_browser: false,
                    },
                    None,
                    Duration::from_secs(30),
                )
                .await;
        });

        // Wait until the RPC frame is sent so pending_rpcs has the entry.
        let frame = rx.recv().await.unwrap();
        assert!(matches!(frame, WsServerFrame::NodeRpcRequest { .. }));
        assert_eq!(reg.inner.lock().unwrap().pending_rpcs.len(), 1);

        // Cancel the caller future; PendingRpcGuard must remove the entry.
        handle.abort();
        let _ = handle.await;
        assert_eq!(reg.inner.lock().unwrap().pending_rpcs.len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `HostSummary::capabilities` of the programs from before `play_album`.
    #[derive(serde::Deserialize)]
    #[serde(default, deny_unknown_fields)]
    #[derive(Default)]
    #[allow(dead_code)]
    struct OlderCapabilities {
        gather_context: bool,
        present: bool,
        dismiss: bool,
        clipboard_copy: bool,
        open_url: bool,
        open_viewer: bool,
        exec: bool,
        tts: bool,
        coding: bool,
        phone_clock: bool,
        phone_device: bool,
        phone_notifications: bool,
        phone_ui: bool,
        phone_notify: bool,
        file_read: bool,
        file_write: bool,
        agent: bool,
    }

    #[tokio::test]
    async fn the_tools_for_cards_are_used_and_not_told() {
        let (dir, store) = test_store().await;
        let reg = NodeRegistry::new(store.clone(), Policy::default());
        let play = || NodeRpc::PlayAlbum {
            album_id: "4aawyAB9vmqN3uQ7FjRGTy".to_string(),
        };
        let lights = || NodeRpc::SetLights {
            change: crate::protocol::LightChange::Power {
                room: "Study".to_string(),
                on: true,
            },
        };
        let phone = AuthenticatedDevice {
            role: DeviceRole::Mobile,
            ..test_device("phone", "phone", vec![])
        };
        // An enrollment list with `exec` is enough, and one without is not.
        let desks = [
            test_device("open", "open", vec![]),
            test_device("exec", "exec", vec!["exec".into()]),
            test_device("bare", "bare", vec!["present".into()]),
            phone,
        ];
        let mut links = Vec::new();
        for dev in &desks {
            seed_device(&store, dev).await;
            let (tx, rx) = mpsc::channel(8);
            let (conn, replaced) = reg.register(dev, tx).await;
            let presence = NodePresence {
                capabilities: all_caps(),
                ..NodePresence::default()
            };
            reg.update_presence(&dev.id, conn, presence).await;
            links.push((rx, replaced));
        }
        for rpc in [play(), lights()] {
            let mut able: Vec<String> = reg
                .desktops_for(&rpc, None)
                .into_iter()
                .map(|host| host.device_id)
                .collect();
            able.sort();
            assert_eq!(able, ["exec", "open"], "{rpc:?}");
            for auth in [
                None,
                Some(NodeExecAuth {
                    actor: Actor::Automated,
                    ..human_auth(3)
                }),
                Some(NodeExecAuth {
                    lane: Lane::Restricted,
                    ..human_auth(3)
                }),
            ] {
                assert_eq!(
                    reg.call_rpc("open", rpc.clone(), auth.as_ref(), Duration::from_secs(1))
                        .await,
                    Err(NodeErrorCode::UnauthorizedLane)
                );
            }
            assert_eq!(
                reg.call_rpc("bare", rpc, Some(&human_auth(3)), Duration::from_secs(1))
                    .await,
                Err(NodeErrorCode::UnsupportedCapability)
            );
        }
        for host in reg.list_all_devices() {
            let sent = serde_json::to_value(host.capabilities).unwrap();
            serde_json::from_value::<OlderCapabilities>(sent).unwrap();
        }
        let told = serde_json::to_value(NodeCapabilities {
            play_album: true,
            ..NodeCapabilities::default()
        })
        .unwrap();
        assert!(serde_json::from_value::<OlderCapabilities>(told).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mobile_role_isolation_capability_capping_and_metadata_only_audit() {
        let (dir, store) = test_store().await;
        let reg = NodeRegistry::new(store.clone(), Policy::default());
        let mobile_a = AuthenticatedDevice {
            id: "mob-a".to_string(),
            name: "Pixel".to_string(),
            role: DeviceRole::Mobile,
            platform: "android".to_string(),
            capabilities: Vec::new(), // zero re-enrollment: empty enrollment caps
            cert_serial: "serial-mob-a".to_string(),
            cert_fingerprint: "fp-mob-a".to_string(),
        };
        let mobile_b = AuthenticatedDevice {
            id: "mob-b".to_string(),
            name: "Tablet".to_string(),
            role: DeviceRole::Mobile,
            platform: "android".to_string(),
            capabilities: Vec::new(),
            cert_serial: "serial-mob-b".to_string(),
            cert_fingerprint: "fp-mob-b".to_string(),
        };
        let host = test_device("host-1", "Desk", Vec::new());
        seed_device(&store, &mobile_a).await;
        seed_device(&store, &mobile_b).await;
        seed_device(&store, &host).await;

        let (tx_ma, mut rx_ma) = mpsc::channel(16);
        let (c_ma, _) = reg.register(&mobile_a, tx_ma).await;

        // Claim every desktop AND phone capability; desktop caps must be stripped.
        let everything = NodeCapabilities {
            gather_context: true,
            present: true,
            dismiss: true,
            clipboard_copy: true,
            open_url: true,
            open_viewer: true,
            exec: true,
            tts: true,
            coding: true,
            phone_clock: true,
            phone_device: true,
            phone_notifications: true,
            phone_ui: true,
            phone_notify: true,
            file_read: true,
            file_write: true,
            agent: true,
            play_album: true,
            lights: true,
        };
        reg.update_presence(
            "mob-a",
            c_ma,
            NodePresence {
                locked: false,
                location_tag: "pocket".to_string(),
                idle_secs: 0,
                active_window_hint: None,
                capabilities: everything,
            },
        )
        .await;

        // Desktop isolation when only mobile is connected.
        assert!(reg.list_hosts().is_empty());
        assert_eq!(reg.list_mobile().len(), 1);
        assert_eq!(reg.list_all_devices().len(), 1);
        assert_eq!(reg.resolve_host("Pixel"), Err(NodeErrorCode::Offline));
        assert_eq!(reg.resolve_host("mob-a"), Err(NodeErrorCode::Offline));
        assert!(reg.active_unlocked_desktop(&[]).is_none());
        assert!(reg.active_unlocked_coding_desktop(None).is_none());
        assert!(!reg.push_event(
            "mob-a",
            PushEvent::Dismiss {
                conversation_id: 1,
                turn_id: None,
                reason: "nope".to_string(),
            },
        ));
        reg.broadcast_dismiss(1, None, "nope", None);
        assert!(rx_ma.try_recv().is_err());

        let summary = reg.resolve_device("pixel").unwrap();
        assert_eq!(summary.role, DeviceRole::Mobile);
        assert_eq!(
            summary.capabilities,
            NodeCapabilities::allowed_for_role(DeviceRole::Mobile)
        );
        assert!(!summary.capabilities.exec);
        assert!(!summary.capabilities.coding);
        assert!(!summary.capabilities.present);

        // Single mobile resolves implicitly.
        assert_eq!(reg.resolve_mobile(None, None).unwrap().device_id, "mob-a");

        // Second mobile makes implicit resolution ambiguous unless origin matches.
        let (tx_mb, _rx_mb) = mpsc::channel(8);
        let (c_mb, _) = reg.register(&mobile_b, tx_mb).await;
        reg.update_presence(
            "mob-b",
            c_mb,
            NodePresence {
                capabilities: NodeCapabilities {
                    phone_clock: true,
                    phone_ui: false,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .await;
        assert_eq!(
            reg.resolve_mobile(None, None),
            Err(NodeErrorCode::InvalidArgument)
        );
        assert_eq!(
            reg.resolve_mobile(None, Some("mob-a")).unwrap().device_id,
            "mob-a"
        );
        assert_eq!(
            reg.resolve_mobile(Some("tablet"), None).unwrap().device_id,
            "mob-b"
        );

        // HostNode never matches resolve_mobile.
        let (tx_h, _rx_h) = mpsc::channel(8);
        let (_c_h, _) = reg.register(&host, tx_h).await;
        assert_eq!(
            reg.resolve_mobile(Some("Desk"), None),
            Err(NodeErrorCode::Offline)
        );
        // Without a name, the origin is taken whatever its role, and nothing instead of it.
        for (target, origin, expected) in [
            (None, Some("mob-a"), Ok("mob-a")),
            (Some(" "), Some("host-1"), Ok("host-1")),
            (Some("desk"), Some("mob-a"), Ok("host-1")),
            (Some("gone"), Some("mob-a"), Err(NodeErrorCode::Offline)),
            (None, Some("gone"), Err(NodeErrorCode::Offline)),
            (None, None, Err(NodeErrorCode::InvalidArgument)),
        ] {
            let got = reg.resolve_named_or_origin(target, origin);
            assert_eq!(
                got.map(|h| h.device_id),
                expected.map(str::to_string),
                "{target:?} from {origin:?}"
            );
        }
        assert_eq!(reg.list_hosts().len(), 1);
        assert_eq!(reg.list_mobile().len(), 2);
        assert_eq!(reg.list_all_devices().len(), 3);

        // Stopwatch requires both phone_clock AND phone_ui.
        let auth = human_auth(101);
        let err = reg
            .call_rpc(
                "mob-b",
                NodeRpc::PhoneClock {
                    action: PhoneClockAction::Stopwatch {
                        command: crate::protocol::StopwatchCommand::Start,
                    },
                    auth: auth.clone(),
                },
                Some(&auth),
                Duration::from_secs(2),
            )
            .await
            .unwrap_err();
        assert_eq!(err, NodeErrorCode::UnsupportedCapability);

        // SEC-4 denies automated/restricted turns on Phone* RPCs.
        let bad_auth = NodeExecAuth {
            turn_id: 102,
            conversation_id: 2,
            actor: Actor::Automated,
            lane: Lane::Thread,
        };
        let err = reg
            .call_rpc(
                "mob-a",
                NodeRpc::PhoneNotifications {
                    action: PhoneNotificationAction::Reply {
                        key: "k1".to_string(),
                        text: "SECRET_REPLY_CANARY".to_string(),
                    },
                    auth: bad_auth.clone(),
                },
                Some(&bad_auth),
                Duration::from_secs(2),
            )
            .await
            .unwrap_err();
        assert_eq!(err, NodeErrorCode::UnauthorizedLane);

        // Successful phone RPCs with sensitive content must log metadata only.
        let sensitive_rpcs: Vec<(NodeRpc, NodeRpcResult)> = vec![
            (
                NodeRpc::PhoneClock {
                    action: PhoneClockAction::SetAlarm {
                        hour: 6,
                        minute: 45,
                        message: Some("SECRET_ALARM_TEXT".to_string()),
                        days: None,
                        vibrate: None,
                        skip_ui: None,
                    },
                    auth: auth.clone(),
                },
                NodeRpcResult::PhoneJson {
                    data: serde_json::json!({ "detail": "SECRET_ALARM_RESP" }),
                },
            ),
            (
                NodeRpc::PhoneDevice {
                    action: PhoneDeviceAction::OpenIntent {
                        action: "android.intent.action.VIEW".to_string(),
                        uri: Some("https://example.com/?token=SECRET_URI_TOKEN".to_string()),
                        package_name: None,
                        mime_type: None,
                        extras: Some(std::collections::BTreeMap::from([(
                            "auth".to_string(),
                            "SECRET_EXTRA_VALUE".to_string(),
                        )])),
                    },
                    auth: auth.clone(),
                },
                NodeRpcResult::PhoneJson {
                    data: serde_json::json!({ "launched": true }),
                },
            ),
            (
                NodeRpc::PhoneNotifications {
                    action: PhoneNotificationAction::Reply {
                        key: "SECRET_NOTIF_KEY".to_string(),
                        text: "SECRET_REPLY_BODY".to_string(),
                    },
                    auth: auth.clone(),
                },
                NodeRpcResult::PhoneJson {
                    data: serde_json::json!({ "body": "SECRET_NOTIF_BODY" }),
                },
            ),
            (
                NodeRpc::PhoneUi {
                    action: PhoneUiAction::SetText {
                        index: 1,
                        text: "SECRET_TYPED_PASSWORD".to_string(),
                        submit: Some(true),
                        return_tree: None,
                        settle_ms: None,
                    },
                    auth: auth.clone(),
                },
                NodeRpcResult::PhoneScreenshot {
                    mime_type: "image/jpeg".to_string(),
                    data_base64: crate::protocol::Base64Data(
                        "SECRET_SCREENSHOT_BYTES_BASE64".to_string(),
                    ),
                    width: 1080,
                    height: 2400,
                    screen_width: Some(1440),
                    screen_height: Some(3120),
                    package_name: Some("com.secret.app".to_string()),
                },
            ),
        ];

        for (rpc, reply) in sensitive_rpcs {
            let reg_c = reg.clone();
            let auth_c = auth.clone();
            let task = tokio::spawn(async move {
                reg_c
                    .call_rpc("mob-a", rpc, Some(&auth_c), Duration::from_secs(5))
                    .await
            });
            let rpc_id = match rx_ma.recv().await.unwrap() {
                WsServerFrame::NodeRpcRequest { rpc_id, .. } => rpc_id,
                other => panic!("expected NodeRpcRequest, got {other:?}"),
            };
            assert!(reg.resolve_rpc("mob-a", c_ma, &rpc_id, reply));
            assert!(task.await.unwrap().is_ok());
        }

        let audits = store::list_audit_events(&dir, 50).unwrap();
        let dumped = serde_json::to_string(&audits).unwrap();
        for canary in [
            "SECRET_REPLY_CANARY",
            "SECRET_ALARM_TEXT",
            "SECRET_ALARM_RESP",
            "SECRET_URI_TOKEN",
            "SECRET_EXTRA_VALUE",
            "SECRET_NOTIF_KEY",
            "SECRET_REPLY_BODY",
            "SECRET_NOTIF_BODY",
            "SECRET_TYPED_PASSWORD",
            "SECRET_SCREENSHOT_BYTES_BASE64",
        ] {
            assert!(
                !dumped.contains(canary),
                "audit log leaked sensitive canary `{canary}`: {dumped}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
