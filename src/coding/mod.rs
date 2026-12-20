//! Coding-CLI orchestration (`claude` and `agy`), unified session discovery,
//! and live tmux takeover / handback lifecycle.

pub mod discovery;
pub mod driver;
pub mod jump;

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex as AsyncMutex, oneshot, watch};

pub use discovery::{
    ClaudeJsonlMeta, DiscoveredCodingSession, DiscoveredSessionStatus, ManagedSessionMeta,
    ProcStatInfo, TmuxPane, discover_coding_sessions, discover_coding_sessions_with,
    extract_takeover_tail_summary, list_tmux_panes, merge_managed_sessions, resolve_tmux_tmpdir,
    scan_live_orchestrated_driver_ids,
};
pub use driver::{
    AcpCodingDriver, CodingCli, CodingDriver, CodingElicitationReply, DIRENV_EXPORT_TIMEOUT,
    DriverSpawnConfig, DriverTurnOutput, ElicitationFuture, ElicitationSink, build_agy_command,
    build_agy_command_with_env, build_claude_acp_command, build_claude_acp_command_with_env,
    parse_elicitation_params, resolve_direnv_env, resolve_direnv_env_with_bin,
};
pub use jump::{
    HyprlandClient, JumpOutcome, TakeoverWindowTarget, build_resume_shell_command,
    close_interactive_pane_cli, filter_ghostty_default_clients, handback_pane,
    hyprland_focus_command, hyprland_toggle_special_command, jump_to_session, open_takeover_window,
    parse_active_special_workspaces, parse_tmux_new_window_result, resolve_existing_cwd,
    resolve_pane_session_id, validate_session_id,
};

use crate::config::{CodingConfig, Config};
use crate::memory;
use crate::policy::Policy;
use crate::store::{
    self, CodingPendingQuestion, CodingQuestionItem, CodingSessionOwner, CodingSessionRecord,
    CodingSessionStateUpdate, CodingSessionStatus, Store,
};

static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

const MAX_SUMMARY_CHARS: usize = 600;
const MAX_MEMORY_NOTE_CHARS: usize = 220;
/// Maximum size in bytes of a persisted coding session final-report artifact.
pub const MAX_CODING_OUTPUT_BYTES: usize = 512 * 1024;
const CODING_OUTPUT_TRUNCATION_FOOTER: &str = "\n\n[truncated at 512 KiB]";

/// Parameters for [`CodingManager::start_session`].
#[derive(Debug, Clone)]
pub struct StartCodingSessionParams {
    pub cli: Option<CodingCli>,
    pub cwd: PathBuf,
    pub prompt: String,
    pub project_slug: Option<String>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub parent_turn_id: Option<u64>,
}

/// Persisted session record enriched with live daemon driver attachment state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodingSessionView {
    #[serde(flatten)]
    pub record: CodingSessionRecord,
    pub driver_attached: bool,
}

/// Result returned by [`CodingManager::takeover`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeoverOutcome {
    pub session: CodingSessionRecord,
    pub window: TakeoverWindowTarget,
}

/// Result returned by [`CodingManager::handback`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandbackOutcome {
    pub session: CodingSessionRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_turn_summary: Option<String>,
}

type PendingElicitationReply = (CodingElicitationReply, oneshot::Sender<Result<()>>);

type PendingElicitationSlot = std::sync::Mutex<
    Option<(
        CodingPendingQuestion,
        oneshot::Sender<PendingElicitationReply>,
    )>,
>;

struct ManagedSession {
    driver: AsyncMutex<Option<CodingDriver>>,
    cancel_tx: std::sync::Mutex<Option<oneshot::Sender<()>>>,
    pending_elicitation: PendingElicitationSlot,
    closed: AtomicBool,
    shutting_down: AtomicBool,
    parent_turn_id: Option<u64>,
}

impl ManagedSession {
    fn new(driver: CodingDriver, parent_turn_id: Option<u64>) -> Self {
        Self {
            driver: AsyncMutex::new(Some(driver)),
            cancel_tx: std::sync::Mutex::new(None),
            pending_elicitation: std::sync::Mutex::new(None),
            closed: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            parent_turn_id,
        }
    }

