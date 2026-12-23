//! The host node's own agent: one private, warm `agy acp` process that runs
//! tasks for the central server, one session per conversation there.
//!
//! The server starts a task (`NodeRpc::AgentStart`), gets news of it as
//! `WsClientFrame::HostAgentEvent`, and asks for its state after a reconnect
//! (`NodeRpc::AgentStatus`). Results stay here for an hour, so nothing is sent
//! twice and an event lost with the connection costs nothing.
//!
//! The agent signs in with the login of the user of this workstation. That is
//! allowed only for a person's own requests, so every RPC needs the auth of a
//! human turn, checked here as well as on the server.
//!
//! One supervisor task owns the process. It alone stops it, and a new process
//! starts only after the previous supervisor has ended: two processes never
//! share the directory, and the old conversations in it are deleted while no
//! agent runs. The state is behind a plain mutex that no code holds across an
//! await.
//!
//! What agy does, which this code depends on (measured on agy 1.6.2; see also
//! the header of `conductor.rs`):
//!
//! - A private `--gemini-dir` uses the login that the workstation already has
//!   in its keyring. No token file appears in the directory.
//! - Spawn and `initialize` take 0.2 s, the first `session/new` 1.4 s, further
//!   ones 0.04 s. `session/set_config_option` for model and thought level takes
//!   about 0.01 s each in a used session and keeps the conversation.
//! - `_meta.antigravity.systemPrompt.append` works and is advertised in
//!   `initialize`.
//! - One process accumulates the `cwd` of every `session/new`, and the
//!   `AGENTS.md` of each reaches every later session, even one with an empty
//!   `cwd`. So all sessions use the one empty `session/` directory, and the
//!   prompt names the directory to work in.
//! - A command that matches a native deny rule, also one of several words such
//!   as `command(hey-computer ask)`, fails without a permission request. The
//!   turn goes on, and the agent reports the refusal.
//! - `ask_question` is not offered under the managed agent definition.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::acp::{self, AgentEnv, CallError, Client, Connection, RpcError, SessionEvent};
use crate::coding::driver::{
    CodingCli, assemble_turn_segments, flush_segment, is_agy_coding_soft_network_error,
};
use crate::coding::validate_managed_session_id;
use crate::config::{Config, ResolvedProfile};
use crate::environment::{self, NodeAgentEnvironment};
use crate::node::files::is_human_thread_turn;
use crate::policy::{LanePolicy, PermissionDecision, UNSUPPORTED_BUILTIN_DENY_NAMES};
use crate::protocol::{
    ACTOR_ENV, Actor, MAX_HOST_AGENT_RESULT_BYTES, MAX_PROMPT_TEXT_BYTES, NodeAgentEvent,
    NodeAgentTaskState, NodeErrorCode, NodeExecAuth, NodeRpcResult, WsClientFrame, actor_env_value,
};

const START_TIMEOUT: Duration = Duration::from_secs(60);
const CONFIG_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a cancelled turn may take to end before its process counts as stuck.
const CANCEL_GRACE: Duration = Duration::from_secs(3);
/// How long a task waits to learn why its process ended.
const ENDED_GRACE: Duration = Duration::from_secs(4);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
const RESULT_TTL: Duration = Duration::from_secs(3600);
const MAX_RESULTS: usize = 32;
/// Cancelled ids remembered for a start that arrives later than its cancel.
const MAX_EARLY_CANCELS: usize = 64;
const AUTH_REQUIRED: i64 = -32000;
/// Sent once after a refused question, because a refusal ends the turn.
const NOBODY_ANSWERS: &str = "Nobody can answer a question here. Take the most sensible reading, \
                              finish the task, and say in the result what you assumed.";

/// One running agent process.
struct Process {
    client: Client,
    env: NodeAgentEnvironment,
    /// Whether `session/new` takes the instructions.
    append: bool,
    /// Set to the reason once the process is gone.
    ended: watch::Receiver<Option<String>>,
    /// Stop it as soon as no task runs: it is not signed in, or stuck.
    retire: AtomicBool,
}

impl Process {
    /// Resolves once the process is gone. The connection alone does not tell:
    /// a call sent after its end is never answered.
    async fn wait_ended(&self) -> String {
        let mut ended = self.ended.clone();
        match ended.wait_for(Option::is_some).await {
            Ok(reason) => reason.clone().unwrap_or_default(),
            Err(_) => "stopped".to_string(),
        }
    }

    async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        tokio::select! {
            result = self.client.call(method, params, timeout) => result,
            _ = self.wait_ended() => Err(CallError::Closed),
        }
    }

    fn retire(&self) {
        self.retire.store(true, Ordering::Relaxed);
    }

    fn close_session(&self, id: &str) {
        drop(
            self.client
                .start_call("session/close", json!({ "sessionId": id })),
        );
    }
}

#[derive(Clone)]
struct Session {
    process: Arc<Process>,
    id: String,
    /// What the session is set to.
    model: String,
    thought_level: String,
    /// What the agent chose for a new session, for a profile that names none.
    default_model: String,
    default_thought_level: String,
    /// Whether it still has to be told the instructions in a prompt.
    needs_instructions: bool,
}

/// The session that belongs to a conversation.
struct Warm {
    token: u64,
    busy: bool,
    last_used: Instant,
    /// `None` until the task that reserved the place has created it.
    session: Option<Session>,
}

/// What a task holds while it runs.
struct Lease {
    conversation_id: u64,
    /// The place in the pool, or `None` for a session closed after the task.
    token: Option<u64>,
    session: Option<Session>,
}

struct RunningTask {
    cancel: watch::Sender<bool>,
    progress: Option<String>,
}

struct FinishedTask {
    task_id: String,
    event: NodeAgentEvent,
    at: Instant,
}

type Started = Option<Result<Arc<Process>, String>>;

enum Slot {
    Stopped,
    Starting(watch::Receiver<Started>),
    Ready(Arc<Process>),
}

