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
//!   `question` / `question_cleared` / `inbox_queued` / `inbox_removed` / `reset` lines,
//!   and a terminal `answer` or `failed` line. For interactive (non-`caller`)
//!   streams, closing the connection before completion detaches passively
//!   without cancelling the turn and transitions progress/completion to normal
//!   background desktop presentation; send `cancel` explicitly to stop it.
//! - `{"type":"attach","conversation_id":7}` → `thread_snapshot`, followed by
//!   live stream updates for an active, `needs_attention`, or `waiting_coding`
//!   conversation without owning or cancelling it on disconnect.
//! - `{"type":"answer_question","conversation_id":7,"answer":"yes"}` →
//!   `ok` (answers an active `needs_attention` runtime question).
//! - `{"type":"turn_seen","id":7}` → `ok`: a person has turn 7 on the screen.
//!   It and all that its conversation said before are not `unseen` any more in
//!   `history_feed`, for every device.
//! - `{"type":"widget_action","turn_id":7,"widget_id":"…",…}` (a control of a
//!   card was used) → one `widget_action_result`; or, if it starts a turn, the
//!   lines of a streaming ask, with a `widget_action_result` just before
//!   `answer` if the card changed (`crate::card_actions`).
//! - `{"type":"widget_picture","turn_id":7,"widget_id":"…","rev":"…"}` → one
//!   `widget_picture` with the picture of that card, if it is a file of the
//!   vault (`crate::card_pictures`).
//! - `"new": true` on an ask forces a fresh conversation and opts out of
//!   automatic `attach_to_thread`.
//! - `"automated": true` on an ask marks work no person started just now
//!   (scheduled jobs, collector scripts, an automated turn's own ask). It runs
//!   with automated lane instructions and `SEC-4` restrictions (no `threads`,
//!   `hosts`, or local coding).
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
//!
//! The same `Request` and `Reply` travel over the server's `POST /v1/rpc`,
//! `POST /v1/rpc/ndjson` and `GET /v1/ws`, so a change to a type here (or to
//! one it embeds) is a change to the device API: regenerate
//! `docs/openapi.json` (`hey-computer debug openapi`) and rebuild the Android
//! app, whose wire models are checked against it. The `schemars::JsonSchema`
//! derives exist only for that document and must not change what serde does.

use std::fmt;
use std::path::PathBuf;

use anyhow::{Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The longest request line the daemon reads. Allows up to 16 MiB of raw
/// inline attachments encoded as base64 JSON alongside a bounded prompt.
pub const MAX_REQUEST_LINE: usize = 24 * 1024 * 1024;

/// How long the turns of one `Reply::Conversation` may get, as JSON. A message
/// of `/v1/ws` that is longer than [`MAX_REQUEST_LINE`] ends the connection,
/// with all that runs on it.
pub const MAX_CONVERSATION_BYTES: usize = 16 * 1024 * 1024;

/// Maximum JSON-encoded byte length of `Request::Ask.text` (and stdin text
/// prompts), keeping plain text prompts bounded even though
/// [`MAX_REQUEST_LINE`] permits larger inline binary attachments.
pub const MAX_PROMPT_TEXT_BYTES: usize = 256 * 1024;

/// Largest file `host_read_file` and `host_push_file` transfer, in raw bytes.
/// The host node, the server and `mcp-hosts` each check it.
pub const MAX_HOST_FILE_BYTES: usize = 10 * 1024 * 1024;

/// Largest final message of a node's agent ([`NodeAgentEvent::Completed`]).
pub const MAX_HOST_AGENT_RESULT_BYTES: usize = 1024 * 1024;

/// How long `host_ask` waits for its task before it returns and the turn
/// yields. agy cuts an MCP call off after 180 s.
pub const MAX_HOST_ASK_WAIT_SECS: u64 = 120;

/// Default inline wait (in seconds) for `phone_task`.
pub const DEFAULT_PHONE_TASK_WAIT_SECS: u64 = 120;

/// Maximum inline wait (in seconds) for `phone_task`, kept safely below agy's
/// 180 s MCP tool call cutoff.
pub const MAX_PHONE_TASK_WAIT_SECS: u64 = 150;

/// Maximum number of steps allowed in a single [`PhoneUiAction::Batch`].
pub const MAX_PHONE_UI_BATCH_STEPS: usize = 20;

// A file travels as base64 in one line or frame, next to a path and its auth.
const _: () = assert!(base64_len(MAX_HOST_FILE_BYTES) + 64 * 1024 < MAX_REQUEST_LINE);

/// Length of `raw` bytes in padded base64.
pub const fn base64_len(raw: usize) -> usize {
    raw.div_ceil(3) * 4
}

/// Base64 file contents on the wire: a plain JSON string whose `Debug` shows
/// only its length, so that no `{:?}` of a request, reply or node result can
/// put a file into a log or an error message.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Base64Data(pub String);

impl Base64Data {
    pub fn encode(bytes: &[u8]) -> Self {
        Self(crate::attachments::base64_encode(bytes))
    }

    /// Size of the decoded contents, without decoding them.
    pub fn decoded_len(&self) -> usize {
        let unpadded = self.0.trim_end_matches('=').len();
        unpadded / 4 * 3 + (unpadded % 4 * 3) / 4
    }
}

impl std::fmt::Debug for Base64Data {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<{} base64 bytes>", self.0.len())
    }
}

/// Version advertised in [`WsServerFrame::Hello`].
pub const WS_PROTOCOL_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    File,
    Image,
}

fn path_is_empty(path: &std::path::Path) -> bool {
    path.as_os_str().is_empty()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

/// A card of an answer, from the `show_widget` tool of `hey-computer mcp-ui`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WidgetSpec {
    /// No other card of the turn has it (`widget::ids`).
    pub id: String,
    /// The name that Computer gave the card, where the id is another one
    /// because the name was taken. The `::widget[<name>]` line that places
    /// the card in the answer uses the name: it is `slot`, or `id` without
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub data: serde_json::Value,
    /// The card as a tree of elements, which is what a host draws. It is made
    /// when a card is sent to a client and never stored (`crate::widget`). A
    /// card from an older daemon has none, and a host then shows its title.
    ///
    /// It is a raw value here, so that a host node hands on what it does not
    /// know, and a tree that cannot be read costs one card and not the reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<crate::widget::Card>")]
    pub view: Option<serde_json::Value>,
    /// Which version of the card `view` shows. A `widget_action` sends it
    /// back, and is refused if the card has changed since. Ticking something
    /// does not change it. Made with `view`, and never stored either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
}

impl WidgetSpec {
    /// Makes `view`. What the daemon does for the controls of the card stays
    /// here: `Expanded::host` has the arguments of its actions, which go
    /// neither to a client nor into a log.
    pub fn fill_view(&mut self, ctx: crate::widget::Ctx) {
        let card = crate::widget::expand(&self.kind, &self.title, &self.data, ctx).card;
        self.view = serde_json::to_value(card).ok();
        self.rev = Some(crate::widget::revision(&self.kind, &self.title, &self.data));
    }

    /// What Computer calls the card, if it gave it a name.
    pub fn name(&self) -> &str {
        self.slot.as_deref().unwrap_or(&self.id)
    }
}

/// Who a turn is for, which decides its lane instructions and `SEC-4` tool
/// permissions: a person's own request (`Human`) may use `threads`, `hosts`,
/// and coding orchestration; automated work (`Automated`: scheduled jobs,
/// notification and messenger enrichment, phone self-chat, and distill) cannot.
/// There is deliberately no `Default`: every caller has to choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

/// Set by the daemon on the agent process, and so inherited by everything the
/// agent runs (shell tools, MCP servers).
pub const ACTOR_ENV: &str = "HEY_COMPUTER_ACTOR";

/// The `ACTOR_ENV` value for `actor`.
pub fn actor_env_value(actor: Actor) -> &'static str {
    match actor {
        Actor::Human => "human",
        Actor::Automated => "automated",
    }
}

/// Whether a client runs inside automated work (`HEY_COMPUTER_ACTOR=automated`
/// or a scheduled job's collector script `HEY_COMPUTER_SCHEDULE_ID`). Its asks
/// are then automated as well.
pub fn automated_from_env() -> bool {
    std::env::var(ACTOR_ENV).is_ok_and(|v| v == actor_env_value(Actor::Automated))
        || std::env::var_os("HEY_COMPUTER_SCHEDULE_ID").is_some_and(|v| !v.is_empty())
}

/// Where an `ask` request originated; used by automatic routing and voice-only
/// spoken TTS responses.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpeakAction {
    On,
    Off,
    Toggle,
    Stop,
    Status,
}

/// Kind of runtime clarification question emitted by a thread (`mcp-threads`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotifyKind {
    Status,
    Question,
}

/// Classification for a thread's persisted status log entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatusNoteKind {
    Status,
    Narration,
    Question,
}

/// One milestone, tool narration, or resolved question in a thread's status log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusNote {
    pub at_ms: i64,
    pub kind: StatusNoteKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

/// Unanswered runtime clarification question pausing a `needs_attention` thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PendingQuestion {
    pub question: String,
    pub kind: QuestionKind,
    pub asked_at_ms: i64,
}

/// Queued follow-up or peer-thread message waiting in a thread's runtime inbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InboxMessage {
    pub at_ms: i64,
    /// Sender label (e.g. `"user"` or `"thread:#42"`).
    pub from: String,
    pub text: String,
    /// The turn that the message gets when it is asked. `cancel` with it takes the message back,
    /// from any device. Missing for what another thread sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
}

/// Live execution state of an active or queued user thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThreadRunState {
    NeedsAttention,
    Running,
    WaitingCoding,
    Queued,
}

/// Summary of an active or queued thread returned by `status` and `thread_list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DraftAction {
    Copy,
    Paste,
    Edit,
    Dismiss,
}

/// Release action sent back to SwayNC (or CLI) for a held desktop notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

/// Reserved non-zero `turn_id` used exclusively by the server for direct
/// human-authenticated CLI/Web/mTLS coding RPCs when no LLM turn is active.
/// Never accepted for `NodeRpc::Exec` (which always requires an active human
/// ACP tool-call turn), and omitted from `audit_log.turn_id`.
pub const DIRECT_HUMAN_CODING_TURN_ID: u64 = 1u64 << 62;

/// Execution target for dual-mode coding orchestration (`auto`, `local`,
/// `local:<device_id_or_name>`, or `sandbox`).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CodingTarget {
    #[default]
    Auto,
    /// Local execution: empty string = local daemon; non-empty = host node name or device ID.
    Local(String),
    Sandbox,
}

impl CodingTarget {
    /// Parse a user- or wire-supplied target specification:
    /// `"auto"`, `"local"`, `"local:<host_or_device_id>"`, or `"sandbox"`.
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            return Ok(Self::Auto);
        }
        if trimmed.eq_ignore_ascii_case("sandbox") {
            return Ok(Self::Sandbox);
        }
        if trimmed.eq_ignore_ascii_case("local") {
            return Ok(Self::Local(String::new()));
        }
        if let Some((prefix, rest)) = trimmed.split_once(':')
            && prefix.eq_ignore_ascii_case("local")
        {
            let host = rest.trim();
            if host.is_empty() || host.len() > 128 {
                bail!("invalid coding target `{raw}`: host after `local:` must be 1..=128 bytes");
            }
            if host
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '/')
            {
                bail!(
                    "invalid coding target `{raw}`: host must not contain whitespace, `/`, or control characters"
                );
            }
            return Ok(Self::Local(host.to_string()));
        }
        bail!(
            "invalid coding target `{raw}` (expected `auto`, `local`, `local:<host>`, or `sandbox`)"
        )
    }

    /// Format as a canonical `target_host` string (`"auto"`, `"local"`, `"local:<host>"`, `"sandbox"`).
    pub fn as_target_host(&self) -> String {
        match self {
            Self::Auto => "auto".to_string(),
            Self::Local(host) if host.is_empty() => "local".to_string(),
            Self::Local(host) => format!("local:{host}"),
            Self::Sandbox => "sandbox".to_string(),
        }
    }

    /// Return the explicit host/device identifier for `Local("<host>")`, if non-empty.
    pub fn local_host(&self) -> Option<&str> {
        match self {
            Self::Local(host) if !host.is_empty() => Some(host.as_str()),
            _ => None,
        }
    }

    /// Format a persisted `target_host` for a specific connected Host Node `device_id`.
    pub fn format_local_device(device_id: &str) -> String {
        format!("local:{device_id}")
    }

    /// Extract the Host Node `device_id` from a persisted `"local:<device_id>"` value.
    pub fn parse_local_device_id(target_host: &str) -> Option<&str> {
        target_host.strip_prefix("local:").filter(|s| !s.is_empty())
    }
}

