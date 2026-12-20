//! The protocol spoken over `$XDG_RUNTIME_DIR/hey-computer.sock`.
//!
//! One JSON object per line in each direction. A client sends one request
//! and reads replies until the daemon closes the connection:
//!
//! - `{"type":"ask","text":"…"}` → `{"type":"accepted","id":1}`, and the
//!   daemon presents the answer itself.
//! - `{"type":"ask","text":"…","wait":true}` → `accepted`, then one
//!   `answer` or `failed` line; the daemon presents nothing. Closing the
//!   connection before that cancels the request, and so does shutting down
//!   only the writing side (as `socat` and `nc -N` do at the end of input):
//!   a waiting client keeps its side open until the answer arrives.
//! - `{"type":"ask","text":"…","wait":true,"stream":true,"reply_to":7}` →
//!   `accepted`, zero or more `progress` / `chunk` / `widget` / `status_note` /
//!   `question` / `question_cleared` / `inbox_queued` / `reset` lines,
//!   and a terminal `answer` or `failed` line. For interactive (non-`caller`)
//!   streams, closing the connection before completion detaches passively
//!   without cancelling the turn and transitions progress/completion to normal
//!   background desktop presentation; send `cancel` explicitly to stop it.
//! - `{"type":"attach","conversation_id":7}` → `thread_snapshot`, followed by
//!   live stream updates for an active, `needs_attention`, or `waiting_coding`
//!   conversation without owning or cancelling it on disconnect.
//! - `{"type":"answer_question","conversation_id":7,"answer":"yes"}` →
//!   `ok` (answers an active `needs_attention` runtime question).
//! - `"new": true` on an ask forces a fresh conversation and opts out of
//!   automatic `attach_to_thread`.
//! - `"automated": true` on an ask (or delegate) marks work no person started
//!   just now (scheduled jobs, collector scripts, an automated agent's own
//!   `hey-computer ask`). It runs on the API-key agent (`[automation]`), never on
//!   the OAuth login, and fails with `unconfigured` when none is set up.
//! - `{"type":"cancel"}` (or `{"type":"cancel","id":7}`) →
//!   `{"type":"cancelled","id":1}` (`null` when nothing matched).
//! - `{"type":"status"}` → `{"type":"status",…}`.
//! - `{"type":"speak","action":"toggle"}` → `{"type":"speak_status",…}`.
//! - `{"type":"read_aloud","text":"…"}` → `{"type":"speak_started","id":…}`,
//!   then `{"type":"speak_finished","id":…}` when playback completes or is
//!   stopped; closing the connection stops speech immediately.
//! - `{"type":"schedule_reload"}` → `{"type":"ok","message":"…"}` (wakes the
//!   daemon scheduler after a CLI schedule edit).
//! - `{"type":"schedule_run","target":"…"}` → `{"type":"ok","message":"…"}`
//!   (triggers an immediate test run of a scheduled job).
//! - `{"type":"memory_reload"}` → `{"type":"ok","message":"…"}` (reloads user
//!   memory files and refreshes the agent workspace immediately).
//!
//! A line the daemon cannot use gets `{"type":"error","message":"…"}`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The longest request line the daemon reads. Allows up to 16 MiB of raw
/// inline attachments encoded as base64 JSON alongside a bounded prompt.
pub const MAX_REQUEST_LINE: usize = 24 * 1024 * 1024;

/// Maximum JSON-encoded byte length of `Request::Ask.text` (and stdin text
/// prompts), keeping plain text prompts bounded even though
/// [`MAX_REQUEST_LINE`] permits larger inline binary attachments.
pub const MAX_PROMPT_TEXT_BYTES: usize = 256 * 1024;

/// Version advertised in [`WsServerFrame::Hello`].
pub const WS_PROTOCOL_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    File,
    Image,
}

fn path_is_empty(path: &std::path::Path) -> bool {
    path.as_os_str().is_empty()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    pub kind: AttachmentKind,
    #[serde(default, skip_serializing_if = "path_is_empty")]
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_base64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// Multi-host invocation provenance and optional remote ambient context pushed
/// alongside `Request::Ask`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OriginContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient_context: Option<String>,
}

/// Structured widget card or custom interactive HTML/SVG surface captured from
/// `hey-computer mcp-ui` (`show_widget` / `propose_widget_template`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetSpec {
    pub id: String,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

/// Who a turn is for, which decides the agent process and so the credential
/// it runs with: a person's own request uses the OAuth login, automated work
/// (scheduled jobs, notification and messenger enrichment, phone self-chat,
/// and distill) uses the API-key agent from `[automation]`.
/// There is deliberately no `Default`: every caller has to choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    Human,
    Automated,
}

impl Actor {
    pub fn is_automated(self) -> bool {
        self == Self::Automated
    }

    pub fn from_automated(automated: bool) -> Self {
        if automated {
            Self::Automated
        } else {
            Self::Human
        }
    }
}

/// Set by the daemon on each agent process, and so inherited by everything the
/// agent runs (shell tools, MCP servers): `human` for the OAuth agent,
/// `automated` for the API-key agent.
pub const ACTOR_ENV: &str = "HEY_COMPUTER_ACTOR";

/// The `ACTOR_ENV` value for `actor`.
pub fn actor_env_value(actor: Actor) -> &'static str {
    match actor {
        Actor::Human => "human",
        Actor::Automated => "automated",
    }
}

/// Whether a client runs inside automated work: under the API-key agent
/// (`HEY_COMPUTER_ACTOR=automated`) or a scheduled job's collector script
/// (`HEY_COMPUTER_SCHEDULE_ID`). Its asks are then automated as well.
pub fn automated_from_env() -> bool {
    std::env::var(ACTOR_ENV).is_ok_and(|v| v == actor_env_value(Actor::Automated))
        || std::env::var_os("HEY_COMPUTER_SCHEDULE_ID").is_some_and(|v| !v.is_empty())
}

/// Where an `ask` request originated; used by automatic routing and voice-only
/// spoken TTS responses.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputSource {
    #[default]
    Cli,
    Voice,
    Typed,
}

impl InputSource {
    fn is_default(&self) -> bool {
        *self == Self::Cli
    }
}

/// Control action for runtime spoken-answer (`present.speak`) state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeakAction {
    On,
    Off,
    Toggle,
    Stop,
    Status,
}

/// Kind of runtime clarification question emitted by a thread (`mcp-threads`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionKind {
    YesNo,
    Open,
}

impl QuestionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::YesNo => "yes_no",
            Self::Open => "open",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "yes_no" => Some(Self::YesNo),
            "open" => Some(Self::Open),
            _ => None,
        }
    }
}

impl std::fmt::Display for QuestionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Notification mode for `mcp-threads` `notify_user`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyKind {
    Status,
    Question,
}

/// Classification for a thread's persisted status log entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusNoteKind {
    Status,
    Narration,
    Question,
}

/// One milestone, tool narration, or resolved question in a thread's status log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusNote {
    pub at_ms: i64,
    pub kind: StatusNoteKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

/// Unanswered runtime clarification question pausing a `needs_attention` thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingQuestion {
    pub question: String,
    pub kind: QuestionKind,
    pub asked_at_ms: i64,
}

/// Queued follow-up or peer-thread message waiting in a thread's runtime inbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxMessage {
    pub at_ms: i64,
    /// Sender label (e.g. `"user"` or `"thread:#42"`).
    pub from: String,
    pub text: String,
}

/// Live execution state of an active or queued user thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadRunState {
    NeedsAttention,
    Running,
    WaitingCoding,
    Queued,
}

/// Summary of an active or queued thread returned by `status` and `thread_list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveThreadSummary {
    pub conversation_id: u64,
    pub turn_id: u64,
    pub status: ThreadRunState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_question: Option<PendingQuestion>,
    pub elapsed_secs: f64,
    #[serde(default)]
    pub queued_followups: usize,
}

/// Summary of a recently completed visible human thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentThreadSummary {
    pub conversation_id: u64,
    pub latest_turn_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    pub title: String,
    pub answer_preview: String,
    pub finished_at_ms: i64,
    #[serde(default)]
    pub warm: bool,
    pub turn_count: usize,
}

/// Action applied when resuming a persisted notification draft checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftAction {
    Copy,
    Paste,
    Edit,
    Dismiss,
}

/// Release action sent back to SwayNC (or CLI) for a held desktop notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyReleaseAction {
    ShowRaw,
    ShowEnriched,
}

impl DraftAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Paste => "paste",
            Self::Edit => "edit",
            Self::Dismiss => "dismiss",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "copy" => Some(Self::Copy),
            "paste" => Some(Self::Paste),
            "edit" => Some(Self::Edit),
            "dismiss" => Some(Self::Dismiss),
            _ => None,
        }
    }
}

impl std::fmt::Display for DraftAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Coding-CLI caller identity (`--caller claude|agy`) for isolated, hidden
/// assistant callbacks from external coding CLIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallerKind {
    Claude,
    Agy,
}

impl CallerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Agy => "agy",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "claude" => Some(Self::Claude),
            "agy" => Some(Self::Agy),
            _ => None,
        }
    }
}

impl std::fmt::Display for CallerKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn default_coding_answer_action() -> String {
    "accept".to_string()
}

fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Ask {
        text: String,
        /// Wait for the answer on this connection instead of having the
        /// daemon present it.
        #[serde(default)]
        wait: bool,
        /// Start a fresh conversation and opt out of automatic `attach_to_thread`.
        #[serde(default)]
        new: bool,
        /// Optional named profile from `[profiles.<name>]` (or `"default"`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// Suppress presentation/stdout when the trimmed answer equals this token.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        suppress_token: Option<String>,
        /// Optional file or image attachments (absolute paths read by the daemon).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<Attachment>,
        /// Origin of the request (`cli`, `voice`, or `typed`).
        #[serde(default, skip_serializing_if = "InputSource::is_default")]
        source: InputSource,
        /// Continue the conversation of an earlier turn ID (reusing the live
        /// ACP session when still open, or seeding a fresh session from
        /// `history.db` when closed).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to: Option<u64>,
        /// When `reply_to` targets a running thread, cancel the in-flight prompt
        /// via `session/cancel` and redirect immediately instead of queueing next.
        #[serde(default, skip_serializing_if = "is_false")]
        interrupt: bool,
        /// Cross-thread wakeup hop depth (capped at `<= 1`).
        #[serde(default, skip_serializing_if = "is_zero_u8")]
        thread_hop: u8,
        /// Stream incremental `progress`, `chunk`, `widget`, `status_note`,
        /// `question`, `question_cleared`, `inbox_queued`, and `reset` lines
        /// before the final `answer` / `failed` line (implies `wait = true`).
        /// For non-`caller` requests, disconnecting detaches passively and
        /// transitions completion to background desktop presentation instead of
        /// cancelling the turn.
        #[serde(default, skip_serializing_if = "is_false")]
        stream: bool,
        /// Tag the turn with `origin = "distill"` so `hey-computer distill`
        /// never re-distills its own review runs.
        #[serde(default, skip_serializing_if = "is_false")]
        distill: bool,
        /// Optional parent schedule ID linking a CLI-triggered scheduled turn
        /// (such as `hey-computer distill` run from a collector script) to
        /// its originating row in `schedules`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schedule_id: Option<u64>,
        /// Automated work rather than a person's request: runs on the API-key
        /// agent (`[automation]`), never on the OAuth login.
        #[serde(default, skip_serializing_if = "is_false")]
        automated: bool,
        /// Optional project slug to scope this turn to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        /// External coding-CLI caller (`claude` or `agy`) routing into the
        /// isolated, hidden caller lane.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller: Option<CallerKind>,
        /// Working directory reported by the external coding-CLI caller.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_cwd: Option<PathBuf>,
        /// Orchestration recursion depth (`0` for direct user-started CLIs,
        /// `1` for orchestrated CLIs, rejected at `>= 2`).
        #[serde(default, skip_serializing_if = "is_zero_u8")]
        depth: u8,
        /// Optional orchestrated coding-session ID for callback correlation.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        orchestrated_session_id: Option<String>,
        /// Optional multi-host invocation provenance and pushed ambient context.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<OriginContext>,
    },
    /// Attach a live streaming client (such as `hey-computer-viewer`) to an
    /// active, `needs_attention`, or `waiting_coding` conversation without
    /// owning/cancelling it on disconnect.
    Attach {
        conversation_id: u64,
    },
    /// Answer an active `needs_attention` runtime question (used by SwayNC
    /// `Yes`/`No` action buttons and Viewer inline buttons).
    AnswerQuestion {
        conversation_id: u64,
        answer: String,
    },
    /// Internal `mcp-threads` notification or blocking runtime question.
    ThreadNotify {
        kind: NotifyKind,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        question_kind: Option<QuestionKind>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-threads` active/recent thread listing.
    ThreadList {
        #[serde(default)]
        include_recent: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-threads` transcript read for a thread.
    ThreadRead {
        conversation_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-threads` request to rehome the calling turn onto an
    /// existing conversation.
    ThreadAttach {
        target_conversation_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-threads` peer message delivery (or idle thread wakeup).
    ThreadSendMessage {
        target_conversation_id: u64,
        message: String,
        #[serde(default)]
        wake_if_idle: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-threads` inbox drain for the calling thread.
    ThreadCheckInbox {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-threads` thread cancellation request.
    ThreadCancel {
        target_conversation_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal (`mcp-threads`): wait briefly for orchestrated coding sessions
    /// and, if still running, arm a daemon-side wakeup barrier on the calling turn.
    ThreadWaitCoding {
        ids: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    Cancel {
        /// When omitted, cancels the active thread (or ongoing TTS speech);
        /// when set, cancels the matching turn or conversation id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
        /// When true, leave orchestrator-owned coding sessions spawned by the
        /// cancelled turn running instead of cascade-stopping them.
        #[serde(default, skip_serializing_if = "is_false")]
        keep_coding: bool,
    },
    Status,
    /// Query or toggle spoken answers (`present.speak`) in the running daemon.
    Speak {
        action: SpeakAction,
    },
    /// Speak arbitrary Markdown or plain text on demand (bypassing
    /// `speak_enabled` and short-answer cutoffs). Streams `SpeakStarted`, then
    /// `SpeakFinished`; closing the connection stops speech immediately.
    ReadAloud {
        text: String,
    },
    /// Wake the daemon's scheduler after a CLI mutation to `schedules`.
    ScheduleReload,
    /// Trigger an immediate test run of a scheduled job by numeric id or name.
    ScheduleRun {
        target: String,
    },
    /// Reload user memory files and refresh the agent workspace immediately.
    MemoryReload,
    /// Hold-and-enrich an incoming desktop notification (sent by SwayNC's
    /// `hcHold.vala` or `hey-computer draft hold`). Streams `NotifyAccepted`
    /// (when held) followed by `NotifyRelease`.
    NotifyHold {
        #[serde(default)]
        noti_id: u32,
        #[serde(default)]
        replaces_id: u32,
        app_name: String,
        #[serde(default)]
        desktop_entry: String,
        #[serde(default)]
        summary: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        category: String,
        #[serde(default)]
        urgency: String,
        #[serde(default)]
        has_default_action: bool,
        #[serde(default)]
        dnd: bool,
    },
    /// Atomically claim and resume a persisted notification draft checkpoint
    /// by single-use resume token (or numeric `#id` / `id`).
    DraftResume {
        token: String,
        action: DraftAction,
    },
    /// Atomically tag (or clear) `project_slug` across every turn of a conversation.
    TagConversationProject {
        /// Target root conversation ID; when omitted, the daemon resolves the
        /// active in-flight conversation (falling back to the follow-up window
        /// or latest visible turn).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conversation_id: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_slug: Option<String>,
    },
    /// Rescan Obsidian vault project hubs and refresh the in-memory project index.
    ProjectsReload,
    /// Spawn a new orchestrated coding-CLI session.
    CodingStart {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cli: Option<String>,
        cwd: PathBuf,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_slug: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// Optional spawning assistant turn ID (used for cancel cascade).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_turn_id: Option<u64>,
        /// True when invoked from inside a `hey-computer` agent turn
        /// (`HEY_COMPUTER_AGENT_TURN=1`), allowing unambiguous single-turn
        /// parent association when `parent_turn_id` is omitted.
        #[serde(default, skip_serializing_if = "is_false")]
        from_agent_turn: bool,
    },
    /// Send a follow-up prompt to an idle orchestrated coding-CLI session.
    CodingSend {
        id: String,
        prompt: String,
    },
    /// Answer, decline, or cancel a pending question on a coding session in `needs_attention`.
    CodingAnswer {
        id: String,
        #[serde(default = "default_coding_answer_action")]
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answers: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// Query status for one orchestrated coding session (or all when `id` is `None`).
    CodingStatus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// Block until all specified orchestrated coding sessions leave active
    /// states (`spawning`/`running`/`handing_back`) or until `timeout_ms` elapses.
    CodingWait {
        ids: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Hand live control of an orchestrated coding session over to the user.
    CodingTakeover {
        id: String,
    },
    /// Hand an interactively taken-over coding session back to the orchestrator.
    CodingHandback {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    /// Stop and clean up an orchestrated coding session.
    CodingStop {
        id: String,
    },
    /// Query the history feed over the daemon protocol.
    HistoryFeed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lane: Option<crate::store::Lane>,
        #[serde(default)]
        no_threads: bool,
        #[serde(default)]
        include_failed: bool,
        #[serde(default)]
        include_suppressed: bool,
        #[serde(default)]
        include_hidden: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_slug: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since_ms: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
    },
    /// Fetch one turn record by numeric ID.
    TurnGet {
        id: u64,
    },
    /// Fetch chronological turns for a conversation ID.
    ConversationGet {
        id: u64,
        #[serde(default)]
        include_hidden: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// Fetch the newest completed visible answer in `lane` (`None` = any lane).
    LastGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lane: Option<crate::store::Lane>,
    },
    /// Search completed turns using the daemon's SQLite FTS5 index.
    RecallSearch {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since_ms: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until_ms: Option<i64>,
        #[serde(default)]
        user_only: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_slug: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lane: Option<crate::store::Lane>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sort: Option<crate::store::RecallSort>,
        #[serde(default)]
        match_any: bool,
        #[serde(default)]
        full: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_chars: Option<usize>,
        #[serde(default)]
        raw_fts: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// List persisted schedules.
    ScheduleList {
        #[serde(default)]
        include_disabled: bool,
    },
    /// Inspect one schedule together with its recent turns.
    ScheduleGet {
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recent_turns_limit: Option<usize>,
    },
    /// Create a new persisted scheduled job and wake the scheduler.
    ScheduleAdd {
        name: String,
        schedule_spec: String,
        #[serde(default)]
        prompt: String,
        #[serde(default)]
        profile: String,
        #[serde(default)]
        script: String,
        #[serde(default)]
        no_agent: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        suppress_token: Option<String>,
        #[serde(default)]
        failure_deliver: crate::store::FailureDeliver,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_runs: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires_at: Option<i64>,
    },
    /// Enable or disable a persisted scheduled job and wake the scheduler.
    ScheduleSetEnabled {
        target: String,
        enabled: bool,
    },
    /// Remove a persisted scheduled job and wake the scheduler.
    ScheduleRemove {
        target: String,
    },
    /// List persisted notification draft checkpoints.
    DraftList {
        #[serde(default)]
        include_all: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// Look up one draft checkpoint by token or numeric ID.
    DraftGet {
        target: String,
    },
    /// Inspect global durable memory sources and mutable target budget.
    MemoryInspect,
    /// Atomically replace global mutable memory and reload the daemon.
    MemoryWrite {
        content: String,
    },
    /// Append a deduplicated bullet entry to global mutable memory and reload.
    MemoryAppend {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        section: Option<String>,
        text: String,
    },
    /// List discovered dual-store projects.
    ProjectsList {
        #[serde(default)]
        include_all: bool,
    },
    /// Load full dual-store details for one project slug.
    ProjectGet {
        slug: String,
    },
    /// Atomically replace a project's private `memory.md`.
    ProjectMemoryWrite {
        slug: String,
        content: String,
    },
    /// List enrolled devices and host nodes.
    DeviceList,
    /// Create a single-use enrollment token for a device or host node.
    DeviceCreateEnrollToken {
        name: String,
        role: crate::store::DeviceRole,
        #[serde(default)]
        capabilities: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ttl_secs: Option<u64>,
    },
    /// Revoke an enrolled device immediately.
    DeviceRevoke {
        id: String,
    },
    /// Create a single-use bootstrap token for registering a WebAuthn passkey.
    PasskeyBootstrapCreate {
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ttl_secs: Option<u64>,
    },
    /// Inspect the private CA certificate and fingerprint.
    ServerCaInfo,
    /// List recent metadata-only security/execution audit entries.
    AuditList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// Internal `mcp-hosts` / diagnostics: list live connected host nodes.
    HostList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
        #[serde(default, skip_serializing_if = "is_false")]
        from_mcp: bool,
    },
    /// Internal `mcp-hosts`: probe ambient context from a connected host node.
    HostProbeContext {
        host: String,
        #[serde(default)]
        include_browser: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: execute a command on a connected host node (`SEC-4`/`SEC-5`).
    HostExec {
        host: String,
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_secs: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: present a notification (optionally spoken) on a host node.
    HostPresent {
        host: String,
        title: String,
        body: String,
        #[serde(default)]
        speak: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: copy text to the clipboard of a connected host node.
    HostClipboardCopy {
        host: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: open an http/https URL on a connected host node.
    HostOpenUrl {
        host: String,
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    /// The request has a number and will run.
    Accepted {
        id: u64,
    },
    /// Streamed text delta (`stream: true` connections only).
    Chunk {
        id: u64,
        text: String,
    },
    /// Streamed tool/progress summary (`stream: true` connections only).
    Progress {
        id: u64,
        status: String,
    },
    /// Streamed widget payload captured from `mcp-ui` (`stream: true` only).
    Widget {
        id: u64,
        widget: WidgetSpec,
    },
    /// Discard previously streamed chunks/widgets for `id` (e.g. Tier 2 retry).
    Reset {
        id: u64,
    },
    Answer {
        id: u64,
        text: String,
        /// Commands the agent asked for and was refused.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        denied: Vec<String>,
        /// True when the answer matched `suppress_token`.
        #[serde(default, skip_serializing_if = "is_false")]
        suppressed: bool,
        /// Structured widgets captured from `mcp-ui` during this turn.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        widgets: Vec<WidgetSpec>,
        /// Root conversation ID for follow-up linkage.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conversation_id: Option<u64>,
        /// Effective profile name (when non-default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// Sequential Nerd Font tool/MCP icons collected during this turn.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_icons: Vec<String>,
        /// Project slug associated with this turn, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_slug: Option<String>,
        /// Status notes, tool narrations, and resolved runtime questions emitted during this turn.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        status_notes: Vec<StatusNote>,
    },
    /// Initial state snapshot sent on `Attach` before streaming live updates.
    ThreadSnapshot {
        conversation_id: u64,
        turn_id: u64,
        status: ThreadRunState,
        request: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_slug: Option<String>,
        text_so_far: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        status_notes: Vec<StatusNote>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        widgets: Vec<WidgetSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pending_question: Option<PendingQuestion>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        queued_messages: Vec<InboxMessage>,
    },
    /// Streamed milestone or tool-narration entry appended to a turn's status log.
    StatusNote {
        id: u64,
        note: StatusNote,
    },
    /// Streamed notification that a thread is now paused on a runtime question.
    Question {
        id: u64,
        conversation_id: u64,
        question: PendingQuestion,
    },
    /// Streamed notification that a thread's runtime question was answered.
    QuestionCleared {
        id: u64,
        conversation_id: u64,
        answer: String,
    },
    /// Streamed notification that a message was queued into a thread's inbox.
    InboxQueued {
        conversation_id: u64,
        message: InboxMessage,
    },
    /// Reply to `ThreadNotify` when `kind == Question` and the user answers.
    QuestionAnswered {
        answer: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inbox: Vec<InboxMessage>,
    },
    /// Reply to `ThreadNotify` when `kind == Status`.
    ThreadNotifyAck {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inbox: Vec<InboxMessage>,
    },
    /// Reply to `ThreadList`.
    ThreadList {
        active: Vec<ActiveThreadSummary>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        recent: Vec<RecentThreadSummary>,
    },
    /// Reply to `ThreadRead`.
    ThreadTranscript {
        conversation_id: u64,
        content: String,
    },
    /// Reply to `ThreadCheckInbox`.
    ThreadInbox {
        messages: Vec<InboxMessage>,
    },
    Failed {
        id: u64,
        reason: FailReason,
        message: String,
    },
    /// The request that was cancelled, if one was running, waiting, or speaking.
    Cancelled {
        id: Option<u64>,
    },
    Status(Status),
    SpeakStatus {
        enabled: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        speaking: bool,
    },
    /// On-demand `ReadAloud` playback started with speech handle `id`.
    SpeakStarted {
        id: u64,
    },
    /// On-demand `ReadAloud` playback finished or was stopped.
    SpeakFinished {
        id: u64,
    },
    /// Generic acknowledgement for control requests (`schedule_reload`, `schedule_run`).
    Ok {
        message: String,
    },
    /// Accepted a held desktop notification for restricted-lane enrichment.
    NotifyAccepted {
        max_hold_ms: u64,
    },
    /// Final release decision for a held desktop notification.
    NotifyRelease {
        action: NotifyReleaseAction,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_id: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context_note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft_text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        readonly: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// Result of resuming a persisted notification draft checkpoint.
    DraftResumed {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_id: Option<u64>,
        action: DraftAction,
        status: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        message: String,
    },
    /// Structured result payload for orchestrated coding-CLI control requests.
    CodingResult {
        payload: serde_json::Value,
    },
    HistoryFeed {
        now_ms: i64,
        items: Vec<crate::store::HistoryItem>,
        active_threads: Vec<crate::store::HistoryActiveThread>,
    },
    Turn {
        turn: Option<Box<crate::store::TurnRecord>>,
    },
    Conversation {
        turns: Vec<crate::store::TurnRecord>,
    },
    LastAnswer {
        answer: Option<crate::store::LastAnswer>,
    },
    RecallHits {
        hits: Vec<crate::store::RecallHit>,
    },
    ScheduleList {
        schedules: Vec<crate::store::ScheduleRecord>,
    },
    ScheduleDetail {
        schedule: Option<crate::store::ScheduleRecord>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        recent_turns: Vec<crate::store::TurnRecord>,
    },
    Schedule {
        schedule: crate::store::ScheduleRecord,
    },
    DraftList {
        drafts: Vec<crate::store::DraftCheckpoint>,
    },
    Draft {
        draft: Option<crate::store::DraftCheckpoint>,
    },
    MemorySnapshot {
        snapshot: crate::memory::MemorySnapshot,
    },
    MemoryWritten {
        bytes_written: usize,
        total_chars: usize,
        max_chars: usize,
    },
    ProjectsList {
        projects: Vec<crate::projects::ProjectSummary>,
    },
    ProjectDetail {
        detail: Option<Box<crate::projects::ProjectDetail>>,
    },
    DeviceList {
        devices: Vec<crate::store::DeviceRecord>,
    },
    EnrollToken {
        token: String,
        device_name: String,
        role: crate::store::DeviceRole,
        expires_at_ms: i64,
        ca_fingerprint: String,
    },
    DeviceRevoked {
        id: String,
        revoked: bool,
    },
    PasskeyBootstrap {
        token: String,
        label: String,
        expires_at_ms: i64,
    },
    ServerCaInfo {
        ca_cert_pem: String,
        ca_fingerprint: String,
    },
    AuditList {
        events: Vec<crate::store::AuditEvent>,
    },
    HostList {
        hosts: Vec<HostSummary>,
    },
    HostContext {
        host: String,
        device_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ambient_context: Option<String>,
    },
    HostExecResult {
        host: String,
        device_id: String,
        exit_code: i32,
        stdout: String,
        stderr: String,
        truncated: bool,
        duration_ms: u64,
    },
    Error {
        message: String,
    },
}

/// Capability flags advertised by a connected [`crate::store::DeviceRole::HostNode`].
///
/// Missing fields deserialize as `false` (fail-closed on the wire).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NodeCapabilities {
    pub gather_context: bool,
    pub present: bool,
    pub dismiss: bool,
    pub clipboard_copy: bool,
    pub open_url: bool,
    pub open_viewer: bool,
    pub exec: bool,
    pub tts: bool,
}

impl NodeCapabilities {
    /// Convert enabled flags to canonical snake_case capability names.
    pub fn to_names(self) -> Vec<String> {
        let mut out = Vec::new();
        for (flag, name) in [
            (self.gather_context, "gather_context"),
            (self.present, "present"),
            (self.dismiss, "dismiss"),
            (self.clipboard_copy, "clipboard_copy"),
            (self.open_url, "open_url"),
            (self.open_viewer, "open_viewer"),
            (self.exec, "exec"),
            (self.tts, "tts"),
        ] {
            if flag {
                out.push(name.to_string());
            }
        }
        out
    }

    /// Build capability flags from canonical snake_case capability names.
    /// Unknown names are ignored.
    pub fn from_names<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut caps = Self::default();
        for name in names {
            match name.as_ref().trim() {
                "gather_context" => caps.gather_context = true,
                "present" => caps.present = true,
                "dismiss" => caps.dismiss = true,
                "clipboard_copy" => caps.clipboard_copy = true,
                "open_url" => caps.open_url = true,
                "open_viewer" => caps.open_viewer = true,
                "exec" => caps.exec = true,
                "tts" => caps.tts = true,
                _ => {}
            }
        }
        caps
    }

    /// Intersect two capability sets (defense-in-depth against enrollment allowlists).
    pub fn intersect(self, other: Self) -> Self {
        Self {
            gather_context: self.gather_context && other.gather_context,
            present: self.present && other.present,
            dismiss: self.dismiss && other.dismiss,
            clipboard_copy: self.clipboard_copy && other.clipboard_copy,
            open_url: self.open_url && other.open_url,
            open_viewer: self.open_viewer && other.open_viewer,
            exec: self.exec && other.exec,
            tts: self.tts && other.tts,
        }
    }
}

/// Live presence heartbeat reported by a connected host node.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NodePresence {
    pub locked: bool,
    pub location_tag: String,
    pub idle_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_window_hint: Option<String>,
    pub capabilities: NodeCapabilities,
}

/// Execution provenance carried by privileged [`NodeRpc::Exec`] calls so both
/// the server and host node can independently enforce `SEC-4`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeExecAuth {
    pub turn_id: u64,
    pub conversation_id: u64,
    pub actor: Actor,
    pub lane: crate::store::Lane,
}

/// Notification urgency level for remote [`NodePresentation`] payloads.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeUrgency {
    Low,
    #[default]
    Normal,
}

/// Classification of a remote [`NodePresentation`] payload.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodePresentationKind {
    #[default]
    Notification,
    Question,
    Completion,
    Draft,
}

/// Serializable presentation payload sent to remote host nodes.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NodePresentation {
    pub title: String,
    pub body: String,
    pub urgency: NodeUrgency,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
    pub kind: NodePresentationKind,
    pub speak: bool,
}

/// Structured error codes returned by [`NodeRpcResult::Error`] and
/// server-side `NodeRegistry` resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeErrorCode {
    UnauthorizedLane,
    DeniedCommand,
    Offline,
    Timeout,
    UnsupportedCapability,
    InvalidArgument,
    Failed,
}

/// Typed capability RPC issued by the server to a connected host node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NodeRpc {
    GatherContext {
        #[serde(default)]
        include_browser: bool,
    },
    Present {
        item: NodePresentation,
    },
    DismissNotification {
        conversation_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_id: Option<u64>,
        #[serde(default)]
        reason: String,
    },
    ClipboardCopy {
        text: String,
    },
    OpenUrl {
        url: String,
    },
    OpenViewer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_id: Option<u64>,
        markdown: String,
        #[serde(default)]
        focus_composer: bool,
    },
    Exec {
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_secs: Option<u64>,
        auth: NodeExecAuth,
    },
}

/// Typed result returned by a host node for a [`NodeRpc`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NodeRpcResult {
    Context {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ambient_context: Option<String>,
    },
    Ok,
    ExecOutput {
        exit_code: Option<i32>,
        stdout: String,
        stderr: String,
        truncated: bool,
        duration_ms: u64,
    },
    Error {
        code: NodeErrorCode,
        message: String,
    },
}

/// Server-pushed event delivered over `/v1/ws` to connected host nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PushEvent {
    Present {
        event_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conversation_id: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_id: Option<u64>,
        item: NodePresentation,
    },
    Dismiss {
        conversation_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_id: Option<u64>,
        #[serde(default)]
        reason: String,
    },
    DraftDismiss {
        id: u64,
        token: String,
    },
    NotifyAck {
        event_id: String,
    },
}

/// Read-only view of a connected host node's presence and capabilities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostSummary {
    pub device_id: String,
    pub name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub location_tag: String,
    pub online: bool,
    pub locked: bool,
    pub idle_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_window_hint: Option<String>,
    pub capabilities: NodeCapabilities,
    pub last_seen_at_ms: i64,
}