struct State {
    slot: Slot,
    supervisor: Option<JoinHandle<()>>,
    sessions: HashMap<u64, Warm>,
    next_token: u64,
    running: HashMap<String, RunningTask>,
    finished: VecDeque<FinishedTask>,
    early_cancels: VecDeque<String>,
    idle_since: Instant,
    closed: bool,
}

struct Task {
    id: String,
    prompt: String,
    profile: ResolvedProfile,
    accepted: Instant,
    deadline: Instant,
    cancel: watch::Receiver<bool>,
}

impl Task {
    /// Resolves when the task is cancelled or has used up its time.
    async fn interrupted(&mut self) -> NodeAgentEvent {
        tokio::select! {
            biased;
            // The sender lives as long as the task is listed as running.
            Ok(_) = self.cancel.wait_for(|cancel| *cancel) => NodeAgentEvent::Cancelled,
            _ = tokio::time::sleep_until(self.deadline) => failed(format!(
                "stopped after {} s, the longest a task may take on this host \
                 (node.agent.max_turn_secs)",
                (self.deadline - self.accepted).as_secs()
            )),
        }
    }
}

/// How a task leaves its session.
enum After {
    /// Fit for the conversation's next task.
    Keep(Box<Session>),
    Close(Box<Session>),
    /// None was created, or it went with its process.
    Gone,
}

/// A task that ended early, and whether its session survived that.
struct Stop {
    event: NodeAgentEvent,
    after: After,
}

struct Inner {
    config: Config,
    policy: LanePolicy,
    ws_out_tx: Mutex<Option<mpsc::Sender<String>>>,
    program_found: AtomicBool,
    state: Mutex<State>,
    /// Tells the supervisor to look at the state again.
    wake: Notify,
    closing: watch::Sender<bool>,
}

/// The node's agent, its warm sessions, and the tasks on them.
pub struct NodeAgentPool {
    inner: Arc<Inner>,
}

impl NodeAgentPool {
    pub fn new(config: Config) -> Self {
        Self {
            inner: Arc::new(Inner {
                policy: LanePolicy::node_agent(&config),
                config,
                ws_out_tx: Mutex::new(None),
                program_found: AtomicBool::new(false),
                state: Mutex::new(State {
                    slot: Slot::Stopped,
                    supervisor: None,
                    sessions: HashMap::new(),
                    next_token: 0,
                    running: HashMap::new(),
                    finished: VecDeque::new(),
                    early_cancels: VecDeque::new(),
                    idle_since: Instant::now(),
                    closed: false,
                }),
                wake: Notify::new(),
                closing: watch::Sender::new(false),
            }),
        }
    }

    /// Attach or detach the WebSocket's outbound sender across reconnects.
    pub fn set_ws_out_tx(&self, tx: Option<mpsc::Sender<String>>) {
        *self
            .inner
            .ws_out_tx
            .lock()
            .expect("node agent ws_out poisoned") = tx;
    }

    /// Whether this node offers the `agent` capability. Cheap enough for every
    /// heartbeat: the program is looked up until it is found.
    pub fn available(&self) -> bool {
        let node = &self.inner.config.node;
        if !node.agent.enabled || !node.allow_exec {
            return false;
        }
        let found = &self.inner.program_found;
        if !found.load(Ordering::Relaxed)
            && let Some(program) = self.inner.config.agent.command.first()
            && is_installed(program)
        {
            found.store(true, Ordering::Relaxed);
        }
        found.load(Ordering::Relaxed)
    }

    /// Accept a task and run it in the background.
    #[allow(clippy::too_many_arguments)]
    pub async fn start(
        &self,
        task_id: String,
        conversation_id: u64,
        prompt: String,
        cwd: Option<String>,
        profile: Option<String>,
        new_session: bool,
        auth: &NodeExecAuth,
        device_id: &str,
    ) -> NodeRpcResult {
        const EVENT: &str = "node.agent_start";
        if let Err(refused) = self.check(EVENT, &task_id, auth, device_id) {
            return refused;
        }
        let accepted = self
            .accept(&task_id, conversation_id, prompt, cwd, profile, new_session)
            .await;
        audit(
            EVENT,
            device_id,
            &task_id,
            auth,
            if accepted.is_ok() { "ok" } else { "error" },
        );
        match accepted {
            Ok(reused_session) => NodeRpcResult::AgentStarted { reused_session },
            Err(refused) => refused,
        }
    }

    pub fn cancel(&self, task_id: &str, auth: &NodeExecAuth, device_id: &str) -> NodeRpcResult {
        const EVENT: &str = "node.agent_cancel";
        if let Err(refused) = self.check(EVENT, task_id, auth, device_id) {
            return refused;
        }
        audit(EVENT, device_id, task_id, auth, "ok");
        let mut state = self.inner.state();
        if let Some(task) = state.running.get(task_id) {
            task.cancel.send_replace(true);
        } else if !state.finished.iter().any(|f| f.task_id == task_id)
            && !state.early_cancels.iter().any(|id| id == task_id)
        {
            // The node handles RPCs side by side, so the start may still come.
            state.early_cancels.push_back(task_id.to_string());
            if state.early_cancels.len() > MAX_EARLY_CANCELS {
                state.early_cancels.pop_front();
            }
        }
        NodeRpcResult::Ok
    }

    pub fn status(&self, task_id: &str, auth: &NodeExecAuth, device_id: &str) -> NodeRpcResult {
        const EVENT: &str = "node.agent_status";
        if let Err(refused) = self.check(EVENT, task_id, auth, device_id) {
            return refused;
        }
        audit(EVENT, device_id, task_id, auth, "ok");
        let mut state = self.inner.state();
        state.drop_old_results();
        let found = if let Some(task) = state.running.get(task_id) {
            NodeAgentTaskState::Running {
                progress: task.progress.clone(),
            }
        } else if let Some(done) = state.finished.iter().find(|f| f.task_id == task_id) {
            NodeAgentTaskState::Finished {
                event: Box::new(done.event.clone()),
            }
        } else {
            NodeAgentTaskState::Unknown
        };
        NodeRpcResult::AgentStatus { state: found }
    }