impl fmt::Display for CodingTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_target_host())
    }
}

fn default_coding_answer_action() -> String {
    "accept".to_string()
}

fn default_true() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
        /// `question`, `question_cleared`, `inbox_queued`, `inbox_removed` and `reset` lines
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
        /// Automated work rather than a person's request (`Lane::Automated`,
        /// `SEC-4` restricted).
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
    /// A person used a control of a card that the daemon acts on (`host`). The
    /// request only names the control: what it does, and every
    /// text of that, the daemon takes from its own copy of the card
    /// (`crate::card_actions`). The reply is one `widget_action_result`, or,
    /// if the control starts a turn, `accepted` and the stream of that turn.
    WidgetAction {
        /// The turn that shows the card.
        turn_id: u64,
        widget_id: String,
        /// `WidgetSpec::rev` of the card that the person sees.
        rev: String,
        /// The name of the control.
        control: String,
        /// What the inputs of the card hold, by their names. One that is
        /// left out holds what the card says.
        #[serde(default, skip_serializing_if = "crate::widget::Values::is_empty")]
        values: crate::widget::Values,
        /// Made up anew by the client each time a person uses a control: 8 to
        /// 64 of `A-Z`, `a-z`, `0-9`, `_` and `-`. A request that comes twice
        /// with the same one is carried out once.
        action_id: String,
    },
    /// The picture of a card whose tree says that there is a stored one
    /// (`Cover::stored`): a file of the owner's vault. The request only names
    /// the card, and never a file. The reply is one `widget_picture`.
    WidgetPicture {
        /// The turn that shows the card.
        turn_id: u64,
        widget_id: String,
        /// `WidgetSpec::rev` of the card that the host shows.
        rev: String,
        /// Of the reply that brought the picture before, if the host still has
        /// it. The bytes come only if they are others now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        etag: Option<String>,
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
        /// When omitted, only stops ongoing TTS speech and cancels no thread;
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<PathBuf>,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_slug: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        /// Optional spawning assistant turn ID (used for cancel cascade).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_turn_id: Option<u64>,
        /// True when invoked from inside a `hey-computer` agent turn
        /// (`HEY_COMPUTER_AGENT_TURN=1`), allowing unambiguous single-turn
        /// parent association when `parent_turn_id` is omitted.
        #[serde(default, skip_serializing_if = "is_false")]
        from_agent_turn: bool,
    },
    /// Unified listing of coding sessions across server SQLite, connected host
    /// nodes, and server sandboxes.
    CodingList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
        #[serde(default)]
        include_terminal: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },
    /// Fetch the clean final output report for an orchestrated coding session
    /// across local, remote host node, or sandbox targets.
    CodingOutput {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tail: Option<usize>,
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
    /// A person has turn `id` on the screen: what its conversation said until then is not `unseen`
    /// in `history_feed` any more. Nothing else says so, because neither an open stream nor a
    /// turn that was fetched means that somebody looks at it. The reply is `ok`, also if there
    /// was nothing to mark.
    TurnSeen {
        id: u64,
    },
    /// Fetch the turns that are over of the conversation that turn `id` belongs to, oldest first:
    /// completed, failed and stopped ones, not a message that was taken back while it waited.
    ConversationGet {
        id: u64,
        /// `false` ends the conversation at turn `id`. Until 2026-12 this was called
        /// `include_hidden`, which clients in use still send.
        #[serde(
            default = "default_true",
            alias = "include_hidden",
            skip_serializing_if = "is_true"
        )]
        include_later: bool,
        /// Only turns older than this one: the first turn of the reply before, to go back through a
        /// long conversation.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<u64>,
        /// The newest this many of them; all without it. Either way fewer if
        /// the reply would become too long, see `has_more`.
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
    /// Internal `mcp-hosts`: read one file from a connected host node (`SEC-4`).
    HostReadFile {
        host: String,
        /// Absolute or `~/` path on the host.
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: write one file on a connected host node (`SEC-4`).
    HostPushFile {
        host: String,
        /// Absolute or `~/` path on the host.
        path: String,
        data_base64: Base64Data,
        #[serde(default, skip_serializing_if = "is_false")]
        overwrite: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        create_dirs: bool,
        /// Permission bits, at most `0o777`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: give a task to the agent of a connected host node
    /// and wait for its result (`SEC-4`).
    HostAsk {
        host: String,
        prompt: String,
        /// Absolute or `~/` directory on the host for the agent to work in.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// One of the host's own profiles.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// Start over instead of continuing the conversation's session there.
        #[serde(default, skip_serializing_if = "is_false")]
        new_session: bool,
        /// How long to wait for the result before the turn is asked to yield;
        /// at most and by default [`MAX_HOST_ASK_WAIT_SECS`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_wait_secs: Option<u64>,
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
    /// Internal `mcp-hosts`: copy text to the clipboard of a connected device,
    /// without `host` the one the turn came from.
    HostClipboardCopy {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: open an http/https URL on a connected device,
    /// without `host` the one the turn came from.
    HostOpenUrl {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: invoke a typed clock/alarm/timer/stopwatch action on a connected phone.
    PhoneClock {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
        action: PhoneClockAction,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: invoke a typed device-control action on a connected phone.
    PhoneDevice {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
        action: PhoneDeviceAction,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: invoke a typed notification action on a connected phone.
    PhoneNotifications {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
        action: PhoneNotificationAction,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: invoke a typed UI accessibility/gesture action on a connected phone.
    PhoneUi {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
        action: PhoneUiAction,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: capture a screenshot from a connected phone.
    PhoneScreenshot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_width: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quality: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
    /// Internal `mcp-hosts`: delegate a multi-step phone-control task to a
    /// dedicated fast phone-control sub-agent session on the server.
    PhoneTask {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        new_session: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_wait_secs: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_turn_id: Option<u64>,
    },
}

impl Request {
    /// Static metadata-only snake_case variant name for security auditing (`SEC-10`).
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Ask { .. } => "ask",
            Self::WidgetAction { .. } => "widget_action",
            Self::WidgetPicture { .. } => "widget_picture",
            Self::Attach { .. } => "attach",
            Self::AnswerQuestion { .. } => "answer_question",
            Self::ThreadNotify { .. } => "thread_notify",
            Self::ThreadList { .. } => "thread_list",
            Self::ThreadRead { .. } => "thread_read",
            Self::ThreadAttach { .. } => "thread_attach",
            Self::ThreadSendMessage { .. } => "thread_send_message",
            Self::ThreadCheckInbox { .. } => "thread_check_inbox",
            Self::ThreadCancel { .. } => "thread_cancel",
            Self::ThreadWaitCoding { .. } => "thread_wait_coding",
            Self::Cancel { .. } => "cancel",
            Self::Status => "status",
            Self::Speak { .. } => "speak",
            Self::ReadAloud { .. } => "read_aloud",
            Self::ScheduleReload => "schedule_reload",
            Self::ScheduleRun { .. } => "schedule_run",
            Self::MemoryReload => "memory_reload",
            Self::NotifyHold { .. } => "notify_hold",
            Self::DraftResume { .. } => "draft_resume",
            Self::TagConversationProject { .. } => "tag_conversation_project",
            Self::ProjectsReload => "projects_reload",
            Self::CodingStart { .. } => "coding_start",
            Self::CodingList { .. } => "coding_list",
            Self::CodingOutput { .. } => "coding_output",
            Self::CodingSend { .. } => "coding_send",
            Self::CodingAnswer { .. } => "coding_answer",
            Self::CodingStatus { .. } => "coding_status",
            Self::CodingWait { .. } => "coding_wait",
            Self::CodingTakeover { .. } => "coding_takeover",
            Self::CodingHandback { .. } => "coding_handback",
            Self::CodingStop { .. } => "coding_stop",
            Self::HistoryFeed { .. } => "history_feed",
            Self::TurnGet { .. } => "turn_get",
            Self::TurnSeen { .. } => "turn_seen",
            Self::ConversationGet { .. } => "conversation_get",
            Self::LastGet { .. } => "last_get",
            Self::RecallSearch { .. } => "recall_search",
            Self::ScheduleList { .. } => "schedule_list",
            Self::ScheduleGet { .. } => "schedule_get",
            Self::ScheduleAdd { .. } => "schedule_add",
            Self::ScheduleSetEnabled { .. } => "schedule_set_enabled",
            Self::ScheduleRemove { .. } => "schedule_remove",
            Self::DraftList { .. } => "draft_list",
            Self::DraftGet { .. } => "draft_get",
            Self::MemoryInspect => "memory_inspect",
            Self::MemoryWrite { .. } => "memory_write",
            Self::MemoryAppend { .. } => "memory_append",
            Self::ProjectsList { .. } => "projects_list",
            Self::ProjectGet { .. } => "project_get",
            Self::ProjectMemoryWrite { .. } => "project_memory_write",
            Self::DeviceList => "device_list",
            Self::DeviceCreateEnrollToken { .. } => "device_create_enroll_token",
            Self::DeviceRevoke { .. } => "device_revoke",
            Self::PasskeyBootstrapCreate { .. } => "passkey_bootstrap_create",
            Self::ServerCaInfo => "server_ca_info",
            Self::AuditList { .. } => "audit_list",
            Self::HostList { .. } => "host_list",
            Self::HostProbeContext { .. } => "host_probe_context",
            Self::HostExec { .. } => "host_exec",
            Self::HostReadFile { .. } => "host_read_file",
            Self::HostPushFile { .. } => "host_push_file",
            Self::HostAsk { .. } => "host_ask",
            Self::HostPresent { .. } => "host_present",
            Self::HostClipboardCopy { .. } => "host_clipboard_copy",
            Self::HostOpenUrl { .. } => "host_open_url",
            Self::PhoneClock { .. } => "phone_clock",
            Self::PhoneDevice { .. } => "phone_device",
            Self::PhoneNotifications { .. } => "phone_notifications",
            Self::PhoneUi { .. } => "phone_ui",
            Self::PhoneScreenshot { .. } => "phone_screenshot",
            Self::PhoneTask { .. } => "phone_task",
        }
    }
}

/// A follow-up that gets no turn of its own, because turn `turn_id` took it in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Taken {
    pub turn_id: u64,
    #[serde(rename = "as")]
    pub how: TakenAs,
}

/// A client reads a word that it does not know as `absorbed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TakenAs {
    /// It answers the question that the turn was waiting with.
    Answer,
    /// The turn read it from its inbox.
    #[serde(other)]
    Absorbed,
}

impl TakenAs {
    pub fn as_str(self) -> &'static str {
        match self {
            TakenAs::Answer => "answer",
            TakenAs::Absorbed => "absorbed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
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
        /// Only on the stream of a follow-up, once, when a running turn takes
        /// it in: what comes after it on this stream is of that turn.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        taken: Option<Taken>,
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
    /// Streamed notification that the message with this `turn_id` does not wait any more: somebody
    /// took it back, or the running turn took it in.
    InboxRemoved {
        conversation_id: u64,
        turn_id: u64,
        /// The running turn took it in: it is part of the conversation, below that turn.
        #[serde(default, skip_serializing_if = "is_false")]
        taken_in: bool,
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
    /// Unified coding session list across local, host-node, and sandbox targets.
    CodingList {
        sessions: Vec<crate::coding::DiscoveredCodingSession>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        warnings: Vec<String>,
    },
    /// Output artifact text for one orchestrated coding session.
    CodingOutput {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_output_path: Option<String>,
        #[serde(default)]
        truncated: bool,
    },
    HistoryFeed {
        now_ms: i64,
        /// The newest `limit` conversations.
        items: Vec<crate::store::HistoryItem>,
        active_threads: Vec<crate::store::HistoryActiveThread>,
    },
    Turn {
        turn: Option<Box<crate::store::TurnRecord>>,
    },
    Conversation {
        turns: Vec<crate::store::TurnRecord>,
        /// Older turns were left out: by `limit`, or because the reply would
        /// have become too long.
        #[serde(default)]
        has_more: bool,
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
    HostFileData {
        host: String,
        device_id: String,
        /// The path the host opened, with `~/` expanded.
        path: String,
        size: u64,
        sha256: String,
        data_base64: Base64Data,
    },
    HostFileWritten {
        host: String,
        device_id: String,
        /// The path the host wrote, with `~/` expanded.
        path: String,
        size: u64,
        sha256: String,
    },
    HostAskResult {
        host: String,
        device_id: String,
        /// Names the task in the continuation of a turn that yielded for it.
        task_id: String,
        /// Whether the host's agent still knows the earlier tasks of this
        /// conversation.
        reused_session: bool,
        outcome: HostAskOutcome,
    },
    PhoneResult {
        device_id: String,
        device_name: String,
        data: serde_json::Value,
    },
    PhoneScreenshot {
        device_id: String,
        device_name: String,
        mime_type: String,
        data_base64: Base64Data,
        width: u32,
        height: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        screen_width: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        screen_height: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        package_name: Option<String>,
    },
    PhoneTaskResult {
        device_id: String,
        device_name: String,
        profile: String,
        reused_session: bool,
        status: PhoneTaskStatus,
        text: String,
        duration_ms: u64,
        steps: u32,
    },
    /// What became of a `widget_action`. For one that started a turn it comes
    /// just before the `answer`, and only if the turn did what the card was
    /// for; for one that did not, it is the only line.
    WidgetActionResult {
        action_id: String,
        outcome: WidgetActionOutcome,
        /// Only with `refused`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<WidgetActionRefusal>,
        /// For the person who used the control.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        message: String,
        /// The turn that the action started.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        started_turn: Option<u64>,
        /// This `action_id` came before, and nothing was done again.
        #[serde(default, skip_serializing_if = "is_false")]
        repeated: bool,
        /// Cards to show in the place of those with the same turn and id.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        widgets: Vec<TurnWidget>,
    },
    /// The picture of a card, at most 10 MiB large.
    WidgetPicture {
        outcome: WidgetPictureOutcome,
        /// Changes with the bytes. With `sent` and `unchanged`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        etag: Option<String>,
        /// `image/jpeg`, `image/png`, `image/webp` or `image/gif`, as the bytes
        /// are, whatever the file is called. With `sent`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mime: Option<String>,
        /// With `sent`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data_base64: Option<Base64Data>,
    },
    Error {
        message: String,
    },
}

/// A card and the turn that shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TurnWidget {
    pub turn_id: u64,
    pub widget: WidgetSpec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WidgetActionOutcome {
    Done,
    /// Nothing was done, and `reason` says why.
    Refused,
    /// Nothing here can do it.
    Unavailable,
    /// It was tried. Also what an outcome that this program does not know
    /// reads as.
    #[serde(other)]
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WidgetPictureOutcome {
    Sent,
    /// The picture is still the one of the `etag` in the request.
    Unchanged,
    /// There is none: no such card, or it has changed since, or its file is
    /// gone. The host draws the card without a picture. Also what an outcome
    /// that this program does not know reads as.
    #[serde(other)]
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WidgetActionRefusal {
    /// There is no such turn or card.
    NotFound,
    /// What the card was for has happened.
    CardDone,
    /// A newer card of the same group is in the conversation.
    Superseded,
    /// The card is not the one the person saw.
    Changed,
    /// The card has no such control, or none that the daemon acts on.
    UnknownControl,
    InvalidValue,
    /// The conversation is answering, or the same action is under way.
    Busy,
    /// The `action_id` was used for another action before.
    ActionIdReused,
    /// A reason that this program does not know.
    #[serde(other)]
    Other,
}

impl WidgetActionRefusal {
    /// For the audit log.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::CardDone => "card_done",
            Self::Superseded => "superseded",
            Self::Changed => "changed",
            Self::UnknownControl => "unknown_control",
            Self::InvalidValue => "invalid_value",
            Self::Busy => "busy",
            Self::ActionIdReused => "action_id_reused",
            Self::Other => "other",
        }
    }
}

impl Reply {
    /// Variant name for safe error messages without formatting arbitrary fields.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Accepted { .. } => "Accepted",
            Self::Chunk { .. } => "Chunk",
            Self::Progress { .. } => "Progress",
            Self::Widget { .. } => "Widget",
            Self::Reset { .. } => "Reset",
            Self::Answer { .. } => "Answer",
            Self::ThreadSnapshot { .. } => "ThreadSnapshot",
            Self::StatusNote { .. } => "StatusNote",
            Self::Question { .. } => "Question",
            Self::QuestionCleared { .. } => "QuestionCleared",
            Self::InboxQueued { .. } => "InboxQueued",
            Self::InboxRemoved { .. } => "InboxRemoved",
            Self::QuestionAnswered { .. } => "QuestionAnswered",
            Self::ThreadNotifyAck { .. } => "ThreadNotifyAck",
            Self::ThreadList { .. } => "ThreadList",
            Self::ThreadTranscript { .. } => "ThreadTranscript",
            Self::ThreadInbox { .. } => "ThreadInbox",
            Self::Failed { .. } => "Failed",
            Self::Cancelled { .. } => "Cancelled",
            Self::Status(_) => "Status",
            Self::SpeakStatus { .. } => "SpeakStatus",
            Self::SpeakStarted { .. } => "SpeakStarted",
            Self::SpeakFinished { .. } => "SpeakFinished",
            Self::Ok { .. } => "Ok",
            Self::NotifyAccepted { .. } => "NotifyAccepted",
            Self::NotifyRelease { .. } => "NotifyRelease",
            Self::DraftResumed { .. } => "DraftResumed",
            Self::CodingResult { .. } => "CodingResult",
            Self::CodingList { .. } => "CodingList",
            Self::CodingOutput { .. } => "CodingOutput",
            Self::HistoryFeed { .. } => "HistoryFeed",
            Self::Turn { .. } => "Turn",
            Self::Conversation { .. } => "Conversation",
            Self::LastAnswer { .. } => "LastAnswer",
            Self::RecallHits { .. } => "RecallHits",
            Self::ScheduleList { .. } => "ScheduleList",
            Self::ScheduleDetail { .. } => "ScheduleDetail",
            Self::Schedule { .. } => "Schedule",
            Self::DraftList { .. } => "DraftList",
            Self::Draft { .. } => "Draft",
            Self::MemorySnapshot { .. } => "MemorySnapshot",
            Self::MemoryWritten { .. } => "MemoryWritten",
            Self::ProjectsList { .. } => "ProjectsList",
            Self::ProjectDetail { .. } => "ProjectDetail",
            Self::DeviceList { .. } => "DeviceList",
            Self::EnrollToken { .. } => "EnrollToken",
            Self::DeviceRevoked { .. } => "DeviceRevoked",
            Self::PasskeyBootstrap { .. } => "PasskeyBootstrap",
            Self::ServerCaInfo { .. } => "ServerCaInfo",
            Self::AuditList { .. } => "AuditList",
            Self::HostList { .. } => "HostList",
            Self::HostContext { .. } => "HostContext",
            Self::HostExecResult { .. } => "HostExecResult",
            Self::HostFileData { .. } => "HostFileData",
            Self::HostFileWritten { .. } => "HostFileWritten",
            Self::HostAskResult { .. } => "HostAskResult",
            Self::PhoneResult { .. } => "PhoneResult",
            Self::PhoneScreenshot { .. } => "PhoneScreenshot",
            Self::PhoneTaskResult { .. } => "PhoneTaskResult",
            Self::WidgetActionResult { .. } => "WidgetActionResult",
            Self::WidgetPicture { .. } => "WidgetPicture",
            Self::Error { .. } => "Error",
        }
    }
}

/// Capability flags advertised by a connected [`crate::store::DeviceRole::HostNode`]
/// or [`crate::store::DeviceRole::Mobile`] device.
///
/// Missing fields deserialize as `false` (fail-closed on the wire).
///
/// A server refuses unknown fields, so one that is older than a new capability
/// drops the whole presence of a node that reports it. Update the server before
/// the nodes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
    #[serde(default)]
    pub coding: bool,
    #[serde(default)]
    pub phone_clock: bool,
    #[serde(default)]
    pub phone_device: bool,
    #[serde(default)]
    pub phone_notifications: bool,
    #[serde(default)]
    pub phone_ui: bool,
    #[serde(default)]
    pub phone_notify: bool,
    #[serde(default)]
    pub file_read: bool,
    #[serde(default)]
    pub file_write: bool,
    /// The node runs its own agent for tasks from the server.
    #[serde(default)]
    pub agent: bool,
    /// The node can start a Spotify album ([`NodeRpc::PlayAlbum`]). Like
    /// `lights` it is on the wire only if it is so, and never in a
    /// [`HostSummary`]: a program without the field refuses all of it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub play_album: bool,
    /// The node can switch Hue lights ([`NodeRpc::SetLights`]).
    #[serde(default, skip_serializing_if = "is_false")]
    pub lights: bool,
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
            (self.coding, "coding"),
            (self.phone_clock, "phone_clock"),
            (self.phone_device, "phone_device"),
            (self.phone_notifications, "phone_notifications"),
            (self.phone_ui, "phone_ui"),
            (self.phone_notify, "phone_notify"),
            (self.file_read, "file_read"),
            (self.file_write, "file_write"),
            (self.agent, "agent"),
            (self.play_album, "play_album"),
            (self.lights, "lights"),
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
                "coding" => caps.coding = true,
                "phone_clock" => caps.phone_clock = true,
                "phone_device" => caps.phone_device = true,
                "phone_notifications" => caps.phone_notifications = true,
                "phone_ui" => caps.phone_ui = true,
                "phone_notify" => caps.phone_notify = true,
                "file_read" => caps.file_read = true,
                "file_write" => caps.file_write = true,
                "agent" => caps.agent = true,
                "play_album" => caps.play_album = true,
                "lights" => caps.lights = true,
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
            coding: self.coding && other.coding,
            phone_clock: self.phone_clock && other.phone_clock,
            phone_device: self.phone_device && other.phone_device,
            phone_notifications: self.phone_notifications && other.phone_notifications,
            phone_ui: self.phone_ui && other.phone_ui,
            phone_notify: self.phone_notify && other.phone_notify,
            file_read: self.file_read && other.file_read,
            file_write: self.file_write && other.file_write,
            agent: self.agent && other.agent,
            play_album: self.play_album && other.play_album,
            lights: self.lights && other.lights,
        }
    }

    /// Hard upper bound of capabilities permitted for each enrolled device role.
    pub fn allowed_for_role(role: crate::store::DeviceRole) -> Self {
        match role {
            crate::store::DeviceRole::HostNode => Self {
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
            },
            crate::store::DeviceRole::Mobile => Self {
                clipboard_copy: true,
                open_url: true,
                phone_clock: true,
                phone_device: true,
                phone_notifications: true,
                phone_ui: true,
                phone_notify: true,
                ..Self::default()
            },
            crate::store::DeviceRole::Cli | crate::store::DeviceRole::Web => Self::default(),
        }
    }
}

/// Live presence heartbeat reported by a connected host node.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct NodePresence {
    pub locked: bool,
    pub location_tag: String,
    pub idle_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_window_hint: Option<String>,
    pub capabilities: NodeCapabilities,
}

/// Execution provenance carried by privileged [`NodeRpc::Exec`], file,
/// `NodeRpc::Agent*` and mutating `NodeRpc::Coding*` calls so both the server
/// and host node can independently enforce `SEC-4`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeExecAuth {
    pub turn_id: u64,
    pub conversation_id: u64,
    pub actor: Actor,
    pub lane: crate::store::Lane,
}