/// Client-to-server multiplexed WebSocket JSON frame (`/v1/ws`, `/api/v1/ws`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WsClientFrame {
    Request {
        req_id: String,
        request: Box<Request>,
    },
    CancelRequest {
        req_id: String,
    },
    Ping {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ts_ms: Option<i64>,
    },
    NodePresence {
        presence: NodePresence,
    },
    NodeRpcResponse {
        rpc_id: String,
        result: Box<NodeRpcResult>,
    },
    DismissEvent {
        conversation_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_id: Option<u64>,
        #[serde(default)]
        reason: String,
    },
}

/// Server-to-client multiplexed WebSocket JSON frame (`/v1/ws`, `/api/v1/ws`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WsServerFrame {
    Hello {
        protocol_version: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<crate::store::DeviceRole>,
    },
    Reply {
        req_id: String,
        reply: Box<Reply>,
    },
    Done {
        req_id: String,
    },
    Pong {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ts_ms: Option<i64>,
    },
    Error {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        req_id: Option<String>,
        message: String,
    },
    NodeRpcRequest {
        rpc_id: String,
        rpc: Box<NodeRpc>,
    },
    PushEvent {
        event: Box<PushEvent>,
    },
}

/// Why a request produced no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailReason {
    /// `cancel`, or the waiting client went away.
    Cancelled,
    /// A latency-SLA turn exceeded its wall-clock deadline.
    Timeout,
    /// A per-turn limit was reached.
    LimitReached,
    /// The agent could not be started, or exited mid-request.
    AgentDown,
    /// `agent.wait_for_keyring` is enabled and the login keyring is still locked.
    KeyringLocked,
    /// The agent refused the request; the message is what it said.
    AgentError,
    /// The only thing the agent tried was refused by the deny list.
    Denied,
    /// The agent finished without saying anything.
    Empty,
    /// Automated work with no API-key agent configured (`[automation]`); it is
    /// refused rather than run on the OAuth login.
    Unconfigured,
    /// Transient upstream network or DNS failure (offline outage or `agy` soft
    /// network banner).
    NetworkError,
}

