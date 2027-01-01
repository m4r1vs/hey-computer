//! Toolkit-agnostic viewer core shared between the Linux GTK4/WebKitGTK viewer
//! (`hey-computer-viewer`) and the macOS native viewer bridge (`viewer-bridge`).
//!
//! Contains zero `gtk4`, `webkit6`, or `glib` dependencies (aside from the
//! `#[cfg(feature = "viewer")]` GTK dark-theme fallback in [`palette`]).

pub mod actions;
pub mod loader;
pub mod palette;
pub mod segments;
pub mod stream;

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Deserialize;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;

use crate::config::Config;
use crate::protocol::{ActiveThreadSummary, StatusNote, ThreadRunState, WidgetSpec};
use crate::store;

static TOKEN_FALLBACK_SEQ: AtomicU64 = AtomicU64::new(1);

/// Maximum local image file size served over `hc://local/...` (50 MiB).
pub const MAX_LOCAL_IMAGE_BYTES: u64 = 50 * 1024 * 1024;

/// Top-frame JavaScript bridge injected at document start into the page of the
/// Linux app. Call [`build_start_bridge_js`] to bind a per-session
/// IPC token before injection.
pub const START_BRIDGE_JS: &str = r#"
(() => {
  if (window.heyComputer) return;

  const IPC_TOKEN = "__HC_IPC_TOKEN__";
  const hcHandler =
    window.webkit &&
    window.webkit.messageHandlers &&
    window.webkit.messageHandlers.hc;
  const listeners = new Set();

  function post(payload) {
    try {
      const obj = typeof payload === "string" ? JSON.parse(payload) : payload;
      if (hcHandler && typeof hcHandler.postMessage === "function") {
        hcHandler.postMessage(JSON.stringify({ token: IPC_TOKEN, payload: obj }));
      }
    } catch (err) {
      console.error("[hc-bridge] post failed", err);
    }
  }

  function dispatchFromHost(msg) {
    for (const fn of Array.from(listeners)) {
      try {
        fn(msg);
      } catch (err) {
        console.error("[hc-bridge] listener error", err);
      }
    }
    if (typeof window.onHeyComputerMessage === "function") {
      try {
        window.onHeyComputerMessage(msg);
      } catch (err) {
        console.error("[hc-bridge] onHeyComputerMessage error", err);
      }
    }
    window.dispatchEvent(new CustomEvent("hc:message", { detail: msg }));
    window.dispatchEvent(new CustomEvent("hc:event", { detail: msg }));
    if (msg && typeof msg.type === "string") {
      window.dispatchEvent(new CustomEvent("hc:" + msg.type, { detail: msg }));
      const dashed = msg.type.replace(/_/g, "-");
      if (dashed !== msg.type) {
        window.dispatchEvent(new CustomEvent("hc:" + dashed, { detail: msg }));
      }
    }
  }

  window.__hcDispatch = dispatchFromHost;

  window.heyComputer = {
    post,
    onMessage(fn) {
      if (typeof fn === "function") listeners.add(fn);
      return () => listeners.delete(fn);
    },
    subscribe(fn) {
      return this.onMessage(fn);
    },
    copy(textOrOpts, label) {
      if (textOrOpts && typeof textOrOpts === "object") {
        post({ type: "copy", ...textOrOpts });
      } else {
        post({ type: "copy", text: String(textOrOpts ?? ""), label: label || "" });
      }
    },
    runCode(id, lang, code) {
      if (id && typeof id === "object") {
        post({ type: "run_code", ...id });
      } else {
        const parsedIdx = Number(id);
        post({
          type: "run_code",
          id: String(id ?? "0"),
          codeIndex: Number.isFinite(parsedIdx) ? parsedIdx : 0,
          lang: String(lang || "sh"),
          code: String(code ?? ""),
        });
      }
    },
    sendPrompt(promptOrOpts, context) {
      if (promptOrOpts && typeof promptOrOpts === "object") {
        post({ type: "send_prompt", ...promptOrOpts });
      } else if (context && typeof context === "object") {
        post({ type: "send_prompt", prompt: String(promptOrOpts ?? ""), ...context });
      } else {
        post({
          type: "send_prompt",
          prompt: String(promptOrOpts ?? ""),
        });
      }
    },
    saveToVault(markdown, mode, title) {
      if (markdown && typeof markdown === "object") {
        post({ type: "save_vault", ...markdown });
      } else {
        post({
          type: "save_vault",
          markdown: String(markdown ?? ""),
          mode: String(mode || "append"),
          title: String(title || ""),
        });
      }
    },
    saveSkillTemplate(skillNameOrOpts, skillMarkdown, templateHtml) {
      if (skillNameOrOpts && typeof skillNameOrOpts === "object") {
        post({ type: "save_skill_template", ...skillNameOrOpts });
      } else {
        post({
          type: "save_skill_template",
          skillName: String(skillNameOrOpts ?? ""),
          skillMarkdown: String(skillMarkdown ?? ""),
          templateHtml: String(templateHtml ?? ""),
        });
      }
    },
    searchHistory(queryOrOpts) {
      if (queryOrOpts && typeof queryOrOpts === "object") {
        post({ type: "search_history", ...queryOrOpts });
      } else {
        post({ type: "search_history", query: String(queryOrOpts ?? "") });
      }
    },
    openHistoryTurn(turnIdOrOpts) {
      if (turnIdOrOpts && typeof turnIdOrOpts === "object") {
        post({ type: "open_history_turn", ...turnIdOrOpts });
      } else {
        post({ type: "open_history_turn", turnId: turnIdOrOpts });
      }
    },
    speakText(text) {
      post({ type: "speak_text", text: String(text ?? "") });
    },
    stopTts() {
      post({ type: "stop_tts" });
    },
    loadSchedules() {
      post({ type: "load_schedules" });
    },
    openSchedule(target) {
      post({ type: "open_schedule", target: String(target ?? "") });
    },
    loadMemory() {
      post({ type: "load_memory" });
    },
    saveMemory(content) {
      post({ type: "save_memory", content: String(content ?? "") });
    },
    loadProjects(opts) {
      if (opts && typeof opts === "object") {
        post({ type: "load_projects", ...opts });
      } else {
        post({ type: "load_projects", includeAll: Boolean(opts) });
      }
    },
    openProject(slugOrOpts) {
      if (slugOrOpts && typeof slugOrOpts === "object") {
        post({ type: "open_project", ...slugOrOpts });
      } else {
        post({ type: "open_project", slug: String(slugOrOpts ?? "") });
      }
    },
    saveProjectMemory(slugOrOpts, content) {
      if (slugOrOpts && typeof slugOrOpts === "object") {
        post({ type: "save_project_memory", ...slugOrOpts });
      } else {
        post({
          type: "save_project_memory",
          slug: String(slugOrOpts ?? ""),
          content: String(content ?? ""),
        });
      }
    },
    updateProjectMeta(opts) {
      if (opts && typeof opts === "object") {
        post({ type: "update_project_meta", ...opts });
      }
    },
    openObsidianNote(relPathOrOpts) {
      if (relPathOrOpts && typeof relPathOrOpts === "object") {
        post({ type: "open_obsidian_note", ...relPathOrOpts });
      } else {
        post({ type: "open_obsidian_note", relPath: String(relPathOrOpts ?? "") });
      }
    },
    previewProjectPage(slugOrOpts, relPath) {
      if (slugOrOpts && typeof slugOrOpts === "object") {
        post({ type: "preview_project_page", ...slugOrOpts });
      } else {
        post({
          type: "preview_project_page",
          slug: String(slugOrOpts ?? ""),
          relPath: String(relPath ?? ""),
        });
      }
    },
    setThreadProject(convIdOrOpts, slug) {
      if (convIdOrOpts && typeof convIdOrOpts === "object") {
        post({ type: "set_thread_project", ...convIdOrOpts });
      } else {
        post({
          type: "set_thread_project",
          conversationId: convIdOrOpts,
          slug: slug == null ? null : String(slug),
        });
      }
    },
    codingTakeover(idOrOpts) {
      if (idOrOpts && typeof idOrOpts === "object") {
        post({ type: "coding_takeover", ...idOrOpts });
      } else {
        post({ type: "coding_takeover", id: String(idOrOpts ?? "") });
      }
    },
    codingHandback(idOrOpts, prompt) {
      if (idOrOpts && typeof idOrOpts === "object") {
        post({ type: "coding_handback", ...idOrOpts });
      } else {
        post({
          type: "coding_handback",
          id: String(idOrOpts ?? ""),
          prompt: prompt == null ? undefined : String(prompt),
        });
      }
    },
    widgetAction(widget, actionOrPayload, payload) {
      if (widget && typeof widget === "object") {
        post({ type: "widget_action", ...widget });
      } else if (actionOrPayload && typeof actionOrPayload === "object") {
        post({
          type: "widget_action",
          widgetKind: String(widget ?? ""),
          ...actionOrPayload,
        });
      } else {
        post({
          type: "widget_action",
          widgetKind: String(widget ?? ""),
          action: String(actionOrPayload ?? ""),
          payload: payload ?? null,
        });
      }
    },
    exportAnswer(opts) {
      if (opts && typeof opts === "object") {
        post({ type: "export_answer", ...opts });
      }
    },
    openExportedPath(path) {
      post({ type: "open_exported_path", path: String(path ?? "") });
    },
    copyExportedContent(path) {
      post({ type: "copy_exported_content", path: String(path ?? "") });
    },
    sendToRemarkable(opts) {
      if (opts && typeof opts === "object") {
        post({ type: "send_to_remarkable", ...opts });
      }
    },
    editPromptExternal(textOrOpts) {
      if (textOrOpts && typeof textOrOpts === "object") {
        post({ type: "edit_prompt_external", ...textOrOpts });
      } else {
        post({ type: "edit_prompt_external", text: String(textOrOpts ?? "") });
      }
    },
    closeWindow() {
      post({ type: "close" });
    },
  };

  window.sendPrompt = (prompt, context) => window.heyComputer.sendPrompt(prompt, context);

  window.addEventListener("error", (ev) => {
    const detail = {
      type: "widget_error",
      kind: "error",
      message: String(ev.message || (ev.error && ev.error.message) || "Uncaught widget script error"),
      filename: String(ev.filename || "widget"),
      lineno: Number(ev.lineno || 0),
      colno: Number(ev.colno || 0),
      source: String(ev.filename || ""),
      line: Number(ev.lineno || 0),
      column: Number(ev.colno || 0),
      stack: ev.error && ev.error.stack ? String(ev.error.stack) : "",
    };
    post(detail);
    window.dispatchEvent(new CustomEvent("hc:widget-error", { detail }));
  });

  window.addEventListener("unhandledrejection", (ev) => {
    const reason = ev.reason;
    const detail = {
      type: "widget_error",
      kind: "unhandledrejection",
      message:
        reason && reason.message
          ? String(reason.message)
          : String(reason ?? "Unhandled promise rejection"),
      filename: "promise",
      lineno: 0,
      colno: 0,
      source: "",
      line: 0,
      column: 0,
      stack: reason && reason.stack ? String(reason.stack) : "",
    };
    post(detail);
    window.dispatchEvent(new CustomEvent("hc:widget-error", { detail }));
  });
})();
"#;

