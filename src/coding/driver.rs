//! Subprocess drivers for orchestrated coding-CLI sessions:
//! - [`AgyAcpDriver`]: `agy acp --process-per-session` over JSON-RPC 2.0 (default `~/.gemini`).
//! - [`ClaudeStreamDriver`]: `claude -p --input-format stream-json --output-format stream-json`.
//!
//! Both drivers strip internal `hey-computer` daemon env vars, inject recursion
//! depth (`HEY_COMPUTER_DEPTH=1`) and correlation IDs, and shut down cleanly so
//! SQLite / JSONL transcripts flush before interactive `tmux` takeover.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};

use crate::acp::{self, CallError, MAX_AGENT_LINE, RpcError, SessionEvent};
use crate::config::CodingConfig;
use crate::lines::{self, Line};
use crate::policy::Policy;

/// Env vars stripped from orchestrated `agy` processes so OAuth / `~/.gemini`
/// auth is used instead of the daemon's internal API-key proxy.
pub const AGY_STRIP_ENV: &[&str] = &[
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_GEMINI_BASE_URL",
    "HEY_COMPUTER_AGENT_TURN",
    "HEY_COMPUTER_SCHEDULE_ID",
];

/// Env vars stripped from orchestrated `claude` processes.
pub const CLAUDE_STRIP_ENV: &[&str] = &["HEY_COMPUTER_AGENT_TURN", "HEY_COMPUTER_SCHEDULE_ID"];

const STDERR_TAIL_BYTES: usize = 4096;
const AGY_RPC_TIMEOUT: Duration = Duration::from_secs(30);
const AGY_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
const AGY_WATCHDOG_INTERVAL: Duration = Duration::from_secs(10);
const AGY_IDLE_SILENCE_THRESHOLD: Duration = Duration::from_secs(30);
const AGY_IDLE_CONFIRMATIONS: u32 = 2;
const AGY_CANCEL_GRACE: Duration = Duration::from_secs(3);
const CLAUDE_EXIT_WAIT: Duration = Duration::from_secs(5);

/// Supported coding CLIs for orchestration, discovery, and jump-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodingCli {
    Agy,
    Claude,
}

impl CodingCli {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agy => "agy",
            Self::Claude => "claude",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "agy" | "antigravity" => Some(Self::Agy),
            "claude" | "claude-code" | "claude_code" => Some(Self::Claude),
            _ => None,
        }
    }
}

impl fmt::Display for CodingCli {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Configuration required to spawn or resume a coding-CLI driver.
#[derive(Debug, Clone)]
pub struct DriverSpawnConfig {
    /// Orchestrated `hey-computer` session ID (injected as `HEY_COMPUTER_ORCHESTRATED_SESSION_ID`).
    pub session_id: String,
    /// Working directory for the coding CLI.
    pub cwd: PathBuf,
    /// Optional explicit model override.
    pub model: Option<String>,
    /// Existing CLI conversation UUID to resume (on handback or daemon restart).
    pub resume_conv_id: Option<String>,
    /// `[coding]` settings from `config.toml`.
    pub coding_config: CodingConfig,
    /// Shell deny policy (`permissions.deny`) enforced on ACP `session/request_permission`.
    pub deny_policy: Policy,
}

/// Result returned when one orchestrated coding turn finishes.
#[derive(Debug, Clone, PartialEq)]
pub struct DriverTurnOutput {
    pub conv_id: Option<String>,
    pub text: String,
    pub title: Option<String>,
    pub stop_reason: Option<String>,
    pub is_error: bool,
    pub total_cost_usd: Option<f64>,
}

/// Unified driver handle over `agy acp` and `claude -p stream-json`.
pub enum CodingDriver {
    Agy(AgyAcpDriver),
    Claude(ClaudeStreamDriver),
}

impl CodingDriver {
    /// Spawn a new or resumed driver for `cli`.
    pub async fn spawn(cli: CodingCli, cfg: DriverSpawnConfig) -> Result<Self> {
        match cli {
            CodingCli::Agy => Ok(Self::Agy(AgyAcpDriver::spawn(cfg).await?)),
            CodingCli::Claude => Ok(Self::Claude(ClaudeStreamDriver::spawn(cfg)?)),
        }
    }

    pub fn cli(&self) -> CodingCli {
        match self {
            Self::Agy(_) => CodingCli::Agy,
            Self::Claude(_) => CodingCli::Claude,
        }
    }

    pub fn conv_id(&self) -> Option<&str> {
        match self {
            Self::Agy(d) => Some(d.conv_id()),
            Self::Claude(d) => d.conv_id(),
        }
    }

    /// Execute one prompt turn and wait until completion (or cancellation).
    pub async fn send_turn(
        &mut self,
        prompt: &str,
        cancel: Option<oneshot::Receiver<()>>,
    ) -> Result<DriverTurnOutput> {
        match self {
            Self::Agy(d) => d.send_turn(prompt, cancel).await,
            Self::Claude(d) => d.send_turn(prompt, cancel).await,
        }
    }

    /// Best-effort cancellation of an in-flight turn (no-op for Claude stdin driver).
    pub fn cancel_turn(&self) {
        if let Self::Agy(d) = self {
            d.cancel_turn();
        }
    }

