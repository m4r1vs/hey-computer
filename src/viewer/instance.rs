//! Per-instance viewer registry & single-target focus deduplication.
//!
//! Each running `hey-computer-viewer` process binds a private Unix stream socket
//! at `$XDG_RUNTIME_DIR/hey-computer-viewers/viewer-<pid>.sock` (`0o600`) and
//! tracks its live [`ViewerTarget`] (the conversation, project, schedule, or
//! file currently displayed).
//!
//! Before a newly launched viewer opens a GTK window, it queries live sibling
//! sockets in the same `state_dir`. If an existing instance already displays
//! the same target, it asks that instance to refresh/focus, tells Hyprland to
//! reveal and focus that window by PID, and exits cleanly without creating a
//! duplicate window.

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use super::loader::ViewerThread;

const IO_TIMEOUT: Duration = Duration::from_millis(250);
const SOCKET_PREFIX: &str = "viewer-";
const SOCKET_SUFFIX: &str = ".sock";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ViewerTarget {
    Thread { conversation_id: u64 },
    Project { slug: String },
    ProjectsOverview,
    Schedule { target: String },
    SchedulesOverview,
    File { path: String },
    Empty,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusRequest {
    #[serde(default)]
    pub state_dir: Option<String>,
    pub target: ViewerTarget,
    #[serde(default)]
    pub turn_id: Option<u64>,
    #[serde(default)]
    pub focus_composer: bool,
    #[serde(default)]
    pub open_history: bool,
    #[serde(default)]
    pub open_memory: bool,
    #[serde(default)]
    pub recall_query: Option<String>,
    #[serde(default)]
    pub initial_find: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusResponse {
    pub matched: bool,
    pub pid: u32,
}

/// Normalize a `state_dir` path for reliable cross-process matching.
pub fn normalize_state_dir(state_dir: Option<&Path>) -> Option<String> {
    let dir = state_dir?;
    let resolved = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    Some(resolved.to_string_lossy().into_owned())
}

/// Resolve the [`ViewerTarget`] for a loaded thread (or file/empty fallback).
pub fn resolve_thread_target(thread: &ViewerThread, file: Option<&Path>) -> ViewerTarget {
    if let Some(cid) = thread.active_conversation_id.filter(|&id| id > 0) {
        return ViewerTarget::Thread {
            conversation_id: cid,
        };
    }
    if let Some(cid) = thread
        .turns
        .iter()
        .find_map(|t| t.conversation_id.or(t.turn_id).filter(|&id| id > 0))
    {
        return ViewerTarget::Thread {
            conversation_id: cid,
        };
    }
    if let Some(path) = file {
        let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        return ViewerTarget::File {
            path: resolved.to_string_lossy().into_owned(),
        };
    }
    ViewerTarget::Empty
}

/// Resolve the [`ViewerTarget`] for the viewer's initial view mode.
pub fn resolve_initial_target(
    view_mode: &str,
    thread: &ViewerThread,
    file: Option<&Path>,
    project_slug: Option<&str>,
    schedule_target: Option<&str>,
) -> ViewerTarget {
    match view_mode {
        "project_detail" => match project_slug.map(str::trim).filter(|s| !s.is_empty()) {
            Some(slug) => ViewerTarget::Project {
                slug: slug.to_string(),
            },
            None => ViewerTarget::ProjectsOverview,
        },
        "projects_overview" => ViewerTarget::ProjectsOverview,
        "schedule_inspector" => match schedule_target.map(str::trim).filter(|s| !s.is_empty()) {
            Some(target) => ViewerTarget::Schedule {
                target: target.to_string(),
            },
            None => ViewerTarget::SchedulesOverview,
        },
        "schedules_overview" => ViewerTarget::SchedulesOverview,
        _ => resolve_thread_target(thread, file),
    }
}

/// Default directory for per-instance viewer control sockets (`0o700`).
pub fn default_instances_dir() -> PathBuf {
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(runtime).join("hey-computer-viewers");
    }
    let uid = unsafe { libc::geteuid() };
    std::env::temp_dir().join(format!("hey-computer-viewers-{uid}"))
}

fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(std::io::Error::new(
            ErrorKind::PermissionDenied,
            "viewer instances path is not a regular directory",
        ));
    }
    let my_uid = unsafe { libc::geteuid() };
    if meta.uid() != my_uid {
        return Err(std::io::Error::new(
            ErrorKind::PermissionDenied,
            "viewer instances directory is owned by another user",
        ));
    }
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    Ok(())
}