impl NodeExecAuth {
    /// Construct server-side provenance for a direct human-authenticated
    /// interactive coding CLI/Web/mTLS request (when no LLM turn is active).
    pub fn direct_human_coding() -> Self {
        Self {
            turn_id: DIRECT_HUMAN_CODING_TURN_ID,
            conversation_id: 0,
            actor: Actor::Human,
            lane: crate::store::Lane::Thread,
        }
    }
}

/// Notification urgency level for remote [`NodePresentation`] payloads.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeUrgency {
    Low,
    #[default]
    Normal,
}

/// Classification of a remote [`NodePresentation`] payload.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodePresentationKind {
    #[default]
    Notification,
    Question,
    Completion,
    Draft,
}

/// How long a notification matters after it was shown.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotificationPersistence {
    /// As the desktop is configured (`present.transient`).
    #[default]
    Default,
    /// Never kept in the notification center.
    Brief,
    /// Kept until the person deals with it.
    Persistent,
    /// Kept, and marked as an error.
    Error,
}

/// What a notification button does. The device it is clicked on carries it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotificationActionId {
    Yes,
    No,
    Details,
    Reply,
    Copy,
    Open,
    Edit,
    Dismiss,
}

/// One button of a [`NodePresentation`], in display order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotificationAction {
    pub id: NotificationActionId,
    pub label: String,
}