#[derive(Debug, Deserialize)]
struct TokenProbe<'a> {
    #[serde(borrow)]
    token: std::borrow::Cow<'a, str>,
}

#[derive(Debug, Deserialize)]
struct PayloadEnvelope {
    payload: Value,
}

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidPayloadContext {
    pub msg_type: Option<String>,
    pub request_id: Option<String>,
    pub url: Option<String>,
    pub error: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum IpcEnvelopeError {
    InvalidEnvelopeOrToken,
    InvalidPayload(InvalidPayloadContext),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingMessage {
    #[serde(rename = "type")]
    pub msg_type: String,
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(default, alias = "turn_id")]
    pub turn_id: Option<Value>,
    #[serde(default, alias = "latest_turn_id")]
    pub latest_turn_id: Option<Value>,
    #[serde(default, alias = "reply_to")]
    pub reply_to: Option<Value>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub silent: bool,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub code_index: Option<usize>,
    #[serde(default)]
    pub index: Option<usize>,
    #[serde(default)]
    pub block_id: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default, alias = "hide_prompt")]
    pub hide_prompt: bool,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub markdown: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub thread: Option<Value>,
    #[serde(default)]
    pub skill_name: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub skill_markdown: Option<String>,
    #[serde(default)]
    pub template_html: Option<String>,
    #[serde(default)]
    pub widget_kind: Option<String>,
    #[serde(default)]
    pub widget: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub payload: Option<Value>,
    #[serde(default, alias = "view_mode")]
    pub view_mode: Option<String>,
    #[serde(default, alias = "schedule_target")]
    pub schedule_target: Option<String>,
    #[serde(default, alias = "scroll_y")]
    pub scroll_y: Option<f64>,
    #[serde(default, alias = "include_all")]
    pub include_all: bool,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default, alias = "project_slug")]
    pub project_slug: Option<String>,
    #[serde(default, rename = "new")]
    pub new_conversation: bool,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub pinned: Option<bool>,
    #[serde(default, alias = "rel_path")]
    pub rel_path: Option<String>,
    #[serde(default, alias = "conversation_id")]
    pub conversation_id: Option<Value>,
    #[serde(default)]
    pub answer: Option<String>,
    #[serde(default)]
    pub interrupt: bool,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default, alias = "turn_index")]
    pub turn_index: Option<usize>,
    #[serde(default, alias = "widget_html_by_turn")]
    pub widget_html_by_turn: Option<Vec<Option<String>>>,
    #[serde(default)]
    pub turns: Option<Value>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, alias = "request_id")]
    pub request_id: Option<String>,
    #[serde(default)]
    pub section: Option<String>,
}

pub fn generate_random_hex_token(num_bytes: usize) -> String {
    let mut buf = vec![0u8; num_bytes];
    let filled = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut buf))
        .is_ok();
    if !filled {
        let mut seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
            ^ (u64::from(std::process::id()) << 32)
            ^ TOKEN_FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed);
        for b in &mut buf {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            *b = (seed & 0xff) as u8;
        }
    }
    let mut hex = String::with_capacity(num_bytes * 2);
    for b in buf {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.ct_eq(b).into()
}

pub fn build_start_bridge_js(ipc_token: &str) -> String {
    START_BRIDGE_JS.replace("__HC_IPC_TOKEN__", ipc_token)
}

