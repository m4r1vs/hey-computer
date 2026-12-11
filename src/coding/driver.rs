//! Unified ACP v1 subprocess driver for orchestrated coding-CLI sessions:
//! - [`CodingCli::Agy`][]: `agy acp --process-per-session` over JSON-RPC 2.0 (default `~/.gemini`).
//! - [`CodingCli::Claude`][]: `claude-agent-acp` (`@agentclientprotocol/claude-agent-acp`)
//!   over ACP v1 stdio JSON-RPC 2.0, delegating to `CLAUDE_CODE_EXECUTABLE`.
//!
//! Both CLIs optionally load project-local environment variables via
//! `direnv export json` (fail-open), then strip internal `hey-computer` daemon
//! env vars, inject recursion depth (`HEY_COMPUTER_DEPTH=1`) and correlation IDs,
//! enforce `permissions.deny` on `session/request_permission`, surface
//! `AskUserQuestion` via ACP `elicitation/create`, and shut down cleanly
//! (`session/cancel` → `session/close` → EOF → SIGTERM → SIGKILL) so SQLite /
//! JSONL transcripts flush before interactive `tmux` takeover.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};

use crate::acp::{self, CallError, MAX_AGENT_LINE, RpcError};
use crate::config::CodingConfig;
use crate::lines::{self, Line};
use crate::policy::Policy;
use crate::store::{CodingPendingQuestion, CodingQuestionItem, CodingQuestionOption};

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

/// Default timeout for resolving `direnv export json` in a session's working directory.
pub const DIRENV_EXPORT_TIMEOUT: Duration = Duration::from_secs(30);

const STDERR_TAIL_BYTES: usize = 4096;
const ACP_RPC_TIMEOUT: Duration = Duration::from_secs(30);
const ACP_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
const ACP_WATCHDOG_INTERVAL: Duration = Duration::from_secs(10);
const AGY_IDLE_SILENCE_THRESHOLD: Duration = Duration::from_secs(30);
const AGY_IDLE_CONFIRMATIONS: u32 = 2;
const ACP_CANCEL_GRACE: Duration = Duration::from_secs(3);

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
    /// Clean final report segment (pre-tool narration stripped; substantive
    /// reports preserved even across a trailing verification tool call).
    pub final_text: String,
    pub title: Option<String>,
    pub stop_reason: Option<String>,
    pub is_error: bool,
    pub total_cost_usd: Option<f64>,
}

/// Client reply sent back in response to an ACP `elicitation/create` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodingElicitationReply {
    Accept(serde_json::Map<String, Value>),
    Decline,
    Cancel,
}

impl CodingElicitationReply {
    /// Serialize into the ACP v1 `elicitation/create` JSON-RPC `result` object.
    pub fn to_acp_result(&self) -> Value {
        match self {
            Self::Accept(content) => json!({
                "action": "accept",
                "content": Value::Object(content.clone()),
            }),
            Self::Decline => json!({ "action": "decline" }),
            Self::Cancel => json!({ "action": "cancel" }),
        }
    }
}

/// Future returned by [`ElicitationSink`] that persists `NeedsAttention`,
/// awaits the user/orchestrator reply, transitions back to `Running` before
/// releasing the ACP driver, and resolves to the [`CodingElicitationReply`].
pub type ElicitationFuture = Pin<Box<dyn Future<Output = CodingElicitationReply> + Send>>;

/// Callback invoked when an ACP driver receives `elicitation/create` during a turn.
pub type ElicitationSink = Arc<dyn Fn(CodingPendingQuestion) -> ElicitationFuture + Send + Sync>;

/// Unified driver handle over ACP v1 (`agy acp` and `claude-agent-acp`).
pub struct CodingDriver(AcpCodingDriver);

impl CodingDriver {
    /// Spawn a new or resumed ACP driver for `cli`.
    pub async fn spawn(cli: CodingCli, cfg: DriverSpawnConfig) -> Result<Self> {
        Ok(Self(AcpCodingDriver::spawn(cli, cfg).await?))
    }

    pub fn cli(&self) -> CodingCli {
        self.0.cli()
    }

    pub fn conv_id(&self) -> Option<&str> {
        self.0.conversation_id()
    }

    /// Execute one prompt turn and wait until completion (or cancellation).
    pub async fn send_turn(
        &mut self,
        prompt: &str,
        cancel: Option<oneshot::Receiver<()>>,
        elicitation_sink: Option<ElicitationSink>,
    ) -> Result<DriverTurnOutput> {
        self.0.send_turn(prompt, cancel, elicitation_sink).await
    }

    /// Best-effort cancellation of an in-flight turn via ACP `session/cancel`.
    pub fn cancel_turn(&self) {
        self.0.cancel_turn();
    }

    /// Cleanly close the driver so SQLite / JSONL state flushes before takeover or exit.
    pub async fn close(self) {
        self.0.close().await;
    }
}

// ---------------------------------------------------------------------------
// `direnv` resolution and command builders
// ---------------------------------------------------------------------------

/// Resolve project-local environment changes via `direnv export json` in `cwd`.
///
/// Fails open (returning `None`) when `direnv` is absent, exits non-zero,
/// produces empty stdout (no `.envrc` changes), emits malformed JSON, or times
/// out. Never logs environment variable values.
pub async fn resolve_direnv_env(
    cwd: &Path,
    timeout: Duration,
) -> Option<BTreeMap<String, Option<String>>> {
    resolve_direnv_env_with_bin("direnv", cwd, timeout).await
}

