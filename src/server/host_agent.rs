//! The tasks that `host_ask` gave to the agents of host nodes
//! (`NodeRpc::AgentStart`, served by `src/node/agent.rs`).
//!
//! One [`HostAgentManager`] lives in the daemon next to the coding manager and
//! owns each task from its start until somebody has its result. It keeps them
//! in memory only: a task belongs to a turn of this daemon, and the node
//! forgets a result after an hour.
//!
//! What holds here:
//!
//! - A task is in the table before `AgentStart` is sent, because the node may
//!   report the end of a short task before it answers the start.
//! - An event counts only when the mTLS device id it came under is the task's.
//!   A task id proves nothing.
//! - A task ends once. The first end wins, whether it is the node's event, an
//!   answer to `AgentStatus`, a cancel or a failure decided here, and
//!   everything later for that task is dropped.
//! - A task belongs to its turn. The conductor calls `cancel_for_turns` when a
//!   turn has finished, with whatever outcome, or runs its request anew.
//!   Besides that, only a tool call that nobody waits for any more cancels a
//!   task. A cancelled task is over here at once. The node is told until it
//!   has answered, also after a reconnect: a cancel is idempotent there, and
//!   may overtake its start.
//! - When the daemon stops, `shutdown` tells the nodes to stop their tasks
//!   and ends none of them here. An end would wake the turn that waits for
//!   it, and that turn would start a prompt about a cancelled task which the
//!   conductor then cuts off. So from then on nothing from a node ends a task
//!   either, and the conductor ends the turns when it stops: only its
//!   `cancel` still ends a task here, and sends nothing more.
//! - A start that got no answer may have reached the node, so it is cancelled
//!   in the same way and not just forgotten. A call whose connection ended
//!   while it waited got no answer either: `call_rpc` returns `Offline` for
//!   it, and the cancel stays owed.
//! - An end stays until its turn has read it (`delivered`) or is over. A turn
//!   that was not waiting when a task ended finds it with `unread_for_turn`.
//!   What then still waits for the node's answer to a cancel is forgotten
//!   after an hour, as the node forgets a task.
//! - The node is asked for the state of its tasks when it comes back, and once
//!   a minute while it is there. That finds an end whose event was lost, with
//!   the connection or without a disconnect. `unknown` from the node means
//!   that it restarted, and the task fails. A node that stays away for ten
//!   minutes fails its tasks, and is told to stop them should it return while
//!   they are remembered. So does a node that is connected and leaves the
//!   question for a task's state open for ten minutes, counted from the first
//!   request that brought no state: a timeout, a lost connection, an error.
//!   A state or an event of the task from the node starts that anew. A revoked
//!   device fails its tasks at once.
//! - The sinks for events and for link news run on the reader loop of the
//!   node's socket, which also reads the answers to RPCs. They never wait for
//!   an RPC; every RPC that follows from them is spawned.
//! - The session on the node stays warm when a task is cancelled. Only the
//!   task ends.
//! - A task's progress goes on to the conductor at most twice a second, and
//!   what comes sooner is dropped here. The conductor's inbox has no bound,
//!   and how much a node sends is up to the node.
//! - A prompt, a progress line, a result and a failure message can hold what
//!   the user or the agent wrote: `debug` only. `info` has ids, sizes, timings
//!   and how a task ended.

use std::collections::HashMap;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use tokio::sync::watch;
use uuid::Uuid;

use crate::protocol::{
    HostSummary, MAX_HOST_AGENT_RESULT_BYTES, NodeAgentEvent, NodeAgentTaskState, NodeErrorCode,
    NodeExecAuth, NodeRpc, NodeRpcResult,
};
use crate::server::nodes::{
    HostAgentEventSink, HostLinkEvent, HostLinkSink, NodeRegistry, sanitize_single_line,
};

/// A result longer than this goes to a file, and the turn gets its beginning.
pub const MAX_INLINE_RESULT_BYTES: usize = 24 * 1024;
/// How much of a result that went to a file the turn still gets.
const RESULT_PREVIEW_BYTES: usize = 4 * 1024;
const MAX_PROGRESS_CHARS: usize = 120;
/// A failure message is for the prompt of the turn, whole.
const MAX_FAILURE_BYTES: usize = 4 * 1024;
/// How long the node may take to stop its tasks when the daemon stops.
const SHUTDOWN_CANCEL_TIMEOUT: Duration = Duration::from_secs(2);