fn parse_socket_pid(path: &Path) -> Option<u32> {
    let name = path.file_name()?.to_str()?;
    let inner = name
        .strip_prefix(SOCKET_PREFIX)?
        .strip_suffix(SOCKET_SUFFIX)?;
    inner.parse::<u32>().ok()
}

/// Probe live viewer sockets in `dir` and ask any instance displaying the same
/// `state_dir` + `target` to focus itself. Returns the matched PID if found.
pub fn try_focus_existing_in_dir(dir: &Path, req: &FocusRequest) -> Option<u32> {
    let entries = fs::read_dir(dir).ok()?;
    let my_pid = std::process::id();
    let payload = format!("{}\n", serde_json::to_string(req).ok()?);

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(pid) = parse_socket_pid(&path) else {
            continue;
        };
        if pid == my_pid {
            continue;
        }
        match UnixStream::connect(&path) {
            Ok(mut stream) => {
                let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
                if stream.write_all(payload.as_bytes()).is_err() {
                    continue;
                }
                let _ = stream.flush();
                let mut line = String::new();
                let mut reader = BufReader::new(stream);
                if reader.read_line(&mut line).is_ok()
                    && let Ok(resp) = serde_json::from_str::<FocusResponse>(line.trim())
                    && resp.matched
                {
                    return Some(if resp.pid > 0 { resp.pid } else { pid });
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    ErrorKind::ConnectionRefused | ErrorKind::NotFound
                ) =>
            {
                let _ = fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
    None
}

/// Probe the default viewer instances directory for an existing instance
/// showing `req.target` (in the same `state_dir`).
pub fn try_focus_existing(req: &FocusRequest) -> Option<u32> {
    let dir = default_instances_dir();
    try_focus_existing_in_dir(&dir, req)
}

/// Build the Hyprland Lua snippet to reveal (if on a special workspace) and
/// focus an existing viewer window by its OS PID.
pub fn build_hyprland_focus_pid_lua(pid: u32) -> String {
    format!(
        concat!(
            "for _, w in ipairs(hl.get_windows()) do ",
            "  if w.pid == {pid} then ",
            "    local ws_name = (w.workspace and w.workspace.name) or \"\" ",
            "    if ws_name:sub(1, 8) == \"special:\" then ",
            "      local sname = ws_name:sub(9) ",
            "      local active_special = hl.get_active_special_workspace() ",
            "      if active_special == nil or active_special.name ~= ws_name then ",
            "        hl.dispatch(hl.dsp.workspace.toggle_special(sname)) ",
            "      end ",
            "    end ",
            "    hl.dispatch(hl.dsp.focus({{ window = w }})) ",
            "    hl.dispatch(hl.dsp.window.bring_to_top()) ",
            "    break ",
            "  end ",
            "end"
        ),
        pid = pid,
    )
}

/// Ask Hyprland to reveal (if hidden on a special workspace) and focus the
/// window owned by `pid`. Best-effort no-op outside Hyprland.
pub fn focus_hyprland_window_by_pid(pid: u32) -> bool {
    let has_hyprland =
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty());
    if !has_hyprland {
        return false;
    }
    let lua = build_hyprland_focus_pid_lua(pid);
    if let Ok(out) = std::process::Command::new("hyprctl")
        .args(["eval", &lua])
        .output()
        && out.status.success()
        && String::from_utf8_lossy(&out.stdout).trim() == "ok"
    {
        return true;
    }
    // Fallback for classic hyprctl dispatchers if Lua eval is unavailable.
    std::process::Command::new("hyprctl")
        .args(["dispatch", "focuswindow", &format!("pid:{pid}")])
        .status()
        .is_ok_and(|s| s.success())
}

/// Live registration handle for a running `hey-computer-viewer` process.
/// Unlinks its socket and stops the listener thread automatically on drop.
pub struct ViewerInstanceHandle {
    socket_path: PathBuf,
    current_target: Arc<Mutex<ViewerTarget>>,
    shutdown: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl ViewerInstanceHandle {
    /// Start listening on `<dir>/viewer-<pid>.sock` and return the handle plus
    /// an unbounded receiver for incoming matched focus requests.
    pub fn start_in_dir(
        dir: &Path,
        state_dir: Option<String>,
        initial_target: ViewerTarget,
    ) -> std::io::Result<(Self, mpsc::UnboundedReceiver<FocusRequest>)> {
        ensure_private_dir(dir)?;
        let pid = std::process::id();
        let socket_path = dir.join(format!("{SOCKET_PREFIX}{pid}{SOCKET_SUFFIX}"));
        let _ = fs::remove_file(&socket_path);

        let listener = UnixListener::bind(&socket_path)?;
        let _ = fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600));

        let current_target = Arc::new(Mutex::new(initial_target));
        let shutdown = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::unbounded_channel();

        let target_bg = Arc::clone(&current_target);
        let shutdown_bg = Arc::clone(&shutdown);
        let worker = std::thread::Builder::new()
            .name("hc-viewer-ipc".to_string())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if shutdown_bg.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(mut stream) = incoming else {
                        continue;
                    };
                    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
                    let mut line = String::new();
                    let mut reader = BufReader::new(match stream.try_clone() {
                        Ok(s) => s,
                        Err(_) => continue,
                    });
                    if reader.read_line(&mut line).is_err() {
                        continue;
                    }
                    let Ok(req) = serde_json::from_str::<FocusRequest>(line.trim()) else {
                        continue;
                    };
                    let matched = req.state_dir == state_dir
                        && target_bg
                            .lock()
                            .map(|cur| *cur == req.target)
                            .unwrap_or(false);
                    if matched {
                        let _ = tx.send(req);
                    }
                    let resp = FocusResponse { matched, pid };
                    if let Ok(encoded) = serde_json::to_string(&resp) {
                        let _ = stream.write_all(encoded.as_bytes());
                        let _ = stream.write_all(b"\n");
                        let _ = stream.flush();
                    }
                }
            })?;

        Ok((
            Self {
                socket_path,
                current_target,
                shutdown,
                worker: Some(worker),
            },
            rx,
        ))
    }

    /// Start listening in the default viewer instances directory.
    pub fn start(
        state_dir: Option<&Path>,
        initial_target: ViewerTarget,
    ) -> std::io::Result<(Self, mpsc::UnboundedReceiver<FocusRequest>)> {
        let dir = default_instances_dir();
        Self::start_in_dir(&dir, normalize_state_dir(state_dir), initial_target)
    }

    /// Update the target currently displayed by this viewer window (e.g. after
    /// switching threads in the History sidebar or opening a Project/Schedule).
    pub fn set_target(&self, next: ViewerTarget) {
        if let Ok(mut guard) = self.current_target.lock() {
            *guard = next;
        }
    }

    #[cfg(test)]
    pub fn current_target(&self) -> ViewerTarget {
        self.current_target
            .lock()
            .map(|g| g.clone())
            .unwrap_or(ViewerTarget::Empty)
    }
}