/// Same as [`resolve_direnv_env`] but allows specifying the `direnv` executable
/// path (used by tests to avoid mutating process-global `PATH`).
pub async fn resolve_direnv_env_with_bin(
    bin: &str,
    cwd: &Path,
    timeout: Duration,
) -> Option<BTreeMap<String, Option<String>>> {
    let mut cmd = Command::new(bin);
    cmd.args(["export", "json"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            tracing::debug!("direnv not found on PATH; skipping env resolution");
            return None;
        }
        Err(err) => {
            tracing::warn!("failed spawning direnv in {}: {err}", cwd.display());
            return None;
        }
    };

    let output = match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(err)) => {
            tracing::warn!("direnv wait failed in {}: {err}", cwd.display());
            return None;
        }
        Err(_) => {
            tracing::warn!(
                "direnv export json timed out after {:.1}s in {}; proceeding without direnv",
                timeout.as_secs_f64(),
                cwd.display()
            );
            return None;
        }
    };

    if !output.status.success() {
        tracing::debug!(
            "direnv export json exited with {} in {}; proceeding without direnv",
            output.status,
            cwd.display()
        );
        return None;
    }

    if output.stdout.iter().all(u8::is_ascii_whitespace) {
        return None;
    }

    match serde_json::from_slice::<BTreeMap<String, Option<String>>>(&output.stdout) {
        Ok(map) if map.is_empty() => None,
        Ok(map) => {
            tracing::debug!(
                "direnv resolved {} env entries for {}",
                map.len(),
                cwd.display()
            );
            Some(map)
        }
        Err(err) => {
            // Never log stdout (it holds environment variable values).
            tracing::warn!(
                "direnv export json returned invalid JSON in {}: {err}",
                cwd.display()
            );
            None
        }
    }
}

fn apply_direnv_env(cmd: &mut Command, direnv_env: Option<&BTreeMap<String, Option<String>>>) {
    if let Some(env_map) = direnv_env {
        for (key, val) in env_map {
            match val {
                Some(v) => {
                    cmd.env(key, v);
                }
                None => {
                    cmd.env_remove(key);
                }
            }
        }
    }
}

fn resolve_executable_path(bin: &str, path_override: Option<&str>) -> String {
    if bin.contains(std::path::MAIN_SEPARATOR) || bin.contains('/') {
        return bin.to_string();
    }
    let search_paths: Vec<PathBuf> = match path_override {
        Some(raw) => std::env::split_paths(raw).collect(),
        None => std::env::var_os("PATH")
            .map(|raw| std::env::split_paths(&raw).collect())
            .unwrap_or_default(),
    };
    for dir in search_paths {
        let candidate = dir.join(bin);
        if let Ok(meta) = std::fs::metadata(&candidate)
            && meta.is_file()
            && (meta.permissions().mode() & 0o111 != 0)
        {
            return candidate.to_string_lossy().into_owned();
        }
    }
    bin.to_string()
}

/// Build the `agy acp --process-per-session` child [`Command`] with verified env hygiene.
pub fn build_agy_command(cfg: &DriverSpawnConfig) -> Command {
    build_agy_command_with_env(cfg, None)
}