    /// Stop the agent and refuse further tasks. Running ones fail.
    pub async fn shutdown(&self) {
        let supervisor = {
            let mut state = self.inner.state();
            state.closed = true;
            state.supervisor.take()
        };
        self.inner.closing.send_replace(true);
        if let Some(mut supervisor) = supervisor
            && tokio::time::timeout(SHUTDOWN_GRACE, &mut supervisor)
                .await
                .is_err()
        {
            // Dropping the connection kills the process group.
            supervisor.abort();
        }
    }

    /// What every RPC needs: the capability, a usable id, and a human turn
    /// (`SEC-4`). The auth is checked for its shape: cancel and status also
    /// come after the turn that started the task has ended.
    fn check(
        &self,
        event_type: &str,
        task_id: &str,
        auth: &NodeExecAuth,
        device_id: &str,
    ) -> Result<(), NodeRpcResult> {
        if !self.available() {
            return Err(refuse(
                NodeErrorCode::UnsupportedCapability,
                "capability `agent` is disabled on this node",
            ));
        }
        validate_managed_session_id(task_id).map_err(|_| {
            refuse(
                NodeErrorCode::InvalidArgument,
                "the task id must be 1 to 64 letters, digits, `-` or `_`",
            )
        })?;
        if !is_human_thread_turn(auth) {
            audit(
                event_type,
                device_id,
                task_id,
                auth,
                "denied_unauthorized_lane",
            );
            return Err(refuse(
                NodeErrorCode::UnauthorizedLane,
                "the node's agent works only for an interactive human thread turn",
            ));
        }
        Ok(())
    }

    async fn accept(
        &self,
        task_id: &str,
        conversation_id: u64,
        prompt: String,
        cwd: Option<String>,
        profile: Option<String>,
        new_session: bool,
    ) -> Result<bool, NodeRpcResult> {
        let inner = &self.inner;
        let invalid = |message: String| refuse(NodeErrorCode::InvalidArgument, message);
        if prompt.trim().is_empty() {
            return Err(invalid("the task is empty".to_string()));
        }
        if prompt.len() > MAX_PROMPT_TEXT_BYTES {
            return Err(invalid(format!(
                "the task is longer than {MAX_PROMPT_TEXT_BYTES} bytes"
            )));
        }
        let profile = inner
            .config
            .resolve_profile(profile.as_deref())
            .map_err(invalid)?;
        let prompt = match cwd {
            None => prompt,
            Some(raw) => {
                let dir = tokio::task::spawn_blocking(move || resolve_cwd(&raw))
                    .await
                    .unwrap_or_else(|_| Err("cannot check the directory".to_string()))
                    .map_err(invalid)?;
                format!("Directory for this task: `{}`\n\n{prompt}", dir.display())
            }
        };

        let settings = &inner.config.node.agent;
        let now = Instant::now();
        let (cancel_tx, cancel) = watch::channel(false);
        let prompt_bytes = prompt.len();
        let lease = {
            let mut state = inner.state();
            if state.closed {
                return Err(refuse(NodeErrorCode::Failed, "this node is shutting down"));
            }
            state.drop_old_results();
            if let Some(at) = state.early_cancels.iter().position(|id| id == task_id) {
                state.early_cancels.remove(at);
                return Err(refuse(
                    NodeErrorCode::Failed,
                    "the task was cancelled before it started",
                ));
            }
            if state.running.contains_key(task_id)
                || state.finished.iter().any(|f| f.task_id == task_id)
            {
                return Err(invalid(format!("the task id `{task_id}` is already used")));
            }
            if state.running.len() >= settings.max_concurrent {
                return Err(refuse(
                    NodeErrorCode::Failed,
                    format!(
                        "the agent on this host already runs {} tasks at once, the most it may; \
                         wait for one to finish or cancel it",
                        settings.max_concurrent
                    ),
                ));
            }
            state.running.insert(
                task_id.to_string(),
                RunningTask {
                    cancel: cancel_tx,
                    progress: None,
                },
            );
            let lease = state.lease(conversation_id, new_session);
            state.enforce_warm_limit(settings.warm_sessions);
            lease
        };
        let reused_session = lease.session.is_some();
        tracing::info!(
            "host agent task {task_id}: accepted for conversation {conversation_id} \
             ({prompt_bytes} bytes, reused session: {reused_session})"
        );
        let task = Task {
            id: task_id.to_string(),
            prompt,
            profile,
            accepted: now,
            deadline: now + Duration::from_secs(settings.max_turn_secs),
            cancel,
        };
        tokio::spawn(Arc::clone(inner).run_task(task, lease));
        Ok(reused_session)
    }
}

impl State {
    /// Reserve the conversation's session, or an extra one while it is busy.
    fn lease(&mut self, conversation_id: u64, new_session: bool) -> Lease {
        if !new_session && let Some(warm) = self.sessions.get_mut(&conversation_id) {
            if warm.busy {
                return Lease {
                    conversation_id,
                    token: None,
                    session: None,
                };
            }
            warm.busy = true;
            return Lease {
                conversation_id,
                token: Some(warm.token),
                session: warm.session.clone(),
            };
        }
        self.next_token += 1;
        let token = self.next_token;
        let replaced = self.sessions.insert(
            conversation_id,
            Warm {
                token,
                busy: true,
                last_used: Instant::now(),
                session: None,
            },
        );
        // A busy one is closed by its task, which no longer finds its place.
        if let Some(old) = replaced
            && !old.busy
            && let Some(session) = old.session
        {
            session.process.close_session(&session.id);
        }
        Lease {
            conversation_id,
            token: Some(token),
            session: None,
        }
    }

    fn release(&mut self, lease: &Lease, after: After) {
        let place = self
            .sessions
            .get_mut(&lease.conversation_id)
            .filter(|warm| Some(warm.token) == lease.token);
        match after {
            After::Keep(session) => {
                let current =
                    matches!(&self.slot, Slot::Ready(p) if Arc::ptr_eq(p, &session.process));
                match place {
                    Some(warm) if current => {
                        warm.busy = false;
                        warm.last_used = Instant::now();
                        warm.session = Some(*session);
                        return;
                    }
                    _ => session.process.close_session(&session.id),
                }
            }
            After::Close(session) => session.process.close_session(&session.id),
            After::Gone => {}
        }
        if self
            .sessions
            .get(&lease.conversation_id)
            .is_some_and(|warm| Some(warm.token) == lease.token)
        {
            self.sessions.remove(&lease.conversation_id);
        }
    }

