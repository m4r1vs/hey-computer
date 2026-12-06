//! The conductor: multi-lane coordinator that owns the ACP agent process and
//! runs one interactive lane alongside a bounded FIFO background task lane.
//!
//! All concurrent turns share one warm `acp::Connection` through cloneable
//! `acp::Client` handles and per-`sessionId` subscriptions, while lifecycle
//! transitions (start, restart, idle stop, follow-up tracking, queueing, and
//! shutdown) stay serialized inside `Conductor::run`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::acp::{
    self, CallError, Client as AcpClient, Connection, SessionEvent, SessionSubscription,
};
use crate::attachments::{self, LoadedAttachment};
use crate::config::AutomationRoute;
use crate::config::{Config, MAX_RESTART_DELAY_SECS, ResolvedProfile, secs};
use crate::context::{self, ContextProvider, SystemContext};
use crate::environment::{self, Credential, Paths};
use crate::icons::{IconResolver, IconTracker};
use crate::keyring::{DbusKeyringWatcher, KeyringStatus, KeyringWatcher};
use crate::policy::{LanePolicy, PermissionDecision, PolicyLane};
use crate::present::{Presentation, Presenter, Urgency};
use crate::protocol::{
    ACTOR_ENV, Actor, AgentState, CallerKind, FailReason, InputSource, Reply, SpeakAction, Status,
    WidgetSpec, actor_env_value,
};
use crate::routing::{self, HeuristicResult, LaneChoice, RouteDecision, TierChoice};
use crate::store::{self, Lane, NewTurn, Store, TurnOrigin, TurnRecord, TurnStatus};

/// initialize and session/new answer in about a second; this only catches an
/// agent that hangs on start.
const START_TIMEOUT: Duration = Duration::from_secs(60);
const CONFIG_TIMEOUT: Duration = Duration::from_secs(10);
/// agy answers session/cancel within about 10 ms; an agent that has not
/// finished the turn after this long is treated as wedged and restarted.
const CANCEL_GRACE: Duration = Duration::from_secs(3);
/// Restarts back off up to this.
const MAX_RESTART_DELAY: Duration = Duration::from_secs(MAX_RESTART_DELAY_SECS as u64);
/// An agent that lived this long before dying starts the back-off afresh.
const HEALTHY_RUN: Duration = Duration::from_secs(60);
/// How often an idle warm conductor checks whether configured memory files changed.
const MEMORY_POLL_INTERVAL: Duration = Duration::from_secs(5);
/// Upper bound on internal `<agent_dir>/.../mcp/` schema `read_file` calls
/// exempted from `max_tool_calls` within a single turn.
const MAX_EXEMPT_SCHEMA_READS: usize = 64;
/// Maximum turns loaded from `history.db` when seeding a closed `reply_to` thread.
const MAX_SEEDED_HISTORY_TURNS: usize = 12;
/// Maximum characters injected inside `<untrusted_conversation_history>`.
const MAX_SEEDED_HISTORY_CHARS: usize = 24_000;
/// Grace window given to interactive asks while `agent.wait_for_keyring` is locked
/// (absorbs brief post-PAM unlock races before failing fast with `KeyringLocked`).
const KEYRING_UNLOCK_GRACE: Duration = Duration::from_millis(1_500);

/// Where a request's result goes.
pub enum Sink {
    /// The daemon shows it.
    Present,
    /// A waiting client gets it, and nothing is shown.
    Client(oneshot::Sender<Reply>),
    /// A streaming waiting client gets incremental `Progress` / `Chunk` /
    /// `Widget` / `Reset` events followed by the terminal `Answer` / `Failed`.
    Stream(mpsc::UnboundedSender<Reply>),
}

/// Parameters submitted to [`Handle::ask`].
pub struct AskParams {
    pub text: String,
    pub new: bool,
    pub profile: Option<String>,
    pub background: bool,
    pub restricted: bool,
    pub suppress_token: Option<String>,
    pub attachments: Vec<LoadedAttachment>,
    pub source: InputSource,
    pub reply_to: Option<u64>,
    pub distill: bool,
    pub schedule_id: Option<u64>,
    pub schedule_has_script: bool,
    pub initial_icons: Vec<String>,
    /// Who the turn is for, which picks the agent (and so the credential).
    pub actor: Actor,
    /// Optional project slug scoping this turn.
    pub project: Option<String>,
    /// External coding-CLI caller (`claude` or `agy`) routing into the isolated
    /// hidden caller lane.
    pub caller: Option<CallerKind>,
    /// Working directory reported by an external coding-CLI caller.
    pub caller_cwd: Option<PathBuf>,
    /// Orchestration recursion depth (`>= 2` is immediately denied).
    pub depth: u8,
    /// Optional orchestrated coding-session ID for callback correlation.
    pub orchestrated_session_id: Option<String>,
}

/// Parameters submitted to [`Handle::delegate`].
pub struct DelegateParams {
    pub role: String,
    pub prompt: String,
    pub profile: Option<String>,
    pub allowed_mcp_servers: Option<Vec<String>>,
    pub parent_session: Option<String>,
    /// The parent's actor: a subagent of automated work runs on the API-key agent.
    pub actor: Actor,
}

/// Why automated work is refused when `[automation]` names no API key.
pub const UNCONFIGURED_MESSAGE: &str = "Automated work needs its own API-key agent and is not run \
    with your Google login: set `[automation] base_url` (a key-holding proxy) or \
    `api_key_file`, or `auth = \"oauth\"` for an agent whose terms allow it.";

/// The proxy endpoint agy gets for its Cloud Code (OAuth) backend in the
/// API-key agent: nothing listens there, so no request from that process can
/// reach Google with the user's login. agy 1.5.13 needs none of it with
/// `modelProvider = "gemini"` (measured: no request at session/new or prompt).
const CLOUD_CODE_GUARD: &str = "http://127.0.0.1:9";

/// The key agy gets when `[automation] base_url` points at a proxy that adds
/// the real one. agy 1.5.13 accepts any non-empty value and sends it as
/// `x-goog-api-key`, which the proxy replaces.
const PROXY_PLACEHOLDER_KEY: &str = "hey-computer-proxy";

/// Whether a stored turn was automated work, so a reply to it stays automated.
fn turn_is_automated(turn: &TurnRecord) -> bool {
    turn.lane == Lane::Restricted
        || turn.schedule_id.is_some()
        || matches!(
            turn.origin,
            TurnOrigin::Schedule | TurnOrigin::ScheduleScript | TurnOrigin::Distill
        )
}

/// Handle returned by [`Handle::delegate`] to await or cancel a delegated subagent turn.
pub struct DelegateHandle {
    pub id: u64,
    pub token: Arc<CancelToken>,
    pub reply: oneshot::Receiver<Reply>,
}

/// What became of a request.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Answer {
        text: String,
        denied: Vec<String>,
        suppressed: bool,
        widgets: Vec<WidgetSpec>,
        conversation_id: Option<u64>,
        profile: Option<String>,
        tool_icons: Vec<String>,
        project_slug: Option<String>,
    },
    Failed {
        reason: FailReason,
        message: String,
    },
}

impl Outcome {
    fn failed(reason: FailReason, message: impl Into<String>) -> Self {
        Self::Failed {
            reason,
            message: message.into(),
        }
    }

    pub fn into_reply(self, id: u64) -> Reply {
        match self {
            Self::Answer {
                text,
                denied,
                suppressed,
                widgets,
                conversation_id,
                profile,
                tool_icons,
                project_slug,
            } => Reply::Answer {
                id,
                text,
                denied,
                suppressed,
                widgets,
                conversation_id,
                profile,
                tool_icons,
                project_slug,
            },
            Self::Failed { reason, message } => Reply::Failed {
                id,
                reason,
                message,
            },
        }
    }
}

/// Cancellation of one request, set from outside the conductor.
#[derive(Default)]
pub struct CancelToken {
    state: Mutex<TokenState>,
    notify: Notify,
}

#[derive(Default)]
struct TokenState {
    reason: Option<FailReason>,
    finished: bool,
}

impl CancelToken {
    /// Cancel unless already cancelled or finished; true if this did it.
    pub fn cancel(&self, reason: FailReason) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if state.finished || state.reason.is_some() {
            return false;
        }
        state.reason = Some(reason);
        drop(state);
        self.notify.notify_waiters();
        true
    }

    pub fn reason(&self) -> Option<FailReason> {
        self.state.lock().ok().and_then(|s| s.reason)
    }

    fn finish(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.finished = true;
        }
    }

    pub async fn cancelled(&self) -> FailReason {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some(reason) = self.reason() {
                return reason;
            }
            notified.await;
        }
    }
}

pub struct Ask {
    pub id: u64,
    pub text: String,
    pub new: bool,
    pub profile: Option<String>,
    pub background: bool,
    pub restricted: bool,
    pub suppress_token: Option<String>,
    pub attachments: Vec<LoadedAttachment>,
    pub source: InputSource,
    pub reply_to: Option<u64>,
    pub reply_to_root_conv_id: Option<u64>,
    pub project: Option<String>,
    pub caller: Option<CallerKind>,
    pub caller_cwd: Option<PathBuf>,
    pub depth: u8,
    pub orchestrated_session_id: Option<String>,
    pub hidden: bool,
    pub auto_routed_fast: bool,
    pub auto_backgrounded: bool,
    pub pre_progress_shown: bool,
    pub speech_started: bool,
    pub captured_ambient: Option<Option<String>>,
    pub escalated_once: bool,
    pub initial_icons: Vec<String>,
    pub sink: Sink,
    pub token: Arc<CancelToken>,
}

impl Ask {
    fn is_restricted_bg(&self) -> bool {
        self.restricted && self.background
    }

    fn is_caller(&self) -> bool {
        self.caller.is_some()
    }
}

struct DelegateRequest {
    id: u64,
    params: DelegateParams,
    reply: oneshot::Sender<Reply>,
    token: Arc<CancelToken>,
}

struct SubagentTask {
    id: u64,
    role: String,
    prompt: String,
    profile: Option<String>,
    allowed_mcp_servers: Option<Vec<String>>,
    parent_turn_id: Option<u64>,
    reply: oneshot::Sender<Reply>,
    token: Arc<CancelToken>,
}

struct SubagentFinished {
    id: u64,
    role: String,
    parent_turn_id: Option<u64>,
    session: String,
    started: Instant,
    reply: oneshot::Sender<Reply>,
    token: Arc<CancelToken>,
    end: TurnEnd,
}

/// Shared correlation state between a running parent turn and any synchronous
/// child `Delegate` turns it spawns.
struct ParentDelegateState {
    active_subagents: AtomicUsize,
    closed: AtomicBool,
    inflight_mcp_calls: Mutex<HashMap<String, Option<String>>>,
    children: Mutex<Vec<Arc<CancelToken>>>,
    activity: Notify,
    wake_tx: mpsc::UnboundedSender<Message>,
}

impl ParentDelegateState {
    fn new(wake_tx: mpsc::UnboundedSender<Message>) -> Self {
        Self {
            active_subagents: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
            inflight_mcp_calls: Mutex::new(HashMap::new()),
            children: Mutex::new(Vec::new()),
            activity: Notify::new(),
            wake_tx,
        }
    }

    fn record_mcp_call(&self, tc_id: String, role: Option<String>) {
        if let Ok(mut map) = self.inflight_mcp_calls.lock() {
            map.insert(tc_id, role);
        }
    }

    fn finish_mcp_call(&self, tc_id: &str) {
        if let Ok(mut map) = self.inflight_mcp_calls.lock() {
            map.remove(tc_id);
        }
    }

    fn matches_role(&self, role: &str) -> bool {
        let needle = role.trim();
        self.inflight_mcp_calls.lock().ok().is_some_and(|map| {
            map.values().any(|r| {
                r.as_deref()
                    .is_some_and(|r| r.trim().eq_ignore_ascii_case(needle))
            })
        })
    }

    fn has_inflight_mcp(&self) -> bool {
        self.inflight_mcp_calls
            .lock()
            .ok()
            .is_some_and(|map| !map.is_empty())
    }

    fn has_active_children(&self) -> bool {
        self.active_subagents.load(Ordering::SeqCst) > 0
    }

    fn register_child(&self, token: Arc<CancelToken>) -> bool {
        let Ok(mut children) = self.children.lock() else {
            return false;
        };
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        children.push(token);
        self.active_subagents.fetch_add(1, Ordering::SeqCst);
        self.activity.notify_waiters();
        true
    }

    fn finish_child(&self) {
        let _ = self
            .active_subagents
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                Some(n.saturating_sub(1))
            });
        self.activity.notify_waiters();
    }

    fn close_and_cancel_children(&self, reason: FailReason) {
        self.closed.store(true, Ordering::SeqCst);
        let tokens: Vec<Arc<CancelToken>> = self
            .children
            .lock()
            .map(|mut guard| guard.drain(..).collect())
            .unwrap_or_default();
        let mut any_cancelled = false;
        for child in tokens {
            if child.cancel(reason) {
                any_cancelled = true;
            }
        }
        if let Ok(mut map) = self.inflight_mcp_calls.lock() {
            map.clear();
        }
        self.activity.notify_waiters();
        if any_cancelled {
            let _ = self.wake_tx.send(Message::Wake);
        }
    }
}

struct ActiveParent {
    session: String,
    state: Arc<ParentDelegateState>,
}

enum Message {
    Ask(Box<Ask>),
    Delegate(Box<DelegateRequest>),
    TriageNotification {
        prompt: String,
        token: Arc<CancelToken>,
        reply: oneshot::Sender<std::result::Result<bool, (FailReason, String)>>,
    },
    FinishTriage {
        session: String,
        alive: bool,
        wedged: bool,
        auth_required: bool,
    },
    ReloadMemory(oneshot::Sender<()>),
    TagConversationProject {
        conversation_id: Option<u64>,
        project_slug: Option<String>,
        reply: oneshot::Sender<Result<(u64, usize)>>,
    },
    Wake,
    Shutdown,
}

/// What the socket handlers can see and do without waiting for the conductor.
struct Shared {
    next_id: u64,
    /// The newest interactive request, which is the only interactive one that
    /// may still run.
    fg_latest: Option<(u64, Arc<CancelToken>)>,
    /// Most recent auto-backgrounded task id, so a bare `cancel` while the
    /// interactive lane is idle can cancel a just-promoted background task.
    last_auto_bg: Option<u64>,
    /// Active or queued background tasks indexed by task id.
    bg_tasks: HashMap<u64, Arc<CancelToken>>,
    bg_running: usize,
    bg_running_ids: Vec<u64>,
    bg_queued: usize,
    restricted_queued: usize,
    /// Active or queued delegated subagent turns indexed by monotonic id.
    subagent_tasks: HashMap<u64, Arc<CancelToken>>,
    subagent_queued: usize,
    /// Active or queued `--caller` turns indexed by monotonic id.
    caller_tasks: HashMap<u64, Arc<CancelToken>>,
    caller_queued: usize,
    /// In-flight orchestrated session IDs mapped by caller turn ID (enforces
    /// max 1 concurrent callback per orchestrated coding session).
    caller_orchestrated_sessions: HashMap<u64, String>,
    agent: AgentState,
    /// The API-key agent's state (`[automation]`); `agent` stays the OAuth
    /// agent's, which keyring handling and the status bar read.
    automated_agent: AgentState,
    /// Background tasks running on the API-key agent.
    automated_bg_running: usize,
    automated_bg_running_ids: Vec<u64>,
    /// Currently running interactive request `(id, started, profile)`.
    running: Option<(u64, Instant, Option<String>)>,
    follow_up_until: Option<Instant>,
    /// Project slug associated with the active interactive follow-up conversation.
    follow_up_project_slug: Option<String>,
    handled: u64,
}

/// Where automated work goes.
#[derive(Clone)]
enum AutomatedRoute {
    /// `[automation] auth = "oauth"`: the OAuth agent's conductor.
    SameAsOAuth,
    /// The API-key agent's own conductor.
    Instance(mpsc::UnboundedSender<Message>),
    /// No API key configured: refused, never run on the OAuth login.
    Unconfigured,
}

#[derive(Clone)]
pub struct Handle {
    config: Arc<Config>,
    presenter: Arc<dyn Presenter>,
    state_dir: Option<PathBuf>,
    shared: Arc<Mutex<Shared>>,
    /// The OAuth agent's conductor.
    messages: mpsc::UnboundedSender<Message>,
    automated: AutomatedRoute,
    /// Set at shutdown; interrupts whatever the conductor is waiting on.
    stop: Arc<CancelToken>,
    store: Option<Store>,
}

impl Handle {
    /// Whether the conductor is currently waiting for the login keyring to unlock.
    pub fn is_locked(&self) -> bool {
        self.shared
            .lock()
            .map(|s| s.agent == AgentState::Locked)
            .unwrap_or(false)
    }

    /// Whether automated work is refused for want of an API-key agent
    /// (`[automation]`), so callers can skip it instead of queuing a failure.
    pub fn automation_unconfigured(&self) -> bool {
        matches!(self.automated, AutomatedRoute::Unconfigured)
    }

    /// Background tasks running on the agent that serves `actor`.
    pub fn background_running(&self, actor: Actor) -> usize {
        let Ok(shared) = self.shared.lock() else {
            return 0;
        };
        match (actor, &self.automated) {
            (Actor::Automated, AutomatedRoute::Instance(_)) => shared.automated_bg_running,
            _ => shared.bg_running,
        }
    }

    /// Validate a requested profile name against the daemon's configuration
    /// before queuing a request (so an unknown profile never supersedes an
    /// active foreground turn).
    pub fn validate_profile(&self, profile: Option<&str>) -> std::result::Result<(), String> {
        self.config.resolve_profile(profile).map(|_| ())
    }

    /// The conductor that runs `actor`'s work, or why there is none.
    fn route(
        &self,
        actor: Actor,
    ) -> std::result::Result<&mpsc::UnboundedSender<Message>, (FailReason, String)> {
        match (actor, &self.automated) {
            (Actor::Human, _) | (Actor::Automated, AutomatedRoute::SameAsOAuth) => {
                Ok(&self.messages)
            }
            (Actor::Automated, AutomatedRoute::Instance(tx)) => Ok(tx),
            (Actor::Automated, AutomatedRoute::Unconfigured) => {
                Err((FailReason::Unconfigured, UNCONFIGURED_MESSAGE.to_string()))
            }
        }
    }

    /// Send `make()` to every conductor.
    fn broadcast(&self, make: impl Fn() -> Message) {
        let _ = self.messages.send(make());
        if let AutomatedRoute::Instance(tx) = &self.automated {
            let _ = tx.send(make());
        }
    }

    /// Wake the conductor loop so newly cancelled queued requests are evicted promptly.
    pub fn wake(&self) {
        self.broadcast(|| Message::Wake);
    }

    /// Clear any active follow-up conversation and reload memory into the agent
    /// workspace immediately (or as soon as active turns drain).
    pub async fn reload_memory(&self) {
        let mut waiters = Vec::new();
        let (tx, rx) = oneshot::channel();
        if self.messages.send(Message::ReloadMemory(tx)).is_ok() {
            waiters.push(rx);
        }
        if let AutomatedRoute::Instance(auto_tx) = &self.automated {
            let (tx, rx) = oneshot::channel();
            if auto_tx.send(Message::ReloadMemory(tx)).is_ok() {
                waiters.push(rx);
            }
        }
        for rx in waiters {
            let _ = rx.await;
        }
    }

    /// Atomically tag (or clear) `project_slug` across every turn of
    /// `conversation_id` (or the active in-flight conversation when omitted)
    /// in `history.db`, and propagate the tag onto the live interactive
    /// `Conversation` and in-flight turn overrides.
    pub async fn tag_conversation_project(
        &self,
        conversation_id: Option<u64>,
        project_slug: Option<String>,
    ) -> Result<(u64, usize)> {
        let normalized = match project_slug
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(slug) => {
                crate::projects::validate_slug(slug)?;
                Some(slug.to_string())
            }
            None => None,
        };
        let (tx, rx) = oneshot::channel();
        self.messages
            .send(Message::TagConversationProject {
                conversation_id,
                project_slug: normalized,
                reply: tx,
            })
            .map_err(|_| anyhow!("the assistant conductor stopped"))?;
        rx.await
            .map_err(|_| anyhow!("the assistant conductor dropped the reply"))?
    }

    /// Queue a synchronous delegated subagent turn on the isolated subagent lane.
    /// Never writes to `history.db` or invokes the desktop presenter.
    pub fn delegate(
        &self,
        params: DelegateParams,
    ) -> std::result::Result<DelegateHandle, (FailReason, String)> {
        let target = self.route(params.actor)?.clone();
        if !self.config.subagents.enabled {
            return Err((
                FailReason::Denied,
                "subagents are disabled in configuration".to_string(),
            ));
        }
        if let Some(profile) = params.profile.as_deref()
            && let Err(msg) = self.config.resolve_profile(Some(profile))
        {
            return Err((FailReason::AgentError, msg));
        }
        let token = Arc::new(CancelToken::default());
        let id = {
            let mut shared = self
                .shared
                .lock()
                .expect("the shared state is never poisoned");
            if shared.subagent_queued >= self.config.subagents.max_queued {
                return Err((
                    FailReason::LimitReached,
                    format!(
                        "too many subagents queued (limit {})",
                        self.config.subagents.max_queued
                    ),
                ));
            }
            shared.next_id += 1;
            let id = shared.next_id;
            shared.subagent_tasks.insert(id, Arc::clone(&token));
            shared.subagent_queued += 1;
            id
        };
        let (tx, rx) = oneshot::channel();
        if let Err(mpsc::error::SendError(Message::Delegate(req))) =
            target.send(Message::Delegate(Box::new(DelegateRequest {
                id,
                params,
                reply: tx,
                token: Arc::clone(&token),
            })))
        {
            if let Ok(mut shared) = self.shared.lock() {
                shared.subagent_tasks.remove(&id);
                shared.subagent_queued = shared.subagent_queued.saturating_sub(1);
            }
            let _ = req.reply.send(Reply::Failed {
                id,
                reason: FailReason::AgentDown,
                message: "the daemon is shutting down".to_string(),
            });
        }
        Ok(DelegateHandle {
            id,
            token,
            reply: rx,
        })
    }

    /// Run Stage 1 ultra-fast binary notification triage (`true`/`false`) in
    /// memory without creating a `turns` row in `history.db`. Returns
    /// `Err((reason, message))` on failure so callers can surface unexpected
    /// errors while still releasing notifications cleanly.
    pub fn triage_notification(
        &self,
        prompt: String,
        token: Arc<CancelToken>,
    ) -> oneshot::Receiver<std::result::Result<bool, (FailReason, String)>> {
        let (tx, rx) = oneshot::channel();
        // Notification triage is automated work; the keyring only gates it
        // when it shares the OAuth agent.
        let target = match self.route(Actor::Automated) {
            Ok(target) => target,
            Err(refused) => {
                let _ = tx.send(Err(refused));
                return rx;
            }
        };
        if matches!(self.automated, AutomatedRoute::SameAsOAuth) && self.is_locked() {
            let _ = tx.send(Err((
                FailReason::KeyringLocked,
                "The login keyring is still locked.".to_string(),
            )));
            return rx;
        }
        if let Err(mpsc::error::SendError(Message::TriageNotification { reply, .. })) =
            target.send(Message::TriageNotification {
                prompt,
                token,
                reply: tx,
            })
        {
            let _ = reply.send(Err((
                FailReason::AgentDown,
                "The assistant conductor stopped.".to_string(),
            )));
        }
        rx
    }

    /// Queue an interactive, background, restricted, or isolated caller request.
    /// Returns its monotonic id, or an error if the lane queue is full or
    /// `reply_to` is invalid.
    pub fn ask(&self, params: AskParams, sink: Sink) -> std::result::Result<u64, String> {
        let is_caller = params.caller.is_some();
        if is_caller && matches!(sink, Sink::Present) {
            return Err("caller requests require wait=true or stream=true".to_string());
        }
        let mut effective_project = match params
            .project
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(slug) => {
                crate::projects::validate_slug(slug).map_err(|e| format!("{e:#}"))?;
                Some(slug.to_string())
            }
            None => None,
        };
        let orchestrated_session_id = params
            .orchestrated_session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let profile_was_explicit = params.profile.is_some();
        let mut effective_profile = params.profile;
        let mut effective_restricted = if is_caller { false } else { params.restricted };
        let mut actor = if is_caller {
            Actor::Human
        } else {
            params.actor
        };
        let effective_schedule_id = if is_caller { None } else { params.schedule_id };
        let mut reply_to_root_conv_id = None;
        let mut effective_hidden = is_caller;

        if let Some(target_id) = params.reply_to {
            if self.store.is_some()
                && let Some(sd) = &self.state_dir
            {
                let target = store::get_turn(sd, target_id)
                    .map_err(|e| format!("reading turn #{target_id}: {e:#}"))?
                    .ok_or_else(|| format!("turn #{target_id} not found in history"))?;
                let root_id = target.conversation_id.unwrap_or(target.id);
                let root_turn = if root_id != target.id {
                    store::get_turn(sd, root_id).ok().flatten()
                } else {
                    None
                };
                reply_to_root_conv_id = Some(root_id);

                // Hidden taint guard: never mix visible (`hidden = 0`) and
                // hidden (`hidden = 1`) turns inside the same thread.
                let target_hidden =
                    target.hidden || root_turn.as_ref().is_some_and(|root| root.hidden);
                if is_caller && !target_hidden {
                    return Err(format!(
                        "caller request cannot reply to visible turn #{target_id}"
                    ));
                }
                if !is_caller && target_hidden {
                    return Err(format!(
                        "visible request cannot reply to hidden turn #{target_id}"
                    ));
                }
                if target_hidden {
                    effective_hidden = true;
                }

                // Inherit project_slug from the target turn (or thread root) when
                // `--project` was not explicitly supplied.
                if effective_project.is_none() {
                    effective_project = target
                        .project_slug
                        .clone()
                        .or_else(|| root_turn.as_ref().and_then(|r| r.project_slug.clone()));
                }

                if !is_caller {
                    // Taint guard: any follow-up replying to a restricted turn or
                    // thread remains pinned to `Lane::Restricted` so untrusted
                    // notification/messenger content can never escalate to standard tools.
                    if target.lane == Lane::Restricted
                        || root_turn
                            .as_ref()
                            .is_some_and(|root| root.lane == Lane::Restricted)
                    {
                        effective_restricted = true;
                    }
                    // A reply continues automated work on the API-key agent, even
                    // when a person sends it.
                    if turn_is_automated(&target)
                        || root_turn.as_ref().is_some_and(turn_is_automated)
                    {
                        actor = Actor::Automated;
                    }
                }
                if effective_profile.is_none()
                    && !target.profile.is_empty()
                    && self.config.resolve_profile(Some(&target.profile)).is_ok()
                {
                    effective_profile = Some(target.profile);
                }
                if params.source == InputSource::Voice
                    && !profile_was_explicit
                    && self.config.routing.enabled
                    && !effective_restricted
                    && !is_caller
                    && routing::classify_voice_profile(
                        &params.text,
                        !params.attachments.is_empty(),
                        true,
                    ) == Some(TierChoice::Deep)
                {
                    effective_profile = Some(self.config.routing.deep_profile.clone());
                }
            } else {
                reply_to_root_conv_id = Some(target_id);
            }
        }

        // The restricted lane only carries notification and messenger content.
        if effective_restricted {
            actor = Actor::Automated;
        }
        let target = self.route(actor).cloned();

        let token = Arc::new(CancelToken::default());
        let mut effective_background = if is_caller { false } else { params.background };
        let effective_new = if is_caller {
            params.reply_to.is_none()
        } else {
            params.new
        };
        let mut auto_backgrounded = false;

        // Recursion depth guard: fail immediately with `FailReason::Denied`
        // without touching any lane state or active conversation.
        let depth_denied = params.depth >= 2;
        let id = {
            let mut shared = self
                .shared
                .lock()
                .expect("the shared state is never poisoned");
            if depth_denied || target.is_err() {
                shared.next_id += 1;
                shared.next_id
            } else if is_caller {
                if shared.caller_queued >= self.config.caller.max_queued {
                    return Err(format!(
                        "too many caller tasks queued (limit {})",
                        self.config.caller.max_queued
                    ));
                }
                if let Some(sid) = orchestrated_session_id.as_deref()
                    && shared
                        .caller_orchestrated_sessions
                        .values()
                        .any(|active| active == sid)
                {
                    return Err(format!(
                        "orchestrated coding session `{sid}` already has an active callback in flight"
                    ));
                }
                shared.next_id += 1;
                let id = shared.next_id;
                shared.caller_tasks.insert(id, Arc::clone(&token));
                shared.caller_queued += 1;
                if let Some(sid) = &orchestrated_session_id {
                    shared.caller_orchestrated_sessions.insert(id, sid.clone());
                }
                id
            } else {
                // Tier 1 auto-backgrounding fast-path: if heuristics unambiguously
                // classify a new non-waiting request onto the background lane and
                // there is room in the background queue, place it directly onto
                // `bg_tasks` without superseding an active interactive request.
                if actor == Actor::Human
                    && !effective_background
                    && !effective_restricted
                    && self.config.routing.enabled
                    && effective_profile.is_none()
                    && matches!(sink, Sink::Present)
                    && shared.bg_queued < self.config.tasks.max_queued
                {
                    let now = Instant::now();
                    let is_followup = params.reply_to.is_some()
                        || (!effective_new && shared.follow_up_until.is_some_and(|u| u > now));
                    if !is_followup
                        && let HeuristicResult::Decided(RouteDecision {
                            lane: LaneChoice::Background,
                            profile: tier,
                        }) = routing::classify_heuristic(
                            &params.text,
                            !params.attachments.is_empty(),
                            false,
                            true,
                            self.config.routing.auto_background,
                        )
                    {
                        effective_background = true;
                        auto_backgrounded = true;
                        effective_profile = Some(match tier {
                            TierChoice::Fast => self.config.routing.fast_profile.clone(),
                            TierChoice::Deep => self.config.routing.deep_profile.clone(),
                        });
                    }
                }
                if effective_restricted && effective_background {
                    if shared.restricted_queued >= self.config.notifications.max_queued {
                        return Err(format!(
                            "too many restricted tasks queued (limit {})",
                            self.config.notifications.max_queued
                        ));
                    }
                    shared.next_id += 1;
                    let id = shared.next_id;
                    shared.bg_tasks.insert(id, Arc::clone(&token));
                    shared.restricted_queued += 1;
                    id
                } else if effective_background {
                    if shared.bg_queued >= self.config.tasks.max_queued {
                        return Err(format!(
                            "too many background tasks queued (limit {})",
                            self.config.tasks.max_queued
                        ));
                    }
                    shared.next_id += 1;
                    let id = shared.next_id;
                    shared.bg_tasks.insert(id, Arc::clone(&token));
                    shared.bg_queued += 1;
                    if auto_backgrounded {
                        shared.last_auto_bg = Some(id);
                    }
                    id
                } else {
                    if !effective_new
                        && params.reply_to.is_none()
                        && effective_project.is_none()
                        && shared.follow_up_until.is_some_and(|u| u > Instant::now())
                    {
                        effective_project = shared.follow_up_project_slug.clone();
                    }
                    shared.next_id += 1;
                    let id = shared.next_id;
                    if let Some((_, previous)) = shared.fg_latest.replace((id, Arc::clone(&token)))
                    {
                        previous.cancel(FailReason::Superseded);
                    }
                    id
                }
            }
        };
        if (!effective_background || params.source == InputSource::Voice)
            && !is_caller
            && !depth_denied
        {
            // Barge-in: new interactive or voice requests silence any ongoing TTS playback.
            self.presenter.stop_speech(None);
        }
        let lane = if is_caller {
            Lane::Background
        } else if effective_restricted {
            Lane::Restricted
        } else if effective_background {
            Lane::Background
        } else {
            Lane::Interactive
        };
        let stored_profile = effective_profile
            .as_deref()
            .or(if is_caller {
                self.config.default_caller_profile()
            } else if effective_restricted {
                self.config.notifications.profile.as_deref()
            } else if effective_background {
                self.config.tasks.profile.as_deref()
            } else {
                None
            })
            .filter(|p| *p != "default")
            .unwrap_or("")
            .to_string();
        let origin = if is_caller {
            store::TurnOrigin::Cli
        } else if params.distill {
            store::TurnOrigin::Distill
        } else if effective_schedule_id.is_some() && params.schedule_has_script {
            store::TurnOrigin::ScheduleScript
        } else if effective_schedule_id.is_some() {
            store::TurnOrigin::Schedule
        } else {
            store::TurnOrigin::from_input_source(params.source)
        };
        if let Some(store) = &self.store {
            store.create_turn(NewTurn {
                id,
                lane,
                status: TurnStatus::Queued,
                profile: stored_profile,
                created_at_ms: store::unix_timestamp_ms(),
                request: params.text.clone(),
                attachments: params
                    .attachments
                    .iter()
                    .map(LoadedAttachment::meta)
                    .collect(),
                origin,
                schedule_id: effective_schedule_id,
                hidden: effective_hidden,
                caller: params.caller.map(|c| c.as_str().to_string()),
                project_slug: effective_project.clone(),
            });
        }
        let ask = Ask {
            id,
            text: params.text,
            new: effective_new,
            profile: effective_profile,
            background: effective_background,
            restricted: effective_restricted,
            suppress_token: params.suppress_token,
            attachments: params.attachments,
            source: params.source,
            reply_to: params.reply_to,
            reply_to_root_conv_id,
            project: effective_project,
            caller: params.caller,
            caller_cwd: params.caller_cwd,
            depth: params.depth,
            orchestrated_session_id,
            hidden: effective_hidden,
            auto_routed_fast: false,
            auto_backgrounded,
            pre_progress_shown: false,
            speech_started: false,
            captured_ambient: None,
            escalated_once: false,
            initial_icons: params.initial_icons,
            sink,
            token,
        };
        if depth_denied {
            let message = format!(
                "recursion depth limit exceeded (depth {} >= 2); refusing nested ask",
                ask.depth
            );
            tracing::warn!("request {id}: {message}");
            if let Some(store) = &self.store {
                store.finish_failed(
                    id,
                    FailReason::Denied,
                    message.clone(),
                    store::unix_timestamp_ms(),
                );
            }
            deliver(
                None,
                ask,
                Outcome::failed(FailReason::Denied, message),
                None,
                Vec::new(),
            );
            return Ok(id);
        }
        let target = match target {
            Ok(target) => target,
            Err((reason, message)) => {
                tracing::warn!("request {id}: automated work refused: no API-key agent configured");
                if let Some(store) = &self.store {
                    store.finish_failed(id, reason, message.clone(), store::unix_timestamp_ms());
                }
                deliver(
                    None,
                    ask,
                    Outcome::failed(reason, message),
                    None,
                    Vec::new(),
                );
                return Ok(id);
            }
        };
        let foreground = !ask.background && !ask.is_caller();
        if let Err(mpsc::error::SendError(Message::Ask(ask))) =
            target.send(Message::Ask(Box::new(ask)))
        {
            let ask = *ask;
            if let Ok(mut shared) = self.shared.lock() {
                if ask.is_caller() {
                    shared.caller_tasks.remove(&ask.id);
                    shared.caller_orchestrated_sessions.remove(&ask.id);
                    shared.caller_queued = shared.caller_queued.saturating_sub(1);
                } else if ask.background {
                    shared.bg_tasks.remove(&ask.id);
                    if ask.is_restricted_bg() {
                        shared.restricted_queued = shared.restricted_queued.saturating_sub(1);
                    } else {
                        shared.bg_queued = shared.bg_queued.saturating_sub(1);
                    }
                    if shared.last_auto_bg == Some(ask.id) {
                        shared.last_auto_bg = None;
                    }
                }
            }
            if let Some(store) = &self.store {
                store.finish_failed(
                    id,
                    FailReason::AgentDown,
                    "the daemon is shutting down".to_string(),
                    store::unix_timestamp_ms(),
                );
            }
            deliver(
                None,
                ask,
                Outcome::failed(FailReason::AgentDown, "the daemon is shutting down"),
                None,
                Vec::new(),
            );
        } else if foreground {
            // A superseded interactive request may be waiting in the other
            // conductor, which only evicts it when woken.
            self.wake();
        }
        Ok(id)
    }

    /// Cancel the active interactive request (`only == None`, falling back to
    /// the most recent auto-backgrounded task when the interactive lane is
    /// idle), a specific interactive or background request (`only == Some(id)`),
    /// or active post-turn TTS playback.
    pub fn cancel(&self, only: Option<u64>, reason: FailReason) -> Option<u64> {
        let speech_stopped = self.presenter.stop_speech(only);
        let cancelled = self.shared.lock().ok().and_then(|shared| match only {
            None => {
                let fg_cancelled = shared
                    .fg_latest
                    .as_ref()
                    .and_then(|(id, token)| token.cancel(reason).then_some(*id));
                fg_cancelled.or_else(|| {
                    let id = shared.last_auto_bg?;
                    let token = shared.bg_tasks.get(&id)?;
                    token.cancel(reason).then_some(id)
                })
            }
            Some(target) => {
                if let Some((id, token)) = shared.fg_latest.as_ref()
                    && *id == target
                {
                    token.cancel(reason).then_some(*id)
                } else if let Some(token) = shared.bg_tasks.get(&target) {
                    token.cancel(reason).then_some(target)
                } else if let Some(token) = shared.subagent_tasks.get(&target) {
                    token.cancel(reason).then_some(target)
                } else if let Some(token) = shared.caller_tasks.get(&target) {
                    token.cancel(reason).then_some(target)
                } else {
                    None
                }
            }
        });
        if cancelled.is_some() {
            self.wake();
        }
        cancelled.or(speech_stopped)
    }

    pub fn status(&self) -> Status {
        let shared = self
            .shared
            .lock()
            .expect("the shared state is never poisoned");
        let now = Instant::now();
        let waiting = shared
            .fg_latest
            .as_ref()
            .filter(|(_, token)| {
                token.reason().is_none() && !token.state.lock().map(|s| s.finished).unwrap_or(true)
            })
            .map(|(id, _)| *id);
        let (running, running_secs, running_profile) = match &shared.running {
            Some((id, since, profile)) => (
                Some(*id),
                Some(since.elapsed().as_secs_f64()),
                profile.clone(),
            ),
            None => (waiting, None, None),
        };
        let (speak, speaking) = self.presenter.speak_status();
        let speaking_turn_id = self.presenter.active_speech_turn_id();
        let mut bg_running_ids = shared.bg_running_ids.clone();
        bg_running_ids.extend_from_slice(&shared.automated_bg_running_ids);
        bg_running_ids.sort_unstable();
        bg_running_ids.dedup();
        Status {
            agent: shared.agent,
            automated_agent: matches!(self.automated, AutomatedRoute::Instance(_))
                .then_some(shared.automated_agent),
            running,
            running_secs,
            running_profile,
            follow_up_secs: shared
                .follow_up_until
                .filter(|until| *until > now)
                .map(|until| (until - now).as_secs_f64()),
            handled: shared.handled,
            background_running: shared.bg_running + shared.automated_bg_running,
            background_queued: shared.bg_queued,
            bg_running_ids,
            speak,
            speaking,
            speaking_turn_id,
            running_schedules: Vec::new(),
        }
    }

    /// Start on-demand document/selection TTS playback via the presenter.
    pub fn read_aloud(
        &self,
        text: String,
    ) -> std::result::Result<(u64, oneshot::Receiver<()>), String> {
        self.presenter.read_aloud(text)
    }

    /// Immediately stop active or queued TTS speech (optionally scoped to `only`).
    pub fn stop_speech(&self, only: Option<u64>) -> Option<u64> {
        self.presenter.stop_speech(only)
    }

    pub fn control_speak(&self, action: SpeakAction) -> (bool, bool) {
        let (current_enabled, current_speaking) = self.presenter.speak_status();
        let next = match action {
            SpeakAction::Status => return (current_enabled, current_speaking),
            SpeakAction::On => true,
            SpeakAction::Off => false,
            SpeakAction::Toggle => !current_enabled,
        };
        self.presenter.set_speak_enabled(next);
        if let Some(state_dir) = &self.state_dir
            && let Err(e) = store::save_speak_state(state_dir, next)
        {
            tracing::warn!(
                "cannot persist speak state in {}: {e:#}",
                state_dir.display()
            );
        }
        if !next {
            self.presenter.stop_speech(None);
        }
        self.presenter.speak_status()
    }

    /// Stop the conductor and the agent; waits for neither.
    pub fn shutdown(&self) {
        self.stop.cancel(FailReason::AgentDown);
        self.broadcast(|| Message::Shutdown);
    }
}

