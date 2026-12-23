//! Host Node coding-CLI ACP driver pool (`hey-computer node`): manages live
//! `claude` and `agy` ACP subprocesses directly on a workstation with ZERO
//! local `history.db`, independent `SEC-4` / `SEC-5` enforcement, bounded
//! output capture, and lifecycle events that reach the server also when its link
//! was down when they happened (`Outbox`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use serde_json::Value;
use tokio::sync::{Mutex as AsyncMutex, Notify, oneshot};

use crate::coding::discovery::{self, collapse_single_line};
use crate::coding::driver::{
    CodingCli, CodingDriver, CodingElicitationReply, DriverSpawnConfig, ElicitationSink,
};
use crate::coding::jump;
use crate::coding::{
    MAX_CODING_OUTPUT_BYTES, build_elicitation_content, validate_managed_session_id,
};
use crate::config::CodingConfig;
use crate::node::handlers::NodePlatform;
use crate::policy::Policy;
use crate::protocol::{
    Actor, CodingTarget, NodeCodingEvent, NodeErrorCode, NodeExecAuth, NodeRpcResult, WsClientFrame,
};
use crate::store::{CodingPendingQuestion, Lane};

const MAX_SUMMARY_CHARS: usize = 600;
const MAX_CACHED_OUTPUTS: usize = 64;
const CODING_OUTPUT_TRUNCATION_FOOTER: &str = "\n\n[truncated at 512 KiB]";

type PendingElicitationReply = (CodingElicitationReply, oneshot::Sender<Result<(), String>>);

type PendingElicitationSlot = Mutex<
    Option<(
        CodingPendingQuestion,
        oneshot::Sender<PendingElicitationReply>,
    )>,
>;

struct NodeManagedSession {
    driver: AsyncMutex<Option<CodingDriver>>,
    cancel_tx: Mutex<Option<oneshot::Sender<()>>>,
    pending_elicitation: PendingElicitationSlot,
    running: AtomicBool,
    closed: AtomicBool,
}

impl NodeManagedSession {
    fn new(driver: CodingDriver) -> Self {
        Self {
            driver: AsyncMutex::new(Some(driver)),
            cancel_tx: Mutex::new(None),
            pending_elicitation: Mutex::new(None),
            running: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        }
    }

    fn cancel_pending_elicitation(&self) {
        if let Ok(mut slot) = self.pending_elicitation.lock() {
            let _ = slot.take();
        }
    }

    fn cancel_active_turn(&self) {
        self.cancel_pending_elicitation();
        if let Ok(mut slot) = self.cancel_tx.lock()
            && let Some(tx) = slot.take()
        {
            let _ = tx.send(());
        }
    }
}

#[derive(Debug, Clone)]
struct NodeOutputEntry {
    text: String,
    truncated: bool,
}

#[derive(Default)]
struct OutputCache {
    by_id: HashMap<String, NodeOutputEntry>,
    order: VecDeque<String>,
}

impl OutputCache {
    fn insert(&mut self, session_id: String, text: String, truncated: bool) {
        if !self.by_id.contains_key(&session_id) {
            self.order.push_back(session_id.clone());
        }
        self.by_id
            .insert(session_id, NodeOutputEntry { text, truncated });
        while self.by_id.len() > MAX_CACHED_OUTPUTS {
            if let Some(oldest) = self.order.pop_front() {
                self.by_id.remove(&oldest);
            } else {
                break;
            }
        }
    }

    fn get(&self, session_id: &str) -> Option<&NodeOutputEntry> {
        self.by_id.get(session_id)
    }
}

#[derive(Default)]
struct PoolState {
    live: HashMap<String, Arc<NodeManagedSession>>,
    starting: HashSet<String>,
}

struct NodeStartSlotGuard {
    state: Arc<Mutex<PoolState>>,
    id: String,
    armed: bool,
}

impl NodeStartSlotGuard {
    fn commit(mut self, handle: Arc<NodeManagedSession>) {
        if let Ok(mut pool) = self.state.lock() {
            pool.starting.remove(&self.id);
            pool.live.insert(self.id.clone(), handle);
        }
        self.armed = false;
    }
}

impl Drop for NodeStartSlotGuard {
    fn drop(&mut self) {
        if self.armed
            && let Ok(mut pool) = self.state.lock()
        {
            pool.starting.remove(&self.id);
        }
    }
}

/// The coding events that the server has not confirmed yet, in the order they
/// happened.
///
/// A frame written to a link that is about to end is lost without a word, and
/// the server never asks how a session is: it would take the turn for running
/// for ever. So an event stays here until the server has handled it, and goes
/// out again on the next link. The proof needs nothing new from the server:
/// the WebSocket ping after an event carries the event's mark, and as the
/// server reads one frame after the other, the pong says that everything
/// written before the ping was handled.
///
/// An event can arrive twice, when the link ends between the two. Of what is
/// kept, only the news that still counts goes out: see [`Self::outdated`].
#[derive(Default)]
struct Outbox {
    pending: Vec<PendingEvent>,
    /// The mark of the event written last. Never reset, so that a mark names
    /// one write in the life of the process.
    last_mark: u64,
    connected: bool,
}