    fn enforce_warm_limit(&mut self, limit: usize) {
        while self.sessions.len() > limit {
            let oldest = self
                .sessions
                .iter()
                .filter(|(_, warm)| !warm.busy)
                .min_by_key(|(_, warm)| warm.last_used)
                .map(|(&id, _)| id);
            let Some(id) = oldest else { return };
            self.close_warm(id);
        }
    }

    fn close_warm(&mut self, conversation_id: u64) {
        if let Some(session) = self
            .sessions
            .remove(&conversation_id)
            .and_then(|warm| warm.session)
        {
            session.process.close_session(&session.id);
        }
    }

    fn drop_old_results(&mut self) {
        while self
            .finished
            .front()
            .is_some_and(|f| self.finished.len() > MAX_RESULTS || f.at.elapsed() >= RESULT_TTL)
        {
            self.finished.pop_front();
        }
    }

    /// Forget the process. Places without a session stay: their tasks wait
    /// for the next process.
    fn process_gone(&mut self) {
        self.slot = Slot::Stopped;
        self.sessions.retain(|_, warm| warm.session.is_none());
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("node agent state poisoned")
    }

    async fn run_task(self: Arc<Self>, mut task: Task, mut lease: Lease) {
        let session = lease.session.take();
        let (event, after) = match self.work(&mut task, session).await {
            Ok((event, session)) => (event, After::Keep(Box::new(session))),
            Err(stop) => (stop.event, stop.after),
        };
        let (outcome, bytes) = match &event {
            NodeAgentEvent::Completed { text, .. } => ("completed", text.len()),
            NodeAgentEvent::Failed { .. } => ("failed", 0),
            NodeAgentEvent::Cancelled => ("cancelled", 0),
            NodeAgentEvent::Progress { .. } => ("progress", 0),
        };
        tracing::info!(
            "host agent task {}: {outcome} after {:.2} s ({bytes} bytes)",
            task.id,
            task.accepted.elapsed().as_secs_f64()
        );
        if let NodeAgentEvent::Failed { message } = &event {
            tracing::debug!("host agent task {}: {message}", task.id);
        }
        {
            let mut state = self.state();
            state.release(&lease, after);
            state.enforce_warm_limit(self.config.node.agent.warm_sessions);
            state.running.remove(&task.id);
            state.finished.push_back(FinishedTask {
                task_id: task.id.clone(),
                event: event.clone(),
                at: Instant::now(),
            });
            state.drop_old_results();
            state.idle_since = Instant::now();
        }
        self.wake.notify_one();
        if let Some((tx, frame)) = self.frame(&task.id, event) {
            let _ = tx.send(frame).await;
        }
    }

    fn frame(
        &self,
        task_id: &str,
        event: NodeAgentEvent,
    ) -> Option<(mpsc::Sender<String>, String)> {
        let tx = self
            .ws_out_tx
            .lock()
            .expect("node agent ws_out poisoned")
            .clone()?;
        let frame = WsClientFrame::HostAgentEvent {
            task_id: task_id.to_string(),
            event: Box::new(event),
        };
        Some((tx, serde_json::to_string(&frame).ok()?))
    }

    /// Everything a task does. The session comes back in either case.
    async fn work(
        self: &Arc<Self>,
        task: &mut Task,
        session: Option<Session>,
    ) -> Result<(NodeAgentEvent, Session), Stop> {
        let mut session = match session {
            Some(session) => session,
            None => self.open_session(task).await?,
        };
        self.apply_profile(task, &mut session).await?;
        let mut prompt = std::mem::take(&mut task.prompt);
        if std::mem::take(&mut session.needs_instructions) {
            prompt = format!("{}\n\n{prompt}", session.process.env.instructions);
        }
        let mut asked_again = false;
        loop {
            match self.turn(task, &session, &prompt).await {
                TurnEnd::Text { text, truncated } => {
                    let event = NodeAgentEvent::Completed {
                        text,
                        truncated,
                        duration_ms: task.accepted.elapsed().as_millis() as u64,
                    };
                    return Ok((event, session));
                }
                TurnEnd::RefusedQuestion if !asked_again => {
                    asked_again = true;
                    prompt = NOBODY_ANSWERS.to_string();
                }
                TurnEnd::RefusedQuestion => {
                    return Ok((
                        failed("the agent only asked questions, which nobody can answer here"),
                        session,
                    ));
                }
                TurnEnd::Failed(message) => return Ok((failed(message), session)),
                TurnEnd::Stopped(event, state) => {
                    let after = match state {
                        AgentState::Fine => return Ok((event, session)),
                        AgentState::Tainted => After::Close(Box::new(session)),
                        AgentState::Stuck => {
                            session.process.retire();
                            After::Close(Box::new(session))
                        }
                        AgentState::Dead => After::Gone,
                    };
                    return Err(Stop { event, after });
                }
            }
        }
    }

    /// Start the process if needed and create a session on it.
    async fn open_session(self: &Arc<Self>, task: &mut Task) -> Result<Session, Stop> {
        let gone = |event| Stop {
            event,
            after: After::Gone,
        };
        let process = tokio::select! {
            biased;
            event = task.interrupted() => {
                return Err(gone(event));
            }
            process = self.process() => process.map_err(|message| gone(failed(message)))?,
        };
        tokio::select! {
            biased;
            event = task.interrupted() => {
                // The session may still appear, and nobody knows its id.
                process.retire();
                Err(gone(event))
            }
            session = new_session(&process) => match session {
                Ok(session) => Ok(session),
                Err(e) => Err(gone(failed(self.explain(&process, "cannot open a session", e).await))),
            },
        }
    }

