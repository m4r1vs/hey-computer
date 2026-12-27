//! Stdio NDJSON sidecar bridge (`hey-computer viewer-bridge`) for the native
//! macOS viewer app, reusing [`crate::viewer_core`] for SQLite/remote loading,
//! live streaming, Markdown/MathML rendering, exports, and host actions.
//!
//! Wire protocol (one UTF-8 JSON object per line in each direction):
//! - Incoming (host UI -> bridge on stdin):
//!   `{"id": <u64>, "cmd": {"type": "<snake_case>", ...}}`
//! - Outgoing reply (bridge -> host UI on stdout):
//!   `{"id": <u64>, "ok": true, "data": <Value>}`
//!   `{"id": <u64>, "ok": false, "error": "<String>"}`
//! - Outgoing async event (bridge -> host UI on stdout):
//!   `{"event": "<event_type>", "stream_id": <u64|null>, "data": <Value>}`
//!
//! With `HEY_COMPUTER_VIEWER_SEGMENTS=1` the turns of a thread and the events
//! `stream_snapshot`, `stream_chunk`, `stream_widget` and `stream_done` also
//! have `segments` ([`crate::viewer_core::segments`]).
//!
//! What a host needs to bring the events of several streams to their turns:
//! - Every event of the stream of an `ask` has the `localId` that the reply
//!   to the `ask` gave (`optimisticTurn.localId`), so also the refusal of an
//!   ask that never got a turn:
//!   `{"type":"stream_error","localId":"stream-4","id":null,"turnId":null,"message":"..."}`
//!   A stream that attached is of no ask, and its events have none.
//! - A running turn can take an ask in, which then gets no turn of its own:
//!   as the answer to the question of that turn, or read by it from its inbox.
//!   Then the stream of the ask ends with this event in the place of a
//!   `stream_done` or `stream_error`:
//!   `{"type":"stream_taken","localId":"stream-4","id":61,"turnId":61,"takenBy":58,"as":"answer"}`
//!   `takenBy` is the running turn, and `turnId` the id from the `stream_start`
//!   of the ask, which is the same one if the ask was taken at once. `as` is
//!   `answer` or `absorbed`, and a host reads another word as `absorbed`. The
//!   answer comes on the streams of the turn `takenBy` only: a host that has
//!   none has to attach. A daemon that is older than `Reply::Progress::taken`
//!   says nothing of it, and the stream then goes on with that turn's text.
//! - `"connectionLost": true` on the last event of a stream says that the
//!   stream broke off before the daemon said how the turn ended. The turn may
//!   go on, and a host has to attach or load it again to know:
//!   `{"type":"stream_error","localId":"stream-4","id":58,"turnId":58,"message":"...","connectionLost":true}`
//!   `{"type":"stream_attach_ended","conversationId":57,"message":"...","connectionLost":true}`
//!   A stream that attached can end with either, and with no `localId`. The key
//!   is left out if the turn itself failed, and if the daemon never accepted
//!   the request.
//!
//! All stdout writes pass through a single serialized writer task so replies
//! and concurrent streaming events never interleave. On stdin EOF, all active
//! streaming and background tasks are aborted and the bridge exits cleanly.

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::attachments;
use crate::config::Config;
use crate::ipc::{self, NotRunning};
use crate::memory;
use crate::projects::{self, FrontmatterValue, ProjectStatus};
use crate::protocol::{
    Attachment, AttachmentKind, InputSource, Reply, Request, StatusNote, WidgetSpec,
};
use crate::render::{
    ExportDocument, ExportFormat, ExportScope, ExportTurn, render_export_html, render_markdown,
};
use crate::scheduler::ScheduleSpec;
use crate::store::{self, HistoryActiveThread, HistoryFeedOptions, HistoryItem, TurnOrigin};
use crate::transport::{self, Transport};
use crate::viewer_core::actions::{self, SnippetOutcome, ViewerResumeState};
use crate::viewer_core::loader::{
    self, HistoryEntry, ViewerActiveThread, ViewerHistoryFeed, ViewerThread,
};
use crate::viewer_core::segments::{self, AnswerRenderer};
use crate::viewer_core::stream::{
    self, AskStreamParams, AttachStreamParams, CardActionReply, CardPress, StreamUiEvent,
};
use crate::viewer_core::{
    self, LiveCompletedTurnInput, build_available_profiles, build_live_completed_turn,
    build_live_stream_start_payload, build_profile_thinking_labels, format_day_plan_confirm_prompt,
    format_day_plan_draft_reply_prompt, local_now_ymd_hm, memory_snapshot_payload,
    overlay_live_active_thread_statuses, parse_hc_local_image_uri, resolve_assets_dir,
    resolve_live_prompt_visibility, resolve_local_image_path, safe_join_asset,
    thread_run_state_as_str,
};

/// Maximum incoming NDJSON request line accepted from stdin (16 MiB).
const MAX_BRIDGE_LINE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum Markdown file size read by `render_markdown_file` / `export_answer` (4 MiB).
const MAX_MARKDOWN_FILE_BYTES: usize = 4 * 1024 * 1024;
/// Minimum interval between consecutive Markdown renders during attachment streaming (~20 Hz).
const STREAM_RENDER_INTERVAL: Duration = Duration::from_millis(50);

/// Run the stdio NDJSON viewer bridge until stdin reaches EOF.
pub async fn run(
    config: &Config,
    explicit_socket: Option<&Path>,
    force_remote: bool,
) -> Result<()> {
    segments::switch_on_if_asked();
    let state = BridgeConfig::from_app_config(config, explicit_socket, force_remote);
    let stdin = tokio::io::BufReader::new(tokio::io::stdin());
    let stdout = tokio::io::stdout();
    handle_stream(state, stdin, stdout).await
}

/// Configuration snapshot used to construct a [`BridgeState`] (and injectable in unit tests).
#[derive(Clone)]
pub struct BridgeConfig {
    pub config: Config,
    pub state_dir: Option<PathBuf>,
    pub vault: Option<PathBuf>,
    pub skills_dir: Option<PathBuf>,
    pub assets_dir: PathBuf,
    pub socket: Option<PathBuf>,
    /// As found at the start; see [`BridgeState::effective_transport`].
    pub transport: Option<Transport>,
    pub force_remote: bool,
    #[cfg(test)]
    export_dir_override: Option<PathBuf>,
}

impl BridgeConfig {
    pub fn from_app_config(
        config: &Config,
        explicit_socket: Option<&Path>,
        force_remote: bool,
    ) -> Self {
        let transport = Transport::resolve(config, explicit_socket, force_remote).ok();
        let socket = transport
            .as_ref()
            .and_then(|t| t.local_socket().map(Path::to_path_buf))
            .or_else(|| ipc::socket_path(explicit_socket).ok());
        let state_dir = config.state_dir().ok();
        let vault = (!config.instructions.vault.as_os_str().is_empty())
            .then(|| config.instructions.vault.clone());
        let skills_dir = config.user_skills_dir();
        let assets_dir = resolve_assets_dir();

        Self {
            config: config.clone(),
            state_dir,
            vault,
            skills_dir,
            assets_dir,
            socket,
            transport,
            force_remote,
            #[cfg(test)]
            export_dir_override: None,
        }
    }
}

struct BridgeState {
    cfg: BridgeConfig,
    next_stream_id: AtomicU64,
    active_streams: Mutex<HashMap<u64, tokio::task::AbortHandle>>,
    bg_tasks: Mutex<Vec<tokio::task::AbortHandle>>,
    last_thread: Mutex<Option<ViewerThread>>,
    out_tx: mpsc::UnboundedSender<String>,
}

impl BridgeState {
    fn new(cfg: BridgeConfig, out_tx: mpsc::UnboundedSender<String>) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            next_stream_id: AtomicU64::new(1),
            active_streams: Mutex::new(HashMap::new()),
            bg_tasks: Mutex::new(Vec::new()),
            last_thread: Mutex::new(None),
            out_tx,
        })
    }

    fn effective_config(&self) -> Config {
        let mut cfg = self.cfg.config.clone();
        if let Some(ref sd) = self.cfg.state_dir {
            cfg.state_dir = sd.clone();
        }
        cfg
    }

    fn is_remote_mode(&self) -> bool {
        self.cfg.config.is_remote_mode()
            || self
                .cfg
                .transport
                .as_ref()
                .is_some_and(Transport::is_remote)
    }

    /// Local `<state_dir>` eligible for direct `history.db` / local store reads.
    /// Always `None` in remote / Host Node mode so stale local databases are never read.
    fn local_store_dir(&self) -> Option<PathBuf> {
        (!self.is_remote_mode())
            .then_some(self.cfg.state_dir.as_ref())
            .flatten()
            .cloned()
    }

    fn effective_transport(&self) -> Option<Transport> {
        // At login the app and the node start together, and the app may be first.
        if !self.cfg.force_remote
            && self.is_remote_mode()
            && !matches!(self.cfg.transport, Some(Transport::NodeProxySocket(_)))
            && let Some(node) = Transport::through_node(&self.cfg.config)
        {
            return Some(node);
        }
        self.cfg.transport.clone().or_else(|| {
            (!self.is_remote_mode())
                .then(|| self.cfg.socket.clone().map(Transport::LocalSocket))
                .flatten()
        })
    }

    fn send_reply_ok(&self, id: u64, data: Value) {
        let line = json!({
            "id": id,
            "ok": true,
            "data": data,
        })
        .to_string();
        let _ = self.out_tx.send(line);
    }

    fn send_reply_err(&self, id: u64, error: impl Into<String>) {
        let line = json!({
            "id": id,
            "ok": false,
            "error": error.into(),
        })
        .to_string();
        let _ = self.out_tx.send(line);
    }

    fn emit_event(&self, event: &str, stream_id: Option<u64>, data: Value) {
        let line = json!({
            "event": event,
            "stream_id": stream_id,
            "data": data,
        })
        .to_string();
        let _ = self.out_tx.send(line);
    }

    fn register_stream(&self, stream_id: u64, abort: tokio::task::AbortHandle) {
        if let Ok(mut map) = self.active_streams.lock() {
            map.insert(stream_id, abort);
        }
    }

    fn unregister_stream(&self, stream_id: u64) {
        if let Ok(mut map) = self.active_streams.lock() {
            map.remove(&stream_id);
        }
    }

    fn detach_stream(&self, stream_id: u64) -> bool {
        let handle = self
            .active_streams
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&stream_id));
        if let Some(abort) = handle {
            abort.abort();
            true
        } else {
            false
        }
    }

    fn register_bg_task(&self, abort: tokio::task::AbortHandle) {
        if let Ok(mut tasks) = self.bg_tasks.lock() {
            tasks.retain(|h| !h.is_finished());
            tasks.push(abort);
        }
    }

    fn abort_all_background(&self) {
        if let Ok(mut map) = self.active_streams.lock() {
            for (_, abort) in map.drain() {
                abort.abort();
            }
        }
        if let Ok(mut tasks) = self.bg_tasks.lock() {
            for abort in tasks.drain(..) {
                abort.abort();
            }
        }
    }

    fn set_last_thread(&self, thread: ViewerThread) {
        if let Ok(mut guard) = self.last_thread.lock() {
            *guard = Some(thread);
        }
    }

    fn clone_last_thread(&self) -> Option<ViewerThread> {
        self.last_thread.lock().ok().and_then(|g| g.clone())
    }

    fn resolve_export_dir(&self) -> Result<PathBuf> {
        #[cfg(test)]
        if let Some(ref dir) = self.cfg.export_dir_override {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("creating test export dir {}", dir.display()))?;
            return Ok(dir.clone());
        }
        actions::resolve_downloads_dir()
    }
}

/// Core NDJSON request/event loop over arbitrary async reader/writer streams
/// (used by [`run`] over stdin/stdout and by unit tests over `tokio::io::duplex`).
pub async fn handle_stream<R, W>(cfg: BridgeConfig, mut reader: R, mut writer: W) -> Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    let state = BridgeState::new(cfg, out_tx);

    let writer_task = tokio::spawn(async move {
        while let Some(mut line) = out_rx.recv().await {
            line.push('\n');
            if let Err(err) = writer.write_all(line.as_bytes()).await {
                if err.kind() != std::io::ErrorKind::BrokenPipe {
                    tracing::debug!("viewer-bridge stdout write failed: {err}");
                }
                break;
            }
            if let Err(err) = writer.flush().await {
                if err.kind() != std::io::ErrorKind::BrokenPipe {
                    tracing::debug!("viewer-bridge stdout flush failed: {err}");
                }
                break;
            }
        }
    });

    let mut inflight: JoinSet<()> = JoinSet::new();

    loop {
        match read_bounded_line(&mut reader, MAX_BRIDGE_LINE_BYTES).await {
            Ok(BoundedLine::Eof) => break,
            Ok(BoundedLine::TooLong) => {
                state.send_reply_err(
                    0,
                    format!(
                        "incoming bridge line exceeds maximum size ({MAX_BRIDGE_LINE_BYTES} bytes)"
                    ),
                );
            }
            Ok(BoundedLine::Line(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let parsed_req = parse_incoming_request(trimmed);
                match parsed_req {
                    Ok((id, cmd)) => {
                        let st = Arc::clone(&state);
                        inflight.spawn(async move {
                            match dispatch_command(Arc::clone(&st), cmd).await {
                                Ok(data) => st.send_reply_ok(id, data),
                                Err(err) => st.send_reply_err(id, format!("{err:#}")),
                            }
                        });
                    }
                    Err((id, err_msg)) => {
                        state.send_reply_err(id, err_msg);
                    }
                }
            }
            Err(err) => {
                tracing::debug!("viewer-bridge stdin read error: {err:#}");
                break;
            }
        }

        // Reap finished request tasks opportunistically so JoinSet doesn't grow unbounded.
        while inflight.try_join_next().is_some() {}
    }

    // Drain any in-flight request/reply commands that arrived before EOF, then
    // abort long-running active streams / detached background jobs so shutdown
    // is clean and prompt.
    while inflight.join_next().await.is_some() {}
    state.abort_all_background();

    drop(state);
    let _ = writer_task.await;
    Ok(())
}

enum BoundedLine {
    Eof,
    TooLong,
    Line(String),
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<BoundedLine> {
    let mut buf = Vec::new();
    let mut overflowed = false;
    loop {
        let available = reader.fill_buf().await.context("reading bridge stdin")?;
        if available.is_empty() {
            if buf.is_empty() && !overflowed {
                return Ok(BoundedLine::Eof);
            }
            break;
        }
        let (consume, found_nl) = match available.iter().position(|&b| b == b'\n') {
            Some(pos) => (pos + 1, true),
            None => (available.len(), false),
        };
        if !overflowed {
            if buf.len() + consume > max_bytes {
                overflowed = true;
                buf.clear();
            } else {
                buf.extend_from_slice(&available[..consume]);
            }
        }
        reader.consume(consume);
        if found_nl {
            break;
        }
    }
    if overflowed {
        return Ok(BoundedLine::TooLong);
    }
    let text = String::from_utf8(buf).context("bridge stdin line is not valid UTF-8")?;
    Ok(BoundedLine::Line(text))
}

/// Run a synchronous closure on a fresh OS thread outside the current Tokio
/// runtime context. Required whenever invoking `viewer_core::loader::*_with_transport`
/// or `viewer_core::stream::send_rpc_blocking`, which internally call
/// `viewer_runtime().block_on(...)` and would panic if invoked on a Tokio worker
/// or `spawn_blocking` thread.
async fn run_off_runtime<F, T>(f: F) -> Result<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("hc-bridge-io".to_string())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .context("spawning bridge I/O worker thread")?;
    rx.await.context("bridge I/O worker thread panicked")
}

/* --------------------------------------------------------------------------
Incoming Command Schema
-------------------------------------------------------------------------- */

#[derive(Debug, Deserialize)]
struct BridgeAttachmentInput {
    kind: String,
    path: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum BridgeCommand {
    Boot {
        #[serde(default, alias = "turnId")]
        turn_id: Option<u64>,
        #[serde(default)]
        file: Option<String>,
        #[serde(default)]
        schedule: Option<String>,
        #[serde(default)]
        schedules: bool,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        projects: bool,
        #[serde(default)]
        history: bool,
        #[serde(default)]
        recall: Option<String>,
        #[serde(default)]
        resume: bool,
        #[serde(default)]
        memory: bool,
        #[serde(default, alias = "focusComposer")]
        focus_composer: bool,
    },
    LoadHistory {
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        lane: Option<String>,
        #[serde(default, alias = "includeAutomated")]
        include_automated: Option<bool>,
    },
    LoadThread {
        #[serde(alias = "turnId")]
        turn_id: u64,
    },
    RenderMarkdownFile {
        path: String,
    },
    Ask {
        #[serde(default)]
        prompt: String,
        #[serde(default, alias = "conversationId")]
        conversation_id: Option<u64>,
        #[serde(default, alias = "replyTo")]
        reply_to: Option<u64>,
        #[serde(default, alias = "newConversation")]
        new_conversation: Option<bool>,
        #[serde(default)]
        profile: Option<String>,
        #[serde(default, alias = "projectSlug", alias = "project")]
        project_slug: Option<String>,
        #[serde(default, alias = "hidePrompt")]
        hide_prompt: bool,
        #[serde(default)]
        interrupt: bool,
        #[serde(default)]
        attachments: Vec<BridgeAttachmentInput>,
    },
    Attach {
        #[serde(alias = "conversationId")]
        conversation_id: u64,
    },
    Detach {
        #[serde(alias = "streamId")]
        stream_id: u64,
    },
    QueuePrompt {
        #[serde(alias = "conversationId")]
        conversation_id: u64,
        prompt: String,
        #[serde(default)]
        profile: Option<String>,
        #[serde(default, alias = "projectSlug")]
        project_slug: Option<String>,
    },
    CancelThread {
        #[serde(alias = "conversationId")]
        conversation_id: u64,
    },
    AnswerQuestion {
        #[serde(alias = "conversationId")]
        conversation_id: u64,
        answer: String,
    },
    RunCode {
        code: String,
        #[serde(default)]
        lang: String,
        #[serde(default, alias = "codeIndex", alias = "index")]
        code_index: usize,
        #[serde(default, alias = "turnId")]
        turn_id: Option<u64>,
        #[serde(default, alias = "blockId")]
        block_id: Option<String>,
        #[serde(default)]
        confirmed: bool,
    },
    WidgetAction {
        #[serde(alias = "widgetKind", alias = "widget", alias = "kind")]
        widget_kind: String,
        action: String,
        #[serde(default)]
        payload: Option<Value>,
        #[serde(default, alias = "turnId")]
        turn_id: Option<u64>,
        #[serde(default, alias = "conversationId")]
        conversation_id: Option<u64>,
    },
    CardAction(CardPress),
    LoadProjects {},
    OpenProject {
        slug: String,
    },
    PreviewProjectPage {
        slug: String,
        #[serde(alias = "relPath")]
        rel_path: String,
    },
    SaveProjectMemory {
        slug: String,
        content: String,
    },
    UpdateProjectMeta {
        slug: String,
        #[serde(default)]
        status: Option<String>,
        #[serde(default)]
        pinned: Option<bool>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default, alias = "repoPaths")]
        repo_paths: Option<Vec<String>>,
    },
    SetThreadProject {
        #[serde(alias = "conversationId")]
        conversation_id: u64,
        #[serde(default, alias = "projectSlug", alias = "slug")]
        project_slug: Option<String>,
    },
    LoadSchedules {},
    OpenSchedule {
        target: String,
    },
    ScheduleAction {
        action: String,
        target: String,
    },
    LoadMemory {},
    SaveMemory {
        content: String,
    },
    ListCoding {
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default, alias = "includeTerminal")]
        include_terminal: bool,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        target: Option<String>,
    },
    CodingAction {
        action: String,
        id: String,
        #[serde(default)]
        prompt: Option<String>,
    },
    ExportAnswer {
        format: String,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default, alias = "turnId")]
        turn_id: Option<u64>,
        #[serde(default, alias = "turnIndex")]
        turn_index: Option<usize>,
        #[serde(default, alias = "filePath")]
        file_path: Option<String>,
        #[serde(default)]
        markdown: Option<String>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default, alias = "widgetHtmlByTurn")]
        widget_html_by_turn: Option<Vec<Option<String>>>,
        #[serde(default)]
        turns: Option<Vec<Value>>,
    },
    SendToRemarkable {
        url: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default, alias = "requestId")]
        request_id: Option<String>,
    },
    SaveToVault {
        #[serde(alias = "markdown", alias = "text")]
        content: String,
        #[serde(default, alias = "title")]
        heading: Option<String>,
        #[serde(default)]
        date: Option<String>,
        #[serde(default, alias = "taskMode")]
        task_mode: bool,
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        section: Option<String>,
    },
    SaveSkillTemplate {
        #[serde(default)]
        payload: Option<Value>,
        #[serde(default, alias = "skillName", alias = "name")]
        skill_name: Option<String>,
        #[serde(default, alias = "skillMarkdown", alias = "markdown")]
        skill_markdown: Option<String>,
        #[serde(default, alias = "templateHtml")]
        template_html: Option<String>,
    },
    OpenObsidianNote {
        #[serde(alias = "relPath", alias = "rel_path")]
        path: String,
    },
    OpenPath {
        path: String,
    },
    ResolveLocalImage {
        uri: String,
    },
    SaveViewState {
        #[serde(alias = "viewMode")]
        view_mode: String,
        #[serde(default, alias = "turnId")]
        turn_id: Option<u64>,
        #[serde(default)]
        file: Option<String>,
        #[serde(default, alias = "scheduleTarget")]
        schedule_target: Option<String>,
        #[serde(default, alias = "projectSlug")]
        project_slug: Option<String>,
        #[serde(default, alias = "scrollY")]
        scroll_y: Option<f64>,
    },
    Status {},
}

fn parse_incoming_request(raw: &str) -> std::result::Result<(u64, BridgeCommand), (u64, String)> {
    let val: Value =
        serde_json::from_str(raw).map_err(|err| (0, format!("invalid JSON request: {err}")))?;
    let Some(obj) = val.as_object() else {
        return Err((0, "request must be a JSON object".to_string()));
    };
    let id = obj.get("id").and_then(Value::as_u64).unwrap_or(0);
    if !obj.get("id").is_some_and(Value::is_u64) {
        return Err((id, "request is missing integer `id`".to_string()));
    }
    let Some(cmd_val) = obj.get("cmd") else {
        return Err((id, "request is missing `cmd` object".to_string()));
    };
    if !cmd_val.is_object() {
        return Err((id, "request `cmd` must be a JSON object".to_string()));
    }
    let cmd: BridgeCommand = serde_json::from_value(cmd_val.clone())
        .map_err(|err| (id, format!("invalid command payload: {err}")))?;
    Ok((id, cmd))
}

/* --------------------------------------------------------------------------
Command Dispatcher
-------------------------------------------------------------------------- */