/// A finished notification: `crate::notify::compose` decides its wording and
/// buttons, a device only displays it and leaves out what it cannot offer.
///
/// Host nodes refuse unknown fields, so a node older than a new field drops the
/// whole frame. Update the nodes before the server.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct NodePresentation {
    pub title: String,
    pub body: String,
    /// The whole text behind a shortened `title` or `body`, for copying and
    /// reading aloud. Empty if `body` already is the whole text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<NotificationAction>,
    #[serde(default, skip_serializing_if = "is_default_persistence")]
    pub persistence: NotificationPersistence,
    /// Take the popup off the screen after this long. Zero leaves it to the desktop.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub expire_ms: u32,
    pub urgency: NodeUrgency,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
    pub kind: NodePresentationKind,
    pub speak: bool,
}

fn is_default_persistence(value: &NotificationPersistence) -> bool {
    *value == NotificationPersistence::Default
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

impl NodePresentation {
    /// The whole text of the notification, for copying and reading aloud.
    pub fn full_text(&self) -> &str {
        if self.text.is_empty() {
            &self.body
        } else {
            &self.text
        }
    }

    /// Whether this is live status of a running turn, which a later one replaces.
    pub fn is_progress(&self) -> bool {
        self.kind == NodePresentationKind::Notification
            && self.urgency == NodeUrgency::Low
            && self.persistence == NotificationPersistence::Default
            && self.conversation_id.is_some()
            && self.turn_id.is_some()
    }

    pub fn has_action(&self, id: NotificationActionId) -> bool {
        self.actions.iter().any(|a| a.id == id)
    }
}

/// Structured error codes returned by [`NodeRpcResult::Error`] and
/// server-side `NodeRegistry` resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

/// Day of the week for repeating phone alarms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Sun,
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
}

/// Stopwatch control sub-command for [`PhoneClockAction::Stopwatch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StopwatchCommand {
    Start,
    Pause,
    Resume,
    Lap,
    Reset,
    Status,
}

/// Typed clock, alarm, timer, and stopwatch actions dispatched to a mobile node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhoneClockAction {
    SetAlarm {
        hour: u8,
        minute: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        days: Option<Vec<Weekday>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vibrate: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        skip_ui: Option<bool>,
    },
    DismissAlarm {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search_mode: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hour: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        minute: Option<u8>,
    },
    SnoozeAlarm,
    ShowAlarms,
    SetTimer {
        length_seconds: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        skip_ui: Option<bool>,
    },
    DismissTimer,
    ShowTimers,
    Stopwatch {
        command: StopwatchCommand,
    },
}

/// Android audio stream target for volume control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AudioStream {
    Media,
    Ring,
    Alarm,
    Notification,
    Call,
}

/// Android ringer mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RingerMode {
    Normal,
    Vibrate,
    Silent,
}

/// Media playback control command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
}

/// Android Do Not Disturb interruption filter mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DndMode {
    Off,
    Priority,
    AlarmsOnly,
    TotalSilence,
}

/// Typed device control actions dispatched to a mobile node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhoneDeviceAction {
    GetState,
    SetVolume {
        stream: AudioStream,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level_percent: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta_steps: Option<i8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mute: Option<bool>,
    },
    SetRingerMode {
        mode: RingerMode,
    },
    MediaControl {
        command: MediaCommand,
    },
    SetDnd {
        mode: DndMode,
    },
    SetFlashlight {
        enabled: bool,
    },
    SetBrightness {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level_percent: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auto: Option<bool>,
    },
    SetScreenTimeout {
        seconds: u32,
    },
    ListApps {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u16>,
    },
    LaunchApp {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        package_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app_name: Option<String>,
    },
    OpenIntent {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        package_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mime_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extras: Option<std::collections::BTreeMap<String, String>>,
    },
}

/// Typed notification actions dispatched to a mobile node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhoneNotificationAction {
    List {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        package_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u16>,
    },
    Dismiss {
        key: String,
    },
    DismissAll,
    Reply {
        key: String,
        text: String,
    },
    InvokeAction {
        key: String,
        action_index: u8,
    },
}

/// Scroll direction for [`PhoneUiAction::ScrollNode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

/// Android global accessibility action for [`PhoneUiAction::GlobalAction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PhoneGlobalAction {
    Back,
    Home,
    Recents,
    Notifications,
    QuickSettings,
    LockScreen,
    DismissNotificationShade,
    MediaPlayPause,
}

/// Terminal status of a server-side [`Request::PhoneTask`] sub-agent run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PhoneTaskStatus {
    Completed,
    TimedOut,
    Failed,
    Cancelled,
}

/// One continuous finger stroke along two or more display coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GestureStroke {
    /// Ordered `[x, y]` display pixel waypoints (`2..=64`). When `smooth` is
    /// true and `points.first() == points.last()` with at least 4 points,
    /// tangents wrap continuously into a closed loop (e.g. a smooth circle or
    /// oval from 5 cardinal waypoints).
    pub points: Vec<[i32; 2]>,
    /// Movement duration along `points` in milliseconds (`20..=5000`, default `300`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
    /// Stationary hold at the first point before moving (`0..=3000`, default `0`).
    /// Use e.g. `500..=700` for drag-and-drop pickup (icons, cards, reorder handles).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_start_ms: Option<u32>,
    /// Stationary dwell at the final point before lifting (`0..=2000`, default `0`).
    /// Useful for drop-target hover/insertion and preventing kinetic fling overshoot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_end_ms: Option<u32>,
    /// Interpolate `points` with a smooth centripetal Catmull-Rom cubic Bézier
    /// spline instead of straight polyline segments (default `false`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<bool>,
}

/// Non-recursive UI step executed inside [`PhoneUiAction::Batch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhoneUiStep {
    CaptureTree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_nodes: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_non_interactive: Option<bool>,
    },
    ClickNode {
        index: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        long_click: Option<bool>,
    },
    TapNode {
        index: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        long_click: Option<bool>,
        /// Number of rapid taps (`1..=3`, default `1`; e.g. `2` for double-tap).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        count: Option<u8>,
    },
    SetText {
        index: u32,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        submit: Option<bool>,
    },
    ScrollNode {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<u32>,
        direction: ScrollDirection,
    },
    Tap {
        x: i32,
        y: i32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u32>,
        /// Number of rapid taps (`1..=3`, default `1`; e.g. `2` for double-tap).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        count: Option<u8>,
    },
    Swipe {
        start_x: i32,
        start_y: i32,
        end_x: i32,
        end_y: i32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u32>,
    },
    /// Execute one or more continuous touch paths (drag-and-drop with start/end
    /// holds, sliders, curved or closed-loop paths, multi-stroke sequences, or
    /// simultaneous multi-finger gestures).
    GesturePath {
        strokes: Vec<GestureStroke>,
        /// Delay between sequential strokes in milliseconds (`0..=2000`, default `60`).
        /// Ignored when `simultaneous` is true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pause_ms: Option<u32>,
        /// Dispatch all strokes simultaneously at `t = 0` as multi-finger touch
        /// (`2..=5` strokes; per-stroke `hold_start_ms`/`hold_end_ms` must be 0/omitted).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        simultaneous: Option<bool>,
    },
    /// Two-finger pinch/spread (and optional rotation) centered at `(x, y)`.
    Pinch {
        x: i32,
        y: i32,
        /// Starting distance between the two fingers in pixels (`20..=2000`).
        start_distance: u32,
        /// Ending distance between the two fingers in pixels (`20..=2000`).
        end_distance: u32,
        /// Starting finger-axis angle in degrees (`-360..=360`, default `45`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle_deg: Option<i32>,
        /// Optional two-finger rotation delta in degrees (`-180..=180`, default `0`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotation_deg: Option<i32>,
        /// Gesture duration in milliseconds (`50..=5000`, default `350`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u32>,
    },
    GlobalAction {
        action: PhoneGlobalAction,
    },
    HideKeyboard,
    WaitMs {
        ms: u32,
    },
    WaitForUi {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_contains: Option<String>,
        /// Succeed when any visible node's text, content description, or hint
        /// contains at least one of these substrings (case-insensitive, 1..=8).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_any: Option<Vec<String>>,
        /// Succeed only when no visible node contains this substring
        /// (case-insensitive), useful for waiting out loading overlays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_absent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        package_name: Option<String>,
        /// Require the soft keyboard (IME) window to be visible (`true`) or hidden (`false`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ime_visible: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u32>,
    },
}

/// Typed UI accessibility, gesture, and screenshot actions dispatched to a mobile node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhoneUiAction {
    CaptureTree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_nodes: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_non_interactive: Option<bool>,
    },
    ClickNode {
        index: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        long_click: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
    },
    /// Dispatch a gesture tap at the screen bounds center of node `index`.
    /// More reliable than `click_node` on WebView/Chromium elements whose JS
    /// handlers ignore accessibility `ACTION_CLICK`.
    TapNode {
        index: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        long_click: Option<bool>,
        /// Number of rapid taps (`1..=3`, default `1`; e.g. `2` for double-tap).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        count: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
    },
    SetText {
        index: u32,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        submit: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
    },
    ScrollNode {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<u32>,
        direction: ScrollDirection,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
    },
    Tap {
        x: i32,
        y: i32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u32>,
        /// Number of rapid taps (`1..=3`, default `1`; e.g. `2` for double-tap).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        count: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
    },
    Swipe {
        start_x: i32,
        start_y: i32,
        end_x: i32,
        end_y: i32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
    },
    /// Execute one or more continuous touch paths (drag-and-drop with start/end
    /// holds, sliders, curved or closed-loop paths, multi-stroke sequences, or
    /// simultaneous multi-finger gestures).
    GesturePath {
        strokes: Vec<GestureStroke>,
        /// Delay between sequential strokes in milliseconds (`0..=2000`, default `60`).
        /// Ignored when `simultaneous` is true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pause_ms: Option<u32>,
        /// Dispatch all strokes simultaneously at `t = 0` as multi-finger touch
        /// (`2..=5` strokes; per-stroke `hold_start_ms`/`hold_end_ms` must be 0/omitted).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        simultaneous: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
    },
    /// Two-finger pinch/spread (and optional rotation) centered at `(x, y)`.
    Pinch {
        x: i32,
        y: i32,
        /// Starting distance between the two fingers in pixels (`20..=2000`).
        start_distance: u32,
        /// Ending distance between the two fingers in pixels (`20..=2000`).
        end_distance: u32,
        /// Starting finger-axis angle in degrees (`-360..=360`, default `45`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle_deg: Option<i32>,
        /// Optional two-finger rotation delta in degrees (`-180..=180`, default `0`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotation_deg: Option<i32>,
        /// Gesture duration in milliseconds (`50..=5000`, default `350`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
    },
    GlobalAction {
        action: PhoneGlobalAction,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
    },
    /// Dismiss the on-screen keyboard only when an IME window is actually visible.
    /// Safe no-op when no keyboard is shown (never triggers unwanted app back navigation).
    HideKeyboard {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
    },
    /// Sleep for `ms` milliseconds (`1..=5000`), useful between steps or before inspecting UI.
    WaitMs { ms: u32 },
    Screenshot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_width: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quality: Option<u8>,
    },
    WaitForUi {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_contains: Option<String>,
        /// Succeed when any visible node's text, content description, or hint
        /// contains at least one of these substrings (case-insensitive, 1..=8).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_any: Option<Vec<String>>,
        /// Succeed only when no visible node contains this substring
        /// (case-insensitive), useful for waiting out loading overlays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_absent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        package_name: Option<String>,
        /// Require the soft keyboard (IME) window to be visible (`true`) or hidden (`false`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ime_visible: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u32>,
    },
    /// Execute a sequence of up to 20 UI steps on the phone in a single round-trip.
    Batch {
        steps: Vec<PhoneUiStep>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_on_error: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
    },
    /// Scroll through a list container on the phone, collecting and deduplicating
    /// visible rows across swipes in a single RPC.
    ScrollCollect {
        /// Optional node index of the scrollable container from the last
        /// `capture_tree`. When omitted, auto-selects the innermost visible
        /// scrollable container matching `direction`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<u32>,
        /// Scroll direction (`down` default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<ScrollDirection>,
        /// Maximum swipes to perform (`1..=100`, default `25`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_swipes: Option<u8>,
        /// Fraction of container height/width to swipe per step (`25..=85`,
        /// default `65` for ~35% overlap; executed with an end-of-stroke brake
        /// hold so lists stop without kinetic fling overshoot).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        swipe_percent: Option<u8>,
        /// Settle delay after each swipe in milliseconds (`100..=3000`, default `200`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u32>,
        /// Stop after this many consecutive swipes add zero new rows (`1..=5`,
        /// default `2`, with one automatic pagination wiggle-retry first).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_on_unchanged: Option<u8>,
        /// Stop immediately (excluding rows at/after this marker) when any row
        /// contains this case-insensitive substring (e.g. `"Suggested for you"`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_when_text: Option<String>,
        /// Optional resource-ID suffixes (e.g. `["follow_list_username",
        /// "follow_list_subtitle"]`) to extract as columns per row. When omitted,
        /// extracts all distinct visible text nodes per row in reading order.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view_ids: Option<Vec<String>>,
        /// Include the final compact UI tree in the response (default `false`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_tree: Option<bool>,
    },
}