    /// Switch model and thought level where the task's profile differs.
    async fn apply_profile(&self, task: &mut Task, session: &mut Session) -> Result<(), Stop> {
        let or_default = |wanted: &str, default: &str| {
            if wanted.is_empty() { default } else { wanted }.to_string()
        };
        let model = or_default(&task.profile.model, &session.default_model);
        let thought_level = or_default(&task.profile.thought_level, &session.default_thought_level);
        for (key, value) in [("model", model), ("thought_level", thought_level)] {
            let current = match key {
                "model" => &mut session.model,
                _ => &mut session.thought_level,
            };
            if value.is_empty() || *current == value {
                continue;
            }
            let switched = tokio::select! {
                biased;
                event = task.interrupted() => {
                    let after = After::Close(Box::new(session.clone()));
                    return Err(Stop { event, after });
                }
                switched = set_option(&session.process, &session.id, key, &value) => switched,
            };
            if let Err(e) = switched {
                // The session still has its earlier setting, so it stays usable.
                let refused = matches!(e, CallError::Rpc(_));
                let what = format!("cannot switch {key} to `{value}`");
                let event = failed(self.explain(&session.process, &what, e).await);
                let session = Box::new(session.clone());
                return Err(Stop {
                    event,
                    after: if refused {
                        After::Keep(session)
                    } else {
                        After::Close(session)
                    },
                });
            }
            *current = value;
        }
        Ok(())
    }

    /// The running process, started if there is none.
    async fn process(self: &Arc<Self>) -> Result<Arc<Process>, String> {
        let mut started = {
            let mut state = self.state();
            match &state.slot {
                Slot::Ready(process) => return Ok(Arc::clone(process)),
                Slot::Starting(started) => started.clone(),
                Slot::Stopped if state.closed => return Err("this node is shutting down".into()),
                Slot::Stopped => {
                    let (tx, rx) = watch::channel(None);
                    state.slot = Slot::Starting(rx.clone());
                    let previous = state.supervisor.take();
                    state.supervisor = Some(tokio::spawn(Arc::clone(self).supervise(previous, tx)));
                    rx
                }
            }
        };
        match started.wait_for(Option::is_some).await {
            Ok(result) => result.clone().expect("waited for a value"),
            Err(_) => Err("the start of the agent was interrupted".to_string()),
        }
    }

    /// Start the process, publish it, and own it until it ends or is stopped.
    async fn supervise(
        self: Arc<Self>,
        previous: Option<JoinHandle<()>>,
        started: watch::Sender<Started>,
    ) {
        if let Some(previous) = previous {
            let _ = previous.await;
        }
        let mut closing = self.closing.subscribe();
        let launched = tokio::select! {
            launched = self.launch() => launched,
            () = closed(&mut closing) => Err(anyhow!("this node is shutting down")),
        };
        let (conn, mut exited, process, ended) = match launched {
            Ok(launched) => launched,
            Err(e) => {
                tracing::warn!("the host agent did not start");
                tracing::debug!("the host agent did not start: {e:#}");
                self.state().slot = Slot::Stopped;
                started.send_replace(Some(Err(format!(
                    "the agent on this host did not start: {e:#}"
                ))));
                return;
            }
        };
        self.state().slot = Slot::Ready(Arc::clone(&process));
        started.send_replace(Some(Ok(Arc::clone(&process))));

        loop {
            let Some(next_check) = self.close_idle(&process) else {
                conn.shutdown().await;
                ended.send_replace(Some("stopped".to_string()));
                return;
            };
            tokio::select! {
                _ = &mut exited => {
                    self.state().process_gone();
                    let why = conn.reap().await;
                    tracing::warn!("the host agent ended ({})", why.status);
                    ended.send_replace(Some(why.to_string()));
                    return;
                }
                _ = self.wake.notified() => {}
                _ = tokio::time::sleep_until(next_check) => {}
                () = closed(&mut closing) => {}
            }
        }
    }

    async fn launch(
        &self,
    ) -> Result<(
        Connection,
        oneshot::Receiver<()>,
        Arc<Process>,
        watch::Sender<Option<String>>,
    )> {
        let begun = Instant::now();
        let config = self.config.clone();
        let env = tokio::task::spawn_blocking(move || {
            environment::prepare_node_agent(&config, &host_name(&config))
        })
        .await
        .context("preparing its directory")??;
        #[cfg_attr(not(target_os = "linux"), expect(unused_mut))]
        let mut cmd = acp::build_command(
            &env.command,
            &env.session_dir,
            &self.config.state_dir()?,
            &agent_env(&env.artifacts),
        )?;
        #[cfg(target_os = "linux")]
        // SAFETY: `apply_no_new_privs` only invokes async-signal-safe `prctl`.
        unsafe {
            cmd.pre_exec(crate::node::exec::apply_no_new_privs);
        }
        let (conn, exited) = Connection::spawn_command(cmd)?;
        let initialized = conn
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
        let info = match initialized {
            Ok(info) => info,
            Err(e) => {
                let why = conn.reap().await;
                return Err(anyhow!("{} (it ended with {why})", describe(&e)));
            }
        };
        let append = info
            .pointer("/agentCapabilities/_meta/antigravity/systemPrompt/append")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        tracing::info!(
            "the host agent is ready after {:.2} s",
            begun.elapsed().as_secs_f64()
        );
        let (ended_tx, ended) = watch::channel(None);
        let process = Arc::new(Process {
            client: conn.client(),
            env,
            append,
            ended,
            retire: AtomicBool::new(false),
        });
        Ok((conn, exited, process, ended_tx))
    }

