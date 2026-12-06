//! Fast (`< 30 ms`) unified coding-CLI session discovery across Claude Code
//! (`~/.claude`), Antigravity CLI (`~/.gemini/antigravity-cli`), live `tmux`
//! panes, `/proc`, and `hey-computer`'s managed `coding_sessions` table.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, UNIX_EPOCH};

use anyhow::Result;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::coding::driver::CodingCli;
use crate::store::{self, CodingSessionOwner, CodingSessionRecord, CodingSessionStatus};

/// Real ASCII Unit Separator (`0x1f`) used in `tmux list-panes -F`.
pub const TMUX_FIELD_SEP: &str = "\x1f";

/// Exact `tmux list-panes -a -F` format string delimited by ASCII `0x1f`.
pub const TMUX_LIST_PANES_FORMAT: &str = "#{session_id}\x1f#{session_name}\x1f#{session_attached}\x1f#{window_id}\x1f#{window_index}\x1f#{window_name}\x1f#{pane_id}\x1f#{pane_pid}\x1f#{pane_current_command}\x1f#{pane_current_path}\x1f#{pane_title}";

const CLAUDE_TAIL_READ_BYTES: u64 = 65_536;
const CLAUDE_HEAD_FALLBACK_BYTES: usize = 16_384;
const AGY_DB_BUSY_TIMEOUT: Duration = Duration::from_millis(100);
const MAX_PPID_WALK_DEPTH: usize = 32;

/// One live `tmux` pane discovered via `tmux list-panes -a`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TmuxPane {
    pub session_id: String,
    pub session_name: String,
    pub session_attached: bool,
    pub window_id: String,
    pub window_index: u32,
    pub window_name: String,
    pub pane_id: String,
    pub pane_pid: u32,
    pub pane_current_command: String,
    pub pane_current_path: String,
    pub pane_title: String,
}

/// High-level lifecycle status reported by unified discovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveredSessionStatus {
    Running,
    Idle,
    Background,
    HandedOff,
    NeedsAttention,
    Stopped,
    Failed,
}

/// Managed orchestration metadata merged from `hey-computer`'s `coding_sessions` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedSessionMeta {
    pub id: String,
    pub owner: CodingSessionOwner,
    pub status: CodingSessionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_summary: String,
    #[serde(default)]
    pub handback_requested: bool,
}

/// Unified coding session entry returned by [`discover_coding_sessions`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredCodingSession {
    pub cli: CodingCli,
    pub session_id: String,
    pub title: String,
    pub cwd: String,
    pub status: DiscoveredSessionStatus,
    pub is_live: bool,
    #[serde(default)]
    pub is_background_job: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg_job_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux_session_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux_window_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux_window_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux_pane_id: Option<String>,
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed: Option<ManagedSessionMeta>,
}

/// Selected fields parsed from `/proc/<pid>/stat` after the last `)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcStatInfo {
    /// Field 4 (`ppid`).
    pub ppid: u32,
    /// Field 22 (`starttime`, clock ticks since boot).
    pub starttime: u64,
}

/// Metadata extracted from a Claude Code `<uuid>.jsonl` transcript using a 64 KB tail seek.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ClaudeJsonlMeta {
    pub custom_title: Option<String>,
    pub ai_title: Option<String>,
    pub last_prompt: Option<String>,
    pub cwd: Option<String>,
}

/// Resolve `TMUX_TMPDIR` for the user's active tmux server:
/// 1. Explicit `TMUX_TMPDIR` env var (when non-empty).
/// 2. `$XDG_RUNTIME_DIR` if `$XDG_RUNTIME_DIR/tmux-<uid>/default` socket exists.
/// 3. `/run/user/<uid>` if `/run/user/<uid>/tmux-<uid>/default` socket exists.
pub fn resolve_tmux_tmpdir() -> Option<PathBuf> {
    let env_tmpdir = std::env::var_os("TMUX_TMPDIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let xdg_runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    // SAFETY: geteuid cannot fail and touches no memory.
    let uid = unsafe { libc::geteuid() };
    resolve_tmux_tmpdir_with(env_tmpdir.as_deref(), xdg_runtime.as_deref(), uid)
}

/// Testable core of [`resolve_tmux_tmpdir`].
pub fn resolve_tmux_tmpdir_with(
    env_tmpdir: Option<&Path>,
    xdg_runtime_dir: Option<&Path>,
    uid: u32,
) -> Option<PathBuf> {
    if let Some(dir) = env_tmpdir
        && !dir.as_os_str().is_empty()
    {
        return Some(dir.to_path_buf());
    }
    if let Some(xdg) = xdg_runtime_dir
        && !xdg.as_os_str().is_empty()
        && has_tmux_default_socket(xdg, uid)
    {
        return Some(xdg.to_path_buf());
    }
    let run_user = PathBuf::from(format!("/run/user/{uid}"));
    if has_tmux_default_socket(&run_user, uid) {
        return Some(run_user);
    }
    None
}

fn has_tmux_default_socket(base_dir: &Path, uid: u32) -> bool {
    let sock = base_dir.join(format!("tmux-{uid}")).join("default");
    match fs::symlink_metadata(&sock) {
        Ok(meta) => meta.file_type().is_socket() && meta.uid() == uid,
        Err(_) => false,
    }
}

/// Build a `tmux` [`Command`] configured with the resolved `TMUX_TMPDIR`.
pub(crate) fn tmux_command() -> Command {
    let mut cmd = Command::new("tmux");
    if let Some(tmpdir) = resolve_tmux_tmpdir() {
        cmd.env("TMUX_TMPDIR", tmpdir);
    }
    cmd
}

/// Enumerate all live tmux panes across every session on the user's tmux server.
pub fn list_tmux_panes() -> Vec<TmuxPane> {
    let output = tmux_command()
        .args(["list-panes", "-a", "-F", TMUX_LIST_PANES_FORMAT])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_tmux_panes_output(&stdout)
}

/// Parse `\x1f`-delimited `tmux list-panes -a -F` output into [`TmuxPane`] rows.
pub fn parse_tmux_panes_output(output: &str) -> Vec<TmuxPane> {
    let mut panes = Vec::new();
    for line in output.lines() {
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\x1f').collect();
        if fields.len() < 11 {
            continue;
        }
        let session_attached = fields[2].trim().parse::<u32>().unwrap_or(0) > 0;
        let window_index = fields[4].trim().parse::<u32>().unwrap_or(0);
        let pane_pid = fields[7].trim().parse::<u32>().unwrap_or(0);
        panes.push(TmuxPane {
            session_id: fields[0].to_string(),
            session_name: fields[1].to_string(),
            session_attached,
            window_id: fields[3].to_string(),
            window_index,
            window_name: fields[5].to_string(),
            pane_id: fields[6].to_string(),
            pane_pid,
            pane_current_command: fields[8].to_string(),
            pane_current_path: fields[9].to_string(),
            pane_title: fields[10].to_string(),
        });
    }
    panes
}

/// Parse `/proc/<pid>/stat` safely by locating the **last `)`** so spaces or
/// parentheses inside `comm` never shift field indices.
///
/// Field 4 (`ppid`) is token index 1 after `)`; field 22 (`starttime`) is token
/// index 19 after `)`.
pub fn parse_proc_stat(stat_content: &str) -> Option<ProcStatInfo> {
    let rparen = stat_content.rfind(')')?;
    let after = stat_content.get(rparen + 1..)?.trim();
    let mut tokens = after.split_ascii_whitespace();
    let _state = tokens.next()?; // field 3
    let ppid = tokens.next()?.parse::<u32>().ok()?; // field 4
    // Advance fields 5..=21 (17 tokens) to reach field 22 (`starttime`).
    let starttime = tokens.nth(17)?.parse::<u64>().ok()?;
    Some(ProcStatInfo { ppid, starttime })
}

/// Read and parse `/proc/<pid>/stat` under `proc_root`.
pub fn read_proc_stat(proc_root: &Path, pid: u32) -> Option<ProcStatInfo> {
    let path = proc_root.join(pid.to_string()).join("stat");
    let content = fs::read_to_string(path).ok()?;
    parse_proc_stat(&content)
}

/// Walk `ppid` ancestors starting from `pid` until a live tmux pane's `pane_pid`
/// matches.
pub fn walk_ppid_to_tmux_pane<'a>(
    proc_root: &Path,
    pid: u32,
    panes: &'a [TmuxPane],
) -> Option<&'a TmuxPane> {
    let by_pid: HashMap<u32, &'a TmuxPane> = panes
        .iter()
        .filter(|p| p.pane_pid > 0)
        .map(|p| (p.pane_pid, p))
        .collect();
    let mut current = pid;
    let mut seen = HashSet::new();
    for _ in 0..MAX_PPID_WALK_DEPTH {
        if current <= 1 || !seen.insert(current) {
            break;
        }
        if let Some(pane) = by_pid.get(&current) {
            return Some(*pane);
        }
        let Some(info) = read_proc_stat(proc_root, current) else {
            break;
        };
        current = info.ppid;
    }
    None
}

