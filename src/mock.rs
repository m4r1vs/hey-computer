//! A scripted stand-in for an ACP agent, for the integration tests.
//!
//! `hey-computer debug mock-agent SCRIPT [--log FILE]` speaks enough of the
//! protocol, in the shape agy 1.5 uses (string ids on its own requests,
//! `run_command` tool calls with a `CommandLine`, a turn that ends with no text
//! when a tool call is rejected), to drive the daemon through every path
//! without a model. Each prompt runs the steps of the first turn script whose
//! `match` occurs in the prompt text, or the `default` steps.
//!
//! ```json
//! {
//!   "turns": [
//!     {"match": "plain", "steps": [{"chunk": "Hello "}, {"chunk": "there."}]},
//!     {"match": "shell", "steps": [{"permission": {"command": "hyprctl version"}},
//!                                  {"chunk": "Hyprland 0.55.0"}]},
//!     {"match": "slow", "steps": ["hang"]}
//!   ],
//!   "default": ["echo"]
//! }
//! ```
//!
//! The log file records what the mock saw (`start`, `new`, `prompt`,
//! `permission allow_once`, `cancel`, …), one event per line, so a test can
//! check what the daemon did.
//!
//! The `start` line also says how the mock was signed in, never with values:
//! `start dir=<--gemini-dir relative to HEY_COMPUTER_STATE_DIR> key=present|absent
//! base_url=present|absent guard=on|off actor=<HEY_COMPUTER_ACTOR>`. With
//! `GEMINI_API_KEY` set, its sessions are `key-N` instead of `mock-N`, so a
//! test sees which agent ran a turn.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Notify, mpsc, oneshot};

use crate::lines::{self, Line};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Script {
    /// Answer `initialize` only after this long, like an agent slow to start.
    pub init_delay_ms: u64,
    /// Like `init_delay_ms`, only for a mock started with `GEMINI_API_KEY`
    /// (an API-key agent slow to start beside a quick OAuth one).
    pub init_delay_ms_with_key: u64,
    /// Answer `initialize` of a mock started with `GEMINI_API_KEY` only once
    /// a file of this name exists beside the script. The start then lasts
    /// until the test ends it, where a delay is a race against the clock.
    /// A mock that never sees the file gives up after `INIT_GATE_LIMIT`
    /// without an answer.
    pub init_gate_with_key: Option<String>,
    /// Fail `initialize` with this message.
    pub init_error: Option<String>,
    /// Fail every `session/new` with this message, as an expired login does.
    pub session_error: Option<String>,
    /// Reject `session/set_config_option` once a session has completed a turn.
    pub reject_mid_session_config: bool,
    /// Simulate a startup DNS/network outage where `session/new` reports no
    /// active `model` and `session/set_config_option("model", ...)` fails with
    /// `"Unknown model ID"`.
    pub empty_initial_models: bool,
    /// Model IDs rejected with `"Unknown model ID"` when started with
    /// `GEMINI_API_KEY` (simulating OAuth-only models unavailable in API-key
    /// mode).
    pub reject_models_with_key: Vec<String>,
    /// Advertise `agentCapabilities._meta.antigravity.systemPrompt.append = true`
    /// on `initialize` (matching `agy 1.5.21+`).
    pub advertise_system_prompt_append: bool,
    pub turns: Vec<TurnScript>,
    pub default: Vec<Step>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnScript {
    #[serde(rename = "match")]
    pub pattern: String,
    #[serde(default)]
    pub match_raw: bool,
    pub steps: Vec<Step>,
}

fn default_execute_kind() -> String {
    "execute".to_string()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// An `agent_message_chunk`.
    Chunk(String),
    SleepMs(u64),
    /// A tool call that asks for permission. Rejected or cancelled, it ends
    /// the turn with no text, as agy does.
    Permission {
        command: String,
        #[serde(default)]
        summary: Option<String>,
        #[serde(default = "default_execute_kind")]
        kind: String,
        /// When set, emit an `agy`-style lazy `call_mcp_tool` permission for
        /// this MCP server (`command` becomes `ToolName`).
        #[serde(default)]
        server: Option<String>,
        /// Optional JSON arguments passed inside `Arguments` for MCP permissions.
        #[serde(default)]
        arguments: Option<Value>,
        /// Optional initial `status` on the pre-permission `tool_call` update
        /// (defaults to `"pending"`; set `"in_progress"` to replicate `agy acp`).
        #[serde(default)]
        initial_status: Option<String>,
        /// The tool's name instead of the one that goes with `kind`.
        #[serde(default)]
        tool: Option<String>,
        /// When true, continue to subsequent steps after `reject_once` so tests
        /// can verify assistant recovery after a denied tool call.
        #[serde(default)]
        continue_on_deny: bool,
    },
    /// A non-permission tool call (`tool_call` followed by completed `tool_call_update`).
    ToolCall {
        kind: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        summary: Option<String>,
    },
    /// "turn N in SESSION", for follow-up tests.
    TurnInfo,
    /// "model=M thought=T turn=N in SESSION", for profile tests.
    ConfigInfo,
    /// "auth=api_key|oauth dir=DIR actor=ACTOR", for credential tests.
    AuthInfo,
    /// Echo a summary of non-text attachment blocks received on this prompt.
    AttachmentInfo,
    /// "you said: TEXT".
    Echo,
    /// Wait until another concurrent turn emits `Signal(name)`.
    WaitFor(String),
    /// Release any turn waiting on `WaitFor(name)` (latched).
    Signal(String),
    /// Clear barrier `name` so subsequent turns can reuse it across phases.
    ResetBarrier(String),
    /// Execute a real `hey-computer mcp-threads` tool call over stdio JSON-RPC,
    /// exercising `call_mcp_tool` permission + `inflight_threads_calls` lifecycle.
    McpThreads {
        tool: String,
        #[serde(default)]
        arguments: Value,
        #[serde(default)]
        echo_result: bool,
        #[serde(default)]
        continue_on_deny: bool,
    },
    /// Execute a real `hey-computer mcp-hosts` tool call over stdio JSON-RPC,
    /// exercising `call_mcp_tool` permission + `inflight_hosts_calls` lifecycle.
    McpHosts {
        tool: String,
        #[serde(default)]
        arguments: Value,
        #[serde(default)]
        echo_result: bool,
        #[serde(default)]
        continue_on_deny: bool,
    },
    /// Exit at once with this status, mid-turn.
    Exit(i32),
    /// Write this line as it is (not JSON, for example).
    Raw(String),
    /// Write a line of this many bytes.
    Huge(usize),
    /// Send nothing more until cancelled.
    Hang,
    /// Ignore `session/cancel` completely (for wedged-session recovery tests).
    HangUninterruptible,
    /// End the turn with this stop reason.
    Stop(String),
    /// Answer the prompt with a JSON-RPC error.
    Error {
        code: i64,
        message: String,
    },
    /// Send a raw `session/update` payload.
    Update(Value),
}

struct Logger(Option<PathBuf>);

impl Logger {
    fn line(&self, text: &str) {
        let Some(path) = &self.0 else {
            return;
        };
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            // In one write: the text and the line end of `writeln!` are two,
            // and the line of a prompt that runs at the same time can come
            // between them.
            let _ = file.write_all(format!("{text}\n").as_bytes());
        }
    }
}