    /// Cleanly close the driver so SQLite / JSONL state flushes before takeover or exit.
    pub async fn close(self) {
        match self {
            Self::Agy(d) => d.close().await,
            Self::Claude(d) => d.close().await,
        }
    }
}

/// Build the `agy acp --process-per-session` child [`Command`] with verified env hygiene.
pub fn build_agy_command(cfg: &DriverSpawnConfig) -> Command {
    let bin = if cfg.coding_config.agy_bin.trim().is_empty() {
        "agy"
    } else {
        cfg.coding_config.agy_bin.trim()
    };
    let mut cmd = Command::new(bin);
    cmd.args(["acp", "--process-per-session"])
        .current_dir(&cfg.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    for key in AGY_STRIP_ENV {
        cmd.env_remove(key);
    }
    cmd.env("HEY_COMPUTER_DEPTH", "1")
        .env("HEY_COMPUTER_ORCHESTRATED_SESSION_ID", &cfg.session_id);
    if let Some(tmux_tmpdir) = crate::context::detect_tmux_tmpdir() {
        cmd.env("TMUX_TMPDIR", tmux_tmpdir);
    }
    cmd
}

/// Build the `claude -p --input-format stream-json --output-format stream-json`
/// child [`Command`] with verified flags and env hygiene.
pub fn build_claude_command(cfg: &DriverSpawnConfig) -> Command {
    let bin = if cfg.coding_config.claude_bin.trim().is_empty() {
        "claude"
    } else {
        cfg.coding_config.claude_bin.trim()
    };
    let perm_mode = if cfg.coding_config.claude_permission_mode.trim().is_empty() {
        "auto"
    } else {
        cfg.coding_config.claude_permission_mode.trim()
    };
    let mut cmd = Command::new(bin);
    cmd.args([
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--system-prompt-snapshot",
        "off",
        "--permission-mode",
        perm_mode,
    ]);
    if let Some(sid) = cfg
        .resume_conv_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        cmd.args(["--resume", sid]);
    }
    if let Some(model) = cfg
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        cmd.args(["--model", model]);
    }
    cmd.current_dir(&cfg.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    for key in CLAUDE_STRIP_ENV {
        cmd.env_remove(key);
    }
    cmd.env(
        "CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS",
        cfg.coding_config.claude_bg_wait_ceiling_ms.to_string(),
    )
    .env("HEY_COMPUTER_DEPTH", "1")
    .env("HEY_COMPUTER_ORCHESTRATED_SESSION_ID", &cfg.session_id);
    if let Some(tmux_tmpdir) = crate::context::detect_tmux_tmpdir() {
        cmd.env("TMUX_TMPDIR", tmux_tmpdir);
    }
    cmd
}

// ---------------------------------------------------------------------------
// AgyAcpDriver (`agy 1.5.21` ACP over stdio)
// ---------------------------------------------------------------------------

type PendingMap = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, CallError>>>>>;
type SessionSubMap = Arc<Mutex<HashMap<String, (u64, mpsc::UnboundedSender<SessionEvent>)>>>;

/// Unified ACP driver for `agy acp --process-per-session` targeting the user's
/// default `~/.gemini` directory so sessions persist for `agy --resume <uuid>`.
pub struct AgyAcpDriver {
    child: Child,
    pgid: Option<i32>,
    out: Option<mpsc::UnboundedSender<String>>,
    pending: PendingMap,
    sessions: SessionSubMap,
    next_id: Arc<AtomicU64>,
    next_sub: Arc<AtomicU64>,
    stderr_tail: Arc<Mutex<String>>,
    conv_id: String,
    model: Option<String>,
    deny_policy: Policy,
    max_turn_secs: u64,
    max_tool_calls: usize,
    max_turn_override: Option<Duration>,
    watchdog_interval: Duration,
    idle_silence_threshold: Duration,
    agy_dir_override: Option<PathBuf>,
}

impl AgyAcpDriver {
    /// Spawn `agy acp --process-per-session`, perform the `initialize` →
    /// `session/new` (or `session/resume`) handshake, and apply `session/set_model`
    /// when a non-default model is configured.
    pub async fn spawn(cfg: DriverSpawnConfig) -> Result<Self> {
        let mut cmd = build_agy_command(&cfg);
        let mut child = cmd
            .spawn()
            .with_context(|| format!("spawning `{}` acp", cfg.coding_config.agy_bin))?;
        let pgid = child.id().and_then(|id| i32::try_from(id).ok());

        let stdin = child.stdin.take().context("agy acp missing stdin")?;
        let stdout = child.stdout.take().context("agy acp missing stdout")?;
        let stderr = child.stderr.take().context("agy acp missing stderr")?;

        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            let mut stdin = stdin;
            while let Some(line) = out_rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err()
                    || stdin.write_all(b"\n").await.is_err()
                    || stdin.flush().await.is_err()
                {
                    break;
                }
            }
        });

        let stderr_tail = Arc::new(Mutex::new(String::new()));
        tokio::spawn(drain_stderr_lossy(
            BufReader::new(stderr),
            Arc::clone(&stderr_tail),
            "coding-agy",
        ));

        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let sessions: SessionSubMap = Arc::new(Mutex::new(HashMap::new()));
        tokio::spawn(agy_read_loop(
            BufReader::new(stdout),
            Arc::clone(&pending),
            Arc::clone(&sessions),
            out_tx.clone(),
        ));

        let mut driver = Self {
            child,
            pgid,
            out: Some(out_tx),
            pending,
            sessions,
            next_id: Arc::new(AtomicU64::new(1)),
            next_sub: Arc::new(AtomicU64::new(1)),
            stderr_tail,
            conv_id: String::new(),
            model: cfg
                .model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
            deny_policy: cfg.deny_policy.clone(),
            max_turn_secs: cfg.coding_config.max_turn_secs,
            max_tool_calls: cfg.coding_config.max_tool_calls,
            max_turn_override: None,
            watchdog_interval: AGY_WATCHDOG_INTERVAL,
            idle_silence_threshold: AGY_IDLE_SILENCE_THRESHOLD,
            agy_dir_override: None,
        };

        // 1. initialize
        driver
            .call(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientInfo": {
                        "name": "hey-computer-coding",
                        "version": "0.1.0",
                    }
                }),
                AGY_RPC_TIMEOUT,
            )
            .await
            .map_err(|e| driver.annotate_error("agy initialize failed", e))?;

        let cwd_str = cfg.cwd.to_string_lossy().into_owned();

        // 2. session/new or session/resume (0 replay)
        let conv_id = if let Some(sid) = cfg
            .resume_conv_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let res = driver
                .call(
                    "session/resume",
                    json!({
                        "sessionId": sid,
                        "cwd": cwd_str,
                        "mcpServers": [],
                    }),
                    AGY_RPC_TIMEOUT,
                )
                .await
                .map_err(|e| driver.annotate_error("agy session/resume failed", e))?;
            res.get("sessionId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(sid)
                .to_string()
        } else {
            let res = driver
                .call(
                    "session/new",
                    json!({
                        "cwd": cwd_str,
                        "mcpServers": [],
                    }),
                    AGY_RPC_TIMEOUT,
                )
                .await
                .map_err(|e| driver.annotate_error("agy session/new failed", e))?;
            res.get("sessionId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .ok_or_else(|| anyhow!("agy session/new returned no sessionId: {res}"))?
        };
        driver.conv_id = conv_id;

        // 3. Apply model (required on BOTH new and resume, since session/resume
        //    resets currentModelId to default!).
        if let Some(model_id) = driver.model.clone() {
            driver
                .call(
                    "session/set_model",
                    json!({
                        "sessionId": driver.conv_id,
                        "modelId": model_id,
                    }),
                    AGY_RPC_TIMEOUT,
                )
                .await
                .map_err(|e| driver.annotate_error("agy session/set_model failed", e))?;
        }

        Ok(driver)
    }

    pub fn conv_id(&self) -> &str {
        &self.conv_id
    }

    pub fn conversation_id(&self) -> Option<&str> {
        (!self.conv_id.is_empty()).then_some(self.conv_id.as_str())
    }

    #[doc(hidden)]
    pub fn set_watchdog_for_test(
        &mut self,
        watchdog_interval: Duration,
        idle_silence_threshold: Duration,
        agy_dir_override: Option<PathBuf>,
    ) {
        self.watchdog_interval = watchdog_interval;
        self.idle_silence_threshold = idle_silence_threshold;
        self.agy_dir_override = agy_dir_override;
    }

    #[doc(hidden)]
    pub fn set_caps_for_test(&mut self, max_turn: Option<Duration>, max_tool_calls: usize) {
        self.max_turn_override = max_turn;
        self.max_tool_calls = max_tool_calls;
    }

    /// Extract a title from an ACP `session_info_update` notification payload.
    pub fn extract_session_info_title(update: &Value) -> Option<String> {
        if update.get("sessionUpdate").and_then(Value::as_str) != Some("session_info_update") {
            return None;
        }
        update
            .get("title")
            .or_else(|| update.get("info").and_then(|i| i.get("title")))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    }

    /// Execute one `session/prompt` turn, collecting `agent_message_chunk` text
    /// deltas and `session_info_update` titles until `session/prompt` returns.
    pub async fn send_turn(
        &mut self,
        prompt: &str,
        mut cancel: Option<oneshot::Receiver<()>>,
    ) -> Result<DriverTurnOutput> {
        let mut sub = self.subscribe(&self.conv_id);
        let mut prompt_rx = self.start_call(
            "session/prompt",
            json!({
                "sessionId": self.conv_id,
                "prompt": [{"type": "text", "text": prompt}],
            }),
        );

        let mut text = String::new();
        let mut title: Option<String> = None;
        let mut cancelled = false;
        let mut abort_reason: Option<String> = None;
        let turn_started = tokio::time::Instant::now();
        let mut last_activity = turn_started;
        let mut idle_confirmations: u32 = 0;
        let mut seen_tool_calls: HashSet<String> = HashSet::new();
        let mut tool_call_count: usize = 0;
        let max_tool_calls = (self.max_tool_calls > 0).then_some(self.max_tool_calls);
        let turn_limit: Option<Duration> = self
            .max_turn_override
            .or_else(|| (self.max_turn_secs > 0).then(|| Duration::from_secs(self.max_turn_secs)));
        let mut turn_deadline: Option<std::pin::Pin<Box<tokio::time::Sleep>>> =
            turn_limit.map(|d| Box::pin(tokio::time::sleep(d)));
        let mut watchdog = tokio::time::interval_at(
            tokio::time::Instant::now() + self.watchdog_interval,
            self.watchdog_interval,
        );
        watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut cancel_deadline: Option<std::pin::Pin<Box<tokio::time::Sleep>>> = None;

        let prompt_result = loop {
            tokio::select! {
                res = &mut prompt_rx => {
                    break match res {
                        Ok(inner) => inner,
                        Err(_) => Err(CallError::Closed),
                    };
                }
                event = sub.rx.recv() => {
                    match event {
                        Some(SessionEvent::Update(update)) => {
                            last_activity = tokio::time::Instant::now();
                            idle_confirmations = 0;
                            if !cancelled
                                && let Some(limit) = turn_limit
                                && turn_started.elapsed() >= limit
                            {
                                tracing::warn!(
                                    "agy coding session {} exceeded max_turn_secs ({:.1}s); cancelling turn",
                                    self.conv_id,
                                    limit.as_secs_f64()
                                );
                                abort_reason = Some(format!(
                                    "orchestrated agy turn exceeded coding.max_turn_secs ({}s)",
                                    limit.as_secs()
                                ));
                                cancelled = true;
                                self.cancel_turn();
                                cancel_deadline = Some(Box::pin(tokio::time::sleep(AGY_CANCEL_GRACE)));
                                continue;
                            }
                            if let Some(delta) = acp::chunk_text(&update) {
                                text.push_str(delta);
                            }
                            if let Some(t) = Self::extract_session_info_title(&update) {
                                title = Some(t);
                            }
                            if !cancelled
                                && update.get("sessionUpdate").and_then(Value::as_str)
                                    == Some("tool_call")
                            {
                                count_agy_tool_call(
                                    &mut seen_tool_calls,
                                    &mut tool_call_count,
                                    &update,
                                );
                                if let Some(limit) = max_tool_calls
                                    && tool_call_count > limit
                                {
                                    tracing::warn!(
                                        "agy coding session {} exceeded coding.max_tool_calls ({limit}); cancelling turn",
                                        self.conv_id
                                    );
                                    abort_reason = Some(format!(
                                        "orchestrated agy turn exceeded coding.max_tool_calls ({limit})"
                                    ));
                                    cancelled = true;
                                    self.cancel_turn();
                                    cancel_deadline =
                                        Some(Box::pin(tokio::time::sleep(AGY_CANCEL_GRACE)));
                                }
                            }
                        }
                        Some(SessionEvent::Permission { id, params }) => {
                            last_activity = tokio::time::Instant::now();
                            idle_confirmations = 0;
                            if cancelled {
                                self.respond(id, json!({"outcome": {"outcome": "cancelled"}}));
                                continue;
                            }
                            if let Some(limit) = turn_limit
                                && turn_started.elapsed() >= limit
                            {
                                tracing::warn!(
                                    "agy coding session {} exceeded max_turn_secs ({:.1}s) at permission request; cancelling turn",
                                    self.conv_id,
                                    limit.as_secs_f64()
                                );
                                self.respond(id, json!({"outcome": {"outcome": "cancelled"}}));
                                abort_reason = Some(format!(
                                    "orchestrated agy turn exceeded coding.max_turn_secs ({}s)",
                                    limit.as_secs()
                                ));
                                cancelled = true;
                                self.cancel_turn();
                                cancel_deadline = Some(Box::pin(tokio::time::sleep(AGY_CANCEL_GRACE)));
                                continue;
                            }
                            if let Some(tc) = params.get("toolCall") {
                                count_agy_tool_call(&mut seen_tool_calls, &mut tool_call_count, tc);
                            }
                            if let Some(limit) = max_tool_calls
                                && tool_call_count > limit
                            {
                                tracing::warn!(
                                    "agy coding session {} exceeded coding.max_tool_calls ({limit}) at permission request; cancelling turn",
                                    self.conv_id
                                );
                                self.respond(id, json!({"outcome": {"outcome": "cancelled"}}));
                                abort_reason = Some(format!(
                                    "orchestrated agy turn exceeded coding.max_tool_calls ({limit})"
                                ));
                                cancelled = true;
                                self.cancel_turn();
                                cancel_deadline = Some(Box::pin(tokio::time::sleep(AGY_CANCEL_GRACE)));
                                continue;
                            }
                            let denied_word = acp::permission_command(&params)
                                .and_then(|cmd| self.deny_policy.denied_word(&cmd));
                            let outcome = if let Some(word) = denied_word {
                                tracing::warn!(
                                    "agy coding session {}: refused permission request for denied command `{word}`",
                                    self.conv_id
                                );
                                acp::permission_outcome(
                                    &params,
                                    &["reject_once", "reject_always", "reject"],
                                )
                            } else {
                                acp::permission_outcome(
                                    &params,
                                    &["allow_once", "allow_always", "allow"],
                                )
                            };
                            self.respond(id, outcome);
                        }
                        None => {
                            // Stream closed; wait briefly for prompt_rx to report Closed or final reply.
                            break match tokio::time::timeout(Duration::from_secs(1), &mut prompt_rx).await {
                                Ok(Ok(inner)) => inner,
                                _ => Err(CallError::Closed),
                            };
                        }
                    }
                }
                _ = async {
                    match cancel.as_mut() {
                        Some(rx) => {
                            let _ = rx.await;
                        }
                        None => std::future::pending::<()>().await,
                    }
                }, if !cancelled => {
                    cancelled = true;
                    self.cancel_turn();
                    cancel_deadline = Some(Box::pin(tokio::time::sleep(AGY_CANCEL_GRACE)));
                }
                _ = async {
                    match turn_deadline.as_mut() {
                        Some(sleep) => sleep.as_mut().await,
                        None => std::future::pending::<()>().await,
                    }
                }, if !cancelled && turn_deadline.is_some() => {
                    let limit = turn_limit.unwrap_or_default();
                    tracing::warn!(
                        "agy coding session {} exceeded max_turn_secs ({:.1}s); cancelling turn",
                        self.conv_id,
                        limit.as_secs_f64()
                    );
                    abort_reason = Some(format!(
                        "orchestrated agy turn exceeded coding.max_turn_secs ({}s)",
                        limit.as_secs()
                    ));
                    cancelled = true;
                    self.cancel_turn();
                    cancel_deadline = Some(Box::pin(tokio::time::sleep(AGY_CANCEL_GRACE)));
                }
                _ = async {
                    match cancel_deadline.as_mut() {
                        Some(sleep) => sleep.as_mut().await,
                        None => std::future::pending::<()>().await,
                    }
                }, if cancelled && cancel_deadline.is_some() => {
                    tracing::warn!(
                        "agy session {} did not reply to session/prompt after session/cancel; aborting wait",
                        self.conv_id
                    );
                    break Err(CallError::Closed);
                }
                _ = watchdog.tick() => {
                    match self.child.try_wait() {
                        Ok(Some(status)) => {
                            // Child exited: give prompt_rx a tiny window in case the final reply raced with exit.
                            break match tokio::time::timeout(Duration::from_millis(100), &mut prompt_rx).await {
                                Ok(Ok(inner)) => inner,
                                Ok(Err(_)) => Err(CallError::Closed),
                                Err(_) => {
                                    tracing::warn!(
                                        "agy child exited ({status}) without replying to session/prompt"
                                    );
                                    Err(CallError::Closed)
                                }
                            };
                        }
                        Ok(None) => {}
                        Err(e) => {
                            tracing::debug!("agy try_wait error: {e}");
                        }
                    }

                    if last_activity.elapsed() >= self.idle_silence_threshold
                        && let Some(conv_id) = self.conversation_id().map(ToOwned::to_owned)
                    {
                        let dir_override = self.agy_dir_override.clone();
                        let conv_for_query = conv_id.clone();
                        let is_idle = tokio::task::spawn_blocking(move || match dir_override {
                            Some(dir) => crate::coding::discovery::is_agy_conversation_idle_in(
                                &dir,
                                &conv_for_query,
                            ),
                            None => crate::coding::discovery::is_agy_conversation_idle(&conv_for_query),
                        })
                        .await
                        .ok()
                        .flatten();

                        if is_idle == Some(true) {
                            idle_confirmations += 1;
                            if idle_confirmations >= AGY_IDLE_CONFIRMATIONS {
                                tracing::warn!(
                                    "agy session {conv_id} is idle in conversation_summaries.db with no prompt reply; synthesizing turn completion"
                                );
                                break Ok(Value::Null);
                            }
                        } else {
                            idle_confirmations = 0;
                        }
                    } else {
                        idle_confirmations = 0;
                    }
                }
            }
        };

        // Drain any trailing buffered updates already in the channel.
        while let Ok(ev) = sub.rx.try_recv() {
            if let SessionEvent::Update(update) = ev {
                if let Some(delta) = acp::chunk_text(&update) {
                    text.push_str(delta);
                }
                if let Some(t) = Self::extract_session_info_title(&update) {
                    title = Some(t);
                }
            }
        }

        if let Some(reason) = abort_reason {
            return Err(anyhow!(reason));
        }

        match prompt_result {
            Ok(val) => {
                let stop_reason = val
                    .get("stopReason")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
                Ok(DriverTurnOutput {
                    conv_id: Some(self.conv_id.clone()),
                    text: text.trim().to_string(),
                    title,
                    stop_reason,
                    is_error: false,
                    total_cost_usd: None,
                })
            }
            Err(e) => Err(self.annotate_error("agy session/prompt failed", e)),
        }
    }

    pub fn cancel_turn(&self) {
        if !self.conv_id.is_empty() {
            self.notify("session/cancel", json!({"sessionId": self.conv_id}));
        }
    }

    /// Cleanly close the ACP session (`session/cancel` → `session/close`) so
    /// the worker flushes SQLite and releases `presence/<uuid>.lock`.
    pub async fn close(mut self) {
        if !self.conv_id.is_empty() {
            self.notify("session/cancel", json!({"sessionId": self.conv_id}));
            let _ = self
                .call(
                    "session/close",
                    json!({"sessionId": self.conv_id}),
                    AGY_CLOSE_TIMEOUT,
                )
                .await;
        }
        // Drop outbound writer so child stdin sees EOF.
        self.out.take();
        if tokio::time::timeout(Duration::from_secs(3), self.child.wait())
            .await
            .is_err()
        {
            kill_pgid(self.pgid, libc::SIGTERM);
            if tokio::time::timeout(Duration::from_secs(2), self.child.wait())
                .await
                .is_err()
            {
                kill_pgid(self.pgid, libc::SIGKILL);
                let _ = self.child.wait().await;
            }
        }
    }

    fn subscribe(&self, session: &str) -> AgySubscription {
        let token = self.next_sub.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        if let Ok(mut map) = self.sessions.lock() {
            map.insert(session.to_string(), (token, tx));
        }
        AgySubscription {
            session: session.to_string(),
            token,
            rx,
            sessions: Arc::clone(&self.sessions),
        }
    }

    fn start_call(
        &self,
        method: &str,
        params: Value,
    ) -> oneshot::Receiver<Result<Value, CallError>> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        if let Ok(mut pending) = self.pending.lock() {
            pending.insert(id, tx);
        }
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let sent = self
            .out
            .as_ref()
            .is_some_and(|out| out.send(line.to_string()).is_ok());
        if !sent
            && let Ok(mut pending) = self.pending.lock()
            && let Some(tx) = pending.remove(&id)
        {
            let _ = tx.send(Err(CallError::Closed));
        }
        rx
    }

    async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        let rx = self.start_call(method, params);
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(CallError::Closed),
            Err(_) => Err(CallError::Timeout(timeout)),
        }
    }

    fn notify(&self, method: &str, params: Value) {
        if let Some(out) = &self.out {
            let line = json!({"jsonrpc": "2.0", "method": method, "params": params});
            let _ = out.send(line.to_string());
        }
    }

    fn respond(&self, id: Value, result: Value) {
        if let Some(out) = &self.out {
            let line = json!({"jsonrpc": "2.0", "id": id, "result": result});
            let _ = out.send(line.to_string());
        }
    }

    fn annotate_error(&self, context: &str, err: CallError) -> anyhow::Error {
        let tail = self
            .stderr_tail
            .lock()
            .map(|t| last_lines(t.trim(), 3))
            .unwrap_or_default();
        if tail.is_empty() {
            anyhow!("{context}: {err}")
        } else {
            anyhow!("{context}: {err} (stderr: {tail})")
        }
    }
}