/// Extract a tmux `%pane_id` from Claude Code's `"tmux"` session field (for
/// example `"0:@11.%11"` → `"%11"`), ignoring stale session/window prefixes.
pub fn extract_tmux_pane_id(tmux_field: &str) -> Option<String> {
    let idx = tmux_field.rfind('%')?;
    let rest = &tmux_field[idx + 1..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        Some(format!("%{digits}"))
    }
}

/// Strip leading decorative symbols / spinner glyphs from a tmux `pane_title`
/// (e.g. `✳ Fix login`, `⠋ Working...`) and discard generic shell/program titles.
pub fn clean_tmux_pane_title(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    loop {
        let ch = s.chars().next()?;
        let is_prefix_glyph = matches!(
            ch,
            '✳' | '✦' | '●' | '○' | '◌' | '◉' | '◆' | '◇' | '▶' | '▸' | '⏳' | '🤖'
        ) || ('\u{2800}'..='\u{28FF}').contains(&ch);
        if is_prefix_glyph {
            s = s[ch.len_utf8()..].trim_start();
        } else {
            break;
        }
    }
    let cleaned = s.trim();
    if cleaned.is_empty() {
        return None;
    }
    let lower = cleaned.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "zsh" | "bash" | "sh" | "fish" | "claude" | ".claude-wrapped" | "agy" | "claude code"
    ) {
        return None;
    }
    Some(cleaned.to_string())
}

/// Heuristic detecting Claude Code's auto-derived session names like `nixconfig-e5`
/// or `hey-computer-3a1f` (`<dir-slug>-<2..6 hex chars>`) so better titles win.
pub fn is_derived_claude_name(name: &str, cwd: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return true;
    }
    let Some((prefix, suffix)) = trimmed.rsplit_once('-') else {
        return false;
    };
    if !(2..=6).contains(&suffix.len()) || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let base = Path::new(cwd)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if base.is_empty() {
        return false;
    }
    let norm = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    norm(prefix) == norm(&base)
}

/// Extract `custom-title`, `ai-title`, `last-prompt`, and `cwd` from a Claude
/// Code `<uuid>.jsonl` file using a **64 KB tail seek** (dropping any partial
/// first line when seeking past byte 0), falling back to the first 16 KB for
/// `cwd` when absent from the tail.
pub fn extract_claude_jsonl_meta(path: &Path) -> ClaudeJsonlMeta {
    let mut meta = ClaudeJsonlMeta::default();
    let Ok(mut file) = File::open(path) else {
        return meta;
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return meta;
    };
    if len == 0 {
        return meta;
    }

    let offset = len.saturating_sub(CLAUDE_TAIL_READ_BYTES);
    if offset > 0 && file.seek(SeekFrom::Start(offset)).is_err() {
        return meta;
    }
    let mut tail_buf = Vec::with_capacity((len - offset).min(CLAUDE_TAIL_READ_BYTES) as usize);
    if file.read_to_end(&mut tail_buf).is_err() {
        return meta;
    }

    let tail_slice = if offset > 0 {
        match tail_buf.iter().position(|&b| b == b'\n') {
            Some(pos) => &tail_buf[pos + 1..],
            None => &[][..],
        }
    } else {
        &tail_buf[..]
    };
    let tail_text = String::from_utf8_lossy(tail_slice);
    scan_claude_jsonl_lines_rev(&tail_text, &mut meta);

    // Fallback to first 16 KB if `cwd` (or `last_prompt`) wasn't present in the 64 KB tail.
    if (meta.cwd.is_none() || meta.last_prompt.is_none())
        && offset > 0
        && file.seek(SeekFrom::Start(0)).is_ok()
    {
        let mut head_buf = vec![0u8; CLAUDE_HEAD_FALLBACK_BYTES.min(len as usize)];
        if let Ok(n) = file.read(&mut head_buf) {
            head_buf.truncate(n);
            let head_text = String::from_utf8_lossy(&head_buf);
            scan_claude_jsonl_head(&head_text, &mut meta);
        }
    }

    meta
}

fn scan_claude_jsonl_lines_rev(text: &str, meta: &mut ClaudeJsonlMeta) {
    for line in text.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(obj) = val.as_object() else {
            continue;
        };

        if meta.cwd.is_none()
            && let Some(cwd) = obj
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            meta.cwd = Some(cwd.to_string());
        }

        match obj.get("type").and_then(Value::as_str) {
            Some("custom-title") if meta.custom_title.is_none() => {
                if let Some(t) = obj
                    .get("customTitle")
                    .or_else(|| obj.get("title"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    meta.custom_title = Some(t.to_string());
                }
            }
            Some("ai-title") if meta.ai_title.is_none() => {
                if let Some(t) = obj
                    .get("aiTitle")
                    .or_else(|| obj.get("title"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    meta.ai_title = Some(t.to_string());
                }
            }
            Some("last-prompt") if meta.last_prompt.is_none() => {
                if let Some(p) = obj
                    .get("lastPrompt")
                    .or_else(|| obj.get("prompt"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    meta.last_prompt = Some(collapse_single_line(p, 120));
                }
            }
            _ => {}
        }

        if meta.custom_title.is_some()
            && meta.ai_title.is_some()
            && meta.last_prompt.is_some()
            && meta.cwd.is_some()
        {
            break;
        }
    }
}

fn scan_claude_jsonl_head(text: &str, meta: &mut ClaudeJsonlMeta) {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(obj) = val.as_object() else {
            continue;
        };
        if meta.cwd.is_none()
            && let Some(cwd) = obj
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            meta.cwd = Some(cwd.to_string());
        }
        if meta.last_prompt.is_none()
            && obj.get("type").and_then(Value::as_str) == Some("user")
            && let Some(prompt) = extract_claude_message_text(obj.get("message"))
        {
            meta.last_prompt = Some(collapse_single_line(&prompt, 120));
        }
        if meta.cwd.is_some() && meta.last_prompt.is_some() {
            break;
        }
    }
}

