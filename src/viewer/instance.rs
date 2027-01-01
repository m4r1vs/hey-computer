//! Per-instance viewer registry & single-target focus deduplication.
//!
//! Each running `hey-computer-viewer` process binds a private Unix stream socket
//! at `$XDG_RUNTIME_DIR/hey-computer-viewers/viewer-<pid>.sock` (`0o600`) and
//! tracks its live [`ViewerTarget`] (the conversation or file currently
//! displayed).
//!
//! Before a newly launched viewer opens a GTK window, it queries live sibling
//! sockets in the same `state_dir`. If an existing instance already displays
//! the same target, it asks that instance to refresh/focus, tells Hyprland to
//! reveal and focus that window by PID, and exits cleanly without creating a
//! duplicate window.
//!
//! The overlay uses the same sockets when somebody speaks: [`hold`] makes all
//! windows silent and says what they show, and [`OpenWindow::hand_over`] gives the
//! words to one of them. One line of JSON goes each way ([`Request`]).

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use super::loader::ViewerThread;
use crate::viewer_core::voice::Place;

const IO_TIMEOUT: Duration = Duration::from_millis(250);
const SOCKET_PREFIX: &str = "viewer-";
const SOCKET_SUFFIX: &str = ".sock";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ViewerTarget {
    Thread {
        conversation_id: u64,
    },
    File {
        path: String,
    },
    /// All conversations.
    Empty,
}

/// What somebody asks of a window.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Request {
    /// To come to the front if it shows this. The answer is a [`FocusResponse`].
    Focus(FocusRequest),
    /// The key to speak is down: the window stops reading aloud and answers with
    /// its [`Place`].
    Hold {},
    /// These words were spoken for the window. With `question` they answer what
    /// this conversation asks. The answer is a [`FocusResponse`].
    Spoken {
        text: String,
        #[serde(default)]
        question: Option<u64>,
    },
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

/// What a window shows that has loaded this thread, or this file, or nothing.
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

/// Puts one request to the window behind a socket.
fn ask<R: DeserializeOwned>(socket: &Path, request: &Request) -> std::io::Result<R> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    stream.write_all(format!("{}\n", serde_json::to_string(request)?).as_bytes())?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(serde_json::from_str(line.trim())?)
}

/// Puts one request to every other window, and removes the sockets of those that
/// are gone.
fn ask_windows<R: DeserializeOwned>(
    dir: &Path,
    request: &Request,
) -> impl Iterator<Item = (PathBuf, R)> {
    let sockets = fs::read_dir(dir).into_iter().flatten().flatten();
    sockets.filter_map(move |entry| {
        let path = entry.path();
        if parse_socket_pid(&path)? == std::process::id() {
            return None;
        }
        match ask(&path, request) {
            Ok(answer) => Some((path, answer)),
            Err(err) => {
                if matches!(
                    err.kind(),
                    ErrorKind::ConnectionRefused | ErrorKind::NotFound
                ) {
                    let _ = fs::remove_file(&path);
                }
                None
            }
        }
    })
}

/// Probe live viewer sockets in `dir` and ask any instance displaying the same
/// `state_dir` + `target` to focus itself. Returns the matched PID if found.
pub fn try_focus_existing_in_dir(dir: &Path, req: &FocusRequest) -> Option<u32> {
    ask_windows(dir, &Request::Focus(req.clone()))
        .find_map(|(_, answer): (_, FocusResponse)| answer.matched.then_some(answer.pid))
}

/// Probe the default viewer instances directory for an existing instance
/// showing `req.target` (in the same `state_dir`).
pub fn try_focus_existing(req: &FocusRequest) -> Option<u32> {
    let dir = default_instances_dir();
    try_focus_existing_in_dir(&dir, req)
}

/// The window that somebody who speaks means.
#[derive(Debug)]
pub struct OpenWindow {
    socket: PathBuf,
    pub place: Place,
}

/// For the moment the key to speak goes down: every window is silent from now on.
/// Returns the one with the focus, else one that asks something.
pub fn hold() -> Option<OpenWindow> {
    hold_in_dir(&default_instances_dir())
}

fn hold_in_dir(dir: &Path) -> Option<OpenWindow> {
    ask_windows(dir, &Request::Hold {})
        .map(|(socket, place)| OpenWindow { socket, place })
        .max_by_key(|window| (window.place.has_focus, window.place.question.is_some()))
}