impl Drop for AgyAcpDriver {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            kill_pgid(self.pgid, libc::SIGKILL);
        }
    }
}

struct AgySubscription {
    session: String,
    token: u64,
    rx: mpsc::UnboundedReceiver<SessionEvent>,
    sessions: SessionSubMap,
}

impl Drop for AgySubscription {
    fn drop(&mut self) {
        if let Ok(mut map) = self.sessions.lock()
            && map
                .get(&self.session)
                .is_some_and(|(tok, _)| *tok == self.token)
        {
            map.remove(&self.session);
        }
    }
}

fn count_agy_tool_call(seen: &mut HashSet<String>, count: &mut usize, tool_call: &Value) {
    match acp::tool_call_id(tool_call) {
        Some(id) => {
            if seen.insert(id.to_string()) {
                *count += 1;
            }
        }
        None => {
            *count += 1;
        }
    }
}

async fn agy_read_loop<R: tokio::io::AsyncBufRead + Unpin>(
    mut reader: R,
    pending: PendingMap,
    sessions: SessionSubMap,
    out: mpsc::UnboundedSender<String>,
) {
    loop {
        let line = match lines::read(&mut reader, MAX_AGENT_LINE).await {
            Ok(Line::Text(line)) => line,
            Ok(Line::Eof) => break,
            Ok(Line::TooLong(n)) => {
                tracing::warn!("coding-agy: skipped {n}-byte line");
                continue;
            }
            Ok(Line::NotUtf8) => {
                tracing::warn!("coding-agy: skipped non-UTF-8 line");
                continue;
            }
            Err(e) => {
                tracing::debug!("coding-agy read error: {e}");
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(Value::Object(map)) => Value::Object(map),
            _ => continue,
        };
        agy_dispatch(message, &pending, &sessions, &out);
    }

    if let Ok(mut pending) = pending.lock() {
        for (_, tx) in pending.drain() {
            let _ = tx.send(Err(CallError::Closed));
        }
    }
    if let Ok(mut map) = sessions.lock() {
        map.clear();
    }
}

fn agy_dispatch(
    message: Value,
    pending: &PendingMap,
    sessions: &SessionSubMap,
    out: &mpsc::UnboundedSender<String>,
) {
    let method = message.get("method").and_then(Value::as_str);
    let id = message.get("id").cloned().filter(|v| !v.is_null());

    match (method, id) {
        (Some(method), Some(id)) => {
            if method == "session/request_permission" {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                let session = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let delivered = sessions
                    .lock()
                    .ok()
                    .and_then(|map| map.get(session).map(|(_, tx)| tx.clone()))
                    .is_some_and(|tx| {
                        tx.send(SessionEvent::Permission {
                            id: id.clone(),
                            params,
                        })
                        .is_ok()
                    });
                if !delivered {
                    let reply = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {"outcome": {"outcome": "cancelled"}},
                    });
                    let _ = out.send(reply.to_string());
                }
            } else {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": format!("{method} is not supported")},
                });
                let _ = out.send(reply.to_string());
            }
        }
        (Some(method), None) => {
            if method == "session/update"
                && let Some(params) = message.get("params")
            {
                let session = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let update = params.get("update").cloned().unwrap_or(Value::Null);
                if let Some(tx) = sessions
                    .lock()
                    .ok()
                    .and_then(|map| map.get(session).map(|(_, tx)| tx.clone()))
                {
                    let _ = tx.send(SessionEvent::Update(update));
                }
            }
        }
        (None, Some(id)) => {
            let Some(num_id) = id
                .as_u64()
                .or_else(|| id.as_str().and_then(|s| s.parse().ok()))
            else {
                return;
            };
            let Some(tx) = pending.lock().ok().and_then(|mut p| p.remove(&num_id)) else {
                return;
            };
            let res = match message.get("error") {
                Some(err) => Err(CallError::Rpc(RpcError {
                    code: err.get("code").and_then(Value::as_i64).unwrap_or(0),
                    message: err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error")
                        .to_string(),
                    data: err.get("data").cloned(),
                })),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = tx.send(res);
        }
        (None, None) => {}
    }
}