/// Authenticate a raw JS-to-host IPC envelope against `expected_token` in
/// constant time, deduplicate top-level camel/snake alias twins, and
/// deserialize into [`IncomingMessage`].
pub fn verify_ipc_envelope(
    raw_json: &str,
    expected_token: &str,
) -> std::result::Result<IncomingMessage, IpcEnvelopeError> {
    if expected_token.is_empty() {
        return Err(IpcEnvelopeError::InvalidEnvelopeOrToken);
    }
    let probe: TokenProbe<'_> =
        serde_json::from_str(raw_json).map_err(|_| IpcEnvelopeError::InvalidEnvelopeOrToken)?;
    if !constant_time_eq(probe.token.as_bytes(), expected_token.as_bytes()) {
        return Err(IpcEnvelopeError::InvalidEnvelopeOrToken);
    }

    let mut env: PayloadEnvelope = serde_json::from_str(raw_json).map_err(|err| {
        IpcEnvelopeError::InvalidPayload(InvalidPayloadContext {
            msg_type: None,
            request_id: None,
            url: None,
            error: err.to_string(),
        })
    })?;

    actions::dedupe_camel_snake_keys(&mut env.payload);

    let msg_type = env
        .payload
        .get("type")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let request_id = env
        .payload
        .get("requestId")
        .or_else(|| env.payload.get("request_id"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let url = env
        .payload
        .get("url")
        .and_then(Value::as_str)
        .map(ToString::to_string);

    serde_json::from_value::<IncomingMessage>(env.payload).map_err(|err| {
        IpcEnvelopeError::InvalidPayload(InvalidPayloadContext {
            msg_type,
            request_id,
            url,
            error: err.to_string(),
        })
    })
}

/// Build safe, action-aware host error events to dispatch back to the WebView
/// when an authenticated IPC envelope fails payload deserialization.
pub fn invalid_ipc_payload_events(ctx: &InvalidPayloadContext) -> Vec<Value> {
    let clean_type: String = ctx
        .msg_type
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(48)
        .collect();
    let user_msg = if clean_type.is_empty() {
        "Action failed: malformed IPC payload".to_string()
    } else {
        format!("Action failed ({clean_type}): malformed IPC payload")
    };

    match ctx.msg_type.as_deref() {
        Some("send_to_remarkable") => vec![json!({
            "type": "remarkable_result",
            "requestId": ctx.request_id,
            "ok": false,
            "url": ctx.url,
            "message": user_msg,
        })],
        Some("queue_prompt") => vec![
            json!({
                "type": "queue_prompt_error",
                "message": &user_msg,
            }),
            json!({
                "type": "toast",
                "kind": "error",
                "message": user_msg,
            }),
        ],
        Some("answer_question") => vec![
            json!({
                "type": "question_answer_error",
                "message": &user_msg,
            }),
            json!({
                "type": "toast",
                "kind": "error",
                "message": user_msg,
            }),
        ],
        Some("cancel_thread") => vec![
            json!({
                "type": "cancel_thread_error",
                "message": &user_msg,
            }),
            json!({
                "type": "toast",
                "kind": "error",
                "message": user_msg,
            }),
        ],
        Some("steer_prompt") | Some("send_prompt") => vec![
            json!({
                "type": "stream_error",
                "optimisticOnly": true,
                "message": &user_msg,
            }),
            json!({
                "type": "toast",
                "kind": "error",
                "message": user_msg,
            }),
        ],
        Some("export_answer") => vec![json!({
            "type": "export_failed",
            "message": user_msg,
        })],
        Some("save_memory") | Some("load_memory") => vec![
            json!({
                "type": "memory_error",
                "message": &user_msg,
            }),
            json!({
                "type": "toast",
                "kind": "error",
                "message": user_msg,
            }),
        ],
        Some("save_project_memory") => vec![
            json!({
                "type": "project_memory_error",
                "message": &user_msg,
            }),
            json!({
                "type": "toast",
                "kind": "error",
                "message": user_msg,
            }),
        ],
        Some("edit_prompt_external") => vec![json!({
            "type": "external_prompt_edited",
            "cancelled": true,
            "error": user_msg,
        })],
        _ => vec![json!({
            "type": "toast",
            "kind": "error",
            "message": user_msg,
        })],
    }
}

pub fn parse_optional_u64(val: Option<&Value>) -> Option<u64> {
    let v = val?;
    if let Some(n) = v.as_u64() {
        return (n > 0).then_some(n);
    }
    if let Some(i) = v.as_i64() {
        return (i > 0).then_some(i as u64);
    }
    if let Some(s) = v.as_str() {
        let trimmed = s.trim().strip_prefix("turn-").unwrap_or(s.trim());
        if let Ok(n) = trimmed.parse::<u64>() {
            return (n > 0).then_some(n);
        }
    }
    None
}

pub fn format_window_title(subtitle: &str) -> String {
    crate::copy::shared().window_title(subtitle)
}

/* --------------------------------------------------------------------------
Live Active-Thread Status Overlay & Live Streaming Turn Formatting
-------------------------------------------------------------------------- */

pub fn thread_run_state_as_str(state: ThreadRunState) -> &'static str {
    match state {
        ThreadRunState::NeedsAttention => "needs_attention",
        ThreadRunState::Running => "running",
        ThreadRunState::WaitingCoding => "waiting_coding",
        ThreadRunState::Queued => "queued",
    }
}

/// Query live active thread states from the local daemon via `Request::Status`
/// with a short timeout so an offline or slow daemon never slows the viewer.
pub fn query_live_active_threads(socket: Option<&Path>) -> Vec<ActiveThreadSummary> {
    let t = socket.map(|p| crate::transport::Transport::LocalSocket(p.to_path_buf()));
    stream::query_live_active_threads_with_transport(t.as_ref())
}

/// Overlay live daemon `ThreadRunState` onto SQLite-backed `ViewerHistoryFeed`
/// active threads so transient in-memory states like `waiting_coding` (which
/// intentionally keep SQLite `turns.status = 'running'`) appear accurately in
/// the History Drawer.
pub fn overlay_live_active_thread_statuses(
    feed: &mut loader::ViewerHistoryFeed,
    live: &[ActiveThreadSummary],
) {
    if feed.active_threads.is_empty() || live.is_empty() {
        return;
    }

    for entry in &mut feed.active_threads {
        let matched = live
            .iter()
            .find(|s| s.turn_id == entry.turn_id)
            .or_else(|| {
                if entry.status == "queued" {
                    None
                } else {
                    live.iter().find(|s| {
                        s.conversation_id == entry.conversation_id
                            && s.status != ThreadRunState::Queued
                    })
                }
            });

        let Some(summary) = matched else {
            continue;
        };

        entry.status = thread_run_state_as_str(summary.status).to_string();
        if let Some(ref latest) = summary.latest_status
            && !latest.trim().is_empty()
        {
            entry.latest_status = Some(latest.clone());
        }
        if summary.status == ThreadRunState::NeedsAttention {
            if summary.pending_question.is_some() {
                entry.pending_question = summary.pending_question.clone();
            }
        } else {
            entry.pending_question = None;
        }
    }

    feed.active_threads
        .sort_by_key(|entry| match entry.status.as_str() {
            "needs_attention" => 0u8,
            "running" | "waiting_coding" => 1u8,
            _ => 2u8,
        });
}

pub fn query_history_feed_with_live_status(
    state_dir: Option<&Path>,
    socket: Option<&Path>,
    query: &str,
    limit: usize,
) -> loader::ViewerHistoryFeed {
    query_history_feed_with_live_status_transport(state_dir, socket, None, query, limit)
}

pub fn query_history_feed_with_live_status_transport(
    state_dir: Option<&Path>,
    socket: Option<&Path>,
    transport: Option<&crate::transport::Transport>,
    query: &str,
    limit: usize,
) -> loader::ViewerHistoryFeed {
    let fallback_socket = transport
        .is_none()
        .then(|| socket.map(|p| crate::transport::Transport::LocalSocket(p.to_path_buf())))
        .flatten();
    let effective = transport.or(fallback_socket.as_ref());
    let mut feed = loader::query_history_feed_with_transport(state_dir, effective, query, limit);
    if !feed.active_threads.is_empty() {
        let live = stream::query_live_active_threads_with_transport(effective);
        overlay_live_active_thread_statuses(&mut feed, &live);
    }
    feed
}

pub struct LiveCompletedTurnInput<'a> {
    pub id: u64,
    pub conversation_id: u64,
    pub prompt_for_ui: &'a str,
    pub hide_prompt: bool,
    pub markdown: &'a str,
    pub html: &'a str,
    pub segments: Option<&'a [segments::AnswerSegment]>,
    pub widgets: &'a [WidgetSpec],
    pub denied: &'a [String],
    pub profile: Option<&'a str>,
    pub project_slug: Option<&'a str>,
    pub status_notes: &'a [StatusNote],
    pub duration_ms: u64,
    pub created_at: &'a str,
    pub drop_cap: bool,
    pub is_morning_brief: bool,
    pub activated_day_plan_dates: &'a [String],
}