impl OpenWindow {
    /// What was spoken appears in the window as if it was typed there, and the
    /// window reads the answer aloud. `question` is the conversation whose question
    /// it answers. False if the window is gone.
    pub fn hand_over(&self, text: &str, question: Option<u64>) -> bool {
        let text = text.to_string();
        ask(&self.socket, &Request::Spoken { text, question })
            .is_ok_and(|answer: FocusResponse| answer.matched)
    }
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
    shown: Arc<Mutex<(ViewerTarget, Place)>>,
    shutdown: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl ViewerInstanceHandle {
    /// Start listening on `<dir>/viewer-<pid>.sock` and return the handle plus
    /// an unbounded receiver for the requests that the window has to do.
    pub fn start_in_dir(
        dir: &Path,
        state_dir: Option<String>,
        initial_target: ViewerTarget,
    ) -> std::io::Result<(Self, mpsc::UnboundedReceiver<Request>)> {
        ensure_private_dir(dir)?;
        let pid = std::process::id();
        let socket_path = dir.join(format!("{SOCKET_PREFIX}{pid}{SOCKET_SUFFIX}"));
        let _ = fs::remove_file(&socket_path);

        let listener = UnixListener::bind(&socket_path)?;
        let _ = fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600));

        let shown = Arc::new(Mutex::new((initial_target, Place::default())));
        let shutdown = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::unbounded_channel();

        let shown_bg = Arc::clone(&shown);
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
                    let Ok(req) = serde_json::from_str::<Request>(line.trim()) else {
                        continue;
                    };
                    let (target, place) = shown_bg
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .clone();
                    let matched = match &req {
                        Request::Focus(req) => req.state_dir == state_dir && target == req.target,
                        Request::Hold {} | Request::Spoken { .. } => true,
                    };
                    let answer = match &req {
                        Request::Hold {} => serde_json::to_string(&place),
                        Request::Focus(_) | Request::Spoken { .. } => {
                            serde_json::to_string(&FocusResponse { matched, pid })
                        }
                    };
                    if matched {
                        let _ = tx.send(req);
                    }
                    if let Ok(answer) = answer {
                        let _ = stream.write_all(format!("{answer}\n").as_bytes());
                    }
                }
            })?;

        Ok((
            Self {
                socket_path,
                shown,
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
    ) -> std::io::Result<(Self, mpsc::UnboundedReceiver<Request>)> {
        let dir = default_instances_dir();
        Self::start_in_dir(&dir, normalize_state_dir(state_dir), initial_target)
    }

    /// Update the target currently displayed by this viewer window (e.g. after
    /// opening another conversation).
    pub fn set_target(&self, next: ViewerTarget) {
        self.shown().0 = next;
    }

    /// What a spoken request finds here.
    pub fn set_place(&self, place: Place) {
        self.shown().1 = place;
    }

    fn shown(&self) -> MutexGuard<'_, (ViewerTarget, Place)> {
        self.shown.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub fn current_target(&self) -> ViewerTarget {
        self.shown().0.clone()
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
            recall_query: None,
            initial_find: None,
        };
        assert_eq!(
            try_focus_existing_in_dir(&dir, &same_thread),
            Some(std::process::id())
        );
        let Ok(Request::Focus(received)) = rx.try_recv() else {
            panic!("focus request not delivered");
        };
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
    fn a_hold_finds_the_window_and_the_words_get_there() {
        let dir = scratch_dir("spoken");
        let (handle, mut rx) =
            ViewerInstanceHandle::start_in_dir(&dir, None, ViewerTarget::Empty).unwrap();
        let peer = dir.join("viewer-999992.sock");
        fs::rename(&handle.socket_path, &peer).unwrap();
        let place = Place {
            question: Some(42),
            turn: Some(45),
            has_focus: true,
        };
        handle.set_place(place);

        let window = hold_in_dir(&dir).expect("the window");
        assert_eq!(window.place, place);
        assert!(matches!(rx.try_recv(), Ok(Request::Hold {})));
        assert!(window.hand_over("Yes please", place.question));
        assert!(matches!(
            rx.try_recv(),
            Ok(Request::Spoken { text, question: Some(42) }) if text == "Yes please"
        ));

        fs::rename(&peer, &handle.socket_path).unwrap();
        drop(handle);
        assert!(!window.hand_over("Too late", None));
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
            target: ViewerTarget::Empty,
            turn_id: None,
            focus_composer: false,
            open_history: false,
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