// ---------------------------------------------------------------------------
// ClaudeStreamDriver (`claude 2.1.333` native `stream-json`)
// ---------------------------------------------------------------------------

/// Parsed event from one line of `claude -p --output-format stream-json`.
#[derive(Debug, Clone, PartialEq)]
pub enum ClaudeStreamEvent {
    /// `type == "system"`, `subtype == "init"` carrying the conversation UUID.
    Init {
        session_id: String,
        model: Option<String>,
    },
    /// Streaming text delta from `stream_event` → `content_block_delta` → `text_delta`.
    TextDelta {
        text: String,
        session_id: Option<String>,
    },
    /// Full assistant message (`type == "assistant"`).
    AssistantMessage {
        text: String,
        session_id: Option<String>,
    },
    /// Turn completion record (`type == "result"`).
    Result {
        result: String,
        is_error: bool,
        session_id: Option<String>,
        total_cost_usd: Option<f64>,
        subtype: Option<String>,
    },
    /// Any recognized or unknown non-fatal event (e.g. `rate_limit_event`,
    /// `system/status`, `user`, `tool_progress`, etc.).
    Ignored {
        event_type: String,
        session_id: Option<String>,
    },
}

/// Format one user turn line for `claude -p --input-format stream-json`.
pub fn format_claude_user_turn(prompt: &str) -> String {
    json!({
        "type": "user",
        "message": {
            "role": "user",
            "content": prompt,
        },
        "parent_tool_use_id": null,
    })
    .to_string()
}

