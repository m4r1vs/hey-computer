//! Coding-CLI orchestration (`claude` and `agy`), unified session discovery,
//! and live tmux takeover / handback lifecycle.

pub mod discovery;
pub mod driver;
pub mod jump;
pub mod pty;
pub mod sandbox;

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

use crate::coding::pty::PtySession;
use crate::coding::sandbox::{SandboxAcpTransport, SandboxBackend, SandboxHandle, SandboxSpec};
use crate::config::{CodingConfig, CodingTargetDefault, Config, CredentialScope};
use crate::memory;
use crate::policy::Policy;
use crate::protocol::{
    Actor, CodingTarget, NodeCodingEvent, NodeErrorCode, NodeExecAuth, NodeRpc, NodeRpcResult,
};
use crate::server::caller_auth::{CallerTokenGrant, CallerTokenRegistry};
use crate::server::nodes::NodeRegistry;
use crate::server::pty_ws::{
    BoxFuture as PtyBoxFuture, PtyAttachBackend, PtyAttachError, PtyReservation,
};
use crate::store::{
    self, AuditOutcome, CodingPendingQuestion, CodingQuestionItem, CodingSessionOwner,
    CodingSessionRecord, CodingSessionStateUpdate, CodingSessionStatus, Lane, NewAuditEvent, Store,
};

static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

const MAX_SUMMARY_CHARS: usize = 600;
const MAX_MEMORY_NOTE_CHARS: usize = 220;
const NODE_CHECK_REPO_TIMEOUT: Duration = Duration::from_secs(1);
const NODE_DISCOVER_TIMEOUT: Duration = Duration::from_millis(1500);
const NODE_CODING_RPC_TIMEOUT: Duration = Duration::from_secs(60);
const NODE_CODING_CONTROL_TIMEOUT: Duration = Duration::from_secs(30);
/// Maximum size in bytes of a persisted coding session final-report artifact.
pub const MAX_CODING_OUTPUT_BYTES: usize = 512 * 1024;
const CODING_OUTPUT_TRUNCATION_FOOTER: &str = "\n\n[truncated at 512 KiB]";

/// Execution backend associated with a persisted coding session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionBackend {
    Local,
    RemoteNode { device_id: String },
    Sandbox { sandbox_id: String },
}

/// Concrete target resolved by [`CodingManager::resolve_coding_target`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedCodingTarget {
    LocalDaemon,
    RemoteNode {
        device_id: String,
        host_name: String,
        resolved_cwd: Option<PathBuf>,
    },
    Sandbox,
}

/// Routing and authorization context for dual-mode coding session starts.
#[derive(Debug, Default, Clone)]
pub struct StartRoutingContext {
    pub target: Option<String>,
    pub repo: Option<String>,
    pub origin_device_id: Option<String>,
    pub auth: Option<NodeExecAuth>,
    pub project_repos: Vec<String>,
    /// When set (e.g. for `DeviceRole::HostNode` callers), restricts routing so
    /// the request may ONLY target `sandbox` or `local:<restrict_host_device_id>`.
    pub restrict_host_device_id: Option<String>,
}

/// Determine the [`SessionBackend`] for a persisted [`CodingSessionRecord`].
pub fn session_backend_for(rec: &CodingSessionRecord) -> SessionBackend {
    if rec.target_host == "sandbox" || rec.sandbox_id.is_some() {
        let sandbox_id = rec
            .sandbox_id
            .clone()
            .unwrap_or_else(|| format!("sb-{}", rec.id));
        return SessionBackend::Sandbox { sandbox_id };
    }
    if let Some(device_id) = CodingTarget::parse_local_device_id(&rec.target_host) {
        return SessionBackend::RemoteNode {
            device_id: device_id.to_string(),
        };
    }
    SessionBackend::Local
}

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

#[derive(Clone)]
struct LiveSandbox {
    spec: SandboxSpec,
    handle: SandboxHandle,
}

#[derive(Default)]
struct SessionPool {
    live: HashMap<String, Arc<ManagedSession>>,
    /// Sessions currently awaiting `CodingDriver::spawn`: maps session ID to
    /// `(parent_turn_id, cancelled_during_spawn)` so concurrency slots are
    /// reserved atomically and parent cancel-cascade catches in-flight spawns.
    starting: HashMap<String, (Option<u64>, Arc<AtomicBool>)>,
    /// Active server-side sandboxes keyed by managed `session_id`.
    sandboxes: HashMap<String, LiveSandbox>,
    /// In-flight sandbox starts reserving `[coding.sandbox].max_concurrent` slots.
    starting_sandboxes: HashSet<String>,
    /// Active interactive PTY attachments keyed by `session_id` -> `(attach_token, cancel_tx)`.
    /// Prevents concurrent/duplicate PTY attaches and allows `stop()`/`shutdown_all()` to
    /// immediately abort live PTY WebSockets and terminate PTY children.
    active_ptys: HashMap<String, (u64, watch::Sender<bool>)>,
    next_pty_token: u64,
}

/// RAII guard removing an active PTY entry from `SessionPool::active_ptys` on drop
/// (checking `attach_token` to avoid ABA races on rapid re-attach).
struct ActivePtyGuard {
    pool: Arc<std::sync::Mutex<SessionPool>>,
    session_id: String,
    attach_token: u64,
}

impl Drop for ActivePtyGuard {
    fn drop(&mut self) {
        if let Ok(mut pool) = self.pool.lock()
            && pool
                .active_ptys
                .get(&self.session_id)
                .is_some_and(|(tok, _)| *tok == self.attach_token)
        {
            pool.active_ptys.remove(&self.session_id);
        }
    }
}

/// RAII concurrency-slot reservation held across `CodingDriver::spawn`.
/// Automatically releases the reserved slot on any error, cancellation, or panic.
struct StartSlotGuard {
    pool: Arc<std::sync::Mutex<SessionPool>>,
    id: String,
    is_sandbox: bool,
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
            pool.starting_sandboxes.remove(&self.id);
            pool.live.insert(self.id.clone(), handle);
        }
        self.armed = false;
    }

    fn commit_remote(mut self) {
        if let Ok(mut pool) = self.pool.lock() {
            pool.starting.remove(&self.id);
            pool.starting_sandboxes.remove(&self.id);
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
            if self.is_sandbox {
                pool.starting_sandboxes.remove(&self.id);
            }
        }
    }
}