struct PendingEvent {
    session_id: String,
    kind: EventKind,
    frame: String,
    /// Set when it was written to the current link.
    mark: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EventKind {
    ConvId,
    /// How a running turn is: it waits for an answer, or goes on.
    Turn,
    /// How a turn ended.
    Result,
    Stopped,
}

impl EventKind {
    fn of(event: &NodeCodingEvent) -> Self {
        match event {
            NodeCodingEvent::ConvIdLearned { .. } => Self::ConvId,
            NodeCodingEvent::NeedsAttention { .. } | NodeCodingEvent::TurnRunning => Self::Turn,
            NodeCodingEvent::TurnCompleted { .. } | NodeCodingEvent::TurnFailed { .. } => {
                Self::Result
            }
            NodeCodingEvent::Stopped { .. } => Self::Stopped,
        }
    }
}

impl Outbox {
    /// Whether an event is no news any more once `newer` happened in the same
    /// session. That bounds what is kept to one event of each kind. A result
    /// stays when the session is stopped after it: it carries the text.
    fn outdated(old: EventKind, newer: EventKind) -> bool {
        match old {
            EventKind::Turn => newer != EventKind::ConvId,
            EventKind::ConvId | EventKind::Result | EventKind::Stopped => newer == old,
        }
    }

    fn push(&mut self, session_id: &str, kind: EventKind, frame: String) {
        self.pending
            .retain(|e| e.session_id != session_id || !Self::outdated(e.kind, kind));
        self.pending.push(PendingEvent {
            session_id: session_id.to_string(),
            kind,
            frame,
            mark: None,
        });
    }

    /// A new turn starts, or a new driver takes over. What the session said
    /// before that would set the new turn back on the server.
    fn forget_turn(&mut self, session_id: &str) {
        self.pending
            .retain(|e| e.session_id != session_id || e.kind == EventKind::ConvId);
    }

    fn next_unwritten(&mut self) -> Option<String> {
        let event = self.pending.iter_mut().find(|e| e.mark.is_none())?;
        self.last_mark += 1;
        event.mark = Some(self.last_mark);
        Some(event.frame.clone())
    }

    /// Forgets what the server has handled. Returns the sessions it was about.
    fn confirm(&mut self, mark: u64) -> Vec<String> {
        self.pending
            .extract_if(.., |e| e.mark.is_some_and(|m| m <= mark))
            .map(|e| e.session_id)
            .collect()
    }
}

/// Stateless-on-disk (zero `history.db`) live ACP coding session pool running
/// inside `hey-computer node`.
pub struct NodeCodingPool {
    coding_config: CodingConfig,
    deny_policy: Policy,
    pool: Arc<Mutex<PoolState>>,
    outputs: Arc<Mutex<OutputCache>>,
    outbox: Mutex<Outbox>,
    event_pushed: Notify,
}

impl NodeCodingPool {
    /// Create a new [`NodeCodingPool`] unconditionally enforcing
    /// `MANDATORY_NODE_EXEC_DENY` merged with `deny_policy` (`SEC-5`).
    pub fn new(coding_config: CodingConfig, deny_policy: Policy) -> Self {
        Self {
            coding_config,
            deny_policy: deny_policy.with_mandatory_node_exec_deny(),
            pool: Arc::new(Mutex::new(PoolState::default())),
            outputs: Arc::new(Mutex::new(OutputCache::default())),
            outbox: Mutex::new(Outbox::default()),
            event_pushed: Notify::new(),
        }
    }

    /// A link to the server is up. What the last one did not confirm is
    /// written to this one again.
    pub(crate) fn link_up(&self) {
        let mut outbox = self.outbox();
        outbox.connected = true;
        for event in &mut outbox.pending {
            event.mark = None;
        }
    }

    pub(crate) fn link_down(&self) {
        self.outbox().connected = false;
    }

    /// Resolves when there is an event to write.
    pub(crate) async fn event_waiting(&self) {
        loop {
            let pushed = self.event_pushed.notified();
            if self.outbox().pending.iter().any(|e| e.mark.is_none()) {
                return;
            }
            pushed.await;
        }
    }

    /// The next event to write, as an encoded frame. It counts as written from
    /// here on: a link that fails at it ends, and the next one starts anew.
    pub(crate) fn next_event(&self) -> Option<String> {
        self.outbox().next_unwritten()
    }

    /// The payload for a ping that follows the events written so far.
    pub(crate) fn ping_payload(&self) -> Vec<u8> {
        self.outbox().last_mark.to_be_bytes().to_vec()
    }

    /// The server answered a ping with this payload.
    pub(crate) fn on_pong(&self, payload: &[u8]) {
        let Ok(mark) = payload.try_into().map(u64::from_be_bytes) else {
            return;
        };
        let confirmed = self.outbox().confirm(mark);
        for session_id in confirmed {
            tracing::debug!(session_id = %session_id, "the server confirmed a coding event");
        }
    }

    fn outbox(&self) -> std::sync::MutexGuard<'_, Outbox> {
        self.outbox.lock().expect("node coding outbox poisoned")
    }

    fn emit_event(&self, session_id: &str, event: NodeCodingEvent) {
        let kind = EventKind::of(&event);
        let frame = WsClientFrame::CodingEvent {
            session_id: session_id.to_string(),
            event: Box::new(event),
        };
        let Ok(encoded) = serde_json::to_string(&frame) else {
            return;
        };
        let connected = {
            let mut outbox = self.outbox();
            outbox.push(session_id, kind, encoded);
            outbox.connected
        };
        if !connected {
            tracing::info!(
                session_id = %session_id,
                kind = ?kind,
                "keeping a coding event until the server is reachable"
            );
        }
        self.event_pushed.notify_one();
    }