/// What becomes of the lights, never how they are now: the same change twice
/// is the same as once. `card_tools` says what the texts and numbers may be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "what", rename_all = "snake_case", deny_unknown_fields)]
pub enum LightChange {
    Power {
        room: String,
        on: bool,
    },
    /// 0 is off.
    Level {
        room: String,
        percent: u32,
    },
    Warmth {
        room: String,
        mirek: u32,
    },
    Scene {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        room: Option<String>,
        scene: String,
    },
    Off {
        rooms: Vec<String>,
    },
}

impl LightChange {
    /// For the audit log.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Power { .. } => "power",
            Self::Level { .. } => "level",
            Self::Warmth { .. } => "warmth",
            Self::Scene { .. } => "scene",
            Self::Off { .. } => "off",
        }
    }
}

/// Typed capability RPC issued by the server to a connected host or mobile node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
    /// Start a Spotify album, for a person who used the button of a card.
    PlayAlbum {
        album_id: String,
    },
    /// Change Hue lights, for a person who used a control of a card.
    SetLights {
        change: LightChange,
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
    /// Read one regular file of at most [`MAX_HOST_FILE_BYTES`].
    ReadFile {
        path: String,
        auth: NodeExecAuth,
    },
    /// Write one file of at most [`MAX_HOST_FILE_BYTES`].
    WriteFile {
        path: String,
        data_base64: Base64Data,
        #[serde(default)]
        overwrite: bool,
        #[serde(default)]
        create_dirs: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<u32>,
        auth: NodeExecAuth,
    },
    CodingStart {
        session_id: String,
        cli: String,
        cwd: String,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_slug: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume_conv_id: Option<String>,
        auth: NodeExecAuth,
    },
    CodingSend {
        session_id: String,
        prompt: String,
        auth: NodeExecAuth,
    },
    CodingAnswer {
        session_id: String,
        #[serde(default = "default_coding_answer_action")]
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answers: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        auth: NodeExecAuth,
    },
    CodingTakeover {
        session_id: String,
        conv_id: String,
        cli: String,
        cwd: String,
        auth: NodeExecAuth,
    },
    CodingHandback {
        session_id: String,
        conv_id: String,
        cli: String,
        cwd: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tmux_pane: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        followup_prompt: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        handed_off_at_ms: Option<i64>,
        auth: NodeExecAuth,
    },
    CodingStop {
        session_id: String,
        auth: NodeExecAuth,
    },
    CodingOutput {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tail: Option<usize>,
        auth: NodeExecAuth,
    },
    CodingDiscover {
        #[serde(default)]
        limit: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
    },
    CodingCheckRepo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo_slug: Option<String>,
    },
    /// Give the node's own agent a task. The answer comes once the task is
    /// accepted; what becomes of it follows as [`WsClientFrame::HostAgentEvent`],
    /// whose first ones may overtake the answer.
    AgentStart {
        /// Chosen by the server, 1 to 64 of `[A-Za-z0-9_-]`. An id the node
        /// still knows is refused, so that a repeated request cannot run a
        /// task twice.
        task_id: String,
        /// Tasks of one conversation continue one session of the node's agent.
        conversation_id: u64,
        prompt: String,
        /// Absolute or `~/`, on the node.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// One of the node's own profiles.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// Forget the conversation's session and start another.
        #[serde(default)]
        new_session: bool,
        auth: NodeExecAuth,
    },
    /// Stop a task. Also `Ok` for one that is finished or unknown.
    AgentCancel {
        task_id: String,
        auth: NodeExecAuth,
    },
    /// What became of a task. The server asks after a reconnect: the node does
    /// not send again an event that was lost with the connection.
    AgentStatus {
        task_id: String,
        auth: NodeExecAuth,
    },
    PhoneClock {
        action: PhoneClockAction,
        auth: NodeExecAuth,
    },
    PhoneDevice {
        action: PhoneDeviceAction,
        auth: NodeExecAuth,
    },
    PhoneNotifications {
        action: PhoneNotificationAction,
        auth: NodeExecAuth,
    },
    PhoneUi {
        action: PhoneUiAction,
        auth: NodeExecAuth,
    },
}

/// Typed result returned by a host node for a [`NodeRpc`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
    FileData {
        path: String,
        size: u64,
        sha256: String,
        data_base64: Base64Data,
    },
    FileWritten {
        path: String,
        size: u64,
        sha256: String,
    },
    CodingStarted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conv_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    CodingTakeoverWindow {
        tmux_session_id: String,
        tmux_window_id: String,
        tmux_pane_id: String,
        resolved_cwd: String,
        #[serde(default)]
        cwd_fell_back: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focused_window: Option<String>,
    },
    CodingHandbackOk {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user_turn_summary: Option<String>,
    },
    CodingOutput {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_output_path: Option<String>,
        #[serde(default)]
        truncated: bool,
    },
    CodingSessions {
        sessions: Vec<crate::coding::DiscoveredCodingSession>,
    },
    CodingRepoCheck {
        exists: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_cwd: Option<String>,
    },
    AgentStarted {
        /// Whether the agent still knows the earlier tasks of the conversation.
        reused_session: bool,
    },
    AgentStatus {
        state: NodeAgentTaskState,
    },
    PhoneJson {
        data: serde_json::Value,
    },
    PhoneScreenshot {
        mime_type: String,
        data_base64: Base64Data,
        width: u32,
        height: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        screen_width: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        screen_height: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        package_name: Option<String>,
    },
    Error {
        code: NodeErrorCode,
        message: String,
    },
}

impl NodeRpcResult {
    /// Variant name for safe error messages without formatting arbitrary payloads.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Context { .. } => "Context",
            Self::Ok => "Ok",
            Self::ExecOutput { .. } => "ExecOutput",
            Self::FileData { .. } => "FileData",
            Self::FileWritten { .. } => "FileWritten",
            Self::CodingStarted { .. } => "CodingStarted",
            Self::CodingTakeoverWindow { .. } => "CodingTakeoverWindow",
            Self::CodingHandbackOk { .. } => "CodingHandbackOk",
            Self::CodingOutput { .. } => "CodingOutput",
            Self::CodingSessions { .. } => "CodingSessions",
            Self::CodingRepoCheck { .. } => "CodingRepoCheck",
            Self::AgentStarted { .. } => "AgentStarted",
            Self::AgentStatus { .. } => "AgentStatus",
            Self::PhoneJson { .. } => "PhoneJson",
            Self::PhoneScreenshot { .. } => "PhoneScreenshot",
            Self::Error { .. } => "Error",
        }
    }
}

/// What the node's agent reports about a task. Every kind but `Progress` is
/// final and comes once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NodeAgentEvent {
    /// What the agent is doing, for display.
    Progress {
        text: String,
    },
    Completed {
        /// The agent's last message, at most [`MAX_HOST_AGENT_RESULT_BYTES`].
        text: String,
        /// `text` was longer than that and is cut.
        #[serde(default)]
        truncated: bool,
        duration_ms: u64,
    },
    Failed {
        message: String,
    },
    Cancelled,
}

/// Answer to [`NodeRpc::AgentStatus`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NodeAgentTaskState {
    Running {
        /// The text of the last `Progress`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<String>,
    },
    /// `event` is the final one, never `Progress`.
    Finished { event: Box<NodeAgentEvent> },
    /// Never started here, older than the node keeps results, or lost when the
    /// node restarted.
    Unknown,
}

/// What `host_ask` knows of its task when it returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HostAskOutcome {
    Completed {
        /// The last message of the host's agent, or only its beginning when
        /// `artifact_path` is set.
        text: String,
        /// A file on the server with the whole message, when that is too
        /// long to return.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact_path: Option<String>,
        /// The host cut the message at [`MAX_HOST_AGENT_RESULT_BYTES`].
        #[serde(default, skip_serializing_if = "is_false")]
        truncated: bool,
        duration_ms: u64,
    },
    Failed {
        message: String,
    },
    Cancelled,
    /// Still at work when the wait ended. The turn is armed to yield for it.
    Running,
}

/// Asynchronous lifecycle event emitted by a Host Node's coding driver pool
/// back to the central server over `/v1/ws`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NodeCodingEvent {
    ConvIdLearned {
        conv_id: String,
    },
    NeedsAttention {
        question: crate::store::CodingPendingQuestion,
    },
    TurnRunning,
    TurnCompleted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conv_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default)]
        summary: String,
        #[serde(default)]
        final_text: String,
        #[serde(default)]
        truncated: bool,
    },
    TurnFailed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conv_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        error: String,
    },
    Stopped {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conv_id: Option<String>,
    },
}

/// Server-pushed event delivered over `/v1/ws` to connected host nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

fn default_host_role() -> crate::store::DeviceRole {
    crate::store::DeviceRole::HostNode
}

/// Read-only view of a connected host or mobile node's presence and capabilities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HostSummary {
    pub device_id: String,
    pub name: String,
    #[serde(default = "default_host_role")]
    pub role: crate::store::DeviceRole,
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

/// Client-to-server multiplexed WebSocket JSON frame (`/v1/ws`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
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
    CodingEvent {
        session_id: String,
        event: Box<NodeCodingEvent>,
    },
    /// From a host node: news of a task started with [`NodeRpc::AgentStart`].
    HostAgentEvent {
        task_id: String,
        event: Box<NodeAgentEvent>,
    },
}

/// Server-to-client multiplexed WebSocket JSON frame (`/v1/ws`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
    /// Transient upstream network or DNS failure (offline outage or `agy` soft
    /// network banner).
    NetworkError,
}