/// The durations of the manager. Tests shorten them with
/// [`HostAgentManager::set_timing`].
#[derive(Debug, Clone, Copy)]
pub struct HostAgentTiming {
    /// How often the tasks are looked at.
    pub tick: Duration,
    /// How often a connected node is asked for the state of a task. That
    /// finds the end of a task whose event was lost without a disconnect.
    pub status_poll: Duration,
    /// A node that stays away for longer fails its tasks, and so does one
    /// that leaves the question for a task's state open for longer.
    pub max_absence: Duration,
    /// A task that is over, whose node still has to hear that, is forgotten
    /// after this long, as the node forgets it.
    pub keep_finished: Duration,
    /// The node answers a start as soon as it has checked the request.
    pub start_timeout: Duration,
    pub rpc_timeout: Duration,
    /// A line of a task's progress that comes sooner after the last one is
    /// dropped. Half of what a node leaves between two lines (`node/agent.rs`),
    /// so that the network's timing costs a node that keeps to it no line.
    pub progress_interval: Duration,
}

impl Default for HostAgentTiming {
    fn default() -> Self {
        Self {
            tick: Duration::from_secs(5),
            status_poll: Duration::from_secs(60),
            max_absence: Duration::from_secs(600),
            keep_finished: Duration::from_secs(3600),
            start_timeout: Duration::from_secs(20),
            rpc_timeout: Duration::from_secs(15),
            progress_interval: Duration::from_millis(500),
        }
    }
}

/// How a task ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostTaskEnd {
    Completed {
        /// The agent's last message, or its beginning when `artifact_path` is
        /// set.
        text: String,
        artifact_path: Option<String>,
        /// The node cut the message.
        truncated: bool,
        duration_ms: u64,
    },
    Failed {
        message: String,
    },
    Cancelled,
}

impl HostTaskEnd {
    /// The word for it in logs and in what the turn reads.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Completed { .. } => "completed",
            Self::Failed { .. } => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// A task as its turn sees it.
#[derive(Debug, Clone)]
pub struct HostTaskView {
    pub task_id: String,
    pub host: String,
    pub device_id: String,
    /// `None` while it runs.
    pub end: Option<Arc<HostTaskEnd>>,
    /// From the start until its end, or until now.
    pub elapsed: Duration,
}

/// A task the node accepted.
#[derive(Debug, Clone)]
pub struct HostTaskStarted {
    pub task_id: String,
    pub reused_session: bool,
}

/// A line of progress of a running task, for the status of its turn.
#[derive(Debug, Clone)]
pub struct HostProgress {
    pub conversation_id: u64,
    pub turn_id: u64,
    pub host: String,
    pub text: String,
}

pub type HostProgressSink = Arc<dyn Fn(HostProgress) + Send + Sync>;

struct Task {
    device_id: String,
    host: String,
    conversation_id: u64,
    turn_id: u64,
    /// The auth of the turn that started the task. Status and cancel are sent
    /// with it for as long as the task is known, also after that turn.
    auth: NodeExecAuth,
    started_at: Instant,
    /// The node answered the start. Before that it may not know the task yet,
    /// and `unknown` from it would not mean a restart.
    accepted: bool,
    end: watch::Sender<Option<Arc<HostTaskEnd>>>,
    /// An end is being prepared (its file written); no second one may start.
    ending: bool,
    finished_at: Option<Instant>,
    /// The node has to be told to stop and has not answered yet.
    cancel_owed: bool,
    /// Nobody will read the end: its turn has it, or is over.
    abandoned: bool,
    rpc_in_flight: bool,
    last_rpc: Instant,
    absent_since: Option<Instant>,
    /// When the first status request was sent that brought no state, since
    /// the node last said something about the task.
    unanswered_since: Option<Instant>,
    /// When a line of progress last went on to the conductor.
    last_progress: Option<Instant>,
}

impl Task {
    fn is_unfinished(&self) -> bool {
        self.finished_at.is_none() && !self.ending
    }
}

#[derive(Default)]
struct State {
    tasks: HashMap<String, Task>,
    by_turn: HashMap<u64, Vec<String>>,
    ticker_running: bool,
    closed: bool,
}

impl State {
    fn remove(&mut self, task_id: &str) -> Option<Task> {
        let task = self.tasks.remove(task_id)?;
        if let Some(ids) = self.by_turn.get_mut(&task.turn_id) {
            ids.retain(|id| id != task_id);
            if ids.is_empty() {
                self.by_turn.remove(&task.turn_id);
            }
        }
        Some(task)
    }

    fn view(&self, task_id: &str) -> Option<HostTaskView> {
        let task = self.tasks.get(task_id)?;
        Some(HostTaskView {
            task_id: task_id.to_string(),
            host: task.host.clone(),
            device_id: task.device_id.clone(),
            end: task.end.borrow().clone(),
            elapsed: task
                .finished_at
                .unwrap_or_else(Instant::now)
                .duration_since(task.started_at),
        })
    }

