//! Jump-in, interactive tmux takeover, and handback mechanics for Ghostty +
//! Hyprland (`configType = "lua"`) + `tmux 3.7b`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::coding::discovery::{
    DiscoveredCodingSession, TmuxPane, list_tmux_panes, read_proc_stat, tmux_command,
};
use crate::coding::driver::CodingCli;
use crate::config::CodingConfig;
use crate::ipc;
use crate::protocol::{Reply, Request};
use crate::store::{self, CodingSessionStateUpdate};

const MAX_PID_ANCESTOR_DEPTH: usize = 32;
const HANDBACK_EXIT_POLL_TIMEOUT: Duration = Duration::from_secs(3);
const HANDBACK_SIGTERM_TIMEOUT: Duration = Duration::from_secs(2);

/// A Hyprland client window parsed from `hyprctl clients -j`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HyprlandClient {
    pub address: String,
    pub class: String,
    pub pid: u32,
    pub workspace_name: String,
}

/// A live tmux client parsed from `tmux list-clients`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmuxClient {
    pub tty: String,
    pub pid: u32,
    pub session_id: String,
}

/// Outcome returned by [`jump_to_session`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JumpOutcome {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux_window_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux_pane_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused_window: Option<String>,
    #[serde(default)]
    pub cwd_fell_back: bool,
}

/// Coordinates returned when opening a takeover window in tmux.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeoverWindowTarget {
    pub tmux_session_id: String,
    pub tmux_window_id: String,
    pub tmux_pane_id: String,
    pub resolved_cwd: PathBuf,
    pub cwd_fell_back: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused_window: Option<String>,
}

/// Validate a coding conversation UUID or Claude `--bg` short hex ID before any
/// shell interpolation (`^[0-9a-fA-F-]+$`, length `6..=64`, not starting with `-`).
pub fn validate_session_id(id: &str) -> Result<()> {
    let len = id.len();
    if !(6..=64).contains(&len) {
        bail!("invalid coding session id `{id}`: length must be between 6 and 64");
    }
    if id.starts_with('-') {
        bail!("invalid coding session id `{id}`: must not start with `-`");
    }
    if !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        bail!("invalid coding session id `{id}`: must match ^[0-9a-fA-F-]+$");
    }
    Ok(())
}

/// Parse the stdout/stderr/exit status of `tmux new-window -P -F "#{window_id}\x1f#{pane_id}"`.
///
/// A user `tmux.conf` `after-new-window` hook can exit `1` with `"no current client"`
/// when no client is attached, even though the window was created and valid
/// `@wid\x1f%pid` coordinates were printed to stdout.
pub fn parse_tmux_new_window_result(
    exit_code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> Result<(String, String)> {
    if let Some((wid, pid)) = extract_window_and_pane(stdout)
        && (exit_code == Some(0) || stderr.contains("no current client") || exit_code == Some(1))
    {
        return Ok((wid, pid));
    }
    let err = stderr.trim();
    bail!(
        "tmux new-window failed (exit {:?}): {}",
        exit_code,
        if err.is_empty() { stdout.trim() } else { err }
    )
}

fn extract_window_and_pane(stdout: &str) -> Option<(String, String)> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (wid, pid) = trimmed.split_once('\x1f')?;
        let wid = wid.trim();
        let pid = pid.trim();
        if wid.starts_with('@')
            && wid[1..].chars().all(|c| c.is_ascii_digit())
            && wid.len() > 1
            && pid.starts_with('%')
            && pid[1..].chars().all(|c| c.is_ascii_digit())
            && pid.len() > 1
        {
            return Some((wid.to_string(), pid.to_string()));
        }
    }
    None
}

/// Format the Hyprland Lua focus dispatcher for an exact window address.
///
/// Compositor setups using Lua config (`configType = "lua"`) reject plain
/// `hyprctl dispatch focuswindow ...` with a Lua error while exiting `0`.
pub fn hyprland_focus_command(address: &str) -> String {
    let clean = address
        .trim()
        .strip_prefix("address:")
        .unwrap_or(address.trim())
        .replace('\'', "");
    format!("hl.dsp.focus({{ window = 'address:{clean}' }})")
}