    /// Start (or resume via `resume_conv_id`) a local ACP coding session on this node.
    #[allow(clippy::too_many_arguments)]
    pub async fn start(
        self: &Arc<Self>,
        session_id: String,
        cli_raw: String,
        cwd_raw: String,
        prompt: String,
        _project_slug: Option<String>,
        title: Option<String>,
        model: Option<String>,
        resume_conv_id: Option<String>,
        auth: NodeExecAuth,
        device_id: &str,
    ) -> NodeRpcResult {
        if let Err(err) = validate_coding_auth(&auth, "node.coding_start", device_id, &session_id) {
            return err;
        }
        if let Err(e) = validate_managed_session_id(&session_id) {
            return invalid_arg(format!("{e:#}"));
        }
        let Some(cli) = CodingCli::parse(&cli_raw) else {
            return invalid_arg(format!(
                "unsupported coding CLI `{cli_raw}` (expected `agy` or `claude`)"
            ));
        };
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return invalid_arg("coding session prompt must not be empty");
        }
        if let Some(ref cid) = resume_conv_id
            && let Err(e) = jump::validate_session_id(cid)
        {
            return invalid_arg(format!("{e:#}"));
        }
        let cwd = resolve_node_cwd(&cwd_raw);
        if !cwd.is_dir() {
            return invalid_arg(format!(
                "coding session cwd does not exist on host node: {}",
                cwd.display()
            ));
        }

        // Atomically reserve concurrency slot before spawning ACP subprocess.
        let slot_guard = {
            let mut pool = self.pool.lock().expect("node coding pool poisoned");
            if pool.live.contains_key(&session_id) || pool.starting.contains(&session_id) {
                return failed(format!("coding session `{session_id}` is already active"));
            }
            let active = pool.live.len() + pool.starting.len();
            let max_concurrent = self.coding_config.max_concurrent.max(1);
            if active >= max_concurrent {
                return failed(format!(
                    "host node reached maximum concurrent coding sessions ({active}/{max_concurrent})"
                ));
            }
            pool.starting.insert(session_id.clone());
            NodeStartSlotGuard {
                state: Arc::clone(&self.pool),
                id: session_id.clone(),
                armed: true,
            }
        };