/// Resolve display text and prompt-box visibility for a live-streamed turn.
/// Synthetic/system prompts stay hidden both during optimistic streaming and
/// once appended to `active_thread`; genuine user prompts have internal UI
/// wrappers (e.g. `[Live Day Plan UI selections: …]`) stripped for display.
pub fn resolve_live_prompt_visibility(prompt: &str, explicit_hide: bool) -> (String, bool) {
    let is_synthetic = explicit_hide || loader::is_synthetic_system_prompt(prompt);
    if is_synthetic {
        return (prompt.to_string(), true);
    }
    let cleaned = loader::clean_display_prompt(prompt);
    let hide = cleaned.trim().is_empty();
    (cleaned, hide)
}

pub fn build_live_stream_start_payload(
    turn_id: Option<u64>,
    optimistic: bool,
    prompt_for_ui: &str,
    hide_prompt: bool,
    profile: Option<&str>,
    created_at: &str,
) -> Value {
    if optimistic {
        json!({
            "type": "stream_start",
            "optimistic": true,
            "prompt": prompt_for_ui,
            "hidePrompt": hide_prompt,
            "profile": profile.unwrap_or("default"),
            "createdAt": created_at,
        })
    } else {
        json!({
            "type": "stream_start",
            "id": turn_id,
            "turnId": turn_id,
            "prompt": prompt_for_ui,
            "hidePrompt": hide_prompt,
            "createdAt": created_at,
        })
    }
}

pub fn build_live_completed_turn(
    input: &LiveCompletedTurnInput<'_>,
) -> (loader::ViewerTurn, Value) {
    let word_count = input.markdown.split_whitespace().count();
    let reading_time = if word_count > 0 {
        format!("{} min read", word_count.div_ceil(210).max(1))
    } else {
        String::new()
    };
    let prof_str = input.profile.unwrap_or_default().to_string();
    let badge = if prof_str.is_empty() {
        "default".to_string()
    } else {
        prof_str.clone()
    };

    let viewer_turn = loader::ViewerTurn {
        id: input.id.to_string(),
        turn_id: Some(input.id),
        conversation_id: Some(input.conversation_id),
        prompt: input.prompt_for_ui.to_string(),
        hide_prompt: input.hide_prompt,
        badge: badge.clone(),
        profile: prof_str,
        lane: "thread".to_string(),
        origin: "typed".to_string(),
        status: "completed".to_string(),
        error_message: None,
        fail_reason: None,
        suppressed_token: None,
        schedule_id: None,
        schedule_name: None,
        project_slug: input.project_slug.map(ToString::to_string),
        created_at: input.created_at.to_string(),
        duration_ms: Some(input.duration_ms),
        reading_time,
        word_count,
        denied: input.denied.to_vec(),
        widgets: input.widgets.to_vec(),
        status_notes: input.status_notes.to_vec(),
        pending_question: None,
        tool_icons: Vec::new(),
        markdown: input.markdown.to_string(),
        html: input.html.to_string(),
        segments: input.segments.map(<[_]>::to_vec),
        is_morning_brief: input.is_morning_brief,
        drop_cap_hint: input.drop_cap,
        hidden: false,
    };

    let mut event = json!({
        "type": "stream_done",
        "id": input.id,
        "turnId": input.id,
        "conversationId": input.conversation_id,
        "prompt": input.prompt_for_ui,
        "hidePrompt": input.hide_prompt,
        "markdown": input.markdown,
        "html": input.html,
        "widgets": input.widgets,
        "denied": input.denied,
        "profile": input.profile,
        "projectSlug": input.project_slug,
        "statusNotes": input.status_notes,
        "badge": badge,
        "durationMs": input.duration_ms,
        "wordCount": word_count,
        "isMorningBrief": input.is_morning_brief,
        "createdAt": input.created_at,
        "activatedDayPlanDates": input.activated_day_plan_dates,
    });
    segments::insert_into(&mut event, input.segments);

    (viewer_turn, event)
}

/* --------------------------------------------------------------------------
Day Plan Interactive Prompt Formatters
-------------------------------------------------------------------------- */

pub fn local_now_ymd_hm() -> (String, u32, u32) {
    unsafe extern "C" {
        fn tzset();
    }
    let secs = store::unix_timestamp_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        tzset();
        !libc::localtime_r(&secs, &mut tm).is_null()
    };
    if !ok {
        return (store::local_today_ymd(), 0, 0);
    }
    let ymd = format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    );
    (
        ymd,
        u32::try_from(tm.tm_hour).unwrap_or(0),
        u32::try_from(tm.tm_min).unwrap_or(0),
    )
}

fn parse_hh_mm(raw: &str) -> Option<(u32, u32)> {
    let trimmed = raw.trim();
    let (h_str, m_str) = trimmed.split_once(':')?;
    let h: u32 = h_str.trim().parse().ok()?;
    let m: u32 = m_str.trim().parse().ok()?;
    (h < 24 && m < 60).then_some((h, m))
}

fn is_checkin_in_past(plan_date: &str, hh_mm: &str, now_ymd: &str, now_h: u32, now_m: u32) -> bool {
    let Some((h, m)) = parse_hh_mm(hh_mm) else {
        return false;
    };
    if plan_date.len() == 10 && now_ymd.len() == 10 {
        match plan_date.cmp(now_ymd) {
            std::cmp::Ordering::Less => return true,
            std::cmp::Ordering::Greater => return false,
            std::cmp::Ordering::Equal => return (h, m) <= (now_h, now_m),
        }
    }
    false
}

pub fn format_day_plan_draft_reply_prompt(payload: &Value) -> String {
    let str_field = |camel: &str, snake: &str| -> String {
        payload
            .get(camel)
            .or_else(|| payload.get(snake))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string()
    };

    let sender = str_field("sender", "sender");
    let channel = str_field("channel", "channel");
    let location = str_field("location", "location");
    let age = str_field("age", "age");
    let kind = str_field("kind", "kind");
    let summary = str_field("summary", "summary");
    let quote = str_field("quote", "quote");

    let is_outreach = kind.eq_ignore_ascii_case("outreach")
        || kind.eq_ignore_ascii_case("check_in")
        || kind.eq_ignore_ascii_case("proactive");
    let is_followup =
        kind.eq_ignore_ascii_case("follow_up") || kind.eq_ignore_ascii_case("followup");

    let mut out = String::from(if is_outreach {
        "Draft a concise, ready-to-send message for this outreach nudge from today's Day Plan.\n\n"
    } else if is_followup {
        "Draft a concise, ready-to-send follow-up message for this thread from today's Day Plan.\n\n"
    } else {
        "Draft a concise, ready-to-send reply for this open-loop nudge from today's Day Plan.\n\n"
    });
    out.push_str(&format!(
        "- **Sender:** {}\n",
        if sender.is_empty() {
            "Unknown"
        } else {
            &sender
        }
    ));
    if !channel.is_empty() {
        if location.is_empty() {
            out.push_str(&format!("- **Channel:** {channel}\n"));
        } else {
            out.push_str(&format!("- **Channel:** {channel} ({location})\n"));
        }
    }
    if !age.is_empty() {
        out.push_str(&format!("- **Age:** {age}\n"));
    }
    if !kind.is_empty() {
        let label = if kind.eq_ignore_ascii_case("promised_followup") {
            "Promised follow-up"
        } else if is_followup {
            "Follow up"
        } else if is_outreach {
            "Reach out"
        } else if kind.eq_ignore_ascii_case("urgent") {
            "Urgent"
        } else {
            &kind
        };
        out.push_str(&format!("- **Status:** {label}\n"));
    }
    if !summary.is_empty() {
        out.push_str(&format!("- **Context:** {summary}\n"));
    }
    if !quote.is_empty() {
        out.push_str(&format!("- **Prior promise/quote:** \"{quote}\"\n"));
    }
    out.push_str(
        "\nInstructions:\n\
         - Match the conversation's language and natural tone, keeping the draft brief and ready to copy-paste.\n\
         - Strictly read-only: do NOT send any message, do NOT modify files, calendars, tasks, or schedules, and do NOT emit or activate a `day_plan` widget.",
    );
    out
}