/// Start the conductor task.
pub fn spawn(config: Arc<Config>, presenter: Arc<dyn Presenter>) -> (Handle, JoinHandle<()>) {
    spawn_with_context(config, presenter, Arc::new(SystemContext))
}

/// Start the conductor task with a custom ambient context provider (for tests).
pub fn spawn_with_context(
    config: Arc<Config>,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
) -> (Handle, JoinHandle<()>) {
    spawn_with_store(config, presenter, context, None)
}

/// Start the conductor task wired to a persistent SQLite [`Store`].
pub fn spawn_with_store(
    config: Arc<Config>,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    store: Option<(Store, u64)>,
) -> (Handle, JoinHandle<()>) {
    spawn_with_deps(
        config,
        presenter,
        context,
        store,
        Arc::new(DbusKeyringWatcher),
    )
}

/// Start the conductor task with injectable store and keyring watcher (for daemon & tests).
pub fn spawn_with_deps(
    config: Arc<Config>,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    store: Option<(Store, u64)>,
    keyring: Arc<dyn KeyringWatcher>,
) -> (Handle, JoinHandle<()>) {
    spawn_with_deps_and_socket(config, presenter, context, store, keyring, None)
}

/// Start the conductor task with injectable store, keyring watcher, and daemon
/// socket path (propagated into `mcp_config.json` for `hey-computer mcp-subagent`).
pub fn spawn_with_deps_and_socket(
    config: Arc<Config>,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    store: Option<(Store, u64)>,
    keyring: Arc<dyn KeyringWatcher>,
    socket: Option<PathBuf>,
) -> (Handle, JoinHandle<()>) {
    let (store, initial_last_id) = match store {
        Some((s, id)) => (Some(s), id),
        None => (None, 0),
    };
    let state_dir = if !config.state_dir.as_os_str().is_empty() || store.is_some() {
        config.state_dir().ok()
    } else {
        None
    };
    let initial_speak = match &state_dir {
        Some(sd) => store::load_speak_state(sd, config.present.speak.enabled),
        None => config.present.speak.enabled,
    };
    presenter.set_speak_enabled(initial_speak);

    let shared = Arc::new(Mutex::new(Shared {
        next_id: initial_last_id,
        fg_latest: None,
        last_auto_bg: None,
        bg_tasks: HashMap::new(),
        bg_running: 0,
        bg_running_ids: Vec::new(),
        bg_queued: 0,
        restricted_queued: 0,
        subagent_tasks: HashMap::new(),
        subagent_queued: 0,
        caller_tasks: HashMap::new(),
        caller_queued: 0,
        caller_orchestrated_sessions: HashMap::new(),
        agent: AgentState::Down,
        automated_agent: AgentState::Down,
        automated_bg_running: 0,
        automated_bg_running_ids: Vec::new(),
        running: None,
        follow_up_until: None,
        follow_up_project_slug: None,
        handled: 0,
    }));
    let stop = Arc::new(CancelToken::default());
    let route = config.automation_route();
    let deps = ConductorDeps {
        presenter: Arc::clone(&presenter),
        context,
        keyring,
        store: store.clone(),
        state_dir: state_dir.clone(),
        socket,
        shared: Arc::clone(&shared),
        stop: Arc::clone(&stop),
    };
    let (oauth, messages) = Conductor::new(
        Credential::OAuth,
        route == AutomationRoute::SameAsOAuth,
        Arc::clone(&config),
        &deps,
    );
    let (automated, task) = if route == AutomationRoute::ApiKey {
        let (api, api_tx) = Conductor::new(
            Credential::ApiKey,
            true,
            Arc::new(config.automated_config()),
            &deps,
        );
        let stop = Arc::clone(&stop);
        let task = tokio::spawn(async move {
            let mut oauth = tokio::spawn(oauth.run());
            let mut api = tokio::spawn(api.run());
            let (first, other) = tokio::select! {
                ended = &mut oauth => (ended, api),
                ended = &mut api => (ended, oauth),
            };
            if stop.reason().is_some() {
                // Shutting down: the other one stops its agent as well.
                let _ = other.await;
            } else {
                // One died on its own: end both, so the daemon exits and is
                // restarted rather than answering half its requests.
                other.abort();
            }
            if let Err(e) = first
                && e.is_panic()
            {
                std::panic::resume_unwind(e.into_panic());
            }
        });
        (AutomatedRoute::Instance(api_tx), task)
    } else {
        let automated = if route == AutomationRoute::SameAsOAuth {
            AutomatedRoute::SameAsOAuth
        } else {
            AutomatedRoute::Unconfigured
        };
        (automated, tokio::spawn(oauth.run()))
    };
    if route == AutomationRoute::Unconfigured {
        tracing::warn!(
            "no API key for automated work ([automation]); scheduled jobs, notification \
             enrichment, phone self-chat and distill are refused"
        );
    }
    (
        Handle {
            config,
            presenter,
            state_dir,
            shared,
            messages,
            automated,
            stop,
            store,
        },
        task,
    )
}

/// What every conductor shares.
struct ConductorDeps {
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    keyring: Arc<dyn KeyringWatcher>,
    store: Option<Store>,
    state_dir: Option<PathBuf>,
    socket: Option<PathBuf>,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<CancelToken>,
}

impl Conductor {
    fn new(
        credential: Credential,
        serves_restricted: bool,
        config: Arc<Config>,
        deps: &ConductorDeps,
    ) -> (Self, mpsc::UnboundedSender<Message>) {
        let (messages, inbox) = mpsc::unbounded_channel();
        let (done_tx, done_rx) = mpsc::unbounded_channel();
        let (subagent_done_tx, subagent_done_rx) = mpsc::unbounded_channel();
        let mut known_mcp_servers: Vec<String> = config.mcp.keys().cloned().collect();
        for internal in [
            crate::mcp::INTERNAL_UI_MCP_SERVER,
            crate::mcp::INTERNAL_SUBAGENT_MCP_SERVER,
        ] {
            if !known_mcp_servers.iter().any(|s| s == internal) {
                known_mcp_servers.push(internal.to_string());
            }
        }
        let conductor = Self {
            credential,
            serves_restricted,
            policy: Arc::new(
                LanePolicy::standard(&config.permissions.deny)
                    .with_subagents(config.subagents.enabled)
                    .with_known_mcp_servers(known_mcp_servers),
            ),
            config,
            presenter: Arc::clone(&deps.presenter),
            context: Arc::clone(&deps.context),
            keyring: Arc::clone(&deps.keyring),
            keyring_locked: false,
            fg_lock_deadline: None,
            store: deps.store.clone(),
            state_dir: deps.state_dir.clone(),
            socket: deps.socket.clone(),
            shared: Arc::clone(&deps.shared),
            inbox,
            inbox_tx: messages.clone(),
            done_tx,
            done_rx,
            subagent_done_tx,
            subagent_done_rx,
            stop: Arc::clone(&deps.stop),
            live: None,
            paths: None,
            conversation: None,
            fg_active: None,
            fg_pending: None,
            bg_active: HashSet::new(),
            bg_conv_ids: HashMap::new(),
            in_flight_project_overrides: HashMap::new(),
            bg_queue: VecDeque::new(),
            restricted_active: HashSet::new(),
            restricted_queue: VecDeque::new(),
            subagent_active: HashSet::new(),
            subagent_queue: VecDeque::new(),
            caller_active: HashSet::new(),
            caller_queue: VecDeque::new(),
            active_parents: HashMap::new(),
            recently_cancelled_sessions: VecDeque::new(),
            triage_active: 0,
            failures: 0,
            restart_at: None,
            next_memory_check: None,
            pending_memory_reload: false,
            last_used: Instant::now(),
            last_death_detail: None,
        };
        (conductor, messages)
    }
}

/// A pre-opened session configured for a specific `(model, thought_level)`.
/// MCP server allowlists are enforced per turn by `LanePolicy`.
struct SpareSession {
    session: String,
    model: String,
    thought_level: String,
}

/// A running agent process shared by concurrent lanes.
struct Live {
    conn: Connection,
    exited: Option<oneshot::Receiver<()>>,
    started: Instant,
    /// A session made ahead of time for the default interactive profile.
    spare: Option<SpareSession>,
    /// A minimal session made ahead of time for Stage 1 notification triage.
    spare_restricted: Option<SpareSession>,
    /// Initial `(model, thought_level)` reported by the agent's first `session/new`.
    agent_defaults: (String, String),
    /// Set when one session wedged on cancel while sibling lanes are still active;
    /// stop and restart the agent once active turns drain.
    draining: bool,
    /// Set on `auth_required`; stop the agent (without auto-restart) once idle.
    auth_failed: bool,
}

struct Conversation {
    session: String,
    /// First turn id in this conversation (for threading in history.db).
    conversation_id: u64,
    /// Most recent completed turn id in this live session (for Path A `reply_to`).
    last_turn_id: Option<u64>,
    profile_name: Option<String>,
    model: String,
    thought_level: String,
    /// Project slug associated with this live conversation, if any.
    project_slug: Option<String>,
    /// When the last turn ended; follow-ups are measured from here.
    last: Instant,
    turns: u32,
}

struct TurnFinished {
    ask: Ask,
    session: String,
    conv_id: Option<u64>,
    used_profile: Option<String>,
    started: Instant,
    end: TurnEnd,
}

struct Conductor {
    /// Which agent this conductor runs: the OAuth login or the API-key agent.
    credential: Credential,
    /// Whether notification triage and enrichment come here, so this agent
    /// keeps a spare restricted session.
    serves_restricted: bool,
    config: Arc<Config>,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    keyring: Arc<dyn KeyringWatcher>,
    keyring_locked: bool,
    fg_lock_deadline: Option<Instant>,
    store: Option<Store>,
    state_dir: Option<PathBuf>,
    socket: Option<PathBuf>,
    policy: Arc<LanePolicy>,
    shared: Arc<Mutex<Shared>>,
    inbox: mpsc::UnboundedReceiver<Message>,
    inbox_tx: mpsc::UnboundedSender<Message>,
    done_tx: mpsc::UnboundedSender<TurnFinished>,
    done_rx: mpsc::UnboundedReceiver<TurnFinished>,
    subagent_done_tx: mpsc::UnboundedSender<SubagentFinished>,
    subagent_done_rx: mpsc::UnboundedReceiver<SubagentFinished>,
    stop: Arc<CancelToken>,
    live: Option<Live>,
    paths: Option<Paths>,
    conversation: Option<Conversation>,
    fg_active: Option<u64>,
    fg_pending: Option<Ask>,
    bg_active: HashSet<u64>,
    /// Root conversation ID for each active non-restricted, non-caller background turn.
    bg_conv_ids: HashMap<u64, u64>,
    /// Mid-turn `projects switch` / `--clear` overrides keyed by root conversation ID,
    /// consumed in `handle_finished` so live answers preserve explicit `None` clears.
    in_flight_project_overrides: HashMap<u64, Option<String>>,
    bg_queue: VecDeque<Ask>,
    restricted_active: HashSet<u64>,
    restricted_queue: VecDeque<Ask>,
    subagent_active: HashSet<u64>,
    subagent_queue: VecDeque<SubagentTask>,
    caller_active: HashSet<u64>,
    caller_queue: VecDeque<Ask>,
    active_parents: HashMap<u64, ActiveParent>,
    recently_cancelled_sessions: VecDeque<String>,
    triage_active: usize,
    /// Agent deaths in a row, for the restart back-off.
    failures: u32,
    restart_at: Option<Instant>,
    next_memory_check: Option<Instant>,
    pending_memory_reload: bool,
    last_used: Instant,
    /// Last reaped exit detail from `agent_died`, shared across any turns that
    /// failed on the same agent crash.
    last_death_detail: Option<String>,
}

/// How one turn ended.
struct TurnEnd {
    outcome: Outcome,
    tool_icons: Vec<String>,
    /// False when the agent stdout closed mid-turn.
    alive: bool,
    /// True when `session/cancel` timed out and the session is wedged.
    wedged: bool,
    /// The session should not be continued (for example, the agent refused
    /// the prompt, timed out, or hit a per-turn budget).
    broken: bool,
    /// The agent rejected the turn for lack of a login and must be restarted
    /// on the next request to re-read the keyring.
    auth_required: bool,
}

enum Step {
    Responded(Result<Result<Value, CallError>, oneshot::error::RecvError>),
    Event(Option<SessionEvent>),
    DelegateActivity,
    Quiet,
    TurnTimeout,
    Cancelled(FailReason),
}

#[derive(Clone, Copy)]
struct Budgets {
    inactivity: Option<Duration>,
    max_turn: Option<Duration>,
    max_tool_calls: Option<usize>,
    max_repeat_tool_calls: Option<usize>,
}

fn clamp_inactivity(inactivity: Option<Duration>, max_turn: Option<Duration>) -> Option<Duration> {
    match (inactivity, max_turn) {
        (Some(i), Some(m)) => Some(i.min(m)),
        (i, _) => i,
    }
}

struct TurnContext<'a> {
    policy: &'a LanePolicy,
    icons: &'a IconResolver,
    initial_icons: &'a [String],
    budgets: Budgets,
    progress: Option<&'a Arc<dyn Presenter>>,
    speech: Option<&'a Arc<dyn Presenter>>,
    force_speech: bool,
    stream_tx: Option<&'a mpsc::UnboundedSender<Reply>>,
    delegate_state: Option<&'a Arc<ParentDelegateState>>,
    agent_dir: Option<&'a Path>,
    id: u64,
}

enum TurnAbort {
    Quiet,
    TurnTimeout(Duration),
    ToolLimit(usize),
    RepeatToolLoop { count: usize, tool: String },
    DeniedTool(String),
    Cancelled(FailReason),
}

/// Counts distinct tool calls in a single turn without double-counting
/// repeated `tool_call` updates or the matching `session/request_permission`,
/// exempts internal `<agent_dir>/.../mcp/` lazy schema `read_file` calls from
/// `max_tool_calls`, and detects consecutive identical tool-call retry loops
/// without falsely tripping on parallel argument-less `tool_call` stubs.
#[derive(Default)]
struct ToolTracker {
    agent_dir: Option<PathBuf>,
    seen: HashSet<String>,
    calls: Vec<TrackedCall>,
    exempt_count: usize,
}

struct TrackedCall {
    id: Option<String>,
    sig: (String, String),
    has_args: bool,
    confirmed: bool,
    is_read: bool,
    exempt_schema_read: bool,
    pending_path: bool,
}

impl ToolTracker {
    fn new(agent_dir: Option<PathBuf>) -> Self {
        Self {
            agent_dir,
            ..Self::default()
        }
    }

    fn classify_read(&mut self, call: &Value) -> (bool, bool, bool) {
        let is_read = is_read_tool(call);
        if !is_read || self.agent_dir.is_none() {
            return (is_read, false, false);
        }
        match extract_read_path(call) {
            Some(path) => {
                if self.exempt_count < MAX_EXEMPT_SCHEMA_READS
                    && is_internal_mcp_schema_path(&path, self.agent_dir.as_deref())
                {
                    self.exempt_count += 1;
                    (true, true, false)
                } else {
                    (true, false, false)
                }
            }
            None => {
                let pending = self.exempt_count < MAX_EXEMPT_SCHEMA_READS;
                (true, false, pending)
            }
        }
    }

    fn record_update(&mut self, call: &Value) -> bool {
        let id = acp::tool_call_id(call);
        let (sig, has_args) = tool_signature(call);
        match id {
            Some(id) => {
                if self.seen.insert(id.to_string()) {
                    let (is_read, exempt_schema_read, pending_path) = self.classify_read(call);
                    self.calls.push(TrackedCall {
                        id: Some(id.to_string()),
                        sig,
                        has_args,
                        confirmed: has_args,
                        is_read,
                        exempt_schema_read,
                        pending_path,
                    });
                    true
                } else {
                    let resolved_path = extract_read_path(call);
                    self.upgrade(id, sig, has_args, has_args, resolved_path.as_deref(), false);
                    false
                }
            }
            None => {
                let (is_read, exempt_schema_read, _) = self.classify_read(call);
                self.calls.push(TrackedCall {
                    id: None,
                    sig,
                    has_args,
                    confirmed: has_args,
                    is_read,
                    exempt_schema_read,
                    pending_path: false,
                });
                true
            }
        }
    }

    fn record_followup_update(&mut self, call: &Value) {
        let Some(id) = acp::tool_call_id(call) else {
            return;
        };
        if !self.seen.contains(id) {
            return;
        }
        let (sig, has_args) = tool_signature(call);
        let terminal = matches!(
            call.get("status").and_then(Value::as_str),
            Some("completed" | "failed" | "cancelled")
        );
        let resolved_path = extract_read_path(call);
        self.upgrade(
            id,
            sig,
            has_args,
            has_args || terminal,
            resolved_path.as_deref(),
            terminal,
        );
    }

    fn record_permission(&mut self, call: Option<&Value>) -> bool {
        let Some(call) = call else {
            return false;
        };
        let Some(id) = acp::tool_call_id(call) else {
            return false;
        };
        let (sig, has_args) = tool_signature(call);
        if self.seen.insert(id.to_string()) {
            let (is_read, exempt_schema_read, _) = self.classify_read(call);
            self.calls.push(TrackedCall {
                id: Some(id.to_string()),
                sig,
                has_args,
                confirmed: true,
                is_read,
                exempt_schema_read,
                pending_path: false,
            });
            true
        } else {
            let resolved_path = extract_read_path(call);
            self.upgrade(id, sig, has_args, true, resolved_path.as_deref(), true);
            false
        }
    }

    fn upgrade(
        &mut self,
        id: &str,
        sig: (String, String),
        has_args: bool,
        confirm: bool,
        resolved_path: Option<&str>,
        finalize_pending: bool,
    ) {
        let agent_dir = self.agent_dir.clone();
        if let Some(entry) = self
            .calls
            .iter_mut()
            .rev()
            .find(|c| c.id.as_deref() == Some(id))
        {
            if has_args || (!entry.has_args && sig.1 != "{}") {
                entry.sig = sig;
                entry.has_args = entry.has_args || has_args;
            }
            if confirm {
                entry.confirmed = true;
            }
            if entry.is_read && !entry.exempt_schema_read {
                if let Some(path) = resolved_path {
                    entry.pending_path = false;
                    if self.exempt_count < MAX_EXEMPT_SCHEMA_READS
                        && is_internal_mcp_schema_path(path, agent_dir.as_deref())
                    {
                        entry.exempt_schema_read = true;
                        self.exempt_count += 1;
                    }
                } else if finalize_pending {
                    entry.pending_path = false;
                }
            }
        }
    }

    #[cfg(test)]
    fn count(&self) -> usize {
        self.calls.len()
    }

    fn budget_count(&self) -> usize {
        self.calls
            .iter()
            .filter(|c| !c.exempt_schema_read && !c.pending_path)
            .count()
    }

    fn is_exempt_call(&self, call: &Value) -> bool {
        if let Some(id) = acp::tool_call_id(call) {
            self.calls
                .iter()
                .rev()
                .find(|c| c.id.as_deref() == Some(id))
                .is_some_and(|c| c.exempt_schema_read)
        } else {
            self.calls.last().is_some_and(|c| c.exempt_schema_read)
        }
    }

    fn repeat_streak(&self) -> usize {
        let mut confirmed = self.calls.iter().rev().filter(|c| c.confirmed);
        let Some(last) = confirmed.next() else {
            return 0;
        };
        1 + confirmed.take_while(|c| c.sig == last.sig).count()
    }

    fn last_tool_name(&self) -> String {
        self.calls
            .iter()
            .rev()
            .find(|c| c.confirmed)
            .or_else(|| self.calls.last())
            .map(|c| c.sig.0.clone())
            .unwrap_or_else(|| "tool".to_string())
    }
}

fn is_read_tool(call: &Value) -> bool {
    call.get("name").and_then(Value::as_str) == Some("read_file")
        || call.get("kind").and_then(Value::as_str) == Some("read")
}