#[derive(Default)]
struct State {
    sessions: HashMap<String, u32>,
    session_config: HashMap<String, HashMap<String, String>>,
    cancels: HashMap<String, Arc<Notify>>,
    waiting: HashMap<String, oneshot::Sender<Value>>,
    barriers: HashMap<String, (bool, Arc<Notify>)>,
}

/// How the mock was started and signed in (presence only, never values).
#[derive(Debug, Default)]
pub struct Identity {
    /// `--gemini-dir`, relative to `HEY_COMPUTER_STATE_DIR` when inside it.
    pub dir: String,
    /// Raw `--gemini-dir` path (used to locate `<gemini_dir>/config/mcp_config.json`).
    pub gemini_dir: Option<PathBuf>,
    pub key: bool,
    pub base_url: bool,
    /// Whether `--cloud_code_endpoint` was given.
    pub guard: bool,
    pub actor: String,
}

impl Identity {
    /// What the mock sees of its own command line and environment.
    pub fn detect(gemini_dir: Option<&Path>, cloud_code_endpoint: Option<&str>) -> Self {
        let state_dir = std::env::var_os("HEY_COMPUTER_STATE_DIR").map(PathBuf::from);
        let dir = gemini_dir
            .map(|d| {
                state_dir
                    .as_deref()
                    .and_then(|s| d.strip_prefix(s).ok())
                    .unwrap_or(d)
                    .display()
                    .to_string()
            })
            .unwrap_or_default();
        let present = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
        Self {
            dir,
            gemini_dir: gemini_dir.map(Path::to_path_buf),
            key: present("GEMINI_API_KEY"),
            base_url: present("GOOGLE_GEMINI_BASE_URL"),
            guard: cloud_code_endpoint.is_some(),
            actor: std::env::var(crate::protocol::ACTOR_ENV).unwrap_or_default(),
        }
    }

    fn describe(&self) -> String {
        let presence = |p: bool| if p { "present" } else { "absent" };
        format!(
            "dir={} key={} base_url={} guard={} actor={}",
            self.dir,
            presence(self.key),
            presence(self.base_url),
            if self.guard { "on" } else { "off" },
            self.actor
        )
    }
}

/// How long a mock waits for the file of `init_gate_with_key`. The daemon
/// gives up on a start after a minute, so no test waits this long. A mock
/// whose test was killed does: its task would hold the mock, and with it the
/// process, for ever.
const INIT_GATE_LIMIT: Duration = Duration::from_secs(120);