fn extract_claude_message_text(message: Option<&Value>) -> Option<String> {
    let msg = message?;
    let content = msg.get("content")?;
    if let Some(s) = content.as_str() {
        let t = s.trim();
        return (!t.is_empty()).then(|| t.to_string());
    }
    if let Some(arr) = content.as_array() {
        let mut out = String::new();
        for item in arr {
            if item.get("type").and_then(Value::as_str) == Some("text")
                && let Some(t) = item.get("text").and_then(Value::as_str)
            {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(t.trim());
            }
        }
        let t = out.trim();
        return (!t.is_empty()).then(|| t.to_string());
    }
    None
}

/// Strip `file://` or `file://localhost/` from a workspace URI and percent-decode UTF-8.
pub fn decode_file_uri(uri: &str) -> String {
    let stripped = uri
        .strip_prefix("file://localhost")
        .or_else(|| uri.strip_prefix("file://"))
        .unwrap_or(uri);
    percent_decode_utf8(stripped)
}

/// Percent-decode `%XX` sequences into a UTF-8 string (lossy on invalid UTF-8).
pub fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Parse a custom `title:"..."` field from an Antigravity `annotations/<uuid>.pbtxt`
/// file, unescaping `\"`, `\\`, `\n`, `\t`, and protobuf octal escapes.
pub fn parse_pbtxt_title(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("title:") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(after_quote) = rest.strip_prefix('"') else {
            continue;
        };
        let mut bytes = Vec::with_capacity(after_quote.len());
        let raw = after_quote.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            match raw[i] {
                b'"' => {
                    let decoded = String::from_utf8_lossy(&bytes).trim().to_string();
                    return (!decoded.is_empty()).then_some(decoded);
                }
                b'\\' if i + 1 < raw.len() => {
                    i += 1;
                    match raw[i] {
                        b'"' => bytes.push(b'"'),
                        b'\\' => bytes.push(b'\\'),
                        b'n' => bytes.push(b'\n'),
                        b'r' => bytes.push(b'\r'),
                        b't' => bytes.push(b'\t'),
                        b'0'..=b'7' => {
                            // Up to 3 octal digits (protobuf text format UTF-8 byte escape).
                            let mut val = (raw[i] - b'0') as u16;
                            for _ in 0..2 {
                                if i + 1 < raw.len() && (b'0'..=b'7').contains(&raw[i + 1]) {
                                    i += 1;
                                    val = (val << 3) | ((raw[i] - b'0') as u16);
                                } else {
                                    break;
                                }
                            }
                            bytes.push((val & 0xFF) as u8);
                        }
                        other => bytes.push(other),
                    }
                    i += 1;
                }
                b => {
                    bytes.push(b);
                    i += 1;
                }
            }
        }
    }
    None
}

/// Discover live and historical coding sessions across Claude Code, Antigravity CLI,
/// live `tmux` panes, and `hey-computer`'s `coding_sessions` table.
///
/// Live/running sessions are pinned at the top (most recent first), followed by
/// stopped/historical sessions sorted by `updated_at_ms DESC`.
pub fn discover_coding_sessions(
    state_dir: &Path,
    limit: usize,
    query: Option<&str>,
) -> Result<Vec<DiscoveredCodingSession>> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let claude_dir = home.join(".claude");
    let agy_dir = home.join(".gemini").join("antigravity-cli");
    let tmux_panes = list_tmux_panes();
    let managed = store::list_coding_sessions(state_dir, None, true).unwrap_or_default();

    discover_coding_sessions_with(
        &claude_dir,
        &agy_dir,
        Path::new("/proc"),
        &tmux_panes,
        &managed,
        limit,
        query,
    )
}

/// Testable core of [`discover_coding_sessions`] with injectable roots and snapshots.
pub fn discover_coding_sessions_with(
    claude_dir: &Path,
    agy_dir: &Path,
    proc_root: &Path,
    tmux_panes: &[TmuxPane],
    managed_records: &[CodingSessionRecord],
    limit: usize,
    query: Option<&str>,
) -> Result<Vec<DiscoveredCodingSession>> {
    let scan_cap = limit.saturating_mul(2).max(100);
    let mut sessions = Vec::new();

    // 1. Claude Code sessions (live + bg jobs + historical JSONL)
    sessions.extend(discover_claude_sessions(
        claude_dir, proc_root, tmux_panes, scan_cap,
    ));

    // 2. Antigravity CLI sessions (`conversation_summaries.db` + `.pbtxt` + `/proc` presence lock)
    sessions.extend(discover_agy_sessions(
        agy_dir, proc_root, tmux_panes, scan_cap,
    ));

    // 3. Merge managed `coding_sessions` metadata from `history.db`,
    //    corroborating active orchestrator state against live driver processes.
    let live_driver_ids = scan_live_orchestrated_driver_ids(proc_root);
    merge_managed_sessions(&mut sessions, managed_records, &live_driver_ids);

    // 4. Optional case-insensitive query filter
    if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
        let needle = q.to_ascii_lowercase();
        sessions.retain(|s| matches_query(s, &needle));
    }

    // 5. Sort: live/running pinned at top (most recent first), then stopped by updated_at_ms DESC
    sessions.sort_by(|a, b| {
        b.is_live
            .cmp(&a.is_live)
            .then_with(|| status_rank(a.status).cmp(&status_rank(b.status)))
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.session_id.cmp(&b.session_id))
    });

    if limit > 0 && sessions.len() > limit {
        sessions.truncate(limit);
    }

    Ok(sessions)
}

fn status_rank(status: DiscoveredSessionStatus) -> u8 {
    match status {
        DiscoveredSessionStatus::NeedsAttention => 0,
        DiscoveredSessionStatus::Running => 1,
        DiscoveredSessionStatus::HandedOff => 2,
        DiscoveredSessionStatus::Background => 3,
        DiscoveredSessionStatus::Idle => 4,
        DiscoveredSessionStatus::Stopped => 5,
        DiscoveredSessionStatus::Failed => 6,
    }
}