impl FailReason {
    /// A headline for a notification.
    pub fn headline(self) -> &'static str {
        match self {
            Self::Cancelled => "Request cancelled",
            Self::Timeout => "Request timed out",
            Self::LimitReached => "Limit reached",
            Self::AgentDown => "The assistant is not running",
            Self::KeyringLocked => "Keyring is locked",
            Self::AgentError => "The assistant refused the request",
            Self::Denied => "Command refused",
            Self::Empty => "No answer",
            Self::Unconfigured => "Automation is not set up",
            Self::NetworkError => "Network error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// `down`, `locked`, `starting` or `ready`.
    pub agent: AgentState,
    /// State of the separate API-key agent for automated work, when one is
    /// configured (`[automation]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automated_agent: Option<AgentState>,
    /// Active or queued user threads currently managed by the conductor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_threads: Vec<ActiveThreadSummary>,
    /// Number of user threads waiting in the FIFO queue.
    #[serde(default)]
    pub queued_threads: usize,
    /// Number of active threads paused waiting for a user reply.
    #[serde(default)]
    pub needs_attention_count: usize,
    /// Requests answered or failed since the daemon started.
    pub handled: u64,
    /// Whether spoken voice answers (`present.speak`) are currently enabled.
    #[serde(default, skip_serializing_if = "is_false")]
    pub speak: bool,
    /// Whether TTS audio is actively playing right now.
    #[serde(default, skip_serializing_if = "is_false")]
    pub speaking: bool,
    /// Turn (or read-aloud) ID whose TTS speech is currently active, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaking_turn_id: Option<u64>,
    /// IDs of scheduled jobs currently executing (collector script or agent turn).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running_schedules: Vec<u64>,
    /// Warnings about MCP OAuth token health (expired access token, missing
    /// refresh token, or recent refresh failure in the ACP server log).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_oauth_warnings: Vec<McpOAuthWarning>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpOAuthWarningKind {
    MissingToken,
    TokenExpired,
    MissingRefreshToken,
    RefreshFailed,
    UnreadableTokenFile,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct McpOAuthWarning {
    /// Configured MCP server name (or sanitized host when unmatched).
    pub server: String,
    pub kind: McpOAuthWarningKind,
    /// Human-readable, secret-free diagnostic summary.
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Down,
    /// Waiting for `org.freedesktop.secrets` default collection to unlock
    /// before starting the ACP agent (`agent.wait_for_keyring = true`).
    Locked,
    Starting,
    Ready,
}

impl std::fmt::Display for AgentState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Down => "down",
            Self::Locked => "locked",
            Self::Starting => "starting",
            Self::Ready => "ready",
        })
    }
}

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "agent {}", self.agent)?;
        if self.active_threads.is_empty() {
            f.write_str(", idle")?;
        } else {
            let active_count = self.active_threads.len();
            if self.needs_attention_count > 0 {
                write!(
                    f,
                    ", {active_count} active ({} needs reply)",
                    self.needs_attention_count
                )?;
            } else {
                write!(f, ", {active_count} active")?;
            }
        }
        if self.queued_threads > 0 {
            write!(f, ", {} queued", self.queued_threads)?;
        }
        if self.speaking {
            f.write_str(", speaking")?;
        } else if self.speak {
            f.write_str(", speak on")?;
        }
        write!(f, ", {} handled", self.handled)
    }
}