pub fn format_day_plan_confirm_prompt(payload: &Value, now_local: (&str, u32, u32)) -> String {
    let (now_ymd, now_h, now_m) = now_local;
    let obj = payload.as_object();
    let get = |camel: &str, snake: &str| -> Option<&Value> {
        let m = obj?;
        m.get(camel).or_else(|| m.get(snake))
    };

    let plan_date = get("date", "date")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(now_ymd);
    let mode = get("mode", "mode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("workday");
    let mode_detail = get("modeDetail", "mode_detail")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let roter_faden = get("roterFaden", "roter_faden")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut out = String::new();
    out.push_str(&format!(
        "Confirm and activate my Day Plan for **{plan_date}** (Phase 3 — Activate using the `day-plan` skill). Enact ONLY the selected items below and skip anything unselected.\n\n"
    ));
    match mode_detail {
        Some(detail) => out.push_str(&format!("- **Mode:** {mode} ({detail})\n")),
        None => out.push_str(&format!("- **Mode:** {mode}\n")),
    }
    if let Some(rf) = roter_faden {
        out.push_str(&format!("- **Roter Faden:** {rf}\n"));
    }

    // Selected reply nudges
    let mut selected_nudges = Vec::new();
    if let Some(arr) = get("replyNudges", "reply_nudges").and_then(Value::as_array) {
        for item in arr {
            let selected = item
                .get("selected")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if !selected {
                continue;
            }
            let sender = item
                .get("sender")
                .and_then(Value::as_str)
                .unwrap_or("Contact")
                .trim();
            let channel = item
                .get("channel")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let summary = item
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let mut line = format!("- Reply to **{sender}**");
            if !channel.is_empty() {
                line.push_str(&format!(" ({channel})"));
            }
            if !summary.is_empty() {
                line.push_str(&format!(" — {summary}"));
            }
            selected_nudges.push(line);
        }
    }
    out.push_str("\n### Selected Reply Nudges\n");
    if selected_nudges.is_empty() {
        out.push_str("- None selected.\n");
    } else {
        for line in selected_nudges {
            out.push_str(&line);
            out.push('\n');
        }
    }

    // Selected tasks & subtasks
    let mut selected_tasks = Vec::new();
    if let Some(arr) = get("tasks", "tasks").and_then(Value::as_array) {
        for item in arr {
            let selected = item
                .get("selected")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if !selected {
                continue;
            }
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Untitled task")
                .trim();
            let mut meta = Vec::new();
            if let Some(r) = item
                .get("ref")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                meta.push(r.trim().to_string());
            }
            if let Some(src) = item
                .get("source")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                meta.push(src.trim().to_string());
            }
            if let Some(dest) = item
                .get("destination")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                meta.push(format!("dest: {}", dest.trim()));
            }
            if let Some(due) = item
                .get("due")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                meta.push(format!("due: {}", due.trim()));
            }
            let mut block = if meta.is_empty() {
                format!("- [ ] {title}")
            } else {
                format!("- [ ] {title} ({})", meta.join(" · "))
            };
            if let Some(subs) = item.get("subtasks").and_then(Value::as_array) {
                for sub in subs {
                    if let Some(st) = sub.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        block.push_str(&format!("\n\t- [ ] {st}"));
                    }
                }
            }
            selected_tasks.push(block);
        }
    }
    out.push_str("\n### Selected Tasks & Sub-TODOs\n");
    if selected_tasks.is_empty() {
        out.push_str("- None selected.\n");
    } else {
        for block in selected_tasks {
            out.push_str(&block);
            out.push('\n');
        }
    }

    // Selected calendar blocks
    let mut selected_blocks = Vec::new();
    if let Some(arr) = get("calendarBlocks", "calendar_blocks").and_then(Value::as_array) {
        for item in arr {
            let selected = item
                .get("selected")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if !selected {
                continue;
            }
            let id = item.get("id").and_then(Value::as_str).unwrap_or("").trim();
            let start = item
                .get("start")
                .and_then(Value::as_str)
                .unwrap_or("?")
                .trim();
            let end = item
                .get("end")
                .and_then(Value::as_str)
                .unwrap_or("?")
                .trim();
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Focus Block")
                .trim();
            let cal = item
                .get("calendar")
                .and_then(Value::as_str)
                .unwrap_or("work")
                .trim();
            let transp = item
                .get("transparency")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let note = item
                .get("note")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let mut line = format!("- `{start}–{end}` **{title}** ({cal}");
            if !transp.is_empty() {
                line.push_str(&format!(" · {transp}"));
            }
            if !id.is_empty() {
                line.push_str(&format!(" · id `{id}`"));
            }
            line.push(')');
            if let Some(n) = note {
                line.push_str(&format!(" — {n}"));
            }
            selected_blocks.push(line);
        }
    }
    out.push_str("\n### Selected Calendar Blocks\n");
    if selected_blocks.is_empty() {
        out.push_str("- None selected (do not create calendar blocks).\n");
    } else {
        for line in selected_blocks {
            out.push_str(&line);
            out.push('\n');
        }
    }

    // Daily setup & future check-ins
    out.push_str("\n### Daily Setup & Check-ins\n");
    if let Some(dn) = get("dailyNote", "daily_note").and_then(Value::as_object) {
        let enabled = dn.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let path = dn
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Journal/YYYY-MM-DD.md");
        let write_plan = dn
            .get("writeDayPlan")
            .or_else(|| dn.get("write_day_plan"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let sync_todos = dn
            .get("syncTodos")
            .or_else(|| dn.get("sync_todos"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if enabled {
            out.push_str(&format!(
                "- **Daily Note Sync:** Enabled (`{path}`, writeDayPlan={write_plan}, syncTodos={sync_todos})\n"
            ));
        } else {
            out.push_str("- **Daily Note Sync:** Disabled (do not edit daily note)\n");
        }
    }
    if let Some(pds) = get("preDailySync", "pre_daily_sync").and_then(Value::as_object) {
        let enabled = pds.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let label = pds
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Anchor pre-daily brief on Roter Faden");
        out.push_str(&format!(
            "- **Pre-Daily Sync:** {} ({label})\n",
            if enabled { "Enabled" } else { "Disabled" }
        ));
    }

    let mut future_checkins = Vec::new();
    if let Some(arr) = get("checkins", "checkins").and_then(Value::as_array) {
        for item in arr {
            let selected = item
                .get("selected")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if !selected {
                continue;
            }
            let time = item
                .get("time")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if time.is_empty() || is_checkin_in_past(plan_date, time, now_ymd, now_h, now_m) {
                continue;
            }
            let normalized_time = parse_hh_mm(time)
                .map(|(h, m)| format!("{h:02}:{m:02}"))
                .unwrap_or_else(|| time.to_string());
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("checkin");
            let label = item
                .get("label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Check-in");
            let reason = item
                .get("reason")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let mut line = format!(
                "- Schedule `day-plan-checkin-{id}` for `at {plan_date} {normalized_time}` — **{label}**"
            );
            if let Some(r) = reason {
                line.push_str(&format!(" ({r})"));
            }
            future_checkins.push(line);
        }
    }
    if future_checkins.is_empty() {
        out.push_str("- **Check-ins:** None (do not schedule any check-ins).\n");
    } else {
        out.push_str("- **Check-ins to schedule:**\n");
        for line in future_checkins {
            out.push_str("  ");
            out.push_str(&line);
            out.push('\n');
        }
    }

    out.push_str("\nPersist `$HEY_COMPUTER_STATE_DIR/proactive/day-plan-");
    out.push_str(plan_date);
    out.push_str(
        ".json` and finish by emitting one `show_widget(kind=\"day_plan\")` with `\"status\": \"activated\"` reflecting the enacted plan.",
    );
    out
}

/* --------------------------------------------------------------------------
Shell HTML, Assets, Local Images, Profiles & Memory Snapshot Helpers
-------------------------------------------------------------------------- */

/// The theme color of a wallpaper, for the `style` of the page's root element.
pub fn palette_style(p: &palette::WallpaperPalette) -> String {
    let mut style = format!(
        "--primary-light: {}; --primary-dark: {};",
        p.primary_light, p.primary_dark
    );
    for (name, value) in p.material_roles() {
        style.push_str(&format!(" {name}: {value};"));
    }
    style
}

pub fn build_shell_html(
    boot_json: &str,
    theme_attr: &str,
    resolved_theme: &str,
    system_dark: bool,
    palette: Option<&palette::WallpaperPalette>,
    glass: bool,
) -> String {
    let widget_nonce = generate_random_hex_token(16);
    build_shell_html_with_nonce(
        boot_json,
        theme_attr,
        resolved_theme,
        system_dark,
        palette,
        glass,
        &widget_nonce,
    )
}

pub fn build_shell_html_with_nonce(
    boot_json: &str,
    theme_attr: &str,
    resolved_theme: &str,
    system_dark: bool,
    palette: Option<&palette::WallpaperPalette>,
    glass: bool,
    widget_nonce: &str,
) -> String {
    let dark_class = if resolved_theme == "dark" {
        " class=\"theme-dark dark\""
    } else {
        " class=\"theme-light light\""
    };
    let glass_attr = if glass { " data-glass" } else { "" };
    let sys_dark_attr = if system_dark { "true" } else { "false" };
    let style_attr = match palette {
        Some(p) => format!(" style=\"{}\"", palette_style(p)),
        None => String::new(),
    };
    // Strict CSP: disallow arbitrary inline scripts and network exfiltration in
    // the top shell while permitting `hc://app` assets, `hc://local` local
    // images, and per-load nonced scripts inside sandboxed `srcdoc` iframes.
    let csp = format!(
        "default-src 'none'; script-src 'self' hc://app 'nonce-{widget_nonce}'; style-src 'self' hc://app 'unsafe-inline'; img-src 'self' hc://app hc://local data: https: http:; font-src 'self' hc://app data:; frame-src about: data:; connect-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none';"
    );
    let app_title = &crate::copy::shared().brand.app;
    let copy_json = escape_json_for_inline_script(crate::copy::RAW_JSON);
    format!(
        "<!doctype html>\n<html lang=\"en\" data-theme=\"{theme_attr}\" data-system-dark=\"{sys_dark_attr}\" data-resolved-theme=\"{resolved_theme}\"{glass_attr}{dark_class}{style_attr}>\n<head>\n  <meta charset=\"utf-8\">\n  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n  <meta http-equiv=\"Content-Security-Policy\" content=\"{csp}\">\n  <title>{app_title}</title>\n  <link rel=\"stylesheet\" href=\"hc://app/viewer.css\">\n</head>\n<body>\n  <div id=\"app\"></div>\n  <script type=\"application/json\" id=\"hc-boot-data\">{boot_json}</script>\n  <script type=\"application/json\" id=\"hc-copy\">{copy_json}</script>\n  <script src=\"hc://app/widgets.js\"></script>\n  <script src=\"hc://app/viewer.js\"></script>\n</body>\n</html>\n"
    )
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_uri_component(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = hex_nibble(*bytes.get(i + 1)?)?;
            let lo = hex_nibble(*bytes.get(i + 2)?)?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn parse_hc_local_image_uri(uri: &str) -> Option<String> {
    let prefix = uri.get(..11)?;
    if !prefix.eq_ignore_ascii_case("hc://local/") {
        return None;
    }
    let rest = &uri[11..];
    if let Some((path_part, query)) = rest.split_once('?') {
        if path_part.is_empty() || path_part == "file" {
            for pair in query.split('&') {
                if let Some(encoded) = pair.strip_prefix("path=") {
                    return percent_decode_uri_component(encoded);
                }
            }
        }
        return None;
    }
    if rest.is_empty() {
        return None;
    }
    percent_decode_uri_component(rest)
}

/// Reads `hc://local/card?turn=7&widget=recipe&rev=9f2c`, which the page of the
/// Linux app has for the picture of a card that is in the vault. It names no
/// file: the daemon knows which one it is.
pub fn parse_card_picture_uri(uri: &str) -> Option<stream::CardPictureRequest> {
    let query = uri.strip_prefix("hc://local/card?")?;
    let value = |key: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(name, _)| *name == key)
            .and_then(|(_, encoded)| percent_decode_uri_component(encoded))
    };
    Some(stream::CardPictureRequest {
        turn_id: value("turn")?.parse().ok()?,
        widget_id: value("widget")?,
        rev: value("rev")?,
        etag: None,
    })
}

pub fn local_image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        "avif" => Some("image/avif"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        _ => None,
    }
}

pub fn resolve_local_image_path(
    raw_target: &str,
    vault_dir: Option<&Path>,
    home_dir: Option<&Path>,
) -> Option<(PathBuf, &'static str)> {
    let trimmed = raw_target.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }

    let candidate: PathBuf = if trimmed
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("file://"))
    {
        let mut after_scheme = &trimmed[7..];
        if after_scheme
            .get(..10)
            .is_some_and(|p| p.eq_ignore_ascii_case("localhost/"))
        {
            after_scheme = &after_scheme[9..];
        }
        let no_frag = after_scheme.split('#').next().unwrap_or(after_scheme);
        let no_query = no_frag.split('?').next().unwrap_or(no_frag);
        let decoded = percent_decode_uri_component(no_query)?;
        if !decoded.starts_with('/') || decoded.contains('\0') {
            return None;
        }
        PathBuf::from(decoded)
    } else if let Some(after_tilde) = trimmed.strip_prefix("~/") {
        let home = home_dir?;
        let cleaned = after_tilde
            .split('#')
            .next()
            .unwrap_or(after_tilde)
            .split('?')
            .next()
            .unwrap_or(after_tilde);
        let lit = home.join(after_tilde);
        if lit.exists() {
            lit
        } else {
            let clean_path = home.join(cleaned);
            if clean_path.exists() {
                clean_path
            } else if let Some(decoded) = percent_decode_uri_component(cleaned)
                && !decoded.contains('\0')
            {
                home.join(decoded)
            } else {
                clean_path
            }
        }
    } else if trimmed.starts_with('/') {
        let cleaned = trimmed
            .split('#')
            .next()
            .unwrap_or(trimmed)
            .split('?')
            .next()
            .unwrap_or(trimmed);
        let lit = PathBuf::from(trimmed);
        if lit.exists() {
            lit
        } else {
            let clean_path = PathBuf::from(cleaned);
            if clean_path.exists() {
                clean_path
            } else if let Some(decoded) = percent_decode_uri_component(cleaned)
                && decoded.starts_with('/')
                && !decoded.contains('\0')
            {
                PathBuf::from(decoded)
            } else {
                clean_path
            }
        }
    } else {
        let cleaned = trimmed
            .split('#')
            .next()
            .unwrap_or(trimmed)
            .split('?')
            .next()
            .unwrap_or(trimmed);
        let base_dir: PathBuf = match vault_dir {
            Some(v) => v.to_path_buf(),
            None => std::env::current_dir().ok()?,
        };
        let base_norm = actions::normalize_lexical(&base_dir);
        let joined = actions::normalize_lexical(&base_norm.join(cleaned));
        let resolved_rel = if joined.exists() {
            joined
        } else if let Some(decoded) = percent_decode_uri_component(cleaned)
            && !decoded.contains('\0')
        {
            actions::normalize_lexical(&base_norm.join(decoded))
        } else {
            joined
        };
        if !resolved_rel.starts_with(&base_norm) {
            return None;
        }
        resolved_rel
    };

    // Enforce image extension on the requested path before resolving symlinks.
    let _ = local_image_mime(&candidate)?;

    let canonical = std::fs::canonicalize(&candidate).ok()?;
    // Re-check extension on canonical target to block symlinks to non-images
    // (e.g., `evil.png -> /etc/passwd`).
    let mime = local_image_mime(&canonical)?;

    let meta = std::fs::metadata(&canonical).ok()?;
    if !meta.is_file() || meta.len() > MAX_LOCAL_IMAGE_BYTES {
        return None;
    }

    Some((canonical, mime))
}