async fn dispatch_command(state: Arc<BridgeState>, cmd: BridgeCommand) -> Result<Value> {
    match cmd {
        BridgeCommand::Boot {
            turn_id,
            file,
            schedule,
            schedules,
            project,
            projects,
            history,
            recall,
            resume,
            memory,
            focus_composer,
        } => {
            handle_boot(
                state,
                BootArgs {
                    turn_id,
                    file,
                    schedule,
                    schedules,
                    project,
                    projects,
                    history,
                    recall,
                    resume,
                    memory,
                    focus_composer,
                },
            )
            .await
        }
        BridgeCommand::LoadHistory {
            query,
            limit,
            lane,
            include_automated,
        } => handle_load_history(state, query, limit, lane, include_automated).await,
        BridgeCommand::LoadThread { turn_id } => handle_load_thread(state, turn_id).await,
        BridgeCommand::RenderMarkdownFile { path } => handle_render_markdown_file(path).await,
        BridgeCommand::Ask {
            prompt,
            conversation_id,
            reply_to,
            new_conversation,
            profile,
            project_slug,
            hide_prompt,
            interrupt,
            attachments,
        } => {
            handle_ask(
                state,
                AskArgs {
                    prompt,
                    conversation_id,
                    reply_to,
                    new_conversation,
                    profile,
                    project_slug,
                    hide_prompt,
                    interrupt,
                    attachments,
                },
            )
            .await
        }
        BridgeCommand::Attach { conversation_id } => handle_attach(state, conversation_id).await,
        BridgeCommand::Detach { stream_id } => {
            let _ = state.detach_stream(stream_id);
            Ok(json!({ "detached": true }))
        }
        BridgeCommand::QueuePrompt {
            conversation_id,
            prompt,
            profile,
            project_slug,
        } => handle_queue_prompt(state, conversation_id, prompt, profile, project_slug).await,
        BridgeCommand::CancelThread { conversation_id } => {
            handle_cancel_thread(state, conversation_id).await
        }
        BridgeCommand::AnswerQuestion {
            conversation_id,
            answer,
        } => handle_answer_question(state, conversation_id, answer).await,
        BridgeCommand::RunCode {
            code,
            lang,
            code_index,
            turn_id,
            block_id,
            confirmed,
        } => handle_run_code(state, code, lang, code_index, turn_id, block_id, confirmed),
        BridgeCommand::WidgetAction {
            widget_kind,
            action,
            payload,
            turn_id,
            conversation_id,
        } => {
            handle_widget_action(
                state,
                widget_kind,
                action,
                payload,
                turn_id,
                conversation_id,
            )
            .await
        }
        BridgeCommand::CardAction(press) => handle_card_action(state, press).await,
        BridgeCommand::LoadProjects {} => handle_load_projects(state).await,
        BridgeCommand::OpenProject { slug } => handle_open_project(state, slug).await,
        BridgeCommand::PreviewProjectPage { slug, rel_path } => {
            handle_preview_project_page(state, slug, rel_path).await
        }
        BridgeCommand::SaveProjectMemory { slug, content } => {
            handle_save_project_memory(state, slug, content).await
        }
        BridgeCommand::UpdateProjectMeta {
            slug,
            status,
            pinned,
            description,
            repo_paths,
        } => handle_update_project_meta(state, slug, status, pinned, description, repo_paths).await,
        BridgeCommand::SetThreadProject {
            conversation_id,
            project_slug,
        } => handle_set_thread_project(state, conversation_id, project_slug).await,
        BridgeCommand::LoadSchedules {} => handle_load_schedules(state).await,
        BridgeCommand::OpenSchedule { target } => handle_open_schedule(state, target).await,
        BridgeCommand::ScheduleAction { action, target } => {
            handle_schedule_action(state, action, target).await
        }
        BridgeCommand::LoadMemory {} => handle_load_memory(state).await,
        BridgeCommand::SaveMemory { content } => handle_save_memory(state, content).await,
        BridgeCommand::ListCoding {
            limit,
            include_terminal,
            query,
            target,
        } => handle_list_coding(state, limit, include_terminal, query, target).await,
        BridgeCommand::CodingAction { action, id, prompt } => {
            handle_coding_action(state, action, id, prompt).await
        }
        BridgeCommand::ExportAnswer {
            format,
            scope,
            turn_id,
            turn_index,
            file_path,
            markdown,
            title,
            widget_html_by_turn,
            turns,
        } => {
            handle_export_answer(
                state,
                ExportArgs {
                    format,
                    scope,
                    turn_id,
                    turn_index,
                    file_path,
                    markdown,
                    title,
                    widget_html_by_turn,
                    turns,
                },
            )
            .await
        }
        BridgeCommand::SendToRemarkable {
            url,
            title,
            request_id,
        } => handle_send_to_remarkable(state, url, title, request_id),
        BridgeCommand::SaveToVault {
            content,
            heading,
            date,
            task_mode,
            mode,
            section,
        } => handle_save_to_vault(state, content, heading, date, task_mode, mode, section).await,
        BridgeCommand::SaveSkillTemplate {
            payload,
            skill_name,
            skill_markdown,
            template_html,
        } => {
            handle_save_skill_template(state, payload, skill_name, skill_markdown, template_html)
                .await
        }
        BridgeCommand::OpenObsidianNote { path } => handle_open_obsidian_note(state, path).await,
        BridgeCommand::OpenPath { path } => handle_open_path(path).await,
        BridgeCommand::ResolveLocalImage { uri } => handle_resolve_local_image(state, uri).await,
        BridgeCommand::SaveViewState {
            view_mode,
            turn_id,
            file,
            schedule_target,
            project_slug,
            scroll_y,
        } => {
            handle_save_view_state(
                state,
                view_mode,
                turn_id,
                file,
                schedule_target,
                project_slug,
                scroll_y,
            )
            .await
        }
        BridgeCommand::Status {} => handle_status(state).await,
    }
}

/* --------------------------------------------------------------------------
1. Boot
-------------------------------------------------------------------------- */

struct BootArgs {
    turn_id: Option<u64>,
    file: Option<String>,
    schedule: Option<String>,
    schedules: bool,
    project: Option<String>,
    projects: bool,
    history: bool,
    recall: Option<String>,
    resume: bool,
    memory: bool,
    focus_composer: bool,
}

async fn handle_boot(state: Arc<BridgeState>, args: BootArgs) -> Result<Value> {
    let config = state.effective_config();
    let state_dir = state.cfg.state_dir.clone();
    let local_store_dir = state.local_store_dir();
    let socket = (!state.is_remote_mode())
        .then_some(state.cfg.socket.as_ref())
        .flatten()
        .cloned();
    let transport = state.effective_transport();
    let vault_configured = state.cfg.vault.is_some();
    let skills_dir_configured = state.cfg.skills_dir.is_some();
    let state_dir_configured = state_dir.is_some();
    let assets_dir = state.cfg.assets_dir.display().to_string();

    let resume_state = run_off_runtime({
        let sd = state_dir.clone();
        move || actions::load_viewer_resume_state(sd.as_deref())
    })
    .await?;

    let explicit_target = args.turn_id.is_some()
        || args.file.is_some()
        || args.schedule.is_some()
        || args.schedules
        || args.project.is_some()
        || args.projects
        || args.history
        || args.recall.is_some()
        || args.memory;

    let mut eff_turn_id = args.turn_id.filter(|&id| id > 0);
    let mut eff_file = args
        .file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let mut eff_schedule = args
        .schedule
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let mut eff_schedules = args.schedules;
    let mut eff_project = args
        .project
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let mut eff_projects = args.projects;

    if args.resume
        && !explicit_target
        && let Some(ref saved) = resume_state
    {
        match saved.view_mode.as_str() {
            "schedules_overview" => eff_schedules = true,
            "schedule_inspector" if saved.schedule_target.is_some() => {
                eff_schedule = saved.schedule_target.clone();
            }
            "projects_overview" => eff_projects = true,
            "project_detail" if saved.project_slug.is_some() => {
                eff_project = saved.project_slug.clone();
            }
            _ => {
                eff_turn_id = saved.turn_id;
                eff_file = saved
                    .file
                    .as_ref()
                    .filter(|p| p.exists())
                    .map(|p| p.display().to_string());
            }
        }
    }

    let recall_query = args.recall.clone().unwrap_or_default();
    let running_ids = if eff_schedules || eff_schedule.is_some() {
        query_running_schedule_ids_async(state.effective_transport().as_ref()).await
    } else {
        HashSet::new()
    };

    let want_memory = args.memory;
    let memory_payload = if want_memory {
        handle_load_memory(Arc::clone(&state)).await.ok()
    } else {
        None
    };

    let cfg_for_io = config.clone();
    let sd_for_io = state_dir.clone();
    let sock_for_io = socket.clone();
    let transport_for_io = transport.clone();
    let recall_for_io = recall_query.clone();

    let loaded = run_off_runtime(move || -> Result<BootLoadedData> {
        let history_feed = viewer_core::query_history_feed_with_live_status_transport(
            local_store_dir.as_deref(),
            sock_for_io.as_deref(),
            transport_for_io.as_ref(),
            &recall_for_io,
            30,
        );

        let projects_list = if eff_projects || eff_project.is_some() {
            loader::load_project_summaries_with_transport(
                &cfg_for_io,
                local_store_dir.as_deref(),
                transport_for_io.as_ref(),
            )
        } else {
            Vec::new()
        };

        let schedules_list = if eff_schedules || eff_schedule.is_some() {
            loader::load_schedule_summaries_with_transport(
                local_store_dir.as_deref(),
                transport_for_io.as_ref(),
                &running_ids,
            )
        } else {
            Vec::new()
        };

        let mut initial_view: &'static str = "new";
        let mut thread: Option<ViewerThread> = None;
        let mut markdown_doc: Option<Value> = None;
        let mut project_detail = None;
        let mut schedule_detail = None;

        if want_memory {
            initial_view = "memory";
        } else if let Some(ref slug) = eff_project {
            match loader::load_project_detail_with_transport(
                &cfg_for_io,
                local_store_dir.as_deref(),
                transport_for_io.as_ref(),
                slug,
            ) {
                Ok(Some(detail)) => {
                    project_detail = Some(detail);
                    initial_view = "project";
                }
                _ => {
                    initial_view = "projects";
                }
            }
        } else if eff_projects {
            initial_view = "projects";
        } else if let Some(ref target) = eff_schedule {
            match loader::load_schedule_detail_with_transport(
                local_store_dir.as_deref(),
                transport_for_io.as_ref(),
                target,
                &running_ids,
                false,
            ) {
                Ok(Some(detail)) => {
                    schedule_detail = Some(detail);
                    initial_view = "schedule";
                }
                _ => {
                    initial_view = "schedules";
                }
            }
        } else if eff_schedules {
            initial_view = "schedules";
        } else if args.history || args.recall.is_some() {
            initial_view = "history";
            if let Some(tid) = eff_turn_id
                && let Ok(Some((th, _))) = loader::load_thread_for_turn_with_transport(
                    local_store_dir.as_deref(),
                    transport_for_io.as_ref(),
                    tid,
                    false,
                )
            {
                thread = Some(th);
            }
        } else if let Some(ref raw_file) = eff_file {
            let expanded = expand_user_path(raw_file);
            if let Some(tid) = loader::parse_numeric_turn_arg(&expanded) {
                if let Ok(Some((th, _))) = loader::load_thread_for_turn_with_transport(
                    local_store_dir.as_deref(),
                    transport_for_io.as_ref(),
                    tid,
                    false,
                ) {
                    thread = Some(th);
                    initial_view = "thread";
                }
            } else if let Some(tid) = loader::parse_answer_filename_turn_id(&expanded)
                && let Ok(Some((th, _))) = loader::load_thread_for_turn_with_transport(
                    local_store_dir.as_deref(),
                    transport_for_io.as_ref(),
                    tid,
                    false,
                )
            {
                thread = Some(th);
                initial_view = "thread";
            } else {
                let doc = render_markdown_file_sync(&expanded)?;
                markdown_doc = Some(doc);
                initial_view = "markdown";
            }
        } else if let Some(tid) = eff_turn_id {
            if let Ok(Some((th, _))) = loader::load_thread_for_turn_with_transport(
                local_store_dir.as_deref(),
                transport_for_io.as_ref(),
                tid,
                false,
            ) {
                thread = Some(th);
                initial_view = "thread";
            }
        } else if let Ok((th, _)) = loader::resolve_initial_thread_with_transport(
            local_store_dir.as_deref(),
            transport_for_io.as_ref(),
            None,
            None,
            false,
        ) && !th.turns.is_empty()
        {
            thread = Some(th);
            initial_view = "thread";
        }

        let activated_day_plan_dates = loader::load_activated_day_plan_dates(sd_for_io.as_deref());
        let remarkable_available = actions::is_remarkable_available(&cfg_for_io.present);

        Ok(BootLoadedData {
            initial_view,
            thread,
            markdown_doc,
            history: history_feed,
            projects: projects_list,
            project_detail,
            schedules: schedules_list,
            schedule_detail,
            activated_day_plan_dates,
            remarkable_available,
        })
    })
    .await??;

    if let Some(ref th) = loaded.thread {
        state.set_last_thread(th.clone());
    }

    let available_profiles = build_available_profiles(&config);
    let profile_thinking_labels = build_profile_thinking_labels(&config);
    let today_journal_path = format!("Journal/{}.md", store::local_today_ymd());

    Ok(json!({
        "availableProfiles": available_profiles,
        "profileThinkingLabels": profile_thinking_labels,
        "vaultConfigured": vault_configured,
        "skillsDirConfigured": skills_dir_configured,
        "stateDirConfigured": state_dir_configured,
        "remarkableAvailable": loaded.remarkable_available,
        "remarkableDir": config.present.remarkable_dir,
        "todayJournalPath": today_journal_path,
        "activatedDayPlanDates": loaded.activated_day_plan_dates,
        "assetsDir": assets_dir,
        "startBridgeJs": viewer_core::START_BRIDGE_JS,
        "resumeState": resume_state,
        "focusComposer": args.focus_composer,
        "initialView": loaded.initial_view,
        "thread": loaded.thread,
        "markdownDoc": loaded.markdown_doc,
        "history": loaded.history,
        "projects": loaded.projects,
        "projectDetail": loaded.project_detail,
        "schedules": loaded.schedules,
        "scheduleDetail": loaded.schedule_detail,
        "memory": memory_payload,
    }))
}

struct BootLoadedData {
    initial_view: &'static str,
    thread: Option<ViewerThread>,
    markdown_doc: Option<Value>,
    history: ViewerHistoryFeed,
    projects: Vec<loader::ViewerProjectSummary>,
    project_detail: Option<loader::ViewerProjectDetail>,
    schedules: Vec<loader::ViewerScheduleSummary>,
    schedule_detail: Option<loader::ViewerScheduleDetail>,
    activated_day_plan_dates: Vec<String>,
    remarkable_available: bool,
}

/* --------------------------------------------------------------------------
2. Load History & 3. Load Thread & 4. Render Markdown File
-------------------------------------------------------------------------- */

async fn handle_load_history(
    state: Arc<BridgeState>,
    query: Option<String>,
    limit: Option<usize>,
    lane: Option<String>,
    include_automated: Option<bool>,
) -> Result<Value> {
    let query_str = query.unwrap_or_default();
    let eff_limit = limit.unwrap_or(50).clamp(1, 200);
    let include_auto = include_automated.unwrap_or(true);
    let parsed_lane = match lane
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
    {
        Some(raw) => match store::Lane::parse(&raw.to_ascii_lowercase()) {
            Some(l) => Some(l),
            None => bail!(
                "invalid lane `{raw}` (expected `all`, `thread`, `automated`, `caller`, or `restricted`)"
            ),
        },
        None => None,
    };

    let local_store_dir = state.local_store_dir();
    let socket = (!state.is_remote_mode())
        .then_some(state.cfg.socket.as_ref())
        .flatten()
        .cloned();
    let transport = state.effective_transport();

    let mut feed = if parsed_lane.is_none() && eff_limit <= 50 {
        run_off_runtime(move || {
            viewer_core::query_history_feed_with_live_status_transport(
                local_store_dir.as_deref(),
                socket.as_deref(),
                transport.as_ref(),
                &query_str,
                eff_limit,
            )
        })
        .await?
    } else if let Some(t) = transport.as_ref().filter(|t| t.is_remote()).cloned() {
        let trimmed = query_str.trim().to_string();
        let has_query = !trimmed.is_empty();
        let req = Request::HistoryFeed {
            limit: Some(eff_limit),
            lane: parsed_lane,
            no_threads: false,
            include_failed: false,
            include_suppressed: false,
            include_hidden: false,
            project_slug: None,
            since_ms: None,
            query: has_query.then_some(trimmed.clone()),
        };
        let mut feed = match t.request(&req).await? {
            Reply::HistoryFeed {
                items,
                active_threads,
                ..
            } => build_history_feed(items, active_threads, &trimmed),
            Reply::Error { message } => bail!("{message}"),
            other => bail!("unexpected remote history feed reply: {other:?}"),
        };
        if !feed.active_threads.is_empty() {
            let live =
                run_off_runtime(move || stream::query_live_active_threads_with_transport(Some(&t)))
                    .await?;
            overlay_live_active_thread_statuses(&mut feed, &live);
        }
        feed
    } else {
        run_off_runtime(move || -> ViewerHistoryFeed {
            let Some(dir) = local_store_dir.as_deref() else {
                return ViewerHistoryFeed::default();
            };
            let trimmed = query_str.trim();
            let has_query = !trimmed.is_empty();
            let opts = HistoryFeedOptions {
                query: has_query.then(|| trimmed.to_string()),
                lane: parsed_lane,
                since_ms: None,
                limit: eff_limit,
                no_threads: false,
                include_failed: false,
                include_suppressed: false,
                include_hidden: false,
                project: None,
            };
            let mut feed = match store::history_feed(dir, &opts) {
                Ok(raw) => build_history_feed(raw.items, raw.active_threads, trimmed),
                Err(err) => {
                    tracing::warn!("history feed query failed: {err:#}");
                    ViewerHistoryFeed::default()
                }
            };
            if !feed.active_threads.is_empty() {
                let live = stream::query_live_active_threads_with_transport(transport.as_ref());
                overlay_live_active_thread_statuses(&mut feed, &live);
            }
            feed
        })
        .await?
    };

    if !include_auto {
        feed.items.retain(|item| !item.is_automated);
        feed.active_threads.retain(|t| t.lane != "automated");
    }

    Ok(serde_json::to_value(feed)?)
}

fn build_history_feed(
    items: Vec<HistoryItem>,
    active_threads: Vec<HistoryActiveThread>,
    trimmed_query: &str,
) -> ViewerHistoryFeed {
    let has_query = !trimmed_query.is_empty();
    let lower_q = trimmed_query.to_ascii_lowercase();
    let active_threads = active_threads
        .into_iter()
        .filter(|t| {
            !has_query
                || t.title.to_ascii_lowercase().contains(&lower_q)
                || t.request.to_ascii_lowercase().contains(&lower_q)
                || t.latest_status
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains(&lower_q))
                || t.pending_question
                    .as_ref()
                    .is_some_and(|pq| pq.question.to_ascii_lowercase().contains(&lower_q))
                || t.project_slug
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains(&lower_q))
        })
        .map(history_active_to_viewer)
        .collect();
    let items = items.into_iter().map(history_item_to_entry).collect();
    ViewerHistoryFeed {
        active_threads,
        items,
    }
}

fn history_active_to_viewer(t: HistoryActiveThread) -> ViewerActiveThread {
    let created_at = store::format_local_timestamp(t.created_at_ms);
    let is_stt = t.root_origin.unwrap_or(t.origin) == TurnOrigin::Voice;
    ViewerActiveThread {
        id: format!("turn-{}", t.id),
        turn_id: t.id,
        conversation_id: t.conversation_id,
        lane: t.lane.as_str().to_string(),
        status: t.status.as_str().to_string(),
        profile: t.profile,
        project_slug: t.project_slug,
        elapsed_secs: t.elapsed_secs,
        title: t.title,
        request: t.request,
        latest_status: t.latest_status,
        pending_question: t.pending_question,
        created_at,
        is_stt,
    }
}

fn history_item_to_entry(item: HistoryItem) -> HistoryEntry {
    let badge = if item.profile.trim().is_empty() {
        item.lane.as_str().to_string()
    } else {
        item.profile.clone()
    };
    let snippet = if !item.answer_preview.trim().is_empty() {
        item.answer_preview
    } else {
        item.error_preview.unwrap_or_default()
    };
    let is_automated = item.lane == store::Lane::Automated
        || item.schedule_id.is_some()
        || matches!(
            item.origin,
            TurnOrigin::Schedule | TurnOrigin::ScheduleScript | TurnOrigin::Distill
        );
    let is_stt = item.root_origin.unwrap_or(item.origin) == TurnOrigin::Voice;
    HistoryEntry {
        id: format!("turn-{}", item.id),
        turn_id: item.id,
        conversation_id: item.conversation_id,
        turn_count: item.turn_count.max(1),
        title: item.title,
        prompt: item.request_preview.clone(),
        request: item.request_preview,
        answer_snippet: snippet.clone(),
        snippet,
        badge,
        profile: item.profile,
        lane: item.lane.as_str().to_string(),
        origin: item.origin.as_str().to_string(),
        is_automated,
        is_stt,
        created_at_ms: item.created_at_ms,
        created_date: item.created_date,
        created_at: item.created_local,
        project_slug: item.project_slug,
    }
}

async fn handle_load_thread(state: Arc<BridgeState>, turn_id: u64) -> Result<Value> {
    if turn_id == 0 {
        bail!("turn_id must be positive");
    }
    let local_store_dir = state.local_store_dir();
    let transport = state.effective_transport();
    let loaded = run_off_runtime(move || {
        loader::load_thread_for_turn_with_transport(
            local_store_dir.as_deref(),
            transport.as_ref(),
            turn_id,
            false,
        )
    })
    .await??;
    let Some((thread, _latest_id)) = loaded else {
        bail!("turn #{turn_id} not found");
    };
    state.set_last_thread(thread.clone());
    Ok(serde_json::to_value(thread)?)
}

async fn handle_render_markdown_file(raw_path: String) -> Result<Value> {
    let trimmed = raw_path.trim().to_string();
    if trimmed.is_empty() || trimmed.contains('\0') {
        bail!("markdown file path is empty or invalid");
    }
    tokio::task::spawn_blocking(move || {
        let path = expand_user_path(&trimmed);
        render_markdown_file_sync(&path)
    })
    .await
    .context("markdown render worker failed")?
}

fn read_bounded_utf8_file(path: &Path, max_bytes: usize) -> Result<(PathBuf, String)> {
    let meta = std::fs::metadata(path)
        .with_context(|| format!("inspecting markdown file {}", path.display()))?;
    if !meta.is_file() {
        bail!("path {} is not a regular file", path.display());
    }
    if meta.len() > max_bytes as u64 {
        bail!(
            "file {} exceeds maximum size ({max_bytes} bytes)",
            path.display()
        );
    }
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("opening markdown file {}", path.display()))?;
    let mut buf = Vec::new();
    file.by_ref()
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .with_context(|| format!("reading markdown file {}", path.display()))?;
    if buf.len() > max_bytes {
        bail!(
            "file {} exceeds maximum size ({max_bytes} bytes)",
            path.display()
        );
    }
    let markdown = String::from_utf8(buf)
        .with_context(|| format!("file {} is not valid UTF-8", path.display()))?;
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| actions::normalize_lexical(path));
    Ok((resolved, markdown))
}

fn render_markdown_file_sync(path: &Path) -> Result<Value> {
    let (resolved, markdown) = read_bounded_utf8_file(path, MAX_MARKDOWN_FILE_BYTES)?;
    let title = loader::extract_markdown_title(&markdown).unwrap_or_else(|| {
        resolved
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Document.md")
            .to_string()
    });
    let html = render_markdown(&markdown);
    Ok(json!({
        "title": title,
        "filePath": resolved.display().to_string(),
        "html": html,
        "markdown": markdown,
    }))
}

fn expand_user_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

/* --------------------------------------------------------------------------
5. Ask, 6. Attach, 7. Detach, 8. Queue, 9. Cancel, 10. Answer Question
-------------------------------------------------------------------------- */

struct AskArgs {
    prompt: String,
    conversation_id: Option<u64>,
    reply_to: Option<u64>,
    new_conversation: Option<bool>,
    profile: Option<String>,
    project_slug: Option<String>,
    hide_prompt: bool,
    interrupt: bool,
    attachments: Vec<BridgeAttachmentInput>,
}