fn matches_query(s: &DiscoveredCodingSession, needle_lower: &str) -> bool {
    let fields: [Option<&str>; 8] = [
        Some(s.cli.as_str()),
        Some(s.session_id.as_str()),
        Some(s.title.as_str()),
        Some(s.cwd.as_str()),
        s.project_slug.as_deref(),
        s.tmux_session_name.as_deref(),
        s.tmux_window_name.as_deref(),
        s.managed.as_ref().map(|m| m.id.as_str()),
    ];
    fields
        .into_iter()
        .flatten()
        .any(|f| f.to_ascii_lowercase().contains(needle_lower))
}

// ---------------------------------------------------------------------------
// Claude Code discovery (`~/.claude`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct LiveClaudeSession {
    pid: u32,
    cwd: String,
    name: Option<String>,
    started_at_ms: i64,
    tmux_pane: Option<TmuxPane>,
}

#[derive(Debug, Clone)]
struct ClaudeBgJob {
    daemon_short: String,
    cwd: String,
    name: Option<String>,
    detail: Option<String>,
    is_live: bool,
    updated_at_ms: i64,
}

#[derive(Debug, Default)]
struct HistoryFallback {
    cwd: Option<String>,
    display: Option<String>,
    timestamp_ms: i64,
}

fn discover_claude_sessions(
    claude_dir: &Path,
    proc_root: &Path,
    tmux_panes: &[TmuxPane],
    scan_cap: usize,
) -> Vec<DiscoveredCodingSession> {
    if !claude_dir.exists() {
        return Vec::new();
    }

    let pane_by_id: HashMap<&str, &TmuxPane> =
        tmux_panes.iter().map(|p| (p.pane_id.as_str(), p)).collect();

    // 1. Live interactive sessions (`~/.claude/sessions/*.json`, skip `*.key`)
    let mut live_by_id: HashMap<String, LiveClaudeSession> = HashMap::new();
    if let Ok(entries) = fs::read_dir(claude_dir.join("sessions")) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.ends_with(".json") || name.ends_with(".key") {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let Some(pid) = val
                .get("pid")
                .and_then(Value::as_u64)
                .and_then(|p| u32::try_from(p).ok())
            else {
                continue;
            };
            let Some(session_id) = val
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
            else {
                continue;
            };
            // Verify liveness via /proc/<pid>/stat field 22 == procStart
            let Some(stat) = read_proc_stat(proc_root, pid) else {
                continue;
            };
            if let Some(expected_start) = val.get("procStart").and_then(Value::as_u64)
                && stat.starttime != expected_start
            {
                continue;
            }
            let cwd = val
                .get("cwd")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let sess_name = val
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let started_at_ms = val
                .get("startedAt")
                .and_then(Value::as_i64)
                .unwrap_or_else(|| file_mtime_ms(&path));

            let pane = val
                .get("tmux")
                .and_then(Value::as_str)
                .and_then(extract_tmux_pane_id)
                .and_then(|pid_str| pane_by_id.get(pid_str.as_str()).copied())
                .or_else(|| walk_ppid_to_tmux_pane(proc_root, pid, tmux_panes))
                .cloned();

            live_by_id.insert(
                session_id,
                LiveClaudeSession {
                    pid,
                    cwd,
                    name: sess_name,
                    started_at_ms,
                    tmux_pane: pane,
                },
            );
        }
    }

    // 2. Background jobs (`~/.claude/jobs/*/state.json`, skip `pins.json`)
    let mut bg_by_id: HashMap<String, ClaudeBgJob> = HashMap::new();
    if let Ok(entries) = fs::read_dir(claude_dir.join("jobs")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let state_path = path.join("state.json");
            let Ok(raw) = fs::read_to_string(&state_path) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let dir_short = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            let daemon_short = val
                .get("daemonShort")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or(dir_short);
            let session_id = val
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| daemon_short.clone());
            let state_str = val
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_live = matches!(
                state_str.as_str(),
                "running" | "working" | "waiting" | "active" | "starting" | "pending"
            );
            let cwd = val
                .get("cwd")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let name = val
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let detail = val
                .get("detail")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let updated_at_ms = val
                .get("updatedAt")
                .and_then(Value::as_i64)
                .unwrap_or_else(|| file_mtime_ms(&state_path));

            bg_by_id.insert(
                session_id,
                ClaudeBgJob {
                    daemon_short,
                    cwd,
                    name,
                    detail,
                    is_live,
                    updated_at_ms,
                },
            );
        }
    }

    // 3. Scan `~/.claude/projects/<dir>/<uuid>.jsonl` strictly at depth 2 (NEVER recurse!)
    let mut jsonl_files: Vec<(String, PathBuf, i64)> = Vec::new();
    if let Ok(proj_dirs) = fs::read_dir(claude_dir.join("projects")) {
        for proj_entry in proj_dirs.flatten() {
            let proj_path = proj_entry.path();
            if !proj_path.is_dir() {
                continue;
            }
            let Ok(files) = fs::read_dir(&proj_path) else {
                continue;
            };
            for file_entry in files.flatten() {
                let file_path = file_entry.path();
                let Ok(meta) = file_entry.metadata() else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                let Some(fname) = file_path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let Some(stem) = fname.strip_suffix(".jsonl") else {
                    continue;
                };
                if stem.is_empty() {
                    continue;
                }
                let mtime_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                jsonl_files.push((stem.to_string(), file_path, mtime_ms));
            }
        }
    }

    jsonl_files.sort_by_key(|a| std::cmp::Reverse(a.2));

    // Keep top `scan_cap` PLUS any JSONL matching a currently live session or bg job.
    let mut selected_jsonl: Vec<(String, PathBuf, i64)> = Vec::with_capacity(scan_cap + 16);
    let mut seen_ids: HashSet<String> = HashSet::new();
    for (idx, item) in jsonl_files.into_iter().enumerate() {
        let keep =
            idx < scan_cap || live_by_id.contains_key(&item.0) || bg_by_id.contains_key(&item.0);
        if keep && seen_ids.insert(item.0.clone()) {
            selected_jsonl.push(item);
        }
    }

    // 4. Read `~/.claude/history.jsonl` fallback map (~2 ms)
    let history_map = read_claude_history_map(&claude_dir.join("history.jsonl"));

    let mut out = Vec::new();
    let mut emitted: HashSet<String> = HashSet::new();

    for (session_id, path, mtime_ms) in selected_jsonl {
        let meta = extract_claude_jsonl_meta(&path);
        let live = live_by_id.get(&session_id);
        let bg = bg_by_id.get(&session_id);
        let hist = history_map.get(&session_id);

        let cwd = live
            .map(|l| l.cwd.as_str())
            .filter(|s| !s.is_empty())
            .or(meta.cwd.as_deref())
            .or_else(|| bg.map(|b| b.cwd.as_str()).filter(|s| !s.is_empty()))
            .or_else(|| hist.and_then(|h| h.cwd.as_deref()))
            .or_else(|| {
                live.and_then(|l| l.tmux_pane.as_ref())
                    .map(|p| p.pane_current_path.as_str())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_default()
            .to_string();

        let pane = live.and_then(|l| l.tmux_pane.as_ref());
        let title = pick_claude_title(
            &meta,
            live.and_then(|l| l.name.as_deref()),
            pane.map(|p| p.pane_title.as_str()),
            bg.and_then(|b| b.name.as_deref().or(b.detail.as_deref())),
            hist.and_then(|h| h.display.as_deref()),
            &cwd,
            &session_id,
        );

        let (is_live, status, is_bg_job, bg_job_id) = if live.is_some() {
            (true, DiscoveredSessionStatus::Running, false, None)
        } else if let Some(b) = bg.filter(|b| b.is_live) {
            (
                true,
                DiscoveredSessionStatus::Background,
                true,
                Some(b.daemon_short.clone()),
            )
        } else {
            (false, DiscoveredSessionStatus::Stopped, false, None)
        };

        let updated_at_ms = mtime_ms
            .max(live.map(|l| l.started_at_ms).unwrap_or(0))
            .max(bg.map(|b| b.updated_at_ms).unwrap_or(0))
            .max(hist.map(|h| h.timestamp_ms).unwrap_or(0));

        emitted.insert(session_id.clone());
        out.push(DiscoveredCodingSession {
            cli: CodingCli::Claude,
            session_id,
            title,
            cwd,
            status,
            is_live,
            is_background_job: is_bg_job,
            bg_job_id,
            pid: live.map(|l| l.pid),
            tmux_session_id: pane.map(|p| p.session_id.clone()),
            tmux_session_name: pane.map(|p| p.session_name.clone()),
            tmux_window_id: pane.map(|p| p.window_id.clone()),
            tmux_window_name: pane.map(|p| p.window_name.clone()),
            tmux_pane_id: pane.map(|p| p.pane_id.clone()),
            updated_at_ms,
            project_slug: None,
            managed: None,
        });
    }

    // Emit any live interactive sessions that haven't flushed a `.jsonl` yet.
    for (session_id, live) in live_by_id {
        if !emitted.insert(session_id.clone()) {
            continue;
        }
        let pane = live.tmux_pane.as_ref();
        let cwd = if !live.cwd.is_empty() {
            live.cwd.clone()
        } else {
            pane.map(|p| p.pane_current_path.clone())
                .unwrap_or_default()
        };
        let hist = history_map.get(&session_id);
        let title = pick_claude_title(
            &ClaudeJsonlMeta::default(),
            live.name.as_deref(),
            pane.map(|p| p.pane_title.as_str()),
            None,
            hist.and_then(|h| h.display.as_deref()),
            &cwd,
            &session_id,
        );
        out.push(DiscoveredCodingSession {
            cli: CodingCli::Claude,
            session_id,
            title,
            cwd,
            status: DiscoveredSessionStatus::Running,
            is_live: true,
            is_background_job: false,
            bg_job_id: None,
            pid: Some(live.pid),
            tmux_session_id: pane.map(|p| p.session_id.clone()),
            tmux_session_name: pane.map(|p| p.session_name.clone()),
            tmux_window_id: pane.map(|p| p.window_id.clone()),
            tmux_window_name: pane.map(|p| p.window_name.clone()),
            tmux_pane_id: pane.map(|p| p.pane_id.clone()),
            updated_at_ms: live.started_at_ms,
            project_slug: None,
            managed: None,
        });
    }

    // Emit any live background jobs that had no matching `.jsonl` file yet.
    for (session_id, bg) in bg_by_id {
        if !bg.is_live || !emitted.insert(session_id.clone()) {
            continue;
        }
        let title = bg
            .name
            .or(bg.detail)
            .unwrap_or_else(|| fallback_title(&bg.cwd, &session_id));
        out.push(DiscoveredCodingSession {
            cli: CodingCli::Claude,
            session_id,
            title,
            cwd: bg.cwd,
            status: DiscoveredSessionStatus::Background,
            is_live: true,
            is_background_job: true,
            bg_job_id: Some(bg.daemon_short),
            pid: None,
            tmux_session_id: None,
            tmux_session_name: None,
            tmux_window_id: None,
            tmux_window_name: None,
            tmux_pane_id: None,
            updated_at_ms: bg.updated_at_ms,
            project_slug: None,
            managed: None,
        });
    }

    out
}

fn pick_claude_title(
    meta: &ClaudeJsonlMeta,
    live_session_name: Option<&str>,
    tmux_pane_title: Option<&str>,
    bg_name: Option<&str>,
    history_display: Option<&str>,
    cwd: &str,
    session_id: &str,
) -> String {
    // Priority: custom-title > ai-title > non-derived sessions/<pid>.json name >
    //           tmux pane_title (cleaned) > bg job name > last-prompt / history.jsonl
    if let Some(t) = meta.custom_title.as_deref().filter(|s| !s.is_empty()) {
        return collapse_single_line(t, 120);
    }
    if let Some(t) = meta.ai_title.as_deref().filter(|s| !s.is_empty()) {
        return collapse_single_line(t, 120);
    }
    if let Some(name) =
        live_session_name.filter(|s| !s.is_empty() && !is_derived_claude_name(s, cwd))
    {
        return collapse_single_line(name, 120);
    }
    if let Some(pane_title) = tmux_pane_title.and_then(clean_tmux_pane_title) {
        return collapse_single_line(&pane_title, 120);
    }
    if let Some(bg) = bg_name.filter(|s| !s.is_empty()) {
        return collapse_single_line(bg, 120);
    }
    if let Some(prompt) = meta.last_prompt.as_deref().filter(|s| !s.is_empty()) {
        return collapse_single_line(prompt, 120);
    }
    if let Some(disp) = history_display.filter(|s| !s.is_empty()) {
        return collapse_single_line(disp, 120);
    }
    fallback_title(cwd, session_id)
}

fn read_claude_history_map(path: &Path) -> HashMap<String, HistoryFallback> {
    let mut map: HashMap<String, HistoryFallback> = HashMap::new();
    let Ok(content) = fs::read_to_string(path) else {
        return map;
    };
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(sid) = val
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let ts = val.get("timestamp").and_then(Value::as_i64).unwrap_or(0);
        let entry = map.entry(sid.to_string()).or_default();
        if ts >= entry.timestamp_ms {
            entry.timestamp_ms = ts;
            if let Some(proj) = val
                .get("project")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                entry.cwd = Some(proj.to_string());
            }
            if let Some(disp) = val
                .get("display")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                entry.display = Some(disp.to_string());
            }
        }
    }
    map
}