fn extract_read_path(call: &Value) -> Option<String> {
    for key in ["rawInput", "args"] {
        if let Some(input) = call.get(key)
            && let Some(path) = input
                .get("Path")
                .or_else(|| input.get("path"))
                .or_else(|| input.get("file_path"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            return Some(path.to_string());
        }
    }
    call.get("locations")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|loc| loc.get("path"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn is_internal_mcp_schema_path(path_str: &str, agent_dir: Option<&Path>) -> bool {
    let Some(agent_dir) = agent_dir else {
        return false;
    };
    let path = Path::new(path_str);
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    let Ok(rel) = path.strip_prefix(agent_dir) else {
        return false;
    };
    if rel.starts_with("workspace") {
        return false;
    }
    rel.components().any(|c| {
        let s = c.as_os_str();
        s == "mcp"
            || s == crate::mcp::INTERNAL_UI_MCP_SERVER
            || s == crate::mcp::INTERNAL_SUBAGENT_MCP_SERVER
    })
}

fn tool_signature(call: &Value) -> ((String, String), bool) {
    let raw_name = call
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let name = if raw_name == Some("call_mcp_tool") {
        match (acp::mcp_server_name(call), acp::mcp_tool_name(call)) {
            (Some(s), Some(t)) => format!("mcp:{s}/{t}"),
            (Some(s), None) => format!("mcp:{s}"),
            _ => "call_mcp_tool".to_string(),
        }
    } else if let Some(n) = raw_name {
        n.to_string()
    } else {
        call.get("kind")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("other")
            .to_string()
    };

    let input = ["rawInput", "args"]
        .into_iter()
        .find_map(|key| call.get(key).filter(|v| !is_empty_json(v)));
    let (args, has_args) = match input {
        Some(v) => (canonical_json(v), true),
        None => {
            if let Some(cmd) = acp::tool_command(call).filter(|c| !c.trim().is_empty()) {
                (canonical_json(&Value::String(cmd)), true)
            } else if let Some(title) = call
                .get("title")
                .and_then(Value::as_str)
                .filter(|t| !t.trim().is_empty())
            {
                (canonical_json(&Value::String(title.to_string())), false)
            } else {
                ("{}".to_string(), false)
            }
        }
    };
    ((name, args), has_args)
}

fn is_empty_json(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Object(map) => map.is_empty(),
        Value::Array(arr) => arr.is_empty(),
        Value::String(s) => s.is_empty(),
        _ => false,
    }
}

/// Deterministic JSON serialization with object keys sorted lexicographically.
fn canonical_json(value: &Value) -> String {
    fn write_canon(v: &Value, out: &mut String) {
        match v {
            Value::Object(map) => {
                let sorted: BTreeMap<&str, &Value> =
                    map.iter().map(|(k, v)| (k.as_str(), v)).collect();
                out.push('{');
                for (i, (k, val)) in sorted.into_iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    if let Ok(ks) = serde_json::to_string(k) {
                        out.push_str(&ks);
                    }
                    out.push(':');
                    write_canon(val, out);
                }
                out.push('}');
            }
            Value::Array(arr) => {
                out.push('[');
                for (i, val) in arr.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_canon(val, out);
                }
                out.push(']');
            }
            primitive => {
                if let Ok(s) = serde_json::to_string(primitive) {
                    out.push_str(&s);
                }
            }
        }
    }
    let mut out = String::new();
    write_canon(value, &mut out);
    out
}

/// Check whether a completed answer matches `suppress_token` (e.g.
/// `HEARTBEAT_OK`). Never suppresses when commands were refused.
pub fn is_suppressed(text: &str, token: &str, denied: &[String]) -> bool {
    if !denied.is_empty() {
        return false;
    }
    let target = token.trim();
    if target.is_empty() {
        return false;
    }
    let mut candidate = text.trim();
    if let Some(inner) = candidate
        .strip_prefix("```")
        .and_then(|rest| rest.strip_suffix("```"))
    {
        candidate = match inner.find('\n') {
            Some(nl) => inner[nl + 1..].trim(),
            None => inner.trim(),
        };
    } else if let Some(inner) = candidate
        .strip_prefix("**")
        .and_then(|rest| rest.strip_suffix("**"))
    {
        candidate = inner.trim();
    } else if let Some(inner) = candidate
        .strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
    {
        candidate = inner.trim();
    }
    candidate = candidate.trim_end_matches(['.', '!']).trim();
    candidate == target
}

impl Conductor {
    async fn ensure_keyring_ready(&mut self) -> bool {
        if !self.config.agent.wait_for_keyring {
            return true;
        }
        if self.keyring_locked {
            return false;
        }
        match self.keyring.check_locked().await {
            KeyringStatus::Locked => {
                self.keyring_locked = true;
                self.set_agent(AgentState::Locked);
                tracing::info!("login keyring is locked; waiting before starting the agent");
                false
            }
            KeyringStatus::Unlocked | KeyringStatus::Unavailable => true,
        }
    }

    async fn run(mut self) {
        let stop = Arc::clone(&self.stop);
        if self.config.agent.warm_start {
            // A start that hangs must not hold up a shutdown; dropping it
            // kills the half-started agent.
            let ready = tokio::select! {
                ready = self.ensure_keyring_ready() => ready,
                _ = stop.cancelled() => false,
            };
            if ready && stop.reason().is_none() {
                tokio::select! {
                    () = self.start_warm() => {}
                    _ = stop.cancelled() => {}
                }
            }
        }
        let mut keyring_wait: Option<Pin<Box<dyn Future<Output = ()> + Send>>> = None;
        loop {
            if self.keyring_locked && keyring_wait.is_none() {
                let kr = Arc::clone(&self.keyring);
                keyring_wait = Some(Box::pin(async move {
                    kr.wait_unlocked().await;
                }));
            } else if !self.keyring_locked {
                keyring_wait = None;
            }
            let restart_at = self.restart_at;
            let fg_lock_deadline = self.fg_lock_deadline;
            let idle_at = self.idle_deadline();
            let memory_at = self.memory_check_deadline();
            if stop.reason().is_some() {
                break;
            }
            tokio::select! {
                // Keep a deterministic biased order: completions, keyring unlock,
                // lock grace, inbox, agent exit, then timers.
                biased;
                finished = self.done_rx.recv() => {
                    if let Some(finished) = finished {
                        self.handle_finished(finished).await;
                        if self.pending_memory_reload {
                            self.maybe_reload_changed_memory().await;
                        }
                        self.dispatch_ready().await;
                    }
                }
                sub_finished = self.subagent_done_rx.recv() => {
                    if let Some(finished) = sub_finished {
                        self.handle_subagent_finished(finished).await;
                        if self.pending_memory_reload {
                            self.maybe_reload_changed_memory().await;
                        }
                        self.dispatch_ready().await;
                    }
                }
                () = poll_opt(&mut keyring_wait) => {
                    keyring_wait = None;
                    self.keyring_locked = false;
                    self.fg_lock_deadline = None;
                    self.set_agent(AgentState::Down);
                    tracing::info!("login keyring unlocked; resuming agent startup");
                    if self.config.agent.warm_start
                        && self.live.is_none()
                        && self.fg_pending.is_none()
                        && self.bg_queue.is_empty()
                        && self.restricted_queue.is_empty()
                        && self.subagent_queue.is_empty()
                        && self.caller_queue.is_empty()
                    {
                        tokio::select! {
                            () = self.start_warm() => {}
                            _ = stop.cancelled() => {}
                        }
                    }
                    self.dispatch_ready().await;
                }
                () = sleep_until(fg_lock_deadline) => {
                    self.fg_lock_deadline = None;
                    if self.keyring_locked
                        && let Some(ask) = self.fg_pending.take()
                    {
                        let profile = self.effective_display_profile(&ask);
                        self.finish_request(
                            ask,
                            Outcome::failed(
                                FailReason::KeyringLocked,
                                "The login keyring is still locked. Unlock your session and try again.",
                            ),
                            profile,
                            false,
                            Vec::new(),
                        );
                    }
                }
                message = self.inbox.recv() => match message {
                    Some(Message::Ask(ask)) => {
                        let mut ask = *ask;
                        if ask.token.reason().is_none() {
                            if ask.auto_backgrounded && matches!(ask.sink, Sink::Present) {
                                let preview =
                                    attachments::progress_label(&ask.text, &ask.attachments);
                                self.presenter.present(Presentation::Notice {
                                    summary: "Working in the background".to_string(),
                                    body: preview,
                                    urgency: Urgency::Low,
                                    replaces_id: None,
                                });
                            }
                            if (ask.auto_backgrounded
                                || (ask.source == InputSource::Voice
                                    && !ask.restricted
                                    && !ask.is_caller()))
                                && ask.captured_ambient.is_none()
                                && self.config.context.is_enabled()
                            {
                                ask.captured_ambient =
                                    Some(self.context.gather(&self.config.context).await);
                            }
                        }
                        self.enqueue(ask);
                        self.dispatch_ready().await;
                    }
                    Some(Message::Delegate(req)) => {
                        self.enqueue_delegate(*req);
                        self.dispatch_ready().await;
                    }
                    Some(Message::TriageNotification {
                        prompt,
                        token,
                        reply,
                    }) => {
                        self.start_notification_triage(prompt, token, reply).await;
                    }
                    Some(Message::FinishTriage {
                        session,
                        alive,
                        wedged,
                        auth_required,
                    }) => {
                        self.finish_notification_triage(session, alive, wedged, auth_required)
                            .await;
                        if self.pending_memory_reload {
                            self.maybe_reload_changed_memory().await;
                        }
                    }
                    Some(Message::ReloadMemory(reply)) => {
                        if self.is_completely_idle() && !self.is_in_follow_up_window() {
                            self.pending_memory_reload = false;
                            self.reload_memory_now().await;
                        } else {
                            self.pending_memory_reload = true;
                        }
                        let _ = reply.send(());
                    }
                    Some(Message::TagConversationProject {
                        conversation_id,
                        project_slug,
                        reply,
                    }) => {
                        let resolved = match conversation_id {
                            Some(id) => Ok(id),
                            None => self.resolve_active_conversation_id(),
                        };
                        let result = match resolved {
                            Ok(resolved_cid) => {
                                let db_res = if let Some(store) = &self.store {
                                    store
                                        .tag_conversation_project(
                                            resolved_cid,
                                            project_slug.clone(),
                                        )
                                        .await
                                } else if let Some(sd) = &self.state_dir {
                                    store::tag_conversation_project(
                                        sd,
                                        resolved_cid,
                                        project_slug.as_deref(),
                                    )
                                } else {
                                    Ok(0)
                                };
                                if db_res.is_ok() {
                                    let is_fg_in_flight = self.fg_active.is_some()
                                        && self
                                            .conversation
                                            .as_ref()
                                            .is_some_and(|c| c.conversation_id == resolved_cid);
                                    let is_bg_in_flight = self
                                        .bg_conv_ids
                                        .values()
                                        .any(|&cid| cid == resolved_cid);
                                    if is_fg_in_flight || is_bg_in_flight {
                                        self.in_flight_project_overrides
                                            .insert(resolved_cid, project_slug.clone());
                                    }
                                    if let Some(conv) = &mut self.conversation
                                        && conv.conversation_id == resolved_cid
                                    {
                                        conv.project_slug = project_slug.clone();
                                        if self.credential != Credential::ApiKey
                                            && let Ok(mut shared) = self.shared.lock()
                                        {
                                            shared.follow_up_project_slug = project_slug;
                                        }
                                    }
                                }
                                db_res.map(|n| (resolved_cid, n))
                            }
                            Err(err) => Err(err),
                        };
                        let _ = reply.send(result);
                    }
                    Some(Message::Wake) => {
                        self.evict_cancelled_queued();
                        if self.pending_memory_reload {
                            self.maybe_reload_changed_memory().await;
                        }
                        self.dispatch_ready().await;
                    }
                    Some(Message::Shutdown) | None => break,
                },
                () = wait_exited(&mut self.live) => {
                    if let Some(live) = self.live.take() {
                        let detail = self.agent_died(live).await;
                        self.last_death_detail = Some(detail);
                    }
                }
                () = sleep_until(restart_at) => {
                    self.restart_at = None;
                    let ready = tokio::select! {
                        ready = self.ensure_keyring_ready() => ready,
                        _ = stop.cancelled() => false,
                    };
                    if ready && stop.reason().is_none() {
                        tokio::select! {
                            () = self.start_warm() => {}
                            _ = stop.cancelled() => {}
                        }
                    }
                    self.dispatch_ready().await;
                }
                () = sleep_until(idle_at) => {
                    tracing::info!("stopping the idle agent");
                    self.stop_agent().await;
                }
                () = sleep_until(memory_at) => {
                    self.next_memory_check = None;
                    self.maybe_reload_changed_memory().await;
                }
            }
        }

        // Let active turns complete their cancel_turn and report outcomes.
        let shutdown_deadline = tokio::time::Instant::now() + CANCEL_GRACE;
        while self.has_active_turns() {
            tokio::select! {
                finished = self.done_rx.recv() => match finished {
                    Some(finished) => self.handle_finished(finished).await,
                    None => break,
                },
                sub_finished = self.subagent_done_rx.recv() => match sub_finished {
                    Some(finished) => self.handle_subagent_finished(finished).await,
                    None => break,
                },
                () = tokio::time::sleep_until(shutdown_deadline) => break,
            }
        }

        // Drain anything still waiting in queues or the inbox.
        if let Some(ask) = self.fg_pending.take() {
            let profile = self.effective_display_profile(&ask);
            self.finish_request(
                ask,
                cancelled(FailReason::AgentDown),
                profile,
                false,
                Vec::new(),
            );
        }
        while let Some(ask) = self.restricted_queue.pop_front() {
            let profile = self.effective_display_profile(&ask);
            self.finish_request(
                ask,
                cancelled(FailReason::AgentDown),
                profile,
                true,
                Vec::new(),
            );
        }
        while let Some(task) = self.subagent_queue.pop_front() {
            self.finish_subagent_early(task, cancelled(FailReason::AgentDown), true);
        }
        while let Some(ask) = self.caller_queue.pop_front() {
            let profile = self.effective_display_profile(&ask);
            self.finish_request(
                ask,
                cancelled(FailReason::AgentDown),
                profile,
                true,
                Vec::new(),
            );
        }
        while let Some(ask) = self.bg_queue.pop_front() {
            let profile = self.effective_display_profile(&ask);
            self.finish_request(
                ask,
                cancelled(FailReason::AgentDown),
                profile,
                true,
                Vec::new(),
            );
        }
        while let Ok(message) = self.inbox.try_recv() {
            match message {
                Message::Ask(ask) => {
                    let ask = *ask;
                    let profile = self.effective_display_profile(&ask);
                    let was_queued = ask.background || ask.is_caller();
                    self.finish_request(
                        ask,
                        cancelled(FailReason::AgentDown),
                        profile,
                        was_queued,
                        Vec::new(),
                    );
                }
                Message::Delegate(req) => {
                    let req = *req;
                    req.token.finish();
                    if let Ok(mut shared) = self.shared.lock() {
                        shared.subagent_tasks.remove(&req.id);
                        shared.subagent_queued = shared.subagent_queued.saturating_sub(1);
                    }
                    let _ = req
                        .reply
                        .send(cancelled(FailReason::AgentDown).into_reply(req.id));
                }
                Message::TriageNotification { reply, .. } => {
                    let _ = reply.send(Err((
                        FailReason::Cancelled,
                        "The daemon is shutting down.".to_string(),
                    )));
                }
                Message::TagConversationProject { reply, .. } => {
                    let _ = reply.send(Err(anyhow!("the daemon is shutting down")));
                }
                Message::FinishTriage { .. }
                | Message::ReloadMemory(_)
                | Message::Wake
                | Message::Shutdown => {}
            }
        }
        self.stop_agent().await;
    }

    fn resolve_active_conversation_id(&self) -> Result<u64> {
        if self.fg_active.is_some()
            && let Some(conv) = &self.conversation
        {
            return Ok(conv.conversation_id);
        }
        if self.bg_conv_ids.len() == 1
            && let Some(&cid) = self.bg_conv_ids.values().next()
        {
            return Ok(cid);
        }
        if self.is_in_follow_up_window()
            && let Some(conv) = &self.conversation
        {
            return Ok(conv.conversation_id);
        }
        if let Some(sd) = &self.state_dir
            && let Some(last) = store::load_last_for_lane(sd, None)?
        {
            let root_cid = store::get_turn(sd, last.id)?
                .and_then(|t| t.conversation_id.or(Some(t.id)))
                .unwrap_or(last.id);
            return Ok(root_cid);
        }
        Err(anyhow!(
            "no active conversation found; pass --conversation-id <ID>"
        ))
    }

    fn has_active_turns(&self) -> bool {
        self.fg_active.is_some()
            || !self.bg_active.is_empty()
            || !self.restricted_active.is_empty()
            || !self.subagent_active.is_empty()
            || !self.caller_active.is_empty()
            || self.triage_active > 0
    }

    fn is_completely_idle(&self) -> bool {
        !self.has_active_turns()
            && self.fg_pending.is_none()
            && self.bg_queue.is_empty()
            && self.restricted_queue.is_empty()
            && self.subagent_queue.is_empty()
            && self.caller_queue.is_empty()
    }

    fn enqueue(&mut self, ask: Ask) {
        if ask.is_caller() {
            self.caller_queue.push_back(ask);
        } else if ask.is_restricted_bg() {
            self.restricted_queue.push_back(ask);
        } else if ask.background {
            self.bg_queue.push_back(ask);
        } else {
            if let Some(old) = self.fg_pending.replace(ask) {
                let reason = old.token.reason().unwrap_or(FailReason::Superseded);
                let profile = self.effective_display_profile(&old);
                self.finish_request(old, cancelled(reason), profile, false, Vec::new());
            }
            if self.keyring_locked {
                self.fg_lock_deadline = Some(Instant::now() + KEYRING_UNLOCK_GRACE);
            }
        }
    }

    fn enqueue_delegate(&mut self, req: DelegateRequest) {
        let parent_turn_id =
            match self.correlate_parent(req.params.parent_session.as_deref(), &req.params.role) {
                Ok(pid) => pid,
                Err(reason) => {
                    let task = SubagentTask {
                        id: req.id,
                        role: req.params.role,
                        prompt: req.params.prompt,
                        profile: req.params.profile,
                        allowed_mcp_servers: req.params.allowed_mcp_servers,
                        parent_turn_id: None,
                        reply: req.reply,
                        token: req.token,
                    };
                    self.finish_subagent_early(
                        task,
                        Outcome::failed(reason, "The parent request was cancelled."),
                        true,
                    );
                    return;
                }
            };
        if let Some(pid) = parent_turn_id
            && let Some(parent) = self.active_parents.get(&pid)
            && !parent.state.register_child(Arc::clone(&req.token))
        {
            let task = SubagentTask {
                id: req.id,
                role: req.params.role,
                prompt: req.params.prompt,
                profile: req.params.profile,
                allowed_mcp_servers: req.params.allowed_mcp_servers,
                parent_turn_id: None,
                reply: req.reply,
                token: req.token,
            };
            self.finish_subagent_early(
                task,
                Outcome::failed(FailReason::Cancelled, "The parent request was cancelled."),
                true,
            );
            return;
        }
        self.subagent_queue.push_back(SubagentTask {
            id: req.id,
            role: req.params.role,
            prompt: req.params.prompt,
            profile: req.params.profile,
            allowed_mcp_servers: req.params.allowed_mcp_servers,
            parent_turn_id,
            reply: req.reply,
            token: req.token,
        });
    }