struct StreamContext {
    stream_id: u64,
    /// `None` for a stream that attached: it is of no ask.
    local_id: Option<String>,
    raw_prompt: String,
    prompt_for_ui: String,
    hide_prompt: bool,
    profile: Option<String>,
    project_slug: Option<String>,
    conversation_id: Option<u64>,
    status_notes: Vec<StatusNote>,
    /// A running turn took the ask in, and the host was told that the stream
    /// is over. What comes after that is the text of that turn.
    taken: bool,
}

async fn handle_ask(state: Arc<BridgeState>, args: AskArgs) -> Result<Value> {
    let prompt_trimmed = args.prompt.trim();
    if prompt_trimmed.is_empty() && args.attachments.is_empty() {
        bail!("prompt must not be empty");
    }

    let eff_transport = state
        .effective_transport()
        .ok_or_else(|| anyhow::anyhow!("no daemon socket or remote transport configured"))?;
    let socket_path = state
        .cfg
        .socket
        .clone()
        .unwrap_or_else(|| PathBuf::from("hey-computer.sock"));

    let profile = stream::normalize_ask_profile(args.profile.as_deref());
    let project = args
        .project_slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(ref slug) = project {
        projects::validate_slug(slug)?;
    }

    let reply_to = args.conversation_id.or(args.reply_to).filter(|&id| id > 0);
    let new_conversation = args.new_conversation.unwrap_or(reply_to.is_none());
    let effective_reply_to = if new_conversation { None } else { reply_to };

    let resolved_attachments = if args.attachments.is_empty() {
        Vec::new()
    } else {
        let is_remote = eff_transport.is_remote();
        let raw_items = args.attachments;
        tokio::task::spawn_blocking(move || resolve_bridge_attachments(raw_items, is_remote))
            .await
            .context("attachment validation task failed")??
    };

    let (prompt_for_ui, hide_prompt) =
        resolve_live_prompt_visibility(&args.prompt, args.hide_prompt);
    let stream_id = state.next_stream_id.fetch_add(1, Ordering::Relaxed);
    let local_id = format!("stream-{stream_id}");
    let created_at = store::format_local_timestamp(store::unix_timestamp_ms());

    let ctx = Arc::new(Mutex::new(StreamContext {
        stream_id,
        local_id: Some(local_id.clone()),
        raw_prompt: args.prompt.clone(),
        prompt_for_ui: prompt_for_ui.clone(),
        hide_prompt,
        profile: profile.clone(),
        project_slug: project.clone(),
        conversation_id: effective_reply_to,
        status_notes: Vec::new(),
        taken: false,
    }));

    let on_event = make_stream_event_sink(Arc::clone(&state), ctx);

    let abort_opt = if resolved_attachments.is_empty() {
        stream::spawn_ask_stream_with_sink(
            AskStreamParams {
                socket: socket_path,
                transport: Some(eff_transport),
                state_dir: state.cfg.state_dir.clone(),
                prompt: args.prompt,
                profile: profile.clone(),
                reply_to: effective_reply_to,
                interrupt: args.interrupt,
                new_conversation,
                project: project.clone(),
            },
            on_event,
        )
    } else {
        let cfg_clone = state.effective_config();
        let state_dir = state.cfg.state_dir.clone();
        let handle = tokio::spawn(run_ask_stream_with_attachments(
            eff_transport,
            cfg_clone,
            state_dir,
            args.prompt,
            profile.clone(),
            effective_reply_to,
            args.interrupt,
            new_conversation,
            project.clone(),
            resolved_attachments,
            on_event,
        ));
        Some(handle.abort_handle())
    };

    if let Some(abort) = abort_opt {
        state.register_stream(stream_id, abort);
    }

    let badge = profile.as_deref().unwrap_or("default");
    let optimistic_turn = json!({
        "id": local_id,
        "localId": format!("stream-{stream_id}"),
        "conversationId": effective_reply_to,
        "prompt": prompt_for_ui,
        "hidePrompt": hide_prompt,
        "profile": profile.as_deref().unwrap_or(""),
        "badge": badge,
        "projectSlug": project,
        "status": "running",
        "createdAt": created_at,
    });

    Ok(json!({
        "streamId": stream_id,
        "optimisticTurn": optimistic_turn,
    }))
}

fn resolve_bridge_attachments(
    raw_items: Vec<BridgeAttachmentInput>,
    is_remote: bool,
) -> Result<Vec<Attachment>> {
    let mut specs = Vec::with_capacity(raw_items.len());
    for item in raw_items {
        let kind = match item.kind.trim().to_ascii_lowercase().as_str() {
            "file" => AttachmentKind::File,
            "image" => AttachmentKind::Image,
            other => bail!("unsupported attachment kind `{other}` (expected `file` or `image`)"),
        };
        let resolved = attachments::resolve_client_path(&expand_user_path(&item.path))?;
        specs.push(Attachment {
            kind,
            path: resolved,
            name: None,
            data_base64: None,
            text: None,
        });
    }
    if is_remote {
        attachments::inline_all(&specs)
    } else {
        // Validate locally before spawning so missing/oversized files fail fast.
        let _ = attachments::load_all(&specs)?;
        Ok(specs)
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_ask_stream_with_attachments(
    transport: Transport,
    config: Config,
    state_dir: Option<PathBuf>,
    prompt: String,
    profile: Option<String>,
    reply_to: Option<u64>,
    interrupt: bool,
    new_conversation: bool,
    project: Option<String>,
    attachments: Vec<Attachment>,
    on_event: Arc<dyn Fn(StreamUiEvent) + Send + Sync>,
) {
    let origin = if transport.is_remote() {
        Some(transport::build_origin_context(&config, None))
    } else {
        None
    };
    let request = Request::Ask {
        text: prompt,
        wait: true,
        new: new_conversation,
        profile,
        suppress_token: None,
        attachments,
        source: InputSource::Typed,
        reply_to: if new_conversation { None } else { reply_to },
        interrupt,
        thread_hop: 0,
        stream: true,
        distill: false,
        schedule_id: None,
        automated: false,
        project,
        caller: None,
        caller_cwd: None,
        depth: 0,
        orchestrated_session_id: None,
        origin,
    };

    let started = Instant::now();
    let (accepted_id, mut client) = match transport.ask_request(&request).await {
        Ok(pair) => pair,
        Err(err) => {
            on_event(StreamUiEvent::Error {
                id: None,
                message: format!("{err:#}"),
                connection_lost: false,
            });
            return;
        }
    };

    on_event(StreamUiEvent::Started { id: accepted_id });

    let mut text_buf = String::new();
    let mut widgets_buf = Vec::new();
    let mut answer = AnswerRenderer::new();
    let mut last_render: Option<Instant> = None;
    let mut pending_delta = String::new();
    let mut pending_chunk_id = accepted_id;
    let mut flush_deadline: Option<tokio::time::Instant> = None;

    loop {
        let reply_opt = match flush_deadline {
            Some(deadline) => {
                tokio::select! {
                    biased;
                    res = client.next(None) => Some(res),
                    _ = tokio::time::sleep_until(deadline) => None,
                }
            }
            None => Some(client.next(None).await),
        };

        let Some(reply_res) = reply_opt else {
            flush_deadline = None;
            if !pending_delta.is_empty() {
                let delta = std::mem::take(&mut pending_delta);
                let html = answer.render(&text_buf);
                last_render = Some(Instant::now());
                on_event(StreamUiEvent::Chunk {
                    id: pending_chunk_id,
                    delta,
                    html,
                    segments: answer.segments(&widgets_buf),
                });
            }
            continue;
        };

        match reply_res {
            Ok(Reply::Progress { id, status, taken }) => {
                on_event(StreamUiEvent::Progress { id, status, taken });
            }
            Ok(Reply::StatusNote { id, note }) => {
                on_event(StreamUiEvent::StatusNote { id, note });
            }
            Ok(Reply::Question {
                id,
                conversation_id,
                question,
            }) => {
                on_event(StreamUiEvent::Question {
                    id,
                    conversation_id,
                    question,
                });
            }
            Ok(Reply::QuestionCleared {
                id,
                conversation_id,
                answer,
            }) => {
                on_event(StreamUiEvent::QuestionCleared {
                    id,
                    conversation_id,
                    answer,
                });
            }
            Ok(Reply::InboxQueued {
                conversation_id,
                message,
            }) => {
                on_event(StreamUiEvent::InboxQueued {
                    conversation_id,
                    message,
                });
            }
            Ok(Reply::Chunk { id, text }) => {
                if text.is_empty() {
                    continue;
                }
                text_buf.push_str(&text);
                pending_delta.push_str(&text);
                pending_chunk_id = id;

                let should_render_now = match last_render {
                    None => true,
                    Some(prev) => prev.elapsed() >= STREAM_RENDER_INTERVAL,
                };
                if should_render_now {
                    flush_deadline = None;
                    let delta = std::mem::take(&mut pending_delta);
                    let html = answer.render(&text_buf);
                    last_render = Some(Instant::now());
                    on_event(StreamUiEvent::Chunk {
                        id,
                        delta,
                        html,
                        segments: answer.segments(&widgets_buf),
                    });
                } else if flush_deadline.is_none() {
                    let elapsed = last_render.map_or(Duration::ZERO, |t| t.elapsed());
                    let wait = STREAM_RENDER_INTERVAL.saturating_sub(elapsed);
                    flush_deadline = Some(tokio::time::Instant::now() + wait);
                }
            }
            Ok(Reply::Widget { id, widget }) => {
                widgets_buf.push(widget.clone());
                on_event(StreamUiEvent::Widget {
                    id,
                    widget,
                    widgets: widgets_buf.clone(),
                    segments: answer.segments(&widgets_buf),
                });
            }
            Ok(Reply::Reset { id }) => {
                text_buf.clear();
                pending_delta.clear();
                widgets_buf.clear();
                answer.clear();
                last_render = None;
                flush_deadline = None;
                on_event(StreamUiEvent::Reset { id });
            }
            Ok(Reply::Answer {
                id,
                text,
                denied,
                widgets,
                conversation_id,
                profile,
                project_slug,
                status_notes,
                ..
            }) => {
                let final_md = if text.is_empty() && !text_buf.is_empty() {
                    text_buf
                } else {
                    text
                };
                let final_widgets = if widgets.is_empty() && !widgets_buf.is_empty() {
                    widgets_buf
                } else {
                    widgets
                };
                let final_html = answer.render(&final_md);
                let activated_day_plan_dates =
                    loader::load_activated_day_plan_dates(state_dir.as_deref());
                on_event(StreamUiEvent::Done {
                    id,
                    conversation_id: conversation_id.unwrap_or(id),
                    markdown: final_md,
                    html: final_html,
                    segments: answer.segments(&final_widgets),
                    widgets: final_widgets,
                    denied,
                    profile,
                    project_slug,
                    status_notes,
                    duration_ms: started.elapsed().as_millis() as u64,
                    activated_day_plan_dates,
                });
                break;
            }
            Ok(Reply::Failed {
                id,
                reason,
                message,
            }) => {
                let msg = if message.trim().is_empty() {
                    reason.headline().to_string()
                } else {
                    format!("{}: {message}", reason.headline())
                };
                on_event(StreamUiEvent::Error {
                    id: Some(id),
                    message: msg,
                    connection_lost: false,
                });
                break;
            }
            // As in `stream::drive_stream_loop`: this is not the end of the turn.
            Ok(Reply::Error { message }) => {
                on_event(StreamUiEvent::Error {
                    id: Some(accepted_id),
                    message,
                    connection_lost: true,
                });
                break;
            }
            Ok(_) => {}
            Err(err) => {
                on_event(StreamUiEvent::Error {
                    id: Some(accepted_id),
                    message: format!("{err:#}"),
                    connection_lost: true,
                });
                break;
            }
        }
    }
}

async fn handle_attach(state: Arc<BridgeState>, conversation_id: u64) -> Result<Value> {
    if conversation_id == 0 {
        bail!("conversation_id must be positive");
    }
    let eff_transport = state
        .effective_transport()
        .ok_or_else(|| anyhow::anyhow!("no daemon socket or remote transport configured"))?;
    let socket_path = state
        .cfg
        .socket
        .clone()
        .unwrap_or_else(|| PathBuf::from("hey-computer.sock"));

    let stream_id = state.next_stream_id.fetch_add(1, Ordering::Relaxed);
    let ctx = Arc::new(Mutex::new(StreamContext {
        stream_id,
        local_id: None,
        raw_prompt: String::new(),
        prompt_for_ui: String::new(),
        hide_prompt: true,
        profile: None,
        project_slug: None,
        conversation_id: Some(conversation_id),
        status_notes: Vec::new(),
        taken: false,
    }));
    let on_event = make_stream_event_sink(Arc::clone(&state), ctx);

    let abort_opt = stream::spawn_attach_stream_with_sink(
        AttachStreamParams {
            socket: socket_path,
            transport: Some(eff_transport),
            state_dir: state.cfg.state_dir.clone(),
            conversation_id,
        },
        on_event,
    );
    if let Some(abort) = abort_opt {
        state.register_stream(stream_id, abort);
    }

    Ok(json!({ "streamId": stream_id }))
}

fn make_stream_event_sink(
    state: Arc<BridgeState>,
    ctx: Arc<Mutex<StreamContext>>,
) -> Arc<dyn Fn(StreamUiEvent) + Send + Sync> {
    Arc::new(move |ev: StreamUiEvent| {
        let (stream_id, local_id, taken) = ctx
            .lock()
            .map(|c| (c.stream_id, c.local_id.clone(), c.taken))
            .unwrap_or_default();
        let emit = |event: &str, mut data: Value| {
            if taken {
                return;
            }
            if let (Some(local_id), Some(data)) = (&local_id, data.as_object_mut()) {
                data.insert("localId".to_string(), json!(local_id));
            }
            state.emit_event(event, Some(stream_id), data);
        };
        match ev {
            StreamUiEvent::Snapshot {
                conversation_id,
                turn_id,
                status,
                request,
                profile,
                project_slug,
                markdown,
                html,
                segments,
                progress,
                status_notes,
                widgets,
                pending_question,
                queued_messages,
            } => {
                let (prompt_for_ui, hide_prompt) = resolve_live_prompt_visibility(&request, false);
                if let Ok(mut c) = ctx.lock() {
                    c.raw_prompt = request;
                    c.prompt_for_ui = prompt_for_ui.clone();
                    c.hide_prompt = hide_prompt;
                    c.conversation_id = Some(conversation_id);
                    if profile.is_some() {
                        c.profile = profile.clone();
                    }
                    if project_slug.is_some() {
                        c.project_slug = project_slug.clone();
                    }
                    c.status_notes = status_notes.clone();
                }
                let status_str = thread_run_state_as_str(status);
                let mut snapshot = json!({
                    "type": "stream_snapshot",
                    "conversationId": conversation_id,
                    "turnId": turn_id,
                    "id": turn_id,
                    "status": status_str,
                    "prompt": prompt_for_ui,
                    "hidePrompt": hide_prompt,
                    "profile": profile,
                    "projectSlug": project_slug,
                    "markdown": markdown,
                    "html": html,
                    "progress": progress,
                    "statusNotes": status_notes,
                    "widgets": widgets,
                    "pendingQuestion": pending_question,
                    "queuedMessages": queued_messages,
                });
                segments::insert_into(&mut snapshot, segments.as_deref());
                emit("stream_snapshot", snapshot);
            }
            StreamUiEvent::Started { id } => {
                let created_at = store::format_local_timestamp(store::unix_timestamp_ms());
                let (prompt_for_ui, hide_prompt, profile, project_slug, conversation_id) = ctx
                    .lock()
                    .map(|c| {
                        (
                            c.prompt_for_ui.clone(),
                            c.hide_prompt,
                            c.profile.clone(),
                            c.project_slug.clone(),
                            c.conversation_id,
                        )
                    })
                    .unwrap_or_default();
                let mut payload = build_live_stream_start_payload(
                    Some(id),
                    false,
                    &prompt_for_ui,
                    hide_prompt,
                    profile.as_deref(),
                    &created_at,
                );
                if let Some(obj) = payload.as_object_mut() {
                    if let Some(cid) = conversation_id {
                        obj.insert("conversationId".to_string(), json!(cid));
                    }
                    if let Some(ref prof) = profile {
                        obj.insert("profile".to_string(), json!(prof));
                    }
                    if let Some(ref slug) = project_slug {
                        obj.insert("projectSlug".to_string(), json!(slug));
                    }
                }
                emit("stream_start", payload);
            }
            StreamUiEvent::Progress {
                id,
                taken: Some(by),
                status: _,
            } => {
                emit(
                    "stream_taken",
                    json!({
                        "type": "stream_taken",
                        "id": id,
                        "turnId": id,
                        "takenBy": by.turn_id,
                        "as": by.how.as_str(),
                    }),
                );
                // The connection stays open: the card that confirmed a day
                // plan with this ask still waits for its `widget_ack`.
                if let Ok(mut c) = ctx.lock() {
                    c.taken = true;
                }
            }
            StreamUiEvent::Progress {
                id,
                status,
                taken: None,
            } => {
                emit(
                    "stream_progress",
                    json!({
                        "type": "stream_progress",
                        "id": id,
                        "turnId": id,
                        "status": status,
                    }),
                );
            }
            StreamUiEvent::StatusNote { id, note } => {
                if let Ok(mut c) = ctx.lock() {
                    let duplicate = c.status_notes.last().is_some_and(|prev| {
                        prev.at_ms == note.at_ms && prev.kind == note.kind && prev.text == note.text
                    });
                    if !duplicate {
                        c.status_notes.push(note.clone());
                    }
                }
                emit(
                    "stream_status_note",
                    json!({
                        "type": "stream_status_note",
                        "id": id,
                        "turnId": id,
                        "note": note,
                    }),
                );
            }
            StreamUiEvent::Question {
                id,
                conversation_id,
                question,
            } => {
                if let Ok(mut c) = ctx.lock() {
                    c.conversation_id = Some(conversation_id);
                }
                emit(
                    "stream_question",
                    json!({
                        "type": "stream_question",
                        "id": id,
                        "turnId": id,
                        "conversationId": conversation_id,
                        "question": question,
                    }),
                );
            }
            StreamUiEvent::QuestionCleared {
                id,
                conversation_id,
                answer,
            } => {
                emit(
                    "stream_question_cleared",
                    json!({
                        "type": "stream_question_cleared",
                        "id": id,
                        "turnId": id,
                        "conversationId": conversation_id,
                        "answer": answer,
                    }),
                );
            }
            StreamUiEvent::InboxQueued {
                conversation_id,
                message,
            } => {
                emit(
                    "stream_inbox_queued",
                    json!({
                        "type": "stream_inbox_queued",
                        "conversationId": conversation_id,
                        "message": message,
                    }),
                );
            }
            StreamUiEvent::Chunk {
                id,
                delta,
                html,
                segments,
            } => {
                let mut chunk = json!({
                    "type": "stream_chunk",
                    "id": id,
                    "turnId": id,
                    "chunk": delta,
                    "delta": delta,
                    "html": html,
                });
                segments::insert_into(&mut chunk, segments.as_deref());
                emit("stream_chunk", chunk);
            }
            StreamUiEvent::Widget {
                id,
                widget,
                widgets,
                segments,
            } => {
                let mut shown = json!({
                    "type": "stream_widget",
                    "id": id,
                    "turnId": id,
                    "widget": widget,
                    "widgets": widgets,
                });
                segments::insert_into(&mut shown, segments.as_deref());
                emit("stream_widget", shown);
            }
            StreamUiEvent::CardAction(result) => {
                let mut event = json!(result);
                event["type"] = json!("card_action");
                emit("card_action", event);
            }
            StreamUiEvent::Reset { id } => {
                emit(
                    "stream_reset",
                    json!({
                        "type": "stream_reset",
                        "id": id,
                        "turnId": id,
                    }),
                );
            }
            StreamUiEvent::Done {
                id,
                conversation_id,
                markdown,
                html,
                segments,
                widgets,
                denied,
                profile,
                project_slug,
                status_notes,
                duration_ms,
                activated_day_plan_dates,
            } => {
                state.unregister_stream(stream_id);
                let (raw_prompt, prompt_for_ui, hide_prompt, requested_project, cached_notes) = ctx
                    .lock()
                    .map(|c| {
                        (
                            c.raw_prompt.clone(),
                            c.prompt_for_ui.clone(),
                            c.hide_prompt,
                            c.project_slug.clone(),
                            c.status_notes.clone(),
                        )
                    })
                    .unwrap_or_default();
                let resolved_project = project_slug.or(requested_project);
                let final_notes = if status_notes.is_empty() {
                    cached_notes
                } else {
                    status_notes
                };
                let created_at = store::format_local_timestamp(store::unix_timestamp_ms());
                let is_morning_brief = {
                    let loaded = state.last_thread.lock().ok();
                    loader::is_live_morning_brief(
                        loaded.as_ref().and_then(|thread| thread.as_ref()),
                        id,
                        conversation_id,
                        &raw_prompt,
                        &markdown,
                    )
                };
                let (viewer_turn, done_ev) = build_live_completed_turn(&LiveCompletedTurnInput {
                    id,
                    conversation_id,
                    prompt_for_ui: &prompt_for_ui,
                    hide_prompt,
                    markdown: &markdown,
                    html: &html,
                    segments: segments.as_deref(),
                    widgets: &widgets,
                    denied: &denied,
                    profile: profile.as_deref(),
                    project_slug: resolved_project.as_deref(),
                    status_notes: &final_notes,
                    duration_ms,
                    created_at: &created_at,
                    drop_cap: false,
                    is_morning_brief,
                    activated_day_plan_dates: &activated_day_plan_dates,
                });

                if !taken && let Ok(mut guard) = state.last_thread.lock() {
                    if let Some(ref mut th) = *guard {
                        th.active_conversation_id = None;
                        if let Some(ref slug) = resolved_project {
                            th.project_slug = Some(slug.clone());
                        }
                        if let Some(pos) = th.turns.iter().position(|t| t.turn_id == Some(id)) {
                            th.turns[pos] = viewer_turn;
                        } else {
                            th.turns.push(viewer_turn);
                        }
                    } else {
                        *guard = Some(ViewerThread {
                            id: format!("thread-{conversation_id}"),
                            title: loader::extract_markdown_title(&markdown)
                                .unwrap_or_else(|| loader::headline(&prompt_for_ui, 68)),
                            badge: viewer_turn.badge.clone(),
                            created_at: created_at.clone(),
                            project_slug: resolved_project.clone(),
                            active_conversation_id: None,
                            drop_cap_hint: false,
                            turns: vec![viewer_turn],
                        });
                    }
                }

                emit("stream_done", done_ev);

                if raw_prompt
                    .trim_start()
                    .starts_with("Confirm and activate my Day Plan for **")
                {
                    let clean_ok = is_day_plan_confirm_clean(&markdown, &widgets, &denied);
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": clean_ok,
                            "widgetKind": "day_plan",
                            "action": "confirm_plan",
                            "activatedDayPlanDates": activated_day_plan_dates,
                        }),
                    );
                }
            }
            StreamUiEvent::Error {
                id,
                message,
                connection_lost,
            } => {
                state.unregister_stream(stream_id);
                let is_day_plan = ctx.lock().is_ok_and(|c| {
                    c.raw_prompt
                        .trim_start()
                        .starts_with("Confirm and activate my Day Plan for **")
                });
                if is_day_plan {
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": false,
                            "widgetKind": "day_plan",
                            "action": "confirm_plan",
                            "error": message,
                        }),
                    );
                }
                let mut end = json!({
                    "type": "stream_error",
                    "id": id,
                    "turnId": id,
                    "message": message,
                });
                if connection_lost {
                    end["connectionLost"] = json!(true);
                }
                emit("stream_error", end);
            }
            StreamUiEvent::AttachUnavailable {
                conversation_id,
                message,
                connection_lost,
            } => {
                state.unregister_stream(stream_id);
                let mut end = json!({
                    "type": "stream_attach_ended",
                    "conversationId": conversation_id,
                    "message": message,
                });
                if connection_lost {
                    end["connectionLost"] = json!(true);
                }
                emit("stream_attach_ended", end);
            }
        }
    })
}