/// Parse one NDJSON stdout line emitted by `claude -p --output-format stream-json`.
///
/// Unknown `type` values (such as `rate_limit_event`) and unknown `system`
/// subtypes (such as `status`) are gracefully returned as [`ClaudeStreamEvent::Ignored`]
/// rather than errors. Returns `None` only for empty or non-JSON lines.
pub fn parse_claude_stream_line(line: &str) -> Option<ClaudeStreamEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    let obj = val.as_object()?;
    let event_type = obj.get("type").and_then(Value::as_str)?;
    let session_id = obj
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    match event_type {
        "system" => {
            let subtype = obj.get("subtype").and_then(Value::as_str).unwrap_or("");
            if subtype == "init"
                && let Some(sid) = session_id
            {
                let model = obj
                    .get("model")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                return Some(ClaudeStreamEvent::Init {
                    session_id: sid,
                    model,
                });
            }
            Some(ClaudeStreamEvent::Ignored {
                event_type: if subtype.is_empty() {
                    "system".to_string()
                } else {
                    format!("system/{subtype}")
                },
                session_id,
            })
        }
        "stream_event" => {
            if let Some(ev) = obj.get("event").and_then(Value::as_object)
                && ev.get("type").and_then(Value::as_str) == Some("content_block_delta")
                && let Some(delta) = ev.get("delta").and_then(Value::as_object)
                && delta.get("type").and_then(Value::as_str) == Some("text_delta")
                && let Some(text) = delta.get("text").and_then(Value::as_str)
            {
                return Some(ClaudeStreamEvent::TextDelta {
                    text: text.to_string(),
                    session_id,
                });
            }
            Some(ClaudeStreamEvent::Ignored {
                event_type: "stream_event".to_string(),
                session_id,
            })
        }
        "assistant" => {
            let mut text = String::new();
            if let Some(blocks) = obj
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(Value::as_array)
            {
                for block in blocks {
                    if block.get("type").and_then(Value::as_str) == Some("text")
                        && let Some(t) = block.get("text").and_then(Value::as_str)
                    {
                        text.push_str(t);
                    }
                }
            }
            Some(ClaudeStreamEvent::AssistantMessage { text, session_id })
        }
        "result" => {
            let result = obj
                .get("result")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let is_error = obj
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let total_cost_usd = obj.get("total_cost_usd").and_then(Value::as_f64);
            let subtype = obj
                .get("subtype")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            Some(ClaudeStreamEvent::Result {
                result,
                is_error,
                session_id,
                total_cost_usd,
                subtype,
            })
        }
        other => Some(ClaudeStreamEvent::Ignored {
            event_type: other.to_string(),
            session_id,
        }),
    }
}