        let effective_model = model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                if cli == CodingCli::Agy {
                    self.coding_config.agy_model.clone()
                } else {
                    None
                }
            });

        let spawn_cfg = DriverSpawnConfig {
            session_id: session_id.clone(),
            cwd,
            model: effective_model,
            resume_conv_id,
            coding_config: self.coding_config.clone(),
            deny_policy: self.deny_policy.clone(),
        };

        let driver = match CodingDriver::spawn_no_new_privs(cli, spawn_cfg).await {
            Ok(d) => d,
            Err(e) => {
                emit_coding_audit(
                    "node.coding_start",
                    device_id,
                    &session_id,
                    Some(&auth),
                    "spawn_error",
                );
                return failed(format!("{e:#}"));
            }
        };

        let conv_id = driver.conv_id().map(ToOwned::to_owned);
        let handle = Arc::new(NodeManagedSession::new(driver));
        handle.running.store(true, Ordering::SeqCst);
        slot_guard.commit(Arc::clone(&handle));

        emit_coding_audit(
            "node.coding_start",
            device_id,
            &session_id,
            Some(&auth),
            "ok",
        );
        self.spawn_turn_task(session_id, handle, prompt);

        NodeRpcResult::CodingStarted { conv_id, title }
    }

    /// Send a follow-up prompt to a live coding session on this host node.
    pub async fn send(
        self: &Arc<Self>,
        session_id: String,
        prompt: String,
        auth: NodeExecAuth,
        device_id: &str,
    ) -> NodeRpcResult {
        if let Err(err) = validate_coding_auth(&auth, "node.coding_send", device_id, &session_id) {
            return err;
        }
        if let Err(e) = validate_managed_session_id(&session_id) {
            return invalid_arg(format!("{e:#}"));
        }
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return invalid_arg("coding turn prompt must not be empty");
        }
        let handle = {
            let pool = self.pool.lock().expect("node coding pool poisoned");
            pool.live.get(&session_id).cloned()
        };
        let Some(handle) = handle else {
            emit_coding_audit(
                "node.coding_send",
                device_id,
                &session_id,
                Some(&auth),
                "not_attached",
            );
            return failed(format!(
                "coding session `{session_id}` has no live driver attached on host node"
            ));
        };
        if handle
            .pending_elicitation
            .lock()
            .expect("pending elicitation poisoned")
            .is_some()
        {
            return failed(format!(
                "coding session `{session_id}` is waiting for an answer to a pending question"
            ));
        }
        if handle
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return failed(format!("coding session `{session_id}` is busy"));
        }

        emit_coding_audit(
            "node.coding_send",
            device_id,
            &session_id,
            Some(&auth),
            "ok",
        );
        self.spawn_turn_task(session_id, handle, prompt);
        NodeRpcResult::Ok
    }

    /// Deliver a user/orchestrator answer to a pending ACP `elicitation/create` question.
    pub async fn answer(
        &self,
        session_id: String,
        action: String,
        answers: Option<Value>,
        text: Option<String>,
        auth: NodeExecAuth,
        device_id: &str,
    ) -> NodeRpcResult {
        if let Err(err) = validate_coding_auth(&auth, "node.coding_answer", device_id, &session_id)
        {
            return err;
        }
        if let Err(e) = validate_managed_session_id(&session_id) {
            return invalid_arg(format!("{e:#}"));
        }
        let normalized_action = action.trim().to_ascii_lowercase();
        if !matches!(normalized_action.as_str(), "accept" | "decline" | "cancel") {
            return invalid_arg(format!(
                "invalid coding answer action `{action}` (expected `accept`, `decline`, or `cancel`)"
            ));
        }
        let handle = {
            let pool = self.pool.lock().expect("node coding pool poisoned");
            pool.live.get(&session_id).cloned()
        };
        let Some(handle) = handle else {
            return failed(format!(
                "coding session `{session_id}` has no live driver attached on host node"
            ));
        };

        let (reply, reply_tx) = {
            let mut slot = handle
                .pending_elicitation
                .lock()
                .expect("pending elicitation poisoned");
            let Some((question, _)) = slot.as_ref() else {
                return failed(format!(
                    "coding session `{session_id}` has no pending question"
                ));
            };
            let reply = match normalized_action.as_str() {
                "decline" => CodingElicitationReply::Decline,
                "cancel" => CodingElicitationReply::Cancel,
                _ => match build_elicitation_content(&session_id, question, answers, text) {
                    Ok(content) => CodingElicitationReply::Accept(content),
                    Err(e) => return invalid_arg(format!("{e:#}")),
                },
            };
            let (_, tx) = slot
                .take()
                .expect("pending elicitation present under same lock");
            (reply, tx)
        };

        let (ack_tx, ack_rx) = oneshot::channel();
        if reply_tx.send((reply, ack_tx)).is_err() {
            return failed(format!(
                "coding session `{session_id}` turn ended before the answer could be delivered"
            ));
        }
        match ack_rx.await {
            Ok(Ok(())) => {
                emit_coding_audit(
                    "node.coding_answer",
                    device_id,
                    &session_id,
                    Some(&auth),
                    "ok",
                );
                NodeRpcResult::Ok
            }
            Ok(Err(msg)) => failed(msg),
            Err(_) => failed(format!(
                "coding session `{session_id}` turn ended while delivering answer"
            )),
        }
    }

    /// Close the active ACP driver to flush CLI transcripts and open an
    /// interactive local takeover window (tmux + Ghostty/Hyprland via `platform`).
    #[allow(clippy::too_many_arguments)]
    pub async fn takeover(
        &self,
        platform: &dyn NodePlatform,
        session_id: String,
        conv_id: String,
        cli_raw: String,
        cwd: String,
        auth: NodeExecAuth,
        device_id: &str,
    ) -> NodeRpcResult {
        if let Err(err) =
            validate_coding_auth(&auth, "node.coding_takeover", device_id, &session_id)
        {
            return err;
        }
        if let Err(e) = validate_managed_session_id(&session_id) {
            return invalid_arg(format!("{e:#}"));
        }
        let Some(cli) = CodingCli::parse(&cli_raw) else {
            return invalid_arg(format!("unsupported coding CLI `{cli_raw}`"));
        };
        if let Err(e) = jump::validate_session_id(&conv_id) {
            return invalid_arg(format!("{e:#}"));
        }

        let flushed_conv = self.close_live_driver(&session_id).await;
        let effective_conv = flushed_conv.unwrap_or(conv_id);
        if let Err(e) = jump::validate_session_id(&effective_conv) {
            return invalid_arg(format!("{e:#}"));
        }

        match platform
            .coding_open_takeover(&session_id, cli, &effective_conv, &cwd, &self.coding_config)
            .await
        {
            Ok(win) => {
                emit_coding_audit(
                    "node.coding_takeover",
                    device_id,
                    &session_id,
                    Some(&auth),
                    "ok",
                );
                NodeRpcResult::CodingTakeoverWindow {
                    tmux_session_id: win.tmux_session_id,
                    tmux_window_id: win.tmux_window_id,
                    tmux_pane_id: win.tmux_pane_id,
                    resolved_cwd: win.resolved_cwd.to_string_lossy().into_owned(),
                    cwd_fell_back: win.cwd_fell_back,
                    focused_window: win.focused_window,
                }
            }
            Err(msg) => {
                emit_coding_audit(
                    "node.coding_takeover",
                    device_id,
                    &session_id,
                    Some(&auth),
                    "error",
                );
                failed(msg)
            }
        }
    }

    /// Close an interactive takeover TUI if still open, capture a takeover tail
    /// summary, resume the ACP driver with `conv_id`, and optionally run `followup_prompt`.
    #[allow(clippy::too_many_arguments)]
    pub async fn handback(
        self: &Arc<Self>,
        platform: &dyn NodePlatform,
        session_id: String,
        conv_id: String,
        cli_raw: String,
        cwd_raw: String,
        tmux_pane: Option<String>,
        model: Option<String>,
        followup_prompt: Option<String>,
        handed_off_at_ms: Option<i64>,
        auth: NodeExecAuth,
        device_id: &str,
    ) -> NodeRpcResult {
        if let Err(err) =
            validate_coding_auth(&auth, "node.coding_handback", device_id, &session_id)
        {
            return err;
        }
        if let Err(e) = validate_managed_session_id(&session_id) {
            return invalid_arg(format!("{e:#}"));
        }
        let Some(cli) = CodingCli::parse(&cli_raw) else {
            return invalid_arg(format!("unsupported coding CLI `{cli_raw}`"));
        };
        if let Err(e) = jump::validate_session_id(&conv_id) {
            return invalid_arg(format!("{e:#}"));
        }

        if let Some(pane) = tmux_pane
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Err(msg) = platform.coding_close_takeover_pane(pane, cli).await
        {
            return failed(msg);
        }

        let user_turn_summary = platform
            .coding_takeover_tail_summary(cli, &conv_id, handed_off_at_ms)
            .await;

        let _ = self.close_live_driver(&session_id).await;
        self.outbox().forget_turn(&session_id);

        let cwd = resolve_node_cwd(&cwd_raw);
        let effective_model = model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let spawn_cfg = DriverSpawnConfig {
            session_id: session_id.clone(),
            cwd,
            model: effective_model,
            resume_conv_id: Some(conv_id),
            coding_config: self.coding_config.clone(),
            deny_policy: self.deny_policy.clone(),
        };
        let driver = match CodingDriver::spawn_no_new_privs(cli, spawn_cfg).await {
            Ok(d) => d,
            Err(e) => {
                emit_coding_audit(
                    "node.coding_handback",
                    device_id,
                    &session_id,
                    Some(&auth),
                    "spawn_error",
                );
                return failed(format!("{e:#}"));
            }
        };
        let handle = Arc::new(NodeManagedSession::new(driver));
        let followup = followup_prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        if followup.is_some() {
            handle.running.store(true, Ordering::SeqCst);
        }
        {
            let mut pool = self.pool.lock().expect("node coding pool poisoned");
            pool.live.insert(session_id.clone(), Arc::clone(&handle));
        }

        if let Some(prompt) = followup {
            let effective_prompt = match &user_turn_summary {
                Some(summary) if !summary.is_empty() => format!(
                    "[Context from user's interactive takeover before handback: {summary}]\n\n{prompt}"
                ),
                _ => prompt,
            };
            self.spawn_turn_task(session_id.clone(), handle, effective_prompt);
        }

        emit_coding_audit(
            "node.coding_handback",
            device_id,
            &session_id,
            Some(&auth),
            "ok",
        );
        NodeRpcResult::CodingHandbackOk { user_turn_summary }
    }

    /// Cleanly stop a live coding session on this host node and emit `Stopped`.
    pub async fn stop(
        &self,
        session_id: String,
        auth: NodeExecAuth,
        device_id: &str,
    ) -> NodeRpcResult {
        if let Err(err) = validate_coding_auth(&auth, "node.coding_stop", device_id, &session_id) {
            return err;
        }
        if let Err(e) = validate_managed_session_id(&session_id) {
            return invalid_arg(format!("{e:#}"));
        }
        let conv_id = self.close_live_driver(&session_id).await;
        self.emit_event(&session_id, NodeCodingEvent::Stopped { conv_id });
        emit_coding_audit(
            "node.coding_stop",
            device_id,
            &session_id,
            Some(&auth),
            "ok",
        );
        NodeRpcResult::Ok
    }

    /// Return the bounded output buffer for `session_id` (optionally tail-sliced).
    pub fn output(
        &self,
        session_id: String,
        tail: Option<usize>,
        auth: NodeExecAuth,
        device_id: &str,
    ) -> NodeRpcResult {
        if let Err(err) = validate_coding_auth(&auth, "node.coding_output", device_id, &session_id)
        {
            return err;
        }
        if let Err(e) = validate_managed_session_id(&session_id) {
            return invalid_arg(format!("{e:#}"));
        }
        let entry = {
            let cache = self.outputs.lock().expect("node coding outputs poisoned");
            cache.get(&session_id).cloned()
        };
        let Some(entry) = entry else {
            return failed(format!(
                "coding session `{session_id}` has no cached output on host node"
            ));
        };
        let (text, truncated) = apply_tail_lines(&entry.text, entry.truncated, tail);
        emit_coding_audit(
            "node.coding_output",
            device_id,
            &session_id,
            Some(&auth),
            "ok",
        );
        NodeRpcResult::CodingOutput {
            text,
            last_output_path: None,
            truncated,
        }
    }

    /// Discover native CLI sessions (`~/.claude`, `~/.gemini/antigravity-cli`,
    /// live `tmux` panes) on this host node without touching any local `history.db`.
    pub async fn discover(
        &self,
        platform: &dyn NodePlatform,
        limit: usize,
        query: Option<String>,
        device_id: &str,
    ) -> NodeRpcResult {
        let clamped_limit = if limit == 0 { 30 } else { limit.min(200) };
        match platform.coding_discover(clamped_limit, query).await {
            Ok(mut sessions) => {
                let host_tag = CodingTarget::format_local_device(device_id);
                for s in &mut sessions {
                    s.target_host = host_tag.clone();
                    s.sandbox_id = None;
                }
                NodeRpcResult::CodingSessions { sessions }
            }
            Err(msg) => failed(msg),
        }
    }

    /// Fast read-only probe checking whether a requested local `path` or
    /// `repo_slug` directory exists on this host node.
    pub fn check_repo(&self, path: Option<String>, repo_slug: Option<String>) -> NodeRpcResult {
        if let Some(raw_path) = path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if raw_path.chars().any(char::is_control) {
                return invalid_arg("path must not contain control characters");
            }
            let candidate = expand_tilde(raw_path);
            if candidate.is_dir() {
                return NodeRpcResult::CodingRepoCheck {
                    exists: true,
                    resolved_cwd: Some(candidate.to_string_lossy().into_owned()),
                };
            }
            return NodeRpcResult::CodingRepoCheck {
                exists: false,
                resolved_cwd: None,
            };
        }

        if let Some(raw_slug) = repo_slug
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && is_safe_repo_slug(raw_slug)
            && let Some(home) = dirs::home_dir()
        {
            for base in [
                home.join("Projects"),
                home.join("projects"),
                home.join("src"),
                home.clone(),
            ] {
                let candidate = base.join(raw_slug);
                if candidate.is_dir() {
                    return NodeRpcResult::CodingRepoCheck {
                        exists: true,
                        resolved_cwd: Some(candidate.to_string_lossy().into_owned()),
                    };
                }
            }
        }

        NodeRpcResult::CodingRepoCheck {
            exists: false,
            resolved_cwd: None,
        }
    }

    /// Cleanly shut down every live coding driver when the Host Node exits.
    pub async fn shutdown_all(&self) {
        let handles: Vec<(String, Arc<NodeManagedSession>)> = {
            let mut pool = self.pool.lock().expect("node coding pool poisoned");
            pool.starting.clear();
            pool.live.drain().collect()
        };
        for (_id, handle) in handles {
            handle.closed.store(true, Ordering::SeqCst);
            handle.running.store(false, Ordering::SeqCst);
            handle.cancel_active_turn();
            let mut guard = handle.driver.lock().await;
            if let Some(driver) = guard.take() {
                driver.close().await;
            }
        }
    }

    async fn close_live_driver(&self, session_id: &str) -> Option<String> {
        let handle = {
            let mut pool = self.pool.lock().expect("node coding pool poisoned");
            pool.live.remove(session_id)?
        };
        handle.closed.store(true, Ordering::SeqCst);
        handle.running.store(false, Ordering::SeqCst);
        handle.cancel_active_turn();
        let mut guard = handle.driver.lock().await;
        let driver = guard.take()?;
        let conv_id = driver.conv_id().map(ToOwned::to_owned);
        driver.close().await;
        conv_id
    }

    async fn detach_dead_handle(&self, session_id: &str, handle: &Arc<NodeManagedSession>) {
        let removed = {
            let mut pool = self.pool.lock().expect("node coding pool poisoned");
            if pool
                .live
                .get(session_id)
                .is_some_and(|existing| Arc::ptr_eq(existing, handle))
            {
                pool.live.remove(session_id)
            } else {
                None
            }
        };
        if let Some(dead) = removed {
            dead.closed.store(true, Ordering::SeqCst);
            dead.running.store(false, Ordering::SeqCst);
            dead.cancel_active_turn();
            let mut guard = dead.driver.lock().await;
            if let Some(driver) = guard.take() {
                driver.close().await;
            }
        }
    }

    fn spawn_turn_task(
        self: &Arc<Self>,
        session_id: String,
        handle: Arc<NodeManagedSession>,
        prompt: String,
    ) {
        self.outbox().forget_turn(&session_id);
        let pool = Arc::clone(self);
        tokio::spawn(async move {
            let (cancel_tx, cancel_rx) = oneshot::channel();
            if let Ok(mut slot) = handle.cancel_tx.lock() {
                *slot = Some(cancel_tx);
            }

            let elicitation_sink: ElicitationSink = {
                let pool_for_sink = Arc::clone(&pool);
                let handle_for_sink = Arc::clone(&handle);
                let id_for_sink = session_id.clone();
                Arc::new(move |question| {
                    let pool_inner = Arc::clone(&pool_for_sink);
                    let handle_inner = Arc::clone(&handle_for_sink);
                    let id_inner = id_for_sink.clone();
                    Box::pin(async move {
                        if handle_inner.closed.load(Ordering::SeqCst) {
                            return CodingElicitationReply::Cancel;
                        }
                        let (user_tx, user_rx) = oneshot::channel::<PendingElicitationReply>();
                        if let Ok(mut slot) = handle_inner.pending_elicitation.lock() {
                            let _ = slot.replace((question.clone(), user_tx));
                        }
                        pool_inner
                            .emit_event(&id_inner, NodeCodingEvent::NeedsAttention { question });

                        let Ok((reply, ack_tx)) = user_rx.await else {
                            return CodingElicitationReply::Cancel;
                        };
                        if handle_inner.closed.load(Ordering::SeqCst) {
                            let _ = ack_tx.send(Err(format!(
                                "coding session `{id_inner}` closed while delivering answer"
                            )));
                            return CodingElicitationReply::Cancel;
                        }
                        pool_inner.emit_event(&id_inner, NodeCodingEvent::TurnRunning);
                        let _ = ack_tx.send(Ok(()));
                        reply
                    })
                })
            };

            let turn_result = {
                let mut guard = handle.driver.lock().await;
                match guard.as_mut() {
                    Some(driver) => {
                        driver
                            .send_turn(&prompt, Some(cancel_rx), Some(elicitation_sink))
                            .await
                    }
                    None => Err(anyhow!("coding driver closed before turn started")),
                }
            };

            handle.cancel_pending_elicitation();
            if let Ok(mut slot) = handle.cancel_tx.lock() {
                slot.take();
            }
            handle.running.store(false, Ordering::SeqCst);

            if handle.closed.load(Ordering::SeqCst) {
                if let Ok(ref out) = turn_result
                    && let Some(ref cid) = out.conv_id
                {
                    pool.emit_event(
                        &session_id,
                        NodeCodingEvent::ConvIdLearned {
                            conv_id: cid.clone(),
                        },
                    );
                }
                return;
            }

            match turn_result {
                Ok(output) if output.is_error => {
                    let error_source = if output.final_text.is_empty() {
                        output.text.as_str()
                    } else {
                        output.final_text.as_str()
                    };
                    let summary = collapse_single_line(error_source, MAX_SUMMARY_CHARS);
                    let error = if summary.is_empty() {
                        "coding session reported an error".to_string()
                    } else {
                        summary
                    };
                    pool.emit_event(
                        &session_id,
                        NodeCodingEvent::TurnFailed {
                            conv_id: output.conv_id,
                            title: output.title,
                            error,
                        },
                    );
                }
                Ok(output) => {
                    let summary = collapse_single_line(&output.final_text, MAX_SUMMARY_CHARS);
                    let (bounded_text, truncated) = bound_output_text(&output.final_text);
                    if !bounded_text.is_empty() {
                        let mut cache = pool.outputs.lock().expect("node coding outputs poisoned");
                        cache.insert(session_id.clone(), bounded_text.clone(), truncated);
                    }
                    pool.emit_event(
                        &session_id,
                        NodeCodingEvent::TurnCompleted {
                            conv_id: output.conv_id,
                            title: output.title,
                            summary,
                            final_text: bounded_text,
                            truncated,
                        },
                    );
                }
                Err(err) => {
                    let error = format!("{err:#}");
                    pool.detach_dead_handle(&session_id, &handle).await;
                    pool.emit_event(
                        &session_id,
                        NodeCodingEvent::TurnFailed {
                            conv_id: None,
                            title: None,
                            error,
                        },
                    );
                }
            }
        });
    }
}