    fn correlate_parent(
        &self,
        parent_session: Option<&str>,
        role: &str,
    ) -> std::result::Result<Option<u64>, FailReason> {
        if let Some(sid) = parent_session.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some((&turn_id, _)) = self
                .active_parents
                .iter()
                .find(|(_, parent)| parent.session == sid)
            {
                return Ok(Some(turn_id));
            }
            if self
                .recently_cancelled_sessions
                .iter()
                .any(|cancelled_sid| cancelled_sid == sid)
            {
                return Err(FailReason::Cancelled);
            }
            return Ok(None);
        }
        if let Some((&turn_id, _)) = self
            .active_parents
            .iter()
            .find(|(_, parent)| parent.state.matches_role(role))
        {
            return Ok(Some(turn_id));
        }
        if let Some((&turn_id, _)) = self
            .active_parents
            .iter()
            .find(|(_, parent)| parent.state.has_inflight_mcp())
        {
            return Ok(Some(turn_id));
        }
        Ok(None)
    }

    fn notify_parent_subagent_finished(&self, parent_turn_id: Option<u64>) {
        if let Some(pid) = parent_turn_id
            && let Some(parent) = self.active_parents.get(&pid)
        {
            parent.state.finish_child();
        }
    }

    fn finish_subagent_early(&mut self, task: SubagentTask, outcome: Outcome, was_queued: bool) {
        task.token.finish();
        if let Ok(mut shared) = self.shared.lock() {
            shared.subagent_tasks.remove(&task.id);
            if was_queued {
                shared.subagent_queued = shared.subagent_queued.saturating_sub(1);
            }
        }
        self.notify_parent_subagent_finished(task.parent_turn_id);
        let _ = task.reply.send(outcome.into_reply(task.id));
    }

    async fn launch_subagent(&mut self, task: SubagentTask) {
        if let Some(reason) = task.token.reason() {
            self.finish_subagent_early(task, cancelled(reason), false);
            return;
        }
        let requested_profile = task
            .profile
            .as_deref()
            .or_else(|| self.config.default_subagent_profile());
        let resolved = match self.config.resolve_profile(requested_profile) {
            Ok(resolved) => resolved,
            Err(msg) => {
                self.finish_subagent_early(
                    task,
                    Outcome::failed(FailReason::AgentError, msg),
                    false,
                );
                return;
            }
        };

        let started = Instant::now();
        tracing::info!(
            "subagent {} ({:?}): {} characters{}",
            task.id,
            task.role,
            task.prompt.chars().count(),
            resolved
                .name
                .as_deref()
                .map(|p| format!(", profile {p}"))
                .unwrap_or_default(),
        );
        tracing::debug!("subagent {} prompt: {:?}", task.id, task.prompt);

        let token = Arc::clone(&task.token);
        let stop = Arc::clone(&self.stop);
        let interrupts = Interrupts {
            request: &token,
            stop: &stop,
        };

        let mut retried_auth = false;
        let session = loop {
            let was_live = self.live.is_some();
            if !was_live {
                self.restart_at = None;
                let start = tokio::select! {
                    result = self.start_agent() => result,
                    reason = stop.cancelled() => {
                        self.set_agent(AgentState::Down);
                        self.finish_subagent_early(task, cancelled(reason), false);
                        return;
                    }
                };
                if let Err(e) = start {
                    self.schedule_restart_if_warm();
                    self.finish_subagent_early(
                        task,
                        Outcome::failed(
                            FailReason::AgentDown,
                            format!("Cannot start the assistant: {e:#}"),
                        ),
                        false,
                    );
                    return;
                }
                if let Some(reason) = token.reason() {
                    self.finish_subagent_early(task, cancelled(reason), false);
                    return;
                }
            }
            let Some(cwd) = self.paths.as_ref().map(|p| p.subagent_workspace.clone()) else {
                self.finish_subagent_early(
                    task,
                    Outcome::failed(FailReason::AgentDown, "the assistant is not running"),
                    false,
                );
                return;
            };
            let session_result = tokio::select! {
                res = self.new_session_in_dir(&resolved, &cwd) => res,
                reason = interrupts.wait() => {
                    self.finish_subagent_early(task, cancelled(reason), false);
                    return;
                }
            };
            match session_result {
                Ok(session) => break session,
                Err(outcome) => {
                    if was_live
                        && !retried_auth
                        && self.live.is_none()
                        && matches!(
                            outcome,
                            Outcome::Failed {
                                reason: FailReason::AgentError,
                                ..
                            }
                        )
                    {
                        retried_auth = true;
                        continue;
                    }
                    self.finish_subagent_early(task, outcome, false);
                    return;
                }
            }
        };

        let Some(live) = &self.live else {
            self.finish_subagent_early(
                task,
                Outcome::failed(FailReason::AgentDown, "the assistant exited"),
                false,
            );
            return;
        };

        let client = live.conn.client();
        let subscription = client.subscribe(&session);
        self.subagent_active.insert(task.id);

        let max_turn = secs(self.config.subagents.max_turn_secs);
        let inactivity = clamp_inactivity(resolved.inactivity, max_turn);
        let budgets = Budgets {
            inactivity,
            max_turn,
            max_tool_calls: (self.config.subagents.max_tool_calls > 0)
                .then_some(self.config.subagents.max_tool_calls),
            max_repeat_tool_calls: resolved.max_repeat_tool_calls,
        };
        let policy = Arc::new(LanePolicy::subagent(
            &self.config.permissions.deny,
            &resolved.mcp_servers,
            task.allowed_mcp_servers.as_deref(),
            self.policy.known_mcp_servers.clone(),
        ));
        let agent_dir = self.paths.as_ref().map(|p| p.agent_dir.clone());
        let no_icons = Arc::new(IconResolver::from_config(&Config::default(), None));
        let config = Arc::clone(&self.config);
        let context_provider = Arc::clone(&self.context);
        let done_tx = self.subagent_done_tx.clone();
        let stop = Arc::clone(&self.stop);
        let used_profile = resolved.name.clone();

        tokio::spawn(async move {
            let token = Arc::clone(&task.token);
            let interrupts = Interrupts {
                request: &token,
                stop: &stop,
            };
            let ambient = if config.context.time {
                let time_only = crate::config::Context {
                    time: true,
                    desktop: false,
                    browser: false,
                };
                tokio::select! {
                    header = context_provider.gather(&time_only) => header,
                    reason = interrupts.wait() => {
                        let _ = done_tx.send(SubagentFinished {
                            id: task.id,
                            role: task.role,
                            parent_turn_id: task.parent_turn_id,
                            session,
                            started,
                            reply: task.reply,
                            token: task.token,
                            end: TurnEnd {
                                outcome: cancelled(reason),
                                tool_icons: Vec::new(),
                                alive: true,
                                wedged: false,
                                broken: false,
                                auth_required: false,
                            },
                        });
                        return;
                    }
                }
            } else {
                None
            };
            let budget_header = context::format_turn_budget(
                used_profile.as_deref(),
                budgets.max_tool_calls,
                budgets.max_turn,
            );
            let mut header_parts: Vec<&str> = Vec::new();
            if let Some(b) = budget_header.as_deref() {
                header_parts.push(b);
            }
            if let Some(a) = ambient.as_deref() {
                header_parts.push(a);
            }
            let header = (!header_parts.is_empty()).then(|| header_parts.join("\n\n"));
            let body = format!("Role: {}\n\n{}", task.role.trim(), task.prompt);
            let full_prompt = context::prepend(header.as_deref(), &body);
            let blocks = vec![json!({"type": "text", "text": full_prompt})];
            let ctx = TurnContext {
                policy: &policy,
                icons: &no_icons,
                initial_icons: &[],
                budgets,
                progress: None,
                speech: None,
                force_speech: false,
                stream_tx: None,
                delegate_state: None,
                agent_dir: agent_dir.as_deref(),
                id: task.id,
            };
            let end = turn(&client, subscription, &session, blocks, interrupts, &ctx).await;
            let _ = done_tx.send(SubagentFinished {
                id: task.id,
                role: task.role,
                parent_turn_id: task.parent_turn_id,
                session,
                started,
                reply: task.reply,
                token: task.token,
                end,
            });
        });
    }

    async fn handle_subagent_finished(&mut self, finished: SubagentFinished) {
        let SubagentFinished {
            id,
            role,
            parent_turn_id,
            session,
            started,
            reply,
            token,
            mut end,
        } = finished;

        self.subagent_active.remove(&id);
        token.finish();
        if let Ok(mut shared) = self.shared.lock() {
            shared.subagent_tasks.remove(&id);
        }
        self.notify_parent_subagent_finished(parent_turn_id);

        if end.alive {
            if let Some(live) = &self.live {
                drop(
                    live.conn
                        .start_call("session/close", json!({"sessionId": session})),
                );
            }
            if end.auth_required {
                if !self.has_active_turns() {
                    self.stop_agent().await;
                } else if let Some(live) = &mut self.live {
                    live.auth_failed = true;
                }
            } else if end.wedged {
                if !self.has_active_turns() {
                    self.stop_agent().await;
                    self.schedule_restart_if_warm();
                } else if let Some(live) = &mut self.live {
                    live.draining = true;
                }
            }
        } else {
            let detail = match self.live.take() {
                Some(live) => {
                    let detail = self.agent_died(live).await;
                    self.last_death_detail = Some(detail.clone());
                    detail
                }
                None => self.last_death_detail.clone().unwrap_or_default(),
            };
            if let Outcome::Failed {
                reason: FailReason::AgentDown,
                message,
            } = &end.outcome
                && !detail.is_empty()
            {
                end.outcome =
                    Outcome::failed(FailReason::AgentDown, format!("{message} ({detail})"));
            }
        }

        if matches!(end.outcome, Outcome::Answer { .. }) {
            self.failures = 0;
        }
        self.last_used = Instant::now();
        tracing::info!(
            "subagent {} ({:?}) finished in {:.2} s",
            id,
            role,
            started.elapsed().as_secs_f64()
        );
        let _ = reply.send(end.outcome.into_reply(id));
    }

    fn fail_restricted_queue(&mut self, reason: FailReason, message: &str) {
        while let Some(ask) = self.restricted_queue.pop_front() {
            let profile = self.effective_display_profile(&ask);
            self.finish_request(
                ask,
                Outcome::failed(reason, message),
                profile,
                true,
                Vec::new(),
            );
        }
    }

    fn fail_subagent_queue(&mut self, reason: FailReason, message: &str) {
        while let Some(task) = self.subagent_queue.pop_front() {
            self.finish_subagent_early(task, Outcome::failed(reason, message), true);
        }
    }

    fn fail_caller_queue(&mut self, reason: FailReason, message: &str) {
        while let Some(ask) = self.caller_queue.pop_front() {
            let profile = self.effective_display_profile(&ask);
            self.finish_request(
                ask,
                Outcome::failed(reason, message),
                profile,
                true,
                Vec::new(),
            );
        }
    }

    fn evict_cancelled_queued(&mut self) {
        if let Some(pending) = &self.fg_pending
            && let Some(reason) = pending.token.reason()
        {
            let ask = self.fg_pending.take().expect("checked");
            self.fg_lock_deadline = None;
            let profile = self.effective_display_profile(&ask);
            self.finish_request(ask, cancelled(reason), profile, false, Vec::new());
        }
        let mut remaining_restricted = VecDeque::with_capacity(self.restricted_queue.len());
        while let Some(ask) = self.restricted_queue.pop_front() {
            if let Some(reason) = ask.token.reason() {
                let profile = self.effective_display_profile(&ask);
                self.finish_request(ask, cancelled(reason), profile, true, Vec::new());
            } else {
                remaining_restricted.push_back(ask);
            }
        }
        self.restricted_queue = remaining_restricted;
        let mut remaining_subagents = VecDeque::with_capacity(self.subagent_queue.len());
        while let Some(task) = self.subagent_queue.pop_front() {
            if let Some(reason) = task.token.reason() {
                self.finish_subagent_early(task, cancelled(reason), true);
            } else {
                remaining_subagents.push_back(task);
            }
        }
        self.subagent_queue = remaining_subagents;
        let mut remaining_callers = VecDeque::with_capacity(self.caller_queue.len());
        while let Some(ask) = self.caller_queue.pop_front() {
            if let Some(reason) = ask.token.reason() {
                let profile = self.effective_display_profile(&ask);
                self.finish_request(ask, cancelled(reason), profile, true, Vec::new());
            } else {
                remaining_callers.push_back(ask);
            }
        }
        self.caller_queue = remaining_callers;
        let mut remaining = VecDeque::with_capacity(self.bg_queue.len());
        while let Some(ask) = self.bg_queue.pop_front() {
            if let Some(reason) = ask.token.reason() {
                let profile = self.effective_display_profile(&ask);
                self.finish_request(ask, cancelled(reason), profile, true, Vec::new());
            } else {
                remaining.push_back(ask);
            }
        }
        self.bg_queue = remaining;
    }

    async fn dispatch_ready(&mut self) {
        self.evict_cancelled_queued();
        if self.stop.reason().is_some() {
            return;
        }
        // Finish draining a wedged or unauthenticated agent once all sibling
        // turns have completed. Fail queued restricted tasks (e.g. NotifyHold),
        // subagents, and callers immediately so they do not stall behind a draining turn.
        if let Some(live) = &self.live
            && (live.draining || live.auth_failed)
        {
            let auth_failed = live.auth_failed;
            let (reason, message) = if auth_failed {
                (
                    FailReason::AgentError,
                    "The assistant requires sign-in and is restarting.",
                )
            } else {
                (
                    FailReason::AgentDown,
                    "The assistant is draining and restarting.",
                )
            };
            self.fail_restricted_queue(reason, message);
            self.fail_subagent_queue(reason, message);
            self.fail_caller_queue(reason, message);
            if self.has_active_turns() {
                return;
            }
            self.stop_agent().await;
            if !auth_failed {
                self.schedule_restart_if_warm();
            }
        }

        if self.pending_memory_reload && !self.has_active_turns() && !self.is_in_follow_up_window()
        {
            self.maybe_reload_changed_memory().await;
        }

        loop {
            self.evict_cancelled_queued();
            if self.stop.reason().is_some() {
                return;
            }
            let can_fg = self.fg_active.is_none() && self.fg_pending.is_some();
            let can_restricted = self.restricted_active.len()
                < self.config.notifications.max_concurrent
                && !self.restricted_queue.is_empty();
            let can_subagent = self.subagent_active.len() < self.config.subagents.max_concurrent
                && !self.subagent_queue.is_empty();
            let can_caller = self.caller_active.len() < self.config.caller.max_concurrent
                && !self.caller_queue.is_empty();
            let can_bg = self.bg_active.len() < self.config.tasks.max_concurrent
                && !self.bg_queue.is_empty();
            if !can_fg && !can_restricted && !can_subagent && !can_caller && !can_bg {
                return;
            }

            if self.live.is_none() && !self.ensure_keyring_ready().await {
                // Fail restricted tasks, subagents, and callers immediately while locked;
                // keep regular background/scheduled asks queued until unlock.
                self.fail_restricted_queue(
                    FailReason::KeyringLocked,
                    "The login keyring is still locked.",
                );
                self.fail_subagent_queue(
                    FailReason::KeyringLocked,
                    "The login keyring is still locked.",
                );
                self.fail_caller_queue(
                    FailReason::KeyringLocked,
                    "The login keyring is still locked.",
                );
                if self.fg_pending.is_some() && self.fg_lock_deadline.is_none() {
                    self.fg_lock_deadline = Some(Instant::now() + KEYRING_UNLOCK_GRACE);
                }
                return;
            }

            if can_fg {
                self.fg_lock_deadline = None;
                let ask = self.fg_pending.take().expect("checked");
                self.launch_ask(ask).await;
            } else if can_restricted {
                let ask = self.restricted_queue.pop_front().expect("checked");
                if let Ok(mut shared) = self.shared.lock() {
                    shared.restricted_queued = shared.restricted_queued.saturating_sub(1);
                }
                self.launch_ask(ask).await;
            } else if can_subagent {
                let task = self.subagent_queue.pop_front().expect("checked");
                if let Ok(mut shared) = self.shared.lock() {
                    shared.subagent_queued = shared.subagent_queued.saturating_sub(1);
                }
                self.launch_subagent(task).await;
            } else if can_caller {
                let ask = self.caller_queue.pop_front().expect("checked");
                if let Ok(mut shared) = self.shared.lock() {
                    shared.caller_queued = shared.caller_queued.saturating_sub(1);
                }
                self.launch_ask(ask).await;
            } else if can_bg {
                let ask = self.bg_queue.pop_front().expect("checked");
                if let Ok(mut shared) = self.shared.lock() {
                    shared.bg_queued = shared.bg_queued.saturating_sub(1);
                }
                self.launch_ask(ask).await;
            }

            // If a turn aborted early or drained the agent, fail any remaining
            // restricted holds/subagents/callers immediately and wait for active turns to drain.
            if let Some(live) = &self.live
                && (live.draining || live.auth_failed)
            {
                let (reason, message) = if live.auth_failed {
                    (
                        FailReason::AgentError,
                        "The assistant requires sign-in and is restarting.",
                    )
                } else {
                    (
                        FailReason::AgentDown,
                        "The assistant is draining and restarting.",
                    )
                };
                self.fail_restricted_queue(reason, message);
                self.fail_subagent_queue(reason, message);
                self.fail_caller_queue(reason, message);
                return;
            }
        }
    }

    async fn launch_ask(&mut self, mut ask: Ask) {
        if let Some(reason) = ask.token.reason() {
            let display_profile = self.effective_display_profile(&ask);
            self.finish_request(ask, cancelled(reason), display_profile, false, Vec::new());
            return;
        }

        // Voice profile routing runs for all voice turns (including background
        // voice turns) when no explicit `--profile` was passed. Non-voice turns
        // use the three-tier interactive router when `!ask.background`.
        if self.config.routing.enabled
            && ask.profile.is_none()
            && !ask.restricted
            && !ask.is_caller()
            && !ask.escalated_once
        {
            if ask.source == InputSource::Voice {
                let is_followup = ask.reply_to.is_some()
                    || (!ask.background && !ask.new && self.is_in_follow_up_window());
                if let Some(tier) = routing::classify_voice_profile(
                    &ask.text,
                    !ask.attachments.is_empty(),
                    is_followup,
                ) {
                    let chosen_profile = match tier {
                        TierChoice::Fast => self.config.routing.fast_profile.clone(),
                        TierChoice::Deep => self.config.routing.deep_profile.clone(),
                    };
                    tracing::info!(
                        "request {}: voice routed to {} ({})",
                        ask.id,
                        chosen_profile,
                        if ask.background {
                            "background"
                        } else {
                            "interactive"
                        }
                    );
                    ask.profile = Some(chosen_profile);
                    ask.auto_routed_fast = tier == TierChoice::Fast;
                }
            } else if !ask.background {
                if let Some(reason) = self.apply_routing(&mut ask).await {
                    let display_profile = self.effective_display_profile(&ask);
                    self.finish_request(ask, cancelled(reason), display_profile, false, Vec::new());
                    return;
                }
                if ask.background {
                    // Promoted to background lane: hand off to bg_queue and let
                    // dispatch_ready launch it without blocking interactive asks.
                    let preview = attachments::progress_label(&ask.text, &ask.attachments);
                    self.presenter.present(Presentation::Notice {
                        summary: "Working in the background".to_string(),
                        body: preview,
                        urgency: Urgency::Low,
                        replaces_id: ask.pre_progress_shown.then_some(ask.id),
                    });
                    self.bg_queue.push_back(ask);
                    return;
                }
            }
        }

        let display_profile = self.effective_display_profile(&ask);
        if let Some(reason) = ask.token.reason() {
            self.finish_request(ask, cancelled(reason), display_profile, false, Vec::new());
            return;
        }

        if !ask.background && !ask.is_caller() {
            if let Ok(mut shared) = self.shared.lock() {
                shared.running = Some((ask.id, Instant::now(), display_profile.clone()));
            }
            if matches!(ask.sink, Sink::Present)
                && (!ask.pre_progress_shown || display_profile.is_some())
            {
                let thinking_label = display_profile
                    .as_deref()
                    .and_then(|name| self.config.profiles.get(name))
                    .and_then(|p| p.thinking_label.as_deref())
                    .map(|s| s.trim().to_string());
                self.presenter.present(Presentation::Progress {
                    id: ask.id,
                    request: attachments::progress_label(&ask.text, &ask.attachments),
                    profile: display_profile.clone(),
                    thinking_label,
                });
            }
        }

        let started = Instant::now();
        let attach_summary = if ask.attachments.is_empty() {
            String::new()
        } else {
            format!(", {}", attachments::summary_for_log(&ask.attachments))
        };
        tracing::info!(
            "{} {}: {} characters{}{}",
            if ask.is_caller() {
                "caller"
            } else if ask.restricted {
                "restricted"
            } else if ask.background {
                "task"
            } else {
                "request"
            },
            ask.id,
            ask.text.chars().count(),
            display_profile
                .as_deref()
                .map(|p| format!(", profile {p}"))
                .unwrap_or_default(),
            attach_summary,
        );
        tracing::debug!("request {}: {:?}", ask.id, ask.text);

        let token = Arc::clone(&ask.token);
        let stop = Arc::clone(&self.stop);
        let interrupts = Interrupts {
            request: &token,
            stop: &stop,
        };

        let mut retried_auth = false;
        let (session, resolved, conv_id, seeded_history) = loop {
            let was_live = self.live.is_some();
            if !was_live {
                self.restart_at = None;
                // Only a shutdown interrupts cold start; a superseding request
                // needs the same agent process.
                let start = tokio::select! {
                    result = self.start_agent() => result,
                    reason = stop.cancelled() => {
                        self.set_agent(AgentState::Down);
                        self.finish_request(ask, cancelled(reason), display_profile, false, Vec::new());
                        return;
                    }
                };
                if let Err(e) = start {
                    self.schedule_restart_if_warm();
                    self.finish_request(
                        ask,
                        Outcome::failed(
                            FailReason::AgentDown,
                            format!("Cannot start the assistant: {e:#}"),
                        ),
                        display_profile,
                        false,
                        Vec::new(),
                    );
                    return;
                }
                if let Some(reason) = token.reason() {
                    self.finish_request(ask, cancelled(reason), display_profile, false, Vec::new());
                    return;
                }
            }

            let session_result = if ask.is_caller() {
                // Caller turns always run in a fresh ephemeral ACP session
                // (closed immediately on finish) and never mutate `self.conversation`.
                let effective_req = ask
                    .profile
                    .clone()
                    .or_else(|| self.config.default_caller_profile().map(ToOwned::to_owned));
                let caller_cid = match ask.reply_to {
                    Some(target_id) => ask.reply_to_root_conv_id.unwrap_or(target_id),
                    None => ask.id,
                };
                let seeded = match ask.reply_to {
                    Some(target_id) => self.load_seeded_history(target_id).await,
                    None => None,
                };
                tokio::select! {
                    res = self.new_background_session(effective_req.as_deref()) => {
                        res.map(|(s, r)| (s, r, Some(caller_cid), seeded))
                    }
                    reason = interrupts.wait() => {
                        self.finish_request(ask, cancelled(reason), display_profile, false, Vec::new());
                        return;
                    }
                }
            } else if ask.restricted {
                // Restricted turns always open an isolated fresh ACP session
                // (closed on finish) and never touch the interactive conversation.
                let effective_req = ask
                    .profile
                    .clone()
                    .or_else(|| self.config.notifications.profile.clone());
                let restricted_cid = match ask.reply_to {
                    Some(target_id) => ask.reply_to_root_conv_id.unwrap_or(target_id),
                    None => ask.id,
                };
                let seeded = match ask.reply_to {
                    Some(target_id) => self.load_seeded_history(target_id).await,
                    None => None,
                };
                tokio::select! {
                    res = self.new_restricted_session(effective_req.as_deref()) => {
                        res.map(|(s, r)| (s, r, Some(restricted_cid), seeded))
                    }
                    reason = interrupts.wait() => {
                        self.finish_request(ask, cancelled(reason), display_profile, false, Vec::new());
                        return;
                    }
                }
            } else if ask.background {
                let effective_req = ask
                    .profile
                    .clone()
                    .or_else(|| self.config.tasks.profile.clone());
                let bg_cid = match ask.reply_to {
                    Some(target_id) => ask.reply_to_root_conv_id.unwrap_or(target_id),
                    None => ask.id,
                };
                let seeded = match ask.reply_to {
                    Some(target_id) => self.load_seeded_history(target_id).await,
                    None => None,
                };
                tokio::select! {
                    res = self.new_background_session(effective_req.as_deref()) => {
                        res.map(|(s, r)| (s, r, Some(bg_cid), seeded))
                    }
                    reason = interrupts.wait() => {
                        self.finish_request(ask, cancelled(reason), display_profile, false, Vec::new());
                        return;
                    }
                }
            } else if let Some(target_id) = ask.reply_to {
                tokio::select! {
                    res = self.session_for_reply_to(
                        ask.id,
                        target_id,
                        ask.reply_to_root_conv_id,
                        ask.new,
                        ask.profile.as_deref(),
                        ask.project.as_deref(),
                    ) => res,
                    reason = interrupts.wait() => {
                        self.finish_request(ask, cancelled(reason), display_profile, false, Vec::new());
                        return;
                    }
                }
            } else {
                tokio::select! {
                    res = self.session_for(
                        ask.id,
                        ask.new,
                        ask.profile.as_deref(),
                        ask.project.as_deref(),
                    ) => res.map(|(s, r)| {
                        let cid = self
                            .conversation
                            .as_ref()
                            .map(|c| c.conversation_id)
                            .or(Some(ask.id));
                        if ask.project.is_none()
                            && let Some(slug) = self
                                .conversation
                                .as_ref()
                                .and_then(|c| c.project_slug.clone())
                        {
                            ask.project = Some(slug);
                        }
                        (s, r, cid, None)
                    }),
                    reason = interrupts.wait() => {
                        self.finish_request(ask, cancelled(reason), display_profile, false, Vec::new());
                        return;
                    }
                }
            };

            match session_result {
                Ok(quad) => break quad,
                Err(outcome) => {
                    if was_live
                        && !retried_auth
                        && self.live.is_none()
                        && matches!(
                            outcome,
                            Outcome::Failed {
                                reason: FailReason::AgentError,
                                ..
                            }
                        )
                    {
                        retried_auth = true;
                        continue;
                    }
                    self.finish_request(ask, outcome, display_profile, false, Vec::new());
                    return;
                }
            }
        };

        let Some(live) = &self.live else {
            let shown = self.display_profile_name(resolved.name.as_deref());
            self.finish_request(
                ask,
                Outcome::failed(FailReason::AgentDown, "the assistant exited"),
                shown,
                false,
                Vec::new(),
            );
            return;
        };

        let used_profile = resolved.name.clone();
        let shown_profile = self.display_profile_name(used_profile.as_deref());
        if let Some(store) = &self.store {
            let lane = if ask.is_caller() {
                Lane::Background
            } else if ask.restricted {
                Lane::Restricted
            } else if ask.background {
                Lane::Background
            } else {
                Lane::Interactive
            };
            store.mark_running(
                ask.id,
                lane,
                session.clone(),
                conv_id,
                used_profile.clone().unwrap_or_default(),
                store::unix_timestamp_ms(),
            );
        }

        let client = live.conn.client();
        let subscription = client.subscribe(&session);

        let root_cid = conv_id.unwrap_or(ask.id);
        if ask.is_caller() {
            self.caller_active.insert(ask.id);
        } else if ask.is_restricted_bg() {
            self.restricted_active.insert(ask.id);
        } else if ask.background {
            self.bg_active.insert(ask.id);
            self.bg_conv_ids.insert(ask.id, root_cid);
            self.publish_bg_running();
        } else {
            self.fg_active = Some(ask.id);
            if let Ok(mut shared) = self.shared.lock() {
                shared.running = Some((ask.id, started, shown_profile));
            }
        }

        let budgets = if ask.restricted {
            let notif_turn = secs(self.config.notifications.max_turn_secs);
            let max_turn = if ask.background {
                match (resolved.max_turn, notif_turn) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                }
            } else {
                resolved.max_turn
            };
            let inactivity = clamp_inactivity(resolved.inactivity, max_turn);
            Budgets {
                inactivity,
                max_turn,
                max_tool_calls: Some(self.config.notifications.max_tool_calls),
                max_repeat_tool_calls: resolved.max_repeat_tool_calls,
            }
        } else if ask.is_caller() {
            Budgets {
                inactivity: None,
                max_turn: None,
                max_tool_calls: resolved.max_tool_calls,
                max_repeat_tool_calls: resolved.max_repeat_tool_calls,
            }
        } else {
            Budgets {
                inactivity: resolved.inactivity,
                max_turn: resolved.max_turn,
                max_tool_calls: resolved.max_tool_calls,
                max_repeat_tool_calls: resolved.max_repeat_tool_calls,
            }
        };
        let config = Arc::clone(&self.config);
        let context_provider = Arc::clone(&self.context);
        let state_dir_for_projects = self
            .state_dir
            .clone()
            .or_else(|| self.config.state_dir().ok());
        let policy = if ask.is_caller() {
            Arc::new(LanePolicy::caller(&self.config))
        } else if ask.restricted {
            Arc::new(
                LanePolicy::restricted()
                    .with_known_mcp_servers(self.policy.known_mcp_servers.clone())
                    .with_allowed_mcp_tools(self.config.notifications.allowed_mcp_tools.clone()),
            )
        } else {
            Arc::new(
                self.policy
                    .with_mcp_servers(Some(resolved.mcp_servers.clone())),
            )
        };
        let presenter = (!ask.background && !ask.is_caller() && matches!(ask.sink, Sink::Present))
            .then(|| Arc::clone(&self.presenter));
        let emit_speech = (!ask.background || ask.source == InputSource::Voice)
            && !ask.restricted
            && !ask.is_caller()
            && ask.suppress_token.is_none()
            && matches!(ask.sink, Sink::Present)
            && (ask.source == InputSource::Voice || !self.config.present.speak.voice_only);
        ask.speech_started = emit_speech;
        let speech_presenter = emit_speech.then(|| Arc::clone(&self.presenter));
        let force_speech = ask.source == InputSource::Voice;
        let stream_tx = match &ask.sink {
            Sink::Stream(tx) => Some(tx.clone()),
            Sink::Present | Sink::Client(_) => None,
        };
        let real_agent_dir = self.paths.as_ref().map(|p| p.agent_dir.clone());
        let icon_resolver = if ask.is_caller() {
            Arc::new(IconResolver::from_config(&Config::default(), None))
        } else {
            Arc::new(IconResolver::from_config(
                &config,
                real_agent_dir.as_deref(),
            ))
        };
        // Exempt internal MCP schema reads in `Lane::Restricted` only when an
        // explicit read-only `allowed_mcp_tools` subset is configured.
        let agent_dir = (!ask.restricted
            || !self.config.notifications.allowed_mcp_tools.is_empty())
        .then_some(real_agent_dir)
        .flatten();
        let done_tx = self.done_tx.clone();
        let stop = Arc::clone(&self.stop);
        let delegate_state = (!ask.restricted && !ask.is_caller()).then(|| {
            let state = Arc::new(ParentDelegateState::new(self.inbox_tx.clone()));
            self.active_parents.insert(
                ask.id,
                ActiveParent {
                    session: session.clone(),
                    state: Arc::clone(&state),
                },
            );
            state
        });

        tokio::spawn(async move {
            let token = Arc::clone(&ask.token);
            let interrupts = Interrupts {
                request: &token,
                stop: &stop,
            };
            let ambient = match ask.captured_ambient.take() {
                Some(snapshot) => snapshot,
                None if ask.is_caller() => {
                    let time_only = crate::config::Context {
                        time: true,
                        desktop: false,
                        browser: false,
                    };
                    tokio::select! {
                        header = context_provider.gather(&time_only) => header,
                        reason = interrupts.wait() => {
                            let _ = done_tx.send(TurnFinished {
                                ask,
                                session,
                                conv_id,
                                used_profile,
                                started,
                                end: TurnEnd {
                                    outcome: cancelled(reason),
                                    tool_icons: Vec::new(),
                                    alive: true,
                                    wedged: false,
                                    broken: false,
                                    auth_required: false,
                                },
                            });
                            return;
                        }
                    }
                }
                None if config.context.is_enabled() => {
                    let bg_ctx = crate::config::Context {
                        time: config.context.time,
                        desktop: false,
                        browser: false,
                    };
                    let effective_ctx =
                        if (ask.background && ask.source != InputSource::Voice) || ask.restricted {
                            &bg_ctx
                        } else {
                            &config.context
                        };
                    if effective_ctx.is_enabled() {
                        tokio::select! {
                            header = context_provider.gather(effective_ctx) => header,
                            reason = interrupts.wait() => {
                                let _ = done_tx.send(TurnFinished {
                                    ask,
                                    session,
                                    conv_id,
                                    used_profile,
                                    started,
                                    end: TurnEnd {
                                        outcome: cancelled(reason),
                                        tool_icons: Vec::new(),
                                        alive: true,
                                        wedged: false,
                                        broken: false,
                                        auth_required: false,
                                    },
                                });
                                return;
                            }
                        }
                    } else {
                        None
                    }
                }
                None => None,
            };
            let project_blocks: Vec<String> = if !ask.restricted
                && config.projects.enabled
                && let Some(sd) = state_dir_for_projects
            {
                let cfg_clone = Arc::clone(&config);
                let project_slug = ask.project.clone();
                let caller_cwd = ask.is_caller().then(|| ask.caller_cwd.clone()).flatten();
                tokio::task::spawn_blocking(move || {
                    build_project_header_blocks(
                        &cfg_clone,
                        &sd,
                        project_slug.as_deref(),
                        caller_cwd.as_deref(),
                    )
                })
                .await
                .unwrap_or_default()
            } else {
                Vec::new()
            };
            let budget_header = if config.context.is_enabled() || used_profile.is_some() {
                context::format_turn_budget(
                    used_profile.as_deref(),
                    budgets.max_tool_calls,
                    budgets.max_turn,
                )
            } else {
                None
            };
            let caller_header = ask.caller.map(|c| {
                context::format_caller_header(
                    c,
                    ask.caller_cwd.as_deref(),
                    ask.depth,
                    ask.orchestrated_session_id.as_deref(),
                )
            });
            let turn_identity = (!ask.restricted && !ask.is_caller())
                .then(|| context::format_turn_identity(root_cid, ask.id));
            let modality_header = (!ask.restricted && !ask.is_caller())
                .then(|| context::format_modality(ask.source))
                .flatten();
            let mut header_parts: Vec<&str> = Vec::new();
            if let Some(ti) = turn_identity.as_deref() {
                header_parts.push(ti);
            }
            for block in &project_blocks {
                header_parts.push(block.as_str());
            }
            if let Some(ch) = caller_header.as_deref() {
                header_parts.push(ch);
            }
            if let Some(b) = budget_header.as_deref() {
                header_parts.push(b);
            }
            if let Some(m) = modality_header {
                header_parts.push(m);
            }
            if let Some(a) = ambient.as_deref() {
                header_parts.push(a);
            }
            if let Some(h) = seeded_history.as_deref() {
                header_parts.push(h);
            }
            let header = (!header_parts.is_empty()).then(|| header_parts.join("\n\n"));
            if let Some(header) = &header {
                tracing::debug!("request {}: ambient context: {:?}", ask.id, header);
            }
            let effective_text = if ask.text.trim().is_empty() && !ask.attachments.is_empty() {
                attachments::default_prompt(&ask.attachments)
            } else {
                &ask.text
            };
            let prompt = context::prepend(header.as_deref(), effective_text);
            let blocks = attachments::build_prompt_blocks(&prompt, &ask.attachments);
            let ctx = TurnContext {
                policy: &policy,
                icons: &icon_resolver,
                initial_icons: &ask.initial_icons,
                budgets,
                progress: presenter.as_ref(),
                speech: speech_presenter.as_ref(),
                force_speech,
                stream_tx: stream_tx.as_ref(),
                delegate_state: delegate_state.as_ref(),
                agent_dir: agent_dir.as_deref(),
                id: ask.id,
            };
            let end = turn(&client, subscription, &session, blocks, interrupts, &ctx).await;
            let _ = done_tx.send(TurnFinished {
                ask,
                session,
                conv_id,
                used_profile,
                started,
                end,
            });
        });
    }

    async fn handle_finished(&mut self, finished: TurnFinished) {
        let TurnFinished {
            ask,
            session,
            conv_id,
            used_profile,
            started,
            mut end,
        } = finished;

        if let Some(parent) = self.active_parents.remove(&ask.id) {
            parent
                .state
                .close_and_cancel_children(FailReason::Cancelled);
            if matches!(
                end.outcome,
                Outcome::Failed {
                    reason: FailReason::Cancelled
                        | FailReason::Superseded
                        | FailReason::Timeout
                        | FailReason::LimitReached
                        | FailReason::AgentDown,
                    ..
                }
            ) {
                if self.recently_cancelled_sessions.len() >= 32 {
                    self.recently_cancelled_sessions.pop_front();
                }
                self.recently_cancelled_sessions.push_back(parent.session);
            }
        }

        if ask.is_caller() {
            self.caller_active.remove(&ask.id);
        } else if ask.is_restricted_bg() {
            self.restricted_active.remove(&ask.id);
        } else if ask.background {
            self.bg_active.remove(&ask.id);
            self.bg_conv_ids.remove(&ask.id);
            self.publish_bg_running();
        } else if self.fg_active == Some(ask.id) {
            self.fg_active = None;
        }

        let root_cid = conv_id.unwrap_or(ask.id);
        let effective_project =
            if let Some(override_slug) = self.in_flight_project_overrides.remove(&root_cid) {
                override_slug
            } else if !ask.background
                && !ask.restricted
                && !ask.is_caller()
                && let Some(conv) = &self.conversation
                && conv.session == session
            {
                conv.project_slug.clone()
            } else {
                ask.project.clone()
            };

        if !ask.background
            && !ask.restricted
            && !ask.is_caller()
            && let Some(conv) = &mut self.conversation
            && conv.session == session
        {
            conv.project_slug = effective_project.clone();
        }

        if let Outcome::Answer {
            conversation_id,
            profile,
            project_slug,
            ..
        } = &mut end.outcome
        {
            *conversation_id = conv_id.or(Some(ask.id));
            *profile = used_profile.clone();
            *project_slug = effective_project;
        }

        // Apply --suppress-token check before updating follow-up window or persistence.
        if let Some(token) = ask.suppress_token.as_deref()
            && let Outcome::Answer {
                text,
                denied,
                suppressed,
                widgets,
                ..
            } = &mut end.outcome
            && widgets.is_empty()
            && is_suppressed(text, token, denied)
        {
            *suppressed = true;
            tracing::info!(
                "{} {}: suppressed (matched token)",
                if ask.is_caller() {
                    "caller"
                } else if ask.background {
                    "task"
                } else {
                    "request"
                },
                ask.id
            );
        }

        if end.alive {
            if end.auth_required {
                if !self.has_active_turns() {
                    self.stop_agent().await;
                } else if let Some(live) = &mut self.live {
                    live.auth_failed = true;
                }
            } else if end.wedged {
                if let Some(live) = &self.live {
                    drop(
                        live.conn
                            .start_call("session/close", json!({"sessionId": session})),
                    );
                }
                if !ask.background
                    && !ask.is_caller()
                    && self
                        .conversation
                        .as_ref()
                        .is_some_and(|c| c.session == session)
                {
                    self.conversation = None;
                    self.set_follow_up(None);
                }
                if !self.has_active_turns() {
                    self.stop_agent().await;
                    self.schedule_restart_if_warm();
                } else if let Some(live) = &mut self.live {
                    live.draining = true;
                }
            } else if ask.background || ask.restricted || ask.is_caller() {
                if let Some(live) = &self.live {
                    drop(
                        live.conn
                            .start_call("session/close", json!({"sessionId": session})),
                    );
                }
            } else if end.broken {
                if let Some(old) = self.conversation.take()
                    && let Some(live) = &self.live
                {
                    drop(
                        live.conn
                            .start_call("session/close", json!({"sessionId": old.session})),
                    );
                }
                self.set_follow_up(None);
            } else if let Some(conversation) = &mut self.conversation
                && conversation.session == session
            {
                if matches!(
                    end.outcome,
                    Outcome::Answer {
                        suppressed: false,
                        ..
                    }
                ) {
                    conversation.last = Instant::now();
                    conversation.turns += 1;
                    conversation.last_turn_id = Some(ask.id);
                    let until = secs(self.config.conversation.follow_up_secs)
                        .and_then(|window| conversation.last.checked_add(window));
                    self.set_follow_up(until);
                } else if conversation.turns == 0 && self.fg_pending.is_none() {
                    if let Some(old) = self.conversation.take()
                        && let Some(live) = &self.live
                    {
                        drop(
                            live.conn
                                .start_call("session/close", json!({"sessionId": old.session})),
                        );
                    }
                    self.set_follow_up(None);
                }
            }
        } else {
            let detail = match self.live.take() {
                Some(live) => {
                    let detail = self.agent_died(live).await;
                    self.last_death_detail = Some(detail.clone());
                    detail
                }
                None => self.last_death_detail.clone().unwrap_or_default(),
            };
            if let Outcome::Failed {
                reason: FailReason::AgentDown,
                message,
            } = &end.outcome
                && !detail.is_empty()
            {
                end.outcome =
                    Outcome::failed(FailReason::AgentDown, format!("{message} ({detail})"));
            }
        }

        if matches!(end.outcome, Outcome::Answer { .. }) {
            self.failures = 0;
        }

        // Tier 2 failure escalation: if an auto-routed fast turn fails with a
        // retryable error (empty answer, agent error, or tool/repeat limit),
        // retry once transparently on `deep_profile`.
        if self.config.routing.enabled
            && self.config.routing.escalate_on_failure
            && ask.auto_routed_fast
            && !ask.escalated_once
            && end.alive
            && !end.auth_required
            && !end.wedged
            && ask.token.reason().is_none()
            && self.config.routing.deep_profile != self.config.routing.fast_profile
            && !ask.restricted
            && !ask.is_caller()
            && ((!ask.background && self.fg_pending.is_none())
                || (ask.background && ask.source == InputSource::Voice))
            && matches!(
                end.outcome,
                Outcome::Failed {
                    reason: FailReason::Empty | FailReason::AgentError | FailReason::LimitReached,
                    ..
                }
            )
        {
            tracing::info!(
                "request {}: escalating failed fast turn to {} profile",
                ask.id,
                self.config.routing.deep_profile
            );
            self.presenter.stop_speech(Some(ask.id));
            if let Sink::Stream(ref tx) = ask.sink {
                let _ = tx.send(Reply::Reset { id: ask.id });
            }
            let mut retry = ask;
            retry.pre_progress_shown = false;
            retry.speech_started = false;
            retry.escalated_once = true;
            retry.auto_routed_fast = false;
            retry.profile = Some(self.config.routing.deep_profile.clone());
            if retry.reply_to.is_none() {
                retry.new = true;
            }
            if retry.background {
                if let Ok(mut shared) = self.shared.lock() {
                    shared.bg_queued += 1;
                }
                self.bg_queue.push_front(retry);
            } else {
                self.fg_pending = Some(retry);
            }
            return;
        }

        self.last_used = Instant::now();
        log_outcome(ask.id, &end.outcome, started);
        let display_profile = self.display_profile_name(used_profile.as_deref());
        self.finish_request(ask, end.outcome, display_profile, false, end.tool_icons);
    }

    /// Apply Tier 1 heuristics and (for non-voice unsure new turns) Tier 3
    /// restricted LLM triage. Returns `Some(reason)` if cancelled during triage.
    async fn apply_routing(&mut self, ask: &mut Ask) -> Option<FailReason> {
        let is_followup = ask.reply_to.is_some() || (!ask.new && self.is_in_follow_up_window());
        let can_background = matches!(ask.sink, Sink::Present);
        let heuristic = routing::classify_heuristic(
            &ask.text,
            !ask.attachments.is_empty(),
            is_followup,
            can_background,
            self.config.routing.auto_background,
        );

        if is_followup {
            if let HeuristicResult::Decided(RouteDecision {
                profile: TierChoice::Deep,
                ..
            }) = heuristic
            {
                tracing::info!(
                    "request {}: follow-up escalated to {} profile",
                    ask.id,
                    self.config.routing.deep_profile
                );
                ask.profile = Some(self.config.routing.deep_profile.clone());
            }
            return None;
        }

        let decision = match heuristic {
            HeuristicResult::Decided(d) => d,
            HeuristicResult::Unsure => {
                if ask.source != InputSource::Voice && self.config.routing.triage_non_voice {
                    if matches!(ask.sink, Sink::Present) && !ask.pre_progress_shown {
                        self.presenter.present(Presentation::Progress {
                            id: ask.id,
                            request: attachments::progress_label(&ask.text, &ask.attachments),
                            profile: None,
                            thinking_label: None,
                        });
                        ask.pre_progress_shown = true;
                    }
                    match self.run_triage(ask, can_background).await {
                        Ok(d) => d,
                        Err(reason) => return Some(reason),
                    }
                } else {
                    RouteDecision {
                        profile: TierChoice::Fast,
                        lane: LaneChoice::Interactive,
                    }
                }
            }
        };

        let chosen_profile = match decision.profile {
            TierChoice::Fast => self.config.routing.fast_profile.clone(),
            TierChoice::Deep => self.config.routing.deep_profile.clone(),
        };
        tracing::info!(
            "request {}: routed to {} ({})",
            ask.id,
            chosen_profile,
            if decision.lane == LaneChoice::Background && can_background {
                "background"
            } else {
                "interactive"
            }
        );
        ask.profile = Some(chosen_profile);
        ask.auto_routed_fast = decision.profile == TierChoice::Fast;

        if decision.lane == LaneChoice::Background && can_background {
            let promoted = if let Ok(mut shared) = self.shared.lock() {
                if shared.bg_queued < self.config.tasks.max_queued {
                    if shared
                        .fg_latest
                        .as_ref()
                        .is_some_and(|(id, _)| *id == ask.id)
                    {
                        shared.fg_latest = None;
                    }
                    if shared
                        .running
                        .as_ref()
                        .is_some_and(|(id, _, _)| *id == ask.id)
                    {
                        shared.running = None;
                    }
                    shared.bg_tasks.insert(ask.id, Arc::clone(&ask.token));
                    shared.bg_queued += 1;
                    shared.last_auto_bg = Some(ask.id);
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if promoted {
                ask.background = true;
                ask.auto_backgrounded = true;
                if ask.captured_ambient.is_none() && self.config.context.is_enabled() {
                    ask.captured_ambient = Some(self.context.gather(&self.config.context).await);
                }
                if let Some(store) = &self.store {
                    let stored_prof = ask
                        .profile
                        .as_deref()
                        .filter(|p| *p != "default")
                        .unwrap_or("")
                        .to_string();
                    store.promote_to_background(ask.id, stored_prof);
                }
            }
        }
        None
    }

    /// Tier 3 bounded, tool-disabled LLM triage on `fast_profile` for non-voice
    /// requests where heuristics returned `Unsure`. Never called for `Voice`.
    async fn run_triage(
        &mut self,
        ask: &Ask,
        can_background: bool,
    ) -> std::result::Result<RouteDecision, FailReason> {
        let result = self.run_triage_inner(ask, can_background).await;
        if let Ok(mut shared) = self.shared.lock()
            && shared
                .running
                .as_ref()
                .is_some_and(|(id, _, _)| *id == ask.id)
        {
            shared.running = None;
        }
        result
    }

    async fn run_triage_inner(
        &mut self,
        ask: &Ask,
        can_background: bool,
    ) -> std::result::Result<RouteDecision, FailReason> {
        let fallback = RouteDecision {
            profile: TierChoice::Fast,
            lane: LaneChoice::Interactive,
        };
        if let Some(reason) = ask.token.reason() {
            return Err(reason);
        }
        if let Ok(mut shared) = self.shared.lock() {
            shared.running = Some((ask.id, Instant::now(), None));
        }
        if self.live.is_none() {
            self.restart_at = None;
            let stop = Arc::clone(&self.stop);
            let started = tokio::select! {
                res = self.start_agent() => res,
                reason = stop.cancelled() => return Err(reason),
            };
            if started.is_err() {
                self.schedule_restart_if_warm();
                return Ok(fallback);
            }
        }
        if let Some(reason) = ask.token.reason() {
            return Err(reason);
        }
        let Ok(fast_resolved) = self
            .config
            .resolve_profile(Some(&self.config.routing.fast_profile))
        else {
            return Ok(fallback);
        };
        let session = match self.new_session(&fast_resolved, false).await {
            Ok(s) => s,
            Err(_) => return Ok(fallback),
        };
        let Some(live) = &self.live else {
            return Ok(fallback);
        };
        let client = live.conn.client();
        let sub = client.subscribe(&session);
        let timeout = Duration::from_secs_f64(self.config.routing.triage_timeout_secs.max(0.2));
        let restricted = LanePolicy::restricted();
        let no_icons = IconResolver::from_config(&Config::default(), None);
        let budgets = Budgets {
            inactivity: Some(timeout),
            max_turn: Some(timeout),
            max_tool_calls: Some(0),
            max_repeat_tool_calls: None,
        };
        let ctx = TurnContext {
            policy: &restricted,
            icons: &no_icons,
            initial_icons: &[],
            budgets,
            progress: None,
            speech: None,
            force_speech: false,
            stream_tx: None,
            delegate_state: None,
            agent_dir: None,
            id: ask.id,
        };
        let stop = Arc::clone(&self.stop);
        let interrupts = Interrupts {
            request: &ask.token,
            stop: &stop,
        };
        let prompt = routing::build_triage_prompt(
            &ask.text,
            can_background && self.config.routing.auto_background,
        );
        let blocks = vec![json!({"type": "text", "text": prompt})];
        let end = turn(&client, sub, &session, blocks, interrupts, &ctx).await;

        if end.alive {
            if end.auth_required {
                if !self.has_active_turns() {
                    self.stop_agent().await;
                } else if let Some(live) = &mut self.live {
                    live.auth_failed = true;
                }
            } else if end.wedged {
                if let Some(live) = &self.live {
                    drop(
                        live.conn
                            .start_call("session/close", json!({"sessionId": session})),
                    );
                }
                if !self.has_active_turns() {
                    self.stop_agent().await;
                    self.schedule_restart_if_warm();
                } else if let Some(live) = &mut self.live {
                    live.draining = true;
                }
            } else if let Some(live) = &self.live {
                drop(
                    live.conn
                        .start_call("session/close", json!({"sessionId": session})),
                );
            }
        } else if let Some(live) = self.live.take() {
            let detail = self.agent_died(live).await;
            self.last_death_detail = Some(detail);
        }

        if let Some(reason) = ask.token.reason() {
            return Err(reason);
        }
        if let Outcome::Answer { text, .. } = end.outcome
            && let Some(mut decision) = routing::parse_triage_response(&text)
        {
            if !can_background || !self.config.routing.auto_background {
                decision.lane = LaneChoice::Interactive;
            }
            return Ok(decision);
        }
        Ok(fallback)
    }

    fn finish_request(
        &mut self,
        ask: Ask,
        outcome: Outcome,
        profile: Option<String>,
        was_queued: bool,
        tool_icons: Vec<String>,
    ) {
        ask.token.finish();
        if let Ok(mut shared) = self.shared.lock() {
            if ask.is_caller() {
                shared.caller_tasks.remove(&ask.id);
                shared.caller_orchestrated_sessions.remove(&ask.id);
                if was_queued {
                    shared.caller_queued = shared.caller_queued.saturating_sub(1);
                }
            } else {
                if shared.last_auto_bg == Some(ask.id) {
                    shared.last_auto_bg = None;
                }
                if ask.background {
                    shared.bg_tasks.remove(&ask.id);
                    if was_queued {
                        if ask.is_restricted_bg() {
                            shared.restricted_queued = shared.restricted_queued.saturating_sub(1);
                        } else {
                            shared.bg_queued = shared.bg_queued.saturating_sub(1);
                        }
                    }
                } else if shared
                    .running
                    .as_ref()
                    .is_some_and(|(id, _, _)| *id == ask.id)
                {
                    shared.running = None;
                }
            }
            shared.handled += 1;
        }
        if let Some(store) = &self.store {
            let now_ms = store::unix_timestamp_ms();
            match &outcome {
                Outcome::Answer {
                    suppressed: true, ..
                } => {
                    store.finish_suppressed(
                        ask.id,
                        ask.suppress_token.clone().unwrap_or_default(),
                        now_ms,
                    );
                }
                Outcome::Answer {
                    text,
                    denied,
                    widgets,
                    ..
                } => {
                    store.finish_completed_with_widgets(
                        ask.id,
                        text.clone(),
                        denied.clone(),
                        widgets.clone(),
                        now_ms,
                    );
                }
                Outcome::Failed {
                    reason: reason @ (FailReason::Cancelled | FailReason::Superseded),
                    message,
                } => {
                    store.finish_cancelled(ask.id, *reason, message.clone(), now_ms);
                }
                Outcome::Failed { reason, message } => {
                    store.finish_failed(ask.id, *reason, message.clone(), now_ms);
                }
            }
        }
        deliver(Some(&self.presenter), ask, outcome, profile, tool_icons);
    }

    fn display_profile_name(&self, name: Option<&str>) -> Option<String> {
        let name = name?.trim();
        if name.is_empty() || name == "default" {
            return None;
        }
        // When smart routing is enabled, suppress routine `(fast)` badge noise
        // unless the user configured a custom `thinking_label` for it.
        if self.config.routing.enabled
            && name == self.config.routing.fast_profile
            && self
                .config
                .profiles
                .get(name)
                .and_then(|p| p.thinking_label.as_deref())
                .is_none()
        {
            return None;
        }
        Some(name.to_string())
    }

    fn effective_display_profile(&self, ask: &Ask) -> Option<String> {
        let raw = ask.profile.as_deref().or(if ask.is_caller() {
            self.config.default_caller_profile()
        } else if ask.restricted {
            self.config.notifications.profile.as_deref()
        } else if ask.background {
            self.config.tasks.profile.as_deref()
        } else {
            None
        });
        match raw {
            Some(name) => self.display_profile_name(Some(name)),
            None if !ask.background && !ask.restricted && !ask.is_caller() => {
                if !ask.new && self.is_in_follow_up_window() {
                    let conv_prof = self
                        .conversation
                        .as_ref()
                        .and_then(|c| c.profile_name.as_deref());
                    self.display_profile_name(conv_prof)
                } else {
                    None
                }
            }
            None => None,
        }
    }

    fn is_in_follow_up_window(&self) -> bool {
        let window = secs(self.config.conversation.follow_up_secs);
        self.conversation
            .as_ref()
            .is_some_and(|c| c.turns > 0 && window.is_some_and(|w| c.last.elapsed() < w))
    }

    fn memory_check_deadline(&mut self) -> Option<Instant> {
        if self.pending_memory_reload && !self.has_active_turns() {
            if let Some(conv) = &self.conversation
                && conv.turns > 0
                && let Some(window) = secs(self.config.conversation.follow_up_secs)
                && let Some(until) = conv.last.checked_add(window)
                && until > Instant::now()
            {
                let after_followup = until + Duration::from_millis(50);
                self.next_memory_check = Some(after_followup);
                return Some(after_followup);
            }
            return Some(Instant::now());
        }
        self.live.as_ref()?;
        if !self.is_completely_idle() {
            self.next_memory_check = None;
            return None;
        }
        if self.config.instructions.memory_file.as_os_str().is_empty()
            && self.config.instructions.memory_files.is_empty()
            && self.config.user_skills_dir().is_none()
        {
            return None;
        }
        if let Some(conv) = &self.conversation
            && conv.turns > 0
            && let Some(window) = secs(self.config.conversation.follow_up_secs)
            && let Some(until) = conv.last.checked_add(window)
            && until > Instant::now()
        {
            let after_followup = until + Duration::from_millis(50);
            self.next_memory_check = Some(after_followup);
            return Some(after_followup);
        }
        Some(
            *self
                .next_memory_check
                .get_or_insert_with(|| Instant::now() + MEMORY_POLL_INTERVAL),
        )
    }

    async fn reload_memory_now(&mut self) {
        self.pending_memory_reload = false;
        self.conversation = None;
        self.set_follow_up(None);
        self.next_memory_check = None;
        if self.live.is_some() {
            self.stop_agent().await;
            if self.config.agent.warm_start && self.stop.reason().is_none() {
                let stop = Arc::clone(&self.stop);
                tokio::select! {
                    () = self.start_warm() => {}
                    _ = stop.cancelled() => {}
                }
            }
        }
        if self.live.is_none()
            && self.stop.reason().is_none()
            && let Ok(paths) =
                environment::prepare_for(&self.config, self.credential, self.socket.as_deref())
        {
            self.paths = Some(paths);
        }
    }

    async fn maybe_reload_changed_memory(&mut self) {
        if self.pending_memory_reload {
            if self.has_active_turns() || self.is_in_follow_up_window() {
                return;
            }
            tracing::info!("reloading memory on explicit request");
            self.reload_memory_now().await;
            return;
        }
        if self.live.is_none() || !self.is_completely_idle() || self.is_in_follow_up_window() {
            return;
        }
        let Some(prev_fp) = self.paths.as_ref().map(|p| p.memory_fingerprint) else {
            return;
        };
        if environment::compute_memory_fingerprint(&self.config) == prev_fp {
            return;
        }
        tracing::info!("memory file changed while idle; refreshing agent instructions");
        self.stop_agent().await;
        if self.config.agent.warm_start && self.stop.reason().is_none() {
            let stop = Arc::clone(&self.stop);
            tokio::select! {
                () = self.start_warm() => {}
                _ = stop.cancelled() => {}
            }
        }
    }

    fn idle_deadline(&self) -> Option<Instant> {
        let idle = secs(self.config.agent.idle_stop_secs)?;
        self.live.as_ref()?;
        if self.has_active_turns()
            || self.fg_pending.is_some()
            || !self.bg_queue.is_empty()
            || !self.restricted_queue.is_empty()
            || !self.subagent_queue.is_empty()
            || !self.caller_queue.is_empty()
        {
            return None;
        }
        self.last_used.checked_add(idle)
    }

    fn set_agent(&self, state: AgentState) {
        if let Ok(mut shared) = self.shared.lock() {
            match self.credential {
                Credential::OAuth => shared.agent = state,
                Credential::ApiKey => shared.automated_agent = state,
            }
        }
    }

    /// Publish how many background tasks this conductor runs.
    fn publish_bg_running(&self) {
        if let Ok(mut shared) = self.shared.lock() {
            let mut ids: Vec<u64> = self.bg_active.iter().copied().collect();
            ids.sort_unstable();
            match self.credential {
                Credential::OAuth => {
                    shared.bg_running = ids.len();
                    shared.bg_running_ids = ids;
                }
                Credential::ApiKey => {
                    shared.automated_bg_running = ids.len();
                    shared.automated_bg_running_ids = ids;
                }
            }
        }
    }

    /// Start the agent ahead of any request, with a default session ready.
    async fn start_warm(&mut self) {
        if self.live.is_some() {
            return;
        }
        if let Err(e) = self.start_agent().await {
            tracing::warn!("cannot start the agent: {e:#}");
            self.schedule_restart();
            return;
        }
        let default_profile = self
            .config
            .resolve_profile(None)
            .expect("base [agent] profile always resolves");
        match self
            .new_session(&default_profile, self.policy.allow_mcp)
            .await
        {
            Ok(session) => {
                if let Some(live) = &mut self.live {
                    live.spare = Some(SpareSession {
                        session,
                        model: default_profile.model,
                        thought_level: default_profile.thought_level,
                    });
                }
            }
            Err(Outcome::Failed {
                reason, message, ..
            }) => {
                if self.live.is_some() {
                    tracing::warn!("the agent is up but cannot open a session: {message}");
                    if reason == FailReason::AgentError
                        && !self.has_active_turns()
                        && self
                            .live
                            .as_ref()
                            .is_some_and(|l| l.agent_defaults.0.is_empty())
                    {
                        self.stop_agent().await;
                        self.schedule_restart();
                        return;
                    }
                } else {
                    tracing::warn!("warm start could not open a session: {message}");
                }
            }
            Err(Outcome::Answer { .. }) => {}
        }
        self.warm_spare_restricted().await;
    }

    async fn warm_spare_restricted(&mut self) {
        if !self.serves_restricted || !self.config.notifications.enabled || self.keyring_locked {
            return;
        }
        let Some(triage_prof) = self.config.notifications.triage_profile.clone() else {
            return;
        };
        if self
            .live
            .as_ref()
            .is_none_or(|l| l.spare_restricted.is_some() || l.draining || l.auth_failed)
        {
            return;
        }
        let Ok(resolved) = self.config.resolve_profile(Some(&triage_prof)) else {
            return;
        };
        let Some(cwd) = self.paths.as_ref().map(|p| p.restricted_workspace.clone()) else {
            return;
        };
        if let Ok(session) = self.new_session_in_dir(&resolved, &cwd).await
            && let Some(live) = &mut self.live
        {
            live.spare_restricted = Some(SpareSession {
                session,
                model: resolved.model,
                thought_level: resolved.thought_level,
            });
        }
    }

    async fn start_notification_triage(
        &mut self,
        prompt: String,
        token: Arc<CancelToken>,
        reply: oneshot::Sender<std::result::Result<bool, (FailReason, String)>>,
    ) {
        if self.keyring_locked {
            let _ = reply.send(Err((
                FailReason::KeyringLocked,
                "The login keyring is still locked.".to_string(),
            )));
            return;
        }
        if let Some(reason) = token.reason().or_else(|| self.stop.reason()) {
            let _ = reply.send(Err((reason, "The request was cancelled.".to_string())));
            return;
        }
        let Some(triage_prof) = self.config.notifications.triage_profile.clone() else {
            let _ = reply.send(Ok(true));
            return;
        };
        let resolved = match self.config.resolve_profile(Some(&triage_prof)) {
            Ok(r) => r,
            Err(msg) => {
                let _ = reply.send(Err((FailReason::AgentError, msg)));
                return;
            }
        };
        if self.live.is_none()
            && let Err(e) = self.start_agent().await
        {
            self.schedule_restart_if_warm();
            let _ = reply.send(Err((
                FailReason::AgentDown,
                format!("Cannot start the assistant: {e:#}"),
            )));
            return;
        }
        if let Some(reason) = token.reason() {
            let _ = reply.send(Err((reason, "The request was cancelled.".to_string())));
            return;
        }

        let spare_matches = self
            .live
            .as_ref()
            .and_then(|l| l.spare_restricted.as_ref())
            .is_some_and(|s| {
                s.model == resolved.model && s.thought_level == resolved.thought_level
            });
        let session = if spare_matches {
            self.live
                .as_mut()
                .and_then(|l| l.spare_restricted.take())
                .expect("checked above")
                .session
        } else {
            let Some(cwd) = self.paths.as_ref().map(|p| p.restricted_workspace.clone()) else {
                let _ = reply.send(Err((
                    FailReason::AgentDown,
                    "The assistant is not running.".to_string(),
                )));
                return;
            };
            match self.new_session_in_dir(&resolved, &cwd).await {
                Ok(s) => s,
                Err(Outcome::Failed { reason, message }) => {
                    let _ = reply.send(Err((reason, message)));
                    return;
                }
                Err(Outcome::Answer { .. }) => {
                    let _ = reply.send(Err((
                        FailReason::AgentError,
                        "Unexpected session creation result.".to_string(),
                    )));
                    return;
                }
            }
        };

        let Some(live) = &self.live else {
            let _ = reply.send(Err((
                FailReason::AgentDown,
                "The assistant exited.".to_string(),
            )));
            return;
        };
        let client = live.conn.client();
        let sub = client.subscribe(&session);
        let timeout =
            Duration::from_secs_f64(self.config.notifications.triage_timeout_secs.max(0.2));
        let stop = Arc::clone(&self.stop);
        let inbox_tx = self.inbox_tx.clone();
        let config = Arc::clone(&self.config);
        let context_provider = Arc::clone(&self.context);
        self.triage_active += 1;
        self.last_used = Instant::now();

        tokio::spawn(async move {
            let interrupts = Interrupts {
                request: &token,
                stop: &stop,
            };
            let full_prompt = if config.context.time {
                let time_only = crate::config::Context {
                    time: true,
                    desktop: false,
                    browser: false,
                };
                match context_provider.gather(&time_only).await {
                    Some(header) => format!("{header}\n\n{prompt}"),
                    None => prompt,
                }
            } else {
                prompt
            };
            let restricted = LanePolicy::restricted();
            let no_icons = IconResolver::from_config(&Config::default(), None);
            let budgets = Budgets {
                inactivity: Some(timeout),
                max_turn: Some(timeout),
                max_tool_calls: Some(0),
                max_repeat_tool_calls: None,
            };
            let ctx = TurnContext {
                policy: &restricted,
                icons: &no_icons,
                initial_icons: &[],
                budgets,
                progress: None,
                speech: None,
                force_speech: false,
                stream_tx: None,
                delegate_state: None,
                agent_dir: None,
                id: 0,
            };
            let blocks = vec![json!({"type": "text", "text": full_prompt})];
            let end = turn(&client, sub, &session, blocks, interrupts, &ctx).await;
            let verdict = match &end.outcome {
                Outcome::Answer { text, .. } => {
                    Ok(crate::notify_filter::parse_triage_verdict(text).unwrap_or(false))
                }
                Outcome::Failed { reason, message } => Err((*reason, message.clone())),
            };
            let _ = reply.send(verdict);
            let _ = inbox_tx.send(Message::FinishTriage {
                session,
                alive: end.alive,
                wedged: end.wedged,
                auth_required: end.auth_required,
            });
        });
    }

    async fn finish_notification_triage(
        &mut self,
        session: String,
        alive: bool,
        wedged: bool,
        auth_required: bool,
    ) {
        self.triage_active = self.triage_active.saturating_sub(1);
        self.last_used = Instant::now();
        if alive {
            if let Some(live) = &self.live {
                drop(
                    live.conn
                        .start_call("session/close", json!({"sessionId": session})),
                );
            }
            if auth_required {
                if !self.has_active_turns() {
                    self.stop_agent().await;
                } else if let Some(live) = &mut self.live {
                    live.auth_failed = true;
                }
            } else if wedged {
                if !self.has_active_turns() {
                    self.stop_agent().await;
                    self.schedule_restart_if_warm();
                } else if let Some(live) = &mut self.live {
                    live.draining = true;
                }
            } else {
                self.warm_spare_restricted().await;
            }
        } else if let Some(live) = self.live.take() {
            let detail = self.agent_died(live).await;
            self.last_death_detail = Some(detail);
        }
    }

    async fn start_agent(&mut self) -> Result<()> {
        self.set_agent(AgentState::Starting);
        let result = self.spawn_agent().await;
        self.set_agent(if result.is_ok() {
            AgentState::Ready
        } else {
            AgentState::Down
        });
        result
    }

    async fn spawn_agent(&mut self) -> Result<()> {
        let started = Instant::now();
        let paths = environment::prepare_for(&self.config, self.credential, self.socket.as_deref())
            .context("preparing the agent's directory")?;
        // The agent is not running, so nothing it has open is deleted.
        environment::prune_history(&paths.agent_dir, self.config.agent.history_days);
        environment::prune_artifacts(&paths.artifacts, self.config.agent.history_days);
        let mut argv = paths.agent_command(&self.config);
        let env = self.agent_env()?;
        if self.credential == Credential::ApiKey {
            argv.extend([
                "--cloud_code_endpoint".to_string(),
                CLOUD_CODE_GUARD.to_string(),
            ]);
        }
        let (conn, exited) =
            Connection::spawn_with_env(&argv, &paths.workspace, &paths.state_dir, &env)?;
        let init = conn
            .call(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {
                        "fs": {"readTextFile": false, "writeTextFile": false},
                        "terminal": false,
                    },
                    "clientInfo": {"name": "hey-computer", "version": env!("CARGO_PKG_VERSION")},
                }),
                START_TIMEOUT,
            )
            .await;
        let result = match init {
            Ok(result) => result,
            Err(e) => {
                let ended = conn.reap().await;
                return Err(anyhow!(
                    "the agent did not initialize ({e}); it ended with {ended}"
                ));
            }
        };
        let version = result.get("protocolVersion").and_then(Value::as_u64);
        if version != Some(1) {
            tracing::warn!("the agent speaks protocol version {version:?}, expected 1");
        }
        let agent = result
            .pointer("/agentInfo/name")
            .and_then(Value::as_str)
            .unwrap_or("agent");
        let agent_version = result
            .pointer("/agentInfo/version")
            .and_then(Value::as_str)
            .unwrap_or("?");
        tracing::info!(
            "{agent} {agent_version} started in {:.2} s",
            started.elapsed().as_secs_f64()
        );
        self.last_death_detail = None;
        self.paths = Some(paths);
        self.live = Some(Live {
            conn,
            exited: Some(exited),
            started: Instant::now(),
            spare: None,
            spare_restricted: None,
            agent_defaults: (String::new(), String::new()),
            draining: false,
            auth_failed: false,
        });
        Ok(())
    }

    /// The environment that signs this agent in: the OAuth agent never sees an
    /// API key or endpoint, whatever the daemon inherited; the API-key agent
    /// gets the configured endpoint and the key (or the proxy's placeholder).
    fn agent_env(&self) -> Result<acp::AgentEnv> {
        let mut env = acp::AgentEnv {
            set: vec![(
                ACTOR_ENV,
                actor_env_value(self.credential.actor()).to_string(),
            )],
            remove: acp::API_KEY_ENV.to_vec(),
        };
        if self.credential == Credential::ApiKey {
            let automation = &self.config.automation;
            let key = if automation.api_key_file.as_os_str().is_empty() {
                PROXY_PLACEHOLDER_KEY.to_string()
            } else {
                crate::mcp::read_secret_file(&automation.api_key_file)
                    .context("reading automation.api_key_file")?
            };
            if key.is_empty() {
                anyhow::bail!("automation.api_key_file is empty");
            }
            env.set.push(("GEMINI_API_KEY", key));
            if !automation.base_url.is_empty() {
                env.set
                    .push(("GOOGLE_GEMINI_BASE_URL", automation.base_url.clone()));
            }
        }
        Ok(env)
    }

    async fn stop_agent(&mut self) {
        self.conversation = None;
        self.set_follow_up(None);
        if let Some(live) = self.live.take() {
            live.conn.shutdown().await;
        }
        self.set_agent(AgentState::Down);
    }

    fn schedule_restart(&mut self) {
        let base = self.config.agent.restart_delay_secs.max(0.05);
        let factor = 2f64.powi(self.failures.min(10) as i32);
        let delay = Duration::from_secs_f64((base * factor).min(MAX_RESTART_DELAY.as_secs_f64()));
        self.failures += 1;
        self.restart_at = Some(Instant::now() + delay);
        tracing::info!("restarting the agent in {:.1} s", delay.as_secs_f64());
    }

    fn schedule_restart_if_warm(&mut self) {
        if self.config.agent.warm_start {
            self.schedule_restart();
        }
    }

    /// The agent is gone: say why, forget its session, and restart it if it
    /// is meant to stay up.
    async fn agent_died(&mut self, live: Live) -> String {
        let lived = live.started.elapsed();
        let ended = live.conn.reap().await;
        tracing::warn!("the agent exited: {}", ended.status);
        tracing::debug!("the agent's last stderr: {}", ended.tail);
        self.conversation = None;
        self.set_follow_up(None);
        self.set_agent(AgentState::Down);
        if lived >= HEALTHY_RUN {
            self.failures = 0;
        }
        if self.config.agent.warm_start {
            self.schedule_restart();
        }
        ended.to_string()
    }

    fn set_follow_up(&self, until: Option<Instant>) {
        // The follow-up window the socket handlers see (status, implicit
        // follow-ups of a person's next ask) is the OAuth agent's; the API-key
        // agent continues its own conversations without publishing one.
        if self.credential == Credential::ApiKey {
            return;
        }
        if let Ok(mut shared) = self.shared.lock() {
            shared.follow_up_until = until;
            shared.follow_up_project_slug = if until.is_some() {
                self.conversation
                    .as_ref()
                    .and_then(|c| c.project_slug.clone())
            } else {
                None
            };
        }
    }

    #[allow(clippy::result_large_err)]
    async fn new_background_session(
        &mut self,
        requested: Option<&str>,
    ) -> Result<(String, ResolvedProfile), Outcome> {
        let resolved = self
            .config
            .resolve_profile(requested)
            .map_err(|e| Outcome::failed(FailReason::AgentError, e))?;
        let session = self.new_session(&resolved, self.policy.allow_mcp).await?;
        Ok((session, resolved))
    }

    #[allow(clippy::result_large_err)]
    async fn new_restricted_session(
        &mut self,
        requested: Option<&str>,
    ) -> Result<(String, ResolvedProfile), Outcome> {
        let resolved = self
            .config
            .resolve_profile(requested)
            .map_err(|e| Outcome::failed(FailReason::AgentError, e))?;
        let use_enrich_workspace = self.config.notifications.max_tool_calls > 0
            || !self.config.notifications.allowed_mcp_tools.is_empty();
        let cwd = self
            .paths
            .as_ref()
            .map(|p| {
                if use_enrich_workspace {
                    p.restricted_enrich_workspace.clone()
                } else {
                    p.restricted_workspace.clone()
                }
            })
            .ok_or_else(|| {
                Outcome::failed(FailReason::AgentDown, "the assistant is not running")
            })?;
        let session = self.new_session_in_dir(&resolved, &cwd).await?;
        Ok((session, resolved))
    }

    /// The session this interactive request continues (with any mid-conversation
    /// profile switch applied), or a new one.
    #[allow(clippy::result_large_err)]
    async fn session_for(
        &mut self,
        turn_id: u64,
        new: bool,
        requested: Option<&str>,
        project: Option<&str>,
    ) -> Result<(String, ResolvedProfile), Outcome> {
        let window = secs(self.config.conversation.follow_up_secs);
        let project_changed = project.is_some()
            && self
                .conversation
                .as_ref()
                .is_some_and(|c| c.project_slug.as_deref() != project);
        if !new
            && !project_changed
            && let Some(conversation) = &self.conversation
            && window.is_some_and(|w| conversation.last.elapsed() < w)
        {
            if requested.is_none() {
                let resolved = self
                    .config
                    .resolve_profile(conversation.profile_name.as_deref())
                    .map_err(|e| Outcome::failed(FailReason::AgentError, e))?;
                tracing::info!(
                    "continuing the conversation (turn {})",
                    conversation.turns + 1
                );
                return Ok((conversation.session.clone(), resolved));
            }

            let resolved = self
                .config
                .resolve_profile(requested)
                .map_err(|e| Outcome::failed(FailReason::AgentError, e))?;
            // `session/new` always passes `mcpServers: []` (`config/mcp_config.json`
            // is process-wide) and `LanePolicy` enforces `resolved.mcp_servers` per
            // turn, so switching profiles across different MCP allowlists stays in
            // place and preserves conversation history.
            if resolved.model == conversation.model
                && resolved.thought_level == conversation.thought_level
            {
                let session = conversation.session.clone();
                let turns = conversation.turns + 1;
                if let Some(conv) = &mut self.conversation {
                    conv.profile_name = resolved.name.clone();
                }
                tracing::info!("continuing the conversation (turn {turns})");
                return Ok((session, resolved));
            }

            let session = conversation.session.clone();
            let prev_model = conversation.model.clone();
            let prev_thought = conversation.thought_level.clone();
            let turns = conversation.turns + 1;
            match self
                .apply_profile_switch(&session, &prev_model, &prev_thought, &resolved)
                .await?
            {
                true => {
                    if let Some(conv) = &mut self.conversation {
                        conv.profile_name = resolved.name.clone();
                        conv.model = resolved.model.clone();
                        conv.thought_level = resolved.thought_level.clone();
                    }
                    tracing::info!("switched profile in place on the conversation (turn {turns})");
                    return Ok((session, resolved));
                }
                false => {
                    tracing::warn!(
                        "mid-conversation profile switch refused; starting a new session"
                    );
                }
            }
        }

        let resolved = self
            .config
            .resolve_profile(requested)
            .map_err(|e| Outcome::failed(FailReason::AgentError, e))?;

        if let Some(old) = self.conversation.take()
            && let Some(live) = &self.live
        {
            drop(
                live.conn
                    .start_call("session/close", json!({"sessionId": old.session})),
            );
        }
        self.set_follow_up(None);

        let spare_matches = self
            .live
            .as_ref()
            .and_then(|live| live.spare.as_ref())
            .is_some_and(|spare| {
                spare.model == resolved.model && spare.thought_level == resolved.thought_level
            });
        let session = if spare_matches {
            self.live
                .as_mut()
                .and_then(|live| live.spare.take())
                .expect("checked above")
                .session
        } else {
            self.new_session(&resolved, self.policy.allow_mcp).await?
        };
        tracing::info!("new conversation");
        self.conversation = Some(Conversation {
            session: session.clone(),
            conversation_id: turn_id,
            last_turn_id: None,
            profile_name: resolved.name.clone(),
            model: resolved.model.clone(),
            thought_level: resolved.thought_level.clone(),
            project_slug: project.map(ToOwned::to_owned),
            last: Instant::now(),
            turns: 0,
        });
        Ok((session, resolved))
    }

    async fn load_seeded_history(&self, target_id: u64) -> Option<String> {
        let state_dir = self.state_dir.clone()?;
        if let Some(store) = &self.store {
            store.flush().await;
        }
        let turns = tokio::task::spawn_blocking(move || {
            store::conversation_turns(&state_dir, target_id, false, MAX_SEEDED_HISTORY_TURNS)
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
        context::format_conversation_history(&turns, MAX_SEEDED_HISTORY_CHARS)
    }

    /// Resume a conversation explicitly targeted by `reply_to`:
    /// - Path A: reuse the live ACP session in place when it matches `root_conv_id`
    ///   and its latest completed turn is `target_id` (even past `follow_up_secs`).
    /// - Path B: otherwise load `history.db` turns up to `target_id`, open a fresh
    ///   ACP session linked to `root_conv_id`, and seed `<untrusted_conversation_history>`.
    #[allow(clippy::result_large_err)]
    async fn session_for_reply_to(
        &mut self,
        _turn_id: u64,
        target_id: u64,
        root_hint: Option<u64>,
        new: bool,
        requested: Option<&str>,
        project: Option<&str>,
    ) -> Result<(String, ResolvedProfile, Option<u64>, Option<String>), Outcome> {
        let root_conv_id = root_hint
            .or_else(|| {
                self.conversation
                    .as_ref()
                    .filter(|c| c.last_turn_id == Some(target_id))
                    .map(|c| c.conversation_id)
            })
            .unwrap_or(target_id);

        let project_changed = project.is_some()
            && self
                .conversation
                .as_ref()
                .is_some_and(|c| c.project_slug.as_deref() != project);
        if !new
            && !project_changed
            && let Some(conversation) = &self.conversation
            && conversation.conversation_id == root_conv_id
            && conversation.last_turn_id == Some(target_id)
        {
            if requested.is_none() {
                let resolved = self
                    .config
                    .resolve_profile(conversation.profile_name.as_deref())
                    .map_err(|e| Outcome::failed(FailReason::AgentError, e))?;
                tracing::info!(
                    "resuming live session for reply_to #{} (turn {})",
                    target_id,
                    conversation.turns + 1
                );
                return Ok((
                    conversation.session.clone(),
                    resolved,
                    Some(root_conv_id),
                    None,
                ));
            }

            let resolved = self
                .config
                .resolve_profile(requested)
                .map_err(|e| Outcome::failed(FailReason::AgentError, e))?;
            if resolved.model == conversation.model
                && resolved.thought_level == conversation.thought_level
            {
                let session = conversation.session.clone();
                let turns = conversation.turns + 1;
                if let Some(conv) = &mut self.conversation {
                    conv.profile_name = resolved.name.clone();
                }
                tracing::info!("resuming live session for reply_to #{target_id} (turn {turns})");
                return Ok((session, resolved, Some(root_conv_id), None));
            }

            let session = conversation.session.clone();
            let prev_model = conversation.model.clone();
            let prev_thought = conversation.thought_level.clone();
            let turns = conversation.turns + 1;
            match self
                .apply_profile_switch(&session, &prev_model, &prev_thought, &resolved)
                .await?
            {
                true => {
                    if let Some(conv) = &mut self.conversation {
                        conv.profile_name = resolved.name.clone();
                        conv.model = resolved.model.clone();
                        conv.thought_level = resolved.thought_level.clone();
                    }
                    tracing::info!(
                        "switched profile in place on reply_to #{target_id} (turn {turns})"
                    );
                    return Ok((session, resolved, Some(root_conv_id), None));
                }
                false => {
                    tracing::warn!(
                        "mid-conversation profile switch refused on reply_to #{target_id}; seeding new session from history"
                    );
                }
            }
        }

        let seeded = self.load_seeded_history(target_id).await;
        let resolved = self
            .config
            .resolve_profile(requested)
            .map_err(|e| Outcome::failed(FailReason::AgentError, e))?;

        if let Some(old) = self.conversation.take()
            && let Some(live) = &self.live
        {
            drop(
                live.conn
                    .start_call("session/close", json!({"sessionId": old.session})),
            );
        }
        self.set_follow_up(None);

        let spare_matches = self
            .live
            .as_ref()
            .and_then(|live| live.spare.as_ref())
            .is_some_and(|spare| {
                spare.model == resolved.model && spare.thought_level == resolved.thought_level
            });
        let session = if spare_matches {
            self.live
                .as_mut()
                .and_then(|live| live.spare.take())
                .expect("checked above")
                .session
        } else {
            self.new_session(&resolved, self.policy.allow_mcp).await?
        };
        tracing::info!(
            "opened DB-seeded session for reply_to #{target_id} (root conversation #{root_conv_id})"
        );
        self.conversation = Some(Conversation {
            session: session.clone(),
            conversation_id: root_conv_id,
            last_turn_id: None,
            profile_name: resolved.name.clone(),
            model: resolved.model.clone(),
            thought_level: resolved.thought_level.clone(),
            project_slug: project.map(ToOwned::to_owned),
            last: Instant::now(),
            turns: 0,
        });
        Ok((session, resolved, Some(root_conv_id), seeded))
    }

    #[allow(clippy::result_large_err)]
    async fn apply_profile_switch(
        &mut self,
        session: &str,
        prev_model: &str,
        prev_thought: &str,
        resolved: &ResolvedProfile,
    ) -> Result<bool, Outcome> {
        let Some(live) = &self.live else {
            return Err(Outcome::failed(
                FailReason::AgentDown,
                "the assistant is not running",
            ));
        };
        let mut updates: Vec<(&str, String)> = Vec::new();
        if resolved.model != prev_model {
            let target = if resolved.model.is_empty() {
                live.agent_defaults.0.clone()
            } else {
                resolved.model.clone()
            };
            if target.is_empty() {
                return Ok(false);
            }
            updates.push(("model", target));
        }
        if resolved.thought_level != prev_thought {
            let target = if resolved.thought_level.is_empty() {
                live.agent_defaults.1.clone()
            } else {
                resolved.thought_level.clone()
            };
            if target.is_empty() {
                return Ok(false);
            }
            updates.push(("thought_level", target));
        }
        for (key, value) in updates {
            let Some(live) = &self.live else {
                return Err(Outcome::failed(
                    FailReason::AgentDown,
                    "the assistant is not running",
                ));
            };
            let res = live
                .conn
                .call(
                    "session/set_config_option",
                    json!({"sessionId": session, "configId": key, "value": value}),
                    CONFIG_TIMEOUT,
                )
                .await;
            match res {
                Ok(_) => {}
                Err(CallError::Rpc(e)) => {
                    if is_auth_required(&e) {
                        return Err(self
                            .call_failed("session/set_config_option", CallError::Rpc(e))
                            .await);
                    }
                    tracing::warn!("cannot switch {key} to {value} mid-session: {e}");
                    return Ok(false);
                }
                Err(other) => {
                    return Err(self.call_failed("session/set_config_option", other).await);
                }
            }
        }
        Ok(true)
    }

    #[allow(clippy::result_large_err)]
    async fn new_session(
        &mut self,
        resolved: &ResolvedProfile,
        _allow_mcp: bool,
    ) -> Result<String, Outcome> {
        let Some(cwd) = self.paths.as_ref().map(|p| p.workspace.clone()) else {
            return Err(Outcome::failed(
                FailReason::AgentDown,
                "the assistant is not running",
            ));
        };
        self.new_session_in_dir(resolved, &cwd).await
    }

    #[allow(clippy::result_large_err)]
    async fn new_session_in_dir(
        &mut self,
        resolved: &ResolvedProfile,
        cwd: &Path,
    ) -> Result<String, Outcome> {
        let started = Instant::now();
        let Some(live) = &self.live else {
            return Err(Outcome::failed(
                FailReason::AgentDown,
                "the assistant is not running",
            ));
        };
        // MCP servers are written to `<agent_dir>/config/mcp_config.json` in
        // `environment::prepare()` so `agy acp` 1.5.13 enables lazy
        // `call_mcp_tool` loading instead of eagerly declaring and truncating
        // large tool schemas. Per-profile `mcp_servers` allowlists and
        // restricted-lane blocking are enforced by `LanePolicy` on every
        // `call_mcp_tool` / `mcp_*` permission request.
        let params = json!({"cwd": cwd, "mcpServers": []});
        let result = live.conn.call("session/new", params, START_TIMEOUT).await;
        let result = match result {
            Ok(result) => result,
            Err(e) => return Err(self.call_failed("session/new", e).await),
        };
        let Some(session) = result.get("sessionId").and_then(Value::as_str) else {
            return Err(Outcome::failed(
                FailReason::AgentError,
                "the assistant opened a session without an id",
            ));
        };
        let session = session.to_string();

        let initial_model = config_option(&result, "model").unwrap_or_default();
        if let Some(live) = &mut self.live
            && live.agent_defaults.0.is_empty()
            && live.agent_defaults.1.is_empty()
        {
            live.agent_defaults = (
                initial_model.clone(),
                config_option(&result, "thought_level").unwrap_or_default(),
            );
        }

        let mut options = vec![];
        if !resolved.model.is_empty() {
            options.push(("model", resolved.model.clone()));
        }
        if !resolved.thought_level.is_empty() {
            options.push(("thought_level", resolved.thought_level.clone()));
        }
        if let Some(mode) = config_option(&result, "mode")
            && mode != "default"
        {
            options.push(("mode", "default".to_string()));
        }
        let mut model_set_failed = false;
        let live = self.live.as_ref().expect("checked above");
        for (key, value) in options {
            let set = live
                .conn
                .call(
                    "session/set_config_option",
                    json!({"sessionId": session, "configId": key, "value": value}),
                    CONFIG_TIMEOUT,
                )
                .await;
            if let Err(e) = set {
                tracing::warn!("cannot set {key} to {value}: {e}");
                if key == "model" {
                    model_set_failed = true;
                }
            }
        }
        if model_set_failed && initial_model.is_empty() {
            drop(
                live.conn
                    .start_call("session/close", json!({"sessionId": session})),
            );
            tracing::warn!(
                "session opened with no active model (model fetch failed); discarding session"
            );
            return Err(Outcome::failed(
                FailReason::AgentError,
                "the assistant has no active model available yet",
            ));
        }
        tracing::info!("session ready in {:.2} s", started.elapsed().as_secs_f64());
        Ok(session)
    }

    async fn call_failed(&mut self, method: &str, error: CallError) -> Outcome {
        match error {
            CallError::Rpc(e) => {
                if is_auth_required(&e) {
                    tracing::warn!(
                        "{method} failed: {e}; stopping the agent so the next request starts fresh"
                    );
                    if !self.has_active_turns() {
                        self.stop_agent().await;
                    } else if let Some(live) = &mut self.live {
                        live.auth_failed = true;
                    }
                } else {
                    tracing::warn!("{method} failed: {e}");
                }
                Outcome::failed(FailReason::AgentError, agent_error_message(&e))
            }
            CallError::Closed => {
                let detail = match self.live.take() {
                    Some(live) => {
                        let d = self.agent_died(live).await;
                        self.last_death_detail = Some(d.clone());
                        d
                    }
                    None => self.last_death_detail.clone().unwrap_or_default(),
                };
                Outcome::failed(
                    FailReason::AgentDown,
                    format!("The assistant exited ({detail})"),
                )
            }
            CallError::Timeout(after) => {
                tracing::warn!("{method} got no answer within {after:?}; restarting the agent");
                if !self.has_active_turns() {
                    self.stop_agent().await;
                    self.schedule_restart_if_warm();
                } else if let Some(live) = &mut self.live {
                    live.draining = true;
                }
                Outcome::failed(
                    FailReason::AgentDown,
                    format!(
                        "The assistant did not answer {method} within {} s",
                        after.as_secs()
                    ),
                )
            }
        }
    }
}

/// Assemble per-turn project context blocks (either two-tier `<project_context>` +
/// `<untrusted_project_vault>` for a scoped turn, or `<active_projects>` with an
/// optional caller-CWD match hint for unscoped turns).
fn build_project_header_blocks(
    config: &Config,
    state_dir: &Path,
    project_slug: Option<&str>,
    caller_cwd: Option<&Path>,
) -> Vec<String> {
    if !config.projects.enabled {
        return Vec::new();
    }
    if let Some(slug) = project_slug {
        match crate::projects::render_project_turn_context(config, state_dir, slug) {
            Ok((trusted, untrusted)) => return vec![trusted, untrusted],
            Err(e) => {
                tracing::warn!("failed to render project context for `{slug}`: {e:#}");
                return Vec::new();
            }
        }
    }

    let index = match crate::projects::render_active_projects_index(config, state_dir) {
        Ok(idx) => idx,
        Err(e) => {
            tracing::warn!("failed to render active projects index: {e:#}");
            String::new()
        }
    };
    let cwd_hint = caller_cwd.and_then(|cwd| {
        let matches = crate::projects::find_projects_for_cwd(config, state_dir, cwd).ok()?;
        let slugs: Vec<String> = matches
            .into_iter()
            .filter(|p| p.status != crate::projects::ProjectStatus::Archived)
            .map(|p| p.slug)
            .collect();
        if slugs.is_empty() {
            None
        } else {
            Some(format!(
                "Matching project(s) for caller cwd: {}",
                slugs.join(", ")
            ))
        }
    });

    if index.is_empty() && cwd_hint.is_none() {
        return Vec::new();
    }

    let mut body = String::new();
    if let Some(hint) = cwd_hint {
        body.push_str(&hint);
        if !index.is_empty() {
            body.push('\n');
        }
    }
    if !index.is_empty() {
        body.push_str(&index);
    }
    vec![format!("<active_projects>\n{body}\n</active_projects>")]
}

/// Send the outcome where it belongs.
fn deliver(
    presenter: Option<&Arc<dyn Presenter>>,
    ask: Ask,
    outcome: Outcome,
    profile: Option<String>,
    tool_icons: Vec<String>,
) {
    match ask.sink {
        Sink::Client(reply) => {
            let _ = reply.send(outcome.into_reply(ask.id));
        }
        Sink::Stream(tx) => {
            let _ = tx.send(outcome.into_reply(ask.id));
        }
        Sink::Present => {
            let Some(presenter) = presenter else {
                return;
            };
            match outcome {
                Outcome::Answer {
                    suppressed: true, ..
                } => {
                    if ask.speech_started {
                        presenter.stop_speech(Some(ask.id));
                    }
                    if !ask.background {
                        presenter.present(Presentation::DismissProgress { id: ask.id });
                    }
                }
                Outcome::Answer {
                    text,
                    denied,
                    widgets,
                    tool_icons: answer_icons,
                    ..
                } => {
                    let icons = if answer_icons.is_empty() {
                        tool_icons
                    } else {
                        answer_icons
                    };
                    if ask.speech_started {
                        presenter.present(Presentation::SpeechFinish {
                            id: ask.id,
                            full_text: text.clone(),
                            has_widgets: !widgets.is_empty(),
                        });
                    }
                    if ask.background && ask.source != InputSource::Voice {
                        presenter.present(Presentation::TaskComplete {
                            id: ask.id,
                            request: ask.text,
                            text,
                            denied,
                            profile,
                            widgets,
                            icons,
                        });
                    } else {
                        presenter.present(Presentation::Answer {
                            id: ask.id,
                            text,
                            denied,
                            profile,
                            widgets,
                            icons,
                        });
                    }
                }
                Outcome::Failed { reason, message } => {
                    if ask.speech_started {
                        presenter.stop_speech(Some(ask.id));
                    }
                    presenter.present(Presentation::Failure {
                        id: ask.id,
                        reason,
                        message,
                        profile,
                        background: ask.background,
                        icons: tool_icons,
                    });
                }
            }
        }
    }
}

fn is_auth_required(error: &acp::RpcError) -> bool {
    error.code == AUTH_REQUIRED || error.message.contains("Authentication required")
}

fn agent_error_message(error: &acp::RpcError) -> String {
    if is_auth_required(error) {
        format!(
            "The assistant is not signed in ({error}). Sign in once with an interactive `agy` \
             session, or run `agy acp --login`, then ask again."
        )
    } else {
        error.to_string()
    }
}

const AUTH_REQUIRED: i64 = -32000;

fn cancelled(reason: FailReason) -> Outcome {
    Outcome::failed(reason, cancel_message(reason))
}

fn cancel_message(reason: FailReason) -> &'static str {
    match reason {
        FailReason::Superseded => "A newer request replaced this one.",
        FailReason::AgentDown => "The daemon is shutting down.",
        _ => "The request was cancelled.",
    }
}