/// Native `stream-json` driver for `claude 2.1.333`.
pub struct ClaudeStreamDriver {
    child: Child,
    pgid: Option<i32>,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr_tail: Arc<Mutex<String>>,
    conv_id: Option<String>,
}

impl ClaudeStreamDriver {
    /// Spawn `claude -p --input-format stream-json --output-format stream-json`.
    pub fn spawn(cfg: DriverSpawnConfig) -> Result<Self> {
        let mut cmd = build_claude_command(&cfg);
        let mut child = cmd
            .spawn()
            .with_context(|| format!("spawning `{}` stream-json", cfg.coding_config.claude_bin))?;
        let pgid = child.id().and_then(|id| i32::try_from(id).ok());

        let stdin = child.stdin.take().context("claude missing stdin")?;
        let stdout = child.stdout.take().context("claude missing stdout")?;
        let stderr = child.stderr.take().context("claude missing stderr")?;

        let stderr_tail = Arc::new(Mutex::new(String::new()));
        tokio::spawn(drain_stderr_lossy(
            BufReader::new(stderr),
            Arc::clone(&stderr_tail),
            "coding-claude",
        ));

        Ok(Self {
            child,
            pgid,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
            stderr_tail,
            conv_id: cfg
                .resume_conv_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
        })
    }