/// Build the `agy acp --process-per-session` child [`Command`], applying optional
/// `direnv` environment overrides BEFORE stripping internal daemon vars and
/// injecting recursion guards.
pub fn build_agy_command_with_env(
    cfg: &DriverSpawnConfig,
    direnv_env: Option<&BTreeMap<String, Option<String>>>,
) -> Command {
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
    // Precedence invariant: apply direnv first, then strip daemon vars, then inject guards.
    apply_direnv_env(&mut cmd, direnv_env);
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

/// Build the `claude-agent-acp` child [`Command`] with verified ACP v1 env hygiene.
pub fn build_claude_acp_command(cfg: &DriverSpawnConfig) -> Command {
    build_claude_acp_command_with_env(cfg, None)
}

/// Build the `claude-agent-acp` child [`Command`], applying optional `direnv`
/// environment overrides BEFORE stripping internal daemon vars and injecting
/// `HEY_COMPUTER_DEPTH`, `CLAUDE_AGENT_ACP_PROTOCOL=v1`, and `CLAUDE_CODE_EXECUTABLE`.
pub fn build_claude_acp_command_with_env(
    cfg: &DriverSpawnConfig,
    direnv_env: Option<&BTreeMap<String, Option<String>>>,
) -> Command {
    let bin = if cfg.coding_config.claude_acp_bin.trim().is_empty() {
        "claude-agent-acp"
    } else {
        cfg.coding_config.claude_acp_bin.trim()
    };
    let mut cmd = Command::new(bin);
    cmd.current_dir(&cfg.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    // Precedence invariant: apply direnv first, then strip daemon vars, then inject guards & ACP vars.
    apply_direnv_env(&mut cmd, direnv_env);
    for key in CLAUDE_STRIP_ENV {
        cmd.env_remove(key);
    }
    cmd.env("HEY_COMPUTER_DEPTH", "1")
        .env("HEY_COMPUTER_ORCHESTRATED_SESSION_ID", &cfg.session_id)
        .env("CLAUDE_AGENT_ACP_PROTOCOL", "v1");
    let claude_bin = cfg.coding_config.claude_bin.trim();
    if !claude_bin.is_empty() {
        let path_override = direnv_env
            .and_then(|map| map.get("PATH"))
            .and_then(|v| v.as_deref());
        let resolved = resolve_executable_path(claude_bin, path_override);
        cmd.env("CLAUDE_CODE_EXECUTABLE", resolved);
    }
    if let Some(tmux_tmpdir) = crate::context::detect_tmux_tmpdir() {
        cmd.env("TMUX_TMPDIR", tmux_tmpdir);
    }
    cmd
}

// ---------------------------------------------------------------------------
// Elicitation (`elicitation/create`) schema parsing
// ---------------------------------------------------------------------------

/// Parse an ACP v1 `elicitation/create` request's `params` payload into a
/// structured [`CodingPendingQuestion`].
pub fn parse_elicitation_params(params: &Value) -> CodingPendingQuestion {
    let message = params
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let mode = params
        .get("mode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("form")
        .to_string();
    let tool_call_id = params
        .get("toolCallId")
        .or_else(|| params.get("tool_call_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let requested_schema = params
        .get("requestedSchema")
        .or_else(|| params.get("requested_schema"))
        .cloned();

    let questions = requested_schema
        .as_ref()
        .and_then(|s| s.get("properties"))
        .and_then(Value::as_object)
        .map(|props| extract_elicitation_questions(props, &message))
        .unwrap_or_default();

    CodingPendingQuestion {
        message,
        mode,
        tool_call_id,
        questions,
        requested_schema,
    }
}

fn extract_elicitation_questions(
    props: &serde_json::Map<String, Value>,
    fallback_message: &str,
) -> Vec<CodingQuestionItem> {
    let mut numbered: Vec<(usize, String)> = Vec::new();
    let mut paired_custom_keys: HashSet<String> = HashSet::new();

    for key in props.keys() {
        if let Some(rest) = key.strip_prefix("question_")
            && let Ok(idx) = rest.parse::<usize>()
        {
            numbered.push((idx, key.clone()));
            let custom = format!("{key}_custom");
            if props.contains_key(&custom) {
                paired_custom_keys.insert(custom);
            }
        }
    }
    numbered.sort_by_key(|(idx, _)| *idx);

    let mut ordered_keys: Vec<String> = numbered.into_iter().map(|(_, k)| k).collect();
    let numbered_set: HashSet<String> = ordered_keys.iter().cloned().collect();

    let mut other_keys: Vec<String> = props
        .keys()
        .filter(|k| !numbered_set.contains(*k) && !paired_custom_keys.contains(*k))
        .cloned()
        .collect();
    other_keys.sort();
    ordered_keys.extend(other_keys);

    let total = ordered_keys.len();
    let mut items = Vec::with_capacity(total);
    for key in ordered_keys {
        let Some(prop) = props.get(&key) else {
            continue;
        };
        let custom_candidate = format!("{key}_custom");
        let custom_key = props
            .contains_key(&custom_candidate)
            .then_some(custom_candidate);

        let multi_select = prop.get("type").and_then(Value::as_str) == Some("array")
            || prop.get("items").is_some();

        let options = if multi_select {
            extract_schema_options(prop.get("items").unwrap_or(&Value::Null))
        } else {
            extract_schema_options(prop)
        };

        let title = prop
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let description = prop
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let (header, question) = match (title, description) {
            (Some(t), Some(d)) if t != d => (Some(t.to_string()), d.to_string()),
            (Some(t), None)
                if total == 1 && !fallback_message.is_empty() && t != fallback_message =>
            {
                (Some(t.to_string()), fallback_message.to_string())
            }
            (Some(t), _) => (None, t.to_string()),
            (None, Some(d)) => (None, d.to_string()),
            (None, None) => {
                let q = if total == 1 && !fallback_message.is_empty() {
                    fallback_message.to_string()
                } else {
                    key.clone()
                };
                (None, q)
            }
        };

        items.push(CodingQuestionItem {
            key,
            custom_key,
            header,
            question,
            multi_select,
            options,
        });
    }
    items
}

fn extract_schema_options(schema: &Value) -> Vec<CodingQuestionOption> {
    let variants = schema
        .get("oneOf")
        .or_else(|| schema.get("anyOf"))
        .and_then(Value::as_array);
    if let Some(arr) = variants {
        let mut opts = Vec::new();
        for entry in arr {
            let label = entry
                .get("const")
                .or_else(|| entry.get("title"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let Some(label) = label else {
                continue;
            };
            let description = entry
                .get("description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            opts.push(CodingQuestionOption {
                label: label.to_string(),
                description,
            });
        }
        return opts;
    }

    if let Some(arr) = schema.get("enum").and_then(Value::as_array) {
        return arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| CodingQuestionOption {
                label: s.to_string(),
                description: None,
            })
            .collect();
    }

    Vec::new()
}

// ---------------------------------------------------------------------------
// AcpCodingDriver (unified ACP v1 stdio driver for `agy` and `claude`)
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum CodingSessionEvent {
    Update(Value),
    Permission { id: Value, params: Value },
    Elicitation { id: Value, params: Value },
}

type PendingMap = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, CallError>>>>>;
type SessionSubMap = Arc<Mutex<HashMap<String, (u64, mpsc::UnboundedSender<CodingSessionEvent>)>>>;

/// Unified ACP v1 coding driver supporting both `agy acp --process-per-session`
/// and `claude-agent-acp`.
pub struct AcpCodingDriver {
    cli: CodingCli,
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

impl AcpCodingDriver {
    /// Spawn `agy acp` or `claude-agent-acp`, resolve optional `direnv` env,
    /// perform the `initialize` → `session/new` (or `session/resume`) handshake,
    /// and apply permission mode / model overrides.
    pub async fn spawn(cli: CodingCli, cfg: DriverSpawnConfig) -> Result<Self> {
        let direnv_env = if cfg.coding_config.direnv {
            resolve_direnv_env(&cfg.cwd, DIRENV_EXPORT_TIMEOUT).await
        } else {
            None
        };

        let (mut cmd, bin_label, log_tag) = match cli {
            CodingCli::Agy => (
                build_agy_command_with_env(&cfg, direnv_env.as_ref()),
                cfg.coding_config.agy_bin.clone(),
                "coding-agy",
            ),
            CodingCli::Claude => (
                build_claude_acp_command_with_env(&cfg, direnv_env.as_ref()),
                cfg.coding_config.claude_acp_bin.clone(),
                "coding-claude",
            ),
        };

        let mut child = cmd
            .spawn()
            .with_context(|| format!("spawning `{bin_label}` ({cli} ACP)"))?;
        let pgid = child.id().and_then(|id| i32::try_from(id).ok());

        let stdin = child
            .stdin
            .take()
            .with_context(|| format!("{cli} ACP missing stdin"))?;
        let stdout = child
            .stdout
            .take()
            .with_context(|| format!("{cli} ACP missing stdout"))?;
        let stderr = child
            .stderr
            .take()
            .with_context(|| format!("{cli} ACP missing stderr"))?;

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
            log_tag,
        ));

        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let sessions: SessionSubMap = Arc::new(Mutex::new(HashMap::new()));
        tokio::spawn(acp_read_loop(
            BufReader::new(stdout),
            Arc::clone(&pending),
            Arc::clone(&sessions),
            out_tx.clone(),
            log_tag,
        ));

        let mut driver = Self {
            cli,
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
            watchdog_interval: ACP_WATCHDOG_INTERVAL,
            idle_silence_threshold: AGY_IDLE_SILENCE_THRESHOLD,
            agy_dir_override: None,
        };

        // 1. initialize
        let init_params = match cli {
            CodingCli::Claude => json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "elicitation": {
                        "form": {}
                    }
                },
                "clientInfo": {
                    "name": "hey-computer-coding",
                    "version": "0.1.0",
                }
            }),
            CodingCli::Agy => json!({
                "protocolVersion": 1,
                "clientInfo": {
                    "name": "hey-computer-coding",
                    "version": "0.1.0",
                }
            }),
        };
        driver
            .call("initialize", init_params, ACP_RPC_TIMEOUT)
            .await
            .map_err(|e| driver.annotate_error(&format!("{cli} initialize failed"), e))?;

        let cwd_str = cfg.cwd.to_string_lossy().into_owned();

        // 2. session/new or session/resume
        let (session_res, conv_id) = if let Some(sid) = cfg
            .resume_conv_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let mut params = json!({
                "sessionId": sid,
                "cwd": cwd_str,
                "mcpServers": [],
            });
            if cli == CodingCli::Claude && cfg.coding_config.claude_chrome {
                params["_meta"] = json!({
                    "claudeCode": {
                        "options": {
                            "extraArgs": {
                                "chrome": Value::Null
                            }
                        }
                    }
                });
            }
            let res = driver
                .call("session/resume", params, ACP_RPC_TIMEOUT)
                .await
                .map_err(|e| driver.annotate_error(&format!("{cli} session/resume failed"), e))?;
            let cid = res
                .get("sessionId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(sid)
                .to_string();
            (res, cid)
        } else {
            let mut params = json!({
                "cwd": cwd_str,
                "mcpServers": [],
            });
            if cli == CodingCli::Claude && cfg.coding_config.claude_chrome {
                params["_meta"] = json!({
                    "claudeCode": {
                        "options": {
                            "extraArgs": {
                                "chrome": Value::Null
                            }
                        }
                    }
                });
            }
            let res = driver
                .call("session/new", params, ACP_RPC_TIMEOUT)
                .await
                .map_err(|e| driver.annotate_error(&format!("{cli} session/new failed"), e))?;
            let cid = res
                .get("sessionId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .ok_or_else(|| anyhow!("{cli} session/new returned no sessionId: {res}"))?;
            (res, cid)
        };
        driver.conv_id = conv_id;

        // 3. Apply permission mode for Claude when configured and differing from currentModeId.
        if cli == CodingCli::Claude {
            let desired_mode = cfg.coding_config.claude_permission_mode.trim();
            let current_mode = session_res
                .pointer("/modes/currentModeId")
                .and_then(Value::as_str);
            if !desired_mode.is_empty() && current_mode != Some(desired_mode) {
                match driver
                    .call(
                        "session/set_mode",
                        json!({
                            "sessionId": driver.conv_id,
                            "modeId": desired_mode,
                        }),
                        ACP_RPC_TIMEOUT,
                    )
                    .await
                {
                    Ok(_) => {}
                    Err(CallError::Closed) => {
                        return Err(driver
                            .annotate_error("claude session/set_mode failed", CallError::Closed));
                    }
                    Err(err) => {
                        tracing::warn!(
                            "claude coding session {}: session/set_mode({desired_mode}) failed (continuing): {err}",
                            driver.conv_id
                        );
                    }
                }
            }
        }

        // 4. Apply model override (required on BOTH new and resume).
        if let Some(model_id) = driver.model.clone() {
            match cli {
                CodingCli::Agy => {
                    driver
                        .call(
                            "session/set_model",
                            json!({
                                "sessionId": driver.conv_id,
                                "modelId": model_id,
                            }),
                            ACP_RPC_TIMEOUT,
                        )
                        .await
                        .map_err(|e| driver.annotate_error("agy session/set_model failed", e))?;
                }
                CodingCli::Claude => {
                    match driver
                        .call(
                            "session/set_config_option",
                            json!({
                                "sessionId": driver.conv_id,
                                "configId": "model",
                                "value": model_id,
                            }),
                            ACP_RPC_TIMEOUT,
                        )
                        .await
                    {
                        Ok(_) => {}
                        Err(CallError::Rpc(rpc_err)) if rpc_err.code == -32601 => {
                            tracing::debug!(
                                "claude session/set_config_option(model) unsupported ({rpc_err}); falling back to session/set_model"
                            );
                            driver
                                .call(
                                    "session/set_model",
                                    json!({
                                        "sessionId": driver.conv_id,
                                        "modelId": model_id,
                                    }),
                                    ACP_RPC_TIMEOUT,
                                )
                                .await
                                .map_err(|e| {
                                    driver.annotate_error("claude session/set_model failed", e)
                                })?;
                        }
                        Err(e) => {
                            return Err(
                                driver.annotate_error("claude session/set_config_option failed", e)
                            );
                        }
                    }
                }
            }
        }

        Ok(driver)
    }

    pub fn cli(&self) -> CodingCli {
        self.cli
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
    /// deltas, `session_info_update` titles, permission checks, and
    /// `elicitation/create` interactive questions until `session/prompt` returns.
    pub async fn send_turn(
        &mut self,
        prompt: &str,
        mut cancel: Option<oneshot::Receiver<()>>,
        elicitation_sink: Option<ElicitationSink>,
    ) -> Result<DriverTurnOutput> {
        let cli = self.cli;
        let mut sub = self.subscribe(&self.conv_id);
        let mut prompt_rx = self.start_call(
            "session/prompt",
            json!({
                "sessionId": self.conv_id,
                "prompt": [{"type": "text", "text": prompt}],
            }),
        );

        let mut segments: Vec<String> = Vec::new();
        let mut current_segment = String::new();
        let mut title: Option<String> = None;
        let mut cancelled = false;
        let mut abort_reason: Option<String> = None;
        let mut turn_segment_started = tokio::time::Instant::now();
        let mut last_activity = turn_segment_started;
        let mut idle_confirmations: u32 = 0;
        let mut seen_tool_calls: HashSet<String> = HashSet::new();
        let mut tool_call_count: usize = 0;
        let max_tool_calls = (self.max_tool_calls > 0).then_some(self.max_tool_calls);
        let turn_limit: Option<Duration> = self
            .max_turn_override
            .or_else(|| (self.max_turn_secs > 0).then(|| Duration::from_secs(self.max_turn_secs)));
        let mut remaining_turn_budget: Option<Duration> = turn_limit;
        let mut turn_deadline: Option<Pin<Box<tokio::time::Sleep>>> =
            remaining_turn_budget.map(|d| Box::pin(tokio::time::sleep(d)));
        let mut watchdog = tokio::time::interval_at(
            tokio::time::Instant::now() + self.watchdog_interval,
            self.watchdog_interval,
        );
        watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut cancel_deadline: Option<Pin<Box<tokio::time::Sleep>>> = None;

        let prompt_result = 'turn: loop {
            tokio::select! {
                res = &mut prompt_rx => {
                    break 'turn match res {
                        Ok(inner) => inner,
                        Err(_) => Err(CallError::Closed),
                    };
                }
                event = sub.rx.recv() => {
                    match event {
                        Some(CodingSessionEvent::Update(update)) => {
                            last_activity = tokio::time::Instant::now();
                            idle_confirmations = 0;
                            if !cancelled
                                && let Some(rem) = remaining_turn_budget
                                && turn_segment_started.elapsed() >= rem
                            {
                                let limit = turn_limit.unwrap_or(rem);
                                tracing::warn!(
                                    "{cli} coding session {} exceeded max_turn_secs ({:.1}s); cancelling turn",
                                    self.conv_id,
                                    limit.as_secs_f64()
                                );
                                abort_reason = Some(format!(
                                    "orchestrated {cli} turn exceeded coding.max_turn_secs ({}s)",
                                    limit.as_secs()
                                ));
                                cancelled = true;
                                self.cancel_turn();
                                cancel_deadline = Some(Box::pin(tokio::time::sleep(ACP_CANCEL_GRACE)));
                                continue;
                            }
                            if let Some(delta) = acp::chunk_text(&update) {
                                current_segment.push_str(delta);
                            }
                            if let Some(t) = Self::extract_session_info_title(&update) {
                                title = Some(t);
                            }
                            if update.get("sessionUpdate").and_then(Value::as_str)
                                == Some("tool_call")
                            {
                                flush_segment(&mut segments, &mut current_segment);
                                if !cancelled {
                                    count_tool_call(
                                        &mut seen_tool_calls,
                                        &mut tool_call_count,
                                        &update,
                                    );
                                    if let Some(limit) = max_tool_calls
                                        && tool_call_count > limit
                                    {
                                        tracing::warn!(
                                            "{cli} coding session {} exceeded coding.max_tool_calls ({limit}); cancelling turn",
                                            self.conv_id
                                        );
                                        abort_reason = Some(format!(
                                            "orchestrated {cli} turn exceeded coding.max_tool_calls ({limit})"
                                        ));
                                        cancelled = true;
                                        self.cancel_turn();
                                        cancel_deadline =
                                            Some(Box::pin(tokio::time::sleep(ACP_CANCEL_GRACE)));
                                    }
                                }
                            }
                        }
                        Some(CodingSessionEvent::Permission { id, params }) => {
                            flush_segment(&mut segments, &mut current_segment);
                            last_activity = tokio::time::Instant::now();
                            idle_confirmations = 0;
                            if cancelled {
                                self.respond(id, json!({"outcome": {"outcome": "cancelled"}}));
                                continue;
                            }
                            if let Some(rem) = remaining_turn_budget
                                && turn_segment_started.elapsed() >= rem
                            {
                                let limit = turn_limit.unwrap_or(rem);
                                tracing::warn!(
                                    "{cli} coding session {} exceeded max_turn_secs ({:.1}s) at permission request; cancelling turn",
                                    self.conv_id,
                                    limit.as_secs_f64()
                                );
                                self.respond(id, json!({"outcome": {"outcome": "cancelled"}}));
                                abort_reason = Some(format!(
                                    "orchestrated {cli} turn exceeded coding.max_turn_secs ({}s)",
                                    limit.as_secs()
                                ));
                                cancelled = true;
                                self.cancel_turn();
                                cancel_deadline = Some(Box::pin(tokio::time::sleep(ACP_CANCEL_GRACE)));
                                continue;
                            }
                            if let Some(tc) = params.get("toolCall") {
                                count_tool_call(&mut seen_tool_calls, &mut tool_call_count, tc);
                            }
                            if let Some(limit) = max_tool_calls
                                && tool_call_count > limit
                            {
                                tracing::warn!(
                                    "{cli} coding session {} exceeded coding.max_tool_calls ({limit}) at permission request; cancelling turn",
                                    self.conv_id
                                );
                                self.respond(id, json!({"outcome": {"outcome": "cancelled"}}));
                                abort_reason = Some(format!(
                                    "orchestrated {cli} turn exceeded coding.max_tool_calls ({limit})"
                                ));
                                cancelled = true;
                                self.cancel_turn();
                                cancel_deadline = Some(Box::pin(tokio::time::sleep(ACP_CANCEL_GRACE)));
                                continue;
                            }
                            self.handle_permission_request(id, &params);
                        }
                        Some(CodingSessionEvent::Elicitation { id, params }) => {
                            flush_segment(&mut segments, &mut current_segment);
                            last_activity = tokio::time::Instant::now();
                            idle_confirmations = 0;
                            if cancelled {
                                self.respond(id, CodingElicitationReply::Cancel.to_acp_result());
                                continue;
                            }
                            let Some(sink) = elicitation_sink.as_ref() else {
                                tracing::warn!(
                                    "{cli} coding session {} received elicitation/create with no handler; replying cancel",
                                    self.conv_id
                                );
                                self.respond(id, CodingElicitationReply::Cancel.to_acp_result());
                                continue;
                            };

                            let question = parse_elicitation_params(&params);
                            if question.mode != "form" {
                                tracing::warn!(
                                    "{cli} coding session {} received unsupported elicitation/create mode `{}`; replying cancel",
                                    self.conv_id,
                                    question.mode
                                );
                                self.respond(id, CodingElicitationReply::Cancel.to_acp_result());
                                continue;
                            }

                            // Pause max_turn_secs timer while awaiting the user/orchestrator answer.
                            if let Some(rem) = remaining_turn_budget {
                                remaining_turn_budget =
                                    Some(rem.saturating_sub(turn_segment_started.elapsed()));
                                turn_deadline = None;
                            }

                            let sink_fut = sink(question);
                            tokio::pin!(sink_fut);

                            // Await the answer (persisting NeedsAttention -> awaiting reply ->
                            // transitioning back to Running inside `sink_fut`) while keeping
                            // child-exit & cancel handling active.
                            loop {
                                tokio::select! {
                                    reply = &mut sink_fut => {
                                        self.respond(id, reply.to_acp_result());
                                        break;
                                    }
                                    res = &mut prompt_rx => {
                                        break 'turn match res {
                                            Ok(inner) => inner,
                                            Err(_) => Err(CallError::Closed),
                                        };
                                    }
                                    ev = sub.rx.recv() => {
                                        match ev {
                                            Some(CodingSessionEvent::Update(update)) => {
                                                if let Some(delta) = acp::chunk_text(&update) {
                                                    current_segment.push_str(delta);
                                                }
                                                if let Some(t) = Self::extract_session_info_title(&update) {
                                                    title = Some(t);
                                                }
                                                if update.get("sessionUpdate").and_then(Value::as_str)
                                                    == Some("tool_call")
                                                {
                                                    flush_segment(&mut segments, &mut current_segment);
                                                }
                                            }
                                            Some(CodingSessionEvent::Permission { id: pid, params: pparams }) => {
                                                flush_segment(&mut segments, &mut current_segment);
                                                self.handle_permission_request(pid, &pparams);
                                            }
                                            Some(CodingSessionEvent::Elicitation { id: nested_id, .. }) => {
                                                flush_segment(&mut segments, &mut current_segment);
                                                self.respond(nested_id, CodingElicitationReply::Cancel.to_acp_result());
                                            }
                                            None => {
                                                break 'turn match tokio::time::timeout(Duration::from_secs(1), &mut prompt_rx).await {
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
                                        self.respond(id, CodingElicitationReply::Cancel.to_acp_result());
                                        cancelled = true;
                                        self.cancel_turn();
                                        cancel_deadline = Some(Box::pin(tokio::time::sleep(ACP_CANCEL_GRACE)));
                                        break;
                                    }
                                    _ = watchdog.tick() => {
                                        if let Ok(Some(status)) = self.child.try_wait() {
                                            break 'turn match tokio::time::timeout(Duration::from_millis(100), &mut prompt_rx).await {
                                                Ok(Ok(inner)) => inner,
                                                Ok(Err(_)) => Err(CallError::Closed),
                                                Err(_) => {
                                                    tracing::warn!(
                                                        "{cli} child exited ({status}) while awaiting elicitation reply"
                                                    );
                                                    Err(CallError::Closed)
                                                }
                                            };
                                        }
                                    }
                                }
                            }

                            // Resume remaining max_turn_secs budget.
                            turn_segment_started = tokio::time::Instant::now();
                            last_activity = turn_segment_started;
                            idle_confirmations = 0;
                            if !cancelled {
                                turn_deadline = remaining_turn_budget
                                    .map(|rem| Box::pin(tokio::time::sleep(rem)));
                            }
                        }
                        None => {
                            // Stream closed; wait briefly for prompt_rx to report Closed or final reply.
                            break 'turn match tokio::time::timeout(Duration::from_secs(1), &mut prompt_rx).await {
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
                    cancel_deadline = Some(Box::pin(tokio::time::sleep(ACP_CANCEL_GRACE)));
                }
                _ = async {
                    match turn_deadline.as_mut() {
                        Some(sleep) => sleep.as_mut().await,
                        None => std::future::pending::<()>().await,
                    }
                }, if !cancelled && turn_deadline.is_some() => {
                    let limit = turn_limit.unwrap_or_default();
                    tracing::warn!(
                        "{cli} coding session {} exceeded max_turn_secs ({:.1}s); cancelling turn",
                        self.conv_id,
                        limit.as_secs_f64()
                    );
                    abort_reason = Some(format!(
                        "orchestrated {cli} turn exceeded coding.max_turn_secs ({}s)",
                        limit.as_secs()
                    ));
                    cancelled = true;
                    self.cancel_turn();
                    cancel_deadline = Some(Box::pin(tokio::time::sleep(ACP_CANCEL_GRACE)));
                }
                _ = async {
                    match cancel_deadline.as_mut() {
                        Some(sleep) => sleep.as_mut().await,
                        None => std::future::pending::<()>().await,
                    }
                }, if cancelled && cancel_deadline.is_some() => {
                    tracing::warn!(
                        "{cli} session {} did not reply to session/prompt after session/cancel; aborting wait",
                        self.conv_id
                    );
                    break 'turn Err(CallError::Closed);
                }
                _ = watchdog.tick() => {
                    match self.child.try_wait() {
                        Ok(Some(status)) => {
                            // Child exited: give prompt_rx a tiny window in case the final reply raced with exit.
                            break 'turn match tokio::time::timeout(Duration::from_millis(100), &mut prompt_rx).await {
                                Ok(Ok(inner)) => inner,
                                Ok(Err(_)) => Err(CallError::Closed),
                                Err(_) => {
                                    tracing::warn!(
                                        "{cli} child exited ({status}) without replying to session/prompt"
                                    );
                                    Err(CallError::Closed)
                                }
                            };
                        }
                        Ok(None) => {}
                        Err(e) => {
                            tracing::debug!("{cli} try_wait error: {e}");
                        }
                    }

                    // The `conversation_summaries.db` idle watchdog applies strictly to `agy`.
                    if cli == CodingCli::Agy
                        && last_activity.elapsed() >= self.idle_silence_threshold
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
                                break 'turn Ok(Value::Null);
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
            match ev {
                CodingSessionEvent::Update(update) => {
                    if let Some(delta) = acp::chunk_text(&update) {
                        current_segment.push_str(delta);
                    }
                    if let Some(t) = Self::extract_session_info_title(&update) {
                        title = Some(t);
                    }
                    if update.get("sessionUpdate").and_then(Value::as_str) == Some("tool_call") {
                        flush_segment(&mut segments, &mut current_segment);
                    }
                }
                CodingSessionEvent::Permission { .. } | CodingSessionEvent::Elicitation { .. } => {
                    flush_segment(&mut segments, &mut current_segment);
                }
            }
        }
        flush_segment(&mut segments, &mut current_segment);

        if let Some(reason) = abort_reason {
            return Err(anyhow!(reason));
        }

        match prompt_result {
            Ok(val) => {
                let stop_reason = val
                    .get("stopReason")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
                let (text, final_text) = assemble_turn_segments(&segments);
                let is_error = is_agy_coding_soft_network_error(
                    cli,
                    segments.last().map(String::as_str),
                    tool_call_count,
                );
                Ok(DriverTurnOutput {
                    conv_id: Some(self.conv_id.clone()),
                    text,
                    final_text,
                    title,
                    stop_reason,
                    is_error,
                    total_cost_usd: None,
                })
            }
            Err(e) => Err(self.annotate_error(&format!("{cli} session/prompt failed"), e)),
        }
    }

    fn handle_permission_request(&self, id: Value, params: &Value) {
        let denied_word =
            acp::permission_command(params).and_then(|cmd| self.deny_policy.denied_word(&cmd));
        let outcome = if let Some(word) = denied_word {
            tracing::warn!(
                "{} coding session {}: refused permission request for denied command `{word}`",
                self.cli,
                self.conv_id
            );
            acp::permission_outcome(params, &["reject_once", "reject_always", "reject"])
        } else {
            acp::permission_outcome(params, &["allow_once", "allow_always", "allow"])
        };
        self.respond(id, outcome);
    }

    pub fn cancel_turn(&self) {
        if !self.conv_id.is_empty() {
            self.notify("session/cancel", json!({"sessionId": self.conv_id}));
        }
    }

    /// Cleanly close the ACP session (`session/cancel` → `session/close`) so
    /// the subprocess flushes SQLite / JSONL transcripts before takeover or exit.
    pub async fn close(mut self) {
        if !self.conv_id.is_empty() {
            self.notify("session/cancel", json!({"sessionId": self.conv_id}));
            let _ = self
                .call(
                    "session/close",
                    json!({"sessionId": self.conv_id}),
                    ACP_CLOSE_TIMEOUT,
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

    fn subscribe(&self, session: &str) -> AcpSubscription {
        let token = self.next_sub.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        if let Ok(mut map) = self.sessions.lock() {
            map.insert(session.to_string(), (token, tx));
        }
        AcpSubscription {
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

impl Drop for AcpCodingDriver {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            kill_pgid(self.pgid, libc::SIGKILL);
        }
    }
}

struct AcpSubscription {
    session: String,
    token: u64,
    rx: mpsc::UnboundedReceiver<CodingSessionEvent>,
    sessions: SessionSubMap,
}

impl Drop for AcpSubscription {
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

fn count_tool_call(seen: &mut HashSet<String>, count: &mut usize, tool_call: &Value) {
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

async fn acp_read_loop<R: tokio::io::AsyncBufRead + Unpin>(
    mut reader: R,
    pending: PendingMap,
    sessions: SessionSubMap,
    out: mpsc::UnboundedSender<String>,
    tag: &'static str,
) {
    loop {
        let line = match lines::read(&mut reader, MAX_AGENT_LINE).await {
            Ok(Line::Text(line)) => line,
            Ok(Line::Eof) => break,
            Ok(Line::TooLong(n)) => {
                tracing::warn!("{tag}: skipped {n}-byte line");
                continue;
            }
            Ok(Line::NotUtf8) => {
                tracing::warn!("{tag}: skipped non-UTF-8 line");
                continue;
            }
            Err(e) => {
                tracing::debug!("{tag} read error: {e}");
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
        acp_dispatch(message, &pending, &sessions, &out);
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

fn acp_dispatch(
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
                        tx.send(CodingSessionEvent::Permission {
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
            } else if method == "elicitation/create" {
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
                        tx.send(CodingSessionEvent::Elicitation {
                            id: id.clone(),
                            params,
                        })
                        .is_ok()
                    });
                if !delivered {
                    let reply = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {"action": "cancel"},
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
                    let _ = tx.send(CodingSessionEvent::Update(update));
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

const BRIEF_SIGNOFF_MAX_CHARS: usize = 240;
const SUBSTANTIVE_REPORT_MIN_CHARS: usize = 1_000;

fn flush_segment(segments: &mut Vec<String>, current: &mut String) {
    if !current.trim().is_empty() {
        segments.push(std::mem::take(current));
    } else {
        current.clear();
    }
}

/// Join non-empty segments with `\n\n` for `text`, and compute `final_text`
/// (stripping pre-tool narration while preserving substantive reports followed
/// by a brief trailing verification sign-off).
pub(crate) fn assemble_turn_segments(segments: &[String]) -> (String, String) {
    let trimmed: Vec<&str> = segments
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    let text = trimmed.join("\n\n");
    let final_text = match trimmed.last() {
        None => String::new(),
        Some(&last) => {
            if last.chars().count() < BRIEF_SIGNOFF_MAX_CHARS
                && let Some(report_idx) = trimmed[..trimmed.len() - 1]
                    .iter()
                    .rposition(|seg| seg.chars().count() >= SUBSTANTIVE_REPORT_MIN_CHARS)
            {
                trimmed[report_idx..].join("\n\n")
            } else {
                last.to_string()
            }
        }
    };
    (text, final_text)
}

/// Detect `agy`'s synthetic soft network banner on an orchestrated `agy` coding child.
pub(crate) fn is_agy_coding_soft_network_error(
    cli: CodingCli,
    last_segment: Option<&str>,
    tool_call_count: usize,
) -> bool {
    cli == CodingCli::Agy
        && last_segment.is_some_and(|seg| {
            acp::is_agy_synthetic_network_banner(seg)
                || (tool_call_count == 0 && acp::is_plain_soft_network_banner(seg))
        })
}

#[cfg(test)]
mod segment_tests {
    use super::*;

    #[test]
    fn assemble_turn_segments_separates_tool_boundaries_and_strips_narration() {
        let segs = vec![
            "Checking the frontend.".to_string(),
            "Now looking at the backend.".to_string(),
            "## Summary\nAll three checks passed.".to_string(),
        ];
        let (text, final_text) = assemble_turn_segments(&segs);
        assert_eq!(
            text,
            "Checking the frontend.\n\nNow looking at the backend.\n\n## Summary\nAll three checks passed."
        );
        assert_eq!(final_text, "## Summary\nAll three checks passed.");
    }

    #[test]
    fn assemble_turn_segments_preserves_substantive_report_before_trailing_signoff() {
        let report = format!("## Full Review\n{}", "Finding details. ".repeat(80));
        assert!(report.chars().count() >= SUBSTANTIVE_REPORT_MIN_CHARS);
        let segs = vec![
            "Reading the diff now.".to_string(),
            report.clone(),
            "Verified git status is clean.".to_string(),
        ];
        let (_, final_text) = assemble_turn_segments(&segs);
        assert_eq!(
            final_text,
            format!("{}\n\nVerified git status is clean.", report.trim())
        );
    }

    #[test]
    fn agy_soft_network_banner_sets_error_only_for_agy_and_real_banners() {
        let banner = "⚠ There was a network issue connecting to the server, please try again.";
        assert!(is_agy_coding_soft_network_error(
            CodingCli::Agy,
            Some(banner),
            0
        ));
        assert!(is_agy_coding_soft_network_error(
            CodingCli::Agy,
            Some(banner),
            3
        ));
        assert!(!is_agy_coding_soft_network_error(
            CodingCli::Claude,
            Some(banner),
            0
        ));
        assert!(is_agy_coding_soft_network_error(
            CodingCli::Agy,
            Some("Can't reach the API server right now."),
            0
        ));
        assert!(!is_agy_coding_soft_network_error(
            CodingCli::Agy,
            Some("Can't reach the API server right now."),
            2
        ));
        assert!(!is_agy_coding_soft_network_error(
            CodingCli::Agy,
            Some("Report quoting `⚠ There was a network issue connecting to the server`."),
            0
        ));
    }
}