/// Wait for `gate` to exist. False when `limit` ran out first.
async fn gate_opened(gate: &Path, limit: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + limit;
    while !gate.exists() {
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    true
}

struct Mock {
    identity: Identity,
    script: Script,
    /// `Script::init_gate_with_key` as a path, for a mock it applies to.
    init_gate: Option<PathBuf>,
    log: Logger,
    out: mpsc::UnboundedSender<String>,
    state: Mutex<State>,
    next_session: AtomicU64,
    next_request: AtomicU64,
}

pub async fn run(script: &Path, log: Option<PathBuf>, identity: Identity) -> Result<()> {
    let script_dir = script.parent().map(Path::to_path_buf).unwrap_or_default();
    let text =
        std::fs::read_to_string(script).with_context(|| format!("reading {}", script.display()))?;
    let script: Script =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", script.display()))?;

    let (out, mut lines_out) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(line) = lines_out.recv().await {
            if stdout.write_all(line.as_bytes()).await.is_err()
                || stdout.write_all(b"\n").await.is_err()
                || stdout.flush().await.is_err()
            {
                return;
            }
        }
    });

    let init_gate = script
        .init_gate_with_key
        .as_ref()
        .filter(|_| identity.key)
        .map(|name| script_dir.join(name));
    let mock = Arc::new(Mock {
        identity,
        script,
        init_gate,
        log: Logger(log),
        out,
        state: Mutex::new(State::default()),
        next_session: AtomicU64::new(1),
        next_request: AtomicU64::new(1),
    });
    mock.log
        .line(&format!("start {}", mock.identity.describe()));

    let mut stdin = BufReader::new(tokio::io::stdin());
    loop {
        let line = match lines::read(&mut stdin, crate::acp::MAX_AGENT_LINE).await? {
            Line::Text(line) => line,
            Line::Eof => break,
            Line::TooLong(_) | Line::NotUtf8 => continue,
        };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            mock.log.line("malformed input");
            continue;
        };
        Arc::clone(&mock).handle(message);
    }
    mock.log.line("stdin closed");
    drop(mock);
    let _ = writer.await;
    Ok(())
}

impl Mock {
    fn send(&self, message: Value) {
        let _ = self.out.send(message.to_string());
    }