    /// Forget a task that nobody will read and that the node needs no word
    /// about.
    fn settle(&mut self, task_id: &str) {
        if self
            .tasks
            .get(task_id)
            .is_some_and(|task| task.finished_at.is_some() && task.abandoned && !task.cancel_owed)
        {
            self.remove(task_id);
        }
    }
}

/// What a tick or a link event found to do, done after the lock is released.
enum Follow {
    Status,
    Cancel,
}

pub struct HostAgentManager {
    nodes: Arc<NodeRegistry>,
    state_dir: PathBuf,
    state: Mutex<State>,
    timing: Mutex<HostAgentTiming>,
    progress_sink: Mutex<Option<HostProgressSink>>,
}

impl HostAgentManager {
    pub fn new(nodes: Arc<NodeRegistry>, state_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            nodes,
            state_dir,
            state: Mutex::new(State::default()),
            timing: Mutex::new(HostAgentTiming::default()),
            progress_sink: Mutex::new(None),
        })
    }

    /// Shorten the durations (for deterministic tests).
    #[doc(hidden)]
    pub fn set_timing(&self, timing: HostAgentTiming) {
        *self.timing.lock().unwrap_or_else(|e| e.into_inner()) = timing;
    }

    fn timing(&self) -> HostAgentTiming {
        *self.timing.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Where progress of running tasks goes.
    pub fn set_progress_sink(&self, sink: HostProgressSink) {
        *self.progress_sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink);
    }

    /// The consumer of `WsClientFrame::HostAgentEvent` for the registry.
    pub fn event_sink(self: &Arc<Self>) -> HostAgentEventSink {
        let manager = Arc::clone(self);
        Arc::new(move |device_id, task_id, event| {
            let manager = Arc::clone(&manager);
            Box::pin(async move { manager.on_event(&device_id, &task_id, event).await })
        })
    }

    /// The consumer of [`HostLinkEvent`] for the registry.
    pub fn link_sink(self: &Arc<Self>) -> HostLinkSink {
        let manager = Arc::clone(self);
        Arc::new(move |event| manager.on_link(event))
    }

    /// Give a task to the agent of `target` for the turn that `auth` names.
    /// Fails with the message for the model.
    pub async fn start(
        self: &Arc<Self>,
        target: &HostSummary,
        auth: NodeExecAuth,
        prompt: String,
        cwd: Option<String>,
        profile: Option<String>,
        new_session: bool,
    ) -> std::result::Result<HostTaskStarted, String> {
        let task_id = format!("ha-{}", Uuid::new_v4().simple());
        let host = target.name.clone();
        let prompt_bytes = prompt.len();
        let timing = self.timing();
        {
            let mut state = self.state();
            if state.closed {
                return Err("the assistant is shutting down".to_string());
            }
            let now = Instant::now();
            let (end, _) = watch::channel(None);
            state.tasks.insert(
                task_id.clone(),
                Task {
                    device_id: target.device_id.clone(),
                    host: host.clone(),
                    conversation_id: auth.conversation_id,
                    turn_id: auth.turn_id,
                    auth: auth.clone(),
                    started_at: now,
                    accepted: false,
                    end,
                    ending: false,
                    finished_at: None,
                    cancel_owed: false,
                    abandoned: false,
                    rpc_in_flight: false,
                    last_rpc: now,
                    absent_since: None,
                    unanswered_since: None,
                    last_progress: None,
                },
            );
            state
                .by_turn
                .entry(auth.turn_id)
                .or_default()
                .push(task_id.clone());
            if !state.ticker_running {
                state.ticker_running = true;
                tokio::spawn(Arc::clone(self).run_ticker());
            }
        }

        let rpc = NodeRpc::AgentStart {
            task_id: task_id.clone(),
            conversation_id: auth.conversation_id,
            prompt,
            cwd,
            profile,
            new_session,
            auth: auth.clone(),
        };
        let answer = self
            .nodes
            .call_rpc(&target.device_id, rpc, Some(&auth), timing.start_timeout)
            .await;
        match answer {
            Ok(NodeRpcResult::AgentStarted { reused_session }) => {
                if let Some(task) = self.state().tasks.get_mut(&task_id) {
                    task.accepted = true;
                }
                tracing::info!(
                    "host task {task_id}: started on {} for turn #{} ({prompt_bytes} bytes, \
                     reused session: {reused_session})",
                    target.device_id,
                    auth.turn_id
                );
                Ok(HostTaskStarted {
                    task_id,
                    reused_session,
                })
            }
            Ok(NodeRpcResult::Error { code, message }) => {
                self.state().remove(&task_id);
                tracing::info!(
                    "host task {task_id}: refused by {} ({code:?})",
                    target.device_id
                );
                Err(format!(
                    "host `{host}` refused the task ({code:?}): {message}"
                ))
            }
            Ok(_) => {
                self.give_up(&task_id);
                Err(format!("host `{host}` sent an unusable answer to host_ask"))
            }
            Err(code @ (NodeErrorCode::Offline | NodeErrorCode::Timeout)) => {
                self.give_up(&task_id);
                Err(format!(
                    "host `{host}` did not take the task ({code:?}). It is cancelled there in \
                     case it arrived."
                ))
            }
            Err(NodeErrorCode::UnsupportedCapability) => {
                self.state().remove(&task_id);
                Err(format!(
                    "host `{host}` runs no agent for tasks (`[node.agent]` is off there, or agy \
                     is missing). Use host_exec for single commands."
                ))
            }
            Err(
                code @ (NodeErrorCode::UnauthorizedLane
                | NodeErrorCode::DeniedCommand
                | NodeErrorCode::InvalidArgument
                | NodeErrorCode::Failed),
            ) => {
                self.state().remove(&task_id);
                Err(format!("host `{host}` host_ask failed: {code:?}"))
            }
        }
    }

    /// A start without a usable answer: the node may run the task.
    fn give_up(self: &Arc<Self>, task_id: &str) {
        tracing::info!("host task {task_id}: start got no answer, cancelling it");
        self.cancel(task_id);
    }

    /// The task as its turn may see it, or `None` once it is forgotten.
    pub fn view(&self, task_id: &str) -> Option<HostTaskView> {
        self.state().view(task_id)
    }

    /// The tasks of a turn that still run, oldest first.
    pub fn unfinished_for_turn(&self, turn_id: u64) -> Vec<HostTaskView> {
        let mut tasks = self.unread_for_turn(turn_id);
        tasks.retain(|view| view.end.is_none());
        tasks
    }

    /// The tasks of a turn whose end the turn has not read, oldest first:
    /// those that still run, and those that ended while nothing waited for
    /// them.
    pub fn unread_for_turn(&self, turn_id: u64) -> Vec<HostTaskView> {
        let state = self.state();
        state
            .by_turn
            .get(&turn_id)
            .into_iter()
            .flatten()
            .filter(|id| state.tasks.get(*id).is_some_and(|task| !task.abandoned))
            .filter_map(|id| state.view(id))
            .collect()
    }

    /// Resolves when the task has ended. A task that is already forgotten
    /// counts as cancelled.
    pub async fn wait_finished(&self, task_id: &str) -> Arc<HostTaskEnd> {
        let subscription = self
            .state()
            .tasks
            .get(task_id)
            .map(|task| task.end.subscribe());
        let Some(mut rx) = subscription else {
            return Arc::new(HostTaskEnd::Cancelled);
        };
        match rx.wait_for(Option::is_some).await {
            Ok(end) => end.clone().expect("checked by wait_for"),
            Err(_) => Arc::new(HostTaskEnd::Cancelled),
        }
    }

    /// The turn has the result: forget the task.
    pub fn delivered(&self, task_id: &str) {
        let mut state = self.state();
        if let Some(task) = state.tasks.get_mut(task_id)
            && task.finished_at.is_some()
        {
            task.abandoned = true;
        }
        state.settle(task_id);
    }

    /// Stop a task. It is over here at once, and the node is told.
    pub fn cancel(self: &Arc<Self>, task_id: &str) {
        self.cancel_many(&[task_id.to_string()]);
    }

    /// Stop what the given turns still have running, and forget results that
    /// nobody fetched: these turns are over.
    pub fn cancel_for_turns(self: &Arc<Self>, turn_ids: &[u64]) {
        let ids: Vec<String> = {
            let state = self.state();
            turn_ids
                .iter()
                .filter_map(|turn_id| state.by_turn.get(turn_id))
                .flatten()
                .cloned()
                .collect()
        };
        if !ids.is_empty() {
            self.cancel_many(&ids);
        }
    }

    fn cancel_many(self: &Arc<Self>, task_ids: &[String]) {
        let mut to_tell = Vec::new();
        {
            let mut state = self.state();
            // Once the daemon stops, `shutdown` has told the nodes, over
            // connections that are closing now: the task ends here, and
            // nothing more is sent.
            let tell = !state.closed;
            let now = Instant::now();
            for task_id in task_ids {
                let Some(task) = state.tasks.get_mut(task_id) else {
                    continue;
                };
                task.abandoned = true;
                if task.finished_at.is_some() {
                    // A result that nobody fetched: its turn is over.
                    state.settle(task_id);
                    continue;
                }
                task.end
                    .send_replace(Some(Arc::new(HostTaskEnd::Cancelled)));
                task.finished_at = Some(now);
                task.cancel_owed = tell;
                tracing::info!(
                    "host task {task_id}: cancelled after {:.1} s",
                    now.duration_since(task.started_at).as_secs_f64()
                );
                if tell && !task.rpc_in_flight {
                    task.rpc_in_flight = true;
                    task.last_rpc = now;
                    to_tell.push((task_id.clone(), task.device_id.clone(), task.auth.clone()));
                }
            }
        }
        for (task_id, device_id, auth) in to_tell {
            tokio::spawn(Arc::clone(self).send_cancel(task_id, device_id, auth));
        }
    }

    async fn send_cancel(self: Arc<Self>, task_id: String, device_id: String, auth: NodeExecAuth) {
        let rpc = NodeRpc::AgentCancel {
            task_id: task_id.clone(),
            auth: auth.clone(),
        };
        let answer = self
            .nodes
            .call_rpc(&device_id, rpc, Some(&auth), self.timing().rpc_timeout)
            .await;
        let mut state = self.state();
        match answer {
            // The node is unreachable for now. A tick or its return tries again.
            Err(
                NodeErrorCode::Offline
                | NodeErrorCode::Timeout
                | NodeErrorCode::UnsupportedCapability,
            ) => {
                if let Some(task) = state.tasks.get_mut(&task_id) {
                    task.rpc_in_flight = false;
                }
            }
            // Answered, or refused in a way that will not change.
            Ok(_)
            | Err(
                NodeErrorCode::UnauthorizedLane
                | NodeErrorCode::DeniedCommand
                | NodeErrorCode::InvalidArgument
                | NodeErrorCode::Failed,
            ) => {
                if let Some(task) = state.tasks.get_mut(&task_id) {
                    task.rpc_in_flight = false;
                    task.cancel_owed = false;
                }
                state.settle(&task_id);
            }
        }
    }

    async fn ask_status(self: Arc<Self>, task_id: String, device_id: String, auth: NodeExecAuth) {
        let rpc = NodeRpc::AgentStatus {
            task_id: task_id.clone(),
            auth: auth.clone(),
        };
        let asked_at = Instant::now();
        let answer = self
            .nodes
            .call_rpc(&device_id, rpc, Some(&auth), self.timing().rpc_timeout)
            .await;
        let cancelled_meanwhile = match self.state().tasks.get_mut(&task_id) {
            Some(task) => {
                if matches!(answer, Ok(NodeRpcResult::AgentStatus { .. })) {
                    task.unanswered_since = None;
                } else {
                    // Whatever came instead, the state of the task is not
                    // known, and a task may not wait for it without end.
                    task.unanswered_since.get_or_insert(asked_at);
                }
                // A cancel waits for the RPC before it: send it now.
                task.rpc_in_flight = task.cancel_owed;
                task.cancel_owed
            }
            None => false,
        };
        if cancelled_meanwhile {
            tokio::spawn(self.send_cancel(task_id, device_id, auth));
            return;
        }
        match answer {
            Ok(NodeRpcResult::AgentStatus { state }) => match state {
                NodeAgentTaskState::Running { .. } => {}
                NodeAgentTaskState::Finished { event } => {
                    self.on_event(&device_id, &task_id, *event).await;
                }
                NodeAgentTaskState::Unknown => {
                    self.finish(
                        &task_id,
                        HostTaskEnd::Failed {
                            message: "The host's node restarted while the task ran, and the \
                                      task is lost. What it had done so far stays done."
                                .to_string(),
                        },
                    );
                }
            },
            Ok(_) => tracing::debug!("host task {task_id}: unusable answer to a status request"),
            Err(code) => tracing::debug!("host task {task_id}: no status ({code:?})"),
        }
    }

    /// News of a task from the node that `device_id` authenticated as.
    pub async fn on_event(&self, device_id: &str, task_id: &str, event: NodeAgentEvent) {
        if self.state().closed {
            // Also what a node says to the cancel of `shutdown`.
            return;
        }
        if let NodeAgentEvent::Progress { text } = &event {
            let interval = self.timing().progress_interval;
            let progress = {
                let mut state = self.state();
                match state.tasks.get_mut(task_id) {
                    Some(task) if task.device_id == device_id && task.is_unfinished() => {
                        // The node is heard, whether or not the line goes on.
                        task.unanswered_since = None;
                        let now = Instant::now();
                        let text = sanitize_single_line(text, MAX_PROGRESS_CHARS);
                        let too_soon = task
                            .last_progress
                            .is_some_and(|at| now.duration_since(at) < interval);
                        if text.is_empty() || too_soon {
                            None
                        } else {
                            task.last_progress = Some(now);
                            Some(HostProgress {
                                conversation_id: task.conversation_id,
                                turn_id: task.turn_id,
                                host: task.host.clone(),
                                text,
                            })
                        }
                    }
                    _ => None,
                }
            };
            let sink = self
                .progress_sink
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let (Some(progress), Some(sink)) = (progress, sink) {
                sink(progress);
            }
            return;
        }

        let elapsed = {
            let mut state = self.state();
            let Some(task) = state.tasks.get_mut(task_id) else {
                tracing::debug!("dropping an event for the unknown host task {task_id}");
                return;
            };
            if task.device_id != device_id {
                tracing::warn!(
                    "dropping an event for host task {task_id} from {device_id}: it is not \
                     the device that runs it"
                );
                return;
            }
            if !task.is_unfinished() {
                // The node is done with a task that is over here: there is
                // nothing left to tell it. A cancel on its way settles it.
                if !task.rpc_in_flight {
                    task.cancel_owed = false;
                }
                state.settle(task_id);
                return;
            }
            task.ending = true;
            task.unanswered_since = None;
            task.started_at.elapsed()
        };

        let end = match event {
            NodeAgentEvent::Completed {
                text,
                mut truncated,
                duration_ms,
            } => {
                // The node keeps to this limit. A server that has to rely on
                // that would write whatever one frame can hold.
                let mut text = text;
                let kept = cut_at_char_boundary(&text, MAX_HOST_AGENT_RESULT_BYTES).len();
                if kept < text.len() {
                    text.truncate(kept);
                    truncated = true;
                }
                let (text, artifact_path) = self.store_large_result(task_id, text).await;
                HostTaskEnd::Completed {
                    text,
                    artifact_path,
                    truncated,
                    duration_ms,
                }
            }
            NodeAgentEvent::Failed { message } => HostTaskEnd::Failed {
                message: cut_at_char_boundary(&message, MAX_FAILURE_BYTES).to_string(),
            },
            NodeAgentEvent::Cancelled => HostTaskEnd::Cancelled,
            NodeAgentEvent::Progress { .. } => unreachable!("handled above"),
        };
        tracing::debug!(
            "host task {task_id}: the node reports `{}` after {:.1} s",
            end.label(),
            elapsed.as_secs_f64()
        );
        self.finish(task_id, end);
    }

    /// A result above [`MAX_INLINE_RESULT_BYTES`] goes to a file; the turn
    /// gets its beginning and the path.
    async fn store_large_result(&self, task_id: &str, text: String) -> (String, Option<String>) {
        if text.len() <= MAX_INLINE_RESULT_BYTES {
            return (text, None);
        }
        let state_dir = self.state_dir.clone();
        let id = task_id.to_string();
        let whole = Arc::new(text);
        let for_write = Arc::clone(&whole);
        let written =
            tokio::task::spawn_blocking(move || write_result_artifact(&state_dir, &id, &for_write))
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!("the writer panicked: {e}")));
        match written {
            Ok(path) => (
                cut_at_char_boundary(&whole, RESULT_PREVIEW_BYTES).to_string(),
                Some(path),
            ),
            Err(e) => {
                tracing::warn!("host task {task_id}: cannot store the result: {e:#}");
                (
                    cut_at_char_boundary(&whole, MAX_INLINE_RESULT_BYTES).to_string(),
                    None,
                )
            }
        }
    }

    /// End the task, unless it has ended already.
    fn finish(&self, task_id: &str, end: HostTaskEnd) {
        Self::finish_locked(&mut self.state(), task_id, end);
    }

    /// Whether this call ended the task: `false` when it had ended already
    /// or is forgotten, and once the daemon stops.
    fn finish_locked(state: &mut State, task_id: &str, end: HostTaskEnd) -> bool {
        if state.closed {
            return false;
        }
        let Some(task) = state.tasks.get_mut(task_id) else {
            return false;
        };
        task.ending = false;
        if task.finished_at.is_some() {
            return false;
        }
        let now = Instant::now();
        let bytes = match &end {
            HostTaskEnd::Completed { text, .. } => text.len(),
            HostTaskEnd::Failed { message } => {
                tracing::debug!("host task {task_id} failed: {message}");
                0
            }
            HostTaskEnd::Cancelled => 0,
        };
        tracing::info!(
            "host task {task_id}: {} after {:.1} s ({bytes} bytes for the turn)",
            end.label(),
            now.duration_since(task.started_at).as_secs_f64()
        );
        task.finished_at = Some(now);
        task.end.send_replace(Some(Arc::new(end)));
        true
    }

    /// Called from the reader loop of the device's socket: returns at once.
    fn on_link(self: &Arc<Self>, event: HostLinkEvent) {
        match event {
            HostLinkEvent::Online { device_id } => self.look_at_tasks(Some(&device_id)),
            HostLinkEvent::Revoked { device_id } => {
                let unfinished: Vec<String> = {
                    let mut state = self.state();
                    let ids: Vec<String> = state
                        .tasks
                        .iter()
                        .filter(|(_, task)| task.device_id == device_id)
                        .map(|(id, _)| id.clone())
                        .collect();
                    let mut unfinished = Vec::new();
                    for id in ids {
                        let Some(task) = state.tasks.get_mut(&id) else {
                            continue;
                        };
                        if task.finished_at.is_none() {
                            unfinished.push(id);
                        } else {
                            // Nothing reaches the device any more.
                            task.cancel_owed = false;
                            state.settle(&id);
                        }
                    }
                    unfinished
                };
                for task_id in unfinished {
                    self.finish(
                        &task_id,
                        HostTaskEnd::Failed {
                            message: "The host's access to the server was revoked while the \
                                      task ran."
                                .to_string(),
                        },
                    );
                }
            }
        }
    }

    async fn run_ticker(self: Arc<Self>) {
        loop {
            tokio::time::sleep(self.timing().tick).await;
            self.look_at_tasks(None);
            let mut state = self.state();
            if state.tasks.is_empty() || state.closed {
                state.ticker_running = false;
                return;
            }
        }
    }

    /// Ask for the state of running tasks, repeat owed cancels, fail the
    /// tasks of a node that stayed away or left the question for their state
    /// open, forget what waited too long for its node. With a device, only
    /// its tasks are looked at, and its RPCs are sent now: it has just come
    /// back.
    fn look_at_tasks(self: &Arc<Self>, returned: Option<&str>) {
        let timing = self.timing();
        let devices: Vec<String> = {
            let state = self.state();
            if state.closed {
                return;
            }
            let mut devices: Vec<String> = state
                .tasks
                .values()
                .filter(|task| returned.is_none_or(|device| device == task.device_id))
                .map(|task| task.device_id.clone())
                .collect();
            devices.sort();
            devices.dedup();
            devices
        };
        if devices.is_empty() {
            return;
        }
        // Asked before the tasks are locked: the registry has its own lock.
        let reachable: HashMap<String, bool> = devices
            .into_iter()
            .map(|device| {
                let up = self
                    .nodes
                    .resolve_host(&device)
                    .is_ok_and(|host| host.capabilities.agent);
                (device, up)
            })
            .collect();

        let now = Instant::now();
        let mut follow = Vec::new();
        {
            // A task given up, and whether its node is there to be told.
            let mut lost: Vec<(String, bool)> = Vec::new();
            let mut state = self.state();
            let old: Vec<String> = state
                .tasks
                .iter()
                .filter(|(_, task)| {
                    // An end that its turn may still read stays: the turn's
                    // own end forgets it.
                    task.abandoned
                        && task
                            .finished_at
                            .is_some_and(|at| now.duration_since(at) >= timing.keep_finished)
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in old {
                state.remove(&id);
            }
            for (id, task) in state.tasks.iter_mut() {
                let Some(&up) = reachable.get(&task.device_id) else {
                    continue;
                };
                if task.is_unfinished() {
                    if up {
                        task.absent_since = None;
                        if task
                            .unanswered_since
                            .is_some_and(|since| now.duration_since(since) >= timing.max_absence)
                        {
                            lost.push((id.clone(), true));
                            continue;
                        }
                    } else {
                        let since = *task.absent_since.get_or_insert(now);
                        if now.duration_since(since) >= timing.max_absence {
                            lost.push((id.clone(), false));
                        }
                        continue;
                    }
                } else if !up || !task.cancel_owed {
                    continue;
                }
                let due =
                    returned.is_some() || now.duration_since(task.last_rpc) >= timing.status_poll;
                if task.rpc_in_flight || !due {
                    continue;
                }
                let what = if task.cancel_owed {
                    Follow::Cancel
                } else if task.accepted {
                    Follow::Status
                } else {
                    continue;
                };
                task.rpc_in_flight = true;
                task.last_rpc = now;
                follow.push((what, id.clone(), task.device_id.clone(), task.auth.clone()));
            }
            for (task_id, up) in lost {
                let message = format!(
                    "The host has {} for more than {} and the task is given up. It may still \
                     be running there.",
                    if up {
                        "not answered"
                    } else {
                        "been unreachable"
                    },
                    describe(timing.max_absence)
                );
                if !Self::finish_locked(&mut state, &task_id, HostTaskEnd::Failed { message }) {
                    continue;
                }
                // Nobody waits for that result any more, so the host is told
                // to stop: now when it is there, else should it come back
                // while the task is remembered. The cancel is owed under the
                // lock that ended the task: the turn may read the end at
                // once, and an end that is read and owes nothing is
                // forgotten.
                let Some(task) = state.tasks.get_mut(&task_id) else {
                    continue;
                };
                task.cancel_owed = true;
                if up && !task.rpc_in_flight {
                    task.rpc_in_flight = true;
                    task.last_rpc = now;
                    follow.push((
                        Follow::Cancel,
                        task_id,
                        task.device_id.clone(),
                        task.auth.clone(),
                    ));
                }
            }
        }
        for (what, task_id, device_id, auth) in follow {
            let manager = Arc::clone(self);
            match what {
                Follow::Status => tokio::spawn(manager.ask_status(task_id, device_id, auth)),
                Follow::Cancel => tokio::spawn(manager.send_cancel(task_id, device_id, auth)),
            };
        }
    }

    /// The daemon stops: nobody will read a result any more. Tell the nodes
    /// to stop what still runs, without waiting long for them. The tasks stay
    /// as they are here, and their turns asleep: see the module header.
    pub async fn shutdown(&self) {
        let running: Vec<(String, String, NodeExecAuth)> = {
            let mut state = self.state();
            state.closed = true;
            // The table stays too: a task that is gone counts as cancelled
            // for whoever waits for it.
            state
                .tasks
                .iter()
                .filter(|(_, task)| task.finished_at.is_none() || task.cancel_owed)
                .map(|(id, task)| (id.clone(), task.device_id.clone(), task.auth.clone()))
                .collect()
        };
        if running.is_empty() {
            return;
        }
        tracing::info!("stopping {} host task(s) for shutdown", running.len());
        let mut calls = tokio::task::JoinSet::new();
        for (task_id, device_id, auth) in running {
            let nodes = Arc::clone(&self.nodes);
            calls.spawn(async move {
                let rpc = NodeRpc::AgentCancel {
                    task_id,
                    auth: auth.clone(),
                };
                let _ = nodes
                    .call_rpc(&device_id, rpc, Some(&auth), SHUTDOWN_CANCEL_TIMEOUT)
                    .await;
            });
        }
        while calls.join_next().await.is_some() {}
    }
}

fn describe(duration: Duration) -> String {
    let secs = duration.as_secs();
    if secs >= 120 {
        format!("{} minutes", secs / 60)
    } else {
        format!("{:.0} seconds", duration.as_secs_f64().max(1.0))
    }
}

fn cut_at_char_boundary(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut cut = max_bytes;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    &text[..cut]
}

/// Write a task's whole result as `<state_dir>/artifacts/host-<task_id>.md`
/// (`0600`, the directory `0700`), refusing to follow a symlink in either
/// place. Returns the path.
fn write_result_artifact(state_dir: &Path, task_id: &str, text: &str) -> Result<String> {
    crate::coding::validate_managed_session_id(task_id)?;
    let dir = state_dir.join("artifacts");
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            bail!("the artifacts directory {} is a symlink", dir.display())
        }
        Ok(meta) if !meta.file_type().is_dir() => {
            bail!("{} is not a directory", dir.display())
        }
        Ok(_) => {}
        Err(_) => std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .with_context(|| format!("creating {}", dir.display()))?,
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
        .with_context(|| format!("setting permissions on {}", dir.display()))?;
    let dir =
        std::fs::canonicalize(&dir).with_context(|| format!("canonicalizing {}", dir.display()))?;
    let target = dir.join(format!("host-{task_id}.md"));
    if std::fs::symlink_metadata(&target).is_ok_and(|meta| meta.file_type().is_symlink()) {
        bail!("{} is a symlink", target.display());
    }
    crate::memory::atomic_write_0600(&target, text.as_bytes())?;
    Ok(target.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_artifact_is_private_and_does_not_follow_symlinks() {
        let dir = std::env::temp_dir().join(format!(
            "hey-computer-host-agent-test-{}-{}",
            std::process::id(),
            crate::store::unix_timestamp_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = write_result_artifact(&dir, "ha-abc", "the whole result").unwrap();
        assert!(path.ends_with("artifacts/host-ha-abc.md"), "{path}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "the whole result");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(Path::new(&path)), 0o600);
        assert_eq!(mode(&dir.join("artifacts")), 0o700);

        assert!(write_result_artifact(&dir, "../ha-x", "no").is_err());

        let elsewhere = dir.join("elsewhere.md");
        std::fs::write(&elsewhere, "untouched").unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.join("artifacts/host-ha-link.md")).unwrap();
        assert!(write_result_artifact(&dir, "ha-link", "no").is_err());
        assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "untouched");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_preview_ends_at_a_character_boundary() {
        assert_eq!(cut_at_char_boundary("abc", 10), "abc");
        assert_eq!(cut_at_char_boundary("aäb", 2), "a");
        assert_eq!(cut_at_char_boundary("aäb", 3), "aä");
    }
}