/// Format the Hyprland Lua special-workspace toggle dispatcher.
pub fn hyprland_toggle_special_command(special_name: &str) -> String {
    let clean = special_name
        .trim()
        .strip_prefix("special:")
        .unwrap_or(special_name.trim())
        .replace('\'', "");
    format!("hl.dsp.workspace.toggle_special('{clean}')")
}

/// Parse `hyprctl monitors -j` and return any active special workspace names
/// (with leading `"special:"` stripped), focused monitor first.
pub fn parse_active_special_workspaces(monitors_json: &str) -> Vec<String> {
    let Ok(Value::Array(monitors)) = serde_json::from_str::<Value>(monitors_json) else {
        return Vec::new();
    };
    let mut focused = Vec::new();
    let mut others = Vec::new();
    for m in monitors {
        let Some(name) = m
            .get("specialWorkspace")
            .and_then(|sw| sw.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let stripped = name.strip_prefix("special:").unwrap_or(name).to_string();
        if m.get("focused").and_then(Value::as_bool) == Some(true) {
            focused.push(stripped);
        } else {
            others.push(stripped);
        }
    }
    focused.extend(others);
    focused
}

/// Parse `hyprctl clients -j` into [`HyprlandClient`] entries.
pub fn parse_all_hyprland_clients(clients_json: &str) -> Vec<HyprlandClient> {
    let Ok(Value::Array(clients)) = serde_json::from_str::<Value>(clients_json) else {
        return Vec::new();
    };
    clients
        .into_iter()
        .filter_map(|c| {
            let address = c.get("address").and_then(Value::as_str)?.trim().to_string();
            if address.is_empty() {
                return None;
            }
            let class = c
                .get("class")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let pid = c
                .get("pid")
                .and_then(Value::as_u64)
                .and_then(|p| u32::try_from(p).ok())
                .unwrap_or(0);
            let workspace_name = c
                .get("workspace")
                .and_then(|w| w.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            Some(HyprlandClient {
                address,
                class,
                pid,
                workspace_name,
            })
        })
        .collect()
}

/// Parse `hyprctl clients -j` and retain ONLY exact `class == "ghostty.default"`
/// windows (never substring-matching `"ghostty"`, which catches `ghostty.spotify_player`).
pub fn filter_ghostty_default_clients(clients_json: &str) -> Vec<HyprlandClient> {
    parse_all_hyprland_clients(clients_json)
        .into_iter()
        .filter(|c| c.class == "ghostty.default")
        .collect()
}

/// Resolve an existing directory for `cwd`, walking parent directories if a
/// worktree/folder was deleted, and falling back to `$HOME`.
///
/// Returns `(resolved_path, fell_back)`.
pub fn resolve_existing_cwd(cwd: &str) -> (PathBuf, bool) {
    let trimmed = cwd.trim();
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    if trimmed.is_empty() {
        return (home, true);
    }
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        home.join(rest)
    } else if trimmed == "~" {
        home.clone()
    } else {
        PathBuf::from(trimmed)
    };
    if expanded.is_dir() {
        return (expanded, false);
    }
    let mut cursor = expanded.as_path();
    while let Some(parent) = cursor.parent() {
        if parent.is_dir() {
            return (parent.to_path_buf(), true);
        }
        cursor = parent;
    }
    (home, true)
}

/// Build the `direnv`-aware `zsh -ic` inner shell command for resuming a
/// stopped coding session or attaching to a live Claude `--bg` job.
pub fn build_resume_shell_command(
    cli: CodingCli,
    id: &str,
    is_bg_job: bool,
    bin_override: Option<&str>,
) -> Result<String> {
    validate_session_id(id)?;
    let raw_bin = bin_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cli.as_str());
    let bin = shell_quote_word(raw_bin);
    let cli_cmd = if is_bg_job && cli == CodingCli::Claude {
        format!("{bin} attach {id}")
    } else {
        format!("{bin} --resume {id}")
    };
    Ok(format!(
        "command -v direnv >/dev/null && eval \"$(direnv export zsh 2>/dev/null)\"; {cli_cmd}; exec zsh -i"
    ))
}