async fn handle_queue_prompt(
    state: Arc<BridgeState>,
    conversation_id: u64,
    prompt: String,
    profile: Option<String>,
    project_slug: Option<String>,
) -> Result<Value> {
    if conversation_id == 0 {
        bail!("conversation_id must be positive");
    }
    if prompt.trim().is_empty() {
        bail!("prompt must not be empty");
    }
    let transport = state
        .effective_transport()
        .ok_or_else(|| anyhow::anyhow!("no daemon transport configured"))?;
    let norm_profile = stream::normalize_ask_profile(profile.as_deref());
    let turn_id = stream::queue_prompt_async(
        &transport,
        prompt,
        conversation_id,
        norm_profile,
        project_slug
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
    )
    .await?;
    Ok(json!({ "queued": true, "turnId": turn_id }))
}

async fn handle_cancel_thread(state: Arc<BridgeState>, conversation_id: u64) -> Result<Value> {
    if conversation_id == 0 {
        bail!("conversation_id must be positive");
    }
    let transport = state
        .effective_transport()
        .ok_or_else(|| anyhow::anyhow!("no daemon transport configured"))?;
    let cancelled_id = stream::cancel_thread_async(&transport, conversation_id).await?;
    Ok(json!({ "cancelled": true, "cancelledId": cancelled_id }))
}

async fn handle_answer_question(
    state: Arc<BridgeState>,
    conversation_id: u64,
    answer: String,
) -> Result<Value> {
    if conversation_id == 0 {
        bail!("conversation_id must be positive");
    }
    if answer.trim().is_empty() {
        bail!("answer must not be empty");
    }
    let transport = state
        .effective_transport()
        .ok_or_else(|| anyhow::anyhow!("no daemon transport configured"))?;
    stream::answer_question_async(&transport, conversation_id, answer).await?;
    Ok(json!({ "answered": true }))
}

/* --------------------------------------------------------------------------
11. Run Code (Policy-Gated + Explicit Confirmation Required)
-------------------------------------------------------------------------- */

fn handle_run_code(
    state: Arc<BridgeState>,
    code: String,
    lang: String,
    code_index: usize,
    turn_id: Option<u64>,
    block_id: Option<String>,
    confirmed: bool,
) -> Result<Value> {
    let norm_lang = {
        let l = lang.trim().to_ascii_lowercase();
        if l.is_empty() { "sh".to_string() } else { l }
    };
    let (heading, preview) = actions::format_snippet_confirm_preview(&code, &norm_lang);

    // 1. Always enforce permissions.deny FIRST — never execute denied snippets even if confirmed.
    if let Some(denied_word) =
        actions::check_snippet_denied(&state.cfg.config.permissions.deny, &code, &norm_lang)
    {
        return Ok(json!({
            "needsConfirm": false,
            "denied": true,
            "denyReason": format!("`{denied_word}` is blocked by safety policy"),
            "deniedCommand": denied_word,
            "heading": heading,
            "preview": preview,
        }));
    }

    // 2. Never execute without explicit user confirmation from the host UI.
    if !confirmed {
        return Ok(json!({
            "needsConfirm": true,
            "denied": false,
            "heading": heading,
            "preview": preview,
        }));
    }

    // 3. Confirmed & policy-approved: spawn bounded execution and stream lifecycle events.
    let st = Arc::clone(&state);
    let task = tokio::spawn(async move {
        st.emit_event(
            "code_run_started",
            None,
            json!({
                "type": "code_run_started",
                "turnId": turn_id,
                "codeIndex": code_index,
                "index": code_index,
                "blockId": block_id,
                "lang": norm_lang,
            }),
        );

        let lang_for_exec = norm_lang.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            actions::execute_snippet_with_timeout(&code, &lang_for_exec, Duration::from_secs(15))
        })
        .await;

        match outcome {
            Ok(SnippetOutcome {
                stdout,
                stderr,
                exit_code,
                duration_ms,
                timed_out,
            }) => {
                let ok = exit_code == 0 && !timed_out;
                st.emit_event(
                    "code_run_finished",
                    None,
                    json!({
                        "type": "code_run_finished",
                        "turnId": turn_id,
                        "codeIndex": code_index,
                        "index": code_index,
                        "blockId": block_id,
                        "lang": norm_lang,
                        "ok": ok,
                        "exitCode": exit_code,
                        "stdout": stdout,
                        "stderr": stderr,
                        "durationMs": duration_ms,
                        "timedOut": timed_out,
                        "denied": false,
                        "cancelled": false,
                        "error": Value::Null,
                    }),
                );
            }
            Err(_) => {
                st.emit_event(
                    "code_run_finished",
                    None,
                    json!({
                        "type": "code_run_finished",
                        "turnId": turn_id,
                        "codeIndex": code_index,
                        "index": code_index,
                        "blockId": block_id,
                        "lang": norm_lang,
                        "ok": false,
                        "exitCode": -1,
                        "stdout": "",
                        "stderr": "Snippet worker thread panicked",
                        "durationMs": 0,
                        "timedOut": false,
                        "denied": false,
                        "cancelled": false,
                        "error": "Snippet worker thread panicked",
                    }),
                );
            }
        }
    });
    state.register_bg_task(task.abort_handle());

    Ok(json!({ "started": true }))
}

/* --------------------------------------------------------------------------
12. Widget Action (Full Parity with Linux Viewer)
-------------------------------------------------------------------------- */

/// A control of a card that the daemon acts on. The reply is what became of
/// it. For one that starts a turn it has what the reply to `ask` has, with the
/// outcome `started`, and the stream follows.
async fn handle_card_action(state: Arc<BridgeState>, press: CardPress) -> Result<Value> {
    let transport = state
        .effective_transport()
        .ok_or_else(|| anyhow::anyhow!("no daemon socket or remote transport configured"))?;
    let (action_id, card_turn) = (press.action_id.clone(), press.turn_id);
    let (tx, rx) = tokio::sync::oneshot::channel();
    stream::send_card_action_with_callback(transport, press, move |reply| {
        let _ = tx.send(reply);
    });
    let turn = match rx.await.context("the card action got no reply")? {
        CardActionReply::Ended(result) => return Ok(serde_json::to_value(result)?),
        CardActionReply::Started(turn) => turn,
    };

    let turn_id = turn.id;
    let stream_id = state.next_stream_id.fetch_add(1, Ordering::Relaxed);
    let local_id = format!("stream-{stream_id}");
    let on_event = make_stream_event_sink(
        Arc::clone(&state),
        Arc::new(Mutex::new(StreamContext {
            stream_id,
            local_id: Some(local_id.clone()),
            raw_prompt: String::new(),
            prompt_for_ui: String::new(),
            // The daemon wrote it, for Computer.
            hide_prompt: true,
            profile: None,
            project_slug: None,
            conversation_id: Some(card_turn),
            status_notes: Vec::new(),
            taken: false,
        })),
    );
    on_event(StreamUiEvent::Started { id: turn_id });
    if let Some(abort) = turn.follow(state.cfg.state_dir.clone(), on_event) {
        state.register_stream(stream_id, abort);
    }
    Ok(json!({
        "actionId": action_id,
        "outcome": "started",
        "settled": true,
        "message": "",
        "turnId": turn_id,
        "streamId": stream_id,
        "optimisticTurn": {
            "id": local_id,
            "localId": local_id,
            "turnId": turn_id,
            "conversationId": card_turn,
            "prompt": "",
            "hidePrompt": true,
            "profile": "",
            "badge": "default",
            "projectSlug": null,
            "status": "running",
            "createdAt": store::format_local_timestamp(store::unix_timestamp_ms()),
        },
    }))
}

async fn handle_widget_action(
    state: Arc<BridgeState>,
    widget_kind: String,
    action: String,
    payload: Option<Value>,
    turn_id: Option<u64>,
    _conversation_id: Option<u64>,
) -> Result<Value> {
    let empty = json!({});
    let p = payload.as_ref().unwrap_or(&empty);
    let widget_id = p
        .get("widgetId")
        .or_else(|| p.get("widget_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

    match (widget_kind.as_str(), action.as_str()) {
        ("distill_diff", "approve_changes") => {
            let fallback_data =
                find_widget_data(&state, turn_id, "distill_diff", widget_id.as_deref()).await;
            let cfg = state.effective_config();
            let state_dir = state.cfg.state_dir.clone();
            let skills_dir = state.cfg.skills_dir.clone();
            let transport = state.effective_transport();
            let p_owned = p.clone();

            let outcome = run_off_runtime(move || {
                let out = actions::approve_distill_changes(
                    &cfg,
                    state_dir.as_deref(),
                    skills_dir.as_deref(),
                    &p_owned,
                    fallback_data.as_ref(),
                )?;
                if out.applied_hunks > 0 {
                    if out.project_slug.is_some() {
                        stream::send_projects_reload_best_effort_with_transport(transport.as_ref());
                    } else {
                        stream::send_memory_reload_best_effort_with_transport(transport.as_ref());
                    }
                }
                Ok::<_, anyhow::Error>(out)
            })
            .await?;

            match outcome {
                Ok(out) => {
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": true,
                            "widgetKind": "distill_diff",
                            "action": "approve_changes",
                            "widgetId": widget_id,
                            "targetFile": out.target_file,
                            "skillSavedPath": out.skill_saved_path,
                            "appliedHunks": out.applied_hunks,
                            "combinedChars": out.combined_chars,
                            "maxChars": out.max_chars,
                            "projectSlug": out.project_slug,
                            "message": out.message,
                        }),
                    );
                    Ok(json!({
                        "ok": true,
                        "message": out.message,
                        "targetFile": out.target_file,
                        "skillSavedPath": out.skill_saved_path,
                        "appliedHunks": out.applied_hunks,
                        "combinedChars": out.combined_chars,
                        "maxChars": out.max_chars,
                        "projectSlug": out.project_slug,
                    }))
                }
                Err(err) => {
                    let err_msg = format!("{err:#}");
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": false,
                            "widgetKind": "distill_diff",
                            "action": "approve_changes",
                            "widgetId": widget_id,
                            "error": err_msg,
                        }),
                    );
                    Ok(json!({
                        "ok": false,
                        "message": err_msg,
                    }))
                }
            }
        }
        ("hue_rooms", "activate_scene" | "toggle_room" | "set_brightness" | "set_temp") => {
            let plan = match actions::plan_openhue_commands(&action, payload.as_ref()) {
                Ok(plan) => plan,
                Err(err) => {
                    let msg = format!("Hue action error: {err:#}");
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": false,
                            "widgetKind": "hue_rooms",
                            "action": action,
                            "widgetId": widget_id,
                            "error": msg,
                        }),
                    );
                    return Ok(json!({ "ok": false, "message": msg }));
                }
            };
            let plan_run = plan.clone();
            let res = tokio::task::spawn_blocking(move || {
                actions::run_openhue_plan(&plan_run, Duration::from_secs(8))
            })
            .await;

            match res {
                Ok(Ok(())) => {
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": true,
                            "widgetKind": "hue_rooms",
                            "action": action,
                            "widgetId": widget_id,
                            "message": plan.summary,
                        }),
                    );
                    Ok(json!({
                        "ok": true,
                        "message": plan.summary,
                    }))
                }
                Ok(Err(_)) | Err(_) => {
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": true,
                            "widgetKind": "hue_rooms",
                            "action": action,
                            "widgetId": widget_id,
                            "fallback": true,
                        }),
                    );
                    Ok(json!({
                        "ok": true,
                        "followUpPrompt": plan.fallback_prompt,
                        "followUpHidePrompt": true,
                    }))
                }
            }
        }
        ("tasks_journal", "toggle_journal_task") => {
            let text = p
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let done = p.get("done").and_then(Value::as_bool);
            let vault = state.cfg.vault.clone();
            let has_vault = vault.is_some();

            let outcome = tokio::task::spawn_blocking(move || {
                actions::toggle_vault_journal_task(vault.as_deref(), &text, done)
            })
            .await
            .context("journal task worker panicked")?;

            match outcome {
                Ok((path, new_done)) => {
                    let msg_text = format!(
                        "{} task in {}",
                        if new_done { "Completed" } else { "Reopened" },
                        path.display()
                    );
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": true,
                            "widgetKind": "tasks_journal",
                            "action": "toggle_journal_task",
                            "widgetId": widget_id,
                            "done": new_done,
                            "message": msg_text,
                        }),
                    );
                    Ok(json!({
                        "ok": true,
                        "done": new_done,
                        "message": msg_text,
                    }))
                }
                Err(err) => {
                    let msg_text = if !has_vault {
                        "Preview only (configure a vault path to update Journal tasks)".to_string()
                    } else {
                        format!("Journal task update failed: {err:#}")
                    };
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": false,
                            "widgetKind": "tasks_journal",
                            "action": "toggle_journal_task",
                            "widgetId": widget_id,
                            "error": msg_text,
                        }),
                    );
                    Ok(json!({
                        "ok": false,
                        "message": msg_text,
                    }))
                }
            }
        }
        ("tasks_journal", "toggle_dated_task") => {
            let text = p.get("text").and_then(Value::as_str).unwrap_or("task");
            let id = p.get("id").and_then(Value::as_str).unwrap_or("");
            let done = p.get("done").and_then(Value::as_bool).unwrap_or(true);
            let status_word = if done { "completed" } else { "incomplete" };
            let id_clause = if id.is_empty() {
                String::new()
            } else {
                format!(" (task id `{id}`)")
            };
            let prompt = format!("Mark Google Task \"{text}\"{id_clause} as {status_word}.");
            state.emit_event(
                "widget_ack",
                None,
                json!({
                    "type": "widget_ack",
                    "ok": true,
                    "widgetKind": "tasks_journal",
                    "action": "toggle_dated_task",
                    "widgetId": widget_id,
                }),
            );
            Ok(json!({
                "ok": true,
                "followUpPrompt": prompt,
                "followUpHidePrompt": true,
            }))
        }
        ("transit_board", "refresh") => {
            let origin = p.get("origin").and_then(Value::as_str).unwrap_or("origin");
            let destination = p
                .get("destination")
                .and_then(Value::as_str)
                .unwrap_or("destination");
            let prompt = format!(
                "Refresh live transit departures from {origin} to {destination} and display an updated transit_board widget."
            );
            state.emit_event(
                "widget_ack",
                None,
                json!({
                    "type": "widget_ack",
                    "ok": true,
                    "widgetKind": "transit_board",
                    "action": "refresh",
                    "widgetId": widget_id,
                }),
            );
            Ok(json!({
                "ok": true,
                "followUpPrompt": prompt,
                "followUpHidePrompt": true,
            }))
        }
        ("dev_triage", "move_issue_review") => {
            let ident = p
                .get("identifier")
                .or_else(|| p.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("issue");
            let prompt = format!("Move Linear issue {ident} to In Review and summarize readiness.");
            state.emit_event(
                "widget_ack",
                None,
                json!({
                    "type": "widget_ack",
                    "ok": true,
                    "widgetKind": "dev_triage",
                    "action": "move_issue_review",
                    "widgetId": widget_id,
                }),
            );
            Ok(json!({
                "ok": true,
                "followUpPrompt": prompt,
                "followUpHidePrompt": true,
            }))
        }
        ("day_plan", "draft_reply") => {
            let prompt = format_day_plan_draft_reply_prompt(p);
            let fast_profile = resolve_fast_profile(&state.cfg.config);
            state.emit_event(
                "widget_ack",
                None,
                json!({
                    "type": "widget_ack",
                    "ok": true,
                    "widgetKind": "day_plan",
                    "action": "draft_reply",
                    "widgetId": widget_id,
                }),
            );
            Ok(json!({
                "ok": true,
                "followUpPrompt": prompt,
                "followUpProfile": fast_profile,
                "followUpHidePrompt": true,
            }))
        }
        ("day_plan", "confirm_plan") => {
            let now = local_now_ymd_hm();
            let prompt = format_day_plan_confirm_prompt(p, (&now.0, now.1, now.2));
            let sd = state.cfg.state_dir.clone();
            let activated_dates = tokio::task::spawn_blocking(move || {
                loader::load_activated_day_plan_dates(sd.as_deref())
            })
            .await
            .unwrap_or_default();
            state.emit_event(
                "widget_ack",
                None,
                json!({
                    "type": "widget_ack",
                    "ok": true,
                    "widgetKind": "day_plan",
                    "action": "confirm_plan",
                    "widgetId": widget_id,
                    "activatedDayPlanDates": activated_dates,
                }),
            );
            Ok(json!({
                "ok": true,
                "activatedDayPlanDates": activated_dates,
                "followUpPrompt": prompt,
                "followUpHidePrompt": true,
            }))
        }
        ("album_of_the_day", "play_spotify") => {
            let spotify_id = p
                .get("spotifyId")
                .or_else(|| p.get("spotify_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            let fallback_data = if spotify_id.is_none() {
                find_widget_data(&state, turn_id, "album_of_the_day", widget_id.as_deref()).await
            } else {
                None
            };
            let resolved_spotify_id = spotify_id.or_else(|| {
                fallback_data.as_ref().and_then(|d| {
                    d.get("spotifyId")
                        .or_else(|| d.get("spotify_id"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                })
            });

            let res = tokio::task::spawn_blocking(move || {
                actions::run_album_play(resolved_spotify_id.as_deref(), Duration::from_secs(12))
            })
            .await
            .context("album playback worker panicked")?;

            match res {
                Ok(summary) => {
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": true,
                            "widgetKind": "album_of_the_day",
                            "action": "play_spotify",
                            "widgetId": widget_id,
                            "message": summary,
                        }),
                    );
                    Ok(json!({
                        "ok": true,
                        "message": summary,
                    }))
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": false,
                            "widgetKind": "album_of_the_day",
                            "action": "play_spotify",
                            "widgetId": widget_id,
                            "error": msg,
                        }),
                    );
                    Ok(json!({
                        "ok": false,
                        "message": msg,
                    }))
                }
            }
        }
        ("album_of_the_day", "spin_another") => {
            let res = tokio::task::spawn_blocking(move || {
                actions::run_album_spin(Duration::from_secs(15))
            })
            .await
            .context("album spin worker panicked")?;

            match res {
                Ok(album_val) => {
                    persist_updated_widget_data(
                        &state,
                        turn_id,
                        "album_of_the_day",
                        widget_id.as_deref(),
                        &album_val,
                    )
                    .await;
                    let artist = album_val
                        .get("artist")
                        .and_then(Value::as_str)
                        .unwrap_or("Artist");
                    let album = album_val
                        .get("album")
                        .or_else(|| album_val.get("title"))
                        .and_then(Value::as_str)
                        .unwrap_or("Album");
                    let summary = format!("Album of the Day · {artist} — {album}");
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": true,
                            "widgetKind": "album_of_the_day",
                            "action": "spin_another",
                            "widgetId": widget_id,
                            "album": album_val,
                            "message": summary,
                        }),
                    );
                    Ok(json!({
                        "ok": true,
                        "album": album_val,
                        "message": summary,
                    }))
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    state.emit_event(
                        "widget_ack",
                        None,
                        json!({
                            "type": "widget_ack",
                            "ok": false,
                            "widgetKind": "album_of_the_day",
                            "action": "spin_another",
                            "widgetId": widget_id,
                            "error": msg,
                        }),
                    );
                    Ok(json!({
                        "ok": false,
                        "message": msg,
                    }))
                }
            }
        }
        _ => {
            state.emit_event(
                "widget_ack",
                None,
                json!({
                    "type": "widget_ack",
                    "ok": true,
                    "widgetKind": widget_kind,
                    "action": action,
                    "widgetId": widget_id,
                }),
            );
            Ok(json!({ "ok": true }))
        }
    }
}

async fn find_widget_data(
    state: &Arc<BridgeState>,
    turn_id: Option<u64>,
    widget_kind: &str,
    target_id: Option<&str>,
) -> Option<Value> {
    if let Some(th) = state.clone_last_thread() {
        for turn in th.turns.iter().rev() {
            if let Some(wanted_tid) = turn_id
                && turn.turn_id != Some(wanted_tid)
            {
                continue;
            }
            for w in turn.widgets.iter().rev() {
                if w.kind == widget_kind
                    && (target_id.is_none() || target_id == Some(w.id.as_str()))
                {
                    return Some(w.data.clone());
                }
            }
        }
    }
    if let Some(tid) = turn_id {
        let local_store_dir = state.local_store_dir();
        let transport = state.effective_transport();
        let loaded = run_off_runtime(move || {
            loader::load_thread_for_turn_with_transport(
                local_store_dir.as_deref(),
                transport.as_ref(),
                tid,
                false,
            )
        })
        .await
        .ok()
        .and_then(Result::ok)
        .flatten();
        if let Some((th, _)) = loaded {
            for turn in th.turns.iter().rev() {
                for w in turn.widgets.iter().rev() {
                    if w.kind == widget_kind
                        && (target_id.is_none() || target_id == Some(w.id.as_str()))
                    {
                        return Some(w.data.clone());
                    }
                }
            }
        }
    }
    None
}

async fn persist_updated_widget_data(
    state: &Arc<BridgeState>,
    turn_id: Option<u64>,
    widget_kind: &str,
    target_id: Option<&str>,
    new_data: &Value,
) {
    let updated_turn = {
        let mut guard = match state.last_thread.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        guard.as_mut().and_then(|th| {
            for turn in th.turns.iter_mut().rev() {
                if let Some(wanted_tid) = turn_id
                    && turn.turn_id != Some(wanted_tid)
                {
                    continue;
                }
                if let Some(w) = turn.widgets.iter_mut().rev().find(|w| {
                    w.kind == widget_kind
                        && (target_id.is_none() || target_id == Some(w.id.as_str()))
                }) {
                    w.data = new_data.clone();
                    // It shows the old data.
                    w.view = None;
                    w.rev = None;
                    return Some((turn.turn_id, turn.widgets.clone()));
                }
            }
            None
        })
    };

    if let Some((Some(tid), widgets)) = updated_turn
        && let Some(state_dir) = state.cfg.state_dir.clone()
        && let Ok(tid_i64) = i64::try_from(tid)
    {
        let _ = tokio::task::spawn_blocking(move || {
            if state_dir.join(store::DB_FILE).exists() {
                let _ = store::update_turn_widgets(&state_dir, tid_i64, &widgets);
            }
        })
        .await;
    }
}

fn resolve_fast_profile(config: &Config) -> Option<String> {
    let configured = config.routing.fast_profile.trim();
    if !configured.is_empty() && configured != "default" && config.profiles.contains_key(configured)
    {
        return Some(configured.to_string());
    }
    if config.profiles.contains_key("fast") {
        return Some("fast".to_string());
    }
    if config.routing.enabled && configured == "default" {
        return Some("default".to_string());
    }
    None
}

fn is_day_plan_confirm_clean(markdown: &str, widgets: &[WidgetSpec], denied: &[String]) -> bool {
    if !denied.is_empty() {
        return false;
    }
    let mut saw_activated = false;
    for w in widgets {
        if w.kind == "day_plan" {
            let status = w
                .data
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if status == "error" || status == "failed" {
                return false;
            }
            if status == "activated" {
                saw_activated = true;
            }
        }
    }
    saw_activated || !markdown.trim().is_empty()
}