pub fn safe_join_asset(base: &Path, rel: &str) -> Option<PathBuf> {
    let rel_path = Path::new(rel);
    let mut out = base.to_path_buf();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

pub fn mime_for_path(rel: &str) -> &'static str {
    let ext = Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => "application/octet-stream",
    }
}

pub fn build_available_profiles(config: &Config) -> Vec<String> {
    let mut out = Vec::new();
    for preferred in ["fast", "deep", "carbon"] {
        if config.profiles.contains_key(preferred) && !preferred.starts_with("notify-") {
            out.push(preferred.to_string());
        }
    }
    for name in config.profiles.keys() {
        if name != "default" && !name.starts_with("notify-") && !out.contains(name) {
            out.push(name.clone());
        }
    }
    out
}

pub fn build_profile_thinking_labels(config: &Config) -> BTreeMap<String, String> {
    let mut labels = BTreeMap::new();
    for (name, profile) in &config.profiles {
        if let Some(label) = profile
            .thinking_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            labels.insert(name.clone(), label.to_string());
        }
    }
    let thinking = &crate::copy::shared().thinking;
    labels
        .entry("carbon".to_string())
        .or_insert_with(|| thinking.carbon.clone());
    labels
        .entry("deep".to_string())
        .or_insert_with(|| thinking.deep.clone());
    labels
}