    pub fn conv_id(&self) -> Option<&str> {
        self.conv_id.as_deref()
    }

    /// Write one NDJSON user turn to stdin and stream stdout until `type == "result"`.
    pub async fn send_turn(
        &mut self,
        prompt: &str,
        mut cancel: Option<oneshot::Receiver<()>>,
    ) -> Result<DriverTurnOutput> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| anyhow!("claude stdin already closed"))?;
        let payload = format_claude_user_turn(prompt);
        stdin
            .write_all(payload.as_bytes())
            .await
            .context("writing turn to claude stdin")?;
        stdin
            .write_all(b"\n")
            .await
            .context("writing newline to claude stdin")?;
        stdin.flush().await.context("flushing claude stdin")?;

        let mut delta_text = String::new();
        let mut last_assistant_text = String::new();

        loop {
            let line = tokio::select! {
                read = lines::read(&mut self.stdout, MAX_AGENT_LINE) => {
                    match read.context("reading claude stream-json stdout")? {
                        Line::Text(line) => line,
                        Line::Eof => {
                            let tail = self
                                .stderr_tail
                                .lock()
                                .map(|t| last_lines(t.trim(), 3))
                                .unwrap_or_default();
                            if tail.is_empty() {
                                bail!("claude process exited before emitting result");
                            }
                            bail!("claude process exited before emitting result (stderr: {tail})");
                        }
                        Line::TooLong(n) => {
                            tracing::warn!("coding-claude: skipped {n}-byte line");
                            continue;
                        }
                        Line::NotUtf8 => {
                            tracing::warn!("coding-claude: skipped non-UTF-8 line");
                            continue;
                        }
                    }
                }
                _ = async {
                    match cancel.as_mut() {
                        Some(rx) => {
                            let _ = rx.await;
                        }
                        None => std::future::pending::<()>().await,
                    }
                } => {
                    bail!("claude turn cancelled");
                }
            };

            let Some(event) = parse_claude_stream_line(&line) else {
                continue;
            };
            match event {
                ClaudeStreamEvent::Init { session_id, .. } => {
                    self.conv_id = Some(session_id);
                }
                ClaudeStreamEvent::TextDelta { text, session_id } => {
                    if self.conv_id.is_none() && session_id.is_some() {
                        self.conv_id = session_id;
                    }
                    delta_text.push_str(&text);
                }
                ClaudeStreamEvent::AssistantMessage { text, session_id } => {
                    if self.conv_id.is_none() && session_id.is_some() {
                        self.conv_id = session_id;
                    }
                    if !text.is_empty() {
                        last_assistant_text = text;
                    }
                }
                ClaudeStreamEvent::Result {
                    result,
                    is_error,
                    session_id,
                    total_cost_usd,
                    subtype,
                } => {
                    if let Some(sid) = session_id {
                        self.conv_id = Some(sid);
                    }
                    let final_text = if !result.trim().is_empty() {
                        result.trim().to_string()
                    } else if !delta_text.trim().is_empty() {
                        delta_text.trim().to_string()
                    } else {
                        last_assistant_text.trim().to_string()
                    };
                    return Ok(DriverTurnOutput {
                        conv_id: self.conv_id.clone(),
                        text: final_text,
                        title: None,
                        stop_reason: subtype,
                        is_error,
                        total_cost_usd,
                    });
                }
                ClaudeStreamEvent::Ignored { session_id, .. } => {
                    if self.conv_id.is_none() && session_id.is_some() {
                        self.conv_id = session_id;
                    }
                }
            }
        }
    }

    /// Drop stdin cleanly and wait up to 5 seconds for `claude` to exit and
    /// flush its JSONL transcript before sending `SIGTERM` / `SIGKILL`.
    pub async fn close(mut self) {
        self.stdin.take();
        if tokio::time::timeout(CLAUDE_EXIT_WAIT, self.child.wait())
            .await
            .is_err()
        {
            kill_pgid(self.pgid, libc::SIGTERM);
            if tokio::time::timeout(Duration::from_secs(2), self.child.wait())
                .await
                .is_err()
            {
                kill_pgid(self.pgid, libc::SIGKILL);
                let _ = self.child.wait().await;
            }
        }
    }
}