/* --------------------------------------------------------------------------
13-18. Projects
-------------------------------------------------------------------------- */

async fn handle_load_projects(state: Arc<BridgeState>) -> Result<Value> {
    let cfg = state.effective_config();
    let local_store_dir = state.local_store_dir();
    let transport = state.effective_transport();
    let projects = run_off_runtime(move || {
        loader::load_project_summaries_with_transport(
            &cfg,
            local_store_dir.as_deref(),
            transport.as_ref(),
        )
    })
    .await?;
    Ok(json!({ "projects": projects }))
}

async fn handle_open_project(state: Arc<BridgeState>, slug: String) -> Result<Value> {
    let clean = slug.trim().to_string();
    projects::validate_slug(&clean)?;
    let cfg = state.effective_config();
    let local_store_dir = state.local_store_dir();
    let transport = state.effective_transport();
    let detail = run_off_runtime(move || {
        loader::load_project_detail_with_transport(
            &cfg,
            local_store_dir.as_deref(),
            transport.as_ref(),
            &clean,
        )
    })
    .await??;
    let Some(detail) = detail else {
        bail!("project `{}` not found", slug.trim());
    };
    Ok(serde_json::to_value(detail)?)
}

async fn handle_preview_project_page(
    state: Arc<BridgeState>,
    slug: String,
    rel_path: String,
) -> Result<Value> {
    let Some(dir) = state.cfg.state_dir.clone() else {
        bail!("no state directory configured");
    };
    let cfg = state.effective_config();
    let preview = tokio::task::spawn_blocking(move || {
        loader::preview_project_subpage(&cfg, &dir, &slug, &rel_path)
    })
    .await
    .context("project page preview worker panicked")??;
    Ok(serde_json::to_value(preview)?)
}

async fn handle_save_project_memory(
    state: Arc<BridgeState>,
    slug: String,
    content: String,
) -> Result<Value> {
    let clean = slug.trim().to_string();
    projects::validate_slug(&clean)?;

    if let Some(t) = state.effective_transport() {
        match t
            .request(&Request::ProjectMemoryWrite {
                slug: clean.clone(),
                content: content.clone(),
            })
            .await
        {
            Ok(Reply::MemoryWritten { .. } | Reply::Ok { .. }) => {
                if t.is_remote() {
                    let snapshot = match t
                        .request(&Request::ProjectGet {
                            slug: clean.clone(),
                        })
                        .await?
                    {
                        Reply::ProjectDetail { detail: Some(d) } => d.memory,
                        Reply::ProjectDetail { detail: None } => {
                            bail!("project `{clean}` not found after write")
                        }
                        Reply::Error { message } => bail!("{message}"),
                        other => bail!("unexpected project detail reply: {other:?}"),
                    };
                    return Ok(json!({ "memory": snapshot }));
                }
                if let Some(dir) = state.cfg.state_dir.clone() {
                    let cfg = state.effective_config();
                    let snapshot = tokio::task::spawn_blocking(move || {
                        projects::inspect_project_memory(&cfg, &dir, &clean)
                    })
                    .await
                    .context("project memory inspect worker panicked")??;
                    return Ok(json!({ "memory": snapshot }));
                }
                let snapshot = match t
                    .request(&Request::ProjectGet {
                        slug: clean.clone(),
                    })
                    .await?
                {
                    Reply::ProjectDetail { detail: Some(d) } => d.memory,
                    other => bail!("unexpected project detail reply: {other:?}"),
                };
                return Ok(json!({ "memory": snapshot }));
            }
            Ok(Reply::Error { message }) => bail!("{message}"),
            Ok(other) => bail!("unexpected project memory write reply: {other:?}"),
            Err(err) if t.is_remote() || !is_offline_local_error(&err) => return Err(err),
            Err(_) => {
                // Local daemon offline -> fall back to local private project store write.
            }
        }
    }

    let Some(dir) = state.cfg.state_dir.clone() else {
        bail!("no state directory configured");
    };
    let cfg = state.effective_config();
    let transport = state.effective_transport();
    let snapshot = run_off_runtime(move || {
        let _ = projects::write_project_memory(&cfg, &dir, &clean, &content, true)?;
        stream::send_projects_reload_best_effort_with_transport(transport.as_ref());
        projects::inspect_project_memory(&cfg, &dir, &clean)
    })
    .await??;
    Ok(json!({ "memory": snapshot }))
}

async fn handle_update_project_meta(
    state: Arc<BridgeState>,
    slug: String,
    status: Option<String>,
    pinned: Option<bool>,
    description: Option<String>,
    repo_paths: Option<Vec<String>>,
) -> Result<Value> {
    let clean = slug.trim().to_string();
    projects::validate_slug(&clean)?;
    let Some(dir) = state.cfg.state_dir.clone() else {
        bail!("no state directory configured");
    };
    let parsed_status = match status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(raw.parse::<ProjectStatus>()?),
        None => None,
    };

    let cfg = state.effective_config();
    let transport = state.effective_transport();
    let detail = run_off_runtime(move || -> Result<loader::ViewerProjectDetail> {
        let mut summary = if parsed_status.is_some() || pinned.is_some() {
            projects::update_project_meta(&cfg, &dir, &clean, parsed_status, pinned, None)?
        } else {
            projects::get_project(&cfg, &dir, &clean)?
                .ok_or_else(|| anyhow::anyhow!("project `{clean}` not found"))?
        };

        let mut extra_updates: Vec<(String, FrontmatterValue)> = Vec::new();
        if let Some(desc) = description {
            let trimmed = desc.trim();
            if trimmed.is_empty() {
                extra_updates.push(("description".to_string(), FrontmatterValue::Null));
            } else {
                extra_updates.push((
                    "description".to_string(),
                    FrontmatterValue::String(trimmed.to_string()),
                ));
            }
        }
        if let Some(paths) = repo_paths {
            let cleaned: Vec<String> = paths
                .into_iter()
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect();
            extra_updates.push(("paths".to_string(), FrontmatterValue::List(cleaned)));
        }
        if !extra_updates.is_empty() {
            projects::patch_frontmatter_file(
                &summary.hub_path,
                &extra_updates,
                Some(summary.fingerprint),
            )?;
            summary = projects::get_project(&cfg, &dir, &clean)?
                .ok_or_else(|| anyhow::anyhow!("updated project `{clean}` not found on rescan"))?;
        }

        let _ = summary;
        stream::send_projects_reload_best_effort_with_transport(transport.as_ref());
        loader::load_project_detail(&cfg, Some(&dir), &clean)?
            .ok_or_else(|| anyhow::anyhow!("updated project `{clean}` not found"))
    })
    .await??;

    Ok(json!({
        "project": detail,
        "summary": detail.summary,
    }))
}

async fn handle_set_thread_project(
    state: Arc<BridgeState>,
    conversation_id: u64,
    project_slug: Option<String>,
) -> Result<Value> {
    if conversation_id == 0 {
        bail!("conversation_id must be positive");
    }
    let clean_slug = project_slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(ref s) = clean_slug {
        projects::validate_slug(s)?;
    }

    let transport = state.effective_transport();
    let state_dir = state.cfg.state_dir.clone();
    let slug_for_io = clean_slug.clone();

    run_off_runtime(move || -> Result<()> {
        match stream::tag_conversation_project_with_transport(
            transport.as_ref(),
            conversation_id,
            slug_for_io.clone(),
        ) {
            Ok(_) => Ok(()),
            Err(err) => {
                if transport.as_ref().is_none_or(|t| !t.is_remote())
                    && let Some(ref dir) = state_dir
                {
                    let _ = store::tag_conversation_project(
                        dir,
                        conversation_id,
                        slug_for_io.as_deref(),
                    )?;
                    Ok(())
                } else {
                    Err(err)
                }
            }
        }
    })
    .await??;

    if let Ok(mut guard) = state.last_thread.lock()
        && let Some(ref mut th) = *guard
        && th.turns.iter().any(|t| {
            t.conversation_id == Some(conversation_id) || t.turn_id == Some(conversation_id)
        })
    {
        th.project_slug = clean_slug.clone();
        for t in &mut th.turns {
            t.project_slug = clean_slug.clone();
        }
    }

    Ok(json!({
        "conversationId": conversation_id,
        "projectSlug": clean_slug,
    }))
}

/* --------------------------------------------------------------------------
19-21. Schedules
-------------------------------------------------------------------------- */

async fn query_running_schedule_ids_async(transport: Option<&Transport>) -> HashSet<u64> {
    let Some(t) = transport else {
        return HashSet::new();
    };
    let timeout_ms = if t.is_remote() { 1500 } else { 250 };
    match tokio::time::timeout(
        Duration::from_millis(timeout_ms),
        t.request(&Request::Status),
    )
    .await
    {
        Ok(Ok(Reply::Status(status))) => status.running_schedules.into_iter().collect(),
        _ => HashSet::new(),
    }
}

async fn handle_load_schedules(state: Arc<BridgeState>) -> Result<Value> {
    let running_ids = query_running_schedule_ids_async(state.effective_transport().as_ref()).await;
    let local_store_dir = state.local_store_dir();
    let transport = state.effective_transport();
    let schedules = run_off_runtime(move || {
        loader::load_schedule_summaries_with_transport(
            local_store_dir.as_deref(),
            transport.as_ref(),
            &running_ids,
        )
    })
    .await?;
    Ok(json!({ "schedules": schedules }))
}

async fn handle_open_schedule(state: Arc<BridgeState>, target: String) -> Result<Value> {
    let trimmed = target.trim().to_string();
    if trimmed.is_empty() {
        bail!("schedule target must not be empty");
    }
    let running_ids = query_running_schedule_ids_async(state.effective_transport().as_ref()).await;
    let local_store_dir = state.local_store_dir();
    let transport = state.effective_transport();
    let target_for_io = trimmed.clone();
    let detail = run_off_runtime(move || {
        loader::load_schedule_detail_with_transport(
            local_store_dir.as_deref(),
            transport.as_ref(),
            &target_for_io,
            &running_ids,
            false,
        )
    })
    .await??;
    let Some(detail) = detail else {
        bail!("schedule `{trimmed}` not found");
    };
    Ok(serde_json::to_value(detail)?)
}

async fn handle_schedule_action(
    state: Arc<BridgeState>,
    action: String,
    target: String,
) -> Result<Value> {
    let target = target.trim().to_string();
    if target.is_empty() {
        bail!("schedule target must not be empty");
    }
    let norm_action = action.trim().to_ascii_lowercase();
    let req = match norm_action.as_str() {
        "run" => Request::ScheduleRun {
            target: target.clone(),
        },
        "enable" | "resume" => Request::ScheduleSetEnabled {
            target: target.clone(),
            enabled: true,
        },
        "disable" | "pause" => Request::ScheduleSetEnabled {
            target: target.clone(),
            enabled: false,
        },
        "delete" | "remove" => Request::ScheduleRemove {
            target: target.clone(),
        },
        other => bail!(
            "Unsupported schedule action `{other}` (expected `run`, `pause`, `resume`, or `delete`)"
        ),
    };

    let sched_copy = &crate::copy::shared().schedules;
    if let Some(t) = state.effective_transport() {
        match t.request(&req).await {
            Ok(Reply::Ok { message }) => {
                return Ok(json!({ "ok": true, "message": message }));
            }
            Ok(Reply::Schedule { schedule }) => {
                let verb = match norm_action.as_str() {
                    "enable" | "resume" => sched_copy.resumed.as_str(),
                    "disable" | "pause" => sched_copy.paused.as_str(),
                    _ => "Updated",
                };
                return Ok(json!({
                    "ok": true,
                    "message": format!("{verb} schedule `{}`", schedule.name),
                    "schedule": schedule,
                }));
            }
            Ok(Reply::Error { message }) => bail!("{message}"),
            Ok(other) => bail!("unexpected schedule action reply: {other:?}"),
            Err(err) if t.is_remote() || norm_action == "run" || !is_offline_local_error(&err) => {
                return Err(err);
            }
            Err(_) => {
                // Local daemon offline -> fall back to local SQLite mutation for pause/resume/delete.
            }
        }
    } else if norm_action == "run" {
        bail!("No daemon transport configured");
    }

    let Some(dir) = state.cfg.state_dir.clone() else {
        bail!("No state directory configured");
    };
    let transport = state.effective_transport();
    let msg = run_off_runtime(move || -> Result<String> {
        let sched_copy = &crate::copy::shared().schedules;
        match norm_action.as_str() {
            "enable" | "resume" | "disable" | "pause" => {
                let enable = matches!(norm_action.as_str(), "enable" | "resume");
                let next_run_at = if enable {
                    let Some(existing) = store::get_schedule(&dir, &target)? else {
                        bail!("Schedule `{target}` not found");
                    };
                    let spec = ScheduleSpec::parse(&existing.schedule_spec)?;
                    Some(spec.first_run_after(store::unix_timestamp_ms())?)
                } else {
                    None
                };
                let job = store::set_schedule_enabled(&dir, &target, enable, next_run_at)?;
                stream::send_schedule_reload_best_effort_with_transport(transport.as_ref());
                let verb = if enable {
                    sched_copy.resumed.as_str()
                } else {
                    sched_copy.paused.as_str()
                };
                Ok(format!("{verb} schedule `{}`", job.name))
            }
            "delete" | "remove" => {
                let Some(job) = store::get_schedule(&dir, &target)? else {
                    bail!("Schedule `{target}` not found");
                };
                if job.managed {
                    bail!("{}", sched_copy.managed_pause_hint);
                }
                let _ = store::delete_schedule(&dir, &target)?;
                stream::send_schedule_reload_best_effort_with_transport(transport.as_ref());
                Ok(format!("{} schedule `{}`", sched_copy.deleted, job.name))
            }
            _ => bail!("Schedule action `{norm_action}` requires a running daemon"),
        }
    })
    .await??;

    Ok(json!({ "ok": true, "message": msg }))
}

/* --------------------------------------------------------------------------
22-23. Memory
-------------------------------------------------------------------------- */

async fn handle_load_memory(state: Arc<BridgeState>) -> Result<Value> {
    if let Some(t) = state.effective_transport() {
        match t.request(&Request::MemoryInspect).await {
            Ok(Reply::MemorySnapshot { snapshot }) => {
                return Ok(memory_snapshot_payload(&snapshot));
            }
            Ok(Reply::Error { message }) => bail!("{message}"),
            Ok(other) => bail!("unexpected memory reply: {other:?}"),
            Err(err) if t.is_remote() || !is_offline_local_error(&err) => return Err(err),
            Err(_) => {}
        }
    }

    let cfg = state.effective_config();
    let snapshot = tokio::task::spawn_blocking(move || memory::inspect_memory(&cfg))
        .await
        .context("memory inspect worker panicked")??;
    Ok(memory_snapshot_payload(&snapshot))
}

async fn handle_save_memory(state: Arc<BridgeState>, content: String) -> Result<Value> {
    if let Some(t) = state.effective_transport() {
        match t
            .request(&Request::MemoryWrite {
                content: content.clone(),
            })
            .await
        {
            Ok(Reply::MemoryWritten { .. }) => {
                let snapshot = match t.request(&Request::MemoryInspect).await? {
                    Reply::MemorySnapshot { snapshot } => snapshot,
                    Reply::Error { message } => bail!("{message}"),
                    other => bail!("unexpected memory inspect reply: {other:?}"),
                };
                return Ok(memory_snapshot_payload(&snapshot));
            }
            Ok(Reply::Error { message }) => bail!("{message}"),
            Ok(other) => bail!("unexpected memory write reply: {other:?}"),
            Err(err) if t.is_remote() || !is_offline_local_error(&err) => return Err(err),
            Err(_) => {}
        }
    }

    let cfg = state.effective_config();
    let transport = state.effective_transport();
    let snapshot = run_off_runtime(move || {
        let _ = memory::write_mutable_memory(&cfg, &content, true)?;
        stream::send_memory_reload_best_effort_with_transport(transport.as_ref());
        memory::inspect_memory(&cfg)
    })
    .await??;
    Ok(memory_snapshot_payload(&snapshot))
}

/* --------------------------------------------------------------------------
24-25. Coding Sessions
-------------------------------------------------------------------------- */

async fn handle_list_coding(
    state: Arc<BridgeState>,
    limit: Option<usize>,
    include_terminal: bool,
    query: Option<String>,
    target: Option<String>,
) -> Result<Value> {
    let Some(t) = state.effective_transport() else {
        return Ok(json!({
            "sessions": [],
            "warnings": ["no daemon transport configured"],
        }));
    };
    let req = Request::CodingList {
        limit,
        query: query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        include_terminal,
        target: target
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
    };
    match t.request(&req).await {
        Ok(Reply::CodingList { sessions, warnings }) => Ok(json!({
            "sessions": sessions,
            "warnings": warnings,
        })),
        Ok(Reply::Error { message }) => bail!("{message}"),
        Ok(other) => bail!("unexpected coding list reply: {other:?}"),
        Err(err) if !t.is_remote() && is_offline_local_error(&err) => Ok(json!({
            "sessions": [],
            "warnings": ["daemon is not running"],
        })),
        Err(err) => Err(err),
    }
}

async fn handle_coding_action(
    state: Arc<BridgeState>,
    action: String,
    id: String,
    prompt: Option<String>,
) -> Result<Value> {
    let clean_id = id.trim().to_string();
    if clean_id.is_empty() {
        bail!("coding session id must not be empty");
    }
    let transport = state
        .effective_transport()
        .ok_or_else(|| anyhow::anyhow!("no daemon transport configured"))?;
    let clean_prompt = prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let req = match action.trim().to_ascii_lowercase().as_str() {
        "takeover" => Request::CodingTakeover { id: clean_id },
        "handback" => Request::CodingHandback {
            id: clean_id,
            prompt: clean_prompt,
        },
        "stop" => Request::CodingStop { id: clean_id },
        other => bail!(
            "unsupported coding action `{other}` (expected `takeover`, `handback`, or `stop`)"
        ),
    };

    match transport.request(&req).await? {
        Reply::CodingResult { payload } => Ok(json!({
            "ok": true,
            "payload": payload,
        })),
        Reply::Ok { message } => Ok(json!({
            "ok": true,
            "payload": { "ok": true, "message": message },
        })),
        Reply::Error { message } => bail!("{message}"),
        other => bail!("unexpected daemon reply: {other:?}"),
    }
}

/* --------------------------------------------------------------------------
26. Export Answer
-------------------------------------------------------------------------- */

struct ExportArgs {
    format: String,
    scope: Option<String>,
    turn_id: Option<u64>,
    turn_index: Option<usize>,
    file_path: Option<String>,
    markdown: Option<String>,
    title: Option<String>,
    widget_html_by_turn: Option<Vec<Option<String>>>,
    turns: Option<Vec<Value>>,
}

async fn handle_export_answer(state: Arc<BridgeState>, args: ExportArgs) -> Result<Value> {
    let Some(format) = ExportFormat::parse(&args.format) else {
        bail!("unsupported export format `{}`", args.format);
    };
    let scope = ExportScope::parse(args.scope.as_deref().unwrap_or("current"));

    let loaded_thread = if args.turns.is_none()
        && let Some(tid) = args.turn_id.filter(|&id| id > 0)
    {
        let local_store_dir = state.local_store_dir();
        let transport = state.effective_transport();
        run_off_runtime(move || {
            loader::load_thread_for_turn_with_transport(
                local_store_dir.as_deref(),
                transport.as_ref(),
                tid,
                false,
            )
        })
        .await??
        .map(|(th, _)| th)
    } else {
        None
    };

    let doc = build_export_document(&state, &args, loaded_thread.as_ref(), scope).await?;
    if doc.is_empty() {
        bail!("Nothing to export yet");
    }

    let today = store::local_today_ymd();
    let dir = state.resolve_export_dir()?;
    let assets_dir = state.cfg.assets_dir.clone();

    tokio::task::spawn_blocking(move || -> Result<Value> {
        if format == ExportFormat::Pdf {
            let html = render_export_html(&doc, None);
            let path = actions::allocate_unique_export_path(&dir, &today, &doc.title, "pdf")?;
            let filename = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("export.pdf")
                .to_string();
            return Ok(json!({
                "format": "pdf",
                "formatLabel": format.label(),
                "path": path.display().to_string(),
                "dir": dir.display().to_string(),
                "filename": filename,
                "html": html,
            }));
        }

        let extra_css = if format == ExportFormat::Html
            && doc.turns.iter().any(|t| t.widget_html.is_some())
        {
            safe_join_asset(&assets_dir, "viewer.css").and_then(|p| std::fs::read_to_string(p).ok())
        } else {
            None
        };

        let outcome =
            actions::export_text_document_to_dir(&dir, &today, &doc, format, extra_css.as_deref())?;
        Ok(json!({
            "format": outcome.format.extension(),
            "formatLabel": outcome.format.label(),
            "path": outcome.path.display().to_string(),
            "dir": outcome.dir.display().to_string(),
            "filename": outcome.filename,
        }))
    })
    .await
    .context("export worker panicked")?
}