/// Default Host Node discovery helper with ZERO local `history.db` access.
pub fn discover_node_sessions_blocking(
    limit: usize,
    query: Option<&str>,
) -> anyhow::Result<Vec<discovery::DiscoveredCodingSession>> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let claude_dir = home.join(".claude");
    let agy_dir = home.join(".gemini").join("antigravity-cli");
    let tmux_panes = discovery::list_tmux_panes();
    discovery::discover_coding_sessions_with(
        &claude_dir,
        &agy_dir,
        Path::new("/proc"),
        &tmux_panes,
        &[],
        limit,
        query,
    )
}

fn validate_coding_auth(
    auth: &NodeExecAuth,
    event_type: &str,
    device_id: &str,
    session_id: &str,
) -> Result<(), NodeRpcResult> {
    if auth.actor == Actor::Human && auth.lane == Lane::Thread && auth.turn_id > 0 {
        return Ok(());
    }
    emit_coding_audit(
        event_type,
        device_id,
        session_id,
        Some(auth),
        "denied_unauthorized_lane",
    );
    Err(NodeRpcResult::Error {
        code: NodeErrorCode::UnauthorizedLane,
        message: "node coding requires an interactive human thread authorization".to_string(),
    })
}

/// Strictly metadata-only local audit log (`SEC-10`: never logs prompts, answers,
/// tokens, file outputs, or PTY bytes).
fn emit_coding_audit(
    event_type: &str,
    device_id: &str,
    session_id: &str,
    auth: Option<&NodeExecAuth>,
    outcome: &str,
) {
    let actor = auth.map_or("unknown", |a| match a.actor {
        Actor::Human => "human",
        Actor::Automated => "automated",
    });
    let lane = auth.map_or("unknown", |a| a.lane.as_str());
    tracing::info!(
        target: "hey_computer::audit",
        event_type = event_type,
        device_id = %device_id,
        session_id = %session_id,
        actor = actor,
        lane = lane,
        outcome = outcome,
        "node coding audit"
    );
}