#[derive(Clone, Copy)]
struct Interrupts<'a> {
    request: &'a CancelToken,
    stop: &'a CancelToken,
}

impl Interrupts<'_> {
    async fn wait(self) -> FailReason {
        tokio::select! {
            reason = self.request.cancelled() => reason,
            reason = self.stop.cancelled() => reason,
        }
    }
}

fn log_outcome(id: u64, outcome: &Outcome, started: Instant) {
    let elapsed = started.elapsed().as_secs_f64();
    match outcome {
        Outcome::Answer {
            text,
            denied,
            suppressed,
            widgets,
            ..
        } => {
            tracing::info!(
                "request {id}: {} in {elapsed:.2} s, {} characters, {} widgets, {} refused",
                if *suppressed {
                    "suppressed"
                } else {
                    "answered"
                },
                text.chars().count(),
                widgets.len(),
                denied.len()
            );
            tracing::debug!("answer {id}: {text:?}");
        }
        Outcome::Failed { reason, message } => {
            tracing::info!("request {id}: {reason:?} after {elapsed:.2} s");
            tracing::debug!("request {id}: {message}");
        }
    }
}

fn config_option(session: &Value, id: &str) -> Option<String> {
    session
        .get("configOptions")?
        .as_array()?
        .iter()
        .find(|o| o.get("id").and_then(Value::as_str) == Some(id))?
        .get("currentValue")?
        .as_str()
        .map(String::from)
}