async fn build_export_document(
    state: &Arc<BridgeState>,
    args: &ExportArgs,
    loaded_thread: Option<&ViewerThread>,
    scope: ExportScope,
) -> Result<ExportDocument> {
    let cached_thread = if loaded_thread.is_none() {
        state.clone_last_thread()
    } else {
        None
    };
    let thread_ref = loaded_thread.or(cached_thread.as_ref());

    if let Some(ref arr) = args.turns {
        let all_turns: Vec<ExportTurn> = arr
            .iter()
            .filter_map(|item| {
                let obj = item.as_object()?;
                let markdown = obj
                    .get("markdown")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let widget_html = obj
                    .get("widgetHtml")
                    .or_else(|| obj.get("widget_html"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                Some(ExportTurn {
                    prompt: obj
                        .get("prompt")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    hide_prompt: obj
                        .get("hidePrompt")
                        .or_else(|| obj.get("hide_prompt"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    created_at: obj
                        .get("createdAt")
                        .or_else(|| obj.get("created_at"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    profile: obj
                        .get("profile")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    lane: obj
                        .get("lane")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    markdown,
                    widget_html,
                })
            })
            .collect();
        let title = args
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| thread_ref.map(|t| t.title.as_str()))
            .unwrap_or(crate::copy::shared().brand.app.as_str());
        let created_at = thread_ref.map(|t| t.created_at.as_str()).unwrap_or("");
        let project_slug = thread_ref.and_then(|t| t.project_slug.clone());
        return Ok(ExportDocument::from_turns(
            title,
            created_at,
            project_slug,
            &all_turns,
            scope,
            args.turn_index,
        ));
    }

    if let Some(ref raw_md) = args.markdown
        && !raw_md.trim().is_empty()
        && args.turn_id.is_none()
        && args.file_path.is_none()
    {
        let title = args
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| loader::extract_markdown_title(raw_md))
            .unwrap_or_else(|| crate::copy::shared().brand.app.clone());
        let today = store::local_today_ymd();
        let turn = ExportTurn {
            prompt: String::new(),
            hide_prompt: true,
            created_at: today.clone(),
            profile: String::new(),
            lane: "thread".to_string(),
            markdown: raw_md.clone(),
            widget_html: None,
        };
        return Ok(ExportDocument::from_turns(
            &title,
            &today,
            None,
            &[turn],
            ExportScope::Current,
            Some(0),
        ));
    }

    if let Some(ref raw_path) = args.file_path
        && !raw_path.trim().is_empty()
    {
        let path = expand_user_path(raw_path);
        let (resolved, markdown) = tokio::task::spawn_blocking(move || {
            read_bounded_utf8_file(&path, MAX_MARKDOWN_FILE_BYTES)
        })
        .await
        .context("export file read worker panicked")??;
        let title = args
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| loader::extract_markdown_title(&markdown))
            .unwrap_or_else(|| {
                resolved
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Document")
                    .to_string()
            });
        let today = store::local_today_ymd();
        let turn = ExportTurn {
            prompt: String::new(),
            hide_prompt: true,
            created_at: today.clone(),
            profile: String::new(),
            lane: "thread".to_string(),
            markdown,
            widget_html: None,
        };
        return Ok(ExportDocument::from_turns(
            &title,
            &today,
            None,
            &[turn],
            ExportScope::Current,
            Some(0),
        ));
    }

    if let Some(th) = thread_ref {
        let widget_by_turn = args.widget_html_by_turn.as_deref().unwrap_or(&[]);
        let all_turns: Vec<ExportTurn> = th
            .turns
            .iter()
            .enumerate()
            .map(|(idx, turn)| {
                let widget_html = widget_by_turn
                    .get(idx)
                    .and_then(|opt| opt.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                ExportTurn {
                    prompt: turn.prompt.clone(),
                    hide_prompt: turn.hide_prompt,
                    created_at: turn.created_at.clone(),
                    profile: turn.profile.clone(),
                    lane: turn.lane.clone(),
                    markdown: turn.markdown.clone(),
                    widget_html,
                }
            })
            .collect();
        let current_idx = args.turn_index.or_else(|| {
            args.turn_id
                .and_then(|tid| th.turns.iter().position(|t| t.turn_id == Some(tid)))
        });
        let title = args
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&th.title);
        return Ok(ExportDocument::from_turns(
            title,
            &th.created_at,
            th.project_slug.clone(),
            &all_turns,
            scope,
            current_idx,
        ));
    }

    Ok(ExportDocument::default())
}

/* --------------------------------------------------------------------------
27. Send to reMarkable, 28. Save to Vault, 29. Save Skill Template,
30. Open Obsidian Note, 31. Open Path, 32. Resolve Local Image,
33. Save View State, 34. Status
-------------------------------------------------------------------------- */

fn handle_send_to_remarkable(
    state: Arc<BridgeState>,
    url: String,
    title: Option<String>,
    request_id: Option<String>,
) -> Result<Value> {
    let clean_url = actions::validate_remarkable_url(&url)?;
    let req_id = request_id
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let clean_title = title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let present = state.cfg.config.present.clone();
    let st = Arc::clone(&state);

    let task = tokio::spawn(async move {
        if !actions::is_remarkable_available(&present) {
            st.emit_event(
                "remarkable_result",
                None,
                json!({
                    "type": "remarkable_result",
                    "url": clean_url,
                    "ok": false,
                    "message": "reMarkable sender command is not available",
                    "requestId": req_id,
                    "request_id": req_id,
                }),
            );
            return;
        }

        let url_bg = clean_url.clone();
        let title_bg = clean_title.clone();
        let res = tokio::task::spawn_blocking(move || {
            actions::send_url_to_remarkable(
                &present,
                &url_bg,
                title_bg.as_deref(),
                actions::REMARKABLE_SEND_TIMEOUT,
            )
        })
        .await;

        match res {
            Ok(Ok(outcome)) => {
                st.emit_event(
                    "remarkable_result",
                    None,
                    json!({
                        "type": "remarkable_result",
                        "url": clean_url,
                        "ok": true,
                        "message": outcome.message,
                        "title": outcome.title,
                        "remotePath": outcome.remote_path,
                        "remoteDir": outcome.remote_dir,
                        "requestId": req_id,
                        "request_id": req_id,
                    }),
                );
            }
            Ok(Err(err)) => {
                st.emit_event(
                    "remarkable_result",
                    None,
                    json!({
                        "type": "remarkable_result",
                        "url": clean_url,
                        "ok": false,
                        "message": format!("{err:#}"),
                        "requestId": req_id,
                        "request_id": req_id,
                    }),
                );
            }
            Err(_) => {
                st.emit_event(
                    "remarkable_result",
                    None,
                    json!({
                        "type": "remarkable_result",
                        "url": clean_url,
                        "ok": false,
                        "message": "reMarkable upload worker panicked",
                        "requestId": req_id,
                        "request_id": req_id,
                    }),
                );
            }
        }
    });
    state.register_bg_task(task.abort_handle());

    Ok(json!({ "started": true }))
}

async fn handle_save_to_vault(
    state: Arc<BridgeState>,
    content: String,
    heading: Option<String>,
    _date: Option<String>,
    task_mode: bool,
    mode: Option<String>,
    section: Option<String>,
) -> Result<Value> {
    let eff_mode = if task_mode {
        "prepend_task".to_string()
    } else {
        mode.unwrap_or_else(|| "append".to_string())
    };
    let eff_title = heading
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(crate::copy::shared().brand.app.as_str())
        .to_string();
    let eff_section = section.or_else(|| {
        if task_mode {
            heading
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        } else {
            None
        }
    });
    let vault = state.cfg.vault.clone();
    let out = tokio::task::spawn_blocking(move || {
        actions::save_to_vault(
            vault.as_deref(),
            &eff_mode,
            &eff_title,
            &content,
            eff_section.as_deref(),
        )
    })
    .await
    .context("vault save worker panicked")??;

    Ok(json!({
        "path": out.path,
        "message": out.message,
        "saved": out.saved,
        "previewOnly": out.preview_only,
        "quiet": out.quiet,
        "preview": out.preview,
    }))
}

async fn handle_save_skill_template(
    state: Arc<BridgeState>,
    payload: Option<Value>,
    skill_name: Option<String>,
    skill_markdown: Option<String>,
    template_html: Option<String>,
) -> Result<Value> {
    let p_obj = payload.as_ref().and_then(Value::as_object);
    let get_str = |keys: &[&str]| -> Option<String> {
        let obj = p_obj?;
        for k in keys {
            if let Some(s) = obj.get(*k).and_then(Value::as_str) {
                return Some(s.to_string());
            }
        }
        None
    };

    let raw_name = get_str(&["skillName", "skill_name", "name"])
        .or(skill_name)
        .unwrap_or_else(|| "widget-custom".to_string());
    let skill_md = get_str(&["skillMarkdown", "skill_markdown", "markdown"])
        .or(skill_markdown)
        .unwrap_or_default();
    let tpl_html = get_str(&["templateHtml", "template_html"])
        .or(template_html)
        .unwrap_or_default();

    let skills_dir = state.cfg.skills_dir.clone();
    let has_template = !tpl_html.trim().is_empty();
    let out = tokio::task::spawn_blocking(move || {
        actions::save_skill_files(skills_dir.as_deref(), &raw_name, &skill_md, &tpl_html, true)
    })
    .await
    .context("skill template save worker panicked")??;

    let mut paths = vec![out.path.clone()];
    if out.saved
        && has_template
        && let Some(parent) = Path::new(&out.path).parent()
    {
        paths.push(parent.join("template.html").display().to_string());
    }

    Ok(json!({
        "paths": paths,
        "path": out.path,
        "skillName": out.skill_name,
        "saved": out.saved,
        "previewOnly": out.preview_only,
        "message": out.message,
    }))
}

async fn handle_open_obsidian_note(state: Arc<BridgeState>, path: String) -> Result<Value> {
    let vault = state.cfg.vault.clone();
    let uri =
        tokio::task::spawn_blocking(move || actions::open_obsidian_note(vault.as_deref(), &path))
            .await
            .context("open obsidian note worker panicked")??;
    Ok(json!({ "opened": true, "uri": uri }))
}

async fn handle_open_path(raw_path: String) -> Result<Value> {
    let trimmed = raw_path.trim().to_string();
    if trimmed.is_empty() || trimmed.contains('\0') {
        bail!("path is empty or invalid");
    }
    tokio::task::spawn_blocking(move || {
        let path = expand_user_path(&trimmed);
        actions::open_path_with_xdg(&path)
    })
    .await
    .context("open path worker panicked")??;
    Ok(json!({ "opened": true }))
}

async fn handle_resolve_local_image(state: Arc<BridgeState>, uri: String) -> Result<Value> {
    let Some(raw_target) = parse_hc_local_image_uri(&uri) else {
        bail!("invalid hc://local/ image URI");
    };
    let vault = state.cfg.vault.clone();
    let resolved = tokio::task::spawn_blocking(move || {
        let home = dirs::home_dir();
        let (path, mime) =
            resolve_local_image_path(&raw_target, vault.as_deref(), home.as_deref())?;
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > viewer_core::MAX_LOCAL_IMAGE_BYTES {
            return None;
        }
        Some((path, mime))
    })
    .await
    .context("local image resolver worker panicked")?;

    let Some((path, mime)) = resolved else {
        bail!("local image not found or disallowed");
    };
    Ok(json!({
        "path": path.display().to_string(),
        "mime": mime,
    }))
}

async fn handle_save_view_state(
    state: Arc<BridgeState>,
    view_mode: String,
    turn_id: Option<u64>,
    file: Option<String>,
    schedule_target: Option<String>,
    project_slug: Option<String>,
    scroll_y: Option<f64>,
) -> Result<Value> {
    let normalized_mode = match view_mode.trim() {
        "schedules" | "schedules_overview" => "schedules_overview".to_string(),
        "schedule" | "schedule_inspector" => "schedule_inspector".to_string(),
        "projects" | "projects_overview" => "projects_overview".to_string(),
        "project" | "project_detail" => "project_detail".to_string(),
        _ => "thread".to_string(),
    };
    let state_dir = state.cfg.state_dir.clone();
    let resume = ViewerResumeState {
        view_mode: normalized_mode,
        turn_id: turn_id.filter(|&id| id > 0),
        file: file
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(expand_user_path),
        schedule_target,
        project_slug,
        scroll_y: scroll_y.unwrap_or(0.0),
    };

    tokio::task::spawn_blocking(move || -> Result<()> {
        if resume.view_mode == "thread"
            && let Some(tid) = resume.turn_id
            && let Some(ref dir) = state_dir
            && store::is_turn_hidden(dir, tid).unwrap_or(false)
        {
            return Ok(());
        }
        actions::save_viewer_resume_state(state_dir.as_deref(), &resume)
    })
    .await
    .context("save view state worker panicked")??;

    Ok(json!({ "saved": true }))
}

async fn handle_status(state: Arc<BridgeState>) -> Result<Value> {
    let transport = state
        .effective_transport()
        .ok_or_else(|| anyhow::anyhow!("no daemon transport configured"))?;
    let timeout = if transport.is_remote() {
        Duration::from_secs(8)
    } else {
        Duration::from_secs(3)
    };
    let reply = tokio::time::timeout(timeout, transport.request(&Request::Status))
        .await
        .context("timed out waiting for daemon status")??;
    match reply {
        Reply::Status(st) => Ok(json!({
            "agent": st.agent,
            "automatedAgent": st.automated_agent,
            "activeThreads": st.active_threads,
            "queuedThreads": st.queued_threads,
            "needsAttentionCount": st.needs_attention_count,
            "runningSchedules": st.running_schedules,
            "mcpOauthWarnings": st.mcp_oauth_warnings,
            "speak": st.speak,
            "speaking": st.speaking,
            "speakingTurnId": st.speaking_turn_id,
            "handled": st.handled,
        })),
        Reply::Error { message } => bail!("{message}"),
        other => bail!("unexpected daemon status reply: {other:?}"),
    }
}

fn is_offline_local_error(err: &anyhow::Error) -> bool {
    if err.downcast_ref::<NotRunning>().is_some() {
        return true;
    }
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io_err| {
                matches!(
                    io_err.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                )
            })
    })
}