fn shell_quote_word(word: &str) -> String {
    if word
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.'))
    {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// Jump to a discovered coding session (live tmux pane, standalone window,
/// live Claude `--bg` job, or stopped historical session).
pub fn jump_to_session(
    session: &DiscoveredCodingSession,
    config: &CodingConfig,
) -> Result<JumpOutcome> {
    dismiss_active_special_workspace();

    // 1. Live session inside tmux
    if session.is_live
        && !session.is_background_job
        && let Some(pane_id) = session.tmux_pane_id.as_deref()
    {
        return jump_to_live_tmux_pane(
            session.tmux_session_id.as_deref(),
            session.tmux_window_id.as_deref(),
            pane_id,
        );
    }

    // 2. Live standalone session outside tmux
    if session.is_live
        && !session.is_background_job
        && let Some(pid) = session.pid
        && let Some(addr) = focus_standalone_pid(pid)
    {
        return Ok(JumpOutcome {
            action: "focused_standalone".to_string(),
            tmux_session_id: None,
            tmux_window_id: None,
            tmux_pane_id: None,
            focused_window: Some(addr),
            cwd_fell_back: false,
        });
    }

    // 3. Stopped session or live detached `--bg` job → spawn in tmux
    let target_id = if session.is_background_job {
        session.bg_job_id.as_deref().unwrap_or(&session.session_id)
    } else {
        &session.session_id
    };
    let bin_override = match session.cli {
        CodingCli::Claude => Some(config.claude_bin.as_str()),
        CodingCli::Agy => Some(config.agy_bin.as_str()),
    };
    let shell_cmd = build_resume_shell_command(
        session.cli,
        target_id,
        session.is_background_job,
        bin_override,
    )?;

    let (resolved_cwd, fell_back) = resolve_existing_cwd(&session.cwd);
    if fell_back {
        notify_cwd_fallback(&session.cwd, &resolved_cwd);
    }

    let managed_id = session.managed.as_ref().map(|m| m.id.as_str());
    let (tmux_session_id, window_id, pane_id, focused) = spawn_tmux_coding_window(
        &resolved_cwd,
        &shell_cmd,
        managed_id,
        Some(session.cli),
        Some(target_id),
        managed_id.map(|_| "user"),
    )?;

    Ok(JumpOutcome {
        action: if session.is_background_job {
            "attached_bg_job".to_string()
        } else {
            "resumed_in_tmux".to_string()
        },
        tmux_session_id: Some(tmux_session_id),
        tmux_window_id: Some(window_id),
        tmux_pane_id: Some(pane_id),
        focused_window: focused,
        cwd_fell_back: fell_back,
    })
}

/// Open an interactive takeover window for a managed coding session in the
/// user's main tmux session, tag it with `@hc_*` options + `HC_SESSION_ID`,
/// dismiss any Hyprland special workspace, and focus `ghostty.default`.
pub fn open_takeover_window(
    hc_session_id: &str,
    cli: CodingCli,
    conv_id: &str,
    cwd: &str,
    config: &CodingConfig,
) -> Result<TakeoverWindowTarget> {
    validate_session_id(conv_id)?;
    let bin_override = match cli {
        CodingCli::Claude => Some(config.claude_bin.as_str()),
        CodingCli::Agy => Some(config.agy_bin.as_str()),
    };
    let shell_cmd = build_resume_shell_command(cli, conv_id, false, bin_override)?;

    let (resolved_cwd, cwd_fell_back) = resolve_existing_cwd(cwd);
    if cwd_fell_back {
        notify_cwd_fallback(cwd, &resolved_cwd);
    }

    dismiss_active_special_workspace();

    let (tmux_session_id, tmux_window_id, tmux_pane_id, focused_window) = spawn_tmux_coding_window(
        &resolved_cwd,
        &shell_cmd,
        Some(hc_session_id),
        Some(cli),
        Some(conv_id),
        Some("user"),
    )?;

    Ok(TakeoverWindowTarget {
        tmux_session_id,
        tmux_window_id,
        tmux_pane_id,
        resolved_cwd,
        cwd_fell_back,
        focused_window,
    })
}

/// Resolve the managed `coding_sessions.id` for a handback request from:
/// 1. Explicit `--id` argument.
/// 2. Tmux window option `@hc_session_id` on `pane_id`.
/// 3. `store::find_coding_session_by_pane(state_dir, pane_id)`.
/// 4. `$HC_SESSION_ID` env var.
pub fn resolve_pane_session_id(
    state_dir: &Path,
    pane_id: Option<&str>,
    explicit_id: Option<&str>,
) -> Result<String> {
    if let Some(id) = explicit_id.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(id.to_string());
    }
    if let Some(pane) = pane_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(tag) = read_tmux_window_option(pane, "@hc_session_id") {
            return Ok(tag);
        }
        if let Ok(Some(rec)) = store::find_coding_session_by_pane(state_dir, pane) {
            return Ok(rec.id);
        }
    }
    if let Ok(env_id) = std::env::var("HC_SESSION_ID")
        && !env_id.trim().is_empty()
    {
        return Ok(env_id.trim().to_string());
    }
    bail!(
        "could not resolve managed coding session id (pass --id, --pane, or run inside a managed tmux pane)"
    )
}