    fn respond(&self, id: &Value, result: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn error(&self, id: &Value, code: i64, message: &str) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}));
    }

    fn update(&self, session: &str, update: Value) {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {"sessionId": session, "update": update},
        }));
    }

    fn handle(self: Arc<Self>, message: Value) {
        let method = message.get("method").and_then(Value::as_str);
        let id = message.get("id").cloned();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        match (method, id) {
            (Some(method), Some(id)) => self.request(method, &id, params),
            (Some("session/cancel"), None) => {
                let session = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.log.line(&format!("cancel {session}"));
                if let Some(cancel) = self.state.lock().unwrap().cancels.get(session) {
                    cancel.notify_one();
                }
            }
            (Some(other), None) => self.log.line(&format!("notification {other}")),
            (None, Some(id)) => {
                let key = id
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| id.to_string());
                let waiter = self.state.lock().unwrap().waiting.remove(&key);
                if let Some(waiter) = waiter {
                    let _ = waiter.send(message.get("result").cloned().unwrap_or(Value::Null));
                }
            }
            (None, None) => {}
        }
    }

    fn request(self: Arc<Self>, method: &str, id: &Value, params: Value) {
        match method {
            "initialize" => {
                if let Some(message) = &self.script.init_error {
                    self.error(id, -32000, message);
                    return;
                }
                let delay = Duration::from_millis(if self.identity.key {
                    self.script
                        .init_delay_ms_with_key
                        .max(self.script.init_delay_ms)
                } else {
                    self.script.init_delay_ms
                });
                let id = id.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(delay).await;
                    if let Some(gate) = &self.init_gate
                        && !gate_opened(gate, INIT_GATE_LIMIT).await
                    {
                        // No answer: the start that asked is long over.
                        self.log.line("initialize gate never opened");
                        return;
                    }
                    let capabilities = if self.script.advertise_system_prompt_append {
                        json!({
                            "loadSession": false,
                            "sessionCapabilities": {"close": {}},
                            "_meta": {"antigravity": {"tier": true, "systemPrompt": {"append": true}}},
                        })
                    } else {
                        json!({"loadSession": false, "sessionCapabilities": {"close": {}}})
                    };
                    self.respond(
                        &id,
                        json!({
                            "protocolVersion": 1,
                            "agentCapabilities": capabilities,
                            "agentInfo": {"name": "mock-agent", "version": "0.0.0"},
                            "authMethods": [],
                        }),
                    );
                });
            }
            "session/new" => {
                if let Some(message) = &self.script.session_error {
                    self.log.line("new refused");
                    self.error(id, -32000, message);
                    return;
                }
                let prefix = if self.identity.key { "key" } else { "mock" };
                let session = format!(
                    "{prefix}-{}",
                    self.next_session.fetch_add(1, Ordering::Relaxed)
                );
                let initial_model = if self.script.empty_initial_models {
                    ""
                } else {
                    "mock-large"
                };
                {
                    let mut state = self.state.lock().unwrap();
                    state.sessions.insert(session.clone(), 0);
                    state.session_config.insert(
                        session.clone(),
                        HashMap::from([
                            ("model".to_string(), initial_model.to_string()),
                            ("thought_level".to_string(), "high".to_string()),
                            ("mode".to_string(), "auto".to_string()),
                        ]),
                    );
                }
                let extra = params
                    .get("additionalDirectories")
                    .map(|d| format!(" dirs={d}"))
                    .unwrap_or_default();
                let mcp_names: Vec<&str> = params
                    .get("mcpServers")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|s| s.get("name").and_then(Value::as_str))
                            .collect()
                    })
                    .unwrap_or_default();
                let mcp_tag = if mcp_names.is_empty() {
                    String::new()
                } else {
                    format!(" mcp=[{}]", mcp_names.join(","))
                };
                let cwd_tag = params
                    .get("cwd")
                    .and_then(Value::as_str)
                    .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
                    .map(|name| format!(" cwd={name}"))
                    .unwrap_or_default();
                let append_tag = params
                    .pointer("/_meta/antigravity/systemPrompt/append")
                    .and_then(Value::as_str)
                    .and_then(|text| text.lines().find(|l| !l.trim().is_empty()))
                    .map(|first| format!(" append={}", first.trim()))
                    .unwrap_or_default();
                self.log.line(&format!(
                    "new {session}{extra}{mcp_tag}{cwd_tag}{append_tag}"
                ));
                self.respond(
                    id,
                    json!({
                        "sessionId": session,
                        "configOptions": [
                            {"id": "model", "currentValue": initial_model},
                            {"id": "thought_level", "currentValue": "high"},
                            {"id": "mode", "currentValue": "auto",
                             "options": [{"value": "default"}, {"value": "auto"}]},
                        ],
                    }),
                );
            }
            "session/set_config_option" => {
                let session = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let key = params.get("configId").and_then(Value::as_str).unwrap_or("");
                let value = params.get("value").and_then(Value::as_str).unwrap_or("");
                let exists = self.state.lock().unwrap().sessions.contains_key(session);
                if !exists {
                    self.error(id, -32602, "unknown session");
                    return;
                }
                if (self.script.empty_initial_models
                    || (self.identity.key
                        && self
                            .script
                            .reject_models_with_key
                            .iter()
                            .any(|m| m == value)))
                    && key == "model"
                {
                    self.log
                        .line(&format!("set-rejected {key}={value} ({session})"));
                    self.error(id, -32602, &format!("Unknown model ID: {value}"));
                    return;
                }
                let rejected = {
                    let mut state = self.state.lock().unwrap();
                    let turns = state.sessions.get(session).copied().unwrap_or(0);
                    if self.script.reject_mid_session_config && turns > 0 {
                        true
                    } else {
                        if let Some(cfg) = state.session_config.get_mut(session) {
                            cfg.insert(key.to_string(), value.to_string());
                        }
                        false
                    }
                };
                if rejected {
                    self.log
                        .line(&format!("set-rejected {key}={value} ({session})"));
                    self.error(id, -32602, "mid-session config rejected");
                } else {
                    self.log.line(&format!("set {key}={value} ({session})"));
                    self.respond(id, json!({"configOptions": []}));
                }
            }
            "session/close" => {
                let session = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                {
                    let mut state = self.state.lock().unwrap();
                    state.sessions.remove(session);
                    state.session_config.remove(session);
                    state.cancels.remove(session);
                }
                self.log.line(&format!("close {session}"));
                self.respond(id, json!({}));
            }
            "session/prompt" => {
                let id = id.clone();
                tokio::spawn(async move { self.prompt(id, params).await });
            }
            other => self.error(id, -32601, &format!("{other} is not supported")),
        }
    }

    async fn prompt(self: Arc<Self>, id: Value, params: Value) {
        let session = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let blocks = params
            .get("prompt")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let text: String = blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect();
        let attach_summary: Vec<String> = blocks
            .iter()
            .filter_map(|b| match b.get("type").and_then(Value::as_str) {
                Some("image") => {
                    let mime = b.get("mimeType").and_then(Value::as_str).unwrap_or("?");
                    let len = b
                        .get("data")
                        .and_then(Value::as_str)
                        .map(str::len)
                        .unwrap_or(0);
                    Some(format!("image:{mime}:b64={len}"))
                }
                Some("resource") => {
                    let res = b.get("resource")?;
                    let uri = res.get("uri").and_then(Value::as_str).unwrap_or("?");
                    let mime = res.get("mimeType").and_then(Value::as_str).unwrap_or("?");
                    let len = res
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::len)
                        .unwrap_or(0);
                    Some(format!("resource:{uri}:{mime}:len={len}"))
                }
                _ => None,
            })
            .collect();
        let attach_tag = if attach_summary.is_empty() {
            String::new()
        } else {
            format!(" [{}]", attach_summary.join(" "))
        };
        let cancel = Arc::new(Notify::new());
        let turn = {
            let mut state = self.state.lock().unwrap();
            match state.sessions.get_mut(&session) {
                Some(turns) => {
                    *turns += 1;
                    let turn = *turns;
                    state.cancels.insert(session.clone(), Arc::clone(&cancel));
                    turn
                }
                None => {
                    drop(state);
                    self.error(&id, -32602, "unknown session");
                    return;
                }
            }
        };
        let (meta_cid, meta_tid) = parse_turn_metadata(&text);
        // Strip `[Turn metadata: ...]` and injected `<untrusted_threads_context>`
        // / `<untrusted_conversation_history>` blocks when logging and running
        // standard pattern matching so prior turns quoted in context cannot
        // hijack new turns or break `prompt mock-N <request>` log assertions.
        // Rules with `match_raw: true` still match against `body` directly, and
        // `Step::Echo` still emits the complete raw prompt sent over ACP.
        let body = text
            .strip_prefix("[Turn metadata: ")
            .and_then(|rest| rest.split_once("]\n\n").map(|(_, b)| b))
            .unwrap_or(&text);
        let cleaned = strip_injected_thread_context(body);
        self.log
            .line(&format!("prompt {session} {cleaned}{attach_tag}"));

        let steps = self
            .script
            .turns
            .iter()
            .find(|t| {
                if t.match_raw {
                    body.contains(&t.pattern)
                } else {
                    cleaned.contains(&t.pattern)
                }
            })
            .map(|t| t.steps.clone())
            .unwrap_or_else(|| self.script.default.clone());

        // Updates can still arrive between the cancel and the response (agy
        // sent one); a late chunk makes sure the daemon does not carry it
        // into the next answer.
        let cancelled = || {
            self.log.line("turn cancelled");
            self.chunk(&session, " (late chunk of a cancelled turn)");
            self.respond(&id, json!({"stopReason": "cancelled"}));
        };

        for step in steps {
            match step {
                Step::Chunk(chunk) => self.chunk(&session, &chunk),
                Step::TurnInfo => self.chunk(&session, &format!("turn {turn} in {session}")),
                Step::ConfigInfo => {
                    let (model, thought) = {
                        let state = self.state.lock().unwrap();
                        let cfg = state.session_config.get(&session);
                        (
                            cfg.and_then(|c| c.get("model"))
                                .cloned()
                                .unwrap_or_default(),
                            cfg.and_then(|c| c.get("thought_level"))
                                .cloned()
                                .unwrap_or_default(),
                        )
                    };
                    self.chunk(
                        &session,
                        &format!("model={model} thought={thought} turn={turn} in {session}"),
                    );
                }
                Step::AttachmentInfo => {
                    self.chunk(&session, &format!("{text}{attach_tag}"));
                }
                Step::AuthInfo => {
                    let auth = if self.identity.key {
                        "api_key"
                    } else {
                        "oauth"
                    };
                    self.chunk(
                        &session,
                        &format!(
                            "auth={auth} dir={} actor={}",
                            self.identity.dir, self.identity.actor
                        ),
                    );
                }
                Step::Echo => self.chunk(&session, &format!("you said: {text}")),
                Step::Signal(name) => {
                    let notify = {
                        let mut state = self.state.lock().unwrap();
                        let entry = state
                            .barriers
                            .entry(name)
                            .or_insert_with(|| (false, Arc::new(Notify::new())));
                        entry.0 = true;
                        Arc::clone(&entry.1)
                    };
                    notify.notify_waiters();
                }
                Step::WaitFor(name) => loop {
                    let notify = {
                        let mut state = self.state.lock().unwrap();
                        let entry = state
                            .barriers
                            .entry(name.clone())
                            .or_insert_with(|| (false, Arc::new(Notify::new())));
                        Arc::clone(&entry.1)
                    };
                    // Made before the flag is read: from here on it gets
                    // every signal. Made after, it would miss the signal of
                    // a turn that started in the same moment, and wait for
                    // ever.
                    let notified = notify.notified();
                    let signaled = self
                        .state
                        .lock()
                        .unwrap()
                        .barriers
                        .get(&name)
                        .is_some_and(|entry| entry.0);
                    if signaled {
                        break;
                    }
                    tokio::select! {
                        () = notified => {}
                        () = cancel.notified() => return cancelled(),
                    }
                },
                Step::ResetBarrier(name) => {
                    self.state.lock().unwrap().barriers.remove(&name);
                }
                step @ (Step::McpThreads { .. } | Step::McpHosts { .. }) => {
                    let (
                        server_name,
                        subcmd,
                        log_prefix,
                        tool,
                        arguments,
                        echo_result,
                        continue_on_deny,
                    ) = match step {
                        Step::McpThreads {
                            tool,
                            arguments,
                            echo_result,
                            continue_on_deny,
                        } => (
                            "threads",
                            "mcp-threads",
                            "mcp_threads",
                            tool,
                            arguments,
                            echo_result,
                            continue_on_deny,
                        ),
                        Step::McpHosts {
                            tool,
                            arguments,
                            echo_result,
                            continue_on_deny,
                        } => (
                            "hosts",
                            "mcp-hosts",
                            "mcp_hosts",
                            tool,
                            arguments,
                            echo_result,
                            continue_on_deny,
                        ),
                        _ => unreachable!(),
                    };
                    let base_args = if arguments.is_null() {
                        json!({})
                    } else {
                        arguments
                    };
                    let resolved_args = resolve_placeholders(base_args, meta_cid, meta_tid);
                    let req_num = self.next_request.fetch_add(1, Ordering::Relaxed);
                    let call = format!("call_{req_num}");
                    let request = req_num.to_string();
                    let input = json!({
                        "ServerName": server_name,
                        "ToolName": tool,
                        "Arguments": resolved_args,
                    });
                    let tool_call = json!({
                        "sessionUpdate": "tool_call",
                        "toolCallId": call,
                        "name": "call_mcp_tool",
                        "args": input,
                        "status": "in_progress",
                        "kind": "other",
                        "title": format!("MCP Tool {tool}"),
                        "rawInput": input,
                    });
                    self.update(&session, tool_call.clone());
                    let (tx, rx) = oneshot::channel();
                    self.state
                        .lock()
                        .unwrap()
                        .waiting
                        .insert(request.clone(), tx);
                    self.send(json!({
                        "jsonrpc": "2.0",
                        "id": request,
                        "method": "session/request_permission",
                        "params": {
                            "sessionId": session,
                            "toolCall": tool_call,
                            "options": [
                                {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                {"optionId": "deny", "name": "Deny", "kind": "reject_once"},
                            ],
                        },
                    }));
                    let answer = tokio::select! {
                        answer = rx => answer.unwrap_or(Value::Null),
                        () = cancel.notified() => {
                            self.state.lock().unwrap().waiting.remove(&request);
                            self.update(
                                &session,
                                json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "cancelled"}),
                            );
                            return cancelled();
                        }
                    };
                    let choice = match answer.pointer("/outcome/optionId").and_then(Value::as_str) {
                        Some("allow") => "allow_once",
                        Some("deny") => "reject_once",
                        _ => "cancelled",
                    };
                    self.log.line(&format!("permission {choice} {tool}"));
                    if choice != "allow_once" {
                        self.update(
                            &session,
                            json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "failed"}),
                        );
                        if !continue_on_deny {
                            self.respond(&id, json!({"stopReason": "end_turn"}));
                            return;
                        }
                        continue;
                    }

                    let mcp_result = self
                        .run_internal_mcp_stdio(server_name, subcmd, &tool, &resolved_args, &cancel)
                        .await;
                    match mcp_result {
                        McpExecOutcome::Cancelled => {
                            self.update(
                                &session,
                                json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "cancelled"}),
                            );
                            return cancelled();
                        }
                        McpExecOutcome::Completed { text, is_error } => {
                            self.log.line(&format!(
                                "{log_prefix} {tool} {}",
                                if is_error { "err" } else { "ok" }
                            ));
                            self.update(
                                &session,
                                json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "completed"}),
                            );
                            if echo_result && !text.is_empty() {
                                self.chunk(&session, &text);
                            }
                        }
                        McpExecOutcome::TransportError(err) => {
                            self.log.line(&format!("{log_prefix} {tool} failed: {err}"));
                            self.update(
                                &session,
                                json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "failed"}),
                            );
                            self.error(&id, -32000, &err);
                            return;
                        }
                    }
                }
                Step::SleepMs(ms) => {
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_millis(ms)) => {}
                        () = cancel.notified() => return cancelled(),
                    }
                }
                Step::Hang => {
                    cancel.notified().await;
                    return cancelled();
                }
                Step::HangUninterruptible => {
                    std::future::pending::<()>().await;
                }
                Step::Permission {
                    command,
                    summary,
                    kind,
                    server,
                    arguments,
                    initial_status,
                    tool,
                    continue_on_deny,
                } => {
                    // Derive toolCallId and JSON-RPC id from a single atomic increment so
                    // concurrent sessions cannot collide on toolCallId.
                    let req_num = self.next_request.fetch_add(1, Ordering::Relaxed);
                    let call = format!("call_{req_num}");
                    let (tool_name, title, mut input) = if let Some(server) = server {
                        let args_obj = arguments.unwrap_or_else(|| json!({}));
                        (
                            "call_mcp_tool",
                            format!("MCP Tool {command}"),
                            json!({"ServerName": server, "ToolName": command, "Arguments": args_obj}),
                        )
                    } else if kind == "execute" {
                        (
                            "run_command",
                            command.clone(),
                            json!({"CommandLine": command, "WaitMsBeforeAsync": 5000}),
                        )
                    } else {
                        ("tool_action", command.clone(), json!({"target": command}))
                    };
                    if let Some(summary) = &summary {
                        input["toolSummary"] = json!(summary);
                    }
                    let tool = json!({
                        "sessionUpdate": "tool_call",
                        "toolCallId": call,
                        "name": tool.as_deref().unwrap_or(tool_name),
                        "args": input,
                        "status": initial_status.as_deref().unwrap_or("pending"),
                        "kind": kind,
                        "title": title,
                        "rawInput": input,
                    });
                    self.update(&session, tool.clone());
                    let request = req_num.to_string();
                    let (tx, rx) = oneshot::channel();
                    self.state
                        .lock()
                        .unwrap()
                        .waiting
                        .insert(request.clone(), tx);
                    self.send(json!({
                        "jsonrpc": "2.0",
                        "id": request,
                        "method": "session/request_permission",
                        "params": {
                            "sessionId": session,
                            "toolCall": tool,
                            "options": [
                                {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                {"optionId": "deny", "name": "Deny", "kind": "reject_once"},
                            ],
                        },
                    }));
                    let answer = tokio::select! {
                        answer = rx => answer.unwrap_or(Value::Null),
                        () = cancel.notified() => {
                            self.state.lock().unwrap().waiting.remove(&request);
                            return cancelled();
                        }
                    };
                    let choice = match answer.pointer("/outcome/optionId").and_then(Value::as_str) {
                        Some("allow") => "allow_once",
                        Some("deny") => "reject_once",
                        _ => "cancelled",
                    };
                    self.log.line(&format!("permission {choice} {command}"));
                    let status = if choice == "allow_once" {
                        "completed"
                    } else {
                        "failed"
                    };
                    self.update(
                        &session,
                        json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": status}),
                    );
                    if choice != "allow_once" && !continue_on_deny {
                        self.respond(&id, json!({"stopReason": "end_turn"}));
                        return;
                    }
                }
                Step::ToolCall {
                    kind,
                    title,
                    summary,
                } => {
                    let call =
                        format!("call_{}", self.next_request.fetch_add(1, Ordering::Relaxed));
                    let mut tool = json!({
                        "sessionUpdate": "tool_call",
                        "toolCallId": call,
                        "status": "in_progress",
                        "kind": kind,
                    });
                    if let Some(title) = title {
                        tool["title"] = json!(title);
                    }
                    if let Some(summary) = summary {
                        tool["rawInput"] = json!({"toolSummary": summary});
                        tool["args"] = json!({"toolSummary": summary});
                    }
                    self.update(&session, tool);
                    self.update(
                        &session,
                        json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "completed"}),
                    );
                }
                Step::Exit(code) => {
                    self.log.line(&format!("exit {code}"));
                    std::process::exit(code);
                }
                Step::Raw(line) => {
                    let _ = self.out.send(line);
                }
                Step::Huge(size) => {
                    let _ = self.out.send("x".repeat(size));
                }
                Step::Stop(reason) => {
                    self.respond(&id, json!({"stopReason": reason}));
                    return;
                }
                Step::Error { code, message } => {
                    self.error(&id, code, &message);
                    return;
                }
                Step::Update(update) => self.update(&session, update),
            }
        }
        self.update(
            &session,
            json!({"sessionUpdate": "usage_update", "used": 1, "size": 2}),
        );
        self.respond(&id, json!({"stopReason": "end_turn"}));
    }

    fn chunk(&self, session: &str, text: &str) {
        self.update(
            session,
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}),
        );
    }

    async fn run_internal_mcp_stdio(
        &self,
        server_name: &str,
        subcmd: &str,
        tool: &str,
        arguments: &Value,
        cancel: &Notify,
    ) -> McpExecOutcome {
        let mcp_cfg = self
            .identity
            .gemini_dir
            .clone()
            .or_else(|| {
                std::env::var_os("HEY_COMPUTER_STATE_DIR").map(|s| PathBuf::from(s).join("agy"))
            })
            .and_then(|dir| {
                std::fs::read_to_string(dir.join("config/mcp_config.json"))
                    .ok()
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            });
        let sock_ptr = format!("/mcpServers/{server_name}/env/HEY_COMPUTER_SOCKET");
        let actor_ptr = format!("/mcpServers/{server_name}/env/HEY_COMPUTER_ACTOR");
        let mcp_socket = mcp_cfg.as_ref().and_then(|cfg| {
            cfg.pointer(&sock_ptr)
                .and_then(Value::as_str)
                .map(String::from)
        });
        let mcp_actor = mcp_cfg.as_ref().and_then(|cfg| {
            cfg.pointer(&actor_ptr)
                .and_then(Value::as_str)
                .map(String::from)
        });

        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                return McpExecOutcome::TransportError(format!("resolving current_exe: {e}"));
            }
        };
        let mut cmd = tokio::process::Command::new(exe);
        cmd.arg(subcmd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        if let Some(sock) = mcp_socket {
            cmd.env("HEY_COMPUTER_SOCKET", sock);
        }
        if let Some(actor) = mcp_actor {
            cmd.env(crate::protocol::ACTOR_ENV, actor);
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                return McpExecOutcome::TransportError(format!("spawning {subcmd}: {e}"));
            }
        };
        let Some(mut stdin) = child.stdin.take() else {
            return McpExecOutcome::TransportError("missing child stdin".to_string());
        };
        let Some(stdout) = child.stdout.take() else {
            return McpExecOutcome::TransportError("missing child stdout".to_string());
        };

        let init_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"protocolVersion": "2024-11-05"},
        });
        let call_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": tool,
                "arguments": arguments,
            },
        });
        let payload = format!("{init_req}\n{call_req}\n");
        if let Err(e) = stdin.write_all(payload.as_bytes()).await {
            return McpExecOutcome::TransportError(format!("writing to mcp-threads: {e}"));
        }
        if let Err(e) = stdin.flush().await {
            return McpExecOutcome::TransportError(format!("flushing mcp-threads stdin: {e}"));
        }

        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let outcome = loop {
            line.clear();
            let read_res = tokio::select! {
                res = reader.read_line(&mut line) => res,
                () = cancel.notified() => {
                    drop(stdin);
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    return McpExecOutcome::Cancelled;
                }
            };
            match read_res {
                Ok(0) => {
                    break McpExecOutcome::TransportError(
                        "mcp-threads closed stdout before answering".to_string(),
                    );
                }
                Ok(_) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                        continue;
                    };
                    if msg.get("id") != Some(&json!(2)) {
                        continue;
                    }
                    if let Some(err) = msg.get("error") {
                        let text = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("mcp-threads JSON-RPC error")
                            .to_string();
                        break McpExecOutcome::Completed {
                            text,
                            is_error: true,
                        };
                    }
                    let is_error = msg
                        .pointer("/result/isError")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let text = msg
                        .pointer("/result/content/0/text")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .unwrap_or_else(|| {
                            msg.get("result")
                                .cloned()
                                .unwrap_or(Value::Null)
                                .to_string()
                        });
                    break McpExecOutcome::Completed { text, is_error };
                }
                Err(e) => {
                    break McpExecOutcome::TransportError(format!(
                        "reading mcp-threads stdout: {e}"
                    ));
                }
            }
        };
        drop(stdin);
        let _ = child.wait().await;
        outcome
    }
}

