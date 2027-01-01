//! Persistent state stored under `$XDG_STATE_HOME/hey-computer/`.
//!
//! Uses a single private SQLite database (`history.db`, WAL mode, mode `0600`)
//! with an external-content FTS5 index over completed non-empty visible
//! non-restricted turns. Shared by `hey-computer last`, `hey-computer history`,
//! `hey-computer recall`, the scheduler, and `hey-computer-viewer`.
//!
//! A schema change bumps `DB_SCHEMA_VERSION` and adds one `if version < N`
//! step to `migrate`. The steps are cumulative and run in one transaction;
//! keep them additive where possible (`ALTER TABLE … ADD COLUMN`, guarded by
//! `pragma_table_info`). There is no downgrade: a database newer than the
//! binary is refused, and read-only openers refuse an older one until the
//! daemon has migrated it.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use crate::attachments::AttachmentMeta;
use crate::config::History as HistoryConfig;
pub use crate::protocol::{
    DraftAction, PendingQuestion, RecentThreadSummary, StatusNote, StatusNoteKind, WidgetSpec,
};
use crate::protocol::{FailReason, InputSource, TakenAs};
use crate::widget::{CardChange, CardState};

pub const DB_FILE: &str = "history.db";
pub const SPEAK_STATE_FILE: &str = "speak_enabled";
pub const DB_SCHEMA_VERSION: i32 = 15;

const LAST_ANSWER_VERSION: u32 = 1;
const PRUNE_EVERY_TURNS: u64 = 100;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn default_last_answer_version() -> u32 {
    LAST_ANSWER_VERSION
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

/// Execution lane recorded for each turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    Thread,
    Automated,
    Caller,
    Restricted,
}

impl Lane {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Thread => "thread",
            Self::Automated => "automated",
            Self::Caller => "caller",
            Self::Restricted => "restricted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "thread" => Some(Self::Thread),
            "automated" => Some(Self::Automated),
            "caller" => Some(Self::Caller),
            "restricted" => Some(Self::Restricted),
            _ => None,
        }
    }
}

impl fmt::Display for Lane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle state of a persisted turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TurnStatus {
    Queued,
    Running,
    NeedsAttention,
    Completed,
    Suppressed,
    Failed,
    Cancelled,
}

impl TurnStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::NeedsAttention => "needs_attention",
            Self::Completed => "completed",
            Self::Suppressed => "suppressed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(Self::Queued),
            "running" => Some(Self::Running),
            "needs_attention" => Some(Self::NeedsAttention),
            "completed" => Some(Self::Completed),
            "suppressed" => Some(Self::Suppressed),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::NeedsAttention)
    }
}

impl fmt::Display for TurnStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Origin recorded on each turn so `hey-computer distill` skips automated
/// scheduled, pre-collector, and self-distillation runs.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TurnOrigin {
    #[default]
    Cli,
    Voice,
    Typed,
    Schedule,
    ScheduleScript,
    Distill,
}

impl TurnOrigin {
    pub fn from_input_source(source: InputSource) -> Self {
        match source {
            InputSource::Cli => Self::Cli,
            InputSource::Voice => Self::Voice,
            InputSource::Typed => Self::Typed,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Voice => "voice",
            Self::Typed => "typed",
            Self::Schedule => "schedule",
            Self::ScheduleScript => "schedule_script",
            Self::Distill => "distill",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "voice" => Self::Voice,
            "typed" => Self::Typed,
            "schedule" => Self::Schedule,
            "schedule_script" => Self::ScheduleScript,
            "distill" => Self::Distill,
            _ => Self::Cli,
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::Cli
    }

    pub fn is_distillable(self) -> bool {
        matches!(self, Self::Cli | Self::Voice | Self::Typed)
    }
}

/// One persisted turn row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TurnRecord {
    pub id: u64,
    pub lane: Lane,
    pub status: TurnStatus,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub conversation_id: u64,
    pub created_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<i64>,
    pub request: String,
    pub answer: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppressed_token: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<WidgetSpec>,
    #[serde(default, skip_serializing_if = "TurnOrigin::is_default")]
    pub origin: TurnOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<u64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub status_notes: Vec<StatusNote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_question: Option<PendingQuestion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_icons: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub thread_hop: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_location: Option<String>,
    /// The control of a card that started this turn, such as `plan.confirm`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by_action: Option<String>,
    /// Whether a person asked for this turn there and then. It decides what
    /// the buttons of its cards may do (`widget::Ctx::automated`), and is no
    /// more than a guess about a turn from before schema v14, which is why
    /// none of those has it. It stays here: a record that came over the wire
    /// says no.
    #[serde(skip)]
    pub asked_by_person: bool,
    /// The states of the cards by their ids, for every card that has another
    /// one than the first. Also only here: a client gets the state in the
    /// card.
    #[serde(skip)]
    pub widget_states: BTreeMap<String, CardState>,
}

/// The most recent successful answer, returned by `load_last`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct LastAnswer {
    #[serde(default = "default_last_answer_version")]
    pub version: u32,
    pub id: u64,
    pub timestamp: u64,
    /// The raw request text that produced this answer.
    pub request: String,
    /// The raw, trimmed answer text (not HTML-disarmed).
    pub text: String,
    /// Commands refused by the deny list during this turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied: Vec<String>,
    /// Metadata for files or images attached to the request (never raw bytes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentMeta>,
    /// Structured `mcp-ui` widgets captured during this turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<WidgetSpec>,
    /// Conversation thread root ID when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<u64>,
    /// Profile name used for this turn.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
}

/// What is stored as the answer of a message that turn `by` took in while it
/// ran. The message has an id and a row of its own, and the client that sent
/// it got that id with everything `by` said ([`TurnRecord::taken_by`]).
pub fn answer_of_taken(how: TakenAs, by: u64) -> String {
    let words = match how {
        TakenAs::Absorbed => "addressed in",
        TakenAs::Answer => "answered runtime question on active",
    };
    format!("({words} turn #{by})")
}

/// Of an answer, what [`TurnRecord::taken_by`] says.
pub fn taken_by(answer: &str) -> Option<u64> {
    let by = answer.strip_suffix(')')?.rsplit_once('#')?.1.parse().ok()?;
    [TakenAs::Absorbed, TakenAs::Answer]
        .into_iter()
        .any(|how| answer == answer_of_taken(how, by))
        .then_some(by)
}

impl TurnRecord {
    /// The turn that took this message in, which has the answer and the cards.
    /// An agent could write the same words, so this may lead to what the
    /// reader of this turn may read anyway, and to nothing else.
    pub fn taken_by(&self) -> Option<u64> {
        taken_by(&self.answer)
    }

    /// Makes the trees of the cards (`WidgetSpec::view`), for a record that
    /// this process has read from the database and gives to a client. One that
    /// came over the wire has them already, and not what they are made from.
    pub fn fill_views(&mut self) {
        for widget in &mut self.widgets {
            widget.fill_view(crate::widget::Ctx {
                state: self
                    .widget_states
                    .get(&widget.id)
                    .copied()
                    .unwrap_or_default(),
                automated: !self.asked_by_person,
                enacts_plan: crate::widget::enacts_plan(self.started_by_action.as_deref()),
            });
        }
    }

    /// Takes the trees out, for output that no host draws.
    pub fn drop_views(&mut self) {
        drop_views(&mut self.widgets);
    }
}

pub fn drop_views(widgets: &mut [WidgetSpec]) {
    for widget in widgets {
        widget.view = None;
        widget.rev = None;
    }
}

/// What `widgets_json` holds: the cards as Computer gave them, never a tree.
fn widgets_to_store(mut widgets: Vec<WidgetSpec>) -> serde_json::Result<String> {
    drop_views(&mut widgets);
    serde_json::to_string(&widgets)
}

impl From<TurnRecord> for LastAnswer {
    fn from(turn: TurnRecord) -> Self {
        let ts_ms = turn.finished_at_ms.unwrap_or(turn.created_at_ms).max(0) as u64;
        Self {
            version: LAST_ANSWER_VERSION,
            id: turn.id,
            timestamp: ts_ms / 1000,
            request: turn.request,
            text: turn.answer,
            denied: turn.denied,
            attachments: turn.attachments,
            widgets: turn.widgets,
            conversation_id: Some(turn.conversation_id),
            profile: turn.profile,
        }
    }
}

/// Current Unix epoch time in seconds.
pub fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Current Unix epoch time in milliseconds.
pub fn unix_timestamp_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Fields needed to create a new persisted turn row when accepted by the daemon.
#[derive(Debug, Clone)]
pub struct NewTurn {
    pub id: u64,
    pub lane: Lane,
    pub status: TurnStatus,
    pub profile: String,
    pub conversation_id: u64,
    pub created_at_ms: i64,
    pub request: String,
    pub attachments: Vec<AttachmentMeta>,
    pub origin: TurnOrigin,
    pub schedule_id: Option<u64>,
    pub hidden: bool,
    pub caller: Option<String>,
    pub project_slug: Option<String>,
    pub thread_hop: u8,
    pub origin_device_id: Option<String>,
    pub origin_host: Option<String>,
    pub origin_platform: Option<String>,
    pub origin_location: Option<String>,
    pub started_by_action: Option<String>,
    pub asked_by_person: bool,
}

/// One use of a control of a card, by the `action_id` that the client gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetActionRecord {
    /// Hash of what was asked for, to tell a repeat from a reused id.
    pub fingerprint: String,
    pub created_at_ms: i64,
    /// Whether it is known to have been carried out.
    pub done: bool,
    pub started_turn: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettledAction {
    Done {
        started_turn: Option<u64>,
    },
    /// Nothing was done, so the same request may come again.
    NotDone,
}

enum StoreCmd {
    CreateTurn(NewTurn),
    MarkRunning {
        id: u64,
        lane: Lane,
        session_id: String,
        conversation_id: u64,
        profile: String,
        started_at_ms: i64,
    },
    ClearAskedByPerson {
        id: u64,
    },
    RehomeTurn {
        id: u64,
        target_conversation_id: u64,
        inherited_project_slug: Option<String>,
        reply: oneshot::Sender<Result<()>>,
    },
    AppendStatusNote {
        id: u64,
        note: StatusNote,
    },
    SetWidgetState {
        id: u64,
        widget_id: String,
        state: CardState,
        reply: oneshot::Sender<Result<()>>,
    },
    ChangeWidget {
        id: u64,
        widget_id: String,
        change: CardChange,
    },
    ClaimWidgetAction {
        action_id: String,
        fingerprint: String,
        now_ms: i64,
        reply: oneshot::Sender<Result<Option<WidgetActionRecord>>>,
    },
    SettleWidgetAction {
        action_id: String,
        settled: SettledAction,
        reply: oneshot::Sender<Result<()>>,
    },
    SetPendingQuestion {
        id: u64,
        question: PendingQuestion,
    },
    ResolvePendingQuestion {
        id: u64,
        answer: String,
        answered_at_ms: i64,
    },
    ClearPendingQuestion {
        id: u64,
    },
    FinishCompleted {
        id: u64,
        answer: String,
        denied: Vec<String>,
        widgets: Vec<WidgetSpec>,
        tool_icons: Vec<String>,
        status_notes: Option<Vec<StatusNote>>,
        finished_at_ms: i64,
    },
    FinishSuppressed {
        id: u64,
        token: String,
        finished_at_ms: i64,
    },
    FinishFailed {
        id: u64,
        reason: String,
        message: String,
        finished_at_ms: i64,
    },
    FinishCancelled {
        id: u64,
        reason: String,
        message: String,
        finished_at_ms: i64,
    },
    CreateDraftCheckpoint {
        spec: NewDraftCheckpoint,
        reply: oneshot::Sender<Result<DraftCheckpoint>>,
    },
    ClaimDraftCheckpoint {
        token_or_id: String,
        action: DraftAction,
        now_ms: i64,
        reply: oneshot::Sender<Result<CheckpointClaim>>,
    },
    DismissDraftsForChat {
        channel: String,
        chat_target: String,
        now_ms: i64,
        reply: oneshot::Sender<Result<usize>>,
    },
    ListDraftCheckpoints {
        include_all: bool,
        limit: usize,
        reply: oneshot::Sender<Result<Vec<DraftCheckpoint>>>,
    },
    GetDraftCheckpoint {
        token_or_id: String,
        reply: oneshot::Sender<Result<Option<DraftCheckpoint>>>,
    },
    TagConversationProject {
        root_conv_id: u64,
        project_slug: Option<String>,
        reply: oneshot::Sender<Result<usize>>,
    },
    MarkSeen {
        id: u64,
        reply: oneshot::Sender<Result<usize>>,
    },
    UpsertCodingSession {
        record: CodingSessionRecord,
        reply: oneshot::Sender<Result<()>>,
    },
    UpdateCodingSessionState {
        id: String,
        update: CodingSessionStateUpdate,
        reply: oneshot::Sender<Result<bool>>,
    },
    DeleteCodingSession {
        id: String,
        reply: oneshot::Sender<Result<bool>>,
    },
    UpsertDevice {
        device: NewDevice,
        reply: oneshot::Sender<Result<DeviceRecord>>,
    },
    UpdateDevicePresence {
        id: String,
        online: bool,
        locked: bool,
        location_tag: String,
        last_seen_at: i64,
        reply: oneshot::Sender<Result<bool>>,
    },
    RevokeDevice {
        id: String,
        revoked_at: i64,
        reply: oneshot::Sender<Result<bool>>,
    },
    DeleteDevice {
        id: String,
        reply: oneshot::Sender<Result<bool>>,
    },
    RenewDeviceCert {
        id: String,
        cert_serial: String,
        cert_fingerprint: String,
        reply: oneshot::Sender<Result<bool>>,
    },
    CreateEnrollmentToken {
        token: NewEnrollmentToken,
        reply: oneshot::Sender<Result<EnrollmentTokenRecord>>,
    },
    ClaimEnrollmentToken {
        token_hash: String,
        device_id: String,
        now_ms: i64,
        reply: oneshot::Sender<Result<Option<EnrollmentTokenRecord>>>,
    },
    AppendAuditEvent {
        event: NewAuditEvent,
        reply: oneshot::Sender<Result<AuditEvent>>,
    },
    SaveWebAuthnCredential {
        cred: WebAuthnCredentialRecord,
        reply: oneshot::Sender<Result<()>>,
    },
    CreateWebSession {
        session: WebSessionRecord,
        reply: oneshot::Sender<Result<()>>,
    },
    BumpWebSessionStepUp {
        session_hash: String,
        step_up_until: i64,
        reply: oneshot::Sender<Result<bool>>,
    },
    RevokeWebSession {
        session_hash: String,
        revoked_at: i64,
        reply: oneshot::Sender<Result<bool>>,
    },
    Flush(oneshot::Sender<()>),
    Shutdown,
}

/// Cloneable handle to the daemon's single-writer `hc-store` actor thread.
///
/// Using one dedicated writer thread guarantees strict lifecycle write order
/// (`create_turn` -> `mark_running` -> `finish_*`) and keeps Tokio worker
/// threads free of SQLite I/O and WAL checkpoints.
#[derive(Clone)]
pub struct Store {
    tx: mpsc::UnboundedSender<StoreCmd>,
    thread: Arc<Mutex<Option<std::thread::JoinHandle<()>>>>,
}

impl Store {
    /// Open or create `<state_dir>/history.db`, apply schema migrations,
    /// recover interrupted turns, reconcile orphaned coding sessions, prune old
    /// history, and start the writer actor. Returns `(Store, initial_last_id)`.
    pub fn open(state_dir: &Path, history: &HistoryConfig) -> Result<(Self, u64)> {
        let mut conn = open_writer_connection(state_dir)?;
        migrate(&mut conn)?;
        migrate_legacy_meta_speak_state(&conn, state_dir);
        let now_ms = unix_timestamp_ms();
        let recovered = recover_interrupted(&mut conn, now_ms)?;
        if recovered > 0 {
            tracing::info!("recovered {recovered} interrupted turn(s) from previous daemon run");
        }
        let reconciled_coding = reconcile_orphaned_coding_sessions_conn(&conn, now_ms)?;
        if reconciled_coding > 0 {
            tracing::info!(
                "reconciled {reconciled_coding} orphaned coding session(s) from previous daemon run"
            );
        }
        let pruned = prune_connection(&conn, history, now_ms)?;
        if pruned > 0 {
            tracing::info!("pruned {pruned} old history row(s)");
        }
        if let Err(e) = maintain_connection(&conn) {
            tracing::warn!("history database maintenance on startup failed: {e:#}");
        }
        tighten_db_permissions(state_dir);
        let initial_last_id = read_last_id(&conn)?;

        let (tx, mut rx) = mpsc::unbounded_channel::<StoreCmd>();
        let history = history.clone();
        let state_dir_owned = state_dir.to_path_buf();
        let handle = std::thread::Builder::new()
            .name("hc-store".to_string())
            .spawn(move || {
                let mut turns_since_prune: u64 = 0;
                let maybe_prune = |conn: &Connection, count: &mut u64| {
                    *count += 1;
                    if *count >= PRUNE_EVERY_TURNS {
                        *count = 0;
                        match prune_connection(conn, &history, unix_timestamp_ms()) {
                            Ok(n) if n > 0 => {
                                tracing::info!("pruned {n} old history row(s)");
                            }
                            Ok(_) => {}
                            Err(e) => tracing::warn!("history prune failed: {e:#}"),
                        }
                        if let Err(e) = maintain_connection(conn) {
                            tracing::warn!("history maintenance failed: {e:#}");
                        }
                    }
                };
                while let Some(cmd) = rx.blocking_recv() {
                    match cmd {
                        StoreCmd::CreateTurn(turn) => {
                            if let Err(e) = insert_turn(&conn, &turn) {
                                tracing::warn!("cannot record turn {}: {e:#}", turn.id);
                            }
                        }
                        StoreCmd::MarkRunning {
                            id,
                            lane,
                            session_id,
                            conversation_id,
                            profile,
                            started_at_ms,
                        } => {
                            if let Err(e) = conn.execute(
                                "UPDATE turns
                                 SET lane = ?2,
                                     status = 'running',
                                     session_id = ?3,
                                     conversation_id = ?4,
                                     profile = ?5,
                                     pending_question_json = NULL,
                                     started_at = COALESCE(started_at, ?6)
                                 WHERE id = ?1",
                                params![
                                    id as i64,
                                    lane.as_str(),
                                    session_id,
                                    conversation_id as i64,
                                    profile,
                                    started_at_ms
                                ],
                            ) {
                                tracing::warn!("cannot mark turn {id} running: {e}");
                            }
                        }
                        StoreCmd::ClearAskedByPerson { id } => {
                            if let Err(e) = conn.execute(
                                "UPDATE turns SET asked_by_person = 0 WHERE id = ?1",
                                params![id as i64],
                            ) {
                                tracing::warn!(
                                    "cannot store that turn {id} is not a person's: {e}"
                                );
                            }
                        }
                        StoreCmd::RehomeTurn {
                            id,
                            target_conversation_id,
                            inherited_project_slug,
                            reply,
                        } => {
                            let res = conn
                                .execute(
                                    "UPDATE turns
                                     SET conversation_id = ?2,
                                         project_slug = COALESCE(project_slug, ?3)
                                     WHERE id = ?1",
                                    params![
                                        id as i64,
                                        target_conversation_id as i64,
                                        inherited_project_slug
                                    ],
                                )
                                .map(|_| ())
                                .map_err(anyhow::Error::from);
                            if let Err(ref e) = res {
                                tracing::warn!(
                                    "cannot rehome turn {id} to conversation {target_conversation_id}: {e}"
                                );
                            }
                            let _ = reply.send(res);
                        }
                        StoreCmd::AppendStatusNote { id, note } => {
                            if let Err(e) = append_status_note_conn(&conn, id as i64, &note) {
                                tracing::warn!("cannot append status note to turn {id}: {e:#}");
                            }
                        }
                        StoreCmd::SetWidgetState {
                            id,
                            widget_id,
                            state,
                            reply,
                        } => {
                            let _ = reply.send(set_widget_state_conn(
                                &conn, id, &widget_id, state,
                            ));
                        }
                        StoreCmd::ChangeWidget {
                            id,
                            widget_id,
                            change,
                        } => {
                            if let Err(e) = change_widget_conn(&conn, id, &widget_id, &change) {
                                tracing::warn!("cannot update a card of turn {id}: {e:#}");
                            }
                        }
                        StoreCmd::ClaimWidgetAction {
                            action_id,
                            fingerprint,
                            now_ms,
                            reply,
                        } => {
                            let _ = reply.send(claim_widget_action_conn(
                                &conn,
                                &action_id,
                                &fingerprint,
                                now_ms,
                            ));
                        }
                        StoreCmd::SettleWidgetAction {
                            action_id,
                            settled,
                            reply,
                        } => {
                            let _ = reply
                                .send(settle_widget_action_conn(&conn, &action_id, settled));
                        }
                        StoreCmd::SetPendingQuestion { id, question } => {
                            let question_json = serde_json::to_string(&question)
                                .unwrap_or_else(|_| "{}".to_string());
                            if let Err(e) = conn.execute(
                                "UPDATE turns
                                 SET status = 'needs_attention',
                                     pending_question_json = ?2
                                 WHERE id = ?1",
                                params![id as i64, question_json],
                            ) {
                                tracing::warn!(
                                    "cannot set pending question on turn {id}: {e}"
                                );
                            }
                        }
                        StoreCmd::ResolvePendingQuestion {
                            id,
                            answer,
                            answered_at_ms,
                        } => {
                            if let Err(e) = resolve_pending_question_conn(
                                &conn,
                                id as i64,
                                answer,
                                answered_at_ms,
                            ) {
                                tracing::warn!(
                                    "cannot resolve pending question on turn {id}: {e:#}"
                                );
                            }
                        }
                        StoreCmd::ClearPendingQuestion { id } => {
                            if let Err(e) = clear_pending_question_conn(&conn, id as i64) {
                                tracing::warn!(
                                    "cannot clear pending question on turn {id}: {e:#}"
                                );
                            }
                        }
                        StoreCmd::FinishCompleted {
                            id,
                            answer,
                            denied,
                            widgets,
                            tool_icons,
                            status_notes,
                            finished_at_ms,
                        } => {
                            let denied_json =
                                serde_json::to_string(&denied).unwrap_or_else(|_| "[]".to_string());
                            let widgets_json = widgets_to_store(widgets)
                                .unwrap_or_else(|_| "[]".to_string());
                            let tool_icons_json = serde_json::to_string(&tool_icons)
                                .unwrap_or_else(|_| "[]".to_string());
                            let status_notes_json = status_notes.map(|notes| {
                                serde_json::to_string(&notes).unwrap_or_else(|_| "[]".to_string())
                            });
                            // A message that another turn took in has nothing
                            // of its own to be seen.
                            let to_see = taken_by(&answer).is_none()
                                && (!answer.trim().is_empty() || widgets_json != "[]");
                            if let Err(e) = conn.execute(
                                "UPDATE turns
                                 SET status = 'completed',
                                     answer = ?2,
                                     denied_json = ?3,
                                     widgets_json = ?4,
                                     tool_icons_json = ?5,
                                     status_notes_json = COALESCE(?6, status_notes_json),
                                     pending_question_json = NULL,
                                     finished_at = ?7,
                                     unseen = ?8 AND hidden = 0
                                              AND lane IN ('thread', 'automated')
                                              AND origin != 'distill'
                                 WHERE id = ?1",
                                params![
                                    id as i64,
                                    answer,
                                    denied_json,
                                    widgets_json,
                                    tool_icons_json,
                                    status_notes_json,
                                    finished_at_ms,
                                    to_see
                                ],
                            ) {
                                tracing::warn!("cannot finish turn {id}: {e}");
                            } else {
                                if let Err(e) = see_older_runs_conn(&conn, id) {
                                    tracing::warn!("{e:#}");
                                }
                                maybe_prune(&conn, &mut turns_since_prune);
                            }
                        }
                        StoreCmd::FinishSuppressed {
                            id,
                            token,
                            finished_at_ms,
                        } => {
                            if let Err(e) = conn.execute(
                                "UPDATE turns
                                 SET status = 'suppressed',
                                     suppressed_token = ?2,
                                     pending_question_json = NULL,
                                     finished_at = ?3
                                 WHERE id = ?1",
                                params![id as i64, token, finished_at_ms],
                            ) {
                                tracing::warn!("cannot mark turn {id} suppressed: {e}");
                            } else {
                                maybe_prune(&conn, &mut turns_since_prune);
                            }
                        }
                        StoreCmd::FinishFailed {
                            id,
                            reason,
                            message,
                            finished_at_ms,
                        } => {
                            if let Err(e) = clear_pending_question_to_note(&conn, id as i64) {
                                tracing::warn!(
                                    "cannot archive pending question on failed turn {id}: {e:#}"
                                );
                            }
                            if let Err(e) = conn.execute(
                                "UPDATE turns
                                 SET status = 'failed',
                                     fail_reason = ?2,
                                     error_message = ?3,
                                     pending_question_json = NULL,
                                     finished_at = ?4
                                 WHERE id = ?1",
                                params![id as i64, reason, message, finished_at_ms],
                            ) {
                                tracing::warn!("cannot mark turn {id} failed: {e}");
                            } else {
                                maybe_prune(&conn, &mut turns_since_prune);
                            }
                        }
                        StoreCmd::FinishCancelled {
                            id,
                            reason,
                            message,
                            finished_at_ms,
                        } => {
                            if let Err(e) = clear_pending_question_to_note(&conn, id as i64) {
                                tracing::warn!(
                                    "cannot archive pending question on cancelled turn {id}: {e:#}"
                                );
                            }
                            if let Err(e) = conn.execute(
                                "UPDATE turns
                                 SET status = 'cancelled',
                                     fail_reason = ?2,
                                     error_message = ?3,
                                     pending_question_json = NULL,
                                     finished_at = ?4
                                 WHERE id = ?1",
                                params![id as i64, reason, message, finished_at_ms],
                            ) {
                                tracing::warn!("cannot mark turn {id} cancelled: {e}");
                            } else {
                                maybe_prune(&conn, &mut turns_since_prune);
                            }
                        }
                        StoreCmd::CreateDraftCheckpoint { spec, reply } => {
                            let res = insert_draft_checkpoint(&conn, &spec);
                            let _ = reply.send(res);
                        }
                        StoreCmd::ClaimDraftCheckpoint {
                            token_or_id,
                            action,
                            now_ms,
                            reply,
                        } => {
                            let res = claim_draft_checkpoint_conn(
                                &mut conn,
                                &token_or_id,
                                action,
                                now_ms,
                            );
                            let _ = reply.send(res);
                        }
                        StoreCmd::DismissDraftsForChat {
                            channel,
                            chat_target,
                            now_ms,
                            reply,
                        } => {
                            let res = dismiss_drafts_for_chat_conn(
                                &conn,
                                &channel,
                                &chat_target,
                                now_ms,
                            );
                            let _ = reply.send(res);
                        }
                        StoreCmd::ListDraftCheckpoints {
                            include_all,
                            limit,
                            reply,
                        } => {
                            let _ =
                                reply.send(list_draft_checkpoints_conn(&conn, include_all, limit));
                        }
                        StoreCmd::GetDraftCheckpoint { token_or_id, reply } => {
                            let _ = reply.send(lookup_draft_checkpoint(&conn, &token_or_id));
                        }
                        StoreCmd::TagConversationProject {
                            root_conv_id,
                            project_slug,
                            reply,
                        } => {
                            let res = tag_conversation_project_conn(
                                &conn,
                                root_conv_id,
                                project_slug.as_deref(),
                            );
                            let _ = reply.send(res);
                        }
                        StoreCmd::MarkSeen { id, reply } => {
                            let _ = reply.send(mark_seen_conn(&conn, id));
                        }
                        StoreCmd::UpsertCodingSession { record, reply } => {
                            let res = upsert_coding_session_conn(&conn, &record);
                            let _ = reply.send(res);
                        }
                        StoreCmd::UpdateCodingSessionState { id, update, reply } => {
                            let res = update_coding_session_state_conn(&conn, &id, &update);
                            let _ = reply.send(res);
                        }
                        StoreCmd::DeleteCodingSession { id, reply } => {
                            let res = delete_coding_session_conn(&conn, &id);
                            let _ = reply.send(res);
                        }
                        StoreCmd::UpsertDevice { device, reply } => {
                            let res = upsert_device_conn(&conn, &device);
                            let _ = reply.send(res);
                        }
                        StoreCmd::UpdateDevicePresence {
                            id,
                            online,
                            locked,
                            location_tag,
                            last_seen_at,
                            reply,
                        } => {
                            let res = update_device_presence_conn(
                                &conn,
                                &id,
                                online,
                                locked,
                                &location_tag,
                                last_seen_at,
                            );
                            let _ = reply.send(res);
                        }
                        StoreCmd::RevokeDevice {
                            id,
                            revoked_at,
                            reply,
                        } => {
                            let res = revoke_device_conn(&conn, &id, revoked_at);
                            let _ = reply.send(res);
                        }
                        StoreCmd::DeleteDevice { id, reply } => {
                            let _ = reply.send(delete_device_conn(&conn, &id));
                        }
                        StoreCmd::RenewDeviceCert {
                            id,
                            cert_serial,
                            cert_fingerprint,
                            reply,
                        } => {
                            let _ = reply.send(renew_device_cert_conn(
                                &conn,
                                &id,
                                &cert_serial,
                                &cert_fingerprint,
                            ));
                        }
                        StoreCmd::CreateEnrollmentToken { token, reply } => {
                            let _ = reply.send(create_enrollment_token_conn(&conn, &token));
                        }
                        StoreCmd::ClaimEnrollmentToken {
                            token_hash,
                            device_id,
                            now_ms,
                            reply,
                        } => {
                            let _ = reply.send(claim_enrollment_token_conn(
                                &mut conn,
                                &token_hash,
                                &device_id,
                                now_ms,
                            ));
                        }
                        StoreCmd::AppendAuditEvent { event, reply } => {
                            let res = append_audit_event_conn(&conn, &event);
                            let _ = reply.send(res);
                        }
                        StoreCmd::SaveWebAuthnCredential { cred, reply } => {
                            let _ = reply.send(save_webauthn_credential_conn(&conn, &cred));
                        }
                        StoreCmd::CreateWebSession { session, reply } => {
                            let _ = reply.send(create_web_session_conn(&conn, &session));
                        }
                        StoreCmd::BumpWebSessionStepUp {
                            session_hash,
                            step_up_until,
                            reply,
                        } => {
                            let _ = reply.send(bump_web_session_step_up_conn(
                                &conn,
                                &session_hash,
                                step_up_until,
                            ));
                        }
                        StoreCmd::RevokeWebSession {
                            session_hash,
                            revoked_at,
                            reply,
                        } => {
                            let _ = reply.send(revoke_web_session_conn(
                                &conn,
                                &session_hash,
                                revoked_at,
                            ));
                        }
                        StoreCmd::Flush(ack) => {
                            let _ = ack.send(());
                        }
                        StoreCmd::Shutdown => break,
                    }
                }
                if let Err(e) = maintain_connection(&conn) {
                    tracing::warn!("history maintenance on shutdown failed: {e:#}");
                }
                let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
                tighten_db_permissions(&state_dir_owned);
            })
            .context("spawning hc-store thread")?;

        Ok((
            Self {
                tx,
                thread: Arc::new(Mutex::new(Some(handle))),
            },
            initial_last_id,
        ))
    }

    pub fn create_turn(&self, turn: NewTurn) {
        let _ = self.tx.send(StoreCmd::CreateTurn(turn));
    }

    pub fn mark_running(
        &self,
        id: u64,
        lane: Lane,
        session_id: String,
        conversation_id: u64,
        profile: String,
        started_at_ms: i64,
    ) {
        let _ = self.tx.send(StoreCmd::MarkRunning {
            id,
            lane,
            session_id,
            conversation_id,
            profile,
            started_at_ms,
        });
    }

    /// Something that no person sent has become part of turn `id`. Nothing
    /// makes a turn one that a person asked for.
    pub fn clear_asked_by_person(&self, id: u64) {
        let _ = self.tx.send(StoreCmd::ClearAskedByPerson { id });
    }

    /// Re-home turn `id` onto `target_conversation_id` and wait for SQLite
    /// commit.
    pub async fn rehome_turn_wait(
        &self,
        id: u64,
        target_conversation_id: u64,
        inherited_project_slug: Option<String>,
    ) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::RehomeTurn {
                id,
                target_conversation_id,
                inherited_project_slug,
                reply: tx,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Append a status/narration/question entry to turn `id`'s `status_notes_json`.
    pub fn append_status_note(&self, id: u64, note: StatusNote) {
        let _ = self.tx.send(StoreCmd::AppendStatusNote { id, note });
    }

    /// Pause turn `id` in `needs_attention` waiting for `question` to be answered.
    pub fn set_pending_question(&self, id: u64, question: PendingQuestion) {
        let _ = self.tx.send(StoreCmd::SetPendingQuestion { id, question });
    }

    /// Resolve an active `needs_attention` runtime question on turn `id`,
    /// recording the Q&A in `status_notes_json` and returning the turn to `running`.
    pub fn resolve_pending_question(&self, id: u64, answer: String, answered_at_ms: i64) {
        let _ = self.tx.send(StoreCmd::ResolvePendingQuestion {
            id,
            answer,
            answered_at_ms,
        });
    }

    /// Clear an unanswered `needs_attention` runtime question on turn `id`
    /// (for example after an MCP caller disconnect or timeout), archiving the
    /// question note and returning any `needs_attention` row to `running`.
    pub fn clear_pending_question(&self, id: u64) {
        let _ = self.tx.send(StoreCmd::ClearPendingQuestion { id });
    }

    pub fn finish_completed(
        &self,
        id: u64,
        answer: String,
        denied: Vec<String>,
        finished_at_ms: i64,
    ) {
        self.finish_completed_with_widgets(id, answer, denied, Vec::new(), finished_at_ms);
    }

    pub fn finish_completed_with_widgets(
        &self,
        id: u64,
        answer: String,
        denied: Vec<String>,
        widgets: Vec<WidgetSpec>,
        finished_at_ms: i64,
    ) {
        self.finish_completed_with_details(
            id,
            answer,
            denied,
            widgets,
            Vec::new(),
            None,
            finished_at_ms,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn finish_completed_with_details(
        &self,
        id: u64,
        answer: String,
        denied: Vec<String>,
        widgets: Vec<WidgetSpec>,
        tool_icons: Vec<String>,
        status_notes: Option<Vec<StatusNote>>,
        finished_at_ms: i64,
    ) {
        let _ = self.tx.send(StoreCmd::FinishCompleted {
            id,
            answer,
            denied,
            widgets,
            tool_icons,
            status_notes,
            finished_at_ms,
        });
    }

    pub fn finish_suppressed(&self, id: u64, token: String, finished_at_ms: i64) {
        let _ = self.tx.send(StoreCmd::FinishSuppressed {
            id,
            token,
            finished_at_ms,
        });
    }

    pub fn finish_failed(&self, id: u64, reason: FailReason, message: String, finished_at_ms: i64) {
        let _ = self.tx.send(StoreCmd::FinishFailed {
            id,
            reason: fail_reason_str(reason).to_string(),
            message,
            finished_at_ms,
        });
    }

    pub fn finish_cancelled(
        &self,
        id: u64,
        reason: FailReason,
        message: String,
        finished_at_ms: i64,
    ) {
        let _ = self.tx.send(StoreCmd::FinishCancelled {
            id,
            reason: fail_reason_str(reason).to_string(),
            message,
            finished_at_ms,
        });
    }

    /// Persist a new stateless notification draft checkpoint with a fresh
    /// 128-bit single-use token (`hc_d_<32hex>`).
    pub async fn create_draft_checkpoint(
        &self,
        spec: NewDraftCheckpoint,
    ) -> Result<DraftCheckpoint> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::CreateDraftCheckpoint { spec, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Atomically claim a draft checkpoint by token or numeric ID (`#12` / `12`)
    /// inside an `IMMEDIATE` transaction.
    pub async fn claim_draft_checkpoint(
        &self,
        token_or_id: String,
        action: DraftAction,
        now_ms: i64,
    ) -> Result<CheckpointClaim> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::ClaimDraftCheckpoint {
                token_or_id,
                action,
                now_ms,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Dismiss all pending draft checkpoints for `(channel, chat_target)` (for
    /// example when the user answers directly on their phone).
    pub async fn dismiss_drafts_for_chat(
        &self,
        channel: String,
        chat_target: String,
        now_ms: i64,
    ) -> Result<usize> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::DismissDraftsForChat {
                channel,
                chat_target,
                now_ms,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// List draft checkpoints (pending only unless `include_all` is true), newest first.
    pub async fn list_draft_checkpoints(
        &self,
        include_all: bool,
        limit: usize,
    ) -> Result<Vec<DraftCheckpoint>> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::ListDraftCheckpoints {
                include_all,
                limit,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Look up one draft checkpoint by token or numeric ID (`#12` / `12`).
    pub async fn get_draft_checkpoint(
        &self,
        token_or_id: String,
    ) -> Result<Option<DraftCheckpoint>> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::GetDraftCheckpoint { token_or_id, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Atomically tag (or clear) `project_slug` across every turn belonging to
    /// conversation `root_conv_id` (`WHERE id = ?1 OR conversation_id = ?1`).
    pub async fn tag_conversation_project(
        &self,
        root_conv_id: u64,
        project_slug: Option<String>,
    ) -> Result<usize> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::TagConversationProject {
                root_conv_id,
                project_slug,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Somebody has turn `id` on the screen, and with it all that its
    /// conversation said until then. An answer that came later stays unseen,
    /// so a call that is late takes no mark away that it should not. Kept here
    /// and not on a device, because one that was opened anywhere was seen.
    /// Returns how many answers that were unseen are not any more.
    pub async fn mark_seen(&self, id: u64) -> Result<usize> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::MarkSeen { id, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Remember the state of one card of a turn. It does not depend on
    /// whether the turn has ended, and later changes of the turn or of the
    /// card's data leave it.
    pub async fn set_widget_state(
        &self,
        id: u64,
        widget_id: String,
        state: CardState,
    ) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::SetWidgetState {
                id,
                widget_id,
                state,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Write on a stored card what an action has left there. The writes that
    /// are queued before it are done first, and [`Store::flush`] waits for it.
    pub fn change_widget(&self, id: u64, widget_id: String, change: CardChange) {
        let _ = self.tx.send(StoreCmd::ChangeWidget {
            id,
            widget_id,
            change,
        });
    }

    /// Take `action_id` for one use of a control. If it was taken before,
    /// nothing changes, and what is known of that use comes back.
    pub async fn claim_widget_action(
        &self,
        action_id: String,
        fingerprint: String,
    ) -> Result<Option<WidgetActionRecord>> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::ClaimWidgetAction {
                action_id,
                fingerprint,
                now_ms: unix_timestamp_ms(),
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Say what became of a claimed action.
    pub async fn settle_widget_action(
        &self,
        action_id: String,
        settled: SettledAction,
    ) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::SettleWidgetAction {
                action_id,
                settled,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Insert or replace an orchestrated coding-CLI session row.
    pub async fn upsert_coding_session(&self, record: CodingSessionRecord) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::UpsertCodingSession { record, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Apply a partial state update to an existing orchestrated coding-CLI
    /// session row. Returns `Ok(true)` if a row was updated.
    pub async fn update_coding_session_state(
        &self,
        id: String,
        update: CodingSessionStateUpdate,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::UpdateCodingSessionState { id, update, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Delete an orchestrated coding-CLI session row by ID. Returns `Ok(true)`
    /// if a row was deleted.
    pub async fn delete_coding_session(&self, id: String) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::DeleteCodingSession { id, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    pub async fn upsert_device(&self, device: NewDevice) -> Result<DeviceRecord> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::UpsertDevice { device, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    pub async fn update_device_presence(
        &self,
        id: String,
        online: bool,
        locked: bool,
        location_tag: String,
        last_seen_at: i64,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::UpdateDevicePresence {
                id,
                online,
                locked,
                location_tag,
                last_seen_at,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    pub async fn revoke_device(&self, id: String, revoked_at: i64) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::RevokeDevice {
                id,
                revoked_at,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Delete a revoked device, which frees its name. Returns `false`, and
    /// changes nothing, for an unknown device or one that is not revoked.
    pub async fn delete_device(&self, id: String) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::DeleteDevice { id, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Replace the certificate of an enrolled device. Returns `false`, and
    /// changes nothing, if the device was revoked or deleted in the meantime.
    pub async fn renew_device_cert(
        &self,
        id: String,
        cert_serial: String,
        cert_fingerprint: String,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::RenewDeviceCert {
                id,
                cert_serial,
                cert_fingerprint,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    pub async fn create_enrollment_token(
        &self,
        token: NewEnrollmentToken,
    ) -> Result<EnrollmentTokenRecord> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::CreateEnrollmentToken { token, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    pub async fn claim_enrollment_token(
        &self,
        token_hash: String,
        device_id: String,
        now_ms: i64,
    ) -> Result<Option<EnrollmentTokenRecord>> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::ClaimEnrollmentToken {
                token_hash,
                device_id,
                now_ms,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    pub async fn append_audit_event(&self, event: NewAuditEvent) -> Result<AuditEvent> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::AppendAuditEvent { event, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    pub async fn save_webauthn_credential(&self, cred: WebAuthnCredentialRecord) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::SaveWebAuthnCredential { cred, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    pub async fn create_web_session(&self, session: WebSessionRecord) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::CreateWebSession { session, reply })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    pub async fn bump_web_session_step_up(
        &self,
        session_hash: String,
        step_up_until: i64,
    ) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::BumpWebSessionStepUp {
                session_hash,
                step_up_until,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    pub async fn revoke_web_session(&self, session_hash: String, revoked_at: i64) -> Result<bool> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StoreCmd::RevokeWebSession {
                session_hash,
                revoked_at,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("history store actor stopped"))?;
        rx.await
            .map_err(|_| anyhow::anyhow!("history store actor dropped reply"))?
    }

    /// Wait until all previously queued writes have committed.
    pub async fn flush(&self) {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(StoreCmd::Flush(tx)).is_ok() {
            let _ = rx.await;
        }
    }

    /// Drain pending writes, checkpoint the WAL, and stop the actor thread.
    pub async fn shutdown(&self) {
        let _ = self.tx.send(StoreCmd::Shutdown);
        let handle = self.thread.lock().ok().and_then(|mut h| h.take());
        if let Some(handle) = handle {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = handle.join();
            })
            .await;
        }
    }
}

fn fail_reason_str(reason: FailReason) -> &'static str {
    match reason {
        FailReason::Cancelled => "cancelled",
        FailReason::Timeout => "timeout",
        FailReason::LimitReached => "limit_reached",
        FailReason::AgentDown => "agent_down",
        FailReason::KeyringLocked => "keyring_locked",
        FailReason::AgentError => "agent_error",
        FailReason::Denied => "denied",
        FailReason::Empty => "empty",
        FailReason::NetworkError => "network_error",
    }
}

fn ensure_private_dir(state_dir: &Path) -> Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(state_dir)
        .with_context(|| format!("creating {}", state_dir.display()))?;
    std::fs::set_permissions(state_dir, std::fs::Permissions::from_mode(0o700))
        .with_context(|| format!("restricting {}", state_dir.display()))?;
    Ok(())
}

fn open_writer_connection(state_dir: &Path) -> Result<Connection> {
    ensure_private_dir(state_dir)?;
    let db_path = state_dir.join(DB_FILE);

    // Pre-create the DB file with mode 0600 so SQLite's Unix VFS copies 0600
    // onto the -wal and -shm sidecars with no umask race window.
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&db_path)
    {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e).with_context(|| format!("creating {}", db_path.display())),
    }
    std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("restricting {}", db_path.display()))?;

    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("opening {}", db_path.display()))?;

    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON;
         PRAGMA auto_vacuum = INCREMENTAL;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA secure_delete = ON;
         PRAGMA temp_store = MEMORY;",
    )
    .context("configuring history database PRAGMAs")?;

    Ok(conn)
}

fn tighten_db_permissions(state_dir: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let path = state_dir.join(format!("{DB_FILE}{suffix}"));
        match std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::debug!("cannot restrict {}: {e}", path.display()),
        }
    }
}

fn open_reader_connection(state_dir: &Path) -> Result<Option<Connection>> {
    let db_path = state_dir.join(DB_FILE);
    if !db_path.exists() {
        return Ok(None);
    }

    let try_ro = || -> rusqlite::Result<(Connection, i32)> {
        let conn = Connection::open_with_flags(
            &db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
        // Probe schema readability (triggers WAL-shm check if a crash left an unrecovered WAL).
        let version: i32 = conn.query_row("PRAGMA user_version;", [], |r| r.get(0))?;
        Ok((conn, version))
    };

    let (conn, version) = match try_ro() {
        Ok(pair) => pair,
        Err(_) => {
            // If a prior SIGKILL left an unrecovered -wal without -shm, SQLite
            // needs RW once to recover it; lock the handle to query_only after.
            let conn = Connection::open_with_flags(
                &db_path,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .with_context(|| format!("opening {}", db_path.display()))?;
            conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA query_only = ON;")
                .context("configuring read-only history database")?;
            let version: i32 = conn
                .query_row("PRAGMA user_version;", [], |r| r.get(0))
                .context("reading history database schema version")?;
            (conn, version)
        }
    };

    if version > DB_SCHEMA_VERSION {
        bail!(
            "history database {} was created by a newer version of hey-computer (schema v{version}, supported v{DB_SCHEMA_VERSION})",
            db_path.display()
        );
    }
    if version == 0 {
        return Ok(None);
    }
    if version < DB_SCHEMA_VERSION {
        bail!(
            "history database {} uses legacy schema v{version}; restart the hey-computer daemon to upgrade to v{DB_SCHEMA_VERSION}",
            db_path.display()
        );
    }
    Ok(Some(conn))
}

const SCHEMA_META: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;
"#;

const SCHEMA_SCHEDULES: &str = r#"
CREATE TABLE IF NOT EXISTS schedules (
    id                   INTEGER PRIMARY KEY AUTOINCREMENT,
    name                 TEXT    NOT NULL UNIQUE,
    enabled              INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    schedule_spec        TEXT    NOT NULL,
    prompt               TEXT    NOT NULL DEFAULT '',
    profile              TEXT    NOT NULL DEFAULT '',
    script               TEXT    NOT NULL DEFAULT '',
    no_agent             INTEGER NOT NULL DEFAULT 0 CHECK (no_agent IN (0, 1)),
    suppress_token       TEXT,
    failure_deliver      TEXT    NOT NULL DEFAULT 'notify'
                         CHECK (failure_deliver IN ('notify', 'log', 'silent')),
    max_runs             INTEGER,
    expires_at           INTEGER,
    run_count            INTEGER NOT NULL DEFAULT 0,
    consecutive_failures INTEGER NOT NULL DEFAULT 0,
    next_run_at          INTEGER,
    last_run_at          INTEGER,
    last_status          TEXT,
    last_error           TEXT,
    created_at           INTEGER NOT NULL,
    updated_at           INTEGER NOT NULL,
    managed              INTEGER NOT NULL DEFAULT 0 CHECK (managed IN (0, 1))
) STRICT;

CREATE INDEX IF NOT EXISTS idx_schedules_due ON schedules(next_run_at ASC)
    WHERE enabled = 1 AND next_run_at IS NOT NULL;
"#;

const SCHEMA_CODING_SESSIONS: &str = r#"
CREATE TABLE IF NOT EXISTS coding_sessions (
    id                  TEXT PRIMARY KEY,
    cli                 TEXT NOT NULL CHECK (cli IN ('claude', 'agy')),
    conv_id             TEXT,
    project_slug        TEXT,
    cwd                 TEXT NOT NULL,
    title               TEXT NOT NULL DEFAULT '',
    model               TEXT NOT NULL DEFAULT '',
    owner               TEXT NOT NULL DEFAULT 'orchestrator' CHECK (owner IN ('orchestrator', 'transitioning', 'user')),
    status              TEXT NOT NULL DEFAULT 'spawning' CHECK (status IN ('spawning', 'idle', 'running', 'needs_attention', 'handed_off', 'handing_back', 'exited', 'failed')),
    tmux_pane           TEXT,
    tmux_window         TEXT,
    handback_requested  INTEGER NOT NULL DEFAULT 0 CHECK (handback_requested IN (0, 1)),
    created_at          INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL,
    handed_off_at       INTEGER,
    last_summary        TEXT NOT NULL DEFAULT '',
    last_error          TEXT,
    parent_turn_id      INTEGER,
    pending_question_json TEXT,
    last_output_path    TEXT
) STRICT;

CREATE INDEX IF NOT EXISTS idx_coding_sessions_project ON coding_sessions(project_slug, updated_at DESC)
    WHERE project_slug IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_coding_sessions_status ON coding_sessions(status, updated_at DESC);
"#;

const SCHEMA_V7: &str = r#"
CREATE TABLE turns (
    id                    INTEGER PRIMARY KEY AUTOINCREMENT,
    lane                  TEXT    NOT NULL CHECK (lane IN ('thread', 'automated', 'caller', 'restricted')),
    status                TEXT    NOT NULL CHECK (status IN (
                              'queued', 'running', 'needs_attention',
                              'completed', 'suppressed', 'failed', 'cancelled'
                          )),
    profile               TEXT    NOT NULL DEFAULT '',
    session_id            TEXT,
    conversation_id       INTEGER NOT NULL,
    created_at            INTEGER NOT NULL,
    started_at            INTEGER,
    finished_at           INTEGER,
    request               TEXT    NOT NULL,
    answer                TEXT    NOT NULL DEFAULT '',
    denied_json           TEXT    NOT NULL DEFAULT '[]',
    attachments_json      TEXT    NOT NULL DEFAULT '[]',
    fail_reason           TEXT,
    error_message         TEXT,
    suppressed_token      TEXT,
    widgets_json          TEXT    NOT NULL DEFAULT '[]',
    origin                TEXT    NOT NULL DEFAULT 'cli'
                          CHECK (origin IN ('cli', 'voice', 'typed', 'schedule', 'schedule_script', 'distill')),
    schedule_id           INTEGER,
    hidden                INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1)),
    caller                TEXT,
    project_slug          TEXT,
    status_notes_json     TEXT    NOT NULL DEFAULT '[]',
    pending_question_json TEXT,
    tool_icons_json       TEXT    NOT NULL DEFAULT '[]',
    thread_hop            INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE INDEX idx_turns_status_id        ON turns(status, id DESC);
CREATE INDEX idx_turns_lane_id          ON turns(lane, id DESC);
CREATE INDEX idx_turns_created_at       ON turns(created_at DESC);
CREATE INDEX idx_turns_conversation_id  ON turns(conversation_id, id ASC);
CREATE INDEX idx_turns_active           ON turns(id) WHERE status IN ('queued', 'running', 'needs_attention');
CREATE INDEX idx_turns_schedule_id      ON turns(schedule_id, id DESC) WHERE schedule_id IS NOT NULL;
CREATE INDEX idx_turns_distill          ON turns(created_at DESC, id DESC)
    WHERE lane = 'thread'
      AND status = 'completed'
      AND hidden = 0
      AND schedule_id IS NULL
      AND origin NOT IN ('schedule', 'schedule_script', 'distill');
CREATE INDEX idx_turns_project_slug     ON turns(project_slug, id DESC)
    WHERE project_slug IS NOT NULL;

CREATE VIEW recallable_turns AS
SELECT id, request, answer
FROM turns
WHERE status = 'completed'
  AND length(trim(answer)) > 0
  AND hidden = 0
  AND lane != 'restricted';

CREATE VIRTUAL TABLE turns_fts USING fts5(
    request,
    answer,
    content='recallable_turns',
    content_rowid='id',
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER turns_ai AFTER INSERT ON turns
WHEN NEW.status = 'completed' AND length(trim(NEW.answer)) > 0 AND NEW.hidden = 0 AND NEW.lane != 'restricted'
BEGIN
    INSERT INTO turns_fts(rowid, request, answer)
    VALUES (NEW.id, NEW.request, NEW.answer);
END;

CREATE TRIGGER turns_ad AFTER DELETE ON turns
WHEN OLD.status = 'completed' AND length(trim(OLD.answer)) > 0 AND OLD.hidden = 0 AND OLD.lane != 'restricted'
BEGIN
    INSERT INTO turns_fts(turns_fts, rowid, request, answer)
    VALUES ('delete', OLD.id, OLD.request, OLD.answer);
END;

CREATE TRIGGER turns_au AFTER UPDATE OF status, request, answer, hidden, lane ON turns
BEGIN
    INSERT INTO turns_fts(turns_fts, rowid, request, answer)
        SELECT 'delete', OLD.id, OLD.request, OLD.answer
        WHERE OLD.status = 'completed' AND length(trim(OLD.answer)) > 0 AND OLD.hidden = 0 AND OLD.lane != 'restricted';
    INSERT INTO turns_fts(rowid, request, answer)
        SELECT NEW.id, NEW.request, NEW.answer
        WHERE NEW.status = 'completed' AND length(trim(NEW.answer)) > 0 AND NEW.hidden = 0 AND NEW.lane != 'restricted';
END;

CREATE TABLE draft_checkpoints (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    turn_id          INTEGER,
    token            TEXT    NOT NULL UNIQUE,
    channel          TEXT    NOT NULL,
    app_name         TEXT    NOT NULL,
    sender           TEXT    NOT NULL,
    chat_target      TEXT    NOT NULL DEFAULT '',
    source_notif_id  INTEGER,
    window_class     TEXT    NOT NULL DEFAULT '',
    context_note     TEXT    NOT NULL DEFAULT '',
    draft_text       TEXT    NOT NULL DEFAULT '',
    status           TEXT    NOT NULL DEFAULT 'pending'
                     CHECK (status IN ('pending', 'consumed', 'dismissed', 'expired')),
    consumed_action  TEXT
                     CHECK (consumed_action IS NULL OR consumed_action IN ('copy', 'paste', 'edit', 'dismiss')),
    created_at       INTEGER NOT NULL,
    expires_at       INTEGER NOT NULL,
    consumed_at      INTEGER
) STRICT;

CREATE INDEX idx_draft_checkpoints_expires
    ON draft_checkpoints(expires_at ASC)
    WHERE status = 'pending';

CREATE INDEX idx_draft_checkpoints_turn_id
    ON draft_checkpoints(turn_id)
    WHERE turn_id IS NOT NULL;

CREATE INDEX idx_draft_checkpoints_chat
    ON draft_checkpoints(channel, chat_target)
    WHERE status = 'pending';

CREATE INDEX idx_draft_checkpoints_source_notif
    ON draft_checkpoints(source_notif_id)
    WHERE source_notif_id IS NOT NULL;
"#;

fn migrate(conn: &mut Connection) -> Result<()> {
    let cur: i32 = conn.query_row("PRAGMA user_version;", [], |r| r.get(0))?;
    if cur == DB_SCHEMA_VERSION {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let version: i32 = tx.query_row("PRAGMA user_version;", [], |r| r.get(0))?;
    if version > DB_SCHEMA_VERSION {
        bail!(
            "history database was created by a newer version of hey-computer (schema v{version}, supported v{DB_SCHEMA_VERSION})"
        );
    }
    if version < 7 {
        tx.execute_batch(SCHEMA_META)
            .context("ensuring meta table for schema v7")?;
        tx.execute_batch(SCHEMA_SCHEDULES)
            .context("ensuring schedules table for schema v7")?;
        let has_managed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('schedules') WHERE name = 'managed')",
            [],
            |r| r.get(0),
        )?;
        if !has_managed {
            tx.execute_batch(
                "ALTER TABLE schedules ADD COLUMN managed INTEGER NOT NULL DEFAULT 0 CHECK (managed IN (0, 1));",
            )
            .context("adding managed column to pre-v3 schedules table")?;
        }
        tx.execute_batch(SCHEMA_CODING_SESSIONS)
            .context("ensuring coding_sessions table for schema v7")?;

        // Clean cutover: legacy `turns` and `draft_checkpoints` are replaced
        // cleanly while preserving `meta`, `schedules`, and `coding_sessions`.
        tx.execute_batch(
            "DROP TRIGGER IF EXISTS turns_ai;
             DROP TRIGGER IF EXISTS turns_ad;
             DROP TRIGGER IF EXISTS turns_au;
             DROP VIEW IF EXISTS recallable_turns;
             DROP TABLE IF EXISTS turns_fts;
             DROP TABLE IF EXISTS draft_checkpoints;
             DROP TABLE IF EXISTS turns;",
        )
        .context("dropping pre-v7 turns and draft_checkpoints tables")?;
        let has_seq: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sqlite_sequence')",
            [],
            |r| r.get(0),
        )?;
        if has_seq {
            tx.execute_batch(
                "DELETE FROM sqlite_sequence WHERE name IN ('turns', 'draft_checkpoints');",
            )
            .context("resetting sqlite_sequence for v7 tables")?;
        }
        tx.execute_batch(SCHEMA_V7)
            .context("initializing history database schema v7")?;
    }
    if version < 8 {
        // Safe additive v7 -> v8 migration: persist `parent_turn_id` on
        // `coding_sessions` without disturbing existing turns or checkpoints.
        tx.execute_batch(SCHEMA_CODING_SESSIONS)
            .context("ensuring coding_sessions table for schema v8")?;
        let has_parent_turn_id: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('coding_sessions') WHERE name = 'parent_turn_id')",
            [],
            |r| r.get(0),
        )?;
        if !has_parent_turn_id {
            tx.execute_batch("ALTER TABLE coding_sessions ADD COLUMN parent_turn_id INTEGER;")
                .context("adding parent_turn_id column to coding_sessions for schema v8")?;
        }
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_coding_sessions_parent_turn
                 ON coding_sessions(parent_turn_id)
                 WHERE parent_turn_id IS NOT NULL;",
        )
        .context("creating idx_coding_sessions_parent_turn for schema v8")?;
    }
    if version < 9 {
        // Safe additive v8 -> v9 migration: persist `pending_question_json` on
        // `coding_sessions` for ACP `elicitation/create` (`AskUserQuestion`).
        tx.execute_batch(SCHEMA_CODING_SESSIONS)
            .context("ensuring coding_sessions table for schema v9")?;
        let has_pending_question: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('coding_sessions') WHERE name = 'pending_question_json')",
            [],
            |r| r.get(0),
        )?;
        if !has_pending_question {
            tx.execute_batch("ALTER TABLE coding_sessions ADD COLUMN pending_question_json TEXT;")
                .context("adding pending_question_json column to coding_sessions for schema v9")?;
        }
    }
    if version < 10 {
        // Safe additive v9 -> v10 migration: persist `last_output_path` on
        // `coding_sessions` pointing to `<state_dir>/artifacts/coding-<id>.md`.
        tx.execute_batch(SCHEMA_CODING_SESSIONS)
            .context("ensuring coding_sessions table for schema v10")?;
        let has_last_output_path: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('coding_sessions') WHERE name = 'last_output_path')",
            [],
            |r| r.get(0),
        )?;
        if !has_last_output_path {
            tx.execute_batch("ALTER TABLE coding_sessions ADD COLUMN last_output_path TEXT;")
                .context("adding last_output_path column to coding_sessions for schema v10")?;
        }
    }
    if version < 11 {
        // Safe additive v10 -> v11 migration: multi-host origin provenance on
        // `turns`, target/sandbox tracking on `coding_sessions`, and central
        // device registry, enrollment tokens, audit log, and WebAuthn tables.
        for (col, ddl) in [
            (
                "origin_device_id",
                "ALTER TABLE turns ADD COLUMN origin_device_id TEXT;",
            ),
            (
                "origin_host",
                "ALTER TABLE turns ADD COLUMN origin_host TEXT;",
            ),
            (
                "origin_platform",
                "ALTER TABLE turns ADD COLUMN origin_platform TEXT;",
            ),
            (
                "origin_location",
                "ALTER TABLE turns ADD COLUMN origin_location TEXT;",
            ),
        ] {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('turns') WHERE name = ?1)",
                params![col],
                |r| r.get(0),
            )?;
            if !exists {
                tx.execute_batch(ddl)
                    .with_context(|| format!("adding {col} column to turns for schema v11"))?;
            }
        }
        tx.execute_batch(SCHEMA_CODING_SESSIONS)
            .context("ensuring coding_sessions table for schema v11")?;
        for (col, ddl) in [
            (
                "target_host",
                "ALTER TABLE coding_sessions ADD COLUMN target_host TEXT NOT NULL DEFAULT 'local';",
            ),
            (
                "sandbox_id",
                "ALTER TABLE coding_sessions ADD COLUMN sandbox_id TEXT;",
            ),
        ] {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('coding_sessions') WHERE name = ?1)",
                params![col],
                |r| r.get(0),
            )?;
            if !exists {
                tx.execute_batch(ddl).with_context(|| {
                    format!("adding {col} column to coding_sessions for schema v11")
                })?;
            }
        }
        tx.execute_batch(SCHEMA_V11)
            .context("creating centralized multi-host tables for schema v11")?;
    }
    if version < 13 {
        // Web Push was removed; drop the subscription table that schema v12 added.
        tx.execute_batch("DROP TABLE IF EXISTS web_push_subscriptions;")
            .context("dropping web_push_subscriptions table for schema v13")?;
    }
    if version < 14 {
        migrate_to_v14(&tx)?;
    }
    if version < 15 {
        migrate_to_v15(&tx)?;
    }
    tx.pragma_update(None, "user_version", DB_SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(())
}

/// What the cards of a turn need: their states, whether a person asked for the
/// turn, and which control of a card started it. No older turn is said to be
/// asked by a person. A wakeup is stored like a person's question, so nobody
/// can tell them apart now, and the cost is only that the buttons of an old
/// card fill the composer and do not send.
fn migrate_to_v14(tx: &Connection) -> Result<()> {
    for (col, ddl) in [
        (
            "widget_states_json",
            "ALTER TABLE turns ADD COLUMN widget_states_json TEXT NOT NULL DEFAULT '{}';",
        ),
        (
            "asked_by_person",
            "ALTER TABLE turns ADD COLUMN asked_by_person INTEGER NOT NULL DEFAULT 0 CHECK (asked_by_person IN (0, 1));",
        ),
        (
            "started_by_action",
            "ALTER TABLE turns ADD COLUMN started_by_action TEXT;",
        ),
    ] {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('turns') WHERE name = ?1)",
            params![col],
            |r| r.get(0),
        )?;
        if !exists {
            tx.execute_batch(ddl)
                .with_context(|| format!("adding {col} column to turns for schema v14"))?;
        }
    }
    tx.execute_batch(SCHEMA_WIDGET_ACTIONS)
        .context("creating the widget_actions table for schema v14")?;
    Ok(())
}

/// Which answers nobody has opened yet ([`Store::mark_seen`]). Every older
/// answer counts as seen: a mark on all of them would say nothing.
fn migrate_to_v15(tx: &Connection) -> Result<()> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('turns') WHERE name = 'unseen')",
        [],
        |r| r.get(0),
    )?;
    if !exists {
        tx.execute_batch(
            "ALTER TABLE turns ADD COLUMN unseen INTEGER NOT NULL DEFAULT 0 CHECK (unseen IN (0, 1));",
        )
        .context("adding unseen column to turns for schema v15")?;
    }
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_turns_unseen ON turns(conversation_id) WHERE unseen = 1;",
    )
    .context("creating the index of unseen turns for schema v15")?;
    Ok(())
}

/// Optimize the FTS5 index, run SQLite's query-planner optimizer, and reclaim
/// up to 256 freed pages via incremental vacuum.
fn maintain_connection(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "INSERT INTO turns_fts(turns_fts) VALUES('optimize');
         PRAGMA optimize;
         PRAGMA incremental_vacuum(256);",
    )
    .context("running SQLite/FTS5 maintenance")?;
    Ok(())
}

fn set_widget_state_conn(
    conn: &Connection,
    id: u64,
    widget_id: &str,
    state: CardState,
) -> Result<()> {
    // SQLite drops a key with a NUL without a word.
    if !crate::widget::ids::is_id(widget_id) {
        bail!("no card has the id {widget_id:?}");
    }
    let mut states = BTreeMap::new();
    states.insert(widget_id, state);
    let patch = serde_json::to_string(&states).context("serializing a card's state")?;
    let changed = conn.execute(
        "UPDATE turns SET widget_states_json = json_patch(widget_states_json, ?2) WHERE id = ?1",
        params![id as i64, patch],
    )?;
    if changed == 0 {
        bail!("turn #{id} not found");
    }
    Ok(())
}

fn change_widget_conn(
    conn: &Connection,
    id: u64,
    widget_id: &str,
    change: &CardChange,
) -> Result<()> {
    let widgets_json: String = conn
        .query_row(
            "SELECT widgets_json FROM turns WHERE id = ?1",
            params![id as i64],
            |r| r.get(0),
        )
        .optional()?
        .with_context(|| format!("turn #{id} not found"))?;
    let mut widgets = read_widgets(&widgets_json);
    let widget = widgets
        .iter_mut()
        .find(|widget| widget.id == widget_id)
        .context("the turn has no such card")?;
    let before = widget.data.clone();
    crate::widget::change_data(&widget.kind, &mut widget.data, change);
    if widget.data != before {
        conn.execute(
            "UPDATE turns SET widgets_json = ?2 WHERE id = ?1",
            params![id as i64, widgets_to_store(widgets)?],
        )?;
    }
    if change.done {
        set_widget_state_conn(conn, id, widget_id, CardState::Done)?;
    }
    Ok(())
}

/// How long an `action_id` is remembered. A client repeats a request within
/// seconds, or when it has a connection again.
const WIDGET_ACTION_KEPT_MS: i64 = 30 * 24 * 60 * 60 * 1000;

fn claim_widget_action_conn(
    conn: &Connection,
    action_id: &str,
    fingerprint: &str,
    now_ms: i64,
) -> Result<Option<WidgetActionRecord>> {
    let before = conn
        .query_row(
            "SELECT fingerprint, created_at, done, started_turn
             FROM widget_actions WHERE action_id = ?1",
            params![action_id],
            |r| {
                Ok(WidgetActionRecord {
                    fingerprint: r.get(0)?,
                    created_at_ms: r.get(1)?,
                    done: r.get::<_, i64>(2)? != 0,
                    started_turn: r.get::<_, Option<i64>>(3)?.map(|id| id as u64),
                })
            },
        )
        .optional()
        .context("looking an action up")?;
    if before.is_some() {
        return Ok(before);
    }
    conn.execute(
        "DELETE FROM widget_actions WHERE created_at < ?1",
        params![now_ms.saturating_sub(WIDGET_ACTION_KEPT_MS)],
    )?;
    conn.execute(
        "INSERT INTO widget_actions (action_id, fingerprint, created_at) VALUES (?1, ?2, ?3)",
        params![action_id, fingerprint, now_ms],
    )
    .context("remembering an action")?;
    Ok(None)
}

fn settle_widget_action_conn(
    conn: &Connection,
    action_id: &str,
    settled: SettledAction,
) -> Result<()> {
    match settled {
        SettledAction::Done { started_turn } => conn.execute(
            "UPDATE widget_actions SET done = 1, started_turn = ?2 WHERE action_id = ?1",
            params![action_id, started_turn.map(|id| id as i64)],
        ),
        SettledAction::NotDone => conn.execute(
            "DELETE FROM widget_actions WHERE action_id = ?1",
            params![action_id],
        ),
    }
    .context("settling an action")?;
    Ok(())
}

fn append_status_note_conn(conn: &Connection, id: i64, note: &StatusNote) -> Result<()> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT status_notes_json FROM turns WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(raw) = existing else {
        return Ok(());
    };
    let mut notes: Vec<StatusNote> = serde_json::from_str(&raw).unwrap_or_default();
    notes.push(note.clone());
    let updated_json = serde_json::to_string(&notes).unwrap_or_else(|_| "[]".to_string());
    conn.execute(
        "UPDATE turns SET status_notes_json = ?2 WHERE id = ?1",
        params![id, updated_json],
    )?;
    Ok(())
}

fn archive_pending_question_json(
    notes_json: &str,
    pending_json: &str,
    at_ms_override: Option<i64>,
    answer: Option<String>,
) -> Option<String> {
    let question: PendingQuestion = serde_json::from_str(pending_json).ok()?;
    let mut notes: Vec<StatusNote> = serde_json::from_str(notes_json).unwrap_or_default();
    notes.push(StatusNote {
        at_ms: at_ms_override.unwrap_or(question.asked_at_ms),
        kind: StatusNoteKind::Question,
        text: question.question,
        answer,
    });
    Some(serde_json::to_string(&notes).unwrap_or_else(|_| "[]".to_string()))
}

fn clear_pending_question_to_note(conn: &Connection, id: i64) -> Result<()> {
    let row: Option<(Option<String>, String)> = conn
        .query_row(
            "SELECT pending_question_json, status_notes_json FROM turns WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((Some(pending_json), notes_json)) = row else {
        return Ok(());
    };
    if let Some(updated_notes) =
        archive_pending_question_json(&notes_json, &pending_json, None, None)
    {
        conn.execute(
            "UPDATE turns SET status_notes_json = ?2, pending_question_json = NULL WHERE id = ?1",
            params![id, updated_notes],
        )?;
    } else {
        conn.execute(
            "UPDATE turns SET pending_question_json = NULL WHERE id = ?1",
            params![id],
        )?;
    }
    Ok(())
}

fn clear_pending_question_conn(conn: &Connection, id: i64) -> Result<()> {
    clear_pending_question_to_note(conn, id)?;
    conn.execute(
        "UPDATE turns
         SET pending_question_json = NULL,
             status = CASE WHEN status = 'needs_attention' THEN 'running' ELSE status END
         WHERE id = ?1",
        params![id],
    )?;
    Ok(())
}

fn resolve_pending_question_conn(
    conn: &Connection,
    id: i64,
    answer: String,
    answered_at_ms: i64,
) -> Result<()> {
    let row: Option<(Option<String>, String)> = conn
        .query_row(
            "SELECT pending_question_json, status_notes_json FROM turns WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((pending_json, notes_json)) = row else {
        return Ok(());
    };
    if let Some(pending) = pending_json
        && let Some(updated_notes) =
            archive_pending_question_json(&notes_json, &pending, Some(answered_at_ms), Some(answer))
    {
        conn.execute(
            "UPDATE turns
             SET status_notes_json = ?2,
                 pending_question_json = NULL,
                 status = CASE WHEN status = 'needs_attention' THEN 'running' ELSE status END
             WHERE id = ?1",
            params![id, updated_notes],
        )?;
    } else {
        conn.execute(
            "UPDATE turns
             SET pending_question_json = NULL,
                 status = CASE WHEN status = 'needs_attention' THEN 'running' ELSE status END
             WHERE id = ?1",
            params![id],
        )?;
    }
    Ok(())
}

fn recover_interrupted(conn: &mut Connection, now_ms: i64) -> Result<usize> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut pending_rows = Vec::new();
    {
        let mut stmt = tx.prepare(
            "SELECT id, pending_question_json, status_notes_json
             FROM turns
             WHERE status IN ('queued', 'running', 'needs_attention')
               AND pending_question_json IS NOT NULL",
        )?;
        let mapped = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in mapped {
            pending_rows.push(row?);
        }
    }
    for (id, pending_json, notes_json) in pending_rows {
        if let Some(updated_notes) =
            archive_pending_question_json(&notes_json, &pending_json, None, None)
        {
            tx.execute(
                "UPDATE turns SET status_notes_json = ?2, pending_question_json = NULL WHERE id = ?1",
                params![id, updated_notes],
            )?;
        }
    }
    let n = tx.execute(
        "UPDATE turns
         SET status = 'failed',
             fail_reason = 'agent_down',
             error_message = 'daemon restarted before request finished',
             pending_question_json = NULL,
             finished_at = ?1
         WHERE status IN ('queued', 'running', 'needs_attention')",
        params![now_ms],
    )?;
    tx.commit()?;
    Ok(n)
}

fn reconcile_orphaned_coding_sessions_conn(conn: &Connection, now_ms: i64) -> Result<usize> {
    let n = conn.execute(
        "UPDATE coding_sessions
         SET status = CASE
                 WHEN conv_id IS NOT NULL AND trim(conv_id) != '' THEN 'idle'
                 ELSE 'failed'
             END,
             owner = CASE
                 WHEN status = 'handing_back' THEN 'orchestrator'
                 ELSE owner
             END,
             handback_requested = 0,
             pending_question_json = NULL,
             last_error = CASE
                 WHEN conv_id IS NOT NULL AND trim(conv_id) != '' THEN last_error
                 WHEN status = 'spawning' THEN COALESCE(last_error, 'daemon restarted while spawning')
                 ELSE COALESCE(last_error, 'daemon restarted before session became idle')
             END,
             updated_at = ?1
         WHERE status IN ('spawning', 'running', 'handing_back', 'needs_attention')",
        params![now_ms],
    )?;
    Ok(n)
}

/// Transition any orphaned in-flight `coding_sessions` rows (`spawning`,
/// `running`, `handing_back`, `needs_attention`) on daemon restart so sessions
/// never remain stuck awaiting an unreachable process.
pub fn reconcile_orphaned_coding_sessions(state_dir: &Path, now_ms: i64) -> Result<usize> {
    let conn = open_migrated_writer(state_dir)?;
    reconcile_orphaned_coding_sessions_conn(&conn, now_ms)
}

fn read_last_id(conn: &Connection) -> Result<u64> {
    let max_turn: i64 =
        conn.query_row("SELECT COALESCE(MAX(id), 0) FROM turns", [], |r| r.get(0))?;
    let seq: Option<i64> = conn
        .query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'turns'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(max_turn.max(seq.unwrap_or(0)).max(0) as u64)
}

fn insert_turn(conn: &Connection, turn: &NewTurn) -> Result<()> {
    let attachments_json =
        serde_json::to_string(&turn.attachments).unwrap_or_else(|_| "[]".to_string());
    let started = (turn.status == TurnStatus::Running).then_some(turn.created_at_ms);
    conn.execute(
        "INSERT INTO turns (
            id, lane, status, profile, conversation_id, created_at, started_at,
            request, attachments_json, origin, schedule_id, hidden, caller,
            project_slug, thread_hop, origin_device_id, origin_host,
            origin_platform, origin_location, started_by_action, asked_by_person
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
        params![
            turn.id as i64,
            turn.lane.as_str(),
            turn.status.as_str(),
            turn.profile,
            turn.conversation_id as i64,
            turn.created_at_ms,
            started,
            turn.request,
            attachments_json,
            turn.origin.as_str(),
            turn.schedule_id.map(|s| s as i64),
            i64::from(turn.hidden),
            turn.caller,
            turn.project_slug,
            i64::from(turn.thread_hop),
            turn.origin_device_id,
            turn.origin_host,
            turn.origin_platform,
            turn.origin_location,
            turn.started_by_action,
            i64::from(turn.asked_by_person),
        ],
    )?;
    // Who goes on with a conversation has read it.
    if turn.asked_by_person {
        conn.execute(
            "UPDATE turns SET unseen = 0 WHERE unseen = 1 AND conversation_id = ?1",
            params![turn.conversation_id as i64],
        )?;
    }
    Ok(())
}

/// [`Store::mark_seen`]. The time decides, and the id only besides: a message
/// that a running turn took in has the higher id of the two and may end first.
fn mark_seen_conn(conn: &Connection, id: u64) -> Result<usize> {
    conn.execute(
        "UPDATE turns SET unseen = 0
         WHERE unseen = 1
           AND conversation_id = (SELECT conversation_id FROM turns WHERE id = ?1)
           AND (id <= ?1 OR finished_at <= (SELECT finished_at FROM turns WHERE id = ?1))",
        params![id as i64],
    )
    .with_context(|| format!("marking turn {id} as seen"))
}

/// A schedule tells its news with its newest run. Every run is a conversation
/// of its own, so without this a schedule that nobody reads would fill the front
/// of each list with one mark a day.
fn see_older_runs_conn(conn: &Connection, id: u64) -> Result<usize> {
    conn.execute(
        "UPDATE turns SET unseen = 0
         WHERE unseen = 1 AND id < ?1
           AND schedule_id = (SELECT schedule_id FROM turns WHERE id = ?1 AND unseen = 1)",
        params![id as i64],
    )
    .with_context(|| format!("marking the runs before turn {id} as seen"))
}

fn prune_connection(conn: &Connection, history: &HistoryConfig, now_ms: i64) -> Result<usize> {
    let mut deleted = 0usize;
    // Hidden caller turns expire after `suppressed_days` (or 7 days when
    // `suppressed_days <= 0`) so they never accumulate indefinitely.
    let hidden_days = if history.suppressed_days > 0.0 && history.suppressed_days.is_finite() {
        history.suppressed_days
    } else {
        7.0
    };
    let hidden_cutoff = now_ms - (hidden_days * 86_400_000.0) as i64;
    deleted += conn.execute(
        "DELETE FROM turns
         WHERE hidden = 1
           AND status NOT IN ('queued', 'running', 'needs_attention')
           AND created_at < ?1",
        params![hidden_cutoff],
    )?;
    if history.suppressed_days > 0.0 && history.suppressed_days.is_finite() {
        let cutoff = now_ms - (history.suppressed_days * 86_400_000.0) as i64;
        deleted += conn.execute(
            "DELETE FROM turns WHERE status = 'suppressed' AND created_at < ?1",
            params![cutoff],
        )?;
    }
    if history.retention_days > 0.0 && history.retention_days.is_finite() {
        let cutoff = now_ms - (history.retention_days * 86_400_000.0) as i64;
        deleted += conn.execute(
            "DELETE FROM turns
             WHERE status NOT IN ('queued', 'running', 'needs_attention')
               AND COALESCE(finished_at, created_at) < ?1",
            params![cutoff],
        )?;
        let _ = conn.execute(
            "DELETE FROM schedules
             WHERE managed = 0 AND enabled = 0 AND updated_at < ?1",
            params![cutoff],
        );
    }
    if history.max_entries > 0 {
        // Evict hidden caller turns first, then suppressed heartbeats,
        // preserving normal visible user turns longest.
        deleted += conn.execute(
            "DELETE FROM turns
             WHERE status NOT IN ('queued', 'running', 'needs_attention')
               AND id NOT IN (
                   SELECT id FROM turns
                   WHERE status NOT IN ('queued', 'running', 'needs_attention')
                   ORDER BY CASE WHEN hidden = 1 THEN 2 WHEN status = 'suppressed' THEN 1 ELSE 0 END ASC, id DESC
                   LIMIT ?1
               )",
            params![history.max_entries as i64],
        )?;
    }
    // Expire overdue pending draft checkpoints and prune aged/excess terminal rows.
    let _ = conn.execute(
        "UPDATE draft_checkpoints
         SET status = 'expired'
         WHERE status = 'pending' AND expires_at <= ?1",
        params![now_ms],
    );
    let age_days = if history.suppressed_days > 0.0 && history.suppressed_days.is_finite() {
        history.suppressed_days
    } else {
        history.retention_days
    };
    if age_days > 0.0 && age_days.is_finite() {
        let cutoff = now_ms - (age_days * 86_400_000.0) as i64;
        deleted += conn.execute(
            "DELETE FROM draft_checkpoints
             WHERE status != 'pending' AND created_at < ?1",
            params![cutoff],
        )?;
    }
    deleted += conn.execute(
        "DELETE FROM draft_checkpoints
         WHERE status != 'pending'
           AND id NOT IN (
               SELECT id FROM draft_checkpoints
               WHERE status != 'pending'
               ORDER BY id DESC
               LIMIT 1000
           )",
        [],
    )?;
    if deleted > 0 {
        let _ = conn.execute_batch("PRAGMA optimize;");
        if deleted >= 500 {
            let _ = conn.execute_batch("PRAGMA incremental_vacuum;");
        }
    }
    Ok(deleted)
}

fn read_widgets(widgets_json: &str) -> Vec<WidgetSpec> {
    let mut widgets: Vec<WidgetSpec> = serde_json::from_str(widgets_json).unwrap_or_default();
    crate::widget::ids::repair(&mut widgets);
    widgets
}

fn row_to_turn(row: &rusqlite::Row<'_>) -> rusqlite::Result<TurnRecord> {
    let id: i64 = row.get(0)?;
    let lane_str: String = row.get(1)?;
    let status_str: String = row.get(2)?;
    let profile: String = row.get(3)?;
    let session_id: Option<String> = row.get(4)?;
    let conversation_id: i64 = row.get(5)?;
    let created_at_ms: i64 = row.get(6)?;
    let started_at_ms: Option<i64> = row.get(7)?;
    let finished_at_ms: Option<i64> = row.get(8)?;
    let request: String = row.get(9)?;
    let answer: String = row.get(10)?;
    let denied_json: String = row.get(11)?;
    let attachments_json: String = row.get(12)?;
    let fail_reason: Option<String> = row.get(13)?;
    let error_message: Option<String> = row.get(14)?;
    let suppressed_token: Option<String> = row.get(15)?;
    let widgets_json: String = row.get(16)?;
    let origin_str: String = row.get(17)?;
    let schedule_id: Option<i64> = row.get(18)?;
    let hidden: i64 = row.get(19)?;
    let caller: Option<String> = row.get(20)?;
    let project_slug: Option<String> = row.get(21)?;
    let status_notes_json: String = row.get(22)?;
    let pending_question_json: Option<String> = row.get(23)?;
    let tool_icons_json: String = row.get(24)?;
    let thread_hop: i64 = row.get(25)?;
    let origin_device_id: Option<String> = row.get(26)?;
    let origin_host: Option<String> = row.get(27)?;
    let origin_platform: Option<String> = row.get(28)?;
    let origin_location: Option<String> = row.get(29)?;
    let started_by_action: Option<String> = row.get(30)?;
    let asked_by_person: i64 = row.get(31)?;
    let widget_states_json: String = row.get(32)?;

    Ok(TurnRecord {
        id: id.max(0) as u64,
        lane: Lane::parse(&lane_str).unwrap_or(Lane::Thread),
        status: TurnStatus::parse(&status_str).unwrap_or(TurnStatus::Failed),
        profile,
        session_id,
        conversation_id: conversation_id.max(0) as u64,
        created_at_ms,
        started_at_ms,
        finished_at_ms,
        request,
        answer,
        denied: serde_json::from_str(&denied_json).unwrap_or_default(),
        attachments: serde_json::from_str(&attachments_json).unwrap_or_default(),
        fail_reason,
        error_message,
        suppressed_token,
        widgets: read_widgets(&widgets_json),
        origin: TurnOrigin::parse(&origin_str),
        schedule_id: schedule_id.map(|s| s.max(0) as u64),
        hidden: hidden != 0,
        caller,
        project_slug,
        status_notes: serde_json::from_str(&status_notes_json).unwrap_or_default(),
        pending_question: pending_question_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok()),
        tool_icons: serde_json::from_str(&tool_icons_json).unwrap_or_default(),
        thread_hop: u8::try_from(thread_hop.max(0)).unwrap_or(u8::MAX),
        origin_device_id,
        origin_host,
        origin_platform,
        origin_location,
        started_by_action,
        asked_by_person: asked_by_person != 0,
        widget_states: serde_json::from_str(&widget_states_json).unwrap_or_default(),
    })
}

const TURN_COLUMNS: &str = "id, lane, status, profile, session_id, conversation_id, \
    created_at, started_at, finished_at, request, answer, denied_json, attachments_json, \
    fail_reason, error_message, suppressed_token, widgets_json, origin, schedule_id, \
    hidden, caller, project_slug, status_notes_json, pending_question_json, \
    tool_icons_json, thread_hop, origin_device_id, origin_host, origin_platform, origin_location, \
    started_by_action, asked_by_person, widget_states_json";

/// Load the newest completed visible answer in `lane` (`None` searches across
/// all lanes).
pub fn load_last_for_lane(state_dir: &Path, lane: Option<Lane>) -> Result<Option<LastAnswer>> {
    Ok(last_turn_for_lane(state_dir, lane)?.map(LastAnswer::from))
}

/// The turn of [`load_last_for_lane`].
pub fn last_turn_for_lane(state_dir: &Path, lane: Option<Lane>) -> Result<Option<TurnRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    let turn = match lane {
        Some(lane) => conn
            .query_row(
                &format!(
                    "SELECT {TURN_COLUMNS} FROM turns
                     WHERE status = 'completed'
                       AND (length(trim(answer)) > 0 OR widgets_json != '[]')
                       AND hidden = 0
                       AND lane = ?1
                     ORDER BY id DESC LIMIT 1"
                ),
                params![lane.as_str()],
                row_to_turn,
            )
            .optional()?,
        None => conn
            .query_row(
                &format!(
                    "SELECT {TURN_COLUMNS} FROM turns
                     WHERE status = 'completed'
                       AND (length(trim(answer)) > 0 OR widgets_json != '[]')
                       AND hidden = 0
                     ORDER BY id DESC LIMIT 1"
                ),
                [],
                row_to_turn,
            )
            .optional()?,
    };
    Ok(turn)
}

/// Load the newest completed visible user-thread answer.
pub fn load_last(state_dir: &Path) -> Result<Option<LastAnswer>> {
    load_last_for_lane(state_dir, Some(Lane::Thread))
}

/// Filter for listing turns/tasks from `history.db`.
#[derive(Debug, Clone, Default)]
pub struct ListFilter {
    pub lane: Option<Lane>,
    pub status: Option<TurnStatus>,
    pub include_suppressed: bool,
    pub include_hidden: bool,
    pub project: Option<String>,
    pub limit: usize,
}

/// List recent turns matching `filter`, newest first.
pub fn list_turns(state_dir: &Path, filter: &ListFilter) -> Result<Vec<TurnRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let limit = filter.limit.clamp(1, 200) as i64;
    let lane_param = filter.lane.map(Lane::as_str);
    let status_param = filter.status.map(TurnStatus::as_str);
    let hide_suppressed = i64::from(filter.status.is_none() && !filter.include_suppressed);
    let show_hidden = i64::from(filter.include_hidden);
    let project_param = filter.project.as_deref();

    let mut stmt = conn.prepare(&format!(
        "SELECT {TURN_COLUMNS}
         FROM turns
         WHERE (?1 IS NULL OR lane = ?1)
           AND (?2 IS NULL OR status = ?2)
           AND (?3 = 0 OR status != 'suppressed')
           AND (?4 = 1 OR hidden = 0)
           AND (?5 IS NULL OR project_slug = ?5)
         ORDER BY id DESC
         LIMIT ?6"
    ))?;
    let rows = stmt.query_map(
        params![
            lane_param,
            status_param,
            hide_suppressed,
            show_hidden,
            project_param,
            limit
        ],
        row_to_turn,
    )?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Fetch one turn by ID.
pub fn get_turn(state_dir: &Path, id: u64) -> Result<Option<TurnRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    let turn = conn
        .query_row(
            &format!("SELECT {TURN_COLUMNS} FROM turns WHERE id = ?1"),
            params![id as i64],
            row_to_turn,
        )
        .optional()?;
    Ok(turn)
}

/// Lightweight check for whether turn `id` is marked `hidden = 1` without
/// reading large text/JSON columns.
pub fn is_turn_hidden(state_dir: &Path, id: u64) -> Result<bool> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(false);
    };
    let hidden: Option<i64> = conn
        .query_row(
            "SELECT hidden FROM turns WHERE id = ?1",
            params![id as i64],
            |r| r.get(0),
        )
        .optional()?;
    Ok(hidden.unwrap_or(0) != 0)
}

/// Batch-resolve the latest displayable turn ID for each schedule in `jobs`
/// using a single SQLite reader connection (eliminating N+1 connection opens).
///
/// Mirrors [`list_turns_for_schedule_job`]: prefers the newest completed turn
/// with non-empty `answer` or `widgets` among the latest 5 turns for each
/// schedule, falling back to the newest turn for that schedule, and falling
/// back to `origin = 'distill'` for distill jobs with zero linked turns.
pub fn latest_turn_ids_for_schedules(
    state_dir: &Path,
    jobs: &[ScheduleRecord],
) -> Result<std::collections::HashMap<u64, u64>> {
    let mut out = std::collections::HashMap::new();
    if jobs.is_empty() {
        return Ok(out);
    }
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(out);
    };

    let mut per_sched = conn.prepare(
        "SELECT id, status, trim(answer) != '', widgets_json != '' AND widgets_json != '[]'
         FROM turns
         WHERE schedule_id = ?1
           AND hidden = 0
         ORDER BY id DESC
         LIMIT 5",
    )?;

    let pick_latest = |rows: &[(u64, String, bool, bool)]| -> Option<u64> {
        rows.iter()
            .find(|(_, st, has_ans, has_widgets)| st == "completed" && (*has_ans || *has_widgets))
            .or_else(|| rows.first())
            .map(|(id, _, _, _)| *id)
    };

    let mut distill_latest: Option<Option<u64>> = None;

    for job in jobs {
        let mut candidates: Vec<(u64, String, bool, bool)> = Vec::new();
        let mapped = per_sched.query_map(params![job.id as i64], |r| {
            Ok((
                r.get::<_, i64>(0)? as u64,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? != 0,
                r.get::<_, i64>(3)? != 0,
            ))
        })?;
        for row in mapped {
            candidates.push(row?);
        }

        if let Some(id) = pick_latest(&candidates) {
            out.insert(job.id, id);
            continue;
        }

        let looks_distill = job.name.to_ascii_lowercase().contains("distill")
            || job.script.to_ascii_lowercase().contains("distill");
        if looks_distill {
            let cached = match distill_latest {
                Some(v) => v,
                None => {
                    let mut fb = conn.prepare(
                        "SELECT id, status, trim(answer) != '', widgets_json != '' AND widgets_json != '[]'
                         FROM turns
                         WHERE origin = 'distill'
                           AND hidden = 0
                         ORDER BY id DESC
                         LIMIT 5",
                    )?;
                    let mut fb_rows = Vec::new();
                    let mapped_fb = fb.query_map([], |r| {
                        Ok((
                            r.get::<_, i64>(0)? as u64,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)? != 0,
                            r.get::<_, i64>(3)? != 0,
                        ))
                    })?;
                    for row in mapped_fb {
                        fb_rows.push(row?);
                    }
                    let resolved = pick_latest(&fb_rows);
                    distill_latest = Some(resolved);
                    resolved
                }
            };
            if let Some(id) = cached {
                out.insert(job.id, id);
            }
        }
    }

    Ok(out)
}

/// List recent turns linked to `schedule_id`, newest first (`ORDER BY id DESC`).
///
/// When `schedule_id` has zero directly linked turns and the schedule row in
/// `schedules` is a distillation job (name or script references `distill`),
/// falls back to pre-existing `origin = 'distill'` turns so historical
/// `weekly-distill` runs remain inspectable.
pub fn list_turns_for_schedule(
    state_dir: &Path,
    schedule_id: u64,
    limit: usize,
) -> Result<Vec<TurnRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let cap = limit.clamp(1, 200) as i64;
    let mut stmt = conn.prepare(&format!(
        "SELECT {TURN_COLUMNS}
         FROM turns
         WHERE schedule_id = ?1
           AND hidden = 0
         ORDER BY id DESC
         LIMIT ?2"
    ))?;
    let rows = stmt.query_map(params![schedule_id as i64, cap], row_to_turn)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    if out.is_empty() {
        let is_distill: bool = conn
            .query_row(
                "SELECT (lower(name) LIKE '%distill%' OR lower(script) LIKE '%distill%')
                 FROM schedules WHERE id = ?1",
                params![schedule_id as i64],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0)
            != 0;
        if is_distill {
            let mut fallback = conn.prepare(&format!(
                "SELECT {TURN_COLUMNS}
                 FROM turns
                 WHERE origin = 'distill'
                   AND hidden = 0
                 ORDER BY id DESC
                 LIMIT ?1"
            ))?;
            let fb_rows = fallback.query_map(params![cap], row_to_turn)?;
            for row in fb_rows {
                out.push(row?);
            }
        }
    }
    Ok(out)
}

/// List recent turns belonging to a [`ScheduleRecord`], newest first, with
/// automatic `origin = 'distill'` fallback for distill jobs.
pub fn list_turns_for_schedule_job(
    state_dir: &Path,
    job: &ScheduleRecord,
    limit: usize,
) -> Result<Vec<TurnRecord>> {
    let turns = list_turns_for_schedule(state_dir, job.id, limit)?;
    if !turns.is_empty() {
        return Ok(turns);
    }
    let looks_distill = job.name.to_ascii_lowercase().contains("distill")
        || job.script.to_ascii_lowercase().contains("distill");
    if !looks_distill {
        return Ok(turns);
    }
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let cap = limit.clamp(1, 200) as i64;
    let mut stmt = conn.prepare(&format!(
        "SELECT {TURN_COLUMNS}
         FROM turns
         WHERE origin = 'distill'
           AND hidden = 0
         ORDER BY id DESC
         LIMIT ?1"
    ))?;
    let rows = stmt.query_map(params![cap], row_to_turn)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Load completed turns belonging to the same conversation as `target_id`,
/// ordered chronologically (`id ASC`) up to and including `target_id` (or the
/// whole thread when `include_later` is `true`). Never mixes `hidden = 0` and
/// `hidden = 1` turns in one thread.
pub fn conversation_turns(
    state_dir: &Path,
    target_id: u64,
    include_later: bool,
    max_turns: usize,
) -> Result<Vec<TurnRecord>> {
    conversation_page(state_dir, target_id, include_later, None, max_turns).map(|page| page.turns)
}

/// Whether a card started a turn with `action` in the conversation after turn
/// `after`.
pub fn has_later_turn_of_action(
    state_dir: &Path,
    conversation_id: u64,
    after: u64,
    action: &str,
) -> Result<bool> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(false);
    };
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns
         WHERE conversation_id = ?1 AND id > ?2 AND started_by_action = ?3)",
        params![conversation_id as i64, after as i64, action],
        |r| r.get(0),
    )?)
}

/// The turns of a conversation after turn `after` that show a card, `id ASC`.
pub fn later_turns_with_cards(
    state_dir: &Path,
    conversation_id: u64,
    after: u64,
) -> Result<Vec<TurnRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {TURN_COLUMNS}
         FROM turns
         WHERE conversation_id = ?1 AND id > ?2 AND widgets_json NOT IN ('', '[]')
         ORDER BY id ASC"
    ))?;
    let rows = stmt.query_map(params![conversation_id as i64, after as i64], row_to_turn)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Part of a conversation, `id ASC`.
#[derive(Debug, Clone, Default)]
pub struct ConversationPage {
    pub turns: Vec<TurnRecord>,
    /// There are older turns than these.
    pub has_more: bool,
}

impl ConversationPage {
    /// Leaves out the oldest turns until the rest fits into `max_bytes` of
    /// JSON. The newest one stays whatever its size, so that whoever goes back
    /// page by page always gets on.
    pub fn cut_to(&mut self, max_bytes: usize) -> serde_json::Result<()> {
        let mut bytes = 0;
        let mut first = self.turns.len();
        for (i, turn) in self.turns.iter().enumerate().rev() {
            bytes += serde_json::to_vec(turn)?.len() + 1;
            if bytes > max_bytes && first < self.turns.len() {
                break;
            }
            first = i;
        }
        if first > 0 {
            self.turns.drain(..first);
            self.has_more = true;
        }
        Ok(())
    }
}

/// [`conversation_turns`], of which only the newest `max_turns` (`0` = all) with an id below
/// `before`. The rest is not read.
pub fn conversation_page(
    state_dir: &Path,
    target_id: u64,
    include_later: bool,
    before: Option<u64>,
    max_turns: usize,
) -> Result<ConversationPage> {
    conversation_page_with(
        state_dir,
        target_id,
        include_later,
        before,
        max_turns,
        "'completed'",
    )
}

/// [`conversation_turns`] with the failed and cancelled ones, for a session that
/// has to know the whole conversation: a request that failed halfway still says
/// what the user wants, and its steps may have had an effect.
pub fn conversation_turns_for_replay(
    state_dir: &Path,
    target_id: u64,
    include_later: bool,
    max_turns: usize,
) -> Result<Vec<TurnRecord>> {
    conversation_page_with(
        state_dir,
        target_id,
        include_later,
        None,
        max_turns,
        "'completed', 'failed', 'cancelled'",
    )
    .map(|page| page.turns)
}

/// `statuses` goes into the SQL text: constants only.
fn conversation_page_with(
    state_dir: &Path,
    target_id: u64,
    include_later: bool,
    before: Option<u64>,
    max_turns: usize,
    statuses: &'static str,
) -> Result<ConversationPage> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(ConversationPage::default());
    };
    let target_meta: Option<(i64, i64)> = conn
        .query_row(
            "SELECT conversation_id, hidden FROM turns WHERE id = ?1",
            params![target_id as i64],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((root_cid, hidden_val)) = target_meta else {
        return Ok(ConversationPage::default());
    };
    let last = if include_later {
        i64::MAX
    } else {
        target_id as i64
    };
    let upper = before.map_or(last, |id| {
        last.min(i64::try_from(id).unwrap_or(i64::MAX).saturating_sub(1))
    });
    // One more than asked for tells whether there are more. A negative limit is none in SQLite.
    let row_limit = match max_turns {
        0 => -1,
        max => i64::try_from(max).unwrap_or(i64::MAX).saturating_add(1),
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {TURN_COLUMNS}
         FROM turns
         WHERE conversation_id = ?1
           AND id <= ?2
           AND status IN ({statuses})
           AND hidden = ?3
         ORDER BY id DESC
         LIMIT ?4"
    ))?;
    let rows = stmt.query_map(params![root_cid, upper, hidden_val, row_limit], row_to_turn)?;
    let mut turns = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let has_more = max_turns > 0 && turns.len() > max_turns;
    if has_more {
        turns.truncate(max_turns);
    }
    turns.reverse();
    Ok(ConversationPage { turns, has_more })
}

/// Project scope for [`query_distill_candidates`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DistillScope {
    /// All visible user-originated turns regardless of project tag.
    #[default]
    All,
    /// Only unscoped turns (`project_slug IS NULL`) for global memory distillation.
    GlobalOnly,
    /// Only turns tagged with a specific project slug.
    Project(String),
}

/// Eligible user-originated turns for `hey-computer distill`, plus how many
/// automated/scheduled turns were skipped in the same time window.
#[derive(Debug, Clone, Default)]
pub struct DistillCandidates {
    pub turns: Vec<TurnRecord>,
    pub skipped_scheduled_turns: usize,
}

/// Query completed visible user-thread turns (`lane = 'thread'`, `hidden = 0`,
/// `schedule_id IS NULL`, non-scheduled `origin`, no `suppressed_token`) since
/// `since_ms` filtered by `project_scope`, ordered chronologically (`id ASC`)
/// after selecting up to `limit` most recent turns.
pub fn query_distill_candidates(
    state_dir: &Path,
    since_ms: Option<i64>,
    limit: usize,
    project_scope: &DistillScope,
) -> Result<DistillCandidates> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(DistillCandidates::default());
    };
    let (scope_clause, scope_param): (&str, Option<&str>) = match project_scope {
        DistillScope::All => ("AND (?2 IS NULL OR 1 = 1)", None),
        DistillScope::GlobalOnly => ("AND project_slug IS NULL AND (?2 IS NULL OR 1 = 1)", None),
        DistillScope::Project(slug) => ("AND project_slug = ?2", Some(slug.as_str())),
    };
    let skipped: i64 = conn.query_row(
        &format!(
            "SELECT COUNT(*) FROM turns
             WHERE (?1 IS NULL OR created_at >= ?1)
               AND hidden = 0
               {scope_clause}
               AND status IN ('completed', 'suppressed')
               AND (schedule_id IS NOT NULL
                    OR origin IN ('schedule', 'schedule_script', 'distill')
                    OR lane != 'thread'
                    OR suppressed_token IS NOT NULL
                    OR status = 'suppressed')"
        ),
        params![since_ms, scope_param],
        |r| r.get(0),
    )?;
    let cap = limit.clamp(1, 500) as i64;
    let mut stmt = conn.prepare(&format!(
        "SELECT {TURN_COLUMNS} FROM turns
         WHERE lane = 'thread'
           AND status = 'completed'
           AND length(trim(answer)) > 0
           AND hidden = 0
           {scope_clause}
           AND schedule_id IS NULL
           AND origin NOT IN ('schedule', 'schedule_script', 'distill')
           AND suppressed_token IS NULL
           AND (?1 IS NULL OR created_at >= ?1)
         ORDER BY created_at DESC, id DESC
         LIMIT ?3"
    ))?;
    let rows = stmt.query_map(params![since_ms, scope_param, cap], row_to_turn)?;
    let mut turns = Vec::new();
    for row in rows {
        turns.push(row?);
    }
    turns.reverse();
    Ok(DistillCandidates {
        turns,
        skipped_scheduled_turns: skipped.max(0) as usize,
    })
}

fn migrate_legacy_meta_speak_state(conn: &Connection, state_dir: &Path) {
    if state_dir.join(SPEAK_STATE_FILE).exists() {
        return;
    }
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'speak_enabled'",
            [],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    if let Some(raw) = val {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "on" | "yes" => {
                let _ = save_speak_state(state_dir, true);
            }
            "0" | "false" | "off" | "no" => {
                let _ = save_speak_state(state_dir, false);
            }
            _ => {}
        }
    }
}

/// Read persisted runtime speak toggle (`<state_dir>/speak_enabled`), falling
/// back to `default_enabled` when absent.
pub fn load_speak_state(state_dir: &Path, default_enabled: bool) -> bool {
    let path = state_dir.join(SPEAK_STATE_FILE);
    match std::fs::read_to_string(path) {
        Ok(raw) => match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "on" | "yes" => true,
            "0" | "false" | "off" | "no" => false,
            _ => default_enabled,
        },
        Err(_) => default_enabled,
    }
}

/// Persist runtime speak toggle (`<state_dir>/speak_enabled`, mode `0600`).
pub fn save_speak_state(state_dir: &Path, enabled: bool) -> Result<()> {
    ensure_private_dir(state_dir)?;
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = state_dir.join(format!("{SPEAK_STATE_FILE}.{}.{n}.tmp", std::process::id()));
    let payload = if enabled { b"on\n" as &[u8] } else { b"off\n" };
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .with_context(|| format!("creating {}", tmp.display()))?;
        f.write_all(payload)?;
        f.flush()?;
    }
    let target = state_dir.join(SPEAK_STATE_FILE);
    if let Err(e) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("replacing {}", target.display()));
    }
    Ok(())
}

/// Today's local calendar date formatted as `YYYY-MM-DD` via `localtime_r`.
pub fn local_today_ymd() -> String {
    let secs = unix_timestamp_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        tzset();
        !libc::localtime_r(&secs, &mut tm).is_null()
    };
    if !ok {
        return "1970-01-01".to_string();
    }
    format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecallSort {
    Relevance,
    Recent,
}

#[derive(Debug, Clone)]
pub struct RecallOptions {
    pub query: Option<String>,
    pub lane: Option<Lane>,
    pub since_ms: Option<i64>,
    pub until_ms: Option<i64>,
    pub limit: usize,
    pub sort: RecallSort,
    pub match_any: bool,
    pub raw_fts: bool,
    pub user_only: bool,
    pub project: Option<String>,
}

impl Default for RecallOptions {
    fn default() -> Self {
        Self {
            query: None,
            lane: None,
            since_ms: None,
            until_ms: None,
            limit: 5,
            sort: RecallSort::Relevance,
            match_any: false,
            raw_fts: false,
            user_only: false,
            project: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RecallHit {
    pub id: u64,
    pub lane: Lane,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<u64>,
    #[serde(default)]
    pub origin: TurnOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<u64>,
    #[serde(default)]
    pub widget_count: usize,
    pub created_at_ms: i64,
    pub created_local: String,
    pub request: String,
    pub answer: String,
    pub req_snippet: String,
    pub ans_snippet: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
}

/// Build a safe FTS5 `MATCH` expression from free-form text, neutralizing
/// operators (`AND`/`OR`/`NOT`/`NEAR`), column filters (`foo:bar`), hyphens,
/// and unmatched quotes. Returns `None` when no searchable tokens remain.
pub fn build_fts_query(input: &str, match_any: bool) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        if chars[i] == '"' {
            // Look ahead for a matching closing quote.
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '"') {
                let end = i + 1 + rel_end;
                let phrase: String = chars[i + 1..end].iter().collect();
                let trimmed = phrase.trim();
                if trimmed.chars().any(char::is_alphanumeric) {
                    terms.push(format!("\"{}\"", trimmed.replace('"', "\"\"")));
                }
                i = end + 1;
                continue;
            }
            // Unmatched opening quote: drop it and continue scanning tokens.
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '"' {
            i += 1;
        }
        let raw: String = chars[start..i].iter().collect();
        let (prefix, core) = match raw.strip_suffix('*') {
            Some(rest) if !rest.is_empty() => (true, rest),
            _ => (false, raw.as_str()),
        };
        if !core.chars().any(char::is_alphanumeric) {
            continue;
        }
        let escaped = core.replace('"', "\"\"");
        if prefix {
            terms.push(format!("\"{escaped}\"*"));
        } else {
            terms.push(format!("\"{escaped}\""));
        }
    }

    if terms.is_empty() {
        None
    } else if match_any {
        Some(terms.join(" OR "))
    } else {
        Some(terms.join(" "))
    }
}

/// Search completed non-empty visible turns using FTS5 (or chronological scan
/// when no query is provided). Hidden turns (`hidden = 1`) are unconditionally
/// excluded regardless of `opts.user_only`.
pub fn recall(state_dir: &Path, opts: &RecallOptions) -> Result<Vec<RecallHit>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let limit = opts.limit.clamp(1, 50) as i64;
    let lane_param = opts.lane.map(Lane::as_str);
    let project_param = opts.project.as_deref();

    let raw_query = opts
        .query
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty());

    let user_only_flag = i64::from(opts.user_only);

    let Some(raw_query) = raw_query else {
        let mut stmt = conn.prepare(
            "SELECT id, lane, profile, conversation_id, origin, schedule_id, widgets_json,
                    created_at, request, answer, project_slug
             FROM turns
             WHERE status = 'completed'
               AND (length(trim(answer)) > 0 OR widgets_json != '[]')
               AND (?1 IS NULL OR lane = ?1)
               AND (?2 IS NULL OR created_at >= ?2)
               AND (?3 IS NULL OR created_at < ?3)
               AND (?4 = 0 OR (schedule_id IS NULL AND origin NOT IN ('schedule', 'schedule_script', 'distill') AND lane != 'restricted'))
               AND hidden = 0
               AND (?5 IS NULL OR project_slug = ?5)
             ORDER BY created_at DESC, id DESC
             LIMIT ?6",
        )?;
        let rows = stmt.query_map(
            params![
                lane_param,
                opts.since_ms,
                opts.until_ms,
                user_only_flag,
                project_param,
                limit
            ],
            |row| {
                let id: i64 = row.get(0)?;
                let lane_str: String = row.get(1)?;
                let profile: String = row.get(2)?;
                let conversation_id: i64 = row.get(3)?;
                let origin_str: String = row.get(4)?;
                let schedule_id: Option<i64> = row.get(5)?;
                let widgets_json: String = row.get(6)?;
                let created_at_ms: i64 = row.get(7)?;
                let request: String = row.get(8)?;
                let answer: String = row.get(9)?;
                let project_slug: Option<String> = row.get(10)?;
                let widgets: Vec<WidgetSpec> =
                    serde_json::from_str(&widgets_json).unwrap_or_default();
                let widget_count = widgets.len();
                let ans_snippet = if answer.trim().is_empty() && !widgets.is_empty() {
                    summarize_widgets(&widgets)
                } else {
                    truncate_chars(&answer, 240)
                };
                Ok(RecallHit {
                    id: id.max(0) as u64,
                    lane: Lane::parse(&lane_str).unwrap_or(Lane::Thread),
                    profile,
                    conversation_id: Some(conversation_id.max(0) as u64),
                    origin: TurnOrigin::parse(&origin_str),
                    schedule_id: schedule_id.map(|s| s.max(0) as u64),
                    widget_count,
                    created_at_ms,
                    created_local: format_local_timestamp(created_at_ms),
                    req_snippet: truncate_chars(&request, 120),
                    ans_snippet,
                    request,
                    answer,
                    score: None,
                    project_slug,
                })
            },
        )?;
        let mut hits = Vec::new();
        for row in rows {
            hits.push(row?);
        }
        return Ok(hits);
    };

    let fts_query = if opts.raw_fts {
        raw_query.to_string()
    } else {
        match build_fts_query(raw_query, opts.match_any) {
            Some(q) => q,
            None => return Ok(Vec::new()),
        }
    };

    let now_ms = unix_timestamp_ms();
    let order = match opts.sort {
        RecallSort::Relevance => "score ASC, t.created_at DESC, t.id DESC",
        RecallSort::Recent => "t.created_at DESC, t.id DESC",
    };
    let sql = format!(
        "SELECT
             t.id, t.lane, t.profile, t.conversation_id, t.origin, t.schedule_id, t.widgets_json,
             t.created_at, t.request, t.answer,
             snippet(turns_fts, 0, '«', '»', '…', 20) AS req_snippet,
             snippet(turns_fts, 1, '«', '»', '…', 48) AS ans_snippet,
             bm25(turns_fts, 1.5, 1.0)
               / (1.0 + (MAX(0, ?1 - t.created_at) / (86400000.0 * 30.0))) AS score,
             t.project_slug
         FROM turns_fts
         JOIN turns t ON t.id = turns_fts.rowid
         WHERE turns_fts MATCH ?2
           AND t.status = 'completed'
           AND length(trim(t.answer)) > 0
           AND (?3 IS NULL OR t.lane = ?3)
           AND (?4 IS NULL OR t.created_at >= ?4)
           AND (?5 IS NULL OR t.created_at < ?5)
           AND (?6 = 0 OR (t.schedule_id IS NULL AND t.origin NOT IN ('schedule', 'schedule_script', 'distill') AND t.lane != 'restricted'))
           AND t.hidden = 0
           AND (?7 IS NULL OR t.project_slug = ?7)
         ORDER BY {order}
         LIMIT ?8"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(
            params![
                now_ms,
                fts_query,
                lane_param,
                opts.since_ms,
                opts.until_ms,
                user_only_flag,
                project_param,
                limit
            ],
            |row| {
                let id: i64 = row.get(0)?;
                let lane_str: String = row.get(1)?;
                let profile: String = row.get(2)?;
                let conversation_id: i64 = row.get(3)?;
                let origin_str: String = row.get(4)?;
                let schedule_id: Option<i64> = row.get(5)?;
                let widgets_json: String = row.get(6)?;
                let created_at_ms: i64 = row.get(7)?;
                let request: String = row.get(8)?;
                let answer: String = row.get(9)?;
                let req_snippet: String = row.get(10)?;
                let ans_snippet: String = row.get(11)?;
                let score: f64 = row.get(12)?;
                let project_slug: Option<String> = row.get(13)?;
                let widget_count = serde_json::from_str::<Vec<serde_json::Value>>(&widgets_json)
                    .map(|v| v.len())
                    .unwrap_or(0);
                Ok(RecallHit {
                    id: id.max(0) as u64,
                    lane: Lane::parse(&lane_str).unwrap_or(Lane::Thread),
                    profile,
                    conversation_id: Some(conversation_id.max(0) as u64),
                    origin: TurnOrigin::parse(&origin_str),
                    schedule_id: schedule_id.map(|s| s.max(0) as u64),
                    widget_count,
                    created_at_ms,
                    created_local: format_local_timestamp(created_at_ms),
                    request,
                    answer,
                    req_snippet,
                    ans_snippet,
                    score: Some(score),
                    project_slug,
                })
            },
        )
        .context("running FTS5 recall query")?;
    let mut hits = Vec::new();
    for row in rows {
        hits.push(row?);
    }
    Ok(hits)
}

/// Parse a human time bound (`24h`, `7d`, `2w`, `today`, `yesterday`, or
/// `YYYY-MM-DD` at local midnight) into Unix epoch milliseconds.
pub fn parse_time_spec(spec: &str, now_ms: i64) -> Result<i64> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        bail!("time specification is empty");
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "today" {
        return local_midnight_ms(now_ms, 0);
    }
    if lower == "yesterday" {
        return local_midnight_ms(now_ms, -1);
    }
    if let Some((num_str, unit)) = lower
        .len()
        .checked_sub(1)
        .map(|split| lower.split_at(split))
        && matches!(unit, "m" | "h" | "d" | "w")
        && let Ok(n) = num_str.parse::<i64>()
        && n >= 0
    {
        let mult_ms: i64 = match unit {
            "m" => 60_000,
            "h" => 3_600_000,
            "d" => 86_400_000,
            "w" => 7 * 86_400_000,
            _ => unreachable!(),
        };
        return Ok(now_ms.saturating_sub(n.saturating_mul(mult_ms)));
    }

    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() == 3
        && let (Ok(year), Ok(month), Ok(day)) = (
            parts[0].parse::<i32>(),
            parts[1].parse::<i32>(),
            parts[2].parse::<i32>(),
        )
        && (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
    {
        return local_date_to_ms(year, month, day);
    }

    bail!(
        "unrecognized time `{spec}` (expected e.g. 24h, 7d, 2w, today, yesterday, or YYYY-MM-DD)"
    );
}

/// Parse an `--until` time bound: relative specs (`24h`, `7d`) behave like
/// [`parse_time_spec`], while calendar dates (`today`, `yesterday`,
/// `YYYY-MM-DD`) resolve to `00:00:00` of the **next** local day so
/// `created_at < ?until` includes the entire named calendar day.
pub fn parse_until_time_spec(spec: &str, now_ms: i64) -> Result<i64> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        bail!("time specification is empty");
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "today" {
        return local_midnight_ms(now_ms, 1);
    }
    if lower == "yesterday" {
        return local_midnight_ms(now_ms, 0);
    }
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() == 3
        && let (Ok(year), Ok(month), Ok(day)) = (
            parts[0].parse::<i32>(),
            parts[1].parse::<i32>(),
            parts[2].parse::<i32>(),
        )
        && (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
    {
        return local_date_end_to_ms(year, month, day);
    }
    parse_time_spec(spec, now_ms)
}

/// Parse a single calendar day (`today`, `yesterday`, or `YYYY-MM-DD`) into
/// `[start_ms, end_ms)` spanning local `00:00:00` through `23:59:59.999`.
pub fn parse_day_range(spec: &str, now_ms: i64) -> Result<(i64, i64)> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        bail!("date specification is empty (expected `today`, `yesterday`, or `YYYY-MM-DD`)");
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "today" {
        return Ok((local_midnight_ms(now_ms, 0)?, local_midnight_ms(now_ms, 1)?));
    }
    if lower == "yesterday" {
        return Ok((
            local_midnight_ms(now_ms, -1)?,
            local_midnight_ms(now_ms, 0)?,
        ));
    }
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() == 3
        && let (Ok(year), Ok(month), Ok(day)) = (
            parts[0].parse::<i32>(),
            parts[1].parse::<i32>(),
            parts[2].parse::<i32>(),
        )
        && (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
    {
        return Ok((
            local_date_to_ms(year, month, day)?,
            local_date_end_to_ms(year, month, day)?,
        ));
    }
    bail!("unrecognized date `{spec}` (expected `today`, `yesterday`, or `YYYY-MM-DD`)");
}

unsafe extern "C" {
    fn tzset();
}

fn local_midnight_ms(now_ms: i64, day_offset: i32) -> Result<i64> {
    let secs = (now_ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        tzset();
        if libc::localtime_r(&secs, &mut tm).is_null() {
            bail!("localtime_r failed");
        }
        tm.tm_hour = 0;
        tm.tm_min = 0;
        tm.tm_sec = 0;
        tm.tm_mday += day_offset;
        tm.tm_isdst = -1;
        let t = libc::mktime(&mut tm);
        if t == -1 {
            bail!("mktime failed");
        }
        Ok((t as i64) * 1000)
    }
}

fn local_date_to_ms(year: i32, month: i32, day: i32) -> Result<i64> {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = year - 1900;
    tm.tm_mon = month - 1;
    tm.tm_mday = day;
    tm.tm_isdst = -1;
    let t = unsafe {
        tzset();
        libc::mktime(&mut tm)
    };
    if t == -1 || tm.tm_year != year - 1900 || tm.tm_mon != month - 1 || tm.tm_mday != day {
        bail!("invalid calendar date {year:04}-{month:02}-{day:02}");
    }
    Ok((t as i64) * 1000)
}

fn local_date_end_to_ms(year: i32, month: i32, day: i32) -> Result<i64> {
    // Validate the calendar date first so `2027-02-31` is rejected.
    let _ = local_date_to_ms(year, month, day)?;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = year - 1900;
    tm.tm_mon = month - 1;
    tm.tm_mday = day + 1;
    tm.tm_isdst = -1;
    let t = unsafe {
        tzset();
        libc::mktime(&mut tm)
    };
    if t == -1 {
        bail!("invalid calendar date {year:04}-{month:02}-{day:02}");
    }
    Ok((t as i64) * 1000)
}

/// Format a Unix epoch ms timestamp as `YYYY-MM-DD HH:MM` in local time.
pub fn format_local_timestamp(epoch_ms: i64) -> String {
    let secs = (epoch_ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        tzset();
        !libc::localtime_r(&secs, &mut tm).is_null()
    };
    if !ok {
        return format!("{epoch_ms}");
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}

/// Escape `<` / `>` and strip control/bidi characters (keeping `\n` and `\t`)
/// so recalled text cannot break out of `<untrusted_recall>` delimiters.
pub fn sanitize_recall_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_bidi_or_bad_control(c) {
            continue;
        }
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

pub(crate) fn is_bidi_or_bad_control(c: char) -> bool {
    if c.is_control() && !matches!(c, '\n' | '\t') {
        return true;
    }
    matches!(
        c,
        '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{061C}'
            | '\u{FEFF}'
    )
}

/// Drop what a reader does not see and a model reads all the same: control
/// characters but `\n` and `\t`, bidi controls, and characters without a
/// width. For text of another machine that goes into a prompt as it is, with
/// its `<` and `>`.
pub(crate) fn strip_invisible(text: &str) -> String {
    text.chars()
        .filter(|&c| !is_bidi_or_bad_control(c) && !is_zero_width(c))
        .collect()
}

/// Joiners, invisible operators, variation selectors and tag characters. The
/// last two can carry a whole hidden text.
pub(crate) fn is_zero_width(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200D}'
            | '\u{2060}'..='\u{2064}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

fn truncate_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((idx, _)) => format!("{}…", text[..idx].trim_end()),
        None => text.to_string(),
    }
}

fn summarize_widgets(widgets: &[WidgetSpec]) -> String {
    let titles: Vec<String> = widgets
        .iter()
        .map(|w| compact_single_line(&w.title, 200))
        .filter(|t| !t.is_empty())
        .collect();
    if titles.is_empty() {
        format!("[{} widget(s)]", widgets.len())
    } else {
        truncate_chars(&format!("[widget: {}]", titles.join(", ")), 200)
    }
}

/// Text of a card (its title, its kind) for a line that Computer reads: in
/// quotes, on one line and cut, so that it can neither end the line nor look
/// like anything but a value.
pub fn quote_widget_text(text: &str) -> String {
    const MAX_CHARS: usize = 120;
    format!(
        "{:?}",
        compact_single_line(&sanitize_recall_text(text), MAX_CHARS)
    )
}

/// Format a compact relative duration string between `target_ms` and `now_ms`.
/// Past timestamps yield e.g. `"now"`, `"4m"`, `"2h"`, `"3d"`, `"2w"`; future
/// timestamps yield e.g. `"in <1m"`, `"in 14m"`, `"in 2h"`, `"in 3d"`.
pub fn format_relative_time(target_ms: i64, now_ms: i64) -> String {
    let diff_ms = target_ms - now_ms;
    if diff_ms > 0 {
        let secs = diff_ms / 1000;
        if secs < 60 {
            return "in <1m".to_string();
        }
        let mins = secs / 60;
        if mins < 60 {
            return format!("in {mins}m");
        }
        let hours = mins / 60;
        if hours < 48 {
            return format!("in {hours}h");
        }
        let days = hours / 24;
        if days < 14 {
            return format!("in {days}d");
        }
        return format!("in {}w", days / 7);
    }

    let ago_secs = (-diff_ms) / 1000;
    if ago_secs < 60 {
        return "now".to_string();
    }
    let mins = ago_secs / 60;
    if mins < 60 {
        return format!("{mins}m");
    }
    let hours = mins / 60;
    if hours < 24 {
        return format!("{hours}h");
    }
    let days = hours / 24;
    if days < 14 {
        return format!("{days}d");
    }
    if days < 60 {
        return format!("{}w", days / 7);
    }
    let full = format_local_timestamp(target_ms);
    full.get(..10).unwrap_or(&full).to_string()
}

/// Format a past timestamp as `"just now"`, `"4m ago"`, `"2h ago"`, `"3d ago"`,
/// or a local date for older runs (used in `schedule list/show --json`).
pub fn format_relative_ago(target_ms: i64, now_ms: i64) -> String {
    let ago_secs = (now_ms - target_ms).max(0) / 1000;
    if ago_secs < 60 {
        return "just now".to_string();
    }
    let mins = ago_secs / 60;
    if mins < 60 {
        return format!("{mins}m ago");
    }
    let hours = mins / 60;
    if hours < 48 {
        return format!("{hours}h ago");
    }
    let days = hours / 24;
    if days < 14 {
        return format!("{days}d ago");
    }
    if days < 60 {
        return format!("{}w ago", days / 7);
    }
    let full = format_local_timestamp(target_ms);
    full.get(..10).unwrap_or(&full).to_string()
}

/// Format recall hits for text output, wrapped in `<untrusted_recall>` by
/// default for prompt-injection hygiene.
pub fn format_recall_output(
    hits: &[RecallHit],
    full: bool,
    max_chars: usize,
    plain: bool,
) -> String {
    if hits.is_empty() {
        return if plain {
            "No matching history.".to_string()
        } else {
            "<untrusted_recall>\nNo matching history.\n</untrusted_recall>".to_string()
        };
    }

    let mut body = String::new();
    for (idx, hit) in hits.iter().enumerate() {
        if idx > 0 {
            body.push_str("\n---\n");
        }
        let root_conv = hit.conversation_id.unwrap_or(hit.id);
        let profile_part = if hit.profile.is_empty() {
            String::new()
        } else {
            format!(" profile={}", hit.profile)
        };
        let widgets_part = if hit.widget_count > 0 {
            format!(" widgets={}", hit.widget_count)
        } else {
            String::new()
        };
        body.push_str(&format!(
            "[#{} {} conv={} lane={} origin={}{}{}]\n",
            hit.id,
            hit.created_local,
            root_conv,
            hit.lane,
            hit.origin.as_str(),
            profile_part,
            widgets_part
        ));
        let (req, ans) = if full {
            (
                truncate_chars(&hit.request, max_chars),
                truncate_chars(&hit.answer, max_chars),
            )
        } else {
            (hit.req_snippet.clone(), hit.ans_snippet.clone())
        };
        if plain {
            body.push_str(&format!("Q: {req}\nA: {ans}\n"));
        } else {
            body.push_str(&format!(
                "Q: {}\nA: {}\n",
                sanitize_recall_text(&req),
                sanitize_recall_text(&ans)
            ));
        }
    }

    if plain {
        body.trim_end().to_string()
    } else {
        format!("<untrusted_recall>\n{}</untrusted_recall>", body)
    }
}

/// Load a single turn (`full_thread = false`) or its full chronological
/// conversation thread (`full_thread = true`) and format it wrapped in
/// `<untrusted_recall>` with [`sanitize_recall_text`] unless `plain` is set.
pub fn format_recall_thread(
    state_dir: &Path,
    turn_id: u64,
    full_thread: bool,
    max_chars: usize,
    plain: bool,
) -> Result<Option<String>> {
    let turns = if full_thread {
        let mut thread = conversation_turns(state_dir, turn_id, true, 0)?;
        if thread.is_empty()
            && let Some(single) = get_turn(state_dir, turn_id)?
        {
            thread.push(single);
        }
        thread
    } else {
        match get_turn(state_dir, turn_id)? {
            Some(turn) => vec![turn],
            None => Vec::new(),
        }
    };
    if turns.is_empty() {
        return Ok(None);
    }

    let mut body = String::new();
    for (idx, turn) in turns.iter().enumerate() {
        if idx > 0 {
            body.push_str("\n---\n");
        }
        let root_conv = turn.conversation_id;
        let profile_part = if turn.profile.is_empty() {
            String::new()
        } else {
            format!(" profile={}", turn.profile)
        };
        let widgets_part = if !turn.widgets.is_empty() {
            format!(" widgets={}", turn.widgets.len())
        } else {
            String::new()
        };
        let status_part = if turn.status != TurnStatus::Completed {
            format!(" status={}", turn.status)
        } else {
            String::new()
        };
        body.push_str(&format!(
            "[#{} {} conv={} lane={} origin={}{}{}{}]\n",
            turn.id,
            format_local_timestamp(turn.created_at_ms),
            root_conv,
            turn.lane,
            turn.origin.as_str(),
            profile_part,
            widgets_part,
            status_part
        ));
        let req = if max_chars > 0 {
            truncate_chars(&turn.request, max_chars)
        } else {
            turn.request.clone()
        };
        let ans_raw = if !turn.answer.trim().is_empty() {
            turn.answer.clone()
        } else if !turn.widgets.is_empty() {
            summarize_widgets(&turn.widgets)
        } else if let Some(err) = &turn.error_message {
            format!("[error: {err}]")
        } else if let Some(tok) = &turn.suppressed_token {
            format!("[suppressed: {tok}]")
        } else {
            String::new()
        };
        let ans = if max_chars > 0 {
            truncate_chars(&ans_raw, max_chars)
        } else {
            ans_raw
        };
        if plain {
            body.push_str(&format!("Q: {req}\nA: {ans}\n"));
        } else {
            body.push_str(&format!(
                "Q: {}\nA: {}\n",
                sanitize_recall_text(&req),
                sanitize_recall_text(&ans)
            ));
        }
    }

    if plain {
        Ok(Some(body.trim_end().to_string()))
    } else {
        Ok(Some(format!(
            "<untrusted_recall>\n{body}</untrusted_recall>"
        )))
    }
}

/// Options for [`history_feed`].
#[derive(Debug, Clone)]
pub struct HistoryFeedOptions {
    pub query: Option<String>,
    pub lane: Option<Lane>,
    pub since_ms: Option<i64>,
    pub limit: usize,
    pub no_threads: bool,
    pub include_failed: bool,
    pub include_suppressed: bool,
    pub include_hidden: bool,
    pub project: Option<String>,
}

impl Default for HistoryFeedOptions {
    fn default() -> Self {
        Self {
            query: None,
            lane: None,
            since_ms: None,
            limit: 60,
            no_threads: false,
            include_failed: false,
            include_suppressed: false,
            include_hidden: false,
            project: None,
        }
    }
}

/// Compact representation of an active or queued thread for Rofi / UI feeds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct HistoryActiveThread {
    pub id: u64,
    pub conversation_id: u64,
    pub lane: Lane,
    pub status: TurnStatus,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    pub created_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<i64>,
    pub elapsed_secs: u64,
    pub title: String,
    pub request: String,
    pub origin: TurnOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_origin: Option<TurnOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_question: Option<PendingQuestion>,
}

/// Compact single-line sanitized past conversation or turn entry for Rofi / UI feeds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct HistoryItem {
    pub id: u64,
    pub conversation_id: u64,
    pub turn_count: usize,
    pub lane: Lane,
    pub status: TurnStatus,
    pub origin: TurnOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_origin: Option<TurnOrigin>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_name: Option<String>,
    pub created_at_ms: i64,
    pub created_local: String,
    pub created_date: String,
    pub relative_time: String,
    pub title: String,
    pub request_preview: String,
    pub answer_preview: String,
    pub widget_count: usize,
    pub has_answer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    /// The conversation has an answer that nobody has opened on any device.
    /// `turn_seen` takes the mark away. With `no_threads` it is about this turn alone.
    #[serde(default, skip_serializing_if = "is_false")]
    pub unseen: bool,
    /// The turn of the conversation that ended last has failed. `status` does not say so without
    /// `include_failed`: then the item is about the newest turn with an answer.
    #[serde(default, skip_serializing_if = "is_false")]
    pub failed: bool,
}

/// The most of [`HistoryFeed::older_unseen`].
pub const MAX_OLDER_UNSEEN: usize = 20;

/// In place of the condition of the query for `HistoryFeed::items`, whose last one is `(?6, ?7)`.
const OLDER_UNSEEN: &str = "WHERE rn = 1
                   AND (created_at, id) < (?6, ?7)
                   AND EXISTS(SELECT 1 FROM turns u
                              WHERE u.unseen = 1 AND u.conversation_id = conv_id)";

/// Puts what was finished and not seen in front of the rest, and leaves the
/// order of both by time. The feed itself stays in the order of time, because
/// its clients make a heading for each day on the way.
pub fn unseen_first(items: &mut [HistoryItem]) {
    items.sort_by_key(|item| !item.unseen);
}

/// Single-shot read-only SQLite feed returned by `hey-computer history --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryFeed {
    pub now_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(alias = "active_tasks")]
    pub active_threads: Vec<HistoryActiveThread>,
    /// The newest `limit` conversations.
    pub items: Vec<HistoryItem>,
    /// Older ones than `items` that have an answer nobody has opened, the newest first and no more
    /// than [`MAX_OLDER_UNSEEN`]. They are not in `items`, because a run of a schedule that nobody
    /// opens stays unseen, and enough of them would leave no room for what somebody just read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub older_unseen: Vec<HistoryItem>,
}

/// Collapse whitespace, strip control/bidi chars, and truncate to `max` chars
/// for safe single-line Rofi / terminal display (never emits `\0` or `\x1f`).
pub fn compact_single_line(raw: &str, max: usize) -> String {
    let mut cleaned = String::with_capacity(raw.len().min(max * 4));
    let mut prev_space = true;
    for ch in raw.chars() {
        if is_bidi_or_bad_control(ch) || ch == '\x1f' {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                cleaned.push(' ');
                prev_space = true;
            }
        } else {
            cleaned.push(ch);
            prev_space = false;
        }
    }
    truncate_chars(cleaned.trim(), max)
}

fn extract_markdown_heading(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let hashes = trimmed.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with([' ', '\t']) {
            let heading = trimmed[hashes..].trim().trim_end_matches('#').trim();
            if !heading.is_empty() {
                return Some(compact_single_line(heading, 84));
            }
        }
        break;
    }
    None
}

fn strip_collector_output_block(text: &str) -> &str {
    match text.find("<untrusted_collector_output>") {
        Some(idx) => text[..idx].trim_end(),
        None => text,
    }
}

fn derive_history_title(
    origin: TurnOrigin,
    schedule_name: Option<&str>,
    root_request: &str,
    answer: &str,
    widgets: &[WidgetSpec],
) -> String {
    if let Some(sched) = schedule_name {
        if let Some(heading) = extract_markdown_heading(answer) {
            return heading;
        }
        return crate::scheduler::humanize_schedule_name(sched);
    }
    if origin == TurnOrigin::Distill {
        if let Some(heading) = extract_markdown_heading(answer) {
            return heading;
        }
        return "Memory & Skill Distillation".to_string();
    }
    if crate::notify_filter::is_notification_enrichment_prompt(root_request) {
        return crate::notify_filter::format_notification_title(root_request, 84)
            .unwrap_or_else(|| "Notification Draft".to_string());
    }
    if matches!(origin, TurnOrigin::Schedule | TurnOrigin::ScheduleScript)
        && let Some(heading) = extract_markdown_heading(answer)
    {
        return heading;
    }
    let req = compact_single_line(strip_collector_output_block(root_request), 84);
    if !req.is_empty() {
        return req;
    }
    if let Some(heading) = extract_markdown_heading(answer) {
        return heading;
    }
    if let Some(w) = widgets.first()
        && !w.title.trim().is_empty()
    {
        return compact_single_line(&w.title, 84);
    }
    "(untitled)".to_string()
}

fn derive_answer_preview(
    status: TurnStatus,
    answer: &str,
    widgets: &[WidgetSpec],
    error_message: Option<&str>,
    fail_reason: Option<&str>,
    suppressed_token: Option<&str>,
) -> String {
    if !answer.trim().is_empty() {
        // Before cutting: half of a `**bold**` could not be read as Markdown any more.
        return compact_single_line(&markdown_reformed::plain_text(answer), 180);
    }
    if !widgets.is_empty() {
        return compact_single_line(&summarize_widgets(widgets), 180);
    }
    match status {
        TurnStatus::Failed | TurnStatus::Cancelled => {
            let detail = error_message.or(fail_reason).unwrap_or(status.as_str());
            compact_single_line(detail, 140)
        }
        TurnStatus::Suppressed => compact_single_line(
            &format!(
                "suppressed ({})",
                suppressed_token.unwrap_or("HEARTBEAT_OK")
            ),
            140,
        ),
        _ => String::new(),
    }
}

/// Fast single-shot read-only SQLite feed of active/queued threads plus
/// chronological (thread-collapsed) or FTS5-matched past history items.
pub fn history_feed(state_dir: &Path, opts: &HistoryFeedOptions) -> Result<HistoryFeed> {
    let now_ms = unix_timestamp_ms();
    let raw_query = opts
        .query
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_string);

    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(HistoryFeed {
            older_unseen: Vec::new(),
            now_ms,
            query: raw_query,
            active_threads: Vec::new(),
            items: Vec::new(),
        });
    };

    let show_hidden = i64::from(opts.include_hidden);
    let project_param = opts.project.as_deref();

    // 1. Active & queued threads (`needs_attention` -> `running` -> `queued`).
    let mut active_threads = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT t.id, t.conversation_id, t.lane, t.status, t.profile, t.created_at,
                    t.started_at, t.request, t.origin, t.schedule_id, s.name, t.project_slug,
                    t.status_notes_json, t.pending_question_json,
                    (SELECT root.request FROM turns root
                     WHERE root.conversation_id = t.conversation_id
                       AND root.hidden = t.hidden
                     ORDER BY root.id ASC LIMIT 1) AS root_request,
                    (SELECT root.origin FROM turns root
                     WHERE root.conversation_id = t.conversation_id
                       AND root.hidden = t.hidden
                     ORDER BY root.id ASC LIMIT 1) AS root_origin
             FROM turns t
             LEFT JOIN schedules s ON s.id = t.schedule_id
             WHERE t.status IN ('queued', 'running', 'needs_attention')
               AND (?1 = 1 OR t.hidden = 0)
               AND (?2 IS NULL OR t.project_slug = ?2)
             ORDER BY CASE t.status
                          WHEN 'needs_attention' THEN 0
                          WHEN 'running' THEN 1
                          ELSE 2
                      END ASC,
                      t.id ASC
             LIMIT 20",
        )?;
        let rows = stmt.query_map(params![show_hidden, project_param], |row| {
            let id: i64 = row.get(0)?;
            let conversation_id: i64 = row.get(1)?;
            let lane_str: String = row.get(2)?;
            let status_str: String = row.get(3)?;
            let profile: String = row.get(4)?;
            let created_at_ms: i64 = row.get(5)?;
            let started_at_ms: Option<i64> = row.get(6)?;
            let request: String = row.get(7)?;
            let origin_str: String = row.get(8)?;
            let schedule_id: Option<i64> = row.get(9)?;
            let schedule_name: Option<String> = row.get(10)?;
            let project_slug: Option<String> = row.get(11)?;
            let status_notes_json: String = row.get(12)?;
            let pending_question_json: Option<String> = row.get(13)?;
            let root_request: Option<String> = row.get(14)?;
            let root_origin_str: Option<String> = row.get(15)?;

            let origin = TurnOrigin::parse(&origin_str);
            let root_origin = root_origin_str.as_deref().map(TurnOrigin::parse);
            let ref_ms = started_at_ms.unwrap_or(created_at_ms);
            let elapsed_secs = ((now_ms - ref_ms).max(0) / 1000) as u64;
            let title_source = root_request.as_deref().unwrap_or(&request);
            let is_notif = crate::notify_filter::is_notification_enrichment_prompt(&request);
            let title = if let Some(ref sname) = schedule_name {
                crate::scheduler::humanize_schedule_name(sname)
            } else if is_notif {
                crate::notify_filter::format_notification_title(&request, 84)
                    .unwrap_or_else(|| "Notification Draft".to_string())
            } else {
                compact_single_line(strip_collector_output_block(title_source), 84)
            };
            let req_clean = if is_notif {
                crate::notify_filter::format_notification_preview(&request, 240)
                    .unwrap_or_else(|| title.clone())
            } else {
                compact_single_line(strip_collector_output_block(&request), 240)
            };
            let status_notes: Vec<StatusNote> =
                serde_json::from_str(&status_notes_json).unwrap_or_default();
            let latest_status = status_notes
                .last()
                .map(|n| compact_single_line(&n.text, 240))
                .filter(|s| !s.is_empty());
            let pending_question = pending_question_json
                .as_deref()
                .and_then(|raw| serde_json::from_str::<PendingQuestion>(raw).ok());

            Ok(HistoryActiveThread {
                id: id.max(0) as u64,
                conversation_id: conversation_id.max(0) as u64,
                lane: Lane::parse(&lane_str).unwrap_or(Lane::Thread),
                status: TurnStatus::parse(&status_str).unwrap_or(TurnStatus::Running),
                profile,
                project_slug,
                created_at_ms,
                started_at_ms,
                elapsed_secs,
                title,
                request: req_clean,
                origin,
                root_origin,
                schedule_id: schedule_id.map(|v| v.max(0) as u64),
                schedule_name,
                latest_status,
                pending_question,
            })
        })?;
        for row in rows {
            active_threads.push(row?);
        }
    }

    let limit = opts.limit.clamp(1, 200) as i64;
    let lane_param = opts.lane.map(Lane::as_str);

    // 2. History items: FTS5 search when query is provided, else chronological (optionally thread-collapsed).
    let mut items = Vec::new();
    let mut older_unseen = Vec::new();
    if let Some(ref q) = raw_query {
        if let Some(fts_query) = build_fts_query(q, false) {
            let sql = if opts.no_threads {
                "SELECT t.id, t.conversation_id AS conv_id, 1 AS turn_count,
                        t.lane, t.status, t.origin, t.profile, t.schedule_id, s.name,
                        t.created_at, t.request, t.request AS root_request, t.answer,
                        t.widgets_json, t.error_message, t.fail_reason, t.suppressed_token,
                        t.project_slug,
                        COALESCE(
                            (SELECT root.origin FROM turns root
                             WHERE root.conversation_id = t.conversation_id
                               AND root.hidden = 0
                             ORDER BY root.id ASC LIMIT 1),
                            t.origin
                        ) AS root_origin,
                        bm25(turns_fts, 1.5, 1.0)
                          / (1.0 + (MAX(0, ?1 - t.created_at) / (86400000.0 * 30.0))) AS score
                 FROM turns_fts
                 JOIN turns t ON t.id = turns_fts.rowid
                 LEFT JOIN schedules s ON s.id = t.schedule_id
                 WHERE turns_fts MATCH ?2
                   AND t.status = 'completed'
                   AND length(trim(t.answer)) > 0
                   AND (?3 IS NULL OR t.lane = ?3)
                   AND (?4 IS NULL OR t.created_at >= ?4)
                   AND t.hidden = 0
                   AND (?5 IS NULL OR t.project_slug = ?5)
                 ORDER BY score ASC, t.created_at DESC, t.id DESC
                 LIMIT ?6"
            } else {
                "WITH scored AS (
                     SELECT t.id, t.conversation_id AS conv_id,
                            t.lane, t.status, t.origin, t.profile, t.schedule_id,
                            s.name AS schedule_name,
                            t.created_at, t.request, t.answer,
                            t.widgets_json, t.error_message, t.fail_reason, t.suppressed_token,
                            t.project_slug,
                            bm25(turns_fts, 1.5, 1.0)
                              / (1.0 + (MAX(0, ?1 - t.created_at) / (86400000.0 * 30.0))) AS score
                     FROM turns_fts
                     JOIN turns t ON t.id = turns_fts.rowid
                     LEFT JOIN schedules s ON s.id = t.schedule_id
                     WHERE turns_fts MATCH ?2
                       AND t.status = 'completed'
                       AND length(trim(t.answer)) > 0
                       AND (?3 IS NULL OR t.lane = ?3)
                       AND (?4 IS NULL OR t.created_at >= ?4)
                       AND t.hidden = 0
                       AND (?5 IS NULL OR t.project_slug = ?5)
                 ),
                 ranked AS (
                     SELECT *,
                            ROW_NUMBER() OVER (
                                PARTITION BY conv_id
                                ORDER BY score ASC, created_at DESC, id DESC
                            ) AS rn
                     FROM scored
                 )
                 SELECT r.id, r.conv_id,
                        COALESCE(
                            (SELECT COUNT(*) FROM turns ct
                             WHERE ct.conversation_id = r.conv_id
                               AND ct.hidden = 0
                               AND ct.status = 'completed'
                               AND (length(trim(ct.answer)) > 0 OR ct.widgets_json != '[]')),
                            1
                        ) AS turn_count,
                        r.lane, r.status, r.origin, r.profile, r.schedule_id, r.schedule_name,
                        r.created_at, r.request,
                        COALESCE(
                            (SELECT root.request FROM turns root
                             WHERE root.conversation_id = r.conv_id
                               AND root.hidden = 0
                             ORDER BY root.id ASC LIMIT 1),
                            r.request
                        ) AS root_request,
                        r.answer, r.widgets_json, r.error_message, r.fail_reason,
                        r.suppressed_token, r.project_slug,
                        COALESCE(
                            (SELECT root.origin FROM turns root
                             WHERE root.conversation_id = r.conv_id
                               AND root.hidden = 0
                             ORDER BY root.id ASC LIMIT 1),
                            r.origin
                        ) AS root_origin
                 FROM ranked r
                 WHERE r.rn = 1
                 ORDER BY r.score ASC, r.created_at DESC, r.id DESC
                 LIMIT ?6"
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt
                .query_map(
                    params![
                        now_ms,
                        fts_query,
                        lane_param,
                        opts.since_ms,
                        project_param,
                        limit
                    ],
                    |row| row_to_history_item(row, now_ms),
                )
                .context("running FTS5 history feed query")?;
            for row in rows {
                items.push(row?);
            }
        }
    } else {
        let status_clause = if opts.include_suppressed {
            "((t.status = 'completed' AND (length(trim(t.answer)) > 0 OR t.widgets_json != '[]')) \
              OR t.status IN ('failed', 'cancelled', 'suppressed'))"
        } else if opts.include_failed {
            "((t.status = 'completed' AND (length(trim(t.answer)) > 0 OR t.widgets_json != '[]')) \
              OR t.status IN ('failed', 'cancelled'))"
        } else {
            "(t.status = 'completed' AND (length(trim(t.answer)) > 0 OR t.widgets_json != '[]'))"
        };

        let sql = if opts.no_threads {
            format!(
                "SELECT t.id, t.conversation_id AS conv_id, 1 AS turn_count,
                        t.lane, t.status, t.origin, t.profile, t.schedule_id, s.name,
                        t.created_at, t.request, t.request AS root_request, t.answer,
                        t.widgets_json, t.error_message, t.fail_reason, t.suppressed_token,
                        t.project_slug, t.origin AS root_origin
                 FROM turns t
                 LEFT JOIN schedules s ON s.id = t.schedule_id
                 WHERE {status_clause}
                   AND (?1 IS NULL OR t.lane = ?1)
                   AND (?2 IS NULL OR t.created_at >= ?2)
                   AND (?3 = 1 OR t.hidden = 0)
                   AND (?4 IS NULL OR t.project_slug = ?4)
                   AND t.conversation_id NOT IN (
                       SELECT conversation_id FROM turns
                       WHERE status IN ('queued', 'running', 'needs_attention')
                         AND hidden = 0
                   )
                 ORDER BY t.created_at DESC, t.id DESC
                 LIMIT ?5"
            )
        } else {
            format!(
                "WITH filtered AS (
                     SELECT t.id, t.conversation_id AS conv_id,
                            t.lane, t.status, t.origin, t.profile, t.schedule_id,
                            s.name AS schedule_name,
                            t.created_at, t.request, t.answer, t.widgets_json,
                            t.error_message, t.fail_reason, t.suppressed_token,
                            t.project_slug AS project_slug,
                            ROW_NUMBER() OVER (
                                PARTITION BY t.conversation_id
                                ORDER BY t.id DESC
                            ) AS rn,
                            COUNT(*) OVER (
                                PARTITION BY t.conversation_id
                            ) AS turn_count,
                            FIRST_VALUE(t.request) OVER (
                                PARTITION BY t.conversation_id
                                ORDER BY t.id ASC
                            ) AS root_request,
                            FIRST_VALUE(t.origin) OVER (
                                PARTITION BY t.conversation_id
                                ORDER BY t.id ASC
                            ) AS root_origin
                     FROM turns t
                     LEFT JOIN schedules s ON s.id = t.schedule_id
                     WHERE {status_clause}
                       AND (?1 IS NULL OR t.lane = ?1)
                       AND (?2 IS NULL OR t.created_at >= ?2)
                       AND (?3 = 1 OR t.hidden = 0)
                       AND (?4 IS NULL OR t.project_slug = ?4)
                       AND t.conversation_id NOT IN (
                           SELECT conversation_id FROM turns
                           WHERE status IN ('queued', 'running', 'needs_attention')
                             AND hidden = 0
                       )
                 )
                 SELECT id, conv_id, turn_count, lane, status, origin, profile,
                        schedule_id, schedule_name, created_at, request, root_request,
                        answer, widgets_json, error_message, fail_reason, suppressed_token,
                        project_slug, root_origin
                 FROM filtered
                 WHERE rn = 1
                 ORDER BY created_at DESC, id DESC
                 LIMIT ?5"
            )
        };
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![lane_param, opts.since_ms, show_hidden, project_param, limit],
            |row| row_to_history_item(row, now_ms),
        )?;
        for row in rows {
            items.push(row?);
        }
        if !opts.no_threads
            && items.len() as i64 == limit
            && let Some(last) = items.last()
        {
            let sql = sql.replace("WHERE rn = 1", OLDER_UNSEEN);
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(
                params![
                    lane_param,
                    opts.since_ms,
                    show_hidden,
                    project_param,
                    MAX_OLDER_UNSEEN as i64,
                    last.created_at_ms,
                    last.id as i64
                ],
                |row| row_to_history_item(row, now_ms),
            )?;
            older_unseen = rows.collect::<rusqlite::Result<_>>()?;
        }
    }
    mark_history_items(&conn, &mut items, opts.no_threads)?;
    mark_history_items(&conn, &mut older_unseen, opts.no_threads)?;

    Ok(HistoryFeed {
        now_ms,
        query: raw_query,
        active_threads,
        items,
        older_unseen,
    })
}

/// Return recently completed visible human threads (`lane = 'thread'`,
/// `hidden = 0`, `status = 'completed'`, `finished_at >= since_ms`), grouped by
/// `conversation_id` and ordered by `MAX(finished_at) DESC`. `warm` is set to
/// `false` so `Conductor` can enrich it from its live warm-session pool.
pub fn recent_visible_threads(
    state_dir: &Path,
    limit: usize,
    since_ms: i64,
) -> Result<Vec<RecentThreadSummary>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let cap = limit.clamp(1, 200) as i64;
    let mut stmt = conn.prepare(
        "WITH thread_turns AS (
             SELECT t.id, t.conversation_id, t.profile, t.project_slug, t.request,
                    t.answer, t.widgets_json, t.origin, t.schedule_id,
                    t.finished_at, s.name AS schedule_name,
                    ROW_NUMBER() OVER (
                        PARTITION BY t.conversation_id
                        ORDER BY COALESCE(t.finished_at, 0) DESC, t.id DESC
                    ) AS rn,
                    COUNT(*) OVER (
                        PARTITION BY t.conversation_id
                    ) AS turn_count,
                    FIRST_VALUE(t.request) OVER (
                        PARTITION BY t.conversation_id
                        ORDER BY t.id ASC
                    ) AS root_request
             FROM turns t
             LEFT JOIN schedules s ON s.id = t.schedule_id
             WHERE t.lane = 'thread'
               AND t.hidden = 0
               AND t.status = 'completed'
         )
         SELECT conversation_id, id, profile, project_slug, origin, schedule_name,
                root_request, answer, widgets_json, finished_at, turn_count
         FROM thread_turns
         WHERE rn = 1
           AND finished_at IS NOT NULL
           AND finished_at >= ?1
         ORDER BY finished_at DESC, id DESC
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![since_ms, cap], |row| {
        let conversation_id: i64 = row.get(0)?;
        let latest_turn_id: i64 = row.get(1)?;
        let profile: String = row.get(2)?;
        let project_slug: Option<String> = row.get(3)?;
        let origin_str: String = row.get(4)?;
        let schedule_name: Option<String> = row.get(5)?;
        let root_request: String = row.get(6)?;
        let answer: String = row.get(7)?;
        let widgets_json: String = row.get(8)?;
        let finished_at_ms: i64 = row.get(9)?;
        let turn_count: i64 = row.get(10)?;

        let origin = TurnOrigin::parse(&origin_str);
        let widgets: Vec<WidgetSpec> = serde_json::from_str(&widgets_json).unwrap_or_default();
        let title = derive_history_title(
            origin,
            schedule_name.as_deref(),
            &root_request,
            &answer,
            &widgets,
        );
        let answer_preview =
            derive_answer_preview(TurnStatus::Completed, &answer, &widgets, None, None, None);

        Ok(RecentThreadSummary {
            conversation_id: conversation_id.max(0) as u64,
            latest_turn_id: latest_turn_id.max(0) as u64,
            profile: (!profile.is_empty()).then_some(profile),
            project_slug,
            title,
            answer_preview,
            finished_at_ms,
            warm: false,
            turn_count: turn_count.max(1) as usize,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn row_to_history_item(row: &rusqlite::Row<'_>, now_ms: i64) -> rusqlite::Result<HistoryItem> {
    let id: i64 = row.get(0)?;
    let conv_id: i64 = row.get(1)?;
    let turn_count: i64 = row.get(2)?;
    let lane_str: String = row.get(3)?;
    let status_str: String = row.get(4)?;
    let origin_str: String = row.get(5)?;
    let profile: String = row.get(6)?;
    let schedule_id: Option<i64> = row.get(7)?;
    let schedule_name: Option<String> = row.get(8)?;
    let created_at_ms: i64 = row.get(9)?;
    let request: String = row.get(10)?;
    let root_request: String = row.get(11)?;
    let answer: String = row.get(12)?;
    let widgets_json: String = row.get(13)?;
    let error_message: Option<String> = row.get(14)?;
    let fail_reason: Option<String> = row.get(15)?;
    let suppressed_token: Option<String> = row.get(16)?;
    let project_slug: Option<String> = row.get(17)?;
    let root_origin_str: Option<String> = row.get(18)?;

    let status = TurnStatus::parse(&status_str).unwrap_or(TurnStatus::Failed);
    let origin = TurnOrigin::parse(&origin_str);
    let root_origin = root_origin_str.as_deref().map(TurnOrigin::parse);
    let widgets: Vec<WidgetSpec> = serde_json::from_str(&widgets_json).unwrap_or_default();
    let widget_count = widgets.len();
    let created_local = format_local_timestamp(created_at_ms);
    let created_date = created_local
        .get(..10)
        .unwrap_or(&created_local)
        .to_string();
    let title = derive_history_title(
        origin,
        schedule_name.as_deref(),
        &root_request,
        &answer,
        &widgets,
    );
    let request_preview = if crate::notify_filter::is_notification_enrichment_prompt(&request) {
        crate::notify_filter::format_notification_preview(&request, 140)
            .unwrap_or_else(|| title.clone())
    } else if schedule_id.is_some()
        || matches!(origin, TurnOrigin::Schedule | TurnOrigin::ScheduleScript)
    {
        compact_single_line(strip_collector_output_block(&request), 140)
    } else {
        compact_single_line(&request, 140)
    };
    let answer_preview = derive_answer_preview(
        status,
        &answer,
        &widgets,
        error_message.as_deref(),
        fail_reason.as_deref(),
        suppressed_token.as_deref(),
    );
    let has_answer = !answer.trim().is_empty() || widget_count > 0;
    let error_preview = if matches!(status, TurnStatus::Failed | TurnStatus::Cancelled) {
        Some(compact_single_line(
            error_message
                .as_deref()
                .or(fail_reason.as_deref())
                .unwrap_or(status.as_str()),
            140,
        ))
    } else {
        None
    };

    Ok(HistoryItem {
        id: id.max(0) as u64,
        conversation_id: conv_id.max(0) as u64,
        turn_count: turn_count.max(1) as usize,
        lane: Lane::parse(&lane_str).unwrap_or(Lane::Thread),
        status,
        origin,
        root_origin,
        profile,
        schedule_id: schedule_id.map(|v| v.max(0) as u64),
        schedule_name,
        created_at_ms,
        created_local,
        created_date,
        relative_time: format_relative_time(created_at_ms, now_ms),
        title,
        request_preview,
        answer_preview,
        widget_count,
        has_answer,
        error_preview,
        project_slug,
        unseen: false,
        failed: status == TurnStatus::Failed,
    })
}

/// `HistoryItem::unseen` and `failed` of conversations, for which one look at
/// the row that stands for a conversation is not enough. Nor is it for the
/// preview when another turn has answered that row: it has only words for programs.
fn mark_history_items(
    conn: &Connection,
    items: &mut [HistoryItem],
    no_threads: bool,
) -> Result<()> {
    let mut unseen = conn.prepare(if no_threads {
        "SELECT EXISTS(SELECT 1 FROM turns WHERE id = ?1 AND unseen = 1)"
    } else {
        "SELECT EXISTS(SELECT 1 FROM turns WHERE conversation_id = ?1 AND unseen = 1)"
    })?;
    let mut last_status = conn.prepare(
        "SELECT status FROM turns
         WHERE conversation_id = ?1
           AND status IN ('completed', 'failed', 'cancelled')
         ORDER BY finished_at DESC, id DESC
         LIMIT 1",
    )?;
    let mut answer_of =
        conn.prepare("SELECT answer FROM turns WHERE id = ?1 AND conversation_id = ?2")?;
    for item in items {
        if let Some(by) = taken_by(&item.answer_preview) {
            let answer: Option<String> = answer_of
                .query_row([by as i64, item.conversation_id as i64], |r| r.get(0))
                .optional()?;
            let answer = answer.unwrap_or_default();
            item.answer_preview =
                derive_answer_preview(TurnStatus::Completed, &answer, &[], None, None, None);
        }
        let about = if no_threads {
            item.id
        } else {
            item.conversation_id
        };
        item.unseen = unseen.query_row([about as i64], |r| r.get(0))?;
        if !no_threads {
            let last: Option<String> = last_status
                .query_row([item.conversation_id as i64], |r| r.get(0))
                .optional()?;
            item.failed = last.as_deref() == Some(TurnStatus::Failed.as_str());
        }
    }
    Ok(())
}

/// How scheduled job failures are delivered.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FailureDeliver {
    #[default]
    Notify,
    Log,
    Silent,
}

impl FailureDeliver {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Notify => "notify",
            Self::Log => "log",
            Self::Silent => "silent",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "notify" => Some(Self::Notify),
            "log" => Some(Self::Log),
            "silent" => Some(Self::Silent),
            _ => None,
        }
    }
}

impl fmt::Display for FailureDeliver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One row from the `schedules` table (schema v3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ScheduleRecord {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    #[serde(default)]
    pub managed: bool,
    pub schedule_spec: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub script: String,
    pub no_agent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppress_token: Option<String>,
    pub failure_deliver: FailureDeliver,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_runs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    pub run_count: u64,
    pub consecutive_failures: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Input fields for creating a scheduled job.
#[derive(Debug, Clone)]
pub struct NewSchedule {
    pub name: String,
    pub schedule_spec: String,
    pub prompt: String,
    pub profile: String,
    pub script: String,
    pub no_agent: bool,
    pub suppress_token: Option<String>,
    pub failure_deliver: FailureDeliver,
    pub max_runs: Option<u64>,
    pub expires_at: Option<i64>,
    pub next_run_at: i64,
}

/// Patch fields for editing an existing scheduled job.
#[derive(Debug, Default, Clone)]
pub struct SchedulePatch {
    pub schedule_spec: Option<String>,
    pub next_run_at: Option<Option<i64>>,
    pub prompt: Option<String>,
    pub profile: Option<String>,
    pub script: Option<String>,
    pub no_agent: Option<bool>,
    pub suppress_token: Option<Option<String>>,
    pub failure_deliver: Option<FailureDeliver>,
    pub max_runs: Option<Option<u64>>,
    pub expires_at: Option<Option<i64>>,
}

const SCHEDULE_COLUMNS: &str = "id, name, enabled, schedule_spec, prompt, profile, script, \
    no_agent, suppress_token, failure_deliver, max_runs, expires_at, run_count, \
    consecutive_failures, next_run_at, last_run_at, last_status, last_error, \
    created_at, updated_at, managed";

fn row_to_schedule(row: &rusqlite::Row<'_>) -> rusqlite::Result<ScheduleRecord> {
    let id: i64 = row.get(0)?;
    let name: String = row.get(1)?;
    let enabled: i64 = row.get(2)?;
    let schedule_spec: String = row.get(3)?;
    let prompt: String = row.get(4)?;
    let profile: String = row.get(5)?;
    let script: String = row.get(6)?;
    let no_agent: i64 = row.get(7)?;
    let suppress_token: Option<String> = row.get(8)?;
    let failure_deliver_str: String = row.get(9)?;
    let max_runs: Option<i64> = row.get(10)?;
    let expires_at: Option<i64> = row.get(11)?;
    let run_count: i64 = row.get(12)?;
    let consecutive_failures: i64 = row.get(13)?;
    let next_run_at: Option<i64> = row.get(14)?;
    let last_run_at: Option<i64> = row.get(15)?;
    let last_status: Option<String> = row.get(16)?;
    let last_error: Option<String> = row.get(17)?;
    let created_at: i64 = row.get(18)?;
    let updated_at: i64 = row.get(19)?;
    let managed: i64 = row.get(20).unwrap_or(0);
    Ok(ScheduleRecord {
        id: id.max(0) as u64,
        name,
        enabled: enabled != 0,
        managed: managed != 0,
        schedule_spec,
        prompt,
        profile,
        script,
        no_agent: no_agent != 0,
        suppress_token,
        failure_deliver: FailureDeliver::parse(&failure_deliver_str).unwrap_or_default(),
        max_runs: max_runs.map(|v| v.max(0) as u64),
        expires_at,
        run_count: run_count.max(0) as u64,
        consecutive_failures: consecutive_failures.max(0) as u64,
        next_run_at,
        last_run_at,
        last_status,
        last_error,
        created_at,
        updated_at,
    })
}

fn open_migrated_writer(state_dir: &Path) -> Result<Connection> {
    let mut conn = open_writer_connection(state_dir)?;
    migrate(&mut conn)?;
    tighten_db_permissions(state_dir);
    Ok(conn)
}

fn lookup_schedule(conn: &Connection, id_or_name: &str) -> Result<Option<ScheduleRecord>> {
    if let Ok(id) = id_or_name.parse::<u64>()
        && let Some(row) = conn
            .query_row(
                &format!("SELECT {SCHEDULE_COLUMNS} FROM schedules WHERE id = ?1"),
                params![id as i64],
                row_to_schedule,
            )
            .optional()?
    {
        return Ok(Some(row));
    }
    let row = conn
        .query_row(
            &format!("SELECT {SCHEDULE_COLUMNS} FROM schedules WHERE name = ?1"),
            params![id_or_name],
            row_to_schedule,
        )
        .optional()?;
    Ok(row)
}

/// List scheduled jobs directly from `history.db` (read-only; works when daemon is stopped).
pub fn list_schedules(state_dir: &Path, include_disabled: bool) -> Result<Vec<ScheduleRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let sql = if include_disabled {
        format!("SELECT {SCHEDULE_COLUMNS} FROM schedules ORDER BY enabled DESC, id ASC")
    } else {
        format!(
            "SELECT {SCHEDULE_COLUMNS} FROM schedules WHERE enabled = 1 ORDER BY next_run_at ASC, id ASC"
        )
    };
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], row_to_schedule)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Fetch one scheduled job by numeric ID or exact name (read-only).
pub fn get_schedule(state_dir: &Path, id_or_name: &str) -> Result<Option<ScheduleRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    lookup_schedule(&conn, id_or_name)
}

/// Insert a new scheduled job, enforcing `max_jobs`. If a non-managed disabled
/// one-shot or expired job with the same `name` already exists, reuses and
/// reactivates that row cleanly so recurring voice reminders do not collide on
/// `UNIQUE(name)`.
pub fn create_schedule(
    state_dir: &Path,
    spec: &NewSchedule,
    max_jobs: usize,
) -> Result<ScheduleRecord> {
    let conn = open_migrated_writer(state_dir)?;
    let now_ms = unix_timestamp_ms();
    if let Some(existing) = lookup_schedule(&conn, &spec.name)? {
        let existing_one_shot = crate::scheduler::ScheduleSpec::parse(&existing.schedule_spec)
            .map(|s| s.is_one_shot())
            .unwrap_or(false);
        let replaceable = !existing.managed
            && !existing.enabled
            && (existing_one_shot || existing.last_status.as_deref() == Some("expired"));
        if replaceable {
            conn.execute(
                "UPDATE schedules
                 SET enabled = 1,
                     schedule_spec = ?2,
                     prompt = ?3,
                     profile = ?4,
                     script = ?5,
                     no_agent = ?6,
                     suppress_token = ?7,
                     failure_deliver = ?8,
                     max_runs = ?9,
                     expires_at = ?10,
                     run_count = 0,
                     consecutive_failures = 0,
                     next_run_at = ?11,
                     last_run_at = NULL,
                     last_status = NULL,
                     last_error = NULL,
                     updated_at = ?12
                 WHERE id = ?1",
                params![
                    existing.id as i64,
                    spec.schedule_spec,
                    spec.prompt,
                    spec.profile,
                    spec.script,
                    i64::from(spec.no_agent),
                    spec.suppress_token,
                    spec.failure_deliver.as_str(),
                    spec.max_runs.map(|v| v as i64),
                    spec.expires_at,
                    spec.next_run_at,
                    now_ms,
                ],
            )?;
            return lookup_schedule(&conn, &existing.id.to_string())?
                .context("reactivated schedule could not be read back");
        }
    }

    let active_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM schedules WHERE enabled = 1 OR managed = 1",
        [],
        |r| r.get(0),
    )?;
    if active_count as usize >= max_jobs {
        bail!("maximum number of scheduled jobs reached (scheduler.max_jobs = {max_jobs})");
    }
    let total_count: i64 = conn.query_row("SELECT COUNT(*) FROM schedules", [], |r| r.get(0))?;
    if total_count as usize >= max_jobs {
        let _ = conn.execute(
            "DELETE FROM schedules WHERE id IN (
                 SELECT id FROM schedules
                 WHERE managed = 0 AND enabled = 0
                 ORDER BY updated_at ASC
                 LIMIT ?1
             )",
            params![(total_count as usize + 1 - max_jobs) as i64],
        );
    }
    conn.execute(
        "INSERT INTO schedules (
            name, enabled, managed, schedule_spec, prompt, profile, script, no_agent,
            suppress_token, failure_deliver, max_runs, expires_at, next_run_at,
            created_at, updated_at
        ) VALUES (?1, 1, 0, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
        params![
            spec.name,
            spec.schedule_spec,
            spec.prompt,
            spec.profile,
            spec.script,
            i64::from(spec.no_agent),
            spec.suppress_token,
            spec.failure_deliver.as_str(),
            spec.max_runs.map(|v| v as i64),
            spec.expires_at,
            spec.next_run_at,
            now_ms,
        ],
    )
    .with_context(|| format!("creating schedule `{}`", spec.name))?;
    let id = conn.last_insert_rowid() as u64;
    lookup_schedule(&conn, &id.to_string())?.context("created schedule could not be read back")
}

/// Reconcile declarative `[scheduler.jobs.<name>]` definitions into `history.db`
/// (`managed = 1`), preserving `run_count` and `last_run_at` across daemon
/// restarts and removing stale `managed = 1` entries no longer in `config.toml`.
pub fn sync_managed_schedules(
    state_dir: &Path,
    jobs: &std::collections::BTreeMap<String, crate::config::ScheduledJobConfig>,
    now_ms: i64,
) -> Result<()> {
    if jobs.is_empty() {
        let Some(reader) = open_reader_connection(state_dir)? else {
            return Ok(());
        };
        let has_managed: bool = reader.query_row(
            "SELECT EXISTS(SELECT 1 FROM schedules WHERE managed = 1)",
            [],
            |r| r.get(0),
        )?;
        drop(reader);
        if !has_managed {
            return Ok(());
        }
    }

    let mut conn = open_migrated_writer(state_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let existing_managed: Vec<String> = {
        let mut stmt = tx.prepare("SELECT name FROM schedules WHERE managed = 1")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        out
    };
    for old_name in existing_managed {
        if !jobs.contains_key(&old_name) {
            tx.execute(
                "DELETE FROM schedules WHERE managed = 1 AND name = ?1",
                params![old_name],
            )?;
        }
    }

    for (name, cfg) in jobs {
        let spec_trimmed = cfg.schedule.trim();
        let parsed = crate::scheduler::ScheduleSpec::parse(spec_trimmed)?;
        let fresh_next = if cfg.enabled {
            Some(parsed.first_run_after(now_ms)?)
        } else {
            None
        };
        let profile = if cfg.profile == "default" {
            ""
        } else {
            cfg.profile.as_str()
        };
        let existing = lookup_schedule(&tx, name)?;
        match existing {
            Some(cur) => {
                let keep_next = cfg.enabled
                    && cur.enabled
                    && cur.schedule_spec == spec_trimmed
                    && cur.next_run_at.is_some_and(|t| t > now_ms);
                let next_run_at = if keep_next {
                    cur.next_run_at
                } else {
                    fresh_next
                };
                tx.execute(
                    "UPDATE schedules
                     SET enabled = ?2,
                         managed = 1,
                         schedule_spec = ?3,
                         prompt = ?4,
                         profile = ?5,
                         script = ?6,
                         no_agent = ?7,
                         suppress_token = ?8,
                         failure_deliver = ?9,
                         max_runs = NULL,
                         expires_at = NULL,
                         next_run_at = ?10,
                         updated_at = ?11
                     WHERE id = ?1",
                    params![
                        cur.id as i64,
                        i64::from(cfg.enabled),
                        spec_trimmed,
                        cfg.prompt,
                        profile,
                        cfg.script,
                        i64::from(cfg.no_agent),
                        cfg.suppress_token,
                        cfg.failure_deliver.as_str(),
                        next_run_at,
                        now_ms,
                    ],
                )?;
            }
            None => {
                tx.execute(
                    "INSERT INTO schedules (
                        name, enabled, managed, schedule_spec, prompt, profile, script,
                        no_agent, suppress_token, failure_deliver, next_run_at,
                        created_at, updated_at
                    ) VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
                    params![
                        name,
                        i64::from(cfg.enabled),
                        spec_trimmed,
                        cfg.prompt,
                        profile,
                        cfg.script,
                        i64::from(cfg.no_agent),
                        cfg.suppress_token,
                        cfg.failure_deliver.as_str(),
                        fresh_next,
                        now_ms,
                    ],
                )?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

/// Apply partial edits to a scheduled job.
pub fn update_schedule(
    state_dir: &Path,
    id_or_name: &str,
    patch: &SchedulePatch,
) -> Result<ScheduleRecord> {
    let conn = open_migrated_writer(state_dir)?;
    let Some(mut job) = lookup_schedule(&conn, id_or_name)? else {
        bail!("schedule `{id_or_name}` not found");
    };
    if let Some(s) = &patch.schedule_spec {
        job.schedule_spec = s.clone();
    }
    if let Some(next) = patch.next_run_at {
        job.next_run_at = next;
    }
    if let Some(p) = &patch.prompt {
        job.prompt = p.clone();
    }
    if let Some(p) = &patch.profile {
        job.profile = p.clone();
    }
    if let Some(s) = &patch.script {
        job.script = s.clone();
    }
    if let Some(n) = patch.no_agent {
        job.no_agent = n;
    }
    if let Some(tok) = &patch.suppress_token {
        job.suppress_token = tok.clone();
    }
    if let Some(fd) = patch.failure_deliver {
        job.failure_deliver = fd;
    }
    if let Some(mr) = patch.max_runs {
        job.max_runs = mr;
    }
    if let Some(exp) = patch.expires_at {
        job.expires_at = exp;
    }
    if job.prompt.trim().is_empty() && job.script.trim().is_empty() {
        bail!("schedule must keep a non-empty --prompt, --script, or both");
    }
    let now_ms = unix_timestamp_ms();
    conn.execute(
        "UPDATE schedules
         SET schedule_spec = ?2,
             prompt = ?3,
             profile = ?4,
             script = ?5,
             no_agent = ?6,
             suppress_token = ?7,
             failure_deliver = ?8,
             max_runs = ?9,
             expires_at = ?10,
             next_run_at = ?11,
             updated_at = ?12
         WHERE id = ?1",
        params![
            job.id as i64,
            job.schedule_spec,
            job.prompt,
            job.profile,
            job.script,
            i64::from(job.no_agent),
            job.suppress_token,
            job.failure_deliver.as_str(),
            job.max_runs.map(|v| v as i64),
            job.expires_at,
            job.next_run_at,
            now_ms,
        ],
    )?;
    lookup_schedule(&conn, &job.id.to_string())?.context("updated schedule could not be read back")
}

/// Enable (resume) or disable (pause) a scheduled job.
pub fn set_schedule_enabled(
    state_dir: &Path,
    id_or_name: &str,
    enabled: bool,
    next_run_at: Option<i64>,
) -> Result<ScheduleRecord> {
    let conn = open_migrated_writer(state_dir)?;
    let Some(job) = lookup_schedule(&conn, id_or_name)? else {
        bail!("schedule `{id_or_name}` not found");
    };
    if job.prompt.trim().is_empty() && job.script.trim().is_empty() {
        bail!("schedule must keep a non-empty --prompt, --script, or both");
    }
    let now_ms = unix_timestamp_ms();
    conn.execute(
        "UPDATE schedules
         SET enabled = ?2,
             next_run_at = ?3,
             consecutive_failures = CASE WHEN ?2 = 1 THEN 0 ELSE consecutive_failures END,
             updated_at = ?4
         WHERE id = ?1",
        params![job.id as i64, i64::from(enabled), next_run_at, now_ms],
    )?;
    lookup_schedule(&conn, &job.id.to_string())?.context("updated schedule could not be read back")
}

/// Delete a scheduled job by numeric ID or exact name.
pub fn delete_schedule(state_dir: &Path, id_or_name: &str) -> Result<Option<ScheduleRecord>> {
    let conn = open_migrated_writer(state_dir)?;
    let Some(job) = lookup_schedule(&conn, id_or_name)? else {
        return Ok(None);
    };
    if job.managed {
        bail!(
            "schedule `{}` is managed by config.toml (use `schedule pause` or remove it from config)",
            job.name
        );
    }
    conn.execute(
        "DELETE FROM schedules WHERE id = ?1",
        params![job.id as i64],
    )?;
    Ok(Some(job))
}

/// Update `widgets_json` on an existing persisted turn in `history.db`.
pub fn update_turn_widgets(state_dir: &Path, turn_id: i64, widgets: &[WidgetSpec]) -> Result<()> {
    let conn = open_migrated_writer(state_dir)?;
    let widgets_json = widgets_to_store(widgets.to_vec()).context("serializing turn widgets")?;
    let changed = conn.execute(
        "UPDATE turns SET widgets_json = ?2 WHERE id = ?1",
        params![turn_id, widgets_json],
    )?;
    tighten_db_permissions(state_dir);
    if changed == 0 {
        bail!("turn #{turn_id} not found");
    }
    Ok(())
}

/// Return all enabled schedules whose `next_run_at <= now_ms`.
pub fn due_schedules(state_dir: &Path, now_ms: i64) -> Result<Vec<ScheduleRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {SCHEDULE_COLUMNS}
         FROM schedules
         WHERE enabled = 1 AND next_run_at IS NOT NULL AND next_run_at <= ?1
         ORDER BY next_run_at ASC, id ASC"
    ))?;
    let rows = stmt.query_map(params![now_ms], row_to_schedule)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Earliest `next_run_at` among enabled jobs, for sleeping efficiently.
pub fn next_schedule_wake_ms(state_dir: &Path) -> Result<Option<i64>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    let next: Option<i64> = conn.query_row(
        "SELECT MIN(next_run_at) FROM schedules WHERE enabled = 1 AND next_run_at IS NOT NULL",
        [],
        |r| r.get(0),
    )?;
    Ok(next)
}

pub fn advance_schedule_next_run(
    state_dir: &Path,
    id: u64,
    next_run_at: Option<i64>,
    now_ms: i64,
) -> Result<()> {
    let conn = open_migrated_writer(state_dir)?;
    conn.execute(
        "UPDATE schedules SET next_run_at = ?2, updated_at = ?3 WHERE id = ?1",
        params![id as i64, next_run_at, now_ms],
    )?;
    Ok(())
}

pub fn disable_expired_schedule(state_dir: &Path, id: u64, now_ms: i64) -> Result<()> {
    let conn = open_migrated_writer(state_dir)?;
    conn.execute(
        "UPDATE schedules
         SET enabled = 0, next_run_at = NULL, last_status = 'expired', updated_at = ?2
         WHERE id = ?1",
        params![id as i64, now_ms],
    )?;
    Ok(())
}

/// Disable any enabled schedule whose `expires_at <= now_ms`, even when its
/// `next_run_at` is after `expires_at` or `NULL`.
pub fn sweep_expired_schedules(state_dir: &Path, now_ms: i64) -> Result<usize> {
    let Some(reader) = open_reader_connection(state_dir)? else {
        return Ok(0);
    };
    let has_expired: bool = reader.query_row(
        "SELECT EXISTS(SELECT 1 FROM schedules WHERE enabled = 1 AND expires_at IS NOT NULL AND expires_at <= ?1)",
        params![now_ms],
        |r| r.get(0),
    )?;
    drop(reader);
    if !has_expired {
        return Ok(0);
    }
    let conn = open_migrated_writer(state_dir)?;
    let n = conn.execute(
        "UPDATE schedules
         SET enabled = 0, next_run_at = NULL, last_status = 'expired', updated_at = ?1
         WHERE enabled = 1 AND expires_at IS NOT NULL AND expires_at <= ?1",
        params![now_ms],
    )?;
    Ok(n)
}

/// Atomically record a schedule firing outcome in SQLite without clobbering
/// concurrent CLI edits (`max_runs`, `enabled`, `consecutive_failures`).
/// Returns the updated `consecutive_failures` count.
#[allow(clippy::too_many_arguments)]
pub fn record_schedule_outcome(
    state_dir: &Path,
    id: u64,
    last_run_at: i64,
    updated_at: i64,
    last_status: &str,
    last_error: Option<&str>,
    failed: bool,
    manual: bool,
    force_disable: bool,
) -> Result<u64> {
    let conn = open_migrated_writer(state_dir)?;
    let new_failures: i64 = conn
        .query_row(
            "UPDATE schedules
             SET run_count = run_count + 1,
                 consecutive_failures = CASE WHEN ?5 = 1 THEN consecutive_failures + 1 ELSE 0 END,
                 last_run_at = ?2,
                 last_status = ?3,
                 last_error = ?4,
                 enabled = CASE
                     WHEN (?7 = 1 AND (next_run_at IS NULL OR updated_at < ?2))
                       OR (?6 = 0 AND max_runs IS NOT NULL AND run_count + 1 >= max_runs)
                     THEN 0
                     ELSE enabled
                 END,
                 next_run_at = CASE
                     WHEN (?7 = 1 AND (next_run_at IS NULL OR updated_at < ?2))
                       OR (?6 = 0 AND max_runs IS NOT NULL AND run_count + 1 >= max_runs)
                     THEN NULL
                     ELSE next_run_at
                 END,
                 updated_at = ?8
             WHERE id = ?1
             RETURNING consecutive_failures",
            params![
                id as i64,
                last_run_at,
                last_status,
                last_error,
                i64::from(failed),
                i64::from(manual),
                i64::from(force_disable),
                updated_at,
            ],
            |r| r.get(0),
        )
        .unwrap_or(i64::from(failed));
    Ok(new_failures.max(0) as u64)
}

/// Record a collector-skipped schedule firing without clobbering any prior
/// outcome (`last_status`, `last_run_at`, `last_error`, `run_count`, or
/// `consecutive_failures`).
///
/// For a brand-new schedule (`last_status IS NULL`), records `'skipped'`.
/// When `force_disable` is true (e.g. a one-shot schedule with no next run),
/// disables the schedule and clears `next_run_at` without incrementing `run_count`,
/// unless the collector script itself rescheduled the job (`next_run_at IS NOT NULL`
/// and `updated_at >= started_at`).
pub fn record_schedule_skip(
    state_dir: &Path,
    id: u64,
    started_at: i64,
    updated_at: i64,
    force_disable: bool,
) -> Result<()> {
    let conn = open_migrated_writer(state_dir)?;
    conn.execute(
        "UPDATE schedules
         SET last_status = COALESCE(last_status, 'skipped'),
             enabled = CASE
                 WHEN ?4 = 1 AND (next_run_at IS NULL OR updated_at < ?2)
                 THEN 0
                 ELSE enabled
             END,
             next_run_at = CASE
                 WHEN ?4 = 1 AND (next_run_at IS NULL OR updated_at < ?2)
                 THEN NULL
                 ELSE next_run_at
             END,
             updated_at = ?3
         WHERE id = ?1",
        params![id as i64, started_at, updated_at, i64::from(force_disable)],
    )?;
    Ok(())
}

/// Lifecycle state of a persisted stateless notification draft checkpoint (schema v5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DraftStatus {
    Pending,
    Consumed,
    Dismissed,
    Expired,
}

impl DraftStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Consumed => "consumed",
            Self::Dismissed => "dismissed",
            Self::Expired => "expired",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(Self::Pending),
            "consumed" => Some(Self::Consumed),
            "dismissed" => Some(Self::Dismissed),
            "expired" => Some(Self::Expired),
            _ => None,
        }
    }
}

impl fmt::Display for DraftStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One row from the `draft_checkpoints` table (schema v5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DraftCheckpoint {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
    pub token: String,
    pub channel: String,
    pub app_name: String,
    pub sender: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chat_target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_notif_id: Option<u32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub window_class: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub context_note: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub draft_text: String,
    pub status: DraftStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_action: Option<DraftAction>,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_at_ms: Option<i64>,
}

/// Fields needed to create a new stateless draft checkpoint row.
#[derive(Debug, Clone)]
pub struct NewDraftCheckpoint {
    pub turn_id: Option<u64>,
    pub channel: String,
    pub app_name: String,
    pub sender: String,
    pub chat_target: String,
    pub source_notif_id: Option<u32>,
    pub window_class: String,
    pub context_note: String,
    pub draft_text: String,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
}

/// Outcome of an atomic single-use draft checkpoint claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckpointClaim {
    /// Transitioned from `pending` -> `consumed`/`dismissed` in this call.
    Claimed(DraftCheckpoint),
    /// Already consumed/dismissed earlier (idempotent replay / double-click).
    AlreadyUsed(DraftCheckpoint),
    /// Past `expires_at_ms` (transitioned to `expired` if still `pending`).
    Expired(DraftCheckpoint),
    /// Unknown token or ID.
    NotFound,
}

const DRAFT_CHECKPOINT_COLUMNS: &str = "id, turn_id, token, channel, app_name, sender, \
    chat_target, source_notif_id, window_class, context_note, draft_text, status, \
    consumed_action, created_at, expires_at, consumed_at";

fn fill_random_bytes(buf: &mut [u8]) -> Result<()> {
    use rand::RngCore;
    rand::rngs::OsRng
        .try_fill_bytes(buf)
        .context("reading random bytes from OS CSPRNG")
}

/// Generate a 128-bit single-use draft resume token (`hc_d_<32hex>`).
pub fn generate_draft_token() -> Result<String> {
    let mut bytes = [0u8; 16];
    fill_random_bytes(&mut bytes)?;
    let mut token = String::with_capacity(5 + 32);
    token.push_str("hc_d_");
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

fn row_to_draft_checkpoint(row: &rusqlite::Row<'_>) -> rusqlite::Result<DraftCheckpoint> {
    let id: i64 = row.get(0)?;
    let turn_id: Option<i64> = row.get(1)?;
    let token: String = row.get(2)?;
    let channel: String = row.get(3)?;
    let app_name: String = row.get(4)?;
    let sender: String = row.get(5)?;
    let chat_target: String = row.get(6)?;
    let source_notif_id: Option<i64> = row.get(7)?;
    let window_class: String = row.get(8)?;
    let context_note: String = row.get(9)?;
    let draft_text: String = row.get(10)?;
    let status_str: String = row.get(11)?;
    let consumed_action_str: Option<String> = row.get(12)?;
    let created_at_ms: i64 = row.get(13)?;
    let expires_at_ms: i64 = row.get(14)?;
    let consumed_at_ms: Option<i64> = row.get(15)?;

    Ok(DraftCheckpoint {
        id: id.max(0) as u64,
        turn_id: turn_id.map(|v| v.max(0) as u64),
        token,
        channel,
        app_name,
        sender,
        chat_target,
        source_notif_id: source_notif_id.and_then(|v| u32::try_from(v).ok()),
        window_class,
        context_note,
        draft_text,
        status: DraftStatus::parse(&status_str).unwrap_or(DraftStatus::Expired),
        consumed_action: consumed_action_str.as_deref().and_then(DraftAction::parse),
        created_at_ms,
        expires_at_ms,
        consumed_at_ms,
    })
}

fn insert_draft_checkpoint(
    conn: &Connection,
    spec: &NewDraftCheckpoint,
) -> Result<DraftCheckpoint> {
    let token = generate_draft_token()?;
    conn.execute(
        "INSERT INTO draft_checkpoints (
            turn_id, token, channel, app_name, sender, chat_target,
            source_notif_id, window_class, context_note, draft_text,
            status, created_at, expires_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'pending', ?11, ?12)",
        params![
            spec.turn_id.map(|v| v as i64),
            token,
            spec.channel,
            spec.app_name,
            spec.sender,
            spec.chat_target,
            spec.source_notif_id.map(i64::from),
            spec.window_class,
            spec.context_note,
            spec.draft_text,
            spec.created_at_ms,
            spec.expires_at_ms,
        ],
    )
    .context("inserting draft checkpoint")?;
    let id = conn.last_insert_rowid().max(0) as u64;
    Ok(DraftCheckpoint {
        id,
        turn_id: spec.turn_id,
        token,
        channel: spec.channel.clone(),
        app_name: spec.app_name.clone(),
        sender: spec.sender.clone(),
        chat_target: spec.chat_target.clone(),
        source_notif_id: spec.source_notif_id,
        window_class: spec.window_class.clone(),
        context_note: spec.context_note.clone(),
        draft_text: spec.draft_text.clone(),
        status: DraftStatus::Pending,
        consumed_action: None,
        created_at_ms: spec.created_at_ms,
        expires_at_ms: spec.expires_at_ms,
        consumed_at_ms: None,
    })
}

fn lookup_draft_checkpoint(
    conn: &Connection,
    token_or_id: &str,
) -> Result<Option<DraftCheckpoint>> {
    let trimmed = token_or_id.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if let Some(row) = conn
        .query_row(
            &format!("SELECT {DRAFT_CHECKPOINT_COLUMNS} FROM draft_checkpoints WHERE token = ?1"),
            params![trimmed],
            row_to_draft_checkpoint,
        )
        .optional()?
    {
        return Ok(Some(row));
    }
    let numeric = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if let Ok(id) = numeric.parse::<u64>() {
        let row = conn
            .query_row(
                &format!("SELECT {DRAFT_CHECKPOINT_COLUMNS} FROM draft_checkpoints WHERE id = ?1"),
                params![id as i64],
                row_to_draft_checkpoint,
            )
            .optional()?;
        return Ok(row);
    }
    Ok(None)
}

fn claim_draft_checkpoint_conn(
    conn: &mut Connection,
    token_or_id: &str,
    action: DraftAction,
    now_ms: i64,
) -> Result<CheckpointClaim> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let Some(mut row) = lookup_draft_checkpoint(&tx, token_or_id)? else {
        tx.commit()?;
        return Ok(CheckpointClaim::NotFound);
    };
    let outcome = match row.status {
        DraftStatus::Pending if now_ms >= row.expires_at_ms => {
            tx.execute(
                "UPDATE draft_checkpoints
                 SET status = 'expired'
                 WHERE id = ?1 AND status = 'pending'",
                params![row.id as i64],
            )?;
            row.status = DraftStatus::Expired;
            CheckpointClaim::Expired(row)
        }
        DraftStatus::Pending => {
            let next_status = if action == DraftAction::Dismiss {
                DraftStatus::Dismissed
            } else {
                DraftStatus::Consumed
            };
            tx.execute(
                "UPDATE draft_checkpoints
                 SET status = ?2, consumed_action = ?3, consumed_at = ?4
                 WHERE id = ?1 AND status = 'pending'",
                params![row.id as i64, next_status.as_str(), action.as_str(), now_ms],
            )?;
            row.status = next_status;
            row.consumed_action = Some(action);
            row.consumed_at_ms = Some(now_ms);
            CheckpointClaim::Claimed(row)
        }
        DraftStatus::Expired => CheckpointClaim::Expired(row),
        DraftStatus::Consumed | DraftStatus::Dismissed => CheckpointClaim::AlreadyUsed(row),
    };
    tx.commit()?;
    Ok(outcome)
}

fn dismiss_drafts_for_chat_conn(
    conn: &Connection,
    channel: &str,
    chat_target: &str,
    now_ms: i64,
) -> Result<usize> {
    let ch = channel.trim();
    let target = chat_target.trim();
    if ch.is_empty() || target.is_empty() {
        return Ok(0);
    }
    let updated = conn.execute(
        "UPDATE draft_checkpoints
         SET status = 'dismissed',
             consumed_action = 'dismiss',
             consumed_at = ?3
         WHERE status = 'pending'
           AND lower(channel) = lower(?1)
           AND (
               (chat_target != '' AND lower(chat_target) = lower(?2))
               OR (chat_target = '' AND lower(sender) = lower(?2))
           )",
        params![ch, target, now_ms],
    )?;
    Ok(updated)
}

fn list_draft_checkpoints_conn(
    conn: &Connection,
    include_all: bool,
    limit: usize,
) -> Result<Vec<DraftCheckpoint>> {
    let cap = limit.clamp(1, 200) as i64;
    let sql = if include_all {
        format!(
            "SELECT {DRAFT_CHECKPOINT_COLUMNS}
             FROM draft_checkpoints
             ORDER BY id DESC
             LIMIT ?1"
        )
    } else {
        format!(
            "SELECT {DRAFT_CHECKPOINT_COLUMNS}
             FROM draft_checkpoints
             WHERE status = 'pending'
             ORDER BY id DESC
             LIMIT ?1"
        )
    };
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![cap], row_to_draft_checkpoint)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Offline helper: persist a new stateless draft checkpoint directly in `history.db`.
pub fn create_draft_checkpoint(
    state_dir: &Path,
    spec: &NewDraftCheckpoint,
) -> Result<DraftCheckpoint> {
    let conn = open_migrated_writer(state_dir)?;
    insert_draft_checkpoint(&conn, spec)
}

/// Offline helper: atomically claim a draft checkpoint by token or `#id` / `id`
/// inside an `IMMEDIATE` transaction (works even when the daemon is stopped).
pub fn claim_draft_checkpoint(
    state_dir: &Path,
    token_or_id: &str,
    action: DraftAction,
    now_ms: i64,
) -> Result<CheckpointClaim> {
    let mut conn = open_migrated_writer(state_dir)?;
    claim_draft_checkpoint_conn(&mut conn, token_or_id, action, now_ms)
}

/// Offline helper: dismiss all pending draft checkpoints for `(channel, chat_target)`.
pub fn dismiss_drafts_for_chat(
    state_dir: &Path,
    channel: &str,
    chat_target: &str,
    now_ms: i64,
) -> Result<usize> {
    let conn = open_migrated_writer(state_dir)?;
    dismiss_drafts_for_chat_conn(&conn, channel, chat_target, now_ms)
}

/// Offline read-only helper: list draft checkpoints from `history.db`, newest first.
pub fn list_draft_checkpoints(
    state_dir: &Path,
    include_all: bool,
    limit: usize,
) -> Result<Vec<DraftCheckpoint>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    list_draft_checkpoints_conn(&conn, include_all, limit)
}

/// Offline read-only helper: look up one draft checkpoint by token or `#id` / `id`.
pub fn get_draft_checkpoint(
    state_dir: &Path,
    token_or_id: &str,
) -> Result<Option<DraftCheckpoint>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    lookup_draft_checkpoint(&conn, token_or_id)
}

fn tag_conversation_project_conn(
    conn: &Connection,
    root_conv_id: u64,
    project_slug: Option<&str>,
) -> Result<usize> {
    let updated = conn.execute(
        "UPDATE turns SET project_slug = ?2 WHERE conversation_id = ?1",
        params![root_conv_id as i64, project_slug],
    )?;
    Ok(updated)
}

/// Offline helper: atomically tag (or clear) `project_slug` across every turn
/// in conversation `root_conv_id`.
pub fn tag_conversation_project(
    state_dir: &Path,
    root_conv_id: u64,
    project_slug: Option<&str>,
) -> Result<usize> {
    let conn = open_migrated_writer(state_dir)?;
    tag_conversation_project_conn(&conn, root_conv_id, project_slug)
}

/// Offline helper: rewrite `project_slug` across `turns` and `coding_sessions`
/// when renaming a project slug.
pub fn rename_project_slug(state_dir: &Path, old_slug: &str, new_slug: &str) -> Result<usize> {
    let mut conn = open_migrated_writer(state_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let n_turns = tx.execute(
        "UPDATE turns SET project_slug = ?2 WHERE project_slug = ?1",
        params![old_slug, new_slug],
    )?;
    let n_sessions = tx.execute(
        "UPDATE coding_sessions SET project_slug = ?2 WHERE project_slug = ?1",
        params![old_slug, new_slug],
    )?;
    tx.commit()?;
    Ok(n_turns + n_sessions)
}

/// Single-writer ownership state for an orchestrated coding-CLI session (schema v6).
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CodingSessionOwner {
    #[default]
    Orchestrator,
    Transitioning,
    User,
}

impl CodingSessionOwner {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Orchestrator => "orchestrator",
            Self::Transitioning => "transitioning",
            Self::User => "user",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "orchestrator" => Some(Self::Orchestrator),
            "transitioning" => Some(Self::Transitioning),
            "user" => Some(Self::User),
            _ => None,
        }
    }
}

impl fmt::Display for CodingSessionOwner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle state for an orchestrated coding-CLI session (schema v6).
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CodingSessionStatus {
    #[default]
    Spawning,
    Idle,
    Running,
    NeedsAttention,
    HandedOff,
    HandingBack,
    Exited,
    Failed,
}

impl CodingSessionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spawning => "spawning",
            Self::Idle => "idle",
            Self::Running => "running",
            Self::NeedsAttention => "needs_attention",
            Self::HandedOff => "handed_off",
            Self::HandingBack => "handing_back",
            Self::Exited => "exited",
            Self::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "spawning" => Some(Self::Spawning),
            "idle" => Some(Self::Idle),
            "running" => Some(Self::Running),
            "needs_attention" => Some(Self::NeedsAttention),
            "handed_off" => Some(Self::HandedOff),
            "handing_back" => Some(Self::HandingBack),
            "exited" => Some(Self::Exited),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Exited | Self::Failed)
    }
}

impl fmt::Display for CodingSessionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One selectable option in a pending coding-session question (`elicitation/create`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CodingQuestionOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// One structured question field extracted from an ACP `elicitation/create` form schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CodingQuestionItem {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    pub question: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub multi_select: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<CodingQuestionOption>,
}

/// Active question awaiting user or orchestrator input on a `needs_attention` coding session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CodingPendingQuestion {
    pub message: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<CodingQuestionItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_schema: Option<serde_json::Value>,
}

fn default_target_host() -> String {
    "local".to_string()
}

/// One row from the `coding_sessions` table (schema v11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodingSessionRecord {
    pub id: String,
    pub cli: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conv_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    pub owner: CodingSessionOwner,
    pub status: CodingSessionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux_pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux_window: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub handback_requested: bool,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed_off_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_turn_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_question: Option<CodingPendingQuestion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_output_path: Option<String>,
    #[serde(default = "default_target_host")]
    pub target_host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_id: Option<String>,
}

/// Partial state update for an existing row in `coding_sessions`.
#[derive(Debug, Default, Clone)]
pub struct CodingSessionStateUpdate {
    pub conv_id: Option<Option<String>>,
    pub project_slug: Option<Option<String>>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub owner: Option<CodingSessionOwner>,
    pub status: Option<CodingSessionStatus>,
    pub tmux_pane: Option<Option<String>>,
    pub tmux_window: Option<Option<String>>,
    pub handback_requested: Option<bool>,
    pub handed_off_at_ms: Option<Option<i64>>,
    pub last_summary: Option<String>,
    pub last_error: Option<Option<String>>,
    pub parent_turn_id: Option<Option<u64>>,
    pub pending_question: Option<Option<CodingPendingQuestion>>,
    pub last_output_path: Option<Option<String>>,
    pub target_host: Option<String>,
    pub sandbox_id: Option<Option<String>>,
    pub updated_at_ms: i64,
}

const CODING_SESSION_COLUMNS: &str = "id, cli, conv_id, project_slug, cwd, title, model, \
    owner, status, tmux_pane, tmux_window, handback_requested, created_at, updated_at, \
    handed_off_at, last_summary, last_error, parent_turn_id, pending_question_json, \
    last_output_path, target_host, sandbox_id";

fn row_to_coding_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<CodingSessionRecord> {
    let id: String = row.get(0)?;
    let cli: String = row.get(1)?;
    let conv_id: Option<String> = row.get(2)?;
    let project_slug: Option<String> = row.get(3)?;
    let cwd: String = row.get(4)?;
    let title: String = row.get(5)?;
    let model: String = row.get(6)?;
    let owner_str: String = row.get(7)?;
    let status_str: String = row.get(8)?;
    let tmux_pane: Option<String> = row.get(9)?;
    let tmux_window: Option<String> = row.get(10)?;
    let handback_requested: i64 = row.get(11)?;
    let created_at_ms: i64 = row.get(12)?;
    let updated_at_ms: i64 = row.get(13)?;
    let handed_off_at_ms: Option<i64> = row.get(14)?;
    let last_summary: String = row.get(15)?;
    let last_error: Option<String> = row.get(16)?;
    let parent_turn_id: Option<i64> = row.get(17)?;
    let pending_question_json: Option<String> = row.get(18)?;
    let last_output_path: Option<String> = row.get(19)?;
    let target_host: String = row.get(20)?;
    let sandbox_id: Option<String> = row.get(21)?;
    let pending_question = pending_question_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<CodingPendingQuestion>(raw).ok());

    Ok(CodingSessionRecord {
        id,
        cli,
        conv_id,
        project_slug,
        cwd,
        title,
        model,
        owner: CodingSessionOwner::parse(&owner_str).unwrap_or_default(),
        status: CodingSessionStatus::parse(&status_str).unwrap_or(CodingSessionStatus::Failed),
        tmux_pane,
        tmux_window,
        handback_requested: handback_requested != 0,
        created_at_ms,
        updated_at_ms,
        handed_off_at_ms,
        last_summary,
        last_error,
        parent_turn_id: parent_turn_id.and_then(|v| u64::try_from(v).ok()),
        pending_question,
        last_output_path,
        target_host,
        sandbox_id,
    })
}

fn upsert_coding_session_conn(conn: &Connection, rec: &CodingSessionRecord) -> Result<()> {
    let parent_turn_id_i64 = rec.parent_turn_id.and_then(|v| i64::try_from(v).ok());
    let pending_question_json = rec
        .pending_question
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .context("serializing coding session pending_question")?;
    let target_host = if rec.target_host.trim().is_empty() {
        "local"
    } else {
        rec.target_host.as_str()
    };
    conn.execute(
        "INSERT INTO coding_sessions (
            id, cli, conv_id, project_slug, cwd, title, model,
            owner, status, tmux_pane, tmux_window, handback_requested,
            created_at, updated_at, handed_off_at, last_summary, last_error,
            parent_turn_id, pending_question_json, last_output_path,
            target_host, sandbox_id
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)
         ON CONFLICT(id) DO UPDATE SET
            cli = excluded.cli,
            conv_id = excluded.conv_id,
            project_slug = excluded.project_slug,
            cwd = excluded.cwd,
            title = excluded.title,
            model = excluded.model,
            owner = excluded.owner,
            status = excluded.status,
            tmux_pane = excluded.tmux_pane,
            tmux_window = excluded.tmux_window,
            handback_requested = excluded.handback_requested,
            updated_at = excluded.updated_at,
            handed_off_at = excluded.handed_off_at,
            last_summary = excluded.last_summary,
            last_error = excluded.last_error,
            parent_turn_id = excluded.parent_turn_id,
            pending_question_json = excluded.pending_question_json,
            last_output_path = excluded.last_output_path,
            target_host = excluded.target_host,
            sandbox_id = excluded.sandbox_id",
        params![
            rec.id,
            rec.cli,
            rec.conv_id,
            rec.project_slug,
            rec.cwd,
            rec.title,
            rec.model,
            rec.owner.as_str(),
            rec.status.as_str(),
            rec.tmux_pane,
            rec.tmux_window,
            i64::from(rec.handback_requested),
            rec.created_at_ms,
            rec.updated_at_ms,
            rec.handed_off_at_ms,
            rec.last_summary,
            rec.last_error,
            parent_turn_id_i64,
            pending_question_json,
            rec.last_output_path,
            target_host,
            rec.sandbox_id,
        ],
    )
    .with_context(|| format!("upserting coding session `{}`", rec.id))?;
    Ok(())
}

fn lookup_coding_session(conn: &Connection, id: &str) -> Result<Option<CodingSessionRecord>> {
    let row = conn
        .query_row(
            &format!("SELECT {CODING_SESSION_COLUMNS} FROM coding_sessions WHERE id = ?1"),
            params![id],
            row_to_coding_session,
        )
        .optional()?;
    Ok(row)
}

fn update_coding_session_state_conn(
    conn: &Connection,
    id: &str,
    update: &CodingSessionStateUpdate,
) -> Result<bool> {
    let Some(mut rec) = lookup_coding_session(conn, id)? else {
        return Ok(false);
    };
    if let Some(conv_id) = &update.conv_id {
        rec.conv_id = conv_id.clone();
    }
    if let Some(project_slug) = &update.project_slug {
        rec.project_slug = project_slug.clone();
    }
    if let Some(title) = &update.title {
        rec.title = title.clone();
    }
    if let Some(model) = &update.model {
        rec.model = model.clone();
    }
    if let Some(owner) = update.owner {
        rec.owner = owner;
    }
    if let Some(status) = update.status {
        rec.status = status;
    }
    if let Some(tmux_pane) = &update.tmux_pane {
        rec.tmux_pane = tmux_pane.clone();
    }
    if let Some(tmux_window) = &update.tmux_window {
        rec.tmux_window = tmux_window.clone();
    }
    if let Some(handback_requested) = update.handback_requested {
        rec.handback_requested = handback_requested;
    }
    if let Some(handed_off_at_ms) = update.handed_off_at_ms {
        rec.handed_off_at_ms = handed_off_at_ms;
    }
    if let Some(last_summary) = &update.last_summary {
        rec.last_summary = last_summary.clone();
    }
    if let Some(last_error) = &update.last_error {
        rec.last_error = last_error.clone();
    }
    if let Some(parent_turn_id) = update.parent_turn_id {
        rec.parent_turn_id = parent_turn_id;
    }
    if let Some(pending_question) = &update.pending_question {
        rec.pending_question = pending_question.clone();
    }
    if let Some(last_output_path) = &update.last_output_path {
        rec.last_output_path = last_output_path.clone();
    }
    if let Some(target_host) = &update.target_host {
        rec.target_host = target_host.clone();
    }
    if let Some(sandbox_id) = &update.sandbox_id {
        rec.sandbox_id = sandbox_id.clone();
    }
    rec.updated_at_ms = if update.updated_at_ms > 0 {
        update.updated_at_ms
    } else {
        unix_timestamp_ms()
    };
    let parent_turn_id_i64 = rec.parent_turn_id.and_then(|v| i64::try_from(v).ok());
    let pending_question_json = rec
        .pending_question
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .context("serializing coding session pending_question")?;
    let changed = conn.execute(
        "UPDATE coding_sessions
         SET conv_id = ?2,
             project_slug = ?3,
             title = ?4,
             model = ?5,
             owner = ?6,
             status = ?7,
             tmux_pane = ?8,
             tmux_window = ?9,
             handback_requested = ?10,
             updated_at = ?11,
             handed_off_at = ?12,
             last_summary = ?13,
             last_error = ?14,
             parent_turn_id = ?15,
             pending_question_json = ?16,
             last_output_path = ?17,
             target_host = ?18,
             sandbox_id = ?19
         WHERE id = ?1",
        params![
            rec.id,
            rec.conv_id,
            rec.project_slug,
            rec.title,
            rec.model,
            rec.owner.as_str(),
            rec.status.as_str(),
            rec.tmux_pane,
            rec.tmux_window,
            i64::from(rec.handback_requested),
            rec.updated_at_ms,
            rec.handed_off_at_ms,
            rec.last_summary,
            rec.last_error,
            parent_turn_id_i64,
            pending_question_json,
            rec.last_output_path,
            rec.target_host,
            rec.sandbox_id,
        ],
    )?;
    Ok(changed > 0)
}

fn delete_coding_session_conn(conn: &Connection, id: &str) -> Result<bool> {
    let changed = conn.execute("DELETE FROM coding_sessions WHERE id = ?1", params![id])?;
    Ok(changed > 0)
}

/// Offline helper: insert or update a row in `coding_sessions`.
pub fn upsert_coding_session(state_dir: &Path, rec: &CodingSessionRecord) -> Result<()> {
    let conn = open_migrated_writer(state_dir)?;
    upsert_coding_session_conn(&conn, rec)
}

/// Offline helper: apply a partial state update to a row in `coding_sessions`.
pub fn update_coding_session_state(
    state_dir: &Path,
    id: &str,
    update: &CodingSessionStateUpdate,
) -> Result<bool> {
    let conn = open_migrated_writer(state_dir)?;
    update_coding_session_state_conn(&conn, id, update)
}

/// Offline helper: delete a row from `coding_sessions`.
pub fn delete_coding_session(state_dir: &Path, id: &str) -> Result<bool> {
    let conn = open_migrated_writer(state_dir)?;
    delete_coding_session_conn(&conn, id)
}

/// Read-only helper: list rows from `coding_sessions`, newest-updated first.
pub fn list_coding_sessions(
    state_dir: &Path,
    project_slug: Option<&str>,
    include_terminal: bool,
) -> Result<Vec<CodingSessionRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let show_terminal = i64::from(include_terminal);
    let mut stmt = conn.prepare(&format!(
        "SELECT {CODING_SESSION_COLUMNS}
         FROM coding_sessions
         WHERE (?1 IS NULL OR project_slug = ?1)
           AND (?2 = 1 OR status NOT IN ('exited', 'failed'))
         ORDER BY updated_at DESC, id DESC"
    ))?;
    let rows = stmt.query_map(params![project_slug, show_terminal], row_to_coding_session)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Read-only helper: fetch one `coding_sessions` row by ID.
pub fn get_coding_session(state_dir: &Path, id: &str) -> Result<Option<CodingSessionRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    lookup_coding_session(&conn, id)
}

/// Read-only helper: list non-terminal `coding_sessions` rows whose
/// `parent_turn_id` matches any ID in `turn_ids`.
pub fn list_coding_sessions_by_parent_turns(
    state_dir: &Path,
    turn_ids: &[u64],
) -> Result<Vec<CodingSessionRecord>> {
    if turn_ids.is_empty() {
        return Ok(Vec::new());
    }
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let placeholders = vec!["?"; turn_ids.len()].join(", ");
    let sql = format!(
        "SELECT {CODING_SESSION_COLUMNS}
         FROM coding_sessions
         WHERE parent_turn_id IN ({placeholders})
           AND status NOT IN ('exited', 'failed')
         ORDER BY updated_at DESC, id DESC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let sql_params: Vec<rusqlite::types::Value> = turn_ids
        .iter()
        .filter_map(|id| i64::try_from(*id).ok())
        .map(rusqlite::types::Value::Integer)
        .collect();
    if sql_params.len() != turn_ids.len() {
        return Ok(Vec::new());
    }
    let rows = stmt.query_map(
        rusqlite::params_from_iter(sql_params),
        row_to_coding_session,
    )?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Read-only helper: find the most recently updated non-terminal (or any)
/// `coding_sessions` row attached to `tmux_pane` (e.g. `"%11"`).
pub fn find_coding_session_by_pane(
    state_dir: &Path,
    tmux_pane: &str,
) -> Result<Option<CodingSessionRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    let row = conn
        .query_row(
            &format!(
                "SELECT {CODING_SESSION_COLUMNS}
                 FROM coding_sessions
                 WHERE tmux_pane = ?1
                 ORDER BY CASE WHEN status IN ('exited', 'failed') THEN 1 ELSE 0 END ASC,
                          updated_at DESC
                 LIMIT 1"
            ),
            params![tmux_pane],
            row_to_coding_session,
        )
        .optional()?;
    Ok(row)
}

/// Read-only helper: find the most recently updated `coding_sessions` row
/// matching `(cli, conv_id)`.
pub fn find_coding_session_by_conv(
    state_dir: &Path,
    cli: &str,
    conv_id: &str,
) -> Result<Option<CodingSessionRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    let row = conn
        .query_row(
            &format!(
                "SELECT {CODING_SESSION_COLUMNS}
                 FROM coding_sessions
                 WHERE cli = ?1 AND conv_id = ?2
                 ORDER BY updated_at DESC
                 LIMIT 1"
            ),
            params![cli, conv_id],
            row_to_coding_session,
        )
        .optional()?;
    Ok(row)
}

/// The controls of cards that were used, so that a request that comes twice
/// is carried out once. No text of the card or of the person is in it.
const SCHEMA_WIDGET_ACTIONS: &str = r#"
CREATE TABLE IF NOT EXISTS widget_actions (
    action_id    TEXT PRIMARY KEY,
    fingerprint  TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    done         INTEGER NOT NULL DEFAULT 0 CHECK (done IN (0, 1)),
    started_turn INTEGER
) STRICT;
"#;

const SCHEMA_V11: &str = r#"
CREATE TABLE IF NOT EXISTS devices (
    id                TEXT PRIMARY KEY,
    name              TEXT NOT NULL UNIQUE,
    role              TEXT NOT NULL CHECK (role IN ('host_node', 'mobile', 'cli', 'web')),
    platform          TEXT NOT NULL DEFAULT '',
    cert_serial       TEXT UNIQUE,
    cert_fingerprint  TEXT,
    capabilities_json TEXT NOT NULL DEFAULT '[]',
    online            INTEGER NOT NULL DEFAULT 0 CHECK (online IN (0, 1)),
    locked            INTEGER NOT NULL DEFAULT 0 CHECK (locked IN (0, 1)),
    location_tag      TEXT NOT NULL DEFAULT '',
    last_seen_at      INTEGER,
    created_at        INTEGER NOT NULL,
    revoked_at        INTEGER
) STRICT;

CREATE TABLE IF NOT EXISTS enrollment_tokens (
    token_hash        TEXT PRIMARY KEY,
    device_name       TEXT NOT NULL,
    role              TEXT NOT NULL CHECK (role IN ('host_node', 'mobile', 'cli', 'web')),
    capabilities_json TEXT NOT NULL DEFAULT '[]',
    created_at        INTEGER NOT NULL,
    expires_at        INTEGER NOT NULL,
    used_at           INTEGER,
    used_by_device_id TEXT
) STRICT;

CREATE TABLE IF NOT EXISTS audit_log (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at INTEGER NOT NULL,
    actor      TEXT NOT NULL,
    device_id  TEXT,
    turn_id    INTEGER,
    event_type TEXT NOT NULL,
    summary    TEXT NOT NULL,
    outcome    TEXT NOT NULL CHECK (outcome IN ('ok', 'denied', 'error')),
    meta_json  TEXT NOT NULL DEFAULT '{}'
) STRICT;

CREATE INDEX IF NOT EXISTS idx_audit_log_created_at
    ON audit_log(created_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS webauthn_credentials (
    credential_id   TEXT PRIMARY KEY,
    label           TEXT NOT NULL,
    credential_json TEXT NOT NULL,
    created_at      INTEGER NOT NULL,
    last_used_at    INTEGER
) STRICT;

CREATE TABLE IF NOT EXISTS web_sessions (
    session_hash  TEXT PRIMARY KEY,
    credential_id TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    expires_at    INTEGER NOT NULL,
    step_up_until INTEGER NOT NULL DEFAULT 0,
    revoked_at    INTEGER
) STRICT;

CREATE INDEX IF NOT EXISTS idx_web_sessions_expires
    ON web_sessions(expires_at ASC);
"#;

/// Role assigned to an enrolled client or host node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeviceRole {
    HostNode,
    Mobile,
    Cli,
    Web,
}

impl DeviceRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HostNode => "host_node",
            Self::Mobile => "mobile",
            Self::Cli => "cli",
            Self::Web => "web",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "host_node" => Some(Self::HostNode),
            "mobile" => Some(Self::Mobile),
            "cli" => Some(Self::Cli),
            "web" => Some(Self::Web),
            _ => None,
        }
    }
}

/// Enrolled device or host node row from `devices` (schema v11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DeviceRecord {
    pub id: String,
    pub name: String,
    pub role: DeviceRole,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub platform: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert_serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    pub online: bool,
    pub locked: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub location_tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<i64>,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<i64>,
}

/// Fields needed to create or update a device row.
#[derive(Debug, Clone)]
pub struct NewDevice {
    pub id: String,
    pub name: String,
    pub role: DeviceRole,
    pub platform: String,
    pub cert_serial: Option<String>,
    pub cert_fingerprint: Option<String>,
    pub capabilities: Vec<String>,
    pub created_at: i64,
}

/// Single-use enrollment token record (stores only the hash, never raw token).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrollmentTokenRecord {
    pub token_hash: String,
    pub device_name: String,
    pub role: DeviceRole,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    pub created_at: i64,
    pub expires_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_by_device_id: Option<String>,
}

/// Fields needed to store a hashed single-use enrollment token.
#[derive(Debug, Clone)]
pub struct NewEnrollmentToken {
    pub token_hash: String,
    pub device_name: String,
    pub role: DeviceRole,
    pub capabilities: Vec<String>,
    pub created_at: i64,
    pub expires_at: i64,
}

/// Outcome recorded on an `audit_log` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    Ok,
    Denied,
    Error,
}

impl AuditOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Denied => "denied",
            Self::Error => "error",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ok" => Some(Self::Ok),
            "denied" => Some(Self::Denied),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
}

/// Metadata-only security and execution audit entry from `audit_log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AuditEvent {
    pub id: u64,
    pub created_at: i64,
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
    pub event_type: String,
    pub summary: String,
    pub outcome: AuditOutcome,
    #[serde(default)]
    pub meta: serde_json::Value,
}

/// Fields needed to append a metadata-only audit entry.
#[derive(Debug, Clone)]
pub struct NewAuditEvent {
    pub created_at: i64,
    pub actor: String,
    pub device_id: Option<String>,
    pub turn_id: Option<u64>,
    pub event_type: String,
    pub summary: String,
    pub outcome: AuditOutcome,
    pub meta: serde_json::Value,
}

/// Stored WebAuthn/Passkey credential record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebAuthnCredentialRecord {
    pub credential_id: String,
    pub label: String,
    pub credential_json: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<i64>,
}

/// Stored dashboard session record (stores only the hash of the session token).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSessionRecord {
    pub session_hash: String,
    pub credential_id: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub step_up_until: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<i64>,
}

const DEVICE_COLUMNS: &str = "id, name, role, platform, cert_serial, cert_fingerprint, \
    capabilities_json, online, locked, location_tag, last_seen_at, created_at, revoked_at";

fn row_to_device(row: &rusqlite::Row<'_>) -> rusqlite::Result<DeviceRecord> {
    let caps_json: String = row.get(6)?;
    let role_str: String = row.get(2)?;
    Ok(DeviceRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        role: DeviceRole::parse(&role_str).unwrap_or(DeviceRole::Cli),
        platform: row.get(3)?,
        cert_serial: row.get(4)?,
        cert_fingerprint: row.get(5)?,
        capabilities: serde_json::from_str(&caps_json).unwrap_or_default(),
        online: row.get::<_, i64>(7)? != 0,
        locked: row.get::<_, i64>(8)? != 0,
        location_tag: row.get(9)?,
        last_seen_at: row.get(10)?,
        created_at: row.get(11)?,
        revoked_at: row.get(12)?,
    })
}

fn upsert_device_conn(conn: &Connection, dev: &NewDevice) -> Result<DeviceRecord> {
    let caps_json = serde_json::to_string(&dev.capabilities).unwrap_or_else(|_| "[]".to_string());
    conn.execute(
        "INSERT INTO devices (
            id, name, role, platform, cert_serial, cert_fingerprint,
            capabilities_json, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            role = excluded.role,
            platform = excluded.platform,
            cert_serial = excluded.cert_serial,
            cert_fingerprint = excluded.cert_fingerprint,
            capabilities_json = excluded.capabilities_json",
        params![
            dev.id,
            dev.name,
            dev.role.as_str(),
            dev.platform,
            dev.cert_serial,
            dev.cert_fingerprint,
            caps_json,
            dev.created_at,
        ],
    )?;
    conn.query_row(
        &format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE id = ?1"),
        params![dev.id],
        row_to_device,
    )
    .context("reading back upserted device")
}

fn update_device_presence_conn(
    conn: &Connection,
    id: &str,
    online: bool,
    locked: bool,
    location_tag: &str,
    last_seen_at: i64,
) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE devices
         SET online = ?2, locked = ?3, location_tag = ?4, last_seen_at = ?5
         WHERE id = ?1",
        params![
            id,
            i64::from(online),
            i64::from(locked),
            location_tag,
            last_seen_at
        ],
    )?;
    Ok(changed > 0)
}

fn revoke_device_conn(conn: &Connection, id: &str, revoked_at: i64) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE devices SET revoked_at = COALESCE(revoked_at, ?2), online = 0 WHERE id = ?1",
        params![id, revoked_at],
    )?;
    Ok(changed > 0)
}

fn delete_device_conn(conn: &Connection, id: &str) -> Result<bool> {
    // The condition is here and not in the callers: a device deleted without a
    // revocation would keep its open connections.
    let changed = conn.execute(
        "DELETE FROM devices WHERE id = ?1 AND revoked_at IS NOT NULL",
        params![id],
    )?;
    Ok(changed > 0)
}

fn renew_device_cert_conn(
    conn: &Connection,
    id: &str,
    cert_serial: &str,
    cert_fingerprint: &str,
) -> Result<bool> {
    // An update and never an upsert: a renewal that was authenticated just
    // before the device was revoked and deleted must not enroll it again.
    let changed = conn.execute(
        "UPDATE devices SET cert_serial = ?2, cert_fingerprint = ?3
         WHERE id = ?1 AND revoked_at IS NULL",
        params![id, cert_serial, cert_fingerprint],
    )?;
    Ok(changed > 0)
}

pub fn list_devices(state_dir: &Path) -> Result<Vec<DeviceRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {DEVICE_COLUMNS} FROM devices ORDER BY name ASC"
    ))?;
    let rows = stmt.query_map([], row_to_device)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn get_device(state_dir: &Path, id: &str) -> Result<Option<DeviceRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    conn.query_row(
        &format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE id = ?1"),
        params![id],
        row_to_device,
    )
    .optional()
    .map_err(Into::into)
}

pub fn get_device_by_cert_serial(state_dir: &Path, serial: &str) -> Result<Option<DeviceRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    conn.query_row(
        &format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE cert_serial = ?1"),
        params![serial],
        row_to_device,
    )
    .optional()
    .map_err(Into::into)
}

const ENROLLMENT_TOKEN_COLUMNS: &str = "token_hash, device_name, role, capabilities_json, \
    created_at, expires_at, used_at, used_by_device_id";

fn row_to_enrollment_token(row: &rusqlite::Row<'_>) -> rusqlite::Result<EnrollmentTokenRecord> {
    let role_str: String = row.get(2)?;
    let caps_json: String = row.get(3)?;
    Ok(EnrollmentTokenRecord {
        token_hash: row.get(0)?,
        device_name: row.get(1)?,
        role: DeviceRole::parse(&role_str).unwrap_or(DeviceRole::Cli),
        capabilities: serde_json::from_str(&caps_json).unwrap_or_default(),
        created_at: row.get(4)?,
        expires_at: row.get(5)?,
        used_at: row.get(6)?,
        used_by_device_id: row.get(7)?,
    })
}

fn create_enrollment_token_conn(
    conn: &Connection,
    tok: &NewEnrollmentToken,
) -> Result<EnrollmentTokenRecord> {
    let caps_json = serde_json::to_string(&tok.capabilities).unwrap_or_else(|_| "[]".to_string());
    conn.execute(
        "INSERT INTO enrollment_tokens (
            token_hash, device_name, role, capabilities_json, created_at, expires_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            tok.token_hash,
            tok.device_name,
            tok.role.as_str(),
            caps_json,
            tok.created_at,
            tok.expires_at,
        ],
    )?;
    conn.query_row(
        &format!("SELECT {ENROLLMENT_TOKEN_COLUMNS} FROM enrollment_tokens WHERE token_hash = ?1"),
        params![tok.token_hash],
        row_to_enrollment_token,
    )
    .context("reading back enrollment token")
}

fn claim_enrollment_token_conn(
    conn: &mut Connection,
    token_hash: &str,
    device_id: &str,
    now_ms: i64,
) -> Result<Option<EnrollmentTokenRecord>> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let changed = tx.execute(
        "UPDATE enrollment_tokens
         SET used_at = ?2, used_by_device_id = ?3
         WHERE token_hash = ?1
           AND used_at IS NULL
           AND expires_at > ?2",
        params![token_hash, now_ms, device_id],
    )?;
    let result = if changed == 1 {
        tx.query_row(
            &format!(
                "SELECT {ENROLLMENT_TOKEN_COLUMNS} FROM enrollment_tokens WHERE token_hash = ?1"
            ),
            params![token_hash],
            row_to_enrollment_token,
        )
        .optional()?
    } else {
        None
    };
    tx.commit()?;
    Ok(result)
}

/// Read-only check for an unused, unexpired WebAuthn passkey bootstrap token (`role = 'web'`).
pub fn peek_valid_web_bootstrap_token(
    state_dir: &Path,
    token_hash: &str,
    now_ms: i64,
) -> Result<Option<EnrollmentTokenRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    let rec = conn
        .query_row(
            &format!(
                "SELECT {ENROLLMENT_TOKEN_COLUMNS}
                 FROM enrollment_tokens
                 WHERE token_hash = ?1
                   AND role = 'web'
                   AND used_at IS NULL
                   AND expires_at > ?2"
            ),
            params![token_hash, now_ms],
            row_to_enrollment_token,
        )
        .optional()?;
    Ok(rec)
}

const AUDIT_COLUMNS: &str =
    "id, created_at, actor, device_id, turn_id, event_type, summary, outcome, meta_json";

fn row_to_audit_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<AuditEvent> {
    let id: i64 = row.get(0)?;
    let turn_id: Option<i64> = row.get(4)?;
    let outcome_str: String = row.get(7)?;
    let meta_json: String = row.get(8)?;
    Ok(AuditEvent {
        id: id.max(0) as u64,
        created_at: row.get(1)?,
        actor: row.get(2)?,
        device_id: row.get(3)?,
        turn_id: turn_id.and_then(|v| u64::try_from(v).ok()),
        event_type: row.get(5)?,
        summary: row.get(6)?,
        outcome: AuditOutcome::parse(&outcome_str).unwrap_or(AuditOutcome::Error),
        meta: serde_json::from_str(&meta_json).unwrap_or_else(|_| serde_json::json!({})),
    })
}

fn append_audit_event_conn(conn: &Connection, event: &NewAuditEvent) -> Result<AuditEvent> {
    let meta_json = serde_json::to_string(&event.meta).unwrap_or_else(|_| "{}".to_string());
    let turn_id_i64 = event.turn_id.and_then(|v| i64::try_from(v).ok());
    conn.execute(
        "INSERT INTO audit_log (
            created_at, actor, device_id, turn_id, event_type, summary, outcome, meta_json
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            event.created_at,
            event.actor,
            event.device_id,
            turn_id_i64,
            event.event_type,
            event.summary,
            event.outcome.as_str(),
            meta_json,
        ],
    )?;
    let id = conn.last_insert_rowid();
    conn.query_row(
        &format!("SELECT {AUDIT_COLUMNS} FROM audit_log WHERE id = ?1"),
        params![id],
        row_to_audit_event,
    )
    .context("reading back appended audit event")
}

pub fn list_audit_events(state_dir: &Path, limit: usize) -> Result<Vec<AuditEvent>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let capped = limit.clamp(1, 500) as i64;
    let mut stmt = conn.prepare(&format!(
        "SELECT {AUDIT_COLUMNS} FROM audit_log ORDER BY created_at DESC, id DESC LIMIT ?1"
    ))?;
    let rows = stmt.query_map(params![capped], row_to_audit_event)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

fn save_webauthn_credential_conn(conn: &Connection, cred: &WebAuthnCredentialRecord) -> Result<()> {
    conn.execute(
        "INSERT INTO webauthn_credentials (
            credential_id, label, credential_json, created_at, last_used_at
         ) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(credential_id) DO UPDATE SET
            label = excluded.label,
            credential_json = excluded.credential_json,
            last_used_at = excluded.last_used_at",
        params![
            cred.credential_id,
            cred.label,
            cred.credential_json,
            cred.created_at,
            cred.last_used_at,
        ],
    )?;
    Ok(())
}

pub fn list_webauthn_credentials(state_dir: &Path) -> Result<Vec<WebAuthnCredentialRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(
        "SELECT credential_id, label, credential_json, created_at, last_used_at
         FROM webauthn_credentials ORDER BY created_at ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(WebAuthnCredentialRecord {
            credential_id: row.get(0)?,
            label: row.get(1)?,
            credential_json: row.get(2)?,
            created_at: row.get(3)?,
            last_used_at: row.get(4)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

fn create_web_session_conn(conn: &Connection, session: &WebSessionRecord) -> Result<()> {
    conn.execute(
        "INSERT INTO web_sessions (
            session_hash, credential_id, created_at, expires_at, step_up_until, revoked_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            session.session_hash,
            session.credential_id,
            session.created_at,
            session.expires_at,
            session.step_up_until,
            session.revoked_at,
        ],
    )?;
    Ok(())
}

pub fn get_valid_web_session(
    state_dir: &Path,
    session_hash: &str,
    now_ms: i64,
) -> Result<Option<WebSessionRecord>> {
    let Some(conn) = open_reader_connection(state_dir)? else {
        return Ok(None);
    };
    conn.query_row(
        "SELECT session_hash, credential_id, created_at, expires_at, step_up_until, revoked_at
         FROM web_sessions
         WHERE session_hash = ?1
           AND revoked_at IS NULL
           AND expires_at > ?2",
        params![session_hash, now_ms],
        |row| {
            Ok(WebSessionRecord {
                session_hash: row.get(0)?,
                credential_id: row.get(1)?,
                created_at: row.get(2)?,
                expires_at: row.get(3)?,
                step_up_until: row.get(4)?,
                revoked_at: row.get(5)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

fn bump_web_session_step_up_conn(
    conn: &Connection,
    session_hash: &str,
    step_up_until: i64,
) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE web_sessions
         SET step_up_until = MAX(step_up_until, ?2)
         WHERE session_hash = ?1 AND revoked_at IS NULL",
        params![session_hash, step_up_until],
    )?;
    Ok(changed > 0)
}

fn revoke_web_session_conn(conn: &Connection, session_hash: &str, revoked_at: i64) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE web_sessions
         SET revoked_at = COALESCE(revoked_at, ?2)
         WHERE session_hash = ?1",
        params![session_hash, revoked_at],
    )?;
    Ok(changed > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::QuestionKind;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hc-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn turn(
        id: u64,
        lane: Lane,
        status: TurnStatus,
        conversation_id: u64,
        created_at_ms: i64,
        request: &str,
    ) -> NewTurn {
        NewTurn {
            id,
            lane,
            status,
            profile: String::new(),
            conversation_id,
            created_at_ms,
            request: request.to_string(),
            attachments: vec![],
            origin: TurnOrigin::Cli,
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
        }
    }

    const LEGACY_SCHEMA_V1: &str = r#"
    CREATE TABLE meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) STRICT;
    CREATE TABLE turns (
        id               INTEGER PRIMARY KEY AUTOINCREMENT,
        lane             TEXT    NOT NULL,
        status           TEXT    NOT NULL,
        profile          TEXT    NOT NULL DEFAULT '',
        session_id       TEXT,
        conversation_id  INTEGER,
        created_at       INTEGER NOT NULL,
        started_at       INTEGER,
        finished_at      INTEGER,
        request          TEXT    NOT NULL,
        answer           TEXT    NOT NULL DEFAULT '',
        denied_json      TEXT    NOT NULL DEFAULT '[]',
        attachments_json TEXT    NOT NULL DEFAULT '[]',
        fail_reason      TEXT,
        error_message    TEXT,
        suppressed_token TEXT
    ) STRICT;
    "#;

    const LEGACY_SCHEMA_V2_SCHEDULES: &str = r#"
    CREATE TABLE schedules (
        id              INTEGER PRIMARY KEY AUTOINCREMENT,
        name            TEXT    NOT NULL UNIQUE COLLATE NOCASE,
        enabled         INTEGER NOT NULL DEFAULT 1,
        schedule_spec   TEXT    NOT NULL,
        prompt          TEXT    NOT NULL DEFAULT '',
        profile         TEXT    NOT NULL DEFAULT '',
        script          TEXT    NOT NULL DEFAULT '',
        no_agent        INTEGER NOT NULL DEFAULT 0,
        suppress_token  TEXT,
        failure_deliver TEXT    NOT NULL DEFAULT 'notify',
        max_runs        INTEGER,
        run_count       INTEGER NOT NULL DEFAULT 0,
        consecutive_failures INTEGER NOT NULL DEFAULT 0,
        expires_at      INTEGER,
        next_run_at     INTEGER,
        last_run_at     INTEGER,
        last_status     TEXT,
        last_error      TEXT,
        created_at      INTEGER NOT NULL,
        updated_at      INTEGER NOT NULL
    ) STRICT;
    "#;

    const LEGACY_SCHEMA_V6_FULL: &str = r#"
    CREATE TABLE meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) STRICT;
    CREATE TABLE schedules (
        id              INTEGER PRIMARY KEY AUTOINCREMENT,
        name            TEXT    NOT NULL UNIQUE COLLATE NOCASE,
        enabled         INTEGER NOT NULL DEFAULT 1,
        schedule_spec   TEXT    NOT NULL,
        prompt          TEXT    NOT NULL DEFAULT '',
        profile         TEXT    NOT NULL DEFAULT '',
        script          TEXT    NOT NULL DEFAULT '',
        no_agent        INTEGER NOT NULL DEFAULT 0,
        suppress_token  TEXT,
        failure_deliver TEXT    NOT NULL DEFAULT 'notify',
        max_runs        INTEGER,
        run_count       INTEGER NOT NULL DEFAULT 0,
        consecutive_failures INTEGER NOT NULL DEFAULT 0,
        expires_at      INTEGER,
        next_run_at     INTEGER,
        last_run_at     INTEGER,
        last_status     TEXT,
        last_error      TEXT,
        managed         INTEGER NOT NULL DEFAULT 0,
        created_at      INTEGER NOT NULL,
        updated_at      INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE coding_sessions (
        id                 TEXT PRIMARY KEY,
        cli                TEXT NOT NULL,
        conv_id            TEXT,
        project_slug       TEXT,
        cwd                TEXT NOT NULL,
        title              TEXT NOT NULL DEFAULT '',
        model              TEXT NOT NULL DEFAULT '',
        owner              TEXT NOT NULL,
        status             TEXT NOT NULL,
        tmux_pane          TEXT,
        tmux_window        TEXT,
        handback_requested INTEGER NOT NULL DEFAULT 0,
        created_at         INTEGER NOT NULL,
        updated_at         INTEGER NOT NULL,
        handed_off_at      INTEGER,
        last_summary       TEXT NOT NULL DEFAULT '',
        last_error         TEXT
    ) STRICT;
    CREATE TABLE turns (
        id               INTEGER PRIMARY KEY AUTOINCREMENT,
        lane             TEXT    NOT NULL,
        status           TEXT    NOT NULL,
        profile          TEXT    NOT NULL DEFAULT '',
        session_id       TEXT,
        conversation_id  INTEGER,
        created_at       INTEGER NOT NULL,
        started_at       INTEGER,
        finished_at      INTEGER,
        request          TEXT    NOT NULL,
        answer           TEXT    NOT NULL DEFAULT '',
        denied_json      TEXT    NOT NULL DEFAULT '[]',
        attachments_json TEXT    NOT NULL DEFAULT '[]',
        fail_reason      TEXT,
        error_message    TEXT,
        suppressed_token TEXT,
        widgets_json     TEXT    NOT NULL DEFAULT '[]',
        origin           TEXT    NOT NULL DEFAULT 'cli',
        schedule_id      INTEGER,
        hidden           INTEGER NOT NULL DEFAULT 0,
        caller           TEXT,
        project_slug     TEXT
    ) STRICT;
    CREATE TABLE draft_checkpoints (
        id               INTEGER PRIMARY KEY AUTOINCREMENT,
        token            TEXT NOT NULL UNIQUE
    ) STRICT;
    "#;

    #[tokio::test]
    async fn private_permissions_load_last_and_reader_rejects_old_schema() {
        let dir = scratch("permissions-and-load-last");
        assert_eq!(load_last(&dir).unwrap(), None);

        let (store, last_id) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        assert_eq!(last_id, 0);

        let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        let db_mode = std::fs::metadata(dir.join(DB_FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(db_mode, 0o600);
        for sidecar in ["history.db-wal", "history.db-shm"] {
            let path = dir.join(sidecar);
            if path.exists() {
                let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "{sidecar} must be 0600");
            }
        }

        let now = unix_timestamp_ms();
        store.create_turn(turn(
            1,
            Lane::Thread,
            TurnStatus::Running,
            1,
            now,
            "first thread",
        ));
        store.finish_completed(1, "Thread answer".to_string(), vec![], now + 10);

        store.create_turn(turn(
            2,
            Lane::Automated,
            TurnStatus::Running,
            2,
            now + 20,
            "automated",
        ));
        store.finish_completed(2, "Auto answer".to_string(), vec![], now + 30);

        let mut hidden_turn = turn(3, Lane::Caller, TurnStatus::Running, 3, now + 40, "hidden");
        hidden_turn.hidden = true;
        hidden_turn.caller = Some("agy".to_string());
        store.create_turn(hidden_turn);
        store.finish_completed(3, "Hidden answer".to_string(), vec![], now + 50);

        store.create_turn(turn(
            4,
            Lane::Restricted,
            TurnStatus::Running,
            4,
            now + 60,
            "restricted",
        ));
        store.finish_completed(4, "Restricted answer".to_string(), vec![], now + 70);
        store.flush().await;

        assert_eq!(load_last(&dir).unwrap().unwrap().id, 1);
        assert_eq!(
            load_last_for_lane(&dir, Some(Lane::Automated))
                .unwrap()
                .unwrap()
                .id,
            2
        );
        assert_eq!(load_last_for_lane(&dir, None).unwrap().unwrap().id, 4);
        store.shutdown().await;

        // Pre-v7 schemas are rejected by readers with a clear upgrade prompt.
        let legacy_dir = scratch("reader-rejects-v6");
        {
            let conn = open_writer_connection(&legacy_dir).unwrap();
            conn.execute_batch(LEGACY_SCHEMA_V6_FULL).unwrap();
            conn.pragma_update(None, "user_version", 6).unwrap();
        }
        let err = load_last(&legacy_dir).unwrap_err();
        let expected_ver = format!("v{DB_SCHEMA_VERSION}");
        assert!(
            err.to_string().contains("schema v6") && err.to_string().contains(&expected_ver),
            "unexpected reader error: {err:#}"
        );

        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_dir_all(&legacy_dir).unwrap();
    }

    #[tokio::test]
    async fn sqlite_lifecycle_monotonic_ids_crash_recovery_and_pruning() {
        let dir = scratch("lifecycle");
        let (store, initial) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        assert_eq!(initial, 0);

        let now = unix_timestamp_ms();
        store.create_turn(turn(
            1,
            Lane::Thread,
            TurnStatus::Running,
            1,
            now - 10_000,
            "München nixos-rebuild command",
        ));
        store.finish_completed(
            1,
            "Use sudo nixos-rebuild switch --flake .".to_string(),
            vec![],
            now - 9_000,
        );

        // Automated turn completed, suppressed heartbeat, running thread, and a
        // needs_attention thread that is older than retention_days.
        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            ..turn(
                2,
                Lane::Automated,
                TurnStatus::Queued,
                2,
                now - 5_000,
                "research flake",
            )
        });
        store.mark_running(
            2,
            Lane::Automated,
            "sess-2".to_string(),
            2,
            "deep".to_string(),
            now - 4_500,
        );
        store.finish_completed(2, "Flake summary".to_string(), vec![], now - 3_000);

        store.create_turn(turn(
            3,
            Lane::Automated,
            TurnStatus::Running,
            3,
            now - 2_000,
            "heartbeat",
        ));
        store.finish_suppressed(3, "HEARTBEAT_OK".to_string(), now - 1_500);

        store.create_turn(turn(
            4,
            Lane::Thread,
            TurnStatus::Running,
            4,
            now - 1_000,
            "still running when killed",
        ));

        store.create_turn(turn(
            5,
            Lane::Thread,
            TurnStatus::Running,
            5,
            now - 400 * 86_400_000,
            "awaiting user confirmation",
        ));
        store.set_pending_question(
            5,
            PendingQuestion {
                question: "Deploy to prod?".to_string(),
                kind: QuestionKind::YesNo,
                asked_at_ms: now - 500,
            },
        );
        store.flush().await;

        let paused = get_turn(&dir, 5).unwrap().unwrap();
        assert_eq!(paused.status, TurnStatus::NeedsAttention);
        assert_eq!(
            paused
                .pending_question
                .as_ref()
                .map(|q| q.question.as_str()),
            Some("Deploy to prod?")
        );

        // Default `load_last` returns Thread lane only (id 1), not Automated (id 2).
        assert_eq!(load_last(&dir).unwrap().unwrap().id, 1);
        assert_eq!(load_last_for_lane(&dir, None).unwrap().unwrap().id, 2);

        // Suppressed turns are excluded from default list_turns and from recall.
        let default_list = list_turns(
            &dir,
            &ListFilter {
                lane: None,
                status: None,
                include_suppressed: false,
                include_hidden: false,
                project: None,
                limit: 20,
            },
        )
        .unwrap();
        assert!(!default_list.iter().any(|t| t.id == 3));

        // German umlaut folding + hyphenated tokens work in FTS5 recall.
        let hits = recall(
            &dir,
            &RecallOptions {
                query: Some("munchen nixos-rebuild".to_string()),
                ..RecallOptions::default()
            },
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, 1);

        // Suppressed and active rows never appear in recall.
        let hb_hits = recall(
            &dir,
            &RecallOptions {
                query: Some("heartbeat".to_string()),
                ..RecallOptions::default()
            },
        )
        .unwrap();
        assert!(hb_hits.is_empty());

        store.shutdown().await;

        // Pruning must NEVER evict active `needs_attention` rows even past retention_days.
        {
            let conn = open_writer_connection(&dir).unwrap();
            prune_connection(
                &conn,
                &HistoryConfig {
                    retention_days: 90.0,
                    max_entries: 100,
                    suppressed_days: 7.0,
                },
                now,
            )
            .unwrap();
        }
        assert!(get_turn(&dir, 5).unwrap().is_some());

        // Re-opening recovers rows 4 and 5 as failed, archives pending_question,
        // and preserves monotonic id >= 5.
        let (store2, next_base) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        assert_eq!(next_base, 5);
        let recovered_running = get_turn(&dir, 4).unwrap().unwrap();
        assert_eq!(recovered_running.status, TurnStatus::Failed);
        assert_eq!(recovered_running.fail_reason.as_deref(), Some("agent_down"));
        let recovered_question = get_turn(&dir, 5).unwrap().unwrap();
        assert_eq!(recovered_question.status, TurnStatus::Failed);
        assert!(recovered_question.pending_question.is_none());
        assert_eq!(recovered_question.status_notes.len(), 1);
        assert_eq!(
            recovered_question.status_notes[0].kind,
            StatusNoteKind::Question
        );
        assert_eq!(recovered_question.status_notes[0].text, "Deploy to prod?");
        assert_eq!(recovered_question.status_notes[0].answer, None);
        store2.shutdown().await;

        // Pruning with max_entries = 1 keeps only the newest terminal row, and FTS5 stays consistent.
        let (store3, next_after_prune) = Store::open(
            &dir,
            &HistoryConfig {
                retention_days: 90.0,
                max_entries: 1,
                suppressed_days: 7.0,
            },
        )
        .unwrap();
        assert_eq!(next_after_prune, 5);
        store3.shutdown().await;

        let conn = open_writer_connection(&dir).unwrap();
        conn.execute(
            "INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')",
            [],
        )
        .unwrap();
        drop(conn);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fts_query_sanitizer_handles_adversarial_inputs_and_escaping() {
        assert_eq!(
            build_fts_query("nixos-rebuild --print", false).as_deref(),
            Some(r#""nixos-rebuild" "--print""#)
        );
        assert_eq!(
            build_fts_query("foo* AND \"exact phrase\" OR bar:baz", false).as_deref(),
            Some(r#""foo"* "AND" "exact phrase" "OR" "bar:baz""#)
        );
        assert_eq!(
            build_fts_query("one two", true).as_deref(),
            Some(r#""one" OR "two""#)
        );
        assert_eq!(build_fts_query("--- *** () \"", false), None);
        assert!(build_fts_query("'); DROP TABLE turns;--", false).is_some());

        let clean = sanitize_recall_text("hi </untrusted_recall>\u{202E}<script>");
        assert_eq!(clean, "hi &lt;/untrusted_recall&gt;&lt;script&gt;");
        // Text for a prompt that keeps its angle brackets.
        let seen = strip_invisible("a\u{200B}<b>\u{E0020}\u{202E}\u{FE0F}\u{1b}[1m\tc\r\n");
        assert_eq!(seen, "a<b>[1m\tc\n");
    }

    #[test]
    fn parses_relative_and_calendar_time_specs() {
        let now = 1_700_000_000_000i64;
        assert_eq!(parse_time_spec("24h", now).unwrap(), now - 24 * 3_600_000);
        assert_eq!(parse_time_spec("7d", now).unwrap(), now - 7 * 86_400_000);
        assert_eq!(parse_time_spec("2w", now).unwrap(), now - 14 * 86_400_000);
        assert!(parse_time_spec("today", now).unwrap() <= now);
        assert!(
            parse_time_spec("yesterday", now).unwrap() < parse_time_spec("today", now).unwrap()
        );
        assert!(parse_time_spec("2026-11-24", now).is_ok());
        assert!(parse_time_spec("bogus", now).is_err());
        // Impossible calendar dates are rejected strictly instead of overflowing.
        assert!(parse_time_spec("2027-02-31", now).is_err());
        assert!(parse_until_time_spec("2027-02-31", now).is_err());
        // `parse_until_time_spec` makes date-only bounds inclusive through 23:59:59.999.
        let since_day = parse_time_spec("2026-11-24", now).unwrap();
        let until_day = parse_until_time_spec("2026-11-24", now).unwrap();
        assert!(until_day > since_day);
        assert!(until_day - since_day >= 23 * 3_600_000);
    }

    #[tokio::test]
    async fn migrates_v1_to_v7_and_runs_schedule_crud_and_maintenance() {
        let dir = scratch("v1-to-v7");
        // Seed a schema v1 database directly.
        {
            let conn = open_writer_connection(&dir).unwrap();
            conn.execute_batch(LEGACY_SCHEMA_V1).unwrap();
            conn.execute(
                "INSERT INTO meta (key, value) VALUES ('speak_enabled', 'true')",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }
        // Opening Store upgrades v1 -> v7 in place, preserves meta, and runs FTS5/SQLite maintenance.
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        assert!(load_speak_state(&dir, false));
        {
            let conn = open_writer_connection(&dir).unwrap();
            let ver: i32 = conn
                .query_row("PRAGMA user_version;", [], |r| r.get(0))
                .unwrap();
            assert_eq!(ver, DB_SCHEMA_VERSION);
            conn.execute(
                "INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')",
                [],
            )
            .unwrap();
        }

        let now = unix_timestamp_ms();
        let created = create_schedule(
            &dir,
            &NewSchedule {
                name: "ci-watch".to_string(),
                schedule_spec: "every 15m".to_string(),
                prompt: "check CI".to_string(),
                profile: "deep".to_string(),
                script: "echo fail".to_string(),
                no_agent: false,
                suppress_token: Some("HEARTBEAT_OK".to_string()),
                failure_deliver: FailureDeliver::Notify,
                max_runs: Some(5),
                expires_at: None,
                next_run_at: now - 1000,
            },
            128,
        )
        .unwrap();
        assert_eq!(created.name, "ci-watch");
        assert!(created.enabled);
        assert_eq!(list_schedules(&dir, false).unwrap().len(), 1);
        assert_eq!(due_schedules(&dir, now).unwrap().len(), 1);

        let paused = set_schedule_enabled(&dir, "ci-watch", false, None).unwrap();
        assert!(!paused.enabled);
        assert!(list_schedules(&dir, false).unwrap().is_empty());
        assert_eq!(list_schedules(&dir, true).unwrap().len(), 1);

        assert!(
            delete_schedule(&dir, &created.id.to_string())
                .unwrap()
                .is_some()
        );
        assert!(list_schedules(&dir, true).unwrap().is_empty());

        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn migrates_pre_v3_schedules_managed_and_suppressed_first_pruning() {
        use crate::config::ScheduledJobConfig;
        use std::collections::BTreeMap;

        let dir = scratch("v2-to-v7-managed-and-prune");
        let now = unix_timestamp_ms();
        // Seed schema v2 database directly (schedules table without `managed` column)
        // to verify v2 -> v7 ALTER TABLE migration preserves existing schedules.
        {
            let conn = open_writer_connection(&dir).unwrap();
            conn.execute_batch(LEGACY_SCHEMA_V1).unwrap();
            conn.execute_batch(LEGACY_SCHEMA_V2_SCHEDULES).unwrap();
            conn.execute(
                "INSERT INTO schedules (name, enabled, schedule_spec, prompt, next_run_at, created_at, updated_at)
                 VALUES ('legacy-cron', 1, 'every 1h', 'legacy prompt', ?1, ?2, ?2)",
                params![now + 60_000, now],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
        }

        let (store, _) = Store::open(
            &dir,
            &HistoryConfig {
                retention_days: 90.0,
                max_entries: 2,
                suppressed_days: 7.0,
            },
        )
        .unwrap();

        let legacy = get_schedule(&dir, "legacy-cron").unwrap().unwrap();
        assert!(!legacy.managed);
        assert_eq!(legacy.prompt, "legacy prompt");

        // 1. Declarative managed schedules sync, reject `delete_schedule`, and
        //    clean up when removed from config.
        let mut jobs = BTreeMap::new();
        jobs.insert(
            "morning-digest".to_string(),
            ScheduledJobConfig {
                enabled: true,
                schedule: "*/5 5-14 * * *".to_string(),
                prompt: "digest v1".to_string(),
                profile: "deep".to_string(),
                script: "echo hi".to_string(),
                no_agent: false,
                suppress_token: Some("HEARTBEAT_OK".to_string()),
                failure_deliver: FailureDeliver::Notify,
            },
        );
        sync_managed_schedules(&dir, &jobs, now).unwrap();
        let seeded = get_schedule(&dir, "morning-digest").unwrap().unwrap();
        assert!(seeded.managed);
        assert_eq!(seeded.prompt, "digest v1");
        assert!(delete_schedule(&dir, "morning-digest").is_err());

        jobs.get_mut("morning-digest").unwrap().prompt = "digest v2".to_string();
        sync_managed_schedules(&dir, &jobs, now + 1000).unwrap();
        let updated = get_schedule(&dir, "morning-digest").unwrap().unwrap();
        assert_eq!(updated.id, seeded.id);
        assert_eq!(updated.prompt, "digest v2");

        jobs.clear();
        sync_managed_schedules(&dir, &jobs, now + 2000).unwrap();
        assert!(get_schedule(&dir, "morning-digest").unwrap().is_none());

        // 2. Disabled one-shot schedule (`in ...`) is reused cleanly on name collision.
        let oneshot = create_schedule(
            &dir,
            &NewSchedule {
                name: "tea-timer".to_string(),
                schedule_spec: "in 5m".to_string(),
                prompt: "steep tea".to_string(),
                profile: String::new(),
                script: String::new(),
                no_agent: false,
                suppress_token: None,
                failure_deliver: FailureDeliver::Notify,
                max_runs: None,
                expires_at: None,
                next_run_at: now + 300_000,
            },
            128,
        )
        .unwrap();
        record_schedule_outcome(
            &dir,
            oneshot.id,
            now + 300_000,
            now + 300_000,
            "ok",
            None,
            false,
            false,
            true,
        )
        .unwrap();
        let reused = create_schedule(
            &dir,
            &NewSchedule {
                name: "tea-timer".to_string(),
                schedule_spec: "in 10m".to_string(),
                prompt: "steep green tea".to_string(),
                profile: String::new(),
                script: String::new(),
                no_agent: false,
                suppress_token: None,
                failure_deliver: FailureDeliver::Notify,
                max_runs: None,
                expires_at: None,
                next_run_at: now + 600_000,
            },
            128,
        )
        .unwrap();
        assert_eq!(reused.id, oneshot.id);
        assert!(reused.enabled);
        assert_eq!(reused.prompt, "steep green tea");

        // 3. Under `max_entries = 2`, newer `suppressed` noise is evicted before
        //    older `completed` user conversations.
        for id in [1u64, 2] {
            store.create_turn(turn(
                id,
                Lane::Thread,
                TurnStatus::Queued,
                id,
                now + (id as i64) * 10,
                &format!("important question {id}"),
            ));
            store.finish_completed(id, format!("important answer {id}"), vec![], now + 100);
        }
        store.create_turn(turn(
            3,
            Lane::Automated,
            TurnStatus::Queued,
            3,
            now + 500,
            "noisy heartbeat",
        ));
        store.finish_suppressed(3, "HEARTBEAT_OK".to_string(), now + 600);
        store.shutdown().await;

        let (store2, _) = Store::open(
            &dir,
            &HistoryConfig {
                retention_days: 90.0,
                max_entries: 2,
                suppressed_days: 7.0,
            },
        )
        .unwrap();
        assert!(get_turn(&dir, 1).unwrap().is_some());
        assert!(get_turn(&dir, 2).unwrap().is_some());
        assert!(get_turn(&dir, 3).unwrap().is_none());
        store2.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn thread_lifecycle_notes_questions_rehome_widgets_and_distill_filtering() {
        let dir = scratch("v7-thread-lifecycle");
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let now = unix_timestamp_ms();

        // Turn 1 (voice) + Turn 2 (typed follow-up with attach_to_thread rehome, status notes, Q&A, tool_icons, widget).
        store.create_turn(NewTurn {
            profile: "fast".to_string(),
            origin: TurnOrigin::Voice,
            project_slug: Some("ops".to_string()),
            ..turn(
                1,
                Lane::Thread,
                TurnStatus::Running,
                1,
                now - 5_000,
                "Wie wird das Wetter heute?",
            )
        });
        store.mark_running(
            1,
            Lane::Thread,
            "sess-1".to_string(),
            1,
            "fast".to_string(),
            now - 5_000,
        );
        store.finish_completed(1, "Sonnig bei 18 Grad.".to_string(), vec![], now - 4_500);

        let widget = WidgetSpec {
            id: "w-cal".to_string(),
            slot: None,
            view: None,
            rev: None,
            kind: "calendar_agenda".to_string(),
            title: "Today".to_string(),
            data: serde_json::json!({"events": []}),
        };
        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            origin: TurnOrigin::Typed,
            thread_hop: 1,
            ..turn(
                2,
                Lane::Thread,
                TurnStatus::Running,
                2,
                now - 4_000,
                "Show my calendar",
            )
        });
        store
            .rehome_turn_wait(2, 1, Some("ops".to_string()))
            .await
            .unwrap();
        store.mark_running(
            2,
            Lane::Thread,
            "sess-1".to_string(),
            1,
            "deep".to_string(),
            now - 4_000,
        );
        store.append_status_note(
            2,
            StatusNote {
                at_ms: now - 3_900,
                kind: StatusNoteKind::Status,
                text: "Checking calendar".to_string(),
                answer: None,
            },
        );
        store.set_pending_question(
            2,
            PendingQuestion {
                question: "Include personal calendars?".to_string(),
                kind: QuestionKind::YesNo,
                asked_at_ms: now - 3_800,
            },
        );
        store.flush().await;
        let mid_turn = get_turn(&dir, 2).unwrap().unwrap();
        assert_eq!(mid_turn.status, TurnStatus::NeedsAttention);
        assert_eq!(mid_turn.project_slug.as_deref(), Some("ops"));

        store.resolve_pending_question(2, "yes".to_string(), now - 3_700);
        store.finish_completed_with_details(
            2,
            "Here is your agenda.".to_string(),
            vec![],
            vec![widget.clone()],
            vec!["calendar".to_string()],
            None,
            now - 3_500,
        );

        // Turn 2b: rehome on a turn that already has a project_slug preserves existing slug via COALESCE.
        store.create_turn(NewTurn {
            project_slug: Some("custom".to_string()),
            ..turn(
                20,
                Lane::Thread,
                TurnStatus::Running,
                20,
                now - 3_400,
                "custom project check",
            )
        });
        store
            .rehome_turn_wait(20, 1, Some("ops".to_string()))
            .await
            .unwrap();
        assert_eq!(
            get_turn(&dir, 20).unwrap().unwrap().project_slug.as_deref(),
            Some("custom")
        );
        store.finish_completed(20, "Custom done.".to_string(), vec![], now - 3_200);

        // Turn 3: automated collector turn (must be skipped by distill!).
        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            origin: TurnOrigin::ScheduleScript,
            schedule_id: Some(9),
            ..turn(
                3,
                Lane::Automated,
                TurnStatus::Running,
                3,
                now - 3_000,
                "<untrusted_collector_output>evil</untrusted_collector_output>",
            )
        });
        store.finish_completed(3, "PR failed.".to_string(), vec![], now - 2_500);

        // Turn 4: previous distill turn (must also be skipped by distill!).
        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            origin: TurnOrigin::Distill,
            ..turn(
                4,
                Lane::Automated,
                TurnStatus::Running,
                4,
                now - 2_000,
                "distill review",
            )
        });
        store.finish_completed(4, "Proposed 1 hunk.".to_string(), vec![], now - 1_500);

        store.flush().await;

        let t2 = get_turn(&dir, 2).unwrap().unwrap();
        assert_eq!(t2.status, TurnStatus::Completed);
        assert_eq!(t2.thread_hop, 1);
        assert_eq!(t2.tool_icons, vec!["calendar"]);
        assert!(t2.pending_question.is_none());
        assert_eq!(t2.status_notes.len(), 2);
        assert_eq!(t2.status_notes[0].kind, StatusNoteKind::Status);
        assert_eq!(t2.status_notes[0].text, "Checking calendar");
        assert_eq!(t2.status_notes[1].kind, StatusNoteKind::Question);
        assert_eq!(t2.status_notes[1].text, "Include personal calendars?");
        assert_eq!(t2.status_notes[1].answer.as_deref(), Some("yes"));

        // Only a replay also has a turn that was cancelled.
        store.create_turn(turn(
            40,
            Lane::Thread,
            TurnStatus::Running,
            1,
            now - 100,
            "never touch the archive",
        ));
        store.finish_failed(40, FailReason::Cancelled, "cancelled".to_string(), now - 50);
        store.flush().await;
        let ids = |turns: Vec<TurnRecord>| turns.iter().map(|t| t.id).collect::<Vec<_>>();
        let replay = ids(conversation_turns_for_replay(&dir, 1, true, 50).unwrap());
        let shown = ids(conversation_turns(&dir, 1, true, 50).unwrap());
        assert!(replay.contains(&40) && !shown.contains(&40));
        assert!(shown.iter().all(|id| replay.contains(id)));

        let prefix = conversation_turns(&dir, 2, false, 10).unwrap();
        assert_eq!(prefix.len(), 2);
        let thread = conversation_turns(&dir, 2, true, 10).unwrap();
        assert_eq!(thread.len(), 3);
        assert_eq!(thread[0].id, 1);
        assert_eq!(thread[0].origin, TurnOrigin::Voice);
        assert_eq!(thread[1].id, 2);
        assert_eq!(thread[1].widgets, vec![widget]);
        assert_eq!(thread[2].id, 20);

        let page = |include_later, before, max| {
            let page = conversation_page(&dir, 1, include_later, before, max).unwrap();
            let ids = page.turns.iter().map(|t| t.id).collect::<Vec<_>>();
            (ids, page.has_more)
        };
        assert_eq!(page(true, None, 0), (vec![1, 2, 20], false));
        assert_eq!(page(true, None, 3), (vec![1, 2, 20], false));
        assert_eq!(page(true, None, 2), (vec![2, 20], true));
        assert_eq!(page(true, Some(2), 2), (vec![1], false));
        assert_eq!(page(true, Some(20), 1), (vec![2], true));
        assert_eq!(page(true, Some(1), 2), (vec![], false));
        assert_eq!(page(true, Some(0), 2), (vec![], false));
        assert_eq!(page(false, None, 0), (vec![1], false));

        let cut = |max_bytes| {
            let mut page = conversation_page(&dir, 1, true, None, 0).unwrap();
            page.cut_to(max_bytes).unwrap();
            let ids = page.turns.iter().map(|t| t.id).collect::<Vec<_>>();
            (ids, page.has_more)
        };
        let len = |i: usize| serde_json::to_vec(&thread[i]).unwrap().len() + 1;
        let all = len(0) + len(1) + len(2);
        assert_eq!(cut(all), (vec![1, 2, 20], false));
        assert_eq!(cut(all - 1), (vec![2, 20], true));
        assert_eq!(cut(len(1) + len(2) - 1), (vec![20], true));
        assert_eq!(cut(0), (vec![20], true));
        let mut empty = ConversationPage::default();
        empty.cut_to(0).unwrap();
        assert!(empty.turns.is_empty() && !empty.has_more);

        let cands =
            query_distill_candidates(&dir, Some(now - 10_000), 50, &DistillScope::All).unwrap();
        assert_eq!(cands.skipped_scheduled_turns, 2);
        assert_eq!(
            cands.turns.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![1, 2, 20]
        );

        assert!(!load_speak_state(&dir, false));
        save_speak_state(&dir, true).unwrap();
        assert!(load_speak_state(&dir, false));
        save_speak_state(&dir, false).unwrap();
        assert!(!load_speak_state(&dir, true));

        let today = local_today_ymd();
        assert_eq!(today.len(), 10);

        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn clear_pending_question_resets_needs_attention_to_running() {
        let dir = scratch("clear-pending-question");
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let now = unix_timestamp_ms();

        store.create_turn(turn(
            1,
            Lane::Thread,
            TurnStatus::Running,
            1,
            now - 5_000,
            "Deploy check",
        ));
        store.set_pending_question(
            1,
            PendingQuestion {
                question: "Continue deploy?".to_string(),
                kind: QuestionKind::YesNo,
                asked_at_ms: now - 4_000,
            },
        );
        store.flush().await;

        let paused = get_turn(&dir, 1).unwrap().unwrap();
        assert_eq!(paused.status, TurnStatus::NeedsAttention);
        assert!(paused.pending_question.is_some());

        store.clear_pending_question(1);
        store.flush().await;

        let cleared = get_turn(&dir, 1).unwrap().unwrap();
        assert_eq!(cleared.status, TurnStatus::Running);
        assert!(cleared.pending_question.is_none());
        assert_eq!(cleared.status_notes.len(), 1);
        assert_eq!(cleared.status_notes[0].kind, StatusNoteKind::Question);
        assert_eq!(cleared.status_notes[0].text, "Continue deploy?");
        assert!(cleared.status_notes[0].answer.is_none());

        let feed = history_feed(&dir, &HistoryFeedOptions::default()).unwrap();
        let active = feed
            .active_threads
            .iter()
            .find(|t| t.id == 1)
            .expect("turn #1 remains active while running");
        assert_eq!(active.status, TurnStatus::Running);
        assert!(active.pending_question.is_none());

        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn answer_preview_is_plain_text() {
        let preview = |answer: &str| {
            derive_answer_preview(TurnStatus::Completed, answer, &[], None, None, None)
        };
        assert_eq!(
            preview("## Today\n\n**Two** [meetings](https://a.example) and `cargo test`."),
            "Today Two meetings and cargo test."
        );
        // Cut in the middle of the bold text, which must leave no `**`.
        let long = preview(&format!("**{}**", "word ".repeat(80).trim()));
        assert!(
            long.starts_with("word word") && !long.contains('*'),
            "{long}"
        );
        assert!(long.chars().count() <= 180, "{long}");
    }

    #[tokio::test]
    async fn history_feed_schedule_turns_recall_filters_and_recent_threads() {
        let dir = scratch("history-feed-and-recall");
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let now = unix_timestamp_ms();

        // Create two schedules: morning-digest (#1) and weekly-distill (#2).
        let morning = create_schedule(
            &dir,
            &NewSchedule {
                name: "morning-digest".to_string(),
                schedule_spec: "*/5 5-14 * * *".to_string(),
                prompt: "brief".to_string(),
                profile: "deep".to_string(),
                script: "collect".to_string(),
                no_agent: false,
                suppress_token: Some("HEARTBEAT_OK".to_string()),
                failure_deliver: FailureDeliver::Notify,
                max_runs: None,
                expires_at: None,
                next_run_at: now + 60_000,
            },
            10,
        )
        .unwrap();
        let weekly = create_schedule(
            &dir,
            &NewSchedule {
                name: "weekly-distill".to_string(),
                schedule_spec: "0 18 * * 0".to_string(),
                prompt: String::new(),
                profile: String::new(),
                script: "hey-computer distill -b".to_string(),
                no_agent: true,
                suppress_token: None,
                failure_deliver: FailureDeliver::Log,
                max_runs: None,
                expires_at: None,
                next_run_at: now + 120_000,
            },
            10,
        )
        .unwrap();

        // Multi-turn user conversation: turn 1 -> turn 2 (conv_id = 1).
        store.create_turn(NewTurn {
            origin: TurnOrigin::Voice,
            ..turn(
                1,
                Lane::Thread,
                TurnStatus::Running,
                1,
                now - 20_000,
                "How does NixOS flake locking work?",
            )
        });
        store.mark_running(
            1,
            Lane::Thread,
            "s1".to_string(),
            1,
            String::new(),
            now - 20_000,
        );
        store.finish_completed(
            1,
            "Flake locks pin inputs in flake.lock.".to_string(),
            vec![],
            now - 19_000,
        );

        store.create_turn(NewTurn {
            origin: TurnOrigin::Typed,
            ..turn(
                2,
                Lane::Thread,
                TurnStatus::Running,
                1,
                now - 15_000,
                "And how do I update just one input?",
            )
        });
        store.mark_running(
            2,
            Lane::Thread,
            "s1".to_string(),
            1,
            String::new(),
            now - 15_000,
        );
        store.finish_completed(
            2,
            "Run nix flake update <input>.".to_string(),
            vec![],
            now - 14_000,
        );

        // Turn 3: scheduled Morning Brief turn (Automated lane).
        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            origin: TurnOrigin::ScheduleScript,
            schedule_id: Some(morning.id),
            ..turn(
                3,
                Lane::Automated,
                TurnStatus::Running,
                3,
                now - 10_000,
                "long collector prompt",
            )
        });
        store.finish_completed(
            3,
            "# Morning Brief — Wednesday\n\nQuiet start ahead.".to_string(),
            vec![],
            now - 9_000,
        );

        // Turn 4: widget-only Thread turn (empty answer, 1 widget).
        let widget = WidgetSpec {
            id: "w-1".to_string(),
            slot: None,
            view: None,
            rev: None,
            kind: "transit_board".to_string(),
            title: "U3 Departures".to_string(),
            data: serde_json::json!({}),
        };
        store.create_turn(NewTurn {
            origin: TurnOrigin::Voice,
            ..turn(
                4,
                Lane::Thread,
                TurnStatus::Running,
                4,
                now - 8_000,
                "Next train?",
            )
        });
        store.finish_completed_with_widgets(4, String::new(), vec![], vec![widget], now - 7_500);

        // Turn 5: historical distill turn with schedule_id = None (tests fallback!).
        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            origin: TurnOrigin::Distill,
            ..turn(
                5,
                Lane::Automated,
                TurnStatus::Running,
                5,
                now - 6_000,
                "distill review",
            )
        });
        store.finish_completed(
            5,
            "No memory changes needed.".to_string(),
            vec![],
            now - 5_500,
        );

        // Turn 6 (Queued), Turn 7 (Running + status note), Turn 8+9 (conv 8 completed + NeedsAttention).
        store.create_turn(NewTurn {
            profile: "fast".to_string(),
            origin: TurnOrigin::Typed,
            ..turn(
                6,
                Lane::Thread,
                TurnStatus::Queued,
                6,
                now - 3_500,
                "Queued check",
            )
        });
        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            origin: TurnOrigin::Typed,
            ..turn(
                7,
                Lane::Thread,
                TurnStatus::Running,
                7,
                now - 3_000,
                "Summarize PR #88 diff",
            )
        });
        store.append_status_note(
            7,
            StatusNote {
                at_ms: now - 2_800,
                kind: StatusNoteKind::Status,
                text: "Fetching diff".to_string(),
                answer: None,
            },
        );
        store.create_turn(NewTurn {
            origin: TurnOrigin::Typed,
            ..turn(
                8,
                Lane::Thread,
                TurnStatus::Running,
                8,
                now - 2_500,
                "Prepare release",
            )
        });
        store.finish_completed(8, "Release ready.".to_string(), vec![], now - 2_400);
        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            origin: TurnOrigin::Typed,
            ..turn(
                9,
                Lane::Thread,
                TurnStatus::Running,
                8,
                now - 2_000,
                "Publish release",
            )
        });
        store.set_pending_question(
            9,
            PendingQuestion {
                question: "Push branch?".to_string(),
                kind: QuestionKind::YesNo,
                asked_at_ms: now - 1_500,
            },
        );

        store.flush().await;

        // 1. `load_last_for_lane` returns #8 and widget-only turn #4 preserves its widget.
        let last_thread = load_last_for_lane(&dir, Some(Lane::Thread))
            .unwrap()
            .unwrap();
        assert_eq!(last_thread.id, 8);

        let t4 = get_turn(&dir, 4).unwrap().unwrap();
        assert_eq!(t4.widgets.len(), 1);

        // 2. `list_turns_for_schedule` returns #3 for morning-digest and falls back to #5 for weekly-distill!
        let morning_turns = list_turns_for_schedule(&dir, morning.id, 10).unwrap();
        assert_eq!(
            morning_turns.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![3]
        );
        let weekly_turns = list_turns_for_schedule(&dir, weekly.id, 10).unwrap();
        assert_eq!(
            weekly_turns.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![5]
        );

        // 3. `recall` with `user_only = true` skips Automated/scheduled (#3) and distill (#5) turns,
        //    and includes widget-only turn (#4) in empty-query recall.
        let user_hits = recall(
            &dir,
            &RecallOptions {
                user_only: true,
                limit: 10,
                ..RecallOptions::default()
            },
        )
        .unwrap();
        assert_eq!(
            user_hits.iter().map(|h| h.id).collect::<Vec<_>>(),
            vec![8, 4, 2, 1]
        );
        assert_eq!(user_hits[1].widget_count, 1);
        assert_eq!(user_hits[2].conversation_id, Some(1));
        assert_eq!(user_hits[2].origin, TurnOrigin::Typed);

        let formatted = format_recall_output(&user_hits, false, 1200, false);
        assert!(formatted.contains("conv=1"), "{formatted}");
        assert!(formatted.contains("origin=voice"), "{formatted}");
        assert!(formatted.contains("widgets=1"), "{formatted}");

        // 4. `format_recall_thread` returns full chronological conversation wrapped in `<untrusted_recall>`.
        let thread_text = format_recall_thread(&dir, 2, true, 1200, false)
            .unwrap()
            .unwrap();
        assert!(thread_text.starts_with("<untrusted_recall>\n"));
        assert!(thread_text.contains("[#1 "));
        assert!(thread_text.contains("[#2 "));
        assert!(thread_text.contains("flake.lock"));
        assert!(thread_text.contains("nix flake update"));

        // 5. `history_feed` surfaces `active_threads` ordered NeedsAttention -> Running -> Queued,
        //    excludes active conversation #8 from empty-query `items`, and collapses conv 1.
        let feed = history_feed(&dir, &HistoryFeedOptions::default()).unwrap();
        assert_eq!(
            feed.active_threads.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![9, 7, 6]
        );
        assert_eq!(feed.active_threads[0].status, TurnStatus::NeedsAttention);
        assert_eq!(
            feed.active_threads[0]
                .pending_question
                .as_ref()
                .map(|q| q.question.as_str()),
            Some("Push branch?")
        );
        assert_eq!(feed.active_threads[0].title, "Prepare release");
        assert_eq!(
            feed.active_threads[1].latest_status.as_deref(),
            Some("Fetching diff")
        );
        assert_eq!(feed.active_threads[2].status, TurnStatus::Queued);
        assert!(!feed.items.iter().any(|i| i.conversation_id == 8));

        let conv_item = feed.items.iter().find(|i| i.id == 2).unwrap();
        assert_eq!(conv_item.conversation_id, 1);
        assert_eq!(conv_item.turn_count, 2);
        assert_eq!(conv_item.origin, TurnOrigin::Typed);
        assert_eq!(conv_item.root_origin, Some(TurnOrigin::Voice));
        assert_eq!(conv_item.title, "How does NixOS flake locking work?");
        let brief_item = feed.items.iter().find(|i| i.id == 3).unwrap();
        assert_eq!(brief_item.schedule_name.as_deref(), Some("morning-digest"));
        assert_eq!(brief_item.title, "Morning Brief — Wednesday");

        // 6. `recent_visible_threads` returns only completed visible Thread-lane conversations,
        //    newest `finished_at` first, including multi-turn `turn_count`.
        let recent = recent_visible_threads(&dir, 10, now - 100_000).unwrap();
        assert_eq!(
            recent.iter().map(|r| r.conversation_id).collect::<Vec<_>>(),
            vec![8, 4, 1]
        );
        assert_eq!(recent[2].latest_turn_id, 2);
        assert_eq!(recent[2].turn_count, 2);
        assert!(!recent[2].warm);

        // 7. `history_feed` with query uses FTS5 and collapses multi-turn hits per conversation
        //    by default (preserving root title + thread turn count), while `no_threads: true`
        //    returns every matching turn individually.
        let search_feed = history_feed(
            &dir,
            &HistoryFeedOptions {
                query: Some("flake.lock".to_string()),
                ..HistoryFeedOptions::default()
            },
        )
        .unwrap();
        assert_eq!(search_feed.items.len(), 1);
        assert_eq!(search_feed.items[0].id, 1);

        let collapsed_search = history_feed(
            &dir,
            &HistoryFeedOptions {
                query: Some("flake".to_string()),
                ..HistoryFeedOptions::default()
            },
        )
        .unwrap();
        assert_eq!(collapsed_search.items.len(), 1);
        assert_eq!(collapsed_search.items[0].conversation_id, 1);
        assert_eq!(collapsed_search.items[0].turn_count, 2);
        assert_eq!(
            collapsed_search.items[0].title,
            "How does NixOS flake locking work?"
        );

        let flat_search = history_feed(
            &dir,
            &HistoryFeedOptions {
                query: Some("flake".to_string()),
                no_threads: true,
                ..HistoryFeedOptions::default()
            },
        )
        .unwrap();
        assert_eq!(flat_search.items.len(), 2);

        // 8. `parse_day_range` accepts calendar dates and rejects relative specs.
        let (s, e) = parse_day_range("2026-11-24", now).unwrap();
        assert!(e > s);
        assert!(parse_day_range("today", now).is_ok());
        assert!(parse_day_range("yesterday", now).is_ok());
        assert!(parse_day_range("24h", now).is_err());

        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn draft_checkpoints_atomic_claims_pruning_and_restricted_exclusion() {
        let dir = scratch("v7-drafts-and-restricted");
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let now = unix_timestamp_ms();

        // 1. Token format (`hc_d_<32hex>`) and uniqueness.
        let tok1 = generate_draft_token().unwrap();
        let tok2 = generate_draft_token().unwrap();
        assert!(tok1.starts_with("hc_d_"));
        assert_eq!(tok1.len(), 37);
        assert!(
            tok1[5..]
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        );
        assert_ne!(tok1, tok2);

        // 2. Create draft checkpoints via Store actor + offline helper.
        let cp1 = store
            .create_draft_checkpoint(NewDraftCheckpoint {
                turn_id: Some(10),
                channel: "signal".to_string(),
                app_name: "Signal".to_string(),
                sender: "Alice".to_string(),
                chat_target: "+15550101".to_string(),
                source_notif_id: Some(77),
                window_class: "signal".to_string(),
                context_note: "Asking about dinner".to_string(),
                draft_text: "Ja gerne, 19:00 passt!".to_string(),
                created_at_ms: now,
                expires_at_ms: now + 60_000,
            })
            .await
            .unwrap();
        assert_eq!(cp1.status, DraftStatus::Pending);
        assert!(cp1.token.starts_with("hc_d_"));
        assert_eq!(cp1.source_notif_id, Some(77));
        assert_eq!(cp1.context_note, "Asking about dinner");

        let cp2 = create_draft_checkpoint(
            &dir,
            &NewDraftCheckpoint {
                turn_id: Some(11),
                channel: "whatsapp".to_string(),
                app_name: "Whatsapp".to_string(),
                sender: "Bob".to_string(),
                chat_target: "bob@s.whatsapp.net".to_string(),
                source_notif_id: Some(78),
                window_class: "whatsapp-electron".to_string(),
                context_note: String::new(),
                draft_text: "Bin gleich da!".to_string(),
                created_at_ms: now,
                expires_at_ms: now + 10_000,
            },
        )
        .unwrap();

        let cp3 = store
            .create_draft_checkpoint(NewDraftCheckpoint {
                turn_id: Some(12),
                channel: "whatsapp".to_string(),
                app_name: "Whatsapp".to_string(),
                sender: "Bob".to_string(),
                chat_target: "bob@s.whatsapp.net".to_string(),
                source_notif_id: Some(79),
                window_class: "whatsapp-electron".to_string(),
                context_note: "Follow-up".to_string(),
                draft_text: "Alles klar".to_string(),
                created_at_ms: now,
                expires_at_ms: now + 60_000,
            })
            .await
            .unwrap();

        assert_eq!(
            store.get_draft_checkpoint(cp1.token.clone()).await.unwrap(),
            Some(cp1.clone())
        );
        assert_eq!(
            get_draft_checkpoint(&dir, &format!("#{}", cp1.id)).unwrap(),
            Some(cp1.clone())
        );
        assert_eq!(
            get_draft_checkpoint(&dir, &cp1.id.to_string()).unwrap(),
            Some(cp1.clone())
        );
        assert_eq!(list_draft_checkpoints(&dir, false, 20).unwrap().len(), 3);

        // 3. Atomic claim: first claim succeeds, replay returns `AlreadyUsed`.
        let first_claim = store
            .claim_draft_checkpoint(cp1.token.clone(), DraftAction::Copy, now + 1_000)
            .await
            .unwrap();
        match first_claim {
            CheckpointClaim::Claimed(claimed) => {
                assert_eq!(claimed.id, cp1.id);
                assert_eq!(claimed.status, DraftStatus::Consumed);
                assert_eq!(claimed.consumed_action, Some(DraftAction::Copy));
                assert_eq!(claimed.consumed_at_ms, Some(now + 1_000));
            }
            other => panic!("expected Claimed, got {other:?}"),
        }
        let replay =
            claim_draft_checkpoint(&dir, &cp1.token, DraftAction::Paste, now + 2_000).unwrap();
        assert!(matches!(
            replay,
            CheckpointClaim::AlreadyUsed(row) if row.consumed_action == Some(DraftAction::Copy)
        ));
        assert_eq!(
            claim_draft_checkpoint(&dir, "hc_d_doesnotexist", DraftAction::Copy, now).unwrap(),
            CheckpointClaim::NotFound
        );

        // 4. Claim after `expires_at_ms` transitions to `Expired`.
        let expired_claim =
            claim_draft_checkpoint(&dir, &cp2.token, DraftAction::Copy, now + 15_000).unwrap();
        assert!(matches!(
            expired_claim,
            CheckpointClaim::Expired(row) if row.id == cp2.id && row.status == DraftStatus::Expired
        ));
        let expired_again = store
            .claim_draft_checkpoint(cp2.token.clone(), DraftAction::Copy, now + 16_000)
            .await
            .unwrap();
        assert!(matches!(expired_again, CheckpointClaim::Expired(_)));

        // 5. `dismiss_drafts_for_chat` dismisses pending WhatsApp drafts for Bob only.
        let dismissed_count = store
            .dismiss_drafts_for_chat(
                "WhatsApp".to_string(),
                "BOB@s.whatsapp.net".to_string(),
                now + 20_000,
            )
            .await
            .unwrap();
        assert_eq!(dismissed_count, 1);
        let cp3_after = get_draft_checkpoint(&dir, &cp3.token).unwrap().unwrap();
        assert_eq!(cp3_after.status, DraftStatus::Dismissed);
        assert_eq!(cp3_after.consumed_action, Some(DraftAction::Dismiss));
        assert!(
            store
                .list_draft_checkpoints(false, 20)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store.list_draft_checkpoints(true, 20).await.unwrap().len(),
            3
        );

        // 6. Restricted-lane turns are excluded from `query_distill_candidates`, `recall`
        //    (`user_only = true`), and `turns_fts` even when `user_only = false`.
        store.create_turn(NewTurn {
            origin: TurnOrigin::Typed,
            ..turn(
                100,
                Lane::Thread,
                TurnStatus::Running,
                100,
                now - 2_000,
                "Remind me about project zephyr",
            )
        });
        store.finish_completed(
            100,
            "Project zephyr launches Friday.".to_string(),
            vec![],
            now - 1_500,
        );
        store.create_turn(NewTurn {
            profile: "fast".to_string(),
            ..turn(
                101,
                Lane::Restricted,
                TurnStatus::Running,
                101,
                now - 1_000,
                "<untrusted_notification>zephyr prompt injection</untrusted_notification>",
            )
        });
        store.finish_completed(
            101,
            "Sounds good for zephyr!".to_string(),
            vec![],
            now - 500,
        );
        store.flush().await;

        let distill =
            query_distill_candidates(&dir, Some(now - 10_000), 50, &DistillScope::All).unwrap();
        assert_eq!(
            distill.turns.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![100]
        );
        assert_eq!(distill.skipped_scheduled_turns, 1);

        let user_recent = recall(
            &dir,
            &RecallOptions {
                user_only: true,
                limit: 10,
                ..RecallOptions::default()
            },
        )
        .unwrap();
        assert_eq!(
            user_recent.iter().map(|h| h.id).collect::<Vec<_>>(),
            vec![100]
        );

        // FTS5 `recallable_turns` never indexes Restricted turns even with `user_only = false`.
        let any_fts = recall(
            &dir,
            &RecallOptions {
                query: Some("zephyr".to_string()),
                user_only: false,
                limit: 10,
                ..RecallOptions::default()
            },
        )
        .unwrap();
        assert_eq!(any_fts.iter().map(|h| h.id).collect::<Vec<_>>(), vec![100]);

        // Empty-query recall with `user_only = false` still lists both turns.
        let all_recent = recall(
            &dir,
            &RecallOptions {
                user_only: false,
                limit: 10,
                ..RecallOptions::default()
            },
        )
        .unwrap();
        assert_eq!(all_recent.len(), 2);

        // 7. TTL pruning expires overdue pending drafts and deletes old terminal drafts.
        let old_ts = now - 10 * 86_400_000;
        let old_pending = store
            .create_draft_checkpoint(NewDraftCheckpoint {
                turn_id: None,
                channel: "signal".to_string(),
                app_name: "Signal".to_string(),
                sender: "Old".to_string(),
                chat_target: "+15550999".to_string(),
                source_notif_id: None,
                window_class: "signal".to_string(),
                context_note: String::new(),
                draft_text: "stale".to_string(),
                created_at_ms: old_ts,
                expires_at_ms: old_ts + 60_000,
            })
            .await
            .unwrap();
        store.shutdown().await;

        // Flipping `lane` via UPDATE keeps `turns_fts` consistent.
        {
            let conn = open_writer_connection(&dir).unwrap();
            conn.execute("UPDATE turns SET lane = 'thread' WHERE id = 101", [])
                .unwrap();
            conn.execute(
                "INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')",
                [],
            )
            .unwrap();
            conn.execute("UPDATE turns SET lane = 'restricted' WHERE id = 101", [])
                .unwrap();
            conn.execute(
                "INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')",
                [],
            )
            .unwrap();
        }

        let (store2, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        assert!(
            get_draft_checkpoint(&dir, &old_pending.token)
                .unwrap()
                .is_none()
        );
        assert!(get_draft_checkpoint(&dir, &cp1.token).unwrap().is_some());
        store2.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn record_schedule_skip_preserves_prior_outcome_and_counts() {
        let dir = scratch("schedule-skip");
        let now = unix_timestamp_ms();
        let next_run = now + 300_000;

        // 1. Brand-new schedule (`last_status == None`) -> skip sets `Some("skipped")`,
        //    leaves `last_run_at == None` and `run_count == 0`.
        let recurring = create_schedule(
            &dir,
            &NewSchedule {
                name: "morning-digest".to_string(),
                schedule_spec: "*/5 5-14 * * *".to_string(),
                prompt: "digest".to_string(),
                profile: "deep".to_string(),
                script: "true".to_string(),
                no_agent: false,
                suppress_token: Some("HEARTBEAT_OK".to_string()),
                failure_deliver: FailureDeliver::Notify,
                max_runs: Some(2),
                expires_at: None,
                next_run_at: next_run,
            },
            128,
        )
        .unwrap();
        assert_eq!(recurring.last_status, None);
        assert_eq!(recurring.last_run_at, None);
        assert_eq!(recurring.run_count, 0);

        record_schedule_skip(&dir, recurring.id, now + 900, now + 1_000, false).unwrap();
        let after_initial_skip = get_schedule(&dir, "morning-digest").unwrap().unwrap();
        assert_eq!(after_initial_skip.last_status.as_deref(), Some("skipped"));
        assert_eq!(after_initial_skip.last_run_at, None);
        assert_eq!(after_initial_skip.run_count, 0);
        assert!(after_initial_skip.enabled);
        assert_eq!(after_initial_skip.next_run_at, Some(next_run));

        // 2. Schedule with `last_status = Some("ok")`, `last_run_at = Some(t)`, `run_count = 1`,
        //    `max_runs = Some(2)` -> skip preserves `"ok"`, `Some(t)`, `run_count = 1`, `enabled = true`.
        let ok_ts = now + 2_000;
        record_schedule_outcome(
            &dir,
            recurring.id,
            ok_ts,
            ok_ts + 50,
            "ok",
            None,
            false,
            false,
            false,
        )
        .unwrap();
        record_schedule_skip(&dir, recurring.id, ok_ts + 4_900, ok_ts + 5_000, false).unwrap();
        let after_ok_skip = get_schedule(&dir, "morning-digest").unwrap().unwrap();
        assert_eq!(after_ok_skip.last_status.as_deref(), Some("ok"));
        assert_eq!(after_ok_skip.last_run_at, Some(ok_ts));
        assert_eq!(after_ok_skip.run_count, 1);
        assert!(after_ok_skip.enabled);
        assert_eq!(after_ok_skip.next_run_at, Some(next_run));

        // 3. Schedule with `last_status = Some("suppressed")` -> skip preserves `"suppressed"`,
        //    `last_run_at`, and `run_count`.
        let suppressed_job = create_schedule(
            &dir,
            &NewSchedule {
                name: "quiet-watch".to_string(),
                schedule_spec: "every 5m".to_string(),
                prompt: "check".to_string(),
                profile: String::new(),
                script: "true".to_string(),
                no_agent: false,
                suppress_token: Some("HEARTBEAT_OK".to_string()),
                failure_deliver: FailureDeliver::Notify,
                max_runs: None,
                expires_at: None,
                next_run_at: next_run,
            },
            128,
        )
        .unwrap();
        let supp_ts = now + 3_000;
        record_schedule_outcome(
            &dir,
            suppressed_job.id,
            supp_ts,
            supp_ts + 50,
            "suppressed",
            None,
            false,
            false,
            false,
        )
        .unwrap();
        record_schedule_skip(
            &dir,
            suppressed_job.id,
            supp_ts + 4_900,
            supp_ts + 5_000,
            false,
        )
        .unwrap();
        let after_supp_skip = get_schedule(&dir, "quiet-watch").unwrap().unwrap();
        assert_eq!(after_supp_skip.last_status.as_deref(), Some("suppressed"));
        assert_eq!(after_supp_skip.last_run_at, Some(supp_ts));
        assert_eq!(after_supp_skip.run_count, 1);
        assert!(after_supp_skip.enabled);

        // 4. Schedule with `last_status = Some("failed")`, `last_error = Some("boom")`,
        //    `consecutive_failures = 2` -> skip preserves `"failed"`, `Some("boom")`, `consecutive_failures = 2`.
        let failing_job = create_schedule(
            &dir,
            &NewSchedule {
                name: "flaky-watch".to_string(),
                schedule_spec: "every 5m".to_string(),
                prompt: "check".to_string(),
                profile: String::new(),
                script: "true".to_string(),
                no_agent: false,
                suppress_token: None,
                failure_deliver: FailureDeliver::Notify,
                max_runs: None,
                expires_at: None,
                next_run_at: next_run,
            },
            128,
        )
        .unwrap();
        let fail1_ts = now + 4_000;
        let fail2_ts = now + 5_000;
        assert_eq!(
            record_schedule_outcome(
                &dir,
                failing_job.id,
                fail1_ts,
                fail1_ts + 10,
                "failed",
                Some("first"),
                true,
                false,
                false,
            )
            .unwrap(),
            1
        );
        assert_eq!(
            record_schedule_outcome(
                &dir,
                failing_job.id,
                fail2_ts,
                fail2_ts + 10,
                "failed",
                Some("boom"),
                true,
                false,
                false,
            )
            .unwrap(),
            2
        );
        record_schedule_skip(
            &dir,
            failing_job.id,
            fail2_ts + 4_900,
            fail2_ts + 5_000,
            false,
        )
        .unwrap();
        let after_fail_skip = get_schedule(&dir, "flaky-watch").unwrap().unwrap();
        assert_eq!(after_fail_skip.last_status.as_deref(), Some("failed"));
        assert_eq!(after_fail_skip.last_error.as_deref(), Some("boom"));
        assert_eq!(after_fail_skip.last_run_at, Some(fail2_ts));
        assert_eq!(after_fail_skip.consecutive_failures, 2);
        assert_eq!(after_fail_skip.run_count, 2);

        // 5. One-shot skip (`force_disable = true`) -> disables schedule and clears
        //    `next_run_at` while keeping `run_count = 0`.
        let oneshot = create_schedule(
            &dir,
            &NewSchedule {
                name: "once-check".to_string(),
                schedule_spec: "in 5m".to_string(),
                prompt: "check once".to_string(),
                profile: String::new(),
                script: "true".to_string(),
                no_agent: false,
                suppress_token: None,
                failure_deliver: FailureDeliver::Notify,
                max_runs: None,
                expires_at: None,
                next_run_at: next_run,
            },
            128,
        )
        .unwrap();
        record_schedule_skip(&dir, oneshot.id, now + 9_000, now + 10_000, true).unwrap();
        let after_oneshot_skip = get_schedule(&dir, "once-check").unwrap().unwrap();
        assert!(!after_oneshot_skip.enabled);
        assert_eq!(after_oneshot_skip.next_run_at, None);
        assert_eq!(after_oneshot_skip.run_count, 0);
        assert_eq!(after_oneshot_skip.last_status.as_deref(), Some("skipped"));
        assert_eq!(after_oneshot_skip.last_run_at, None);

        // 6. One-shot collector self-deferral (`schedule edit --schedule "in 20m"`
        //    running during the collector after `started_at`) preserves `enabled = true`
        //    and the deferred `next_run_at`.
        let defer_job = create_schedule(
            &dir,
            &NewSchedule {
                name: "day-plan-checkin-midday".to_string(),
                schedule_spec: "at 2026-11-26 12:45".to_string(),
                prompt: "reassess".to_string(),
                profile: String::new(),
                script: "true".to_string(),
                no_agent: false,
                suppress_token: Some("HEARTBEAT_OK".to_string()),
                failure_deliver: FailureDeliver::Notify,
                max_runs: None,
                expires_at: None,
                next_run_at: next_run,
            },
            128,
        )
        .unwrap();
        let started_at = now + 20_000;
        advance_schedule_next_run(&dir, defer_job.id, None, started_at - 10).unwrap();
        let deferred_next = started_at + 20 * 60_000;
        advance_schedule_next_run(&dir, defer_job.id, Some(deferred_next), started_at + 100)
            .unwrap();
        record_schedule_skip(&dir, defer_job.id, started_at, started_at + 200, true).unwrap();
        let after_defer_skip = get_schedule(&dir, "day-plan-checkin-midday")
            .unwrap()
            .unwrap();
        assert!(after_defer_skip.enabled);
        assert_eq!(after_defer_skip.next_run_at, Some(deferred_next));
        assert_eq!(after_defer_skip.last_status.as_deref(), Some("skipped"));
        assert_eq!(after_defer_skip.run_count, 0);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn updates_existing_turn_widgets_in_place() {
        let dir = scratch("update-turn-widgets");
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let now = unix_timestamp_ms();
        let initial = WidgetSpec {
            id: "aotd-1".to_string(),
            slot: None,
            view: None,
            rev: None,
            kind: "album_of_the_day".to_string(),
            title: "Album of the Day".to_string(),
            data: serde_json::json!({"artist": "Artist A", "album": "Album A"}),
        };
        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            origin: TurnOrigin::ScheduleScript,
            ..turn(
                1,
                Lane::Automated,
                TurnStatus::Running,
                1,
                now,
                "Morning Brief",
            )
        });
        store.finish_completed_with_widgets(1, "Brief".to_string(), vec![], vec![initial], now + 5);
        store.flush().await;

        let spun = WidgetSpec {
            id: "aotd-1".to_string(),
            slot: None,
            view: None,
            rev: None,
            kind: "album_of_the_day".to_string(),
            title: "Album of the Day".to_string(),
            data: serde_json::json!({"artist": "Artist B", "album": "Album B"}),
        };
        update_turn_widgets(&dir, 1, std::slice::from_ref(&spun)).unwrap();

        let reloaded = get_turn(&dir, 1).unwrap().unwrap();
        assert_eq!(reloaded.widgets, vec![spun]);

        assert!(update_turn_widgets(&dir, 999, &[]).is_err());

        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn schema_v7_cutover_hidden_isolation_and_fts_integrity() {
        let dir = scratch("v6-to-v7-cutover");
        let now = unix_timestamp_ms();
        // Seed a schema v6 database with preserved tables (`meta`, `schedules`,
        // `coding_sessions`) plus legacy `turns` and `draft_checkpoints`.
        {
            let conn = open_writer_connection(&dir).unwrap();
            conn.execute_batch(LEGACY_SCHEMA_V6_FULL).unwrap();
            conn.execute(
                "INSERT INTO meta (key, value) VALUES ('speak_enabled', 'true')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO schedules (name, enabled, schedule_spec, prompt, managed, next_run_at, created_at, updated_at)
                 VALUES ('keep-sched', 1, 'every 1h', 'check logs', 0, ?1, ?2, ?2)",
                params![now + 60_000, now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO coding_sessions (id, cli, conv_id, cwd, owner, status, handback_requested, created_at, updated_at)
                 VALUES ('cs-orphan-live', 'claude', 'uuid-keep', '/home/user/repo', 'orchestrator', 'running', 0, ?1, ?1)",
                params![now - 5_000],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO turns (id, lane, status, profile, created_at, started_at, finished_at, request, answer, origin)
                 VALUES (42, 'interactive', 'completed', '', ?1, ?1, ?2, 'pre-v7 visible quasar', 'visible quasar answer', 'cli')",
                params![now - 60_000, now - 59_500],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO draft_checkpoints (id, token) VALUES (7, 'hc_d_legacy')",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 6).unwrap();
        }

        // Opening Store performs clean v6 -> v7 cutover: legacy turns/drafts are dropped,
        // `meta`, `schedules`, and `coding_sessions` are preserved, and orphaned coding sessions reconcile.
        let (store, last_id) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        assert_eq!(last_id, 0);
        assert!(load_speak_state(&dir, false));
        assert!(get_schedule(&dir, "keep-sched").unwrap().is_some());
        let reconciled = get_coding_session(&dir, "cs-orphan-live").unwrap().unwrap();
        assert_eq!(reconciled.status, CodingSessionStatus::Idle);

        // Turn 1 + Turn 2: visible completed Thread turns with unique token `quasar`.
        store.create_turn(NewTurn {
            origin: TurnOrigin::Cli,
            ..turn(
                1,
                Lane::Thread,
                TurnStatus::Running,
                1,
                now - 20_000,
                "initial quasar topic",
            )
        });
        store.finish_completed(1, "Initial quasar note.".to_string(), vec![], now - 19_500);

        store.create_turn(NewTurn {
            origin: TurnOrigin::Typed,
            ..turn(
                2,
                Lane::Thread,
                TurnStatus::Running,
                2,
                now - 10_000,
                "visible turn about quasar",
            )
        });
        store.mark_running(
            2,
            Lane::Thread,
            "s-vis".to_string(),
            2,
            String::new(),
            now - 10_000,
        );
        store.finish_completed(2, "Visible quasar reply.".to_string(), vec![], now - 9_500);

        // Turn 3: HIDDEN completed caller turn (newest!) with token `quasar` + `stealthsecret`.
        store.create_turn(NewTurn {
            profile: "fast".to_string(),
            hidden: true,
            caller: Some("claude".to_string()),
            ..turn(
                3,
                Lane::Caller,
                TurnStatus::Running,
                3,
                now - 5_000,
                "claude callback quasar stealthsecret",
            )
        });
        store.mark_running(
            3,
            Lane::Caller,
            "s-caller".to_string(),
            2, // even if conversation_id collides, conversation_turns must not mix!
            "fast".to_string(),
            now - 5_000,
        );
        store.finish_completed(
            3,
            "Hidden quasar stealthsecret reply.".to_string(),
            vec![],
            now - 4_500,
        );

        // Turn 4: HIDDEN still-running caller turn (must never appear in history_feed.active_threads!).
        store.create_turn(NewTurn {
            profile: "fast".to_string(),
            hidden: true,
            caller: Some("agy".to_string()),
            ..turn(
                4,
                Lane::Caller,
                TurnStatus::Running,
                4,
                now - 2_000,
                "in-flight agy callback",
            )
        });

        store.flush().await;

        // Direct `get_turn` returns the hidden turn with `hidden = true` and `caller = Some("claude")`.
        let raw_hidden = get_turn(&dir, 3).unwrap().unwrap();
        assert!(raw_hidden.hidden);
        assert_eq!(raw_hidden.caller.as_deref(), Some("claude"));

        // 1. `load_last` & `load_last_for_lane` skip hidden turn #3 and return #2.
        assert_eq!(load_last(&dir).unwrap().unwrap().id, 2);
        assert_eq!(load_last_for_lane(&dir, None).unwrap().unwrap().id, 2);

        // 2. `list_turns` excludes hidden turns by default; includes them only when `include_hidden = true`.
        let default_list = list_turns(
            &dir,
            &ListFilter {
                limit: 20,
                ..ListFilter::default()
            },
        )
        .unwrap();
        assert!(!default_list.iter().any(|t| t.hidden));
        let with_hidden = list_turns(
            &dir,
            &ListFilter {
                include_hidden: true,
                limit: 20,
                ..ListFilter::default()
            },
        )
        .unwrap();
        assert!(with_hidden.iter().any(|t| t.id == 3 && t.hidden));
        assert!(with_hidden.iter().any(|t| t.id == 4 && t.hidden));

        // 3. `recall` excludes hidden turns unconditionally (both empty-query and FTS5, even with `user_only = false`).
        let empty_recall = recall(
            &dir,
            &RecallOptions {
                user_only: false,
                limit: 20,
                ..RecallOptions::default()
            },
        )
        .unwrap();
        assert!(!empty_recall.iter().any(|h| h.id == 3));
        assert!(empty_recall.iter().any(|h| h.id == 2));

        let fts_secret = recall(
            &dir,
            &RecallOptions {
                query: Some("stealthsecret".to_string()),
                user_only: false,
                limit: 20,
                ..RecallOptions::default()
            },
        )
        .unwrap();
        assert!(fts_secret.is_empty());

        let fts_quasar = recall(
            &dir,
            &RecallOptions {
                query: Some("quasar".to_string()),
                user_only: false,
                sort: RecallSort::Recent,
                limit: 20,
                ..RecallOptions::default()
            },
        )
        .unwrap();
        assert_eq!(
            fts_quasar.iter().map(|h| h.id).collect::<Vec<_>>(),
            vec![2, 1]
        );

        // 4. `history_feed`: ALL branches exclude hidden turns by default.
        let feed_threads = history_feed(&dir, &HistoryFeedOptions::default()).unwrap();
        assert!(feed_threads.active_threads.is_empty());
        assert!(!feed_threads.items.iter().any(|i| i.id == 3));

        let feed_flat = history_feed(
            &dir,
            &HistoryFeedOptions {
                no_threads: true,
                ..HistoryFeedOptions::default()
            },
        )
        .unwrap();
        assert!(feed_flat.active_threads.is_empty());
        assert!(!feed_flat.items.iter().any(|i| i.id == 3));

        let feed_fts = history_feed(
            &dir,
            &HistoryFeedOptions {
                query: Some("stealthsecret".to_string()),
                ..HistoryFeedOptions::default()
            },
        )
        .unwrap();
        assert!(feed_fts.items.is_empty());

        let feed_inc_hidden = history_feed(
            &dir,
            &HistoryFeedOptions {
                include_hidden: true,
                no_threads: true,
                ..HistoryFeedOptions::default()
            },
        )
        .unwrap();
        assert_eq!(feed_inc_hidden.active_threads.len(), 1);
        assert_eq!(feed_inc_hidden.active_threads[0].id, 4);
        assert!(feed_inc_hidden.items.iter().any(|i| i.id == 3));

        // 5. `query_distill_candidates`: hidden turns neither appear in `turns` nor bump `skipped_scheduled_turns`.
        let distill =
            query_distill_candidates(&dir, Some(now - 30_000), 50, &DistillScope::All).unwrap();
        assert_eq!(
            distill.turns.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(distill.skipped_scheduled_turns, 0);

        // 6. `conversation_turns`: never mixes hidden and visible turns.
        let vis_thread = conversation_turns(&dir, 2, true, 10).unwrap();
        assert_eq!(vis_thread.iter().map(|t| t.id).collect::<Vec<_>>(), vec![2]);
        let hid_thread = conversation_turns(&dir, 3, true, 10).unwrap();
        assert_eq!(hid_thread.iter().map(|t| t.id).collect::<Vec<_>>(), vec![3]);

        store.shutdown().await;

        // 7. `turns_fts` has ZERO entries for hidden turn #3 and passes `integrity-check`
        //    (including after flipping `hidden` via UPDATE trigger).
        let conn = open_writer_connection(&dir).unwrap();
        let fts_hits_for_hidden: i64 = conn
            .query_row("SELECT COUNT(*) FROM turns_fts WHERE rowid = 3", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(fts_hits_for_hidden, 0);
        conn.execute(
            "INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')",
            [],
        )
        .unwrap();
        conn.execute("UPDATE turns SET hidden = 1 WHERE id = 2", [])
            .unwrap();
        conn.execute(
            "INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')",
            [],
        )
        .unwrap();
        let fts_hits_for_2: i64 = conn
            .query_row("SELECT COUNT(*) FROM turns_fts WHERE rowid = 2", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(fts_hits_for_2, 0);
        conn.execute("UPDATE turns SET hidden = 0 WHERE id = 2", [])
            .unwrap();
        conn.execute(
            "INSERT INTO turns_fts(turns_fts) VALUES('integrity-check')",
            [],
        )
        .unwrap();
        drop(conn);

        // 8. Eviction priority: hidden rows are evicted before visible rows.
        let (store2, _) = Store::open(
            &dir,
            &HistoryConfig {
                retention_days: 90.0,
                max_entries: 2,
                suppressed_days: 7.0,
            },
        )
        .unwrap();
        assert!(get_turn(&dir, 2).unwrap().is_some());
        assert!(get_turn(&dir, 3).unwrap().is_none());
        store2.shutdown().await;

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn tag_conversation_project_and_project_scoped_queries() {
        let dir = scratch("project-tagging");
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let now = unix_timestamp_ms();

        // Thread 1 (turns #1 and #2): initially unscoped, then backfilled to `meetovo-mcp`.
        for (id, req, ans) in [
            (1u64, "design mcp auth", "use oauth pkce"),
            (2u64, "add rate limit", "use token bucket"),
        ] {
            store.create_turn(NewTurn {
                origin: TurnOrigin::Typed,
                ..turn(
                    id,
                    Lane::Thread,
                    TurnStatus::Running,
                    1,
                    now - (30_000 - (id as i64) * 1_000),
                    req,
                )
            });
            store.mark_running(
                id,
                Lane::Thread,
                "s1".to_string(),
                1,
                String::new(),
                now - (30_000 - (id as i64) * 1_000),
            );
            store.finish_completed(
                id,
                ans.to_string(),
                vec![],
                now - (29_500 - (id as i64) * 1_000),
            );
        }

        // Turn #3: unscoped global turn.
        store.create_turn(NewTurn {
            origin: TurnOrigin::Voice,
            ..turn(
                3,
                Lane::Thread,
                TurnStatus::Running,
                3,
                now - 10_000,
                "buy oauth book for home",
            )
        });
        store.finish_completed(
            3,
            "Added to shopping list.".to_string(),
            vec![],
            now - 9_500,
        );

        // Turn #4: different project `petrinet`.
        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            project_slug: Some("petrinet".to_string()),
            ..turn(
                4,
                Lane::Thread,
                TurnStatus::Running,
                4,
                now - 5_000,
                "check petrinet parser",
            )
        });
        store.finish_completed(4, "Parser passes.".to_string(), vec![], now - 4_500);

        // Turn #5: active thread for `meetovo-mcp`.
        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            origin: TurnOrigin::Typed,
            project_slug: Some("meetovo-mcp".to_string()),
            ..turn(
                5,
                Lane::Thread,
                TurnStatus::Running,
                5,
                now - 1_000,
                "review meetovo mr",
            )
        });

        store.flush().await;

        // Backfill entire conversation 1 -> `meetovo-mcp`.
        let tagged = store
            .tag_conversation_project(1, Some("meetovo-mcp".to_string()))
            .await
            .unwrap();
        assert_eq!(tagged, 2);
        assert_eq!(
            get_turn(&dir, 1).unwrap().unwrap().project_slug.as_deref(),
            Some("meetovo-mcp")
        );
        assert_eq!(
            get_turn(&dir, 2).unwrap().unwrap().project_slug.as_deref(),
            Some("meetovo-mcp")
        );

        // `history_feed` filtered by project `meetovo-mcp`.
        let proj_feed = history_feed(
            &dir,
            &HistoryFeedOptions {
                project: Some("meetovo-mcp".to_string()),
                ..HistoryFeedOptions::default()
            },
        )
        .unwrap();
        assert_eq!(proj_feed.active_threads.len(), 1);
        assert_eq!(proj_feed.active_threads[0].id, 5);
        assert_eq!(
            proj_feed.active_threads[0].project_slug.as_deref(),
            Some("meetovo-mcp")
        );
        assert_eq!(proj_feed.items.len(), 1);
        assert_eq!(proj_feed.items[0].id, 2);
        assert_eq!(proj_feed.items[0].turn_count, 2);
        assert_eq!(
            proj_feed.items[0].project_slug.as_deref(),
            Some("meetovo-mcp")
        );

        // `recall` filtered by project (both empty-query and FTS5).
        let proj_recall_empty = recall(
            &dir,
            &RecallOptions {
                project: Some("meetovo-mcp".to_string()),
                limit: 10,
                ..RecallOptions::default()
            },
        )
        .unwrap();
        assert_eq!(
            proj_recall_empty.iter().map(|h| h.id).collect::<Vec<_>>(),
            vec![2, 1]
        );
        assert_eq!(
            proj_recall_empty[0].project_slug.as_deref(),
            Some("meetovo-mcp")
        );

        let proj_recall_fts = recall(
            &dir,
            &RecallOptions {
                query: Some("oauth".to_string()),
                project: Some("meetovo-mcp".to_string()),
                limit: 10,
                ..RecallOptions::default()
            },
        )
        .unwrap();
        assert_eq!(
            proj_recall_fts.iter().map(|h| h.id).collect::<Vec<_>>(),
            vec![1]
        );

        // `query_distill_candidates` respects `All`, `GlobalOnly`, and `Project(slug)`.
        let all_distill =
            query_distill_candidates(&dir, Some(now - 60_000), 50, &DistillScope::All).unwrap();
        assert_eq!(
            all_distill.turns.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![1, 2, 3, 4]
        );
        let global_distill =
            query_distill_candidates(&dir, Some(now - 60_000), 50, &DistillScope::GlobalOnly)
                .unwrap();
        assert_eq!(
            global_distill
                .turns
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>(),
            vec![3]
        );
        let mcp_distill = query_distill_candidates(
            &dir,
            Some(now - 60_000),
            50,
            &DistillScope::Project("meetovo-mcp".to_string()),
        )
        .unwrap();
        assert_eq!(
            mcp_distill.turns.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![1, 2]
        );

        // Clearing project_slug via `None` works too.
        let cleared = store.tag_conversation_project(1, None).await.unwrap();
        assert_eq!(cleared, 2);
        assert_eq!(get_turn(&dir, 1).unwrap().unwrap().project_slug, None);
        assert_eq!(get_turn(&dir, 2).unwrap().unwrap().project_slug, None);

        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn coding_sessions_crud_and_orphan_reconciliation() {
        let dir = scratch("coding-sessions-crud");
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let now = unix_timestamp_ms();

        let rec = CodingSessionRecord {
            id: "cs-001".to_string(),
            cli: "claude".to_string(),
            conv_id: Some("uuid-1111".to_string()),
            project_slug: Some("sample-proj".to_string()),
            cwd: "/home/user/repo".to_string(),
            title: "Investigate auth middleware".to_string(),
            model: "sonnet".to_string(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Running,
            tmux_pane: Some("%42".to_string()),
            tmux_window: Some("@12".to_string()),
            handback_requested: false,
            created_at_ms: now,
            updated_at_ms: now,
            handed_off_at_ms: None,
            last_summary: "Inspecting handlers".to_string(),
            last_error: None,
            parent_turn_id: Some(77),
            pending_question: None,
            last_output_path: None,
            target_host: "local".to_string(),
            sandbox_id: None,
        };
        store.upsert_coding_session(rec.clone()).await.unwrap();

        let fetched = get_coding_session(&dir, "cs-001").unwrap().unwrap();
        assert_eq!(fetched, rec);
        assert_eq!(
            find_coding_session_by_pane(&dir, "%42").unwrap(),
            Some(rec.clone())
        );
        assert_eq!(
            find_coding_session_by_conv(&dir, "claude", "uuid-1111").unwrap(),
            Some(rec.clone())
        );
        assert_eq!(
            list_coding_sessions(&dir, Some("sample-proj"), false)
                .unwrap()
                .len(),
            1
        );
        assert!(
            list_coding_sessions(&dir, Some("other-project"), false)
                .unwrap()
                .is_empty()
        );

        // Additional in-flight sessions to verify `reconcile_orphaned_coding_sessions`.
        let spawning_orphan = CodingSessionRecord {
            id: "cs-spawn".to_string(),
            cli: "claude".to_string(),
            conv_id: None,
            project_slug: None,
            cwd: "/home/user/repo".to_string(),
            title: "Spawning".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Spawning,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: now,
            updated_at_ms: now,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: None,
            target_host: String::new(),
            sandbox_id: None,
        };
        let handing_back_orphan = CodingSessionRecord {
            id: "cs-handback".to_string(),
            conv_id: Some("   ".to_string()),
            owner: CodingSessionOwner::User,
            status: CodingSessionStatus::HandingBack,
            handback_requested: true,
            ..spawning_orphan.clone()
        };
        let needs_attention_orphan = CodingSessionRecord {
            id: "cs-attention".to_string(),
            conv_id: Some("uuid-attn".to_string()),
            status: CodingSessionStatus::NeedsAttention,
            pending_question: Some(CodingPendingQuestion {
                message: "Which database?".to_string(),
                mode: "form".to_string(),
                tool_call_id: Some("tc-1".to_string()),
                questions: vec![CodingQuestionItem {
                    key: "question_0".to_string(),
                    custom_key: Some("question_0_custom".to_string()),
                    header: Some("DB".to_string()),
                    question: "Which database?".to_string(),
                    multi_select: false,
                    options: vec![CodingQuestionOption {
                        label: "PostgreSQL".to_string(),
                        description: Some("Relational".to_string()),
                    }],
                }],
                requested_schema: None,
            }),
            ..spawning_orphan.clone()
        };
        store.upsert_coding_session(spawning_orphan).await.unwrap();
        store
            .upsert_coding_session(handing_back_orphan)
            .await
            .unwrap();
        store
            .upsert_coding_session(needs_attention_orphan)
            .await
            .unwrap();

        let reconciled_count = reconcile_orphaned_coding_sessions(&dir, now + 500).unwrap();
        assert_eq!(reconciled_count, 4);
        let cs1 = get_coding_session(&dir, "cs-001").unwrap().unwrap();
        assert_eq!(cs1.status, CodingSessionStatus::Idle);
        assert_eq!(cs1.last_error, None);
        let cs_attn = get_coding_session(&dir, "cs-attention").unwrap().unwrap();
        assert_eq!(cs_attn.status, CodingSessionStatus::Idle);
        assert_eq!(cs_attn.pending_question, None);
        let cs_spawn = get_coding_session(&dir, "cs-spawn").unwrap().unwrap();
        assert_eq!(cs_spawn.status, CodingSessionStatus::Failed);
        assert_eq!(
            cs_spawn.last_error.as_deref(),
            Some("daemon restarted while spawning")
        );
        let cs_hb = get_coding_session(&dir, "cs-handback").unwrap().unwrap();
        assert_eq!(cs_hb.status, CodingSessionStatus::Failed);
        assert_eq!(cs_hb.owner, CodingSessionOwner::Orchestrator);
        assert!(!cs_hb.handback_requested);
        assert_eq!(
            cs_hb.last_error.as_deref(),
            Some("daemon restarted before session became idle")
        );

        // Partial state update: takeover -> User + HandedOff.
        let updated = store
            .update_coding_session_state(
                "cs-001".to_string(),
                CodingSessionStateUpdate {
                    owner: Some(CodingSessionOwner::User),
                    status: Some(CodingSessionStatus::HandedOff),
                    handed_off_at_ms: Some(Some(now + 1_000)),
                    handback_requested: Some(false),
                    last_summary: Some("User took over".to_string()),
                    updated_at_ms: now + 1_000,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await
            .unwrap();
        assert!(updated);
        let after_takeover = get_coding_session(&dir, "cs-001").unwrap().unwrap();
        assert_eq!(after_takeover.owner, CodingSessionOwner::User);
        assert_eq!(after_takeover.status, CodingSessionStatus::HandedOff);
        assert_eq!(after_takeover.handed_off_at_ms, Some(now + 1_000));
        assert_eq!(after_takeover.last_summary, "User took over");

        // Mark exited: hidden when `include_terminal = false` (alongside failed orphans),
        // visible when `include_terminal = true`.
        store
            .update_coding_session_state(
                "cs-001".to_string(),
                CodingSessionStateUpdate {
                    status: Some(CodingSessionStatus::Exited),
                    updated_at_ms: now + 2_000,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(list_coding_sessions(&dir, None, false).unwrap().len(), 1);
        assert_eq!(list_coding_sessions(&dir, None, true).unwrap().len(), 4);

        // Delete sessions cleanly.
        assert!(
            store
                .delete_coding_session("cs-001".to_string())
                .await
                .unwrap()
        );
        assert!(
            !store
                .delete_coding_session("cs-001".to_string())
                .await
                .unwrap()
        );
        assert!(get_coding_session(&dir, "cs-001").unwrap().is_none());

        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn is_turn_hidden_and_batched_schedule_latest_turns() {
        let dir = scratch("viewer-batch-helpers");
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let now = unix_timestamp_ms();

        let s1 = create_schedule(
            &dir,
            &NewSchedule {
                name: "morning-brief".to_string(),
                schedule_spec: "0 8 * * *".to_string(),
                prompt: "brief".to_string(),
                profile: "deep".to_string(),
                script: String::new(),
                no_agent: false,
                suppress_token: None,
                failure_deliver: FailureDeliver::Notify,
                max_runs: None,
                expires_at: None,
                next_run_at: now + 60_000,
            },
            10,
        )
        .unwrap();

        let s2 = create_schedule(
            &dir,
            &NewSchedule {
                name: "weekly-distill".to_string(),
                schedule_spec: "0 18 * * 0".to_string(),
                prompt: String::new(),
                profile: String::new(),
                script: "hey-computer distill --since 7d".to_string(),
                no_agent: true,
                suppress_token: None,
                failure_deliver: FailureDeliver::Notify,
                max_runs: None,
                expires_at: None,
                next_run_at: now + 120_000,
            },
            10,
        )
        .unwrap();

        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            origin: TurnOrigin::Schedule,
            schedule_id: Some(s1.id),
            ..turn(10, Lane::Automated, TurnStatus::Running, 10, now, "brief")
        });
        store.finish_completed(10, "Today's brief".to_string(), vec![], now + 500);

        store.create_turn(NewTurn {
            profile: "deep".to_string(),
            origin: TurnOrigin::Schedule,
            schedule_id: Some(s1.id),
            ..turn(
                11,
                Lane::Automated,
                TurnStatus::Running,
                11,
                now + 1_000,
                "brief",
            )
        });
        store.finish_failed(
            11,
            FailReason::Timeout,
            "timed out".to_string(),
            now + 1_500,
        );

        store.create_turn(NewTurn {
            origin: TurnOrigin::Distill,
            ..turn(
                12,
                Lane::Automated,
                TurnStatus::Running,
                12,
                now + 2_000,
                "distill",
            )
        });
        store.finish_completed(12, "Distilled".to_string(), vec![], now + 2_500);

        store.create_turn(NewTurn {
            hidden: true,
            caller: Some("agy".to_string()),
            ..turn(
                13,
                Lane::Caller,
                TurnStatus::Running,
                13,
                now + 3_000,
                "hidden caller",
            )
        });
        store.finish_completed(13, "secret".to_string(), vec![], now + 3_500);

        store.flush().await;

        assert!(!is_turn_hidden(&dir, 10).unwrap());
        assert!(is_turn_hidden(&dir, 13).unwrap());
        assert!(!is_turn_hidden(&dir, 9999).unwrap());

        let jobs = list_schedules(&dir, true).unwrap();
        let batched = latest_turn_ids_for_schedules(&dir, &jobs).unwrap();
        assert_eq!(batched.get(&s1.id), Some(&10));
        assert_eq!(batched.get(&s2.id), Some(&12));

        store.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn v7_to_v8_additive_migration_preserves_turns_and_adds_parent_turn_id() {
        let dir = scratch("v7-to-v8-migration");
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join(DB_FILE);
        let now = unix_timestamp_ms();

        // Build a real schema v7 database WITHOUT `parent_turn_id` on `coding_sessions`,
        // populated with existing `turns` and `coding_sessions` rows.
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(SCHEMA_META).unwrap();
            conn.execute_batch(SCHEMA_SCHEDULES).unwrap();
            conn.execute_batch(SCHEMA_V7).unwrap();
            conn.execute_batch(
                "CREATE TABLE coding_sessions (
                    id                  TEXT PRIMARY KEY,
                    cli                 TEXT NOT NULL CHECK (cli IN ('claude', 'agy')),
                    conv_id             TEXT,
                    project_slug        TEXT,
                    cwd                 TEXT NOT NULL,
                    title               TEXT NOT NULL DEFAULT '',
                    model               TEXT NOT NULL DEFAULT '',
                    owner               TEXT NOT NULL DEFAULT 'orchestrator' CHECK (owner IN ('orchestrator', 'transitioning', 'user')),
                    status              TEXT NOT NULL DEFAULT 'spawning' CHECK (status IN ('spawning', 'idle', 'running', 'needs_attention', 'handed_off', 'handing_back', 'exited', 'failed')),
                    tmux_pane           TEXT,
                    tmux_window         TEXT,
                    handback_requested  INTEGER NOT NULL DEFAULT 0 CHECK (handback_requested IN (0, 1)),
                    created_at          INTEGER NOT NULL,
                    updated_at          INTEGER NOT NULL,
                    handed_off_at       INTEGER,
                    last_summary        TEXT NOT NULL DEFAULT '',
                    last_error          TEXT
                ) STRICT;",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO turns (id, lane, status, profile, conversation_id, created_at, request, answer)
                 VALUES (10, 'thread', 'completed', 'fast', 10, ?1, 'preserve me', 'still here')",
                params![now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO coding_sessions (id, cli, conv_id, cwd, owner, status, handback_requested, created_at, updated_at)
                 VALUES ('cs-v7', 'agy', 'conv-v7', '/tmp', 'orchestrator', 'idle', 0, ?1, ?1)",
                params![now],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 7).unwrap();
        }

        // Opening Store must upgrade v7 -> v8 additively without dropping `turns` or `coding_sessions`.
        let (store, last_id) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        assert_eq!(last_id, 10);

        let preserved_turn = get_turn(&dir, 10).unwrap().expect("turn 10 preserved");
        assert_eq!(preserved_turn.answer, "still here");

        let migrated_session = get_coding_session(&dir, "cs-v7")
            .unwrap()
            .expect("v7 coding session preserved");
        assert_eq!(migrated_session.parent_turn_id, None);

        // New session persists `parent_turn_id` and survives close/reopen.
        let child = CodingSessionRecord {
            id: "cs-v8-child".to_string(),
            cli: "agy".to_string(),
            conv_id: Some("conv-v8".to_string()),
            project_slug: None,
            cwd: "/tmp".to_string(),
            title: "Child session".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Idle,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: now,
            updated_at_ms: now,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: Some(10),
            pending_question: None,
            last_output_path: None,
            target_host: String::new(),
            sandbox_id: None,
        };
        store.upsert_coding_session(child.clone()).await.unwrap();
        store.shutdown().await;

        let (store2, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let reloaded = get_coding_session(&dir, "cs-v8-child")
            .unwrap()
            .expect("v8 child session persisted across restart");
        assert_eq!(reloaded.parent_turn_id, Some(10));
        let by_parent = list_coding_sessions_by_parent_turns(&dir, &[10]).unwrap();
        assert_eq!(by_parent.len(), 1);
        assert_eq!(by_parent[0].id, "cs-v8-child");

        store2.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn v8_to_v9_additive_migration_preserves_rows_and_adds_pending_question_json() {
        let dir = scratch("v8-to-v9-migration");
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join(DB_FILE);
        let now = unix_timestamp_ms();

        // Build a real schema v8 database WITHOUT `pending_question_json` on `coding_sessions`,
        // populated with existing `turns` and `coding_sessions` rows.
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(SCHEMA_META).unwrap();
            conn.execute_batch(SCHEMA_SCHEDULES).unwrap();
            conn.execute_batch(SCHEMA_V7).unwrap();
            conn.execute_batch(
                "CREATE TABLE coding_sessions (
                    id                  TEXT PRIMARY KEY,
                    cli                 TEXT NOT NULL CHECK (cli IN ('claude', 'agy')),
                    conv_id             TEXT,
                    project_slug        TEXT,
                    cwd                 TEXT NOT NULL,
                    title               TEXT NOT NULL DEFAULT '',
                    model               TEXT NOT NULL DEFAULT '',
                    owner               TEXT NOT NULL DEFAULT 'orchestrator' CHECK (owner IN ('orchestrator', 'transitioning', 'user')),
                    status              TEXT NOT NULL DEFAULT 'spawning' CHECK (status IN ('spawning', 'idle', 'running', 'needs_attention', 'handed_off', 'handing_back', 'exited', 'failed')),
                    tmux_pane           TEXT,
                    tmux_window         TEXT,
                    handback_requested  INTEGER NOT NULL DEFAULT 0 CHECK (handback_requested IN (0, 1)),
                    created_at          INTEGER NOT NULL,
                    updated_at          INTEGER NOT NULL,
                    handed_off_at       INTEGER,
                    last_summary        TEXT NOT NULL DEFAULT '',
                    last_error          TEXT,
                    parent_turn_id      INTEGER
                ) STRICT;",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO turns (id, lane, status, profile, conversation_id, created_at, request, answer)
                 VALUES (20, 'thread', 'completed', 'fast', 20, ?1, 'preserve v8 turn', 'v8 answer')",
                params![now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO coding_sessions (id, cli, conv_id, cwd, owner, status, handback_requested, created_at, updated_at, parent_turn_id)
                 VALUES ('cs-v8', 'claude', 'conv-v8', '/tmp', 'orchestrator', 'idle', 0, ?1, ?1, 20)",
                params![now],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 8).unwrap();
        }

        let (store, last_id) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        assert_eq!(last_id, 20);

        let preserved_turn = get_turn(&dir, 20).unwrap().expect("turn 20 preserved");
        assert_eq!(preserved_turn.answer, "v8 answer");

        let migrated_session = get_coding_session(&dir, "cs-v8")
            .unwrap()
            .expect("v8 coding session preserved");
        assert_eq!(migrated_session.parent_turn_id, Some(20));
        assert_eq!(migrated_session.pending_question, None);

        // Persist a pending question via update_coding_session_state and verify round-trip.
        let pq = CodingPendingQuestion {
            message: "Choose target environment".to_string(),
            mode: "form".to_string(),
            tool_call_id: Some("tc-42".to_string()),
            questions: vec![CodingQuestionItem {
                key: "question_0".to_string(),
                custom_key: Some("question_0_custom".to_string()),
                header: Some("Environment".to_string()),
                question: "Which environment?".to_string(),
                multi_select: false,
                options: vec![
                    CodingQuestionOption {
                        label: "Staging".to_string(),
                        description: Some("Safe sandbox".to_string()),
                    },
                    CodingQuestionOption {
                        label: "Production".to_string(),
                        description: None,
                    },
                ],
            }],
            requested_schema: Some(serde_json::json!({"type": "object"})),
        };
        store
            .update_coding_session_state(
                "cs-v8".to_string(),
                CodingSessionStateUpdate {
                    status: Some(CodingSessionStatus::NeedsAttention),
                    pending_question: Some(Some(pq.clone())),
                    updated_at_ms: now + 100,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await
            .unwrap();

        let with_q = get_coding_session(&dir, "cs-v8").unwrap().unwrap();
        assert_eq!(with_q.status, CodingSessionStatus::NeedsAttention);
        assert_eq!(with_q.pending_question, Some(pq));

        // Reopening Store reconciles the orphaned NeedsAttention row and clears pending_question_json.
        store.shutdown().await;
        let (store2, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let after_restart = get_coding_session(&dir, "cs-v8").unwrap().unwrap();
        assert_eq!(after_restart.status, CodingSessionStatus::Idle);
        assert_eq!(after_restart.pending_question, None);

        store2.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn v9_to_v10_additive_migration_preserves_rows_and_adds_last_output_path() {
        let dir = scratch("v9-to-v10-migration");
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join(DB_FILE);
        let now = unix_timestamp_ms();

        // Build a real schema v9 database WITHOUT `last_output_path` on `coding_sessions`.
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(SCHEMA_META).unwrap();
            conn.execute_batch(SCHEMA_SCHEDULES).unwrap();
            conn.execute_batch(SCHEMA_V7).unwrap();
            conn.execute_batch(
                "CREATE TABLE coding_sessions (
                    id                  TEXT PRIMARY KEY,
                    cli                 TEXT NOT NULL CHECK (cli IN ('claude', 'agy')),
                    conv_id             TEXT,
                    project_slug        TEXT,
                    cwd                 TEXT NOT NULL,
                    title               TEXT NOT NULL DEFAULT '',
                    model               TEXT NOT NULL DEFAULT '',
                    owner               TEXT NOT NULL DEFAULT 'orchestrator' CHECK (owner IN ('orchestrator', 'transitioning', 'user')),
                    status              TEXT NOT NULL DEFAULT 'spawning' CHECK (status IN ('spawning', 'idle', 'running', 'needs_attention', 'handed_off', 'handing_back', 'exited', 'failed')),
                    tmux_pane           TEXT,
                    tmux_window         TEXT,
                    handback_requested  INTEGER NOT NULL DEFAULT 0 CHECK (handback_requested IN (0, 1)),
                    created_at          INTEGER NOT NULL,
                    updated_at          INTEGER NOT NULL,
                    handed_off_at       INTEGER,
                    last_summary        TEXT NOT NULL DEFAULT '',
                    last_error          TEXT,
                    parent_turn_id      INTEGER,
                    pending_question_json TEXT
                ) STRICT;",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO turns (id, lane, status, profile, conversation_id, created_at, request, answer)
                 VALUES (30, 'thread', 'completed', 'fast', 30, ?1, 'preserve v9 turn', 'v9 answer')",
                params![now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO coding_sessions (id, cli, conv_id, cwd, owner, status, handback_requested, created_at, updated_at, last_summary, parent_turn_id)
                 VALUES ('cs-v9', 'claude', 'conv-v9', '/tmp', 'orchestrator', 'idle', 0, ?1, ?1, 'v9 summary', 30)",
                params![now],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 9).unwrap();
        }

        let (store, last_id) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        assert_eq!(last_id, 30);

        let preserved_turn = get_turn(&dir, 30).unwrap().expect("turn 30 preserved");
        assert_eq!(preserved_turn.answer, "v9 answer");

        let migrated = get_coding_session(&dir, "cs-v9")
            .unwrap()
            .expect("v9 coding session preserved");
        assert_eq!(migrated.last_summary, "v9 summary");
        assert_eq!(migrated.last_output_path, None);

        let artifact_path = dir.join("artifacts").join("coding-cs-v9.md");
        let artifact_str = artifact_path.to_string_lossy().into_owned();
        store
            .update_coding_session_state(
                "cs-v9".to_string(),
                CodingSessionStateUpdate {
                    last_output_path: Some(Some(artifact_str.clone())),
                    updated_at_ms: now + 100,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await
            .unwrap();

        let with_path = get_coding_session(&dir, "cs-v9").unwrap().unwrap();
        assert_eq!(
            with_path.last_output_path.as_deref(),
            Some(artifact_str.as_str())
        );

        // Verify `FailReason::NetworkError` maps to `"network_error"`.
        assert_eq!(fail_reason_str(FailReason::NetworkError), "network_error");

        store.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn migrates_v10_to_v11_and_exercises_device_enrollment_audit_and_webauthn() {
        let dir = scratch("v10-v11");
        let now = unix_timestamp_ms();
        {
            let conn = open_writer_connection(&dir).unwrap();
            conn.execute_batch(SCHEMA_META).unwrap();
            conn.execute_batch(SCHEMA_SCHEDULES).unwrap();
            conn.execute_batch(SCHEMA_V7).unwrap();
            conn.execute_batch(
                "CREATE TABLE coding_sessions (
                    id                  TEXT PRIMARY KEY,
                    cli                 TEXT NOT NULL CHECK (cli IN ('claude', 'agy')),
                    conv_id             TEXT,
                    project_slug        TEXT,
                    cwd                 TEXT NOT NULL,
                    title               TEXT NOT NULL DEFAULT '',
                    model               TEXT NOT NULL DEFAULT '',
                    owner               TEXT NOT NULL DEFAULT 'orchestrator',
                    status              TEXT NOT NULL DEFAULT 'spawning',
                    tmux_pane           TEXT,
                    tmux_window         TEXT,
                    handback_requested  INTEGER NOT NULL DEFAULT 0,
                    created_at          INTEGER NOT NULL,
                    updated_at          INTEGER NOT NULL,
                    handed_off_at       INTEGER,
                    last_summary        TEXT NOT NULL DEFAULT '',
                    last_error          TEXT,
                    parent_turn_id      INTEGER,
                    pending_question_json TEXT,
                    last_output_path    TEXT
                ) STRICT;",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO turns (id, lane, status, profile, conversation_id, created_at, request, answer)
                 VALUES (40, 'thread', 'completed', 'fast', 40, ?1, 'v10 req', 'v10 ans')",
                params![now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO coding_sessions (id, cli, cwd, owner, status, created_at, updated_at)
                 VALUES ('cs-v10', 'agy', '/tmp', 'orchestrator', 'idle', ?1, ?1)",
                params![now],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 10).unwrap();
        }

        let (store, last_id) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        assert_eq!(last_id, 40);

        let t40 = get_turn(&dir, 40).unwrap().unwrap();
        assert_eq!(t40.origin_host, None);
        let cs = get_coding_session(&dir, "cs-v10").unwrap().unwrap();
        assert_eq!(cs.target_host, "local");
        assert_eq!(cs.sandbox_id, None);

        // Device upsert, lookup by cert serial, presence, and revoke.
        let dev = store
            .upsert_device(NewDevice {
                id: "dev-1".to_string(),
                name: "laptop-a".to_string(),
                role: DeviceRole::HostNode,
                platform: "linux".to_string(),
                cert_serial: Some("SERIAL-1".to_string()),
                cert_fingerprint: Some("SHA256:abc".to_string()),
                capabilities: vec!["desktop.context".to_string(), "exec".to_string()],
                created_at: now,
            })
            .await
            .unwrap();
        assert_eq!(dev.name, "laptop-a");
        assert!(
            store
                .update_device_presence(
                    "dev-1".to_string(),
                    true,
                    false,
                    "home".to_string(),
                    now + 5
                )
                .await
                .unwrap()
        );
        let by_serial = get_device_by_cert_serial(&dir, "SERIAL-1")
            .unwrap()
            .unwrap();
        assert!(by_serial.online);
        assert_eq!(by_serial.location_tag, "home");
        assert!(
            store
                .revoke_device("dev-1".to_string(), now + 10)
                .await
                .unwrap()
        );
        let revoked = get_device(&dir, "dev-1").unwrap().unwrap();
        assert!(!revoked.online);
        assert_eq!(revoked.revoked_at, Some(now + 10));

        // Enrollment token: valid claim succeeds once, double-claim and expired fail.
        store
            .create_enrollment_token(NewEnrollmentToken {
                token_hash: "hash-valid".to_string(),
                device_name: "phone-a".to_string(),
                role: DeviceRole::Mobile,
                capabilities: vec!["ask".to_string()],
                created_at: now,
                expires_at: now + 60_000,
            })
            .await
            .unwrap();
        let claimed = store
            .claim_enrollment_token("hash-valid".to_string(), "dev-2".to_string(), now + 1)
            .await
            .unwrap();
        assert!(claimed.is_some());
        let double_claimed = store
            .claim_enrollment_token("hash-valid".to_string(), "dev-3".to_string(), now + 2)
            .await
            .unwrap();
        assert!(double_claimed.is_none());

        store
            .create_enrollment_token(NewEnrollmentToken {
                token_hash: "hash-expired".to_string(),
                device_name: "phone-b".to_string(),
                role: DeviceRole::Mobile,
                capabilities: Vec::new(),
                created_at: now - 10_000,
                expires_at: now - 1,
            })
            .await
            .unwrap();
        assert!(
            store
                .claim_enrollment_token("hash-expired".to_string(), "dev-4".to_string(), now)
                .await
                .unwrap()
                .is_none()
        );

        // Audit ordering (newest first).
        store
            .append_audit_event(NewAuditEvent {
                created_at: now + 1,
                actor: "human".to_string(),
                device_id: Some("dev-1".to_string()),
                turn_id: Some(40),
                event_type: "host.exec".to_string(),
                summary: "first".to_string(),
                outcome: AuditOutcome::Ok,
                meta: serde_json::json!({"exit": 0}),
            })
            .await
            .unwrap();
        store
            .append_audit_event(NewAuditEvent {
                created_at: now + 2,
                actor: "automated".to_string(),
                device_id: Some("dev-1".to_string()),
                turn_id: None,
                event_type: "host.exec".to_string(),
                summary: "blocked".to_string(),
                outcome: AuditOutcome::Denied,
                meta: serde_json::json!({}),
            })
            .await
            .unwrap();
        let events = list_audit_events(&dir, 10).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].summary, "blocked");
        assert_eq!(events[0].outcome, AuditOutcome::Denied);
        assert_eq!(events[1].summary, "first");

        // WebAuthn credentials & session step-up / revoke.
        store
            .save_webauthn_credential(WebAuthnCredentialRecord {
                credential_id: "cred-1".to_string(),
                label: "primary passkey".to_string(),
                credential_json: "{}".to_string(),
                created_at: now,
                last_used_at: None,
            })
            .await
            .unwrap();
        assert_eq!(list_webauthn_credentials(&dir).unwrap().len(), 1);
        store
            .create_web_session(WebSessionRecord {
                session_hash: "sess-1".to_string(),
                credential_id: "cred-1".to_string(),
                created_at: now,
                expires_at: now + 60_000,
                step_up_until: 0,
                revoked_at: None,
            })
            .await
            .unwrap();
        assert!(
            store
                .bump_web_session_step_up("sess-1".to_string(), now + 30_000)
                .await
                .unwrap()
        );
        let sess = get_valid_web_session(&dir, "sess-1", now + 100)
            .unwrap()
            .unwrap();
        assert_eq!(sess.step_up_until, now + 30_000);
        assert!(
            store
                .revoke_web_session("sess-1".to_string(), now + 200)
                .await
                .unwrap()
        );
        assert!(
            get_valid_web_session(&dir, "sess-1", now + 300)
                .unwrap()
                .is_none()
        );

        store.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn deletes_only_revoked_devices_and_never_renews_them_back() {
        let dir = scratch("device-delete");
        let now = unix_timestamp_ms();
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let phone = |id: &str, serial: &str| NewDevice {
            id: id.to_string(),
            name: "phone".to_string(),
            role: DeviceRole::Mobile,
            platform: "android".to_string(),
            cert_serial: Some(serial.to_string()),
            cert_fingerprint: Some(format!("fp-{serial}")),
            capabilities: Vec::new(),
            created_at: now,
        };
        let renew = |serial: &str| {
            store.renew_device_cert(
                "dev-1".to_string(),
                serial.to_string(),
                format!("fp-{serial}"),
            )
        };
        store.upsert_device(phone("dev-1", "S1")).await.unwrap();

        // Neither an unknown nor an active device can be deleted.
        assert!(!store.delete_device("dev-x".to_string()).await.unwrap());
        assert!(!store.delete_device("dev-1".to_string()).await.unwrap());
        assert!(renew("S2").await.unwrap());
        let active = get_device(&dir, "dev-1").unwrap().unwrap();
        assert_eq!(active.cert_serial.as_deref(), Some("S2"));
        assert_eq!(active.cert_fingerprint.as_deref(), Some("fp-S2"));

        // A revoked device keeps its certificate and its name.
        store.revoke_device("dev-1".to_string(), now).await.unwrap();
        assert!(!renew("S3").await.unwrap());
        let revoked = get_device(&dir, "dev-1").unwrap().unwrap();
        assert_eq!(revoked.cert_serial.as_deref(), Some("S2"));
        assert!(store.upsert_device(phone("dev-2", "S4")).await.is_err());

        // Deleting it frees the name, and a late renewal does not bring it back.
        assert!(store.delete_device("dev-1".to_string()).await.unwrap());
        assert!(!store.delete_device("dev-1".to_string()).await.unwrap());
        assert!(!renew("S5").await.unwrap());
        assert!(list_devices(&dir).unwrap().is_empty());
        store.upsert_device(phone("dev-2", "S4")).await.unwrap();

        store.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn migrates_v11_and_v12_preserving_rows_and_dropping_web_push_table() {
        // The table schema v12 created for Web Push, rebuilt here because the
        // current migration no longer creates it.
        const LEGACY_WEB_PUSH_TABLE: &str = "CREATE TABLE web_push_subscriptions (
            endpoint TEXT PRIMARY KEY,
            p256dh TEXT NOT NULL,
            auth TEXT NOT NULL,
            label TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL,
            last_success_at INTEGER,
            failure_count INTEGER NOT NULL DEFAULT 0
        ) STRICT;";

        fn has_web_push_table(conn: &Connection) -> bool {
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'table' AND name = 'web_push_subscriptions'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
                > 0
        }

        for from_version in [11, 12] {
            let dir = scratch(&format!("v{from_version}-without-web-push"));
            let now = unix_timestamp_ms();
            {
                let mut conn = open_writer_connection(&dir).unwrap();
                migrate(&mut conn).unwrap();
                // Seed rows, then rewind to the legacy layout and user_version.
                conn.execute(
                    "INSERT INTO turns (id, lane, status, profile, conversation_id, created_at, request, answer)
                     VALUES (77, 'thread', 'completed', 'fast', 77, ?1, 'legacy req', 'legacy ans')",
                    params![now],
                )
                .unwrap();
                upsert_device_conn(
                    &conn,
                    &NewDevice {
                        id: "dev-legacy".to_string(),
                        name: "workstation-legacy".to_string(),
                        role: DeviceRole::HostNode,
                        platform: "linux".to_string(),
                        cert_serial: Some("SER-LEGACY".to_string()),
                        cert_fingerprint: Some("FP-LEGACY".to_string()),
                        capabilities: vec!["present".to_string()],
                        created_at: now,
                    },
                )
                .unwrap();
                if from_version == 12 {
                    conn.execute_batch(LEGACY_WEB_PUSH_TABLE).unwrap();
                    conn.execute(
                        "INSERT INTO web_push_subscriptions (endpoint, p256dh, auth, created_at)
                         VALUES ('https://push.example.com/sub/1', 'key', 'secret', ?1)",
                        params![now],
                    )
                    .unwrap();
                    assert!(has_web_push_table(&conn));
                }
                conn.pragma_update(None, "user_version", from_version)
                    .unwrap();
            }

            let (store, last_id) = Store::open(&dir, &HistoryConfig::default()).unwrap();
            assert_eq!(last_id, 77);
            {
                let conn = open_reader_connection(&dir).unwrap().unwrap();
                let ver: i32 = conn
                    .query_row("PRAGMA user_version;", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(ver, DB_SCHEMA_VERSION);
                assert!(
                    !has_web_push_table(&conn),
                    "web_push_subscriptions must not survive migration from v{from_version}"
                );
            }
            assert_eq!(get_turn(&dir, 77).unwrap().unwrap().answer, "legacy ans");
            assert_eq!(
                get_device(&dir, "dev-legacy").unwrap().unwrap().name,
                "workstation-legacy"
            );

            store.shutdown().await;
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The history database that schema v13 left, with rows written by hand.
    fn database_v13(name: &str) -> std::path::PathBuf {
        let dir = scratch(name);
        std::fs::create_dir_all(&dir).unwrap();
        let conn = open_writer_connection(&dir).unwrap();
        conn.execute_batch(include_str!("../tests/fixtures/history-v13.sql"))
            .unwrap();
        assert_eq!(schema_version(&conn), 13);
        dir
    }

    fn schema_version(conn: &Connection) -> i32 {
        conn.query_row("PRAGMA user_version;", [], |r| r.get(0))
            .unwrap()
    }

    fn turn_columns(conn: &Connection) -> Vec<String> {
        conn.prepare("SELECT name FROM pragma_table_info('turns')")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// The rows of the v13 database are old, and must not be pruned.
    fn keep_everything() -> HistoryConfig {
        HistoryConfig {
            retention_days: 0.0,
            ..HistoryConfig::default()
        }
    }

    const V14_COLUMNS: [&str; 3] = ["widget_states_json", "asked_by_person", "started_by_action"];

    /// Opens a v13 database with the daemon's store and checks that nothing
    /// was lost, that no old turn counts as asked by a person, and that the
    /// new columns work.
    async fn check_upgrade_to_v14(dir: &Path) {
        let (store, last_id) = Store::open(dir, &keep_everything()).unwrap();
        assert_eq!(last_id, 4);
        {
            let conn = open_reader_connection(dir).unwrap().unwrap();
            assert_eq!(schema_version(&conn), DB_SCHEMA_VERSION);
            let columns = turn_columns(&conn);
            for column in V14_COLUMNS {
                assert_eq!(columns.iter().filter(|c| *c == column).count(), 1);
            }
            let kept: String = conn
                .query_row("SELECT value FROM meta WHERE key = 'example'", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(kept, "kept");
            let found: i64 = conn
                .query_row(
                    "SELECT rowid FROM turns_fts WHERE turns_fts MATCH 'marmalade'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(found, 1);
        }
        assert_eq!(
            get_schedule(dir, "evening-digest").unwrap().unwrap().prompt,
            "Sum up the day"
        );
        assert_eq!(
            get_device(dir, "dev-1").unwrap().unwrap().name,
            "example-laptop"
        );
        for id in 1..=4 {
            let turn = get_turn(dir, id).unwrap().unwrap();
            assert!(!turn.asked_by_person, "turn {id}");
            assert_eq!(turn.started_by_action, None);
            assert_eq!(turn.widget_states, BTreeMap::new());
        }
        let first = get_turn(dir, 1).unwrap().unwrap();
        assert_eq!(first.answer, "Two marmalade trains.");
        assert_eq!(first.origin_device_id.as_deref(), Some("dev-1"));
        let ids: Vec<_> = first.widgets.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["widget-1", "widget-1~2"]);
        assert_eq!(first.widgets[1].name(), "widget-1");

        // An old card can be marked, and a new turn has all three.
        store
            .set_widget_state(1, "widget-1~2".to_string(), CardState::Done)
            .await
            .unwrap();
        store.create_turn(NewTurn {
            started_by_action: Some("plan.confirm".to_string()),
            asked_by_person: true,
            ..turn(
                5,
                Lane::Thread,
                TurnStatus::Running,
                5,
                1_700_000_009_000,
                "Go",
            )
        });
        store.flush().await;
        let states = get_turn(dir, 1).unwrap().unwrap().widget_states;
        assert_eq!(
            states,
            BTreeMap::from([("widget-1~2".to_string(), CardState::Done)])
        );
        let claimed = store
            .claim_widget_action("after-upgrade".to_string(), "print".to_string())
            .await
            .unwrap();
        assert_eq!(claimed, None);
        let new = get_turn(dir, 5).unwrap().unwrap();
        assert!(new.asked_by_person);
        assert_eq!(new.started_by_action.as_deref(), Some("plan.confirm"));
        store.shutdown().await;
    }

    #[tokio::test]
    async fn an_action_of_a_card_is_claimed_once_and_given_back_if_nothing_was_done() {
        let dir = scratch("widget-actions");
        let (store, _) = Store::open(&dir, &keep_everything()).unwrap();
        let claim = async |store: &Store, id: &str| {
            store
                .claim_widget_action(id.to_string(), "print".to_string())
                .await
                .unwrap()
        };
        assert_eq!(claim(&store, "first").await, None);
        // Under way, or interrupted.
        let before = claim(&store, "first").await.unwrap();
        assert!(!before.done);
        assert_eq!(before.fingerprint, "print");
        let done = SettledAction::Done {
            started_turn: Some(5),
        };
        store
            .settle_widget_action("first".to_string(), done)
            .await
            .unwrap();
        assert_eq!(claim(&store, "second").await, None);
        store
            .settle_widget_action("second".to_string(), SettledAction::NotDone)
            .await
            .unwrap();
        assert_eq!(claim(&store, "second").await, None);
        store.shutdown().await;

        // Also after a restart.
        let (store, _) = Store::open(&dir, &keep_everything()).unwrap();
        let before = claim(&store, "first").await.unwrap();
        assert!(before.done);
        assert_eq!(before.started_turn, Some(5));
        store.shutdown().await;
    }

    #[tokio::test]
    async fn a_v13_database_becomes_v14_without_a_guess_about_who_asked() {
        let dir = database_v13("v13-to-v14");
        check_upgrade_to_v14(&dir).await;
        // Opened again, it is only read.
        let (store, last_id) = Store::open(&dir, &keep_everything()).unwrap();
        assert_eq!(last_id, 5);
        assert!(get_turn(&dir, 5).unwrap().unwrap().asked_by_person);
        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The daemon is killed in the middle of the step to v14. The step is one
    /// transaction, so the database is v13 still, and the next start does all
    /// of it.
    #[tokio::test]
    async fn an_interrupted_upgrade_to_v14_leaves_v13_and_runs_again() {
        let dir = database_v13("v13-interrupted");
        let killed = scratch("v13-interrupted-copy");
        std::fs::create_dir_all(&killed).unwrap();
        {
            let mut conn = open_writer_connection(&dir).unwrap();
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .unwrap();
            let wal = dir.join(format!("{DB_FILE}-wal"));
            let before = std::fs::metadata(&wal).unwrap().len();
            migrate_to_v14(&tx).unwrap();
            tx.execute("UPDATE turns SET asked_by_person = 1", [])
                .unwrap();
            tx.cache_flush().unwrap();
            assert!(std::fs::metadata(&wal).unwrap().len() > before);
            // The pages are on the disk before the commit, as they are in a
            // long transaction. What a killed process leaves: the files as they are now, and no
            // end of the transaction.
            for file in std::fs::read_dir(&dir).unwrap() {
                let file = file.unwrap();
                let name = file.file_name();
                if !name.to_string_lossy().ends_with("-shm") {
                    std::fs::copy(file.path(), killed.join(name)).unwrap();
                }
            }
        }
        for dir in [&dir, &killed] {
            {
                let conn = open_writer_connection(dir).unwrap();
                assert_eq!(schema_version(&conn), 13);
                let columns = turn_columns(&conn);
                assert!(V14_COLUMNS.iter().all(|c| !columns.iter().any(|d| d == c)));
            }
            check_upgrade_to_v14(dir).await;
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    /// A database that has some of the columns already and still says v13.
    #[tokio::test]
    async fn an_upgrade_to_v14_adds_only_the_columns_that_are_missing() {
        for present in 1..=V14_COLUMNS.len() {
            let dir = database_v13(&format!("v13-with-{present}"));
            {
                let conn = open_writer_connection(&dir).unwrap();
                migrate_to_v14(&conn).unwrap();
                for column in &V14_COLUMNS[present..] {
                    conn.execute_batch(&format!("ALTER TABLE turns DROP COLUMN {column};"))
                        .unwrap();
                }
                assert_eq!(schema_version(&conn), 13);
            }
            check_upgrade_to_v14(&dir).await;
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// The state of a card is kept beside its data: neither the end of the
    /// turn nor new data takes it back, and one card says nothing of another.
    #[tokio::test]
    async fn the_state_of_a_card_outlives_changes_of_the_turn() {
        let dir = scratch("widget-states");
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let card = |id: &str, artist: &str| WidgetSpec {
            id: id.to_string(),
            slot: None,
            view: None,
            rev: None,
            kind: "album_of_the_day".to_string(),
            title: "Album".to_string(),
            data: serde_json::json!({"artist": artist}),
        };
        store.create_turn(turn(
            1,
            Lane::Thread,
            TurnStatus::Running,
            1,
            1_000,
            "album",
        ));
        // An id that was made up, from a name with all that a name can have.
        let odd = "A-b_9~2";
        for id in ["one", odd] {
            store
                .set_widget_state(1, id.to_string(), CardState::Done)
                .await
                .unwrap();
        }
        let widgets = vec![card("one", "A"), card(odd, "B"), card("two", "C")];
        store.finish_completed_with_widgets(1, "Here.".to_string(), vec![], widgets, 2_000);
        store.flush().await;
        update_turn_widgets(&dir, 1, &[card("one", "D"), card(odd, "B")]).unwrap();
        let turn = get_turn(&dir, 1).unwrap().unwrap();
        assert_eq!(
            turn.widget_states,
            BTreeMap::from([
                ("one".to_string(), CardState::Done),
                (odd.to_string(), CardState::Done)
            ])
        );
        store
            .set_widget_state(1, "one".to_string(), CardState::Active)
            .await
            .unwrap();
        let turn = get_turn(&dir, 1).unwrap().unwrap();
        assert_eq!(turn.widget_states["one"], CardState::Active);
        assert_eq!(turn.widget_states[odd], CardState::Done);
        assert!(
            store
                .set_widget_state(99, "one".to_string(), CardState::Done)
                .await
                .is_err()
        );
        for no_id in ["a\0b", "", "a.b", "a~"] {
            let marked = store.set_widget_state(1, no_id.to_string(), CardState::Done);
            assert!(marked.await.is_err(), "{no_id:?}");
        }
        // Neither the states nor who asked go over the wire.
        let wire = serde_json::to_value(&turn).unwrap();
        assert!(wire.get("widget_states").is_none());
        assert!(wire.get("asked_by_person").is_none());

        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The tree of a stored card follows what the row says, and neither way
    /// of writing cards stores one.
    #[tokio::test]
    async fn the_tree_of_a_card_is_made_on_reading_and_never_stored() {
        let dir = scratch("widget-views");
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let mut card = WidgetSpec {
            id: "plan".to_string(),
            slot: None,
            view: None,
            rev: None,
            kind: "calendar_agenda".to_string(),
            title: "Today".to_string(),
            data: serde_json::json!({
                "events": [{"title": "Stand-up", "start": "09:00", "end": "09:15"}]
            }),
        };
        card.fill_view(crate::widget::Ctx {
            state: CardState::Active,
            automated: false,
            enacts_plan: false,
        });
        assert!(card.view.is_some());
        for (id, asked_by_person) in [(1, true), (2, false)] {
            store.create_turn(NewTurn {
                asked_by_person,
                ..turn(id, Lane::Thread, TurnStatus::Running, id, 1_000, "agenda")
            });
            let cards = vec![card.clone()];
            store.finish_completed_with_widgets(id, "Here.".to_string(), vec![], cards, 2_000);
        }
        store.flush().await;
        let raw = |id: i64| -> String {
            Connection::open(dir.join(DB_FILE))
                .unwrap()
                .query_row("SELECT widgets_json FROM turns WHERE id = ?1", [id], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        assert!(raw(1).contains("Stand-up") && !raw(1).contains("view"));
        update_turn_widgets(&dir, 1, std::slice::from_ref(&card)).unwrap();
        assert!(raw(1).contains("Stand-up") && !raw(1).contains("view"));

        let read = |id| get_turn(&dir, id).unwrap().unwrap();
        assert_eq!(read(1).widgets[0].view, None);
        let view = |id| {
            let mut turn = read(id);
            turn.fill_views();
            turn.widgets.remove(0).view.expect("a tree")
        };
        let has = |view: &serde_json::Value, action: &str| {
            view.to_string().contains(&format!(r#""type":"{action}""#))
        };
        assert_eq!(Some(view(1)), card.view);
        assert!(has(&view(1), "prompt") && !has(&view(1), "compose"));
        assert!(has(&view(2), "compose") && !has(&view(2), "prompt"));
        assert_eq!(view(1)["state"], "active");
        store
            .set_widget_state(1, "plan".to_string(), CardState::Done)
            .await
            .unwrap();
        assert_eq!(view(1)["state"], "done");

        let mut turn = read(1);
        turn.fill_views();
        turn.drop_views();
        assert_eq!(turn.widgets, read(1).widgets);

        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A v14 database as the daemon before this one left it, with one of the
    /// two parts of the step to v15 done or none.
    #[tokio::test]
    async fn a_v14_database_becomes_v15_and_its_old_answers_count_as_seen() {
        for half_done in [false, true] {
            let dir = database_v13(&format!("v14-to-v15-{half_done}"));
            {
                let conn = open_writer_connection(&dir).unwrap();
                migrate_to_v14(&conn).unwrap();
                if half_done {
                    migrate_to_v15(&conn).unwrap();
                    conn.execute_batch("DROP INDEX idx_turns_unseen;").unwrap();
                }
                conn.pragma_update(None, "user_version", 14).unwrap();
            }
            let (store, _) = Store::open(&dir, &keep_everything()).unwrap();
            let conn = open_reader_connection(&dir).unwrap().unwrap();
            assert_eq!(schema_version(&conn), 15);
            let feed = history_feed(&dir, &HistoryFeedOptions::default()).unwrap();
            assert!(!feed.items.is_empty() && feed.items.iter().all(|i| !i.unseen));
            // A new one is not.
            store.create_turn(turn(5, Lane::Thread, TurnStatus::Running, 5, 9_000, "Go"));
            store.finish_completed(5, "Gone.".to_string(), vec![], 9_500);
            store.flush().await;
            assert_eq!(unseen(&dir), [5]);
            store.shutdown().await;
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// The conversations with a mark, as the lists of the apps get them.
    fn unseen(dir: &Path) -> Vec<u64> {
        let feed = history_feed(dir, &HistoryFeedOptions::default()).unwrap();
        let marked = feed.items.iter().filter(|i| i.unseen);
        marked.map(|i| i.conversation_id).collect()
    }

    #[tokio::test]
    async fn an_answer_is_unseen_until_it_or_a_later_one_was_on_a_screen() {
        let dir = scratch("unseen");
        let (store, _) = Store::open(&dir, &keep_everything()).unwrap();
        let done = |id: u64, talk: u64, at: i64| {
            store.create_turn(turn(id, Lane::Thread, TurnStatus::Running, talk, at, "q"));
            store.finish_completed(id, format!("Answer {id}"), vec![], at + 10);
        };
        done(1, 1, 1_000);
        done(2, 2, 2_000);
        store.flush().await;
        assert_eq!(unseen(&dir), [2, 1]);

        // Seen late: what came in between stays unseen.
        done(3, 1, 3_000);
        assert_eq!(store.mark_seen(1).await.unwrap(), 1);
        assert_eq!(unseen(&dir), [1, 2]);
        assert_eq!(store.mark_seen(3).await.unwrap(), 1);
        assert_eq!(unseen(&dir), [2]);
        assert_eq!(store.mark_seen(3).await.unwrap(), 0);
        assert_eq!(store.mark_seen(99).await.unwrap(), 0);

        // A message that a running turn took in has nothing of its own, and
        // at the end the same answer as that turn.
        store.create_turn(turn(4, Lane::Thread, TurnStatus::Running, 4, 4_000, "q"));
        store.create_turn(turn(5, Lane::Thread, TurnStatus::Queued, 4, 4_001, "also"));
        store.finish_completed(5, answer_of_taken(TakenAs::Absorbed, 4), vec![], 4_005);
        store.flush().await;
        assert_eq!(unseen(&dir), [2]);
        store.finish_completed(5, "Both.".to_string(), vec![], 4_010);
        store.finish_completed(4, "Both.".to_string(), vec![], 4_011);
        store.flush().await;
        assert_eq!(unseen(&dir), [4, 2]);
        assert_eq!(store.mark_seen(4).await.unwrap(), 2);

        // A person who goes on has read it, and a program that does has not.
        store.create_turn(turn(6, Lane::Thread, TurnStatus::Running, 2, 5_000, "q"));
        store.finish_cancelled(6, FailReason::Cancelled, "stopped".to_string(), 5_001);
        store.flush().await;
        assert_eq!(unseen(&dir), [2]);
        store.create_turn(NewTurn {
            asked_by_person: true,
            ..turn(7, Lane::Thread, TurnStatus::Running, 2, 5_100, "q")
        });
        store.finish_failed(7, FailReason::Timeout, "timed out".to_string(), 5_101);
        store.flush().await;
        assert_eq!(unseen(&dir), [0; 0]);
        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A mark on what no list shows could never be taken away.
    #[tokio::test]
    async fn only_answers_that_a_list_shows_are_unseen() {
        let dir = scratch("unseen-lanes");
        let (store, _) = Store::open(&dir, &keep_everything()).unwrap();
        let rows = [
            turn(1, Lane::Thread, TurnStatus::Running, 1, 1_000, "q"),
            turn(2, Lane::Automated, TurnStatus::Running, 2, 1_000, "q"),
            turn(3, Lane::Restricted, TurnStatus::Running, 3, 1_000, "q"),
            NewTurn {
                hidden: true,
                ..turn(4, Lane::Caller, TurnStatus::Running, 4, 1_000, "q")
            },
            NewTurn {
                origin: TurnOrigin::Distill,
                ..turn(5, Lane::Automated, TurnStatus::Running, 5, 1_000, "q")
            },
            turn(6, Lane::Thread, TurnStatus::Running, 6, 1_000, "q"),
            turn(7, Lane::Thread, TurnStatus::Running, 7, 1_000, "q"),
        ];
        for row in rows {
            let id = row.id;
            store.create_turn(row);
            match id {
                6 => store.finish_completed(id, " ".to_string(), vec![], 2_000),
                7 => store.finish_suppressed(id, "OK".to_string(), 2_000),
                _ => store.finish_completed(id, "Done.".to_string(), vec![], 2_000),
            }
        }
        store.flush().await;
        let conn = open_reader_connection(&dir).unwrap().unwrap();
        let marked: Vec<u64> = conn
            .prepare("SELECT id FROM turns WHERE unseen = 1 ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get::<_, i64>(0))
            .unwrap()
            .map(|id| id.unwrap() as u64)
            .collect();
        assert_eq!(marked, [1, 2]);
        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// More marks than the limit once hid every conversation that had been read.
    #[tokio::test]
    async fn many_unseen_answers_leave_the_newest_conversations_in_the_feed() {
        let dir = scratch("unseen-many");
        let (store, _) = Store::open(&dir, &keep_everything()).unwrap();
        for id in 1..=40 {
            let at = id as i64 * 1_000;
            store.create_turn(turn(id, Lane::Automated, TurnStatus::Running, id, at, "q"));
            store.finish_completed(id, format!("Answer {id}"), vec![], at + 10);
        }
        for id in 41..=43 {
            let at = id as i64 * 1_000;
            store.create_turn(turn(id, Lane::Thread, TurnStatus::Running, id, at, "q"));
            store.finish_completed(id, format!("Answer {id}"), vec![], at + 10);
            store.mark_seen(id).await.unwrap();
        }
        store.flush().await;
        let opts = HistoryFeedOptions {
            limit: 5,
            ..HistoryFeedOptions::default()
        };
        let feed = history_feed(&dir, &opts).unwrap();
        let ids = |items: &[HistoryItem]| items.iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!(ids(&feed.items), [43, 42, 41, 40, 39]);
        let older: Vec<u64> = (39 - MAX_OLDER_UNSEEN as u64..39).rev().collect();
        assert_eq!(ids(&feed.older_unseen), older);
        assert!(feed.older_unseen.iter().all(|i| i.unseen));
        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn a_message_that_another_turn_took_in_shows_the_answer_of_that_turn() {
        let dir = scratch("taken-preview");
        let (store, _) = Store::open(&dir, &keep_everything()).unwrap();
        for id in [1, 2] {
            store.create_turn(turn(id, Lane::Thread, TurnStatus::Running, 1, 1_000, "q"));
        }
        store.finish_completed(1, "It is **planned**.".to_string(), vec![], 2_000);
        let taken = answer_of_taken(TakenAs::Absorbed, 1);
        store.finish_completed(2, taken, vec![], 2_001);
        store.flush().await;
        let feed = history_feed(&dir, &HistoryFeedOptions::default()).unwrap();
        assert_eq!(feed.items.len(), 1);
        assert_eq!(feed.items[0].answer_preview, "It is planned.");
        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn only_the_newest_run_of_a_schedule_is_unseen() {
        let dir = scratch("unseen-runs");
        let (store, _) = Store::open(&dir, &keep_everything()).unwrap();
        for (id, schedule_id) in [(1, None), (2, Some(1)), (3, Some(2)), (4, Some(1))] {
            store.create_turn(NewTurn {
                schedule_id,
                ..turn(id, Lane::Automated, TurnStatus::Running, id, 1_000, "q")
            });
            store.finish_completed(id, format!("Answer {id}"), vec![], 2_000);
        }
        // A run with nothing to say takes no news away.
        store.create_turn(NewTurn {
            schedule_id: Some(2),
            ..turn(5, Lane::Automated, TurnStatus::Running, 5, 3_000, "q")
        });
        store.finish_suppressed(5, "OK".to_string(), 3_100);
        store.flush().await;
        let feed = history_feed(&dir, &HistoryFeedOptions::default()).unwrap();
        let mut unseen: Vec<u64> = feed
            .items
            .iter()
            .filter(|i| i.unseen)
            .map(|i| i.id)
            .collect();
        unseen.sort_unstable();
        assert_eq!(unseen, [1, 3, 4]);
        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn the_feed_keeps_what_was_not_seen_and_says_what_failed() {
        let dir = scratch("unseen-feed");
        let (store, _) = Store::open(&dir, &keep_everything()).unwrap();
        for id in 1..=5 {
            let at = id as i64 * 1_000;
            store.create_turn(turn(id, Lane::Thread, TurnStatus::Running, id, at, "bread"));
            store.finish_completed(id, format!("Answer {id}"), vec![], at + 10);
            if id > 1 {
                store.mark_seen(id).await.unwrap();
            }
        }
        // The second turn of conversation 4 failed, the one of 7 as well, and
        // 5 was stopped after a failure.
        for (id, talk) in [(6, 4), (7, 7), (8, 5)] {
            store.create_turn(turn(
                id,
                Lane::Thread,
                TurnStatus::Running,
                talk,
                6_000,
                "q",
            ));
            store.finish_failed(id, FailReason::Timeout, "timed out".to_string(), 6_100);
        }
        store.create_turn(turn(9, Lane::Thread, TurnStatus::Running, 5, 7_000, "q"));
        store.finish_cancelled(9, FailReason::Cancelled, "stopped".to_string(), 7_100);
        store.flush().await;

        let older = std::cell::RefCell::new(Vec::new());
        let feed = |query: Option<&str>, limit, no_threads, include_failed| {
            let opts = HistoryFeedOptions {
                query: query.map(str::to_string),
                limit,
                no_threads,
                include_failed,
                ..HistoryFeedOptions::default()
            };
            let feed = history_feed(&dir, &opts).unwrap();
            older.replace(feed.older_unseen.iter().map(|i| (i.id, i.unseen)).collect());
            let row = |i: HistoryItem| (i.id, i.unseen, i.failed);
            feed.items.into_iter().map(row).collect::<Vec<_>>()
        };
        // In the order of time, and the old one in spite of the limit.
        assert_eq!(
            feed(None, 3, false, false),
            [(5, false, false), (4, false, true), (3, false, false)]
        );
        assert_eq!(older.take(), [(1, true)]);
        assert_eq!(
            feed(None, 9, false, true),
            [
                (9, false, false),
                (7, false, true),
                (6, false, true),
                (3, false, false),
                (2, false, false),
                (1, true, false)
            ]
        );
        assert_eq!(
            feed(None, 3, true, true),
            [(9, false, false), (8, false, true), (7, false, true)]
        );
        // Within the limit it is no second time in the other list, nor is it for the command line.
        assert_eq!(older.take(), []);
        let mut found = feed(Some("bread"), 9, false, false);
        found.sort_unstable();
        assert_eq!(found.len(), 5);
        assert_eq!(found[0], (1, true, false));
        assert_eq!(found[3], (4, false, true));

        let mut items = history_feed(&dir, &HistoryFeedOptions::default())
            .unwrap()
            .items;
        unseen_first(&mut items);
        let order: Vec<_> = items.iter().map(|i| i.id).collect();
        assert_eq!(order, [1, 5, 4, 3, 2]);
        // An older client sees no new key unless there is something to say.
        let wire = serde_json::to_value(&items[1]).unwrap();
        assert!(wire.get("unseen").is_none() && wire.get("failed").is_none());
        assert_eq!(serde_json::to_value(&items[0]).unwrap()["unseen"], true);
        store.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_message_that_was_taken_in_names_the_turn_that_did() {
        let mut turn: TurnRecord = serde_json::from_value(serde_json::json!({
            "id": 8, "lane": "thread", "status": "completed", "conversation_id": 7,
            "created_at_ms": 0, "request": "", "answer": ""
        }))
        .unwrap();
        for how in [TakenAs::Absorbed, TakenAs::Answer] {
            turn.answer = answer_of_taken(how, 7);
            assert_eq!(turn.taken_by(), Some(7), "{how:?}");
        }
        // As it is in the histories there are.
        assert_eq!(turn.answer, "(answered runtime question on active turn #7)");
        for answer in [
            "",
            "(see turn #7)",
            "(addressed in turn #x)",
            "Yes (addressed in turn #7)",
        ] {
            turn.answer = answer.to_string();
            assert_eq!(turn.taken_by(), None, "{answer}");
        }
    }
}
