//! A small client for the Agent Client Protocol over a child's stdio.
//!
//! Newline-delimited JSON-RPC 2.0, protocol version 1. Hand-written on
//! purpose: agy sends fields outside the specification (`name`, `args` on
//! tool calls, snake_case twins of capability keys, string request ids), and
//! this only needs the handful of messages a one-shot assistant uses.
//!
//! The connection owns the child. Its stdout is read by one task that hands
//! responses to whoever is waiting for them and everything else (session
//! updates, permission requests, the end of the stream) to one channel, which
//! the conductor reads.
//!
//! What agy does on this wire (measured on agy 1.5.13):
//!
//! - `initialize` → `session/new {cwd, mcpServers}` →
//!   `session/set_config_option` (model, thought level; mode if needed) →
//!   `session/prompt`. Answers stream as `session/update`, and the prompt
//!   returns a `stopReason`. There is no `authenticate`: the login is in the
//!   keyring. `--model`, `--effort` and `--mode` before `acp` are ignored;
//!   model and effort are per session.
//! - In default mode a tool call arrives as `session/request_permission` with
//!   `allow_once` / `reject_once`.
//! - With an API key (`"modelProvider": "gemini"` in `settings.json` plus
//!   `GEMINI_API_KEY`), an API error comes as an ordinary
//!   `agent_message_chunk` starting `⚠ agent executor error:` with
//!   `stopReason: end_turn`, and an unreachable base URL makes the prompt hang
//!   until it is cancelled. The key travels as an `X-Goog-Api-Key` header,
//!   never in the URL, and nothing went to the Cloud Code endpoint, which the
//!   daemon points at a closed port as a guard. The two sign-ins know
//!   different model ids (API-key mode rejected `gemini-helium` on 1.5.29),
//!   hence `automation.fallback_model`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};

use crate::lines::{self, Line};

/// The longest line read from the agent. A tool call can carry a whole file;
/// anything larger is skipped, not fatal.
pub const MAX_AGENT_LINE: usize = 32 * 1024 * 1024;

/// How much of the agent's stderr is kept to explain its death.
const STDERR_TAIL: usize = 4096;

/// Events routed to one subscribed ACP session.
#[derive(Debug)]
pub enum SessionEvent {
    /// `session/update` for this session.
    Update(Value),
    /// `session/request_permission` for this session; answer via [`Client::respond`].
    Permission { id: Value, params: Value },
}

/// A JSON-RPC error object, as the agent sent it.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        match &self.data {
            Some(Value::String(detail)) if !detail.is_empty() => write!(f, ": {detail}"),
            Some(Value::Object(map)) => match map.get("message").or_else(|| map.get("details")) {
                Some(Value::String(detail)) if !detail.is_empty() => write!(f, ": {detail}"),
                _ => Ok(()),
            },
            _ => Ok(()),
        }
    }
}

#[derive(Debug)]
pub enum CallError {
    /// The agent answered with an error.
    Rpc(RpcError),
    /// The agent went away before answering.
    Closed,
    Timeout(Duration),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rpc(e) => write!(f, "{e}"),
            Self::Closed => f.write_str("the agent exited"),
            Self::Timeout(t) => write!(f, "no answer within {t:?}"),
        }
    }
}

impl std::error::Error for CallError {}

/// How the agent ended: its exit status and the last lines of its stderr,
/// which are shown to the user but logged at debug only (they are agy's,
/// and nothing says what they may contain).
#[derive(Debug, Clone)]
pub struct Ended {
    pub status: String,
    pub tail: String,
}

impl fmt::Display for Ended {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.status)?;
        if !self.tail.is_empty() {
            write!(f, ": {}", self.tail)?;
        }
        Ok(())
    }
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, CallError>>>>>;
type SessionMap = Arc<Mutex<HashMap<String, (u64, mpsc::UnboundedSender<SessionEvent>)>>>;

/// RAII subscription to one ACP session's `session/update` and
/// `session/request_permission` stream. Dropping it unregisters the session
/// so late updates from a cancelled turn are discarded before the next turn
/// subscribes.
pub struct SessionSubscription {
    session: String,
    token: u64,
    rx: mpsc::UnboundedReceiver<SessionEvent>,
    sessions: SessionMap,
}

impl SessionSubscription {
    pub async fn recv(&mut self) -> Option<SessionEvent> {
        self.rx.recv().await
    }
}

impl Drop for SessionSubscription {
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

/// Cloneable JSON-RPC handle shared across concurrent lanes on one agent process.
#[derive(Clone)]
pub struct Client {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    next_id: Arc<AtomicU64>,
    sessions: SessionMap,
    next_sub: Arc<AtomicU64>,
}

impl Client {
    /// Subscribe to all updates and permission requests for `session`.
    pub fn subscribe(&self, session: &str) -> SessionSubscription {
        let token = self.next_sub.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        if let Ok(mut map) = self.sessions.lock() {
            map.insert(session.to_string(), (token, tx));
        }
        SessionSubscription {
            session: session.to_string(),
            token,
            rx,
            sessions: Arc::clone(&self.sessions),
        }
    }

    /// Send a request and get a receiver for its answer, so the caller can
    /// wait for it alongside the agent's other messages.
    pub fn start_call(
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
        if self.out.send(line.to_string()).is_err()
            && let Ok(mut pending) = self.pending.lock()
            && let Some(tx) = pending.remove(&id)
        {
            let _ = tx.send(Err(CallError::Closed));
        }
        rx
    }

    /// Send a request and wait for its answer.
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        let rx = self.start_call(method, params);
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(CallError::Closed),
            Err(_) => Err(CallError::Timeout(timeout)),
        }
    }

    pub fn notify(&self, method: &str, params: Value) {
        let line = json!({"jsonrpc": "2.0", "method": method, "params": params});
        let _ = self.out.send(line.to_string());
    }

    /// Answer a request the agent made. The id goes back exactly as it came:
    /// agy numbers its requests with strings.
    pub fn respond(&self, id: Value, result: Value) {
        let line = json!({"jsonrpc": "2.0", "id": id, "result": result});
        let _ = self.out.send(line.to_string());
    }
}

pub struct Connection {
    child: Child,
    /// The child leads its own process group, so the shells and tools it
    /// starts can be killed with it.
    pgid: Option<i32>,
    client: Client,
    stderr: Arc<Mutex<String>>,
}

/// Variables that sign agy in with an API key (or point it at another
/// endpoint). The OAuth agent never gets them, whatever the daemon inherited,
/// and the API-key agent only the ones the daemon sets itself.
pub const API_KEY_ENV: &[&str] = &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GEMINI_BASE_URL"];

/// What one agent process gets in its environment beyond the daemon's own.
/// `Debug` prints variable names only: values can be an API key.
#[derive(Default)]
pub struct AgentEnv {
    pub set: Vec<(&'static str, String)>,
    pub remove: Vec<&'static str>,
}

impl std::fmt::Debug for AgentEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentEnv")
            .field("set", &self.set.iter().map(|(k, _)| *k).collect::<Vec<_>>())
            .field("remove", &self.remove)
            .finish()
    }
}

/// The agent's command: its stdio piped, its own process group, and the
/// daemon's variables plus `env`.
pub fn build_command(
    argv: &[String],
    cwd: &Path,
    state_dir: &Path,
    env: &AgentEnv,
) -> Result<Command> {
    let (program, args) = argv.split_first().context("the agent command is empty")?;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .env("HEY_COMPUTER_STATE_DIR", state_dir)
        .env("HEY_COMPUTER_ARTIFACTS_DIR", state_dir.join("artifacts"))
        .env("HEY_COMPUTER_AGENT_TURN", "1")
        .env_remove("HEY_COMPUTER_CALLER")
        .env_remove("HEY_COMPUTER_ORCHESTRATED_SESSION_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    if let Some(tmux_tmpdir) = crate::context::detect_tmux_tmpdir() {
        cmd.env("TMUX_TMPDIR", tmux_tmpdir);
    }
    for name in &env.remove {
        cmd.env_remove(name);
    }
    for (name, value) in &env.set {
        cmd.env(name, value);
    }
    Ok(cmd)
}

impl Connection {
    /// Start the agent and the tasks that read and write its stdio.
    /// Returns the connection owner and a one-shot fired when stdout reaches EOF.
    pub fn spawn(
        argv: &[String],
        cwd: &Path,
        state_dir: &Path,
    ) -> Result<(Self, oneshot::Receiver<()>)> {
        Self::spawn_with_env(argv, cwd, state_dir, &AgentEnv::default())
    }

    /// [`Connection::spawn`] with per-agent environment changes.
    pub fn spawn_with_env(
        argv: &[String],
        cwd: &Path,
        state_dir: &Path,
        env: &AgentEnv,
    ) -> Result<(Self, oneshot::Receiver<()>)> {
        Self::spawn_command(build_command(argv, cwd, state_dir, env)?)
    }