impl Drop for ClaudeStreamDriver {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            kill_pgid(self.pgid, libc::SIGKILL);
        }
    }
}

// ---------------------------------------------------------------------------
// Shared process helpers
// ---------------------------------------------------------------------------

fn kill_pgid(pgid: Option<i32>, signal: i32) {
    if let Some(pgid) = pgid {
        // SAFETY: kill(2) with a negative pid signals a process group; it
        // touches no memory of ours.
        unsafe {
            libc::kill(-pgid, signal);
        }
    }
}

fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join(" / ")
}

async fn drain_stderr_lossy<R: tokio::io::AsyncBufRead + Unpin>(
    mut reader: R,
    stderr_tail: Arc<Mutex<String>>,
    tag: &'static str,
) {
    const MAX_LINE: usize = STDERR_TAIL_BYTES / 4;
    let mut line = Vec::new();
    let mut discarding = false;
    loop {
        let (consumed, done) = match reader.fill_buf().await {
            Ok([]) => (0, true),
            Ok(buf) => {
                if let Some(nl) = buf.iter().position(|&b| b == b'\n' || b == b'\r') {
                    let slice = &buf[..nl];
                    if !discarding {
                        let room = MAX_LINE.saturating_sub(line.len());
                        line.extend_from_slice(&slice[..slice.len().min(room)]);
                    }
                    if !line.is_empty() {
                        push_stderr_line(&stderr_tail, &String::from_utf8_lossy(&line), tag);
                        line.clear();
                    }
                    discarding = false;
                    (nl + 1, false)
                } else {
                    if !discarding {
                        let room = MAX_LINE.saturating_sub(line.len());
                        let take = buf.len().min(room);
                        line.extend_from_slice(&buf[..take]);
                        if take < buf.len() {
                            discarding = true;
                        }
                    }
                    (buf.len(), false)
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        if consumed > 0 {
            reader.consume(consumed);
        }
        if done {
            if !line.is_empty() {
                push_stderr_line(&stderr_tail, &String::from_utf8_lossy(&line), tag);
            }
            break;
        }
    }
}

fn push_stderr_line(stderr_tail: &Arc<Mutex<String>>, text: &str, tag: &'static str) {
    tracing::debug!("{tag} stderr: {text}");
    if let Ok(mut tail) = stderr_tail.lock() {
        tail.push_str(text);
        tail.push('\n');
        if tail.len() > STDERR_TAIL_BYTES {
            let cut = tail.len() - STDERR_TAIL_BYTES;
            let cut = (cut..tail.len())
                .find(|&i| tail.is_char_boundary(i))
                .unwrap_or(tail.len());
            tail.drain(..cut);
        }
    }
}