/// Cleanly exit an interactive `claude` or `agy` TUI running in `pane_id` so
/// `presence/<uuid>.lock` and JSONL writers flush and release before the daemon
/// resumes the conversation.
pub fn close_interactive_pane_cli(pane_id: &str, cli: CodingCli) -> Result<()> {
    let panes = list_tmux_panes();
    let Some(pane) = panes.iter().find(|p| p.pane_id == pane_id) else {
        return Ok(());
    };

    // Update tmux tag so hooks know orchestrator is reclaiming.
    let _ = tmux_command()
        .args([
            "set-window-option",
            "-t",
            &pane.window_id,
            "@hc_owner",
            "orchestrator",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    let cli_pids = find_cli_descendants(Path::new("/proc"), pane.pane_pid, cli);
    if cli_pids.is_empty() {
        return Ok(());
    }

    // Cancel copy-mode if active so `/exit` reaches the TUI input.
    if pane_in_copy_mode(pane_id) {
        let _ = tmux_command()
            .args(["send-keys", "-t", pane_id, "-X", "cancel"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    // Send `/exit` + Enter cleanly.
    let _ = tmux_command()
        .args(["send-keys", "-t", pane_id, "-l", "/exit"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = tmux_command()
        .args(["send-keys", "-t", pane_id, "Enter"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    let deadline = Instant::now() + HANDBACK_EXIT_POLL_TIMEOUT;
    while Instant::now() < deadline {
        if find_cli_descendants(Path::new("/proc"), pane.pane_pid, cli).is_empty() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(150));
    }

    // Fallback: SIGTERM only the CLI child PID(s) (never the parent zsh shell).
    for pid in find_cli_descendants(Path::new("/proc"), pane.pane_pid, cli) {
        if let Ok(raw_pid) = i32::try_from(pid) {
            // SAFETY: kill(2) with a positive pid signals that process only.
            unsafe {
                libc::kill(raw_pid, libc::SIGTERM);
            }
        }
    }

    let term_deadline = Instant::now() + HANDBACK_SIGTERM_TIMEOUT;
    while Instant::now() < term_deadline {
        if find_cli_descendants(Path::new("/proc"), pane.pane_pid, cli).is_empty() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// CLI / tmux keybind entry point for handing an interactive pane back to the
/// daemon orchestrator:
/// 1. Resolves the managed session ID.
/// 2. Marks `handback_requested = true` in `history.db` **before** closing TUI.
/// 3. Cleanly exits the TUI in the tmux pane so transcripts/locks flush.
/// 4. Notifies the daemon via `Request::CodingHandback` so the driver resumes.
pub async fn handback_pane(
    state_dir: &Path,
    socket_path: &Path,
    pane_id: Option<&str>,
    explicit_id: Option<&str>,
    prompt: Option<String>,
) -> Result<Value> {
    let session_id = resolve_pane_session_id(state_dir, pane_id, explicit_id)?;
    let rec = store::get_coding_session(state_dir, &session_id)?
        .ok_or_else(|| anyhow!("coding session `{session_id}` not found"))?;
    let cli = CodingCli::parse(&rec.cli)
        .ok_or_else(|| anyhow!("unsupported coding CLI `{}`", rec.cli))?;

    // Set `handback_requested = true` BEFORE closing the TUI so manual `/exit`
    // hooks never mistake handback for a terminal exit.
    store::update_coding_session_state(
        state_dir,
        &session_id,
        &CodingSessionStateUpdate {
            handback_requested: Some(true),
            updated_at_ms: store::unix_timestamp_ms(),
            ..CodingSessionStateUpdate::default()
        },
    )?;

    let target_pane = pane_id
        .map(ToOwned::to_owned)
        .or_else(|| rec.tmux_pane.clone());
    if let Some(pane) = target_pane {
        tokio::task::spawn_blocking(move || close_interactive_pane_cli(&pane, cli))
            .await
            .context("joining pane close task")??;
    }

    let reply = ipc::request(
        socket_path,
        &Request::CodingHandback {
            id: session_id.clone(),
            prompt,
        },
    )
    .await?;

    match reply {
        Reply::CodingResult { payload } => Ok(payload),
        Reply::Ok { message } => Ok(serde_json::json!({ "ok": true, "message": message })),
        Reply::Error { message } => bail!("{message}"),
        other => bail!("unexpected daemon reply for coding handback: {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Internal tmux & Hyprland helpers
// ---------------------------------------------------------------------------

fn jump_to_live_tmux_pane(
    target_session_id: Option<&str>,
    target_window_id: Option<&str>,
    pane_id: &str,
) -> Result<JumpOutcome> {
    let clients = list_tmux_clients();
    let ghostty_windows = query_ghostty_default_clients();

    if let Some((client, ghostty)) =
        pick_ghostty_tmux_client(&clients, &ghostty_windows, target_session_id)
    {
        // One atomic switch-client call directly to `%pane_id`.
        let status = tmux_command()
            .args(["switch-client", "-c", &client.tty, "-t", pane_id])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("running tmux switch-client")?;
        if !status.success() {
            // Fallback: select window/pane explicitly.
            if let Some(wid) = target_window_id {
                let _ = tmux_command().args(["select-window", "-t", wid]).status();
            }
            let _ = tmux_command().args(["select-pane", "-t", pane_id]).status();
        }
        focus_hyprland_window(&ghostty.address);
        return Ok(JumpOutcome {
            action: "switched_client".to_string(),
            tmux_session_id: target_session_id.map(ToOwned::to_owned),
            tmux_window_id: target_window_id.map(ToOwned::to_owned),
            tmux_pane_id: Some(pane_id.to_string()),
            focused_window: Some(ghostty.address),
            cwd_fell_back: false,
        });
    }

    // No Ghostty tmux client attached: select window/pane and launch Ghostty attached.
    if let Some(wid) = target_window_id {
        let _ = tmux_command()
            .args(["select-window", "-t", wid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = tmux_command()
        .args(["select-pane", "-t", pane_id])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    let session_arg = target_session_id.unwrap_or("main");
    spawn_ghostty_attach(session_arg)?;

    Ok(JumpOutcome {
        action: "launched_ghostty_attach".to_string(),
        tmux_session_id: target_session_id.map(ToOwned::to_owned),
        tmux_window_id: target_window_id.map(ToOwned::to_owned),
        tmux_pane_id: Some(pane_id.to_string()),
        focused_window: None,
        cwd_fell_back: false,
    })
}

fn spawn_tmux_coding_window(
    resolved_cwd: &Path,
    shell_cmd: &str,
    hc_session_id: Option<&str>,
    cli: Option<CodingCli>,
    conv_id: Option<&str>,
    owner: Option<&str>,
) -> Result<(String, String, String, Option<String>)> {
    let clients = list_tmux_clients();
    let ghostty_windows = query_ghostty_default_clients();
    let chosen_client = pick_ghostty_tmux_client(&clients, &ghostty_windows, None);

    let target_session = if let Some((client, _)) = &chosen_client {
        client.session_id.clone()
    } else if let Some(existing) = pick_existing_user_tmux_session() {
        existing
    } else {
        ensure_main_tmux_session(resolved_cwd)?
    };

    let target_arg = format!("{target_session}:");
    let mut cmd = tmux_command();
    cmd.args([
        "new-window",
        "-P",
        "-F",
        "#{window_id}\x1f#{pane_id}",
        "-t",
        &target_arg,
        "-c",
    ])
    .arg(resolved_cwd);

    if let Some(hc_id) = hc_session_id {
        cmd.args(["-e", &format!("HC_SESSION_ID={hc_id}")]);
    }

    cmd.args(["--", "zsh", "-ic", shell_cmd])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let output = cmd.output().context("running tmux new-window")?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let (window_id, pane_id) =
        parse_tmux_new_window_result(output.status.code(), &stdout, &stderr)?;

    // Tag managed windows with `@hc_*` options.
    if let Some(hc_id) = hc_session_id {
        set_tmux_window_option(&window_id, "@hc_session_id", hc_id);
    }
    if let Some(o) = owner {
        set_tmux_window_option(&window_id, "@hc_owner", o);
    }
    if let Some(c) = cli {
        set_tmux_window_option(&window_id, "@hc_cli", c.as_str());
    }
    if let Some(cid) = conv_id {
        set_tmux_window_option(&window_id, "@hc_conv_id", cid);
    }

    let focused = if let Some((client, ghostty)) = chosen_client {
        let _ = tmux_command()
            .args(["switch-client", "-c", &client.tty, "-t", &pane_id])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        focus_hyprland_window(&ghostty.address);
        Some(ghostty.address)
    } else {
        let _ = tmux_command()
            .args(["select-window", "-t", &window_id])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = tmux_command()
            .args(["select-pane", "-t", &pane_id])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        spawn_ghostty_attach(&target_session)?;
        None
    };

    Ok((target_session, window_id, pane_id, focused))
}

fn set_tmux_window_option(window_id: &str, key: &str, value: &str) {
    let _ = tmux_command()
        .args(["set-window-option", "-t", window_id, key, value])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn read_tmux_window_option(pane_id: &str, key: &str) -> Option<String> {
    let fmt = format!("#{{{key}}}");
    let output = tmux_command()
        .args(["display-message", "-p", "-t", pane_id, &fmt])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!val.is_empty()).then_some(val)
}

fn pane_in_copy_mode(pane_id: &str) -> bool {
    let Ok(output) = tmux_command()
        .args(["display-message", "-p", "-t", pane_id, "#{pane_in_mode}"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u32>()
        .unwrap_or(0)
        > 0
}

fn list_tmux_clients() -> Vec<TmuxClient> {
    let Ok(output) = tmux_command()
        .args([
            "list-clients",
            "-F",
            "#{client_tty}\x1f#{client_pid}\x1f#{session_id}",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split('\x1f').collect();
            if parts.len() < 3 {
                return None;
            }
            let pid = parts[1].trim().parse::<u32>().ok()?;
            Some(TmuxClient {
                tty: parts[0].to_string(),
                pid,
                session_id: parts[2].to_string(),
            })
        })
        .collect()
}

fn pick_existing_user_tmux_session() -> Option<String> {
    let panes: Vec<TmuxPane> = list_tmux_panes();
    // Prefer an attached non-`hc-coding` session, else any non-`hc-coding` session.
    panes
        .iter()
        .find(|p| p.session_attached && p.session_name != "hc-coding")
        .or_else(|| panes.iter().find(|p| p.session_name != "hc-coding"))
        .map(|p| p.session_id.clone())
}

fn ensure_main_tmux_session(cwd: &Path) -> Result<String> {
    let output = tmux_command()
        .args([
            "new-session",
            "-d",
            "-s",
            "main",
            "-x",
            "160",
            "-y",
            "48",
            "-P",
            "-F",
            "#{session_id}",
            "-c",
        ])
        .arg(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .context("creating default tmux session `main`")?;
    let sid = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if sid.starts_with('$') {
        Ok(sid)
    } else {
        Ok("main".to_string())
    }
}

fn pick_ghostty_tmux_client(
    clients: &[TmuxClient],
    ghostty_windows: &[HyprlandClient],
    preferred_session_id: Option<&str>,
) -> Option<(TmuxClient, HyprlandClient)> {
    if clients.is_empty() || ghostty_windows.is_empty() {
        return None;
    }
    let ghostty_by_pid: HashMap<u32, &HyprlandClient> = ghostty_windows
        .iter()
        .filter(|w| w.pid > 0)
        .map(|w| (w.pid, w))
        .collect();

    let mut matched: Vec<(TmuxClient, HyprlandClient)> = Vec::new();
    for client in clients {
        if let Some(window) = find_ancestor_window(Path::new("/proc"), client.pid, &ghostty_by_pid)
        {
            matched.push((client.clone(), window.clone()));
        }
    }

    if let Some(pref) = preferred_session_id
        && let Some(hit) = matched.iter().find(|(c, _)| c.session_id == pref)
    {
        return Some(hit.clone());
    }
    matched.into_iter().next()
}

fn find_ancestor_window<'a>(
    proc_root: &Path,
    pid: u32,
    windows_by_pid: &HashMap<u32, &'a HyprlandClient>,
) -> Option<&'a HyprlandClient> {
    let mut current = pid;
    let mut seen = HashSet::new();
    for _ in 0..MAX_PID_ANCESTOR_DEPTH {
        if current <= 1 || !seen.insert(current) {
            break;
        }
        if let Some(win) = windows_by_pid.get(&current) {
            return Some(*win);
        }
        let Some(stat) = read_proc_stat(proc_root, current) else {
            break;
        };
        current = stat.ppid;
    }
    None
}

fn focus_standalone_pid(pid: u32) -> Option<String> {
    let output = Command::new("hyprctl")
        .args(["clients", "-j"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let clients = parse_all_hyprland_clients(&String::from_utf8_lossy(&output.stdout));
    let by_pid: HashMap<u32, &HyprlandClient> = clients
        .iter()
        .filter(|c| c.pid > 0)
        .map(|c| (c.pid, c))
        .collect();
    let win = find_ancestor_window(Path::new("/proc"), pid, &by_pid)?;
    focus_hyprland_window(&win.address);
    Some(win.address.clone())
}

fn query_ghostty_default_clients() -> Vec<HyprlandClient> {
    let Ok(output) = Command::new("hyprctl")
        .args(["clients", "-j"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    filter_ghostty_default_clients(&String::from_utf8_lossy(&output.stdout))
}

fn dismiss_active_special_workspace() {
    let Ok(output) = Command::new("hyprctl")
        .args(["monitors", "-j"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return;
    };
    if !output.status.success() {
        return;
    }
    let specials = parse_active_special_workspaces(&String::from_utf8_lossy(&output.stdout));
    for spec in specials {
        let lua_cmd = hyprland_toggle_special_command(&spec);
        let _ = Command::new("hyprctl")
            .args(["dispatch", &lua_cmd])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn focus_hyprland_window(address: &str) {
    let lua_cmd = hyprland_focus_command(address);
    let _ = Command::new("hyprctl")
        .args(["dispatch", &lua_cmd])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn spawn_ghostty_attach(session_id: &str) -> Result<()> {
    let mut cmd = Command::new("ghostty");
    cmd.args(["-e", "tmux", "attach-session", "-t", session_id])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(tmpdir) = crate::coding::discovery::resolve_tmux_tmpdir() {
        cmd.env("TMUX_TMPDIR", tmpdir);
    }
    cmd.spawn()
        .context("launching ghostty attached to tmux session")?;
    Ok(())
}

fn notify_cwd_fallback(original: &str, resolved: &Path) {
    let body = format!(
        "Directory `{original}` no longer exists; resuming in `{}`.",
        resolved.display()
    );
    let _ = Command::new("notify-send")
        .args(["-u", "low", crate::notify::APP_NAME, &body])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Find live descendant PIDs of `pane_pid` running `cli` (`claude`/`.claude-wrapped` or `agy`).
fn find_cli_descendants(proc_root: &Path, pane_pid: u32, cli: CodingCli) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir(proc_root) else {
        return Vec::new();
    };
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut pids = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        if let Some(stat) = read_proc_stat(proc_root, pid) {
            children.entry(stat.ppid).or_default().push(pid);
            pids.push(pid);
        }
    }

    let mut queue = vec![pane_pid];
    let mut visited = HashSet::new();
    let mut matched = Vec::new();
    while let Some(cur) = queue.pop() {
        if !visited.insert(cur) {
            continue;
        }
        if cur != pane_pid && proc_matches_cli(proc_root, cur, cli) {
            matched.push(cur);
        }
        if let Some(kids) = children.get(&cur) {
            queue.extend(kids.iter().copied());
        }
    }
    matched
}

fn proc_matches_cli(proc_root: &Path, pid: u32, cli: CodingCli) -> bool {
    let Ok(bytes) = std::fs::read(proc_root.join(pid.to_string()).join("cmdline")) else {
        return false;
    };
    let Some(first) = bytes.split(|&b| b == 0).next() else {
        return false;
    };
    let argv0 = String::from_utf8_lossy(first);
    let bin = Path::new(argv0.as_ref())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(argv0.as_ref());
    match cli {
        CodingCli::Claude => matches!(bin, "claude" | ".claude-wrapped"),
        CodingCli::Agy => matches!(bin, "agy" | ".agy-wrapped"),
    }
}