    /// Start a command from [`build_command`] that the caller prepared further.
    pub fn spawn_command(mut cmd: Command) -> Result<(Self, oneshot::Receiver<()>)> {
        let program = cmd.as_std().get_program().to_string_lossy().into_owned();
        let mut child = cmd.spawn().with_context(|| format!("starting {program}"))?;
        let pgid = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .filter(|&id| id > 1);

        let stdin = child.stdin.take().context("no stdin")?;
        let stdout = child.stdout.take().context("no stdout")?;
        let stderr = child.stderr.take().context("no stderr")?;

        let (out, mut lines_out) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            let mut stdin = stdin;
            while let Some(line) = lines_out.recv().await {
                if tracing::enabled!(tracing::Level::TRACE) {
                    tracing::trace!("acp ← {}", redact_outbound_for_trace(&line));
                }
                let written = async {
                    stdin.write_all(line.as_bytes()).await?;
                    stdin.write_all(b"\n").await?;
                    stdin.flush().await
                };
                if let Err(e) = written.await {
                    tracing::debug!("cannot write to the agent: {e}");
                    return;
                }
            }
        });

        let tail = Arc::new(Mutex::new(String::new()));
        let stderr_tail = Arc::clone(&tail);
        tokio::spawn(read_stderr_lossy(BufReader::new(stderr), stderr_tail));

        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let sessions: SessionMap = Arc::new(Mutex::new(HashMap::new()));
        let (exited_tx, exited_rx) = oneshot::channel();
        tokio::spawn(read_loop(
            BufReader::new(stdout),
            Arc::clone(&pending),
            Arc::clone(&sessions),
            exited_tx,
            out.clone(),
        ));

        let client = Client {
            out,
            pending,
            next_id: Arc::new(AtomicU64::new(1)),
            sessions,
            next_sub: Arc::new(AtomicU64::new(1)),
        };

        Ok((
            Self {
                child,
                pgid,
                client,
                stderr: tail,
            },
            exited_rx,
        ))
    }

    pub fn client(&self) -> Client {
        self.client.clone()
    }

    pub fn start_call(
        &self,
        method: &str,
        params: Value,
    ) -> oneshot::Receiver<Result<Value, CallError>> {
        self.client.start_call(method, params)
    }

    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        self.client.call(method, params, timeout).await
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.client.notify(method, params);
    }

    pub fn respond(&self, id: Value, result: Value) {
        self.client.respond(id, result);
    }

    /// The last lines the agent wrote to stderr.
    pub fn stderr_tail(&self) -> String {
        self.stderr
            .lock()
            .map(|t| t.trim().to_string())
            .unwrap_or_default()
    }

    /// Why the agent is gone.
    pub async fn reap(mut self) -> Ended {
        let status = match tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await {
            Ok(Ok(status)) => status.to_string(),
            Ok(Err(e)) => format!("unknown exit ({e})"),
            Err(_) => {
                self.kill_group(libc::SIGKILL);
                "still running, killed".to_string()
            }
        };
        // Clean up any surviving stdio MCP children or backgrounded subprocesses
        // in the agent's process group (while any member lives, the kernel holds
        // the PGID so it cannot be reused).
        self.kill_group(libc::SIGKILL);
        self.pgid = None;
        // The stderr reader may still be draining the last lines.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let tail = last_lines(&self.stderr_tail(), 3);
        Ended { status, tail }
    }

    /// Stop the agent: SIGTERM, then SIGKILL, each to the whole process
    /// group.
    pub async fn shutdown(mut self) {
        self.kill_group(libc::SIGTERM);
        if tokio::time::timeout(Duration::from_secs(3), self.child.wait())
            .await
            .is_err()
        {
            self.kill_group(libc::SIGKILL);
            let _ = self.child.wait().await;
        }
        // Even when the agent exits cleanly on SIGTERM, stdio MCP children or
        // backgrounded subprocesses in `-pgid` may ignore SIGTERM and survive
        // as orphans (while any member lives, the kernel holds the PGID so it
        // cannot be reused). Give cooperative children a brief grace window to
        // finish exiting, then SIGKILL any remaining survivors to match `reap()`.
        if self.group_has_survivors() {
            let deadline = tokio::time::Instant::now() + Duration::from_millis(200);
            while self.group_has_survivors() && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            if self.group_has_survivors() {
                self.kill_group(libc::SIGKILL);
            }
        }
        self.pgid = None;
    }

    fn valid_pgid(&self) -> Option<i32> {
        let pgid = self.pgid?;
        // Never signal 0 (our own group), -1 (all processes), or PID 1, and
        // never signal our own process group.
        if pgid <= 1 {
            return None;
        }
        // SAFETY: getpgrp(2) has no preconditions and touches no memory.
        if pgid == unsafe { libc::getpgrp() } {
            return None;
        }
        Some(pgid)
    }

    fn group_has_survivors(&self) -> bool {
        let Some(pgid) = self.valid_pgid() else {
            return false;
        };
        // SAFETY: kill(2) with signal 0 checks whether any process remains in
        // the dedicated child process group without delivering a signal.
        let rc = unsafe { libc::kill(-pgid, 0) };
        if rc == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }

    fn kill_group(&self, signal: i32) {
        if let Some(pgid) = self.valid_pgid() {
            // SAFETY: kill(2) with a negative pid signals the dedicated child
            // process group created via `process_group(0)`; it touches no
            // memory of ours.
            unsafe {
                libc::kill(-pgid, signal);
            }
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // Whatever the agent started (a shell, a viewer it was asked to open
        // with `&`) is in its group; take the group down with it unless it
        // already exited cleanly.
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            self.kill_group(libc::SIGKILL);
        }
    }
}

fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join(" / ")
}

/// Drain the child's `stderr` until EOF without ever closing the pipe on
/// non-UTF-8 bytes or buffering unbounded lines without `\n`.
async fn read_stderr_lossy<R: tokio::io::AsyncBufRead + Unpin>(
    mut reader: R,
    stderr_tail: Arc<Mutex<String>>,
) {
    const MAX_STDERR_LINE: usize = STDERR_TAIL / 4;
    let mut line = Vec::new();
    let mut discarding = false;
    loop {
        let (consumed, done) = match reader.fill_buf().await {
            Ok([]) => (0, true),
            Ok(buf) => {
                if let Some(nl) = buf.iter().position(|&b| b == b'\n' || b == b'\r') {
                    let slice = &buf[..nl];
                    if !discarding {
                        let room = MAX_STDERR_LINE.saturating_sub(line.len());
                        line.extend_from_slice(&slice[..slice.len().min(room)]);
                    }
                    if !line.is_empty() {
                        let text = String::from_utf8_lossy(&line);
                        tracing::debug!("agent stderr: {text}");
                        if let Ok(mut tail) = stderr_tail.lock() {
                            tail.push_str(&text);
                            tail.push('\n');
                            if tail.len() > STDERR_TAIL {
                                let cut = tail.len() - STDERR_TAIL;
                                let cut = (cut..tail.len())
                                    .find(|&i| tail.is_char_boundary(i))
                                    .unwrap_or(tail.len());
                                tail.drain(..cut);
                            }
                        }
                        line.clear();
                    }
                    discarding = false;
                    (nl + 1, false)
                } else {
                    if !discarding {
                        let room = MAX_STDERR_LINE.saturating_sub(line.len());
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
                let text = String::from_utf8_lossy(&line);
                tracing::debug!("agent stderr: {text}");
                if let Ok(mut tail) = stderr_tail.lock() {
                    tail.push_str(&text);
                    tail.push('\n');
                    if tail.len() > STDERR_TAIL {
                        let cut = tail.len() - STDERR_TAIL;
                        let cut = (cut..tail.len())
                            .find(|&i| tail.is_char_boundary(i))
                            .unwrap_or(tail.len());
                        tail.drain(..cut);
                    }
                }
            }
            break;
        }
    }
}

async fn read_loop<R: tokio::io::AsyncBufRead + Unpin>(
    mut reader: R,
    pending: Pending,
    sessions: SessionMap,
    exited: oneshot::Sender<()>,
    out: mpsc::UnboundedSender<String>,
) {
    loop {
        let line = match lines::read(&mut reader, MAX_AGENT_LINE).await {
            Ok(Line::Text(line)) => line,
            Ok(Line::Eof) => break,
            Ok(Line::TooLong(n)) => {
                tracing::warn!("skipped a {n}-byte line from the agent");
                continue;
            }
            Ok(Line::NotUtf8) => {
                tracing::warn!("skipped a line from the agent that is not UTF-8");
                continue;
            }
            Err(e) => {
                tracing::debug!("reading from the agent: {e}");
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        tracing::trace!("acp → {line}");
        let message: Value = match serde_json::from_str(&line) {
            Ok(Value::Object(map)) => Value::Object(map),
            Ok(_) | Err(_) => {
                tracing::warn!(
                    "skipped a malformed line from the agent ({} bytes)",
                    line.len()
                );
                continue;
            }
        };
        dispatch(message, &pending, &sessions, &out);
    }

    // Nobody will answer the calls still waiting, and every active turn wakes
    // up immediately when its session channel closes.
    if let Ok(mut pending) = pending.lock() {
        for (_, tx) in pending.drain() {
            let _ = tx.send(Err(CallError::Closed));
        }
    }
    if let Ok(mut map) = sessions.lock() {
        map.clear();
    }
    let _ = exited.send(());
}

fn dispatch(
    message: Value,
    pending: &Pending,
    sessions: &SessionMap,
    out: &mpsc::UnboundedSender<String>,
) {
    let method = message.get("method").and_then(Value::as_str);
    let id = message.get("id").cloned().filter(|id| !id.is_null());

    match (method, id) {
        // A request from the agent.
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
                    // Nothing is subscribed to this session; refuse cleanly instead of hanging agy.
                    let line = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {"outcome": {"outcome": "cancelled"}},
                    });
                    let _ = out.send(line.to_string());
                }
            } else {
                // The client advertised no file system and no terminal, so
                // anything else is unexpected; say so instead of leaving the
                // agent waiting.
                tracing::debug!("refusing agent request {method}");
                let line = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": format!("{method} is not supported")},
                });
                let _ = out.send(line.to_string());
            }
        }
        // A notification.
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
        // A response to one of our calls.
        (None, Some(id)) => {
            let Some(id) = id
                .as_u64()
                .or_else(|| id.as_str().and_then(|s| s.parse().ok()))
            else {
                tracing::debug!("a response with an unknown id: {id}");
                return;
            };
            let Some(tx) = pending.lock().ok().and_then(|mut p| p.remove(&id)) else {
                tracing::debug!("a response nobody waits for: {id}");
                return;
            };
            let result = match message.get("error") {
                Some(error) => Err(CallError::Rpc(RpcError {
                    code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                    message: error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error")
                        .to_string(),
                    data: error.get("data").cloned(),
                })),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = tx.send(result);
        }
        (None, None) => tracing::debug!("skipped a message that is neither request nor response"),
    }
}

/// The text of an `agent_message_chunk` update.
pub fn chunk_text(update: &Value) -> Option<&str> {
    if update.get("sessionUpdate")?.as_str()? != "agent_message_chunk" {
        return None;
    }
    let content = update.get("content")?;
    if content.get("type").and_then(Value::as_str) != Some("text") {
        return None;
    }
    content.get("text")?.as_str()
}