pub fn memory_snapshot_payload(snapshot: &crate::memory::MemorySnapshot) -> Value {
    json!({
        "type": "memory_loaded",
        "targetFile": snapshot.target_file,
        "targetContent": snapshot.target_content,
        "targetUsedChars": snapshot.target_used_chars,
        "targetMaxChars": snapshot.target_max_chars,
        "combinedUsedChars": snapshot.combined_used_chars,
        "maxChars": snapshot.max_chars,
        "readOnly": snapshot.read_only,
    })
}

pub fn resolve_assets_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("HC_VIEWER_ASSETS_DIR")
        && !env_dir.is_empty()
    {
        let p = PathBuf::from(env_dir);
        if p.is_dir() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let installed = exe_dir.join("../share/hey-computer/assets");
        if installed.is_dir() {
            return installed;
        }
    }
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/assets"))
}

pub fn escape_json_for_inline_script(json_str: &str) -> String {
    let mut out = String::with_capacity(json_str.len());
    let mut last = 0usize;
    for (idx, ch) in json_str.char_indices() {
        let replacement = match ch {
            '<' => "\\u003c",
            '>' => "\\u003e",
            '\u{2028}' => "\\u2028",
            '\u{2029}' => "\\u2029",
            _ => continue,
        };
        out.push_str(&json_str[last..idx]);
        out.push_str(replacement);
        last = idx + ch.len_utf8();
    }
    out.push_str(&json_str[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Profile;
    use crate::protocol::{PendingQuestion, QuestionKind};

    #[test]
    fn bridge_token_and_envelope_verification_enforce_auth_and_aliases() {
        let token = generate_random_hex_token(32);
        assert_eq!(token.len(), 64);

        let js = build_start_bridge_js(&token);
        assert!(js.contains(&token));
        assert!(!js.contains("__HC_IPC_TOKEN__"));

        let valid = json!({
            "token": token,
            "payload": {
                "type": "send_to_remarkable",
                "url": "https://example.org/post",
                "requestId": "",
                "request_id": "rm-42"
            }
        })
        .to_string();
        let msg = verify_ipc_envelope(&valid, &token).expect("valid envelope");
        assert_eq!(msg.msg_type, "send_to_remarkable");
        assert_eq!(msg.request_id.as_deref(), Some("rm-42"));

        let forged = json!({ "type": "run_code", "code": "id", "lang": "sh" }).to_string();
        assert_eq!(
            verify_ipc_envelope(&forged, &token).unwrap_err(),
            IpcEnvelopeError::InvalidEnvelopeOrToken
        );
        assert_eq!(
            verify_ipc_envelope(&valid, "").unwrap_err(),
            IpcEnvelopeError::InvalidEnvelopeOrToken
        );

        let bad_payload = json!({
            "token": token,
            "payload": {
                "type": "send_to_remarkable",
                "requestId": "rm-9",
                "url": "https://example.org",
                "turnIndex": "bad"
            }
        })
        .to_string();
        match verify_ipc_envelope(&bad_payload, &token).unwrap_err() {
            IpcEnvelopeError::InvalidPayload(ctx) => {
                assert_eq!(ctx.msg_type.as_deref(), Some("send_to_remarkable"));
                assert_eq!(ctx.request_id.as_deref(), Some("rm-9"));
                let evs = invalid_ipc_payload_events(&ctx);
                assert_eq!(evs.len(), 1);
                assert_eq!(evs[0]["type"], "remarkable_result");
                assert_eq!(evs[0]["ok"], false);
                assert_eq!(
                    evs[0]["message"],
                    "Action failed (send_to_remarkable): malformed IPC payload"
                );
            }
            other => panic!("expected InvalidPayload, got {other:?}"),
        }
    }

    #[test]
    fn local_image_uri_and_asset_path_checks_block_traversal_and_non_images() {
        assert_eq!(
            parse_hc_local_image_uri("hc://local/file?path=%2Ftmp%2Fmy%20chart.png").as_deref(),
            Some("/tmp/my chart.png")
        );
        assert!(parse_hc_local_image_uri("hc://app/viewer.css").is_none());

        let picture = "hc://local/card?turn=7&widget=my%20recipe&rev=9f2c&view=2";
        assert!(parse_hc_local_image_uri(picture).is_none());
        assert_eq!(
            parse_card_picture_uri(picture),
            Some(stream::CardPictureRequest {
                turn_id: 7,
                widget_id: "my recipe".to_string(),
                rev: "9f2c".to_string(),
                etag: None,
            })
        );
        for other in [
            "hc://local/file?path=a.jpg",
            "hc://local/card?turn=7&widget=recipe",
            "hc://local/card?turn=x&widget=recipe&rev=9f2c",
        ] {
            assert!(parse_card_picture_uri(other).is_none(), "{other}");
        }

        let base = Path::new("/tmp/hc-assets");
        assert_eq!(
            safe_join_asset(base, "fonts/Euler-Math.otf").as_deref(),
            Some(Path::new("/tmp/hc-assets/fonts/Euler-Math.otf"))
        );
        assert_eq!(mime_for_path("fonts/Euler-Math.otf"), "font/otf");
        assert_eq!(mime_for_path("scenes/rain.webp"), "image/webp");
        assert!(safe_join_asset(base, "../Cargo.toml").is_none());
        assert!(safe_join_asset(base, "/etc/passwd").is_none());

        let dir = std::env::temp_dir().join(format!(
            "hc-viewer-core-img-{}-{}",
            std::process::id(),
            TOKEN_FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let vault = dir.join("vault");
        let att = vault.join("attachments");
        std::fs::create_dir_all(&att).unwrap();
        let img = att.join("shot.png");
        std::fs::write(&img, b"\x89PNG\r\n\x1a\n").unwrap();
        let txt = dir.join("secret.txt");
        std::fs::write(&txt, b"nope").unwrap();
        let evil_link = att.join("evil.png");
        std::os::unix::fs::symlink(&txt, &evil_link).unwrap();

        let (resolved, mime) =
            resolve_local_image_path("attachments/shot.png", Some(&vault), Some(&dir))
                .expect("valid vault image");
        assert_eq!(mime, "image/png");
        assert_eq!(resolved, std::fs::canonicalize(&img).unwrap());
        assert!(
            resolve_local_image_path(evil_link.to_str().unwrap(), Some(&vault), Some(&dir))
                .is_none()
        );
        assert!(resolve_local_image_path("../secret.txt", Some(&vault), Some(&dir)).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn formats_profiles_day_plan_prompts_inline_json_and_live_overlay() {
        let mut cfg = Config::default();
        cfg.profiles.insert("fast".to_string(), Profile::default());
        cfg.profiles
            .insert("notify-email".to_string(), Profile::default());
        let custom = Profile {
            thinking_label: Some("Analyzing...".to_string()),
            ..Default::default()
        };
        cfg.profiles.insert("research".to_string(), custom);

        let profiles = build_available_profiles(&cfg);
        assert!(profiles.contains(&"fast".to_string()));
        assert!(profiles.contains(&"research".to_string()));
        assert!(!profiles.contains(&"notify-email".to_string()));

        let labels = build_profile_thinking_labels(&cfg);
        assert_eq!(
            labels.get("research").map(String::as_str),
            Some("Analyzing...")
        );
        assert_eq!(
            labels.get("deep").map(String::as_str),
            Some("Pondering hard…")
        );
        assert_eq!(
            labels.get("carbon").map(String::as_str),
            Some("Diving deep into this rabbit hole…")
        );
        assert_eq!(format_window_title(""), "Hey Computer");
        assert_eq!(format_window_title("Hey Computer"), "Hey Computer");
        assert_eq!(
            format_window_title("Morning Brief"),
            "Hey Computer — Morning Brief"
        );

        let draft = format_day_plan_draft_reply_prompt(&json!({
            "sender": "Robin",
            "channel": "Slack",
            "summary": "Review PR"
        }));
        assert!(draft.contains("**Sender:** Robin"));
        assert!(loader::is_synthetic_system_prompt(&draft));

        let outreach = format_day_plan_draft_reply_prompt(&json!({
            "sender": "Markus",
            "channel": "WhatsApp",
            "kind": "outreach",
            "summary": "Wish Merry Christmas"
        }));
        assert!(outreach.contains("outreach nudge"));
        assert!(outreach.contains("**Status:** Reach out"));

        let followup = format_day_plan_draft_reply_prompt(&json!({
            "sender": "Raheel",
            "channel": "Slack",
            "kind": "follow_up",
            "summary": "No answer yet on Jan demo slot"
        }));
        assert!(followup.contains("follow-up message"));
        assert!(followup.contains("**Status:** Follow up"));

        let confirm = format_day_plan_confirm_prompt(
            &json!({
                "date": "2026-12-21",
                "mode": "workday",
                "checkins": [
                    { "id": "past", "time": "09:00", "label": "Morning", "selected": true },
                    { "id": "future", "time": "16:30", "label": "Wrap", "selected": true }
                ]
            }),
            ("2026-12-21", 12, 0),
        );
        assert!(confirm.contains("day-plan-checkin-future"));
        assert!(!confirm.contains("day-plan-checkin-past"));
        assert!(loader::is_synthetic_system_prompt(&confirm));

        let escaped = escape_json_for_inline_script(r#"{"x":"</script>\u2028"}"#);
        assert!(!escaped.contains("</script>"));
        assert!(escaped.contains("\\u003c/script\\u003e"));

        let html =
            build_shell_html_with_nonce("{}", "auto", "dark", true, None, true, "0123456789abcdef");
        assert!(html.contains("script-src 'self' hc://app 'nonce-0123456789abcdef'"));
        assert!(html.contains("data-resolved-theme=\"dark\" data-glass"));
        assert!(html.contains("<title>Hey Computer</title>"));
        // Without a palette the stylesheet decides.
        assert!(!html.contains(" style=\""));

        let pal = palette::parse_palette_json(r##"{"primary_hex":"#597805"}"##).expect("a palette");
        let html = build_shell_html("{}", "auto", "dark", true, Some(&pal), true);
        let style = html
            .split_once(" style=\"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .expect("the style of <html>")
            .0;
        let mut expected = format!(
            "--primary-light: {}; --primary-dark: {};",
            pal.primary_light, pal.primary_dark
        );
        for (name, value) in pal.material_roles() {
            expected.push_str(&format!(" {name}: {value};"));
        }
        assert_eq!(style, expected);
        assert!(html.contains(r#"<script type="application/json" id="hc-copy">"#));

        let mut feed = loader::ViewerHistoryFeed {
            active_threads: vec![
                loader::ViewerActiveThread {
                    id: "turn-10".to_string(),
                    turn_id: 10,
                    conversation_id: 10,
                    lane: "thread".to_string(),
                    status: "running".to_string(),
                    profile: "deep".to_string(),
                    project_slug: None,
                    elapsed_secs: 5,
                    title: "Coding task".to_string(),
                    request: "Fix bug".to_string(),
                    latest_status: None,
                    pending_question: None,
                    created_at: "2026-12-21 10:00".to_string(),
                    is_stt: false,
                },
                loader::ViewerActiveThread {
                    id: "turn-11".to_string(),
                    turn_id: 11,
                    conversation_id: 11,
                    lane: "thread".to_string(),
                    status: "running".to_string(),
                    profile: "fast".to_string(),
                    project_slug: None,
                    elapsed_secs: 2,
                    title: "Question task".to_string(),
                    request: "Deploy?".to_string(),
                    latest_status: None,
                    pending_question: None,
                    created_at: "2026-12-21 10:01".to_string(),
                    is_stt: false,
                },
            ],
            items: Vec::new(),
            problem: None,
        };
        let live = vec![
            ActiveThreadSummary {
                turn_id: 10,
                conversation_id: 10,
                status: ThreadRunState::WaitingCoding,
                latest_status: Some("Waiting on coding session".to_string()),
                pending_question: None,
                profile: Some("deep".to_string()),
                project_slug: None,
                title: "Coding task".to_string(),
                elapsed_secs: 6.0,
                queued_followups: 0,
            },
            ActiveThreadSummary {
                turn_id: 11,
                conversation_id: 11,
                status: ThreadRunState::NeedsAttention,
                latest_status: None,
                pending_question: Some(PendingQuestion {
                    question: "Proceed?".to_string(),
                    kind: QuestionKind::YesNo,
                    asked_at_ms: 1000,
                }),
                profile: Some("fast".to_string()),
                project_slug: None,
                title: "Question task".to_string(),
                elapsed_secs: 3.0,
                queued_followups: 0,
            },
        ];
        overlay_live_active_thread_statuses(&mut feed, &live);
        assert_eq!(feed.active_threads[0].turn_id, 11);
        assert_eq!(feed.active_threads[0].status, "needs_attention");
        assert_eq!(feed.active_threads[1].turn_id, 10);
        assert_eq!(feed.active_threads[1].status, "waiting_coding");

        let (turn, ev) = build_live_completed_turn(&LiveCompletedTurnInput {
            id: 42,
            conversation_id: 40,
            prompt_for_ui: "Hello",
            hide_prompt: false,
            markdown: "World",
            html: "<p>World</p>",
            segments: None,
            widgets: &[],
            denied: &[],
            profile: Some("fast"),
            project_slug: None,
            status_notes: &[],
            duration_ms: 120,
            created_at: "2026-12-21 12:00",
            drop_cap: false,
            is_morning_brief: true,
            activated_day_plan_dates: &[],
        });
        assert!(turn.is_morning_brief);
        assert_eq!(ev["isMorningBrief"], true);
        assert_eq!(ev["wordCount"], 1);
        assert!(ev.get("segments").is_none());
        assert_eq!(turn.turn_id, Some(42));
        assert_eq!(turn.badge, "fast");
        assert_eq!(ev["type"], "stream_done");
        assert_eq!(ev["turnId"], 42);
    }
}