// ---------------------------------------------------------------------------
// Antigravity CLI discovery (`~/.gemini/antigravity-cli`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct LiveAgyProcess {
    pid: u32,
    tmux_pane: Option<TmuxPane>,
}

fn discover_agy_sessions(
    agy_dir: &Path,
    proc_root: &Path,
    tmux_panes: &[TmuxPane],
    scan_cap: usize,
) -> Vec<DiscoveredCodingSession> {
    let db_path = agy_dir.join("conversation_summaries.db");
    if !db_path.is_file() {
        return Vec::new();
    }

    let Ok(conn) = open_agy_summaries_ro(&db_path) else {
        return Vec::new();
    };

    // Zero-ambiguity live `agy` → conversation UUID → tmux pane map via `/proc/<pid>/fd/*`
    let live_locks = scan_live_agy_presence_locks(proc_root, agy_dir, tmux_panes);

    let mut stmt = match conn.prepare(
        "SELECT conversation_id,
                title,
                preview,
                COALESCE(unixepoch(last_modified_time), 0),
                workspace_uris,
                status,
                not_fully_idle
         FROM conversation_summaries
         WHERE parent_conversation_id = ''
           AND app_data_dir IN ('', 'antigravity-cli')
         ORDER BY unixepoch(last_modified_time) DESC
         LIMIT ?1",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let rows = match stmt.query_map([scan_cap as i64], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, i64>(6).unwrap_or(0),
        ))
    }) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };

    let annotations_dir = agy_dir.join("annotations");
    let mut out = Vec::new();

    for row in rows.flatten() {
        let (conv_id, db_title, preview, mod_secs, workspace_uris, db_status, not_fully_idle) = row;
        if conv_id.is_empty() {
            continue;
        }
        let cwd = first_workspace_path(&workspace_uris).unwrap_or_default();

        // Check custom `/rename` title from `annotations/<uuid>.pbtxt` (top-N only).
        let pbtxt_title = fs::read_to_string(annotations_dir.join(format!("{conv_id}.pbtxt")))
            .ok()
            .and_then(|raw| parse_pbtxt_title(&raw));

        let title = pbtxt_title
            .or_else(|| {
                let t = db_title.trim();
                (!t.is_empty()).then(|| collapse_single_line(t, 120))
            })
            .or_else(|| {
                let p = preview.trim();
                (!p.is_empty()).then(|| collapse_single_line(p, 120))
            })
            .unwrap_or_else(|| fallback_title(&cwd, &conv_id));

        let live = live_locks.get(&conv_id);
        let (is_live, status) = if live.is_some() {
            let active = db_status == "CASCADE_RUN_STATUS_RUNNING" || not_fully_idle != 0;
            (
                true,
                if active {
                    DiscoveredSessionStatus::Running
                } else {
                    DiscoveredSessionStatus::Idle
                },
            )
        } else {
            // Stale DB `RUNNING` rows with no live presence lock MUST show as stopped!
            (false, DiscoveredSessionStatus::Stopped)
        };

        let pane = live.and_then(|l| l.tmux_pane.as_ref());

        out.push(DiscoveredCodingSession {
            cli: CodingCli::Agy,
            session_id: conv_id,
            title,
            cwd,
            status,
            is_live,
            is_background_job: false,
            bg_job_id: None,
            pid: live.map(|l| l.pid),
            tmux_session_id: pane.map(|p| p.session_id.clone()),
            tmux_session_name: pane.map(|p| p.session_name.clone()),
            tmux_window_id: pane.map(|p| p.window_id.clone()),
            tmux_window_name: pane.map(|p| p.window_name.clone()),
            tmux_pane_id: pane.map(|p| p.pane_id.clone()),
            updated_at_ms: mod_secs.saturating_mul(1000),
            project_slug: None,
            managed: None,
        });
    }

    out
}

