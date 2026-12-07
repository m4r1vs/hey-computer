//! Coding-CLI orchestration (`claude` and `agy`), unified session discovery,
//! and live tmux takeover / handback lifecycle.

pub mod discovery;
pub mod driver;
pub mod jump;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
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
    extract_takeover_tail_summary, is_agy_conversation_idle, is_agy_conversation_idle_in,
    list_tmux_panes, merge_managed_sessions, resolve_tmux_tmpdir,
    scan_live_orchestrated_driver_ids,
};
pub use driver::{
    AgyAcpDriver, ClaudeStreamDriver, ClaudeStreamEvent, CodingCli, CodingDriver,
    DriverSpawnConfig, DriverTurnOutput, build_agy_command, build_claude_command,
    format_claude_user_turn, parse_claude_stream_line,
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
    self, CodingSessionOwner, CodingSessionRecord, CodingSessionStateUpdate, CodingSessionStatus,
    Store,
};

static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

const MAX_SUMMARY_CHARS: usize = 600;
const MAX_MEMORY_NOTE_CHARS: usize = 220;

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_turn_id: Option<u64>,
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

struct ManagedSession {
    driver: AsyncMutex<Option<CodingDriver>>,
    cancel_tx: std::sync::Mutex<Option<oneshot::Sender<()>>>,
    closed: AtomicBool,
    shutting_down: AtomicBool,
    parent_turn_id: Option<u64>,
}

impl ManagedSession {
    fn new(driver: CodingDriver, parent_turn_id: Option<u64>) -> Self {
        Self {
            driver: AsyncMutex::new(Some(driver)),
            cancel_tx: std::sync::Mutex::new(None),
            closed: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            parent_turn_id,
        }
    }