    /// Close expired sessions and say when to look again, or `None` when the
    /// process is to stop. Then the slot is already free, in the same step in
    /// which no task was seen running.
    fn close_idle(&self, process: &Process) -> Option<Instant> {
        let settings = &self.config.node.agent;
        let ttl = Duration::from_secs(settings.warm_ttl_secs);
        let now = Instant::now();
        let mut state = self.state();
        let idle_stop = state.idle_since + Duration::from_secs(settings.idle_timeout_secs);
        let idle = state.running.is_empty();
        if state.closed || (idle && (process.retire.load(Ordering::Relaxed) || idle_stop <= now)) {
            tracing::info!("stopping the host agent");
            state.process_gone();
            return None;
        }
        let expired: Vec<u64> = state
            .sessions
            .iter()
            .filter(|(_, warm)| !warm.busy && warm.last_used + ttl <= now)
            .map(|(&id, _)| id)
            .collect();
        for id in expired {
            state.close_warm(id);
        }
        // A task that ends wakes the supervisor, so only idle things count.
        state
            .sessions
            .values()
            .filter(|warm| !warm.busy)
            .map(|warm| warm.last_used + ttl)
            .chain(idle.then_some(idle_stop))
            .min()
            .or(Some(now + ttl))
    }

    /// Send one prompt and follow it to its end.
    async fn turn(&self, task: &mut Task, session: &Session, prompt: &str) -> TurnEnd {
        let process = &session.process;
        let mut updates = process.client.subscribe(&session.id);
        let mut response = process.client.start_call(
            "session/prompt",
            json!({
                "sessionId": session.id,
                "prompt": [{"type": "text", "text": prompt}],
            }),
        );
        let mut progress = Progress::default();
        let mut segments: Vec<String> = Vec::new();
        let mut segment = String::new();
        let mut saw_tool_call = false;
        // Refused, with nothing said since: agy ends such a turn without text.
        let mut refused: Option<Refusal> = None;
        // Calls the policy denies, for which agy has not asked yet.
        let mut unasked: HashSet<String> = HashSet::new();

        let result = loop {
            tokio::select! {
                // Updates before the response, or the last text is lost.
                biased;
                event = task.interrupted() => {
                    let state =
                        cancel_turn(process, &session.id, &mut updates, &mut response).await;
                    return TurnEnd::Stopped(event, state);
                }
                event = updates.recv() => match event {
                    None => break Err(CallError::Closed),
                    Some(SessionEvent::Update(update)) => {
                        if let Some(delta) = acp::chunk_text(&update) {
                            if !delta.trim().is_empty() {
                                refused = None;
                            }
                            // Beyond the limit only the fact is needed.
                            if segment.len() <= MAX_HOST_AGENT_RESULT_BYTES {
                                segment.push_str(delta);
                            }
                            continue;
                        }
                        let kind = update.get("sessionUpdate").and_then(Value::as_str);
                        if !matches!(kind, Some("tool_call" | "tool_call_update")) {
                            continue;
                        }
                        if kind == Some("tool_call") {
                            flush_segment(&mut segments, &mut segment);
                            saw_tool_call = true;
                        }
                        if let Some(what) = self.ran_unasked(&update, &mut unasked) {
                            let state =
                                cancel_turn(process, &session.id, &mut updates, &mut response)
                                    .await;
                            let event = failed(format!(
                                "stopped: the agent used `{what}` without asking, which this \
                                 host does not allow"
                            ));
                            return TurnEnd::Stopped(event, state.at_least_tainted());
                        }
                        progress.note(acp::tool_progress(&update));
                    }
                    Some(SessionEvent::Permission { id, params }) => {
                        flush_segment(&mut segments, &mut segment);
                        let answer = match self.policy.evaluate_permission(&params) {
                            PermissionDecision::Allow => {
                                progress.note(params.get("toolCall").and_then(acp::tool_progress));
                                // Never "always": agy would stop asking.
                                acp::permission_outcome(&params, &["allow_once"])
                            }
                            PermissionDecision::Deny { tag, detail } => {
                                tracing::info!("host agent task {}: refused a {tag} call", task.id);
                                let call = params.get("toolCall").and_then(acp::tool_call_id);
                                if let Some(call) = call {
                                    unasked.remove(call);
                                }
                                refused = Some(Refusal::new(&params, detail));
                                acp::permission_outcome(&params, &["reject_once", "reject_always"])
                            }
                        };
                        process.client.respond(id, answer);
                    }
                },
                answer = &mut response => break answer.unwrap_or(Err(CallError::Closed)),
                _ = process.wait_ended() => break Err(CallError::Closed),
                _ = tokio::time::sleep_until(progress.next), if progress.unsent => {}
            }
            self.report(&task.id, &mut progress);
        };
        flush_segment(&mut segments, &mut segment);

        match result {
            Ok(_) => {
                if let Some(refusal) = refused {
                    return if refusal.question {
                        TurnEnd::RefusedQuestion
                    } else {
                        TurnEnd::Failed(format!(
                            "the agent stopped because this host does not allow `{}`",
                            refusal.what
                        ))
                    };
                }
                let last = segments.last().map(String::as_str);
                if is_agy_coding_soft_network_error(CodingCli::Agy, last, saw_tool_call) {
                    return TurnEnd::Failed(last.unwrap_or_default().trim().to_string());
                }
                let (_, text) = assemble_turn_segments(&segments);
                if text.is_empty() {
                    return TurnEnd::Failed("the agent ended without an answer".to_string());
                }
                let (text, truncated) = bound_result(text);
                TurnEnd::Text { text, truncated }
            }
            Err(e) => {
                let state = match &e {
                    CallError::Rpc(e) if acp::is_transient_network_error(&e.to_string()) => {
                        AgentState::Fine
                    }
                    CallError::Rpc(_) | CallError::Timeout(_) => AgentState::Tainted,
                    CallError::Closed => AgentState::Dead,
                };
                let message = self.explain(process, "the task failed", e).await;
                TurnEnd::Stopped(failed(message), state)
            }
        }
    }

    /// The denied call that ran although agy never asked for it, if `update`
    /// reports one. In `request-review` mode agy should ask for every command;
    /// this notices when it does not. Built-in tools are left out: agy runs
    /// some of them, such as `ask_question`, without ever asking.
    fn ran_unasked(&self, update: &Value, unasked: &mut HashSet<String>) -> Option<String> {
        let id = acp::tool_call_id(update).unwrap_or_default();
        let status = update.get("status").and_then(Value::as_str);
        let denied = self
            .policy
            .denied_update_info(update)
            .filter(|_| !is_builtin_question_tool(update));
        match status {
            Some("completed") => {
                if unasked.remove(id) || denied.is_some() {
                    return Some(denied.map_or_else(|| "a denied tool".to_string(), |d| d.detail));
                }
            }
            Some("failed" | "cancelled") => {
                unasked.remove(id);
            }
            _ => {
                if denied.is_some() {
                    unasked.insert(id.to_string());
                }
            }
        }
        None
    }