fn bound_output_text(raw: &str) -> (String, bool) {
    if raw.len() <= MAX_CODING_OUTPUT_BYTES {
        return (raw.to_string(), false);
    }
    let mut cut = MAX_CODING_OUTPUT_BYTES.saturating_sub(CODING_OUTPUT_TRUNCATION_FOOTER.len());
    while cut > 0 && !raw.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut out = String::with_capacity(cut + CODING_OUTPUT_TRUNCATION_FOOTER.len());
    out.push_str(&raw[..cut]);
    out.push_str(CODING_OUTPUT_TRUNCATION_FOOTER);
    (out, true)
}

fn apply_tail_lines(
    full_text: &str,
    already_truncated: bool,
    tail: Option<usize>,
) -> (String, bool) {
    let mut truncated = already_truncated;
    let text = match tail {
        None => full_text.to_string(),
        Some(0) => {
            if !full_text.is_empty() {
                truncated = true;
            }
            String::new()
        }
        Some(n) => {
            let lines: Vec<&str> = full_text.lines().collect();
            if lines.len() > n {
                truncated = true;
                lines[lines.len() - n..].join("\n")
            } else {
                full_text.to_string()
            }
        }
    };
    (text, truncated)
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    if let Some(rest) = trimmed.strip_prefix("~/") {
        home.join(rest)
    } else if trimmed == "~" {
        home
    } else {
        PathBuf::from(trimmed)
    }
}