enum McpExecOutcome {
    Completed { text: String, is_error: bool },
    Cancelled,
    TransportError(String),
}

fn parse_turn_metadata(raw: &str) -> (Option<u64>, Option<u64>) {
    let Some(rest) = raw.strip_prefix("[Turn metadata: ") else {
        return (None, None);
    };
    let Some((meta, _)) = rest.split_once(']') else {
        return (None, None);
    };
    let mut cid = None;
    let mut tid = None;
    for part in meta.split(',') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix("conversation_id=") {
            cid = v.trim().parse().ok();
        } else if let Some(v) = part.strip_prefix("turn_id=") {
            tid = v.trim().parse().ok();
        }
    }
    (cid, tid)
}

fn strip_injected_thread_context(body: &str) -> String {
    let mut out = body.to_string();
    for tag in [
        "untrusted_threads_context",
        "untrusted_conversation_history",
    ] {
        out = strip_xml_tag_block(out, tag);
    }
    out.trim().to_string()
}

fn strip_xml_tag_block(mut s: String, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    while let Some(start) = s.find(&open) {
        let Some(rel_end) = s[start..].find(&close) else {
            break;
        };
        let mut end = start + rel_end + close.len();
        if s[end..].starts_with("\n\n") {
            end += 2;
        } else if s[end..].starts_with('\n') {
            end += 1;
        }
        s.replace_range(start..end, "");
    }
    while s.contains("\n\n\n") {
        s = s.replace("\n\n\n", "\n\n");
    }
    s
}