/// Daemon-hosted async manager for parallel orchestrated `agy` and `claude`
/// coding sessions backed by [`Store`] (`history.db`), supporting local daemon,
/// connected Host Node (`local:<device_id>`), and server sandbox (`sandbox`)
/// execution backends.
pub struct CodingManager {
    store: Store,
    config: CodingConfig,
    deny_policy: Policy,
    state_dir: PathBuf,
    vault_root: PathBuf,
    project_memory_max_chars: usize,
    pool: Arc<std::sync::Mutex<SessionPool>>,
    state_tx: watch::Sender<u64>,
    nodes: Option<Arc<NodeRegistry>>,
    sandbox: Option<Arc<dyn SandboxBackend>>,
    caller_tokens: Option<Arc<CallerTokenRegistry>>,
    server_mode: bool,
    is_shutting_down: AtomicBool,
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
            nodes: None,
            sandbox: None,
            caller_tokens: None,
            server_mode: false,
            is_shutting_down: AtomicBool::new(false),
        }
    }

    /// Attach the server-side [`NodeRegistry`] for `local:<host>` routing and unified discovery.
    pub fn with_nodes(mut self, nodes: Arc<NodeRegistry>) -> Self {
        self.nodes = Some(nodes);
        self
    }

    /// Attach a [`SandboxBackend`] and [`CallerTokenRegistry`] for `sandbox` coding sessions.
    pub fn with_sandbox(
        mut self,
        sandbox: Arc<dyn SandboxBackend>,
        caller_tokens: Arc<CallerTokenRegistry>,
    ) -> Self {
        self.sandbox = Some(sandbox);
        self.caller_tokens = Some(caller_tokens);
        self
    }

    /// Mark whether the daemon is operating in centralized server mode.
    pub fn with_server_mode(mut self, enabled: bool) -> Self {
        self.server_mode = enabled;
        self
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

    /// Resolve the concrete execution target (`LocalDaemon`, `RemoteNode`, or
    /// `Sandbox`) according to the dual-mode smart routing matrix:
    /// - Explicit `sandbox` -> requires enabled sandbox backend (loud error otherwise).
    /// - Explicit `local:<host>` -> requires online `coding`-capable node (loud error otherwise).
    /// - Explicit `local` -> origin host node when present, else local daemon.
    /// - `auto` -> probes origin node then active unlocked `coding` desktop via
    ///   `NodeRpc::CodingCheckRepo` (1s timeout) when `prefer_local_when_repo_exists`
    ///   is enabled, falling back to `Sandbox` when enabled, or `LocalDaemon` in
    ///   legacy single-host mode.
    pub async fn resolve_coding_target(
        &self,
        requested: Option<&str>,
        origin_device_id: Option<&str>,
        cwd: Option<&Path>,
        repo: Option<&str>,
    ) -> Result<ResolvedCodingTarget> {
        self.resolve_coding_target_scoped(requested, origin_device_id, cwd, repo, None)
            .await
    }

    async fn resolve_coding_target_scoped(
        &self,
        requested: Option<&str>,
        origin_device_id: Option<&str>,
        cwd: Option<&Path>,
        repo: Option<&str>,
        restrict_host_device_id: Option<&str>,
    ) -> Result<ResolvedCodingTarget> {
        let target = match requested.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => CodingTarget::parse(raw)?,
            None => match self.config.routing.default_target {
                CodingTargetDefault::Auto => CodingTarget::Auto,
                CodingTargetDefault::Sandbox => CodingTarget::Sandbox,
            },
        };

        match target {
            CodingTarget::Sandbox => {
                if !self.config.sandbox.enabled || self.sandbox.is_none() {
                    bail!("sandbox coding target is disabled ([coding.sandbox].enabled = false)");
                }
                Ok(ResolvedCodingTarget::Sandbox)
            }
            CodingTarget::Local(host) if !host.is_empty() => {
                let nodes = self.nodes.as_ref().ok_or_else(|| {
                    anyhow!("host node registry unavailable; cannot target `local:{host}`")
                })?;
                let info = nodes
                    .resolve_host(&host)
                    .map_err(|_| anyhow!("host node `{host}` is offline or unknown"))?;
                if let Some(allowed_dev) = restrict_host_device_id
                    && info.device_id != allowed_dev
                {
                    bail!(
                        "host node `{allowed_dev}` is not permitted to target different host `{}`",
                        info.name
                    );
                }
                if !info.capabilities.coding {
                    bail!(
                        "host node `{}` does not advertise the `coding` capability",
                        info.name
                    );
                }
                Ok(ResolvedCodingTarget::RemoteNode {
                    device_id: info.device_id,
                    host_name: info.name,
                    resolved_cwd: cwd.map(Path::to_path_buf),
                })
            }
            CodingTarget::Local(_) => {
                if let Some(dev_id) = origin_device_id
                    && let Some(nodes) = self.nodes.as_ref()
                {
                    if let Some(allowed_dev) = restrict_host_device_id
                        && dev_id != allowed_dev
                    {
                        bail!(
                            "host node `{allowed_dev}` is not permitted to target different host `{dev_id}`"
                        );
                    }
                    let info = nodes
                        .resolve_host(dev_id)
                        .map_err(|_| anyhow!("origin host node `{dev_id}` is offline"))?;
                    if !info.capabilities.coding {
                        bail!(
                            "origin host node `{}` does not advertise the `coding` capability",
                            info.name
                        );
                    }
                    return Ok(ResolvedCodingTarget::RemoteNode {
                        device_id: info.device_id,
                        host_name: info.name,
                        resolved_cwd: cwd.map(Path::to_path_buf),
                    });
                }
                if let Some(allowed_dev) = restrict_host_device_id {
                    bail!(
                        "host node `{allowed_dev}` may only target `sandbox` or `local:{allowed_dev}`"
                    );
                }
                Ok(ResolvedCodingTarget::LocalDaemon)
            }
            CodingTarget::Auto => {
                if self.config.routing.prefer_local_when_repo_exists
                    && let Some(nodes) = self.nodes.as_ref()
                {
                    let mut candidates = Vec::new();
                    if let Some(dev_id) = origin_device_id
                        && restrict_host_device_id.is_none_or(|allowed| allowed == dev_id)
                        && let Ok(info) = nodes.resolve_host(dev_id)
                        && info.capabilities.coding
                    {
                        candidates.push(info);
                    }
                    if restrict_host_device_id.is_none()
                        && let Some(desktop) =
                            nodes.active_unlocked_coding_desktop(origin_device_id)
                        && !candidates.iter().any(|c| c.device_id == desktop.device_id)
                    {
                        candidates.push(desktop);
                    }

                    let check_path = cwd
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(|p| p.to_string_lossy().into_owned());
                    let check_slug = repo
                        .map(str::trim)
                        .filter(|r| !r.is_empty() && !r.contains("://") && !r.contains(':'))
                        .map(ToOwned::to_owned);

                    if check_path.is_some() || check_slug.is_some() {
                        for host in candidates {
                            let res = nodes
                                .call_rpc(
                                    &host.device_id,
                                    NodeRpc::CodingCheckRepo {
                                        path: check_path.clone(),
                                        repo_slug: check_slug.clone(),
                                    },
                                    None,
                                    NODE_CHECK_REPO_TIMEOUT,
                                )
                                .await;
                            if let Ok(NodeRpcResult::CodingRepoCheck {
                                exists: true,
                                resolved_cwd,
                            }) = res
                            {
                                return Ok(ResolvedCodingTarget::RemoteNode {
                                    device_id: host.device_id,
                                    host_name: host.name,
                                    resolved_cwd: resolved_cwd
                                        .map(PathBuf::from)
                                        .or_else(|| cwd.map(Path::to_path_buf)),
                                });
                            }
                        }
                    }
                }

                if self.config.sandbox.enabled && self.sandbox.is_some() {
                    return Ok(ResolvedCodingTarget::Sandbox);
                }

                if restrict_host_device_id.is_none() && repo.is_none() && cwd.is_some() {
                    return Ok(ResolvedCodingTarget::LocalDaemon);
                }

                bail!(
                    "could not route coding session: no online coding-capable host node matched and server sandbox is disabled"
                )
            }
        }
    }

    /// Spawn a new orchestrated coding session using legacy local parameters.
    pub async fn start_session(
        self: &Arc<Self>,
        params: StartCodingSessionParams,
    ) -> Result<CodingSessionRecord> {
        self.start_session_with_routing(params, StartRoutingContext::default())
            .await
    }

    /// Spawn a new orchestrated coding session with dual-mode target routing
    /// (`local`, `local:<host>`, `sandbox`, or `auto`).
    pub async fn start_session_with_routing(
        self: &Arc<Self>,
        params: StartCodingSessionParams,
        routing: StartRoutingContext,
    ) -> Result<CodingSessionRecord> {
        let prompt = params.prompt.trim().to_string();
        if prompt.is_empty() {
            bail!("coding session prompt must not be empty");
        }

        let cli = params.cli.unwrap_or_else(|| {
            CodingCli::parse(&self.config.default_cli).unwrap_or(CodingCli::Agy)
        });
        let raw_cwd = (!params.cwd.as_os_str().is_empty()).then_some(params.cwd.as_path());
        let repo_arg = routing
            .repo
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let resolved = self
            .resolve_coding_target_scoped(
                routing.target.as_deref(),
                routing.origin_device_id.as_deref(),
                raw_cwd,
                repo_arg,
                routing.restrict_host_device_id.as_deref(),
            )
            .await?;

        match resolved {
            ResolvedCodingTarget::LocalDaemon => {
                self.start_local_daemon_session(params, cli, prompt).await
            }
            ResolvedCodingTarget::RemoteNode {
                device_id,
                resolved_cwd,
                ..
            } => {
                self.start_remote_node_session(
                    params,
                    cli,
                    prompt,
                    device_id,
                    resolved_cwd,
                    routing.auth,
                )
                .await
            }
            ResolvedCodingTarget::Sandbox => {
                self.start_sandbox_session(params, cli, prompt, repo_arg, &routing.project_repos)
                    .await
            }
        }
    }

    async fn start_local_daemon_session(
        self: &Arc<Self>,
        params: StartCodingSessionParams,
        cli: CodingCli,
        prompt: String,
    ) -> Result<CodingSessionRecord> {
        let cwd = if params.cwd.as_os_str().is_empty() {
            dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
        } else {
            params.cwd.clone()
        };
        if !cwd.is_dir() {
            bail!("coding session cwd does not exist: {}", cwd.display());
        }

        let model = self.effective_model(cli, params.model.as_deref());
        let id = generate_coding_session_id();
        let slot_guard = self.reserve_start_slot(&id, params.parent_turn_id, false)?;

        let now_ms = store::unix_timestamp_ms();
        let title = effective_title(params.title.as_deref(), &prompt);
        let mut rec = new_coding_record(
            id.clone(),
            cli,
            params.project_slug.as_deref(),
            cwd.to_string_lossy().into_owned(),
            title,
            model.clone().unwrap_or_default(),
            params.parent_turn_id,
            "local".to_string(),
            None,
            now_ms,
        );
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
                self.mark_start_failed(&id, &err).await;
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

    async fn start_remote_node_session(
        self: &Arc<Self>,
        params: StartCodingSessionParams,
        cli: CodingCli,
        prompt: String,
        device_id: String,
        resolved_cwd: Option<PathBuf>,
        auth: Option<NodeExecAuth>,
    ) -> Result<CodingSessionRecord> {
        let auth = self
            .require_human_node_auth(auth, "node.coding_start", Some(&device_id))
            .await?;
        let nodes = self
            .nodes
            .as_ref()
            .ok_or_else(|| anyhow!("host node registry unavailable"))?;
        let cwd = resolved_cwd
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| (!params.cwd.as_os_str().is_empty()).then_some(params.cwd.clone()))
            .ok_or_else(|| {
                anyhow!("remote host coding session requires a working directory (`--cwd`)")
            })?;
        let cwd_str = cwd.to_string_lossy().into_owned();
        let model = self.effective_model(cli, params.model.as_deref());
        let id = generate_coding_session_id();
        let slot_guard = self.reserve_start_slot(&id, params.parent_turn_id, false)?;

        let now_ms = store::unix_timestamp_ms();
        let title = effective_title(params.title.as_deref(), &prompt);
        let target_host = CodingTarget::format_local_device(&device_id);
        let mut rec = new_coding_record(
            id.clone(),
            cli,
            params.project_slug.as_deref(),
            cwd_str.clone(),
            title.clone(),
            model.clone().unwrap_or_default(),
            params.parent_turn_id,
            target_host,
            None,
            now_ms,
        );
        self.store.upsert_coding_session(rec.clone()).await?;

        let rpc = NodeRpc::CodingStart {
            session_id: id.clone(),
            cli: cli.as_str().to_string(),
            cwd: cwd_str,
            prompt,
            project_slug: rec.project_slug.clone(),
            title: Some(title),
            model,
            resume_conv_id: None,
            auth: auth.clone(),
        };

        let rpc_res = nodes
            .call_rpc(&device_id, rpc, Some(&auth), NODE_CODING_RPC_TIMEOUT)
            .await;

        let (conv_id, started_title) = match rpc_res {
            Ok(NodeRpcResult::CodingStarted { conv_id, title }) => (conv_id, title),
            Ok(NodeRpcResult::Error { code, message }) => {
                let err =
                    anyhow!("host node `{device_id}` rejected coding start ({code:?}): {message}");
                self.mark_start_failed(&id, &err).await;
                return Err(err);
            }
            Ok(other) => {
                let err = anyhow!("unexpected node reply for coding start: {other:?}");
                self.mark_start_failed(&id, &err).await;
                return Err(err);
            }
            Err(code) => {
                let err = anyhow!("host node `{device_id}` coding start failed: {code:?}");
                self.mark_start_failed(&id, &err).await;
                return Err(err);
            }
        };

        if slot_guard.is_cancelled() {
            let _ = nodes
                .call_rpc(
                    &device_id,
                    NodeRpc::CodingStop {
                        session_id: id.clone(),
                        auth: auth.clone(),
                    },
                    Some(&auth),
                    NODE_CODING_CONTROL_TIMEOUT,
                )
                .await;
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
            bail!("parent turn was cancelled while starting remote coding session `{id}`");
        }

        slot_guard.commit_remote();

        // Only advance `Spawning -> Running` if an async `TurnCompleted` /
        // `NeedsAttention` / `TurnFailed` event has not already moved the row.
        let latest = store::get_coding_session(&self.state_dir, &id)?.unwrap_or(rec.clone());
        let next_status = (latest.status == CodingSessionStatus::Spawning)
            .then_some(CodingSessionStatus::Running);
        let merged_conv_id = latest.conv_id.or(conv_id);
        let now_ms = store::unix_timestamp_ms();
        self.store
            .update_coding_session_state(
                id.clone(),
                CodingSessionStateUpdate {
                    conv_id: Some(merged_conv_id.clone()),
                    title: started_title.filter(|t| !t.trim().is_empty()),
                    status: next_status,
                    updated_at_ms: now_ms,
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await?;

        self.notify_state_changed();
        rec = store::get_coding_session(&self.state_dir, &id)?.unwrap_or(rec);
        Ok(rec)
    }

    async fn start_sandbox_session(
        self: &Arc<Self>,
        params: StartCodingSessionParams,
        cli: CodingCli,
        prompt: String,
        repo_arg: Option<&str>,
        project_repos: &[String],
    ) -> Result<CodingSessionRecord> {
        if !self.config.sandbox.enabled {
            bail!("sandbox coding target is disabled ([coding.sandbox].enabled = false)");
        }
        let sandbox = self
            .sandbox
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox backend is not configured"))?;
        let caller_tokens = self
            .caller_tokens
            .as_ref()
            .ok_or_else(|| anyhow!("caller token registry is not configured"))?;

        let (repo_url, branch, credential_scope) =
            self.resolve_sandbox_repo(repo_arg, params.project_slug.as_deref(), project_repos)?;
        let claude_oauth_token = self.load_sandbox_claude_oauth_token(cli)?;
        let model = self.effective_model(cli, params.model.as_deref());
        let id = generate_coding_session_id();
        let sandbox_id = format!("sb-{id}");
        sandbox::validate_sandbox_id(&sandbox_id)?;

        let slot_guard = self.reserve_start_slot(&id, params.parent_turn_id, true)?;

        let now_ms = store::unix_timestamp_ms();
        let title = effective_title(params.title.as_deref(), &prompt);
        let mut rec = new_coding_record(
            id.clone(),
            cli,
            params.project_slug.as_deref(),
            "/workspace".to_string(),
            title,
            model.clone().unwrap_or_default(),
            params.parent_turn_id,
            "sandbox".to_string(),
            Some(sandbox_id.clone()),
            now_ms,
        );
        self.store.upsert_coding_session(rec.clone()).await?;

        let ttl_ms = (self.config.sandbox.idle_ttl_secs as i64).saturating_mul(1000);
        let caller_token = caller_tokens.issue(CallerTokenGrant {
            session_id: id.clone(),
            sandbox_id: sandbox_id.clone(),
            project_slug: rec.project_slug.clone(),
            cwd: PathBuf::from("/workspace"),
            expires_at_ms: now_ms.saturating_add(ttl_ms),
        });

        let mut spec = SandboxSpec {
            sandbox_id: sandbox_id.clone(),
            session_id: id.clone(),
            cli,
            repo_url,
            branch,
            credential_scope,
            project_slug: rec.project_slug.clone(),
            model: model.clone(),
            caller_token,
            claude_oauth_token,
            resume_conv_id: None,
        };

        let sb_handle = match sandbox.prepare_worktree(&spec).await {
            Ok(h) => h,
            Err(err) => {
                caller_tokens.revoke_for_session(&id);
                caller_tokens.revoke_for_sandbox(&sandbox_id);
                let _ = sandbox.teardown(&sandbox_id).await;
                self.mark_start_failed(&id, &err).await;
                return Err(err);
            }
        };

        let acp_transport = match sandbox.open_acp(&spec, &sb_handle).await {
            Ok(t) => t,
            Err(err) => {
                caller_tokens.revoke_for_session(&id);
                caller_tokens.revoke_for_sandbox(&sandbox_id);
                let _ = sandbox.teardown(&sandbox_id).await;
                self.mark_start_failed(&id, &err).await;
                return Err(err);
            }
        };

        let spawn_cfg = DriverSpawnConfig {
            session_id: id.clone(),
            cwd: sb_handle.worktree_path.clone(),
            model: model.clone(),
            resume_conv_id: None,
            coding_config: self.config.clone(),
            deny_policy: self.deny_policy.with_mandatory_node_exec_deny(),
        };

        let driver_res = match acp_transport {
            SandboxAcpTransport::LocalPlan(plan) => {
                CodingDriver::spawn_from_plan(cli, &plan, spawn_cfg).await
            }
            SandboxAcpTransport::RunnerStreams {
                stdin,
                stdout,
                cancel,
            } => CodingDriver::spawn_from_streams(cli, stdin, stdout, cancel, spawn_cfg).await,
        };
        let driver = match driver_res {
            Ok(d) => d,
            Err(err) => {
                caller_tokens.revoke_for_session(&id);
                caller_tokens.revoke_for_sandbox(&sandbox_id);
                let _ = sandbox.teardown(&sandbox_id).await;
                self.mark_start_failed(&id, &err).await;
                return Err(err);
            }
        };

        if slot_guard.is_cancelled() {
            let conv_id = driver.conv_id().map(ToOwned::to_owned);
            driver.close().await;
            caller_tokens.revoke_for_session(&id);
            caller_tokens.revoke_for_sandbox(&sandbox_id);
            let _ = sandbox.teardown(&sandbox_id).await;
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
            bail!("parent turn was cancelled while starting sandbox coding session `{id}`");
        }

        rec.conv_id = driver.conv_id().map(ToOwned::to_owned);
        rec.status = CodingSessionStatus::Running;
        rec.updated_at_ms = store::unix_timestamp_ms();
        // Do not retain ephemeral OAuth tokens in long-lived pool state; subsequent
        // handback / PTY / driver-resume calls re-read `claude_oauth_token_file` fresh.
        spec.claude_oauth_token = None;
        let handle = Arc::new(ManagedSession::new(driver, params.parent_turn_id));
        {
            let mut pool = self
                .pool
                .lock()
                .expect("coding session pool mutex is never poisoned");
            pool.sandboxes.insert(
                id.clone(),
                LiveSandbox {
                    spec,
                    handle: sb_handle,
                },
            );
        }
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
            self.cleanup_sandbox_resources(&id, Some(&sandbox_id)).await;
            self.notify_state_changed();
            return Err(err);
        }

        self.notify_state_changed();
        self.spawn_turn_task(id, handle, prompt, rec.project_slug.clone());
        Ok(rec)
    }

    fn load_sandbox_claude_oauth_token(&self, cli: CodingCli) -> Result<Option<String>> {
        if cli != CodingCli::Claude {
            return Ok(None);
        }
        let Some(ref path) = self.config.sandbox.claude_oauth_token_file else {
            return Ok(None);
        };
        sandbox::read_claude_oauth_token_file(path).map(Some)
    }

    fn resolve_sandbox_repo(
        &self,
        repo_arg: Option<&str>,
        project_slug: Option<&str>,
        project_repos: &[String],
    ) -> Result<(String, Option<String>, CredentialScope)> {
        let sb = &self.config.sandbox;

        // 1. Declarative `[coding.sandbox.repos.<slug>]`
        if let Some(key) = repo_arg
            && let Some(entry) = sb.repos.get(key)
        {
            let _ = sandbox::validate_repo_url(
                &entry.url,
                &sb.allowed_repo_hosts,
                &sb.vpn_gitlab_host,
            )?;
            return Ok((
                entry.url.clone(),
                entry.default_branch.clone(),
                entry.credential_scope,
            ));
        }
        if let Some(slug) = project_slug
            && let Some(entry) = sb.repos.get(slug)
        {
            let _ = sandbox::validate_repo_url(
                &entry.url,
                &sb.allowed_repo_hosts,
                &sb.vpn_gitlab_host,
            )?;
            return Ok((
                entry.url.clone(),
                entry.default_branch.clone(),
                entry.credential_scope,
            ));
        }

        // 2. Project metadata (`repos:` frontmatter)
        for raw in project_repos {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(entry) = sb.repos.get(trimmed) {
                let _ = sandbox::validate_repo_url(
                    &entry.url,
                    &sb.allowed_repo_hosts,
                    &sb.vpn_gitlab_host,
                )?;
                return Ok((
                    entry.url.clone(),
                    entry.default_branch.clone(),
                    entry.credential_scope,
                ));
            }
            if let Ok((_host, scope)) =
                sandbox::validate_repo_url(trimmed, &sb.allowed_repo_hosts, &sb.vpn_gitlab_host)
            {
                return Ok((trimmed.to_string(), None, scope));
            }
        }

        // 3. Explicit allowlisted `--repo` URL via `sandbox::validate_repo_url`
        if let Some(raw) = repo_arg {
            let (_host, scope) =
                sandbox::validate_repo_url(raw, &sb.allowed_repo_hosts, &sb.vpn_gitlab_host)?;
            return Ok((raw.to_string(), None, scope));
        }

        bail!(
            "sandbox coding session requires a configured [coding.sandbox.repos.<slug>] entry, \
             project repo metadata, or an allowlisted --repo URL"
        )
    }

    fn effective_model(&self, cli: CodingCli, requested: Option<&str>) -> Option<String> {
        requested
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                if cli == CodingCli::Agy {
                    self.config.agy_model.clone()
                } else {
                    None
                }
            })
    }

    fn reserve_start_slot(
        &self,
        id: &str,
        parent_turn_id: Option<u64>,
        is_sandbox: bool,
    ) -> Result<StartSlotGuard> {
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
        if is_sandbox {
            let active_sandboxes = pool.sandboxes.len() + pool.starting_sandboxes.len();
            let sb_max = self.config.sandbox.max_concurrent.max(1);
            if active_sandboxes >= sb_max {
                bail!(
                    "maximum concurrent sandbox coding sessions reached ({active_sandboxes}/{sb_max})"
                );
            }
            pool.starting_sandboxes.insert(id.to_string());
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        pool.starting
            .insert(id.to_string(), (parent_turn_id, Arc::clone(&cancelled)));
        Ok(StartSlotGuard {
            pool: Arc::clone(&self.pool),
            id: id.to_string(),
            is_sandbox,
            cancelled,
            armed: true,
        })
    }

    async fn mark_start_failed(&self, id: &str, err: &anyhow::Error) {
        let msg = format!("{err:#}");
        let _ = self
            .store
            .update_coding_session_state(
                id.to_string(),
                CodingSessionStateUpdate {
                    status: Some(CodingSessionStatus::Failed),
                    last_error: Some(Some(msg)),
                    updated_at_ms: store::unix_timestamp_ms(),
                    ..CodingSessionStateUpdate::default()
                },
            )
            .await;
        self.notify_state_changed();
    }

    async fn require_human_node_auth(
        &self,
        auth: Option<NodeExecAuth>,
        event_type: &str,
        device_id: Option<&str>,
    ) -> Result<NodeExecAuth> {
        if let Some(ref a) = auth
            && a.actor == Actor::Human
            && a.lane == Lane::Thread
            && a.turn_id > 0
        {
            return Ok(a.clone());
        }
        let _ = self
            .store
            .append_audit_event(NewAuditEvent {
                created_at: store::unix_timestamp_ms(),
                actor: auth
                    .as_ref()
                    .map_or("unknown", |a| match a.actor {
                        Actor::Human => "human",
                        Actor::Automated => "automated",
                    })
                    .to_string(),
                device_id: device_id.map(str::to_string),
                turn_id: None,
                event_type: event_type.to_string(),
                summary: format!("{event_type} denied (unauthorized_lane)"),
                outcome: AuditOutcome::Denied,
                meta: serde_json::json!({
                    "reason": "unauthorized_lane",
                    "lane": auth.as_ref().map(|a| a.lane.as_str()).unwrap_or("none"),
                }),
            })
            .await;
        bail!(
            "unauthorized_lane: host node coding requires interactive human thread authorization (SEC-4)"
        )
    }

    async fn cleanup_sandbox_resources(&self, session_id: &str, sandbox_id: Option<&str>) {
        let live_sb = {
            let mut pool = self
                .pool
                .lock()
                .expect("coding session pool mutex is never poisoned");
            pool.sandboxes.remove(session_id)
        };
        let effective_sb_id = live_sb
            .as_ref()
            .map(|s| s.handle.sandbox_id.clone())
            .or_else(|| sandbox_id.map(str::to_string));

        if let Some(tokens) = self.caller_tokens.as_ref() {
            tokens.revoke_for_session(session_id);
            if let Some(ref sb_id) = effective_sb_id {
                tokens.revoke_for_sandbox(sb_id);
            }
        }
        if let (Some(sandbox), Some(sb_id)) = (self.sandbox.as_ref(), effective_sb_id.as_deref())
            && let Err(e) = sandbox.teardown(sb_id).await
        {
            tracing::warn!(
                session_id = %session_id,
                sandbox_id = %sb_id,
                "sandbox teardown failed during cleanup: {e:#}"
            );
        }
    }

    /// Send a follow-up prompt to an orchestrated session owned by the
    /// orchestrator. Transparently resumes the driver via `conv_id` if the
    /// daemon was restarted since the session was created.
    pub async fn send_turn(
        self: &Arc<Self>,
        id: &str,
        prompt: String,
    ) -> Result<CodingSessionRecord> {
        self.send_turn_with_auth(id, prompt, None).await
    }

    /// Dual-mode `send_turn` carrying authoritative server `NodeExecAuth` for
    /// remote Host Node sessions (`SEC-4`).
    pub async fn send_turn_with_auth(
        self: &Arc<Self>,
        id: &str,
        prompt: String,
        auth: Option<NodeExecAuth>,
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

        if let SessionBackend::RemoteNode { device_id } = session_backend_for(&rec) {
            if matches!(
                rec.status,
                CodingSessionStatus::Running
                    | CodingSessionStatus::Spawning
                    | CodingSessionStatus::HandingBack
            ) {
                bail!("coding session `{id}` is busy ({})", rec.status);
            }
            let auth = self
                .require_human_node_auth(auth, "node.coding_send", Some(&device_id))
                .await?;
            let nodes = self
                .nodes
                .as_ref()
                .ok_or_else(|| anyhow!("host node registry unavailable"))?;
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

            let send_res = nodes
                .call_rpc(
                    &device_id,
                    NodeRpc::CodingSend {
                        session_id: rec.id.clone(),
                        prompt: prompt.clone(),
                        auth: auth.clone(),
                    },
                    Some(&auth),
                    NODE_CODING_CONTROL_TIMEOUT,
                )
                .await;
            match send_res {
                Ok(NodeRpcResult::Ok) => {}
                Ok(NodeRpcResult::Error {
                    code: NodeErrorCode::Failed,
                    ref message,
                }) if message.contains("no live driver") && rec.conv_id.is_some() => {
                    // Transparent resume on the host node using persisted conv_id.
                    let resume_res = nodes
                        .call_rpc(
                            &device_id,
                            NodeRpc::CodingStart {
                                session_id: rec.id.clone(),
                                cli: rec.cli.clone(),
                                cwd: rec.cwd.clone(),
                                prompt,
                                project_slug: rec.project_slug.clone(),
                                title: (!rec.title.is_empty()).then(|| rec.title.clone()),
                                model: (!rec.model.is_empty()).then(|| rec.model.clone()),
                                resume_conv_id: rec.conv_id.clone(),
                                auth: auth.clone(),
                            },
                            Some(&auth),
                            NODE_CODING_RPC_TIMEOUT,
                        )
                        .await;
                    match resume_res {
                        Ok(NodeRpcResult::CodingStarted { .. }) => {}
                        Ok(NodeRpcResult::Error { code, message }) => {
                            let err = anyhow!(
                                "host node `{device_id}` coding resume failed ({code:?}): {message}"
                            );
                            self.mark_start_failed(&rec.id, &err).await;
                            return Err(err);
                        }
                        Ok(other) => {
                            let err = anyhow!("unexpected node reply for coding resume: {other:?}");
                            self.mark_start_failed(&rec.id, &err).await;
                            return Err(err);
                        }
                        Err(code) => {
                            let err =
                                anyhow!("host node `{device_id}` coding resume failed: {code:?}");
                            self.mark_start_failed(&rec.id, &err).await;
                            return Err(err);
                        }
                    }
                }
                Ok(NodeRpcResult::Error { code, message }) => {
                    let err =
                        anyhow!("host node `{device_id}` coding send failed ({code:?}): {message}");
                    self.mark_start_failed(&rec.id, &err).await;
                    return Err(err);
                }
                Ok(other) => {
                    let err = anyhow!("unexpected node reply for coding send: {other:?}");
                    self.mark_start_failed(&rec.id, &err).await;
                    return Err(err);
                }
                Err(code) => {
                    let err = anyhow!("host node `{device_id}` coding send failed: {code:?}");
                    self.mark_start_failed(&rec.id, &err).await;
                    return Err(err);
                }
            }
            return Ok(store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec));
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
        self.answer_question_with_auth(id, action, answers, text, None)
            .await
    }

    /// Dual-mode `answer_question` carrying authoritative server `NodeExecAuth`
    /// for remote Host Node sessions (`SEC-4`).
    pub async fn answer_question_with_auth(
        &self,
        id: &str,
        action: &str,
        answers: Option<Value>,
        text: Option<String>,
        auth: Option<NodeExecAuth>,
    ) -> Result<CodingSessionRecord> {
        let normalized_action = action.trim().to_ascii_lowercase();
        if !matches!(normalized_action.as_str(), "accept" | "decline" | "cancel") {
            bail!(
                "invalid coding answer action `{action}` (expected `accept`, `decline`, or `cancel`)"
            );
        }

        let rec = store::get_coding_session(&self.state_dir, id)?
            .ok_or_else(|| anyhow!("coding session `{id}` not found"))?;

        if let SessionBackend::RemoteNode { device_id } = session_backend_for(&rec) {
            if rec.status != CodingSessionStatus::NeedsAttention {
                bail!(
                    "coding session `{id}` is not waiting for an answer (status: {})",
                    rec.status
                );
            }
            let auth = self
                .require_human_node_auth(auth, "node.coding_answer", Some(&device_id))
                .await?;
            let nodes = self
                .nodes
                .as_ref()
                .ok_or_else(|| anyhow!("host node registry unavailable"))?;
            match nodes
                .call_rpc(
                    &device_id,
                    NodeRpc::CodingAnswer {
                        session_id: rec.id.clone(),
                        action: normalized_action,
                        answers,
                        text,
                        auth: auth.clone(),
                    },
                    Some(&auth),
                    NODE_CODING_CONTROL_TIMEOUT,
                )
                .await
            {
                Ok(NodeRpcResult::Ok) => {
                    let latest =
                        store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec);
                    if latest.status == CodingSessionStatus::NeedsAttention {
                        let _ = self
                            .store
                            .update_coding_session_state(
                                latest.id.clone(),
                                CodingSessionStateUpdate {
                                    status: Some(CodingSessionStatus::Running),
                                    pending_question: Some(None),
                                    updated_at_ms: store::unix_timestamp_ms(),
                                    ..CodingSessionStateUpdate::default()
                                },
                            )
                            .await;
                        self.notify_state_changed();
                    }
                    return Ok(
                        store::get_coding_session(&self.state_dir, &latest.id)?.unwrap_or(latest)
                    );
                }
                Ok(NodeRpcResult::Error { code, message }) => {
                    bail!("host node `{device_id}` coding answer failed ({code:?}): {message}")
                }
                Ok(other) => bail!("unexpected node reply for coding answer: {other:?}"),
                Err(code) => bail!("host node `{device_id}` coding answer failed: {code:?}"),
            }
        }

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

    /// For a turn that is suspended until these sessions are done. It never returns once
    /// the daemon shuts down: that puts the sessions aside, which looks as if they had
    /// finished, and the turn would say so before the conductor ends it.
    pub async fn wait_until_finished(&self, ids: &[String]) -> Result<Vec<CodingSessionView>> {
        let result = self.wait_sessions(ids, None).await;
        if self.is_shutting_down.load(Ordering::SeqCst) {
            return std::future::pending().await;
        }
        result.map(|(sessions, _)| sessions)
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
        self.takeover_with_auth(id, None).await
    }

    /// Dual-mode `takeover` carrying authoritative server `NodeExecAuth` for
    /// remote Host Node sessions (`SEC-4`).
    pub async fn takeover_with_auth(
        &self,
        id: &str,
        auth: Option<NodeExecAuth>,
    ) -> Result<TakeoverOutcome> {
        let rec = store::get_coding_session(&self.state_dir, id)?
            .ok_or_else(|| anyhow!("coding session `{id}` not found"))?;
        let cli = CodingCli::parse(&rec.cli)
            .ok_or_else(|| anyhow!("unsupported coding CLI `{}`", rec.cli))?;

        if rec.owner == CodingSessionOwner::Transitioning {
            bail!("coding session `{id}` is already transitioning");
        }

        let backend = session_backend_for(&rec);
        if matches!(backend, SessionBackend::Sandbox { .. }) {
            bail!(
                "sandbox coding session `{id}` uses interactive WSS PTY attach; run `hey-computer coding attach {id}` from an enrolled device"
            );
        }

        if let SessionBackend::RemoteNode { device_id } = backend {
            let auth = self
                .require_human_node_auth(auth, "node.coding_takeover", Some(&device_id))
                .await?;
            let nodes = self
                .nodes
                .as_ref()
                .ok_or_else(|| anyhow!("host node registry unavailable"))?;
            let conv_id = rec.conv_id.clone().ok_or_else(|| {
                anyhow!(
                    "coding session `{id}` has no CLI conversation ID yet; wait for initialization"
                )
            })?;
            jump::validate_session_id(&conv_id)?;

            let prev_owner = rec.owner;
            let prev_status = rec.status;
            let prev_handback_requested = rec.handback_requested;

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

            let rpc_res = nodes
                .call_rpc(
                    &device_id,
                    NodeRpc::CodingTakeover {
                        session_id: rec.id.clone(),
                        conv_id: conv_id.clone(),
                        cli: rec.cli.clone(),
                        cwd: rec.cwd.clone(),
                        auth: auth.clone(),
                    },
                    Some(&auth),
                    NODE_CODING_CONTROL_TIMEOUT,
                )
                .await;

            let window = match rpc_res {
                Ok(NodeRpcResult::CodingTakeoverWindow {
                    tmux_session_id,
                    tmux_window_id,
                    tmux_pane_id,
                    resolved_cwd,
                    cwd_fell_back,
                    focused_window,
                }) => TakeoverWindowTarget {
                    tmux_session_id,
                    tmux_window_id,
                    tmux_pane_id,
                    resolved_cwd: PathBuf::from(resolved_cwd),
                    cwd_fell_back,
                    focused_window,
                },
                other => {
                    let err_msg = match other {
                        Ok(NodeRpcResult::Error { code, message }) => {
                            format!("host node `{device_id}` takeover failed ({code:?}): {message}")
                        }
                        Ok(unexpected) => {
                            format!("unexpected node reply for takeover: {unexpected:?}")
                        }
                        Err(code) => format!("host node `{device_id}` takeover failed: {code:?}"),
                    };
                    let _ = self
                        .store
                        .update_coding_session_state(
                            rec.id.clone(),
                            CodingSessionStateUpdate {
                                owner: Some(prev_owner),
                                status: Some(prev_status),
                                handback_requested: Some(prev_handback_requested),
                                last_error: Some(Some(err_msg.clone())),
                                updated_at_ms: store::unix_timestamp_ms(),
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;
                    self.notify_state_changed();
                    bail!("{err_msg}");
                }
            };

            let now_ms = store::unix_timestamp_ms();
            self.store
                .update_coding_session_state(
                    rec.id.clone(),
                    CodingSessionStateUpdate {
                        conv_id: Some(Some(conv_id)),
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
                .await?;
            self.notify_state_changed();
            let updated = store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec);
            return Ok(TakeoverOutcome {
                session: updated,
                window,
            });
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
        self.handback_with_auth(id, followup_prompt, None).await
    }

    /// Dual-mode `handback` carrying authoritative server `NodeExecAuth` for
    /// remote Host Node sessions (`SEC-4`) and resuming sandboxed ACP drivers.
    pub async fn handback_with_auth(
        self: &Arc<Self>,
        id: &str,
        followup_prompt: Option<String>,
        auth: Option<NodeExecAuth>,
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

        if let SessionBackend::RemoteNode { device_id } = session_backend_for(&rec) {
            jump::validate_session_id(&conv_id)?;
            let auth = self
                .require_human_node_auth(auth, "node.coding_handback", Some(&device_id))
                .await?;
            let nodes = self
                .nodes
                .as_ref()
                .ok_or_else(|| anyhow!("host node registry unavailable"))?;

            let prev_owner = rec.owner;
            let prev_status = rec.status;
            let prev_pane = rec.tmux_pane.clone();
            let prev_window = rec.tmux_window.clone();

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

            let followup = followup_prompt
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);

            let rpc_res = nodes
                .call_rpc(
                    &device_id,
                    NodeRpc::CodingHandback {
                        session_id: rec.id.clone(),
                        conv_id,
                        cli: rec.cli.clone(),
                        cwd: rec.cwd.clone(),
                        tmux_pane: rec.tmux_pane.clone(),
                        model: (!rec.model.trim().is_empty()).then(|| rec.model.clone()),
                        followup_prompt: followup.clone(),
                        handed_off_at_ms: rec.handed_off_at_ms,
                        auth: auth.clone(),
                    },
                    Some(&auth),
                    NODE_CODING_RPC_TIMEOUT,
                )
                .await;

            let user_turn_summary = match rpc_res {
                Ok(NodeRpcResult::CodingHandbackOk { user_turn_summary }) => user_turn_summary,
                other => {
                    let err_msg = match other {
                        Ok(NodeRpcResult::Error { code, message }) => {
                            format!("host node `{device_id}` handback failed ({code:?}): {message}")
                        }
                        Ok(unexpected) => {
                            format!("unexpected node reply for handback: {unexpected:?}")
                        }
                        Err(code) => format!("host node `{device_id}` handback failed: {code:?}"),
                    };
                    let _ = self
                        .store
                        .update_coding_session_state(
                            rec.id.clone(),
                            CodingSessionStateUpdate {
                                owner: Some(prev_owner),
                                status: Some(prev_status),
                                tmux_pane: Some(prev_pane),
                                tmux_window: Some(prev_window),
                                handback_requested: Some(false),
                                last_error: Some(Some(err_msg.clone())),
                                updated_at_ms: store::unix_timestamp_ms(),
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;
                    self.notify_state_changed();
                    bail!("{err_msg}");
                }
            };

            let latest =
                store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec.clone());
            let desired_status = if followup.is_some() {
                if latest.status == CodingSessionStatus::HandingBack {
                    Some(CodingSessionStatus::Running)
                } else {
                    None
                }
            } else {
                Some(CodingSessionStatus::Idle)
            };
            let clear_output_path = followup.is_none() && user_turn_summary.is_some();
            self.store
                .update_coding_session_state(
                    rec.id.clone(),
                    CodingSessionStateUpdate {
                        owner: Some(CodingSessionOwner::Orchestrator),
                        status: desired_status,
                        tmux_pane: Some(None),
                        tmux_window: Some(None),
                        handback_requested: Some(false),
                        last_summary: user_turn_summary.clone(),
                        last_error: Some(None),
                        pending_question: Some(None),
                        last_output_path: clear_output_path.then_some(None),
                        updated_at_ms: store::unix_timestamp_ms(),
                        ..CodingSessionStateUpdate::default()
                    },
                )
                .await?;
            self.notify_state_changed();
            let updated = store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec);
            return Ok(HandbackOutcome {
                session: updated,
                user_turn_summary,
            });
        }

        if let SessionBackend::Sandbox { .. } = session_backend_for(&rec) {
            jump::validate_session_id(&conv_id)?;
            let sandbox = self
                .sandbox
                .as_ref()
                .ok_or_else(|| anyhow!("sandbox backend is not configured"))?;
            let live_sb = {
                let pool = self
                    .pool
                    .lock()
                    .expect("coding session pool mutex is never poisoned");
                pool.sandboxes.get(&rec.id).cloned()
            }
            .ok_or_else(|| {
                anyhow!("sandbox coding session `{id}` is no longer active and cannot hand back")
            })?;
            let claude_oauth_token = self.load_sandbox_claude_oauth_token(cli)?;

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

            // Abort any lingering interactive PTY attachment before resuming ACP.
            self.cancel_active_pty(&rec.id);

            let _ = self.close_live_driver(&rec.id).await;
            let mut spec = live_sb.spec.clone();
            spec.resume_conv_id = Some(conv_id.clone());
            spec.claude_oauth_token = claude_oauth_token;
            let acp_transport = match sandbox.open_acp(&spec, &live_sb.handle).await {
                Ok(t) => t,
                Err(err) => {
                    self.mark_start_failed(&rec.id, &err).await;
                    return Err(err);
                }
            };
            let model = (!rec.model.trim().is_empty()).then(|| rec.model.clone());
            let spawn_cfg = DriverSpawnConfig {
                session_id: rec.id.clone(),
                cwd: live_sb.handle.worktree_path.clone(),
                model,
                resume_conv_id: Some(conv_id),
                coding_config: self.config.clone(),
                deny_policy: self.deny_policy.with_mandatory_node_exec_deny(),
            };
            let driver_res = match acp_transport {
                SandboxAcpTransport::LocalPlan(plan) => {
                    CodingDriver::spawn_from_plan(cli, &plan, spawn_cfg).await
                }
                SandboxAcpTransport::RunnerStreams {
                    stdin,
                    stdout,
                    cancel,
                } => CodingDriver::spawn_from_streams(cli, stdin, stdout, cancel, spawn_cfg).await,
            };
            let driver = match driver_res {
                Ok(d) => d,
                Err(err) => {
                    self.mark_start_failed(&rec.id, &err).await;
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
            let next_status = if followup.is_some() {
                CodingSessionStatus::Running
            } else {
                CodingSessionStatus::Idle
            };
            self.store
                .update_coding_session_state(
                    rec.id.clone(),
                    CodingSessionStateUpdate {
                        owner: Some(CodingSessionOwner::Orchestrator),
                        status: Some(next_status),
                        tmux_pane: Some(None),
                        tmux_window: Some(None),
                        handback_requested: Some(false),
                        last_error: Some(None),
                        pending_question: Some(None),
                        updated_at_ms: store::unix_timestamp_ms(),
                        ..CodingSessionStateUpdate::default()
                    },
                )
                .await?;
            self.notify_state_changed();
            if let Some(prompt) = followup {
                self.spawn_turn_task(rec.id.clone(), handle, prompt, rec.project_slug.clone());
            }
            let updated = store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec);
            return Ok(HandbackOutcome {
                session: updated,
                user_turn_summary: None,
            });
        }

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
        self.stop_with_auth(id, None).await
    }

    /// Dual-mode `stop` enforcing `SEC-4` for remote Host Node sessions and
    /// revoking scoped `Caller` tokens + tearing down sandbox resources for
    /// server sandboxes.
    pub async fn stop_with_auth(
        &self,
        id: &str,
        auth: Option<NodeExecAuth>,
    ) -> Result<CodingSessionRecord> {
        let rec = store::get_coding_session(&self.state_dir, id)?
            .ok_or_else(|| anyhow!("coding session `{id}` not found"))?;

        match session_backend_for(&rec) {
            SessionBackend::RemoteNode { device_id } => {
                let auth = self
                    .require_human_node_auth(auth, "node.coding_stop", Some(&device_id))
                    .await?;
                if let Some(nodes) = self.nodes.as_ref() {
                    match nodes
                        .call_rpc(
                            &device_id,
                            NodeRpc::CodingStop {
                                session_id: rec.id.clone(),
                                auth: auth.clone(),
                            },
                            Some(&auth),
                            Duration::from_secs(15),
                        )
                        .await
                    {
                        Ok(NodeRpcResult::Error {
                            code: NodeErrorCode::UnauthorizedLane,
                            message,
                        }) => bail!("unauthorized_lane: {message}"),
                        Err(NodeErrorCode::UnauthorizedLane) => {
                            bail!("unauthorized_lane: host node rejected coding stop")
                        }
                        Ok(NodeRpcResult::Ok) => {}
                        other => {
                            tracing::debug!(
                                session_id = %rec.id,
                                device_id = %device_id,
                                "remote node coding stop returned non-ok (continuing local cleanup): {other:?}"
                            );
                        }
                    }
                }
            }
            SessionBackend::Sandbox { sandbox_id } => {
                // Immediately close any live interactive PTY WebSocket and terminate its child.
                self.cancel_active_pty(&rec.id);
                let _ = self.close_live_driver(&rec.id).await;
                self.cleanup_sandbox_resources(&rec.id, Some(&sandbox_id))
                    .await;
            }
            SessionBackend::Local => {
                self.cancel_active_pty(&rec.id);
                let _ = self.close_live_driver(&rec.id).await;
            }
        }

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
            let cascade_auth = (tid > 0).then_some(NodeExecAuth {
                turn_id: tid,
                conversation_id: 0,
                actor: Actor::Human,
                lane: Lane::Thread,
            });
            match self.stop_with_auth(&id, cascade_auth).await {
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
        self.is_shutting_down.store(true, Ordering::SeqCst);
        let (handles, sandbox_ids, pty_cancels) = {
            let mut pool = self
                .pool
                .lock()
                .expect("coding session pool mutex is never poisoned");
            for (_, cancelled_flag) in pool.starting.values() {
                cancelled_flag.store(true, Ordering::SeqCst);
            }
            pool.starting_sandboxes.clear();
            let cancels: Vec<watch::Sender<bool>> =
                pool.active_ptys.drain().map(|(_, (_, tx))| tx).collect();
            let sb_ids: Vec<(String, String)> = pool
                .sandboxes
                .drain()
                .map(|(sid, sb)| (sid, sb.handle.sandbox_id))
                .collect();
            let live: Vec<(String, Arc<ManagedSession>)> = pool.live.drain().collect();
            (live, sb_ids, cancels)
        };
        for tx in pty_cancels {
            let _ = tx.send(true);
        }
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
        if let Some(tokens) = self.caller_tokens.as_ref() {
            for (sid, sb_id) in sandbox_ids {
                tokens.revoke_for_session(&sid);
                tokens.revoke_for_sandbox(&sb_id);
            }
        }
        self.notify_state_changed();
    }

    /// Consume an asynchronous [`NodeCodingEvent`] emitted by a connected Host Node.
    ///
    /// **Cross-host spoofing guard:** strictly verifies
    /// `rec.target_host == format!("local:{device_id}")` using the server's
    /// mTLS-authenticated `device_id` before mutating SQLite or waking any
    /// `CodingWait` / `ThreadWaitCoding` waiters. Spoofed events targeting
    /// another node or a sandbox session are audited and dropped.
    pub async fn handle_node_coding_event(
        &self,
        device_id: &str,
        session_id: &str,
        event: NodeCodingEvent,
    ) {
        if validate_managed_session_id(session_id).is_err() {
            tracing::warn!(device_id = %device_id, "dropped node coding event with invalid session_id");
            return;
        }
        let rec = match store::get_coding_session(&self.state_dir, session_id) {
            Ok(Some(rec)) => rec,
            Ok(None) => {
                tracing::warn!(
                    device_id = %device_id,
                    session_id = %session_id,
                    "dropped node coding event for unknown session"
                );
                return;
            }
            Err(e) => {
                tracing::warn!(
                    device_id = %device_id,
                    session_id = %session_id,
                    "failed loading coding session for node event: {e:#}"
                );
                return;
            }
        };

        let expected_target = CodingTarget::format_local_device(device_id);
        if rec.target_host != expected_target {
            tracing::warn!(
                device_id = %device_id,
                session_id = %session_id,
                "dropped spoofed node coding event targeting mismatched session"
            );
            let _ = self
                .store
                .append_audit_event(NewAuditEvent {
                    created_at: store::unix_timestamp_ms(),
                    actor: "host_node".to_string(),
                    device_id: Some(device_id.to_string()),
                    turn_id: None,
                    event_type: "node.coding_event_spoofed".to_string(),
                    summary: "dropped spoofed coding event from non-owning host node".to_string(),
                    outcome: AuditOutcome::Denied,
                    meta: serde_json::json!({
                        "session_id": session_id,
                        "expected_target": rec.target_host,
                    }),
                })
                .await;
            return;
        }

        let now_ms = store::unix_timestamp_ms();
        match event {
            NodeCodingEvent::ConvIdLearned { conv_id } => {
                if !conv_id.trim().is_empty() {
                    let _ = self
                        .store
                        .update_coding_session_state(
                            session_id.to_string(),
                            CodingSessionStateUpdate {
                                conv_id: Some(Some(conv_id)),
                                updated_at_ms: now_ms,
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;
                    self.notify_state_changed();
                }
            }
            NodeCodingEvent::NeedsAttention { question } => {
                if rec.owner != CodingSessionOwner::Orchestrator {
                    return;
                }
                let _ = self
                    .store
                    .update_coding_session_state(
                        session_id.to_string(),
                        CodingSessionStateUpdate {
                            status: Some(CodingSessionStatus::NeedsAttention),
                            pending_question: Some(Some(question)),
                            updated_at_ms: now_ms,
                            ..CodingSessionStateUpdate::default()
                        },
                    )
                    .await;
                self.notify_state_changed();
            }
            NodeCodingEvent::TurnRunning => {
                if rec.owner != CodingSessionOwner::Orchestrator {
                    return;
                }
                if matches!(
                    rec.status,
                    CodingSessionStatus::NeedsAttention
                        | CodingSessionStatus::Spawning
                        | CodingSessionStatus::HandingBack
                ) {
                    let _ = self
                        .store
                        .update_coding_session_state(
                            session_id.to_string(),
                            CodingSessionStateUpdate {
                                status: Some(CodingSessionStatus::Running),
                                pending_question: Some(None),
                                updated_at_ms: now_ms,
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;
                    self.notify_state_changed();
                }
            }
            NodeCodingEvent::TurnCompleted {
                conv_id,
                title,
                summary,
                final_text,
                truncated: _,
            } => {
                if rec.owner != CodingSessionOwner::Orchestrator {
                    if let Some(cid) = conv_id {
                        let _ = self
                            .store
                            .update_coding_session_state(
                                session_id.to_string(),
                                CodingSessionStateUpdate {
                                    conv_id: Some(Some(cid)),
                                    updated_at_ms: now_ms,
                                    ..CodingSessionStateUpdate::default()
                                },
                            )
                            .await;
                    }
                    return;
                }
                let effective_summary = if !summary.trim().is_empty() {
                    discovery::collapse_single_line(&summary, MAX_SUMMARY_CHARS)
                } else {
                    discovery::collapse_single_line(&final_text, MAX_SUMMARY_CHARS)
                };
                let last_output_path = if !final_text.is_empty() {
                    match write_coding_output_artifact(&self.state_dir, session_id, &final_text) {
                        Ok(path) => Some(Some(path)),
                        Err(err) => {
                            tracing::warn!(
                                session_id = %session_id,
                                "failed to write server-side coding output artifact: {err:#}"
                            );
                            None
                        }
                    }
                } else {
                    None
                };
                let _ = self
                    .store
                    .update_coding_session_state(
                        session_id.to_string(),
                        CodingSessionStateUpdate {
                            conv_id: conv_id.map(Some),
                            title: title.filter(|t| !t.trim().is_empty()),
                            status: Some(CodingSessionStatus::Idle),
                            last_summary: (!effective_summary.is_empty())
                                .then_some(effective_summary.clone()),
                            last_error: Some(None),
                            pending_question: Some(None),
                            last_output_path,
                            updated_at_ms: now_ms,
                            ..CodingSessionStateUpdate::default()
                        },
                    )
                    .await;
                if !effective_summary.is_empty()
                    && let Some(slug) = rec.project_slug.as_deref()
                {
                    self.append_project_progress_note(slug, session_id, &effective_summary);
                }
                self.notify_state_changed();
            }
            NodeCodingEvent::TurnFailed {
                conv_id,
                title,
                error,
            } => {
                if rec.owner != CodingSessionOwner::Orchestrator {
                    return;
                }
                let err_summary = discovery::collapse_single_line(&error, MAX_SUMMARY_CHARS);
                let _ = self
                    .store
                    .update_coding_session_state(
                        session_id.to_string(),
                        CodingSessionStateUpdate {
                            conv_id: conv_id.map(Some),
                            title: title.filter(|t| !t.trim().is_empty()),
                            status: Some(CodingSessionStatus::Failed),
                            last_error: Some(Some(if err_summary.is_empty() {
                                "remote coding session failed".to_string()
                            } else {
                                err_summary
                            })),
                            pending_question: Some(None),
                            updated_at_ms: now_ms,
                            ..CodingSessionStateUpdate::default()
                        },
                    )
                    .await;
                self.notify_state_changed();
            }
            NodeCodingEvent::Stopped { conv_id } => {
                if rec.owner != CodingSessionOwner::Orchestrator {
                    return;
                }
                let _ = self
                    .store
                    .update_coding_session_state(
                        session_id.to_string(),
                        CodingSessionStateUpdate {
                            conv_id: conv_id.map(Some),
                            status: Some(CodingSessionStatus::Exited),
                            pending_question: Some(None),
                            updated_at_ms: now_ms,
                            ..CodingSessionStateUpdate::default()
                        },
                    )
                    .await;
                self.notify_state_changed();
            }
        }
    }

    /// Unified listing merging persisted server SQLite rows (enriched with
    /// `target_host_name` and `sandbox_id`) with parallel `NodeRpc::CodingDiscover`
    /// fan-out across online `coding`-capable host nodes (`1.5s` timeout each,
    /// emitting non-fatal warnings for timed-out or offline nodes).
    pub async fn list_unified(
        &self,
        limit: usize,
        query: Option<&str>,
        include_terminal: bool,
        target_filter: Option<&str>,
    ) -> Result<(Vec<DiscoveredCodingSession>, Vec<String>)> {
        let parsed_filter = match target_filter.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(CodingTarget::parse(raw)?),
            None => None,
        };

        let persisted = store::list_coding_sessions(&self.state_dir, None, include_terminal)?;
        let devices = store::list_devices(&self.state_dir).unwrap_or_default();
        let mut device_names: HashMap<String, String> = devices
            .iter()
            .map(|d| (d.id.clone(), d.name.clone()))
            .collect();

        let online_hosts = self
            .nodes
            .as_ref()
            .map(|n| n.list_hosts())
            .unwrap_or_default();
        for host in &online_hosts {
            device_names.insert(host.device_id.clone(), host.name.clone());
        }
        let online_ids: HashSet<String> =
            online_hosts.iter().map(|h| h.device_id.clone()).collect();

        let mut warnings: Vec<String> = Vec::new();
        let mut sessions: Vec<DiscoveredCodingSession> = Vec::new();

        // Determine if an explicit target_filter targets a single host name/id.
        let filter_device_id: Option<String> = match &parsed_filter {
            Some(CodingTarget::Local(host)) if !host.is_empty() => {
                if let Some(h) = online_hosts
                    .iter()
                    .find(|h| h.device_id == *host || h.name.eq_ignore_ascii_case(host))
                {
                    Some(h.device_id.clone())
                } else if let Some(d) = devices
                    .iter()
                    .find(|d| d.id == *host || d.name.eq_ignore_ascii_case(host))
                {
                    warnings.push(format!(
                        "host node `{}` is offline; showing cached server records only",
                        d.name
                    ));
                    Some(d.id.clone())
                } else {
                    warnings.push(format!(
                        "host node `{host}` is offline or unknown; showing cached server records only"
                    ));
                    Some(host.clone())
                }
            }
            _ => None,
        };

        // Warn about offline enrolled HostNodes that advertise `coding` or have persisted sessions.
        if parsed_filter != Some(CodingTarget::Sandbox) {
            let mut warned_offline: HashSet<String> = HashSet::new();
            for dev in &devices {
                if dev.role == store::DeviceRole::HostNode
                    && dev.revoked_at.is_none()
                    && !online_ids.contains(&dev.id)
                    && (dev.capabilities.iter().any(|c| c == "coding")
                        || persisted
                            .iter()
                            .any(|r| r.target_host == CodingTarget::format_local_device(&dev.id)))
                {
                    if let Some(ref wanted_id) = filter_device_id
                        && wanted_id != &dev.id
                    {
                        continue;
                    }
                    if filter_device_id.is_none() && warned_offline.insert(dev.id.clone()) {
                        warnings.push(format!(
                            "host node `{}` is offline; showing cached server records only",
                            dev.name
                        ));
                    }
                }
            }
        }

        // Parallel 1.5s fan-out to online `coding`-capable Host Nodes.
        let fanout_nodes: Vec<_> = if parsed_filter == Some(CodingTarget::Sandbox) {
            Vec::new()
        } else {
            online_hosts
                .iter()
                .filter(|h| {
                    h.capabilities.coding
                        && filter_device_id
                            .as_deref()
                            .is_none_or(|wanted| h.device_id == wanted)
                })
                .cloned()
                .collect()
        };

        if let Some(nodes) = self.nodes.as_ref()
            && !fanout_nodes.is_empty()
        {
            let discover_limit = if limit == 0 { 50 } else { limit.clamp(1, 200) };
            let query_owned = query.map(str::to_string);
            let futs = fanout_nodes.into_iter().map(|host| {
                let nodes_c = Arc::clone(nodes);
                let q = query_owned.clone();
                async move {
                    let res = nodes_c
                        .call_rpc(
                            &host.device_id,
                            NodeRpc::CodingDiscover {
                                limit: discover_limit,
                                query: q,
                            },
                            None,
                            NODE_DISCOVER_TIMEOUT,
                        )
                        .await;
                    (host, res)
                }
            });
            for (host, res) in futures_util::future::join_all(futs).await {
                match res {
                    Ok(NodeRpcResult::CodingSessions {
                        sessions: mut discovered,
                    }) => {
                        let target_host = CodingTarget::format_local_device(&host.device_id);
                        for s in &mut discovered {
                            s.target_host = target_host.clone();
                            s.target_host_name = Some(host.name.clone());
                            s.sandbox_id = None;
                        }
                        sessions.extend(discovered);
                    }
                    Ok(NodeRpcResult::Error { code, message }) => {
                        warnings.push(format!(
                            "host node `{}` discovery failed ({code:?}): {message}",
                            host.name
                        ));
                    }
                    Ok(_) => {
                        warnings.push(format!(
                            "host node `{}` returned unexpected discovery reply",
                            host.name
                        ));
                    }
                    Err(code) => {
                        warnings.push(format!(
                            "host node `{}` discovery timed out or failed ({code:?})",
                            host.name
                        ));
                    }
                }
            }
        }

        // Single-host local daemon discovery when not in centralized server mode.
        if !self.server_mode
            && parsed_filter != Some(CodingTarget::Sandbox)
            && online_hosts.is_empty()
        {
            let sd = self.state_dir.clone();
            let q = query.map(str::to_string);
            let lim = if limit == 0 { 50 } else { limit };
            if let Ok(Ok(local_found)) = tokio::task::spawn_blocking(move || {
                discovery::discover_coding_sessions(&sd, lim, q.as_deref())
            })
            .await
            {
                sessions.extend(local_found);
            }
        }

        // Merge persisted server SQLite rows (remote nodes, sandboxes, and local daemon).
        let live_pool_ids: HashSet<String> = {
            let pool = self
                .pool
                .lock()
                .expect("coding session pool mutex is never poisoned");
            pool.live.keys().cloned().collect()
        };

        for rec in &persisted {
            let Some(rec_cli) = CodingCli::parse(&rec.cli) else {
                continue;
            };
            let target_host = if rec.target_host.trim().is_empty() {
                "local".to_string()
            } else {
                rec.target_host.clone()
            };
            let target_host_name = CodingTarget::parse_local_device_id(&target_host)
                .and_then(|dev_id| device_names.get(dev_id).cloned());
            let is_remote = CodingTarget::parse_local_device_id(&target_host).is_some();
            let is_sandbox = target_host == "sandbox" || rec.sandbox_id.is_some();
            let is_live_in_pool = live_pool_ids.contains(&rec.id);

            let (is_live, disc_status) = match rec.status {
                CodingSessionStatus::Spawning
                | CodingSessionStatus::Running
                | CodingSessionStatus::HandingBack => {
                    if is_live_in_pool || is_remote {
                        (true, DiscoveredSessionStatus::Running)
                    } else {
                        (false, DiscoveredSessionStatus::Stopped)
                    }
                }
                CodingSessionStatus::NeedsAttention => (
                    is_live_in_pool || is_remote,
                    DiscoveredSessionStatus::NeedsAttention,
                ),
                CodingSessionStatus::Idle => {
                    (is_live_in_pool || is_remote, DiscoveredSessionStatus::Idle)
                }
                CodingSessionStatus::HandedOff => (true, DiscoveredSessionStatus::HandedOff),
                CodingSessionStatus::Exited => (false, DiscoveredSessionStatus::Stopped),
                CodingSessionStatus::Failed => (false, DiscoveredSessionStatus::Failed),
            };

            let meta = ManagedSessionMeta {
                id: rec.id.clone(),
                owner: rec.owner,
                status: rec.status,
                project_slug: rec.project_slug.clone(),
                last_summary: rec.last_summary.clone(),
                handback_requested: rec.handback_requested,
            };

            let existing = sessions.iter_mut().find(|s| {
                s.target_host == target_host
                    && ((s.managed.as_ref().is_some_and(|m| m.id == rec.id))
                        || (s.cli == rec_cli
                            && rec
                                .conv_id
                                .as_deref()
                                .is_some_and(|cid| s.session_id == cid)))
            });

            if let Some(entry) = existing {
                entry.managed = Some(meta);
                if entry.project_slug.is_none() {
                    entry.project_slug = rec.project_slug.clone();
                }
                if !rec.title.trim().is_empty() {
                    entry.title = rec.title.clone();
                }
                if entry.tmux_pane_id.is_none() && rec.tmux_pane.is_some() {
                    entry.tmux_pane_id = rec.tmux_pane.clone();
                    entry.tmux_window_id = rec.tmux_window.clone();
                }
                entry.updated_at_ms = entry.updated_at_ms.max(rec.updated_at_ms);
                entry.target_host = target_host;
                entry.target_host_name = target_host_name;
                entry.sandbox_id = rec.sandbox_id.clone();
                if is_remote || is_sandbox {
                    entry.is_live = entry.is_live || is_live;
                    if !rec.status.is_terminal() {
                        entry.status = disc_status;
                    }
                }
            } else {
                let sid = rec.conv_id.clone().unwrap_or_else(|| rec.id.clone());
                let title = if !rec.title.trim().is_empty() {
                    rec.title.clone()
                } else {
                    sid.clone()
                };
                sessions.push(DiscoveredCodingSession {
                    cli: rec_cli,
                    session_id: sid,
                    title,
                    cwd: rec.cwd.clone(),
                    status: disc_status,
                    is_live,
                    is_background_job: false,
                    bg_job_id: None,
                    pid: None,
                    tmux_session_id: None,
                    tmux_session_name: None,
                    tmux_window_id: rec.tmux_window.clone(),
                    tmux_window_name: None,
                    tmux_pane_id: rec.tmux_pane.clone(),
                    updated_at_ms: rec.updated_at_ms,
                    project_slug: rec.project_slug.clone(),
                    managed: Some(meta),
                    target_host,
                    target_host_name,
                    sandbox_id: rec.sandbox_id.clone(),
                });
            }
        }

        // Apply optional target filter.
        if let Some(ref tf) = parsed_filter {
            sessions.retain(|s| match tf {
                CodingTarget::Auto => true,
                CodingTarget::Sandbox => s.target_host == "sandbox" || s.sandbox_id.is_some(),
                CodingTarget::Local(host) if host.is_empty() => {
                    s.target_host == "local" || s.target_host.starts_with("local:")
                }
                CodingTarget::Local(host) => {
                    let wanted_target = filter_device_id
                        .as_deref()
                        .map(CodingTarget::format_local_device)
                        .unwrap_or_else(|| CodingTarget::format_local_device(host));
                    s.target_host == wanted_target
                        || s.target_host_name
                            .as_deref()
                            .is_some_and(|n| n.eq_ignore_ascii_case(host))
                }
            });
        }

        // Apply optional substring query filter.
        if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
            let needle = q.to_ascii_lowercase();
            sessions.retain(|s| discovery::matches_query(s, &needle));
        }

        // Deterministic sort: live first, priority status rank, newest first.
        sessions.sort_by(|a, b| {
            b.is_live
                .cmp(&a.is_live)
                .then_with(|| {
                    discovery::status_rank(a.status).cmp(&discovery::status_rank(b.status))
                })
                .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
                .then_with(|| a.session_id.cmp(&b.session_id))
        });

        if limit > 0 && sessions.len() > limit {
            sessions.truncate(limit);
        }

        Ok((sessions, warnings))
    }

    /// Read the clean final output report for an orchestrated session across
    /// `Local`, `RemoteNode` (enforcing `SEC-4` and preferring the server's
    /// cached `0600` artifact with fallback to `NodeRpc::CodingOutput`), and
    /// `Sandbox`.
    pub async fn read_output(
        &self,
        id: &str,
        tail: Option<usize>,
        auth: Option<NodeExecAuth>,
    ) -> Result<(String, Option<String>, bool)> {
        validate_managed_session_id(id)?;
        let rec = store::get_coding_session(&self.state_dir, id)?
            .ok_or_else(|| anyhow!("coding session `{id}` not found"))?;

        if let SessionBackend::RemoteNode { device_id } = session_backend_for(&rec) {
            let auth = self
                .require_human_node_auth(auth, "node.coding_output", Some(&device_id))
                .await?;
            if rec.last_output_path.is_some()
                && let Ok(read) = read_coding_output_artifact(&self.state_dir, id, tail)
            {
                return Ok((read.text, Some(read.last_output_path), read.truncated));
            }
            let nodes = self
                .nodes
                .as_ref()
                .ok_or_else(|| anyhow!("host node registry unavailable"))?;
            match nodes
                .call_rpc(
                    &device_id,
                    NodeRpc::CodingOutput {
                        session_id: rec.id.clone(),
                        tail,
                        auth: auth.clone(),
                    },
                    Some(&auth),
                    Duration::from_secs(10),
                )
                .await
            {
                Ok(NodeRpcResult::CodingOutput {
                    text,
                    last_output_path,
                    truncated,
                }) => return Ok((text, last_output_path, truncated)),
                Ok(NodeRpcResult::Error { code, message }) => {
                    bail!("host node `{device_id}` coding output failed ({code:?}): {message}")
                }
                Ok(other) => bail!("unexpected node reply for coding output: {other:?}"),
                Err(code) => bail!("host node `{device_id}` coding output failed: {code:?}"),
            }
        }

        let read = read_coding_output_artifact(&self.state_dir, id, tail)?;
        Ok((read.text, Some(read.last_output_path), read.truncated))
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

        if let SessionBackend::Sandbox { .. } = session_backend_for(rec) {
            let sandbox = self
                .sandbox
                .as_ref()
                .ok_or_else(|| anyhow!("sandbox backend is not configured"))?;
            let live_sb = {
                let pool = self
                    .pool
                    .lock()
                    .expect("coding session pool mutex is never poisoned");
                pool.sandboxes.get(&rec.id).cloned()
            }
            .ok_or_else(|| anyhow!("sandbox `{}` is no longer active", rec.id))?;
            let mut spec = live_sb.spec.clone();
            spec.resume_conv_id = Some(conv_id.clone());
            spec.claude_oauth_token = self.load_sandbox_claude_oauth_token(cli)?;
            let acp_transport = sandbox.open_acp(&spec, &live_sb.handle).await?;
            let spawn_cfg = DriverSpawnConfig {
                session_id: rec.id.clone(),
                cwd: live_sb.handle.worktree_path.clone(),
                model,
                resume_conv_id: Some(conv_id),
                coding_config: self.config.clone(),
                deny_policy: self.deny_policy.with_mandatory_node_exec_deny(),
            };
            let driver = match acp_transport {
                SandboxAcpTransport::LocalPlan(plan) => {
                    CodingDriver::spawn_from_plan(cli, &plan, spawn_cfg).await?
                }
                SandboxAcpTransport::RunnerStreams {
                    stdin,
                    stdout,
                    cancel,
                } => {
                    CodingDriver::spawn_from_streams(cli, stdin, stdout, cancel, spawn_cfg).await?
                }
            };
            let handle = Arc::new(ManagedSession::new(driver, rec.parent_turn_id));
            self.pool
                .lock()
                .expect("coding session pool mutex is never poisoned")
                .live
                .insert(rec.id.clone(), Arc::clone(&handle));
            return Ok(handle);
        }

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
                    tracing::warn!(
                        session_id = %id,
                        error_bytes = error_msg.len(),
                        "coding session reported an error"
                    );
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
                    tracing::warn!(
                        session_id = %id,
                        error_bytes = msg.len(),
                        "coding session turn failed"
                    );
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

    fn cancel_active_pty(&self, session_id: &str) {
        let tx = {
            let pool = self
                .pool
                .lock()
                .expect("coding session pool mutex is never poisoned");
            pool.active_ptys.get(session_id).map(|(_, tx)| tx.clone())
        };
        if let Some(tx) = tx {
            let _ = tx.send(true);
        }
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

impl PtyAttachBackend for CodingManager {
    fn reserve_pty<'a>(
        &'a self,
        session_id: &'a str,
    ) -> PtyBoxFuture<'a, std::result::Result<PtyReservation, PtyAttachError>> {
        Box::pin(async move {
            validate_managed_session_id(session_id)
                .map_err(|e| PtyAttachError::bad_request(format!("{e:#}")))?;
            let rec = store::get_coding_session(&self.state_dir, session_id)
                .map_err(|e| PtyAttachError::backend(format!("{e:#}")))?
                .ok_or_else(|| {
                    PtyAttachError::not_found(format!("coding session `{session_id}` not found"))
                })?;
            if !matches!(session_backend_for(&rec), SessionBackend::Sandbox { .. }) {
                return Err(PtyAttachError::bad_request(format!(
                    "interactive WSS PTY attach is only supported for sandbox sessions (session `{session_id}` target is `{}`)",
                    rec.target_host
                )));
            }
            if self.sandbox.is_none() {
                return Err(PtyAttachError::unavailable(
                    "sandbox backend is not configured",
                ));
            }
            if rec.owner == CodingSessionOwner::Transitioning {
                return Err(PtyAttachError::conflict(format!(
                    "coding session `{session_id}` is already transitioning"
                )));
            }

            let (attach_token, cancel_rx) = {
                let mut pool = self
                    .pool
                    .lock()
                    .expect("coding session pool mutex is never poisoned");
                if !pool.sandboxes.contains_key(session_id) {
                    return Err(PtyAttachError::not_found(format!(
                        "sandbox coding session `{session_id}` is not active"
                    )));
                }
                if pool.active_ptys.contains_key(session_id) {
                    return Err(PtyAttachError::conflict(format!(
                        "coding session `{session_id}` already has an active PTY attachment"
                    )));
                }
                pool.next_pty_token = pool.next_pty_token.wrapping_add(1);
                let token = pool.next_pty_token;
                let (cancel_tx, cancel_rx) = watch::channel(false);
                pool.active_ptys
                    .insert(session_id.to_string(), (token, cancel_tx));
                (token, cancel_rx)
            };

            let guard = ActivePtyGuard {
                pool: Arc::clone(&self.pool),
                session_id: session_id.to_string(),
                attach_token,
            };
            Ok(PtyReservation {
                cancel_rx: Some(cancel_rx),
                guard: Some(Box::new(guard)),
            })
        })
    }

    fn attach_pty<'a>(
        &'a self,
        session_id: &'a str,
        cols: u16,
        rows: u16,
        mut reservation: PtyReservation,
    ) -> PtyBoxFuture<'a, Result<PtySession>> {
        Box::pin(async move {
            // If a direct caller bypassed `reserve_pty`, atomically reserve a slot now
            // so concurrent attaches are ALWAYS rejected before mutating session state.
            if reservation.guard.is_none() {
                reservation = self
                    .reserve_pty(session_id)
                    .await
                    .map_err(|e| anyhow!("{e}"))?;
            }

            let rec = store::get_coding_session(&self.state_dir, session_id)?
                .ok_or_else(|| anyhow!("coding session `{session_id}` not found"))?;
            let sandbox = self
                .sandbox
                .as_ref()
                .ok_or_else(|| anyhow!("sandbox backend is not configured"))?;
            let live_sb = {
                let pool = self
                    .pool
                    .lock()
                    .expect("coding session pool mutex is never poisoned");
                pool.sandboxes.get(session_id).cloned()
            }
            .ok_or_else(|| anyhow!("sandbox coding session `{session_id}` is not active"))?;
            let claude_oauth_token = self.load_sandbox_claude_oauth_token(live_sb.spec.cli)?;

            let prev_owner = rec.owner;
            let prev_status = rec.status;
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

            // Flush/close active ACP driver to preserve `conv_id` before opening PTY.
            let flushed_conv_id = self.close_live_driver(&rec.id).await;
            let latest =
                store::get_coding_session(&self.state_dir, &rec.id)?.unwrap_or(rec.clone());
            let conv_id = match flushed_conv_id.or(latest.conv_id.clone()) {
                Some(cid) => cid,
                None => {
                    let _ = self
                        .store
                        .update_coding_session_state(
                            rec.id.clone(),
                            CodingSessionStateUpdate {
                                owner: Some(prev_owner),
                                status: Some(prev_status),
                                updated_at_ms: store::unix_timestamp_ms(),
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;
                    self.notify_state_changed();
                    bail!("sandbox coding session `{session_id}` has no CLI conversation ID yet");
                }
            };
            if let Err(err) = jump::validate_session_id(&conv_id) {
                let _ = self
                    .store
                    .update_coding_session_state(
                        rec.id.clone(),
                        CodingSessionStateUpdate {
                            owner: Some(prev_owner),
                            status: Some(prev_status),
                            updated_at_ms: store::unix_timestamp_ms(),
                            ..CodingSessionStateUpdate::default()
                        },
                    )
                    .await;
                self.notify_state_changed();
                return Err(err);
            }

            let mut spec = live_sb.spec.clone();
            spec.resume_conv_id = Some(conv_id.clone());
            spec.claude_oauth_token = claude_oauth_token;
            let pty = match sandbox.open_pty(&spec, &live_sb.handle, cols, rows).await {
                Ok(p) => p,
                Err(err) => {
                    let restored_status = if prev_owner == CodingSessionOwner::Orchestrator {
                        CodingSessionStatus::Idle
                    } else {
                        prev_status
                    };
                    let _ = self
                        .store
                        .update_coding_session_state(
                            rec.id.clone(),
                            CodingSessionStateUpdate {
                                conv_id: Some(Some(conv_id)),
                                owner: Some(prev_owner),
                                status: Some(restored_status),
                                last_error: Some(Some(format!("PTY attach failed: {err:#}"))),
                                updated_at_ms: store::unix_timestamp_ms(),
                                ..CodingSessionStateUpdate::default()
                            },
                        )
                        .await;
                    self.notify_state_changed();
                    return Err(err);
                }
            };

            let now_ms = store::unix_timestamp_ms();
            self.store
                .update_coding_session_state(
                    rec.id.clone(),
                    CodingSessionStateUpdate {
                        conv_id: Some(Some(conv_id)),
                        owner: Some(CodingSessionOwner::User),
                        status: Some(CodingSessionStatus::HandedOff),
                        handback_requested: Some(false),
                        handed_off_at_ms: Some(Some(now_ms)),
                        last_error: Some(None),
                        pending_question: Some(None),
                        updated_at_ms: now_ms,
                        ..CodingSessionStateUpdate::default()
                    },
                )
                .await?;
            self.notify_state_changed();
            Ok(pty.with_cancel_and_guard(reservation.cancel_rx, reservation.guard))
        })
    }
}

impl PtyAttachBackend for Arc<CodingManager> {
    fn reserve_pty<'a>(
        &'a self,
        session_id: &'a str,
    ) -> PtyBoxFuture<'a, std::result::Result<PtyReservation, PtyAttachError>> {
        (**self).reserve_pty(session_id)
    }

    fn attach_pty<'a>(
        &'a self,
        session_id: &'a str,
        cols: u16,
        rows: u16,
        reservation: PtyReservation,
    ) -> PtyBoxFuture<'a, Result<PtySession>> {
        (**self).attach_pty(session_id, cols, rows, reservation)
    }
}

fn effective_title(requested: Option<&str>, prompt: &str) -> String {
    requested
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|t| discovery::collapse_single_line(t, 120))
        .unwrap_or_else(|| discovery::collapse_single_line(prompt, 80))
}

#[allow(clippy::too_many_arguments)]
fn new_coding_record(
    id: String,
    cli: CodingCli,
    project_slug: Option<&str>,
    cwd: String,
    title: String,
    model: String,
    parent_turn_id: Option<u64>,
    target_host: String,
    sandbox_id: Option<String>,
    now_ms: i64,
) -> CodingSessionRecord {
    CodingSessionRecord {
        id,
        cli: cli.as_str().to_string(),
        conv_id: None,
        project_slug: project_slug
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        cwd,
        title,
        model,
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
        parent_turn_id,
        pending_question: None,
        last_output_path: None,
        target_host,
        sandbox_id,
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

pub(crate) fn build_elicitation_content(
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

    /// It would say that the sessions have completed, to a model that is about to go as well.
    #[tokio::test]
    async fn a_turn_does_not_wake_by_sessions_that_a_shutdown_puts_aside() {
        let dir = std::env::temp_dir().join(format!(
            "hey-computer-coding-aside-test-{}-{}",
            std::process::id(),
            store::unix_timestamp_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (store, _) = Store::open(&dir, &History::default()).unwrap();
        let mgr = CodingManager::new(
            store.clone(),
            CodingConfig::default(),
            dir.clone(),
            dir.clone(),
            6000,
            Policy::default(),
        );
        let now = store::unix_timestamp_ms();
        store
            .upsert_coding_session(CodingSessionRecord {
                id: "cs-aside".to_string(),
                cli: "agy".to_string(),
                conv_id: Some("conv-1".to_string()),
                project_slug: None,
                cwd: dir.to_string_lossy().into_owned(),
                title: "Put aside".to_string(),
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
            })
            .await
            .unwrap();
        mgr.pool.lock().unwrap().live.insert(
            "cs-aside".to_string(),
            Arc::new(ManagedSession {
                driver: AsyncMutex::new(None),
                cancel_tx: std::sync::Mutex::new(None),
                pending_elicitation: std::sync::Mutex::new(None),
                closed: AtomicBool::new(false),
                shutting_down: AtomicBool::new(false),
                parent_turn_id: None,
            }),
        );

        let ids = ["cs-aside".to_string()];
        let woke = tokio::time::timeout(Duration::from_millis(300), mgr.wait_until_finished(&ids));
        let (woke, ()) = tokio::join!(woke, mgr.shutdown_all());
        assert!(woke.is_err(), "the turn woke");
        let record = store::get_coding_session(&dir, "cs-aside")
            .unwrap()
            .unwrap();
        assert_eq!(record.status, CodingSessionStatus::Idle);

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

    #[tokio::test]
    async fn sandbox_claude_oauth_token_populated_in_daemon_and_rejects_symlinks() {
        use std::os::unix::fs::symlink;

        let dir = std::env::temp_dir().join(format!(
            "hey-computer-coding-sb-token-test-{}-{}",
            std::process::id(),
            store::unix_timestamp_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (store, _) = Store::open(&dir, &History::default()).unwrap();

        let mock_claude = dir.join("mock-claude-acp.sh");
        std::fs::write(
            &mock_claude,
            r#"#!/bin/sh
while IFS= read -r line; do
  rest="${line#*\"id\":}"
  id="${rest%%[!0-9]*}"
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*|*'"method":"session/load"'*|*'"method":"session/resume"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"33333333-4444-5555-6666-777777777777"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"33333333-4444-5555-6666-777777777777","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"SANDBOX_CLAUDE_OK"}}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
      ;;
    *'"method":"session/close"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
        )
        .unwrap();
        std::fs::set_permissions(&mock_claude, std::fs::Permissions::from_mode(0o755)).unwrap();

        let token_file = dir.join("claude-oauth-token");
        let tok_v1 = "sk-ant-daemon-secret-v1";
        std::fs::write(&token_file, format!("{tok_v1}\r\n")).unwrap();

        // Backend config deliberately has `claude_oauth_token_file: None` to simulate
        // `hc-sandbox-runner` running under `InaccessiblePaths = ["/var/lib/hey-computer"]`.
        let mut runner_sb_cfg = crate::config::SandboxConfig {
            enabled: true,
            state_root: dir.join("sandboxes"),
            caller_socket: dir.join("run/caller.sock"),
            runner_socket: dir.join("run/runner.sock"),
            allowed_repo_hosts: vec!["github.com".to_string()],
            claude_oauth_token_file: None,
            ..crate::config::SandboxConfig::default()
        };
        runner_sb_cfg.repos.insert(
            "demo".to_string(),
            crate::config::SandboxRepoConfig {
                url: "https://github.com/example/demo.git".to_string(),
                default_branch: Some("main".to_string()),
                credential_scope: CredentialScope::None,
            },
        );
        let fake_sb = Arc::new(
            sandbox::FakeSandboxBackend::new(runner_sb_cfg.clone())
                .with_acp_command(vec![mock_claude.to_string_lossy().into_owned()])
                .with_pty_command(vec![
                    "/bin/sh".to_string(),
                    "-c".to_string(),
                    "sleep 5".to_string(),
                ]),
        );

        let mut daemon_sb_cfg = runner_sb_cfg;
        daemon_sb_cfg.claude_oauth_token_file = Some(token_file.clone());
        let coding_cfg = CodingConfig {
            claude_acp_bin: mock_claude.to_string_lossy().into_owned(),
            claude_permission_mode: String::new(),
            sandbox: daemon_sb_cfg,
            ..CodingConfig::default()
        };

        let mgr = Arc::new(
            CodingManager::new(
                store.clone(),
                coding_cfg,
                dir.clone(),
                dir.clone(),
                6000,
                Policy::default(),
            )
            .with_sandbox(fake_sb.clone(), Arc::new(CallerTokenRegistry::new())),
        );

        // Agy must never load the Claude OAuth token even when configured.
        assert_eq!(
            mgr.load_sandbox_claude_oauth_token(CodingCli::Agy).unwrap(),
            None
        );

        // 1. start_sandbox_session populates SandboxSpec.claude_oauth_token from file.
        let rec = mgr
            .start_session_with_routing(
                StartCodingSessionParams {
                    cli: Some(CodingCli::Claude),
                    cwd: PathBuf::new(),
                    prompt: "Initial sandbox turn".to_string(),
                    project_slug: Some("demo".to_string()),
                    title: Some("Claude sandbox token test".to_string()),
                    model: None,
                    parent_turn_id: None,
                },
                StartRoutingContext {
                    target: Some("sandbox".to_string()),
                    repo: Some("demo".to_string()),
                    ..StartRoutingContext::default()
                },
            )
            .await
            .unwrap();
        let (views, timed_out) = mgr
            .wait_sessions(std::slice::from_ref(&rec.id), Some(Duration::from_secs(5)))
            .await
            .unwrap();
        assert!(!timed_out);
        assert_eq!(views[0].record.status, CodingSessionStatus::Idle);

        {
            let st = fake_sb.state.lock().unwrap();
            assert_eq!(st.prepared_specs.len(), 1);
            assert_eq!(
                st.prepared_specs[0].claude_oauth_token.as_deref(),
                Some(tok_v1)
            );
            assert_eq!(st.acp_specs.len(), 1);
            assert_eq!(st.acp_specs[0].claude_oauth_token.as_deref(), Some(tok_v1));
            assert_eq!(
                st.spawn_plans[0]
                    .env
                    .get("CLAUDE_CODE_OAUTH_TOKEN")
                    .map(String::as_str),
                Some(tok_v1)
            );
            // SEC-10: Debug formatting must never leak the token.
            assert!(!format!("{:?}", st.acp_specs[0]).contains(tok_v1));
            assert!(!format!("{:?}", st.spawn_plans[0]).contains(tok_v1));
        }
        {
            let pool = mgr.pool.lock().unwrap();
            assert_eq!(
                pool.sandboxes.get(&rec.id).unwrap().spec.claude_oauth_token,
                None,
                "LiveSandbox should not retain OAuth token in memory after start"
            );
        }

        // 2. Rotate token file -> attach_pty loads fresh token into SandboxSpec.
        let tok_v2 = "sk-ant-daemon-secret-v2";
        std::fs::write(&token_file, format!("{tok_v2}\n")).unwrap();
        let reservation = mgr.reserve_pty(&rec.id).await.unwrap();
        let mut pty = mgr.attach_pty(&rec.id, 80, 24, reservation).await.unwrap();
        {
            let st = fake_sb.state.lock().unwrap();
            assert_eq!(st.pty_specs.len(), 1);
            assert_eq!(st.pty_specs[0].claude_oauth_token.as_deref(), Some(tok_v2));
            assert!(!format!("{:?}", st.pty_specs[0]).contains(tok_v2));
        }
        pty.terminate().await;
        drop(pty);

        // 3. Rotate token file -> handback_with_auth loads fresh token into SandboxSpec.
        let tok_v3 = "sk-ant-daemon-secret-v3";
        std::fs::write(&token_file, format!("{tok_v3}\r\n")).unwrap();
        let handback = mgr.handback_with_auth(&rec.id, None, None).await.unwrap();
        assert_eq!(handback.session.owner, CodingSessionOwner::Orchestrator);
        assert_eq!(handback.session.status, CodingSessionStatus::Idle);
        {
            let st = fake_sb.state.lock().unwrap();
            assert_eq!(st.acp_specs.len(), 2);
            assert_eq!(st.acp_specs[1].claude_oauth_token.as_deref(), Some(tok_v3));
            assert_eq!(
                st.spawn_plans[1]
                    .env
                    .get("CLAUDE_CODE_OAUTH_TOKEN")
                    .map(String::as_str),
                Some(tok_v3)
            );
            assert!(!format!("{:?}", st.acp_specs[1]).contains(tok_v3));
        }

        // 4. Replace token file with symlink -> start_sandbox_session & attach_pty fail closed.
        let outside = dir.join("outside-token");
        std::fs::write(&outside, "sk-ant-symlink-secret\n").unwrap();
        std::fs::remove_file(&token_file).unwrap();
        symlink(&outside, &token_file).unwrap();

        let sym_start_err = mgr
            .start_session_with_routing(
                StartCodingSessionParams {
                    cli: Some(CodingCli::Claude),
                    cwd: PathBuf::new(),
                    prompt: "Should refuse symlink".to_string(),
                    project_slug: Some("demo".to_string()),
                    title: None,
                    model: None,
                    parent_turn_id: None,
                },
                StartRoutingContext {
                    target: Some("sandbox".to_string()),
                    repo: Some("demo".to_string()),
                    ..StartRoutingContext::default()
                },
            )
            .await
            .unwrap_err();
        let sym_start_msg = format!("{sym_start_err:#}");
        assert!(sym_start_msg.contains("symlink"), "{sym_start_msg}");
        assert!(!sym_start_msg.contains("sk-ant-symlink-secret"));

        let res2 = mgr.reserve_pty(&rec.id).await.unwrap();
        let sym_pty_err = mgr
            .attach_pty(&rec.id, 80, 24, res2)
            .await
            .err()
            .expect("symlinked token file must fail attach_pty");
        assert!(format!("{sym_pty_err:#}").contains("symlink"));
        // Session state must remain untouched (Orchestrator / Idle, not Transitioning).
        let still_idle = store::get_coding_session(&dir, &rec.id).unwrap().unwrap();
        assert_eq!(still_idle.owner, CodingSessionOwner::Orchestrator);
        assert_eq!(still_idle.status, CodingSessionStatus::Idle);

        mgr.shutdown_all().await;
        store.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