fn resolve_node_cwd(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
    } else {
        expand_tilde(trimmed)
    }
}

fn is_safe_repo_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && !slug.starts_with('.')
        && !slug.starts_with('-')
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn invalid_arg(message: impl Into<String>) -> NodeRpcResult {
    NodeRpcResult::Error {
        code: NodeErrorCode::InvalidArgument,
        message: message.into(),
    }
}

fn failed(message: impl Into<String>) -> NodeRpcResult {
    NodeRpcResult::Error {
        code: NodeErrorCode::Failed,
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::handlers::SystemNodePlatform;

    fn make_pool() -> Arc<NodeCodingPool> {
        Arc::new(NodeCodingPool::new(
            CodingConfig::default(),
            Policy::new(&[]),
        ))
    }

    #[tokio::test]
    async fn node_coding_pool_enforces_sec4_on_all_mutating_rpcs() {
        let pool = make_pool();
        let platform = SystemNodePlatform::default();
        let bad_auths = [
            NodeExecAuth {
                turn_id: 10,
                conversation_id: 1,
                actor: Actor::Automated,
                lane: Lane::Thread,
            },
            NodeExecAuth {
                turn_id: 10,
                conversation_id: 1,
                actor: Actor::Human,
                lane: Lane::Restricted,
            },
            NodeExecAuth {
                turn_id: 10,
                conversation_id: 1,
                actor: Actor::Human,
                lane: Lane::Caller,
            },
            NodeExecAuth {
                turn_id: 10,
                conversation_id: 1,
                actor: Actor::Human,
                lane: Lane::Automated,
            },
            NodeExecAuth {
                turn_id: 0,
                conversation_id: 1,
                actor: Actor::Human,
                lane: Lane::Thread,
            },
        ];

        for auth in bad_auths {
            assert!(matches!(
                pool.start(
                    "cs-sec4".into(),
                    "agy".into(),
                    "/tmp".into(),
                    "hello".into(),
                    None,
                    None,
                    None,
                    None,
                    auth.clone(),
                    "dev-1"
                )
                .await,
                NodeRpcResult::Error {
                    code: NodeErrorCode::UnauthorizedLane,
                    ..
                }
            ));
            assert!(matches!(
                pool.send("cs-sec4".into(), "more".into(), auth.clone(), "dev-1")
                    .await,
                NodeRpcResult::Error {
                    code: NodeErrorCode::UnauthorizedLane,
                    ..
                }
            ));
            assert!(matches!(
                pool.answer(
                    "cs-sec4".into(),
                    "accept".into(),
                    None,
                    Some("yes".into()),
                    auth.clone(),
                    "dev-1"
                )
                .await,
                NodeRpcResult::Error {
                    code: NodeErrorCode::UnauthorizedLane,
                    ..
                }
            ));
            assert!(matches!(
                pool.takeover(
                    &platform,
                    "cs-sec4".into(),
                    "11111111-2222-3333-4444-555555555555".into(),
                    "agy".into(),
                    "/tmp".into(),
                    auth.clone(),
                    "dev-1"
                )
                .await,
                NodeRpcResult::Error {
                    code: NodeErrorCode::UnauthorizedLane,
                    ..
                }
            ));
            assert!(matches!(
                pool.handback(
                    &platform,
                    "cs-sec4".into(),
                    "11111111-2222-3333-4444-555555555555".into(),
                    "agy".into(),
                    "/tmp".into(),
                    None,
                    None,
                    None,
                    None,
                    auth.clone(),
                    "dev-1"
                )
                .await,
                NodeRpcResult::Error {
                    code: NodeErrorCode::UnauthorizedLane,
                    ..
                }
            ));
            assert!(matches!(
                pool.stop("cs-sec4".into(), auth.clone(), "dev-1").await,
                NodeRpcResult::Error {
                    code: NodeErrorCode::UnauthorizedLane,
                    ..
                }
            ));
            assert!(matches!(
                pool.output("cs-sec4".into(), None, auth, "dev-1"),
                NodeRpcResult::Error {
                    code: NodeErrorCode::UnauthorizedLane,
                    ..
                }
            ));
        }
    }

    #[test]
    fn check_repo_and_mandatory_deny_floor_work() {
        let pool = make_pool();
        assert!(pool.deny_policy.denied_word("sudo id").is_some());
        assert!(
            pool.deny_policy
                .denied_word("nixos-rebuild switch")
                .is_some()
        );

        let dir = std::env::temp_dir().join(format!(
            "hc-node-checkrepo-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        match pool.check_repo(Some(dir.to_string_lossy().into_owned()), None) {
            NodeRpcResult::CodingRepoCheck {
                exists: true,
                resolved_cwd: Some(resolved),
            } => assert_eq!(resolved, dir.to_string_lossy()),
            other => panic!("expected exists=true, got {other:?}"),
        }
        match pool.check_repo(
            Some(dir.join("missing").to_string_lossy().into_owned()),
            None,
        ) {
            NodeRpcResult::CodingRepoCheck {
                exists: false,
                resolved_cwd: None,
            } => {}
            other => panic!("expected exists=false, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn frames(outbox: &mut Outbox) -> Vec<String> {
        std::iter::from_fn(|| outbox.next_unwritten()).collect()
    }

    #[test]
    fn an_event_stays_until_the_server_has_confirmed_it() {
        let pool = make_pool();
        pool.emit_event("cs-a", NodeCodingEvent::TurnRunning);
        pool.link_up();
        assert!(pool.next_event().unwrap().contains("turn_running"));
        assert_eq!(pool.next_event(), None);
        let before = pool.ping_payload();
        pool.emit_event("cs-b", NodeCodingEvent::TurnRunning);
        assert!(pool.next_event().unwrap().contains("cs-b"));

        // The pong for the ping before the second event says nothing of it.
        pool.on_pong(&before);
        pool.on_pong(b"not a mark");
        pool.link_down();
        pool.link_up();
        assert!(pool.next_event().unwrap().contains("cs-b"));
        assert_eq!(pool.next_event(), None);

        // An event that waits is not confirmed by what was written before it.
        pool.emit_event("cs-c", NodeCodingEvent::TurnRunning);
        pool.on_pong(&pool.ping_payload());
        assert!(pool.next_event().unwrap().contains("cs-c"));
        pool.on_pong(&pool.ping_payload());
        pool.link_down();
        pool.link_up();
        assert_eq!(pool.next_event(), None);
    }

    #[test]
    fn only_news_that_still_counts_is_kept() {
        let mut outbox = Outbox::default();
        let push = |outbox: &mut Outbox, kind, frame: &str| {
            outbox.push("cs-a", kind, frame.to_string());
        };
        outbox.push("cs-b", EventKind::Turn, "other session".to_string());
        push(&mut outbox, EventKind::Turn, "asks");
        push(&mut outbox, EventKind::ConvId, "id 1");
        push(&mut outbox, EventKind::Turn, "goes on");
        push(&mut outbox, EventKind::Result, "done");
        // What a driver says when it is stopped does not hide the end.
        push(&mut outbox, EventKind::Stopped, "stopped");
        push(&mut outbox, EventKind::ConvId, "id 2");
        assert_eq!(
            frames(&mut outbox),
            ["other session", "done", "stopped", "id 2"]
        );

        // A new turn: the end of the one before would set it back.
        outbox.forget_turn("cs-a");
        for event in &mut outbox.pending {
            event.mark = None;
        }
        assert_eq!(frames(&mut outbox), ["other session", "id 2"]);
    }
}