fn open_agy_summaries_ro(db_path: &Path) -> Result<Connection> {
    let encoded = encode_sqlite_uri_path(db_path);
    let uri = format!("file:{encoded}?mode=ro");
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(&uri, flags)?;
    conn.busy_timeout(AGY_DB_BUSY_TIMEOUT)?;
    Ok(conn)
}

fn encode_sqlite_uri_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '?' => out.push_str("%3F"),
            '#' => out.push_str("%23"),
            other => out.push(other),
        }
    }
    out
}

fn first_workspace_path(workspace_uris_json: &str) -> Option<String> {
    let val: Value = serde_json::from_str(workspace_uris_json).ok()?;
    let arr = val.as_array()?;
    for item in arr {
        if let Some(uri) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            let decoded = decode_file_uri(uri);
            if !decoded.is_empty() {
                return Some(decoded);
            }
        }
    }
    None
}

/// Scan `/proc/[0-9]*` for live interactive `agy` processes (excluding `agy acp`
/// and processes using an external `--gemini-dir`), inspect `/proc/<pid>/fd/*`
/// for `<agy_dir>/presence/<uuid>.lock` (not `(deleted)`), and map to tmux pane.
fn scan_live_agy_presence_locks(
    proc_root: &Path,
    agy_dir: &Path,
    tmux_panes: &[TmuxPane],
) -> HashMap<String, LiveAgyProcess> {
    let mut found = HashMap::new();
    let presence_dir = agy_dir.join("presence");
    let presence_prefix = format!("{}/", presence_dir.to_string_lossy().trim_end_matches('/'));
    let default_gemini_dir = agy_dir.parent().map(Path::to_path_buf);

    let Ok(entries) = fs::read_dir(proc_root) else {
        return found;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        let pid_dir = entry.path();
        let Ok(cmdline_bytes) = fs::read(pid_dir.join("cmdline")) else {
            continue;
        };
        if cmdline_bytes.is_empty() {
            continue;
        }
        let args: Vec<String> = cmdline_bytes
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        if !is_interactive_agy_cmdline(&args, default_gemini_dir.as_deref()) {
            continue;
        }

        let Ok(fds) = fs::read_dir(pid_dir.join("fd")) else {
            continue;
        };
        for fd_entry in fds.flatten() {
            let Ok(target) = fs::read_link(fd_entry.path()) else {
                continue;
            };
            let target_str = target.to_string_lossy();
            if target_str.ends_with(" (deleted)") {
                continue;
            }
            let Some(rest) = target_str.strip_prefix(&presence_prefix) else {
                continue;
            };
            let Some(uuid) = rest.strip_suffix(".lock") else {
                continue;
            };
            if uuid.is_empty() || uuid.contains('/') {
                continue;
            }
            let tmux_pane = walk_ppid_to_tmux_pane(proc_root, pid, tmux_panes).cloned();
            found.insert(uuid.to_string(), LiveAgyProcess { pid, tmux_pane });
        }
    }
    found
}

/// Return `true` when `args` represents a user-facing interactive `agy` process
/// (NOT `agy acp`, and NOT using an external `--gemini-dir` outside `~/.gemini`).
pub fn is_interactive_agy_cmdline(args: &[String], default_gemini_dir: Option<&Path>) -> bool {
    let Some(argv0) = args.first() else {
        return false;
    };
    let bin = Path::new(argv0)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(argv0.as_str());
    if !matches!(bin, "agy" | ".agy-wrapped") {
        return false;
    }
    let mut i = 1;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "acp" {
            return false;
        }
        if arg == "--gemini-dir" {
            if let Some(val) = args.get(i + 1)
                && default_gemini_dir.is_none_or(|def| Path::new(val) != def)
            {
                return false;
            }
            i += 2;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--gemini-dir=")
            && default_gemini_dir.is_none_or(|def| Path::new(val) != def)
        {
            return false;
        }
        i += 1;
    }
    true
}

// ---------------------------------------------------------------------------
// Agy conversation idle check & live orchestrated driver scan
// ---------------------------------------------------------------------------

