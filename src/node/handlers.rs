//! Host-node capability trait, system implementation, URL validation, and
//! metadata-only local audit logging.

use std::collections::BTreeMap;
#[cfg(not(target_os = "macos"))]
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
#[cfg(not(target_os = "macos"))]
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
#[cfg(not(target_os = "macos"))]
use tokio::task::AbortHandle;
use url::Url;

use crate::coding::{CodingCli, DiscoveredCodingSession, TakeoverWindowTarget, discovery, jump};
use crate::config::{
    ClientConfig, CodingConfig, Config, Context as ContextConfig, NodeCapabilitiesConfig,
    NodeConfig, Speak as SpeakConfig,
};
use crate::context;
use crate::node::coding::{NodeCodingPool, discover_node_sessions_blocking};
use crate::node::{exec, presence};
use crate::policy::Policy;
use crate::present;
use crate::protocol::{
    NodeErrorCode, NodeExecAuth, NodePresence, NodePresentation, NodeRpc, NodeRpcResult, PushEvent,
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

const MAX_URL_BYTES: usize = 4096;
const PLATFORM_CMD_TIMEOUT: Duration = Duration::from_secs(5);
const COMPLETION_TITLE_TARGET_CHARS: usize = 120;
const COMPLETION_TITLE_WIGGLE_CHARS: usize = 40;
const COMPLETION_TITLE_MIN_OMITTED_WORDS: usize = 5;
const COMPLETION_CLICK_TO_OPEN_BODY: &str = "Click to open";
#[cfg(not(target_os = "macos"))]
const SPEAK_CMD_TIMEOUT: Duration = Duration::from_secs(60);
#[cfg(not(target_os = "macos"))]
const MAX_NOTIFICATION_SLOTS: usize = 64;
#[cfg(not(target_os = "macos"))]
const ACTION_WAIT_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const VIEWER_CONTROL_TIMEOUT: Duration = Duration::from_millis(500);
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MAX_VIEWER_CONTROL_REPLY_LINE: usize = 64 * 1024;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MACOS_VIEWER_VERIFY_GRACE: Duration = Duration::from_millis(150);

/// Validate that a URL passed to `NodeRpc::OpenUrl` uses strictly `http://` or
/// `https://`, contains no control characters, and includes a host.
pub fn validate_open_url(raw: &str) -> Result<Url, String> {
    if raw.is_empty() || raw.len() > MAX_URL_BYTES {
        return Err("url must be 1..=4096 bytes".to_string());
    }
    if raw.chars().any(char::is_control) {
        return Err("url must not contain control characters".to_string());
    }
    let parsed = Url::parse(raw).map_err(|e| format!("invalid url: {e}"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => return Err(format!("disallowed url scheme `{other}`")),
    }
    // Reject empty authority forms like `https:///path` before `url::Url`
    // normalizes them into `https://path/`.
    let after_scheme = raw
        .split_once("://")
        .map(|(_, rest)| rest)
        .ok_or_else(|| "url must use scheme://host".to_string())?;
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.is_empty() || parsed.host_str().is_none_or(str::is_empty) {
        return Err("url must include a host".to_string());
    }
    Ok(parsed)
}

/// Platform abstraction for host-node capabilities (allows deterministic
/// offline mocks in integration tests).
pub trait NodePlatform: Send + Sync {
    fn collect_presence<'a>(
        &'a self,
        cfg: &'a NodeConfig,
        client_cfg: &'a ClientConfig,
    ) -> BoxFuture<'a, NodePresence>;

    fn gather_context<'a>(
        &'a self,
        include_browser: bool,
        cfg: &'a ContextConfig,
    ) -> BoxFuture<'a, Option<String>>;

    fn present<'a>(&'a self, item: NodePresentation) -> BoxFuture<'a, Result<(), String>>;

    fn dismiss_notification<'a>(
        &'a self,
        conversation_id: u64,
        turn_id: Option<u64>,
        reason: String,
    ) -> BoxFuture<'a, Result<(), String>>;

    fn clipboard_copy<'a>(&'a self, text: String) -> BoxFuture<'a, Result<(), String>>;

    fn open_url<'a>(&'a self, url: Url) -> BoxFuture<'a, Result<(), String>>;

    fn open_viewer<'a>(
        &'a self,
        turn_id: Option<u64>,
        markdown: String,
        focus_composer: bool,
    ) -> BoxFuture<'a, Result<(), String>>;

    /// Typed RPC wrapper around [`Self::open_viewer`] allowing platforms to
    /// distinguish [`NodeErrorCode::UnsupportedCapability`] from runtime failures.
    fn open_viewer_rpc<'a>(
        &'a self,
        turn_id: Option<u64>,
        markdown: String,
        focus_composer: bool,
    ) -> BoxFuture<'a, NodeRpcResult> {
        Box::pin(
            async move { ok_or_failed(self.open_viewer(turn_id, markdown, focus_composer).await) },
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn exec<'a>(
        &'a self,
        command: String,
        cwd: Option<String>,
        timeout_secs: Option<u64>,
        auth: NodeExecAuth,
        cfg: &'a NodeConfig,
        policy: &'a Policy,
        device_id: &'a str,
    ) -> BoxFuture<'a, NodeRpcResult> {
        Box::pin(async move {
            exec::execute_node_command(
                &command,
                cwd.as_deref(),
                timeout_secs,
                &auth,
                cfg,
                policy,
                device_id,
            )
            .await
        })
    }

    fn on_push_event<'a>(
        &'a self,
        event: PushEvent,
        caps: &'a NodeCapabilitiesConfig,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            match event {
                PushEvent::Present { mut item, .. } => {
                    if !caps.present {
                        return;
                    }
                    item.speak &= caps.tts;
                    let _ = self.present(item).await;
                }
                PushEvent::Dismiss {
                    conversation_id,
                    turn_id,
                    reason,
                } => {
                    if !caps.dismiss {
                        return;
                    }
                    let _ = self
                        .dismiss_notification(conversation_id, turn_id, reason)
                        .await;
                }
                PushEvent::DraftDismiss { .. } | PushEvent::NotifyAck { .. } => {}
            }
        })
    }

    /// Open a local interactive takeover window (tmux + Ghostty/Hyprland) on this host node.
    fn coding_open_takeover<'a>(
        &'a self,
        session_id: &'a str,
        cli: CodingCli,
        conv_id: &'a str,
        cwd: &'a str,
        coding_cfg: &'a CodingConfig,
    ) -> BoxFuture<'a, Result<TakeoverWindowTarget, String>> {
        let session_id = session_id.to_string();
        let conv_id = conv_id.to_string();
        let cwd = cwd.to_string();
        let coding_cfg = coding_cfg.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                jump::open_takeover_window(&session_id, cli, &conv_id, &cwd, &coding_cfg)
            })
            .await
            .map_err(|e| format!("takeover task panicked: {e}"))?
            .map_err(|e| format!("{e:#}"))
        })
    }

    /// Cleanly close an interactive coding CLI inside a tmux pane during handback.
    fn coding_close_takeover_pane<'a>(
        &'a self,
        pane_id: &'a str,
        cli: CodingCli,
    ) -> BoxFuture<'a, Result<(), String>> {
        let pane_id = pane_id.to_string();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || jump::close_interactive_pane_cli(&pane_id, cli))
                .await
                .map_err(|e| format!("pane close task panicked: {e}"))?
                .map_err(|e| format!("{e:#}"))
        })
    }

    /// Extract a short summary of user turns during interactive takeover.
    fn coding_takeover_tail_summary<'a>(
        &'a self,
        cli: CodingCli,
        conv_id: &'a str,
        handed_off_at_ms: Option<i64>,
    ) -> BoxFuture<'a, Option<String>> {
        let conv_id = conv_id.to_string();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                discovery::extract_takeover_tail_summary(cli, &conv_id, handed_off_at_ms)
            })
            .await
            .ok()
            .flatten()
        })
    }

    /// Discover native CLI coding sessions on this host node (no local `history.db`).
    fn coding_discover<'a>(
        &'a self,
        limit: usize,
        query: Option<String>,
    ) -> BoxFuture<'a, Result<Vec<DiscoveredCodingSession>, String>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                discover_node_sessions_blocking(limit, query.as_deref())
            })
            .await
            .map_err(|e| format!("coding discovery task panicked: {e}"))?
            .map_err(|e| format!("{e:#}"))
        })
    }
}

/// Dispatch one server-issued [`NodeRpc`] against `platform` (without a coding pool).
pub async fn dispatch_node_rpc(
    platform: &dyn NodePlatform,
    rpc: NodeRpc,
    config: &Config,
    policy: &Policy,
    device_id: &str,
) -> NodeRpcResult {
    dispatch_node_rpc_with_coding(platform, None, rpc, config, policy, device_id).await
}

/// Dispatch one server-issued [`NodeRpc`] against `platform` and an optional
/// [`NodeCodingPool`], enforcing configured capability flags, `SEC-4`/`SEC-5`,
/// URL validation, and metadata-only audit logs.
pub async fn dispatch_node_rpc_with_coding(
    platform: &dyn NodePlatform,
    coding: Option<&Arc<NodeCodingPool>>,
    rpc: NodeRpc,
    config: &Config,
    policy: &Policy,
    device_id: &str,
) -> NodeRpcResult {
    let caps = &config.node.capabilities;
    match rpc {
        NodeRpc::GatherContext { include_browser } => {
            if !caps.gather_context {
                return unsupported("gather_context");
            }
            let ambient_context = platform
                .gather_context(include_browser, &config.context)
                .await;
            NodeRpcResult::Context { ambient_context }
        }
        NodeRpc::Present { mut item } => {
            if !caps.present {
                return unsupported("present");
            }
            item.speak &= caps.tts;
            let kind = item.kind;
            let speak = item.speak;
            let res = platform.present(item).await;
            tracing::info!(
                target: "hey_computer::audit",
                event_type = "node.present",
                device_id = %device_id,
                kind = ?kind,
                speak = speak,
                outcome = if res.is_ok() { "ok" } else { "error" },
                "node present audit"
            );
            ok_or_failed(res)
        }
        NodeRpc::DismissNotification {
            conversation_id,
            turn_id,
            reason,
        } => {
            if !caps.dismiss {
                return unsupported("dismiss");
            }
            let res = platform
                .dismiss_notification(conversation_id, turn_id, reason)
                .await;
            tracing::info!(
                target: "hey_computer::audit",
                event_type = "node.dismiss",
                device_id = %device_id,
                conversation_id = conversation_id,
                turn_id = ?turn_id,
                outcome = if res.is_ok() { "ok" } else { "error" },
                "node dismiss audit"
            );
            ok_or_failed(res)
        }
        NodeRpc::ClipboardCopy { text } => {
            if !caps.clipboard_copy {
                return unsupported("clipboard_copy");
            }
            let bytes = text.len();
            let res = platform.clipboard_copy(text).await;
            tracing::info!(
                target: "hey_computer::audit",
                event_type = "node.clipboard_copy",
                device_id = %device_id,
                bytes = bytes,
                outcome = if res.is_ok() { "ok" } else { "error" },
                "node clipboard_copy audit"
            );
            ok_or_failed(res)
        }
        NodeRpc::OpenUrl { url } => {
            if !caps.open_url {
                return unsupported("open_url");
            }
            let parsed = match validate_open_url(&url) {
                Ok(u) => u,
                Err(message) => {
                    tracing::info!(
                        target: "hey_computer::audit",
                        event_type = "node.open_url",
                        device_id = %device_id,
                        outcome = "denied_invalid_url",
                        "node open_url audit"
                    );
                    return NodeRpcResult::Error {
                        code: NodeErrorCode::InvalidArgument,
                        message,
                    };
                }
            };
            let scheme = parsed.scheme().to_string();
            let host = parsed.host_str().unwrap_or_default().to_string();
            let res = platform.open_url(parsed).await;
            tracing::info!(
                target: "hey_computer::audit",
                event_type = "node.open_url",
                device_id = %device_id,
                scheme = %scheme,
                host = %host,
                outcome = if res.is_ok() { "ok" } else { "error" },
                "node open_url audit"
            );
            ok_or_failed(res)
        }
        NodeRpc::OpenViewer {
            turn_id,
            markdown,
            focus_composer,
        } => {
            if !caps.open_viewer {
                return unsupported("open_viewer");
            }
            let bytes = markdown.len();
            let res = platform
                .open_viewer_rpc(turn_id, markdown, focus_composer)
                .await;
            tracing::info!(
                target: "hey_computer::audit",
                event_type = "node.open_viewer",
                device_id = %device_id,
                turn_id = ?turn_id,
                bytes = bytes,
                focus_composer = focus_composer,
                outcome = if matches!(res, NodeRpcResult::Ok) { "ok" } else { "error" },
                "node open_viewer audit"
            );
            res
        }
        NodeRpc::Exec {
            command,
            cwd,
            timeout_secs,
            auth,
        } => {
            platform
                .exec(
                    command,
                    cwd,
                    timeout_secs,
                    auth,
                    &config.node,
                    policy,
                    device_id,
                )
                .await
        }
        NodeRpc::CodingStart {
            session_id,
            cli,
            cwd,
            prompt,
            project_slug,
            title,
            model,
            resume_conv_id,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.start(
                session_id,
                cli,
                cwd,
                prompt,
                project_slug,
                title,
                model,
                resume_conv_id,
                auth,
                device_id,
            )
            .await
        }
        NodeRpc::CodingSend {
            session_id,
            prompt,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.send(session_id, prompt, auth, device_id).await
        }
        NodeRpc::CodingAnswer {
            session_id,
            action,
            answers,
            text,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.answer(session_id, action, answers, text, auth, device_id)
                .await
        }
        NodeRpc::CodingTakeover {
            session_id,
            conv_id,
            cli,
            cwd,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.takeover(platform, session_id, conv_id, cli, cwd, auth, device_id)
                .await
        }
        NodeRpc::CodingHandback {
            session_id,
            conv_id,
            cli,
            cwd,
            tmux_pane,
            model,
            followup_prompt,
            handed_off_at_ms,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.handback(
                platform,
                session_id,
                conv_id,
                cli,
                cwd,
                tmux_pane,
                model,
                followup_prompt,
                handed_off_at_ms,
                auth,
                device_id,
            )
            .await
        }
        NodeRpc::CodingStop { session_id, auth } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.stop(session_id, auth, device_id).await
        }
        NodeRpc::CodingOutput {
            session_id,
            tail,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.output(session_id, tail, auth, device_id)
        }
        NodeRpc::CodingDiscover { limit, query } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.discover(platform, limit, query, device_id).await
        }
        NodeRpc::CodingCheckRepo { path, repo_slug } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.check_repo(path, repo_slug)
        }
    }
}