    /// Send the progress text if it changed and the last one is old enough.
    fn report(&self, task_id: &str, progress: &mut Progress) {
        let Some(text) = progress.text.as_ref().filter(|_| progress.unsent) else {
            return;
        };
        if let Some(task) = self.state().running.get_mut(task_id)
            && task.progress.as_ref() != Some(text)
        {
            task.progress = Some(text.clone());
        }
        if Instant::now() < progress.next {
            return;
        }
        tracing::debug!("host agent task {task_id}: {text}");
        let event = NodeAgentEvent::Progress { text: text.clone() };
        // Never waits: the turn must not depend on the connection.
        if let Some((tx, frame)) = self.frame(task_id, event) {
            let _ = tx.try_send(frame);
        }
        progress.unsent = false;
        progress.next = Instant::now() + PROGRESS_INTERVAL;
    }

    /// Turn a failed call into the message for the server, and stop a process
    /// that cannot serve another task.
    async fn explain(&self, process: &Process, what: &str, error: CallError) -> String {
        match error {
            CallError::Closed => {
                let why = tokio::time::timeout(ENDED_GRACE, process.wait_ended())
                    .await
                    .unwrap_or_else(|_| "no reason known".to_string());
                format!("the agent on this host ended during the task ({why})")
            }
            CallError::Timeout(_) => {
                process.retire();
                format!("{what}: {error}")
            }
            CallError::Rpc(ref e) => {
                if is_auth_required(e) {
                    // It never looks at the keyring again.
                    process.retire();
                }
                format!("{what}: {}", describe(&error))
            }
        }
    }
}

enum TurnEnd {
    Text {
        text: String,
        truncated: bool,
    },
    /// The turn ended by itself, the session is fine.
    Failed(String),
    RefusedQuestion,
    /// The turn was cut short.
    Stopped(NodeAgentEvent, AgentState),
}

/// What is left of a session whose turn was cut short.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AgentState {
    Fine,
    /// Do not continue this session.
    Tainted,
    /// The process did not react.
    Stuck,
    Dead,
}

impl AgentState {
    fn at_least_tainted(self) -> Self {
        match self {
            Self::Fine | Self::Tainted => Self::Tainted,
            Self::Stuck | Self::Dead => self,
        }
    }
}

struct Refusal {
    what: String,
    question: bool,
}

impl Refusal {
    fn new(params: &Value, what: String) -> Self {
        Self {
            what,
            question: params
                .get("toolCall")
                .is_some_and(|call| tool_name_is(call, "ask_question")),
        }
    }
}

struct Progress {
    text: Option<String>,
    unsent: bool,
    /// Not before this.
    next: Instant,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            text: None,
            unsent: false,
            next: Instant::now(),
        }
    }
}

impl Progress {
    fn note(&mut self, text: Option<String>) {
        if text.is_some() && text != self.text {
            self.text = text;
            self.unsent = true;
        }
    }
}

async fn closed(closing: &mut watch::Receiver<bool>) {
    let _ = closing.wait_for(|closing| *closing).await;
}

/// Stop a turn and drain it: agy can send a chunk after the cancel, which must
/// not reach the session's next turn.
async fn cancel_turn(
    process: &Process,
    session: &str,
    updates: &mut acp::SessionSubscription,
    response: &mut oneshot::Receiver<Result<Value, CallError>>,
) -> AgentState {
    process
        .client
        .notify("session/cancel", json!({ "sessionId": session }));
    let grace = Instant::now() + CANCEL_GRACE;
    loop {
        tokio::select! {
            biased;
            event = updates.recv() => match event {
                None => return AgentState::Dead,
                Some(SessionEvent::Permission { id, .. }) => {
                    process.client.respond(id, json!({"outcome": {"outcome": "cancelled"}}));
                }
                Some(SessionEvent::Update(_)) => {}
            },
            answer = &mut *response => return match answer {
                Ok(Ok(_) | Err(CallError::Rpc(_))) => AgentState::Fine,
                _ => AgentState::Dead,
            },
            _ = process.wait_ended() => return AgentState::Dead,
            _ = tokio::time::sleep_until(grace) => {
                tracing::warn!("the host agent did not stop a turn within {CANCEL_GRACE:?}");
                return AgentState::Stuck;
            }
        }
    }
}

async fn new_session(process: &Arc<Process>) -> Result<Session, CallError> {
    let mut params = json!({ "cwd": process.env.session_dir, "mcpServers": [] });
    if process.append {
        params["_meta"] = json!({
            "antigravity": {"systemPrompt": {"append": process.env.instructions}},
        });
    }
    let created = process.call("session/new", params, START_TIMEOUT).await?;
    let id = created
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            CallError::Rpc(RpcError {
                code: 0,
                message: "the agent named no session".to_string(),
                data: None,
            })
        })?
        .to_string();
    let option = |name: &str| config_option(&created, name).unwrap_or_default();
    // Any other mode decides by itself what to ask for.
    if option("mode") != "default"
        && let Err(e) = set_option(process, &id, "mode", "default").await
    {
        process.close_session(&id);
        return Err(e);
    }
    Ok(Session {
        process: Arc::clone(process),
        id,
        model: option("model"),
        thought_level: option("thought_level"),
        default_model: option("model"),
        default_thought_level: option("thought_level"),
        needs_instructions: !process.append,
    })
}