/// Query Antigravity CLI's `conversation_summaries.db` read-only for whether
/// `conv_id` is currently marked idle (`status != 'CASCADE_RUN_STATUS_RUNNING'`
/// and `not_fully_idle == 0`).
///
/// Returns `None` if `conv_id` is empty, the database does not exist, no row
/// matches `conv_id`, or the query fails.
pub fn is_agy_conversation_idle(conv_id: &str) -> Option<bool> {
    let agy_dir = dirs::home_dir()?.join(".gemini").join("antigravity-cli");
    is_agy_conversation_idle_in(&agy_dir, conv_id)
}

/// Testable core of [`is_agy_conversation_idle`] rooted at an explicit `agy_dir`.
pub fn is_agy_conversation_idle_in(agy_dir: &Path, conv_id: &str) -> Option<bool> {
    let conv_id = conv_id.trim();
    if conv_id.is_empty() {
        return None;
    }
    let db_path = agy_dir.join("conversation_summaries.db");
    if !db_path.is_file() {
        return None;
    }
    let conn = open_agy_summaries_ro(&db_path).ok()?;
    let row: Option<(String, bool)> = conn
        .query_row(
            "SELECT status, not_fully_idle
             FROM conversation_summaries
             WHERE conversation_id = ?1",
            [conv_id],
            |r| {
                let status = r.get::<_, String>(0)?;
                let nfi = r.get_ref(1).map(sql_bool_nonzero).unwrap_or(false);
                Ok((status, nfi))
            },
        )
        .ok();
    let (db_status, not_fully_idle) = row?;
    let active = db_status == "CASCADE_RUN_STATUS_RUNNING" || not_fully_idle;
    Some(!active)
}

fn sql_bool_nonzero(val: ValueRef<'_>) -> bool {
    match val {
        ValueRef::Null => false,
        ValueRef::Integer(i) => i != 0,
        ValueRef::Real(f) => f != 0.0,
        ValueRef::Text(bytes) => {
            let s = std::str::from_utf8(bytes).unwrap_or("").trim();
            !s.is_empty() && s != "0" && !s.eq_ignore_ascii_case("false")
        }
        ValueRef::Blob(b) => !b.is_empty(),
    }
}

fn is_orchestrated_driver_cmdline(args: &[String]) -> bool {
    let Some(argv0) = args.first() else {
        return false;
    };
    let bin = Path::new(argv0)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(argv0.as_str());
    match bin {
        "agy" | ".agy-wrapped" => args.iter().any(|a| a == "acp"),
        "claude" | ".claude-wrapped" => args.iter().any(|a| a == "-p" || a == "--print"),
        _ => false,
    }
}

/// Scan `proc_root` for live orchestrated `agy acp` / `claude -p` driver
/// processes and extract their `HEY_COMPUTER_ORCHESTRATED_SESSION_ID` values.
pub fn scan_live_orchestrated_driver_ids(proc_root: &Path) -> HashSet<String> {
    let mut live_ids = HashSet::new();
    let Ok(entries) = fs::read_dir(proc_root) else {
        return live_ids;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        if name.parse::<u32>().is_err() {
            continue;
        }
        let pid_dir = entry.path();
        let Ok(cmdline_bytes) = fs::read(pid_dir.join("cmdline")) else {
            continue;
        };
        if cmdline_bytes.is_empty() {
            continue;
        }
        let args: Vec<String> = cmdline_bytes
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        if !is_orchestrated_driver_cmdline(&args) {
            continue;
        }
        let Ok(env_bytes) = fs::read(pid_dir.join("environ")) else {
            continue;
        };
        for var in env_bytes.split(|&b| b == 0) {
            if let Some(val) = var.strip_prefix(b"HEY_COMPUTER_ORCHESTRATED_SESSION_ID=") {
                let sid = String::from_utf8_lossy(val).trim().to_string();
                if !sid.is_empty() {
                    live_ids.insert(sid);
                }
                break;
            }
        }
    }
    live_ids
}

// ---------------------------------------------------------------------------
// Managed coding_sessions merge (`history.db`)
// ---------------------------------------------------------------------------

/// Merge persisted `coding_sessions` rows from `history.db` into discovered
/// sessions, corroborating active orchestrator statuses against `live_driver_ids`.
pub fn merge_managed_sessions(
    sessions: &mut Vec<DiscoveredCodingSession>,
    managed_records: &[CodingSessionRecord],
    live_driver_ids: &HashSet<String>,
) {
    let mut matched_managed: HashSet<String> = HashSet::new();

    for rec in managed_records {
        let Some(rec_cli) = CodingCli::parse(&rec.cli) else {
            continue;
        };
        let is_driver_attached = live_driver_ids.contains(&rec.id);
        let effective_managed_status = if !is_driver_attached
            && matches!(
                rec.status,
                CodingSessionStatus::Running
                    | CodingSessionStatus::Spawning
                    | CodingSessionStatus::HandingBack
            ) {
            if rec.conv_id.is_some() {
                CodingSessionStatus::Idle
            } else {
                CodingSessionStatus::Exited
            }
        } else {
            rec.status
        };
        let meta = ManagedSessionMeta {
            id: rec.id.clone(),
            owner: rec.owner,
            status: effective_managed_status,
            project_slug: rec.project_slug.clone(),
            last_summary: rec.last_summary.clone(),
            handback_requested: rec.handback_requested,
        };

        let matched = rec.conv_id.as_deref().and_then(|cid| {
            sessions
                .iter_mut()
                .find(|s| s.cli == rec_cli && s.session_id == cid)
        });

        if let Some(existing) = matched {
            matched_managed.insert(rec.id.clone());
            if existing.project_slug.is_none() {
                existing.project_slug = rec.project_slug.clone();
            }
            if !rec.title.trim().is_empty()
                && existing.title == fallback_title(&existing.cwd, &existing.session_id)
            {
                existing.title = rec.title.clone();
            }
            if existing.tmux_pane_id.is_none() && rec.tmux_pane.is_some() {
                existing.tmux_pane_id = rec.tmux_pane.clone();
                existing.tmux_window_id = rec.tmux_window.clone();
            }
            existing.updated_at_ms = existing.updated_at_ms.max(rec.updated_at_ms);

            // Propagate active orchestrator / handoff states only when corroborated
            // by a live attached driver; stale DB `Running`/`Spawning`/`HandingBack`
            // rows without a driver must never resurrect a stopped session as live.
            let discovered_is_live = existing.is_live;
            if !rec.status.is_terminal() {
                match rec.status {
                    CodingSessionStatus::Spawning
                    | CodingSessionStatus::Running
                    | CodingSessionStatus::HandingBack => {
                        if is_driver_attached {
                            existing.is_live = true;
                            existing.status = DiscoveredSessionStatus::Running;
                        } else {
                            existing.is_live = discovered_is_live;
                            if !discovered_is_live {
                                existing.status = DiscoveredSessionStatus::Stopped;
                            }
                        }
                    }
                    CodingSessionStatus::Idle => {
                        if is_driver_attached {
                            existing.is_live = true;
                            existing.status = DiscoveredSessionStatus::Idle;
                        } else {
                            existing.is_live = discovered_is_live;
                            if !discovered_is_live {
                                existing.status = DiscoveredSessionStatus::Stopped;
                            }
                        }
                    }
                    CodingSessionStatus::NeedsAttention => {
                        if is_driver_attached {
                            existing.is_live = true;
                            existing.status = DiscoveredSessionStatus::NeedsAttention;
                        } else {
                            existing.is_live = discovered_is_live;
                            if !discovered_is_live {
                                existing.status = DiscoveredSessionStatus::Stopped;
                            }
                        }
                    }
                    CodingSessionStatus::HandedOff => {
                        existing.status = DiscoveredSessionStatus::HandedOff;
                    }
                    CodingSessionStatus::Exited | CodingSessionStatus::Failed => {}
                }
            }
            existing.managed = Some(meta);
        }
    }

    // Synthesize entries for active managed sessions not yet present in external history.
    for rec in managed_records {
        if matched_managed.contains(&rec.id) || rec.status.is_terminal() {
            continue;
        }
        let Some(rec_cli) = CodingCli::parse(&rec.cli) else {
            continue;
        };
        let is_driver_attached = live_driver_ids.contains(&rec.id);
        let effective_managed_status = if !is_driver_attached
            && matches!(
                rec.status,
                CodingSessionStatus::Running
                    | CodingSessionStatus::Spawning
                    | CodingSessionStatus::HandingBack
            ) {
            if rec.conv_id.is_some() {
                CodingSessionStatus::Idle
            } else {
                CodingSessionStatus::Exited
            }
        } else {
            rec.status
        };
        let (is_live, status) = match rec.status {
            CodingSessionStatus::Spawning
            | CodingSessionStatus::Running
            | CodingSessionStatus::HandingBack => {
                if is_driver_attached {
                    (true, DiscoveredSessionStatus::Running)
                } else {
                    (false, DiscoveredSessionStatus::Stopped)
                }
            }
            CodingSessionStatus::Idle => {
                if is_driver_attached {
                    (true, DiscoveredSessionStatus::Idle)
                } else {
                    (false, DiscoveredSessionStatus::Stopped)
                }
            }
            CodingSessionStatus::NeedsAttention => {
                if is_driver_attached {
                    (true, DiscoveredSessionStatus::NeedsAttention)
                } else {
                    (false, DiscoveredSessionStatus::Stopped)
                }
            }
            CodingSessionStatus::HandedOff => (false, DiscoveredSessionStatus::HandedOff),
            CodingSessionStatus::Exited => (false, DiscoveredSessionStatus::Stopped),
            CodingSessionStatus::Failed => (false, DiscoveredSessionStatus::Failed),
        };
        let sid = rec.conv_id.clone().unwrap_or_else(|| rec.id.clone());
        let title = if !rec.title.trim().is_empty() {
            rec.title.clone()
        } else {
            fallback_title(&rec.cwd, &sid)
        };
        sessions.push(DiscoveredCodingSession {
            cli: rec_cli,
            session_id: sid,
            title,
            cwd: rec.cwd.clone(),
            status,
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
            managed: Some(ManagedSessionMeta {
                id: rec.id.clone(),
                owner: rec.owner,
                status: effective_managed_status,
                project_slug: rec.project_slug.clone(),
                last_summary: rec.last_summary.clone(),
                handback_requested: rec.handback_requested,
            }),
        });
    }
}