fn unsupported(cap: &str) -> NodeRpcResult {
    NodeRpcResult::Error {
        code: NodeErrorCode::UnsupportedCapability,
        message: format!("capability `{cap}` is disabled on this host node"),
    }
}

fn ok_or_failed(res: Result<(), String>) -> NodeRpcResult {
    match res {
        Ok(()) => NodeRpcResult::Ok,
        Err(message) => NodeRpcResult::Error {
            code: NodeErrorCode::Failed,
            message,
        },
    }
}

fn strip_atx_heading(line: &str) -> &str {
    let trimmed = line.trim_start_matches(' ');
    let indent = line.len() - trimmed.len();
    if indent > 3 {
        return line;
    }
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return line;
    }
    let after = &trimmed[hashes..];
    if after.is_empty() {
        return "";
    }
    if !after.starts_with([' ', '\t']) {
        return line;
    }
    let inner = after.trim();
    let without_trailing_hashes = inner.trim_end_matches('#');
    if without_trailing_hashes.is_empty() {
        ""
    } else if without_trailing_hashes.len() < inner.len()
        && without_trailing_hashes.ends_with([' ', '\t'])
    {
        without_trailing_hashes.trim_end()
    } else {
        inner
    }
}

fn parse_fence_delimiter(line: &str) -> Option<(u8, usize, bool)> {
    let trimmed = line.trim_start_matches(' ');
    let indent = line.len() - trimmed.len();
    if indent > 3 {
        return None;
    }
    let first = match trimmed.as_bytes().first() {
        Some(&b'`') => b'`',
        Some(&b'~') => b'~',
        _ => return None,
    };
    let run = trimmed.bytes().take_while(|&b| b == first).count();
    if run < 3 {
        return None;
    }
    let rest = &trimmed[run..];
    // CommonMark §4.5: backtick code fences cannot contain backticks in the info string.
    if first == b'`' && rest.contains('`') {
        return None;
    }
    Some((first, run, rest.trim().is_empty()))
}

fn normalize_completion_text(raw_text: &str) -> String {
    let mut flattened = String::with_capacity(raw_text.len());
    let mut open_fence: Option<(u8, usize)> = None;

    for raw_line in raw_text.lines() {
        if let Some((marker, run, empty_info)) = parse_fence_delimiter(raw_line) {
            match open_fence {
                Some((open_marker, open_run)) => {
                    if marker == open_marker && run >= open_run && empty_info {
                        open_fence = None;
                        continue;
                    }
                }
                None => {
                    open_fence = Some((marker, run));
                    continue;
                }
            }
        }
        let cleaned = if open_fence.is_some() {
            raw_line
        } else {
            strip_atx_heading(raw_line)
        };
        if cleaned.trim().is_empty() {
            continue;
        }
        if !flattened.is_empty() {
            flattened.push(' ');
        }
        for ch in cleaned.chars() {
            if !ch.is_control() || ch.is_whitespace() {
                flattened.push(ch);
            }
        }
    }

    present::strip_speech_markdown(&flattened)
}

/// Format an untitled answer completion for desktop notifications:
///
/// - Normalizes inline Markdown clutter (bold, italic, backticks, headings,
///   links) and collapses runs of whitespace/newlines into single spaces.
/// - Returns `(full_text, None)` (title-only, no body) when the normalized text
///   fits within `COMPLETION_TITLE_TARGET_CHARS + COMPLETION_TITLE_WIGGLE_CHARS`
///   or when cutting on a word boundary at `COMPLETION_TITLE_TARGET_CHARS` would
///   omit fewer than `COMPLETION_TITLE_MIN_OMITTED_WORDS` words or at most
///   `COMPLETION_TITLE_WIGGLE_CHARS` characters.
/// - Otherwise trims trailing `,`, `;`, `:`, `.` from the prefix, appends
///   `"..."`, and returns `(summary, Some("Click to open".to_string()))`.
pub(crate) fn format_completion_notification(raw_text: &str) -> (String, Option<String>) {
    let normalized = normalize_completion_text(raw_text);
    let total_chars = normalized.chars().count();
    if total_chars <= COMPLETION_TITLE_TARGET_CHARS + COMPLETION_TITLE_WIGGLE_CHARS {
        return (normalized, None);
    }

    let words: Vec<&str> = normalized.split_whitespace().collect();
    let mut prefix = String::new();
    let mut prefix_chars = 0usize;
    let mut included_words = 0usize;

    for word in &words {
        let word_chars = word.chars().count();
        let sep_chars = usize::from(included_words > 0);
        if prefix_chars + sep_chars + word_chars <= COMPLETION_TITLE_TARGET_CHARS {
            if included_words > 0 {
                prefix.push(' ');
            }
            prefix.push_str(word);
            prefix_chars += sep_chars + word_chars;
            included_words += 1;
        } else {
            break;
        }
    }

    if included_words == 0 {
        let first_word = words.first().copied().unwrap_or("");
        prefix = first_word
            .chars()
            .take(COMPLETION_TITLE_TARGET_CHARS.saturating_sub(3))
            .collect();
        let omitted_chars = total_chars.saturating_sub(prefix.chars().count());
        if omitted_chars <= COMPLETION_TITLE_WIGGLE_CHARS {
            return (normalized, None);
        }
    } else {
        let omitted_words = words.len().saturating_sub(included_words);
        let omitted_chars = total_chars.saturating_sub(prefix_chars).saturating_sub(1);
        if omitted_words < COMPLETION_TITLE_MIN_OMITTED_WORDS
            || omitted_chars <= COMPLETION_TITLE_WIGGLE_CHARS
        {
            return (normalized, None);
        }
    }

    let trimmed_prefix =
        prefix.trim_end_matches(|c: char| matches!(c, ',' | ';' | ':' | '.') || c.is_whitespace());
    (
        format!("{trimmed_prefix}..."),
        Some(COMPLETION_CLICK_TO_OPEN_BODY.to_string()),
    )
}

fn resolve_notification_content(item: &NodePresentation) -> (String, Option<String>) {
    if item.kind == crate::protocol::NodePresentationKind::Completion
        && item.title.trim().is_empty()
    {
        return format_completion_notification(&item.body);
    }
    let summary = if item.title.trim().is_empty() {
        String::new()
    } else {
        item.title.clone()
    };
    let body = (!item.body.trim().is_empty()).then(|| item.body.clone());
    (summary, body)
}

/// Resolve the macOS native viewer control socket path (`<runtime_dir>/viewer.sock`,
/// e.g. `/tmp/hey-computer-<uid>/viewer.sock` inside the `0700`-verified runtime dir).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn viewer_control_socket_path() -> anyhow::Result<PathBuf> {
    Ok(crate::ipc::runtime_dir()?.join("viewer.sock"))
}

/// NDJSON control frame sent from the Host Node to the running native macOS viewer
/// over `viewer.sock`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ViewerControlRequest {
    PresentNotification {
        title: String,
        body: String,
        urgency: crate::protocol::NodeUrgency,
        kind: crate::protocol::NodePresentationKind,
        conversation_id: Option<u64>,
        turn_id: Option<u64>,
    },
    DismissNotification {
        conversation_id: Option<u64>,
        turn_id: Option<u64>,
    },
}

/// Single-line JSON reply returned by the viewer control socket (`{"ok":true}`
/// or `{"ok":false,"error":"..."}`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct ViewerControlReply {
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
}

/// Send one NDJSON control frame to `socket_path` and read one JSON reply line
/// within `timeout`, refusing symlinked sockets or non-private parent directories.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) async fn send_viewer_control_frame(
    socket_path: &Path,
    frame: &ViewerControlRequest,
    timeout: Duration,
) -> Result<(), String> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use tokio::io::BufReader;
    use tokio::net::UnixStream;

    // SAFETY: geteuid cannot fail and touches no memory.
    let uid = unsafe { libc::geteuid() };
    if let Some(parent) = socket_path.parent() {
        let parent_meta = std::fs::symlink_metadata(parent)
            .map_err(|e| format!("stat viewer control dir {}: {e}", parent.display()))?;
        if parent_meta.file_type().is_symlink()
            || !parent_meta.file_type().is_dir()
            || parent_meta.uid() != uid
            || (parent_meta.mode() & 0o077) != 0
        {
            return Err(format!(
                "refusing unsafe viewer control directory {}",
                parent.display()
            ));
        }
    }
    let sock_meta = std::fs::symlink_metadata(socket_path)
        .map_err(|e| format!("stat viewer control socket {}: {e}", socket_path.display()))?;
    if sock_meta.file_type().is_symlink()
        || !sock_meta.file_type().is_socket()
        || sock_meta.uid() != uid
        || (sock_meta.mode() & 0o077) != 0
    {
        return Err(format!(
            "refusing unsafe viewer control socket {}",
            socket_path.display()
        ));
    }

    let mut payload =
        serde_json::to_vec(frame).map_err(|e| format!("encoding viewer control frame: {e}"))?;
    payload.push(b'\n');

    let exchange = async {
        let stream = UnixStream::connect(socket_path)
            .await
            .map_err(|e| format!("connecting to {}: {e}", socket_path.display()))?;
        let (read_half, mut write_half) = stream.into_split();
        write_half
            .write_all(&payload)
            .await
            .map_err(|e| format!("writing viewer control frame: {e}"))?;
        write_half
            .flush()
            .await
            .map_err(|e| format!("flushing viewer control frame: {e}"))?;

        let mut reader = BufReader::new(read_half);
        match crate::lines::read(&mut reader, MAX_VIEWER_CONTROL_REPLY_LINE)
            .await
            .map_err(|e| format!("reading viewer control reply: {e}"))?
        {
            crate::lines::Line::Text(line) => {
                let reply: ViewerControlReply = serde_json::from_str(line.trim())
                    .map_err(|e| format!("decoding viewer control reply: {e}"))?;
                if reply.ok {
                    Ok(())
                } else {
                    Err(reply
                        .error
                        .unwrap_or_else(|| "viewer control rejected request".to_string()))
                }
            }
            crate::lines::Line::Eof => {
                Err("viewer control socket closed without reply".to_string())
            }
            crate::lines::Line::TooLong(n) => {
                Err(format!("viewer control reply too long ({n} bytes)"))
            }
            crate::lines::Line::NotUtf8 => Err("viewer control reply was not UTF-8".to_string()),
        }
    };

    tokio::time::timeout(timeout, exchange).await.map_err(|_| {
        format!(
            "viewer control socket timed out after {}ms",
            timeout.as_millis()
        )
    })?
}

/// Try delivering a macOS notification over `viewer.sock` first; if unavailable,
/// timed out, or rejected, fall back to running `fallback` with safe `osascript` argv.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
async fn present_macos_with_fallback<F, Fut>(
    item: &NodePresentation,
    socket_path: Option<&Path>,
    timeout: Duration,
    fallback: F,
) -> Result<(), String>
where
    F: FnOnce(Vec<String>) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let (summary, body_opt) = resolve_notification_content(item);
    if let Some(sock) = socket_path {
        let frame = ViewerControlRequest::PresentNotification {
            title: summary.clone(),
            body: body_opt.clone().unwrap_or_default(),
            urgency: item.urgency,
            kind: item.kind,
            conversation_id: item.conversation_id,
            turn_id: item.turn_id,
        };
        match send_viewer_control_frame(sock, &frame, timeout).await {
            Ok(()) => return Ok(()),
            Err(err) => {
                tracing::debug!(
                    "viewer control socket present handoff unavailable ({err}); falling back to osascript"
                );
            }
        }
    }
    let args = build_macos_osascript_notification_args(&summary, body_opt.as_deref());
    fallback(args).await
}

/// Best-effort macOS notification dismiss over `viewer.sock` (ignores missing
/// socket, timeout, or rejection and always returns `Ok(())`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
async fn dismiss_macos_notification(
    socket_path: Option<&Path>,
    conversation_id: u64,
    turn_id: Option<u64>,
    timeout: Duration,
) -> Result<(), String> {
    if let Some(sock) = socket_path {
        let frame = ViewerControlRequest::DismissNotification {
            conversation_id: Some(conversation_id),
            turn_id,
        };
        if let Err(err) = send_viewer_control_frame(sock, &frame, timeout).await {
            tracing::debug!("viewer control socket dismiss ignored ({err})");
        }
    }
    Ok(())
}

/// Build `/usr/bin/osascript` argv for a macOS notification passing `summary`
/// and optional `body` strictly via AppleScript `on run argv` arguments (zero
/// AppleScript string interpolation).
///
/// - When `body` is `Some(body)` and `summary` is non-empty:
///   `display notification (item 2 of argv) with title (item 1 of argv)` with `[summary, body]`.
/// - When `body` is `Some(body)` and `summary` is empty/whitespace:
///   `display notification (item 1 of argv)` with `[body]`.
/// - When `body` is `None`:
///   `display notification (item 1 of argv)` with `[summary]` (macOS Notification
///   Center requires a message string).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn build_macos_osascript_notification_args(
    summary: &str,
    body: Option<&str>,
) -> Vec<String> {
    let clean_summary: String = summary.chars().filter(|&c| c != '\0').collect();
    let clean_body: Option<String> = body.map(|b| b.chars().filter(|&c| c != '\0').collect());
    match clean_body {
        Some(b) if clean_summary.trim().is_empty() => vec![
            "-e".to_string(),
            "on run argv".to_string(),
            "-e".to_string(),
            "display notification (item 1 of argv)".to_string(),
            "-e".to_string(),
            "end run".to_string(),
            "--".to_string(),
            b,
        ],
        Some(b) => vec![
            "-e".to_string(),
            "on run argv".to_string(),
            "-e".to_string(),
            "display notification (item 2 of argv) with title (item 1 of argv)".to_string(),
            "-e".to_string(),
            "end run".to_string(),
            "--".to_string(),
            clean_summary,
            b,
        ],
        None => vec![
            "-e".to_string(),
            "on run argv".to_string(),
            "-e".to_string(),
            "display notification (item 1 of argv)".to_string(),
            "-e".to_string(),
            "end run".to_string(),
            "--".to_string(),
            clean_summary,
        ],
    }
}