    fn cancel_active_turn(&self) {
        if let Ok(mut slot) = self.cancel_tx.lock()
            && let Some(tx) = slot.take()
        {
            let _ = tx.send(());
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
    sessions: Arc<AsyncMutex<HashMap<String, Arc<ManagedSession>>>>,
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
            sessions: Arc::new(AsyncMutex::new(HashMap::new())),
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

        let active_count = self.sessions.lock().await.len();
        let max_concurrent = self.config.max_concurrent.max(1);
        if active_count >= max_concurrent {
            bail!(
                "maximum concurrent orchestrated coding sessions reached ({active_count}/{max_concurrent})"
            );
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

        rec.conv_id = driver.conv_id().map(ToOwned::to_owned);
        rec.status = CodingSessionStatus::Running;
        rec.updated_at_ms = store::unix_timestamp_ms();
        let handle = Arc::new(ManagedSession::new(driver, params.parent_turn_id));
        // Insert live driver handle before publishing `Running` in SQLite so
        // concurrent `status` / `send_turn` callers always observe `driver_attached`.
        self.sessions
            .lock()
            .await
            .insert(id.clone(), Arc::clone(&handle));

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
        let driver_attached = self.sessions.lock().await.contains_key(&rec.id);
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
        rec.updated_at_ms = store::unix_timestamp_ms();
        self.store
            .update_coding_session_state(
                rec.id.clone(),
                CodingSessionStateUpdate {
                    status: Some(CodingSessionStatus::Running),
                    last_error: Some(None),
                    updated_at_ms: rec.updated_at_ms,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await?;

        self.notify_state_changed();
        self.spawn_turn_task(rec.id.clone(), handle, prompt, rec.project_slug.clone());
        Ok(rec)
    }

    /// Return live + DB-persisted status JSON for one session (`Some(id)`) or
    /// all sessions (`None`).
    pub async fn status(&self, id: Option<&str>) -> Result<Value> {
        let live_meta: HashMap<String, Option<u64>> = {
            let map = self.sessions.lock().await;
            map.iter()
                .map(|(k, h)| (k.clone(), h.parent_turn_id))
                .collect()
        };
        if let Some(target_id) = id {
            let rec = store::get_coding_session(&self.state_dir, target_id)?
                .ok_or_else(|| anyhow!("coding session `{target_id}` not found"))?;
            let driver_attached = live_meta.contains_key(&rec.id);
            let parent_turn_id = live_meta.get(&rec.id).copied().flatten();
            let view = CodingSessionView {
                driver_attached,
                parent_turn_id,
                record: rec,
            };
            return Ok(serde_json::to_value(view)?);
        }

        let records = store::list_coding_sessions(&self.state_dir, None, true)?;
        let views: Vec<CodingSessionView> = records
            .into_iter()
            .map(|record| {
                let driver_attached = live_meta.contains_key(&record.id);
                let parent_turn_id = live_meta.get(&record.id).copied().flatten();
                CodingSessionView {
                    record,
                    driver_attached,
                    parent_turn_id,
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
            let live_meta: HashMap<String, Option<u64>> = {
                let map = self.sessions.lock().await;
                map.iter()
                    .map(|(k, h)| (k.clone(), h.parent_turn_id))
                    .collect()
            };
            let mut matched = Vec::with_capacity(ids.len());
            let mut missing = Vec::new();
            for id in ids {
                match store::get_coding_session(&self.state_dir, id)? {
                    Some(record) => {
                        let driver_attached = live_meta.contains_key(&record.id);
                        let parent_turn_id = live_meta.get(&record.id).copied().flatten();
                        matched.push(CodingSessionView {
                            record,
                            driver_attached,
                            parent_turn_id,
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

        // Re-read record so any conv_id learned during the turn is picked up.
        let latest = store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec);
        let conv_id = flushed_conv_id.or(latest.conv_id.clone()).ok_or_else(|| {
            anyhow!("coding session `{id}` has no CLI conversation ID yet; wait for initialization")
        })?;

        let hc_id = latest.id.clone();
        let cwd = latest.cwd.clone();
        let cfg = self.config.clone();
        let conv_for_spawn = conv_id.clone();
        let window = tokio::task::spawn_blocking(move || {
            jump::open_takeover_window(&hc_id, cli, &conv_for_spawn, &cwd, &cfg)
        })
        .await
        .context("joining takeover tmux spawn")??;

        let now_ms = store::unix_timestamp_ms();
        self.store
            .update_coding_session_state(
                latest.id.clone(),
                CodingSessionStateUpdate {
                    conv_id: Some(Some(conv_id)),
                    owner: Some(CodingSessionOwner::User),
                    status: Some(CodingSessionStatus::HandedOff),
                    tmux_pane: Some(Some(window.tmux_pane_id.clone())),
                    tmux_window: Some(Some(window.tmux_window_id.clone())),
                    handback_requested: Some(false),
                    handed_off_at_ms: Some(Some(now_ms)),
                    updated_at_ms: now_ms,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await?;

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
        let cli = CodingCli::parse(&rec.cli)
            .ok_or_else(|| anyhow!("unsupported coding CLI `{}`", rec.cli))?;
        let conv_id = rec
            .conv_id
            .clone()
            .ok_or_else(|| anyhow!("coding session `{id}` has no CLI conversation ID to resume"))?;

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

        // Close interactive TUI if still running in the recorded tmux pane.
        if let Some(pane) = rec.tmux_pane.clone() {
            tokio::task::spawn_blocking(move || jump::close_interactive_pane_cli(&pane, cli))
                .await
                .context("joining interactive pane close")??;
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
        let driver = CodingDriver::spawn(cli, spawn_cfg).await?;
        let handle = Arc::new(ManagedSession::new(driver, None));
        self.sessions
            .lock()
            .await
            .insert(rec.id.clone(), Arc::clone(&handle));

        let followup = followup_prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let next_status = if followup.is_some() {
            CodingSessionStatus::Running
        } else {
            CodingSessionStatus::Idle
        };
        let now_ms = store::unix_timestamp_ms();
        self.store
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
                    updated_at_ms: now_ms,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await?;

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
                    updated_at_ms: now_ms,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await?;

        self.notify_state_changed();
        Ok(store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec))
    }

    /// Cascade-stop live `Orchestrator`-owned coding sessions spawned by any of
    /// `turn_ids`. Never stops sessions owned by `User` or `Transitioning`.
    pub async fn stop_for_parent_turns(&self, turn_ids: &[u64]) -> Vec<String> {
        if turn_ids.is_empty() {
            return Vec::new();
        }
        let wanted: HashSet<u64> = turn_ids.iter().copied().collect();
        let candidates: Vec<(String, u64)> = {
            let map = self.sessions.lock().await;
            map.iter()
                .filter_map(|(id, handle)| {
                    handle
                        .parent_turn_id
                        .filter(|tid| wanted.contains(tid))
                        .map(|tid| (id.clone(), tid))
                })
                .collect()
        };

        let mut stopped = Vec::new();
        for (id, tid) in candidates {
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
            match self.stop(&id).await {
                Ok(_) => {
                    tracing::info!(
                        "cascade-stopped coding session `{id}` spawned by cancelled turn #{tid}"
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
            let mut map = self.sessions.lock().await;
            map.drain().collect()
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
        if let Some(existing) = self.sessions.lock().await.get(&rec.id).cloned() {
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
        let handle = Arc::new(ManagedSession::new(driver, None));
        self.sessions
            .lock()
            .await
            .insert(rec.id.clone(), Arc::clone(&handle));
        Ok(handle)
    }

    async fn detach_dead_handle(&self, id: &str, handle: &Arc<ManagedSession>) {
        let removed = {
            let mut map = self.sessions.lock().await;
            if map
                .get(id)
                .is_some_and(|existing| Arc::ptr_eq(existing, handle))
            {
                map.remove(id)
            } else {
                None
            }
        };
        if let Some(dead) = removed {
            dead.closed.store(true, Ordering::SeqCst);
            let mut guard = dead.driver.lock().await;
            if let Some(driver) = guard.take() {
                driver.close().await;
            }
        }
        self.notify_state_changed();
    }

    async fn close_live_driver(&self, id: &str) -> Option<String> {
        let handle = self.sessions.lock().await.remove(id)?;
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

            let turn_result = {
                let mut guard = handle.driver.lock().await;
                match guard.as_mut() {
                    Some(driver) => driver.send_turn(&prompt, Some(cancel_rx)).await,
                    None => Err(anyhow!("coding driver closed before turn started")),
                }
            };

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
                Ok(output) => {
                    let summary = discovery::collapse_single_line(&output.text, MAX_SUMMARY_CHARS);
                    let status = if output.is_error {
                        CodingSessionStatus::Failed
                    } else {
                        CodingSessionStatus::Idle
                    };
                    let last_error = if output.is_error {
                        Some(Some(summary.clone()))
                    } else {
                        Some(None)
                    };
                    let _ = mgr
                        .store
                        .update_coding_session_state(
                            id.clone(),
                            CodingSessionStateUpdate {
                                conv_id: output.conv_id.clone().map(Some),
                                title: output.title.clone(),
                                status: Some(status),
                                last_summary: (!summary.is_empty()).then_some(summary.clone()),
                                last_error,
                                updated_at_ms: store::unix_timestamp_ms(),
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;

                    if !output.is_error
                        && !summary.is_empty()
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
            closed: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            parent_turn_id: None,
        });
        mgr.sessions
            .lock()
            .await
            .insert("cs-dead".to_string(), Arc::clone(&dead));
        assert_eq!(mgr.sessions.lock().await.len(), 1);

        // Detaching a matching handle removes it and marks it closed.
        mgr.detach_dead_handle("cs-dead", &dead).await;
        assert!(mgr.sessions.lock().await.is_empty());
        assert!(dead.closed.load(Ordering::SeqCst));

        // Detaching an old handle does NOT disturb a freshly resumed replacement handle.
        let replacement = Arc::new(ManagedSession {
            driver: AsyncMutex::new(None),
            cancel_tx: std::sync::Mutex::new(None),
            closed: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            parent_turn_id: None,
        });
        mgr.sessions
            .lock()
            .await
            .insert("cs-dead".to_string(), Arc::clone(&replacement));
        mgr.detach_dead_handle("cs-dead", &dead).await;
        assert_eq!(mgr.sessions.lock().await.len(), 1);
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
        let make_rec = |id: &str, owner: CodingSessionOwner, status: CodingSessionStatus| {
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
            }
        };

        store
            .upsert_coding_session(make_rec(
                "cs-child-orch",
                CodingSessionOwner::Orchestrator,
                CodingSessionStatus::Running,
            ))
            .await
            .unwrap();
        store
            .upsert_coding_session(make_rec(
                "cs-child-user",
                CodingSessionOwner::User,
                CodingSessionStatus::HandedOff,
            ))
            .await
            .unwrap();
        store
            .upsert_coding_session(make_rec(
                "cs-other-turn",
                CodingSessionOwner::Orchestrator,
                CodingSessionStatus::Running,
            ))
            .await
            .unwrap();

        let mk_handle = |parent_turn_id: Option<u64>| {
            Arc::new(ManagedSession {
                driver: AsyncMutex::new(None),
                cancel_tx: std::sync::Mutex::new(None),
                closed: AtomicBool::new(false),
                shutting_down: AtomicBool::new(false),
                parent_turn_id,
            })
        };
        {
            let mut map = mgr.sessions.lock().await;
            map.insert("cs-child-orch".to_string(), mk_handle(Some(22)));
            map.insert("cs-child-user".to_string(), mk_handle(Some(22)));
            map.insert("cs-other-turn".to_string(), mk_handle(Some(99)));
        }

        let stopped = mgr.stop_for_parent_turns(&[22]).await;
        assert_eq!(stopped, vec!["cs-child-orch".to_string()]);

        assert_eq!(
            store::get_coding_session(&dir, "cs-child-orch")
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
}