fn resolve_placeholders(val: Value, cid: Option<u64>, tid: Option<u64>) -> Value {
    match val {
        Value::String(s) => {
            if s == "$TURN_ID" {
                if let Some(t) = tid {
                    return json!(t);
                }
                Value::String(s)
            } else if s == "$CONVERSATION_ID" {
                if let Some(c) = cid {
                    return json!(c);
                }
                Value::String(s)
            } else {
                let mut out = s;
                if let Some(c) = cid {
                    out = out.replace("$CONVERSATION_ID", &c.to_string());
                }
                if let Some(t) = tid {
                    out = out.replace("$TURN_ID", &t.to_string());
                }
                Value::String(out)
            }
        }
        Value::Array(arr) => Value::Array(
            arr.into_iter()
                .map(|v| resolve_placeholders(v, cid, tid))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, resolve_placeholders(v, cid, tid)))
                .collect(),
        ),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_wait_for_the_gate_file_ends_without_the_file() {
        let dir = std::env::temp_dir().join(format!("hc-mock-gate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let gate = dir.join("gate");
        assert!(!gate_opened(&gate, Duration::from_millis(30)).await);
        std::fs::write(&gate, "").unwrap();
        assert!(gate_opened(&gate, Duration::from_millis(30)).await);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Prompts run at the same time and each of them logs. A test that reads
    /// the log for one line does not find it when two lines ran into each
    /// other.
    #[test]
    fn lines_of_writers_at_the_same_time_stay_whole() {
        let dir = std::env::temp_dir().join(format!("hc-mock-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("log");
        let log = Arc::new(Logger(Some(path.clone())));
        let writers: Vec<_> = (0..8)
            .map(|writer| {
                let log = log.clone();
                std::thread::spawn(move || {
                    for line in 0..200 {
                        log.line(&format!("writer {writer} line {line}"));
                    }
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        let whole = |line: &str| {
            let words: Vec<&str> = line.split(' ').collect();
            matches!(words[..], ["writer", writer, "line", number]
                if writer.parse::<u32>().is_ok() && number.parse::<u32>().is_ok())
        };
        let broken: Vec<&str> = text.lines().filter(|line| !whole(line)).collect();
        assert!(broken.is_empty(), "{} of them: {broken:?}", broken.len());
        assert_eq!(text.lines().count(), 8 * 200);
    }
}