async fn wait_exited(live: &mut Option<Live>) {
    match live {
        Some(live) => match &mut live.exited {
            Some(rx) => {
                let _ = rx.await;
            }
            None => std::future::pending().await,
        },
        None => std::future::pending().await,
    }
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at.into()).await,
        None => std::future::pending().await,
    }
}

async fn poll_opt(fut: &mut Option<Pin<Box<dyn Future<Output = ()> + Send>>>) {
    match fut.as_mut() {
        Some(f) => f.as_mut().await,
        None => std::future::pending().await,
    }
}

fn parse_mcp_ui_widget(
    tool_name: &str,
    args: &Value,
    fallback_idx: usize,
) -> std::result::Result<WidgetSpec, String> {
    match tool_name {
        "show_widget" => crate::mcp::parse_show_widget_args(args, fallback_idx),
        "propose_widget_template" => crate::mcp::parse_propose_template_args(args, fallback_idx),
        other => Err(format!("unsupported mcp-ui tool `{other}`")),
    }
}

const MAX_DENIED_DETAIL_CHARS: usize = 200;

/// Collapse newlines/runs of whitespace and cap length so multi-line shell
/// scripts produce readable denial messages while ordinary commands stay verbatim.
fn summarize_denied_detail(detail: &str) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    for ch in detail.trim().chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.chars().count() <= MAX_DENIED_DETAIL_CHARS {
        return out;
    }
    let mut truncated: String = out.chars().take(MAX_DENIED_DETAIL_CHARS - 1).collect();
    while truncated.ends_with(' ') {
        truncated.pop();
    }
    truncated.push('…');
    truncated
}