async fn set_option(
    process: &Process,
    session: &str,
    key: &str,
    value: &str,
) -> Result<(), CallError> {
    process
        .call(
            "session/set_config_option",
            json!({ "sessionId": session, "configId": key, "value": value }),
            CONFIG_TIMEOUT,
        )
        .await
        .map(drop)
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

/// The environment on top of the node's own.
///
/// The credential is chosen here: the user's own login, because everything
/// that signs in with an API key is removed. Google allows that login only for
/// a person's own requests, and [`NodeAgentPool::check`] lets only a human turn
/// this far. Work that nobody asked for must not get here, and must not be
/// given the automation key either: that key belongs to the server's second
/// agent.
fn agent_env(artifacts: &Path) -> AgentEnv {
    AgentEnv {
        set: vec![
            // Marks what this agent starts as one level down. What makes
            // `hey-computer ask` refuse, so that the agent cannot ask the
            // assistant that gave it the task, is `HEY_COMPUTER_AGENT_TURN`,
            // which `acp` sets for every agent, and the deny list.
            ("HEY_COMPUTER_DEPTH", "1".to_string()),
            (
                "HEY_COMPUTER_ARTIFACTS_DIR",
                artifacts.to_string_lossy().into_owned(),
            ),
            (ACTOR_ENV, actor_env_value(Actor::Human).to_string()),
        ],
        remove: acp::API_KEY_ENV.to_vec(),
    }
}

fn host_name(config: &Config) -> String {
    let configured = config.client.host_name.trim();
    if configured.is_empty() {
        crate::transport::os_hostname().unwrap_or_else(|| "this workstation".to_string())
    } else {
        configured.to_string()
    }
}

/// Whether `program`, a path or a name on `PATH`, is an executable file.
fn is_installed(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let executable = |path: &Path| {
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if program.contains('/') {
        return executable(Path::new(program));
    }
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| executable(&dir.join(program))))
}

/// The directory a task is to work in. It goes into the prompt, so it has to
/// be one line.
fn resolve_cwd(raw: &str) -> Result<PathBuf, String> {
    let raw = raw.trim();
    let path = match raw.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => dirs::home_dir()
            .ok_or("this user has no home directory")?
            .join(rest.trim_start_matches('/')),
        _ => PathBuf::from(raw),
    };
    if !path.is_absolute() || raw.chars().any(char::is_control) {
        return Err("the directory must be absolute or start with `~/`".to_string());
    }
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_dir() => Ok(path),
        Ok(_) => Err("the directory for the task is not a directory".to_string()),
        Err(e) => Err(format!(
            "cannot use the directory for the task: {}",
            e.kind()
        )),
    }
}

fn bound_result(mut text: String) -> (String, bool) {
    if text.len() <= MAX_HOST_AGENT_RESULT_BYTES {
        return (text, false);
    }
    let mut cut = MAX_HOST_AGENT_RESULT_BYTES;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text.truncate(cut);
    (text, true)
}

fn tool_name_is(call: &Value, name: &str) -> bool {
    call.get("name")
        .and_then(Value::as_str)
        .is_some_and(|n| n.eq_ignore_ascii_case(name))
}

fn is_builtin_question_tool(call: &Value) -> bool {
    UNSUPPORTED_BUILTIN_DENY_NAMES
        .iter()
        .any(|name| tool_name_is(call, name))
}

fn is_auth_required(error: &RpcError) -> bool {
    error.code == AUTH_REQUIRED || error.message.contains("Authentication required")
}

fn describe(error: &CallError) -> String {
    match error {
        CallError::Rpc(e) if is_auth_required(e) => format!(
            "the agent on this host is not signed in ({e}); its user has to sign in once with an \
             interactive `agy` or `agy acp --login`, and the keyring has to be unlocked"
        ),
        _ => error.to_string(),
    }
}

fn failed(message: impl Into<String>) -> NodeAgentEvent {
    NodeAgentEvent::Failed {
        message: message.into(),
    }
}

fn refuse(code: NodeErrorCode, message: impl Into<String>) -> NodeRpcResult {
    NodeRpcResult::Error {
        code,
        message: message.into(),
    }
}

/// Metadata only: never the task, its directory or its result.
fn audit(event_type: &str, device_id: &str, task_id: &str, auth: &NodeExecAuth, outcome: &str) {
    tracing::info!(
        target: "hey_computer::audit",
        event_type = event_type,
        device_id = %device_id,
        task_id = %task_id,
        turn_id = auth.turn_id,
        actor = actor_env_value(auth.actor),
        lane = auth.lane.as_str(),
        outcome = outcome,
        "node agent audit"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_gets_no_api_key_and_its_own_artifacts() {
        let env = agent_env(Path::new("/state/node-agent/artifacts"));
        assert_eq!(env.remove, acp::API_KEY_ENV);
        let command = acp::build_command(
            &["agy".to_string()],
            Path::new("/"),
            Path::new("/state"),
            &env,
        )
        .unwrap();
        let vars: HashMap<_, _> = command
            .as_std()
            .get_envs()
            .map(|(k, v)| (k.to_str().unwrap(), v.and_then(|v| v.to_str())))
            .collect();
        for key in acp::API_KEY_ENV {
            assert_eq!(vars[key], None, "{key}");
        }
        assert_eq!(vars["HEY_COMPUTER_DEPTH"], Some("1"));
        assert_eq!(vars["HEY_COMPUTER_AGENT_TURN"], Some("1"));
        assert_eq!(vars[ACTOR_ENV], Some("human"));
        assert_eq!(
            vars["HEY_COMPUTER_ARTIFACTS_DIR"],
            Some("/state/node-agent/artifacts")
        );
    }

    #[test]
    fn results_are_kept_within_a_number_and_an_age() {
        let pool = NodeAgentPool::new(Config::default());
        let mut state = pool.inner.state();
        let now = Instant::now();
        for n in 0..MAX_RESULTS + 3 {
            state.finished.push_back(FinishedTask {
                task_id: n.to_string(),
                event: NodeAgentEvent::Cancelled,
                at: now,
            });
        }
        state.drop_old_results();
        assert_eq!(state.finished.len(), MAX_RESULTS);
        assert_eq!(state.finished[0].task_id, "3");
        // The clock of a machine that has just started may not go back that far.
        if let Some(old) = now.checked_sub(RESULT_TTL) {
            state.finished[0].at = old;
            state.drop_old_results();
            assert_eq!(state.finished[0].task_id, "4");
        }
    }
}