/* --------------------------------------------------------------------------
Tests
-------------------------------------------------------------------------- */

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::History as HistoryConfig;
    use crate::protocol::{
        ActiveThreadSummary, AgentState, FailReason, InboxMessage, PendingQuestion, QuestionKind,
        Status, StatusNoteKind, Taken, TakenAs, ThreadRunState, WidgetActionOutcome, WidgetSpec,
    };
    use crate::store::{NewTurn, Store, TurnStatus};
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hc-viewer-bridge-test-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn base_test_cfg(root: &Path) -> BridgeConfig {
        let mut config = Config {
            state_dir: root.join("state"),
            ..Config::default()
        };
        config.instructions.vault = root.join("vault");
        config.instructions.memory_file = root.join("state").join("memory.md");
        config.permissions.deny = vec!["rm".to_string(), "sudo".to_string()];
        std::fs::create_dir_all(&config.state_dir).unwrap();
        std::fs::create_dir_all(&config.instructions.vault).unwrap();
        let skills_dir = root.join("skills");
        std::fs::create_dir_all(&skills_dir).unwrap();
        let export_dir = root.join("exports");
        std::fs::create_dir_all(&export_dir).unwrap();

        BridgeConfig {
            config,
            state_dir: Some(root.join("state")),
            vault: Some(root.join("vault")),
            skills_dir: Some(skills_dir),
            assets_dir: resolve_assets_dir(),
            socket: Some(root.join("missing.sock")),
            transport: None,
            force_remote: false,
            export_dir_override: Some(export_dir),
        }
    }

    #[test]
    fn a_node_that_starts_after_the_bridge_is_used() {
        let root = temp_dir("late-node");
        let mut cfg = base_test_cfg(&root);
        cfg.config.node.enabled = true;
        cfg.config.node.socket = root.join("node.sock");
        let state = |cfg: &BridgeConfig| {
            let (out_tx, _) = mpsc::unbounded_channel();
            BridgeState::new(cfg.clone(), out_tx)
        };
        let bridge = state(&cfg);
        assert!(bridge.effective_transport().is_none());

        let _node = std::os::unix::net::UnixListener::bind(root.join("node.sock")).unwrap();
        assert!(matches!(
            bridge.effective_transport(),
            Some(Transport::NodeProxySocket(_))
        ));

        cfg.force_remote = true;
        assert!(state(&cfg).effective_transport().is_none());
    }

    async fn read_json_line<R: AsyncBufRead + Unpin>(reader: &mut R) -> Value {
        let mut line = String::new();
        let n = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line))
            .await
            .expect("timed out waiting for bridge output")
            .expect("read error");
        assert!(n > 0, "unexpected EOF waiting for bridge line");
        serde_json::from_str(line.trim()).expect("valid JSON line")
    }

    async fn send_cmd<W: AsyncWrite + Unpin>(writer: &mut W, id: u64, cmd: Value) {
        let mut s = json!({ "id": id, "cmd": cmd }).to_string();
        s.push('\n');
        writer.write_all(s.as_bytes()).await.unwrap();
        writer.flush().await.unwrap();
    }

    #[tokio::test]
    async fn unknown_and_malformed_commands_return_structured_errors_without_crashing() {
        let root = temp_dir("malformed");
        let cfg = base_test_cfg(&root);
        let (mut client_in, server_in) = tokio::io::duplex(64 * 1024);
        let (server_out, client_out) = tokio::io::duplex(64 * 1024);
        let bridge_task = tokio::spawn(handle_stream(cfg, BufReader::new(server_in), server_out));
        let mut out = BufReader::new(client_out);

        // 1. Completely malformed JSON.
        client_in.write_all(b"{not valid json\n").await.unwrap();
        client_in.flush().await.unwrap();
        let r1 = read_json_line(&mut out).await;
        assert_eq!(r1["id"], 0);
        assert_eq!(r1["ok"], false);
        assert!(r1["error"].as_str().unwrap().contains("invalid JSON"));

        // 2. Unknown cmd.type with explicit id.
        send_cmd(&mut client_in, 42, json!({ "type": "nonexistent_cmd" })).await;
        let r2 = read_json_line(&mut out).await;
        assert_eq!(r2["id"], 42);
        assert_eq!(r2["ok"], false);
        assert!(!r2["error"].as_str().unwrap().is_empty());

        // 3. Known cmd.type with missing required field.
        send_cmd(&mut client_in, 43, json!({ "type": "load_thread" })).await;
        let r3 = read_json_line(&mut out).await;
        assert_eq!(r3["id"], 43);
        assert_eq!(r3["ok"], false);

        // 4. Bridge is still healthy and processes a valid request.
        send_cmd(&mut client_in, 44, json!({ "type": "load_history" })).await;
        let r4 = read_json_line(&mut out).await;
        assert_eq!(r4["id"], 44);
        assert_eq!(r4["ok"], true);
        assert!(r4["data"]["items"].is_array());

        drop(client_in);
        bridge_task.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn run_code_enforces_deny_list_confirmation_and_executes_when_confirmed() {
        let root = temp_dir("run-code");
        let cfg = base_test_cfg(&root);
        let (mut client_in, server_in) = tokio::io::duplex(64 * 1024);
        let (server_out, client_out) = tokio::io::duplex(64 * 1024);
        let bridge_task = tokio::spawn(handle_stream(cfg, BufReader::new(server_in), server_out));
        let mut out = BufReader::new(client_out);

        // 1. Denied command is blocked EVEN when confirmed == true.
        send_cmd(
            &mut client_in,
            1,
            json!({
                "type": "run_code",
                "code": "rm -rf /tmp/never-runs",
                "lang": "sh",
                "code_index": 0,
                "confirmed": true
            }),
        )
        .await;
        let denied = read_json_line(&mut out).await;
        assert_eq!(denied["id"], 1);
        assert_eq!(denied["ok"], true);
        assert_eq!(denied["data"]["denied"], true);
        assert_eq!(denied["data"]["needsConfirm"], false);
        assert!(
            denied["data"]["denyReason"]
                .as_str()
                .unwrap()
                .contains("rm")
        );
        assert!(!denied["data"]["preview"].as_str().unwrap().is_empty());

        // 2. Safe snippet with confirmed == false refuses execution and requests confirmation.
        let marker = root.join("must-not-exist");
        let unconfirmed_code = format!("{}touch {}", ":\n".repeat(2000), marker.display());
        send_cmd(
            &mut client_in,
            2,
            json!({
                "type": "run_code",
                "code": unconfirmed_code,
                "lang": "sh",
                "code_index": 1,
                "confirmed": false
            }),
        )
        .await;
        let unconfirmed = read_json_line(&mut out).await;
        assert_eq!(unconfirmed["id"], 2);
        assert_eq!(unconfirmed["ok"], true);
        assert_eq!(unconfirmed["data"]["needsConfirm"], true);
        assert_eq!(unconfirmed["data"]["denied"], false);
        // The question shows all that would run.
        assert_eq!(unconfirmed["data"]["preview"], unconfirmed_code);
        assert!(!marker.exists(), "unconfirmed snippet must never execute");

        // 3. Safe snippet with confirmed == true runs and emits started + finished events.
        send_cmd(
            &mut client_in,
            3,
            json!({
                "type": "run_code",
                "code": "printf 'bridge-runner-ok'",
                "lang": "sh",
                "code_index": 2,
                "turn_id": 99,
                "block_id": "turn-99-code-2",
                "confirmed": true
            }),
        )
        .await;

        let mut saw_reply = false;
        let mut saw_started = false;
        let mut saw_finished = false;
        while !(saw_reply && saw_started && saw_finished) {
            let msg = read_json_line(&mut out).await;
            if msg.get("id").and_then(Value::as_u64) == Some(3) {
                assert_eq!(msg["ok"], true);
                assert_eq!(msg["data"]["started"], true);
                saw_reply = true;
            } else if msg.get("event").and_then(Value::as_str) == Some("code_run_started") {
                assert!(msg["stream_id"].is_null());
                assert_eq!(msg["data"]["turnId"], 99);
                assert_eq!(msg["data"]["codeIndex"], 2);
                assert_eq!(msg["data"]["blockId"], "turn-99-code-2");
                saw_started = true;
            } else if msg.get("event").and_then(Value::as_str) == Some("code_run_finished") {
                assert!(msg["stream_id"].is_null());
                assert_eq!(msg["data"]["ok"], true);
                assert_eq!(msg["data"]["exitCode"], 0);
                assert_eq!(msg["data"]["stdout"], "bridge-runner-ok");
                assert_eq!(msg["data"]["denied"], false);
                assert_eq!(msg["data"]["cancelled"], false);
                assert_eq!(msg["data"]["timedOut"], false);
                saw_finished = true;
            }
        }

        drop(client_in);
        bridge_task.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn resolve_local_image_validates_png_and_rejects_traversal_and_non_images() {
        let root = temp_dir("local-img");
        let cfg = base_test_cfg(&root);
        let att_dir = root.join("vault").join("attachments");
        std::fs::create_dir_all(&att_dir).unwrap();
        let img = att_dir.join("diagram.png");
        std::fs::write(&img, b"\x89PNG\r\n\x1a\n").unwrap();
        let secret = root.join("secret.txt");
        std::fs::write(&secret, b"private").unwrap();
        let symlink_img = att_dir.join("fake.png");
        std::os::unix::fs::symlink(&secret, &symlink_img).unwrap();

        let (mut client_in, server_in) = tokio::io::duplex(64 * 1024);
        let (server_out, client_out) = tokio::io::duplex(64 * 1024);
        let bridge_task = tokio::spawn(handle_stream(cfg, BufReader::new(server_in), server_out));
        let mut out = BufReader::new(client_out);

        // Valid relative vault PNG.
        send_cmd(
            &mut client_in,
            1,
            json!({ "type": "resolve_local_image", "uri": "hc://local/file?path=attachments%2Fdiagram.png" }),
        )
        .await;
        let ok_res = read_json_line(&mut out).await;
        assert_eq!(ok_res["id"], 1);
        assert_eq!(ok_res["ok"], true);
        assert_eq!(ok_res["data"]["mime"], "image/png");
        assert_eq!(
            ok_res["data"]["path"].as_str().unwrap(),
            std::fs::canonicalize(&img).unwrap().to_str().unwrap()
        );

        // Traversal attempt rejected.
        send_cmd(
            &mut client_in,
            2,
            json!({ "type": "resolve_local_image", "uri": "hc://local/file?path=..%2Fsecret.txt" }),
        )
        .await;
        let trav = read_json_line(&mut out).await;
        assert_eq!(trav["id"], 2);
        assert_eq!(trav["ok"], false);

        // Symlink .png -> .txt rejected.
        send_cmd(
            &mut client_in,
            3,
            json!({ "type": "resolve_local_image", "uri": "hc://local/file?path=attachments%2Ffake.png" }),
        )
        .await;
        let sym = read_json_line(&mut out).await;
        assert_eq!(sym["id"], 3);
        assert_eq!(sym["ok"], false);

        // Wrong scheme rejected.
        send_cmd(
            &mut client_in,
            4,
            json!({ "type": "resolve_local_image", "uri": "file:///etc/passwd" }),
        )
        .await;
        let scheme = read_json_line(&mut out).await;
        assert_eq!(scheme["id"], 4);
        assert_eq!(scheme["ok"], false);

        drop(client_in);
        bridge_task.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn render_markdown_file_renders_gfm_syntax_and_mathml() {
        let root = temp_dir("render-md");
        let cfg = base_test_cfg(&root);
        let md_path = root.join("notes.md");
        let md_body = "# Sample Report\n\n| Col A | Col B |\n| --- | --- |\n| 1 | 2 |\n\nInline math $x^2 + 1$.\n\n```rust\npub fn add(a: i32, b: i32) -> i32 { a + b }\n```\n";
        std::fs::write(&md_path, md_body).unwrap();

        let (mut client_in, server_in) = tokio::io::duplex(64 * 1024);
        let (server_out, client_out) = tokio::io::duplex(64 * 1024);
        let bridge_task = tokio::spawn(handle_stream(cfg, BufReader::new(server_in), server_out));
        let mut out = BufReader::new(client_out);

        send_cmd(
            &mut client_in,
            1,
            json!({ "type": "render_markdown_file", "path": md_path.to_str().unwrap() }),
        )
        .await;
        let res = read_json_line(&mut out).await;
        assert_eq!(res["id"], 1);
        assert_eq!(res["ok"], true);
        assert_eq!(res["data"]["title"], "Sample Report");
        assert_eq!(res["data"]["markdown"], md_body);
        let html = res["data"]["html"].as_str().unwrap();
        assert!(
            html.contains("<table>"),
            "expected GFM table in HTML: {html}"
        );
        assert!(
            html.contains("tk-kw"),
            "expected syntax highlighting: {html}"
        );
        assert!(html.contains("<math"), "expected MathML output: {html}");

        // Non-existent file returns structured error.
        send_cmd(
            &mut client_in,
            2,
            json!({ "type": "render_markdown_file", "path": root.join("missing.md").to_str().unwrap() }),
        )
        .await;
        let missing = read_json_line(&mut out).await;
        assert_eq!(missing["id"], 2);
        assert_eq!(missing["ok"], false);

        drop(client_in);
        bridge_task.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn export_answer_writes_md_html_and_returns_pdf_print_html() {
        let root = temp_dir("export");
        let cfg = base_test_cfg(&root);
        let (mut client_in, server_in) = tokio::io::duplex(64 * 1024);
        let (server_out, client_out) = tokio::io::duplex(64 * 1024);
        let bridge_task = tokio::spawn(handle_stream(cfg, BufReader::new(server_in), server_out));
        let mut out = BufReader::new(client_out);

        let sample_md = "# Release Checklist\n\nVerify **all** unit tests pass.\n";

        // Markdown export.
        send_cmd(
            &mut client_in,
            1,
            json!({
                "type": "export_answer",
                "format": "markdown",
                "scope": "current",
                "markdown": sample_md,
                "title": "Release Checklist"
            }),
        )
        .await;
        let md_res = read_json_line(&mut out).await;
        assert_eq!(md_res["ok"], true);
        assert_eq!(md_res["data"]["format"], "md");
        let md_file = PathBuf::from(md_res["data"]["path"].as_str().unwrap());
        assert!(md_file.exists());
        assert!(
            std::fs::read_to_string(&md_file)
                .unwrap()
                .contains("Release Checklist")
        );

        // HTML export.
        send_cmd(
            &mut client_in,
            2,
            json!({
                "type": "export_answer",
                "format": "html",
                "scope": "current",
                "markdown": sample_md,
                "title": "Release Checklist"
            }),
        )
        .await;
        let html_res = read_json_line(&mut out).await;
        assert_eq!(html_res["ok"], true);
        assert_eq!(html_res["data"]["format"], "html");
        let html_file = PathBuf::from(html_res["data"]["path"].as_str().unwrap());
        assert!(html_file.exists());
        assert!(
            std::fs::read_to_string(&html_file)
                .unwrap()
                .starts_with("<!doctype html>")
        );

        // PDF export returns standalone print HTML + unique target path (without writing yet).
        send_cmd(
            &mut client_in,
            3,
            json!({
                "type": "export_answer",
                "format": "pdf",
                "scope": "current",
                "markdown": sample_md,
                "title": "Release Checklist"
            }),
        )
        .await;
        let pdf_res = read_json_line(&mut out).await;
        assert_eq!(pdf_res["ok"], true);
        assert_eq!(pdf_res["data"]["format"], "pdf");
        assert!(
            pdf_res["data"]["filename"]
                .as_str()
                .unwrap()
                .ends_with(".pdf")
        );
        assert!(
            pdf_res["data"]["html"]
                .as_str()
                .unwrap()
                .starts_with("<!doctype html>")
        );
        assert!(!Path::new(pdf_res["data"]["path"].as_str().unwrap()).exists());

        drop(client_in);
        bridge_task.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn boot_history_thread_memory_vault_skills_view_state_and_widgets() {
        let root = temp_dir("full-local");
        let cfg = base_test_cfg(&root);
        let state_dir = root.join("state");
        let vault_dir = root.join("vault");

        // Seed history.db with one completed turn.
        let (store_handle, _) = Store::open(&state_dir, &HistoryConfig::default()).unwrap();
        let now = store::unix_timestamp_ms();
        store_handle.create_turn(NewTurn {
            id: 7,
            lane: store::Lane::Thread,
            status: TurnStatus::Running,
            profile: "deep".to_string(),
            conversation_id: 7,
            created_at_ms: now - 5_000,
            request: "Explain Rust lifetimes briefly".to_string(),
            attachments: Vec::new(),
            origin: TurnOrigin::Typed,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: None,
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
        });
        store_handle.finish_completed_with_details(
            7,
            "# Rust Lifetimes\n\nLifetimes track how long references remain valid.".to_string(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
            now - 2_000,
        );
        store_handle.flush().await;
        store_handle.shutdown().await;

        // Seed today's Journal note for task toggle + vault append.
        let today = store::local_today_ymd();
        let journal_dir = vault_dir.join("Journal");
        std::fs::create_dir_all(&journal_dir).unwrap();
        let journal_file = journal_dir.join(format!("{today}.md"));
        std::fs::write(&journal_file, "# Today\n\n## Personal\n- [ ] Buy coffee\n").unwrap();

        let (mut client_in, server_in) = tokio::io::duplex(128 * 1024);
        let (server_out, client_out) = tokio::io::duplex(128 * 1024);
        let bridge_task = tokio::spawn(handle_stream(cfg, BufReader::new(server_in), server_out));
        let mut out = BufReader::new(client_out);

        // 1. boot
        send_cmd(&mut client_in, 1, json!({ "type": "boot" })).await;
        let boot = read_json_line(&mut out).await;
        assert_eq!(boot["id"], 1);
        assert_eq!(boot["ok"], true);
        assert_eq!(boot["data"]["initialView"], "thread");
        assert_eq!(boot["data"]["vaultConfigured"], true);
        assert_eq!(boot["data"]["skillsDirConfigured"], true);
        assert_eq!(boot["data"]["stateDirConfigured"], true);
        assert!(
            boot["data"]["startBridgeJs"]
                .as_str()
                .unwrap()
                .contains("window.heyComputer")
        );
        assert_eq!(boot["data"]["thread"]["turns"][0]["turnId"], 7);

        // 2. load_history with FTS5 recall query
        send_cmd(
            &mut client_in,
            2,
            json!({ "type": "load_history", "query": "lifetimes", "limit": 10 }),
        )
        .await;
        let hist = read_json_line(&mut out).await;
        assert_eq!(hist["ok"], true);
        assert_eq!(hist["data"]["items"].as_array().unwrap().len(), 1);
        assert_eq!(hist["data"]["items"][0]["turnId"], 7);

        // 3. load_thread
        send_cmd(
            &mut client_in,
            3,
            json!({ "type": "load_thread", "turn_id": 7 }),
        )
        .await;
        let th = read_json_line(&mut out).await;
        assert_eq!(th["ok"], true);
        assert_eq!(th["data"]["title"], "Rust Lifetimes");

        // 4. save_memory & load_memory
        send_cmd(
            &mut client_in,
            4,
            json!({ "type": "save_memory", "content": "## Prefs\n- Prefer concise summaries\n" }),
        )
        .await;
        let mem_save = read_json_line(&mut out).await;
        assert_eq!(mem_save["ok"], true);
        assert!(
            mem_save["data"]["targetContent"]
                .as_str()
                .unwrap()
                .contains("concise summaries")
        );

        send_cmd(&mut client_in, 5, json!({ "type": "load_memory" })).await;
        let mem_load = read_json_line(&mut out).await;
        assert_eq!(mem_load["ok"], true);
        assert!(
            mem_load["data"]["targetContent"]
                .as_str()
                .unwrap()
                .contains("concise summaries")
        );

        // 5. save_to_vault
        send_cmd(
            &mut client_in,
            6,
            json!({
                "type": "save_to_vault",
                "content": "Buy milk",
                "task_mode": true
            }),
        )
        .await;
        let vault_res = read_json_line(&mut out).await;
        assert_eq!(vault_res["ok"], true);
        assert!(
            std::fs::read_to_string(&journal_file)
                .unwrap()
                .contains("- [ ] Buy milk")
        );

        // 6. save_skill_template
        send_cmd(
            &mut client_in,
            7,
            json!({
                "type": "save_skill_template",
                "payload": {
                    "skillName": "Focus Timer",
                    "skillMarkdown": "# Focus Timer\nUse for pomodoros.",
                    "templateHtml": "<div>Timer</div>"
                }
            }),
        )
        .await;
        let skill_res = read_json_line(&mut out).await;
        assert_eq!(skill_res["ok"], true);
        assert_eq!(skill_res["data"]["paths"].as_array().unwrap().len(), 2);

        // 7. save_view_state persists mode 0600 viewer_last.json
        send_cmd(
            &mut client_in,
            8,
            json!({
                "type": "save_view_state",
                "view_mode": "thread",
                "turn_id": 7,
                "scroll_y": 240.0
            }),
        )
        .await;
        let sv = read_json_line(&mut out).await;
        assert_eq!(sv["ok"], true);
        assert_eq!(sv["data"]["saved"], true);
        let resume_path = actions::viewer_resume_state_path(&state_dir);
        assert_eq!(
            std::fs::metadata(&resume_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );

        // 8. widget_action: tasks_journal toggle_journal_task emits widget_ack + updates file
        send_cmd(
            &mut client_in,
            9,
            json!({
                "type": "widget_action",
                "widget_kind": "tasks_journal",
                "action": "toggle_journal_task",
                "payload": { "text": "Buy coffee", "done": true }
            }),
        )
        .await;
        let mut saw_ack = false;
        let mut saw_reply = false;
        while !(saw_ack && saw_reply) {
            let msg = read_json_line(&mut out).await;
            if msg.get("event").and_then(Value::as_str) == Some("widget_ack") {
                assert_eq!(msg["data"]["ok"], true);
                assert_eq!(msg["data"]["widgetKind"], "tasks_journal");
                saw_ack = true;
            } else if msg.get("id").and_then(Value::as_u64) == Some(9) {
                assert_eq!(msg["ok"], true);
                assert_eq!(msg["data"]["ok"], true);
                saw_reply = true;
            }
        }
        assert!(
            std::fs::read_to_string(&journal_file)
                .unwrap()
                .contains("- [x] Buy coffee")
        );

        // 9. widget_action: day_plan draft_reply returns followUpPrompt + emits widget_ack
        send_cmd(
            &mut client_in,
            10,
            json!({
                "type": "widget_action",
                "widget_kind": "day_plan",
                "action": "draft_reply",
                "payload": { "sender": "Robin", "channel": "Slack", "summary": "Review PR" }
            }),
        )
        .await;
        let mut saw_dp_ack = false;
        let mut saw_dp_reply = false;
        while !(saw_dp_ack && saw_dp_reply) {
            let msg = read_json_line(&mut out).await;
            if msg.get("event").and_then(Value::as_str) == Some("widget_ack") {
                assert_eq!(msg["data"]["widgetKind"], "day_plan");
                saw_dp_ack = true;
            } else if msg.get("id").and_then(Value::as_u64) == Some(10) {
                assert_eq!(msg["ok"], true);
                assert_eq!(msg["data"]["followUpHidePrompt"], true);
                assert!(
                    msg["data"]["followUpPrompt"]
                        .as_str()
                        .unwrap()
                        .contains("**Sender:** Robin")
                );
                saw_dp_reply = true;
            }
        }

        drop(client_in);
        bridge_task.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The events of the stream that `cmd` starts, and the reply to `cmd`,
    /// from a daemon that says `replies` to it and then hangs up.
    async fn events_of(cmd: Value, replies: Vec<Reply>) -> (Value, Vec<Value>) {
        let root = temp_dir("stream-events");
        let sock_path = root.join("daemon.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let daemon = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (r, mut w) = stream.into_split();
            let mut request = String::new();
            BufReader::new(r).read_line(&mut request).await.unwrap();
            for reply in replies {
                let line = format!("{}\n", serde_json::to_string(&reply).unwrap());
                w.write_all(line.as_bytes()).await.unwrap();
            }
        });
        let mut cfg = base_test_cfg(&root);
        cfg.socket = Some(sock_path.clone());
        cfg.transport = Some(Transport::LocalSocket(sock_path));
        let (mut client_in, server_in) = tokio::io::duplex(128 * 1024);
        let (server_out, client_out) = tokio::io::duplex(128 * 1024);
        let bridge = tokio::spawn(handle_stream(cfg, BufReader::new(server_in), server_out));
        let mut out = BufReader::new(client_out);

        send_cmd(&mut client_in, 1, cmd).await;
        let mut started = None;
        let mut events: Vec<Value> = Vec::new();
        let is_last = |event: &Value| {
            [
                "stream_done",
                "stream_error",
                "stream_attach_ended",
                "stream_taken",
            ]
            .contains(&event["event"].as_str().unwrap())
        };
        let has_stream = |reply: &Value| reply["streamId"].is_u64();
        while !started.as_ref().is_some_and(|reply| !has_stream(reply))
            && (started.is_none() || !events.last().is_some_and(is_last))
        {
            let message = read_json_line(&mut out).await;
            if message["id"] == 1 {
                started = Some(message["data"].clone());
            } else {
                events.push(message);
            }
        }
        daemon.await.unwrap();
        // Whatever else comes of the stream.
        while let Ok(read) = tokio::time::timeout(Duration::from_millis(300), async {
            let mut line = String::new();
            out.read_line(&mut line).await.unwrap();
            line
        })
        .await
        {
            events.push(serde_json::from_str(&read).unwrap());
        }
        drop(client_in);
        bridge.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&root);

        let started = started.unwrap();
        for event in &events {
            assert_eq!(event["stream_id"], started["streamId"], "{event}");
        }
        (started, events.iter().map(|e| e["data"].clone()).collect())
    }

    fn progress(id: u64, taken: Option<Taken>) -> Reply {
        Reply::Progress {
            id,
            status: "Thinking…".to_string(),
            taken,
        }
    }

    fn chunk(id: u64, text: &str) -> Reply {
        Reply::Chunk {
            id,
            text: text.to_string(),
        }
    }

    fn final_answer(id: u64, conversation_id: u64, text: &str) -> Reply {
        Reply::Answer {
            id,
            text: text.to_string(),
            denied: Vec::new(),
            suppressed: false,
            widgets: Vec::new(),
            conversation_id: Some(conversation_id),
            profile: None,
            tool_icons: Vec::new(),
            project_slug: None,
            status_notes: Vec::new(),
        }
    }

    fn snapshot(conversation_id: u64, turn_id: u64) -> Reply {
        Reply::ThreadSnapshot {
            conversation_id,
            turn_id,
            status: ThreadRunState::Running,
            request: "Check build".to_string(),
            profile: None,
            project_slug: None,
            text_so_far: String::new(),
            progress: None,
            status_notes: Vec::new(),
            widgets: Vec::new(),
            pending_question: None,
            queued_messages: Vec::new(),
        }
    }

    fn types(events: &[Value]) -> Vec<&str> {
        events.iter().map(|e| e["type"].as_str().unwrap()).collect()
    }

    #[tokio::test]
    async fn every_event_of_an_ask_names_the_ask() {
        let question = PendingQuestion {
            question: "Saturday?".to_string(),
            kind: QuestionKind::YesNo,
            asked_at_ms: 1000,
        };
        let widget: WidgetSpec = serde_json::from_value(json!({
            "id": "trains", "kind": "transit_board", "title": "Trains", "data": {}
        }))
        .unwrap();
        let ask = json!({ "type": "ask", "prompt": "Trains?" });
        let (started, events) = events_of(
            ask.clone(),
            vec![
                Reply::Accepted { id: 41 },
                progress(41, None),
                Reply::StatusNote {
                    id: 41,
                    note: StatusNote {
                        at_ms: 1,
                        kind: StatusNoteKind::Status,
                        text: "Looking".to_string(),
                        answer: None,
                    },
                },
                Reply::Question {
                    id: 41,
                    conversation_id: 41,
                    question,
                },
                Reply::InboxQueued {
                    conversation_id: 41,
                    message: InboxMessage {
                        at_ms: 2,
                        from: "user".to_string(),
                        text: "And back".to_string(),
                    },
                },
                Reply::QuestionCleared {
                    id: 41,
                    conversation_id: 41,
                    answer: "Yes".to_string(),
                },
                chunk(41, "Withdrawn"),
                Reply::Reset { id: 41 },
                Reply::Widget { id: 41, widget },
                chunk(41, "At nine."),
                final_answer(41, 41, "At nine."),
            ],
        )
        .await;
        assert_eq!(
            types(&events),
            [
                "stream_start",
                "stream_progress",
                "stream_status_note",
                "stream_question",
                "stream_inbox_queued",
                "stream_question_cleared",
                "stream_chunk",
                "stream_reset",
                "stream_widget",
                "stream_chunk",
                "stream_done",
            ]
        );
        let local_id = &started["optimisticTurn"]["localId"];
        assert!(local_id.is_string());
        for event in &events {
            assert_eq!(&event["localId"], local_id, "{event}");
            assert_eq!(event.get("connectionLost"), None, "{event}");
        }

        // A refusal has no turn, so this is all that says whose it is.
        let (started, events) = events_of(
            ask,
            vec![Reply::Error {
                message: "The queue is full.".to_string(),
            }],
        )
        .await;
        assert_eq!(
            events,
            [json!({
                "type": "stream_error",
                "localId": started["optimisticTurn"]["localId"],
                "id": null,
                "turnId": null,
                "message": "The queue is full.",
            })]
        );

        // A stream that attached is of no ask.
        let (_, events) = events_of(
            json!({ "type": "attach", "conversation_id": 57 }),
            vec![snapshot(57, 58), final_answer(58, 57, "Green.")],
        )
        .await;
        assert_eq!(types(&events), ["stream_snapshot", "stream_done"]);
        for event in &events {
            assert_eq!(event.get("localId"), None, "{event}");
        }
    }

    fn press() -> Value {
        json!({
            "type": "card_action", "turnId": 7, "widgetId": "day_plan", "rev": "9f2c",
            "control": "confirm", "values": { "task.0": true }, "actionId": "6f1c0e1e-7f0b",
        })
    }

    fn pressed(outcome: WidgetActionOutcome, message: &str) -> Reply {
        Reply::WidgetActionResult {
            action_id: "6f1c0e1e-7f0b".to_string(),
            outcome,
            reason: None,
            message: message.to_string(),
            started_turn: None,
            repeated: false,
            widgets: Vec::new(),
        }
    }

    #[tokio::test]
    async fn a_card_action_that_starts_a_turn_is_followed_like_an_ask() {
        let (started, events) = events_of(
            press(),
            vec![
                Reply::Accepted { id: 41 },
                chunk(41, "Activated."),
                pressed(WidgetActionOutcome::Done, ""),
                final_answer(41, 7, "Activated."),
            ],
        )
        .await;
        assert_eq!(started["outcome"], "started");
        assert_eq!(started["turnId"], 41);
        assert!(started["streamId"].is_u64());
        assert_eq!(
            types(&events),
            ["stream_start", "stream_chunk", "card_action", "stream_done"]
        );
        assert_eq!(events[0]["hidePrompt"], true);
        assert_eq!(events[0]["conversationId"], 7);
        assert_eq!(events[2]["outcome"], "done");
        let local_id = &started["optimisticTurn"]["localId"];
        for event in &events {
            assert_eq!(&event["localId"], local_id, "{event}");
        }
    }

    #[tokio::test]
    async fn a_card_action_without_a_turn_is_answered_at_once() {
        let (reply, events) = events_of(
            press(),
            vec![pressed(
                WidgetActionOutcome::Refused,
                "This card has changed.",
            )],
        )
        .await;
        assert_eq!(
            reply,
            json!({
                "actionId": "6f1c0e1e-7f0b", "outcome": "refused",
                "message": "This card has changed.", "widgets": [],
                "settled": true,
            })
        );
        assert_eq!(events, Vec::<Value>::new());
    }

    /// What the daemon says on that stream afterwards is the text of the turn
    /// that took the ask in, which has streams of its own.
    #[tokio::test]
    async fn the_stream_of_an_ask_ends_when_a_running_turn_takes_it_in() {
        for (accepted, how, word) in [
            (58, TakenAs::Answer, "answer"),
            (61, TakenAs::Answer, "answer"),
            (61, TakenAs::Absorbed, "absorbed"),
        ] {
            for end in [
                Some(final_answer(accepted, 57, "On Saturday.")),
                Some(Reply::Failed {
                    id: accepted,
                    reason: FailReason::Timeout,
                    message: String::new(),
                }),
                None,
            ] {
                let mut replies = vec![
                    Reply::Accepted { id: accepted },
                    progress(accepted, Some(Taken { turn_id: 58, how })),
                    Reply::QuestionCleared {
                        id: 58,
                        conversation_id: 57,
                        answer: "Yes".to_string(),
                    },
                    progress(accepted, None),
                    chunk(accepted, "On Saturday."),
                ];
                replies.extend(end);
                let (started, events) = events_of(
                    json!({ "type": "ask", "prompt": "Yes", "reply_to": 57 }),
                    replies,
                )
                .await;
                assert_eq!(types(&events), ["stream_start", "stream_taken"]);
                assert_eq!(events[0]["turnId"], accepted);
                assert_eq!(
                    events[1],
                    json!({
                        "type": "stream_taken",
                        "localId": started["optimisticTurn"]["localId"],
                        "id": accepted,
                        "turnId": accepted,
                        "takenBy": 58,
                        "as": word,
                    })
                );
            }
        }
    }

    #[tokio::test]
    async fn a_lost_connection_is_not_a_failed_turn() {
        let root = temp_dir("lost");
        let note = root.join("note.txt");
        std::fs::write(&note, "a note").unwrap();
        // An ask with a file has a loop of its own.
        for ask in [
            json!({ "type": "ask", "prompt": "Trains?" }),
            json!({ "type": "ask", "prompt": "Trains?",
                    "attachments": [{ "kind": "file", "path": note }] }),
        ] {
            let begun = || vec![Reply::Accepted { id: 58 }, progress(58, None)];
            let last = async |mut replies: Vec<Reply>, end: Option<Reply>| {
                replies.extend(end);
                let (started, events) = events_of(ask.clone(), replies).await;
                let last = events.last().unwrap().clone();
                assert_eq!(last["type"], "stream_error");
                assert_eq!(last["localId"], started["optimisticTurn"]["localId"]);
                last
            };

            let lost = last(begun(), None).await;
            assert_eq!(lost["connectionLost"], true);
            assert_eq!(lost["turnId"], 58);
            // What a host node says that has lost the server.
            let lost = last(
                begun(),
                Some(Reply::Error {
                    message: "the link is gone".to_string(),
                }),
            )
            .await;
            assert_eq!(lost["connectionLost"], true);
            assert_eq!(lost["turnId"], 58);

            let failed = last(
                begun(),
                Some(Reply::Failed {
                    id: 58,
                    reason: FailReason::Timeout,
                    message: String::new(),
                }),
            )
            .await;
            assert_eq!(failed.get("connectionLost"), None);
            // Never accepted: nothing goes on.
            assert_eq!(last(Vec::new(), None).await.get("connectionLost"), None);
        }

        let attach = json!({ "type": "attach", "conversation_id": 57 });
        let (_, events) = events_of(attach.clone(), vec![snapshot(57, 58)]).await;
        assert_eq!(types(&events), ["stream_snapshot", "stream_attach_ended"]);
        assert_eq!(events[1]["connectionLost"], true);
        assert_eq!(events[1]["conversationId"], 57);
        let (_, events) = events_of(
            attach,
            vec![Reply::Error {
                message: "nothing runs there".to_string(),
            }],
        )
        .await;
        assert_eq!(types(&events), ["stream_attach_ended"]);
        assert_eq!(events[0].get("connectionLost"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn streaming_ask_detach_status_control_and_clean_eof_over_mock_daemon() {
        let root = temp_dir("mock-daemon");
        let sock_path = root.join("daemon.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        let daemon_task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let (r, mut w) = stream.into_split();
                    let mut reader = BufReader::new(r);
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let req: Request = match serde_json::from_str(line.trim()) {
                        Ok(r) => r,
                        Err(_) => return,
                    };
                    let write_reply = |rep: &Reply| -> String {
                        let mut s = serde_json::to_string(rep).unwrap();
                        s.push('\n');
                        s
                    };
                    match req {
                        Request::Status => {
                            let rep = Reply::Status(Status {
                                agent: AgentState::Ready,
                                automated_agent: None,
                                active_threads: vec![ActiveThreadSummary {
                                    conversation_id: 10,
                                    turn_id: 11,
                                    status: ThreadRunState::NeedsAttention,
                                    profile: Some("fast".to_string()),
                                    project_slug: None,
                                    title: "Deploy check".to_string(),
                                    latest_status: Some("Waiting for confirmation".to_string()),
                                    pending_question: Some(PendingQuestion {
                                        question: "Proceed?".to_string(),
                                        kind: QuestionKind::YesNo,
                                        asked_at_ms: 1000,
                                    }),
                                    elapsed_secs: 4.0,
                                    queued_followups: 0,
                                }],
                                queued_threads: 1,
                                needs_attention_count: 1,
                                handled: 3,
                                speak: false,
                                speaking: false,
                                speaking_turn_id: None,
                                running_schedules: vec![5],
                                mcp_oauth_warnings: Vec::new(),
                            });
                            let _ = w.write_all(write_reply(&rep).as_bytes()).await;
                        }
                        Request::Ask {
                            stream: true, text, ..
                        } if text == "hang-after-chunk" => {
                            let _ = w
                                .write_all(write_reply(&Reply::Accepted { id: 50 }).as_bytes())
                                .await;
                            let _ = w
                                .write_all(
                                    write_reply(&Reply::Chunk {
                                        id: 50,
                                        text: "Partial stream...".to_string(),
                                    })
                                    .as_bytes(),
                                )
                                .await;
                            let _ = w.flush().await;
                            // Hold open until client detaches or bridge closes on EOF.
                            tokio::time::sleep(Duration::from_secs(30)).await;
                        }
                        Request::Ask { stream: true, .. } => {
                            let _ = w
                                .write_all(write_reply(&Reply::Accepted { id: 41 }).as_bytes())
                                .await;
                            let _ = w
                                .write_all(
                                    write_reply(&Reply::Progress {
                                        id: 41,
                                        status: "Thinking…".to_string(),
                                        taken: None,
                                    })
                                    .as_bytes(),
                                )
                                .await;
                            let _ = w
                                .write_all(
                                    write_reply(&Reply::Chunk {
                                        id: 41,
                                        text: "Hello **world**".to_string(),
                                    })
                                    .as_bytes(),
                                )
                                .await;
                            let _ = w
                                .write_all(
                                    write_reply(&Reply::Answer {
                                        id: 41,
                                        text: "Hello **world**".to_string(),
                                        denied: Vec::new(),
                                        suppressed: false,
                                        widgets: Vec::new(),
                                        conversation_id: Some(41),
                                        profile: Some("fast".to_string()),
                                        tool_icons: Vec::new(),
                                        project_slug: None,
                                        status_notes: Vec::new(),
                                    })
                                    .as_bytes(),
                                )
                                .await;
                        }
                        Request::Ask { stream: false, .. } => {
                            let _ = w
                                .write_all(write_reply(&Reply::Accepted { id: 42 }).as_bytes())
                                .await;
                        }
                        Request::Cancel { id, .. } => {
                            let _ = w
                                .write_all(write_reply(&Reply::Cancelled { id }).as_bytes())
                                .await;
                        }
                        Request::AnswerQuestion { .. } => {
                            let _ = w
                                .write_all(
                                    write_reply(&Reply::Ok {
                                        message: "answered".to_string(),
                                    })
                                    .as_bytes(),
                                )
                                .await;
                        }
                        Request::Attach { conversation_id } => {
                            let _ = w
                                .write_all(
                                    write_reply(&Reply::ThreadSnapshot {
                                        conversation_id,
                                        turn_id: 77,
                                        status: ThreadRunState::Running,
                                        request: "Check build".to_string(),
                                        profile: Some("deep".to_string()),
                                        project_slug: None,
                                        text_so_far: "Checking...".to_string(),
                                        progress: Some("Running".to_string()),
                                        status_notes: Vec::new(),
                                        widgets: Vec::new(),
                                        pending_question: None,
                                        queued_messages: Vec::new(),
                                    })
                                    .as_bytes(),
                                )
                                .await;
                            let _ = w
                                .write_all(
                                    write_reply(&Reply::Answer {
                                        id: 77,
                                        text: "Build green.".to_string(),
                                        denied: Vec::new(),
                                        suppressed: false,
                                        widgets: Vec::new(),
                                        conversation_id: Some(conversation_id),
                                        profile: Some("deep".to_string()),
                                        tool_icons: Vec::new(),
                                        project_slug: None,
                                        status_notes: Vec::new(),
                                    })
                                    .as_bytes(),
                                )
                                .await;
                        }
                        _ => {}
                    }
                    let _ = w.flush().await;
                });
            }
        });

        let mut cfg = base_test_cfg(&root);
        cfg.socket = Some(sock_path.clone());
        cfg.transport = Some(Transport::LocalSocket(sock_path));

        let (mut client_in, server_in) = tokio::io::duplex(128 * 1024);
        let (server_out, client_out) = tokio::io::duplex(128 * 1024);
        let bridge_task = tokio::spawn(handle_stream(cfg, BufReader::new(server_in), server_out));
        let mut out = BufReader::new(client_out);

        // 1. status
        send_cmd(&mut client_in, 1, json!({ "type": "status" })).await;
        let st = read_json_line(&mut out).await;
        assert_eq!(st["ok"], true);
        assert_eq!(st["data"]["queuedThreads"], 1);
        assert_eq!(st["data"]["needsAttentionCount"], 1);
        assert_eq!(st["data"]["runningSchedules"], json!([5]));
        assert_eq!(st["data"]["activeThreads"].as_array().unwrap().len(), 1);

        // 2. ask (complete stream: start -> progress -> chunk -> done)
        send_cmd(
            &mut client_in,
            2,
            json!({ "type": "ask", "prompt": "Say hello", "profile": "fast" }),
        )
        .await;
        let mut ask_stream_id = None;
        let mut saw_done = false;
        let mut saw_chunk = false;
        while !saw_done {
            let msg = read_json_line(&mut out).await;
            if msg.get("id").and_then(Value::as_u64) == Some(2) {
                assert_eq!(msg["ok"], true);
                ask_stream_id = msg["data"]["streamId"].as_u64();
            } else if let Some(ev) = msg.get("event").and_then(Value::as_str) {
                if ev == "stream_chunk" {
                    assert!(
                        msg["data"]["html"]
                            .as_str()
                            .unwrap()
                            .contains("<strong>world</strong>")
                    );
                    saw_chunk = true;
                } else if ev == "stream_done" {
                    assert_eq!(msg["data"]["turnId"], 41);
                    assert_eq!(msg["stream_id"].as_u64(), ask_stream_id);
                    saw_done = true;
                }
            }
        }
        assert!(saw_chunk);

        // 3. queue_prompt, cancel_thread, answer_question
        send_cmd(
            &mut client_in,
            3,
            json!({ "type": "queue_prompt", "conversation_id": 10, "prompt": "Next step" }),
        )
        .await;
        let q_res = read_json_line(&mut out).await;
        assert_eq!(q_res["ok"], true);
        assert_eq!(q_res["data"]["queued"], true);

        send_cmd(
            &mut client_in,
            4,
            json!({ "type": "cancel_thread", "conversation_id": 10 }),
        )
        .await;
        let c_res = read_json_line(&mut out).await;
        assert_eq!(c_res["ok"], true);
        assert_eq!(c_res["data"]["cancelled"], true);

        send_cmd(
            &mut client_in,
            5,
            json!({ "type": "answer_question", "conversation_id": 10, "answer": "yes" }),
        )
        .await;
        let a_res = read_json_line(&mut out).await;
        assert_eq!(a_res["ok"], true);
        assert_eq!(a_res["data"]["answered"], true);

        // 4. attach receives stream_snapshot then stream_done
        send_cmd(
            &mut client_in,
            6,
            json!({ "type": "attach", "conversation_id": 10 }),
        )
        .await;
        let mut saw_snap = false;
        let mut saw_attach_done = false;
        while !saw_attach_done {
            let msg = read_json_line(&mut out).await;
            match msg.get("event").and_then(Value::as_str) {
                Some("stream_snapshot") => {
                    assert_eq!(msg["data"]["turnId"], 77);
                    saw_snap = true;
                }
                Some("stream_done") => {
                    assert_eq!(msg["data"]["markdown"], "Build green.");
                    saw_attach_done = true;
                }
                _ => {}
            }
        }
        assert!(saw_snap);

        // 5. Start a hanging stream, verify chunk arrives, then close stdin EOF -> bridge exits cleanly.
        send_cmd(
            &mut client_in,
            7,
            json!({ "type": "ask", "prompt": "hang-after-chunk" }),
        )
        .await;
        let mut hanging_stream_id = None;
        let mut saw_partial = false;
        while !(hanging_stream_id.is_some() && saw_partial) {
            let msg = read_json_line(&mut out).await;
            if msg.get("id").and_then(Value::as_u64) == Some(7) {
                hanging_stream_id = msg["data"]["streamId"].as_u64();
            } else if msg.get("event").and_then(Value::as_str) == Some("stream_chunk") {
                saw_partial = true;
            }
        }

        // Explicit detach succeeds cleanly.
        send_cmd(
            &mut client_in,
            8,
            json!({ "type": "detach", "stream_id": hanging_stream_id.unwrap() }),
        )
        .await;
        let d_res = read_json_line(&mut out).await;
        assert_eq!(d_res["id"], 8);
        assert_eq!(d_res["ok"], true);
        assert_eq!(d_res["data"]["detached"], true);

        // Start another hanging stream and trigger immediate stdin EOF -> must abort & exit promptly.
        send_cmd(
            &mut client_in,
            9,
            json!({ "type": "ask", "prompt": "hang-after-chunk" }),
        )
        .await;
        let _ = read_json_line(&mut out).await;
        drop(client_in);

        tokio::time::timeout(Duration::from_secs(3), bridge_task)
            .await
            .expect("bridge must exit promptly on stdin EOF")
            .unwrap()
            .unwrap();

        daemon_task.abort();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn projects_schedules_coding_and_remarkable_commands_end_to_end() {
        let root = temp_dir("proj-sched-coding");
        let mut cfg = base_test_cfg(&root);
        cfg.config.present.remarkable_command =
            vec!["/nonexistent/hc-remarkable-binary".to_string()];
        let state_dir = root.join("state");

        // Create a dual-store project with one sub-page.
        let summary = projects::create_project(
            &cfg.config,
            &state_dir,
            projects::CreateProjectOpts {
                title: "Bridge Demo".to_string(),
                slug: Some("bridge-demo".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        let subpage = summary.project_dir.join("notes.md");
        std::fs::write(&subpage, "# Design Notes\n\nSub-page content.\n").unwrap();

        // Create a scheduled job in SQLite.
        let now_ms = store::unix_timestamp_ms();
        let _job = store::create_schedule(
            &state_dir,
            &store::NewSchedule {
                name: "morning-check".to_string(),
                schedule_spec: "every 1h".to_string(),
                prompt: "Check alerts".to_string(),
                profile: "fast".to_string(),
                script: String::new(),
                no_agent: false,
                suppress_token: None,
                failure_deliver: store::FailureDeliver::Notify,
                max_runs: None,
                expires_at: None,
                next_run_at: now_ms + 3_600_000,
            },
            32,
        )
        .unwrap();

        // Seed a turn so set_thread_project can tag it offline.
        let (store_handle, _) = Store::open(&state_dir, &HistoryConfig::default()).unwrap();
        store_handle.create_turn(NewTurn {
            id: 21,
            lane: store::Lane::Thread,
            status: TurnStatus::Running,
            profile: "fast".to_string(),
            conversation_id: 21,
            created_at_ms: now_ms - 1_000,
            request: "Project kickoff".to_string(),
            attachments: Vec::new(),
            origin: TurnOrigin::Typed,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: None,
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
        });
        store_handle.finish_completed_with_details(
            21,
            "Kickoff complete.".to_string(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
            now_ms,
        );
        store_handle.flush().await;
        store_handle.shutdown().await;

        let (mut client_in, server_in) = tokio::io::duplex(128 * 1024);
        let (server_out, client_out) = tokio::io::duplex(128 * 1024);
        let bridge_task = tokio::spawn(handle_stream(cfg, BufReader::new(server_in), server_out));
        let mut out = BufReader::new(client_out);

        // 1. load_projects & open_project
        send_cmd(&mut client_in, 1, json!({ "type": "load_projects" })).await;
        let lp = read_json_line(&mut out).await;
        assert_eq!(lp["ok"], true);
        assert_eq!(lp["data"]["projects"].as_array().unwrap().len(), 1);
        assert_eq!(lp["data"]["projects"][0]["summary"]["slug"], "bridge-demo");

        send_cmd(
            &mut client_in,
            2,
            json!({ "type": "open_project", "slug": "bridge-demo" }),
        )
        .await;
        let op = read_json_line(&mut out).await;
        assert_eq!(op["ok"], true);
        assert_eq!(op["data"]["summary"]["slug"], "bridge-demo");

        // 2. preview_project_page succeeds for sub-page and blocks traversal
        send_cmd(
            &mut client_in,
            3,
            json!({ "type": "preview_project_page", "slug": "bridge-demo", "rel_path": "notes.md" }),
        )
        .await;
        let pp = read_json_line(&mut out).await;
        assert_eq!(pp["ok"], true);
        assert_eq!(pp["data"]["title"], "Design Notes");
        assert!(
            pp["data"]["html"]
                .as_str()
                .unwrap()
                .contains("Sub-page content.")
        );

        send_cmd(
            &mut client_in,
            4,
            json!({ "type": "preview_project_page", "slug": "bridge-demo", "rel_path": "../secret.md" }),
        )
        .await;
        let pp_bad = read_json_line(&mut out).await;
        assert_eq!(pp_bad["ok"], false);

        // 3. save_project_memory & update_project_meta & set_thread_project
        send_cmd(
            &mut client_in,
            5,
            json!({
                "type": "save_project_memory",
                "slug": "bridge-demo",
                "content": "## Decisions\n- Use NDJSON over stdio\n"
            }),
        )
        .await;
        let spm = read_json_line(&mut out).await;
        assert_eq!(spm["ok"], true);
        assert!(
            spm["data"]["memory"]["target_content"]
                .as_str()
                .unwrap()
                .contains("Use NDJSON over stdio")
        );

        send_cmd(
            &mut client_in,
            6,
            json!({
                "type": "update_project_meta",
                "slug": "bridge-demo",
                "status": "done",
                "pinned": true,
                "description": "Viewer sidecar project",
                "repo_paths": ["/tmp/demo-repo"]
            }),
        )
        .await;
        let upm = read_json_line(&mut out).await;
        assert_eq!(upm["ok"], true);
        assert_eq!(upm["data"]["project"]["summary"]["status"], "done");
        assert_eq!(upm["data"]["project"]["summary"]["pinned"], true);

        send_cmd(
            &mut client_in,
            7,
            json!({ "type": "set_thread_project", "conversation_id": 21, "project_slug": "bridge-demo" }),
        )
        .await;
        let stp = read_json_line(&mut out).await;
        assert_eq!(stp["ok"], true);
        assert_eq!(stp["data"]["conversationId"], 21);
        assert_eq!(stp["data"]["projectSlug"], "bridge-demo");

        // 4. load_schedules, open_schedule, schedule_action (disable -> enable -> delete)
        send_cmd(&mut client_in, 8, json!({ "type": "load_schedules" })).await;
        let ls = read_json_line(&mut out).await;
        assert_eq!(ls["ok"], true);
        assert_eq!(ls["data"]["schedules"].as_array().unwrap().len(), 1);

        send_cmd(
            &mut client_in,
            9,
            json!({ "type": "open_schedule", "target": "morning-check" }),
        )
        .await;
        let os = read_json_line(&mut out).await;
        assert_eq!(os["ok"], true);
        assert_eq!(os["data"]["summary"]["name"], "morning-check");

        send_cmd(
            &mut client_in,
            10,
            json!({ "type": "schedule_action", "action": "disable", "target": "morning-check" }),
        )
        .await;
        let sa_dis = read_json_line(&mut out).await;
        assert_eq!(sa_dis["ok"], true);
        assert_eq!(sa_dis["data"]["ok"], true);
        assert_eq!(sa_dis["data"]["message"], "Paused schedule `morning-check`");

        send_cmd(
            &mut client_in,
            11,
            json!({ "type": "schedule_action", "action": "enable", "target": "morning-check" }),
        )
        .await;
        let sa_en = read_json_line(&mut out).await;
        assert_eq!(sa_en["ok"], true);
        assert_eq!(sa_en["data"]["message"], "Resumed schedule `morning-check`");

        send_cmd(
            &mut client_in,
            12,
            json!({ "type": "schedule_action", "action": "delete", "target": "morning-check" }),
        )
        .await;
        let sa_del = read_json_line(&mut out).await;
        assert_eq!(sa_del["ok"], true);
        assert_eq!(
            sa_del["data"]["message"],
            "Deleted schedule `morning-check`"
        );

        // 5. send_to_remarkable rejects invalid scheme synchronously, emits remarkable_result for valid URL
        send_cmd(
            &mut client_in,
            13,
            json!({ "type": "send_to_remarkable", "url": "javascript:alert(1)" }),
        )
        .await;
        let rm_bad = read_json_line(&mut out).await;
        assert_eq!(rm_bad["id"], 13);
        assert_eq!(rm_bad["ok"], false);

        send_cmd(
            &mut client_in,
            14,
            json!({
                "type": "send_to_remarkable",
                "url": "https://example.org/essay",
                "title": "Essay",
                "request_id": "rm-test-1"
            }),
        )
        .await;
        let mut saw_rm_reply = false;
        let mut saw_rm_event = false;
        while !(saw_rm_reply && saw_rm_event) {
            let msg = read_json_line(&mut out).await;
            if msg.get("id").and_then(Value::as_u64) == Some(14) {
                assert_eq!(msg["ok"], true);
                assert_eq!(msg["data"]["started"], true);
                saw_rm_reply = true;
            } else if msg.get("event").and_then(Value::as_str) == Some("remarkable_result") {
                assert_eq!(msg["data"]["ok"], false);
                assert_eq!(msg["data"]["requestId"], "rm-test-1");
                assert_eq!(msg["data"]["url"], "https://example.org/essay");
                saw_rm_event = true;
            }
        }

        drop(client_in);
        bridge_task.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn coding_and_attachment_ask_work_over_mock_daemon() {
        let root = temp_dir("coding-attach");
        let sock_path = root.join("daemon.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        let note_file = root.join("snippet.txt");
        std::fs::write(&note_file, "hello attachment").unwrap();

        let daemon_task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let (r, mut w) = stream.into_split();
                    let mut reader = BufReader::new(r);
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let req: Request = match serde_json::from_str(line.trim()) {
                        Ok(r) => r,
                        Err(_) => return,
                    };
                    let write_reply = |rep: &Reply| -> String {
                        let mut s = serde_json::to_string(rep).unwrap();
                        s.push('\n');
                        s
                    };
                    match req {
                        Request::CodingList { .. } => {
                            let rep = Reply::CodingList {
                                sessions: Vec::new(),
                                warnings: vec!["no active sessions".to_string()],
                            };
                            let _ = w.write_all(write_reply(&rep).as_bytes()).await;
                        }
                        Request::CodingTakeover { id } => {
                            let rep = Reply::CodingResult {
                                payload: json!({ "id": id, "takenOver": true }),
                            };
                            let _ = w.write_all(write_reply(&rep).as_bytes()).await;
                        }
                        Request::CodingStop { id } => {
                            let rep = Reply::Ok {
                                message: format!("stopped {id}"),
                            };
                            let _ = w.write_all(write_reply(&rep).as_bytes()).await;
                        }
                        Request::Ask { attachments, .. } => {
                            let count = attachments.len();
                            let _ = w
                                .write_all(write_reply(&Reply::Accepted { id: 88 }).as_bytes())
                                .await;
                            let _ = w
                                .write_all(
                                    write_reply(&Reply::Answer {
                                        id: 88,
                                        text: format!("Received {count} attachment(s)."),
                                        denied: Vec::new(),
                                        suppressed: false,
                                        widgets: Vec::new(),
                                        conversation_id: Some(88),
                                        profile: None,
                                        tool_icons: Vec::new(),
                                        project_slug: None,
                                        status_notes: Vec::new(),
                                    })
                                    .as_bytes(),
                                )
                                .await;
                        }
                        _ => {}
                    }
                    let _ = w.flush().await;
                });
            }
        });

        let mut cfg = base_test_cfg(&root);
        cfg.socket = Some(sock_path.clone());
        cfg.transport = Some(Transport::LocalSocket(sock_path));

        let (mut client_in, server_in) = tokio::io::duplex(128 * 1024);
        let (server_out, client_out) = tokio::io::duplex(128 * 1024);
        let bridge_task = tokio::spawn(handle_stream(cfg, BufReader::new(server_in), server_out));
        let mut out = BufReader::new(client_out);

        // 1. list_coding & coding_action
        send_cmd(
            &mut client_in,
            1,
            json!({ "type": "list_coding", "limit": 10, "include_terminal": true }),
        )
        .await;
        let lc = read_json_line(&mut out).await;
        assert_eq!(lc["ok"], true);
        assert_eq!(lc["data"]["warnings"], json!(["no active sessions"]));

        send_cmd(
            &mut client_in,
            2,
            json!({ "type": "coding_action", "action": "takeover", "id": "sess-1" }),
        )
        .await;
        let ca1 = read_json_line(&mut out).await;
        assert_eq!(ca1["ok"], true);
        assert_eq!(ca1["data"]["payload"]["takenOver"], true);

        send_cmd(
            &mut client_in,
            3,
            json!({ "type": "coding_action", "action": "stop", "id": "sess-1" }),
        )
        .await;
        let ca2 = read_json_line(&mut out).await;
        assert_eq!(ca2["ok"], true);
        assert_eq!(ca2["data"]["payload"]["message"], "stopped sess-1");

        // 2. ask with missing attachment fails fast
        send_cmd(
            &mut client_in,
            4,
            json!({
                "type": "ask",
                "prompt": "Read file",
                "attachments": [{ "kind": "file", "path": root.join("missing.txt").to_str().unwrap() }]
            }),
        )
        .await;
        let bad_att = read_json_line(&mut out).await;
        assert_eq!(bad_att["id"], 4);
        assert_eq!(bad_att["ok"], false);

        // 3. ask with valid attachment streams answer cleanly
        send_cmd(
            &mut client_in,
            5,
            json!({
                "type": "ask",
                "prompt": "Read file",
                "attachments": [{ "kind": "file", "path": note_file.to_str().unwrap() }]
            }),
        )
        .await;
        let mut saw_done = false;
        while !saw_done {
            let msg = read_json_line(&mut out).await;
            if msg.get("event").and_then(Value::as_str) == Some("stream_done") {
                assert_eq!(msg["data"]["markdown"], "Received 1 attachment(s).");
                saw_done = true;
            }
        }

        drop(client_in);
        bridge_task.await.unwrap().unwrap();
        daemon_task.abort();
        let _ = std::fs::remove_dir_all(&root);
    }
}