impl FailReason {
    /// A headline for a notification.
    pub fn headline(self) -> &'static str {
        let fail = &crate::copy::shared().fail;
        match self {
            Self::Cancelled => fail.cancelled.as_str(),
            Self::Timeout => fail.timeout.as_str(),
            Self::LimitReached => fail.limit_reached.as_str(),
            Self::AgentDown => fail.agent_down.as_str(),
            Self::KeyringLocked => fail.keyring_locked.as_str(),
            Self::AgentError => fail.agent_error.as_str(),
            Self::Denied => fail.denied.as_str(),
            Self::Empty => fail.empty.as_str(),
            Self::NetworkError => fail.network_error.as_str(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// `down`, `locked`, `starting` or `ready`.
    pub agent: AgentState,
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

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum McpOAuthWarningKind {
    MissingToken,
    TokenExpired,
    MissingRefreshToken,
    RefreshFailed,
    UnreadableTokenFile,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
pub struct McpOAuthWarning {
    /// Configured MCP server name (or sanitized host when unmatched).
    pub server: String,
    pub kind: McpOAuthWarningKind,
    /// Human-readable, secret-free diagnostic summary.
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
        write!(f, "{} {}", crate::copy::shared().brand.ai, self.agent)?;
        if self.active_threads.is_empty() {
            f.write_str(", idle")?;
        } else {
            let active_count = self.active_threads.len();
            if self.needs_attention_count > 0 {
                write!(
                    f,
                    ", {active_count} active ({} needs input)",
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

    /// A host node decodes every reply and encodes it again for its clients.
    /// It hands a tree on as it is, also one from a newer daemon and one that
    /// is no tree at all, and the answer arrives either way.
    #[test]
    fn a_tree_that_cannot_be_read_is_handed_on_and_costs_no_reply() {
        for view in [
            serde_json::json!({"title": "T", "state": "active", "shade": 3, "children": [
                {"type": "hologram", "depth": 1.5, "children": []}
            ]}),
            serde_json::json!({"children": "none"}),
            serde_json::json!("broken"),
            serde_json::json!([1, 2]),
        ] {
            let line = serde_json::json!({
                "type": "answer", "id": 1, "text": "hi", "denied": [], "suppressed": false,
                "widgets": [{"id": "w", "kind": "card", "title": "T", "data": {}, "view": view}]
            })
            .to_string();
            let reply: Reply = serde_json::from_str(&line).unwrap();
            let sent: serde_json::Value = serde_json::from_str(&encode(&reply)).unwrap();
            assert_eq!(sent["text"], "hi");
            assert_eq!(sent["widgets"][0]["view"], view);
        }
    }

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
                project: Some("demo-mcp".to_string()),
                caller: Some(CallerKind::Claude),
                caller_cwd: Some(PathBuf::from("/home/user/repo")),
                depth: 1,
                orchestrated_session_id: Some("hc-sess-1".to_string()),
                origin: None,
            },
            Request::Attach { conversation_id: 7 },
            Request::WidgetAction {
                turn_id: 7,
                widget_id: "day_plan".to_string(),
                rev: "9f2c4e0a11d37b58".to_string(),
                control: "confirm".to_string(),
                values: crate::widget::Values::from([(
                    "task.0".to_string(),
                    crate::widget::InputValue::Bool(true),
                )]),
                action_id: "6f1c0e1e-7f0b".to_string(),
            },
            Request::WidgetPicture {
                turn_id: 7,
                widget_id: "recipe".to_string(),
                rev: "9f2c4e0a11d37b58".to_string(),
                etag: None,
            },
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
                project_slug: Some("demo-mcp".to_string()),
            },
            Request::TagConversationProject {
                conversation_id: Some(12),
                project_slug: None,
            },
            Request::TagConversationProject {
                conversation_id: None,
                project_slug: Some("demo-mcp".to_string()),
            },
            Request::TagConversationProject {
                conversation_id: None,
                project_slug: None,
            },
            Request::ProjectsReload,
            Request::CodingStart {
                cli: Some("claude".to_string()),
                cwd: Some(PathBuf::from("/tmp/repo")),
                prompt: "Fix test".to_string(),
                project_slug: Some("demo-mcp".to_string()),
                title: Some("Fix test".to_string()),
                model: None,
                target: Some("local:workstation-a".to_string()),
                repo: Some("demo".to_string()),
                parent_turn_id: Some(42),
                from_agent_turn: true,
            },
            Request::CodingList {
                limit: Some(25),
                query: Some("demo".to_string()),
                include_terminal: true,
                target: Some("sandbox".to_string()),
            },
            Request::CodingOutput {
                id: "cs-1".to_string(),
                tail: Some(50),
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
            turn_id: None,
        };
        let sample_active = ActiveThreadSummary {
            conversation_id: 7,
            turn_id: 14,
            status: ThreadRunState::NeedsAttention,
            profile: Some("deep".to_string()),
            project_slug: Some("demo-mcp".to_string()),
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
                taken: None,
            },
            Reply::Widget {
                id: 3,
                widget: WidgetSpec {
                    id: "w1".to_string(),
                    slot: None,
                    view: None,
                    rev: None,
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
                project_slug: Some("demo-mcp".to_string()),
                status_notes: vec![sample_note.clone()],
            },
            Reply::ThreadSnapshot {
                conversation_id: 7,
                turn_id: 14,
                status: ThreadRunState::NeedsAttention,
                request: "Deploy release".to_string(),
                profile: Some("deep".to_string()),
                project_slug: Some("demo-mcp".to_string()),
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
            Reply::InboxRemoved {
                conversation_id: 7,
                turn_id: 15,
                taken_in: false,
            },
            Reply::InboxRemoved {
                conversation_id: 7,
                turn_id: 15,
                taken_in: true,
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
            Reply::WidgetActionResult {
                action_id: "6f1c0e1e-7f0b".to_string(),
                outcome: WidgetActionOutcome::Refused,
                reason: Some(WidgetActionRefusal::Changed),
                message: "This card has changed.".to_string(),
                started_turn: None,
                repeated: true,
                widgets: vec![TurnWidget {
                    turn_id: 7,
                    widget: WidgetSpec {
                        id: "day_plan".to_string(),
                        slot: None,
                        view: None,
                        rev: Some("9f2c4e0a11d37b58".to_string()),
                        kind: "day_plan".to_string(),
                        title: "Today".to_string(),
                        data: serde_json::json!({}),
                    },
                }],
            },
            Reply::WidgetPicture {
                outcome: WidgetPictureOutcome::Sent,
                etag: Some("5d41402abc4b2a76".to_string()),
                mime: Some("image/jpeg".to_string()),
                data_base64: Some(Base64Data::encode(b"\xFF\xD8\xFF")),
            },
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
            Reply::CodingList {
                sessions: vec![],
                warnings: vec!["node offline".to_string()],
            },
            Reply::CodingOutput {
                text: "done".to_string(),
                last_output_path: Some("/var/lib/hc/artifacts/coding-cs-1.md".to_string()),
                truncated: false,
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
        assert_eq!(idle_status.to_string(), "Computer ready, idle, 3 handled");

        let busy_status = Status {
            agent: AgentState::Ready,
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
            "Computer ready, 2 active (1 needs input), 1 queued, speak on, 14 handled"
        );
    }

    #[test]
    fn conversation_get_means_the_whole_conversation_unless_told_otherwise() {
        let parse = |json: &str| serde_json::from_str::<Request>(json).unwrap();
        let whole = Request::ConversationGet {
            id: 7,
            include_later: true,
            before: None,
            limit: None,
        };
        assert_eq!(parse(r#"{"type":"conversation_get","id":7}"#), whole);
        // The name that installed clients use.
        assert_eq!(
            parse(r#"{"type":"conversation_get","id":7,"include_hidden":true}"#),
            whole
        );
        // A server that does not know the new name refuses it, so it is sent only when needed.
        assert_eq!(
            serde_json::to_string(&whole).unwrap(),
            r#"{"type":"conversation_get","id":7}"#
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

        let caps = NodeCapabilities::from_names([
            "gather_context",
            "present",
            "exec",
            "coding",
            "phone_notify",
            "unknown",
        ]);
        assert_eq!(
            caps.to_names(),
            vec![
                "gather_context",
                "present",
                "exec",
                "coding",
                "phone_notify"
            ]
        );
        assert!(caps.coding);
        assert!(caps.phone_notify);
        assert!(!caps.clipboard_copy);
        assert_eq!(NodeCapabilities::from_names(caps.to_names()), caps);
        assert_eq!(
            caps.intersect(NodeCapabilities::from_names(["present", "tts", "coding"])),
            NodeCapabilities::from_names(["present", "coding"])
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
            ..Default::default()
        };
        // A node from before the buttons drops a frame with a field it does not
        // know, so nothing may be sent that is not used.
        assert_eq!(
            serde_json::to_value(&pres).unwrap(),
            serde_json::json!({
                "title": "Build finished",
                "body": "All checks passed.",
                "urgency": "normal",
                "conversation_id": 7,
                "turn_id": 11,
                "kind": "completion",
                "speak": true,
            })
        );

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
            NodeRpc::ReadFile {
                path: "~/notes.txt".to_string(),
                auth: NodeExecAuth::direct_human_coding(),
            },
            NodeRpc::WriteFile {
                path: "/tmp/out.bin".to_string(),
                data_base64: Base64Data::encode(b"\x00\x01"),
                overwrite: true,
                create_dirs: false,
                mode: Some(0o600),
                auth: NodeExecAuth::direct_human_coding(),
            },
            NodeRpc::AgentStart {
                task_id: "t-1".to_string(),
                conversation_id: 7,
                prompt: "run the tests".to_string(),
                cwd: Some("~/project".to_string()),
                profile: Some("deep".to_string()),
                new_session: true,
                auth: NodeExecAuth::direct_human_coding(),
            },
            NodeRpc::AgentCancel {
                task_id: "t-1".to_string(),
                auth: NodeExecAuth::direct_human_coding(),
            },
            NodeRpc::AgentStatus {
                task_id: "t-1".to_string(),
                auth: NodeExecAuth::direct_human_coding(),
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
            NodeRpcResult::FileData {
                path: "/home/alice/notes.txt".to_string(),
                size: 2,
                sha256: "ab".to_string(),
                data_base64: Base64Data::encode(b"hi"),
            },
            NodeRpcResult::FileWritten {
                path: "/tmp/out.bin".to_string(),
                size: 2,
                sha256: "ab".to_string(),
            },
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
            role: crate::store::DeviceRole::HostNode,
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
            Request::HostReadFile {
                host: "desk-node".to_string(),
                path: "~/notes.txt".to_string(),
                caller_turn_id: Some(7),
            },
            Request::HostPushFile {
                host: "desk-node".to_string(),
                path: "/tmp/out.bin".to_string(),
                data_base64: Base64Data::encode(b"hi"),
                overwrite: false,
                create_dirs: true,
                mode: Some(0o755),
                caller_turn_id: None,
            },
            Request::HostAsk {
                host: "desk-node".to_string(),
                prompt: "run the tests".to_string(),
                cwd: Some("~/src/app".to_string()),
                profile: Some("deep".to_string()),
                new_session: true,
                max_wait_secs: Some(30),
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
                host: None,
                text: "copied".to_string(),
                caller_turn_id: None,
            },
            Request::HostOpenUrl {
                host: Some("desk-node".to_string()),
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
            Reply::HostFileData {
                host: "desk-node".to_string(),
                device_id: "dev-1".to_string(),
                path: "/home/alice/notes.txt".to_string(),
                size: 2,
                sha256: "ab".to_string(),
                data_base64: Base64Data::encode(b"hi"),
            },
            Reply::HostFileWritten {
                host: "desk-node".to_string(),
                device_id: "dev-1".to_string(),
                path: "/tmp/out.bin".to_string(),
                size: 2,
                sha256: "ab".to_string(),
            },
            Reply::HostAskResult {
                host: "desk-node".to_string(),
                device_id: "dev-1".to_string(),
                task_id: "ha-1".to_string(),
                reused_session: true,
                outcome: HostAskOutcome::Completed {
                    text: "all green".to_string(),
                    artifact_path: Some("/state/artifacts/host-ha-1.md".to_string()),
                    truncated: true,
                    duration_ms: 42,
                },
            },
            Reply::HostAskResult {
                host: "desk-node".to_string(),
                device_id: "dev-1".to_string(),
                task_id: "ha-2".to_string(),
                reused_session: false,
                outcome: HostAskOutcome::Running,
            },
        ];
        for rep in &host_replies {
            let encoded = serde_json::to_string(rep).unwrap();
            assert_eq!(&serde_json::from_str::<Reply>(&encoded).unwrap(), rep);
        }
    }

    #[test]
    fn base64_data_is_a_plain_string_that_debug_never_prints() {
        for raw in [&b""[..], b"a", b"ab", b"abc", b"abcd"] {
            let data = Base64Data::encode(raw);
            assert_eq!(data.0.len(), base64_len(raw.len()));
            assert_eq!(data.decoded_len(), raw.len());
        }

        let data = Base64Data::encode(b"SECRET_FILE_CANARY");
        assert_eq!(serde_json::to_value(&data).unwrap(), data.0.as_str());
        let result = NodeRpcResult::FileData {
            path: "/tmp/f".to_string(),
            size: 18,
            sha256: String::new(),
            data_base64: data.clone(),
        };
        let printed = format!("{result:?}");
        assert!(!printed.contains(&data.0), "{printed}");
        assert!(printed.contains("<24 base64 bytes>"), "{printed}");
    }

    #[test]
    fn coding_target_and_node_coding_protocol_round_trip() {
        assert_eq!(CodingTarget::parse("auto").unwrap(), CodingTarget::Auto);
        assert_eq!(CodingTarget::parse("AUTO").unwrap(), CodingTarget::Auto);
        assert_eq!(
            CodingTarget::parse("local").unwrap(),
            CodingTarget::Local(String::new())
        );
        assert_eq!(
            CodingTarget::parse("local:workstation-a").unwrap(),
            CodingTarget::Local("workstation-a".to_string())
        );
        assert_eq!(
            CodingTarget::parse("sandbox").unwrap(),
            CodingTarget::Sandbox
        );
        assert_eq!(CodingTarget::Auto.to_string(), "auto");
        assert_eq!(CodingTarget::Local(String::new()).to_string(), "local");
        assert_eq!(
            CodingTarget::Local("dev-1".to_string()).to_string(),
            "local:dev-1"
        );
        assert_eq!(CodingTarget::Sandbox.to_string(), "sandbox");
        assert_eq!(CodingTarget::format_local_device("dev-1"), "local:dev-1");
        assert_eq!(
            CodingTarget::parse_local_device_id("local:dev-1"),
            Some("dev-1")
        );
        assert_eq!(CodingTarget::parse_local_device_id("local"), None);
        assert_eq!(CodingTarget::parse_local_device_id("sandbox"), None);

        for bad in [
            "local:",
            "local:bad/host",
            "local:a b",
            "remote:foo",
            "other",
        ] {
            assert!(CodingTarget::parse(bad).is_err(), "expected err for {bad}");
        }

        // Backward-compatible CodingStart JSON with string `cwd` and omitted `target`/`repo`.
        let legacy: Request = serde_json::from_str(
            r#"{"type":"coding_start","cwd":"/tmp/demo","prompt":"run tests"}"#,
        )
        .unwrap();
        assert!(matches!(
            legacy,
            Request::CodingStart {
                cwd: Some(ref p),
                target: None,
                repo: None,
                ..
            } if p == &PathBuf::from("/tmp/demo")
        ));

        // New CodingStart JSON with omitted `cwd` and explicit `target`/`repo`.
        let sandbox_start: Request = serde_json::from_str(
            r#"{"type":"coding_start","target":"sandbox","repo":"demo","prompt":"run tests"}"#,
        )
        .unwrap();
        assert!(matches!(
            sandbox_start,
            Request::CodingStart {
                cwd: None,
                target: Some(ref t),
                repo: Some(ref r),
                ..
            } if t == "sandbox" && r == "demo"
        ));

        let auth = NodeExecAuth {
            turn_id: 42,
            conversation_id: 7,
            actor: Actor::Human,
            lane: crate::store::Lane::Thread,
        };
        let coding_rpcs = [
            NodeRpc::CodingStart {
                session_id: "cs-1".to_string(),
                cli: "claude".to_string(),
                cwd: "/tmp/repo".to_string(),
                prompt: "fix tests".to_string(),
                project_slug: Some("demo".to_string()),
                title: Some("Fix tests".to_string()),
                model: None,
                resume_conv_id: None,
                auth: auth.clone(),
            },
            NodeRpc::CodingSend {
                session_id: "cs-1".to_string(),
                prompt: "next".to_string(),
                auth: auth.clone(),
            },
            NodeRpc::CodingAnswer {
                session_id: "cs-1".to_string(),
                action: "accept".to_string(),
                answers: Some(serde_json::json!({"question_0": "Yes"})),
                text: None,
                auth: auth.clone(),
            },
            NodeRpc::CodingTakeover {
                session_id: "cs-1".to_string(),
                conv_id: "11111111-2222-3333-4444-555555555555".to_string(),
                cli: "claude".to_string(),
                cwd: "/tmp/repo".to_string(),
                auth: auth.clone(),
            },
            NodeRpc::CodingHandback {
                session_id: "cs-1".to_string(),
                conv_id: "11111111-2222-3333-4444-555555555555".to_string(),
                cli: "claude".to_string(),
                cwd: "/tmp/repo".to_string(),
                tmux_pane: Some("%11".to_string()),
                model: None,
                followup_prompt: Some("finish up".to_string()),
                handed_off_at_ms: Some(1_700_000_000_000),
                auth: auth.clone(),
            },
            NodeRpc::CodingStop {
                session_id: "cs-1".to_string(),
                auth: auth.clone(),
            },
            NodeRpc::CodingOutput {
                session_id: "cs-1".to_string(),
                tail: Some(20),
                auth,
            },
            NodeRpc::CodingDiscover {
                limit: 30,
                query: Some("demo".to_string()),
            },
            NodeRpc::CodingCheckRepo {
                path: Some("/tmp/repo".to_string()),
                repo_slug: Some("demo".to_string()),
            },
        ];
        for rpc in &coding_rpcs {
            let encoded = serde_json::to_string(rpc).unwrap();
            assert_eq!(&serde_json::from_str::<NodeRpc>(&encoded).unwrap(), rpc);
        }

        // Verify deny_unknown_fields on new NodeRpc variants.
        assert!(
            serde_json::from_str::<NodeRpc>(
                r#"{"kind":"coding_check_repo","path":"/tmp","extra":1}"#
            )
            .is_err()
        );

        let coding_results = [
            NodeRpcResult::CodingStarted {
                conv_id: Some("11111111-2222-3333-4444-555555555555".to_string()),
                title: Some("Fix tests".to_string()),
            },
            NodeRpcResult::CodingTakeoverWindow {
                tmux_session_id: "$1".to_string(),
                tmux_window_id: "@2".to_string(),
                tmux_pane_id: "%3".to_string(),
                resolved_cwd: "/tmp/repo".to_string(),
                cwd_fell_back: false,
                focused_window: Some("0x1234".to_string()),
            },
            NodeRpcResult::CodingHandbackOk {
                user_turn_summary: Some("ran cargo test".to_string()),
            },
            NodeRpcResult::CodingOutput {
                text: "all green".to_string(),
                last_output_path: None,
                truncated: false,
            },
            NodeRpcResult::CodingSessions { sessions: vec![] },
            NodeRpcResult::CodingRepoCheck {
                exists: true,
                resolved_cwd: Some("/tmp/repo".to_string()),
            },
        ];
        for res in &coding_results {
            let encoded = serde_json::to_string(res).unwrap();
            assert_eq!(
                &serde_json::from_str::<NodeRpcResult>(&encoded).unwrap(),
                res
            );
        }

        let coding_events = [
            NodeCodingEvent::ConvIdLearned {
                conv_id: "11111111-2222-3333-4444-555555555555".to_string(),
            },
            NodeCodingEvent::NeedsAttention {
                question: crate::store::CodingPendingQuestion {
                    message: "Proceed?".to_string(),
                    mode: "form".to_string(),
                    tool_call_id: None,
                    questions: vec![],
                    requested_schema: None,
                },
            },
            NodeCodingEvent::TurnRunning,
            NodeCodingEvent::TurnCompleted {
                conv_id: Some("11111111-2222-3333-4444-555555555555".to_string()),
                title: Some("Done".to_string()),
                summary: "All tests passed".to_string(),
                final_text: "All tests passed.".to_string(),
                truncated: false,
            },
            NodeCodingEvent::TurnFailed {
                conv_id: None,
                title: None,
                error: "exit 1".to_string(),
            },
            NodeCodingEvent::Stopped { conv_id: None },
        ];
        for event in [
            NodeAgentEvent::Progress {
                text: "cargo test".to_string(),
            },
            NodeAgentEvent::Completed {
                text: "All tests pass.".to_string(),
                truncated: true,
                duration_ms: 12,
            },
            NodeAgentEvent::Failed {
                message: "timeout".to_string(),
            },
            NodeAgentEvent::Cancelled,
        ] {
            let frame = WsClientFrame::HostAgentEvent {
                task_id: "t-1".to_string(),
                event: Box::new(event.clone()),
            };
            let encoded = serde_json::to_string(&frame).unwrap();
            assert_eq!(
                serde_json::from_str::<WsClientFrame>(&encoded).unwrap(),
                frame
            );
            for state in [
                NodeAgentTaskState::Finished {
                    event: Box::new(event),
                },
                NodeAgentTaskState::Running {
                    progress: Some("cargo test".to_string()),
                },
                NodeAgentTaskState::Unknown,
            ] {
                let result = NodeRpcResult::AgentStatus { state };
                let encoded = serde_json::to_string(&result).unwrap();
                assert_eq!(
                    serde_json::from_str::<NodeRpcResult>(&encoded).unwrap(),
                    result
                );
            }
        }

        for ev in coding_events {
            let frame = WsClientFrame::CodingEvent {
                session_id: "cs-1".to_string(),
                event: Box::new(ev),
            };
            let encoded = serde_json::to_string(&frame).unwrap();
            assert_eq!(
                serde_json::from_str::<WsClientFrame>(&encoded).unwrap(),
                frame
            );
        }
    }

    #[test]
    fn phone_capabilities_and_role_allowlists() {
        let mobile = NodeCapabilities::allowed_for_role(crate::store::DeviceRole::Mobile);
        assert!(mobile.phone_clock);
        assert!(mobile.phone_device);
        assert!(mobile.phone_notifications);
        assert!(mobile.phone_ui);
        assert!(mobile.phone_notify);
        assert!(mobile.clipboard_copy);
        assert!(mobile.open_url);
        assert!(!mobile.gather_context);
        assert!(!mobile.present);
        assert!(!mobile.dismiss);
        assert!(!mobile.open_viewer);
        assert!(!mobile.exec);
        assert!(!mobile.tts);
        assert!(!mobile.coding);
        assert!(!mobile.file_read);
        assert!(!mobile.file_write);
        assert!(!mobile.agent);

        let host = NodeCapabilities::allowed_for_role(crate::store::DeviceRole::HostNode);
        assert!(host.exec);
        assert!(host.coding);
        assert!(host.present);
        assert!(host.file_read);
        assert!(host.file_write);
        assert!(host.agent);
        assert_eq!(NodeCapabilities::from_names(host.to_names()), host);

        // A node older than a capability does not send it.
        let older: NodeCapabilities = serde_json::from_str(r#"{"exec":true}"#).unwrap();
        assert!(older.exec && !older.file_read && !older.file_write && !older.agent);
        assert!(!host.phone_clock);
        assert!(!host.phone_device);
        assert!(!host.phone_notifications);
        assert!(!host.phone_ui);
        assert!(!host.phone_notify);

        assert_eq!(
            NodeCapabilities::allowed_for_role(crate::store::DeviceRole::Cli),
            NodeCapabilities::default()
        );
        assert_eq!(
            NodeCapabilities::allowed_for_role(crate::store::DeviceRole::Web),
            NodeCapabilities::default()
        );

        let names = mobile.to_names();
        let parsed = NodeCapabilities::from_names(&names);
        assert_eq!(parsed, mobile);
        assert!(names.contains(&"phone_clock".to_string()));
        assert!(names.contains(&"phone_device".to_string()));
        assert!(names.contains(&"phone_notifications".to_string()));
        assert!(names.contains(&"phone_ui".to_string()));
        assert!(names.contains(&"phone_notify".to_string()));

        assert_eq!(
            host.intersect(mobile).to_names(),
            vec!["clipboard_copy", "open_url"]
        );

        // HostSummary defaults role to host_node when omitted on the wire.
        let summary: HostSummary = serde_json::from_str(
            r#"{"device_id":"d1","name":"desk","online":true,"locked":false,"idle_secs":0,"capabilities":{},"last_seen_at_ms":1}"#,
        )
        .unwrap();
        assert_eq!(summary.role, crate::store::DeviceRole::HostNode);
    }

    #[test]
    fn phone_actions_and_rpcs_round_trip() {
        let auth = NodeExecAuth {
            turn_id: 42,
            conversation_id: 7,
            actor: Actor::Human,
            lane: crate::store::Lane::Thread,
        };

        let clock_actions = [
            PhoneClockAction::SetAlarm {
                hour: 7,
                minute: 30,
                message: Some("Wake".to_string()),
                days: Some(vec![Weekday::Mon, Weekday::Fri]),
                vibrate: Some(true),
                skip_ui: Some(false),
            },
            PhoneClockAction::DismissAlarm {
                search_mode: Some("all".to_string()),
                message: None,
                hour: Some(7),
                minute: Some(30),
            },
            PhoneClockAction::SnoozeAlarm,
            PhoneClockAction::ShowAlarms,
            PhoneClockAction::SetTimer {
                length_seconds: 120,
                message: Some("Tea".to_string()),
                skip_ui: None,
            },
            PhoneClockAction::DismissTimer,
            PhoneClockAction::ShowTimers,
            PhoneClockAction::Stopwatch {
                command: StopwatchCommand::Lap,
            },
        ];
        for action in clock_actions {
            let rpc = NodeRpc::PhoneClock {
                action: action.clone(),
                auth: auth.clone(),
            };
            let json = serde_json::to_string(&rpc).unwrap();
            assert_eq!(serde_json::from_str::<NodeRpc>(&json).unwrap(), rpc);
            let req = Request::PhoneClock {
                device: Some("pixel".to_string()),
                action,
                caller_turn_id: Some(42),
            };
            let json = encode(&req);
            assert_eq!(serde_json::from_str::<Request>(&json).unwrap(), req);
        }

        let mut extras = std::collections::BTreeMap::new();
        extras.insert("k".to_string(), "v".to_string());
        let device_actions = [
            PhoneDeviceAction::GetState,
            PhoneDeviceAction::SetVolume {
                stream: AudioStream::Media,
                level_percent: Some(50),
                delta_steps: None,
                mute: Some(false),
            },
            PhoneDeviceAction::SetRingerMode {
                mode: RingerMode::Vibrate,
            },
            PhoneDeviceAction::MediaControl {
                command: MediaCommand::Toggle,
            },
            PhoneDeviceAction::SetDnd {
                mode: DndMode::AlarmsOnly,
            },
            PhoneDeviceAction::SetFlashlight { enabled: true },
            PhoneDeviceAction::SetBrightness {
                level_percent: Some(70),
                auto: Some(false),
            },
            PhoneDeviceAction::SetScreenTimeout { seconds: 60 },
            PhoneDeviceAction::ListApps {
                query: Some("cal".to_string()),
                limit: Some(10),
            },
            PhoneDeviceAction::LaunchApp {
                package_name: Some("com.example.app".to_string()),
                app_name: None,
            },
            PhoneDeviceAction::OpenIntent {
                action: "android.intent.action.VIEW".to_string(),
                uri: Some("https://example.com".to_string()),
                package_name: None,
                mime_type: None,
                extras: Some(extras),
            },
        ];
        for action in device_actions {
            let rpc = NodeRpc::PhoneDevice {
                action,
                auth: auth.clone(),
            };
            let json = serde_json::to_string(&rpc).unwrap();
            assert_eq!(serde_json::from_str::<NodeRpc>(&json).unwrap(), rpc);
        }

        let notif_actions = [
            PhoneNotificationAction::List {
                package_name: Some("com.chat".to_string()),
                limit: Some(5),
            },
            PhoneNotificationAction::Dismiss {
                key: "k1".to_string(),
            },
            PhoneNotificationAction::DismissAll,
            PhoneNotificationAction::Reply {
                key: "k1".to_string(),
                text: "ok".to_string(),
            },
            PhoneNotificationAction::InvokeAction {
                key: "k1".to_string(),
                action_index: 0,
            },
        ];
        for action in notif_actions {
            let rpc = NodeRpc::PhoneNotifications {
                action,
                auth: auth.clone(),
            };
            let json = serde_json::to_string(&rpc).unwrap();
            assert_eq!(serde_json::from_str::<NodeRpc>(&json).unwrap(), rpc);
        }

        let ui_actions = [
            PhoneUiAction::CaptureTree {
                max_nodes: Some(100),
                include_non_interactive: Some(false),
            },
            PhoneUiAction::ClickNode {
                index: 3,
                long_click: Some(true),
                return_tree: Some(true),
                settle_ms: Some(150),
            },
            PhoneUiAction::TapNode {
                index: 5,
                long_click: None,
                count: Some(2),
                return_tree: Some(true),
                settle_ms: None,
            },
            PhoneUiAction::SetText {
                index: 4,
                text: "hello".to_string(),
                submit: Some(true),
                return_tree: None,
                settle_ms: None,
            },
            PhoneUiAction::ScrollNode {
                index: Some(1),
                direction: ScrollDirection::Down,
                return_tree: None,
                settle_ms: None,
            },
            PhoneUiAction::Tap {
                x: 100,
                y: 200,
                duration_ms: Some(50),
                count: Some(2),
                return_tree: None,
                settle_ms: None,
            },
            PhoneUiAction::Swipe {
                start_x: 10,
                start_y: 500,
                end_x: 10,
                end_y: 100,
                duration_ms: Some(300),
                return_tree: None,
                settle_ms: None,
            },
            PhoneUiAction::GesturePath {
                strokes: vec![
                    GestureStroke {
                        points: vec![[300, 1400], [300, 600]],
                        duration_ms: Some(400),
                        hold_start_ms: Some(600),
                        hold_end_ms: Some(200),
                        smooth: Some(false),
                    },
                    GestureStroke {
                        points: vec![
                            [540, 1000],
                            [620, 1080],
                            [540, 1160],
                            [460, 1080],
                            [540, 1000],
                        ],
                        duration_ms: Some(450),
                        hold_start_ms: None,
                        hold_end_ms: None,
                        smooth: Some(true),
                    },
                ],
                pause_ms: Some(60),
                simultaneous: Some(false),
                return_tree: Some(true),
                settle_ms: Some(150),
            },
            PhoneUiAction::Pinch {
                x: 540,
                y: 1200,
                start_distance: 200,
                end_distance: 600,
                angle_deg: Some(45),
                rotation_deg: Some(15),
                duration_ms: Some(350),
                return_tree: Some(false),
                settle_ms: None,
            },
            PhoneUiAction::GlobalAction {
                action: PhoneGlobalAction::Home,
                return_tree: None,
                settle_ms: None,
            },
            PhoneUiAction::HideKeyboard {
                return_tree: Some(true),
                settle_ms: Some(100),
            },
            PhoneUiAction::WaitMs { ms: 250 },
            PhoneUiAction::Screenshot {
                max_width: Some(720),
                quality: Some(75),
            },
            PhoneUiAction::WaitForUi {
                text_contains: Some("Done".to_string()),
                text_any: Some(vec!["Next".to_string(), "Finish".to_string()]),
                text_absent: Some("Loading".to_string()),
                package_name: None,
                ime_visible: Some(false),
                timeout_ms: Some(3000),
            },
            PhoneUiAction::Batch {
                steps: vec![
                    PhoneUiStep::Tap {
                        x: 500,
                        y: 1200,
                        duration_ms: None,
                        count: Some(2),
                    },
                    PhoneUiStep::WaitMs { ms: 300 },
                    PhoneUiStep::HideKeyboard,
                    PhoneUiStep::TapNode {
                        index: 2,
                        long_click: None,
                        count: None,
                    },
                    PhoneUiStep::GesturePath {
                        strokes: vec![GestureStroke {
                            points: vec![[200, 900], [600, 900], [600, 1200]],
                            duration_ms: Some(350),
                            hold_start_ms: Some(500),
                            hold_end_ms: Some(150),
                            smooth: Some(true),
                        }],
                        pause_ms: None,
                        simultaneous: None,
                    },
                    PhoneUiStep::Pinch {
                        x: 540,
                        y: 1200,
                        start_distance: 400,
                        end_distance: 150,
                        angle_deg: None,
                        rotation_deg: None,
                        duration_ms: Some(300),
                    },
                    PhoneUiStep::WaitForUi {
                        text_contains: None,
                        text_any: Some(vec!["DESCEND".to_string(), "SURFACE".to_string()]),
                        text_absent: None,
                        package_name: Some("com.brave.browser".to_string()),
                        ime_visible: Some(false),
                        timeout_ms: Some(5000),
                    },
                    PhoneUiStep::CaptureTree {
                        max_nodes: Some(60),
                        include_non_interactive: Some(false),
                    },
                ],
                stop_on_error: Some(true),
                return_tree: Some(true),
                settle_ms: Some(150),
            },
            PhoneUiAction::ScrollCollect {
                index: Some(8),
                direction: Some(ScrollDirection::Down),
                max_swipes: Some(25),
                swipe_percent: Some(65),
                settle_ms: Some(350),
                stop_on_unchanged: Some(2),
                stop_when_text: Some("Suggested for you".to_string()),
                view_ids: Some(vec![
                    "follow_list_username".to_string(),
                    "follow_list_subtitle".to_string(),
                ]),
                return_tree: Some(false),
            },
        ];
        for action in ui_actions {
            let rpc = NodeRpc::PhoneUi {
                action,
                auth: auth.clone(),
            };
            let json = serde_json::to_string(&rpc).unwrap();
            assert_eq!(serde_json::from_str::<NodeRpc>(&json).unwrap(), rpc);
        }

        // Unknown fields are rejected on tagged phone action struct variants.
        // (Serde itself skips `deny_unknown_fields` for unit variants on internally tagged enums.)
        assert!(
            serde_json::from_str::<PhoneClockAction>(
                r#"{"op":"set_timer","length_seconds":60,"extra":1}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<PhoneDeviceAction>(
                r#"{"op":"set_flashlight","enabled":true,"extra":1}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<PhoneNotificationAction>(
                r#"{"op":"dismiss","key":"k1","extra":1}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<PhoneUiAction>(r#"{"op":"tap","x":1,"y":2,"extra":1}"#).is_err()
        );

        let res_json = NodeRpcResult::PhoneJson {
            data: serde_json::json!({"ok": true}),
        };
        let encoded = serde_json::to_string(&res_json).unwrap();
        assert_eq!(
            serde_json::from_str::<NodeRpcResult>(&encoded).unwrap(),
            res_json
        );

        let res_shot = NodeRpcResult::PhoneScreenshot {
            mime_type: "image/jpeg".to_string(),
            data_base64: Base64Data("SECRET_SHOT_CANARY".to_string()),
            width: 320,
            height: 640,
            screen_width: Some(1440),
            screen_height: Some(3120),
            package_name: Some("com.example".to_string()),
        };
        assert_eq!(res_shot.kind_name(), "PhoneScreenshot");
        assert!(!format!("{res_shot:?}").contains("SECRET_SHOT_CANARY"));
        let encoded = serde_json::to_string(&res_shot).unwrap();
        assert_eq!(
            serde_json::from_str::<NodeRpcResult>(&encoded).unwrap(),
            res_shot
        );

        let reply_shot = Reply::PhoneScreenshot {
            device_id: "m1".to_string(),
            device_name: "pixel".to_string(),
            mime_type: "image/jpeg".to_string(),
            data_base64: Base64Data("SECRET_SHOT_CANARY".to_string()),
            width: 320,
            height: 640,
            screen_width: Some(1440),
            screen_height: Some(3120),
            package_name: None,
        };
        assert_eq!(reply_shot.kind_name(), "PhoneScreenshot");
        assert!(!format!("{reply_shot:?}").contains("SECRET_SHOT_CANARY"));
        let encoded = encode(&reply_shot);
        assert_eq!(serde_json::from_str::<Reply>(&encoded).unwrap(), reply_shot);
    }

    #[test]
    fn an_outcome_this_program_does_not_know_reads_as_failed() {
        let reply: Reply = serde_json::from_str(
            r#"{"type":"widget_action_result","action_id":"a","outcome":"later","reason":"new"}"#,
        )
        .unwrap();
        let Reply::WidgetActionResult {
            outcome, reason, ..
        } = reply
        else {
            panic!("{reply:?}");
        };
        assert_eq!(outcome, WidgetActionOutcome::Failed);
        assert_eq!(reason, Some(WidgetActionRefusal::Other));
    }

    /// A program that is older than a field reads the reply all the same, also
    /// from a server and through a host node, which reads and writes it again.
    #[test]
    fn a_field_of_a_reply_that_is_not_known_yet_is_left_out() {
        let known = Reply::Progress {
            id: 61,
            status: "Thinking…".to_string(),
            taken: None,
        };
        assert_eq!(
            serde_json::to_value(&known).unwrap(),
            serde_json::json!({"type": "progress", "id": 61, "status": "Thinking…"})
        );
        let newer = serde_json::json!({
            "type": "progress", "id": 61, "status": "Thinking…", "not_known_yet": {"turn_id": 58}
        });
        assert_eq!(
            serde_json::from_value::<Reply>(newer.clone()).unwrap(),
            known
        );
        let frame = serde_json::json!({"op": "reply", "req_id": "r1", "reply": newer});
        let WsServerFrame::Reply { reply, .. } = serde_json::from_value(frame).unwrap() else {
            panic!("not a reply");
        };
        assert_eq!(*reply, known);
    }

    #[test]
    fn taken_says_by_which_turn_and_as_what() {
        let wire = |word: &str| {
            serde_json::json!({
                "type": "progress", "id": 61, "status": "Added",
                "taken": {"turn_id": 58, "as": word}
            })
        };
        for (word, how) in [("answer", TakenAs::Answer), ("absorbed", TakenAs::Absorbed)] {
            let reply = Reply::Progress {
                id: 61,
                status: "Added".to_string(),
                taken: Some(Taken { turn_id: 58, how }),
            };
            assert_eq!(serde_json::to_value(&reply).unwrap(), wire(word));
            assert_eq!(serde_json::from_value::<Reply>(wire(word)).unwrap(), reply);
            assert_eq!(how.as_str(), word);
        }
        let Reply::Progress {
            taken: Some(taken), ..
        } = serde_json::from_value(wire("merged")).unwrap()
        else {
            panic!("not taken");
        };
        assert_eq!(taken.how, TakenAs::Absorbed);
    }
}