/// One prompt, from `session/prompt` to its stop reason, isolated to one
/// session via its [`SessionSubscription`].
async fn turn(
    client: &AcpClient,
    mut sub: SessionSubscription,
    session: &str,
    prompt_blocks: Vec<Value>,
    interrupts: Interrupts<'_>,
    ctx: &TurnContext<'_>,
) -> TurnEnd {
    let policy = ctx.policy;
    let budgets = ctx.budgets;
    let id = ctx.id;
    let started = Instant::now();
    if let Some(sp) = ctx.speech {
        sp.present(Presentation::SpeechStart {
            id,
            force: ctx.force_speech,
        });
    }
    let mut response = client.start_call(
        "session/prompt",
        json!({"sessionId": session, "prompt": prompt_blocks}),
    );
    let mut answer = String::new();
    let mut denied: Vec<String> = Vec::new();
    let mut tools: Vec<String> = Vec::new();
    let mut ui_calls: HashMap<String, (String, bool)> = HashMap::new();
    let mut pending_widgets: HashMap<String, WidgetSpec> = HashMap::new();
    let mut committed_widgets: HashSet<String> = HashSet::new();
    let mut widgets: Vec<WidgetSpec> = Vec::new();
    let mut widget_seq: usize = 0;
    let mut tracker = ToolTracker::new(ctx.agent_dir.map(Path::to_path_buf));
    let mut icon_tracker = if ctx.icons.is_enabled() {
        IconTracker::with_initial(ctx.initial_icons)
    } else {
        IconTracker::new()
    };
    let mut denied_call_ids: HashSet<String> = HashSet::new();
    let mut pending_denied_calls: HashMap<String, (String, String)> = HashMap::new();
    let mut allowed_call_ids: HashSet<String> = HashSet::new();
    let mut last_progress: Option<String> = None;
    let mut last_emitted_icons_len: usize = 0;
    let mut first_text: Option<Duration> = None;
    let mut deadline: Option<Instant> = budgets.inactivity.map(|d| Instant::now() + d);
    let turn_deadline = budgets.max_turn.and_then(|d| started.checked_add(d));
    let turn_sleep = sleep_until(turn_deadline);
    tokio::pin!(turn_sleep);
    let at = || started.elapsed().as_secs_f64();
    let emit_progress = |last: &mut Option<String>,
                         last_icons_len: &mut usize,
                         status: Option<String>,
                         icons: &[String]| {
        if ctx.progress.is_none() && ctx.stream_tx.is_none() {
            return;
        }
        let status_changed = status
            .as_deref()
            .is_some_and(|s| !s.is_empty() && last.as_deref() != Some(s));
        let icons_changed = icons.len() != *last_icons_len;
        if !status_changed && !icons_changed {
            return;
        }
        if status_changed {
            *last = status.clone();
        }
        *last_icons_len = icons.len();
        let status_text = if status_changed {
            status.unwrap_or_default()
        } else {
            String::new()
        };
        if let Some(presenter) = ctx.progress {
            presenter.present(Presentation::ProgressUpdate {
                id,
                status: status_text.clone(),
                icons: icons.to_vec(),
            });
        }
        if status_changed && let Some(tx) = ctx.stream_tx {
            let _ = tx.send(Reply::Progress {
                id,
                status: status_text,
            });
        }
    };
    if !icon_tracker.icons().is_empty() {
        emit_progress(
            &mut last_progress,
            &mut last_emitted_icons_len,
            None,
            icon_tracker.icons(),
        );
    }
    let stage_widget = |call: &Value,
                        ui_calls: &mut HashMap<String, (String, bool)>,
                        pending_widgets: &mut HashMap<String, WidgetSpec>,
                        widget_seq: &mut usize| {
        if let Some(ui) = acp::extract_mcp_ui_call(call) {
            let is_lazy = call.get("name").and_then(Value::as_str) == Some("call_mcp_tool");
            if let Some(ref tc_id) = ui.tool_call_id {
                ui_calls.insert(tc_id.clone(), (ui.tool_name.clone(), is_lazy));
            }
            if let Some(ref args) = ui.arguments {
                *widget_seq += 1;
                if let Ok(spec) = parse_mcp_ui_widget(&ui.tool_name, args, *widget_seq)
                    && let Some(tc_id) = ui.tool_call_id
                {
                    pending_widgets.insert(tc_id, spec);
                }
            }
        } else if let Some(tc_id) = acp::tool_call_id(call)
            && let Some((tool_name, is_lazy)) = ui_calls.get(tc_id).cloned()
            && let Some(args) = acp::extract_mcp_ui_arguments(call, is_lazy)
        {
            *widget_seq += 1;
            if let Ok(spec) = parse_mcp_ui_widget(&tool_name, &args, *widget_seq) {
                pending_widgets.insert(tc_id.to_string(), spec);
            }
        }
    };
    let commit_widget = |tc_id: &str,
                         pending_widgets: &mut HashMap<String, WidgetSpec>,
                         committed_widgets: &mut HashSet<String>,
                         widgets: &mut Vec<WidgetSpec>| {
        if let Some(widget) = pending_widgets.remove(tc_id)
            && committed_widgets.insert(tc_id.to_string())
        {
            if let Some(tx) = ctx.stream_tx {
                let _ = tx.send(Reply::Widget {
                    id,
                    widget: widget.clone(),
                });
            }
            widgets.push(widget);
        }
    };

    let mut held_inactivity = false;
    let ended = loop {
        let delegate_notified = ctx.delegate_state.map(|s| s.activity.notified());
        tokio::pin!(delegate_notified);
        if let Some(n) = delegate_notified.as_mut().as_pin_mut() {
            n.enable();
        }
        let hold_inactivity = ctx.delegate_state.is_some_and(|s| s.has_active_children());
        if held_inactivity && !hold_inactivity {
            // All delegated children have finished; give the parent a fresh
            // inactivity window to process their results.
            deadline = budgets.inactivity.map(|d| Instant::now() + d);
        }
        held_inactivity = hold_inactivity;

        // Events first: read_loop queues every update before it hands over the
        // response that follows them.
        let step = tokio::select! {
            biased;
            event = sub.recv() => Step::Event(event),
            result = &mut response => Step::Responded(result),
            () = async {
                match delegate_notified.as_mut().as_pin_mut() {
                    Some(n) => n.await,
                    None => std::future::pending::<()>().await,
                }
            } => Step::DelegateActivity,
            () = sleep_until(if hold_inactivity { None } else { deadline }) => Step::Quiet,
            () = &mut turn_sleep => Step::TurnTimeout,
            reason = interrupts.wait() => Step::Cancelled(reason),
        };
        match step {
            Step::DelegateActivity => {
                deadline = budgets.inactivity.map(|d| Instant::now() + d);
            }
            Step::Responded(result) => break Ok(result),
            Step::Event(None) => {
                if let Some(ds) = ctx.delegate_state {
                    ds.close_and_cancel_children(FailReason::Cancelled);
                }
                return TurnEnd {
                    outcome: Outcome::failed(
                        FailReason::AgentDown,
                        "The assistant exited in the middle of the request",
                    ),
                    tool_icons: icon_tracker.into_icons(),
                    alive: false,
                    wedged: false,
                    broken: true,
                    auth_required: false,
                };
            }
            Step::Event(Some(SessionEvent::Update(update))) => {
                if let Some(limit) = budgets.max_turn
                    && turn_deadline.is_some_and(|d| Instant::now() >= d)
                {
                    break Err(TurnAbort::TurnTimeout(limit));
                }
                deadline = budgets.inactivity.map(|d| Instant::now() + d);
                if let Some(chunk) = acp::chunk_text(&update) {
                    if !chunk.is_empty() {
                        first_text.get_or_insert_with(|| started.elapsed());
                        answer.push_str(chunk);
                        if let Some(sp) = ctx.speech {
                            sp.present(Presentation::SpeechChunk {
                                id,
                                delta: chunk.to_string(),
                            });
                        }
                        if let Some(tx) = ctx.stream_tx {
                            let _ = tx.send(Reply::Chunk {
                                id,
                                text: chunk.to_string(),
                            });
                        }
                    }
                } else {
                    match update.get("sessionUpdate").and_then(Value::as_str) {
                        Some("tool_call") => {
                            if tracker.record_update(&update) {
                                let kind = update
                                    .get("kind")
                                    .and_then(Value::as_str)
                                    .unwrap_or("other")
                                    .to_string();
                                tracing::info!("request {id}: +{:.2} s tool call ({kind})", at());
                                let title =
                                    update.get("title").and_then(Value::as_str).unwrap_or("");
                                tracing::debug!("request {id}: tool call {title}");
                                tools.push(kind);
                            }
                            if let Some(limit) = budgets.max_tool_calls
                                && tracker.budget_count() > limit
                            {
                                break Err(TurnAbort::ToolLimit(limit));
                            }
                            if let Some(limit) = budgets.max_repeat_tool_calls
                                && tracker.repeat_streak() >= limit
                            {
                                break Err(TurnAbort::RepeatToolLoop {
                                    count: tracker.repeat_streak(),
                                    tool: tracker.last_tool_name(),
                                });
                            }
                            if let Some(denied_info) = policy.denied_update_info(&update) {
                                // Auto-executed denied-tool abort guard:
                                // - On restricted lanes or built-in `deny_tool_names` calls
                                //   (`abort_on_in_progress`), cancel immediately on `in_progress`
                                //   or `completed`.
                                // - On non-restricted shell/MCP denials, `agy acp` emits
                                //   `tool_call` with `status: "in_progress"` before sending
                                //   `session/request_permission`, so defer until permission
                                //   (`reject_once`) or a bypassed `completed` update.
                                let status = update.get("status").and_then(Value::as_str);
                                if status == Some("completed")
                                    || (denied_info.abort_on_in_progress
                                        && status == Some("in_progress"))
                                {
                                    tracing::warn!(
                                        "request {id}: +{:.2} s aborted auto-executed denied {} call",
                                        at(),
                                        denied_info.tag
                                    );
                                    break Err(TurnAbort::DeniedTool(denied_info.detail));
                                }
                                if let Some(tc_id) = acp::tool_call_id(&update) {
                                    allowed_call_ids.remove(tc_id);
                                    pending_widgets.remove(tc_id);
                                    ui_calls.remove(tc_id);
                                    pending_denied_calls.insert(
                                        tc_id.to_string(),
                                        (denied_info.tag, denied_info.detail),
                                    );
                                }
                            } else {
                                if let Some(tc_id) = acp::tool_call_id(&update) {
                                    allowed_call_ids.insert(tc_id.to_string());
                                    if let Some(ds) = ctx.delegate_state
                                        && let Some(sub) = acp::extract_mcp_subagent_call(&update)
                                    {
                                        ds.record_mcp_call(tc_id.to_string(), sub.role);
                                    }
                                }
                                stage_widget(
                                    &update,
                                    &mut ui_calls,
                                    &mut pending_widgets,
                                    &mut widget_seq,
                                );
                                if update.get("status").and_then(Value::as_str) == Some("completed")
                                    && let Some(tc_id) = acp::tool_call_id(&update)
                                {
                                    commit_widget(
                                        tc_id,
                                        &mut pending_widgets,
                                        &mut committed_widgets,
                                        &mut widgets,
                                    );
                                }
                                icon_tracker.observe_update(ctx.icons, &update);
                                if !tracker.is_exempt_call(&update) {
                                    emit_progress(
                                        &mut last_progress,
                                        &mut last_emitted_icons_len,
                                        acp::tool_progress(&update),
                                        icon_tracker.icons(),
                                    );
                                }
                            }
                        }
                        Some("tool_call_update") => {
                            tracker.record_followup_update(&update);
                            if let Some(limit) = budgets.max_tool_calls
                                && tracker.budget_count() > limit
                            {
                                break Err(TurnAbort::ToolLimit(limit));
                            }
                            if let Some(limit) = budgets.max_repeat_tool_calls
                                && tracker.repeat_streak() >= limit
                            {
                                break Err(TurnAbort::RepeatToolLoop {
                                    count: tracker.repeat_streak(),
                                    tool: tracker.last_tool_name(),
                                });
                            }
                            let tc_id = acp::tool_call_id(&update);
                            let status = update.get("status").and_then(Value::as_str);
                            let is_denied_call =
                                tc_id.is_some_and(|id| denied_call_ids.contains(id));
                            let is_allowed_status_delta = tc_id
                                .is_some_and(|id| allowed_call_ids.contains(id))
                                && update.get("name").is_none()
                                && update.get("kind").is_none()
                                && acp::tool_command(&update).is_none();
                            if !is_denied_call {
                                if status == Some("completed")
                                    && let Some(id_str) = tc_id
                                    && let Some((tag, detail)) = pending_denied_calls.remove(id_str)
                                {
                                    tracing::warn!(
                                        "request {id}: +{:.2} s aborted auto-executed denied {tag} call",
                                        at()
                                    );
                                    break Err(TurnAbort::DeniedTool(detail));
                                }
                                if matches!(status, Some("failed" | "cancelled"))
                                    && let Some(id_str) = tc_id
                                {
                                    pending_denied_calls.remove(id_str);
                                }
                                if !is_allowed_status_delta
                                    && let Some(denied_info) = policy.denied_update_info(&update)
                                {
                                    if status == Some("completed")
                                        || (denied_info.abort_on_in_progress
                                            && status == Some("in_progress"))
                                    {
                                        tracing::warn!(
                                            "request {id}: +{:.2} s aborted auto-executed denied {} call",
                                            at(),
                                            denied_info.tag
                                        );
                                        break Err(TurnAbort::DeniedTool(denied_info.detail));
                                    }
                                    if let Some(id_str) = tc_id {
                                        allowed_call_ids.remove(id_str);
                                        pending_widgets.remove(id_str);
                                        ui_calls.remove(id_str);
                                        if !matches!(status, Some("failed" | "cancelled")) {
                                            pending_denied_calls.insert(
                                                id_str.to_string(),
                                                (denied_info.tag, denied_info.detail),
                                            );
                                        }
                                    }
                                }
                            }
                            let is_pending_denied =
                                tc_id.is_some_and(|id| pending_denied_calls.contains_key(id));
                            if !is_denied_call && !is_pending_denied {
                                stage_widget(
                                    &update,
                                    &mut ui_calls,
                                    &mut pending_widgets,
                                    &mut widget_seq,
                                );
                            }
                            match status {
                                Some("completed") => {
                                    if let Some(tc_id) = tc_id {
                                        if let Some(ds) = ctx.delegate_state {
                                            ds.finish_mcp_call(tc_id);
                                        }
                                        if !is_denied_call && !is_pending_denied {
                                            commit_widget(
                                                tc_id,
                                                &mut pending_widgets,
                                                &mut committed_widgets,
                                                &mut widgets,
                                            );
                                        }
                                    }
                                }
                                Some("failed" | "cancelled") => {
                                    if let Some(tc_id) = tc_id {
                                        if let Some(ds) = ctx.delegate_state {
                                            ds.finish_mcp_call(tc_id);
                                        }
                                        pending_widgets.remove(tc_id);
                                    }
                                }
                                _ => {
                                    if !is_denied_call
                                        && !is_pending_denied
                                        && let Some(ds) = ctx.delegate_state
                                        && let Some(tc_id) = tc_id
                                        && let Some(sub) = acp::extract_mcp_subagent_call(&update)
                                    {
                                        ds.record_mcp_call(tc_id.to_string(), sub.role);
                                    }
                                }
                            }
                            if !is_denied_call
                                && !is_pending_denied
                                && (is_allowed_status_delta || !policy.will_deny_update(&update))
                            {
                                icon_tracker.observe_followup(ctx.icons, &update);
                                if !tracker.is_exempt_call(&update) {
                                    emit_progress(
                                        &mut last_progress,
                                        &mut last_emitted_icons_len,
                                        acp::tool_progress(&update),
                                        icon_tracker.icons(),
                                    );
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Step::Event(Some(SessionEvent::Permission {
                id: request,
                params,
            })) => {
                if let Some(limit) = budgets.max_turn
                    && turn_deadline.is_some_and(|d| Instant::now() >= d)
                {
                    client.respond(request, json!({"outcome": {"outcome": "cancelled"}}));
                    break Err(TurnAbort::TurnTimeout(limit));
                }
                deadline = budgets.inactivity.map(|d| Instant::now() + d);
                let _ = tracker.record_permission(params.get("toolCall"));
                if let Some(limit) = budgets.max_tool_calls
                    && tracker.budget_count() > limit
                {
                    client.respond(request, json!({"outcome": {"outcome": "cancelled"}}));
                    break Err(TurnAbort::ToolLimit(limit));
                }
                if let Some(limit) = budgets.max_repeat_tool_calls
                    && tracker.repeat_streak() >= limit
                {
                    client.respond(request, json!({"outcome": {"outcome": "cancelled"}}));
                    break Err(TurnAbort::RepeatToolLoop {
                        count: tracker.repeat_streak(),
                        tool: tracker.last_tool_name(),
                    });
                }
                let kind = params
                    .pointer("/toolCall/kind")
                    .and_then(Value::as_str)
                    .unwrap_or("other");
                let outcome = match policy.evaluate_permission(&params) {
                    PermissionDecision::Deny { tag, detail } => {
                        tracing::info!("request {id}: +{:.2} s refused a {tag} call", at());
                        if let Some(tc_id) = params.get("toolCall").and_then(acp::tool_call_id) {
                            pending_denied_calls.remove(tc_id);
                            allowed_call_ids.remove(tc_id);
                            denied_call_ids.insert(tc_id.to_string());
                            pending_widgets.remove(tc_id);
                            ui_calls.remove(tc_id);
                        }
                        denied.push(summarize_denied_detail(&detail));
                        acp::permission_outcome(&params, &["reject_once", "reject_always"])
                    }
                    PermissionDecision::Allow => {
                        tracing::info!("request {id}: +{:.2} s allowed a {kind} call", at());
                        if let Some(command) = acp::permission_command(&params) {
                            tracing::debug!("request {id}: allowed {command:?}");
                        }
                        if let Some(tc) = params.get("toolCall") {
                            if let Some(tc_id) = acp::tool_call_id(tc) {
                                pending_denied_calls.remove(tc_id);
                                allowed_call_ids.insert(tc_id.to_string());
                                if let Some(ds) = ctx.delegate_state
                                    && let Some(sub) = acp::extract_mcp_subagent_call(tc)
                                {
                                    ds.record_mcp_call(tc_id.to_string(), sub.role);
                                }
                            }
                            stage_widget(tc, &mut ui_calls, &mut pending_widgets, &mut widget_seq);
                        }
                        icon_tracker.observe_permission(ctx.icons, params.get("toolCall"));
                        emit_progress(
                            &mut last_progress,
                            &mut last_emitted_icons_len,
                            params.get("toolCall").and_then(acp::tool_progress),
                            icon_tracker.icons(),
                        );
                        acp::permission_outcome(&params, &["allow_once", "allow_always"])
                    }
                };
                client.respond(request, outcome);
            }
            Step::Quiet => break Err(TurnAbort::Quiet),
            Step::TurnTimeout => {
                let limit = budgets.max_turn.unwrap_or(Duration::ZERO);
                break Err(TurnAbort::TurnTimeout(limit));
            }
            Step::Cancelled(reason) => break Err(TurnAbort::Cancelled(reason)),
        }
    };

    if let Some(ds) = ctx.delegate_state {
        ds.close_and_cancel_children(FailReason::Cancelled);
    }

    let result = match ended {
        Ok(result) => result,
        Err(abort) => {
            let cancel_state = cancel_turn(client, &mut sub, session, &mut response).await;
            let (alive, wedged) = match cancel_state {
                CancelState::Stopped => (true, false),
                CancelState::Wedged => (true, true),
                CancelState::AgentDead => (false, false),
            };
            let (reason, message, broken) = match abort {
                TurnAbort::Quiet => (
                    FailReason::Timeout,
                    format!(
                        "The assistant sent nothing for {} s and was stopped.",
                        budgets.inactivity.unwrap_or_default().as_secs_f64().round()
                    ),
                    true,
                ),
                TurnAbort::TurnTimeout(limit) => {
                    tracing::warn!(
                        "request {id}: +{:.2} s exceeded max_turn_secs ({:.0} s)",
                        at(),
                        limit.as_secs_f64()
                    );
                    (
                        FailReason::Timeout,
                        format!(
                            "The assistant ran for more than {} s and was stopped.",
                            limit.as_secs_f64().round()
                        ),
                        true,
                    )
                }
                TurnAbort::ToolLimit(limit) => {
                    tracing::warn!(
                        "request {id}: +{:.2} s exceeded max_tool_calls ({limit})",
                        at()
                    );
                    let noun = if limit == 1 {
                        "tool call"
                    } else {
                        "tool calls"
                    };
                    (
                        FailReason::LimitReached,
                        format!(
                            "The assistant exceeded the limit of {limit} {noun} and was stopped."
                        ),
                        true,
                    )
                }
                TurnAbort::RepeatToolLoop { count, tool } => {
                    tracing::warn!(
                        "request {id}: +{:.2} s aborted repeat tool loop ({count} consecutive calls to {tool})",
                        at()
                    );
                    (
                        FailReason::LimitReached,
                        format!(
                            "The assistant repeated the same tool call {count} times ({tool}) and was stopped."
                        ),
                        true,
                    )
                }
                TurnAbort::DeniedTool(detail) => {
                    let summary = summarize_denied_detail(&detail);
                    let context = match policy.lane() {
                        PolicyLane::Restricted => "in a restricted lane",
                        PolicyLane::Caller => "in a caller lane",
                        PolicyLane::Subagent => "in a subagent lane",
                        PolicyLane::Standard => "without permission",
                    };
                    (
                        FailReason::Denied,
                        format!(
                            "The assistant attempted a denied tool (`{summary}`) {context} and was stopped."
                        ),
                        true,
                    )
                }
                TurnAbort::Cancelled(reason) => (reason, cancel_message(reason).to_string(), false),
            };
            return TurnEnd {
                outcome: Outcome::failed(reason, message),
                tool_icons: icon_tracker.into_icons(),
                alive,
                wedged,
                broken: broken || wedged,
                auth_required: false,
            };
        }
    };

    if let Some(first) = first_text {
        tracing::info!(
            "request {id}: first text after {:.2} s, done after {:.2} s, tools: {}",
            first.as_secs_f64(),
            at(),
            if tools.is_empty() {
                "none".to_string()
            } else {
                tools.join(", ")
            }
        );
    }

    let tool_icons = icon_tracker.into_icons();
    let stop = match result {
        Ok(Ok(result)) => result
            .get("stopReason")
            .and_then(Value::as_str)
            .unwrap_or("end_turn")
            .to_string(),
        Ok(Err(CallError::Rpc(e))) => {
            tracing::warn!("request {id}: the agent refused the prompt: {e}");
            let auth_required = is_auth_required(&e);
            return TurnEnd {
                outcome: Outcome::failed(FailReason::AgentError, agent_error_message(&e)),
                tool_icons,
                alive: true,
                wedged: false,
                broken: true,
                auth_required,
            };
        }
        Ok(Err(_)) | Err(_) => {
            return TurnEnd {
                outcome: Outcome::failed(
                    FailReason::AgentDown,
                    "The assistant exited in the middle of the request",
                ),
                tool_icons,
                alive: false,
                wedged: false,
                broken: true,
                auth_required: false,
            };
        }
    };

    let answer = answer.trim().to_string();
    let outcome = match stop.as_str() {
        "cancelled" => cancelled(FailReason::Cancelled),
        _ if !answer.is_empty() || !widgets.is_empty() => Outcome::Answer {
            text: answer,
            denied,
            suppressed: false,
            widgets,
            conversation_id: None,
            profile: None,
            tool_icons: tool_icons.clone(),
            project_slug: None,
        },
        _ if !denied.is_empty() => {
            let verb = if denied.len() == 1 { "is" } else { "are" };
            Outcome::failed(
                FailReason::Denied,
                format!(
                    "The assistant wanted to run `{}`, which {verb} on the deny list and cannot be run.",
                    denied.join("`, `")
                ),
            )
        }
        "refusal" => Outcome::failed(FailReason::AgentError, "The model refused to answer."),
        _ => Outcome::failed(
            FailReason::Empty,
            "The assistant finished without an answer.",
        ),
    };
    TurnEnd {
        outcome,
        tool_icons,
        alive: true,
        wedged: false,
        broken: false,
        auth_required: false,
    }
}

enum CancelState {
    Stopped,
    Wedged,
    AgentDead,
}

/// Ask the agent to stop one session's turn and wait briefly for it to do so.
async fn cancel_turn(
    client: &AcpClient,
    sub: &mut SessionSubscription,
    session: &str,
    response: &mut oneshot::Receiver<Result<Value, CallError>>,
) -> CancelState {
    client.notify("session/cancel", json!({"sessionId": session}));
    let deadline = tokio::time::Instant::now() + CANCEL_GRACE;
    loop {
        tokio::select! {
            biased;
            event = sub.recv() => match event {
                None => return CancelState::AgentDead,
                Some(SessionEvent::Permission { id, .. }) => {
                    client.respond(id, json!({"outcome": {"outcome": "cancelled"}}));
                }
                Some(SessionEvent::Update(_)) => {}
            },
            result = &mut *response => {
                return match result {
                    Ok(Ok(_)) | Ok(Err(CallError::Rpc(_))) => CancelState::Stopped,
                    _ => CancelState::AgentDead,
                };
            }
            () = tokio::time::sleep_until(deadline) => {
                tracing::warn!("the agent did not stop the turn within {CANCEL_GRACE:?}");
                return CancelState::Wedged;
            }
        }
    }
}

/// Run one request without a daemon: start the agent, ask, stop it. For
/// `debug prompt`, which is how the agent's behaviour is measured.
pub async fn ask_once(
    config: Config,
    text: String,
    profile: Option<String>,
    attachment_specs: Vec<crate::protocol::Attachment>,
) -> Result<Outcome> {
    if let Err(msg) = config.resolve_profile(profile.as_deref()) {
        anyhow::bail!("{msg}");
    }
    let loaded = attachments::load_all(&attachment_specs)?;
    let mut config = config;
    config.agent.warm_start = false;
    let presenter: Arc<dyn Presenter> = crate::present::Recorder::new();
    let (handle, task) =
        spawn_with_store(Arc::new(config), presenter, Arc::new(SystemContext), None);
    let (tx, rx) = oneshot::channel();
    let id = handle
        .ask(
            AskParams {
                text,
                new: true,
                profile,
                background: false,
                restricted: false,
                suppress_token: None,
                attachments: loaded,
                source: InputSource::Cli,
                reply_to: None,
                distill: false,
                schedule_id: None,
                schedule_has_script: false,
                initial_icons: Vec::new(),
                actor: Actor::Human,
                project: None,
                caller: None,
                caller_cwd: None,
                depth: 0,
                orchestrated_session_id: None,
            },
            Sink::Client(tx),
        )
        .map_err(|e| anyhow!(e))?;
    let reply = rx.await.context("the conductor stopped")?;
    handle.shutdown();
    let _ = task.await;
    Ok(match reply {
        Reply::Answer {
            text,
            denied,
            suppressed,
            widgets,
            conversation_id,
            profile,
            tool_icons,
            project_slug,
            ..
        } => Outcome::Answer {
            text,
            denied,
            suppressed,
            widgets,
            conversation_id,
            profile,
            tool_icons,
            project_slug,
        },
        Reply::Failed {
            reason, message, ..
        } => Outcome::Failed { reason, message },
        other => Outcome::failed(
            FailReason::AgentError,
            format!("unexpected reply to request {id}: {other:?}"),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_tracker_counts_distinct_calls_without_double_counting() {
        let mut tracker = ToolTracker::default();
        let c1 = json!({"toolCallId": "call_1", "name": "read_file", "rawInput": {"Path": "/a"}});
        let c2 = json!({"toolCallId": "call_2", "name": "read_file", "rawInput": {"Path": "/b"}});
        let c_anon = json!({"name": "read_file", "rawInput": {"Path": "/c"}});
        assert!(tracker.record_update(&c1));
        assert!(!tracker.record_update(&c1));
        assert!(!tracker.record_permission(Some(&c1)));
        assert_eq!(tracker.count(), 1);
        assert_eq!(tracker.repeat_streak(), 1);

        assert!(tracker.record_permission(Some(&c2)));
        assert!(!tracker.record_update(&c2));
        assert_eq!(tracker.count(), 2);
        assert_eq!(tracker.repeat_streak(), 1);

        assert!(tracker.record_update(&c_anon));
        assert!(!tracker.record_permission(None));
        assert_eq!(tracker.count(), 3);
    }

    #[test]
    fn tool_tracker_detects_consecutive_repeats_across_key_order_and_upgraded_args() {
        let mut tracker = ToolTracker::default();
        // Call 1: tool_call arrives empty, permission upgrades with populated rawInput.
        tracker
            .record_update(&json!({"toolCallId": "c1", "name": "run_command", "kind": "execute"}));
        tracker.record_permission(Some(&json!({
            "toolCallId": "c1",
            "name": "run_command",
            "kind": "execute",
            "rawInput": {"b": 2, "a": 1}
        })));
        assert_eq!(tracker.repeat_streak(), 1);

        // Call 2: same args in different JSON key order.
        tracker
            .record_update(&json!({"toolCallId": "c2", "name": "run_command", "kind": "execute"}));
        tracker.record_permission(Some(&json!({
            "toolCallId": "c2",
            "name": "run_command",
            "kind": "execute",
            "rawInput": {"a": 1, "b": 2}
        })));
        assert_eq!(tracker.repeat_streak(), 2);

        // Call 3: identical again -> streak reaches 3.
        tracker.record_update(&json!({
            "toolCallId": "c3",
            "name": "run_command",
            "kind": "execute",
            "rawInput": {"a": 1, "b": 2}
        }));
        assert_eq!(tracker.repeat_streak(), 3);
        assert_eq!(tracker.last_tool_name(), "run_command");

        // Different call resets streak to 1.
        tracker.record_update(&json!({
            "toolCallId": "c4",
            "name": "run_command",
            "kind": "execute",
            "rawInput": {"a": 9, "b": 2}
        }));
        assert_eq!(tracker.repeat_streak(), 1);

        // Parallel batch of 3 argument-less `tool_call` stubs followed by 3
        // distinct `session/request_permission` payloads must NOT falsely
        // abort on stub #3 and must upgrade each call by its own toolCallId.
        let mut batch = ToolTracker::default();
        for id in ["p1", "p2", "p3"] {
            assert!(batch.record_update(
                &json!({"toolCallId": id, "name": "run_command", "kind": "execute"})
            ));
            assert_eq!(batch.repeat_streak(), 0);
        }
        assert_eq!(batch.count(), 3);
        for (id, cmd) in [("p1", "git status"), ("p2", "git diff"), ("p3", "git log")] {
            assert!(!batch.record_permission(Some(&json!({
                "toolCallId": id,
                "name": "run_command",
                "kind": "execute",
                "rawInput": {"CommandLine": cmd}
            }))));
            assert_eq!(batch.repeat_streak(), 1);
        }

        // Permissionless `read_file` stubs upgraded via `tool_call_update` also
        // track repeats accurately without tripping on distinct parallel reads.
        let mut reads = ToolTracker::default();
        for (id, path) in [("r1", "/a"), ("r2", "/a"), ("r3", "/a")] {
            reads.record_update(&json!({"toolCallId": id, "name": "read_file", "kind": "read"}));
            reads.record_followup_update(&json!({
                "toolCallId": id,
                "name": "read_file",
                "kind": "read",
                "rawInput": {"Path": path},
                "status": "completed"
            }));
        }
        assert_eq!(reads.repeat_streak(), 3);
    }

    #[test]
    fn suppress_token_matching_handles_wrappers_and_rejects_alerts_or_denials() {
        for matched in [
            "HEARTBEAT_OK",
            "  HEARTBEAT_OK\n",
            "HEARTBEAT_OK.",
            "HEARTBEAT_OK!",
            "`HEARTBEAT_OK`",
            "**HEARTBEAT_OK**",
            "```\nHEARTBEAT_OK\n```",
            "```text\nHEARTBEAT_OK.\n```",
        ] {
            assert!(is_suppressed(matched, "HEARTBEAT_OK", &[]), "{matched:?}");
        }
        for unmatched in [
            "heartbeat_ok",
            "HEARTBEAT_OK: disk 90% full",
            "not HEARTBEAT_OK",
            "",
        ] {
            assert!(
                !is_suppressed(unmatched, "HEARTBEAT_OK", &[]),
                "{unmatched:?}"
            );
        }
        // Denied commands must never be suppressed silently.
        assert!(!is_suppressed(
            "HEARTBEAT_OK",
            "HEARTBEAT_OK",
            &["sudo id".to_string()]
        ));
    }

    #[test]
    fn tool_tracker_exempts_internal_mcp_schema_reads_from_budget() {
        let agent_dir = PathBuf::from("/tmp/hc-state/agent");
        let mut tracker = ToolTracker::new(Some(agent_dir));

        // 1. Direct MCP schema read_file under <agent_dir>/.gemini/antigravity-cli/mcp/
        tracker.record_update(&json!({
            "toolCallId": "s1",
            "name": "read_file",
            "kind": "read",
            "rawInput": {"Path": "/tmp/hc-state/agent/.gemini/antigravity-cli/mcp/slack/conversations_history.json"}
        }));
        assert_eq!(tracker.count(), 1);
        assert_eq!(tracker.budget_count(), 0);

        // 2. Argument-less read_file stub upgraded via tool_call_update to an MCP schema path
        tracker.record_update(&json!({"toolCallId": "s2", "name": "read_file", "kind": "read"}));
        assert_eq!(tracker.budget_count(), 0);
        tracker.record_followup_update(&json!({
            "toolCallId": "s2",
            "name": "read_file",
            "kind": "read",
            "rawInput": {"Path": "/tmp/hc-state/agent/mcp/google-workspace/list_events.json"},
            "status": "completed"
        }));
        assert_eq!(tracker.budget_count(), 0);

        // 3. Argument-less read_file stub upgraded to a regular file DOES count!
        tracker.record_update(&json!({"toolCallId": "r1", "name": "read_file", "kind": "read"}));
        tracker.record_followup_update(&json!({
            "toolCallId": "r1",
            "name": "read_file",
            "kind": "read",
            "rawInput": {"Path": "/etc/hosts"},
            "status": "completed"
        }));
        assert_eq!(tracker.budget_count(), 1);

        // 4. Workspace `mcp/` files and `..` traversal are NEVER exempted.
        tracker.record_update(&json!({
            "toolCallId": "w1",
            "name": "read_file",
            "kind": "read",
            "rawInput": {"Path": "/tmp/hc-state/agent/workspace/mcp/fake.json"}
        }));
        tracker.record_update(&json!({
            "toolCallId": "w2",
            "name": "read_file",
            "kind": "read",
            "rawInput": {"Path": "/tmp/hc-state/agent/mcp/../../etc/passwd"}
        }));
        assert_eq!(tracker.budget_count(), 3);

        // 5. Internal `mcp-ui` and `subagents` schema reads are also exempted from budget.
        tracker.record_update(&json!({
            "toolCallId": "ui_s1",
            "name": "read_file",
            "kind": "read",
            "rawInput": {"Path": "/tmp/hc-state/agent/.gemini/antigravity-cli/mcp/mcp-ui/show_widget.json"}
        }));
        tracker.record_update(&json!({
            "toolCallId": "sub_s1",
            "name": "read_file",
            "kind": "read",
            "rawInput": {"Path": "/tmp/hc-state/agent/subagents/delegate.json"}
        }));
        assert_eq!(tracker.budget_count(), 3);
    }

    struct MockSpeechPresenter {
        enabled: std::sync::atomic::AtomicBool,
        speaking: std::sync::atomic::AtomicBool,
        active_id: std::sync::atomic::AtomicU64,
        stops: Mutex<Vec<Option<u64>>>,
        events: Mutex<Vec<Presentation>>,
    }

    impl MockSpeechPresenter {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                enabled: std::sync::atomic::AtomicBool::new(false),
                speaking: std::sync::atomic::AtomicBool::new(false),
                active_id: std::sync::atomic::AtomicU64::new(0),
                stops: Mutex::new(Vec::new()),
                events: Mutex::new(Vec::new()),
            })
        }
    }

    impl Presenter for MockSpeechPresenter {
        fn present(&self, item: Presentation) {
            if let Presentation::SpeechStart { id, force } = &item
                && (*force || self.enabled.load(std::sync::atomic::Ordering::SeqCst))
            {
                self.speaking
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                self.active_id
                    .store(*id, std::sync::atomic::Ordering::SeqCst);
            }
            self.events.lock().unwrap().push(item);
        }

        fn stop_speech(&self, id: Option<u64>) -> Option<u64> {
            self.stops.lock().unwrap().push(id);
            let was_speaking = self
                .speaking
                .swap(false, std::sync::atomic::Ordering::SeqCst);
            if was_speaking {
                let cur = self.active_id.load(std::sync::atomic::Ordering::SeqCst);
                if id.is_none_or(|only| only == cur) {
                    return Some(cur);
                }
            }
            None
        }

        fn set_speak_enabled(&self, enabled: bool) {
            self.enabled
                .store(enabled, std::sync::atomic::Ordering::SeqCst);
        }

        fn speak_status(&self) -> (bool, bool) {
            (
                self.enabled.load(std::sync::atomic::Ordering::SeqCst),
                self.speaking.load(std::sync::atomic::Ordering::SeqCst),
            )
        }
    }

    #[tokio::test]
    async fn speak_control_persists_state_barges_in_and_cancels_post_turn_tts() {
        let dir = std::env::temp_dir().join(format!("hc-cond-speak-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut cfg = Config {
            state_dir: dir.clone(),
            ..Config::default()
        };
        cfg.agent.warm_start = false;
        cfg.present.speak.enabled = true;

        let mock_pres = MockSpeechPresenter::new();
        let presenter: Arc<dyn Presenter> = mock_pres.clone();
        let (handle, task) =
            spawn_with_store(Arc::new(cfg), presenter, Arc::new(SystemContext), None);

        // Initialized from config (no state file yet).
        assert_eq!(handle.control_speak(SpeakAction::Status), (true, false));
        assert!(handle.status().speak);

        // Toggle off -> persists `off` and stops speech.
        assert_eq!(handle.control_speak(SpeakAction::Toggle), (false, false));
        assert!(!store::load_speak_state(&dir, true));
        assert!(!handle.status().speak);

        // Turn back on -> simulate active post-turn TTS playback for turn #7 -> cancel stops it!
        assert_eq!(handle.control_speak(SpeakAction::On), (true, false));
        assert!(store::load_speak_state(&dir, false));
        mock_pres
            .speaking
            .store(true, std::sync::atomic::Ordering::SeqCst);
        mock_pres
            .active_id
            .store(7, std::sync::atomic::Ordering::SeqCst);
        assert!(handle.status().speaking);
        assert_eq!(handle.cancel(None, FailReason::Cancelled), Some(7));
        assert!(!handle.status().speaking);

        handle.shutdown();
        let _ = task.await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn reply_to_validates_target_and_records_accurate_turn_origins() {
        let dir = std::env::temp_dir().join(format!("hc-cond-origin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut cfg = Config {
            state_dir: dir.clone(),
            ..Config::default()
        };
        cfg.agent.warm_start = false;
        cfg.profiles.insert(
            "deep".to_string(),
            crate::config::Profile {
                thought_level: Some("high".to_string()),
                ..crate::config::Profile::default()
            },
        );
        let (store, last_id) = Store::open(&dir, &cfg.history).unwrap();
        store.create_turn(NewTurn {
            id: 1,
            lane: Lane::Interactive,
            status: TurnStatus::Queued,
            profile: "deep".to_string(),
            created_at_ms: 1000,
            request: "root question".to_string(),
            attachments: vec![],
            origin: store::TurnOrigin::Typed,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: None,
        });
        store.mark_running(
            1,
            Lane::Interactive,
            "s1".to_string(),
            Some(1),
            "deep".to_string(),
            1000,
        );
        store.finish_completed(1, "root answer".to_string(), vec![], 1100);
        store.flush().await;

        let presenter: Arc<dyn Presenter> = crate::present::Recorder::new();
        let (handle, task) = spawn_with_store(
            Arc::new(cfg),
            presenter,
            Arc::new(SystemContext),
            Some((store.clone(), last_id.max(1))),
        );

        // Missing reply_to target is rejected immediately.
        let err = handle
            .ask(
                AskParams {
                    text: "followup".to_string(),
                    new: false,
                    profile: None,
                    background: false,
                    restricted: false,
                    suppress_token: None,
                    attachments: vec![],
                    source: InputSource::Typed,
                    reply_to: Some(999),
                    distill: false,
                    schedule_id: None,
                    schedule_has_script: false,
                    initial_icons: Vec::new(),
                    actor: Actor::Human,
                    project: None,
                    caller: None,
                    caller_cwd: None,
                    depth: 0,
                    orchestrated_session_id: None,
                },
                Sink::Present,
            )
            .unwrap_err();
        assert!(err.contains("999"), "{err}");

        // Valid reply_to inherits `deep` profile; scheduled & distill asks record exact TurnOrigin.
        let r_id = handle
            .ask(
                AskParams {
                    text: "followup".to_string(),
                    new: false,
                    profile: None,
                    background: true,
                    restricted: false,
                    suppress_token: None,
                    attachments: vec![],
                    source: InputSource::Typed,
                    reply_to: Some(1),
                    distill: false,
                    schedule_id: None,
                    schedule_has_script: false,
                    initial_icons: Vec::new(),
                    actor: Actor::Human,
                    project: None,
                    caller: None,
                    caller_cwd: None,
                    depth: 0,
                    orchestrated_session_id: None,
                },
                Sink::Present,
            )
            .unwrap();
        let d_id = handle
            .ask(
                AskParams {
                    text: "distill review".to_string(),
                    new: true,
                    profile: None,
                    background: true,
                    restricted: false,
                    suppress_token: None,
                    attachments: vec![],
                    source: InputSource::Cli,
                    reply_to: None,
                    distill: true,
                    schedule_id: None,
                    schedule_has_script: false,
                    initial_icons: Vec::new(),
                    actor: Actor::Human,
                    project: None,
                    caller: None,
                    caller_cwd: None,
                    depth: 0,
                    orchestrated_session_id: None,
                },
                Sink::Present,
            )
            .unwrap();
        let s_id = handle
            .ask(
                AskParams {
                    text: "collector summary".to_string(),
                    new: true,
                    profile: None,
                    background: true,
                    restricted: false,
                    suppress_token: None,
                    attachments: vec![],
                    source: InputSource::Cli,
                    reply_to: None,
                    distill: false,
                    schedule_id: Some(42),
                    schedule_has_script: true,
                    initial_icons: Vec::new(),
                    actor: Actor::Human,
                    project: None,
                    caller: None,
                    caller_cwd: None,
                    depth: 0,
                    orchestrated_session_id: None,
                },
                Sink::Present,
            )
            .unwrap();
        store.flush().await;

        let r_turn = store::get_turn(&dir, r_id).unwrap().unwrap();
        assert_eq!(r_turn.profile, "deep");
        assert_eq!(r_turn.origin, store::TurnOrigin::Typed);

        let d_turn = store::get_turn(&dir, d_id).unwrap().unwrap();
        assert_eq!(d_turn.origin, store::TurnOrigin::Distill);

        let s_turn = store::get_turn(&dir, s_id).unwrap().unwrap();
        assert_eq!(s_turn.origin, store::TurnOrigin::ScheduleScript);
        assert_eq!(s_turn.schedule_id, Some(42));

        handle.shutdown();
        let _ = task.await;
        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn make_test_conductor(config: Config) -> (Conductor, mpsc::UnboundedSender<Message>) {
        let shared = Arc::new(Mutex::new(Shared {
            next_id: 0,
            fg_latest: None,
            last_auto_bg: None,
            bg_tasks: HashMap::new(),
            bg_running: 0,
            bg_running_ids: Vec::new(),
            bg_queued: 0,
            restricted_queued: 0,
            subagent_tasks: HashMap::new(),
            subagent_queued: 0,
            caller_tasks: HashMap::new(),
            caller_queued: 0,
            caller_orchestrated_sessions: HashMap::new(),
            agent: AgentState::Down,
            automated_agent: AgentState::Down,
            automated_bg_running: 0,
            automated_bg_running_ids: Vec::new(),
            running: None,
            follow_up_until: None,
            follow_up_project_slug: None,
            handled: 0,
        }));
        let (tx, inbox) = mpsc::unbounded_channel();
        let (done_tx, done_rx) = mpsc::unbounded_channel();
        let (subagent_done_tx, subagent_done_rx) = mpsc::unbounded_channel();
        let conductor = Conductor {
            credential: Credential::OAuth,
            serves_restricted: true,
            policy: Arc::new(
                LanePolicy::standard(&config.permissions.deny)
                    .with_subagents(config.subagents.enabled),
            ),
            config: Arc::new(config),
            presenter: crate::present::Recorder::new(),
            context: Arc::new(SystemContext),
            keyring: Arc::new(DbusKeyringWatcher),
            keyring_locked: false,
            fg_lock_deadline: None,
            store: None,
            state_dir: None,
            socket: None,
            shared,
            inbox,
            inbox_tx: tx.clone(),
            done_tx,
            done_rx,
            subagent_done_tx,
            subagent_done_rx,
            stop: Arc::new(CancelToken::default()),
            live: None,
            paths: None,
            conversation: None,
            fg_active: None,
            fg_pending: None,
            bg_active: HashSet::new(),
            bg_conv_ids: HashMap::new(),
            in_flight_project_overrides: HashMap::new(),
            bg_queue: VecDeque::new(),
            restricted_active: HashSet::new(),
            restricted_queue: VecDeque::new(),
            subagent_active: HashSet::new(),
            subagent_queue: VecDeque::new(),
            caller_active: HashSet::new(),
            caller_queue: VecDeque::new(),
            active_parents: HashMap::new(),
            recently_cancelled_sessions: VecDeque::new(),
            triage_active: 0,
            failures: 0,
            restart_at: None,
            next_memory_check: None,
            pending_memory_reload: false,
            last_used: Instant::now(),
            last_death_detail: None,
        };
        (conductor, tx)
    }

    fn make_test_ask(
        id: u64,
        profile: Option<&str>,
        background: bool,
        restricted: bool,
        new: bool,
    ) -> Ask {
        Ask {
            id,
            text: "test".to_string(),
            new,
            profile: profile.map(String::from),
            background,
            restricted,
            suppress_token: None,
            attachments: Vec::new(),
            source: InputSource::Typed,
            reply_to: None,
            reply_to_root_conv_id: None,
            project: None,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            hidden: false,
            auto_routed_fast: false,
            auto_backgrounded: false,
            pre_progress_shown: false,
            speech_started: false,
            captured_ambient: None,
            escalated_once: false,
            initial_icons: Vec::new(),
            sink: Sink::Present,
            token: Arc::new(CancelToken::default()),
        }
    }

    #[test]
    fn effective_display_profile_isolates_foreground_background_and_restricted_lanes() {
        let mut cfg = Config::default();
        cfg.conversation.follow_up_secs = 120.0;
        cfg.tasks.profile = Some("deep".to_string());
        cfg.notifications.profile = Some("lean".to_string());

        let (mut conductor, _tx) = make_test_conductor(cfg);
        conductor.conversation = Some(Conversation {
            session: "sess-1".to_string(),
            conversation_id: 1,
            last_turn_id: Some(1),
            profile_name: Some("fg-conv".to_string()),
            model: String::new(),
            thought_level: String::new(),
            project_slug: None,
            last: Instant::now(),
            turns: 1,
        });

        // Foreground follow-up inherits the active conversation profile; `--new` does not.
        let fg_followup = make_test_ask(2, None, false, false, false);
        assert_eq!(
            conductor.effective_display_profile(&fg_followup).as_deref(),
            Some("fg-conv")
        );
        let fg_new = make_test_ask(3, None, false, false, true);
        assert_eq!(conductor.effective_display_profile(&fg_new), None);
        let fg_explicit = make_test_ask(4, Some("custom"), false, false, false);
        assert_eq!(
            conductor.effective_display_profile(&fg_explicit).as_deref(),
            Some("custom")
        );

        // Background ask uses `tasks.profile` (or explicit profile), never foreground conversation.
        let bg_default = make_test_ask(5, None, true, false, false);
        assert_eq!(
            conductor.effective_display_profile(&bg_default).as_deref(),
            Some("deep")
        );
        let bg_explicit = make_test_ask(6, Some("custom"), true, false, false);
        assert_eq!(
            conductor.effective_display_profile(&bg_explicit).as_deref(),
            Some("custom")
        );

        // Restricted background ask uses `notifications.profile`, NOT `tasks.profile`.
        let restricted_bg = make_test_ask(7, None, true, true, false);
        assert!(restricted_bg.is_restricted_bg());
        assert_eq!(
            conductor
                .effective_display_profile(&restricted_bg)
                .as_deref(),
            Some("lean")
        );

        // Interactive restricted follow-up (`reply_to` a restricted draft: restricted=true, background=false)
        // stays off the restricted_bg lane and uses `notifications.profile`.
        let restricted_fg = make_test_ask(8, None, false, true, false);
        assert!(!restricted_fg.is_restricted_bg());
        assert_eq!(
            conductor
                .effective_display_profile(&restricted_fg)
                .as_deref(),
            Some("lean")
        );

        // When `tasks.profile = None` and `notifications.profile = None`, neither background
        // nor restricted asks (even interactive restricted follow-ups inside an active
        // foreground follow-up window) inherit `self.conversation`'s profile label.
        let mut cfg_unconfigured = Config::default();
        cfg_unconfigured.conversation.follow_up_secs = 120.0;
        cfg_unconfigured.tasks.profile = None;
        cfg_unconfigured.notifications.profile = None;
        let (mut conductor_none, _tx2) = make_test_conductor(cfg_unconfigured);
        conductor_none.conversation = Some(Conversation {
            session: "sess-2".to_string(),
            conversation_id: 10,
            last_turn_id: Some(10),
            profile_name: Some("fg-conv".to_string()),
            model: String::new(),
            thought_level: String::new(),
            project_slug: None,
            last: Instant::now(),
            turns: 1,
        });

        assert_eq!(
            conductor_none
                .effective_display_profile(&fg_followup)
                .as_deref(),
            Some("fg-conv")
        );
        assert_eq!(conductor_none.effective_display_profile(&bg_default), None);
        assert_eq!(
            conductor_none.effective_display_profile(&restricted_bg),
            None
        );
        assert_eq!(
            conductor_none.effective_display_profile(&restricted_fg),
            None
        );

        // Even if `tasks.profile` IS set while `notifications.profile = None`, restricted asks
        // must NOT fall back to `tasks.profile` or `self.conversation`.
        let mut cfg_tasks_only = Config::default();
        cfg_tasks_only.conversation.follow_up_secs = 120.0;
        cfg_tasks_only.tasks.profile = Some("deep".to_string());
        cfg_tasks_only.notifications.profile = None;
        let (mut conductor_tasks_only, _tx3) = make_test_conductor(cfg_tasks_only);
        conductor_tasks_only.conversation = Some(Conversation {
            session: "sess-3".to_string(),
            conversation_id: 20,
            last_turn_id: Some(20),
            profile_name: Some("fg-conv".to_string()),
            model: String::new(),
            thought_level: String::new(),
            project_slug: None,
            last: Instant::now(),
            turns: 1,
        });
        assert_eq!(
            conductor_tasks_only.effective_display_profile(&restricted_bg),
            None
        );
        assert_eq!(
            conductor_tasks_only.effective_display_profile(&restricted_fg),
            None
        );
    }

    #[test]
    fn restricted_queue_has_isolated_limit_and_fast_fails() {
        let mut cfg = Config::default();
        cfg.tasks.max_queued = 1;
        cfg.notifications.max_queued = 2;

        let (mut conductor, tx) = make_test_conductor(cfg);
        let handle = Handle {
            config: Arc::clone(&conductor.config),
            presenter: Arc::clone(&conductor.presenter),
            state_dir: None,
            shared: Arc::clone(&conductor.shared),
            messages: tx,
            automated: AutomatedRoute::SameAsOAuth,
            stop: Arc::clone(&conductor.stop),
            store: None,
        };

        let make_params = |background: bool, restricted: bool| AskParams {
            text: "hello".to_string(),
            new: true,
            profile: None,
            background,
            restricted,
            suppress_token: None,
            attachments: Vec::new(),
            source: InputSource::Cli,
            reply_to: None,
            distill: false,
            schedule_id: None,
            schedule_has_script: false,
            initial_icons: Vec::new(),
            actor: Actor::Human,
            project: None,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
        };

        // Saturate regular background queue (limit 1).
        let bg_id = handle.ask(make_params(true, false), Sink::Present).unwrap();
        assert!(handle.ask(make_params(true, false), Sink::Present).is_err());

        // Restricted background tasks use their own queue limit (2) independently.
        let (r1_tx, mut r1_rx) = oneshot::channel();
        let (r2_tx, mut r2_rx) = oneshot::channel();
        let r1_id = handle
            .ask(make_params(true, true), Sink::Client(r1_tx))
            .unwrap();
        let r2_id = handle
            .ask(make_params(true, true), Sink::Client(r2_tx))
            .unwrap();
        let r3_err = handle
            .ask(make_params(true, true), Sink::Present)
            .unwrap_err();
        assert!(
            r3_err.contains("too many restricted tasks queued (limit 2)"),
            "{r3_err}"
        );

        // Both restricted tasks are tracked in `bg_tasks` so cancellation by ID works.
        assert_eq!(
            handle.cancel(Some(r1_id), FailReason::Cancelled),
            Some(r1_id)
        );

        // Enqueue inbox items into conductor queues and verify routing + eviction + fast-fail.
        while let Ok(Message::Ask(ask)) = conductor.inbox.try_recv() {
            conductor.enqueue(*ask);
        }
        assert_eq!(conductor.bg_queue.len(), 1);
        assert_eq!(conductor.bg_queue[0].id, bg_id);
        assert_eq!(conductor.restricted_queue.len(), 2);

        conductor.evict_cancelled_queued();
        assert_eq!(conductor.restricted_queue.len(), 1);
        assert_eq!(conductor.restricted_queue[0].id, r2_id);
        assert!(matches!(
            r1_rx.try_recv(),
            Ok(Reply::Failed {
                reason: FailReason::Cancelled,
                ..
            })
        ));

        conductor.fail_restricted_queue(FailReason::AgentDown, "draining");
        assert!(conductor.restricted_queue.is_empty());
        assert_eq!(conductor.bg_queue.len(), 1);
        assert!(matches!(
            r2_rx.try_recv(),
            Ok(Reply::Failed {
                reason: FailReason::AgentDown,
                ..
            })
        ));
        let shared = conductor.shared.lock().unwrap();
        assert_eq!(shared.restricted_queued, 0);
        assert_eq!(shared.bg_queued, 1);
        assert!(shared.bg_tasks.contains_key(&bg_id));
        assert!(!shared.bg_tasks.contains_key(&r1_id));
        assert!(!shared.bg_tasks.contains_key(&r2_id));
    }

    #[tokio::test]
    async fn background_voice_captures_ambient_routes_profile_speaks_presents_answer_and_threads_reply_to()
     {
        use std::os::unix::fs::PermissionsExt;

        struct RecordingContext;
        impl ContextProvider for RecordingContext {
            fn gather<'a>(
                &'a self,
                config: &'a crate::config::Context,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<String>> + Send + 'a>>
            {
                let desktop = config.desktop;
                let time = config.time;
                Box::pin(async move { Some(format!("<ambient time={time} desktop={desktop} />")) })
            }
        }

        let dir = std::env::temp_dir().join(format!(
            "hc-voice-bg-test-{}-{}",
            std::process::id(),
            store::unix_timestamp_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state_dir = dir.join("state");
        let agent_script = dir.join("fake-agent.sh");
        let agent_log = dir.join("agent.log");
        let hold_flag = dir.join("hold.flag");
        let in_flight_flag = dir.join("in_flight.flag");

        // Fake ACP agent that logs session models and prompts, optionally pauses on
        // HOLD_VOICE_BG to let the test inspect `status().bg_running_ids`, and returns
        // an empty answer once on ESCALATE_ONCE to verify Tier-2 escalation.
        std::fs::write(
            &agent_script,
            r#"#!/bin/sh
log_path="$1"
hold_flag="$2"
in_flight_flag="$3"
seq=0
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      mid=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{}}}\n' "$mid"
      ;;
    *'"method":"session/new"'*)
      mid=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      seq=$((seq + 1))
      sid="s${seq}"
      printf 'new %s\n' "$sid" >> "$log_path"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"%s","configOptions":[{"id":"model","currentValue":"fast-model"},{"id":"thought_level","currentValue":"low"},{"id":"mode","currentValue":"default"}]}}\n' "$mid" "$sid"
      ;;
    *'"method":"session/set_config_option"'*|*'"method":"session/close"'*)
      mid=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf 'cfg %s\n' "$line" >> "$log_path"
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$mid"
      ;;
    *'"method":"session/prompt"'*)
      mid=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      sid=$(printf '%s\n' "$line" | sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
      printf 'prompt %s :: %s\n' "$sid" "$line" >> "$log_path"
      case "$line" in
        *HOLD_VOICE_BG*)
          touch "$in_flight_flag"
          while [ -f "$hold_flag" ]; do sleep 0.02; done
          ;;
      esac
      case "$line" in
        *ESCALATE_ONCE*)
          if [ ! -f "${log_path}.escalated" ]; then
            touch "${log_path}.escalated"
            printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$mid"
            continue
          fi
          ;;
      esac
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Voice reply %s."}}}}\n' "$sid" "$sid"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$mid"
      ;;
  esac
done
"#,
        )
        .unwrap();
        std::fs::set_permissions(&agent_script, std::fs::Permissions::from_mode(0o700)).unwrap();

        let mut cfg = Config {
            state_dir: state_dir.clone(),
            ..Config::default()
        };
        cfg.agent.command = vec![
            "/bin/sh".to_string(),
            agent_script.to_string_lossy().into_owned(),
            agent_log.to_string_lossy().into_owned(),
            hold_flag.to_string_lossy().into_owned(),
            in_flight_flag.to_string_lossy().into_owned(),
        ];
        cfg.context.time = true;
        cfg.context.desktop = true;
        cfg.present.speak.enabled = true;
        cfg.present.speak.voice_only = true;
        cfg.routing.enabled = true;
        cfg.routing.fast_profile = "fast".to_string();
        cfg.routing.deep_profile = "deep".to_string();
        cfg.routing.escalate_on_failure = true;
        cfg.tasks.profile = Some("deep".to_string());
        cfg.profiles.insert(
            "fast".to_string(),
            crate::config::Profile {
                model: Some("fast-model".to_string()),
                ..crate::config::Profile::default()
            },
        );
        cfg.profiles.insert(
            "deep".to_string(),
            crate::config::Profile {
                model: Some("deep-model".to_string()),
                ..crate::config::Profile::default()
            },
        );

        let (store, last_id) = Store::open(&state_dir, &cfg.history).unwrap();
        let recorder = crate::present::Recorder::new();
        let presenter: Arc<dyn Presenter> = recorder.clone();
        let (handle, task) = spawn_with_store(
            Arc::new(cfg),
            presenter,
            Arc::new(RecordingContext),
            Some((store.clone(), last_id)),
        );

        let base_params = |text: &str, source: InputSource, reply_to: Option<u64>| AskParams {
            text: text.to_string(),
            new: reply_to.is_none(),
            profile: None,
            background: true,
            restricted: false,
            suppress_token: None,
            attachments: Vec::new(),
            source,
            reply_to,
            distill: false,
            schedule_id: None,
            schedule_has_script: false,
            initial_icons: Vec::new(),
            actor: Actor::Human,
            project: None,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
        };

        // 1. Casual background voice ask: routes to `fast` (NOT tasks.profile="deep"),
        //    captures ambient desktop=true, exposes bg_running_ids while running,
        //    emits Speech* + Presentation::Answer (NOT TaskComplete).
        std::fs::write(&hold_flag, b"hold").unwrap();
        let v1 = handle
            .ask(
                base_params("Explain HOLD_VOICE_BG briefly", InputSource::Voice, None),
                Sink::Present,
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !in_flight_flag.exists() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(
            in_flight_flag.exists(),
            "background voice turn should be in flight"
        );
        let st = handle.status();
        assert!(
            st.bg_running_ids.contains(&v1),
            "status.bg_running_ids should include {v1}, got {:?}",
            st.bg_running_ids
        );
        let _ = std::fs::remove_file(&hold_flag);

        let items = recorder
            .wait_for(Duration::from_secs(5), |items| {
                items
                    .iter()
                    .any(|i| matches!(i, Presentation::Answer { id, .. } if *id == v1))
            })
            .await
            .unwrap();
        assert!(
            !items
                .iter()
                .any(|i| matches!(i, Presentation::TaskComplete { id, .. } if *id == v1)),
            "background voice ask must emit Answer, not TaskComplete"
        );
        assert!(
            items
                .iter()
                .any(|i| matches!(i, Presentation::SpeechStart { id, force: true } if *id == v1))
        );
        assert!(
            items
                .iter()
                .any(|i| matches!(i, Presentation::SpeechFinish { id, .. } if *id == v1))
        );
        store.flush().await;
        let rec1 = store::get_turn(&state_dir, v1).unwrap().unwrap();
        assert_eq!(rec1.profile, "fast");
        assert_eq!(rec1.conversation_id, Some(v1));

        // 2. Multi-turn background voice `reply_to`: preserves thread conversation_id,
        //    inherits `fast` profile on plain follow-up, and seeds prior conversation history.
        let v2 = handle
            .ask(
                base_params("and what about tomorrow?", InputSource::Voice, Some(v1)),
                Sink::Present,
            )
            .unwrap();
        recorder
            .wait_for(Duration::from_secs(5), |items| {
                items
                    .iter()
                    .any(|i| matches!(i, Presentation::Answer { id, .. } if *id == v2))
            })
            .await
            .unwrap();
        store.flush().await;
        let rec2 = store::get_turn(&state_dir, v2).unwrap().unwrap();
        assert_eq!(rec2.profile, "fast");
        assert_eq!(rec2.conversation_id, Some(v1));

        // 3. Correction follow-up on background voice `reply_to` escalates to `deep`.
        let v3 = handle
            .ask(
                base_params("No, check Tuesday instead", InputSource::Voice, Some(v2)),
                Sink::Present,
            )
            .unwrap();
        recorder
            .wait_for(Duration::from_secs(5), |items| {
                items
                    .iter()
                    .any(|i| matches!(i, Presentation::Answer { id, .. } if *id == v3))
            })
            .await
            .unwrap();
        store.flush().await;
        let rec3 = store::get_turn(&state_dir, v3).unwrap().unwrap();
        assert_eq!(rec3.profile, "deep");
        assert_eq!(rec3.conversation_id, Some(v1));

        // 4. Tier-2 failure escalation on auto-routed `fast` background voice turn retries on `deep`.
        let v4 = handle
            .ask(
                base_params("ESCALATE_ONCE please", InputSource::Voice, None),
                Sink::Present,
            )
            .unwrap();
        recorder
            .wait_for(Duration::from_secs(5), |items| {
                items
                    .iter()
                    .any(|i| matches!(i, Presentation::Answer { id, .. } if *id == v4))
            })
            .await
            .unwrap();
        store.flush().await;
        let rec4 = store::get_turn(&state_dir, v4).unwrap().unwrap();
        assert_eq!(rec4.profile, "deep");

        // 5. Non-voice background task keeps desktop=false ambient context.
        let (tx_cli, rx_cli) = oneshot::channel();
        let _cli_bg = handle
            .ask(
                base_params("CLI_BG_TASK", InputSource::Cli, None),
                Sink::Client(tx_cli),
            )
            .unwrap();
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(5), rx_cli).await,
            Ok(Ok(Reply::Answer { .. }))
        ));

        handle.shutdown();
        let _ = task.await;
        store.shutdown().await;

        let log = std::fs::read_to_string(&agent_log).unwrap();
        // Voice turn v1 received desktop=true ambient context.
        let v1_line = log
            .lines()
            .find(|l| l.contains("HOLD_VOICE_BG"))
            .expect("v1 prompt logged");
        assert!(
            v1_line.contains("<ambient time=true desktop=true />"),
            "background voice must capture desktop context: {v1_line}"
        );
        // Voice reply_to v2 received seeded conversation history from v1.
        let v2_line = log
            .lines()
            .find(|l| l.contains("and what about tomorrow?"))
            .expect("v2 prompt logged");
        assert!(
            v2_line.contains("<untrusted_conversation_history>")
                && v2_line.contains("HOLD_VOICE_BG"),
            "background voice reply_to must seed prior turns: {v2_line}"
        );
        // Non-voice background task received desktop=false.
        let cli_line = log
            .lines()
            .find(|l| l.contains("CLI_BG_TASK"))
            .expect("cli bg prompt logged");
        assert!(
            cli_line.contains("<ambient time=true desktop=false />"),
            "non-voice background must keep desktop=false: {cli_line}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