/// Build the validated dashboard thread URL used by macOS `open_viewer`.
/// Returns `UnsupportedCapability` whenever `turn_id` is absent or
/// `dashboard_url` is unset / not a valid `http(s)` URL.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn build_macos_viewer_url(
    dashboard_url: Option<&str>,
    turn_id: Option<u64>,
) -> Result<Url, (NodeErrorCode, String)> {
    let Some(id) = turn_id else {
        return Err((
            NodeErrorCode::UnsupportedCapability,
            "macOS viewer requires a turn_id to open in the web dashboard".to_string(),
        ));
    };
    let Some(base) = dashboard_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err((
            NodeErrorCode::UnsupportedCapability,
            "macOS viewer requires [client].dashboard_url to be configured".to_string(),
        ));
    };
    validate_open_url(base).map_err(|msg| {
        (
            NodeErrorCode::UnsupportedCapability,
            format!("invalid client.dashboard_url for viewer: {msg}"),
        )
    })?;
    let target = format!("{}/#/threads/{id}", base.trim_end_matches('/'));
    validate_open_url(&target).map_err(|msg| {
        (
            NodeErrorCode::UnsupportedCapability,
            format!("invalid viewer target URL: {msg}"),
        )
    })
}

/// Sanitize `body` using `present`'s speech pipeline and pipe it to the
/// configured TTS command (`argv`, `{lang}` replaced without shell
/// interpolation) with a bounded wall-clock timeout.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) async fn run_speak_command(
    argv: &[String],
    body: &str,
    pronunciations: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<(), String> {
    let sentences = present::prepare_document_for_speech(body);
    if sentences.is_empty() {
        return Ok(());
    }
    let lang = present::detect_document_lang(&sentences);
    let Some((raw_prog, raw_args)) = argv.split_first() else {
        return Ok(());
    };
    let program = raw_prog.replace("{lang}", lang);
    if program.trim().is_empty() {
        return Ok(());
    }
    let args: Vec<String> = raw_args.iter().map(|a| a.replace("{lang}", lang)).collect();

    let mut spoken_lines = Vec::with_capacity(sentences.len());
    for sentence in &sentences {
        let normalized = present::normalize_for_speech(sentence, lang, pronunciations);
        let trimmed = normalized.trim();
        if !trimmed.is_empty() {
            spoken_lines.push(trimmed.to_string());
        }
    }
    if spoken_lines.is_empty() {
        return Ok(());
    }
    let mut payload = spoken_lines.join("\n");
    payload.push('\n');

    let mut child = Command::new(&program)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("speak command `{program}` failed to spawn: {e}"))?;

    let mut stdin = child.stdin.take();
    let timed = tokio::time::timeout(timeout, async {
        if let Some(mut pipe) = stdin.take() {
            pipe.write_all(payload.as_bytes())
                .await
                .map_err(|e| format!("writing to speak command stdin failed: {e}"))?;
            let _ = pipe.shutdown().await;
        }
        child
            .wait()
            .await
            .map_err(|e| format!("speak command wait failed: {e}"))
    })
    .await;

    let status = match timed {
        Ok(res) => res?,
        Err(_) => {
            drop(stdin);
            if let Some(pid) = child.id()
                && let Ok(pgid) = i32::try_from(pid)
                && pgid > 1
                && pgid != unsafe { libc::getpgrp() }
            {
                // SAFETY: `process_group(0)` placed the child into its own
                // process group equal to its PID; `child` is still unreaped,
                // `pgid > 1`, and `pgid != getpgrp()`.
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
            let _ = child.wait().await;
            return Err(format!(
                "speak command timed out after {}s",
                timeout.as_secs()
            ));
        }
    };
    if status.success() {
        Ok(())
    } else {
        Err(format!("speak command exited with {status}"))
    }
}

const MAX_VIEWER_TEMP_FILES: usize = 32;

/// Atomically write `markdown` to a private (`0600`), symlink-safe file
/// (`viewer-<ts>-<rand>.md`) inside `dir` for `hey-computer-viewer [FILE]`.
pub(crate) fn write_viewer_markdown_file(dir: &Path, markdown: &str) -> Result<PathBuf, String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let dir_meta = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("stat viewer runtime dir {}: {e}", dir.display()))?;
    if !dir_meta.file_type().is_dir() {
        return Err(format!(
            "viewer runtime dir {} is not a directory",
            dir.display()
        ));
    }

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();

    for _ in 0..32 {
        let nonce: u64 = rand::random();
        let tmp_path = dir.join(format!(".viewer-{ts}-{nonce:016x}.tmp"));
        let final_path = dir.join(format!("viewer-{ts}-{nonce:016x}.md"));

        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp_path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "creating temporary viewer file {}: {e}",
                    tmp_path.display()
                ));
            }
        };

        if let Err(e) = file
            .write_all(markdown.as_bytes())
            .and_then(|_| file.flush())
        {
            drop(file);
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!(
                "writing temporary viewer file {}: {e}",
                tmp_path.display()
            ));
        }
        drop(file);

        match std::fs::hard_link(&tmp_path, &final_path) {
            Ok(()) => {
                let _ = std::fs::remove_file(&tmp_path);
                prune_viewer_markdown_files(dir, &final_path, MAX_VIEWER_TEMP_FILES);
                return Ok(final_path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let _ = std::fs::remove_file(&tmp_path);
                continue;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(format!("linking viewer file {}: {e}", final_path.display()));
            }
        }
    }

    Err("failed to allocate unique viewer markdown file".to_string())
}

fn prune_viewer_markdown_files(dir: &Path, keep_path: &Path, max_files: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p != keep_path
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("viewer-") && n.ends_with(".md"))
        })
        .collect();
    let keep_others = max_files.saturating_sub(1);
    if files.len() <= keep_others {
        return;
    }
    files.sort();
    let remove_count = files.len() - keep_others;
    for old in &files[..remove_count] {
        let _ = std::fs::remove_file(old);
    }
}

#[cfg(not(target_os = "macos"))]
async fn spawn_linux_viewer(
    viewer_bin: &Path,
    turn_id: Option<u64>,
    markdown: &str,
    focus_composer: bool,
    runtime_dir_override: Option<&Path>,
    systemd_run: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    let mut viewer_args: Vec<String> = Vec::new();
    if let Some(id) = turn_id {
        viewer_args.push("--turn-id".to_string());
        viewer_args.push(id.to_string());
    }
    if focus_composer {
        viewer_args.push("--focus-composer".to_string());
    }

    let written_file = if turn_id.is_none() && !markdown.is_empty() {
        let rt_dir = match runtime_dir_override {
            Some(dir) => dir.to_path_buf(),
            None => crate::ipc::runtime_dir()
                .map_err(|e| format!("resolving runtime dir for viewer: {e:#}"))?,
        };
        let md_file = write_viewer_markdown_file(&rt_dir, markdown)?;
        viewer_args.push(md_file.to_string_lossy().into_owned());
        Some(md_file)
    } else {
        None
    };

    let mut child = if let Some(sd_run) = systemd_run {
        let mut cmd = Command::new(sd_run);
        cmd.args(["--user", "--scope", "--quiet", "--collect", "--"])
            .arg(viewer_bin)
            .args(&viewer_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                tracing::debug!(
                    "systemd-run scope wrap failed ({e}); falling back to direct viewer spawn"
                );
                Command::new(viewer_bin)
                    .args(&viewer_args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .process_group(0)
                    .spawn()
                    .map_err(|e2| format!("hey-computer-viewer failed to spawn: {e2}"))?
            }
        }
    } else {
        Command::new(viewer_bin)
            .args(&viewer_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("hey-computer-viewer failed to spawn: {e}"))?
    };

    // Reap detached viewer child cleanly without blocking the RPC response.
    tokio::spawn(async move {
        let _ = child.wait().await;
    });

    Ok(written_file)
}

#[cfg(not(target_os = "macos"))]
fn find_systemd_run() -> Option<PathBuf> {
    let has_user_bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|v| !v.is_empty())
        || std::env::var_os("XDG_RUNTIME_DIR")
            .is_some_and(|dir| Path::new(&dir).join("bus").exists());
    if !has_user_bus {
        return None;
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join("systemd-run");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for fixed in [
        "/run/current-system/sw/bin/systemd-run",
        "/usr/bin/systemd-run",
    ] {
        let p = Path::new(fixed);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    None
}

#[cfg(not(target_os = "macos"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum NotificationKey {
    Conversation(u64),
    Turn(u64),
}