/// One line of the protocol, without the newline.
pub fn encode<T: Serialize>(message: &T) -> String {
    // Serialising these types cannot fail: no maps with non-string keys.
    serde_json::to_string(message).unwrap_or_else(|e| {
        format!(
            r#"{{"type":"error","message":"cannot encode a reply: {}"}}"#,
            e.to_string().replace('"', "'")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ask_defaults_to_not_waiting() {
        let request: Request = serde_json::from_str(r#"{"type":"ask","text":"hi"}"#).unwrap();
        assert_eq!(
            request,
            Request::Ask {
                text: "hi".to_string(),
                wait: false,
                new: false,
                profile: None,
                suppress_token: None,
                attachments: vec![],
                source: InputSource::Cli,
                reply_to: None,
                interrupt: false,
                thread_hop: 0,
                stream: false,
                distill: false,
                schedule_id: None,
                automated: false,
                project: None,
                caller: None,
                caller_cwd: None,
                depth: 0,
                orchestrated_session_id: None,
                origin: None,
            }
        );
        let cancel: Request = serde_json::from_str(r#"{"type":"cancel"}"#).unwrap();
        assert_eq!(
            cancel,
            Request::Cancel {
                id: None,
                keep_coding: false,
            }
        );
        assert_eq!(encode(&cancel), r#"{"type":"cancel"}"#);
        let cancel_id: Request = serde_json::from_str(r#"{"type":"cancel","id":5}"#).unwrap();
        assert_eq!(
            cancel_id,
            Request::Cancel {
                id: Some(5),
                keep_coding: false,
            }
        );
        let cancel_keep: Request =
            serde_json::from_str(r#"{"type":"cancel","id":5,"keep_coding":true}"#).unwrap();
        assert_eq!(
            cancel_keep,
            Request::Cancel {
                id: Some(5),
                keep_coding: true,
            }
        );
    }

    #[test]
    fn requests_round_trip() {
        for request in [
            Request::Ask {
                text: "Wie spät ist es?".to_string(),
                wait: true,
                new: true,
                profile: Some("deep".to_string()),
                suppress_token: Some("HEARTBEAT_OK".to_string()),
                attachments: vec![Attachment {
                    kind: AttachmentKind::Image,
                    path: PathBuf::from("/tmp/shot.png"),
                    name: None,
                    data_base64: None,
                    text: None,
                }],
                source: InputSource::Voice,
                reply_to: Some(42),
                interrupt: true,
                thread_hop: 1,
                stream: true,
                distill: false,
                schedule_id: Some(7),
                automated: false,
                project: Some("meetovo-mcp".to_string()),
                caller: Some(CallerKind::Claude),
                caller_cwd: Some(PathBuf::from("/home/user/repo")),
                depth: 1,
                orchestrated_session_id: Some("hc-sess-1".to_string()),
                origin: None,
            },
            Request::Attach { conversation_id: 7 },
            Request::AnswerQuestion {
                conversation_id: 7,
                answer: "Yes, deploy it".to_string(),
            },
            Request::ThreadNotify {
                kind: NotifyKind::Question,
                message: "Proceed with cleanup?".to_string(),
                question_kind: Some(QuestionKind::YesNo),
                caller_turn_id: Some(42),
            },
            Request::ThreadNotify {
                kind: NotifyKind::Status,
                message: "Scanning repository".to_string(),
                question_kind: None,
                caller_turn_id: None,
            },
            Request::ThreadList {
                include_recent: true,
                caller_turn_id: Some(42),
            },
            Request::ThreadRead {
                conversation_id: 7,
                caller_turn_id: Some(42),
            },
            Request::ThreadAttach {
                target_conversation_id: 7,
                caller_turn_id: Some(42),
            },
            Request::ThreadSendMessage {
                target_conversation_id: 7,
                message: "Build succeeded".to_string(),
                wake_if_idle: true,
                caller_turn_id: Some(42),
            },
            Request::ThreadCheckInbox {
                caller_turn_id: Some(42),
            },
            Request::ThreadCancel {
                target_conversation_id: 7,
                reason: Some("no longer needed".to_string()),
                caller_turn_id: Some(42),
            },
            Request::ThreadWaitCoding {
                ids: vec!["cs-1".to_string(), "cs-2".to_string()],
                timeout_ms: Some(60_000),
                caller_turn_id: Some(42),
            },
            Request::ThreadWaitCoding {
                ids: vec!["cs-1".to_string()],
                timeout_ms: Some(0),
                caller_turn_id: None,
            },
            Request::ThreadWaitCoding {
                ids: vec!["cs-1".to_string()],
                timeout_ms: None,
                caller_turn_id: None,
            },
            Request::Cancel {
                id: None,
                keep_coding: false,
            },
            Request::Cancel {
                id: Some(9),
                keep_coding: true,
            },
            Request::Status,
            Request::Speak {
                action: SpeakAction::Toggle,
            },
            Request::Speak {
                action: SpeakAction::Stop,
            },
            Request::ReadAloud {
                text: "# Morning Brief\n\nClear skies today.".to_string(),
            },
            Request::ScheduleReload,
            Request::ScheduleRun {
                target: "ci-watch".to_string(),
            },
            Request::MemoryReload,
            Request::NotifyHold {
                noti_id: 42,
                replaces_id: 0,
                app_name: "Signal".to_string(),
                desktop_entry: "signal".to_string(),
                summary: "Alice".to_string(),
                body: "Dinner at 7?".to_string(),
                category: "im.received".to_string(),
                urgency: "normal".to_string(),
                has_default_action: true,
                dnd: false,
            },
            Request::DraftResume {
                token: "hc_d_0123456789abcdef0123456789abcdef".to_string(),
                action: DraftAction::Copy,
            },
            Request::TagConversationProject {
                conversation_id: Some(12),
                project_slug: Some("meetovo-mcp".to_string()),
            },
            Request::TagConversationProject {
                conversation_id: Some(12),
                project_slug: None,
            },
            Request::TagConversationProject {
                conversation_id: None,
                project_slug: Some("meetovo-mcp".to_string()),
            },
            Request::TagConversationProject {
                conversation_id: None,
                project_slug: None,
            },
            Request::ProjectsReload,
            Request::CodingStart {
                cli: Some("claude".to_string()),
                cwd: PathBuf::from("/tmp/repo"),
                prompt: "Fix test".to_string(),
                project_slug: Some("meetovo-mcp".to_string()),
                title: Some("Fix test".to_string()),
                model: None,
                parent_turn_id: Some(42),
                from_agent_turn: true,
            },
            Request::CodingSend {
                id: "cs-1".to_string(),
                prompt: "Run clippy".to_string(),
            },
            Request::CodingAnswer {
                id: "cs-1".to_string(),
                action: "accept".to_string(),
                answers: Some(serde_json::json!({"question_0": "PostgreSQL"})),
                text: None,
            },
            Request::CodingAnswer {
                id: "cs-1".to_string(),
                action: "accept".to_string(),
                answers: None,
                text: Some("PostgreSQL".to_string()),
            },
            Request::CodingAnswer {
                id: "cs-1".to_string(),
                action: "decline".to_string(),
                answers: None,
                text: None,
            },
            Request::CodingAnswer {
                id: "cs-1".to_string(),
                action: "cancel".to_string(),
                answers: None,
                text: None,
            },
            Request::CodingStatus {
                id: Some("cs-1".to_string()),
            },
            Request::CodingStatus { id: None },
            Request::CodingWait {
                ids: vec!["cs-1".to_string(), "cs-2".to_string()],
                timeout_ms: Some(300_000),
                caller_turn_id: Some(42),
            },
            Request::CodingWait {
                ids: vec!["cs-1".to_string()],
                timeout_ms: None,
                caller_turn_id: None,
            },
            Request::CodingTakeover {
                id: "cs-1".to_string(),
            },
            Request::CodingHandback {
                id: "cs-1".to_string(),
                prompt: Some("Continue".to_string()),
            },
            Request::CodingStop {
                id: "cs-1".to_string(),
            },
        ] {
            let line = encode(&request);
            assert!(!line.contains('\n'));
            assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), request);
        }
        assert_eq!(CallerKind::Claude.as_str(), "claude");
        // Verify CodingAnswer defaults action to "accept" when omitted.
        let defaulted: Request =
            serde_json::from_str(r#"{"type":"coding_answer","id":"cs-1","text":"Yes"}"#).unwrap();
        assert_eq!(
            defaulted,
            Request::CodingAnswer {
                id: "cs-1".to_string(),
                action: "accept".to_string(),
                answers: None,
                text: Some("Yes".to_string()),
            }
        );
        assert_eq!(CallerKind::Agy.to_string(), "agy");
        assert_eq!(CallerKind::parse("claude"), Some(CallerKind::Claude));
        assert_eq!(CallerKind::parse("agy"), Some(CallerKind::Agy));
        assert_eq!(CallerKind::parse("other"), None);
        assert_eq!(QuestionKind::YesNo.as_str(), "yes_no");
        assert_eq!(QuestionKind::Open.to_string(), "open");
        assert_eq!(QuestionKind::parse("yes_no"), Some(QuestionKind::YesNo));
        assert_eq!(QuestionKind::parse("open"), Some(QuestionKind::Open));
        assert_eq!(QuestionKind::parse("other"), None);
        assert_eq!(
            encode(&Request::Speak {
                action: SpeakAction::Stop
            }),
            r#"{"type":"speak","action":"stop"}"#
        );
        assert_eq!(
            encode(&Request::ProjectsReload),
            r#"{"type":"projects_reload"}"#
        );
        assert_eq!(
            encode(&Request::MemoryReload),
            r#"{"type":"memory_reload"}"#
        );
        assert_eq!(
            serde_json::from_str::<Request>(r#"{"type":"memory_reload"}"#).unwrap(),
            Request::MemoryReload
        );
    }

    #[test]
    fn replies_round_trip() {
        let sample_note = StatusNote {
            at_ms: 1_700_000_000_000,
            kind: StatusNoteKind::Question,
            text: "Deploy now?".to_string(),
            answer: Some("Yes".to_string()),
        };
        let sample_question = PendingQuestion {
            question: "Deploy now?".to_string(),
            kind: QuestionKind::YesNo,
            asked_at_ms: 1_700_000_000_100,
        };
        let sample_inbox = InboxMessage {
            at_ms: 1_700_000_000_200,
            from: "thread:#42".to_string(),
            text: "Tests finished".to_string(),
        };
        let sample_active = ActiveThreadSummary {
            conversation_id: 7,
            turn_id: 14,
            status: ThreadRunState::NeedsAttention,
            profile: Some("deep".to_string()),
            project_slug: Some("meetovo-mcp".to_string()),
            title: "Deploy release".to_string(),
            latest_status: Some("Waiting on approval".to_string()),
            pending_question: Some(sample_question.clone()),
            elapsed_secs: 12.5,
            queued_followups: 1,
        };
        let sample_recent = RecentThreadSummary {
            conversation_id: 3,
            latest_turn_id: 9,
            profile: None,
            project_slug: None,
            title: "Check calendar".to_string(),
            answer_preview: "Two meetings today.".to_string(),
            finished_at_ms: 1_700_000_000_300,
            warm: true,
            turn_count: 2,
        };

        for reply in [
            Reply::Accepted { id: 3 },
            Reply::Chunk {
                id: 3,
                text: "delta".to_string(),
            },
            Reply::Progress {
                id: 3,
                status: "Reading file".to_string(),
            },
            Reply::Widget {
                id: 3,
                widget: WidgetSpec {
                    id: "w1".to_string(),
                    kind: "custom_html".to_string(),
                    title: "Demo".to_string(),
                    data: serde_json::json!({"html": "<p>hi</p>"}),
                },
            },
            Reply::Reset { id: 3 },
            Reply::Answer {
                id: 3,
                text: "line one\nline two".to_string(),
                denied: vec![],
                suppressed: false,
                widgets: vec![],
                conversation_id: Some(3),
                profile: None,
                tool_icons: vec![],
                project_slug: None,
                status_notes: vec![],
            },
            Reply::Answer {
                id: 4,
                text: String::new(),
                denied: vec!["sudo true".to_string()],
                suppressed: true,
                widgets: vec![],
                conversation_id: None,
                profile: Some("deep".to_string()),
                tool_icons: vec!["\u{e8a4}".to_string()],
                project_slug: Some("meetovo-mcp".to_string()),
                status_notes: vec![sample_note.clone()],
            },
            Reply::ThreadSnapshot {
                conversation_id: 7,
                turn_id: 14,
                status: ThreadRunState::NeedsAttention,
                request: "Deploy release".to_string(),
                profile: Some("deep".to_string()),
                project_slug: Some("meetovo-mcp".to_string()),
                text_so_far: "Checking tests...".to_string(),
                progress: Some("Waiting on confirmation".to_string()),
                status_notes: vec![sample_note.clone()],
                widgets: vec![],
                pending_question: Some(sample_question.clone()),
                queued_messages: vec![sample_inbox.clone()],
            },
            Reply::ThreadSnapshot {
                conversation_id: 8,
                turn_id: 15,
                status: ThreadRunState::WaitingCoding,
                request: "Run E2E suite".to_string(),
                profile: None,
                project_slug: None,
                text_so_far: String::new(),
                progress: Some("Waiting for coding session cs-1".to_string()),
                status_notes: vec![],
                widgets: vec![],
                pending_question: None,
                queued_messages: vec![],
            },
            Reply::StatusNote {
                id: 14,
                note: sample_note,
            },
            Reply::Question {
                id: 14,
                conversation_id: 7,
                question: sample_question,
            },
            Reply::QuestionCleared {
                id: 14,
                conversation_id: 7,
                answer: "Yes".to_string(),
            },
            Reply::InboxQueued {
                conversation_id: 7,
                message: sample_inbox.clone(),
            },
            Reply::QuestionAnswered {
                answer: "Yes".to_string(),
                inbox: vec![sample_inbox.clone()],
            },
            Reply::ThreadNotifyAck {
                inbox: vec![sample_inbox.clone()],
            },
            Reply::ThreadList {
                active: vec![sample_active.clone()],
                recent: vec![sample_recent],
            },
            Reply::ThreadTranscript {
                conversation_id: 7,
                content: "[#7] Q: Deploy?\nA: Done.".to_string(),
            },
            Reply::ThreadInbox {
                messages: vec![sample_inbox],
            },
            Reply::Failed {
                id: 5,
                reason: FailReason::Timeout,
                message: "no update for 45 s".to_string(),
            },
            Reply::Failed {
                id: 6,
                reason: FailReason::LimitReached,
                message: "too many tool calls".to_string(),
            },
            Reply::Cancelled { id: None },
            Reply::Status(Status {
                agent: AgentState::Ready,
                automated_agent: None,
                active_threads: vec![sample_active],
                queued_threads: 1,
                needs_attention_count: 1,
                handled: 14,
                speak: true,
                speaking: false,
                speaking_turn_id: Some(7),
                running_schedules: vec![3, 9],
                mcp_oauth_warnings: vec![McpOAuthWarning {
                    server: "grafana".to_string(),
                    kind: McpOAuthWarningKind::RefreshFailed,
                    detail: "OAuth token refresh failed (invalid_request); re-authenticate"
                        .to_string(),
                }],
            }),
            Reply::SpeakStatus {
                enabled: true,
                speaking: true,
            },
            Reply::SpeakStarted { id: 1_000_000_001 },
            Reply::SpeakFinished { id: 1_000_000_001 },
            Reply::NotifyAccepted { max_hold_ms: 60000 },
            Reply::NotifyRelease {
                action: NotifyReleaseAction::ShowRaw,
                turn_id: None,
                token: None,
                context_note: None,
                draft_text: None,
                readonly: None,
                reason: Some("quiet_hours".to_string()),
            },
            Reply::NotifyRelease {
                action: NotifyReleaseAction::ShowEnriched,
                turn_id: Some(9),
                token: Some("hc_d_abcdef".to_string()),
                context_note: Some("Dinner invite".to_string()),
                draft_text: Some("Sounds good!".to_string()),
                readonly: Some(true),
                reason: None,
            },
            Reply::DraftResumed {
                id: 5,
                turn_id: Some(9),
                action: DraftAction::Copy,
                status: "claimed".to_string(),
                message: "copied".to_string(),
            },
            Reply::CodingResult {
                payload: serde_json::json!({"id": "cs-1", "status": "idle"}),
            },
            Reply::Error {
                message: "bad".to_string(),
            },
        ] {
            let line = encode(&reply);
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(serde_json::from_str::<Reply>(&line).unwrap(), reply);
        }
    }

    #[test]
    fn the_wire_format_is_stable() {
        assert_eq!(
            encode(&Reply::Failed {
                id: 1,
                reason: FailReason::AgentDown,
                message: "m".to_string()
            }),
            r#"{"type":"failed","id":1,"reason":"agent_down","message":"m"}"#
        );
        assert_eq!(
            encode(&Reply::Cancelled { id: Some(2) }),
            r#"{"type":"cancelled","id":2}"#
        );
        assert_eq!(
            encode(&Reply::Failed {
                id: 3,
                reason: FailReason::LimitReached,
                message: "limit".to_string(),
            }),
            r#"{"type":"failed","id":3,"reason":"limit_reached","message":"limit"}"#
        );
        assert_eq!(
            encode(&Request::ReadAloud {
                text: "Hello".to_string(),
            }),
            r#"{"type":"read_aloud","text":"Hello"}"#
        );
        assert_eq!(
            encode(&Reply::SpeakStarted { id: 11 }),
            r#"{"type":"speak_started","id":11}"#
        );
        assert_eq!(
            encode(&Reply::SpeakFinished { id: 11 }),
            r#"{"type":"speak_finished","id":11}"#
        );
        assert_eq!(
            encode(&Reply::Failed {
                id: 12,
                reason: FailReason::KeyringLocked,
                message: "locked".to_string(),
            }),
            r#"{"type":"failed","id":12,"reason":"keyring_locked","message":"locked"}"#
        );
        assert_eq!(FailReason::KeyringLocked.headline(), "Keyring is locked");
        assert_eq!(
            encode(&Reply::Failed {
                id: 13,
                reason: FailReason::NetworkError,
                message: "offline".to_string(),
            }),
            r#"{"type":"failed","id":13,"reason":"network_error","message":"offline"}"#
        );
        assert_eq!(
            serde_json::from_str::<FailReason>(r#""network_error""#).unwrap(),
            FailReason::NetworkError
        );
        assert_eq!(FailReason::NetworkError.headline(), "Network error");
        assert_eq!(AgentState::Locked.to_string(), "locked");
        assert_eq!(encode(&AgentState::Locked), r#""locked""#);
        assert_eq!(
            encode(&ThreadRunState::WaitingCoding),
            r#""waiting_coding""#
        );
        assert_eq!(
            serde_json::from_str::<ThreadRunState>(r#""waiting_coding""#).unwrap(),
            ThreadRunState::WaitingCoding
        );
        assert_eq!(
            encode(&Request::ThreadWaitCoding {
                ids: vec!["cs-1".to_string()],
                timeout_ms: None,
                caller_turn_id: None,
            }),
            r#"{"type":"thread_wait_coding","ids":["cs-1"]}"#
        );
        assert_eq!(
            encode(&Request::ThreadWaitCoding {
                ids: vec!["cs-1".to_string()],
                timeout_ms: Some(0),
                caller_turn_id: Some(42),
            }),
            r#"{"type":"thread_wait_coding","ids":["cs-1"],"timeout_ms":0,"caller_turn_id":42}"#
        );
        for action in [
            DraftAction::Copy,
            DraftAction::Paste,
            DraftAction::Edit,
            DraftAction::Dismiss,
        ] {
            let encoded = encode(&action);
            assert_eq!(
                serde_json::from_str::<DraftAction>(&encoded).unwrap(),
                action
            );
            assert_eq!(DraftAction::parse(action.as_str()), Some(action));
        }

        // Exact SwayNC hcHold.vala wire compatibility checks:
        let swaync_hold = r#"{"type":"notify_hold","noti_id":7,"replaces_id":0,"app_name":"Signal","desktop_entry":"signal","summary":"Alice","body":"Ping","category":"im.received","urgency":"normal","has_default_action":true,"dnd":false}"#;
        assert!(matches!(
            serde_json::from_str::<Request>(swaync_hold).unwrap(),
            Request::NotifyHold {
                noti_id: 7,
                has_default_action: true,
                dnd: false,
                ..
            }
        ));
        assert_eq!(
            encode(&Reply::NotifyAccepted { max_hold_ms: 60000 }),
            r#"{"type":"notify_accepted","max_hold_ms":60000}"#
        );
        assert_eq!(
            encode(&Reply::NotifyRelease {
                action: NotifyReleaseAction::ShowRaw,
                turn_id: None,
                token: None,
                context_note: None,
                draft_text: None,
                readonly: None,
                reason: None,
            }),
            r#"{"type":"notify_release","action":"show_raw"}"#
        );
        assert_eq!(
            encode(&Reply::NotifyRelease {
                action: NotifyReleaseAction::ShowEnriched,
                turn_id: Some(42),
                token: Some("hc_d_123".to_string()),
                context_note: Some("Context".to_string()),
                draft_text: Some("Draft".to_string()),
                readonly: Some(true),
                reason: None,
            }),
            r#"{"type":"notify_release","action":"show_enriched","turn_id":42,"token":"hc_d_123","context_note":"Context","draft_text":"Draft","readonly":true}"#
        );
        assert_eq!(
            serde_json::from_str::<Request>(
                r#"{"type":"draft_resume","token":"hc_d_123","action":"copy"}"#
            )
            .unwrap(),
            Request::DraftResume {
                token: "hc_d_123".to_string(),
                action: DraftAction::Copy,
            }
        );

        let idle_status = Status {
            agent: AgentState::Ready,
            automated_agent: None,
            active_threads: vec![],
            queued_threads: 0,
            needs_attention_count: 0,
            handled: 3,
            speak: false,
            speaking: false,
            speaking_turn_id: None,
            running_schedules: vec![],
            mcp_oauth_warnings: vec![],
        };
        assert_eq!(idle_status.to_string(), "agent ready, idle, 3 handled");

        let busy_status = Status {
            agent: AgentState::Ready,
            automated_agent: Some(AgentState::Ready),
            active_threads: vec![
                ActiveThreadSummary {
                    conversation_id: 1,
                    turn_id: 1,
                    status: ThreadRunState::NeedsAttention,
                    profile: None,
                    project_slug: None,
                    title: "One".to_string(),
                    latest_status: None,
                    pending_question: None,
                    elapsed_secs: 4.0,
                    queued_followups: 0,
                },
                ActiveThreadSummary {
                    conversation_id: 2,
                    turn_id: 2,
                    status: ThreadRunState::Running,
                    profile: None,
                    project_slug: None,
                    title: "Two".to_string(),
                    latest_status: None,
                    pending_question: None,
                    elapsed_secs: 1.0,
                    queued_followups: 0,
                },
            ],
            queued_threads: 1,
            needs_attention_count: 1,
            handled: 14,
            speak: true,
            speaking: false,
            speaking_turn_id: None,
            running_schedules: vec![],
            mcp_oauth_warnings: vec![],
        };
        assert_eq!(
            busy_status.to_string(),
            "agent ready, 2 active (1 needs reply), 1 queued, speak on, 14 handled"
        );
    }

    #[test]
    fn unknown_fields_and_types_are_refused() {
        assert!(serde_json::from_str::<Request>(r#"{"type":"ask","txt":"hi"}"#).is_err());
        assert!(
            serde_json::from_str::<Request>(r#"{"type":"ask","text":"hi","background":true}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<Request>(r#"{"type":"reboot"}"#).is_err());
        assert!(serde_json::from_str::<Request>("ask hi").is_err());
    }

    #[test]
    fn server_admin_rpcs_and_ws_frames_round_trip() {
        let admin_reqs = [
            Request::DeviceCreateEnrollToken {
                name: "laptop".to_string(),
                role: crate::store::DeviceRole::HostNode,
                capabilities: vec!["notify".to_string()],
                ttl_secs: Some(300),
            },
            Request::DeviceRevoke {
                id: "dev-1".to_string(),
            },
            Request::PasskeyBootstrapCreate {
                label: "Primary Passkey".to_string(),
                ttl_secs: Some(600),
            },
            Request::ServerCaInfo,
        ];
        for req in admin_reqs {
            let encoded = encode(&req);
            let decoded: Request = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, req);
        }

        let admin_replies = [
            Reply::EnrollToken {
                token: "tok".to_string(),
                device_name: "laptop".to_string(),
                role: crate::store::DeviceRole::HostNode,
                expires_at_ms: 1234,
                ca_fingerprint: "abcd".to_string(),
            },
            Reply::DeviceRevoked {
                id: "dev-1".to_string(),
                revoked: true,
            },
            Reply::PasskeyBootstrap {
                token: "ptok".to_string(),
                label: "Primary Passkey".to_string(),
                expires_at_ms: 5678,
            },
            Reply::ServerCaInfo {
                ca_cert_pem: "PEM".to_string(),
                ca_fingerprint: "abcd".to_string(),
            },
        ];
        for rep in admin_replies {
            let encoded = serde_json::to_string(&rep).unwrap();
            let decoded: Reply = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, rep);
        }

        let client_frames = [
            WsClientFrame::Request {
                req_id: "r1".to_string(),
                request: Box::new(Request::Status),
            },
            WsClientFrame::CancelRequest {
                req_id: "r1".to_string(),
            },
            WsClientFrame::Ping { ts_ms: Some(42) },
        ];
        for frame in client_frames {
            let encoded = serde_json::to_string(&frame).unwrap();
            let decoded: WsClientFrame = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, frame);
        }

        let server_frames = [
            WsServerFrame::Hello {
                protocol_version: WS_PROTOCOL_VERSION,
                device_id: Some("dev-1".to_string()),
                role: Some(crate::store::DeviceRole::HostNode),
            },
            WsServerFrame::Reply {
                req_id: "r1".to_string(),
                reply: Box::new(Reply::Ok {
                    message: "ok".to_string(),
                }),
            },
            WsServerFrame::Done {
                req_id: "r1".to_string(),
            },
            WsServerFrame::Pong { ts_ms: Some(42) },
            WsServerFrame::Error {
                req_id: Some("r1".to_string()),
                message: "boom".to_string(),
            },
        ];
        for frame in server_frames {
            let encoded = serde_json::to_string(&frame).unwrap();
            let decoded: WsServerFrame = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, frame);
        }
    }

    #[test]
    fn node_types_and_v2_frames_round_trip() {
        assert_eq!(WS_PROTOCOL_VERSION, 2);

        let caps = NodeCapabilities::from_names(["gather_context", "present", "exec", "unknown"]);
        assert_eq!(caps.to_names(), vec!["gather_context", "present", "exec"]);
        assert!(!caps.clipboard_copy);
        assert_eq!(NodeCapabilities::from_names(caps.to_names()), caps);
        assert_eq!(
            caps.intersect(NodeCapabilities::from_names(["present", "tts"])),
            NodeCapabilities::from_names(["present"])
        );

        let presence = NodePresence {
            locked: false,
            location_tag: "office".to_string(),
            idle_secs: 12,
            active_window_hint: Some("editor".to_string()),
            capabilities: caps,
        };
        let encoded = serde_json::to_string(&presence).unwrap();
        assert_eq!(
            serde_json::from_str::<NodePresence>(&encoded).unwrap(),
            presence
        );

        // Unknown fields must be rejected (deny_unknown_fields).
        assert!(serde_json::from_str::<NodePresence>(r#"{"locked":false,"extra":true}"#).is_err());
        assert!(serde_json::from_str::<NodeCapabilities>(r#"{"exec":true,"bogus":true}"#).is_err());
        assert!(
            serde_json::from_str::<NodeExecAuth>(
                r#"{"turn_id":1,"conversation_id":2,"actor":"human","lane":"thread","x":1}"#
            )
            .is_err()
        );

        let pres = NodePresentation {
            title: "Build finished".to_string(),
            body: "All checks passed.".to_string(),
            urgency: NodeUrgency::Normal,
            conversation_id: Some(7),
            turn_id: Some(11),
            kind: NodePresentationKind::Completion,
            speak: true,
        };

        let rpcs = [
            NodeRpc::GatherContext {
                include_browser: true,
            },
            NodeRpc::Present { item: pres.clone() },
            NodeRpc::DismissNotification {
                conversation_id: 7,
                turn_id: Some(11),
                reason: "clicked".to_string(),
            },
            NodeRpc::ClipboardCopy {
                text: "hello".to_string(),
            },
            NodeRpc::OpenUrl {
                url: "https://example.com".to_string(),
            },
            NodeRpc::OpenViewer {
                turn_id: Some(11),
                markdown: "# Title".to_string(),
                focus_composer: true,
            },
            NodeRpc::Exec {
                command: "echo hi".to_string(),
                cwd: Some("/tmp".to_string()),
                timeout_secs: Some(15),
                auth: NodeExecAuth {
                    turn_id: 11,
                    conversation_id: 7,
                    actor: Actor::Human,
                    lane: crate::store::Lane::Thread,
                },
            },
        ];
        for rpc in &rpcs {
            let encoded = serde_json::to_string(rpc).unwrap();
            assert_eq!(&serde_json::from_str::<NodeRpc>(&encoded).unwrap(), rpc);
        }

        let results = [
            NodeRpcResult::Context {
                ambient_context: Some("time: 12:00".to_string()),
            },
            NodeRpcResult::Ok,
            NodeRpcResult::ExecOutput {
                exit_code: Some(0),
                stdout: "hi\n".to_string(),
                stderr: String::new(),
                truncated: false,
                duration_ms: 5,
            },
            NodeRpcResult::Error {
                code: NodeErrorCode::UnauthorizedLane,
                message: "denied".to_string(),
            },
            NodeRpcResult::Error {
                code: NodeErrorCode::DeniedCommand,
                message: "policy".to_string(),
            },
        ];
        for result in &results {
            let encoded = serde_json::to_string(result).unwrap();
            assert_eq!(
                &serde_json::from_str::<NodeRpcResult>(&encoded).unwrap(),
                result
            );
        }

        let events = [
            PushEvent::Present {
                event_id: "ev-1".to_string(),
                conversation_id: Some(7),
                turn_id: Some(11),
                item: pres,
            },
            PushEvent::Dismiss {
                conversation_id: 7,
                turn_id: None,
                reason: "read".to_string(),
            },
            PushEvent::DraftDismiss {
                id: 3,
                token: "tok".to_string(),
            },
            PushEvent::NotifyAck {
                event_id: "ev-1".to_string(),
            },
        ];
        for event in &events {
            let encoded = serde_json::to_string(event).unwrap();
            assert_eq!(&serde_json::from_str::<PushEvent>(&encoded).unwrap(), event);
        }

        let summary = HostSummary {
            device_id: "dev-1".to_string(),
            name: "laptop".to_string(),
            platform: "linux".to_string(),
            location_tag: "home".to_string(),
            online: true,
            locked: false,
            idle_secs: 3,
            active_window_hint: Some("terminal".to_string()),
            capabilities: caps,
            last_seen_at_ms: 1_700_000_000_000,
        };
        let encoded = serde_json::to_string(&summary).unwrap();
        assert_eq!(
            serde_json::from_str::<HostSummary>(&encoded).unwrap(),
            summary
        );

        let node_client_frames = [
            WsClientFrame::NodePresence { presence },
            WsClientFrame::NodeRpcResponse {
                rpc_id: "rpc-1".to_string(),
                result: Box::new(NodeRpcResult::Ok),
            },
            WsClientFrame::DismissEvent {
                conversation_id: 7,
                turn_id: Some(11),
                reason: "dismissed".to_string(),
            },
        ];
        for frame in node_client_frames {
            let encoded = serde_json::to_string(&frame).unwrap();
            assert_eq!(
                serde_json::from_str::<WsClientFrame>(&encoded).unwrap(),
                frame
            );
        }

        let node_server_frames = [
            WsServerFrame::NodeRpcRequest {
                rpc_id: "rpc-1".to_string(),
                rpc: Box::new(rpcs[0].clone()),
            },
            WsServerFrame::PushEvent {
                event: Box::new(events[0].clone()),
            },
        ];
        for frame in node_server_frames {
            let encoded = serde_json::to_string(&frame).unwrap();
            assert_eq!(
                serde_json::from_str::<WsServerFrame>(&encoded).unwrap(),
                frame
            );
        }

        let host_requests = [
            Request::HostList {
                caller_turn_id: Some(7),
                from_mcp: true,
            },
            Request::HostProbeContext {
                host: "desk-node".to_string(),
                include_browser: true,
                caller_turn_id: Some(7),
            },
            Request::HostExec {
                host: "desk-node".to_string(),
                command: "echo ok".to_string(),
                cwd: Some("/tmp".to_string()),
                timeout_secs: Some(15),
                caller_turn_id: Some(7),
            },
            Request::HostPresent {
                host: "desk-node".to_string(),
                title: "Notice".to_string(),
                body: "Done".to_string(),
                speak: true,
                caller_turn_id: Some(7),
            },
            Request::HostClipboardCopy {
                host: "desk-node".to_string(),
                text: "copied".to_string(),
                caller_turn_id: None,
            },
            Request::HostOpenUrl {
                host: "desk-node".to_string(),
                url: "https://example.com".to_string(),
                caller_turn_id: Some(9),
            },
        ];
        for req in &host_requests {
            let encoded = serde_json::to_string(req).unwrap();
            assert_eq!(&serde_json::from_str::<Request>(&encoded).unwrap(), req);
        }

        let host_replies = [
            Reply::HostList {
                hosts: vec![summary.clone()],
            },
            Reply::HostContext {
                host: "desk-node".to_string(),
                device_id: "dev-1".to_string(),
                ambient_context: Some("app=editor".to_string()),
            },
            Reply::HostExecResult {
                host: "desk-node".to_string(),
                device_id: "dev-1".to_string(),
                exit_code: 0,
                stdout: "ok\n".to_string(),
                stderr: String::new(),
                truncated: false,
                duration_ms: 42,
            },
        ];
        for rep in &host_replies {
            let encoded = serde_json::to_string(rep).unwrap();
            assert_eq!(&serde_json::from_str::<Reply>(&encoded).unwrap(), rep);
        }
    }
}