    fn cancel_pending_elicitation(&self) {
        if let Ok(mut slot) = self.pending_elicitation.lock() {
            // Dropping the sender wakes the awaiting elicitation future with
            // `Cancel` without racing a DB transition back to `Running`.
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

#[derive(Default)]
struct SessionPool {
    live: HashMap<String, Arc<ManagedSession>>,
    /// Sessions currently awaiting `CodingDriver::spawn`: maps session ID to
    /// `(parent_turn_id, cancelled_during_spawn)` so concurrency slots are
    /// reserved atomically and parent cancel-cascade catches in-flight spawns.
    starting: HashMap<String, (Option<u64>, Arc<AtomicBool>)>,
}

/// RAII concurrency-slot reservation held across `CodingDriver::spawn`.
/// Automatically releases the reserved slot on any error, cancellation, or panic.
struct StartSlotGuard {
    pool: Arc<std::sync::Mutex<SessionPool>>,
    id: String,
    cancelled: Arc<AtomicBool>,
    armed: bool,
}

impl StartSlotGuard {
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn commit(mut self, handle: Arc<ManagedSession>) {
        if let Ok(mut pool) = self.pool.lock() {
            pool.starting.remove(&self.id);
            pool.live.insert(self.id.clone(), handle);
        }
        self.armed = false;
    }
}

impl Drop for StartSlotGuard {
    fn drop(&mut self) {
        if self.armed
            && let Ok(mut pool) = self.pool.lock()
        {
            pool.starting.remove(&self.id);
        }
    }
}

/// Daemon-hosted async manager for parallel orchestrated `agy` and `claude`
/// coding sessions backed by [`Store`] (`history.db`).
pub struct CodingManager {
    store: Store,
    config: CodingConfig,
    deny_policy: Policy,
    state_dir: PathBuf,
    vault_root: PathBuf,
    project_memory_max_chars: usize,
    pool: Arc<std::sync::Mutex<SessionPool>>,
    state_tx: watch::Sender<u64>,
}

impl CodingManager {
    /// Construct a new [`CodingManager`] with explicit paths and settings.
    pub fn new(
        store: Store,
        config: CodingConfig,
        state_dir: PathBuf,
        vault_root: PathBuf,
        project_memory_max_chars: usize,
        deny_policy: Policy,
    ) -> Self {
        let (state_tx, _) = watch::channel(0u64);
        Self {
            store,
            config,
            deny_policy,
            state_dir,
            vault_root,
            project_memory_max_chars,
            pool: Arc::new(std::sync::Mutex::new(SessionPool::default())),
            state_tx,
        }
    }

    fn notify_state_changed(&self) {
        self.state_tx.send_modify(|seq| *seq = seq.wrapping_add(1));
    }

    /// Construct a [`CodingManager`] directly from the daemon [`Config`].
    pub fn from_config(store: Store, config: &Config) -> Result<Self> {
        let state_dir = config.state_dir()?;
        Ok(Self::new(
            store,
            config.coding.clone(),
            state_dir,
            config.instructions.vault.clone(),
            config.projects.memory_max_chars,
            Policy::new(&config.permissions.deny),
        ))
    }

    /// Spawn a new orchestrated coding session, persist it to `history.db`, and
    /// dispatch the initial prompt asynchronously.
    pub async fn start_session(
        self: &Arc<Self>,
        params: StartCodingSessionParams,
    ) -> Result<CodingSessionRecord> {
        let prompt = params.prompt.trim().to_string();
        if prompt.is_empty() {
            bail!("coding session prompt must not be empty");
        }

        let cli = params.cli.unwrap_or_else(|| {
            CodingCli::parse(&self.config.default_cli).unwrap_or(CodingCli::Agy)
        });
        let cwd = if params.cwd.as_os_str().is_empty() {
            dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
        } else {
            params.cwd.clone()
        };
        if !cwd.is_dir() {
            bail!("coding session cwd does not exist: {}", cwd.display());
        }

        let model = params
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                if cli == CodingCli::Agy {
                    self.config.agy_model.clone()
                } else {
                    None
                }
            });

        let id = generate_coding_session_id();
        // Reserve a concurrency slot under the pool mutex BEFORE awaiting
        // `CodingDriver::spawn` so parallel starts cannot exceed `max_concurrent`.
        let slot_guard = {
            let mut pool = self
                .pool
                .lock()
                .expect("coding session pool mutex is never poisoned");
            let active_count = pool.live.len() + pool.starting.len();
            let max_concurrent = self.config.max_concurrent.max(1);
            if active_count >= max_concurrent {
                bail!(
                    "maximum concurrent orchestrated coding sessions reached ({active_count}/{max_concurrent})"
                );
            }
            let cancelled = Arc::new(AtomicBool::new(false));
            pool.starting
                .insert(id.clone(), (params.parent_turn_id, Arc::clone(&cancelled)));
            StartSlotGuard {
                pool: Arc::clone(&self.pool),
                id: id.clone(),
                cancelled,
                armed: true,
            }
        };

        let now_ms = store::unix_timestamp_ms();
        let title = params
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|t| discovery::collapse_single_line(t, 120))
            .unwrap_or_else(|| discovery::collapse_single_line(&prompt, 80));

        let mut rec = CodingSessionRecord {
            id: id.clone(),
            cli: cli.as_str().to_string(),
            conv_id: None,
            project_slug: params
                .project_slug
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
            cwd: cwd.to_string_lossy().into_owned(),
            title,
            model: model.clone().unwrap_or_default(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Spawning,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: params.parent_turn_id,
            pending_question: None,
            last_output_path: None,
            target_host: String::new(),
            sandbox_id: None,
        };
        self.store.upsert_coding_session(rec.clone()).await?;

        let spawn_cfg = DriverSpawnConfig {
            session_id: id.clone(),
            cwd: cwd.clone(),
            model: model.clone(),
            resume_conv_id: None,
            coding_config: self.config.clone(),
            deny_policy: self.deny_policy.clone(),
        };

        let driver = match CodingDriver::spawn(cli, spawn_cfg).await {
            Ok(d) => d,
            Err(err) => {
                let msg = format!("{err:#}");
                let _ = self
                    .store
                    .update_coding_session_state(
                        id.clone(),
                        CodingSessionStateUpdate {
                            status: Some(CodingSessionStatus::Failed),
                            last_error: Some(Some(msg)),
                            updated_at_ms: store::unix_timestamp_ms(),
                            ..CodingSessionStateUpdate::default()
                        },
                    )
                    .await;
                self.notify_state_changed();
                return Err(err);
            }
        };

        if slot_guard.is_cancelled() {
            let conv_id = driver.conv_id().map(ToOwned::to_owned);
            driver.close().await;
            let _ = self
                .store
                .update_coding_session_state(
                    id.clone(),
                    CodingSessionStateUpdate {
                        conv_id: Some(conv_id),
                        status: Some(CodingSessionStatus::Exited),
                        updated_at_ms: store::unix_timestamp_ms(),
                        ..CodingSessionStateUpdate::default()
                    },
                )
                .await;
            self.notify_state_changed();
            bail!("parent turn was cancelled while starting coding session `{id}`");
        }

        rec.conv_id = driver.conv_id().map(ToOwned::to_owned);
        rec.status = CodingSessionStatus::Running;
        rec.updated_at_ms = store::unix_timestamp_ms();
        let handle = Arc::new(ManagedSession::new(driver, params.parent_turn_id));
        // Atomically promote reservation -> live driver handle before publishing
        // `Running` in SQLite so concurrent `status` / `send_turn` callers always
        // observe `driver_attached`.
        slot_guard.commit(Arc::clone(&handle));

        if let Err(err) = self
            .store
            .update_coding_session_state(
                id.clone(),
                CodingSessionStateUpdate {
                    conv_id: Some(rec.conv_id.clone()),
                    status: Some(CodingSessionStatus::Running),
                    updated_at_ms: rec.updated_at_ms,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await
        {
            self.detach_dead_handle(&id, &handle).await;
            self.notify_state_changed();
            return Err(err);
        }

        self.notify_state_changed();
        self.spawn_turn_task(id, handle, prompt, rec.project_slug.clone());

        Ok(rec)
    }

    /// Send a follow-up prompt to an orchestrated session owned by the
    /// orchestrator. Transparently resumes the driver via `conv_id` if the
    /// daemon was restarted since the session was created.
    pub async fn send_turn(
        self: &Arc<Self>,
        id: &str,
        prompt: String,
    ) -> Result<CodingSessionRecord> {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            bail!("coding turn prompt must not be empty");
        }
        let mut rec = store::get_coding_session(&self.state_dir, id)?
            .ok_or_else(|| anyhow!("coding session `{id}` not found"))?;
        if rec.owner != CodingSessionOwner::Orchestrator {
            bail!(
                "coding session `{id}` is currently owned by `{}` (hand back before sending turns)",
                rec.owner
            );
        }
        if rec.status == CodingSessionStatus::NeedsAttention {
            bail!(
                "coding session `{id}` is waiting for an answer to a pending question; \
                 respond with `hey-computer coding answer {id} ...` or take over with `hey-computer coding takeover {id}`"
            );
        }
        let driver_attached = self
            .pool
            .lock()
            .expect("coding session pool mutex is never poisoned")
            .live
            .contains_key(&rec.id);
        if matches!(
            rec.status,
            CodingSessionStatus::Running
                | CodingSessionStatus::Spawning
                | CodingSessionStatus::HandingBack
        ) {
            if driver_attached {
                bail!("coding session `{id}` is busy ({})", rec.status);
            }
            tracing::warn!(
                "coding session `{id}` had status `{}` with no live driver attached; recovering via resume",
                rec.status
            );
        }

        let handle = match self.ensure_live_driver(&rec).await {
            Ok(handle) => handle,
            Err(err) => {
                if !driver_attached
                    && rec.conv_id.is_none()
                    && matches!(
                        rec.status,
                        CodingSessionStatus::Running
                            | CodingSessionStatus::Spawning
                            | CodingSessionStatus::HandingBack
                    )
                {
                    let _ = self
                        .store
                        .update_coding_session_state(
                            rec.id.clone(),
                            CodingSessionStateUpdate {
                                status: Some(CodingSessionStatus::Failed),
                                last_error: Some(Some(format!("{err:#}"))),
                                updated_at_ms: store::unix_timestamp_ms(),
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;
                }
                return Err(err);
            }
        };

        rec.status = CodingSessionStatus::Running;
        rec.last_error = None;
        rec.pending_question = None;
        rec.updated_at_ms = store::unix_timestamp_ms();
        self.store
            .update_coding_session_state(
                rec.id.clone(),
                CodingSessionStateUpdate {
                    status: Some(CodingSessionStatus::Running),
                    last_error: Some(None),
                    pending_question: Some(None),
                    updated_at_ms: rec.updated_at_ms,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await?;

        self.notify_state_changed();
        self.spawn_turn_task(rec.id.clone(), handle, prompt, rec.project_slug.clone());
        Ok(rec)
    }

    /// Answer, decline, or cancel a pending `elicitation/create` question on a
    /// coding session currently in [`CodingSessionStatus::NeedsAttention`].
    pub async fn answer_question(
        &self,
        id: &str,
        action: &str,
        answers: Option<Value>,
        text: Option<String>,
    ) -> Result<CodingSessionRecord> {
        let normalized_action = action.trim().to_ascii_lowercase();
        if !matches!(normalized_action.as_str(), "accept" | "decline" | "cancel") {
            bail!(
                "invalid coding answer action `{action}` (expected `accept`, `decline`, or `cancel`)"
            );
        }

        let rec = store::get_coding_session(&self.state_dir, id)?
            .ok_or_else(|| anyhow!("coding session `{id}` not found"))?;
        let handle = self
            .pool
            .lock()
            .expect("coding session pool mutex is never poisoned")
            .live
            .get(&rec.id)
            .cloned();
        let Some(handle) = handle else {
            if rec.status != CodingSessionStatus::NeedsAttention {
                bail!(
                    "coding session `{id}` is not waiting for an answer (status: {})",
                    rec.status
                );
            }
            bail!("coding session `{id}` has no live driver attached to receive the answer");
        };

        // Validate and build reply BEFORE taking the oneshot sender so invalid
        // input leaves the pending question intact for retry.
        let (reply, reply_tx) = {
            let mut slot = handle
                .pending_elicitation
                .lock()
                .expect("pending elicitation mutex is never poisoned");
            let Some((question, _)) = slot.as_ref() else {
                bail!("coding session `{id}` has no pending question");
            };
            let reply = match normalized_action.as_str() {
                "decline" => CodingElicitationReply::Decline,
                "cancel" => CodingElicitationReply::Cancel,
                _ => {
                    let content = build_elicitation_content(id, question, answers, text)?;
                    CodingElicitationReply::Accept(content)
                }
            };
            let (_, tx) = slot
                .take()
                .expect("pending elicitation present under same lock");
            (reply, tx)
        };

        // Hand the reply to `spawn_turn_task`'s elicitation future, which
        // performs the `NeedsAttention -> Running` DB update strictly before
        // releasing the ACP driver and only while `!handle.closed`. This makes
        // both `Running`-after-`Idle` and `Running`-overwrites-terminal races
        // impossible.
        let (ack_tx, ack_rx) = oneshot::channel();
        if reply_tx.send((reply, ack_tx)).is_err() {
            bail!("coding session `{id}` turn ended before the answer could be delivered");
        }
        match ack_rx.await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => return Err(err),
            Err(_) => bail!("coding session `{id}` turn ended while delivering answer"),
        }

        Ok(store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec))
    }

    /// Return live + DB-persisted status JSON for one session (`Some(id)`) or
    /// all sessions (`None`).
    pub async fn status(&self, id: Option<&str>) -> Result<Value> {
        let live_ids: HashSet<String> = {
            let pool = self
                .pool
                .lock()
                .expect("coding session pool mutex is never poisoned");
            pool.live.keys().cloned().collect()
        };
        if let Some(target_id) = id {
            let rec = store::get_coding_session(&self.state_dir, target_id)?
                .ok_or_else(|| anyhow!("coding session `{target_id}` not found"))?;
            let driver_attached = live_ids.contains(&rec.id);
            let view = CodingSessionView {
                driver_attached,
                record: rec,
            };
            return Ok(serde_json::to_value(view)?);
        }

        let records = store::list_coding_sessions(&self.state_dir, None, true)?;
        let views: Vec<CodingSessionView> = records
            .into_iter()
            .map(|record| {
                let driver_attached = live_ids.contains(&record.id);
                CodingSessionView {
                    record,
                    driver_attached,
                }
            })
            .collect();
        Ok(json!({ "sessions": views }))
    }

    /// Block until all requested coding sessions leave active states
    /// (`Spawning | Running | HandingBack`), or until `timeout` elapses.
    ///
    /// Returns `(views, timed_out)`.
    pub async fn wait_sessions(
        &self,
        ids: &[String],
        timeout: Option<Duration>,
    ) -> Result<(Vec<CodingSessionView>, bool)> {
        if ids.is_empty() {
            bail!("at least one coding session id is required");
        }
        let mut rx = self.state_tx.subscribe();
        let deadline = timeout.map(|d| tokio::time::Instant::now() + d);
        const FALLBACK_POLL: Duration = Duration::from_secs(3);

        loop {
            let live_ids: HashSet<String> = {
                let pool = self
                    .pool
                    .lock()
                    .expect("coding session pool mutex is never poisoned");
                pool.live.keys().cloned().collect()
            };
            let mut matched = Vec::with_capacity(ids.len());
            let mut missing = Vec::new();
            for id in ids {
                match store::get_coding_session(&self.state_dir, id)? {
                    Some(record) => {
                        let driver_attached = live_ids.contains(&record.id);
                        matched.push(CodingSessionView {
                            record,
                            driver_attached,
                        });
                    }
                    None => missing.push(id.as_str()),
                }
            }
            if !missing.is_empty() {
                bail!("coding session(s) not found: {}", missing.join(", "));
            }
            let still_running = matched.iter().any(|v| {
                matches!(
                    v.record.status,
                    CodingSessionStatus::Spawning
                        | CodingSessionStatus::Running
                        | CodingSessionStatus::HandingBack
                )
            });
            if !still_running {
                return Ok((matched, false));
            }

            let now = tokio::time::Instant::now();
            if let Some(dl) = deadline
                && now >= dl
            {
                return Ok((matched, true));
            }
            let next_tick = match deadline {
                Some(dl) => dl.min(now + FALLBACK_POLL),
                None => now + FALLBACK_POLL,
            };

            tokio::select! {
                changed = rx.changed() => {
                    if changed.is_err() {
                        return Ok((matched, false));
                    }
                }
                () = tokio::time::sleep_until(next_tick) => {}
            }
        }
    }

    /// Hand live control of an orchestrated coding session over to the user:
    /// atomically transitions `owner: Orchestrator -> Transitioning -> User`,
    /// closes the driver cleanly to flush SQLite/JSONL, opens `claude --resume`
    /// / `agy --resume` in tmux tagged with `@hc_*`, and focuses `ghostty.default`.
    pub async fn takeover(&self, id: &str) -> Result<TakeoverOutcome> {
        let rec = store::get_coding_session(&self.state_dir, id)?
            .ok_or_else(|| anyhow!("coding session `{id}` not found"))?;
        let cli = CodingCli::parse(&rec.cli)
            .ok_or_else(|| anyhow!("unsupported coding CLI `{}`", rec.cli))?;

        if rec.owner == CodingSessionOwner::Transitioning {
            bail!("coding session `{id}` is already transitioning");
        }

        let prev_owner = rec.owner;
        let prev_status = rec.status;
        let prev_handback_requested = rec.handback_requested;

        // Atomic transition: mark owner = Transitioning before closing driver.
        self.store
            .update_coding_session_state(
                rec.id.clone(),
                CodingSessionStateUpdate {
                    owner: Some(CodingSessionOwner::Transitioning),
                    handback_requested: Some(false),
                    updated_at_ms: store::unix_timestamp_ms(),
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await?;

        // Close live driver cleanly so SQLite / JSONL flushes before interactive resume.
        let flushed_conv_id = self.close_live_driver(&rec.id).await;

        let rollback_takeover = |conv_id: Option<String>, err: &anyhow::Error| {
            let store = self.store.clone();
            let session_id = rec.id.clone();
            let err_msg = format!("takeover failed: {err:#}");
            let restored_status = if prev_owner == CodingSessionOwner::Orchestrator
                && matches!(
                    prev_status,
                    CodingSessionStatus::Spawning
                        | CodingSessionStatus::Running
                        | CodingSessionStatus::HandingBack
                        | CodingSessionStatus::NeedsAttention
                ) {
                if conv_id.is_some() {
                    CodingSessionStatus::Idle
                } else {
                    CodingSessionStatus::Failed
                }
            } else {
                prev_status
            };
            async move {
                let _ = store
                    .update_coding_session_state(
                        session_id,
                        CodingSessionStateUpdate {
                            conv_id: conv_id.map(Some),
                            owner: Some(prev_owner),
                            status: Some(restored_status),
                            handback_requested: Some(prev_handback_requested),
                            last_error: Some(Some(err_msg)),
                            pending_question: Some(None),
                            updated_at_ms: store::unix_timestamp_ms(),
                            ..CodingSessionStateUpdate::default()
                        },
                    )
                    .await;
            }
        };

        // Re-read record so any conv_id learned during the turn is picked up.
        let latest = match store::get_coding_session(&self.state_dir, &rec.id) {
            Ok(Some(row)) => row,
            Ok(None) => rec.clone(),
            Err(err) => {
                rollback_takeover(flushed_conv_id.or(rec.conv_id.clone()), &err).await;
                self.notify_state_changed();
                return Err(err);
            }
        };
        let conv_id = match flushed_conv_id.or(latest.conv_id.clone()) {
            Some(cid) => cid,
            None => {
                let err = anyhow!(
                    "coding session `{id}` has no CLI conversation ID yet; wait for initialization"
                );
                rollback_takeover(None, &err).await;
                self.notify_state_changed();
                return Err(err);
            }
        };

        let hc_id = latest.id.clone();
        let cwd = latest.cwd.clone();
        let cfg = self.config.clone();
        let conv_for_spawn = conv_id.clone();
        let window = match tokio::task::spawn_blocking(move || {
            jump::open_takeover_window(&hc_id, cli, &conv_for_spawn, &cwd, &cfg)
        })
        .await
        .context("joining takeover tmux spawn")
        .and_then(|res| res)
        {
            Ok(win) => win,
            Err(err) => {
                rollback_takeover(Some(conv_id), &err).await;
                self.notify_state_changed();
                return Err(err);
            }
        };

        let now_ms = store::unix_timestamp_ms();
        if let Err(err) = self
            .store
            .update_coding_session_state(
                latest.id.clone(),
                CodingSessionStateUpdate {
                    conv_id: Some(Some(conv_id.clone())),
                    owner: Some(CodingSessionOwner::User),
                    status: Some(CodingSessionStatus::HandedOff),
                    tmux_pane: Some(Some(window.tmux_pane_id.clone())),
                    tmux_window: Some(Some(window.tmux_window_id.clone())),
                    handback_requested: Some(false),
                    handed_off_at_ms: Some(Some(now_ms)),
                    last_error: Some(None),
                    pending_question: Some(None),
                    updated_at_ms: now_ms,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await
        {
            rollback_takeover(Some(conv_id), &err).await;
            self.notify_state_changed();
            return Err(err);
        }

        self.notify_state_changed();
        let updated = store::get_coding_session(&self.state_dir, &latest.id)?.unwrap_or(latest);
        Ok(TakeoverOutcome {
            session: updated,
            window,
        })
    }

    /// Reclaim control from an interactive user takeover:
    /// sets `handback_requested = true`, closes the interactive TUI if still
    /// open in `tmux_pane`, flips `owner = Orchestrator`, resumes the exact
    /// conversation ID (re-applying model!), captures a tail summary of user
    /// turns since `handed_off_at_ms`, and optionally runs `followup_prompt`.
    pub async fn handback(
        self: &Arc<Self>,
        id: &str,
        followup_prompt: Option<String>,
    ) -> Result<HandbackOutcome> {
        let rec = store::get_coding_session(&self.state_dir, id)?
            .ok_or_else(|| anyhow!("coding session `{id}` not found"))?;
        if rec.owner == CodingSessionOwner::Transitioning {
            bail!("coding session `{id}` is already transitioning");
        }
        let cli = CodingCli::parse(&rec.cli)
            .ok_or_else(|| anyhow!("unsupported coding CLI `{}`", rec.cli))?;
        let conv_id = rec
            .conv_id
            .clone()
            .ok_or_else(|| anyhow!("coding session `{id}` has no CLI conversation ID to resume"))?;

        let prev_owner = rec.owner;
        let prev_status = rec.status;
        let prev_tmux_pane = rec.tmux_pane.clone();
        let prev_tmux_window = rec.tmux_window.clone();

        self.store
            .update_coding_session_state(
                rec.id.clone(),
                CodingSessionStateUpdate {
                    handback_requested: Some(true),
                    owner: Some(CodingSessionOwner::Transitioning),
                    status: Some(CodingSessionStatus::HandingBack),
                    updated_at_ms: store::unix_timestamp_ms(),
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await?;

        let rollback_handback = |pane_closed: bool, err: &anyhow::Error| {
            let store = self.store.clone();
            let session_id = rec.id.clone();
            let err_msg = format!("handback failed: {err:#}");
            let (restored_owner, restored_status, restored_pane, restored_window) = if pane_closed {
                // Interactive pane was already closed, so control returns to the
                // orchestrator in a non-blocking Failed state (recoverable via conv_id).
                (
                    CodingSessionOwner::Orchestrator,
                    CodingSessionStatus::Failed,
                    Some(None),
                    Some(None),
                )
            } else if prev_tmux_pane.is_some() {
                // Pane close failed; restore prior user-owned state intact.
                let safe_status = if prev_status == CodingSessionStatus::HandingBack {
                    CodingSessionStatus::HandedOff
                } else {
                    prev_status
                };
                (
                    prev_owner,
                    safe_status,
                    Some(prev_tmux_pane.clone()),
                    Some(prev_tmux_window.clone()),
                )
            } else {
                // No interactive pane existed and driver spawn failed.
                let safe_owner = if prev_owner == CodingSessionOwner::Transitioning {
                    CodingSessionOwner::Orchestrator
                } else {
                    prev_owner
                };
                (safe_owner, CodingSessionStatus::Failed, None, None)
            };
            async move {
                let _ = store
                    .update_coding_session_state(
                        session_id,
                        CodingSessionStateUpdate {
                            owner: Some(restored_owner),
                            status: Some(restored_status),
                            tmux_pane: restored_pane,
                            tmux_window: restored_window,
                            handback_requested: Some(false),
                            last_error: Some(Some(err_msg)),
                            updated_at_ms: store::unix_timestamp_ms(),
                            ..CodingSessionStateUpdate::default()
                        },
                    )
                    .await;
            }
        };

        // Close interactive TUI if still running in the recorded tmux pane.
        let mut pane_closed = false;
        if let Some(pane) = rec.tmux_pane.clone() {
            if let Err(err) =
                tokio::task::spawn_blocking(move || jump::close_interactive_pane_cli(&pane, cli))
                    .await
                    .context("joining interactive pane close")
                    .and_then(|res| res)
            {
                rollback_handback(false, &err).await;
                self.notify_state_changed();
                return Err(err);
            }
            pane_closed = true;
        }

        // Capture tail summary of user's turns during takeover.
        let conv_for_tail = conv_id.clone();
        let handed_off_at = rec.handed_off_at_ms;
        let user_turn_summary = tokio::task::spawn_blocking(move || {
            discovery::extract_takeover_tail_summary(cli, &conv_for_tail, handed_off_at)
        })
        .await
        .ok()
        .flatten();

        // Ensure any stale driver handle is closed before reopening via resume.
        let _ = self.close_live_driver(&rec.id).await;

        let model = (!rec.model.trim().is_empty()).then(|| rec.model.clone());
        let spawn_cfg = DriverSpawnConfig {
            session_id: rec.id.clone(),
            cwd: PathBuf::from(&rec.cwd),
            model,
            resume_conv_id: Some(conv_id),
            coding_config: self.config.clone(),
            deny_policy: self.deny_policy.clone(),
        };
        let driver = match CodingDriver::spawn(cli, spawn_cfg).await {
            Ok(d) => d,
            Err(err) => {
                rollback_handback(pane_closed, &err).await;
                self.notify_state_changed();
                return Err(err);
            }
        };
        let handle = Arc::new(ManagedSession::new(driver, rec.parent_turn_id));
        self.pool
            .lock()
            .expect("coding session pool mutex is never poisoned")
            .live
            .insert(rec.id.clone(), Arc::clone(&handle));

        let followup = followup_prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let clear_output_path = followup.is_none() && user_turn_summary.is_some();
        let next_status = if followup.is_some() {
            CodingSessionStatus::Running
        } else {
            CodingSessionStatus::Idle
        };
        let now_ms = store::unix_timestamp_ms();
        if let Err(err) = self
            .store
            .update_coding_session_state(
                rec.id.clone(),
                CodingSessionStateUpdate {
                    owner: Some(CodingSessionOwner::Orchestrator),
                    status: Some(next_status),
                    tmux_pane: Some(None),
                    tmux_window: Some(None),
                    handback_requested: Some(false),
                    last_summary: user_turn_summary.clone(),
                    last_error: Some(None),
                    pending_question: Some(None),
                    last_output_path: clear_output_path.then_some(None),
                    updated_at_ms: now_ms,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await
        {
            self.detach_dead_handle(&rec.id, &handle).await;
            rollback_handback(pane_closed, &err).await;
            self.notify_state_changed();
            return Err(err);
        }

        self.notify_state_changed();
        if let Some(prompt) = followup {
            let effective_prompt = match &user_turn_summary {
                Some(summary) if !summary.is_empty() => format!(
                    "[Context from user's interactive takeover before handback: {summary}]\n\n{prompt}"
                ),
                _ => prompt,
            };
            self.spawn_turn_task(
                rec.id.clone(),
                handle,
                effective_prompt,
                rec.project_slug.clone(),
            );
        }

        let updated = store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec);
        Ok(HandbackOutcome {
            session: updated,
            user_turn_summary,
        })
    }

    /// Cleanly shut down a coding session's driver and mark it `Exited`.
    pub async fn stop(&self, id: &str) -> Result<CodingSessionRecord> {
        let rec = store::get_coding_session(&self.state_dir, id)?
            .ok_or_else(|| anyhow!("coding session `{id}` not found"))?;
        let _ = self.close_live_driver(&rec.id).await;

        let now_ms = store::unix_timestamp_ms();
        self.store
            .update_coding_session_state(
                rec.id.clone(),
                CodingSessionStateUpdate {
                    owner: Some(CodingSessionOwner::Orchestrator),
                    status: Some(CodingSessionStatus::Exited),
                    tmux_pane: Some(None),
                    tmux_window: Some(None),
                    handback_requested: Some(false),
                    pending_question: Some(None),
                    updated_at_ms: now_ms,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await?;

        self.notify_state_changed();
        Ok(store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec))
    }

    /// Cascade-stop `Orchestrator`-owned coding sessions spawned by any of
    /// `turn_ids` (checking both live in-memory handles, in-flight spawns, and
    /// persisted `parent_turn_id` rows in SQLite so cancel-cascade survives
    /// restarts). Never stops sessions owned by `User` or `Transitioning`.
    pub async fn stop_for_parent_turns(&self, turn_ids: &[u64]) -> Vec<String> {
        if turn_ids.is_empty() {
            return Vec::new();
        }
        let wanted: HashSet<u64> = turn_ids.iter().copied().collect();
        let mut candidate_map: HashMap<String, u64> = HashMap::new();
        {
            let pool = self
                .pool
                .lock()
                .expect("coding session pool mutex is never poisoned");
            for (id, handle) in &pool.live {
                if let Some(tid) = handle.parent_turn_id.filter(|tid| wanted.contains(tid)) {
                    candidate_map.insert(id.clone(), tid);
                }
            }
            for (id, (parent_tid, cancelled_flag)) in &pool.starting {
                if let Some(tid) = parent_tid.filter(|tid| wanted.contains(tid)) {
                    cancelled_flag.store(true, Ordering::SeqCst);
                    candidate_map.insert(id.clone(), tid);
                }
            }
        }
        if let Ok(persisted) =
            store::list_coding_sessions_by_parent_turns(&self.state_dir, turn_ids)
        {
            for rec in persisted {
                if let Some(tid) = rec.parent_turn_id.filter(|tid| wanted.contains(tid)) {
                    candidate_map.entry(rec.id).or_insert(tid);
                }
            }
        }

        let mut stopped = Vec::new();
        for (id, tid) in candidate_map {
            let rec = match store::get_coding_session(&self.state_dir, &id) {
                Ok(Some(rec)) => rec,
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!("cascade stop: failed reading coding session `{id}`: {e:#}");
                    continue;
                }
            };
            if rec.owner != CodingSessionOwner::Orchestrator {
                tracing::debug!(
                    "cascade stop: skipping coding session `{id}` owned by `{}` (turn #{tid})",
                    rec.owner
                );
                continue;
            }
            if matches!(
                rec.status,
                CodingSessionStatus::Exited | CodingSessionStatus::Failed
            ) {
                continue;
            }
            match self.stop(&id).await {
                Ok(_) => {
                    tracing::info!(
                        "cascade-stopped coding session `{id}` spawned by cancelled/aborted turn #{tid}"
                    );
                    stopped.push(id);
                }
                Err(e) => {
                    tracing::warn!(
                        "cascade stop: failed stopping coding session `{id}` (turn #{tid}): {e:#}"
                    );
                }
            }
        }
        stopped
    }

    /// Shut down every active orchestrated driver cleanly (called on daemon exit).
    pub async fn shutdown_all(&self) {
        let handles: Vec<(String, Arc<ManagedSession>)> = {
            let mut pool = self
                .pool
                .lock()
                .expect("coding session pool mutex is never poisoned");
            for (_, cancelled_flag) in pool.starting.values() {
                cancelled_flag.store(true, Ordering::SeqCst);
            }
            pool.live.drain().collect()
        };
        for (id, handle) in handles {
            handle.shutting_down.store(true, Ordering::SeqCst);
            handle.closed.store(true, Ordering::SeqCst);
            handle.cancel_active_turn();
            let driver_conv_id = {
                let mut guard = handle.driver.lock().await;
                if let Some(driver) = guard.take() {
                    let cid = driver.conv_id().map(ToOwned::to_owned);
                    driver.close().await;
                    cid
                } else {
                    None
                }
            };
            if let Ok(Some(rec)) = store::get_coding_session(&self.state_dir, &id)
                && matches!(
                    rec.status,
                    CodingSessionStatus::Spawning
                        | CodingSessionStatus::Running
                        | CodingSessionStatus::HandingBack
                        | CodingSessionStatus::NeedsAttention
                )
            {
                let effective_conv = rec.conv_id.or(driver_conv_id);
                let next_status = if effective_conv.is_some() {
                    CodingSessionStatus::Idle
                } else {
                    CodingSessionStatus::Exited
                };
                let _ = self
                    .store
                    .update_coding_session_state(
                        id,
                        CodingSessionStateUpdate {
                            conv_id: effective_conv.map(Some),
                            status: Some(next_status),
                            handback_requested: Some(false),
                            pending_question: Some(None),
                            updated_at_ms: store::unix_timestamp_ms(),
                            ..CodingSessionStateUpdate::default()
                        },
                    )
                    .await;
            }
        }
        self.notify_state_changed();
    }

    async fn ensure_live_driver(&self, rec: &CodingSessionRecord) -> Result<Arc<ManagedSession>> {
        if let Some(existing) = self
            .pool
            .lock()
            .expect("coding session pool mutex is never poisoned")
            .live
            .get(&rec.id)
            .cloned()
        {
            return Ok(existing);
        }
        let cli = CodingCli::parse(&rec.cli)
            .ok_or_else(|| anyhow!("unsupported coding CLI `{}`", rec.cli))?;
        let conv_id = rec.conv_id.clone().ok_or_else(|| {
            anyhow!(
                "coding session `{}` has no live driver and no conversation ID to resume",
                rec.id
            )
        })?;
        let model = (!rec.model.trim().is_empty()).then(|| rec.model.clone());
        let spawn_cfg = DriverSpawnConfig {
            session_id: rec.id.clone(),
            cwd: PathBuf::from(&rec.cwd),
            model,
            resume_conv_id: Some(conv_id),
            coding_config: self.config.clone(),
            deny_policy: self.deny_policy.clone(),
        };
        let driver = CodingDriver::spawn(cli, spawn_cfg).await?;
        let handle = Arc::new(ManagedSession::new(driver, rec.parent_turn_id));
        self.pool
            .lock()
            .expect("coding session pool mutex is never poisoned")
            .live
            .insert(rec.id.clone(), Arc::clone(&handle));
        Ok(handle)
    }

    async fn detach_dead_handle(&self, id: &str, handle: &Arc<ManagedSession>) {
        let removed = {
            let mut pool = self
                .pool
                .lock()
                .expect("coding session pool mutex is never poisoned");
            if pool
                .live
                .get(id)
                .is_some_and(|existing| Arc::ptr_eq(existing, handle))
            {
                pool.live.remove(id)
            } else {
                None
            }
        };
        if let Some(dead) = removed {
            dead.closed.store(true, Ordering::SeqCst);
            dead.cancel_active_turn();
            let mut guard = dead.driver.lock().await;
            if let Some(driver) = guard.take() {
                driver.close().await;
            }
        }
        self.notify_state_changed();
    }

    async fn close_live_driver(&self, id: &str) -> Option<String> {
        let handle = self
            .pool
            .lock()
            .expect("coding session pool mutex is never poisoned")
            .live
            .remove(id)?;
        handle.closed.store(true, Ordering::SeqCst);
        handle.cancel_active_turn();
        let mut guard = handle.driver.lock().await;
        let driver = guard.take()?;
        let conv_id = driver.conv_id().map(ToOwned::to_owned);
        driver.close().await;
        conv_id
    }

    fn spawn_turn_task(
        self: &Arc<Self>,
        id: String,
        handle: Arc<ManagedSession>,
        prompt: String,
        project_slug: Option<String>,
    ) {
        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            let (cancel_tx, cancel_rx) = oneshot::channel();
            if let Ok(mut slot) = handle.cancel_tx.lock() {
                *slot = Some(cancel_tx);
            }

            let elicitation_sink: ElicitationSink = {
                let mgr_for_sink = Arc::clone(&mgr);
                let handle_for_sink = Arc::clone(&handle);
                let id_for_sink = id.clone();
                Arc::new(move |question| {
                    let mgr_inner = Arc::clone(&mgr_for_sink);
                    let handle_inner = Arc::clone(&handle_for_sink);
                    let id_inner = id_for_sink.clone();
                    Box::pin(async move {
                        if handle_inner.closed.load(Ordering::SeqCst) {
                            return CodingElicitationReply::Cancel;
                        }
                        let _ = mgr_inner
                            .store
                            .update_coding_session_state(
                                id_inner.clone(),
                                CodingSessionStateUpdate {
                                    status: Some(CodingSessionStatus::NeedsAttention),
                                    pending_question: Some(Some(question.clone())),
                                    updated_at_ms: store::unix_timestamp_ms(),
                                    ..CodingSessionStateUpdate::default()
                                },
                            )
                            .await;
                        if handle_inner.closed.load(Ordering::SeqCst) {
                            return CodingElicitationReply::Cancel;
                        }
                        let (user_tx, user_rx) = oneshot::channel::<PendingElicitationReply>();
                        if let Ok(mut slot) = handle_inner.pending_elicitation.lock() {
                            let _ = slot.replace((question, user_tx));
                        }
                        mgr_inner.notify_state_changed();

                        let Ok((reply, ack_tx)) = user_rx.await else {
                            return CodingElicitationReply::Cancel;
                        };
                        if handle_inner.closed.load(Ordering::SeqCst) {
                            let _ = ack_tx.send(Err(anyhow!(
                                "coding session `{id_inner}` closed while delivering answer"
                            )));
                            return CodingElicitationReply::Cancel;
                        }
                        match mgr_inner
                            .store
                            .update_coding_session_state(
                                id_inner.clone(),
                                CodingSessionStateUpdate {
                                    status: Some(CodingSessionStatus::Running),
                                    pending_question: Some(None),
                                    updated_at_ms: store::unix_timestamp_ms(),
                                    ..CodingSessionStateUpdate::default()
                                },
                            )
                            .await
                        {
                            Ok(_) => {
                                mgr_inner.notify_state_changed();
                                let _ = ack_tx.send(Ok(()));
                                reply
                            }
                            Err(err) => {
                                let _ = ack_tx.send(Err(err));
                                CodingElicitationReply::Cancel
                            }
                        }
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

            // If shutdown/takeover/stop closed this handle while the turn was unwinding,
            // persist `Idle`/`Exited` on daemon shutdown, or only persist a newly
            // learned `conv_id` on takeover/stop without clobbering ownership.
            if handle.closed.load(Ordering::SeqCst) {
                let learned_conv_id = turn_result.as_ref().ok().and_then(|o| o.conv_id.clone());
                if handle.shutting_down.load(Ordering::SeqCst) {
                    let existing_conv = store::get_coding_session(&mgr.state_dir, &id)
                        .ok()
                        .flatten()
                        .and_then(|r| r.conv_id);
                    let effective_conv = learned_conv_id.or(existing_conv);
                    let next_status = if effective_conv.is_some() {
                        CodingSessionStatus::Idle
                    } else {
                        CodingSessionStatus::Exited
                    };
                    let _ = mgr
                        .store
                        .update_coding_session_state(
                            id,
                            CodingSessionStateUpdate {
                                conv_id: effective_conv.map(Some),
                                status: Some(next_status),
                                handback_requested: Some(false),
                                pending_question: Some(None),
                                updated_at_ms: store::unix_timestamp_ms(),
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;
                } else if let Some(cid) = learned_conv_id {
                    let _ = mgr
                        .store
                        .update_coding_session_state(
                            id,
                            CodingSessionStateUpdate {
                                conv_id: Some(Some(cid)),
                                updated_at_ms: store::unix_timestamp_ms(),
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;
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
                    let error_summary =
                        discovery::collapse_single_line(error_source, MAX_SUMMARY_CHARS);
                    let error_msg = if error_summary.is_empty() {
                        "coding session reported an error".to_string()
                    } else {
                        error_summary
                    };
                    tracing::warn!("coding session `{id}` reported error: {error_msg}");
                    let _ = mgr
                        .store
                        .update_coding_session_state(
                            id.clone(),
                            CodingSessionStateUpdate {
                                conv_id: output.conv_id.clone().map(Some),
                                title: output.title.clone(),
                                status: Some(CodingSessionStatus::Failed),
                                last_error: Some(Some(error_msg)),
                                pending_question: Some(None),
                                updated_at_ms: store::unix_timestamp_ms(),
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;
                    mgr.notify_state_changed();
                }
                Ok(output) => {
                    let summary =
                        discovery::collapse_single_line(&output.final_text, MAX_SUMMARY_CHARS);
                    let last_output_path = if !output.final_text.is_empty()
                        && validate_managed_session_id(&id).is_ok()
                    {
                        match write_coding_output_artifact(&mgr.state_dir, &id, &output.final_text)
                        {
                            Ok(path) => Some(Some(path)),
                            Err(err) => {
                                tracing::warn!(
                                    "coding session `{id}`: failed to write output artifact: {err:#}"
                                );
                                None
                            }
                        }
                    } else {
                        None
                    };
                    let _ = mgr
                        .store
                        .update_coding_session_state(
                            id.clone(),
                            CodingSessionStateUpdate {
                                conv_id: output.conv_id.clone().map(Some),
                                title: output.title.clone(),
                                status: Some(CodingSessionStatus::Idle),
                                last_summary: (!summary.is_empty()).then_some(summary.clone()),
                                last_error: Some(None),
                                pending_question: Some(None),
                                last_output_path,
                                updated_at_ms: store::unix_timestamp_ms(),
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;

                    if !summary.is_empty()
                        && let Some(slug) = project_slug
                    {
                        mgr.append_project_progress_note(&slug, &id, &summary);
                    }
                    mgr.notify_state_changed();
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    tracing::warn!("coding session `{id}` turn failed: {msg}");
                    let _ = mgr
                        .store
                        .update_coding_session_state(
                            id.clone(),
                            CodingSessionStateUpdate {
                                status: Some(CodingSessionStatus::Failed),
                                last_error: Some(Some(msg)),
                                pending_question: Some(None),
                                updated_at_ms: store::unix_timestamp_ms(),
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;
                    // Detach and close the dead driver so it neither leaks a
                    // `max_concurrent` slot nor poisons follow-up `coding send` retries.
                    mgr.detach_dead_handle(&id, &handle).await;
                    mgr.notify_state_changed();
                }
            }
        });
    }

    fn append_project_progress_note(&self, slug: &str, session_id: &str, summary: &str) {
        if !is_safe_project_slug(slug) {
            return;
        }
        let project_dir = self.state_dir.join("projects").join(slug);
        if !project_dir.is_dir() {
            return;
        }
        let target = project_dir.join("memory.md");
        let short_summary = discovery::collapse_single_line(summary, MAX_MEMORY_NOTE_CHARS);
        if short_summary.is_empty() {
            return;
        }
        let note = format!("[{session_id}] {short_summary}");
        if let Err(e) = memory::append_memory_target_section(
            &target,
            &[],
            self.project_memory_max_chars,
            &self.vault_root,
            Some("Coding Sessions"),
            &note,
            true,
        ) {
            tracing::debug!("skipped coding progress note for project `{slug}`: {e:#}");
        }
    }
}

/// Offline read result for `hey-computer coding output <id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodingOutputRead {
    pub id: String,
    pub status: String,
    pub last_output_path: String,
    pub text: String,
    pub truncated: bool,
}

/// Validate a managed coding session ID before using it in artifact filenames
/// or lookups (`^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$`, no path separators or leading `-`/`.`).
pub fn validate_managed_session_id(id: &str) -> Result<()> {
    let len = id.len();
    if !(1..=64).contains(&len) {
        bail!("invalid managed coding session id `{id}`: length must be between 1 and 64");
    }
    if !id.as_bytes()[0].is_ascii_alphanumeric()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        bail!("invalid managed coding session id `{id}`: must match ^[A-Za-z0-9][A-Za-z0-9_-]*$");
    }
    Ok(())
}

/// Atomically persist a coding session's clean final Markdown report (`0600`,
/// capped at `MAX_CODING_OUTPUT_BYTES`, refusing symlinks) under
/// `<state_dir>/artifacts/coding-<id>.md`.
pub fn write_coding_output_artifact(
    state_dir: &Path,
    id: &str,
    final_text: &str,
) -> Result<String> {
    validate_managed_session_id(id)?;
    let artifacts_dir = state_dir.join("artifacts");
    if let Ok(meta) = std::fs::symlink_metadata(&artifacts_dir) {
        if meta.file_type().is_symlink() {
            bail!(
                "refusing to write coding output into symlinked artifacts directory {}",
                artifacts_dir.display()
            );
        }
        if !meta.file_type().is_dir() {
            bail!(
                "artifacts path {} exists and is not a directory",
                artifacts_dir.display()
            );
        }
    } else {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&artifacts_dir)
            .with_context(|| format!("creating {}", artifacts_dir.display()))?;
    }
    std::fs::set_permissions(&artifacts_dir, std::fs::Permissions::from_mode(0o700))
        .with_context(|| format!("setting permissions on {}", artifacts_dir.display()))?;

    let canonical_artifacts = std::fs::canonicalize(&artifacts_dir)
        .with_context(|| format!("canonicalizing {}", artifacts_dir.display()))?;
    let target = canonical_artifacts.join(format!("coding-{id}.md"));
    if let Ok(meta) = std::fs::symlink_metadata(&target)
        && meta.file_type().is_symlink()
    {
        bail!(
            "refusing to write coding output through symlink {}",
            target.display()
        );
    }

    let content = if final_text.len() > MAX_CODING_OUTPUT_BYTES {
        let mut cut = MAX_CODING_OUTPUT_BYTES.saturating_sub(CODING_OUTPUT_TRUNCATION_FOOTER.len());
        while cut > 0 && !final_text.is_char_boundary(cut) {
            cut -= 1;
        }
        let mut out = String::with_capacity(cut + CODING_OUTPUT_TRUNCATION_FOOTER.len());
        out.push_str(&final_text[..cut]);
        out.push_str(CODING_OUTPUT_TRUNCATION_FOOTER);
        out
    } else {
        final_text.to_string()
    };

    memory::atomic_write_0600(&target, content.as_bytes())?;
    Ok(target.to_string_lossy().into_owned())
}

/// Offline reader for `hey-computer coding output <id>`, validating containment
/// inside `<state_dir>/artifacts/` and refusing symlinks or non-regular files.
pub fn read_coding_output_artifact(
    state_dir: &Path,
    id: &str,
    tail_lines: Option<usize>,
) -> Result<CodingOutputRead> {
    validate_managed_session_id(id)?;
    let rec = store::get_coding_session(state_dir, id)?
        .ok_or_else(|| anyhow!("coding session `{id}` not found"))?;

    let Some(raw_path) = rec.last_output_path.as_deref() else {
        match rec.status {
            CodingSessionStatus::Spawning
            | CodingSessionStatus::Running
            | CodingSessionStatus::HandingBack => {
                bail!(
                    "coding session `{id}` is still {} and has not produced a final output artifact yet",
                    rec.status.as_str()
                );
            }
            CodingSessionStatus::Failed => {
                if let Some(err) = rec.last_error.as_deref().filter(|s| !s.is_empty()) {
                    bail!("coding session `{id}` failed before producing output: {err}");
                }
                bail!("coding session `{id}` failed before producing output");
            }
            _ => {
                if !rec.last_summary.is_empty() {
                    bail!(
                        "coding session `{id}` ({}) has no saved output artifact (last_summary: {})",
                        rec.status.as_str(),
                        rec.last_summary
                    );
                }
                bail!(
                    "coding session `{id}` ({}) has no saved output artifact",
                    rec.status.as_str()
                );
            }
        }
    };

    let raw = Path::new(raw_path);
    if !raw.is_absolute() || raw.components().any(|c| matches!(c, Component::ParentDir)) {
        bail!(
            "refusing to read coding output outside artifacts directory: {}",
            raw.display()
        );
    }

    let artifacts_dir = state_dir.join("artifacts");
    let artifacts_meta = match std::fs::symlink_metadata(&artifacts_dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(missing_artifact_error(&rec));
        }
        Err(e) => {
            return Err(e).with_context(|| format!("inspecting {}", artifacts_dir.display()));
        }
    };
    if artifacts_meta.file_type().is_symlink() || !artifacts_meta.file_type().is_dir() {
        bail!(
            "refusing to read coding output from invalid artifacts directory {}",
            artifacts_dir.display()
        );
    }
    let canonical_artifacts = std::fs::canonicalize(&artifacts_dir)
        .with_context(|| format!("canonicalizing {}", artifacts_dir.display()))?;

    let parent = raw.parent().ok_or_else(|| {
        anyhow!(
            "refusing to read coding output outside artifacts directory: {}",
            raw.display()
        )
    })?;
    let file_name = raw.file_name().ok_or_else(|| {
        anyhow!(
            "refusing to read coding output with missing filename: {}",
            raw.display()
        )
    })?;
    let canonical_parent = match std::fs::canonicalize(parent) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!(
                "refusing to read coding output outside artifacts directory: {}",
                raw.display()
            );
        }
        Err(e) => return Err(e).with_context(|| format!("canonicalizing {}", parent.display())),
    };
    if canonical_parent != canonical_artifacts {
        bail!(
            "refusing to read coding output outside artifacts directory: {}",
            raw.display()
        );
    }

    let expected_path = canonical_artifacts.join(file_name);
    let meta = match std::fs::symlink_metadata(&expected_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(missing_artifact_error(&rec));
        }
        Err(e) => {
            return Err(e).with_context(|| format!("inspecting {}", expected_path.display()));
        }
    };
    if meta.file_type().is_symlink() {
        bail!(
            "refusing to read coding output through symlink {}",
            expected_path.display()
        );
    }
    if !meta.file_type().is_file() {
        bail!(
            "coding output path {} is not a regular file",
            expected_path.display()
        );
    }

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(&expected_path)
        .with_context(|| format!("opening {}", expected_path.display()))?;
    let opened_meta = file
        .metadata()
        .with_context(|| format!("stat {}", expected_path.display()))?;
    if !opened_meta.file_type().is_file() {
        bail!(
            "coding output path {} is not a regular file",
            expected_path.display()
        );
    }

    let canonical_target = std::fs::canonicalize(&expected_path)
        .with_context(|| format!("canonicalizing {}", expected_path.display()))?;
    if !canonical_target.starts_with(&canonical_artifacts) {
        bail!(
            "refusing to read coding output outside artifacts directory: {}",
            canonical_target.display()
        );
    }

    let max_read = (MAX_CODING_OUTPUT_BYTES + 1024) as u64;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(max_read + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("reading {}", canonical_target.display()))?;
    let mut truncated = bytes.len() as u64 > max_read;
    if truncated {
        bytes.truncate(max_read as usize);
    }
    let full_text = String::from_utf8(bytes)
        .with_context(|| format!("{} is not valid UTF-8", canonical_target.display()))?;
    if full_text.ends_with(CODING_OUTPUT_TRUNCATION_FOOTER) {
        truncated = true;
    }

    let text = match tail_lines {
        None => full_text,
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
                full_text
            }
        }
    };

    Ok(CodingOutputRead {
        id: rec.id,
        status: rec.status.as_str().to_string(),
        last_output_path: canonical_target.to_string_lossy().into_owned(),
        text,
        truncated,
    })
}

fn missing_artifact_error(rec: &CodingSessionRecord) -> anyhow::Error {
    if !rec.last_summary.is_empty() {
        anyhow!(
            "coding output artifact for `{}` is missing (likely age-pruned). Last summary preview: {}",
            rec.id,
            rec.last_summary
        )
    } else {
        anyhow!(
            "coding output artifact for `{}` is missing (likely age-pruned)",
            rec.id
        )
    }
}

fn match_option_label<'a>(item: &'a CodingQuestionItem, candidate: &str) -> Option<&'a str> {
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(exact) = item.options.iter().find(|opt| opt.label == trimmed) {
        return Some(exact.label.as_str());
    }
    item.options
        .iter()
        .find(|opt| opt.label.eq_ignore_ascii_case(trimmed))
        .map(|opt| opt.label.as_str())
}

fn find_question_by_alias<'a>(
    questions: &'a [CodingQuestionItem],
    raw_key: &str,
) -> Option<&'a CodingQuestionItem> {
    if let Some(q) = questions.iter().find(|q| q.key == raw_key) {
        return Some(q);
    }
    if let Ok(idx) = raw_key.parse::<usize>()
        && let Some(q) = questions.get(idx)
    {
        return Some(q);
    }
    questions.iter().find(|q| {
        q.header
            .as_deref()
            .is_some_and(|h| h.eq_ignore_ascii_case(raw_key))
            || q.question.eq_ignore_ascii_case(raw_key)
    })
}

fn apply_answer_for_question(
    out: &mut serde_json::Map<String, Value>,
    q: &CodingQuestionItem,
    val: Value,
) {
    if q.multi_select {
        match val {
            Value::String(s) => {
                if let Some(matched) = match_option_label(q, &s) {
                    out.insert(
                        q.key.clone(),
                        Value::Array(vec![Value::String(matched.to_string())]),
                    );
                } else if let Some(ck) = &q.custom_key {
                    out.insert(ck.clone(), Value::String(s));
                } else {
                    out.insert(q.key.clone(), Value::Array(vec![Value::String(s)]));
                }
            }
            Value::Array(arr) => {
                let mut selected = Vec::new();
                let mut custom_parts = Vec::new();
                for item in arr {
                    if let Value::String(s) = item {
                        if let Some(matched) = match_option_label(q, &s) {
                            selected.push(Value::String(matched.to_string()));
                        } else if q.custom_key.is_some() && !q.options.is_empty() {
                            custom_parts.push(s);
                        } else {
                            selected.push(Value::String(s));
                        }
                    } else {
                        selected.push(item);
                    }
                }
                if !selected.is_empty() {
                    out.insert(q.key.clone(), Value::Array(selected));
                }
                if !custom_parts.is_empty()
                    && let Some(ck) = &q.custom_key
                {
                    out.insert(ck.clone(), Value::String(custom_parts.join(", ")));
                }
            }
            other => {
                out.insert(q.key.clone(), other);
            }
        }
    } else if let Value::String(s) = val {
        if let Some(matched) = match_option_label(q, &s) {
            out.insert(q.key.clone(), Value::String(matched.to_string()));
        } else if !q.options.is_empty()
            && let Some(ck) = &q.custom_key
        {
            out.insert(ck.clone(), Value::String(s));
        } else {
            out.insert(q.key.clone(), Value::String(s));
        }
    } else {
        out.insert(q.key.clone(), val);
    }
}

fn build_elicitation_content(
    session_id: &str,
    question: &CodingPendingQuestion,
    answers: Option<Value>,
    text: Option<String>,
) -> Result<serde_json::Map<String, Value>> {
    if let Some(raw_answers) = answers {
        let Some(raw_map) = raw_answers.as_object() else {
            bail!("answers must be a JSON object mapping question keys to values");
        };
        let mut out = serde_json::Map::new();
        for (k, v) in raw_map {
            // Preserve explicit custom keys directly.
            if question
                .questions
                .iter()
                .any(|q| q.custom_key.as_deref() == Some(k.as_str()))
            {
                out.insert(k.clone(), v.clone());
                continue;
            }
            if let Some(q) = find_question_by_alias(&question.questions, k) {
                apply_answer_for_question(&mut out, q, v.clone());
            } else {
                out.insert(k.clone(), v.clone());
            }
        }
        return Ok(out);
    }

    let Some(raw_text) = text else {
        bail!(
            "accepting a pending question on `{session_id}` requires answer text or --answers-json (or use --decline / --cancel)"
        );
    };
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        bail!(
            "answer text for `{session_id}` must not be empty (or pass --answers-json, --decline, or --cancel)"
        );
    }

    match question.questions.as_slice() {
        [single] => {
            let mut out = serde_json::Map::new();
            if single.multi_select {
                if let Some(matched) = match_option_label(single, trimmed) {
                    out.insert(
                        single.key.clone(),
                        Value::Array(vec![Value::String(matched.to_string())]),
                    );
                } else {
                    let parts: Vec<&str> = trimmed
                        .split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .collect();
                    let matched_all: Option<Vec<Value>> = if parts.len() > 1 {
                        parts
                            .iter()
                            .map(|p| {
                                match_option_label(single, p).map(|m| Value::String(m.to_string()))
                            })
                            .collect()
                    } else {
                        None
                    };
                    if let Some(vals) = matched_all {
                        out.insert(single.key.clone(), Value::Array(vals));
                    } else if let Some(ck) = &single.custom_key {
                        out.insert(ck.clone(), Value::String(trimmed.to_string()));
                    } else {
                        out.insert(
                            single.key.clone(),
                            Value::Array(vec![Value::String(trimmed.to_string())]),
                        );
                    }
                }
            } else {
                apply_answer_for_question(&mut out, single, Value::String(trimmed.to_string()));
            }
            Ok(out)
        }
        [] => {
            if let Some(props) = question
                .requested_schema
                .as_ref()
                .and_then(|s| s.get("properties"))
                .and_then(Value::as_object)
                && props.len() == 1
                && let Some((only_key, _)) = props.iter().next()
            {
                let mut out = serde_json::Map::new();
                out.insert(only_key.clone(), Value::String(trimmed.to_string()));
                return Ok(out);
            }
            bail!(
                "coding session `{session_id}` requires structured --answers-json matching requested_schema"
            );
        }
        many => {
            let keys: Vec<&str> = many.iter().map(|q| q.key.as_str()).collect();
            bail!(
                "coding session `{session_id}` has {} pending questions ({}); pass --answers-json with an object keyed by them",
                many.len(),
                keys.join(", ")
            );
        }
    }
}

fn generate_coding_session_id() -> String {
    let ts = (store::unix_timestamp_ms().max(0) as u64) & 0xFFFF_FFFF;
    let seq = SESSION_SEQ.fetch_add(1, Ordering::Relaxed) & 0xFFFF;
    format!("cs-{ts:08x}{seq:04x}")
}

fn is_safe_project_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::History;
    use crate::store::Store;

    #[tokio::test]
    async fn detach_dead_handle_frees_slot_without_removing_replacement() {
        let dir = std::env::temp_dir().join(format!(
            "hey-computer-coding-detach-test-{}-{}",
            std::process::id(),
            store::unix_timestamp_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (store, _) = Store::open(&dir, &History::default()).unwrap();
        let mgr = Arc::new(CodingManager::new(
            store,
            CodingConfig::default(),
            dir.clone(),
            dir.clone(),
            6000,
            Policy::default(),
        ));

        let dead = Arc::new(ManagedSession {
            driver: AsyncMutex::new(None),
            cancel_tx: std::sync::Mutex::new(None),
            pending_elicitation: std::sync::Mutex::new(None),
            closed: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            parent_turn_id: None,
        });
        mgr.pool
            .lock()
            .unwrap()
            .live
            .insert("cs-dead".to_string(), Arc::clone(&dead));
        assert_eq!(mgr.pool.lock().unwrap().live.len(), 1);

        // Detaching a matching handle removes it and marks it closed.
        mgr.detach_dead_handle("cs-dead", &dead).await;
        assert!(mgr.pool.lock().unwrap().live.is_empty());
        assert!(dead.closed.load(Ordering::SeqCst));

        // Detaching an old handle does NOT disturb a freshly resumed replacement handle.
        let replacement = Arc::new(ManagedSession {
            driver: AsyncMutex::new(None),
            cancel_tx: std::sync::Mutex::new(None),
            pending_elicitation: std::sync::Mutex::new(None),
            closed: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            parent_turn_id: None,
        });
        mgr.pool
            .lock()
            .unwrap()
            .live
            .insert("cs-dead".to_string(), Arc::clone(&replacement));
        mgr.detach_dead_handle("cs-dead", &dead).await;
        assert_eq!(mgr.pool.lock().unwrap().live.len(), 1);
        assert!(!replacement.closed.load(Ordering::SeqCst));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn wait_sessions_wakes_on_state_transition_and_handles_timeout_and_missing() {
        let dir = std::env::temp_dir().join(format!(
            "hey-computer-coding-wait-test-{}-{}",
            std::process::id(),
            store::unix_timestamp_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (store, _) = Store::open(&dir, &History::default()).unwrap();
        let mgr = Arc::new(CodingManager::new(
            store.clone(),
            CodingConfig::default(),
            dir.clone(),
            dir.clone(),
            6000,
            Policy::default(),
        ));

        let now = store::unix_timestamp_ms();
        let rec = CodingSessionRecord {
            id: "cs-wait-1".to_string(),
            cli: "agy".to_string(),
            conv_id: Some("conv-1".to_string()),
            project_slug: None,
            cwd: dir.to_string_lossy().into_owned(),
            title: "Waiting test".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Running,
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
        store.upsert_coding_session(rec).await.unwrap();

        // Missing ID returns an error immediately.
        assert!(
            mgr.wait_sessions(&["cs-missing".to_string()], Some(Duration::from_secs(1)))
                .await
                .is_err()
        );

        // Short timeout returns timed_out = true while still Running.
        let (views, timed_out) = mgr
            .wait_sessions(&["cs-wait-1".to_string()], Some(Duration::from_millis(60)))
            .await
            .unwrap();
        assert!(timed_out);
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].record.status, CodingSessionStatus::Running);

        // Transitioning to Idle wakes waiter promptly via watch channel.
        let mgr_bg = Arc::clone(&mgr);
        let store_bg = store.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            store_bg
                .update_coding_session_state(
                    "cs-wait-1".to_string(),
                    CodingSessionStateUpdate {
                        status: Some(CodingSessionStatus::Idle),
                        last_summary: Some("Completed cleanly".to_string()),
                        updated_at_ms: store::unix_timestamp_ms(),
                        ..CodingSessionStateUpdate::default()
                    },
                )
                .await
                .unwrap();
            mgr_bg.notify_state_changed();
        });

        let (done_views, done_timed_out) = tokio::time::timeout(
            Duration::from_secs(2),
            mgr.wait_sessions(&["cs-wait-1".to_string()], None),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!done_timed_out);
        assert_eq!(done_views[0].record.status, CodingSessionStatus::Idle);
        assert_eq!(done_views[0].record.last_summary, "Completed cleanly");

        store.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stop_for_parent_turns_only_stops_orchestrator_owned_children() {
        let dir = std::env::temp_dir().join(format!(
            "hey-computer-coding-cascade-test-{}-{}",
            std::process::id(),
            store::unix_timestamp_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (store, _) = Store::open(&dir, &History::default()).unwrap();
        let mgr = Arc::new(CodingManager::new(
            store.clone(),
            CodingConfig::default(),
            dir.clone(),
            dir.clone(),
            6000,
            Policy::default(),
        ));

        let now = store::unix_timestamp_ms();
        let make_rec = |id: &str,
                        owner: CodingSessionOwner,
                        status: CodingSessionStatus,
                        parent_turn_id: Option<u64>| {
            CodingSessionRecord {
                id: id.to_string(),
                cli: "agy".to_string(),
                conv_id: None,
                project_slug: None,
                cwd: dir.to_string_lossy().into_owned(),
                title: id.to_string(),
                model: String::new(),
                owner,
                status,
                tmux_pane: None,
                tmux_window: None,
                handback_requested: false,
                created_at_ms: now,
                updated_at_ms: now,
                handed_off_at_ms: None,
                last_summary: String::new(),
                last_error: None,
                parent_turn_id,
                pending_question: None,
                last_output_path: None,
                target_host: String::new(),
                sandbox_id: None,
            }
        };

        store
            .upsert_coding_session(make_rec(
                "cs-child-orch",
                CodingSessionOwner::Orchestrator,
                CodingSessionStatus::Running,
                Some(22),
            ))
            .await
            .unwrap();
        store
            .upsert_coding_session(make_rec(
                "cs-child-persisted-only",
                CodingSessionOwner::Orchestrator,
                CodingSessionStatus::Idle,
                Some(22),
            ))
            .await
            .unwrap();
        store
            .upsert_coding_session(make_rec(
                "cs-child-user",
                CodingSessionOwner::User,
                CodingSessionStatus::HandedOff,
                Some(22),
            ))
            .await
            .unwrap();
        store
            .upsert_coding_session(make_rec(
                "cs-other-turn",
                CodingSessionOwner::Orchestrator,
                CodingSessionStatus::Running,
                Some(99),
            ))
            .await
            .unwrap();

        let mk_handle = |parent_turn_id: Option<u64>| {
            Arc::new(ManagedSession {
                driver: AsyncMutex::new(None),
                cancel_tx: std::sync::Mutex::new(None),
                pending_elicitation: std::sync::Mutex::new(None),
                closed: AtomicBool::new(false),
                shutting_down: AtomicBool::new(false),
                parent_turn_id,
            })
        };
        {
            let mut pool = mgr.pool.lock().unwrap();
            pool.live
                .insert("cs-child-orch".to_string(), mk_handle(Some(22)));
            pool.live
                .insert("cs-child-user".to_string(), mk_handle(Some(22)));
            pool.live
                .insert("cs-other-turn".to_string(), mk_handle(Some(99)));
        }

        let mut stopped = mgr.stop_for_parent_turns(&[22]).await;
        stopped.sort();
        assert_eq!(
            stopped,
            vec![
                "cs-child-orch".to_string(),
                "cs-child-persisted-only".to_string(),
            ]
        );

        assert_eq!(
            store::get_coding_session(&dir, "cs-child-orch")
                .unwrap()
                .unwrap()
                .status,
            CodingSessionStatus::Exited
        );
        assert_eq!(
            store::get_coding_session(&dir, "cs-child-persisted-only")
                .unwrap()
                .unwrap()
                .status,
            CodingSessionStatus::Exited
        );
        assert_eq!(
            store::get_coding_session(&dir, "cs-child-user")
                .unwrap()
                .unwrap()
                .status,
            CodingSessionStatus::HandedOff
        );
        assert_eq!(
            store::get_coding_session(&dir, "cs-other-turn")
                .unwrap()
                .unwrap()
                .status,
            CodingSessionStatus::Running
        );

        store.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn concurrent_start_session_enforces_max_concurrent_without_toctou_and_releases_on_error()
    {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "hey-computer-coding-toctou-test-{}-{}",
            std::process::id(),
            store::unix_timestamp_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (store, _) = Store::open(&dir, &History::default()).unwrap();

        // Slow-initializing mock agy script (sleeps 150ms during initialize) so
        // parallel start_session calls genuinely race across the spawn await point.
        let mock_slow = dir.join("mock-agy-slow-init.sh");
        std::fs::write(
            &mock_slow,
            r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      sleep 0.15
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"aaaa0000-1111-2222-3333-444455556666"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      pid=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      sleep 2
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$pid"
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
        )
        .unwrap();
        std::fs::set_permissions(&mock_slow, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mgr = Arc::new(CodingManager::new(
            store.clone(),
            CodingConfig {
                agy_bin: mock_slow.to_string_lossy().into_owned(),
                max_concurrent: 2,
                ..CodingConfig::default()
            },
            dir.clone(),
            dir.clone(),
            6000,
            Policy::default(),
        ));

        // Fire 5 concurrent starts when max_concurrent == 2: strictly 2 must succeed, 3 rejected!
        let mut futs = Vec::new();
        for i in 0..5 {
            let m = Arc::clone(&mgr);
            let cwd = dir.clone();
            futs.push(tokio::spawn(async move {
                m.start_session(StartCodingSessionParams {
                    cli: Some(CodingCli::Agy),
                    cwd,
                    prompt: format!("Task {i}"),
                    project_slug: None,
                    title: None,
                    model: None,
                    parent_turn_id: Some(50),
                })
                .await
            }));
        }
        let mut ok_count = 0;
        let mut limit_err_count = 0;
        for f in futs {
            match f.await.unwrap() {
                Ok(_) => ok_count += 1,
                Err(e) if e.to_string().contains("maximum concurrent") => limit_err_count += 1,
                Err(e) => panic!("unexpected start error: {e:#}"),
            }
        }
        assert_eq!(ok_count, 2, "exactly max_concurrent=2 sessions must start");
        assert_eq!(limit_err_count, 3, "3 excess sessions must be rejected");
        {
            let pool = mgr.pool.lock().unwrap();
            assert_eq!(pool.live.len(), 2);
            assert!(pool.starting.is_empty());
        }
        mgr.shutdown_all().await;

        // Failed spawn must release its reserved slot immediately via StartSlotGuard Drop.
        let mgr_fail = Arc::new(CodingManager::new(
            store.clone(),
            CodingConfig {
                agy_bin: dir
                    .join("does-not-exist-bin")
                    .to_string_lossy()
                    .into_owned(),
                max_concurrent: 1,
                ..CodingConfig::default()
            },
            dir.clone(),
            dir.clone(),
            6000,
            Policy::default(),
        ));
        assert!(
            mgr_fail
                .start_session(StartCodingSessionParams {
                    cli: Some(CodingCli::Agy),
                    cwd: dir.clone(),
                    prompt: "Fail spawn".to_string(),
                    project_slug: None,
                    title: None,
                    model: None,
                    parent_turn_id: None,
                })
                .await
                .is_err()
        );
        {
            let pool = mgr_fail.pool.lock().unwrap();
            assert!(pool.live.is_empty());
            assert!(pool.starting.is_empty());
        }

        store.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn takeover_and_handback_roll_back_state_on_error_and_unblock_waiters() {
        let dir = std::env::temp_dir().join(format!(
            "hey-computer-coding-rollback-test-{}-{}",
            std::process::id(),
            store::unix_timestamp_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (store, _) = Store::open(&dir, &History::default()).unwrap();

        let mgr = Arc::new(CodingManager::new(
            store.clone(),
            CodingConfig {
                agy_bin: dir
                    .join("missing-agy-binary")
                    .to_string_lossy()
                    .into_owned(),
                ..CodingConfig::default()
            },
            dir.clone(),
            dir.clone(),
            6000,
            Policy::default(),
        ));

        let now = store::unix_timestamp_ms();
        // 1. takeover() fails when conv_id is missing -> must roll back out of Transitioning!
        let rec_no_conv = CodingSessionRecord {
            id: "cs-takeover-noconv".to_string(),
            cli: "agy".to_string(),
            conv_id: None,
            project_slug: None,
            cwd: dir.to_string_lossy().into_owned(),
            title: "Takeover no conv".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Running,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: now,
            updated_at_ms: now,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: Some(12),
            pending_question: None,
            last_output_path: None,
            target_host: String::new(),
            sandbox_id: None,
        };
        store.upsert_coding_session(rec_no_conv).await.unwrap();
        assert!(mgr.takeover("cs-takeover-noconv").await.is_err());
        let after_t1 = store::get_coding_session(&dir, "cs-takeover-noconv")
            .unwrap()
            .unwrap();
        assert_eq!(after_t1.owner, CodingSessionOwner::Orchestrator);
        assert_eq!(after_t1.status, CodingSessionStatus::Failed);
        assert!(after_t1.last_error.is_some());

        // 2. takeover() fails inside open_takeover_window (rejected conv_id before touching tmux)
        //    -> rolls back out of Transitioning to Idle + Orchestrator!
        let rec_bad_launch = CodingSessionRecord {
            id: "cs-takeover-badlaunch".to_string(),
            cli: "agy".to_string(),
            conv_id: Some("invalid conv id!".to_string()),
            project_slug: None,
            cwd: dir.to_string_lossy().into_owned(),
            title: "Takeover bad launch".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Running,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: now,
            updated_at_ms: now,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: Some(12),
            pending_question: None,
            last_output_path: None,
            target_host: String::new(),
            sandbox_id: None,
        };
        store.upsert_coding_session(rec_bad_launch).await.unwrap();
        assert!(mgr.takeover("cs-takeover-badlaunch").await.is_err());
        let after_t2 = store::get_coding_session(&dir, "cs-takeover-badlaunch")
            .unwrap()
            .unwrap();
        assert_eq!(after_t2.owner, CodingSessionOwner::Orchestrator);
        assert_eq!(after_t2.status, CodingSessionStatus::Idle);
        assert!(after_t2.last_error.is_some());

        // 3. handback() fails when CodingDriver::spawn fails -> must NOT stay in Transitioning / HandingBack,
        //    and wait_sessions must return immediately instead of hanging forever!
        let rec_hb = CodingSessionRecord {
            id: "cs-handback-fail".to_string(),
            cli: "agy".to_string(),
            conv_id: Some("22222222-3333-4444-5555-666666666666".to_string()),
            project_slug: None,
            cwd: dir.to_string_lossy().into_owned(),
            title: "Handback spawn fail".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::User,
            status: CodingSessionStatus::HandedOff,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: now,
            updated_at_ms: now,
            handed_off_at_ms: Some(now),
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: Some(12),
            pending_question: None,
            last_output_path: None,
            target_host: String::new(),
            sandbox_id: None,
        };
        store.upsert_coding_session(rec_hb).await.unwrap();
        assert!(mgr.handback("cs-handback-fail", None).await.is_err());
        let after_hb = store::get_coding_session(&dir, "cs-handback-fail")
            .unwrap()
            .unwrap();
        assert_ne!(after_hb.owner, CodingSessionOwner::Transitioning);
        assert_ne!(after_hb.status, CodingSessionStatus::HandingBack);
        assert_eq!(after_hb.status, CodingSessionStatus::Failed);
        assert!(!after_hb.handback_requested);
        assert!(after_hb.last_error.is_some());

        // wait_sessions must return promptly (not hang on HandingBack).
        let (views, timed_out) = tokio::time::timeout(
            Duration::from_secs(1),
            mgr.wait_sessions(&["cs-handback-fail".to_string()], None),
        )
        .await
        .expect("wait_sessions must not hang after failed handback")
        .unwrap();
        assert!(!timed_out);
        assert_eq!(views[0].record.status, CodingSessionStatus::Failed);

        store.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn coding_turn_persists_clean_artifact_and_agy_soft_banner_preserves_prior_output() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "hey-computer-coding-artifact-test-{}-{}",
            std::process::id(),
            store::unix_timestamp_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (store, _) = Store::open(&dir, &History::default()).unwrap();

        // Mock agy:
        // - Turn 1 emits pre-tool narration, a tool_call, then a multi-line Markdown report.
        // - Turn 2 emits agy's synthetic soft network banner with stopReason=end_turn.
        let mock_agy = dir.join("mock-agy-artifact.sh");
        std::fs::write(
            &mock_agy,
            r###"#!/bin/sh
turn=0
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"bbbb0000-1111-2222-3333-444455556666"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      pid=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      turn=$((turn + 1))
      if [ "$turn" -eq 1 ]; then
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"bbbb0000-1111-2222-3333-444455556666","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Checking frontend files."}}}}\n'
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"bbbb0000-1111-2222-3333-444455556666","update":{"sessionUpdate":"tool_call","toolCallId":"tc-1","name":"read_file"}}}\n'
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"bbbb0000-1111-2222-3333-444455556666","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"## Final Report\\nLine one.\\nLine two."}}}}\n'
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$pid"
      else
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"bbbb0000-1111-2222-3333-444455556666","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"⚠ There was a network issue connecting to the server, please try again."}}}}\n'
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$pid"
      fi
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"###,
        )
        .unwrap();
        std::fs::set_permissions(&mock_agy, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mgr = Arc::new(CodingManager::new(
            store.clone(),
            CodingConfig {
                agy_bin: mock_agy.to_string_lossy().into_owned(),
                max_concurrent: 2,
                ..CodingConfig::default()
            },
            dir.clone(),
            dir.clone(),
            6000,
            Policy::default(),
        ));

        let started = mgr
            .start_session(StartCodingSessionParams {
                cli: Some(CodingCli::Agy),
                cwd: dir.clone(),
                prompt: "Inspect repo".to_string(),
                project_slug: None,
                title: Some("Artifact test".to_string()),
                model: None,
                parent_turn_id: None,
            })
            .await
            .unwrap();
        let sid = started.id.clone();

        let (views, timed_out) = mgr
            .wait_sessions(std::slice::from_ref(&sid), Some(Duration::from_secs(5)))
            .await
            .unwrap();
        assert!(!timed_out);
        assert_eq!(views[0].record.status, CodingSessionStatus::Idle);
        // Narration is stripped from last_summary and the artifact holds the clean final report.
        assert!(
            views[0].record.last_summary.starts_with("## Final Report"),
            "{}",
            views[0].record.last_summary
        );
        assert!(
            !views[0].record.last_summary.contains("Checking frontend"),
            "{}",
            views[0].record.last_summary
        );
        let artifact_path = views[0]
            .record
            .last_output_path
            .clone()
            .expect("artifact path populated");
        let mode = std::fs::metadata(&artifact_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let read_full = read_coding_output_artifact(&dir, &sid, None).unwrap();
        assert_eq!(read_full.text, "## Final Report\nLine one.\nLine two.");
        assert!(!read_full.truncated);
        let read_tail = read_coding_output_artifact(&dir, &sid, Some(2)).unwrap();
        assert_eq!(read_tail.text, "Line one.\nLine two.");
        assert!(read_tail.truncated);

        // Turn 2 emits agy's soft network banner -> status becomes Failed with last_error set,
        // while preserving Turn 1's clean last_summary and last_output_path!
        mgr.send_turn(&sid, "Follow-up during outage".to_string())
            .await
            .unwrap();
        let (views2, timed_out2) = mgr
            .wait_sessions(std::slice::from_ref(&sid), Some(Duration::from_secs(5)))
            .await
            .unwrap();
        assert!(!timed_out2);
        assert_eq!(views2[0].record.status, CodingSessionStatus::Failed);
        assert!(
            views2[0]
                .record
                .last_error
                .as_deref()
                .is_some_and(|e| e.contains("network issue connecting to the server")),
            "{:?}",
            views2[0].record.last_error
        );
        assert_eq!(views2[0].record.last_summary, views[0].record.last_summary);
        assert_eq!(
            views2[0].record.last_output_path.as_deref(),
            Some(artifact_path.as_str())
        );

        mgr.shutdown_all().await;
        store.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