// ---------------------------------------------------------------------------
// Handback transcript tail summary helper
// ---------------------------------------------------------------------------

/// Capture a concise summary of recent user/assistant activity during interactive
/// takeover (since `handed_off_at_ms`) so the orchestrator can pick up context on
/// handback without replaying the entire history.
pub fn extract_takeover_tail_summary(
    cli: CodingCli,
    conv_id: &str,
    handed_off_at_ms: Option<i64>,
) -> Option<String> {
    let home = dirs::home_dir()?;
    match cli {
        CodingCli::Claude => {
            let projects_dir = home.join(".claude").join("projects");
            let jsonl_path = find_claude_jsonl_by_id(&projects_dir, conv_id)?;
            extract_claude_tail_turns(&jsonl_path, handed_off_at_ms)
        }
        CodingCli::Agy => {
            let db_path = home
                .join(".gemini")
                .join("antigravity-cli")
                .join("conversation_summaries.db");
            let conn = open_agy_summaries_ro(&db_path).ok()?;
            let (title, preview): (String, String) = conn
                .query_row(
                    "SELECT title, preview FROM conversation_summaries WHERE conversation_id = ?1",
                    [conv_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .ok()?;
            let combined = if !preview.trim().is_empty() {
                preview.trim().to_string()
            } else {
                title.trim().to_string()
            };
            (!combined.is_empty()).then(|| collapse_single_line(&combined, 400))
        }
    }
}

fn find_claude_jsonl_by_id(projects_dir: &Path, conv_id: &str) -> Option<PathBuf> {
    let target_name = format!("{conv_id}.jsonl");
    let proj_dirs = fs::read_dir(projects_dir).ok()?;
    for entry in proj_dirs.flatten() {
        let p = entry.path().join(&target_name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn extract_claude_tail_turns(path: &Path, handed_off_at_ms: Option<i64>) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len == 0 {
        return None;
    }
    let offset = len.saturating_sub(CLAUDE_TAIL_READ_BYTES);
    if offset > 0 {
        file.seek(SeekFrom::Start(offset)).ok()?;
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    let slice = if offset > 0 {
        match buf.iter().position(|&b| b == b'\n') {
            Some(pos) => &buf[pos + 1..],
            None => &[][..],
        }
    } else {
        &buf[..]
    };
    let text = String::from_utf8_lossy(slice);
    let mut notes = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(obj) = val.as_object() else {
            continue;
        };
        // If `handed_off_at_ms` is known and entry carries a numeric epoch timestamp, filter older entries.
        if let (Some(cutoff), Some(ts)) = (
            handed_off_at_ms,
            obj.get("timestamp").and_then(Value::as_i64),
        ) && ts < cutoff
        {
            continue;
        }
        match obj.get("type").and_then(Value::as_str) {
            Some("user") => {
                if let Some(msg) = extract_claude_message_text(obj.get("message")) {
                    notes.push(format!("User: {}", collapse_single_line(&msg, 140)));
                }
            }
            Some("assistant") => {
                if let Some(msg) = extract_claude_message_text(obj.get("message")) {
                    notes.push(format!("Assistant: {}", collapse_single_line(&msg, 180)));
                }
            }
            _ => {}
        }
    }
    if notes.is_empty() {
        return None;
    }
    let start = notes.len().saturating_sub(4);
    Some(notes[start..].join(" | "))
}

// ---------------------------------------------------------------------------
// Utility helpers
// ---------------------------------------------------------------------------

fn file_mtime_ms(path: &Path) -> i64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn fallback_title(cwd: &str, session_id: &str) -> String {
    if let Some(base) = Path::new(cwd)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
    {
        let short_id: String = session_id.chars().take(8).collect();
        format!("{base} ({short_id})")
    } else {
        session_id.chars().take(12).collect()
    }
}

pub(crate) fn collapse_single_line(text: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max_chars));
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if ch.is_control() {
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
    }
    if out.chars().count() <= max_chars {
        out
    } else {
        let mut cut: String = out.chars().take(max_chars.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}