impl Drop for ViewerInstanceHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        // Wake the blocking `accept()` call so the listener thread exits cleanly.
        let _ = UnixStream::connect(&self.socket_path);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let _ = fs::remove_file(&self.socket_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hc-viewer-instance-test-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn matches_same_target_and_updates_dynamically_on_thread_switch() {
        let dir = scratch_dir("dynamic-switch");
        let state = Some("/tmp/state-a".to_string());
        let (handle, mut rx) = ViewerInstanceHandle::start_in_dir(
            &dir,
            state.clone(),
            ViewerTarget::Thread {
                conversation_id: 42,
            },
        )
        .expect("start listener");

        // Rename socket temporarily to a synthetic peer PID so `try_focus_existing_in_dir`
        // does not skip `my_pid`.
        let peer_sock = dir.join("viewer-999991.sock");
        fs::rename(&handle.socket_path, &peer_sock).unwrap();

        // 1. Different state_dir -> no match
        let wrong_state = FocusRequest {
            state_dir: Some("/tmp/state-b".to_string()),
            target: ViewerTarget::Thread {
                conversation_id: 42,
            },
            turn_id: Some(45),
            focus_composer: false,
            open_history: false,
            open_memory: false,
            recall_query: None,
            initial_find: None,
        };
        assert_eq!(try_focus_existing_in_dir(&dir, &wrong_state), None);

        // 2. Different conversation_id -> no match
        let diff_thread = FocusRequest {
            state_dir: state.clone(),
            target: ViewerTarget::Thread {
                conversation_id: 99,
            },
            turn_id: Some(99),
            focus_composer: false,
            open_history: false,
            open_memory: false,
            recall_query: None,
            initial_find: None,
        };
        assert_eq!(try_focus_existing_in_dir(&dir, &diff_thread), None);

        // 3. Same conversation_id -> matches and delivers FocusRequest
        let same_thread = FocusRequest {
            state_dir: state.clone(),
            target: ViewerTarget::Thread {
                conversation_id: 42,
            },
            turn_id: Some(45),
            focus_composer: true,
            open_history: false,
            open_memory: false,
            recall_query: None,
            initial_find: None,
        };
        assert_eq!(
            try_focus_existing_in_dir(&dir, &same_thread),
            Some(std::process::id())
        );
        let received = rx.try_recv().expect("focus request delivered");
        assert_eq!(received.turn_id, Some(45));
        assert!(received.focus_composer);

        // 4. Switch live target to conversation 77 -> 42 no longer matches, 77 matches
        handle.set_target(ViewerTarget::Thread {
            conversation_id: 77,
        });
        assert_eq!(
            handle.current_target(),
            ViewerTarget::Thread {
                conversation_id: 77
            }
        );
        assert_eq!(try_focus_existing_in_dir(&dir, &same_thread), None);
        let switched_req = FocusRequest {
            target: ViewerTarget::Thread {
                conversation_id: 77,
            },
            ..same_thread
        };
        assert_eq!(
            try_focus_existing_in_dir(&dir, &switched_req),
            Some(std::process::id())
        );

        // Restore path before Drop so cleanup succeeds cleanly.
        fs::rename(&peer_sock, &handle.socket_path).unwrap();
        drop(handle);
        assert!(
            !dir.join(format!("viewer-{}.sock", std::process::id()))
                .exists()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prunes_stale_dead_sockets_during_probe() {
        let dir = scratch_dir("stale-prune");
        let stale = dir.join("viewer-888888.sock");
        // Bind then drop a listener without unlinking to create a dead socket file.
        {
            let _listener = UnixListener::bind(&stale).unwrap();
        }
        assert!(stale.exists());

        let req = FocusRequest {
            state_dir: None,
            target: ViewerTarget::ProjectsOverview,
            turn_id: None,
            focus_composer: false,
            open_history: false,
            open_memory: false,
            recall_query: None,
            initial_find: None,
        };
        assert_eq!(try_focus_existing_in_dir(&dir, &req), None);
        assert!(!stale.exists(), "stale socket should be pruned");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hyprland_focus_lua_reveals_special_workspace_and_focuses_pid() {
        let lua = build_hyprland_focus_pid_lua(12345);
        assert!(lua.contains("w.pid == 12345"));
        assert!(lua.contains("special:"));
        assert!(lua.contains("toggle_special"));
        assert!(lua.contains("hl.dsp.focus"));
        assert!(lua.contains("bring_to_top"));
    }
}