/// The `toolCallId` on a `tool_call` update or `toolCall` object, if non-empty.
pub fn tool_call_id(value: &Value) -> Option<&str> {
    value
        .get("toolCallId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// Maximum characters in a live progress status line shown in the notification.
const PROGRESS_STATUS_CHARS: usize = 80;

/// Redact bulky attachment payloads and MCP secret values before logging an
/// outbound JSON-RPC line at `trace`.
fn redact_outbound_for_trace(line: &str) -> String {
    let Ok(mut value) = serde_json::from_str::<Value>(line) else {
        return format!("<non-json {} bytes>", line.len());
    };
    if let Some(params) = value.get_mut("params").and_then(Value::as_object_mut) {
        if let Some(blocks) = params.get_mut("prompt").and_then(Value::as_array_mut) {
            for block in blocks {
                if let Some(obj) = block.as_object_mut() {
                    if let Some(Value::String(data)) = obj.get("data") {
                        let len = data.len();
                        obj.insert("data".to_string(), json!(format!("<redacted {len} bytes>")));
                    }
                    if let Some(res) = obj.get_mut("resource").and_then(Value::as_object_mut) {
                        for key in ["text", "blob"] {
                            if let Some(Value::String(s)) = res.get(key) {
                                let len = s.len();
                                res.insert(
                                    key.to_string(),
                                    json!(format!("<redacted {len} bytes>")),
                                );
                            }
                        }
                    }
                }
            }
        }
        if let Some(append) = params
            .get_mut("_meta")
            .and_then(Value::as_object_mut)
            .and_then(|m| m.get_mut("antigravity"))
            .and_then(Value::as_object_mut)
            .and_then(|a| a.get_mut("systemPrompt"))
            .and_then(Value::as_object_mut)
            .and_then(|sp| sp.get_mut("append"))
            && let Some(text) = append.as_str()
        {
            let len = text.len();
            *append = json!(format!("<redacted {len} bytes>"));
        }
        if let Some(servers) = params.get_mut("mcpServers").and_then(Value::as_array_mut) {
            for server in servers {
                if let Some(obj) = server.as_object_mut() {
                    for list_key in ["env", "headers"] {
                        if let Some(items) = obj.get_mut(list_key).and_then(Value::as_array_mut) {
                            for item in items {
                                if let Some(entry) = item.as_object_mut()
                                    && entry.contains_key("value")
                                {
                                    entry.insert("value".to_string(), json!("<redacted>"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    value.to_string()
}

/// Whether `name` is one of `agy`'s lazy MCP dispatch tools.
pub fn is_lazy_mcp_tool(name: Option<&str>) -> bool {
    matches!(
        name,
        Some("call_mcp_tool" | "list_resources" | "read_resource")
    )
}

fn raw_mcp_server_name(call: &Value) -> Option<String> {
    ["rawInput", "args"].into_iter().find_map(|key| {
        call.get(key)
            .and_then(|input| input.get("ServerName").or_else(|| input.get("serverName")))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
    })
}

fn raw_mcp_tool_name(call: &Value) -> Option<String> {
    ["rawInput", "args"].into_iter().find_map(|key| {
        call.get(key)
            .and_then(|input| input.get("ToolName").or_else(|| input.get("toolName")))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
    })
}

/// Extract the target MCP server name from a lazy MCP call (`call_mcp_tool`,
/// `list_resources`, or `read_resource`), if any.
pub fn mcp_server_name(call: &Value) -> Option<String> {
    if !is_lazy_mcp_tool(call.get("name").and_then(Value::as_str)) {
        return None;
    }
    raw_mcp_server_name(call)
}

/// Extract the target MCP tool name from a lazy `call_mcp_tool` call, if any.
pub fn mcp_tool_name(call: &Value) -> Option<String> {
    if call.get("name").and_then(Value::as_str) != Some("call_mcp_tool") {
        return None;
    }
    raw_mcp_tool_name(call)
}

/// Resolve an ACP MCP tool call (lazy `call_mcp_tool`/`list_resources`/`read_resource`
/// or eager `mcp_<server>_<tool>`) into `(server_name, optional_tool_name)`.
pub fn resolve_mcp_call(
    call: &Value,
    known_servers: &[String],
) -> Option<(String, Option<String>)> {
    let name = call.get("name").and_then(Value::as_str)?;
    if is_lazy_mcp_tool(Some(name)) {
        let server = mcp_server_name(call)?;
        let tool =
            mcp_tool_name(call).or_else(|| (name != "call_mcp_tool").then(|| name.to_string()));
        return Some((server, tool));
    }
    if let Some(rest) = name.strip_prefix("mcp_") {
        let ui_prefix = format!("{}_", crate::mcp::INTERNAL_UI_MCP_SERVER);
        if let Some(tool) = rest.strip_prefix(&ui_prefix) {
            return Some((
                crate::mcp::INTERNAL_UI_MCP_SERVER.to_string(),
                (!tool.is_empty()).then(|| tool.to_string()),
            ));
        }
        let threads_prefix = format!("{}_", crate::mcp::INTERNAL_THREADS_MCP_SERVER);
        if let Some(tool) = rest.strip_prefix(&threads_prefix) {
            let longer_known = known_servers.iter().any(|s| {
                s.len() > crate::mcp::INTERNAL_THREADS_MCP_SERVER.len()
                    && rest.starts_with(&format!("{s}_"))
            });
            if !longer_known {
                return Some((
                    crate::mcp::INTERNAL_THREADS_MCP_SERVER.to_string(),
                    (!tool.is_empty()).then(|| tool.to_string()),
                ));
            }
        }
        let hosts_prefix = format!("{}_", crate::config::INTERNAL_HOSTS_MCP_SERVER);
        if let Some(tool) = rest.strip_prefix(&hosts_prefix) {
            let longer_known = known_servers.iter().any(|s| {
                s.len() > crate::config::INTERNAL_HOSTS_MCP_SERVER.len()
                    && rest.starts_with(&format!("{s}_"))
            });
            if !longer_known {
                return Some((
                    crate::config::INTERNAL_HOSTS_MCP_SERVER.to_string(),
                    (!tool.is_empty()).then(|| tool.to_string()),
                ));
            }
        }
        if let Some(server) = known_servers
            .iter()
            .filter(|s| rest.starts_with(&format!("{s}_")))
            .max_by_key(|s| s.len())
        {
            let suffix = &rest[server.len() + 1..];
            return Some((
                server.clone(),
                (!suffix.is_empty()).then(|| suffix.to_string()),
            ));
        }
        if let Some((server, tool)) = rest.split_once('_')
            && !server.is_empty()
            && !tool.is_empty()
        {
            return Some((server.to_string(), Some(tool.to_string())));
        }
    }
    None
}

/// Extracted `mcp-ui` tool invocation (`show_widget` or `propose_widget_template`),
/// supporting both lazy `call_mcp_tool` and eager `mcp_mcp-ui_*` forms.
#[derive(Debug, Clone, PartialEq)]
pub struct McpUiCall {
    pub tool_call_id: Option<String>,
    pub tool_name: String,
    pub arguments: Option<Value>,
}

/// Extract `(tool_call_id, tool_name, arguments)` when `call` targets the
/// internal `mcp-ui` server (`show_widget` or `propose_widget_template`).
pub fn extract_mcp_ui_call(call: &Value) -> Option<McpUiCall> {
    let tc_id = tool_call_id(call).map(String::from);
    let name = call.get("name").and_then(Value::as_str);
    if name == Some("call_mcp_tool") {
        if mcp_server_name(call).as_deref() != Some(crate::mcp::INTERNAL_UI_MCP_SERVER) {
            return None;
        }
        let tool_name = mcp_tool_name(call)?;
        if !matches!(
            tool_name.as_str(),
            "show_widget" | "propose_widget_template"
        ) {
            return None;
        }
        let arguments = extract_mcp_ui_arguments(call, true);
        return Some(McpUiCall {
            tool_call_id: tc_id,
            tool_name,
            arguments,
        });
    }
    let prefix = format!("mcp_{}_", crate::mcp::INTERNAL_UI_MCP_SERVER);
    let tool_name = name?.strip_prefix(&prefix)?;
    if !matches!(tool_name, "show_widget" | "propose_widget_template") {
        return None;
    }
    let arguments = extract_mcp_ui_arguments(call, false);
    Some(McpUiCall {
        tool_call_id: tc_id,
        tool_name: tool_name.to_string(),
        arguments,
    })
}

/// Extract JSON object arguments from a lazy or eager `mcp-ui` call/update.
pub fn extract_mcp_ui_arguments(call: &Value, is_lazy: bool) -> Option<Value> {
    for key in ["rawInput", "args"] {
        let Some(input) = call.get(key) else {
            continue;
        };
        if is_lazy {
            if let Some(raw_args) = input.get("Arguments").or_else(|| input.get("arguments"))
                && let Some(parsed) = normalize_json_object_arg(raw_args)
            {
                return Some(parsed);
            }
        } else {
            if let Some(obj) = input.as_object()
                && !obj.is_empty()
            {
                if (obj.contains_key("Arguments") || obj.contains_key("arguments"))
                    && !obj.contains_key("kind")
                    && !obj.contains_key("skill_name")
                    && !obj.contains_key("skillName")
                    && let Some(inner) = obj
                        .get("Arguments")
                        .or_else(|| obj.get("arguments"))
                        .and_then(normalize_json_object_arg)
                {
                    return Some(inner);
                }
                return Some(Value::Object(obj.clone()));
            }
            if let Some(parsed) = normalize_json_object_arg(input) {
                return Some(parsed);
            }
        }
    }
    None
}

fn normalize_json_object_arg(val: &Value) -> Option<Value> {
    match val {
        Value::Object(map) if !map.is_empty() => Some(Value::Object(map.clone())),
        Value::String(s) => serde_json::from_str::<Value>(s)
            .ok()
            .filter(|v| v.is_object() && !v.as_object().is_none_or(serde_json::Map::is_empty)),
        _ => None,
    }
}

fn mcp_ui_progress_label(tool_name: &str, args: Option<&Value>) -> String {
    let title = args.and_then(|a| {
        a.get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| {
                if tool_name == "propose_widget_template" {
                    a.get("skill_name")
                        .or_else(|| a.get("skillName"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|name| format!("Skill Template · {name}"))
                } else {
                    None
                }
            })
    });
    match title {
        Some(t) => format!("Rendering widget: {t}…"),
        None => "Rendering widget…".to_string(),
    }
}

/// Extracted `threads` internal MCP tool invocation, supporting both lazy
/// `call_mcp_tool` and eager `mcp_threads_*` forms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpThreadsCall {
    pub tool_name: String,
    pub caller_turn_id: Option<u64>,
}

/// Extract `(tool_name, caller_turn_id)` when `params` targets the internal
/// `threads` server from ACP `tool_call`, `tool_call_update`, or
/// `session/request_permission` params.
pub fn extract_mcp_threads_call(params: &Value) -> Option<McpThreadsCall> {
    extract_mcp_threads_call_for_lazy(params, false)
}

/// Like [`extract_mcp_threads_call`], additionally treating a nameless or
/// `name: null` `tool_call_update` as a lazy `call_mcp_tool` dispatch when
/// `known_lazy_call` is `true` (because an earlier `tool_call` / permission
/// event for the same `toolCallId` had `name == "call_mcp_tool"`). An explicit
/// non-`call_mcp_tool` `name` (including any non-string, non-null value) is
/// never treated as lazy.
pub fn extract_mcp_threads_call_for_lazy(
    params: &Value,
    known_lazy_call: bool,
) -> Option<McpThreadsCall> {
    let call = params.get("toolCall").unwrap_or(params);
    let is_lazy = match call.get("name") {
        Some(Value::String(s)) if s == "call_mcp_tool" => true,
        None | Some(Value::Null) => known_lazy_call,
        _ => false,
    };
    if is_lazy {
        if raw_mcp_server_name(call).as_deref() != Some(crate::mcp::INTERNAL_THREADS_MCP_SERVER) {
            return None;
        }
        let tool_name = raw_mcp_tool_name(call)?;
        let args = extract_mcp_ui_arguments(call, true);
        let caller_turn_id = args
            .as_ref()
            .and_then(|a| a.get("caller_turn_id"))
            .and_then(Value::as_u64);
        return Some(McpThreadsCall {
            tool_name,
            caller_turn_id,
        });
    }
    let name = call.get("name").and_then(Value::as_str)?;
    let prefix = format!("mcp_{}_", crate::mcp::INTERNAL_THREADS_MCP_SERVER);
    let tool_name = name.strip_prefix(&prefix)?;
    if tool_name.is_empty() {
        return None;
    }
    let args = extract_mcp_ui_arguments(call, false);
    let caller_turn_id = args
        .as_ref()
        .and_then(|a| a.get("caller_turn_id"))
        .and_then(Value::as_u64);
    Some(McpThreadsCall {
        tool_name: tool_name.to_string(),
        caller_turn_id,
    })
}

/// Extracted `hosts` internal MCP tool invocation, supporting both lazy
/// `call_mcp_tool` and eager `mcp_hosts_*` forms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpHostsCall {
    pub tool_name: String,
    pub caller_turn_id: Option<u64>,
}

/// Extract `(tool_name, caller_turn_id)` when `params` targets the internal
/// `hosts` server from ACP `tool_call`, `tool_call_update`, or
/// `session/request_permission` params.
pub fn extract_mcp_hosts_call(params: &Value) -> Option<McpHostsCall> {
    extract_mcp_hosts_call_for_lazy(params, false)
}

/// Like [`extract_mcp_hosts_call`], additionally treating a nameless or
/// `name: null` `tool_call_update` as a lazy `call_mcp_tool` dispatch when
/// `known_lazy_call` is `true` (because an earlier `tool_call` / permission
/// event for the same `toolCallId` had `name == "call_mcp_tool"`). An explicit
/// non-`call_mcp_tool` `name` (including any non-string, non-null value) is
/// never treated as lazy.
pub fn extract_mcp_hosts_call_for_lazy(
    params: &Value,
    known_lazy_call: bool,
) -> Option<McpHostsCall> {
    let call = params.get("toolCall").unwrap_or(params);
    let is_lazy = match call.get("name") {
        Some(Value::String(s)) if s == "call_mcp_tool" => true,
        None | Some(Value::Null) => known_lazy_call,
        _ => false,
    };
    if is_lazy {
        if raw_mcp_server_name(call).as_deref() != Some(crate::config::INTERNAL_HOSTS_MCP_SERVER) {
            return None;
        }
        let tool_name = raw_mcp_tool_name(call)?;
        let args = extract_mcp_ui_arguments(call, true);
        let caller_turn_id = args
            .as_ref()
            .and_then(|a| a.get("caller_turn_id"))
            .and_then(Value::as_u64);
        return Some(McpHostsCall {
            tool_name,
            caller_turn_id,
        });
    }
    let name = call.get("name").and_then(Value::as_str)?;
    let prefix = format!("mcp_{}_", crate::config::INTERNAL_HOSTS_MCP_SERVER);
    let tool_name = name.strip_prefix(&prefix)?;
    if tool_name.is_empty() {
        return None;
    }
    let args = extract_mcp_ui_arguments(call, false);
    let caller_turn_id = args
        .as_ref()
        .and_then(|a| a.get("caller_turn_id"))
        .and_then(Value::as_u64);
    Some(McpHostsCall {
        tool_name: tool_name.to_string(),
        caller_turn_id,
    })
}

/// The arguments of a `hosts` call as one notification carries them.
#[derive(Clone, PartialEq)]
pub enum McpArguments<'a> {
    /// This notification has none. A later one may.
    Absent,
    /// A JSON object, which may be empty: a call without arguments sends `{}`.
    /// Borrowed where it can be: a pushed file is in here.
    Present(Cow<'a, Value>),
    /// Something is there that is not an object of arguments.
    Unreadable,
}

/// Which of the three it is, and nothing of the arguments: they must not get
/// into a log by way of a `{:?}`.
impl std::fmt::Debug for McpArguments<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Absent => "Absent",
            Self::Present(_) => "Present(..)",
            Self::Unreadable => "Unreadable",
        })
    }
}

/// The arguments of the `hosts` call in `params`, which
/// [`extract_mcp_hosts_call_for_lazy`] has recognised with the same
/// `known_lazy_call`.
///
/// Unlike [`extract_mcp_ui_arguments`] it tells an empty object from no
/// arguments, and what is there without being an object of arguments is
/// `Unreadable`, never a call without arguments.
///
/// agy 1.6.2 was seen to send them as the object `rawInput.Arguments`. The
/// other places read here are those the reader for the widget calls knows and
/// were not seen with agy: `args`, the lower-case `arguments`, and a string
/// that holds an object. Reading them admits nothing by itself, since what is
/// read is still parsed as the arguments of the tool and compared.
pub fn extract_mcp_hosts_arguments(params: &Value, known_lazy_call: bool) -> McpArguments<'_> {
    let call = params.get("toolCall").unwrap_or(params);
    let is_lazy = match call.get("name") {
        Some(Value::String(s)) if s == "call_mcp_tool" => true,
        None | Some(Value::Null) => known_lazy_call,
        _ => false,
    };
    for key in ["rawInput", "args"] {
        let raw = match call.get(key) {
            None | Some(Value::Null) => continue,
            // A lazy call wraps them beside the names of server and tool.
            Some(input) if is_lazy => {
                match input.get("Arguments").or_else(|| input.get("arguments")) {
                    None | Some(Value::Null) => continue,
                    Some(raw) => raw,
                }
            }
            Some(input) => input,
        };
        return match raw {
            Value::Object(_) => McpArguments::Present(Cow::Borrowed(raw)),
            Value::String(text) => match serde_json::from_str::<Value>(text) {
                Ok(parsed @ Value::Object(_)) => McpArguments::Present(Cow::Owned(parsed)),
                _ => McpArguments::Unreadable,
            },
            _ => McpArguments::Unreadable,
        };
    }
    McpArguments::Absent
}

/// The shell command on a `toolCall` object, if it is one.
///
/// Scoped to shell-execution tool calls (`kind == "execute"` or
/// `name == "run_command"`) and explicitly excludes lazy and eager MCP tools so
/// MCP calls are never misparsed as shell commands.
pub fn tool_command(call: &Value) -> Option<String> {
    let name = call.get("name").and_then(Value::as_str);
    if is_lazy_mcp_tool(name) || name.is_some_and(|n| n.starts_with("mcp_")) {
        return None;
    }
    let is_execute =
        call.get("kind").and_then(Value::as_str) == Some("execute") || name == Some("run_command");
    if !is_execute {
        return None;
    }
    for key in ["rawInput", "args"] {
        if let Some(line) = call
            .get(key)
            .and_then(|input| input.get("CommandLine").or_else(|| input.get("command")))
        {
            match line {
                Value::String(s) => return Some(s.clone()),
                Value::Array(words) => {
                    let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
                    return Some(words.join(" "));
                }
                _ => {}
            }
        }
    }
    // Without the raw input, an execute call's title is its command line.
    if call.get("kind").and_then(Value::as_str) == Some("execute") {
        return call.get("title").and_then(Value::as_str).map(String::from);
    }
    None
}

/// The shell command a permission request is about, if it is one.
pub fn permission_command(params: &Value) -> Option<String> {
    tool_command(params.get("toolCall")?)
}

/// A short, sanitized progress summary for a `tool_call`, `tool_call_update`,
/// or `request_permission` `toolCall` object. Never exposes raw shell arguments.
pub fn tool_progress(tool_call: &Value) -> Option<String> {
    let is_update =
        tool_call.get("sessionUpdate").and_then(Value::as_str) == Some("tool_call_update");
    if is_update
        && matches!(
            tool_call.get("status").and_then(Value::as_str),
            Some("completed" | "failed" | "cancelled")
        )
    {
        return None;
    }

    let summary = ["rawInput", "args"]
        .into_iter()
        .find_map(|key| {
            tool_call
                .get(key)
                .and_then(|input| input.get("toolSummary"))
                .and_then(Value::as_str)
        })
        .and_then(|s| sanitize_status(s, PROGRESS_STATUS_CHARS));
    if summary.is_some() {
        return summary;
    }

    if let Some(ui) = extract_mcp_ui_call(tool_call) {
        if is_update && ui.arguments.is_none() {
            return None;
        }
        let label = mcp_ui_progress_label(&ui.tool_name, ui.arguments.as_ref());
        return sanitize_status(&label, PROGRESS_STATUS_CHARS);
    }

    if let Some(threads) = extract_mcp_threads_call(tool_call) {
        if is_update {
            return None;
        }
        let label = match threads.tool_name.as_str() {
            "list_threads" => Some("Listing threads…"),
            "read_thread" => Some("Reading thread…"),
            "send_thread_message" => Some("Messaging thread…"),
            "cancel_thread" => Some("Cancelling thread…"),
            // `notify_user`, `ask_user`, `attach_to_thread`, and `check_inbox`
            // update thread state directly or run silently without progress spam.
            _ => None,
        };
        return label.and_then(|s| sanitize_status(s, PROGRESS_STATUS_CHARS));
    }

    let raw_title = tool_call.get("title").and_then(Value::as_str);
    if is_update && raw_title.is_none() {
        return None;
    }

    if tool_call.get("name").and_then(Value::as_str) == Some("call_mcp_tool") {
        let label = match (mcp_server_name(tool_call), mcp_tool_name(tool_call)) {
            (Some(server), Some(tool)) => format!("{server}: {tool}"),
            (Some(server), None) => format!("MCP: {server}"),
            (None, Some(tool)) => format!("MCP: {tool}"),
            (None, None) => raw_title.unwrap_or("Calling MCP tool…").to_string(),
        };
        return sanitize_status(&label, PROGRESS_STATUS_CHARS);
    }

    let kind = tool_call
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("other");
    if kind == "execute"
        && !tool_call
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|n| n.starts_with("mcp_"))
    {
        let label = tool_command(tool_call)
            .as_deref()
            .and_then(command_program)
            .map(|prog| format!("Running {prog}…"))
            .unwrap_or_else(|| "Running command…".to_string());
        return sanitize_status(&label, PROGRESS_STATUS_CHARS);
    }

    if let Some(title) = raw_title
        && let Some(clean) = sanitize_status(title, PROGRESS_STATUS_CHARS)
        && !clean.eq_ignore_ascii_case(kind)
    {
        return Some(clean);
    }

    if is_update {
        return None;
    }

    match kind {
        "read" => Some("Reading file…".to_string()),
        "edit" => Some("Editing file…".to_string()),
        "delete" => Some("Deleting file…".to_string()),
        "move" => Some("Moving file…".to_string()),
        "search" => Some("Searching…".to_string()),
        "fetch" => Some("Fetching page…".to_string()),
        "think" => None,
        _ => Some("Working…".to_string()),
    }
}

/// Extract a clean program basename from a command line, skipping leading
/// `KEY=value` assignments and `env` wrappers, and ignoring generic shells.
fn command_program(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    let mut skip_next = false;
    for raw in &mut words {
        if skip_next {
            skip_next = false;
            continue;
        }
        let word = raw.trim_matches(|c| matches!(c, '\'' | '"'));
        if word.is_empty() {
            continue;
        }
        if let Some((name, _)) = word.split_once('=')
            && !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            continue;
        }
        let base = word.rsplit('/').next().unwrap_or(word);
        if base == "env" {
            continue;
        }
        if base.starts_with('-') {
            if matches!(base, "-u" | "-C" | "-S") {
                skip_next = true;
            }
            continue;
        }
        if matches!(base, "sh" | "bash" | "zsh" | "dash" | "fish") {
            return None;
        }
        if base
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            return Some(base);
        }
        return None;
    }
    None
}

fn sanitize_status(text: &str, max_chars: usize) -> Option<String> {
    let mut out = String::with_capacity(text.len().min(max_chars));
    let mut pending_space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if c.is_control() {
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(c);
    }
    if out.is_empty() {
        return None;
    }
    if out.chars().count() <= max_chars {
        Some(out)
    } else {
        let mut cut: String = out.chars().take(max_chars.saturating_sub(1)).collect();
        cut.push('…');
        Some(cut)
    }
}

/// The answer to a permission request: the first option of `kind`, or a
/// cancelled outcome when the agent offered none.
pub fn permission_outcome(params: &Value, kinds: &[&str]) -> Value {
    let options = params
        .get("options")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for kind in kinds {
        if let Some(option) = options
            .iter()
            .find(|o| o.get("kind").and_then(Value::as_str) == Some(kind))
            && let Some(id) = option.get("optionId")
        {
            return json!({"outcome": {"outcome": "selected", "optionId": id}});
        }
    }
    json!({"outcome": {"outcome": "cancelled"}})
}

/// Match transient upstream network/DNS failure text from coding children or ACP RPCs.
///
/// Intentionally omits overly broad needles like bare `"dns"` (which collides with
/// filenames/identifiers/stderr) or `"econnrefused"` (which usually means a dead
/// localhost port/proxy rather than a WAN outage).
pub(crate) fn is_transient_network_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    [
        "eai_again",
        "eai_noname",
        "eai_fail",
        "enotfound",
        "temporary failure in name resolution",
        "failed to lookup address",
        "no such host",
        "check your internet or dns",
        "can't reach the api server",
        "network issue connecting to the server",
        "enetunreach",
        "ehostunreach",
        "network is unreachable",
        "etimedout",
        "econnreset",
        "connection reset by peer",
        "connection timed out",
        "tls handshake timeout",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// True when `segment` is `agy`'s standalone synthetic `⚠ ...` executor network
/// error banner (safe to classify even after earlier local tool calls in the
/// same turn, because real prose quoting the error carries surrounding text or
/// formatting).
pub(crate) fn is_agy_synthetic_network_banner(segment: &str) -> bool {
    let trimmed = segment.trim();
    if !trimmed.starts_with('⚠') || trimmed.len() > 512 || trimmed.contains('\n') {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("network issue connecting to the server")
        || (lower.contains("agent executor error:") && is_transient_network_error(&lower))
}

/// Fallback detector for non-`⚠` single-line soft network banners; callers gate
/// this strictly on 0 tools, 0 widgets, 0 denials, and no prior prose/narration.
pub(crate) fn is_plain_soft_network_banner(answer: &str) -> bool {
    let trimmed = answer.trim();
    if trimmed.is_empty() || trimmed.len() > 240 || trimmed.contains('\n') || trimmed.contains('`')
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("network issue connecting to the server")
        || lower.contains("can't reach the api server")
        || lower.contains("temporary failure in name resolution")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_env_sets_and_removes_variables_and_debug_prints_no_values() {
        let env = AgentEnv {
            set: vec![("GEMINI_API_KEY", "invented-secret".to_string())],
            remove: API_KEY_ENV.to_vec(),
        };
        let debug = format!("{env:?}");
        assert!(debug.contains("GEMINI_API_KEY") && !debug.contains("invented-secret"));
        let cmd = build_command(
            &["/bin/true".to_string()],
            Path::new("/"),
            Path::new("/tmp/state"),
            &env,
        )
        .unwrap();
        let envs: HashMap<_, _> = cmd
            .as_std()
            .get_envs()
            .map(|(k, v)| (k.to_owned(), v.map(|v| v.to_owned())))
            .collect();
        // Set wins over the removal of the same name; the others are removed.
        assert_eq!(
            envs.get(std::ffi::OsStr::new("GEMINI_API_KEY")),
            Some(&Some("invented-secret".into()))
        );
        for name in ["GOOGLE_API_KEY", "GOOGLE_GEMINI_BASE_URL"] {
            assert_eq!(envs.get(std::ffi::OsStr::new(name)), Some(&None), "{name}");
        }

        let oauth = AgentEnv {
            set: Vec::new(),
            remove: API_KEY_ENV.to_vec(),
        };
        let cmd = build_command(
            &["/bin/true".to_string()],
            Path::new("/"),
            Path::new("/tmp"),
            &oauth,
        )
        .unwrap();
        let removed: Vec<_> = cmd
            .as_std()
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        for name in API_KEY_ENV {
            assert!(
                removed.iter().any(|r| r == name),
                "{name} not removed: {removed:?}"
            );
        }
    }

    /// A permission request as agy 1.5 sends it (values invented).
    fn agy_permission() -> Value {
        serde_json::from_str(
            r#"{"sessionId":"00000000-0000-4000-8000-000000000001","toolCall":{"sessionUpdate":"tool_call","toolCallId":"call_1","name":"run_command","args":{"CommandLine":"hyprctl version","WaitMsBeforeAsync":5000,"toolSummary":"Check the version"},"status":"pending","kind":"execute","title":"hyprctl version","rawInput":{"CommandLine":"hyprctl version","WaitMsBeforeAsync":5000,"toolSummary":"Check the version"}},"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},{"optionId":"deny","name":"Deny","kind":"reject_once"}]}"#,
        )
        .unwrap()
    }

    #[test]
    fn finds_the_command_line_of_a_permission_request() {
        assert_eq!(
            permission_command(&agy_permission()).as_deref(),
            Some("hyprctl version")
        );
        let title_only = json!({"toolCall": {"kind": "execute", "title": "ls -l"}});
        assert_eq!(permission_command(&title_only).as_deref(), Some("ls -l"));
        let edit = json!({"toolCall": {"kind": "edit", "title": "Edit notes.md"}});
        assert_eq!(permission_command(&edit), None);
        // Non-execute tools (e.g. MCP) with a `command` parameter are not shell commands.
        let mcp = json!({
            "toolCall": {
                "kind": "other",
                "name": "mcp_demo_tool",
                "rawInput": {"command": "sudo something"}
            }
        });
        assert_eq!(permission_command(&mcp), None);
    }

    #[test]
    fn outbound_trace_redacts_attachments_and_mcp_secrets() {
        let prompt = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "session/prompt",
            "params": {
                "sessionId": "s1",
                "prompt": [
                    {"type": "text", "text": "describe"},
                    {"type": "image", "mimeType": "image/png", "data": "QUJDREVGRw=="},
                    {"type": "resource", "resource": {"uri": "file:///a.txt", "mimeType": "text/plain", "text": "secret file body"}},
                ]
            }
        })
        .to_string();
        let redacted = redact_outbound_for_trace(&prompt);
        assert!(!redacted.contains("QUJDREVGRw=="), "{redacted}");
        assert!(!redacted.contains("secret file body"), "{redacted}");
        assert!(redacted.contains("<redacted 12 bytes>"), "{redacted}");

        let session = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": {
                "cwd": "/tmp",
                "mcpServers": [
                    {"name": "s", "command": "mcp", "env": [{"name": "TOKEN", "value": "top-secret"}]},
                    {"type": "http", "name": "h", "url": "https://example.test", "headers": [{"name": "Authorization", "value": "Bearer xyz"}]}
                ],
                "_meta": {
                    "antigravity": {
                        "systemPrompt": {
                            "append": "# Personal desktop assistant\nsecret user memory"
                        }
                    }
                }
            }
        })
        .to_string();
        let redacted = redact_outbound_for_trace(&session);
        assert!(!redacted.contains("top-secret"), "{redacted}");
        assert!(!redacted.contains("Bearer xyz"), "{redacted}");
        assert!(!redacted.contains("secret user memory"), "{redacted}");
        assert!(redacted.contains("<redacted>"), "{redacted}");
        assert!(redacted.contains("<redacted 47 bytes>"), "{redacted}");
    }

    #[test]
    fn picks_options_by_kind_not_by_id() {
        let params = agy_permission();
        assert_eq!(
            permission_outcome(&params, &["allow_once", "allow_always"]),
            json!({"outcome": {"outcome": "selected", "optionId": "allow"}})
        );
        assert_eq!(
            permission_outcome(&params, &["reject_once", "reject_always"]),
            json!({"outcome": {"outcome": "selected", "optionId": "deny"}})
        );
        assert_eq!(
            permission_outcome(&json!({"options": []}), &["allow_once"]),
            json!({"outcome": {"outcome": "cancelled"}})
        );
    }

    #[test]
    fn reads_message_chunks_only() {
        let chunk = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "ok"}});
        assert_eq!(chunk_text(&chunk), Some("ok"));
        let thought = json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "hm"}});
        assert_eq!(chunk_text(&thought), None);
    }

    #[test]
    fn extracts_non_empty_tool_call_ids() {
        let params = agy_permission();
        assert_eq!(tool_call_id(&params["toolCall"]), Some("call_1"));
        assert_eq!(tool_call_id(&json!({"toolCallId": ""})), None);
        assert_eq!(tool_call_id(&json!({"kind": "read"})), None);
    }

    #[test]
    fn formats_clean_tool_progress_summaries() {
        // Prefers toolSummary over raw CommandLine/title.
        let params = agy_permission();
        assert_eq!(
            tool_progress(&params["toolCall"]).as_deref(),
            Some("Check the version")
        );

        // Execute without toolSummary extracts only the program basename.
        assert_eq!(
            tool_progress(&json!({
                "sessionUpdate": "tool_call",
                "kind": "execute",
                "title": "hyprctl version"
            }))
            .as_deref(),
            Some("Running hyprctl…")
        );
        assert_eq!(
            tool_progress(&json!({
                "sessionUpdate": "tool_call",
                "kind": "execute",
                "rawInput": {"CommandLine": "FOO=1 /nix/store/abc/bin/curl -H 'Auth: secret' https://example.org"}
            }))
            .as_deref(),
            Some("Running curl…")
        );
        for shell in ["bash -lc 'echo hi'", "env sh -c 'date'"] {
            assert_eq!(
                tool_progress(&json!({
                    "sessionUpdate": "tool_call",
                    "kind": "execute",
                    "rawInput": {"CommandLine": shell}
                }))
                .as_deref(),
                Some("Running command…"),
                "{shell}"
            );
        }

        // Non-execute kinds use title or fall back to friendly labels.
        assert_eq!(
            tool_progress(
                &json!({"sessionUpdate": "tool_call", "kind": "edit", "title": "Edit notes.md"})
            )
            .as_deref(),
            Some("Edit notes.md")
        );
        assert_eq!(
            tool_progress(&json!({"sessionUpdate": "tool_call", "kind": "read"})).as_deref(),
            Some("Reading file…")
        );
        assert_eq!(
            tool_progress(&json!({"sessionUpdate": "tool_call", "kind": "search"})).as_deref(),
            Some("Searching…")
        );
        assert_eq!(
            tool_progress(&json!({"sessionUpdate": "tool_call", "kind": "think"})),
            None
        );

        // Collapses whitespace/control chars and truncates at 80 chars.
        let noisy = format!("Check\t\n\u{7}{}", "ä".repeat(90));
        let cleaned = tool_progress(&json!({
            "sessionUpdate": "tool_call",
            "kind": "read",
            "rawInput": {"toolSummary": noisy}
        }))
        .unwrap();
        assert_eq!(cleaned.chars().count(), PROGRESS_STATUS_CHARS);
        assert!(cleaned.starts_with("Check ä"), "{cleaned}");
        assert!(cleaned.ends_with('…'), "{cleaned}");

        // tool_call_update ignores terminal statuses and bare in_progress pings.
        assert_eq!(
            tool_progress(&json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_1",
                "status": "completed",
                "title": "Done"
            })),
            None
        );
        assert_eq!(
            tool_progress(&json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_1",
                "status": "in_progress"
            })),
            None
        );
        assert_eq!(
            tool_progress(&json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_1",
                "status": "in_progress",
                "rawInput": {"toolSummary": "Fetch forecast"}
            }))
            .as_deref(),
            Some("Fetch forecast")
        );
    }

    #[test]
    fn rpc_errors_carry_their_detail() {
        let error = RpcError {
            code: -32000,
            message: "Authentication required".to_string(),
            data: Some(json!({"message": "run agy to log in again"})),
        };
        assert_eq!(
            error.to_string(),
            "Authentication required: run agy to log in again"
        );
    }

    #[tokio::test]
    async fn dispatch_routes_responses_requests_and_updates() {
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let (tx, rx) = oneshot::channel();
        pending.lock().unwrap().insert(7, tx);
        let sessions: SessionMap = Arc::new(Mutex::new(HashMap::new()));
        let (s1_tx, mut s1_rx) = mpsc::unbounded_channel();
        let (s2_tx, mut s2_rx) = mpsc::unbounded_channel();
        {
            let mut map = sessions.lock().unwrap();
            map.insert(
                "00000000-0000-4000-8000-000000000001".to_string(),
                (1, s1_tx),
            );
            map.insert("s2".to_string(), (2, s2_tx));
        }
        let (out, mut written) = mpsc::unbounded_channel();

        dispatch(
            json!({"jsonrpc": "2.0", "id": 7, "result": {"stopReason": "end_turn"}}),
            &pending,
            &sessions,
            &out,
        );
        assert_eq!(rx.await.unwrap().unwrap()["stopReason"], "end_turn");

        dispatch(
            json!({"jsonrpc": "2.0", "id": "1", "method": "session/request_permission", "params": agy_permission()}),
            &pending,
            &sessions,
            &out,
        );
        match s1_rx.recv().await.unwrap() {
            SessionEvent::Permission { id, .. } => assert_eq!(id, json!("1")),
            other => panic!("{other:?}"),
        }

        // Unsubscribed permission requests receive an immediate cancelled outcome.
        dispatch(
            json!({"jsonrpc": "2.0", "id": "9", "method": "session/request_permission", "params": {"sessionId": "orphan"}}),
            &pending,
            &sessions,
            &out,
        );
        let cancelled: Value = serde_json::from_str(&written.recv().await.unwrap()).unwrap();
        assert_eq!(cancelled["id"], "9");
        assert_eq!(cancelled["result"]["outcome"]["outcome"], "cancelled");

        dispatch(
            json!({"jsonrpc": "2.0", "id": 3, "method": "fs/read_text_file", "params": {}}),
            &pending,
            &sessions,
            &out,
        );
        let refusal: Value = serde_json::from_str(&written.recv().await.unwrap()).unwrap();
        assert_eq!(refusal["id"], 3);
        assert_eq!(refusal["error"]["code"], -32601);

        dispatch(
            json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s2", "update": {"sessionUpdate": "usage_update"}}}),
            &pending,
            &sessions,
            &out,
        );
        match s2_rx.recv().await.unwrap() {
            SessionEvent::Update(u) => assert_eq!(u["sessionUpdate"], "usage_update"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn lazy_call_mcp_tool_is_not_parsed_as_shell_command_and_formats_clean_progress() {
        let call = json!({
            "sessionUpdate": "tool_call",
            "name": "call_mcp_tool",
            "kind": "execute",
            "title": "MCP Tool conversations_history",
            "rawInput": {
                "ServerName": "slack",
                "ToolName": "conversations_history",
                "Arguments": {"channel_id": "C123", "command": "sudo rm -rf /"}
            }
        });
        assert_eq!(tool_command(&call), None);
        assert_eq!(mcp_server_name(&call).as_deref(), Some("slack"));
        assert_eq!(
            mcp_tool_name(&call).as_deref(),
            Some("conversations_history")
        );
        assert_eq!(
            tool_progress(&call).as_deref(),
            Some("slack: conversations_history")
        );

        let res_call = json!({
            "name": "read_resource",
            "kind": "read",
            "rawInput": {"ServerName": "gitlab", "Uri": "gitlab://proj"}
        });
        assert!(is_lazy_mcp_tool(Some("list_resources")));
        assert!(is_lazy_mcp_tool(Some("read_resource")));
        assert_eq!(mcp_server_name(&res_call).as_deref(), Some("gitlab"));

        // Both lazy `call_mcp_tool` and eager `mcp_mcp-ui_*` extract cleanly and
        // format `Rendering widget: <title>…` progress labels.
        let lazy_ui = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tc_ui_1",
            "name": "call_mcp_tool",
            "kind": "execute",
            "rawInput": {
                "ServerName": "mcp-ui",
                "ToolName": "show_widget",
                "Arguments": {
                    "kind": "transit_board",
                    "title": "U3 Borgweg",
                    "data": {"departures": []}
                }
            }
        });
        let extracted_lazy = extract_mcp_ui_call(&lazy_ui).unwrap();
        assert_eq!(extracted_lazy.tool_call_id.as_deref(), Some("tc_ui_1"));
        assert_eq!(extracted_lazy.tool_name, "show_widget");
        assert_eq!(
            extracted_lazy.arguments.as_ref().unwrap()["title"],
            "U3 Borgweg"
        );
        assert_eq!(
            tool_progress(&lazy_ui).as_deref(),
            Some("Rendering widget: U3 Borgweg…")
        );

        let eager_ui = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tc_ui_2",
            "name": "mcp_mcp-ui_propose_widget_template",
            "kind": "other",
            "args": {
                "skill_name": "widget-ci-status",
                "description": "CI card",
                "slots": ["branch"],
                "skill_markdown": "# CI",
                "template_html": "<div>{{branch}}</div>"
            }
        });
        let extracted_eager = extract_mcp_ui_call(&eager_ui).unwrap();
        assert_eq!(extracted_eager.tool_call_id.as_deref(), Some("tc_ui_2"));
        assert_eq!(extracted_eager.tool_name, "propose_widget_template");
        assert_eq!(
            tool_progress(&eager_ui).as_deref(),
            Some("Rendering widget: Skill Template · widget-ci-status…")
        );
    }

    #[tokio::test]
    async fn stderr_reader_survives_non_utf8_and_oversized_lines() {
        let mut payload = Vec::new();
        payload.extend_from_slice(b"first line\n");
        payload.extend_from_slice(b"bad utf8: \xff\xfe ok\n");
        payload.extend_from_slice(&vec![b'x'; STDERR_TAIL * 4]);
        payload.push(b'\r');
        payload.extend_from_slice(b"final tail line\n");

        let tail = Arc::new(Mutex::new(String::new()));
        read_stderr_lossy(BufReader::new(&payload[..]), Arc::clone(&tail)).await;
        let got = tail.lock().unwrap().clone();
        assert!(got.contains("bad utf8:"), "{got:?}");
        assert!(got.contains("final tail line"), "{got:?}");
        assert!(got.len() <= STDERR_TAIL);
    }

    #[test]
    fn resolves_lazy_and_eager_mcp_calls_with_longest_server_prefix() {
        let known = vec![
            "my".to_string(),
            "my_server".to_string(),
            "google-workspace".to_string(),
        ];

        assert_eq!(
            resolve_mcp_call(
                &json!({
                    "name": "call_mcp_tool",
                    "rawInput": {"ServerName": "slack", "ToolName": "post_message"}
                }),
                &known
            ),
            Some(("slack".to_string(), Some("post_message".to_string())))
        );
        assert_eq!(
            resolve_mcp_call(
                &json!({
                    "name": "read_resource",
                    "rawInput": {"ServerName": "gitlab", "Uri": "gitlab://proj"}
                }),
                &known
            ),
            Some(("gitlab".to_string(), Some("read_resource".to_string())))
        );
        // Argument-less lazy stub returns None.
        assert_eq!(
            resolve_mcp_call(&json!({"name": "call_mcp_tool"}), &known),
            None
        );
        // Eager internal mcp-ui and threads.
        assert_eq!(
            resolve_mcp_call(&json!({"name": "mcp_mcp-ui_show_widget"}), &known),
            Some(("mcp-ui".to_string(), Some("show_widget".to_string())))
        );
        assert_eq!(
            resolve_mcp_call(&json!({"name": "mcp_threads_notify_user"}), &known),
            Some(("threads".to_string(), Some("notify_user".to_string())))
        );
        // Longest server name wins for underscored server names.
        assert_eq!(
            resolve_mcp_call(&json!({"name": "mcp_my_server_list_items"}), &known),
            Some(("my_server".to_string(), Some("list_items".to_string())))
        );
        // Non-MCP tool returns None.
        assert_eq!(
            resolve_mcp_call(&json!({"name": "run_command"}), &known),
            None
        );
    }

    #[test]
    fn extracts_lazy_and_eager_mcp_threads_calls_across_acp_events() {
        // 1. Lazy call_mcp_tool on tool_call with object Arguments and caller_turn_id.
        let lazy_call = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tc_th_1",
            "name": "call_mcp_tool",
            "kind": "execute",
            "rawInput": {
                "ServerName": "threads",
                "ToolName": "notify_user",
                "Arguments": {
                    "message": "Checking calendar",
                    "caller_turn_id": 42
                }
            }
        });
        assert_eq!(
            extract_mcp_threads_call(&lazy_call),
            Some(McpThreadsCall {
                tool_name: "notify_user".to_string(),
                caller_turn_id: Some(42),
            })
        );
        assert_eq!(tool_command(&lazy_call), None);
        assert_eq!(tool_progress(&lazy_call), None);

        // 2. Lazy call_mcp_tool inside session/request_permission params with JSON string Arguments.
        let perm_params = json!({
            "sessionId": "s1",
            "toolCall": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc_th_2",
                "name": "call_mcp_tool",
                "kind": "execute",
                "rawInput": {
                    "ServerName": "threads",
                    "ToolName": "ask_user",
                    "Arguments": "{\"question\":\"Deploy?\",\"kind\":\"yes_no\",\"caller_turn_id\":99}"
                }
            },
            "options": []
        });
        assert_eq!(
            extract_mcp_threads_call(&perm_params),
            Some(McpThreadsCall {
                tool_name: "ask_user".to_string(),
                caller_turn_id: Some(99),
            })
        );
        assert_eq!(permission_command(&perm_params), None);
        assert_eq!(tool_progress(&perm_params["toolCall"]), None);

        // 3. Lazy tool_call_update without caller_turn_id.
        let lazy_update = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "tc_th_3",
            "name": "call_mcp_tool",
            "status": "in_progress",
            "args": {
                "serverName": "threads",
                "toolName": "list_threads",
                "arguments": {"include_recent": true}
            }
        });
        assert_eq!(
            extract_mcp_threads_call(&lazy_update),
            Some(McpThreadsCall {
                tool_name: "list_threads".to_string(),
                caller_turn_id: None,
            })
        );
        assert_eq!(tool_progress(&lazy_update), None);

        // 4. Eager mcp_threads_<tool> calls (including kind="execute") never misparse as shell commands.
        let eager_attach = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tc_th_4",
            "name": "mcp_threads_attach_to_thread",
            "kind": "execute",
            "args": {
                "conversation_id": 7,
                "caller_turn_id": 105
            }
        });
        assert_eq!(
            extract_mcp_threads_call(&eager_attach),
            Some(McpThreadsCall {
                tool_name: "attach_to_thread".to_string(),
                caller_turn_id: Some(105),
            })
        );
        assert_eq!(tool_command(&eager_attach), None);
        assert_eq!(tool_progress(&eager_attach), None);

        let eager_read = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tc_th_5",
            "name": "mcp_threads_read_thread",
            "kind": "execute",
            "rawInput": {"conversation_id": 12}
        });
        assert_eq!(
            extract_mcp_threads_call(&eager_read),
            Some(McpThreadsCall {
                tool_name: "read_thread".to_string(),
                caller_turn_id: None,
            })
        );
        assert_eq!(tool_command(&eager_read), None);
        assert_eq!(
            tool_progress(&eager_read).as_deref(),
            Some("Reading thread…")
        );

        // Non-threads calls and incomplete stubs return None.
        assert_eq!(
            extract_mcp_threads_call(&json!({
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "other", "ToolName": "foo"}
            })),
            None
        );
        assert_eq!(
            extract_mcp_threads_call(&json!({"name": "mcp_threads_"})),
            None
        );
        assert_eq!(
            extract_mcp_threads_call(&json!({
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "threads"}
            })),
            None
        );
    }

    #[test]
    fn transient_network_and_soft_banner_classifiers_are_precise() {
        // Positive transient network error cases.
        for msg in [
            "getaddrinfo EAI_AGAIN api.anthropic.com",
            "ENOTFOUND generativelanguage.googleapis.com",
            "Temporary failure in name resolution",
            "failed to lookup address information",
            "dial tcp: lookup example.invalid: no such host",
            "Cannot reach host — check your internet or DNS settings",
            "Can't reach the API server right now",
            "There was a network issue connecting to the server, please try again.",
            "connect ENETUNREACH 203.0.113.1:443",
            "Network is unreachable",
            "read ECONNRESET",
            "Connection reset by peer",
            "TLS handshake timeout",
        ] {
            assert!(
                is_transient_network_error(msg),
                "expected transient network error: {msg:?}"
            );
        }

        // Negative cases: bare "dns" or localhost "ECONNREFUSED" must not trigger.
        for msg in [
            "Updated src/dns_resolver.rs and all tests pass",
            "connect ECONNREFUSED 127.0.0.1:8080",
            "401 Unauthorized: invalid API key",
            "HTTP 400 Bad Request",
            "Permission denied",
        ] {
            assert!(
                !is_transient_network_error(msg),
                "must NOT classify as transient network error: {msg:?}"
            );
        }

        // Positive agy synthetic network banners.
        assert!(is_agy_synthetic_network_banner(
            "⚠ There was a network issue connecting to the server, please try again."
        ));
        assert!(is_agy_synthetic_network_banner(
            "  ⚠ agent executor error: dial tcp: temporary failure in name resolution  "
        ));

        // Negative agy synthetic banner cases (real prose, multiline, non-network executor errors).
        assert!(!is_agy_synthetic_network_banner(
            "⚠ agent executor error: 401 Unauthorized"
        ));
        assert!(!is_agy_synthetic_network_banner(
            "The log contained `⚠ There was a network issue connecting to the server, please try again.`"
        ));
        assert!(!is_agy_synthetic_network_banner(
            "⚠ There was a network issue connecting to the server, please try again.\nHere is why it happened."
        ));
        assert!(!is_agy_synthetic_network_banner(&format!(
            "⚠ There was a network issue connecting to the server {}",
            "x".repeat(500)
        )));

        // Plain soft network banner fallback.
        assert!(is_plain_soft_network_banner(
            "There was a network issue connecting to the server, please try again."
        ));
        assert!(is_plain_soft_network_banner(
            "Can't reach the API server right now."
        ));
        assert!(!is_plain_soft_network_banner(
            "The agent printed `There was a network issue connecting to the server`."
        ));
        assert!(!is_plain_soft_network_banner(
            "There was a network issue connecting to the server.\nDetails below."
        ));
    }

    #[tokio::test]
    async fn shutdown_kills_stubborn_sigterm_ignoring_children_in_process_group() {
        let dir = std::env::temp_dir().join(format!(
            "hc-acp-shutdown-stubborn-child-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let child_pid_file = dir.join("stubborn.pid");
        let parent_script = dir.join("mock_parent.sh");
        std::fs::write(
            &parent_script,
            r#"#!/bin/sh
set -u
pid_file="$1"
# Spawn a stubborn child in the same process group that ignores SIGTERM.
/bin/sh -c 'trap "" TERM; printf "%s\n" "$$" > "$1"; exec sleep 60' _ "$pid_file" </dev/null >/dev/null 2>&1 &
# Parent exits cleanly on SIGTERM (simulating `agy` exiting while a stdio MCP child stays alive).
trap 'exit 0' TERM
while true; do
  sleep 0.05
done
"#,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&parent_script).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&parent_script, perms).unwrap();
        }

        let argv = vec![
            "/bin/sh".to_string(),
            parent_script.to_string_lossy().into_owned(),
            child_pid_file.to_string_lossy().into_owned(),
        ];
        let (conn, _exited_rx) = Connection::spawn(&argv, &dir, &dir).unwrap();
        let parent_pgid = conn.valid_pgid().expect("connection must have valid pgid");

        // Wait until the stubborn child has recorded its PID.
        for _ in 0..100 {
            if let Ok(text) = std::fs::read_to_string(&child_pid_file)
                && !text.trim().is_empty()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let stubborn_pid: i32 = std::fs::read_to_string(&child_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(stubborn_pid > 1);
        assert_eq!(
            unsafe { libc::getpgid(stubborn_pid) },
            parent_pgid,
            "stubborn child must share the agent's process group"
        );
        assert_eq!(
            unsafe { libc::kill(stubborn_pid, 0) },
            0,
            "stubborn child should be alive before shutdown"
        );

        // Shut down the connection: parent exits on SIGTERM, stubborn child ignores SIGTERM
        // and must be terminated with SIGKILL before shutdown returns.
        conn.shutdown().await;

        let mut reaped = false;
        for _ in 0..50 {
            let rc = unsafe { libc::kill(stubborn_pid, 0) };
            if rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                reaped = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if !reaped {
            // Safety cleanup so a failing test never leaves a stray `sleep 60`.
            unsafe {
                libc::kill(stubborn_pid, libc::SIGKILL);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            reaped,
            "stubborn SIGTERM-ignoring child pid {stubborn_pid} survived Connection::shutdown()"
        );
    }

    #[test]
    fn extracts_lazy_and_eager_mcp_hosts_calls() {
        let lazy = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "call_1",
            "name": "call_mcp_tool",
            "rawInput": {
                "ServerName": "hosts",
                "ToolName": "host_exec",
                "Arguments": { "host": "node-a", "command": "echo hi", "caller_turn_id": 42 }
            }
        });
        assert_eq!(
            extract_mcp_hosts_call(&lazy),
            Some(McpHostsCall {
                tool_name: "host_exec".to_string(),
                caller_turn_id: Some(42),
            })
        );

        let eager = json!({
            "toolCall": {
                "toolCallId": "call_2",
                "name": "mcp_hosts_list_hosts",
                "rawInput": {}
            }
        });
        assert_eq!(
            extract_mcp_hosts_call(&eager),
            Some(McpHostsCall {
                tool_name: "list_hosts".to_string(),
                caller_turn_id: None,
            })
        );

        let other = json!({
            "name": "call_mcp_tool",
            "rawInput": { "ServerName": "threads", "ToolName": "notify_user" }
        });
        assert_eq!(extract_mcp_hosts_call(&other), None);
    }

    #[test]
    fn hosts_arguments_are_absent_present_or_unreadable() {
        let lazy = |input: Value| {
            let mut input = input;
            input["ServerName"] = json!("hosts");
            input["ToolName"] = json!("host_exec");
            json!({ "toolCallId": "call_1", "name": "call_mcp_tool", "rawInput": input })
        };
        let present =
            |call: &Value, lazy_known: bool| match extract_mcp_hosts_arguments(call, lazy_known) {
                McpArguments::Present(arguments) => Some(arguments.into_owned()),
                McpArguments::Absent | McpArguments::Unreadable => None,
            };
        let arguments = json!({ "host": "node-a", "command": "echo hi" });

        // As agy 1.6.2 sends them: an object, which is `{}` for a call
        // without arguments. That is present, not absent.
        assert_eq!(
            present(&lazy(json!({ "Arguments": arguments })), false),
            Some(arguments.clone())
        );
        assert_eq!(
            present(&lazy(json!({ "Arguments": {} })), false),
            Some(json!({}))
        );
        // The same inside a permission request, and under the other spelling.
        assert_eq!(
            present(
                &json!({ "toolCall": lazy(json!({ "arguments": arguments })) }),
                false
            ),
            Some(arguments.clone())
        );
        // A string that holds an object is read. Hand-written: agy was not
        // seen to send it.
        assert_eq!(
            present(&lazy(json!({ "Arguments": arguments.to_string() })), false),
            Some(arguments.clone())
        );
        // What `{:?}` shows of them is not the arguments.
        assert_eq!(
            format!(
                "{:?}",
                extract_mcp_hosts_arguments(&lazy(json!({ "Arguments": arguments })), false)
            ),
            "Present(..)"
        );

        // A call that has not said them yet.
        for stub in [json!({}), json!({ "Arguments": null })] {
            assert_eq!(
                extract_mcp_hosts_arguments(&lazy(stub.clone()), false),
                McpArguments::Absent,
                "{stub}"
            );
        }
        assert_eq!(
            extract_mcp_hosts_arguments(
                &json!({ "toolCallId": "call_1", "status": "in_progress" }),
                true
            ),
            McpArguments::Absent
        );

        // What is there and is no object of arguments is never taken for one.
        for odd in [
            json!([]),
            json!(7),
            json!(true),
            json!("host=node-a"),
            json!("[1, 2]"),
            json!("{\"host\": "),
        ] {
            assert_eq!(
                extract_mcp_hosts_arguments(&lazy(json!({ "Arguments": odd })), false),
                McpArguments::Unreadable,
                "{odd}"
            );
        }

        // `rawInput` before `args`, and `args` when `rawInput` has none.
        let mut both = lazy(json!({ "Arguments": arguments }));
        both["args"] = json!({ "Arguments": { "host": "other" } });
        assert_eq!(present(&both, false), Some(arguments.clone()));
        let mut second = lazy(json!({}));
        second["args"] = json!({ "Arguments": arguments });
        assert_eq!(present(&second, false), Some(arguments.clone()));

        // An update without a name is a lazy call only when its call was.
        let mut nameless = lazy(json!({ "Arguments": arguments }));
        nameless.as_object_mut().unwrap().remove("name");
        assert_eq!(present(&nameless, true), Some(arguments.clone()));

        // The eager form has the arguments as its input.
        let eager = |input: Value| json!({ "name": "mcp_hosts_host_exec", "rawInput": input });
        assert_eq!(
            present(&eager(arguments.clone()), false),
            Some(arguments.clone())
        );
        assert_eq!(present(&eager(json!({})), false), Some(json!({})));
        assert_eq!(
            extract_mcp_hosts_arguments(&json!({ "name": "mcp_hosts_host_exec" }), false),
            McpArguments::Absent
        );
        assert_eq!(
            extract_mcp_hosts_arguments(&eager(json!("x")), false),
            McpArguments::Unreadable
        );
    }

    #[test]
    fn extracts_nameless_lazy_mcp_updates_only_when_known_lazy() {
        let hosts_update_obj = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_1",
            "rawInput": {
                "ServerName": "hosts",
                "ToolName": "host_exec",
                "Arguments": { "host": "node-a", "caller_turn_id": 7 }
            }
        });
        assert_eq!(extract_mcp_hosts_call(&hosts_update_obj), None);
        assert_eq!(
            extract_mcp_hosts_call_for_lazy(&hosts_update_obj, false),
            None
        );
        assert_eq!(
            extract_mcp_hosts_call_for_lazy(&hosts_update_obj, true),
            Some(McpHostsCall {
                tool_name: "host_exec".to_string(),
                caller_turn_id: Some(7),
            })
        );

        let hosts_update_str = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_2",
            "args": {
                "serverName": "hosts",
                "toolName": "list_hosts",
                "arguments": "{\"caller_turn_id\": 9}"
            }
        });
        assert_eq!(
            extract_mcp_hosts_call_for_lazy(&hosts_update_str, true),
            Some(McpHostsCall {
                tool_name: "list_hosts".to_string(),
                caller_turn_id: Some(9),
            })
        );

        let hosts_wrong_server = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_3",
            "rawInput": {
                "ServerName": "threads",
                "ToolName": "notify_user",
                "Arguments": { "caller_turn_id": 11 }
            }
        });
        assert_eq!(
            extract_mcp_hosts_call_for_lazy(&hosts_wrong_server, true),
            None
        );

        let hosts_explicit_other_name = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_4",
            "name": "run_command",
            "rawInput": {
                "ServerName": "hosts",
                "ToolName": "host_exec",
                "Arguments": { "caller_turn_id": 13 }
            }
        });
        assert_eq!(
            extract_mcp_hosts_call_for_lazy(&hosts_explicit_other_name, true),
            None
        );

        let threads_update_obj = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_5",
            "rawInput": {
                "ServerName": "threads",
                "ToolName": "ask_user",
                "Arguments": { "message": "hi", "caller_turn_id": 15 }
            }
        });
        assert_eq!(extract_mcp_threads_call(&threads_update_obj), None);
        assert_eq!(
            extract_mcp_threads_call_for_lazy(&threads_update_obj, false),
            None
        );
        assert_eq!(
            extract_mcp_threads_call_for_lazy(&threads_update_obj, true),
            Some(McpThreadsCall {
                tool_name: "ask_user".to_string(),
                caller_turn_id: Some(15),
            })
        );

        let threads_update_str = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_6",
            "args": {
                "serverName": "threads",
                "toolName": "notify_user",
                "arguments": "{\"caller_turn_id\": 17}"
            }
        });
        assert_eq!(
            extract_mcp_threads_call_for_lazy(&threads_update_str, true),
            Some(McpThreadsCall {
                tool_name: "notify_user".to_string(),
                caller_turn_id: Some(17),
            })
        );

        let threads_wrong_server = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_7",
            "rawInput": {
                "ServerName": "hosts",
                "ToolName": "host_exec"
            }
        });
        assert_eq!(
            extract_mcp_threads_call_for_lazy(&threads_wrong_server, true),
            None
        );

        let threads_explicit_other_name = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_8",
            "name": "view_file",
            "rawInput": {
                "ServerName": "threads",
                "ToolName": "notify_user",
                "Arguments": { "caller_turn_id": 19 }
            }
        });
        assert_eq!(
            extract_mcp_threads_call_for_lazy(&threads_explicit_other_name, true),
            None
        );

        let hosts_null_name = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_9",
            "name": null,
            "rawInput": {
                "ServerName": "hosts",
                "ToolName": "host_exec",
                "Arguments": { "caller_turn_id": 21 }
            }
        });
        assert_eq!(
            extract_mcp_hosts_call_for_lazy(&hosts_null_name, false),
            None
        );
        assert_eq!(
            extract_mcp_hosts_call_for_lazy(&hosts_null_name, true),
            Some(McpHostsCall {
                tool_name: "host_exec".to_string(),
                caller_turn_id: Some(21),
            })
        );

        let hosts_non_string_name = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_10",
            "name": 123,
            "rawInput": {
                "ServerName": "hosts",
                "ToolName": "host_exec",
                "Arguments": { "caller_turn_id": 23 }
            }
        });
        assert_eq!(
            extract_mcp_hosts_call_for_lazy(&hosts_non_string_name, true),
            None
        );

        let threads_null_name = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_11",
            "name": null,
            "rawInput": {
                "ServerName": "threads",
                "ToolName": "ask_user",
                "Arguments": { "caller_turn_id": 25 }
            }
        });
        assert_eq!(
            extract_mcp_threads_call_for_lazy(&threads_null_name, false),
            None
        );
        assert_eq!(
            extract_mcp_threads_call_for_lazy(&threads_null_name, true),
            Some(McpThreadsCall {
                tool_name: "ask_user".to_string(),
                caller_turn_id: Some(25),
            })
        );

        let threads_non_string_name = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "lazy_12",
            "name": 123,
            "rawInput": {
                "ServerName": "threads",
                "ToolName": "notify_user",
                "Arguments": { "caller_turn_id": 27 }
            }
        });
        assert_eq!(
            extract_mcp_threads_call_for_lazy(&threads_non_string_name, true),
            None
        );
    }
}