#[cfg(not(target_os = "macos"))]
fn kill_active_pgid(slot: &std::sync::Mutex<Option<i32>>) {
    if let Ok(mut guard) = slot.lock()
        && let Some(pgid) = guard.take()
        && pgid > 1
        && pgid != unsafe { libc::getpgrp() }
    {
        // SAFETY: `process_group(0)` placed the child in its own process group
        // equal to its PID. Holding `guard` blocks `finish_cleanly` from
        // reaping the child until `kill` returns, preventing PID-reuse races.
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
}

#[cfg(not(target_os = "macos"))]
#[derive(Debug)]
struct NotifyWaiterChild {
    active_pgid: Arc<std::sync::Mutex<Option<i32>>>,
    child: Option<tokio::process::Child>,
}

#[cfg(not(target_os = "macos"))]
impl NotifyWaiterChild {
    fn new(child: tokio::process::Child) -> Self {
        let pgid = child
            .id()
            .and_then(|pid| i32::try_from(pid).ok())
            .filter(|&p| p > 1);
        Self {
            active_pgid: Arc::new(std::sync::Mutex::new(pgid)),
            child: Some(child),
        }
    }

    async fn finish_cleanly(mut self) -> Option<std::process::ExitStatus> {
        if let Ok(mut guard) = self.active_pgid.lock() {
            guard.take();
        }
        if let Some(mut child) = self.child.take() {
            child.wait().await.ok()
        } else {
            None
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl Drop for NotifyWaiterChild {
    fn drop(&mut self) {
        kill_active_pgid(&self.active_pgid);
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _ = child.wait().await;
                });
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
#[derive(Debug)]
struct NotifyWaiterHandle {
    abort_handle: AbortHandle,
    active_pgid: Arc<std::sync::Mutex<Option<i32>>>,
}

#[cfg(not(target_os = "macos"))]
impl NotifyWaiterHandle {
    fn cancel(self) {
        kill_active_pgid(&self.active_pgid);
        self.abort_handle.abort();
    }
}

#[cfg(not(target_os = "macos"))]
#[derive(Debug)]
struct NotificationSlot {
    notif_id: Option<u32>,
    waiter: Option<NotifyWaiterHandle>,
    generation: u64,
}

#[cfg(not(target_os = "macos"))]
#[derive(Debug, Default)]
struct NotificationSlotMap {
    slots: HashMap<NotificationKey, NotificationSlot>,
    order: VecDeque<NotificationKey>,
    next_generation: u64,
}

#[cfg(not(target_os = "macos"))]
impl NotificationSlotMap {
    fn take_for_replacement(&mut self, key: NotificationKey) -> Option<u32> {
        self.remove_and_cancel(key)
    }

    fn insert(
        &mut self,
        key: NotificationKey,
        notif_id: Option<u32>,
        waiter: Option<NotifyWaiterHandle>,
    ) -> u64 {
        if let Some(old) = self.slots.remove(&key) {
            if let Some(w) = old.waiter {
                w.cancel();
            }
            self.order.retain(|k| *k != key);
        }
        while self.slots.len() >= MAX_NOTIFICATION_SLOTS {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(evicted) = self.slots.remove(&oldest)
                && let Some(w) = evicted.waiter
            {
                w.cancel();
            }
        }
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        let generation = self.next_generation;
        self.slots.insert(
            key,
            NotificationSlot {
                notif_id,
                waiter,
                generation,
            },
        );
        self.order.push_back(key);
        generation
    }

    /// Attach a waiter handle strictly if `key` is still occupied by `expected_gen`.
    /// If another notification already replaced `key` with a newer generation,
    /// cancels the superseded waiter immediately; if the waiter already exited
    /// naturally and removed its own slot, leaves the map untouched.
    fn set_waiter_if_generation(
        &mut self,
        key: NotificationKey,
        expected_gen: u64,
        waiter: NotifyWaiterHandle,
    ) {
        match self.slots.get_mut(&key) {
            Some(slot) if slot.generation == expected_gen => {
                if let Some(old) = slot.waiter.replace(waiter) {
                    old.cancel();
                }
            }
            Some(_) => {
                waiter.cancel();
            }
            None => {}
        }
    }

    /// Remove a slot on natural waiter exit strictly if its generation still
    /// matches `expected_gen`, so a later notification does not send a stale
    /// `--replace-id` while never clobbering a newer replacement notification.
    fn remove_if_generation(&mut self, key: NotificationKey, expected_gen: u64) {
        if self
            .slots
            .get(&key)
            .is_some_and(|slot| slot.generation == expected_gen)
        {
            self.slots.remove(&key);
            self.order.retain(|k| *k != key);
        }
    }

    fn remove_and_cancel(&mut self, key: NotificationKey) -> Option<u32> {
        self.order.retain(|k| *k != key);
        let slot = self.slots.remove(&key)?;
        if let Some(w) = slot.waiter {
            w.cancel();
        }
        slot.notif_id.filter(|&id| id > 0)
    }
}

#[cfg(not(target_os = "macos"))]
struct NotificationSlotExitGuard {
    notifications: Arc<std::sync::Mutex<NotificationSlotMap>>,
    key: NotificationKey,
    generation: u64,
}

#[cfg(not(target_os = "macos"))]
impl Drop for NotificationSlotExitGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.notifications.lock() {
            map.remove_if_generation(self.key, self.generation);
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl Drop for NotificationSlotMap {
    fn drop(&mut self) {
        for (_, slot) in self.slots.drain() {
            if let Some(w) = slot.waiter {
                w.cancel();
            }
        }
        self.order.clear();
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn build_linux_notify_args(
    item: &NodePresentation,
    replaces: Option<u32>,
    with_open_action: bool,
) -> Vec<String> {
    let urgency = match item.urgency {
        crate::protocol::NodeUrgency::Low => "--urgency=low",
        crate::protocol::NodeUrgency::Normal => "--urgency=normal",
    };
    let (summary, body_opt) = resolve_notification_content(item);

    let mut args = vec![
        "--app-name=Hey Computer".to_string(),
        urgency.to_string(),
        "--hint=boolean:x-hey-computer:true".to_string(),
        "--print-id".to_string(),
    ];
    if let Some(id) = replaces.filter(|&id| id > 0) {
        args.push(format!("--replace-id={id}"));
    }
    if with_open_action {
        args.push("--action=default=Open".to_string());
    }
    args.push("--".to_string());
    args.push(summary);
    if let Some(body) = body_opt {
        args.push(present::escape_markup(&body));
    }
    args
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn build_linux_dismiss_args(notif_id: u32) -> Vec<String> {
    vec![
        "--app-name=Hey Computer".to_string(),
        format!("--replace-id={notif_id}"),
        "--urgency=low".to_string(),
        "--expire-time=1".to_string(),
        "--hint=boolean:x-hey-computer:true".to_string(),
        "--hint=boolean:transient:true".to_string(),
        "--".to_string(),
        String::new(),
        String::new(),
    ]
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn resolve_macos_native_viewer_cmd(
    configured_viewer: &[String],
    detected_viewer_bin: Option<PathBuf>,
) -> Option<Vec<String>> {
    if let Some(prog) = configured_viewer.first()
        && crate::distill::find_executable(Path::new(prog)).is_some()
    {
        return Some(configured_viewer.to_vec());
    }
    detected_viewer_bin.map(|p| vec![p.to_string_lossy().into_owned()])
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn build_macos_viewer_argv(
    cmd: &[String],
    turn_id: Option<u64>,
    md_file: Option<&Path>,
    focus_composer: bool,
) -> (String, Vec<String>) {
    let id_str = turn_id.map(|id| id.to_string()).unwrap_or_default();
    let file_str = md_file
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let had_id_placeholder = cmd.iter().any(|a| a.contains("{id}"));
    let had_file_placeholder = cmd.iter().any(|a| a.contains("{file}"));

    let program = cmd[0].replace("{file}", &file_str).replace("{id}", &id_str);
    let mut args = Vec::new();
    let tail = &cmd[1..];
    let mut i = 0;
    while i < tail.len() {
        let raw = &tail[i];
        if raw == "--turn-id"
            && tail.get(i + 1).is_some_and(|next| next.contains("{id}"))
            && id_str.is_empty()
        {
            i += 2;
            continue;
        }
        if (raw.contains("{file}") && file_str.is_empty())
            || (raw.contains("{id}") && id_str.is_empty())
        {
            i += 1;
            continue;
        }
        args.push(raw.replace("{file}", &file_str).replace("{id}", &id_str));
        i += 1;
    }

    if !had_id_placeholder && !id_str.is_empty() {
        args.push("--turn-id".to_string());
        args.push(id_str);
    }
    if focus_composer && !args.iter().any(|a| a == "--focus-composer") {
        args.push("--focus-composer".to_string());
    }
    if !had_file_placeholder && !file_str.is_empty() {
        args.push(file_str);
    }
    (program, args)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
async fn spawn_macos_viewer(
    cmd: &[String],
    turn_id: Option<u64>,
    markdown: &str,
    focus_composer: bool,
    runtime_dir_override: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    if cmd.is_empty() {
        return Err("empty macOS viewer command".to_string());
    }
    let has_file_placeholder = cmd.iter().any(|a| a.contains("{file}"));
    let written_file = if (turn_id.is_none() || has_file_placeholder) && !markdown.is_empty() {
        let rt_dir = match runtime_dir_override {
            Some(dir) => dir.to_path_buf(),
            None => crate::ipc::runtime_dir()
                .map_err(|e| format!("resolving runtime dir for viewer: {e:#}"))?,
        };
        Some(write_viewer_markdown_file(&rt_dir, markdown)?)
    } else {
        None
    };

    let (program, args) =
        build_macos_viewer_argv(cmd, turn_id, written_file.as_deref(), focus_composer);
    let mut child = Command::new(&program)
        .args(&args)
        .env_remove("HEY_COMPUTER_AGENT_TURN")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("viewer `{program}` failed to spawn: {e}"))?;

    match tokio::time::timeout(MACOS_VIEWER_VERIFY_GRACE, child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(written_file),
        Ok(Ok(status)) => Err(format!("viewer `{program}` exited with {status}")),
        Ok(Err(e)) => Err(format!("waiting for viewer `{program}`: {e}")),
        Err(_) => {
            // Still running cleanly after grace window: reap detached child in background.
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
            Ok(written_file)
        }
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[allow(clippy::too_many_arguments)]
async fn open_macos_viewer_with<F, Fut>(
    configured_viewer: &[String],
    detected_viewer_bin: Option<PathBuf>,
    dashboard_url: Option<&str>,
    turn_id: Option<u64>,
    markdown: &str,
    focus_composer: bool,
    runtime_dir_override: Option<&Path>,
    open_url_fn: F,
) -> Result<(), (NodeErrorCode, String)>
where
    F: FnOnce(Url) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    if let Some(cmd) = resolve_macos_native_viewer_cmd(configured_viewer, detected_viewer_bin) {
        return spawn_macos_viewer(
            &cmd,
            turn_id,
            markdown,
            focus_composer,
            runtime_dir_override,
        )
        .await
        .map(|_| ())
        .map_err(|msg| (NodeErrorCode::Failed, msg));
    }
    let url = build_macos_viewer_url(dashboard_url, turn_id)?;
    open_url_fn(url)
        .await
        .map_err(|msg| (NodeErrorCode::Failed, msg))
}

/// Default workstation platform implementation using standard desktop tools.
#[derive(Debug, Clone)]
pub struct SystemNodePlatform {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    speak_cmd: Vec<String>,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    speak_config: Option<SpeakConfig>,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    dashboard_url: Option<String>,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    present_viewer_cmd: Vec<String>,
    allow_present: bool,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    allow_tts: bool,
    #[cfg(not(target_os = "macos"))]
    allow_open_viewer: bool,
    #[cfg(not(target_os = "macos"))]
    notify_bin: PathBuf,
    #[cfg(not(target_os = "macos"))]
    viewer_bin_override: Option<PathBuf>,
    #[cfg(not(target_os = "macos"))]
    use_systemd_run: bool,
    #[cfg(not(target_os = "macos"))]
    notifications: Arc<std::sync::Mutex<NotificationSlotMap>>,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    tts_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Default for SystemNodePlatform {
    fn default() -> Self {
        Self::new(Vec::new(), None)
    }
}

impl SystemNodePlatform {
    /// Create a system node platform with optional TTS command vector and
    /// remote dashboard base URL (for macOS viewer deep-links).
    pub fn new(speak_cmd: Vec<String>, dashboard_url: Option<String>) -> Self {
        let dashboard_url = dashboard_url
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty());
        Self {
            speak_cmd,
            speak_config: None,
            dashboard_url,
            present_viewer_cmd: Vec::new(),
            allow_present: true,
            allow_tts: true,
            #[cfg(not(target_os = "macos"))]
            allow_open_viewer: true,
            #[cfg(not(target_os = "macos"))]
            notify_bin: PathBuf::from("notify-send"),
            #[cfg(not(target_os = "macos"))]
            viewer_bin_override: None,
            #[cfg(not(target_os = "macos"))]
            use_systemd_run: true,
            #[cfg(not(target_os = "macos"))]
            notifications: Arc::new(std::sync::Mutex::new(NotificationSlotMap::default())),
            tts_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// Create a system node platform from full [`Config`], preserving EN/DE
    /// TTS command selection, pronunciations from `[present.speak]`, viewer
    /// command from `[present].viewer`, and
    /// `node.capabilities.{present,tts,open_viewer}` defense-in-depth guards.
    pub fn from_config(config: &Config) -> Self {
        let speak_cmd = if !config.present.speak.command.is_empty() {
            config.present.speak.command.clone()
        } else if !config.present.speak.command_en.is_empty() {
            config.present.speak.command_en.clone()
        } else {
            config.present.speak.command_de.clone()
        };
        let dashboard_url = (!config.client.dashboard_url.trim().is_empty())
            .then(|| config.client.dashboard_url.trim().to_string());
        let mut plat = Self::new(speak_cmd, dashboard_url);
        plat.speak_config = Some(config.present.speak.clone());
        plat.present_viewer_cmd = config.present.viewer.clone();
        plat.allow_present = config.node.capabilities.present;
        plat.allow_tts = config.node.capabilities.tts;
        #[cfg(not(target_os = "macos"))]
        {
            plat.allow_open_viewer = config.node.capabilities.open_viewer;
        }
        plat
    }

    #[cfg(all(test, not(target_os = "macos")))]
    fn with_test_bins(mut self, notify_bin: PathBuf, viewer_bin: PathBuf) -> Self {
        self.notify_bin = notify_bin;
        self.viewer_bin_override = Some(viewer_bin);
        self.use_systemd_run = false;
        self
    }

    #[cfg(not(target_os = "macos"))]
    fn resolve_linux_viewer_bin(&self) -> PathBuf {
        if let Some(ref custom) = self.viewer_bin_override {
            return custom.clone();
        }
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("hey-computer-viewer")))
            .filter(|p| p.exists())
            .unwrap_or_else(|| PathBuf::from("hey-computer-viewer"))
    }

    #[cfg(not(target_os = "macos"))]
    fn resolve_speak_argv_for_body(&self, body: &str) -> (Vec<String>, BTreeMap<String, String>) {
        if let Some(ref sc) = self.speak_config {
            let sentences = present::prepare_document_for_speech(body);
            let lang = present::detect_document_lang(&sentences);
            let selected = present::select_tts_command(sc, lang);
            if !selected.is_empty() {
                return (selected.to_vec(), sc.pronunciations.clone());
            }
            return (self.speak_cmd.clone(), sc.pronunciations.clone());
        }
        (self.speak_cmd.clone(), BTreeMap::new())
    }
}

impl NodePlatform for SystemNodePlatform {
    fn collect_presence<'a>(
        &'a self,
        cfg: &'a NodeConfig,
        client_cfg: &'a ClientConfig,
    ) -> BoxFuture<'a, NodePresence> {
        Box::pin(presence::collect_presence(cfg, client_cfg))
    }

    fn gather_context<'a>(
        &'a self,
        include_browser: bool,
        cfg: &'a ContextConfig,
    ) -> BoxFuture<'a, Option<String>> {
        let mut effective = cfg.clone();
        if !include_browser {
            effective.browser = false;
        }
        Box::pin(async move { context::gather(&effective).await })
    }

    fn present<'a>(&'a self, item: NodePresentation) -> BoxFuture<'a, Result<(), String>> {
        if !self.allow_present {
            return Box::pin(async {
                Err("capability `present` is disabled on this host node".to_string())
            });
        }

        #[cfg(target_os = "macos")]
        {
            Box::pin(async move {
                let sock = viewer_control_socket_path().ok();
                present_macos_with_fallback(
                    &item,
                    sock.as_deref(),
                    VIEWER_CONTROL_TIMEOUT,
                    |args| async move {
                        let mut child = Command::new("/usr/bin/osascript")
                            .args(&args)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .kill_on_drop(true)
                            .spawn()
                            .map_err(|e| format!("osascript failed to spawn: {e}"))?;
                        let status = tokio::time::timeout(PLATFORM_CMD_TIMEOUT, child.wait())
                            .await
                            .map_err(|_| "osascript timed out after 5s".to_string())?
                            .map_err(|e| format!("osascript failed: {e}"))?;
                        if status.success() {
                            Ok(())
                        } else {
                            Err(format!("osascript exited with {status}"))
                        }
                    },
                )
                .await
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            let speak_task = if item.speak && self.allow_tts {
                let (argv, pronunciations) = self.resolve_speak_argv_for_body(&item.body);
                if !argv.is_empty() {
                    Some((argv, pronunciations, item.body.clone()))
                } else {
                    None
                }
            } else {
                None
            };
            let open_turn_id = item.turn_id.filter(|_| self.allow_open_viewer);
            let slot_key = item
                .conversation_id
                .map(NotificationKey::Conversation)
                .or_else(|| open_turn_id.map(NotificationKey::Turn));
            let notify_bin = self.notify_bin.clone();
            let viewer_bin = self.resolve_linux_viewer_bin();
            let use_systemd_run = self.use_systemd_run;
            let notifications = Arc::clone(&self.notifications);
            let tts_lock = Arc::clone(&self.tts_lock);

            Box::pin(async move {
                let replaces = slot_key.and_then(|key| {
                    let prev = notifications
                        .lock()
                        .ok()
                        .and_then(|mut map| map.take_for_replacement(key));
                    matches!(key, NotificationKey::Conversation(_))
                        .then_some(prev)
                        .flatten()
                });
                let args = build_linux_notify_args(&item, replaces, open_turn_id.is_some());

                if let Some(tid) = open_turn_id {
                    let mut child = Command::new(&notify_bin)
                        .args(&args)
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .process_group(0)
                        .kill_on_drop(true)
                        .spawn()
                        .map_err(|e| format!("notify-send failed to spawn: {e}"))?;
                    let stdout = child
                        .stdout
                        .take()
                        .ok_or_else(|| "notify-send stdout unavailable".to_string())?;
                    let waiter_child = NotifyWaiterChild::new(child);
                    let mut lines = BufReader::new(stdout).lines();

                    let first_line =
                        match tokio::time::timeout(PLATFORM_CMD_TIMEOUT, lines.next_line()).await {
                            Ok(Ok(line)) => line,
                            Ok(Err(e)) => {
                                return Err(format!("reading notify-send output failed: {e}"));
                            }
                            Err(_) => {
                                return Err("notify-send timed out after 5s".to_string());
                            }
                        };

                    match first_line {
                        None => {
                            let status = tokio::time::timeout(
                                PLATFORM_CMD_TIMEOUT,
                                waiter_child.finish_cleanly(),
                            )
                            .await
                            .map_err(|_| "notify-send timed out after 5s".to_string())?;
                            if let Some(st) = status
                                && !st.success()
                            {
                                return Err(format!("notify-send exited with {st}"));
                            }
                        }
                        Some(first) => {
                            let first_trimmed = first.trim();
                            let notif_id = first_trimmed.parse::<u32>().ok().filter(|&id| id > 0);
                            let preselected =
                                notif_id.is_none() && matches!(first_trimmed, "default" | "open");
                            let active_pgid = Arc::clone(&waiter_child.active_pgid);
                            let registered_slot = slot_key.and_then(|key| {
                                notifications
                                    .lock()
                                    .ok()
                                    .map(|mut map| (key, map.insert(key, notif_id, None)))
                            });
                            let exit_guard = registered_slot.map(|(key, generation)| {
                                NotificationSlotExitGuard {
                                    notifications: Arc::clone(&notifications),
                                    key,
                                    generation,
                                }
                            });

                            let handle = tokio::spawn(async move {
                                let _slot_exit_guard = exit_guard;
                                let clicked = if preselected {
                                    let _ = waiter_child.finish_cleanly().await;
                                    true
                                } else {
                                    let deadline =
                                        tokio::time::Instant::now() + ACTION_WAIT_TIMEOUT;
                                    let mut matched = false;
                                    loop {
                                        let next = tokio::select! {
                                            res = lines.next_line() => match res {
                                                Ok(Some(line)) => line,
                                                Ok(None) | Err(_) => break,
                                            },
                                            () = tokio::time::sleep_until(deadline) => {
                                                // Dropping waiter_child kills the hanging notify-send process group.
                                                return;
                                            }
                                        };
                                        let trimmed = next.trim();
                                        if trimmed == "default" || trimmed == "open" {
                                            matched = true;
                                            break;
                                        }
                                    }
                                    let _ = waiter_child.finish_cleanly().await;
                                    matched
                                };

                                if clicked {
                                    let sd_run = if use_systemd_run {
                                        find_systemd_run()
                                    } else {
                                        None
                                    };
                                    if let Err(e) = spawn_linux_viewer(
                                        &viewer_bin,
                                        Some(tid),
                                        "",
                                        false,
                                        None,
                                        sd_run.as_deref(),
                                    )
                                    .await
                                    {
                                        tracing::debug!(
                                            turn_id = tid,
                                            "opening viewer from notification click failed: {e}"
                                        );
                                    }
                                }
                            });

                            if let Some((key, generation)) = registered_slot
                                && let Ok(mut map) = notifications.lock()
                            {
                                map.set_waiter_if_generation(
                                    key,
                                    generation,
                                    NotifyWaiterHandle {
                                        abort_handle: handle.abort_handle(),
                                        active_pgid,
                                    },
                                );
                            }
                        }
                    }
                } else {
                    let mut child = Command::new(&notify_bin)
                        .args(&args)
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .process_group(0)
                        .kill_on_drop(true)
                        .spawn()
                        .map_err(|e| format!("notify-send failed to spawn: {e}"))?;
                    let stdout = child.stdout.take();
                    let waiter_child = NotifyWaiterChild::new(child);

                    let (first_line, status) = tokio::time::timeout(PLATFORM_CMD_TIMEOUT, async {
                        let line = match stdout {
                            Some(out) => {
                                BufReader::new(out).lines().next_line().await.ok().flatten()
                            }
                            None => None,
                        };
                        let st = waiter_child.finish_cleanly().await;
                        (line, st)
                    })
                    .await
                    .map_err(|_| "notify-send timed out after 5s".to_string())?;

                    match status {
                        Some(st) if st.success() => {}
                        Some(st) => return Err(format!("notify-send exited with {st}")),
                        None => return Err("notify-send wait failed".to_string()),
                    }
                    let notif_id = first_line
                        .as_deref()
                        .and_then(|l| l.trim().parse::<u32>().ok())
                        .filter(|&id| id > 0);
                    if let (Some(key), Some(id)) = (slot_key, notif_id)
                        && let Ok(mut map) = notifications.lock()
                    {
                        map.insert(key, Some(id), None);
                    }
                }

                if let Some((argv, pronunciations, spoken_body)) = speak_task {
                    tokio::spawn(async move {
                        let _guard = tts_lock.lock().await;
                        if let Err(e) = run_speak_command(
                            &argv,
                            &spoken_body,
                            &pronunciations,
                            SPEAK_CMD_TIMEOUT,
                        )
                        .await
                        {
                            tracing::debug!("host node async TTS failed: {e}");
                        }
                    });
                }
                Ok(())
            })
        }
    }

    fn dismiss_notification<'a>(
        &'a self,
        conversation_id: u64,
        turn_id: Option<u64>,
        _reason: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        #[cfg(target_os = "macos")]
        {
            Box::pin(async move {
                let sock = viewer_control_socket_path().ok();
                dismiss_macos_notification(
                    sock.as_deref(),
                    conversation_id,
                    turn_id,
                    VIEWER_CONTROL_TIMEOUT,
                )
                .await
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            let notify_bin = self.notify_bin.clone();
            let notifications = Arc::clone(&self.notifications);
            Box::pin(async move {
                let notif_id = notifications.lock().ok().and_then(|mut map| {
                    let conv_id =
                        map.remove_and_cancel(NotificationKey::Conversation(conversation_id));
                    let turn_nid =
                        turn_id.and_then(|tid| map.remove_and_cancel(NotificationKey::Turn(tid)));
                    conv_id.or(turn_nid)
                });
                let Some(id) = notif_id else {
                    return Ok(());
                };
                let args = build_linux_dismiss_args(id);
                let child = Command::new(&notify_bin)
                    .args(&args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .process_group(0)
                    .kill_on_drop(true)
                    .spawn()
                    .map_err(|e| format!("notify-send dismiss failed to spawn: {e}"))?;
                let waiter_child = NotifyWaiterChild::new(child);
                let status =
                    tokio::time::timeout(PLATFORM_CMD_TIMEOUT, waiter_child.finish_cleanly())
                        .await
                        .map_err(|_| "notify-send dismiss timed out after 5s".to_string())?;
                match status {
                    Some(st) if st.success() => Ok(()),
                    Some(st) => Err(format!("notify-send dismiss exited with {st}")),
                    None => Err("notify-send dismiss wait failed".to_string()),
                }
            })
        }
    }

    fn clipboard_copy<'a>(&'a self, text: String) -> BoxFuture<'a, Result<(), String>> {
        #[cfg(target_os = "macos")]
        {
            Box::pin(async move {
                let mut child = Command::new("/usr/bin/pbcopy")
                    .env("LANG", "en_US.UTF-8")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .spawn()
                    .map_err(|e| format!("pbcopy failed to spawn: {e}"))?;
                let run = async {
                    if let Some(mut stdin) = child.stdin.take() {
                        stdin
                            .write_all(text.as_bytes())
                            .await
                            .map_err(|e| format!("writing to pbcopy failed: {e}"))?;
                    }
                    child
                        .wait()
                        .await
                        .map_err(|e| format!("pbcopy wait failed: {e}"))
                };
                let status = tokio::time::timeout(PLATFORM_CMD_TIMEOUT, run)
                    .await
                    .map_err(|_| "pbcopy timed out after 5s".to_string())??;
                if status.success() {
                    Ok(())
                } else {
                    Err(format!("pbcopy exited with {status}"))
                }
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            Box::pin(async move {
                let mut child = Command::new("wl-copy")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .spawn()
                    .map_err(|e| format!("wl-copy failed to spawn: {e}"))?;
                let run = async {
                    if let Some(mut stdin) = child.stdin.take() {
                        stdin
                            .write_all(text.as_bytes())
                            .await
                            .map_err(|e| format!("writing to wl-copy failed: {e}"))?;
                    }
                    child
                        .wait()
                        .await
                        .map_err(|e| format!("wl-copy wait failed: {e}"))
                };
                let status = tokio::time::timeout(PLATFORM_CMD_TIMEOUT, run)
                    .await
                    .map_err(|_| "wl-copy timed out after 5s".to_string())??;
                if status.success() {
                    Ok(())
                } else {
                    Err(format!("wl-copy exited with {status}"))
                }
            })
        }
    }

    fn open_url<'a>(&'a self, url: Url) -> BoxFuture<'a, Result<(), String>> {
        #[cfg(target_os = "macos")]
        {
            Box::pin(async move {
                let mut child = Command::new("/usr/bin/open")
                    .arg(url.as_str())
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .spawn()
                    .map_err(|e| format!("open failed to spawn: {e}"))?;
                let status = tokio::time::timeout(PLATFORM_CMD_TIMEOUT, child.wait())
                    .await
                    .map_err(|_| "open timed out after 5s".to_string())?
                    .map_err(|e| format!("open failed: {e}"))?;
                if status.success() {
                    Ok(())
                } else {
                    Err(format!("open exited with {status}"))
                }
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            Box::pin(async move {
                Command::new("xdg-open")
                    .arg(url.as_str())
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| format!("xdg-open failed to spawn: {e}"))?;
                Ok(())
            })
        }
    }

    fn open_viewer<'a>(
        &'a self,
        turn_id: Option<u64>,
        markdown: String,
        focus_composer: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        #[cfg(target_os = "macos")]
        {
            Box::pin(async move {
                open_macos_viewer_with(
                    &self.present_viewer_cmd,
                    crate::distill::find_viewer_binary(),
                    self.dashboard_url.as_deref(),
                    turn_id,
                    &markdown,
                    focus_composer,
                    None,
                    |url| self.open_url(url),
                )
                .await
                .map_err(|(_, msg)| msg)
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            Box::pin(async move {
                let viewer_bin = self.resolve_linux_viewer_bin();
                let sd_run = if self.use_systemd_run {
                    find_systemd_run()
                } else {
                    None
                };
                spawn_linux_viewer(
                    &viewer_bin,
                    turn_id,
                    &markdown,
                    focus_composer,
                    None,
                    sd_run.as_deref(),
                )
                .await
                .map(|_| ())
            })
        }
    }

    fn open_viewer_rpc<'a>(
        &'a self,
        turn_id: Option<u64>,
        markdown: String,
        focus_composer: bool,
    ) -> BoxFuture<'a, NodeRpcResult> {
        #[cfg(target_os = "macos")]
        {
            Box::pin(async move {
                match open_macos_viewer_with(
                    &self.present_viewer_cmd,
                    crate::distill::find_viewer_binary(),
                    self.dashboard_url.as_deref(),
                    turn_id,
                    &markdown,
                    focus_composer,
                    None,
                    |url| self.open_url(url),
                )
                .await
                {
                    Ok(()) => NodeRpcResult::Ok,
                    Err((code, message)) => NodeRpcResult::Error { code, message },
                }
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            Box::pin(async move {
                ok_or_failed(self.open_viewer(turn_id, markdown, focus_composer).await)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_url_allows_only_http_and_https_without_control_chars() {
        assert!(validate_open_url("https://example.com/docs?q=1").is_ok());
        assert!(validate_open_url("http://localhost:8080/health").is_ok());

        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<script>",
            "ftp://example.com/file",
            "https://example.com/\nheader",
            "https:///missing-host",
            "not-a-url",
        ] {
            assert!(
                validate_open_url(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn macos_osascript_notification_passes_strings_via_argv_without_interpolation() {
        let evil_title = "Alert\" & (do shell script \"id\") & \"";
        let evil_body = "Line1\0Line2 \"quoted\" \\backslash\\";
        let args = build_macos_osascript_notification_args(evil_title, Some(evil_body));
        assert_eq!(
            &args[..7],
            &[
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                "--",
            ]
        );
        assert_eq!(args[7], evil_title);
        assert_eq!(args[8], "Line1Line2 \"quoted\" \\backslash\\");

        // Empty or whitespace-only title with body omits `with title` and passes 1 argv item.
        for empty_title in ["", "   \t "] {
            let titleless = build_macos_osascript_notification_args(empty_title, Some(evil_body));
            assert_eq!(
                titleless,
                vec![
                    "-e",
                    "on run argv",
                    "-e",
                    "display notification (item 1 of argv)",
                    "-e",
                    "end run",
                    "--",
                    "Line1Line2 \"quoted\" \\backslash\\",
                ]
            );
        }

        // Title-only completion (`body = None`) passes `[summary]` via 1 argv item.
        let short_only =
            build_macos_osascript_notification_args("Paused Spotify on workstation.", None);
        assert_eq!(
            short_only,
            vec![
                "-e",
                "on run argv",
                "-e",
                "display notification (item 1 of argv)",
                "-e",
                "end run",
                "--",
                "Paused Spotify on workstation.",
            ]
        );

        // Long completion (`body = Some("Click to open")`) passes `[summary, "Click to open"]`.
        let long_summary = "Finished deploying all staged services across the cluster...";
        let long_args =
            build_macos_osascript_notification_args(long_summary, Some("Click to open"));
        assert_eq!(
            long_args,
            vec![
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                "--",
                long_summary,
                "Click to open",
            ]
        );
    }

    #[test]
    fn format_completion_notification_handles_short_wiggle_long_and_markdown() {
        // 1. Short plain answer -> title-only, no body.
        assert_eq!(
            format_completion_notification("Paused Spotify on workstation."),
            ("Paused Spotify on workstation.".to_string(), None)
        );

        // 2. Markdown clutter is flattened, raw `<` / `&` stay unescaped, `#42` & `# C#` preserved.
        let md = "# Status Update ##\n\nAll **unit tests** & *checks* passed for `foo_bar` in #42 — see [docs](https://example.com/docs).\n```sh\necho <ok>\n```\n";
        assert_eq!(
            format_completion_notification(md),
            (
                "Status Update All unit tests & checks passed for foo_bar in #42 — see docs. echo <ok>"
                    .to_string(),
                None
            )
        );
        assert_eq!(
            format_completion_notification("# C#\nReady."),
            ("C# Ready.".to_string(), None)
        );

        // 3. Wiggle room: 135-char and 150-char answers where cutting at 120 would chop 3-4 words
        // stay intact as title-only (NOT cut off).
        let borderline_135 = "Completed the background cache refresh across all primary storage nodes and verified checksum consistency for every active partition now.";
        assert!((130..=145).contains(&borderline_135.chars().count()));
        assert_eq!(
            format_completion_notification(borderline_135),
            (borderline_135.to_string(), None)
        );

        let borderline_150 = "Finished syncing the project repositories, rebuilt the local search index from scratch, and verified that all scheduled jobs remain healthy and ready.";
        assert!((145..=160).contains(&borderline_150.chars().count()));
        assert_eq!(
            format_completion_notification(borderline_150),
            (borderline_150.to_string(), None)
        );

        // 4. Wiggle room: > 160 chars total, but cutting at 120 omits fewer than 5 words (< MIN_OMITTED_WORDS).
        let four_long_trailing_words = format!(
            "{} configuration synchronization verification observability",
            "word ".repeat(23).trim()
        );
        assert!(four_long_trailing_words.chars().count() > 160);
        assert_eq!(
            format_completion_notification(&four_long_trailing_words),
            (four_long_trailing_words, None)
        );

        // 5. Wiggle room: 161 chars with exact 120-char prefix and 40-char remaining tail
        // (`omitted_chars == 40 <= COMPLETION_TITLE_WIGGLE_CHARS`).
        let exact_wiggle = format!(
            "{} a1 b2 c3 d4 e5 f6 g7 h8 i9 j0 k1 l2 m345",
            "a".repeat(120)
        );
        assert_eq!(exact_wiggle.chars().count(), 161);
        assert_eq!(
            format_completion_notification(&exact_wiggle),
            (exact_wiggle, None)
        );

        // 6. Long answer (> 250 chars, 40+ words) with punctuation right at the cut boundary
        // -> clean word-boundary prefix without trailing `....` or `,...`, plus `Click to open`.
        let long_answer = "The overnight backup pipeline finished processing every database snapshot across the primary cluster, and every integrity check succeeded cleanly. \
After verifying the manifest hashes against the archive store, the cleanup job pruned fourteen expired daily snapshots to reclaim forty gigabytes of disk space while preserving all weekly and monthly retention points for audit compliance.";
        assert!(long_answer.chars().count() > 250);
        assert!(long_answer.split_whitespace().count() >= 40);
        let (summary, body) = format_completion_notification(long_answer);
        assert_eq!(body.as_deref(), Some("Click to open"));
        assert!(summary.ends_with("..."), "got summary: {summary:?}");
        assert!(
            !summary.ends_with("....")
                && !summary.ends_with(",...")
                && !summary.ends_with(";...")
                && !summary.ends_with(":..."),
            "trailing punctuation must be trimmed before ellipsis: {summary:?}"
        );
        let stem = summary.strip_suffix("...").unwrap();
        assert!(stem.chars().count() <= COMPLETION_TITLE_TARGET_CHARS);
        assert!(
            long_answer.starts_with(stem),
            "summary stem must be a clean prefix of normalized text: {stem:?}"
        );

        // Explicit punctuation trim check right at 120 chars.
        let punct_at_cut = format!(
            "{} trailing, {}",
            "alpha ".repeat(18).trim(),
            "more words follow here to push well past the wiggle room threshold easily today"
        );
        let (punct_summary, punct_body) = format_completion_notification(&punct_at_cut);
        assert_eq!(punct_body.as_deref(), Some("Click to open"));
        assert!(
            punct_summary.ends_with("trailing..."),
            "got {punct_summary:?}"
        );

        // 7. Single giant multi-byte UTF-8 first word (> 160 chars) truncates on char boundary.
        let giant_utf8 = format!("{}…", "ä".repeat(175));
        let (utf8_summary, utf8_body) = format_completion_notification(&giant_utf8);
        assert_eq!(utf8_body.as_deref(), Some("Click to open"));
        assert!(utf8_summary.ends_with("..."));
        assert_eq!(utf8_summary.chars().count(), COMPLETION_TITLE_TARGET_CHARS);
    }

    #[test]
    fn macos_viewer_url_builds_thread_link_or_returns_unsupported() {
        let ok = build_macos_viewer_url(Some("https://hc.example.com/"), Some(42)).unwrap();
        assert_eq!(ok.as_str(), "https://hc.example.com/#/threads/42");

        let ok_loopback = build_macos_viewer_url(Some("http://127.0.0.1:8444"), Some(7)).unwrap();
        assert_eq!(ok_loopback.as_str(), "http://127.0.0.1:8444/#/threads/7");

        // Missing turn_id -> UnsupportedCapability
        let err_no_id = build_macos_viewer_url(Some("https://hc.example.com"), None).unwrap_err();
        assert_eq!(err_no_id.0, NodeErrorCode::UnsupportedCapability);

        // Missing dashboard_url -> UnsupportedCapability
        let err_no_url = build_macos_viewer_url(None, Some(42)).unwrap_err();
        assert_eq!(err_no_url.0, NodeErrorCode::UnsupportedCapability);

        // Disallowed scheme -> UnsupportedCapability
        let err_scheme = build_macos_viewer_url(Some("javascript:alert(1)"), Some(42)).unwrap_err();
        assert_eq!(err_scheme.0, NodeErrorCode::UnsupportedCapability);
    }

    #[tokio::test]
    async fn run_speak_command_pipes_sanitized_text_and_substitutes_lang() {
        let dir = std::env::temp_dir().join(format!("hc-node-speak-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out_file = dir.join("spoken.txt");
        let lang_file = dir.join("lang.txt");

        let argv = vec![
            "sh".to_string(),
            "-c".to_string(),
            format!(
                "printf '%s' \"$1\" > \"{}\"; cat > \"{}\"",
                lang_file.display(),
                out_file.display()
            ),
            "speak-test".to_string(),
            "{lang}".to_string(),
        ];
        let mut pron = BTreeMap::new();
        pron.insert("NixOS".to_string(), "Nicks Oh Ess".to_string());
        run_speak_command(
            &argv,
            "Hello **NixOS** `world` — check [docs](https://example.com).",
            &pron,
            Duration::from_secs(5),
        )
        .await
        .unwrap();

        assert_eq!(std::fs::read_to_string(&lang_file).unwrap(), "en");
        let spoken = std::fs::read_to_string(&out_file).unwrap();
        assert!(spoken.contains("Nicks Oh Ess"), "got: {spoken:?}");
        assert!(!spoken.contains("**"), "markdown markers must be stripped");
        assert!(!spoken.contains("https://"), "raw URL must not be spoken");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn run_speak_command_timeout_kills_process_group_grandchild() {
        let dir = std::env::temp_dir().join(format!(
            "hc-node-speak-timeout-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("grandchild.pid");

        let argv = vec![
            "sh".to_string(),
            "-c".to_string(),
            format!(
                "cat > /dev/null; sleep 30 & echo $! > \"{}\"; wait",
                pid_file.display()
            ),
        ];
        let err = run_speak_command(
            &argv,
            "Testing speak timeout process group kill.",
            &BTreeMap::new(),
            Duration::from_millis(400),
        )
        .await
        .unwrap_err();
        assert!(err.contains("timed out"), "unexpected error: {err}");

        let grandchild_pid: i32 = std::fs::read_to_string(&pid_file)
            .expect("grandchild pid should be written")
            .trim()
            .parse()
            .expect("valid pid");
        assert!(grandchild_pid > 1);

        let mut dead = false;
        for _ in 0..50 {
            let rc = unsafe { libc::kill(grandchild_pid, 0) };
            if rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                dead = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if !dead {
            unsafe {
                libc::kill(grandchild_pid, libc::SIGKILL);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            dead,
            "speak grandchild pid {grandchild_pid} survived process-group timeout kill"
        );
    }

    #[derive(Default)]
    struct RecordingPlatform {
        presented: std::sync::Mutex<Vec<NodePresentation>>,
    }

    impl NodePlatform for RecordingPlatform {
        fn collect_presence<'a>(
            &'a self,
            _cfg: &'a NodeConfig,
            _client_cfg: &'a ClientConfig,
        ) -> BoxFuture<'a, NodePresence> {
            Box::pin(async { NodePresence::default() })
        }

        fn gather_context<'a>(
            &'a self,
            _include_browser: bool,
            _cfg: &'a ContextConfig,
        ) -> BoxFuture<'a, Option<String>> {
            Box::pin(async { None })
        }

        fn present<'a>(&'a self, item: NodePresentation) -> BoxFuture<'a, Result<(), String>> {
            self.presented.lock().unwrap().push(item);
            Box::pin(async { Ok(()) })
        }

        fn dismiss_notification<'a>(
            &'a self,
            _conversation_id: u64,
            _turn_id: Option<u64>,
            _reason: String,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn clipboard_copy<'a>(&'a self, _text: String) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn open_url<'a>(&'a self, _url: Url) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn open_viewer<'a>(
            &'a self,
            _turn_id: Option<u64>,
            _markdown: String,
            _focus_composer: bool,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn sample_spoken_item() -> NodePresentation {
        NodePresentation {
            title: "Done".to_string(),
            body: "All checks passed & ready <ok>.".to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(1),
            turn_id: Some(2),
            kind: crate::protocol::NodePresentationKind::Completion,
            speak: true,
        }
    }

    #[tokio::test]
    async fn capabilities_enforce_tts_and_present_on_both_rpc_and_push_paths() {
        let policy = Policy::new(&[]);

        // 1. tts = false suppresses item.speak on NodeRpc::Present AND PushEvent::Present.
        let mut cfg_no_tts = Config::default();
        cfg_no_tts.node.capabilities.present = true;
        cfg_no_tts.node.capabilities.tts = false;

        let rec = RecordingPlatform::default();
        let rpc_res = dispatch_node_rpc(
            &rec,
            NodeRpc::Present {
                item: sample_spoken_item(),
            },
            &cfg_no_tts,
            &policy,
            "dev-1",
        )
        .await;
        assert!(matches!(rpc_res, NodeRpcResult::Ok));

        rec.on_push_event(
            PushEvent::Present {
                event_id: "ev-no-tts".to_string(),
                conversation_id: Some(1),
                turn_id: Some(2),
                item: sample_spoken_item(),
            },
            &cfg_no_tts.node.capabilities,
        )
        .await;

        let seen = rec.presented.lock().unwrap().clone();
        assert_eq!(seen.len(), 2);
        assert!(
            !seen[0].speak,
            "tts = false must mask speak on NodeRpc::Present"
        );
        assert!(
            !seen[1].speak,
            "tts = false must mask speak on PushEvent::Present"
        );

        // 2. present = false suppresses PushEvent::Present and rejects NodeRpc::Present.
        let mut cfg_no_present = Config::default();
        cfg_no_present.node.capabilities.present = false;
        cfg_no_present.node.capabilities.tts = true;

        let rec2 = RecordingPlatform::default();
        let rpc_denied = dispatch_node_rpc(
            &rec2,
            NodeRpc::Present {
                item: sample_spoken_item(),
            },
            &cfg_no_present,
            &policy,
            "dev-1",
        )
        .await;
        assert!(matches!(
            rpc_denied,
            NodeRpcResult::Error {
                code: NodeErrorCode::UnsupportedCapability,
                ..
            }
        ));

        rec2.on_push_event(
            PushEvent::Present {
                event_id: "ev-no-present".to_string(),
                conversation_id: Some(1),
                turn_id: Some(2),
                item: sample_spoken_item(),
            },
            &cfg_no_present.node.capabilities,
        )
        .await;
        assert!(
            rec2.presented.lock().unwrap().is_empty(),
            "present = false must suppress PushEvent::Present"
        );

        // 3. Defense-in-depth inside SystemNodePlatform::present().
        let sys_no_present = SystemNodePlatform::from_config(&cfg_no_present);
        let err = sys_no_present
            .present(sample_spoken_item())
            .await
            .unwrap_err();
        assert!(err.contains("disabled"), "got: {err}");

        let sys_no_tts = SystemNodePlatform::from_config(&cfg_no_tts);
        assert!(sys_no_tts.allow_present);
        assert!(!sys_no_tts.allow_tts);

        // 4. tts = true preserves item.speak on both paths.
        let cfg_all = Config::default();
        let rec3 = RecordingPlatform::default();
        assert!(matches!(
            dispatch_node_rpc(
                &rec3,
                NodeRpc::Present {
                    item: sample_spoken_item(),
                },
                &cfg_all,
                &policy,
                "dev-1",
            )
            .await,
            NodeRpcResult::Ok
        ));
        rec3.on_push_event(
            PushEvent::Present {
                event_id: "ev-all".to_string(),
                conversation_id: Some(1),
                turn_id: Some(2),
                item: sample_spoken_item(),
            },
            &cfg_all.node.capabilities,
        )
        .await;
        let seen3 = rec3.presented.lock().unwrap().clone();
        assert_eq!(seen3.len(), 2);
        assert!(seen3[0].speak);
        assert!(seen3[1].speak);
    }

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn linux_open_viewer_handles_large_markdown_without_pipe_deadlock() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "hc-node-viewer-test-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let rt_dir = dir.join("runtime");
        std::fs::create_dir_all(&rt_dir).unwrap();
        std::fs::set_permissions(&rt_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        let args_log = dir.join("viewer-args.txt");
        let mock_viewer = dir.join("mock-viewer");
        // Deliberately NEVER reads stdin — would deadlock if stdin were piped > 64 KiB.
        std::fs::write(
            &mock_viewer,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
                args_log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        // > 128 KiB payload (well above Linux 64 KiB pipe buffer).
        let big_markdown = "# Large Report\n\n".to_string() + &"0123456789abcdef\n".repeat(12_000);
        assert!(big_markdown.len() > 128 * 1024);

        let written = tokio::time::timeout(
            Duration::from_secs(5),
            spawn_linux_viewer(&mock_viewer, None, &big_markdown, true, Some(&rt_dir), None),
        )
        .await
        .expect("open_viewer must not deadlock on > 128 KiB markdown")
        .expect("spawn_linux_viewer should succeed")
        .expect("turn_id=None with non-empty markdown must write a markdown file");

        assert_eq!(written.parent(), Some(rt_dir.as_path()));
        let meta = std::fs::symlink_metadata(&written).unwrap();
        assert!(meta.file_type().is_file());
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(&written).unwrap(), big_markdown);

        // Wait briefly for mock viewer to flush its argv log.
        let mut recorded = String::new();
        for _ in 0..50 {
            if let Ok(s) = std::fs::read_to_string(&args_log)
                && !s.is_empty()
            {
                recorded = s;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let lines: Vec<&str> = recorded.lines().collect();
        assert_eq!(lines, vec!["--focus-composer", written.to_str().unwrap()]);

        // With turn_id present, no temp markdown file is created.
        let no_file = spawn_linux_viewer(
            &mock_viewer,
            Some(99),
            &big_markdown,
            false,
            Some(&rt_dir),
            None,
        )
        .await
        .unwrap();
        assert!(no_file.is_none());

        // Symlinked runtime directory is rejected cleanly.
        let link_dir = dir.join("symlink-rt");
        std::os::unix::fs::symlink(&rt_dir, &link_dir).unwrap();
        assert!(write_viewer_markdown_file(&link_dir, "hello").is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn linux_present_short_completion_passes_title_only_raw_summary_and_click_opens_viewer() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "hc-node-notify-click-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let notify_args_log = dir.join("notify-args.txt");
        let viewer_args_log = dir.join("viewer-args.txt");
        let mock_notify = dir.join("mock-notify-send");
        let mock_viewer = dir.join("mock-viewer");

        // Record each argv entry as `ARG:<value>` so positional arg count is unambiguous.
        // Emit notification ID `42` immediately, pause briefly, then emit click action `default`.
        std::fs::write(
            &mock_notify,
            format!(
                r#"#!/bin/sh
: > "{}"
for a in "$@"; do
    printf 'ARG:%s\n' "$a" >> "{}"
done
printf '42\n'
sleep 0.15
printf 'default\n'
"#,
                notify_args_log.display(),
                notify_args_log.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_notify, std::fs::Permissions::from_mode(0o700)).unwrap();

        std::fs::write(
            &mock_viewer,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
                viewer_args_log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        let platform = SystemNodePlatform::default().with_test_bins(mock_notify, mock_viewer);
        let item = NodePresentation {
            title: String::new(),
            body: "Check <b> & done".to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(9),
            turn_id: Some(77),
            kind: crate::protocol::NodePresentationKind::Completion,
            speak: false,
        };

        let started = std::time::Instant::now();
        platform.present(item).await.unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "present() must return promptly after reading notif_id without blocking on click"
        );

        let recorded_notify = std::fs::read_to_string(&notify_args_log).unwrap();
        let argv_lines: Vec<&str> = recorded_notify.lines().collect();
        // Short completion passes ONLY 1 positional arg after `--`, with raw unescaped summary.
        assert_eq!(
            argv_lines,
            vec![
                "ARG:--app-name=Hey Computer",
                "ARG:--urgency=normal",
                "ARG:--hint=boolean:x-hey-computer:true",
                "ARG:--print-id",
                "ARG:--action=default=Open",
                "ARG:--",
                "ARG:Check <b> & done",
            ]
        );
        assert!(
            !recorded_notify.contains("Answer ready"),
            "titleless completion must never include Answer ready"
        );

        // Clicking (`default`) asynchronously launches viewer with `--turn-id 77`.
        let mut recorded_viewer = String::new();
        for _ in 0..80 {
            if let Ok(s) = std::fs::read_to_string(&viewer_args_log)
                && !s.is_empty()
            {
                recorded_viewer = s;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let viewer_lines: Vec<&str> = recorded_viewer.lines().collect();
        assert_eq!(viewer_lines, vec!["--turn-id", "77"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_private_socket_dir(tag: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let name = format!("hc-{tag}-{:08x}", rand::random::<u32>());
        let tmp = std::env::temp_dir();
        let dir = if tmp.as_os_str().len() + name.len() + 24 > 96 {
            let short = PathBuf::from("/tmp").join(&name);
            if std::fs::create_dir_all(&short).is_ok() {
                short
            } else {
                let fallback = tmp.join(&name);
                let _ = std::fs::remove_dir_all(&fallback);
                std::fs::create_dir_all(&fallback).unwrap();
                fallback
            }
        } else {
            let candidate = tmp.join(&name);
            let _ = std::fs::remove_dir_all(&candidate);
            std::fs::create_dir_all(&candidate).unwrap();
            candidate
        };
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    fn bind_private_unix_listener(path: &Path) -> tokio::net::UnixListener {
        use std::os::unix::fs::PermissionsExt;
        let listener = tokio::net::UnixListener::bind(path).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        listener
    }

    #[tokio::test]
    async fn viewer_control_socket_present_handoff_skips_osascript_and_validates_payload() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::io::BufReader;

        let dir = temp_private_socket_dir("vc-ok");
        let sock = dir.join("viewer.sock");
        let listener = bind_private_unix_listener(&sock);

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let mut reader = BufReader::new(read);
            let crate::lines::Line::Text(line) =
                crate::lines::read(&mut reader, 64 * 1024).await.unwrap()
            else {
                panic!("expected NDJSON line");
            };
            let val: serde_json::Value = serde_json::from_str(&line).unwrap();
            write.write_all(b"{\"ok\":true}\n").await.unwrap();
            write.flush().await.unwrap();
            val
        });

        let item = NodePresentation {
            title: "Build Complete".to_string(),
            body: "All checks passed.".to_string(),
            urgency: crate::protocol::NodeUrgency::Low,
            conversation_id: Some(11),
            turn_id: None,
            kind: crate::protocol::NodePresentationKind::Completion,
            speak: false,
        };
        let fallback_called = Arc::new(AtomicBool::new(false));
        let fb_flag = Arc::clone(&fallback_called);

        present_macos_with_fallback(&item, Some(&sock), VIEWER_CONTROL_TIMEOUT, move |_args| {
            fb_flag.store(true, Ordering::SeqCst);
            async { Ok(()) }
        })
        .await
        .expect("viewer.sock handoff should succeed");

        assert!(
            !fallback_called.load(Ordering::SeqCst),
            "osascript fallback must not run when viewer.sock accepts notification"
        );
        let received = server.await.unwrap();
        assert_eq!(received["type"], "present_notification");
        assert_eq!(received["title"], "Build Complete");
        assert_eq!(received["body"], "All checks passed.");
        assert_eq!(received["urgency"], "low");
        assert_eq!(received["kind"], "completion");
        assert_eq!(received["conversation_id"], 11);
        assert!(
            received
                .get("turn_id")
                .is_some_and(serde_json::Value::is_null),
            "turn_id should serialize explicitly as null: {received}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn viewer_control_socket_present_falls_back_on_missing_timeout_rejection_and_symlink() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::BufReader;
        use tokio::net::UnixListener;

        let dir = temp_private_socket_dir("vc-fb");
        let item = sample_spoken_item();
        let fallback_runs = Arc::new(AtomicUsize::new(0));

        // 1. Missing socket -> falls back cleanly to osascript argv.
        let missing = dir.join("missing.sock");
        let runs = Arc::clone(&fallback_runs);
        present_macos_with_fallback(
            &item,
            Some(&missing),
            Duration::from_millis(200),
            move |args| {
                runs.fetch_add(1, Ordering::SeqCst);
                async move {
                    assert_eq!(args[7], "Done");
                    Ok(())
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(fallback_runs.load(Ordering::SeqCst), 1);

        // 2. Rejected (`{"ok":false,"error":"..."}`) -> falls back cleanly.
        let reject_sock = dir.join("reject.sock");
        let reject_listener = bind_private_unix_listener(&reject_sock);
        let reject_server = tokio::spawn(async move {
            let (stream, _) = reject_listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let mut reader = BufReader::new(read);
            let _ = crate::lines::read(&mut reader, 64 * 1024).await;
            write
                .write_all(b"{\"ok\":false,\"error\":\"notifications paused\"}\n")
                .await
                .unwrap();
            write.flush().await.unwrap();
        });
        let runs = Arc::clone(&fallback_runs);
        present_macos_with_fallback(
            &item,
            Some(&reject_sock),
            Duration::from_millis(500),
            move |_args| {
                runs.fetch_add(1, Ordering::SeqCst);
                async { Ok(()) }
            },
        )
        .await
        .unwrap();
        reject_server.await.unwrap();
        assert_eq!(fallback_runs.load(Ordering::SeqCst), 2);

        // 3. Hung viewer socket -> times out cleanly and falls back.
        let hang_sock = dir.join("hang.sock");
        let hang_listener = bind_private_unix_listener(&hang_sock);
        let hang_server = tokio::spawn(async move {
            let (_stream, _) = hang_listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        let started = std::time::Instant::now();
        let runs = Arc::clone(&fallback_runs);
        present_macos_with_fallback(
            &item,
            Some(&hang_sock),
            Duration::from_millis(120),
            move |_args| {
                runs.fetch_add(1, Ordering::SeqCst);
                async { Ok(()) }
            },
        )
        .await
        .unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "hung viewer.sock must fail fast within timeout"
        );
        assert_eq!(fallback_runs.load(Ordering::SeqCst), 3);
        hang_server.abort();

        // 4. Symlinked socket path -> rejected before connecting, falls back cleanly.
        let real_sock = dir.join("real.sock");
        let _real_listener = bind_private_unix_listener(&real_sock);
        let link_sock = dir.join("link.sock");
        std::os::unix::fs::symlink(&real_sock, &link_sock).unwrap();
        let runs = Arc::clone(&fallback_runs);
        present_macos_with_fallback(
            &item,
            Some(&link_sock),
            Duration::from_millis(200),
            move |_args| {
                runs.fetch_add(1, Ordering::SeqCst);
                async { Ok(()) }
            },
        )
        .await
        .unwrap();
        assert_eq!(fallback_runs.load(Ordering::SeqCst), 4);

        // 5. Non-0700 parent dir -> rejected before connecting, falls back cleanly.
        let unsafe_dir = dir.join("unsafe");
        std::fs::create_dir_all(&unsafe_dir).unwrap();
        std::fs::set_permissions(&unsafe_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let unsafe_sock = unsafe_dir.join("viewer.sock");
        let _unsafe_listener = bind_private_unix_listener(&unsafe_sock);
        let runs = Arc::clone(&fallback_runs);
        present_macos_with_fallback(
            &item,
            Some(&unsafe_sock),
            Duration::from_millis(200),
            move |_args| {
                runs.fetch_add(1, Ordering::SeqCst);
                async { Ok(()) }
            },
        )
        .await
        .unwrap();
        assert_eq!(fallback_runs.load(Ordering::SeqCst), 5);

        // 6. Group/world-accessible socket mode (non-0600) inside 0700 dir -> rejected before connecting.
        let loose_sock = dir.join("loose.sock");
        let _loose_listener = UnixListener::bind(&loose_sock).unwrap();
        std::fs::set_permissions(&loose_sock, std::fs::Permissions::from_mode(0o644)).unwrap();
        let runs = Arc::clone(&fallback_runs);
        present_macos_with_fallback(
            &item,
            Some(&loose_sock),
            Duration::from_millis(200),
            move |_args| {
                runs.fetch_add(1, Ordering::SeqCst);
                async { Ok(()) }
            },
        )
        .await
        .unwrap();
        assert_eq!(fallback_runs.load(Ordering::SeqCst), 6);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn linux_present_long_completion_clicks_to_open_and_speaks_full_unsummarized_body() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "hc-node-notify-long-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let notify_args_log = dir.join("notify-args.txt");
        let viewer_args_log = dir.join("viewer-args.txt");
        let spoken_log = dir.join("spoken.txt");
        let mock_notify = dir.join("mock-notify-send");
        let mock_viewer = dir.join("mock-viewer");

        std::fs::write(
            &mock_notify,
            format!(
                r#"#!/bin/sh
: > "{}"
for a in "$@"; do
    printf 'ARG:%s\n' "$a" >> "{}"
done
printf '88\n'
sleep 0.15
printf 'default\n'
"#,
                notify_args_log.display(),
                notify_args_log.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_notify, std::fs::Permissions::from_mode(0o700)).unwrap();

        std::fs::write(
            &mock_viewer,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
                viewer_args_log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        let speak_cmd = vec![
            "sh".to_string(),
            "-c".to_string(),
            format!("cat > \"{}\"", spoken_log.display()),
        ];
        let platform =
            SystemNodePlatform::new(speak_cmd, None).with_test_bins(mock_notify, mock_viewer);

        let full_body = "Finished auditing every workspace dependency and rebuilding the release artifacts across all target profiles. \
All unit tests, integration tests, and static lint checks succeeded without regressions, and the final deployment manifest is ready for review. \
Trailing verification sentinel phrase omega ninety nine confirmed.";
        assert!(full_body.chars().count() > 250);
        assert!(full_body.split_whitespace().count() >= 40);

        let item = NodePresentation {
            title: String::new(),
            body: full_body.to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(12),
            turn_id: Some(404),
            kind: crate::protocol::NodePresentationKind::Completion,
            speak: true,
        };

        platform.present(item).await.unwrap();

        let recorded_notify = std::fs::read_to_string(&notify_args_log).unwrap();
        let argv_lines: Vec<&str> = recorded_notify.lines().collect();
        let (expected_summary, expected_body) = format_completion_notification(full_body);
        assert_eq!(expected_body.as_deref(), Some("Click to open"));
        assert_eq!(
            argv_lines,
            vec![
                "ARG:--app-name=Hey Computer".to_string(),
                "ARG:--urgency=normal".to_string(),
                "ARG:--hint=boolean:x-hey-computer:true".to_string(),
                "ARG:--print-id".to_string(),
                "ARG:--action=default=Open".to_string(),
                "ARG:--".to_string(),
                format!("ARG:{expected_summary}"),
                "ARG:Click to open".to_string(),
            ]
        );
        assert!(!expected_summary.contains("omega ninety nine"));

        // Clicking `default` still launches viewer with `--turn-id 404`.
        let mut recorded_viewer = String::new();
        for _ in 0..80 {
            if let Ok(s) = std::fs::read_to_string(&viewer_args_log)
                && !s.is_empty()
            {
                recorded_viewer = s;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(
            recorded_viewer.lines().collect::<Vec<_>>(),
            vec!["--turn-id", "404"]
        );

        // Local TTS must still receive the FULL unsummarized `item.body`.
        let mut recorded_spoken = String::new();
        for _ in 0..80 {
            if let Ok(s) = std::fs::read_to_string(&spoken_log)
                && s.contains("omega ninety nine")
            {
                recorded_spoken = s;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            recorded_spoken.contains("Finished auditing every workspace dependency"),
            "expected opening prose in TTS output, got: {recorded_spoken:?}"
        );
        assert!(
            recorded_spoken
                .contains("Trailing verification sentinel phrase omega ninety nine confirmed"),
            "expected trailing unsummarized prose in TTS output, got: {recorded_spoken:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn linux_notify_args_preserve_non_completion_and_explicit_titles() {
        // Short completion -> 1 positional arg after `--`.
        let short_completion = NodePresentation {
            title: String::new(),
            body: "Paused Spotify on workstation.".to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(1),
            turn_id: Some(2),
            kind: crate::protocol::NodePresentationKind::Completion,
            speak: false,
        };
        let short_args = build_linux_notify_args(&short_completion, None, true);
        let dash = short_args.iter().position(|a| a == "--").unwrap();
        assert_eq!(&short_args[dash + 1..], &["Paused Spotify on workstation."]);

        // Question keeps its explicit title and Pango-escaped body unchanged.
        let question = NodePresentation {
            title: "Question".to_string(),
            body: "Deploy <staging> & notify?".to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(3),
            turn_id: Some(4),
            kind: crate::protocol::NodePresentationKind::Question,
            speak: false,
        };
        let q_args = build_linux_notify_args(&question, None, true);
        let q_dash = q_args.iter().position(|a| a == "--").unwrap();
        assert_eq!(
            &q_args[q_dash + 1..],
            &["Question", "Deploy &lt;staging&gt; &amp; notify?"]
        );

        // Explicit-title Notification keeps its title and Pango-escaped body unchanged.
        let notif = NodePresentation {
            title: "Build alert".to_string(),
            body: "2 checks <failed> & need review".to_string(),
            urgency: crate::protocol::NodeUrgency::Low,
            conversation_id: Some(5),
            turn_id: None,
            kind: crate::protocol::NodePresentationKind::Notification,
            speak: false,
        };
        let n_args = build_linux_notify_args(&notif, Some(19), false);
        assert!(n_args.iter().any(|a| a == "--replace-id=19"));
        assert!(!n_args.iter().any(|a| a.starts_with("--action=")));
        let n_dash = n_args.iter().position(|a| a == "--").unwrap();
        assert_eq!(
            &n_args[n_dash + 1..],
            &["Build alert", "2 checks &lt;failed&gt; &amp; need review"]
        );

        // Explicit-title Completion is NOT reformatted as titleless completion.
        let titled_completion = NodePresentation {
            title: "Daily Digest".to_string(),
            body: "All tasks completed.".to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(6),
            turn_id: Some(7),
            kind: crate::protocol::NodePresentationKind::Completion,
            speak: false,
        };
        let tc_args = build_linux_notify_args(&titled_completion, None, true);
        let tc_dash = tc_args.iter().position(|a| a == "--").unwrap();
        assert_eq!(
            &tc_args[tc_dash + 1..],
            &["Daily Digest", "All tasks completed."]
        );

        // Non-completion notification with empty/whitespace body passes ONLY 1 positional arg.
        let empty_body_notif = NodePresentation {
            title: "Working…".to_string(),
            body: "   ".to_string(),
            urgency: crate::protocol::NodeUrgency::Low,
            conversation_id: Some(8),
            turn_id: None,
            kind: crate::protocol::NodePresentationKind::Notification,
            speak: false,
        };
        let eb_args = build_linux_notify_args(&empty_body_notif, None, false);
        let eb_dash = eb_args.iter().position(|a| a == "--").unwrap();
        assert_eq!(&eb_args[eb_dash + 1..], &["Working…"]);
    }

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn linux_present_replaces_id_and_dismiss_aborts_hanging_waiter() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "hc-node-notify-dismiss-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let waiter_pid_file = dir.join("waiter.pid");
        let grandchild_pid_file = dir.join("grandchild.pid");
        let calls_log = dir.join("calls.log");
        let dismiss_args_log = dir.join("dismiss-args.txt");
        let mock_notify = dir.join("mock-notify-send");
        let mock_viewer = dir.join("mock-viewer");

        // Distinguish dismissal calls (`--expire-time=1`) from normal action waiters.
        std::fs::write(
            &mock_notify,
            format!(
                r#"#!/bin/sh
is_dismiss=0
for a in "$@"; do
    if [ "$a" = "--expire-time=1" ]; then
        is_dismiss=1
    fi
done
if [ "$is_dismiss" = "1" ]; then
    : > "{dismiss_log}"
    for a in "$@"; do
        printf 'ARG:%s\n' "$a" >> "{dismiss_log}"
    done
    exit 0
fi
printf 'CALL:%s\n' "$*" >> "{calls_log}"
echo "$$" > "{waiter_pid}"
sleep 30 &
echo "$!" > "{grandchild_pid}"
printf '108\n'
wait
"#,
                dismiss_log = dismiss_args_log.display(),
                calls_log = calls_log.display(),
                waiter_pid = waiter_pid_file.display(),
                grandchild_pid = grandchild_pid_file.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_notify, std::fs::Permissions::from_mode(0o700)).unwrap();

        std::fs::write(&mock_viewer, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&mock_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        let platform = SystemNodePlatform::default().with_test_bins(mock_notify, mock_viewer);
        let item1 = NodePresentation {
            title: "Working…".to_string(),
            body: "Step 1".to_string(),
            urgency: crate::protocol::NodeUrgency::Low,
            conversation_id: Some(55),
            turn_id: Some(901),
            kind: crate::protocol::NodePresentationKind::Notification,
            speak: false,
        };

        // 1. First present returns promptly while waiter stays alive.
        let t0 = std::time::Instant::now();
        platform.present(item1).await.unwrap();
        assert!(t0.elapsed() < Duration::from_secs(1));

        let first_grandchild_pid: i32 = std::fs::read_to_string(&grandchild_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(first_grandchild_pid > 1);

        // 2. Second present on the same conversation_id replaces ID 108 and kills first waiter.
        let item2 = NodePresentation {
            title: String::new(),
            body: "Final answer".to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(55),
            turn_id: Some(901),
            kind: crate::protocol::NodePresentationKind::Completion,
            speak: false,
        };
        platform.present(item2).await.unwrap();

        let mut first_dead = false;
        for _ in 0..50 {
            let rc = unsafe { libc::kill(first_grandchild_pid, 0) };
            if rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                first_dead = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            first_dead,
            "replacement present() must kill previous conversation waiter process group"
        );

        let calls = std::fs::read_to_string(&calls_log).unwrap();
        let call_lines: Vec<&str> = calls.lines().collect();
        assert_eq!(call_lines.len(), 2);
        assert!(!call_lines[0].contains("--replace-id="));
        assert!(call_lines[1].contains("--replace-id=108"));

        let second_waiter_pid: i32 = std::fs::read_to_string(&waiter_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let second_grandchild_pid: i32 = std::fs::read_to_string(&grandchild_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();

        // 3. dismiss_notification aborts/kills the hanging waiter and dismisses ID 108.
        platform
            .dismiss_notification(55, Some(901), "answered".to_string())
            .await
            .unwrap();

        for (label, pid) in [
            ("waiter", second_waiter_pid),
            ("grandchild", second_grandchild_pid),
        ] {
            let mut dead = false;
            for _ in 0..50 {
                let rc = unsafe { libc::kill(pid, 0) };
                if rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                    dead = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            if !dead {
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
            assert!(
                dead,
                "dismiss_notification must kill hanging {label} pid {pid}"
            );
        }

        let dismiss_args = std::fs::read_to_string(&dismiss_args_log).unwrap();
        let dismiss_lines: Vec<&str> = dismiss_args.lines().collect();
        assert_eq!(
            dismiss_lines,
            vec![
                "ARG:--app-name=Hey Computer",
                "ARG:--replace-id=108",
                "ARG:--urgency=low",
                "ARG:--expire-time=1",
                "ARG:--hint=boolean:x-hey-computer:true",
                "ARG:--hint=boolean:transient:true",
                "ARG:--",
                "ARG:",
                "ARG:",
            ]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn viewer_control_socket_dismiss_sends_frame_and_ignores_missing_or_timeout() {
        use tokio::io::BufReader;

        let dir = temp_private_socket_dir("vc-dis");
        let sock = dir.join("viewer.sock");
        let listener = bind_private_unix_listener(&sock);

        let server = tokio::spawn(async move {
            let mut frames = Vec::new();
            for _ in 0..2 {
                let (stream, _) = listener.accept().await.unwrap();
                let (read, mut write) = stream.into_split();
                let mut reader = BufReader::new(read);
                let crate::lines::Line::Text(line) =
                    crate::lines::read(&mut reader, 64 * 1024).await.unwrap()
                else {
                    panic!("expected dismiss line");
                };
                frames.push(serde_json::from_str::<serde_json::Value>(&line).unwrap());
                write.write_all(b"{\"ok\":true}\n").await.unwrap();
                write.flush().await.unwrap();
            }
            frames
        });

        dismiss_macos_notification(Some(&sock), 42, Some(7), VIEWER_CONTROL_TIMEOUT)
            .await
            .unwrap();
        dismiss_macos_notification(Some(&sock), 99, None, VIEWER_CONTROL_TIMEOUT)
            .await
            .unwrap();

        let frames = server.await.unwrap();
        assert_eq!(frames[0]["type"], "dismiss_notification");
        assert_eq!(frames[0]["conversation_id"], 42);
        assert_eq!(frames[0]["turn_id"], 7);
        assert_eq!(frames[1]["type"], "dismiss_notification");
        assert_eq!(frames[1]["conversation_id"], 99);
        assert!(frames[1]["turn_id"].is_null());

        // Missing socket still succeeds cleanly.
        dismiss_macos_notification(
            Some(&dir.join("absent.sock")),
            42,
            Some(7),
            Duration::from_millis(100),
        )
        .await
        .unwrap();

        // Hung socket times out cleanly and still returns Ok(()).
        let hang_sock = dir.join("hang.sock");
        let hang_listener = bind_private_unix_listener(&hang_sock);
        let hang_server = tokio::spawn(async move {
            let (_stream, _) = hang_listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        dismiss_macos_notification(Some(&hang_sock), 42, None, Duration::from_millis(100))
            .await
            .unwrap();
        hang_server.abort();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn notification_slot_map_caps_entries_at_max_slots() {
        let mut map = NotificationSlotMap::default();
        for i in 1..=(MAX_NOTIFICATION_SLOTS as u64 + 10) {
            map.insert(NotificationKey::Conversation(i), Some(i as u32), None);
        }
        assert_eq!(map.slots.len(), MAX_NOTIFICATION_SLOTS);
        assert_eq!(map.order.len(), MAX_NOTIFICATION_SLOTS);
        // Oldest 10 evicted; newest entry retained.
        assert!(!map.slots.contains_key(&NotificationKey::Conversation(1)));
        assert!(!map.slots.contains_key(&NotificationKey::Conversation(10)));
        assert!(map.slots.contains_key(&NotificationKey::Conversation(11)));
        assert!(map.slots.contains_key(&NotificationKey::Conversation(
            MAX_NOTIFICATION_SLOTS as u64 + 10
        )));

        // Generation-guarded natural waiter exit removes matching generation
        // without clobbering a newer replacement notification.
        let key = NotificationKey::Conversation(999);
        let gen1 = map.insert(key, Some(42), None);
        let gen2 = map.insert(key, Some(43), None);
        assert_ne!(gen1, gen2);
        map.remove_if_generation(key, gen1);
        assert_eq!(map.slots.get(&key).and_then(|s| s.notif_id), Some(43));
        map.remove_if_generation(key, gen2);
        assert!(!map.slots.contains_key(&key));
    }

    #[tokio::test]
    async fn macos_open_viewer_prefers_native_viewer_and_falls_back_to_dashboard_url() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_private_socket_dir("mac-v");
        let rt_dir = dir.join("rt");
        std::fs::create_dir_all(&rt_dir).unwrap();
        std::fs::set_permissions(&rt_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        let args_log_cfg = dir.join("cfg-args.txt");
        let cfg_viewer = dir.join("cfg-viewer");
        std::fs::write(
            &cfg_viewer,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
                args_log_cfg.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&cfg_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        let args_log_det = dir.join("det-args.txt");
        let det_viewer = dir.join("hey-computer-viewer");
        std::fs::write(
            &det_viewer,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
                args_log_det.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&det_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        // 1. Configured `present.viewer` takes precedence over detected binary and dashboard_url,
        //    and writes private 0600 temp `.md` file when `turn_id` is None.
        let opened_urls = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let urls_ref = Arc::clone(&opened_urls);
        open_macos_viewer_with(
            &[cfg_viewer.to_string_lossy().into_owned()],
            Some(det_viewer.clone()),
            Some("https://hc.example.com"),
            None,
            "# Ad-hoc note\n\nBody text.",
            true,
            Some(&rt_dir),
            move |u| {
                urls_ref.lock().unwrap().push(u.to_string());
                async { Ok(()) }
            },
        )
        .await
        .expect("configured native viewer should succeed");
        assert!(opened_urls.lock().unwrap().is_empty());

        let logged = std::fs::read_to_string(&args_log_cfg).unwrap();
        let lines: Vec<&str> = logged.lines().collect();
        assert_eq!(lines.len(), 2, "unexpected args: {lines:?}");
        assert_eq!(lines[0], "--focus-composer");
        let md_path = PathBuf::from(lines[1]);
        assert_eq!(md_path.parent(), Some(rt_dir.as_path()));
        let meta = std::fs::symlink_metadata(&md_path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(
            std::fs::read_to_string(&md_path).unwrap(),
            "# Ad-hoc note\n\nBody text."
        );

        // 2. Empty `present.viewer` uses auto-detected `hey-computer-viewer` with `--turn-id`.
        let urls_ref = Arc::clone(&opened_urls);
        open_macos_viewer_with(
            &[],
            Some(det_viewer.clone()),
            Some("https://hc.example.com"),
            Some(42),
            "ignored because turn_id present",
            false,
            Some(&rt_dir),
            move |u| {
                urls_ref.lock().unwrap().push(u.to_string());
                async { Ok(()) }
            },
        )
        .await
        .expect("detected native viewer should succeed");
        assert!(opened_urls.lock().unwrap().is_empty());
        let det_lines: Vec<String> = std::fs::read_to_string(&args_log_det)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(det_lines, vec!["--turn-id", "42"]);

        // 3. No native viewer -> falls back cleanly to `build_macos_viewer_url`.
        let urls_ref = Arc::clone(&opened_urls);
        open_macos_viewer_with(
            &[],
            None,
            Some("https://hc.example.com/"),
            Some(77),
            "",
            false,
            Some(&rt_dir),
            move |u| {
                urls_ref.lock().unwrap().push(u.to_string());
                async { Ok(()) }
            },
        )
        .await
        .expect("dashboard fallback should succeed");
        assert_eq!(
            opened_urls.lock().unwrap().as_slice(),
            &["https://hc.example.com/#/threads/77"]
        );

        // 4. No native viewer and no dashboard URL -> UnsupportedCapability.
        let err = open_macos_viewer_with(
            &[],
            None,
            None,
            Some(77),
            "",
            false,
            Some(&rt_dir),
            |_u| async { Ok(()) },
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, NodeErrorCode::UnsupportedCapability);

        // 5. Symlinked runtime directory is rejected by `write_viewer_markdown_file`.
        let link_dir = dir.join("symlink-rt");
        std::os::unix::fs::symlink(&rt_dir, &link_dir).unwrap();
        assert!(write_viewer_markdown_file(&link_dir, "hello").is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
