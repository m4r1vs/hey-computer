//! Production GTK4 + WebKitGTK 6.0 desktop app (`hey-computer-viewer`).
//!
//! Serves the viewer shell and assets over a custom `hc://app/…` URI scheme,
//! injects the `window.heyComputer` / `window.sendPrompt` bridge and uncaught
//! widget error boundary at document start, enforces GTK4 + JS 5-step `Escape`
//! precedence and VIM navigation, provides hybrid `webkit6::FindController`
//! smartcase in-page search, streams on-demand TTS (`ReadAloud` + offline local
//! fallback), syncs `$HOME/.theme/mode`, GTK `prefer-dark-theme`, and
//! `$HOME/.theme/palette.json` via GIO `FileMonitor`, renders Schedules
//! overview/inspector views, streams live follow-up turns over
//! `hey-computer.sock`, sends the controls of cards to the daemon, and executes
//! the actions of this machine (`actions`).

pub mod actions;
pub mod instance;
pub mod loader;
pub mod palette;
pub mod stream;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, ValueEnum};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hey_computer::config::Config;
use hey_computer::ipc;
use hey_computer::projects::{self, ProjectStatus};
use hey_computer::protocol::{
    Reply, Request, StatusNote, TurnWidget, WidgetActionOutcome, WidgetSpec,
};
use hey_computer::render::{ExportDocument, ExportFormat, ExportScope, ExportTurn};
use hey_computer::store;
use hey_computer::viewer_core::{
    IncomingMessage, InvalidPayloadContext, IpcEnvelopeError, LiveCompletedTurnInput,
    build_available_profiles, build_live_completed_turn, build_live_stream_start_payload,
    build_profile_thinking_labels, build_shell_html, build_start_bridge_js,
    escape_json_for_inline_script, format_day_plan_confirm_prompt,
    format_day_plan_draft_reply_prompt, format_window_title, generate_random_hex_token,
    invalid_ipc_payload_events, local_now_ymd_hm, memory_snapshot_payload, mime_for_path,
    parse_card_picture_uri, parse_hc_local_image_uri, parse_optional_u64,
    query_history_feed_with_live_status_transport, resolve_assets_dir,
    resolve_live_prompt_visibility, resolve_local_image_path, safe_join_asset,
    thread_run_state_as_str, verify_ipc_envelope,
};
use serde::Deserialize as _;
use serde_json::{Value, json};
use webkit6::prelude::*;
use webkit6::{
    FindOptions, HardwareAccelerationPolicy, LoadEvent, NavigationPolicyDecision, NavigationType,
    PolicyDecisionType, PrintOperation, Settings as WebSettings, SnapshotOptions, SnapshotRegion,
    URISchemeRequest, UserContentInjectedFrames, UserContentManager, UserScript,
    UserScriptInjectionTime, WebContext, WebView,
};

use self::actions::{
    REMARKABLE_SEND_TIMEOUT, SnippetOutcome, ViewerResumeState, allocate_unique_export_path,
    approve_distill_changes, approve_distill_changes_remote, check_snippet_denied,
    copy_to_clipboard_persistent, execute_snippet_with_timeout, export_text_document_to_dir,
    format_snippet_confirm_preview, is_remarkable_available, load_viewer_resume_state,
    normalize_lexical, open_obsidian_note, open_path_with_xdg, plan_openhue_commands,
    resolve_downloads_dir, run_album_play, run_album_spin, run_openhue_plan, save_skill_files,
    save_to_vault, save_viewer_resume_state, send_url_to_remarkable, toggle_vault_journal_task,
    validate_remarkable_url,
};
use self::instance::{
    FocusRequest, ViewerInstanceHandle, ViewerTarget, focus_hyprland_window_by_pid,
    normalize_state_dir, resolve_initial_target, resolve_thread_target, try_focus_existing,
};
use self::loader::{
    ViewerHistoryFeed, ViewerThread, is_live_morning_brief, load_activated_day_plan_dates,
    preview_project_subpage,
};
use self::palette::{WallpaperPalette, detect_system_dark, load_wallpaper_palette};
use self::stream::{
    AskStreamParams, AttachStreamParams, CardActionReply, CardActionResult, CardPress, StartedTurn,
    StreamUiEvent, TtsUiEvent, normalize_ask_profile, send_projects_reload_best_effort,
    send_schedule_reload_best_effort, spawn_ask_stream, spawn_attach_stream, spawn_tts_stream,
};

/// No `-` outside the last element: see [`is_valid_app_id`].
const DEFAULT_APP_ID: &str = "hey_computer.answer";

/// GLib accepts `-` in every element of an application ID, xdg-desktop-portal
/// only in the last one. WebKitGTK writes the ID into the `.flatpak-info` of
/// its bubblewrap sandbox, so the portal treats the web process as a Flatpak
/// app; with an ID it rejects, every portal call from that process fails, and
/// xdg-desktop-portal 1.20.4 crashes on it (a NULL `GError` in
/// `authorize_callback`, hit by WebKit's `Realtime` request).
fn is_valid_app_id(id: &str) -> bool {
    gio::Application::id_is_valid(id)
        && id
            .rsplit_once('.')
            .is_some_and(|(head, _)| !head.contains('-'))
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

type StreamHandler = Box<dyn FnMut(StreamUiEvent)>;
type TtsHandler = Box<dyn FnMut(TtsUiEvent)>;

thread_local! {
    static STREAM_HANDLERS: RefCell<HashMap<u64, StreamHandler>> =
        RefCell::new(HashMap::new());
    static TTS_HANDLERS: RefCell<HashMap<u64, TtsHandler>> =
        RefCell::new(HashMap::new());
}

fn register_stream_handler(handler: impl FnMut(StreamUiEvent) + 'static) -> u64 {
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    STREAM_HANDLERS.with(|map| {
        map.borrow_mut().insert(seq, Box::new(handler));
    });
    seq
}

fn unregister_stream_handler(seq: u64) {
    if seq != 0 {
        STREAM_HANDLERS.with(|map| {
            map.borrow_mut().remove(&seq);
        });
    }
}

fn deliver_stream_event(seq: u64, event: StreamUiEvent) {
    let is_terminal = matches!(
        event,
        StreamUiEvent::Done { .. }
            | StreamUiEvent::Error { .. }
            | StreamUiEvent::AttachUnavailable { .. }
    );
    let mut maybe_cb = STREAM_HANDLERS.with(|map| {
        if is_terminal {
            map.borrow_mut().remove(&seq)
        } else {
            None
        }
    });

    if let Some(ref mut cb) = maybe_cb {
        cb(event);
        return;
    }

    // Borrow the callback outside `RefCell` in case the callback registers another stream.
    let mut taken = STREAM_HANDLERS.with(|map| map.borrow_mut().remove(&seq));
    if let Some(ref mut cb) = taken {
        cb(event);
    }
    if !is_terminal && let Some(cb) = taken {
        STREAM_HANDLERS.with(|map| {
            map.borrow_mut().insert(seq, cb);
        });
    }
}

fn register_tts_handler(handler: impl FnMut(TtsUiEvent) + 'static) -> u64 {
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    TTS_HANDLERS.with(|map| {
        map.borrow_mut().insert(seq, Box::new(handler));
    });
    seq
}

fn deliver_tts_event(seq: u64, event: TtsUiEvent) {
    let is_terminal = matches!(event, TtsUiEvent::Finished | TtsUiEvent::Error(_));
    let mut maybe_cb = TTS_HANDLERS.with(|map| {
        if is_terminal {
            map.borrow_mut().remove(&seq)
        } else {
            None
        }
    });
    if let Some(ref mut cb) = maybe_cb {
        cb(event);
        return;
    }
    let mut taken = TTS_HANDLERS.with(|map| map.borrow_mut().remove(&seq));
    if let Some(ref mut cb) = taken {
        cb(event);
    }
    if !is_terminal && let Some(cb) = taken {
        TTS_HANDLERS.with(|map| {
            map.borrow_mut().insert(seq, cb);
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ForceTheme {
    Light,
    Dark,
}

impl ForceTheme {
    fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "hey-computer-viewer",
    version,
    about = "Hey Computer desktop app (GTK4 + WebKitGTK 6.0)"
)]
pub struct Cli {
    /// Optional Markdown file to render directly (`answer-<ms>-<id>.md`), or a
    /// numeric turn ID (`42` / `#42`) when no matching file exists.
    pub file: Option<PathBuf>,

    /// Path to `config.toml` (defaults to `~/.config/hey-computer/config.toml`).
    #[arg(long, value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Daemon Unix socket path (defaults to `$HEY_COMPUTER_SOCKET` or `$XDG_RUNTIME_DIR/hey-computer.sock`).
    #[arg(long, value_name = "PATH")]
    pub socket: Option<PathBuf>,

    /// State directory containing `history.db` (overrides `config.state_dir`).
    #[arg(long, value_name = "DIR")]
    pub state_dir: Option<PathBuf>,

    /// Load the conversation thread for this turn ID from `history.db`.
    #[arg(long, value_name = "ID")]
    pub turn_id: Option<u64>,

    /// Open the Schedules overview.
    #[arg(long)]
    pub schedules: bool,

    /// Open the Schedule Inspector for a schedule ID or name (plus latest output).
    #[arg(long, value_name = "TARGET")]
    pub schedule: Option<String>,

    /// Open the Projects overview.
    #[arg(
        long,
        conflicts_with_all = ["turn_id", "schedule", "schedules", "resume", "project"]
    )]
    pub projects: bool,

    /// Open the Project Detail view for a project slug.
    #[arg(
        long,
        value_name = "SLUG",
        conflicts_with_all = ["turn_id", "schedule", "schedules", "resume", "projects"]
    )]
    pub project: Option<String>,

    /// Open the Conversations sidebar drawer on startup.
    #[arg(long)]
    pub history: bool,

    /// Open the Conversations sidebar drawer pre-filtered with this query.
    #[arg(long, value_name = "QUERY")]
    pub recall: Option<String>,

    /// Enable editorial drop caps initially (`D` toggles interactively).
    #[arg(long)]
    pub drop_cap: bool,

    /// Reopen the last viewed conversation/schedule at its saved scroll position.
    #[arg(long)]
    pub resume: bool,

    /// Open the Memory tab inside the sidebar drawer.
    #[arg(long)]
    pub memory: bool,

    /// Auto-focus the bottom "Ask Computer" composer on load.
    #[arg(long)]
    pub focus_composer: bool,

    /// Hidden theme override used strictly for deterministic headless `--snapshot` runs.
    #[arg(long, hide = true, value_enum, value_name = "MODE")]
    pub force_theme: Option<ForceTheme>,

    /// Hidden search query pre-opened on load strictly for deterministic `--snapshot` runs.
    #[arg(long, hide = true, value_name = "QUERY")]
    pub initial_find: Option<String>,

    /// Headless screenshot mode: wait for load + 350ms settle, save PNG, and exit 0.
    #[arg(long, value_name = "OUT.png")]
    pub snapshot: Option<PathBuf>,

    /// Initial window width in logical pixels.
    #[arg(long, default_value_t = 1000)]
    pub width: i32,

    /// Initial window height in logical pixels.
    #[arg(long, default_value_t = 1100)]
    pub height: i32,

    /// Optional GTK/Wayland application ID override.
    #[arg(long, default_value = DEFAULT_APP_ID, value_name = "APP_ID")]
    pub name: String,
}

struct AppState {
    cli: Cli,
    config: Config,
    state_dir: Option<PathBuf>,
    socket: Option<PathBuf>,
    transport: Option<hey_computer::transport::Transport>,
    vault: Option<PathBuf>,
    skills_dir: Option<PathBuf>,
    assets_dir: PathBuf,
    active_thread: RefCell<ViewerThread>,
    latest_turn_id: Cell<Option<u64>>,
    active_conversation_id: Cell<Option<u64>>,
    active_stream_abort: RefCell<Option<tokio::task::AbortHandle>>,
    active_stream_seq: Cell<u64>,
    active_schedule_target: RefCell<Option<String>>,
    active_project_slug: RefCell<Option<String>>,
    last_view_state: RefCell<ViewerResumeState>,
    hidden_turn_cache: RefCell<HashMap<u64, bool>>,
    last_persisted_state: RefCell<Option<ViewerResumeState>>,
    pending_persist: RefCell<Option<ViewerResumeState>>,
    persist_in_flight: Cell<bool>,
    history_search_gen: Cell<u64>,
    thread_load_gen: Cell<u64>,
    startup_deferred_schedules: bool,
    startup_deferred_projects: bool,
    startup_deferred_history: bool,
    initial_system_dark: bool,
    boot_json: String,
    initial_palette: Option<WallpaperPalette>,
    theme_monitors: RefCell<Vec<gio::FileMonitor>>,
    tts_cancel: RefCell<Option<tokio::sync::watch::Sender<bool>>>,
    tts_gen: Cell<u64>,
    clipboard_workers: RefCell<Vec<std::thread::JoinHandle<()>>>,
    active_print_op: RefCell<Option<PrintOperation>>,
    exported_paths: RefCell<HashSet<PathBuf>>,
    exported_dirs: RefCell<HashSet<PathBuf>>,
    exported_text_cache: RefCell<HashMap<PathBuf, String>>,
    app_id: String,
    external_editor_active: Cell<bool>,
    instance_handle: Option<ViewerInstanceHandle>,
    focus_rx: RefCell<Option<tokio::sync::mpsc::UnboundedReceiver<FocusRequest>>>,
}

impl AppState {
    fn is_remote_mode(&self) -> bool {
        self.config.is_remote_mode()
            || self
                .transport
                .as_ref()
                .is_some_and(hey_computer::transport::Transport::is_remote)
    }

    /// Local `<state_dir>` eligible for direct `history.db` / local store reads
    /// and writes. Always `None` in remote / Host Node mode so stale local
    /// databases can never be read or mutated.
    fn local_store_dir(&self) -> Option<&Path> {
        (!self.is_remote_mode())
            .then_some(self.state_dir.as_deref())
            .flatten()
    }

    fn effective_transport(&self) -> Option<hey_computer::transport::Transport> {
        self.transport.clone().or_else(|| {
            (!self.is_remote_mode())
                .then(|| {
                    self.socket
                        .clone()
                        .map(hey_computer::transport::Transport::LocalSocket)
                })
                .flatten()
        })
    }
}

fn is_local_daemon_not_running(err: &anyhow::Error) -> bool {
    err.downcast_ref::<ipc::NotRunning>().is_some()
}

fn dispatch_invalid_ipc_payload(webview: &WebView, ctx: &InvalidPayloadContext) {
    for ev in invalid_ipc_payload_events(ctx) {
        dispatch_to_js(webview, &ev);
    }
}

/// Compute Vim `smartcase` `webkit6::FindOptions`: case-insensitive + wrap
/// around unless `query` contains any uppercase character.
pub fn smartcase_find_options(query: &str) -> FindOptions {
    let has_upper = query.chars().any(char::is_uppercase);
    let mut opts = FindOptions::WRAP_AROUND;
    if !has_upper {
        opts |= FindOptions::CASE_INSENSITIVE;
    }
    opts
}

struct ResolvedStartup {
    thread: ViewerThread,
    latest_turn_id: Option<u64>,
    initial_view: &'static str,
    schedule_detail: Option<loader::ViewerScheduleDetail>,
    initial_schedule_target: Option<String>,
    project_detail: Option<loader::ViewerProjectDetail>,
    initial_project_slug: Option<String>,
    initial_scroll_y: f64,
    resume_state: ViewerResumeState,
    schedules: Vec<loader::ViewerScheduleSummary>,
    projects: Vec<loader::ViewerProjectSummary>,
    deferred_schedules: bool,
    deferred_projects: bool,
}

fn absolutize_path(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .map(|cwd| normalize_lexical(&cwd.join(&path)))
            .unwrap_or(path)
    }
}

fn resolve_startup_with_transport(
    cli: &Cli,
    config: &Config,
    state_dir: Option<&Path>,
    socket: Option<&Path>,
    transport: Option<&hey_computer::transport::Transport>,
) -> Result<ResolvedStartup> {
    let is_remote_mode = config.is_remote_mode()
        || transport.is_some_and(hey_computer::transport::Transport::is_remote);
    let local_db_dir = (!is_remote_mode).then_some(state_dir).flatten();
    let fallback_socket_transport = (transport.is_none() && !is_remote_mode)
        .then(|| socket.map(|p| hey_computer::transport::Transport::LocalSocket(p.to_path_buf())))
        .flatten();
    let effective_transport = transport.or(fallback_socket_transport.as_ref());

    let explicit_target = cli.turn_id.is_some()
        || cli.file.is_some()
        || cli.schedule.is_some()
        || cli.schedules
        || cli.project.is_some()
        || cli.projects;
    let saved_resume = if cli.resume && !explicit_target {
        load_viewer_resume_state(state_dir)
    } else {
        None
    };

    let mut effective_turn_id = cli.turn_id;
    let mut effective_file = cli.file.clone();
    let mut effective_schedule = cli.schedule.clone();
    let mut effective_schedules = cli.schedules;
    let mut effective_project = cli.project.clone();
    let mut effective_projects = cli.projects;
    let mut initial_scroll_y = 0.0;

    if let Some(ref saved) = saved_resume {
        match saved.view_mode.as_str() {
            "schedules_overview" => {
                effective_schedules = true;
                initial_scroll_y = saved.scroll_y;
            }
            "schedule_inspector" if saved.schedule_target.is_some() => {
                effective_schedule = saved.schedule_target.clone();
                initial_scroll_y = saved.scroll_y;
            }
            "projects_overview" => {
                effective_projects = true;
                initial_scroll_y = saved.scroll_y;
            }
            "project_detail" if saved.project_slug.is_some() => {
                effective_project = saved.project_slug.clone();
                initial_scroll_y = saved.scroll_y;
            }
            _ => {
                effective_turn_id = saved.turn_id;
                effective_file = saved.file.clone().filter(|p| p.exists());
                initial_scroll_y = saved.scroll_y;
            }
        }
    }

    let (mut initial_thread, mut latest_turn_id) = loader::resolve_initial_thread_with_transport(
        local_db_dir,
        effective_transport,
        effective_turn_id,
        effective_file.as_deref(),
        cli.drop_cap,
    )?;

    // When `--resume` points at a stale turn ID (e.g. from a pre-cutover local DB
    // or a pruned turn) and nothing matched, fall back to the most recent thread
    // instead of opening an empty window.
    if let Some(ref saved) = saved_resume
        && saved.view_mode == "thread"
        && saved.turn_id.is_some()
        && latest_turn_id.is_none()
        && initial_thread.turns.is_empty()
    {
        let (fallback_thread, fallback_latest) = loader::resolve_initial_thread_with_transport(
            local_db_dir,
            effective_transport,
            None,
            None,
            cli.drop_cap,
        )?;
        initial_thread = fallback_thread;
        latest_turn_id = fallback_latest;
        initial_scroll_y = 0.0;
    }

    // Only apply saved scroll offset when the resumed thread actually matched.
    if let Some(ref saved) = saved_resume
        && saved.view_mode == "thread"
    {
        let matched = if let Some(wanted_id) = saved.turn_id {
            initial_thread
                .turns
                .iter()
                .any(|t| t.turn_id == Some(wanted_id))
                || latest_turn_id == Some(wanted_id)
        } else {
            effective_file.is_some()
        };
        if !matched {
            initial_scroll_y = 0.0;
        }
    }

    let eager_all = cli.snapshot.is_some();
    let load_schedules_eager = eager_all || effective_schedules || effective_schedule.is_some();
    let load_projects_eager = eager_all || effective_projects || effective_project.is_some();

    let running_ids = if effective_schedules || effective_schedule.is_some() {
        stream::query_running_schedule_ids_with_transport(effective_transport)
    } else {
        Default::default()
    };
    let schedules = if load_schedules_eager {
        loader::load_schedule_summaries_with_transport(
            local_db_dir,
            effective_transport,
            &running_ids,
        )
    } else {
        Vec::new()
    };
    let projects_list = if load_projects_eager {
        loader::load_project_summaries_with_transport(config, local_db_dir, effective_transport)
    } else {
        Vec::new()
    };

    let mut initial_view = "thread";
    let mut schedule_detail = None;
    let mut initial_schedule_target = None;
    let mut project_detail = None;
    let mut initial_project_slug = None;

    if let Some(ref slug) = effective_project {
        match loader::load_project_detail_with_transport(
            config,
            local_db_dir,
            effective_transport,
            slug,
        ) {
            Ok(Some(detail)) => {
                initial_project_slug = Some(detail.summary.slug.clone());
                project_detail = Some(detail);
                initial_view = "project_detail";
            }
            Ok(None) => {
                eprintln!(
                    "hey-computer-viewer: project `{slug}` not found; opening projects overview"
                );
                initial_view = "projects_overview";
                initial_scroll_y = 0.0;
            }
            Err(err) => {
                tracing::warn!("cannot load project `{slug}`: {err:#}");
                initial_view = "projects_overview";
                initial_scroll_y = 0.0;
            }
        }
    } else if effective_projects {
        initial_view = "projects_overview";
    } else if let Some(ref target) = effective_schedule {
        match loader::load_schedule_detail_with_transport(
            local_db_dir,
            effective_transport,
            target,
            &running_ids,
            cli.drop_cap,
        ) {
            Ok(Some(detail)) => {
                if let Some(lt_id) = detail.latest_turn.as_ref().and_then(|t| t.turn_id) {
                    latest_turn_id = Some(lt_id);
                }
                initial_schedule_target = Some(detail.summary.name.clone());
                schedule_detail = Some(detail);
                initial_view = "schedule_inspector";
            }
            Ok(None) => {
                eprintln!(
                    "hey-computer-viewer: schedule `{target}` not found; opening schedules overview"
                );
                initial_view = "schedules_overview";
                initial_scroll_y = 0.0;
            }
            Err(err) => {
                tracing::warn!("cannot load schedule `{target}`: {err:#}");
                initial_view = "schedules_overview";
                initial_scroll_y = 0.0;
            }
        }
    } else if effective_schedules {
        initial_view = "schedules_overview";
    }

    let resume_state = ViewerResumeState {
        view_mode: initial_view.to_string(),
        turn_id: latest_turn_id,
        file: if initial_view == "thread" && latest_turn_id.is_none() {
            effective_file.filter(|p| p.exists()).map(absolutize_path)
        } else {
            None
        },
        schedule_target: initial_schedule_target.clone(),
        project_slug: initial_project_slug.clone(),
        scroll_y: initial_scroll_y,
    }
    .normalized();

    Ok(ResolvedStartup {
        thread: initial_thread,
        latest_turn_id,
        initial_view,
        schedule_detail,
        initial_schedule_target,
        project_detail,
        initial_project_slug,
        initial_scroll_y,
        resume_state,
        schedules,
        projects: projects_list,
        deferred_schedules: !load_schedules_eager,
        deferred_projects: !load_projects_eager,
    })
}

fn seed_hidden_cache_from_thread(state: &AppState, thread: &ViewerThread) {
    let mut cache = state.hidden_turn_cache.borrow_mut();
    for turn in &thread.turns {
        if let Some(id) = turn.turn_id {
            cache.insert(id, turn.hidden);
        }
    }
}

/// Synchronously persist `last_view_state` (used on startup, window close, and
/// unit tests). Live scroll/navigation updates should use
/// [`persist_view_state_async`] so the GTK4 main thread never blocks on SQLite
/// or disk I/O.
fn persist_view_state(state: &AppState) {
    if state.cli.snapshot.is_some() {
        return;
    }
    let current = state.last_view_state.borrow().normalized();
    if state.last_persisted_state.borrow().as_ref() == Some(&current) {
        return;
    }
    // Guard: never persist hidden caller/automated turns into `viewer_last.json`.
    if current.view_mode == "thread"
        && let Some(turn_id) = current.turn_id
    {
        let cached = state.hidden_turn_cache.borrow().get(&turn_id).copied();
        let is_hidden = match cached {
            Some(v) => v,
            None => {
                let queried = state
                    .local_store_dir()
                    .and_then(|dir| store::is_turn_hidden(dir, turn_id).ok())
                    .unwrap_or(false);
                state
                    .hidden_turn_cache
                    .borrow_mut()
                    .insert(turn_id, queried);
                queried
            }
        };
        if is_hidden {
            return;
        }
    }
    match save_viewer_resume_state(state.state_dir.as_deref(), &current) {
        Ok(()) => {
            *state.last_persisted_state.borrow_mut() = Some(current);
        }
        Err(err) => {
            tracing::debug!("failed saving viewer resume state: {err:#}");
        }
    }
}

fn sync_instance_target(state: &AppState) {
    let Some(ref handle) = state.instance_handle else {
        return;
    };
    let last = state.last_view_state.borrow();
    let thread = state.active_thread.borrow();
    let project_slug = state.active_project_slug.borrow();
    let schedule_target = state.active_schedule_target.borrow();
    let file_path = last.file.as_deref().map(Path::new);
    let mut target = resolve_initial_target(
        &last.view_mode,
        &thread,
        file_path,
        project_slug.as_deref().or(last.project_slug.as_deref()),
        schedule_target
            .as_deref()
            .or(last.schedule_target.as_deref()),
    );
    if matches!(target, ViewerTarget::Empty)
        && last.view_mode == "thread"
        && let Some(cid) = state
            .active_conversation_id
            .get()
            .or_else(|| state.latest_turn_id.get())
            .filter(|&id| id > 0)
    {
        target = ViewerTarget::Thread {
            conversation_id: cid,
        };
    }
    handle.set_target(target);
}

/// Single-flight, latest-wins background persistence for scroll and view-mode
/// updates so the GTK4 main thread never touches SQLite or disk while reading.
fn persist_view_state_async(state: &Rc<AppState>) {
    sync_instance_target(state);
    if state.cli.snapshot.is_some() || state.state_dir.is_none() {
        return;
    }
    let current = state.last_view_state.borrow().normalized();
    if state.last_persisted_state.borrow().as_ref() == Some(&current)
        && state.pending_persist.borrow().is_none()
    {
        return;
    }
    if current.view_mode == "thread"
        && let Some(turn_id) = current.turn_id
        && state.hidden_turn_cache.borrow().get(&turn_id) == Some(&true)
    {
        return;
    }

    *state.pending_persist.borrow_mut() = Some(current);
    if state.persist_in_flight.get() {
        return;
    }
    state.persist_in_flight.set(true);

    let state_clone = Rc::clone(state);
    glib::spawn_future_local(async move {
        loop {
            let Some(next_state) = state_clone.pending_persist.borrow_mut().take() else {
                state_clone.persist_in_flight.set(false);
                break;
            };
            if state_clone.last_persisted_state.borrow().as_ref() == Some(&next_state) {
                continue;
            }
            let turn_id_for_check = if next_state.view_mode == "thread" {
                next_state.turn_id
            } else {
                None
            };
            let cached_hidden = turn_id_for_check
                .and_then(|tid| state_clone.hidden_turn_cache.borrow().get(&tid).copied());
            if cached_hidden == Some(true) {
                continue;
            }
            let state_dir = state_clone.state_dir.clone();
            let local_db_dir = state_clone.local_store_dir().map(Path::to_path_buf);
            let to_save = next_state.clone();
            let outcome = gio::spawn_blocking(move || -> (Option<(u64, bool)>, Result<bool>) {
                let mut learned_hidden = None;
                if let Some(tid) = turn_id_for_check
                    && cached_hidden.is_none()
                {
                    let hidden = local_db_dir
                        .as_deref()
                        .and_then(|dir| store::is_turn_hidden(dir, tid).ok())
                        .unwrap_or(false);
                    learned_hidden = Some((tid, hidden));
                    if hidden {
                        return (learned_hidden, Ok(false));
                    }
                }
                match save_viewer_resume_state(state_dir.as_deref(), &to_save) {
                    Ok(()) => (learned_hidden, Ok(true)),
                    Err(err) => (learned_hidden, Err(err)),
                }
            })
            .await;

            if let Ok((learned, res)) = outcome {
                if let Some((tid, hidden)) = learned {
                    state_clone
                        .hidden_turn_cache
                        .borrow_mut()
                        .insert(tid, hidden);
                }
                match res {
                    Ok(true) => {
                        *state_clone.last_persisted_state.borrow_mut() = Some(next_state);
                    }
                    Ok(false) => {}
                    Err(err) => {
                        tracing::debug!("failed saving viewer resume state: {err:#}");
                    }
                }
            }
        }
    });
}

pub fn run() -> Result<()> {
    let cli = Cli::parse();

    let mut config = match Config::load(cli.config.as_deref()) {
        Ok(cfg) => cfg,
        Err(err) if cli.config.is_some() => return Err(err),
        Err(err) => {
            eprintln!("hey-computer-viewer: warning loading default config: {err:#}");
            Config::default()
        }
    };
    if let Some(ref sd) = cli.state_dir {
        config.state_dir = sd.clone();
    }

    let state_dir = cli.state_dir.clone().or_else(|| config.state_dir().ok());
    let socket = ipc::socket_path(cli.socket.as_deref()).ok();
    let is_remote_mode = config.is_remote_mode();
    let transport =
        match hey_computer::transport::Transport::resolve(&config, cli.socket.as_deref(), false) {
            Ok(t) => Some(t),
            Err(err) => {
                if is_remote_mode {
                    eprintln!(
                        "hey-computer-viewer: warning initializing remote transport: {err:#}"
                    );
                }
                None
            }
        };
    let local_store_dir = (!is_remote_mode).then_some(state_dir.as_deref()).flatten();
    let vault = (!config.instructions.vault.as_os_str().is_empty())
        .then(|| config.instructions.vault.clone());
    let skills_dir = config.user_skills_dir();
    let assets_dir = resolve_assets_dir();

    let startup = resolve_startup_with_transport(
        &cli,
        &config,
        state_dir.as_deref(),
        socket.as_deref(),
        transport.as_ref(),
    )?;
    let initial_thread = startup.thread;
    let latest_turn_id = startup.latest_turn_id;
    let initial_view = startup.initial_view;
    let schedule_detail = startup.schedule_detail;
    let initial_schedule_target = startup.initial_schedule_target;
    let project_detail = startup.project_detail;
    let initial_project_slug = startup.initial_project_slug;
    let initial_scroll_y = startup.initial_scroll_y;
    let initial_resume_state = startup.resume_state;
    let schedules = startup.schedules;
    let projects_list = startup.projects;

    let initial_recall_query = cli.recall.as_deref().unwrap_or("");
    let load_history_eager = cli.snapshot.is_some() || cli.history || cli.recall.is_some();
    let history_feed = if load_history_eager {
        query_history_feed_with_live_status_transport(
            local_store_dir,
            None,
            transport.as_ref(),
            initial_recall_query,
            30,
        )
    } else {
        ViewerHistoryFeed::default()
    };

    let system_dark = detect_system_dark();
    let resolved_dark = resolve_is_dark(cli.force_theme, system_dark);
    let theme_mode_str = cli.force_theme.map_or("auto", ForceTheme::as_str);
    let initial_palette = load_wallpaper_palette();
    let today_journal = format!("Journal/{}.md", store::local_today_ymd());
    let activated_day_plan_dates = load_activated_day_plan_dates(local_store_dir);
    let available_profiles = build_available_profiles(&config);
    let profile_thinking_labels = build_profile_thinking_labels(&config);
    let remarkable_available = is_remarkable_available(&config.present);

    let boot_payload = json!({
        "theme": theme_mode_str,
        "systemDark": system_dark,
        "resolvedTheme": if resolved_dark { "dark" } else { "light" },
        "palette": initial_palette,
        "dropCap": cli.drop_cap,
        "focusComposer": cli.focus_composer,
        "openHistory": cli.history || cli.recall.is_some(),
        "openMemory": cli.memory,
        "recallQuery": initial_recall_query,
        "availableProfiles": available_profiles,
        "profileThinkingLabels": profile_thinking_labels,
        "initialFindQuery": cli.initial_find.as_deref().unwrap_or(""),
        "initialScrollY": initial_scroll_y,
        "initialView": initial_view,
        "scheduleTarget": initial_schedule_target,
        "schedules": schedules,
        "scheduleDetail": schedule_detail,
        "projectSlug": initial_project_slug,
        "projects": projects_list,
        "projectDetail": project_detail,
        "vaultConfigured": vault.is_some(),
        "skillsDirConfigured": skills_dir.is_some(),
        "stateDirConfigured": state_dir.is_some(),
        "remarkableAvailable": remarkable_available,
        "remarkableDir": config.present.remarkable_dir,
        "todayJournalPath": today_journal,
        "activatedDayPlanDates": activated_day_plan_dates,
        "headless": cli.snapshot.is_some(),
        "thread": initial_thread,
        "latestTurnId": latest_turn_id,
        "activeThreads": history_feed.active_threads,
        "history": history_feed.items,
    });
    let boot_json = escape_json_for_inline_script(&serde_json::to_string(&boot_payload)?);

    let app_id = if is_valid_app_id(&cli.name) {
        cli.name.clone()
    } else {
        eprintln!(
            "hey-computer-viewer: invalid application ID `{}`; falling back to `{DEFAULT_APP_ID}`",
            cli.name
        );
        DEFAULT_APP_ID.to_string()
    };
    glib::set_prgname(Some(&app_id));

    let initial_target = resolve_initial_target(
        initial_view,
        &initial_thread,
        cli.file.as_deref(),
        initial_project_slug.as_deref(),
        initial_schedule_target.as_deref(),
    );

    let (instance_handle, focus_rx) = if cli.snapshot.is_none() {
        let focus_req = FocusRequest {
            state_dir: normalize_state_dir(state_dir.as_deref()),
            target: initial_target.clone(),
            turn_id: latest_turn_id,
            focus_composer: cli.focus_composer,
            open_history: cli.history || cli.recall.is_some(),
            open_memory: cli.memory,
            recall_query: cli.recall.clone(),
            initial_find: cli.initial_find.clone(),
        };
        if let Some(existing_pid) = try_focus_existing(&focus_req) {
            focus_hyprland_window_by_pid(existing_pid);
            return Ok(());
        }
        match ViewerInstanceHandle::start(state_dir.as_deref(), initial_target) {
            Ok((handle, rx)) => (Some(handle), Some(rx)),
            Err(err) => {
                tracing::debug!("cannot bind viewer instance socket: {err:#}");
                (None, None)
            }
        }
    } else {
        (None, None)
    };

    let initial_active_conv = initial_thread.active_conversation_id;
    let state = Rc::new(AppState {
        cli,
        config,
        state_dir,
        socket,
        transport,
        vault,
        skills_dir,
        assets_dir,
        active_thread: RefCell::new(initial_thread),
        latest_turn_id: Cell::new(latest_turn_id),
        active_conversation_id: Cell::new(initial_active_conv),
        active_stream_abort: RefCell::new(None),
        active_stream_seq: Cell::new(0),
        active_schedule_target: RefCell::new(initial_schedule_target),
        active_project_slug: RefCell::new(initial_project_slug),
        last_view_state: RefCell::new(initial_resume_state),
        hidden_turn_cache: RefCell::new(HashMap::new()),
        last_persisted_state: RefCell::new(None),
        pending_persist: RefCell::new(None),
        persist_in_flight: Cell::new(false),
        history_search_gen: Cell::new(0),
        thread_load_gen: Cell::new(0),
        startup_deferred_schedules: startup.deferred_schedules,
        startup_deferred_projects: startup.deferred_projects,
        startup_deferred_history: !load_history_eager,
        initial_system_dark: system_dark,
        boot_json,
        initial_palette,
        theme_monitors: RefCell::new(Vec::new()),
        tts_cancel: RefCell::new(None),
        tts_gen: Cell::new(0),
        clipboard_workers: RefCell::new(Vec::new()),
        active_print_op: RefCell::new(None),
        exported_paths: RefCell::new(HashSet::new()),
        exported_dirs: RefCell::new(HashSet::new()),
        exported_text_cache: RefCell::new(HashMap::new()),
        app_id: app_id.clone(),
        external_editor_active: Cell::new(false),
        instance_handle,
        focus_rx: RefCell::new(focus_rx),
    });
    seed_hidden_cache_from_thread(&state, &state.active_thread.borrow());
    persist_view_state(&state);

    let app = gtk4::Application::builder()
        .application_id(&app_id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let state_for_activate = Rc::clone(&state);
    app.connect_activate(move |app| {
        build_ui(app, &state_for_activate);
    });

    // Pass empty argv so GTK does not reject clap's custom flags (`--turn-id`, `--snapshot`, etc.).
    let exit = app.run_with_args::<&str>(&[]);

    // Drain any in-flight `wl-copy` / clipboard worker threads before exiting so
    // copying right before `q`/`Esc` still completes handoff to the background owner.
    for handle in state.clipboard_workers.borrow_mut().drain(..) {
        let _ = handle.join();
    }

    if exit != glib::ExitCode::SUCCESS {
        std::process::exit(1);
    }
    Ok(())
}

fn build_ui(app: &gtk4::Application, state: &Rc<AppState>) {
    let web_context = WebContext::new();
    let assets_dir = state.assets_dir.clone();
    let vault_dir = state.vault.clone();
    let boot_json = state.boot_json.clone();
    let force_theme = state.cli.force_theme;
    let fallback_palette = state.initial_palette.clone();
    let initial_system_dark = state.initial_system_dark;
    // A picture for `--snapshot` has nothing behind it.
    let glass = state.cli.snapshot.is_none();
    let first_index_load = Cell::new(true);
    let asset_cache: RefCell<HashMap<String, glib::Bytes>> = RefCell::new(HashMap::new());
    let state_for_pictures = Rc::clone(state);
    let pictures = Arc::new(stream::CardPictures::default());

    web_context.register_uri_scheme("hc", move |request| {
        let uri = request.uri().map(|uri| uri.to_string()).unwrap_or_default();
        if let Some(wanted) = parse_card_picture_uri(&uri) {
            let transport = state_for_pictures.effective_transport();
            serve_card_picture(request, wanted, transport, Arc::clone(&pictures));
            return;
        }
        serve_hc_scheme_request(
            request,
            &assets_dir,
            vault_dir.as_deref(),
            &boot_json,
            force_theme,
            fallback_palette.as_ref(),
            initial_system_dark,
            glass,
            &first_index_load,
            &asset_cache,
        );
    });

    let ipc_token = generate_random_hex_token(32);
    let ucm = UserContentManager::new();
    let bridge_script = UserScript::new(
        &build_start_bridge_js(&ipc_token),
        UserContentInjectedFrames::TopFrame,
        UserScriptInjectionTime::Start,
        &[],
        &[],
    );
    ucm.add_script(&bridge_script);
    let _ = ucm.register_script_message_handler("hc", None);

    let settings = WebSettings::new();
    settings.set_enable_javascript(true);
    settings.set_enable_smooth_scrolling(true);
    settings.set_enable_developer_extras(state.cli.snapshot.is_none());
    if state.cli.snapshot.is_none() {
        settings.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Always);
    }

    let webview = WebView::builder()
        .web_context(&web_context)
        .user_content_manager(&ucm)
        .settings(&settings)
        .hexpand(true)
        .vexpand(true)
        .build();

    let initial_dark = resolve_is_dark(state.cli.force_theme, state.initial_system_dark);
    apply_webview_bg(&webview, state.cli.force_theme, initial_dark, glass);

    let copy = hey_computer::copy::shared();
    let window_title = if let Some(ref slug) = *state.active_project_slug.borrow() {
        format_window_title(slug)
    } else if state.last_view_state.borrow().view_mode == "projects_overview" {
        format_window_title(&copy.sections.projects)
    } else if let Some(ref target) = *state.active_schedule_target.borrow() {
        format_window_title(target)
    } else if state.last_view_state.borrow().view_mode == "schedules_overview"
        || state.cli.schedules
    {
        format_window_title(&copy.sections.schedules)
    } else {
        let t = state.active_thread.borrow();
        format_window_title(&t.title)
    };

    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title(&window_title)
        .default_width(state.cli.width)
        .default_height(state.cli.height)
        .child(&webview)
        .build();
    if glass {
        clear_window_bg(&window);
    }

    // Stop any active TTS stream, detach any active stream reader without
    // cancelling the daemon turn, and persist last reading position on close.
    let state_for_close = Rc::clone(state);
    let wv_for_close = webview.clone();
    window.connect_close_request(move |_| {
        persist_view_state(&state_for_close);
        stop_active_tts(&state_for_close, &wv_for_close);
        detach_active_stream(&state_for_close);
        glib::Propagation::Proceed
    });

    // GTK4 defense-in-depth keyboard controllers:
    // 1. Capture: handles `Escape` before `page_ready` and `Ctrl+q` always
    //    (`Ctrl+w` is handled in JS so it deletes a word in inputs and closes in Normal mode).
    // 2. Bubble: fallback on unhandled `Escape` so the window always closes cleanly.
    let page_ready = Rc::new(Cell::new(false));
    {
        let capture = gtk4::EventControllerKey::new();
        capture.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let win_cap = window.clone();
        let ready_cap = Rc::clone(&page_ready);
        capture.connect_key_pressed(move |_ctrl, key, _keycode, mods| {
            let ctrl_only = mods.contains(gdk::ModifierType::CONTROL_MASK)
                && !mods.contains(gdk::ModifierType::ALT_MASK)
                && !mods.contains(gdk::ModifierType::SUPER_MASK);
            if ctrl_only && matches!(key, gdk::Key::q | gdk::Key::Q) {
                win_cap.close();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Escape && !ready_cap.get() {
                win_cap.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(capture);

        let bubble = gtk4::EventControllerKey::new();
        bubble.set_propagation_phase(gtk4::PropagationPhase::Bubble);
        let win_bub = window.clone();
        bubble.connect_key_pressed(move |_ctrl, key, _keycode, _mods| {
            if key == gdk::Key::Escape {
                win_bub.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(bubble);
    }

    // Wire WebKitGTK FindController signals (`/` hybrid search pill).
    if let Some(find_ctrl) = webview.find_controller() {
        let wv_found = webview.clone();
        find_ctrl.connect_found_text(move |_fc, match_count| {
            dispatch_to_js(
                &wv_found,
                &json!({
                    "type": "find_status",
                    "found": true,
                    "count": match_count,
                }),
            );
        });
        let wv_counted = webview.clone();
        find_ctrl.connect_counted_matches(move |_fc, match_count| {
            dispatch_to_js(
                &wv_counted,
                &json!({
                    "type": "find_status",
                    "found": match_count > 0,
                    "count": match_count,
                }),
            );
        });
        let wv_failed = webview.clone();
        find_ctrl.connect_failed_to_find_text(move |_fc| {
            dispatch_to_js(
                &wv_failed,
                &json!({
                    "type": "find_status",
                    "found": false,
                    "count": 0,
                }),
            );
        });
    }

    // Disarm external navigations: keep `hc://app/…` inside WebView, open clicked links externally.
    let is_headless = state.cli.snapshot.is_some();
    let wv_for_policy = webview.clone();
    webview.connect_decide_policy(move |_wv, decision, decision_type| {
        if (decision_type == PolicyDecisionType::NavigationAction
            || decision_type == PolicyDecisionType::NewWindowAction)
            && let Ok(nav_decision) = decision.clone().downcast::<NavigationPolicyDecision>()
            && let Some(action) = nav_decision.navigation_action()
            && let Some(req) = action.request()
            && let Some(uri) = req.uri()
        {
            let uri_str = uri.as_str();
            if uri_str.starts_with("hc://app/")
                || uri_str.starts_with("about:blank")
                || uri_str == "about:srcdoc"
            {
                decision.use_();
                return true;
            }
            decision.ignore();
            if !is_headless
                && (action.navigation_type() == NavigationType::LinkClicked
                    || decision_type == PolicyDecisionType::NewWindowAction)
                && (uri_str.starts_with("https://")
                    || uri_str.starts_with("http://")
                    || uri_str.starts_with("mailto:"))
            {
                let _ = gio::AppInfo::launch_default_for_uri(uri_str, gio::AppLaunchContext::NONE);
                dispatch_to_js(
                    &wv_for_policy,
                    &json!({
                        "type": "toast",
                        "message": format!("Opened external link: {uri_str}"),
                        "kind": "info"
                    }),
                );
            }
            return true;
        }
        false
    });

    let state_for_ipc = Rc::clone(state);
    let wv_for_ipc = webview.clone();
    let win_for_ipc = window.clone();
    let expected_ipc_token = ipc_token;
    ucm.connect_script_message_received(Some("hc"), move |_ucm, js_val| {
        let raw_json = if js_val.is_string() {
            js_val.to_str().to_string()
        } else {
            js_val.to_json(0).map(|s| s.to_string()).unwrap_or_default()
        };
        match verify_ipc_envelope(&raw_json, &expected_ipc_token) {
            Ok(msg) => {
                handle_ipc_message(&msg, &state_for_ipc, &wv_for_ipc, &win_for_ipc);
            }
            Err(IpcEnvelopeError::InvalidEnvelopeOrToken) => {
                tracing::warn!("ignoring viewer IPC message with missing or invalid bridge token");
            }
            Err(IpcEnvelopeError::InvalidPayload(ctx)) => {
                tracing::warn!(
                    msg_type = ?ctx.msg_type,
                    error = %ctx.error,
                    "failed to deserialize viewer IPC payload"
                );
                dispatch_invalid_ipc_payload(&wv_for_ipc, &ctx);
            }
        }
    });

    setup_live_theme_watcher(&webview, state);

    // Always grab focus on LoadEvent::Finished, mark page_ready for Escape
    // precedence, and kick off one-shot background warmup for deferred drawers.
    let focus_composer = state.cli.focus_composer;
    let ready_for_load = Rc::clone(&page_ready);
    let state_for_warmup = Rc::clone(state);
    let warmup_started = Cell::new(false);
    webview.connect_load_changed(move |wv, event| {
        if event == LoadEvent::Finished {
            ready_for_load.set(true);
            wv.grab_focus();
            if focus_composer {
                dispatch_to_js(wv, &json!({ "type": "focus_composer" }));
            }
            if !warmup_started.replace(true) && state_for_warmup.cli.snapshot.is_none() {
                let st = Rc::clone(&state_for_warmup);
                let wv_warm = wv.clone();
                glib::idle_add_local_once(move || {
                    dispatch_startup_warmup(&st, &wv_warm);
                    if st.last_view_state.borrow().view_mode == "thread"
                        && let Some(conv_id) = st.active_conversation_id.get()
                    {
                        start_attach_stream(&st, &wv_warm, conv_id);
                    }
                });
            }
        }
    });

    if let Some(snapshot_out) = state.cli.snapshot.clone() {
        let app_clone = app.clone();
        let captured = Rc::new(Cell::new(false));
        let captured_for_load = Rc::clone(&captured);
        webview.connect_load_changed(move |wv, event| {
            if event != LoadEvent::Finished || captured_for_load.get() {
                return;
            }
            captured_for_load.set(true);
            let wv = wv.clone();
            let out = snapshot_out.clone();
            let app_inner = app_clone.clone();
            glib::timeout_add_local_once(Duration::from_millis(350), move || {
                capture_snapshot_and_quit(&wv, &out, &app_inner);
            });
        });
    }

    if let Some(mut focus_rx) = state.focus_rx.borrow_mut().take() {
        let state_focus = Rc::clone(state);
        let wv_focus = webview.clone();
        let win_focus = window.clone();
        glib::spawn_future_local(async move {
            while let Some(req) = focus_rx.recv().await {
                if let ViewerTarget::Thread { conversation_id } = req.target
                    && state_focus.active_stream_abort.borrow().is_none()
                {
                    let target_tid = req.turn_id.unwrap_or(conversation_id);
                    let cur_tid = state_focus.latest_turn_id.get();
                    if cur_tid != Some(target_tid) {
                        let local_dir = state_focus.local_store_dir().map(Path::to_path_buf);
                        let transport = state_focus.effective_transport();
                        let drop_cap = state_focus.cli.drop_cap;
                        let st = Rc::clone(&state_focus);
                        let wv = wv_focus.clone();
                        let win = win_focus.clone();
                        let load_gen = st.thread_load_gen.get().wrapping_add(1);
                        st.thread_load_gen.set(load_gen);
                        glib::spawn_future_local(async move {
                            let outcome = gio::spawn_blocking(move || {
                                let loaded = loader::load_thread_for_turn_with_transport(
                                    local_dir.as_deref(),
                                    transport.as_ref(),
                                    target_tid,
                                    drop_cap,
                                )?;
                                let dates = load_activated_day_plan_dates(local_dir.as_deref());
                                Ok::<_, anyhow::Error>((loaded, dates))
                            })
                            .await;
                            if st.thread_load_gen.get() != load_gen {
                                return;
                            }
                            if let Ok(Ok((Some((thread, latest_id)), dates))) = outcome {
                                seed_hidden_cache_from_thread(&st, &thread);
                                st.latest_turn_id.set(Some(latest_id));
                                st.active_conversation_id.set(thread.active_conversation_id);
                                win.set_title(Some(&format_window_title(&thread.title)));
                                let target = resolve_thread_target(&thread, None);
                                if let Some(ref handle) = st.instance_handle {
                                    handle.set_target(target);
                                }
                                dispatch_to_js(
                                    &wv,
                                    &json!({
                                        "type": "thread_loaded",
                                        "turnId": target_tid,
                                        "latestTurnId": latest_id,
                                        "thread": &thread,
                                        "activatedDayPlanDates": dates,
                                    }),
                                );
                                *st.active_thread.borrow_mut() = thread;
                            }
                        });
                    }
                }
                dispatch_to_js(
                    &wv_focus,
                    &json!({
                        "type": "viewer_focus",
                        "focusComposer": req.focus_composer,
                        "openHistory": req.open_history,
                        "openMemory": req.open_memory,
                        "recallQuery": req.recall_query,
                        "initialFind": req.initial_find,
                    }),
                );
                win_focus.present();
            }
        });
    }

    webview.load_uri("hc://app/index.html");
    window.present();
}

fn stop_active_tts(state: &AppState, webview: &WebView) {
    let next_gen = state.tts_gen.get().wrapping_add(1);
    state.tts_gen.set(next_gen);
    if let Some(tx) = state.tts_cancel.borrow_mut().take() {
        let _ = tx.send(true);
    }
    dispatch_to_js(webview, &json!({ "type": "tts_state", "speaking": false }));
}

fn start_tts(state: &Rc<AppState>, webview: &WebView, text: String) {
    stop_active_tts(state, webview);
    if text.trim().is_empty() {
        return;
    }

    let generation = state.tts_gen.get().wrapping_add(1);
    state.tts_gen.set(generation);

    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    *state.tts_cancel.borrow_mut() = Some(cancel_tx);

    dispatch_to_js(webview, &json!({ "type": "tts_state", "speaking": true }));

    let wv = webview.clone();
    let state_clone = Rc::clone(state);
    let seq = register_tts_handler(move |ev| {
        if state_clone.tts_gen.get() != generation {
            return;
        }
        match ev {
            TtsUiEvent::Started => {
                dispatch_to_js(&wv, &json!({ "type": "tts_state", "speaking": true }));
            }
            TtsUiEvent::Finished => {
                let _ = state_clone.tts_cancel.borrow_mut().take();
                dispatch_to_js(&wv, &json!({ "type": "tts_state", "speaking": false }));
            }
            TtsUiEvent::Error(err_msg) => {
                let _ = state_clone.tts_cancel.borrow_mut().take();
                dispatch_to_js(&wv, &json!({ "type": "tts_state", "speaking": false }));
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "toast",
                        "kind": "warn",
                        "message": err_msg,
                    }),
                );
            }
        }
    });

    spawn_tts_stream(
        state.socket.clone(),
        state.config.present.speak.clone(),
        text,
        cancel_rx,
        move |ev| {
            deliver_tts_event(seq, ev);
        },
    );
}

fn dispatch_history_refresh(
    state: &Rc<AppState>,
    webview: &WebView,
    query: String,
    bump_gen: bool,
) {
    let expected_gen = if bump_gen {
        let next = state.history_search_gen.get().wrapping_add(1);
        state.history_search_gen.set(next);
        next
    } else {
        state.history_search_gen.get()
    };
    let local_dir = state.local_store_dir().map(Path::to_path_buf);
    let transport = state.effective_transport();
    let wv = webview.clone();
    let state_clone = Rc::clone(state);
    glib::spawn_future_local(async move {
        let query_for_bg = query.clone();
        let feed = gio::spawn_blocking(move || {
            query_history_feed_with_live_status_transport(
                local_dir.as_deref(),
                None,
                transport.as_ref(),
                &query_for_bg,
                30,
            )
        })
        .await
        .unwrap_or_default();
        if state_clone.history_search_gen.get() != expected_gen {
            return;
        }
        dispatch_to_js(
            &wv,
            &json!({
                "type": "history_results",
                "query": query,
                "activeThreads": feed.active_threads,
                "results": feed.items,
                "items": feed.items,
            }),
        );
    });
}

fn dispatch_startup_warmup(state: &Rc<AppState>, webview: &WebView) {
    if state.startup_deferred_history {
        dispatch_history_refresh(state, webview, String::new(), false);
    }
    if state.startup_deferred_schedules {
        dispatch_schedules_refresh(state, webview);
    }
    if state.startup_deferred_projects {
        dispatch_projects_refresh(state, webview, false);
    }
}

fn dispatch_schedules_refresh(state: &Rc<AppState>, webview: &WebView) {
    let local_dir = state.local_store_dir().map(Path::to_path_buf);
    let transport = state.effective_transport();
    let wv = webview.clone();
    glib::spawn_future_local(async move {
        let schedules = gio::spawn_blocking(move || {
            let running = stream::query_running_schedule_ids_with_transport(transport.as_ref());
            loader::load_schedule_summaries_with_transport(
                local_dir.as_deref(),
                transport.as_ref(),
                &running,
            )
        })
        .await
        .unwrap_or_default();
        dispatch_to_js(
            &wv,
            &json!({
                "type": "schedules_loaded",
                "schedules": schedules,
            }),
        );
    });
}

fn dispatch_open_schedule(
    state: &Rc<AppState>,
    webview: &WebView,
    window: &gtk4::ApplicationWindow,
    target: String,
) {
    let local_dir = state.local_store_dir().map(Path::to_path_buf);
    let transport = state.effective_transport();
    let drop_cap = state.cli.drop_cap;
    let wv = webview.clone();
    let win = window.clone();
    let state_clone = Rc::clone(state);
    let target_for_err = target.clone();
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || {
            let running = stream::query_running_schedule_ids_with_transport(transport.as_ref());
            loader::load_schedule_detail_with_transport(
                local_dir.as_deref(),
                transport.as_ref(),
                &target,
                &running,
                drop_cap,
            )
        })
        .await;

        match result {
            Ok(Ok(Some(detail))) => {
                if let Some(lt_id) = detail.latest_turn.as_ref().and_then(|t| t.turn_id) {
                    state_clone.latest_turn_id.set(Some(lt_id));
                }
                *state_clone.active_schedule_target.borrow_mut() =
                    Some(detail.summary.name.clone());
                *state_clone.active_project_slug.borrow_mut() = None;
                {
                    let mut last = state_clone.last_view_state.borrow_mut();
                    last.view_mode = "schedule_inspector".to_string();
                    last.turn_id = detail.latest_turn.as_ref().and_then(|t| t.turn_id);
                    last.file = None;
                    last.schedule_target = Some(detail.summary.name.clone());
                    last.project_slug = None;
                    last.scroll_y = 0.0;
                }
                persist_view_state_async(&state_clone);
                win.set_title(Some(&format_window_title(&detail.summary.title)));
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "schedule_loaded",
                        "target": detail.summary.name,
                        "detail": detail,
                    }),
                );
            }
            Ok(Ok(None)) => {
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "toast",
                        "kind": "warn",
                        "message": format!("Schedule `{target_for_err}` not found"),
                    }),
                );
                dispatch_schedules_refresh(&state_clone, &wv);
            }
            Ok(Err(err)) => {
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "toast",
                        "kind": "error",
                        "message": format!("Failed loading schedule `{target_for_err}`: {err:#}"),
                    }),
                );
            }
            Err(_) => {}
        }
    });
}

fn dispatch_projects_refresh(state: &Rc<AppState>, webview: &WebView, include_all: bool) {
    let config = effective_memory_config(state);
    let local_dir = state.local_store_dir().map(Path::to_path_buf);
    let transport = state.effective_transport();
    let wv = webview.clone();
    glib::spawn_future_local(async move {
        let projects_list = gio::spawn_blocking(move || {
            loader::load_project_summaries_with_transport(
                &config,
                local_dir.as_deref(),
                transport.as_ref(),
            )
        })
        .await
        .unwrap_or_default();
        dispatch_to_js(
            &wv,
            &json!({
                "type": "projects_loaded",
                "projects": projects_list,
                "includeAll": include_all,
            }),
        );
    });
}

fn dispatch_open_project(
    state: &Rc<AppState>,
    webview: &WebView,
    window: &gtk4::ApplicationWindow,
    slug: String,
) {
    let config = effective_memory_config(state);
    let local_dir = state.local_store_dir().map(Path::to_path_buf);
    let transport = state.effective_transport();
    let wv = webview.clone();
    let win = window.clone();
    let state_clone = Rc::clone(state);
    let slug_for_err = slug.clone();
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || {
            loader::load_project_detail_with_transport(
                &config,
                local_dir.as_deref(),
                transport.as_ref(),
                &slug,
            )
        })
        .await;

        match result {
            Ok(Ok(Some(detail))) => {
                *state_clone.active_project_slug.borrow_mut() = Some(detail.summary.slug.clone());
                *state_clone.active_schedule_target.borrow_mut() = None;
                {
                    let mut last = state_clone.last_view_state.borrow_mut();
                    last.view_mode = "project_detail".to_string();
                    last.file = None;
                    last.schedule_target = None;
                    last.project_slug = Some(detail.summary.slug.clone());
                    last.scroll_y = 0.0;
                }
                persist_view_state_async(&state_clone);
                win.set_title(Some(&format_window_title(&detail.summary.title)));
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "project_loaded",
                        "slug": detail.summary.slug,
                        "detail": detail,
                    }),
                );
            }
            Ok(Ok(None)) => {
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "toast",
                        "kind": "warn",
                        "message": format!("Project `{slug_for_err}` not found"),
                    }),
                );
                dispatch_projects_refresh(&state_clone, &wv, false);
            }
            Ok(Err(err)) => {
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "toast",
                        "kind": "error",
                        "message": format!("Failed loading project `{slug_for_err}`: {err:#}"),
                    }),
                );
            }
            Err(_) => {}
        }
    });
}

fn copy_text_to_clipboard(
    state: &AppState,
    webview: &WebView,
    text: &str,
    label: Option<&str>,
    silent: bool,
) {
    let clipboard_cmd = state.config.present.clipboard.clone();
    if !clipboard_cmd.is_empty() {
        // Reap completed clipboard threads so the handle list stays tiny.
        let mut workers = state.clipboard_workers.borrow_mut();
        let mut i = 0;
        while i < workers.len() {
            if workers[i].is_finished() {
                let _ = workers.swap_remove(i).join();
            } else {
                i += 1;
            }
        }
        let text_owned = text.to_string();
        match std::thread::Builder::new()
            .name("hc-viewer-clipboard".to_string())
            .spawn(move || {
                if let Err(err) = copy_to_clipboard_persistent(
                    &clipboard_cmd,
                    &text_owned,
                    Duration::from_secs(2),
                ) {
                    tracing::debug!(
                        "persistent clipboard command failed, falling back to GTK clipboard: {err:#}"
                    );
                    glib::idle_add_once(move || {
                        if let Some(display) = gdk::Display::default() {
                            display.clipboard().set_text(&text_owned);
                        }
                    });
                }
            }) {
            Ok(handle) => workers.push(handle),
            Err(err) => {
                tracing::debug!("failed to spawn clipboard worker: {err}");
                if let Some(display) = gdk::Display::default() {
                    display.clipboard().set_text(text);
                }
            }
        }
    } else if let Some(display) = gdk::Display::default() {
        display.clipboard().set_text(text);
    }
    if !silent {
        let toast_label = label
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Copied to clipboard");
        dispatch_to_js(
            webview,
            &json!({
                "type": "toast",
                "message": toast_label,
                "kind": "ok"
            }),
        );
    }
}

fn handle_ipc_message(
    msg: &IncomingMessage,
    state: &Rc<AppState>,
    webview: &WebView,
    window: &gtk4::ApplicationWindow,
) {
    match msg.msg_type.as_str() {
        "copy" => {
            let text = msg.text.as_deref().unwrap_or("");
            copy_text_to_clipboard(state, webview, text, msg.label.as_deref(), msg.silent);
        }
        "find_search" => {
            if let Some(fc) = webview.find_controller() {
                let query = msg.query.as_deref().unwrap_or("");
                if query.is_empty() {
                    fc.search_finish();
                } else {
                    let opts = smartcase_find_options(query).bits();
                    fc.search(query, opts, 1000);
                    fc.count_matches(query, opts, 1000);
                }
            }
        }
        "find_next" => {
            if let Some(fc) = webview.find_controller() {
                fc.search_next();
            }
        }
        "find_prev" => {
            if let Some(fc) = webview.find_controller() {
                fc.search_previous();
            }
        }
        "find_close" => {
            if let Some(fc) = webview.find_controller() {
                fc.search_finish();
            }
        }
        "speak_text" => {
            let text = msg.text.clone().unwrap_or_default();
            start_tts(state, webview, text);
        }
        "stop_tts" => {
            stop_active_tts(state, webview);
        }
        "sync_active_thread" => {
            if let Some(ref th_val) = msg.thread
                && let Ok(parsed) = serde_json::from_value::<ViewerThread>(th_val.clone())
            {
                seed_hidden_cache_from_thread(state, &parsed);
                *state.active_thread.borrow_mut() = parsed;
            }
            if let Some(latest) = parse_optional_u64(msg.latest_turn_id.as_ref()) {
                state.latest_turn_id.set(Some(latest));
                let mut last = state.last_view_state.borrow_mut();
                last.turn_id = Some(latest);
                last.file = None;
            }
            if let Some(ref title) = msg.title {
                window.set_title(Some(&format_window_title(title)));
            }
            persist_view_state_async(state);
        }
        "save_view_state" => {
            let switched_away_from_thread = msg
                .view_mode
                .as_deref()
                .is_some_and(|mode| !mode.is_empty() && mode != "thread");
            if switched_away_from_thread {
                detach_active_stream(state);
            }
            {
                let mut last = state.last_view_state.borrow_mut();
                if let Some(ref mode) = msg.view_mode {
                    last.view_mode = mode.clone();
                }
                if let Some(tid) = parse_optional_u64(
                    msg.turn_id
                        .as_ref()
                        .or(msg.latest_turn_id.as_ref())
                        .or(msg.id.as_ref()),
                ) {
                    last.turn_id = Some(tid);
                    last.file = None;
                } else if last.view_mode == "thread"
                    && let Some(cur) = state.latest_turn_id.get()
                {
                    last.turn_id = Some(cur);
                    last.file = None;
                }
                if last.view_mode == "schedule_inspector" {
                    if let Some(ref target) = msg.schedule_target
                        && !target.trim().is_empty()
                    {
                        last.schedule_target = Some(target.trim().to_string());
                    }
                    last.project_slug = None;
                    last.file = None;
                } else if last.view_mode == "schedules_overview" {
                    last.schedule_target = None;
                    last.project_slug = None;
                    last.file = None;
                } else if last.view_mode == "project_detail" {
                    if let Some(slug) = msg
                        .project_slug
                        .as_deref()
                        .or(msg.slug.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        last.project_slug = Some(slug.to_string());
                    }
                    last.schedule_target = None;
                    last.file = None;
                } else if last.view_mode == "projects_overview" {
                    last.schedule_target = None;
                    last.project_slug = None;
                    last.file = None;
                } else {
                    last.schedule_target = None;
                    last.project_slug = None;
                }
                if let Some(y) = msg.scroll_y
                    && y.is_finite()
                {
                    last.scroll_y = y.max(0.0).round();
                }
            }
            persist_view_state_async(state);
        }
        "load_schedules" => {
            stop_active_tts(state, webview);
            dispatch_schedules_refresh(state, webview);
        }
        "load_projects" => {
            stop_active_tts(state, webview);
            dispatch_projects_refresh(state, webview, msg.include_all);
        }
        "open_project" => {
            stop_active_tts(state, webview);
            detach_active_stream(state);
            if let Some(slug) = msg
                .slug
                .as_deref()
                .or(msg.project_slug.as_deref())
                .or(msg.project.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                dispatch_open_project(state, webview, window, slug.to_string());
            }
        }
        "save_project_memory" => {
            let Some(slug) = msg
                .slug
                .as_deref()
                .or(msg.project_slug.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            else {
                return;
            };
            let content = msg
                .content
                .as_deref()
                .or(msg.text.as_deref())
                .unwrap_or("")
                .to_string();
            let config = effective_memory_config(state);
            let is_remote_mode = state.is_remote_mode();
            let local_dir = state.local_store_dir().map(Path::to_path_buf);
            let transport = state.effective_transport();
            let socket = state.socket.clone();
            if transport.is_none() && local_dir.is_none() {
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "project_memory_error",
                        "slug": slug,
                        "message": if is_remote_mode {
                            "No remote transport available"
                        } else {
                            "No state directory configured"
                        },
                    }),
                );
                return;
            }
            let wv = webview.clone();
            let slug_for_cb = slug.clone();
            glib::spawn_future_local(async move {
                let outcome =
                    gio::spawn_blocking(move || -> Result<hey_computer::memory::MemorySnapshot> {
                        projects::validate_slug(&slug)?;
                        if let Some(ref t) = transport {
                            match stream::send_rpc_blocking(
                                t,
                                &Request::ProjectMemoryWrite {
                                    slug: slug.clone(),
                                    content: content.clone(),
                                },
                            ) {
                                Ok(Reply::MemoryWritten { .. }) => {
                                    return match stream::send_rpc_blocking(
                                        t,
                                        &Request::ProjectGet { slug: slug.clone() },
                                    )? {
                                        Reply::ProjectDetail { detail: Some(d) } => Ok(d.memory),
                                        Reply::ProjectDetail { detail: None } => {
                                            anyhow::bail!("project `{slug}` not found")
                                        }
                                        Reply::Error { message } => anyhow::bail!("{message}"),
                                        other => {
                                            anyhow::bail!("unexpected project reply: {other:?}")
                                        }
                                    };
                                }
                                Ok(Reply::Error { message }) => anyhow::bail!("{message}"),
                                Ok(other) => {
                                    anyhow::bail!(
                                        "unexpected project memory write reply: {other:?}"
                                    )
                                }
                                Err(err) => {
                                    if is_remote_mode
                                        || t.is_remote()
                                        || !is_local_daemon_not_running(&err)
                                    {
                                        return Err(err);
                                    }
                                }
                            }
                        }
                        let Some(dir) = local_dir.as_deref() else {
                            anyhow::bail!("No state directory configured");
                        };
                        let _ =
                            projects::write_project_memory(&config, dir, &slug, &content, true)?;
                        send_projects_reload_best_effort(socket.as_deref());
                        projects::inspect_project_memory(&config, dir, &slug)
                    })
                    .await;
                match outcome {
                    Ok(Ok(snapshot)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "project_memory_saved",
                                "slug": slug_for_cb,
                                "memory": snapshot,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "ok",
                                "message": format!(
                                    "Saved project memory ({}/{} chars)",
                                    snapshot.target_used_chars,
                                    snapshot.target_max_chars
                                ),
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        let err_msg = format!("{err:#}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "project_memory_error",
                                "slug": slug_for_cb,
                                "message": err_msg,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "error",
                                "message": format!("Project memory save failed: {err_msg}"),
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "update_project_meta" => {
            let Some(slug) = msg
                .slug
                .as_deref()
                .or(msg.project_slug.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            else {
                return;
            };
            let status_raw = msg.status.clone();
            let pinned = msg.pinned;
            let config = effective_memory_config(state);
            let Some(dir) = state.state_dir.clone() else {
                return;
            };
            let socket = state.socket.clone();
            let wv = webview.clone();
            let state_clone = Rc::clone(state);
            let slug_for_cb = slug.clone();
            glib::spawn_future_local(async move {
                let outcome = gio::spawn_blocking(move || -> Result<projects::ProjectSummary> {
                    projects::validate_slug(&slug)?;
                    let status = match status_raw
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        Some(raw) => Some(raw.parse::<ProjectStatus>()?),
                        None => None,
                    };
                    let updated =
                        projects::update_project_meta(&config, &dir, &slug, status, pinned, None)?;
                    send_projects_reload_best_effort(socket.as_deref());
                    Ok(updated)
                })
                .await;
                match outcome {
                    Ok(Ok(summary)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "project_meta_updated",
                                "slug": slug_for_cb,
                                "summary": summary,
                            }),
                        );
                        dispatch_projects_refresh(&state_clone, &wv, false);
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "ok",
                                "message": format!(
                                    "Updated `{}` ({}{})",
                                    summary.title,
                                    summary.status.as_str(),
                                    if summary.pinned { ", pinned" } else { "" }
                                ),
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "error",
                                "message": format!("Project update failed: {err:#}"),
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "open_obsidian_note" => {
            if state.cli.snapshot.is_some() {
                return;
            }
            let Some(rel_path) = msg
                .rel_path
                .as_deref()
                .or(msg.path.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            else {
                return;
            };
            let vault = state.vault.clone();
            let wv = webview.clone();
            glib::spawn_future_local(async move {
                let rel_for_bg = rel_path.clone();
                let outcome =
                    gio::spawn_blocking(move || open_obsidian_note(vault.as_deref(), &rel_for_bg))
                        .await;
                match outcome {
                    Ok(Ok(_)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "info",
                                "message": format!("Opened in Obsidian: {rel_path}"),
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "error",
                                "message": format!("Cannot open Obsidian note: {err:#}"),
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "preview_project_page" => {
            let Some(slug) = msg
                .slug
                .as_deref()
                .or(msg.project_slug.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            else {
                return;
            };
            let Some(rel_path) = msg
                .rel_path
                .as_deref()
                .or(msg.path.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            else {
                return;
            };
            let Some(dir) = state.state_dir.clone() else {
                return;
            };
            let config = effective_memory_config(state);
            let wv = webview.clone();
            let slug_for_cb = slug.clone();
            glib::spawn_future_local(async move {
                let outcome = gio::spawn_blocking(move || {
                    preview_project_subpage(&config, &dir, &slug, &rel_path)
                })
                .await;
                match outcome {
                    Ok(Ok(preview)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "project_page_preview",
                                "slug": slug_for_cb,
                                "title": preview.title,
                                "relPath": preview.rel_path,
                                "html": preview.html,
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "error",
                                "message": format!("Cannot preview page: {err:#}"),
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "set_thread_project" => {
            let Some(conv_id) = parse_optional_u64(
                msg.conversation_id
                    .as_ref()
                    .or(msg.turn_id.as_ref())
                    .or(msg.id.as_ref()),
            )
            .or_else(|| {
                state
                    .active_thread
                    .borrow()
                    .turns
                    .first()
                    .and_then(|t| t.conversation_id.or(t.turn_id))
            })
            .or_else(|| state.latest_turn_id.get()) else {
                return;
            };
            let slug = msg
                .slug
                .as_deref()
                .or(msg.project_slug.as_deref())
                .or(msg.project.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if let Some(ref s) = slug
                && let Err(err) = projects::validate_slug(s)
            {
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "toast",
                        "kind": "error",
                        "message": format!("Invalid project slug: {err:#}"),
                    }),
                );
                return;
            }
            let transport = state.effective_transport();
            let is_remote_mode = state.is_remote_mode();
            let local_dir = state.local_store_dir().map(Path::to_path_buf);
            let wv = webview.clone();
            let state_clone = Rc::clone(state);
            let slug_for_cb = slug.clone();
            glib::spawn_future_local(async move {
                let outcome = gio::spawn_blocking(move || -> Result<String> {
                    match stream::tag_conversation_project_with_transport(
                        transport.as_ref(),
                        conv_id,
                        slug.clone(),
                    ) {
                        Ok(msg) => Ok(msg),
                        Err(err) => {
                            if !is_remote_mode
                                && is_local_daemon_not_running(&err)
                                && let Some(ref dir) = local_dir
                            {
                                let _ =
                                    store::tag_conversation_project(dir, conv_id, slug.as_deref())?;
                                Ok(match slug {
                                    Some(ref s) => format!("Tagged thread with project `{s}`"),
                                    None => "Cleared thread project tag".to_string(),
                                })
                            } else {
                                Err(err)
                            }
                        }
                    }
                })
                .await;
                match outcome {
                    Ok(Ok(message)) => {
                        {
                            let mut th = state_clone.active_thread.borrow_mut();
                            th.project_slug = slug_for_cb.clone();
                            for t in &mut th.turns {
                                t.project_slug = slug_for_cb.clone();
                            }
                        }
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "thread_project_updated",
                                "conversationId": conv_id,
                                "projectSlug": slug_for_cb,
                            }),
                        );
                        dispatch_history_refresh(&state_clone, &wv, String::new(), false);
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "ok",
                                "message": message,
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "error",
                                "message": format!("Failed updating thread project: {err:#}"),
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "coding_takeover" | "coding_handback" => {
            let is_takeover = msg.msg_type == "coding_takeover";
            let Some(session_id) = msg
                .id
                .as_ref()
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            else {
                return;
            };
            let handback_prompt = msg
                .prompt
                .as_deref()
                .or(msg.text.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let wv = webview.clone();
            let win = window.clone();
            let state_clone = Rc::clone(state);
            let id_for_cb = session_id.clone();
            let action_name = if is_takeover { "takeover" } else { "handback" };
            let transport = state.effective_transport();
            glib::spawn_future_local(async move {
                let req = if is_takeover {
                    Request::CodingTakeover { id: session_id }
                } else {
                    Request::CodingHandback {
                        id: session_id,
                        prompt: handback_prompt,
                    }
                };
                let outcome = gio::spawn_blocking(move || {
                    stream::coding_action_with_transport(transport.as_ref(), req)
                })
                .await;
                match outcome {
                    Ok(Ok(payload)) => {
                        let summary = payload
                            .get("message")
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                            .unwrap_or_else(|| {
                                if is_takeover {
                                    format!("Handed off coding session `{id_for_cb}`")
                                } else {
                                    format!("Handed back coding session `{id_for_cb}`")
                                }
                            });
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "coding_action_done",
                                "action": action_name,
                                "id": id_for_cb,
                                "ok": true,
                                "payload": payload,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "ok",
                                "message": summary,
                            }),
                        );
                        if let Some(slug) = state_clone.active_project_slug.borrow().clone() {
                            dispatch_open_project(&state_clone, &wv, &win, slug);
                        }
                    }
                    Ok(Err(err)) => {
                        let err_msg = format!("{err:#}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "coding_action_done",
                                "action": action_name,
                                "id": id_for_cb,
                                "ok": false,
                                "error": err_msg,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "error",
                                "message": format!("Coding {action_name} failed: {err_msg}"),
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "load_memory" => {
            let mem_cfg = effective_memory_config(state);
            let is_remote_mode = state.is_remote_mode();
            let transport = state.effective_transport();
            let wv = webview.clone();
            glib::spawn_future_local(async move {
                let outcome = gio::spawn_blocking(move || {
                    if let Some(ref t) = transport {
                        match stream::send_rpc_blocking(
                            t,
                            &hey_computer::protocol::Request::MemoryInspect,
                        ) {
                            Ok(hey_computer::protocol::Reply::MemorySnapshot { snapshot }) => {
                                return Ok(snapshot);
                            }
                            Ok(hey_computer::protocol::Reply::Error { message }) => {
                                anyhow::bail!("{message}");
                            }
                            Ok(other) => anyhow::bail!("unexpected memory reply: {other:?}"),
                            Err(err) => {
                                if is_remote_mode
                                    || t.is_remote()
                                    || !is_local_daemon_not_running(&err)
                                {
                                    return Err(err);
                                }
                            }
                        }
                    } else if is_remote_mode {
                        anyhow::bail!("No remote transport available");
                    }
                    hey_computer::memory::inspect_memory(&mem_cfg)
                })
                .await;
                match outcome {
                    Ok(Ok(snapshot)) => {
                        dispatch_to_js(&wv, &memory_snapshot_payload(&snapshot));
                    }
                    Ok(Err(err)) => {
                        let err_msg = format!("{err:#}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "memory_error",
                                "message": err_msg,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "error",
                                "message": format!("Failed loading memory: {err_msg}"),
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "save_memory" => {
            let content = msg
                .content
                .as_deref()
                .or(msg.text.as_deref())
                .unwrap_or("")
                .to_string();
            let mem_cfg = effective_memory_config(state);
            let is_remote_mode = state.is_remote_mode();
            let socket = state.socket.clone();
            let transport = state.effective_transport();
            let wv = webview.clone();
            glib::spawn_future_local(async move {
                let outcome =
                    gio::spawn_blocking(move || -> Result<hey_computer::memory::MemorySnapshot> {
                        if let Some(ref t) = transport {
                            match stream::send_rpc_blocking(
                                t,
                                &hey_computer::protocol::Request::MemoryWrite {
                                    content: content.clone(),
                                },
                            ) {
                                Ok(hey_computer::protocol::Reply::MemoryWritten { .. }) => {
                                    return match stream::send_rpc_blocking(
                                        t,
                                        &hey_computer::protocol::Request::MemoryInspect,
                                    )? {
                                        hey_computer::protocol::Reply::MemorySnapshot {
                                            snapshot,
                                        } => Ok(snapshot),
                                        hey_computer::protocol::Reply::Error { message } => {
                                            anyhow::bail!("{message}")
                                        }
                                        other => {
                                            anyhow::bail!("unexpected memory reply: {other:?}")
                                        }
                                    };
                                }
                                Ok(hey_computer::protocol::Reply::Error { message }) => {
                                    anyhow::bail!("{message}");
                                }
                                Ok(other) => {
                                    anyhow::bail!("unexpected memory write reply: {other:?}");
                                }
                                Err(err) => {
                                    if is_remote_mode
                                        || t.is_remote()
                                        || !is_local_daemon_not_running(&err)
                                    {
                                        return Err(err);
                                    }
                                }
                            }
                        } else if is_remote_mode {
                            anyhow::bail!("No remote transport available");
                        }
                        let _ =
                            hey_computer::memory::write_mutable_memory(&mem_cfg, &content, true)?;
                        stream::send_memory_reload_best_effort(socket.as_deref());
                        hey_computer::memory::inspect_memory(&mem_cfg)
                    })
                    .await;
                match outcome {
                    Ok(Ok(snapshot)) => {
                        dispatch_to_js(&wv, &memory_snapshot_payload(&snapshot));
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "ok",
                                "message": format!(
                                    "Saved memory ({}/{} chars)",
                                    snapshot.combined_used_chars,
                                    snapshot.max_chars
                                ),
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        let err_msg = format!("{err:#}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "memory_error",
                                "message": err_msg,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "error",
                                "message": format!("Memory save failed: {err_msg}"),
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "open_schedule" => {
            stop_active_tts(state, webview);
            detach_active_stream(state);
            if let Some(target) = msg.target.as_deref().filter(|s| !s.trim().is_empty()) {
                dispatch_open_schedule(state, webview, window, target.to_string());
            }
        }
        "schedule_action" => {
            let action = msg.action.as_deref().unwrap_or("").to_string();
            let target = msg.target.as_deref().unwrap_or("").trim().to_string();
            if target.is_empty() {
                return;
            }
            let is_remote_mode = state.is_remote_mode();
            let local_dir = state.local_store_dir().map(Path::to_path_buf);
            let socket = state.socket.clone();
            let transport = state.effective_transport();
            let wv = webview.clone();
            let win = window.clone();
            let state_clone = Rc::clone(state);
            glib::spawn_future_local(async move {
                let target_clone = target.clone();
                let action_clone = action.clone();
                let outcome = gio::spawn_blocking(move || -> Result<(String, bool)> {
                    match action_clone.as_str() {
                        "run" => {
                            let message = stream::send_schedule_run_with_transport(
                                transport.as_ref(),
                                &target_clone,
                            )?;
                            Ok((message, false))
                        }
                        "pause" | "resume" | "disable" | "enable" => {
                            let enable = matches!(action_clone.as_str(), "resume" | "enable");
                            let sched_copy = &hey_computer::copy::shared().schedules;
                            let verb = if enable {
                                sched_copy.resumed.as_str()
                            } else {
                                sched_copy.paused.as_str()
                            };
                            if let Some(ref t) = transport {
                                match stream::send_rpc_blocking(
                                    t,
                                    &Request::ScheduleSetEnabled {
                                        target: target_clone.clone(),
                                        enabled: enable,
                                    },
                                ) {
                                    Ok(Reply::Schedule { schedule: job }) => {
                                        return Ok((
                                            format!("{verb} schedule `{}`", job.name),
                                            false,
                                        ));
                                    }
                                    Ok(Reply::Error { message }) => anyhow::bail!("{message}"),
                                    Ok(other) => {
                                        anyhow::bail!("unexpected schedule toggle reply: {other:?}")
                                    }
                                    Err(err) => {
                                        if is_remote_mode
                                            || t.is_remote()
                                            || !is_local_daemon_not_running(&err)
                                        {
                                            return Err(err);
                                        }
                                    }
                                }
                            } else if is_remote_mode {
                                anyhow::bail!("No remote transport available");
                            }
                            let Some(dir) = local_dir.as_deref() else {
                                anyhow::bail!("No state directory configured");
                            };
                            let next_run_at = if enable {
                                let Some(existing) = store::get_schedule(dir, &target_clone)?
                                else {
                                    anyhow::bail!("Schedule `{target_clone}` not found");
                                };
                                let spec = hey_computer::scheduler::ScheduleSpec::parse(
                                    &existing.schedule_spec,
                                )?;
                                Some(spec.first_run_after(store::unix_timestamp_ms())?)
                            } else {
                                None
                            };
                            let job = store::set_schedule_enabled(
                                dir,
                                &target_clone,
                                enable,
                                next_run_at,
                            )?;
                            send_schedule_reload_best_effort(socket.as_deref());
                            Ok((format!("{verb} schedule `{}`", job.name), false))
                        }
                        "delete" | "remove" => {
                            let sched_copy = &hey_computer::copy::shared().schedules;
                            if let Some(ref t) = transport {
                                match stream::send_rpc_blocking(
                                    t,
                                    &Request::ScheduleRemove {
                                        target: target_clone.clone(),
                                    },
                                ) {
                                    Ok(Reply::Ok { message }) => return Ok((message, true)),
                                    Ok(Reply::Error { message }) => anyhow::bail!("{message}"),
                                    Ok(other) => {
                                        anyhow::bail!("unexpected schedule delete reply: {other:?}")
                                    }
                                    Err(err) => {
                                        if is_remote_mode
                                            || t.is_remote()
                                            || !is_local_daemon_not_running(&err)
                                        {
                                            return Err(err);
                                        }
                                    }
                                }
                            } else if is_remote_mode {
                                anyhow::bail!("No remote transport available");
                            }
                            let Some(dir) = local_dir.as_deref() else {
                                anyhow::bail!("No state directory configured");
                            };
                            let Some(job) = store::get_schedule(dir, &target_clone)? else {
                                anyhow::bail!("Schedule `{target_clone}` not found");
                            };
                            if job.managed {
                                anyhow::bail!("{}", sched_copy.managed_pause_hint);
                            }
                            let _ = store::delete_schedule(dir, &target_clone)?;
                            send_schedule_reload_best_effort(socket.as_deref());
                            Ok((
                                format!("{} schedule `{}`", sched_copy.deleted, job.name),
                                true,
                            ))
                        }
                        other => anyhow::bail!("Unknown schedule action `{other}`"),
                    }
                })
                .await;

                match outcome {
                    Ok(Ok((message, removed))) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "ok",
                                "message": message,
                            }),
                        );
                        dispatch_schedules_refresh(&state_clone, &wv);
                        let inspecting = state_clone.active_schedule_target.borrow().clone();
                        if removed && inspecting.as_deref() == Some(target.as_str()) {
                            *state_clone.active_schedule_target.borrow_mut() = None;
                            win.set_title(Some(&format_window_title(
                                &hey_computer::copy::shared().sections.schedules,
                            )));
                        } else if !removed && inspecting.as_deref() == Some(target.as_str()) {
                            dispatch_open_schedule(&state_clone, &wv, &win, target);
                        }
                    }
                    Ok(Err(err)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "warn",
                                "message": format!("{err:#}"),
                            }),
                        );
                        dispatch_schedules_refresh(&state_clone, &wv);
                    }
                    Err(_) => {}
                }
            });
        }
        "run_code" => {
            let code = msg.code.clone().unwrap_or_default();
            let lang = msg
                .lang
                .clone()
                .unwrap_or_else(|| "sh".to_string())
                .to_ascii_lowercase();
            let code_index = msg.code_index.or(msg.index).unwrap_or(0);
            let block_id = msg.block_id.clone();
            let run_id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let caller_key = msg.id.clone().unwrap_or_else(|| json!(code_index));

            // 1. Refuse snippets referencing commands blocked by `permissions.deny`.
            if let Some(denied) = check_snippet_denied(&state.config.permissions.deny, &code, &lang)
            {
                let app = &hey_computer::copy::shared().brand.app;
                let stderr = format!(
                    "[{app}] Refused to execute snippet: `{denied}` is blocked by safety policy."
                );
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "code_run_finished",
                        "id": caller_key,
                        "runId": run_id,
                        "codeIndex": code_index,
                        "index": code_index,
                        "blockId": block_id,
                        "lang": lang,
                        "stdout": "",
                        "stderr": stderr,
                        "exitCode": 126,
                        "durationMs": 0,
                        "timedOut": false,
                        "denied": true,
                    }),
                );
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "toast",
                        "kind": "warn",
                        "message": format!("Blocked snippet containing denied command `{denied}`"),
                    }),
                );
                return;
            }

            // 2. Never execute snippets without an interactive visible window.
            if state.cli.snapshot.is_some() || !window.is_visible() {
                let app = &hey_computer::copy::shared().brand.app;
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "code_run_finished",
                        "id": caller_key,
                        "runId": run_id,
                        "codeIndex": code_index,
                        "index": code_index,
                        "blockId": block_id,
                        "lang": lang,
                        "stdout": "",
                        "stderr": format!("[{app}] Snippet execution requires interactive confirmation."),
                        "exitCode": 130,
                        "durationMs": 0,
                        "timedOut": false,
                        "cancelled": true,
                    }),
                );
                return;
            }

            // 3. Require explicit confirmation of the whole snippet (Cancel is default).
            let (heading, preview) = format_snippet_confirm_preview(&code, &lang);
            let answer = ask_to_run_snippet(window, &heading, &preview);

            let wv = webview.clone();
            let lang_for_done = lang.clone();
            let block_for_done = block_id;
            let key_for_done = caller_key;
            glib::spawn_future_local(async move {
                // An error is a dialog that went away without an answer.
                if !answer.await.unwrap_or(false) {
                    dispatch_to_js(
                        &wv,
                        &json!({
                            "type": "code_run_finished",
                            "id": key_for_done,
                            "runId": run_id,
                            "codeIndex": code_index,
                            "index": code_index,
                            "blockId": block_for_done,
                            "lang": lang_for_done,
                            "stdout": "",
                            "stderr": format!(
                            "[{}] Snippet execution cancelled by user.",
                            hey_computer::copy::shared().brand.app
                        ),
                            "exitCode": 130,
                            "durationMs": 0,
                            "timedOut": false,
                            "cancelled": true,
                        }),
                    );
                    return;
                }

                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "code_run_started",
                        "id": key_for_done,
                        "runId": run_id,
                        "codeIndex": code_index,
                        "index": code_index,
                        "blockId": block_for_done,
                        "lang": lang_for_done,
                    }),
                );

                let outcome = gio::spawn_blocking(move || {
                    execute_snippet_with_timeout(&code, &lang, Duration::from_secs(15))
                })
                .await
                .unwrap_or_else(|_| SnippetOutcome {
                    stdout: String::new(),
                    stderr: "Snippet worker thread panicked".to_string(),
                    exit_code: -1,
                    duration_ms: 0,
                    timed_out: false,
                });
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "code_run_finished",
                        "id": key_for_done,
                        "runId": run_id,
                        "codeIndex": code_index,
                        "index": code_index,
                        "blockId": block_for_done,
                        "lang": lang_for_done,
                        "stdout": outcome.stdout,
                        "stderr": outcome.stderr,
                        "exitCode": outcome.exit_code,
                        "durationMs": outcome.duration_ms,
                        "timedOut": outcome.timed_out,
                    }),
                );
            });
        }
        "send_prompt" => {
            let prompt = msg
                .prompt
                .as_deref()
                .or(msg.text.as_deref())
                .unwrap_or("")
                .trim()
                .to_string();
            if prompt.is_empty() {
                return;
            }
            let explicit_reply = if msg.new_conversation {
                None
            } else {
                parse_optional_u64(msg.reply_to.as_ref().or(msg.conversation_id.as_ref()))
            };
            let profile = normalize_ask_profile(msg.profile.as_deref());
            let project = msg
                .project
                .as_deref()
                .or(msg.project_slug.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if let Some(ref slug) = project
                && let Err(err) = projects::validate_slug(slug)
            {
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "stream_error",
                        "message": format!("Invalid project slug `{slug}`: {err:#}"),
                    }),
                );
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "toast",
                        "kind": "error",
                        "message": format!("Invalid project slug `{slug}`: {err:#}"),
                    }),
                );
                return;
            }
            if msg.interrupt {
                detach_active_stream(state);
            } else if msg.new_conversation {
                detach_active_stream(state);
                state.active_conversation_id.set(None);
                state.latest_turn_id.set(None);
                let mut fresh = loader::empty_thread(state.cli.drop_cap);
                fresh.project_slug = project.clone();
                *state.active_thread.borrow_mut() = fresh;
            }
            *state.active_project_slug.borrow_mut() = None;
            *state.active_schedule_target.borrow_mut() = None;
            start_live_stream(
                state,
                webview,
                prompt,
                LiveStreamOptions {
                    profile,
                    explicit_reply_to: explicit_reply,
                    new_conversation: msg.new_conversation,
                    project,
                    emit_optimistic_card: false,
                    hide_prompt: msg.hide_prompt,
                    origin_widget_action: None,
                    interrupt: msg.interrupt,
                },
            );
        }
        "queue_prompt" => {
            let prompt = msg
                .prompt
                .as_deref()
                .or(msg.text.as_deref())
                .unwrap_or("")
                .trim()
                .to_string();
            if prompt.is_empty() {
                return;
            }
            let Some(conv_id) = resolve_thread_conversation_id(msg, state) else {
                let err_msg = "No active conversation to queue follow-up into";
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "queue_prompt_error",
                        "message": err_msg,
                    }),
                );
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "toast",
                        "kind": "error",
                        "message": err_msg,
                    }),
                );
                return;
            };
            let profile = normalize_ask_profile(msg.profile.as_deref());
            let project = msg
                .project
                .as_deref()
                .or(msg.project_slug.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if let Some(ref slug) = project
                && let Err(err) = projects::validate_slug(slug)
            {
                let err_msg = format!("Invalid project slug `{slug}`: {err:#}");
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "queue_prompt_error",
                        "conversationId": conv_id,
                        "message": &err_msg,
                    }),
                );
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "toast",
                        "kind": "error",
                        "message": err_msg,
                    }),
                );
                return;
            }
            let Some(transport) = state.effective_transport() else {
                let err_msg = "No daemon transport configured".to_string();
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "queue_prompt_error",
                        "conversationId": conv_id,
                        "message": &err_msg,
                    }),
                );
                dispatch_to_js(
                    webview,
                    &json!({ "type": "toast", "kind": "error", "message": err_msg }),
                );
                return;
            };
            let wv = webview.clone();
            let state_clone = Rc::clone(state);
            stream::send_queue_prompt_with_transport(
                transport,
                prompt,
                conv_id,
                profile,
                project,
                move |res| match res {
                    Ok(_accepted_id) => {
                        if state_clone.active_stream_seq.get() == 0 {
                            start_attach_stream(&state_clone, &wv, conv_id);
                        }
                        dispatch_history_refresh(&state_clone, &wv, String::new(), false);
                    }
                    Err(err) => {
                        let err_msg = format!("{err:#}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "queue_prompt_error",
                                "conversationId": conv_id,
                                "message": &err_msg,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "error",
                                "message": format!("Queue follow-up failed: {err_msg}"),
                            }),
                        );
                    }
                },
            );
        }
        "steer_prompt" => {
            let prompt = msg
                .prompt
                .as_deref()
                .or(msg.text.as_deref())
                .unwrap_or("")
                .trim()
                .to_string();
            if prompt.is_empty() {
                return;
            }
            let Some(conv_id) = resolve_thread_conversation_id(msg, state) else {
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "stream_error",
                        "message": "No active conversation to steer",
                    }),
                );
                return;
            };
            let profile = normalize_ask_profile(msg.profile.as_deref());
            let project = msg
                .project
                .as_deref()
                .or(msg.project_slug.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if let Some(ref slug) = project
                && let Err(err) = projects::validate_slug(slug)
            {
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "stream_error",
                        "message": format!("Invalid project slug `{slug}`: {err:#}"),
                    }),
                );
                return;
            }
            // Detach local Attach (or prior stream reader) without cancelling
            // the redirected turn; `interrupt: true` steers the conversation in-place.
            detach_active_stream(state);
            *state.active_project_slug.borrow_mut() = None;
            *state.active_schedule_target.borrow_mut() = None;
            start_live_stream(
                state,
                webview,
                prompt,
                LiveStreamOptions {
                    profile,
                    explicit_reply_to: Some(conv_id),
                    new_conversation: false,
                    project,
                    emit_optimistic_card: false,
                    hide_prompt: msg.hide_prompt,
                    origin_widget_action: None,
                    interrupt: true,
                },
            );
        }
        "cancel_thread" => {
            let Some(target_id) = parse_optional_u64(
                msg.conversation_id
                    .as_ref()
                    .or(msg.turn_id.as_ref())
                    .or(msg.id.as_ref()),
            )
            .or_else(|| state.active_conversation_id.get())
            .or_else(|| state.latest_turn_id.get()) else {
                let err_msg = "No active thread to cancel";
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "cancel_thread_error",
                        "message": err_msg,
                    }),
                );
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "toast",
                        "kind": "error",
                        "message": err_msg,
                    }),
                );
                return;
            };
            let Some(transport) = state.effective_transport() else {
                let err_msg = "No daemon transport configured";
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "cancel_thread_error",
                        "conversationId": target_id,
                        "message": err_msg,
                    }),
                );
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "toast",
                        "kind": "error",
                        "message": err_msg,
                    }),
                );
                return;
            };
            let wv = webview.clone();
            let win = window.clone();
            let state_clone = Rc::clone(state);
            stream::send_cancel_thread_with_transport(transport, target_id, move |res| match res {
                Ok(Some(_cancelled_id)) => {
                    if state_clone.active_stream_seq.get() == 0 {
                        reload_current_thread_best_effort(&state_clone, &wv, &win);
                    }
                    dispatch_history_refresh(&state_clone, &wv, String::new(), false);
                }
                Ok(None) => {
                    let info_msg = "Thread is no longer running";
                    dispatch_to_js(
                        &wv,
                        &json!({
                            "type": "cancel_thread_error",
                            "conversationId": target_id,
                            "message": info_msg,
                        }),
                    );
                    dispatch_to_js(
                        &wv,
                        &json!({
                            "type": "toast",
                            "kind": "info",
                            "message": info_msg,
                        }),
                    );
                    if state_clone.active_stream_seq.get() == 0 {
                        reload_current_thread_best_effort(&state_clone, &wv, &win);
                    }
                    dispatch_history_refresh(&state_clone, &wv, String::new(), false);
                }
                Err(err) => {
                    let err_msg = format!("Cancel failed: {err:#}");
                    dispatch_to_js(
                        &wv,
                        &json!({
                            "type": "cancel_thread_error",
                            "conversationId": target_id,
                            "message": &err_msg,
                        }),
                    );
                    dispatch_to_js(
                        &wv,
                        &json!({
                            "type": "toast",
                            "kind": "error",
                            "message": err_msg,
                        }),
                    );
                }
            });
        }
        "answer_question" => {
            let Some(conv_id) = resolve_thread_conversation_id(msg, state) else {
                let err_msg = "No active conversation to answer question for";
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "question_answer_error",
                        "message": err_msg,
                    }),
                );
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "toast",
                        "kind": "error",
                        "message": err_msg,
                    }),
                );
                return;
            };
            let answer = msg
                .answer
                .as_deref()
                .or(msg.text.as_deref())
                .unwrap_or("")
                .trim()
                .to_string();
            if answer.is_empty() {
                let err_msg = "Answer cannot be empty";
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "question_answer_error",
                        "conversationId": conv_id,
                        "message": err_msg,
                    }),
                );
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "toast",
                        "kind": "error",
                        "message": err_msg,
                    }),
                );
                return;
            }
            let Some(transport) = state.effective_transport() else {
                let err_msg = "No daemon transport configured".to_string();
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "question_answer_error",
                        "conversationId": conv_id,
                        "message": &err_msg,
                    }),
                );
                dispatch_to_js(
                    webview,
                    &json!({ "type": "toast", "kind": "error", "message": err_msg }),
                );
                return;
            };
            let wv = webview.clone();
            let state_clone = Rc::clone(state);
            stream::send_answer_question_with_transport(transport, conv_id, answer, move |res| {
                match res {
                    Ok(()) => {
                        if state_clone.active_stream_seq.get() == 0 {
                            start_attach_stream(&state_clone, &wv, conv_id);
                        }
                        dispatch_history_refresh(&state_clone, &wv, String::new(), false);
                    }
                    Err(err) => {
                        let err_msg = format!("{err:#}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "question_answer_error",
                                "conversationId": conv_id,
                                "message": &err_msg,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "error",
                                "message": format!("Failed sending reply: {err_msg}"),
                            }),
                        );
                    }
                }
            });
        }
        "save_vault" => {
            let markdown = msg
                .markdown
                .as_deref()
                .or(msg.content.as_deref())
                .or(msg.text.as_deref())
                .unwrap_or("")
                .to_string();
            let mode = msg.mode.as_deref().unwrap_or("append").to_string();
            let title = msg
                .title
                .as_deref()
                .or(msg.path.as_deref())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(hey_computer::copy::shared().brand.app.as_str())
                .to_string();
            let section = msg.section.clone();
            let vault = state.vault.clone();
            let wv = webview.clone();

            glib::spawn_future_local(async move {
                let outcome = gio::spawn_blocking(move || {
                    save_to_vault(
                        vault.as_deref(),
                        &mode,
                        &title,
                        &markdown,
                        section.as_deref(),
                    )
                })
                .await;
                match outcome {
                    Ok(Ok(out)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "vault_saved",
                                "saved": out.saved,
                                "previewOnly": out.preview_only,
                                "quiet": out.quiet,
                                "path": out.path,
                                "preview": out.preview,
                                "message": out.message,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": out.message,
                                "kind": if out.saved { "ok" } else { "info" }
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": format!("Vault write failed: {err:#}"),
                                "kind": "error"
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "save_skill_template" => {
            let raw_name = msg
                .skill_name
                .as_deref()
                .or(msg.name.as_deref())
                .unwrap_or("widget-custom")
                .to_string();
            let skill_markdown = msg
                .skill_markdown
                .as_deref()
                .or(msg.markdown.as_deref())
                .unwrap_or("")
                .to_string();
            let template_html = msg.template_html.as_deref().unwrap_or("").to_string();
            let skills_dir = state.skills_dir.clone();
            let wv = webview.clone();

            glib::spawn_future_local(async move {
                let sm_for_cb = skill_markdown.clone();
                let th_for_cb = template_html.clone();
                let outcome = gio::spawn_blocking(move || {
                    save_skill_files(
                        skills_dir.as_deref(),
                        &raw_name,
                        &skill_markdown,
                        &template_html,
                        true,
                    )
                })
                .await;
                match outcome {
                    Ok(Ok(out)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "skill_template_saved",
                                "saved": out.saved,
                                "previewOnly": out.preview_only,
                                "skillName": out.skill_name,
                                "path": out.path,
                                "message": out.message,
                                "skillMarkdown": sm_for_cb,
                                "templateHtml": th_for_cb,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": out.message,
                                "kind": if out.saved { "ok" } else { "info" }
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": format!("Failed saving skill template: {err:#}"),
                                "kind": "error"
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "search_history" => {
            let query = msg.query.as_deref().unwrap_or("").to_string();
            dispatch_history_refresh(state, webview, query, true);
        }
        "open_history_turn" => {
            stop_active_tts(state, webview);
            detach_active_stream(state);
            let Some(turn_id) = parse_optional_u64(msg.turn_id.as_ref().or(msg.id.as_ref())) else {
                return;
            };
            let local_dir = state.local_store_dir().map(Path::to_path_buf);
            let transport = state.effective_transport();
            if local_dir.is_none() && transport.is_none() {
                return;
            }
            let load_gen = state.thread_load_gen.get().wrapping_add(1);
            state.thread_load_gen.set(load_gen);
            let drop_cap = state.cli.drop_cap;
            let wv = webview.clone();
            let win = window.clone();
            let state_clone = Rc::clone(state);

            glib::spawn_future_local(async move {
                let outcome = gio::spawn_blocking(move || {
                    let loaded = loader::load_thread_for_turn_with_transport(
                        local_dir.as_deref(),
                        transport.as_ref(),
                        turn_id,
                        drop_cap,
                    )?;
                    let dates = load_activated_day_plan_dates(local_dir.as_deref());
                    Ok::<_, anyhow::Error>((loaded, dates))
                })
                .await;

                if state_clone.thread_load_gen.get() != load_gen {
                    return;
                }

                match outcome {
                    Ok(Ok((Some((thread, latest_id)), activated_day_plan_dates))) => {
                        seed_hidden_cache_from_thread(&state_clone, &thread);
                        let active_conv_id = thread.active_conversation_id;
                        state_clone.latest_turn_id.set(Some(latest_id));
                        state_clone.active_conversation_id.set(active_conv_id);
                        *state_clone.active_schedule_target.borrow_mut() = None;
                        *state_clone.active_project_slug.borrow_mut() = None;
                        {
                            let mut last = state_clone.last_view_state.borrow_mut();
                            last.view_mode = "thread".to_string();
                            last.turn_id = Some(latest_id);
                            last.file = None;
                            last.schedule_target = None;
                            last.project_slug = None;
                            last.scroll_y = 0.0;
                        }
                        persist_view_state_async(&state_clone);
                        win.set_title(Some(&format_window_title(&thread.title)));
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "thread_loaded",
                                "turnId": turn_id,
                                "latestTurnId": latest_id,
                                "thread": &thread,
                                "activatedDayPlanDates": activated_day_plan_dates,
                            }),
                        );
                        *state_clone.active_thread.borrow_mut() = thread;
                        if let Some(conv_id) = active_conv_id {
                            start_attach_stream(&state_clone, &wv, conv_id);
                        }
                    }
                    Ok(Ok((None, _))) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": format!("Turn #{turn_id} was not found"),
                                "kind": "warn"
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": format!("Failed loading turn #{turn_id}: {err:#}"),
                                "kind": "error"
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "export_answer" => {
            handle_export_answer(msg, state, webview);
        }
        "send_to_remarkable" => {
            handle_send_to_remarkable(msg, state, webview);
        }
        "open_exported_path" => {
            let raw_path = msg.path.as_deref().unwrap_or("").trim();
            if raw_path.is_empty() {
                return;
            }
            let target = PathBuf::from(raw_path);
            let allowed = state.exported_paths.borrow().contains(&target)
                || state.exported_dirs.borrow().contains(&target);
            if !allowed {
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "toast",
                        "kind": "error",
                        "message": "Refused to open path outside this session's exports"
                    }),
                );
                return;
            }
            let wv = webview.clone();
            glib::spawn_future_local(async move {
                let res = gio::spawn_blocking(move || open_path_with_xdg(&target)).await;
                match res {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "kind": "error",
                                "message": format!("Could not open exported item: {err:#}")
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        "copy_exported_content" => {
            let raw_path = msg.path.as_deref().unwrap_or("").trim();
            if raw_path.is_empty() {
                return;
            }
            let target = PathBuf::from(raw_path);
            let cached = state.exported_text_cache.borrow().get(&target).cloned();
            if let Some(content) = cached {
                copy_text_to_clipboard(
                    state,
                    webview,
                    &content,
                    Some("Copied exported content"),
                    false,
                );
            } else {
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "toast",
                        "kind": "warn",
                        "message": "Exported text content is no longer cached"
                    }),
                );
            }
        }
        "widget_action" => {
            handle_widget_action(msg, state, webview);
        }
        "card_action" => handle_card_action(msg, state, webview),
        "widget_error" => {
            let err_msg = msg
                .message
                .as_deref()
                .unwrap_or("Uncaught widget script error");
            tracing::warn!("isolated widget JS error: {err_msg}");
        }
        "edit_prompt_external" => {
            handle_edit_prompt_external(msg, state, webview, window);
        }
        "close" => {
            stop_active_tts(state, webview);
            window.close();
        }
        _ => {}
    }
}

/* --------------------------------------------------------------------------
 * External Prompt Editor (`Ctrl+g` -> Neovim with Hyprland Window Swallowing)
 * -------------------------------------------------------------------------- */

fn escape_regex_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn parse_hyprctl_enable_swallow(output: &str) -> bool {
    let trimmed = output.trim();
    if trimmed.starts_with('{')
        && let Ok(val) = serde_json::from_str::<Value>(trimmed)
    {
        if let Some(b) = val.get("bool").and_then(Value::as_bool) {
            return b;
        }
        if let Some(i) = val.get("int").and_then(Value::as_i64) {
            return i != 0;
        }
    }
    for line in trimmed.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("bool:") {
            return rest.trim().eq_ignore_ascii_case("true") || rest.trim() == "1";
        }
        if let Some(rest) = l.strip_prefix("int:") {
            return rest.trim() != "0";
        }
    }
    false
}

fn parse_hyprctl_swallow_regex(output: &str) -> Option<String> {
    let trimmed = output.trim();
    if trimmed.starts_with('{')
        && let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(s) = val.get("str").and_then(Value::as_str)
    {
        let s = s.trim();
        return Some(if s == "[[EMPTY]]" {
            String::new()
        } else {
            s.to_string()
        });
    }
    for line in trimmed.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("str:") {
            let val = rest.trim();
            return Some(if val == "[[EMPTY]]" {
                String::new()
            } else {
                val.to_string()
            });
        }
    }
    None
}

fn merge_hyprland_swallow_regex(prev_regex: &str, window_class: &str) -> Option<String> {
    let cls = window_class.trim();
    if cls.is_empty() {
        return None;
    }
    let escaped = escape_regex_literal(cls);
    let exact_pat = format!("^{escaped}$");
    let prev = prev_regex.trim();
    if prev.is_empty() || prev == "[[EMPTY]]" {
        return Some(exact_pat);
    }
    if prev == exact_pat || prev.contains(&exact_pat) || prev.contains(&escaped) {
        return None;
    }
    Some(format!("({prev})|{exact_pat}"))
}

const EXTERNAL_EDITOR_WINDOW_CLASS: &str = "hey_computer.editor";

#[derive(Debug, Clone, PartialEq, Eq)]
struct HyprlandWindowInfo {
    window_class: String,
    floating: bool,
    abs_at: Option<(i64, i64)>,
    monitor_rel_at: Option<(i64, i64)>,
    size: Option<(i64, i64)>,
    monitor_name: Option<String>,
    workspace_name: Option<String>,
}

fn find_hyprland_window_info(
    clients_json: &str,
    monitors_json: Option<&str>,
    pid: u32,
) -> Option<HyprlandWindowInfo> {
    let clients: Vec<Value> = serde_json::from_str(clients_json).ok()?;
    let monitors: Vec<Value> = monitors_json
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();

    let target_pid = u64::from(pid);
    for client in clients {
        if client.get("pid").and_then(Value::as_u64) != Some(target_pid) {
            continue;
        }
        let window_class = client
            .get("class")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                client
                    .get("initialClass")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })?
            .to_string();

        let floating = client
            .get("floating")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let monitor_id = client.get("monitor").and_then(Value::as_i64);
        let monitor = monitor_id.and_then(|mid| {
            monitors
                .iter()
                .find(|m| m.get("id").and_then(Value::as_i64) == Some(mid))
        });
        let monitor_name = monitor
            .and_then(|m| m.get("name").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let mon_x = monitor
            .and_then(|m| m.get("x").and_then(Value::as_i64))
            .unwrap_or(0);
        let mon_y = monitor
            .and_then(|m| m.get("y").and_then(Value::as_i64))
            .unwrap_or(0);

        let abs_at = client.get("at").and_then(Value::as_array).and_then(|arr| {
            let x = arr.first()?.as_i64()?;
            let y = arr.get(1)?.as_i64()?;
            Some((x, y))
        });
        let monitor_rel_at = abs_at.map(|(x, y)| (x - mon_x, y - mon_y));
        let size = client
            .get("size")
            .and_then(Value::as_array)
            .and_then(|arr| {
                let w = arr.first()?.as_i64()?;
                let h = arr.get(1)?.as_i64()?;
                (w > 0 && h > 0).then_some((w, h))
            });
        let workspace_name = client
            .get("workspace")
            .and_then(|ws| ws.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        return Some(HyprlandWindowInfo {
            window_class,
            floating,
            abs_at,
            monitor_rel_at,
            size,
            monitor_name,
            workspace_name,
        });
    }
    None
}

#[cfg(test)]
fn find_hyprland_window_class(clients_json: &str, pid: u32) -> Option<String> {
    find_hyprland_window_info(clients_json, None, pid).map(|info| info.window_class)
}

fn escape_lua_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out
}

fn hyprctl_output_is_ok(output: &std::process::Output) -> bool {
    output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .trim()
            .eq_ignore_ascii_case("ok")
}

fn set_hyprland_swallow_regex(regex: &str) -> bool {
    if let Ok(out) = std::process::Command::new("hyprctl")
        .args(["keyword", "misc:swallow_regex", regex])
        .output()
        && hyprctl_output_is_ok(&out)
    {
        return true;
    }

    let lua = format!(
        "hl.config({{ misc = {{ swallow_regex = \"{}\" }} }})",
        escape_lua_string(regex)
    );
    std::process::Command::new("hyprctl")
        .args(["eval", &lua])
        .output()
        .is_ok_and(|out| hyprctl_output_is_ok(&out))
}

fn build_hyprland_editor_overlay_lua(
    editor_class: &str,
    info: &HyprlandWindowInfo,
    viewer_pid: u32,
    owner_id: u64,
) -> Option<String> {
    let mut fields = Vec::new();
    let escaped_pat = format!("^{}$", escape_regex_literal(editor_class));
    fields.push(format!(
        "name = \"hc-editor-overlay-{owner_id}\", match = {{ initial_class = \"{}\" }}",
        escape_lua_string(&escaped_pat)
    ));
    if info.floating {
        fields.push("float = true".to_string());
        if let Some((x, y)) = info.monitor_rel_at {
            fields.push(format!("move = {{ {x}, {y} }}"));
        }
        if let Some((w, h)) = info.size {
            fields.push(format!("size = {{ {w}, {h} }}"));
        }
        if let Some(ref mon) = info.monitor_name {
            fields.push(format!("monitor = \"{}\"", escape_lua_string(mon)));
        }
    }
    if let Some(ref ws) = info.workspace_name {
        fields.push(format!("workspace = \"{}\"", escape_lua_string(ws)));
    }
    if fields.len() <= 1 {
        return None;
    }

    let cls_lua = escape_lua_string(editor_class);
    let rule_fields = fields.join(", ");
    let restore_block = if info.floating {
        let fallback_x = info
            .abs_at
            .map(|(x, _)| x.to_string())
            .unwrap_or_else(|| "nil".to_string());
        let fallback_y = info
            .abs_at
            .map(|(_, y)| y.to_string())
            .unwrap_or_else(|| "nil".to_string());
        let fallback_w = info
            .size
            .map(|(w, _)| w.to_string())
            .unwrap_or_else(|| "nil".to_string());
        let fallback_h = info
            .size
            .map(|(_, h)| h.to_string())
            .unwrap_or_else(|| "nil".to_string());
        format!(
            concat!(
                "local closed ",
                "local function cleanup_close() ",
                "  if closed and closed:is_active() then closed:remove() end ",
                "end ",
                "local function restore_viewer(tx, ty, tw, th) ",
                "  for _, vw in ipairs(hl.get_windows()) do ",
                "    if vw.pid == {viewer_pid} and vw.floating then ",
                "      if tw and th then hl.dispatch(hl.dsp.window.resize({{ window = vw, x = tw, y = th, relative = false }})) end ",
                "      if tx and ty then hl.dispatch(hl.dsp.window.move({{ window = vw, x = tx, y = ty, relative = false }})) end ",
                "      break ",
                "    end ",
                "  end ",
                "end ",
                "closed = hl.on('window.close', function(cw) ",
                "  if cw.initial_class == \"{cls_lua}\" or cw.class == \"{cls_lua}\" then ",
                "    cleanup_close() ",
                "    local tx = (cw.at and cw.at.x) or {fallback_x} ",
                "    local ty = (cw.at and cw.at.y) or {fallback_y} ",
                "    local tw = (cw.size and cw.size.x) or {fallback_w} ",
                "    local th = (cw.size and cw.size.y) or {fallback_h} ",
                "    hl.timer(function() restore_viewer(tx, ty, tw, th) end, {{ timeout = 1, type = 'oneshot' }}) ",
                "  end ",
                "end) "
            ),
            viewer_pid = viewer_pid,
            cls_lua = cls_lua,
            fallback_x = fallback_x,
            fallback_y = fallback_y,
            fallback_w = fallback_w,
            fallback_h = fallback_h,
        )
    } else {
        "local function cleanup_close() end ".to_string()
    };

    let open_place_block = if info.floating {
        let mut cmds = Vec::new();
        if let Some((w, h)) = info.size {
            cmds.push(format!(
                "hl.dispatch(hl.dsp.window.resize({{ window = w, x = {w}, y = {h}, relative = false }}))"
            ));
        }
        if let Some((ax, ay)) = info.abs_at {
            cmds.push(format!(
                "hl.dispatch(hl.dsp.window.move({{ window = w, x = {ax}, y = {ay}, relative = false }}))"
            ));
        }
        cmds.join(" ")
    } else {
        String::new()
    };

    Some(format!(
        concat!(
            "if hc_editor_overlay_cleanup then pcall(hc_editor_overlay_cleanup) end ",
            "hc_editor_overlay_owner = {owner_id} ",
            "local rule = hl.window_rule({{ {rule_fields} }}) ",
            "local opened ",
            "{restore_block}",
            "local function disable_rule() ",
            "  if opened and opened:is_active() then opened:remove() end ",
            "  if hc_editor_overlay_owner == {owner_id} then rule:set_enabled(false) end ",
            "end ",
            "local function cleanup_all() ",
            "  disable_rule() ",
            "  hl.timer(function() cleanup_close() end, {{ timeout = 1500, type = 'oneshot' }}) ",
            "  if hc_editor_overlay_owner == {owner_id} then hc_editor_overlay_cleanup = nil end ",
            "end ",
            "hc_editor_overlay_cleanup = cleanup_all ",
            "opened = hl.on('window.open', function(w) ",
            "  if w.initial_class == \"{cls_lua}\" or w.class == \"{cls_lua}\" then ",
            "    disable_rule() ",
            "    {open_place_block} ",
            "  end ",
            "end) ",
            "hl.timer(disable_rule, {{ timeout = 15000, type = 'oneshot' }})"
        ),
        owner_id = owner_id,
        rule_fields = rule_fields,
        restore_block = restore_block,
        open_place_block = open_place_block,
        cls_lua = cls_lua,
    ))
}

fn install_hyprland_editor_overlay_rule(
    editor_class: &str,
    info: &HyprlandWindowInfo,
    viewer_pid: u32,
) -> Option<u64> {
    let owner_id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let lua = build_hyprland_editor_overlay_lua(editor_class, info, viewer_pid, owner_id)?;
    let ok = std::process::Command::new("hyprctl")
        .args(["eval", &lua])
        .output()
        .is_ok_and(|out| hyprctl_output_is_ok(&out));
    ok.then_some(owner_id)
}

fn clear_hyprland_editor_overlay_rule(owner_id: u64) {
    let lua = format!(
        "if hc_editor_overlay_owner == {owner_id} and hc_editor_overlay_cleanup then pcall(hc_editor_overlay_cleanup) end"
    );
    let _ = std::process::Command::new("hyprctl")
        .args(["eval", &lua])
        .output();
}

struct HyprlandSwallowGuard {
    previous_regex: Option<String>,
    overlay_owner: Option<u64>,
}

impl Drop for HyprlandSwallowGuard {
    fn drop(&mut self) {
        if let Some(owner_id) = self.overlay_owner {
            clear_hyprland_editor_overlay_rule(owner_id);
        }
        if let Some(ref prev) = self.previous_regex {
            let _ = set_hyprland_swallow_regex(prev);
        }
    }
}

enum SwallowMode {
    HyprlandNative {
        guard: Option<HyprlandSwallowGuard>,
        editor_class: String,
    },
    FallbackHideWindow {
        editor_class: String,
    },
}

fn prepare_hyprland_swallow(fallback_class: &str) -> SwallowMode {
    let editor_class = EXTERNAL_EDITOR_WINDOW_CLASS.to_string();
    let has_hyprland =
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty());
    if !has_hyprland {
        return SwallowMode::FallbackHideWindow { editor_class };
    }

    let clients_json = std::process::Command::new("hyprctl")
        .args(["-j", "clients"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let monitors_json = std::process::Command::new("hyprctl")
        .args(["-j", "monitors"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let window_info = clients_json
        .as_deref()
        .and_then(|cj| find_hyprland_window_info(cj, monitors_json.as_deref(), std::process::id()));
    let window_class = window_info
        .as_ref()
        .map(|i| i.window_class.clone())
        .unwrap_or_else(|| fallback_class.to_string());

    let overlay_owner = window_info.as_ref().and_then(|info| {
        install_hyprland_editor_overlay_rule(&editor_class, info, std::process::id())
    });

    let Ok(enable_out) = std::process::Command::new("hyprctl")
        .args(["getoption", "misc:enable_swallow"])
        .output()
    else {
        if let Some(owner_id) = overlay_owner {
            clear_hyprland_editor_overlay_rule(owner_id);
        }
        return SwallowMode::FallbackHideWindow { editor_class };
    };
    if !enable_out.status.success()
        || !parse_hyprctl_enable_swallow(&String::from_utf8_lossy(&enable_out.stdout))
    {
        if let Some(owner_id) = overlay_owner {
            clear_hyprland_editor_overlay_rule(owner_id);
        }
        return SwallowMode::FallbackHideWindow { editor_class };
    }

    let prev_regex = std::process::Command::new("hyprctl")
        .args(["getoption", "misc:swallow_regex"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_hyprctl_swallow_regex(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();

    let previous_regex =
        if let Some(merged) = merge_hyprland_swallow_regex(&prev_regex, &window_class) {
            if !set_hyprland_swallow_regex(&merged) {
                if let Some(owner_id) = overlay_owner {
                    clear_hyprland_editor_overlay_rule(owner_id);
                }
                return SwallowMode::FallbackHideWindow { editor_class };
            }
            Some(prev_regex)
        } else {
            None
        };

    let guard =
        (previous_regex.is_some() || overlay_owner.is_some()).then_some(HyprlandSwallowGuard {
            previous_regex,
            overlay_owner,
        });

    SwallowMode::HyprlandNative {
        guard,
        editor_class,
    }
}

struct PromptTempFileGuard(PathBuf);

impl PromptTempFileGuard {
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for PromptTempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn create_private_prompt_tempfile(initial_text: &str) -> Result<PromptTempFileGuard> {
    use std::io::Write;
    let temp_dir = std::env::temp_dir();
    let pid = std::process::id();
    for _ in 0..32 {
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = temp_dir.join(format!("hey-computer-prompt-{pid}-{seq}.md"));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(mut file) => {
                file.write_all(initial_text.as_bytes())?;
                file.flush()?;
                return Ok(PromptTempFileGuard(path));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.into()),
        }
    }
    anyhow::bail!("Could not allocate unique temporary prompt file")
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_executable_in_path(name: &str) -> Option<PathBuf> {
    let candidate = Path::new(name);
    if candidate.components().count() > 1 {
        return is_executable_file(candidate).then(|| candidate.to_path_buf());
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let full = dir.join(name);
        if is_executable_file(&full) {
            return Some(full);
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExternalTerminalKind {
    Ghostty,
    Kitty,
    Foot,
    Alacritty,
    Generic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExternalTerminalSpec {
    program: PathBuf,
    kind: ExternalTerminalKind,
}

fn classify_terminal_kind(program: &Path) -> ExternalTerminalKind {
    let name = program
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match name.as_str() {
        "ghostty" => ExternalTerminalKind::Ghostty,
        "kitty" => ExternalTerminalKind::Kitty,
        "foot" => ExternalTerminalKind::Foot,
        "alacritty" => ExternalTerminalKind::Alacritty,
        _ => ExternalTerminalKind::Generic,
    }
}

fn resolve_external_editor() -> Result<Vec<String>> {
    if let Some(nvim) = find_executable_in_path("nvim") {
        return Ok(vec![nvim.to_string_lossy().into_owned()]);
    }
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(raw) = std::env::var(var) {
            let parts: Vec<String> = raw.split_whitespace().map(ToString::to_string).collect();
            if let Some(first) = parts.first()
                && let Some(resolved) = find_executable_in_path(first)
            {
                let mut cmd = vec![resolved.to_string_lossy().into_owned()];
                cmd.extend(parts.into_iter().skip(1));
                return Ok(cmd);
            }
        }
    }
    if let Some(vi) = find_executable_in_path("vi") {
        return Ok(vec![vi.to_string_lossy().into_owned()]);
    }
    anyhow::bail!("No editor found (install nvim or set $VISUAL/$EDITOR)")
}

fn resolve_external_terminal() -> Result<ExternalTerminalSpec> {
    if let Some(ghostty) = find_executable_in_path("ghostty") {
        return Ok(ExternalTerminalSpec {
            program: ghostty,
            kind: ExternalTerminalKind::Ghostty,
        });
    }
    if let Ok(raw) = std::env::var("TERMINAL") {
        let first = raw.split_whitespace().next().unwrap_or("");
        if !first.is_empty()
            && let Some(resolved) = find_executable_in_path(first)
        {
            let kind = classify_terminal_kind(&resolved);
            return Ok(ExternalTerminalSpec {
                program: resolved,
                kind,
            });
        }
    }
    for (bin, kind) in [
        ("kitty", ExternalTerminalKind::Kitty),
        ("foot", ExternalTerminalKind::Foot),
        ("alacritty", ExternalTerminalKind::Alacritty),
    ] {
        if let Some(path) = find_executable_in_path(bin) {
            return Ok(ExternalTerminalSpec {
                program: path,
                kind,
            });
        }
    }
    anyhow::bail!("No supported terminal emulator found (ghostty, kitty, foot, alacritty)")
}

const GHOSTTY_DEFAULT_FONT_SIZE_PT: f32 = 13.0;
const GHOSTTY_EDITOR_FONT_BUMP_PT: f32 = 2.0;
const NVIM_ZEN_MODE_LUA: &str = "lua vim.schedule(function() pcall(function() require('lazy').load({ plugins = { 'zen-mode.nvim' } }) end); local ok, zm = pcall(require, 'zen-mode'); if ok then zm.open(); vim.api.nvim_create_autocmd('QuitPre', { callback = function() if not vim.bo.modified then local v_ok, view = pcall(require, 'zen-mode.view'); if v_ok and view.is_open() then view.close(); vim.cmd('silent! qa') end end end }); end end)";

fn parse_ghostty_font_size(config_text: &str) -> Option<f32> {
    let mut parsed = None;
    for raw_line in config_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, val)) = line.split_once('=')
            && key.trim() == "font-size"
            && let Ok(size) = val.trim().parse::<f32>()
            && size.is_finite()
            && size > 0.0
        {
            parsed = Some(size);
        }
    }
    parsed
}

fn format_font_size_pt(size: f32) -> String {
    let rounded = (size * 100.0).round() / 100.0;
    if (rounded.fract()).abs() < 1e-4 {
        format!("{}", rounded as i32)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn resolve_ghostty_editor_font_size() -> f32 {
    let config_path = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(|v| PathBuf::from(v).join("ghostty/config"))
        .or_else(|| {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/ghostty/config"))
        });
    let base = config_path
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| parse_ghostty_font_size(&text))
        .unwrap_or(GHOSTTY_DEFAULT_FONT_SIZE_PT);
    base + GHOSTTY_EDITOR_FONT_BUMP_PT
}

fn is_nvim_editor(editor_argv: &[String]) -> bool {
    editor_argv
        .first()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|name| name == "nvim")
}

fn is_valid_gtk_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.contains('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn build_terminal_editor_args(
    kind: ExternalTerminalKind,
    editor_argv: &[String],
    file_path: &Path,
    window_class: Option<&str>,
    ghostty_font_size: Option<f32>,
) -> Vec<String> {
    let mut args = Vec::with_capacity(editor_argv.len() + 10);
    let clean_class = window_class.map(str::trim).filter(|c| !c.is_empty());
    match kind {
        ExternalTerminalKind::Ghostty => {
            args.push("--gtk-single-instance=false".to_string());
            if let Some(cls) = clean_class.filter(|c| is_valid_gtk_app_id(c)) {
                args.push(format!("--class={cls}"));
            }
            if let Some(size) = ghostty_font_size.filter(|s| s.is_finite() && *s > 0.0) {
                args.push(format!("--font-size={}", format_font_size_pt(size)));
            }
            args.push("--title=Edit Prompt — Neovim".to_string());
            args.push("-e".to_string());
        }
        ExternalTerminalKind::Kitty => {
            args.push("--single-instance=no".to_string());
            if let Some(cls) = clean_class {
                args.push("--class".to_string());
                args.push(cls.to_string());
            }
            args.push("--title".to_string());
            args.push("Edit Prompt — Neovim".to_string());
        }
        ExternalTerminalKind::Foot => {
            if let Some(cls) = clean_class {
                args.push(format!("--app-id={cls}"));
            }
            args.push("--title=Edit Prompt — Neovim".to_string());
        }
        ExternalTerminalKind::Alacritty => {
            if let Some(cls) = clean_class {
                args.push("--class".to_string());
                args.push(cls.to_string());
            }
            args.push("--title".to_string());
            args.push("Edit Prompt — Neovim".to_string());
            args.push("-e".to_string());
        }
        ExternalTerminalKind::Generic => {
            args.push("-e".to_string());
        }
    }
    args.extend(editor_argv.iter().cloned());
    if is_nvim_editor(editor_argv) {
        args.push("-c".to_string());
        args.push(NVIM_ZEN_MODE_LUA.to_string());
    }
    args.push(file_path.to_string_lossy().into_owned());
    args
}

enum ExternalEditOutcome {
    Saved(String),
    Cancelled,
    Error(String),
}

fn run_external_editor_blocking(
    initial_text: String,
    window_class: String,
    swallow_guard: Option<HyprlandSwallowGuard>,
) -> ExternalEditOutcome {
    // Keep guard alive until editor exits, then drop automatically to restore Hyprland regex.
    let _swallow_guard = swallow_guard;

    let temp_file = match create_private_prompt_tempfile(&initial_text) {
        Ok(f) => f,
        Err(err) => {
            return ExternalEditOutcome::Error(format!("Failed to create temp prompt file: {err}"));
        }
    };

    let editor_argv = match resolve_external_editor() {
        Ok(e) => e,
        Err(err) => return ExternalEditOutcome::Error(err.to_string()),
    };

    let terminal = match resolve_external_terminal() {
        Ok(t) => t,
        Err(err) => return ExternalEditOutcome::Error(err.to_string()),
    };

    let ghostty_font_size = matches!(terminal.kind, ExternalTerminalKind::Ghostty)
        .then(resolve_ghostty_editor_font_size);
    let args = build_terminal_editor_args(
        terminal.kind,
        &editor_argv,
        temp_file.path(),
        Some(window_class.as_str()),
        ghostty_font_size,
    );
    let status = match std::process::Command::new(&terminal.program)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(s) => s,
        Err(err) => {
            return ExternalEditOutcome::Error(format!(
                "Failed to launch {}: {err}",
                terminal.program.display()
            ));
        }
    };

    if !status.success() {
        return ExternalEditOutcome::Cancelled;
    }

    match std::fs::read_to_string(temp_file.path()) {
        Ok(edited) => ExternalEditOutcome::Saved(edited),
        Err(err) => ExternalEditOutcome::Error(format!("Failed to read edited prompt: {err}")),
    }
}

fn handle_edit_prompt_external(
    msg: &IncomingMessage,
    state: &Rc<AppState>,
    webview: &WebView,
    window: &gtk4::ApplicationWindow,
) {
    if state.external_editor_active.get() {
        return;
    }
    state.external_editor_active.set(true);

    let initial_text = msg.text.clone().unwrap_or_default();
    let app_id = state.app_id.clone();
    let state_clone = Rc::clone(state);
    let wv = webview.clone();
    let win = window.clone();

    glib::spawn_future_local(async move {
        let swallow_mode = gio::spawn_blocking(move || prepare_hyprland_swallow(&app_id))
            .await
            .unwrap_or(SwallowMode::FallbackHideWindow {
                editor_class: EXTERNAL_EDITOR_WINDOW_CLASS.to_string(),
            });

        let (swallow_guard, editor_class, hid_window) = match swallow_mode {
            SwallowMode::HyprlandNative {
                guard,
                editor_class,
            } => (guard, editor_class, false),
            SwallowMode::FallbackHideWindow { editor_class } => {
                win.set_visible(false);
                (None, editor_class, true)
            }
        };

        let outcome = gio::spawn_blocking(move || {
            run_external_editor_blocking(initial_text, editor_class, swallow_guard)
        })
        .await
        .unwrap_or_else(|_| {
            ExternalEditOutcome::Error("External editor worker failed".to_string())
        });

        state_clone.external_editor_active.set(false);
        if hid_window || !win.is_visible() {
            win.set_visible(true);
        }
        win.present();
        wv.grab_focus();

        match outcome {
            ExternalEditOutcome::Saved(text) => {
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "external_prompt_edited",
                        "text": text,
                        "cancelled": false,
                    }),
                );
            }
            ExternalEditOutcome::Cancelled => {
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "external_prompt_edited",
                        "cancelled": true,
                    }),
                );
            }
            ExternalEditOutcome::Error(error) => {
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "external_prompt_edited",
                        "cancelled": true,
                        "error": error,
                    }),
                );
            }
        }
    });
}

fn build_export_document_from_msg(
    msg: &IncomingMessage,
    state: &AppState,
    scope: ExportScope,
) -> ExportDocument {
    let thread = state.active_thread.borrow();
    let title = msg
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&thread.title);

    let mut all_turns: Vec<ExportTurn> =
        if let Some(arr) = msg.turns.as_ref().and_then(Value::as_array) {
            arr.iter()
                .filter_map(|item| {
                    let obj = item.as_object()?;
                    let markdown = obj
                        .get("markdown")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let widget_html = obj
                        .get("widgetHtml")
                        .or_else(|| obj.get("widget_html"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    Some(ExportTurn {
                        prompt: obj
                            .get("prompt")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        hide_prompt: obj
                            .get("hidePrompt")
                            .or_else(|| obj.get("hide_prompt"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        created_at: obj
                            .get("createdAt")
                            .or_else(|| obj.get("created_at"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        profile: obj
                            .get("profile")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        lane: obj
                            .get("lane")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        markdown,
                        widget_html,
                    })
                })
                .collect()
        } else {
            let widget_by_turn = msg.widget_html_by_turn.as_deref().unwrap_or(&[]);
            thread
                .turns
                .iter()
                .enumerate()
                .map(|(idx, turn)| {
                    let widget_html = widget_by_turn
                        .get(idx)
                        .and_then(|opt| opt.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    ExportTurn {
                        prompt: turn.prompt.clone(),
                        hide_prompt: turn.hide_prompt,
                        created_at: turn.created_at.clone(),
                        profile: turn.profile.clone(),
                        lane: turn.lane.clone(),
                        markdown: turn.markdown.clone(),
                        widget_html,
                    }
                })
                .collect()
        };

    if all_turns.is_empty()
        && let Some(raw_md) = msg.markdown.as_deref().filter(|s| !s.trim().is_empty())
    {
        all_turns.push(ExportTurn {
            prompt: String::new(),
            hide_prompt: true,
            created_at: thread.created_at.clone(),
            profile: String::new(),
            lane: "thread".to_string(),
            markdown: raw_md.to_string(),
            widget_html: None,
        });
    }

    ExportDocument::from_turns(
        title,
        &thread.created_at,
        thread.project_slug.clone(),
        &all_turns,
        scope,
        msg.turn_index,
    )
}

fn handle_export_answer(msg: &IncomingMessage, state: &Rc<AppState>, webview: &WebView) {
    let raw_fmt = msg.format.as_deref().unwrap_or("");
    let Some(format) = ExportFormat::parse(raw_fmt) else {
        dispatch_to_js(
            webview,
            &json!({
                "type": "export_failed",
                "format": raw_fmt,
                "message": format!("Unsupported export format `{raw_fmt}`"),
            }),
        );
        return;
    };

    let scope = ExportScope::parse(msg.scope.as_deref().unwrap_or("current"));
    let doc = build_export_document_from_msg(msg, state, scope);
    if doc.is_empty() {
        dispatch_to_js(
            webview,
            &json!({
                "type": "export_failed",
                "format": format.extension(),
                "message": "Nothing to export yet",
            }),
        );
        return;
    }

    let today = store::local_today_ymd();

    if format == ExportFormat::Pdf {
        start_pdf_export(state, webview, &today, &doc.title);
        return;
    }

    let extra_css =
        if format == ExportFormat::Html && doc.turns.iter().any(|t| t.widget_html.is_some()) {
            safe_join_asset(&state.assets_dir, "viewer.css")
                .and_then(|p| std::fs::read_to_string(p).ok())
        } else {
            None
        };

    let wv = webview.clone();
    let state_clone = Rc::clone(state);
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || {
            let dir = resolve_downloads_dir()?;
            export_text_document_to_dir(&dir, &today, &doc, format, extra_css.as_deref())
        })
        .await;

        match result {
            Ok(Ok(outcome)) => {
                let bytes_len = outcome.content.as_deref().map_or(0, str::len);
                tracing::info!(
                    format = outcome.format.extension(),
                    filename = %outcome.filename,
                    bytes = bytes_len,
                    "exported answer"
                );
                state_clone
                    .exported_paths
                    .borrow_mut()
                    .insert(outcome.path.clone());
                state_clone
                    .exported_dirs
                    .borrow_mut()
                    .insert(outcome.dir.clone());
                if let Some(content) = outcome.content {
                    let mut cache = state_clone.exported_text_cache.borrow_mut();
                    if cache.len() >= 8 {
                        cache.clear();
                    }
                    cache.insert(outcome.path.clone(), content);
                }
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "export_done",
                        "format": outcome.format.extension(),
                        "formatLabel": outcome.format.label(),
                        "isText": outcome.format.is_text(),
                        "path": outcome.path.display().to_string(),
                        "dir": outcome.dir.display().to_string(),
                        "filename": outcome.filename,
                    }),
                );
            }
            Ok(Err(err)) => {
                tracing::warn!(format = format.extension(), "answer export failed: {err:#}");
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "export_failed",
                        "format": format.extension(),
                        "message": format!("Export failed: {err:#}"),
                    }),
                );
            }
            Err(_) => {
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "export_failed",
                        "format": format.extension(),
                        "message": "Export worker exited unexpectedly",
                    }),
                );
            }
        }
    });
}

fn handle_send_to_remarkable(msg: &IncomingMessage, state: &Rc<AppState>, webview: &WebView) {
    let request_id = msg
        .request_id
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let raw_url = msg.url.as_deref().unwrap_or("");
    let title = msg
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let clean_url = match validate_remarkable_url(raw_url) {
        Ok(u) => u,
        Err(err) => {
            dispatch_to_js(
                webview,
                &json!({
                    "type": "remarkable_result",
                    "requestId": request_id,
                    "request_id": request_id,
                    "ok": false,
                    "url": raw_url.trim(),
                    "message": format!("{err:#}"),
                }),
            );
            return;
        }
    };

    if !is_remarkable_available(&state.config.present) {
        dispatch_to_js(
            webview,
            &json!({
                "type": "remarkable_result",
                "requestId": request_id,
                "request_id": request_id,
                "ok": false,
                "url": clean_url,
                "message": "reMarkable sender command is not available",
            }),
        );
        return;
    }

    let present = state.config.present.clone();
    let wv = webview.clone();
    let started = std::time::Instant::now();
    tracing::debug!(request_id = %request_id, url = %clean_url, "sending article to reMarkable");

    glib::spawn_future_local(async move {
        let url_for_bg = clean_url.clone();
        let title_for_bg = title.clone();
        let result = gio::spawn_blocking(move || {
            send_url_to_remarkable(
                &present,
                &url_for_bg,
                title_for_bg.as_deref(),
                REMARKABLE_SEND_TIMEOUT,
            )
        })
        .await;

        let elapsed_ms = started.elapsed().as_millis() as u64;
        match result {
            Ok(Ok(outcome)) => {
                tracing::info!(
                    request_id = %request_id,
                    duration_ms = elapsed_ms,
                    "sent article to reMarkable"
                );
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "remarkable_result",
                        "requestId": request_id,
                        "request_id": request_id,
                        "ok": true,
                        "url": clean_url,
                        "title": outcome.title,
                        "remotePath": outcome.remote_path,
                        "remoteDir": outcome.remote_dir,
                        "message": outcome.message,
                    }),
                );
            }
            Ok(Err(err)) => {
                tracing::warn!(
                    request_id = %request_id,
                    duration_ms = elapsed_ms,
                    "reMarkable send failed: {err:#}"
                );
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "remarkable_result",
                        "requestId": request_id,
                        "request_id": request_id,
                        "ok": false,
                        "url": clean_url,
                        "message": format!("{err:#}"),
                    }),
                );
            }
            Err(_) => {
                tracing::warn!(
                    request_id = %request_id,
                    duration_ms = elapsed_ms,
                    "reMarkable worker exited unexpectedly"
                );
                dispatch_to_js(
                    &wv,
                    &json!({
                        "type": "remarkable_result",
                        "requestId": request_id,
                        "request_id": request_id,
                        "ok": false,
                        "url": clean_url,
                        "message": "reMarkable worker exited unexpectedly",
                    }),
                );
            }
        }
    });
}

fn start_pdf_export(state: &Rc<AppState>, webview: &WebView, date_ymd: &str, title: &str) {
    if state.active_print_op.borrow().is_some() {
        dispatch_to_js(
            webview,
            &json!({
                "type": "export_failed",
                "format": "pdf",
                "message": "A PDF export is already in progress",
            }),
        );
        return;
    }

    let dir = match resolve_downloads_dir() {
        Ok(d) => d,
        Err(err) => {
            dispatch_to_js(
                webview,
                &json!({
                    "type": "export_failed",
                    "format": "pdf",
                    "message": format!("PDF export failed: {err:#}"),
                }),
            );
            return;
        }
    };

    let dest_path = match allocate_unique_export_path(&dir, date_ymd, title, "pdf") {
        Ok(p) => p,
        Err(err) => {
            dispatch_to_js(
                webview,
                &json!({
                    "type": "export_failed",
                    "format": "pdf",
                    "message": format!("PDF export failed: {err:#}"),
                }),
            );
            return;
        }
    };

    let filename = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("export.pdf")
        .to_string();
    let file_uri = gio::File::for_path(&dest_path).uri();

    let print_settings = gtk4::PrintSettings::new();
    print_settings.set_printer("Print to File");
    print_settings.set(
        gtk4::PRINT_SETTINGS_OUTPUT_FILE_FORMAT.as_str(),
        Some("pdf"),
    );
    print_settings.set(
        gtk4::PRINT_SETTINGS_OUTPUT_URI.as_str(),
        Some(file_uri.as_str()),
    );

    let page_setup = gtk4::PageSetup::new();
    let print_op = PrintOperation::new(webview);
    print_op.set_print_settings(&print_settings);
    print_op.set_page_setup(&page_setup);

    let settled = Rc::new(Cell::new(false));
    let failed = Rc::new(Cell::new(false));

    {
        let settled_fail = Rc::clone(&settled);
        let failed_flag = Rc::clone(&failed);
        let state_fail = Rc::clone(state);
        let wv_fail = webview.clone();
        let path_fail = dest_path.clone();
        print_op.connect_failed(move |_op, err| {
            failed_flag.set(true);
            if settled_fail.replace(true) {
                return;
            }
            state_fail.active_print_op.borrow_mut().take();
            if std::fs::metadata(&path_fail).is_ok_and(|m| m.len() == 0) {
                let _ = std::fs::remove_file(&path_fail);
            }
            tracing::warn!("PDF export failed: {err}");
            dispatch_to_js(
                &wv_fail,
                &json!({
                    "type": "export_failed",
                    "format": "pdf",
                    "message": format!("PDF export failed: {err}"),
                }),
            );
        });
    }

    {
        let settled_done = Rc::clone(&settled);
        let failed_flag = Rc::clone(&failed);
        let state_done = Rc::clone(state);
        let wv_done = webview.clone();
        let path_done = dest_path.clone();
        let dir_done = dir.clone();
        let filename_done = filename.clone();
        print_op.connect_finished(move |_op| {
            state_done.active_print_op.borrow_mut().take();
            if failed_flag.get() || settled_done.replace(true) {
                return;
            }
            match std::fs::metadata(&path_done) {
                Ok(meta) if meta.len() > 0 => {
                    tracing::info!(
                        format = "pdf",
                        filename = %filename_done,
                        bytes = meta.len(),
                        "exported answer"
                    );
                    state_done
                        .exported_paths
                        .borrow_mut()
                        .insert(path_done.clone());
                    state_done
                        .exported_dirs
                        .borrow_mut()
                        .insert(dir_done.clone());
                    dispatch_to_js(
                        &wv_done,
                        &json!({
                            "type": "export_done",
                            "format": "pdf",
                            "formatLabel": "PDF",
                            "isText": false,
                            "path": path_done.display().to_string(),
                            "dir": dir_done.display().to_string(),
                            "filename": filename_done,
                        }),
                    );
                }
                _ => {
                    dispatch_to_js(
                        &wv_done,
                        &json!({
                            "type": "export_failed",
                            "format": "pdf",
                            "message": "PDF export completed without producing a file",
                        }),
                    );
                }
            }
        });
    }

    {
        let settled_timeout = Rc::clone(&settled);
        let state_timeout = Rc::clone(state);
        let wv_timeout = webview.clone();
        glib::timeout_add_local_once(Duration::from_secs(30), move || {
            if settled_timeout.replace(true) {
                return;
            }
            state_timeout.active_print_op.borrow_mut().take();
            dispatch_to_js(
                &wv_timeout,
                &json!({
                    "type": "export_failed",
                    "format": "pdf",
                    "message": "PDF export timed out",
                }),
            );
        });
    }

    *state.active_print_op.borrow_mut() = Some(print_op.clone());
    // Headless print directly to PDF file URI with no print dialog popup.
    print_op.print();
}

/// A control of a card that the daemon acts on. What it does is not known
/// here, only what became of it.
fn handle_card_action(msg: &IncomingMessage, state: &Rc<AppState>, webview: &WebView) {
    let press = msg.payload.clone().unwrap_or_default();
    // The page waits for an answer, whatever it is.
    let give_up = |action_id: String, message: String| {
        let result = CardActionResult {
            action_id,
            outcome: WidgetActionOutcome::Failed,
            settled: false,
            message,
            widgets: Vec::new(),
        };
        show_card_action(state, webview, &result);
    };
    let press: CardPress = match CardPress::deserialize(&press) {
        Ok(press) => press,
        Err(err) => {
            // The error itself could have a text of the person in it.
            tracing::warn!("card action that cannot be read ({:?})", err.classify());
            let action_id = press["actionId"].as_str().unwrap_or_default();
            return give_up(
                action_id.to_string(),
                "This card cannot be used.".to_string(),
            );
        }
    };
    let action_id = press.action_id.clone();
    let Some(transport) = state.effective_transport() else {
        let app = &hey_computer::copy::shared().brand.app;
        return give_up(action_id, format!("{app} is not running."));
    };
    let card_turn = press.turn_id;
    let (state, webview) = (Rc::clone(state), webview.clone());
    stream::send_card_action(transport, press, move |reply| match reply {
        CardActionReply::Ended(result) => show_card_action(&state, &webview, &result),
        CardActionReply::Started(turn) => {
            // Otherwise the person is told about the answer in the usual ways.
            let following = state.active_stream_seq.get();
            if may_follow_card_turn(following, &state.active_thread.borrow(), card_turn) {
                follow_card_turn(turn, &state, &webview);
            }
            dispatch_to_js(
                &webview,
                &json!({
                    "type": "card_action",
                    "actionId": action_id,
                    "outcome": "started",
                    "settled": true,
                }),
            );
        }
    });
}

/// Whether the page can go over to a turn that a card of `card_turn` started:
/// not if it follows another turn by now (`following`, 0 for none), whose
/// reader would be stopped, and only in the conversation with that card. The
/// id of a [`ViewerThread`] does not tell: all new ones have the same.
fn may_follow_card_turn(following: u64, shown: &ViewerThread, card_turn: u64) -> bool {
    following == 0
        && shown
            .turns
            .iter()
            .any(|turn| turn.turn_id == Some(card_turn))
}

/// Show a turn that a control started, like one of a prompt.
fn follow_card_turn(turn: StartedTurn, state: &Rc<AppState>, webview: &WebView) {
    detach_active_stream(state);
    let ctx = Rc::new(RefCell::new(StreamTurnContext {
        prompt_for_ui: String::new(),
        // The daemon wrote it, for Computer.
        hide_prompt: true,
        start_profile: None,
        requested_project: None,
        origin_widget_action: None,
        status_notes: Vec::new(),
    }));
    let (wv, state_clone) = (webview.clone(), Rc::clone(state));
    let ctx_clone = Rc::clone(&ctx);
    let seq_cell = Rc::new(Cell::new(0u64));
    let seq_for_cb = Rc::clone(&seq_cell);
    let seq = register_stream_handler(move |ev| {
        handle_stream_ui_event(seq_for_cb.get(), ev, &state_clone, &wv, &ctx_clone);
    });
    seq_cell.set(seq);
    state.active_stream_seq.set(seq);
    handle_stream_ui_event(
        seq,
        StreamUiEvent::Started { id: turn.id },
        state,
        webview,
        &ctx,
    );
    let state_dir = state.local_store_dir().map(Path::to_path_buf);
    *state.active_stream_abort.borrow_mut() =
        stream::follow_started_turn(turn, state_dir, move |ev| deliver_stream_event(seq, ev));
}

fn show_card_action(state: &AppState, webview: &WebView, result: &CardActionResult) {
    put_in_place(&mut state.active_thread.borrow_mut(), &result.widgets);
    match serde_json::to_value(result) {
        Ok(mut event) => {
            event["type"] = json!("card_action");
            dispatch_to_js(webview, &event);
        }
        Err(err) => tracing::warn!("cannot tell the page about a card action: {err}"),
    }
}

/// Reads the conversation again for the cards in it. The daemon tells only the
/// client that used a card what became of it, not one that found the turn of
/// that card running (a window that was closed and opened again).
fn show_cards_as_stored(state: &Rc<AppState>, webview: &WebView) {
    let Some(turn_id) = state.latest_turn_id.get() else {
        return;
    };
    let local_dir = state.local_store_dir().map(Path::to_path_buf);
    let transport = state.effective_transport();
    let drop_cap = state.cli.drop_cap;
    let (state, webview) = (Rc::clone(state), webview.clone());
    glib::spawn_future_local(async move {
        // The daemon stores the card right behind the answer that has ended here.
        glib::timeout_future(Duration::from_millis(500)).await;
        let read = gio::spawn_blocking(move || {
            loader::load_thread_for_turn_with_transport(
                local_dir.as_deref(),
                transport.as_ref(),
                turn_id,
                drop_cap,
            )
        })
        .await;
        match read {
            Ok(Ok(Some((stored, _)))) => {
                // By now it may show another conversation, which has none of them.
                let changed = changed_cards(&state.active_thread.borrow(), &stored);
                if !changed.is_empty() {
                    put_in_place(&mut state.active_thread.borrow_mut(), &changed);
                    dispatch_to_js(
                        &webview,
                        &json!({ "type": "cards_changed", "widgets": changed }),
                    );
                }
            }
            Ok(Ok(None)) | Err(_) => {}
            Ok(Err(err)) => tracing::warn!("cannot read the cards again: {err:#}"),
        }
    });
}

/// The cards of `stored` that `shown` has in another version.
fn changed_cards(shown: &ViewerThread, stored: &ViewerThread) -> Vec<TurnWidget> {
    let mut changed = Vec::new();
    for turn in &stored.turns {
        let Some(turn_id) = turn.turn_id else {
            continue;
        };
        let before = shown
            .turns
            .iter()
            .filter(|old| old.turn_id == Some(turn_id))
            .flat_map(|old| &old.widgets);
        for widget in &turn.widgets {
            if before
                .clone()
                .any(|old| old.id == widget.id && old != widget)
            {
                changed.push(TurnWidget {
                    turn_id,
                    widget: widget.clone(),
                });
            }
        }
    }
    changed
}

/// Every card of `widgets` for the one with the same turn and id.
fn put_in_place(thread: &mut ViewerThread, widgets: &[TurnWidget]) {
    for new in widgets {
        let shown = thread
            .turns
            .iter_mut()
            .filter(|turn| turn.turn_id == Some(new.turn_id))
            .flat_map(|turn| &mut turn.widgets)
            .filter(|widget| widget.id == new.widget.id);
        for widget in shown {
            *widget = new.widget.clone();
        }
    }
}

fn handle_widget_action(msg: &IncomingMessage, state: &Rc<AppState>, webview: &WebView) {
    let widget_kind = msg
        .widget_kind
        .as_deref()
        .or(msg.widget.as_deref())
        .or(msg.kind.as_deref())
        .unwrap_or("widget");
    let action = msg.action.as_deref().unwrap_or("update");
    let payload = msg.payload.as_ref();

    match (widget_kind, action) {
        ("distill_diff", "approve_changes") => {
            let p = payload.cloned().unwrap_or_else(|| json!({}));
            let fallback_data = find_active_widget_data(state, "distill_diff", &p);
            let cfg = state.config.clone();
            let state_dir = state.state_dir.clone();
            let skills_dir = state.skills_dir.clone();
            let socket = state.socket.clone();
            let is_remote_mode = state.is_remote_mode();
            let transport = state.effective_transport();
            let wv = webview.clone();

            glib::spawn_future_local(async move {
                let outcome = gio::spawn_blocking(move || {
                    if is_remote_mode {
                        let Some(t) = transport else {
                            anyhow::bail!("No remote transport available");
                        };
                        return approve_distill_changes_remote(
                            |request| stream::send_rpc_blocking(&t, request),
                            &p,
                            fallback_data.as_ref(),
                        );
                    }
                    let out = approve_distill_changes(
                        &cfg,
                        state_dir.as_deref(),
                        skills_dir.as_deref(),
                        &p,
                        fallback_data.as_ref(),
                    )?;
                    if out.applied_hunks > 0 {
                        if out.project_slug.is_some() {
                            send_projects_reload_best_effort(socket.as_deref());
                        } else {
                            stream::send_memory_reload_best_effort(socket.as_deref());
                        }
                    }
                    Ok::<_, anyhow::Error>(out)
                })
                .await;

                match outcome {
                    Ok(Ok(out)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "widget_ack",
                                "ok": true,
                                "widgetKind": "distill_diff",
                                "action": "approve_changes",
                                "targetFile": out.target_file,
                                "skillSavedPath": out.skill_saved_path,
                                "appliedHunks": out.applied_hunks,
                                "combinedChars": out.combined_chars,
                                "maxChars": out.max_chars,
                                "projectSlug": out.project_slug,
                                "message": out.message,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": out.message,
                                "kind": "ok"
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        let err_msg = format!("{err:#}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "widget_ack",
                                "ok": false,
                                "widgetKind": "distill_diff",
                                "action": "approve_changes",
                                "error": err_msg,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": format!("Distill apply failed: {err_msg}"),
                                "kind": "error"
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        ("hue_rooms", "activate_scene" | "toggle_room" | "set_brightness" | "set_temp") => {
            let plan = match plan_openhue_commands(action, payload) {
                Ok(plan) => plan,
                Err(err) => {
                    dispatch_to_js(
                        webview,
                        &json!({
                            "type": "toast",
                            "message": format!("Hue action error: {err:#}"),
                            "kind": "error"
                        }),
                    );
                    return;
                }
            };
            let wv = webview.clone();
            let state_clone = Rc::clone(state);
            let action_owned = action.to_string();
            glib::spawn_future_local(async move {
                let plan_for_run = plan.clone();
                let res = gio::spawn_blocking(move || {
                    run_openhue_plan(&plan_for_run, Duration::from_secs(8))
                })
                .await;

                match res {
                    Ok(Ok(())) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "widget_ack",
                                "ok": true,
                                "widgetKind": "hue_rooms",
                                "action": action_owned,
                                "message": plan.summary,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": plan.summary,
                                "kind": "ok"
                            }),
                        );
                    }
                    Ok(Err(_)) | Err(_) => {
                        start_live_stream(
                            &state_clone,
                            &wv,
                            plan.fallback_prompt,
                            LiveStreamOptions {
                                profile: None,
                                explicit_reply_to: None,
                                emit_optimistic_card: true,
                                hide_prompt: true,
                                origin_widget_action: None,
                                ..LiveStreamOptions::default()
                            },
                        );
                    }
                }
            });
        }
        ("tasks_journal", "toggle_journal_task") => {
            let text = payload
                .and_then(|p| p.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let done = payload.and_then(|p| p.get("done")).and_then(Value::as_bool);
            let vault = state.vault.clone();
            let has_vault = vault.is_some();
            let wv = webview.clone();

            glib::spawn_future_local(async move {
                let outcome = gio::spawn_blocking(move || {
                    toggle_vault_journal_task(vault.as_deref(), &text, done)
                })
                .await;
                match outcome {
                    Ok(Ok((path, new_done))) => {
                        let msg_text = format!(
                            "{} task in {}",
                            if new_done { "Completed" } else { "Reopened" },
                            path.display()
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "widget_ack",
                                "ok": true,
                                "widgetKind": "tasks_journal",
                                "action": "toggle_journal_task",
                                "done": new_done,
                                "message": msg_text,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": msg_text,
                                "kind": "ok"
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        let msg_text = if !has_vault {
                            "Preview only (configure a vault path to update Journal tasks)"
                                .to_string()
                        } else {
                            format!("Journal task update failed: {err:#}")
                        };
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": msg_text,
                                "kind": if !has_vault { "info" } else { "warn" }
                            }),
                        );
                    }
                    Err(_) => {}
                }
            });
        }
        ("tasks_journal", "toggle_dated_task") => {
            let text = payload
                .and_then(|p| p.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("task");
            let id = payload
                .and_then(|p| p.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let done = payload
                .and_then(|p| p.get("done"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let status_word = if done { "completed" } else { "incomplete" };
            let id_clause = if id.is_empty() {
                String::new()
            } else {
                format!(" (task id `{id}`)")
            };
            let prompt = format!("Mark Google Task \"{text}\"{id_clause} as {status_word}.");
            start_live_stream(
                state,
                webview,
                prompt,
                LiveStreamOptions {
                    profile: None,
                    explicit_reply_to: None,
                    emit_optimistic_card: true,
                    hide_prompt: true,
                    origin_widget_action: None,
                    ..LiveStreamOptions::default()
                },
            );
        }
        ("transit_board", "refresh") => {
            let origin = payload
                .and_then(|p| p.get("origin"))
                .and_then(Value::as_str)
                .unwrap_or("origin");
            let destination = payload
                .and_then(|p| p.get("destination"))
                .and_then(Value::as_str)
                .unwrap_or("destination");
            let prompt = format!(
                "Refresh live transit departures from {origin} to {destination} and display an updated transit_board widget."
            );
            start_live_stream(
                state,
                webview,
                prompt,
                LiveStreamOptions {
                    profile: None,
                    explicit_reply_to: None,
                    emit_optimistic_card: true,
                    hide_prompt: true,
                    origin_widget_action: None,
                    ..LiveStreamOptions::default()
                },
            );
        }
        ("dev_triage", "move_issue_review") => {
            let ident = payload
                .and_then(|p| p.get("identifier").or_else(|| p.get("id")))
                .and_then(Value::as_str)
                .unwrap_or("issue");
            let prompt = format!("Move Linear issue {ident} to In Review and summarize readiness.");
            start_live_stream(
                state,
                webview,
                prompt,
                LiveStreamOptions {
                    profile: None,
                    explicit_reply_to: None,
                    emit_optimistic_card: true,
                    hide_prompt: true,
                    origin_widget_action: None,
                    ..LiveStreamOptions::default()
                },
            );
        }
        ("day_plan", "draft_reply") => {
            let empty_obj = json!({});
            let p = payload.unwrap_or(&empty_obj);
            let prompt = format_day_plan_draft_reply_prompt(p);
            let fast_profile = resolve_fast_profile(&state.config);
            start_live_stream(
                state,
                webview,
                prompt,
                LiveStreamOptions {
                    profile: fast_profile,
                    explicit_reply_to: None,
                    emit_optimistic_card: true,
                    hide_prompt: true,
                    origin_widget_action: None,
                    ..LiveStreamOptions::default()
                },
            );
        }
        ("day_plan", "confirm_plan") => {
            let empty_obj = json!({});
            let p = payload.unwrap_or(&empty_obj);
            let now = local_now_ymd_hm();
            let prompt = format_day_plan_confirm_prompt(p, (&now.0, now.1, now.2));
            let widget_id = p
                .get("widgetId")
                .or_else(|| p.get("widget_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            start_live_stream(
                state,
                webview,
                prompt,
                LiveStreamOptions {
                    profile: None,
                    explicit_reply_to: None,
                    emit_optimistic_card: true,
                    hide_prompt: true,
                    origin_widget_action: Some(WidgetActionOrigin {
                        widget_kind: "day_plan".to_string(),
                        action: "confirm_plan".to_string(),
                        widget_id,
                    }),
                    ..LiveStreamOptions::default()
                },
            );
        }
        ("album_of_the_day", "play_spotify") => {
            let empty_obj = json!({});
            let p = payload.unwrap_or(&empty_obj);
            let widget_id = p
                .get("widgetId")
                .or_else(|| p.get("widget_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            let spotify_id = p
                .get("spotifyId")
                .or_else(|| p.get("spotify_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            let fallback_data = find_active_widget_data(state, "album_of_the_day", p);
            let resolved_spotify_id = spotify_id.or_else(|| {
                fallback_data.as_ref().and_then(|d| {
                    d.get("spotifyId")
                        .or_else(|| d.get("spotify_id"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                })
            });
            let wv = webview.clone();
            glib::spawn_future_local(async move {
                let id_for_run = resolved_spotify_id.clone();
                let res = gio::spawn_blocking(move || {
                    run_album_play(id_for_run.as_deref(), Duration::from_secs(12))
                })
                .await;
                match res {
                    Ok(Ok(summary)) => {
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "widget_ack",
                                "ok": true,
                                "widgetKind": "album_of_the_day",
                                "action": "play_spotify",
                                "widgetId": widget_id,
                                "message": summary,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": summary,
                                "kind": "ok",
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        let msg = format!("{err:#}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "widget_ack",
                                "ok": false,
                                "widgetKind": "album_of_the_day",
                                "action": "play_spotify",
                                "widgetId": widget_id,
                                "error": msg,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": format!("Spotify playback failed: {msg}"),
                                "kind": "error",
                            }),
                        );
                    }
                    Err(err) => {
                        let msg = format!("playback worker failed: {err:?}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "widget_ack",
                                "ok": false,
                                "widgetKind": "album_of_the_day",
                                "action": "play_spotify",
                                "widgetId": widget_id,
                                "error": msg,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": msg,
                                "kind": "error",
                            }),
                        );
                    }
                }
            });
        }
        ("album_of_the_day", "spin_another") => {
            let empty_obj = json!({});
            let p = payload.unwrap_or(&empty_obj);
            let widget_id = p
                .get("widgetId")
                .or_else(|| p.get("widget_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            let wv = webview.clone();
            let state_clone = Rc::clone(state);
            glib::spawn_future_local(async move {
                let res =
                    gio::spawn_blocking(move || run_album_spin(Duration::from_secs(15))).await;
                match res {
                    Ok(Ok(album_val)) => {
                        update_active_widget_data_async(
                            &state_clone,
                            "album_of_the_day",
                            widget_id.as_deref(),
                            &album_val,
                        );
                        let artist = album_val
                            .get("artist")
                            .and_then(Value::as_str)
                            .unwrap_or("Artist");
                        let album = album_val
                            .get("album")
                            .or_else(|| album_val.get("title"))
                            .and_then(Value::as_str)
                            .unwrap_or("Album");
                        let summary = format!("Album of the Day · {artist} — {album}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "widget_ack",
                                "ok": true,
                                "widgetKind": "album_of_the_day",
                                "action": "spin_another",
                                "widgetId": widget_id,
                                "album": album_val,
                                "message": summary,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": summary,
                                "kind": "ok",
                            }),
                        );
                    }
                    Ok(Err(err)) => {
                        let msg = format!("{err:#}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "widget_ack",
                                "ok": false,
                                "widgetKind": "album_of_the_day",
                                "action": "spin_another",
                                "widgetId": widget_id,
                                "error": msg,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": format!("Spin failed: {msg}"),
                                "kind": "error",
                            }),
                        );
                    }
                    Err(err) => {
                        let msg = format!("spin worker failed: {err:?}");
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "widget_ack",
                                "ok": false,
                                "widgetKind": "album_of_the_day",
                                "action": "spin_another",
                                "widgetId": widget_id,
                                "error": msg,
                            }),
                        );
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "toast",
                                "message": msg,
                                "kind": "error",
                            }),
                        );
                    }
                }
            });
        }
        _ => {
            dispatch_to_js(
                webview,
                &json!({
                    "type": "widget_ack",
                    "ok": true,
                    "widgetKind": widget_kind,
                    "action": action,
                }),
            );
        }
    }
}

fn find_active_widget_data(state: &AppState, widget_kind: &str, payload: &Value) -> Option<Value> {
    let target_id = payload
        .get("widgetId")
        .or_else(|| payload.get("widget_id"))
        .and_then(Value::as_str);
    let thread = state.active_thread.borrow();
    for turn in thread.turns.iter().rev() {
        for w in turn.widgets.iter().rev() {
            if w.kind == widget_kind && (target_id.is_none() || target_id == Some(w.id.as_str())) {
                return Some(w.data.clone());
            }
        }
    }
    None
}

fn update_active_widget_data_in_memory(
    state: &AppState,
    widget_kind: &str,
    target_id: Option<&str>,
    new_data: &Value,
) -> Option<(Option<u64>, Vec<WidgetSpec>)> {
    let target_id = target_id.map(str::trim).filter(|s| !s.is_empty());
    let mut thread = state.active_thread.borrow_mut();
    for turn in thread.turns.iter_mut().rev() {
        if let Some(w) = turn.widgets.iter_mut().rev().find(|w| {
            w.kind == widget_kind && (target_id.is_none() || target_id == Some(w.id.as_str()))
        }) {
            w.data = new_data.clone();
            // It shows the old data.
            w.view = None;
            w.rev = None;
            return Some((turn.turn_id, turn.widgets.clone()));
        }
    }
    None
}

fn update_active_widget_data_async(
    state: &AppState,
    widget_kind: &str,
    target_id: Option<&str>,
    new_data: &Value,
) {
    let updated_turn = update_active_widget_data_in_memory(state, widget_kind, target_id, new_data);
    if let Some((Some(turn_id), widgets)) = updated_turn
        && let Some(state_dir) = state.local_store_dir().map(Path::to_path_buf)
        && let Ok(turn_id_i64) = i64::try_from(turn_id)
    {
        glib::spawn_future_local(async move {
            let outcome = gio::spawn_blocking(move || {
                if state_dir.join(store::DB_FILE).exists() {
                    store::update_turn_widgets(&state_dir, turn_id_i64, &widgets)
                } else {
                    Ok(())
                }
            })
            .await;
            if let Ok(Err(err)) = outcome {
                tracing::debug!("persisting spun widget failed: {err:#}");
            }
        });
    }
}

#[cfg(test)]
fn update_active_widget_data(
    state: &AppState,
    widget_kind: &str,
    target_id: Option<&str>,
    new_data: &Value,
) -> Result<()> {
    let updated_turn = update_active_widget_data_in_memory(state, widget_kind, target_id, new_data);
    if let Some((Some(turn_id), widgets)) = updated_turn
        && let Some(ref state_dir) = state.state_dir
        && state_dir.join(store::DB_FILE).exists()
        && let Ok(turn_id_i64) = i64::try_from(turn_id)
    {
        store::update_turn_widgets(state_dir, turn_id_i64, &widgets)?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct WidgetActionOrigin {
    widget_kind: String,
    action: String,
    widget_id: Option<String>,
}

impl WidgetActionOrigin {
    fn is_day_plan_confirm(&self) -> bool {
        self.widget_kind == "day_plan" && self.action == "confirm_plan"
    }
}

fn resolve_fast_profile(config: &Config) -> Option<String> {
    let configured = config.routing.fast_profile.trim();
    if !configured.is_empty() && configured != "default" && config.profiles.contains_key(configured)
    {
        return Some(configured.to_string());
    }
    if config.profiles.contains_key("fast") {
        return Some("fast".to_string());
    }
    if config.routing.enabled && configured == "default" {
        return Some("default".to_string());
    }
    None
}

fn is_day_plan_confirm_clean(markdown: &str, widgets: &[WidgetSpec], denied: &[String]) -> bool {
    if !denied.is_empty() {
        return false;
    }
    let mut saw_activated = false;
    for w in widgets {
        if w.kind == "day_plan" {
            let status = w
                .data
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if status == "error" || status == "failed" {
                return false;
            }
            if status == "activated" {
                saw_activated = true;
            }
        }
    }
    saw_activated || !markdown.trim().is_empty()
}

#[derive(Default)]
struct LiveStreamOptions {
    profile: Option<String>,
    explicit_reply_to: Option<u64>,
    new_conversation: bool,
    project: Option<String>,
    emit_optimistic_card: bool,
    hide_prompt: bool,
    origin_widget_action: Option<WidgetActionOrigin>,
    interrupt: bool,
}

struct StreamTurnContext {
    prompt_for_ui: String,
    hide_prompt: bool,
    start_profile: Option<String>,
    requested_project: Option<String>,
    origin_widget_action: Option<WidgetActionOrigin>,
    status_notes: Vec<StatusNote>,
}

fn resolve_thread_conversation_id(msg: &IncomingMessage, state: &AppState) -> Option<u64> {
    parse_optional_u64(
        msg.conversation_id
            .as_ref()
            .or(msg.reply_to.as_ref())
            .or(msg.turn_id.as_ref())
            .or(msg.id.as_ref()),
    )
    .or_else(|| state.active_conversation_id.get())
    .or_else(|| {
        state
            .active_thread
            .borrow()
            .turns
            .first()
            .and_then(|t| t.conversation_id.or(t.turn_id))
    })
    .or_else(|| state.latest_turn_id.get())
}

/// Detach any active viewer stream reader (`Attach` or `Ask { stream: true }`)
/// by aborting the local IPC reader task and dropping its UI callback. Because
/// the daemon detaches interactive streams passively on socket close, the
/// running turn continues uninterrupted in the background.
fn detach_active_stream(state: &AppState) {
    if let Some(handle) = state.active_stream_abort.borrow_mut().take() {
        handle.abort();
    }
    let old_seq = state.active_stream_seq.replace(0);
    unregister_stream_handler(old_seq);
}

fn reload_current_thread_best_effort(
    state: &Rc<AppState>,
    webview: &WebView,
    window: &gtk4::ApplicationWindow,
) {
    let Some(turn_id) = state
        .latest_turn_id
        .get()
        .or_else(|| state.active_conversation_id.get())
    else {
        return;
    };
    let local_dir = state.local_store_dir().map(Path::to_path_buf);
    let transport = state.effective_transport();
    if local_dir.is_none() && transport.is_none() {
        return;
    }
    let drop_cap = state.cli.drop_cap;
    let wv = webview.clone();
    let win = window.clone();
    let state_clone = Rc::clone(state);
    glib::spawn_future_local(async move {
        let outcome = gio::spawn_blocking(move || {
            let loaded = loader::load_thread_for_turn_with_transport(
                local_dir.as_deref(),
                transport.as_ref(),
                turn_id,
                drop_cap,
            )?;
            let dates = load_activated_day_plan_dates(local_dir.as_deref());
            Ok::<_, anyhow::Error>((loaded, dates))
        })
        .await;
        if let Ok(Ok((Some((thread, latest_id)), activated_day_plan_dates))) = outcome {
            seed_hidden_cache_from_thread(&state_clone, &thread);
            state_clone.latest_turn_id.set(Some(latest_id));
            state_clone
                .active_conversation_id
                .set(thread.active_conversation_id);
            win.set_title(Some(&format_window_title(&thread.title)));
            dispatch_to_js(
                &wv,
                &json!({
                    "type": "thread_loaded",
                    "turnId": latest_id,
                    "latestTurnId": latest_id,
                    "thread": &thread,
                    "activatedDayPlanDates": activated_day_plan_dates,
                }),
            );
            *state_clone.active_thread.borrow_mut() = thread;
        }
    });
}

fn clear_stream_slot_if_current(state: &AppState, seq: u64) {
    if state.active_stream_seq.get() == seq {
        state.active_stream_abort.borrow_mut().take();
        state.active_stream_seq.set(0);
    }
}

fn handle_stream_ui_event(
    seq: u64,
    ev: StreamUiEvent,
    state: &Rc<AppState>,
    webview: &WebView,
    ctx: &Rc<RefCell<StreamTurnContext>>,
) {
    match ev {
        StreamUiEvent::Snapshot {
            conversation_id,
            turn_id,
            status,
            request,
            profile,
            project_slug,
            markdown,
            html,
            progress,
            status_notes,
            widgets,
            pending_question,
            queued_messages,
            segments: _,
        } => {
            let (prompt_for_ui, hide_prompt) = resolve_live_prompt_visibility(&request, false);
            {
                let mut c = ctx.borrow_mut();
                c.prompt_for_ui = prompt_for_ui.clone();
                c.hide_prompt = hide_prompt;
                if profile.is_some() {
                    c.start_profile = profile.clone();
                }
                if project_slug.is_some() {
                    c.requested_project = project_slug.clone();
                }
                c.status_notes = status_notes.clone();
            }
            state.active_conversation_id.set(Some(conversation_id));
            state.latest_turn_id.set(Some(turn_id));
            sync_instance_target(state);
            let status_str = thread_run_state_as_str(status);
            dispatch_to_js(
                webview,
                &json!({
                    "type": "stream_snapshot",
                    "conversationId": conversation_id,
                    "turnId": turn_id,
                    "id": turn_id,
                    "status": status_str,
                    "prompt": prompt_for_ui,
                    "hidePrompt": hide_prompt,
                    "profile": profile,
                    "projectSlug": project_slug,
                    "markdown": markdown,
                    "html": html,
                    "progress": progress,
                    "statusNotes": status_notes,
                    "widgets": widgets,
                    "pendingQuestion": pending_question,
                    "queuedMessages": queued_messages,
                }),
            );
        }
        StreamUiEvent::Started { id } => {
            state.latest_turn_id.set(Some(id));
            let created_at = store::format_local_timestamp(store::unix_timestamp_ms());
            let c = ctx.borrow();
            let start_ev = build_live_stream_start_payload(
                Some(id),
                false,
                &c.prompt_for_ui,
                c.hide_prompt,
                c.start_profile.as_deref(),
                &created_at,
            );
            dispatch_to_js(webview, &start_ev);
        }
        // The one card that is live goes on with the text of the turn that took
        // the follow-up in: this viewer has dropped the stream of that turn.
        StreamUiEvent::Progress {
            id,
            status,
            taken: _,
        } => {
            dispatch_to_js(
                webview,
                &json!({
                    "type": "stream_progress",
                    "id": id,
                    "turnId": id,
                    "status": status,
                }),
            );
        }
        StreamUiEvent::StatusNote { id, note } => {
            {
                let mut c = ctx.borrow_mut();
                let duplicate = c.status_notes.last().is_some_and(|prev| {
                    prev.at_ms == note.at_ms && prev.kind == note.kind && prev.text == note.text
                });
                if !duplicate {
                    c.status_notes.push(note.clone());
                }
            }
            dispatch_to_js(
                webview,
                &json!({
                    "type": "stream_status_note",
                    "id": id,
                    "turnId": id,
                    "note": note,
                }),
            );
        }
        StreamUiEvent::Question {
            id,
            conversation_id,
            question,
        } => {
            state.active_conversation_id.set(Some(conversation_id));
            sync_instance_target(state);
            dispatch_to_js(
                webview,
                &json!({
                    "type": "stream_question",
                    "id": id,
                    "turnId": id,
                    "conversationId": conversation_id,
                    "question": question,
                }),
            );
        }
        StreamUiEvent::QuestionCleared {
            id,
            conversation_id,
            answer,
        } => {
            dispatch_to_js(
                webview,
                &json!({
                    "type": "stream_question_cleared",
                    "id": id,
                    "turnId": id,
                    "conversationId": conversation_id,
                    "answer": answer,
                }),
            );
        }
        StreamUiEvent::InboxQueued {
            conversation_id,
            message,
        } => {
            dispatch_to_js(
                webview,
                &json!({
                    "type": "stream_inbox_queued",
                    "conversationId": conversation_id,
                    "message": message,
                }),
            );
        }
        StreamUiEvent::Chunk {
            id,
            delta,
            html,
            segments: _,
        } => {
            dispatch_to_js(
                webview,
                &json!({
                    "type": "stream_chunk",
                    "id": id,
                    "turnId": id,
                    "chunk": delta,
                    "delta": delta,
                    "html": html,
                }),
            );
        }
        StreamUiEvent::Widget {
            id,
            widget,
            widgets,
            segments: _,
        } => {
            dispatch_to_js(
                webview,
                &json!({
                    "type": "stream_widget",
                    "id": id,
                    "turnId": id,
                    "widget": widget,
                    "widgets": widgets,
                }),
            );
        }
        StreamUiEvent::CardAction(result) => show_card_action(state, webview, &result),
        StreamUiEvent::Reset { id } => {
            dispatch_to_js(
                webview,
                &json!({
                    "type": "stream_reset",
                    "id": id,
                    "turnId": id,
                }),
            );
        }
        StreamUiEvent::Done {
            id,
            conversation_id,
            markdown,
            html,
            widgets,
            denied,
            profile,
            project_slug,
            status_notes,
            duration_ms,
            activated_day_plan_dates,
            segments: _,
        } => {
            clear_stream_slot_if_current(state, seq);
            state.active_conversation_id.set(None);
            state.latest_turn_id.set(Some(id));
            state.hidden_turn_cache.borrow_mut().insert(id, false);
            let c = ctx.borrow();
            let resolved_project = project_slug.or_else(|| c.requested_project.clone());
            let final_notes = if status_notes.is_empty() {
                c.status_notes.clone()
            } else {
                status_notes
            };
            let created_at = store::format_local_timestamp(store::unix_timestamp_ms());
            let is_morning_brief = is_live_morning_brief(
                Some(&state.active_thread.borrow()),
                id,
                conversation_id,
                &c.prompt_for_ui,
                &markdown,
            );
            let (viewer_turn, done_ev) = build_live_completed_turn(&LiveCompletedTurnInput {
                id,
                conversation_id,
                prompt_for_ui: &c.prompt_for_ui,
                hide_prompt: c.hide_prompt,
                markdown: &markdown,
                html: &html,
                segments: None,
                widgets: &widgets,
                denied: &denied,
                profile: profile.as_deref(),
                project_slug: resolved_project.as_deref(),
                status_notes: &final_notes,
                duration_ms,
                created_at: &created_at,
                drop_cap: state.cli.drop_cap,
                is_morning_brief,
                activated_day_plan_dates: &activated_day_plan_dates,
            });

            {
                let mut th = state.active_thread.borrow_mut();
                th.active_conversation_id = None;
                if let Some(ref slug) = resolved_project {
                    th.project_slug = Some(slug.clone());
                    for existing in &mut th.turns {
                        existing.project_slug = Some(slug.clone());
                    }
                }
                if let Some(pos) = th.turns.iter().position(|t| t.turn_id == Some(id)) {
                    th.turns[pos] = viewer_turn;
                } else {
                    th.turns.push(viewer_turn);
                }
            }
            {
                let mut last = state.last_view_state.borrow_mut();
                last.view_mode = "thread".to_string();
                last.turn_id = Some(id);
                last.file = None;
                last.schedule_target = None;
                last.project_slug = None;
            }
            persist_view_state_async(state);

            dispatch_to_js(webview, &done_ev);

            if let Some(ref origin) = c.origin_widget_action
                && origin.is_day_plan_confirm()
            {
                let clean_ok = is_day_plan_confirm_clean(&markdown, &widgets, &denied);
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "widget_ack",
                        "ok": clean_ok,
                        "widgetKind": origin.widget_kind,
                        "action": origin.action,
                        "widgetId": origin.widget_id,
                        "activatedDayPlanDates": activated_day_plan_dates,
                    }),
                );
            }

            dispatch_history_refresh(state, webview, String::new(), false);
        }
        StreamUiEvent::Error { id, message, .. } => {
            clear_stream_slot_if_current(state, seq);
            state.active_conversation_id.set(None);
            state.active_thread.borrow_mut().active_conversation_id = None;
            let c = ctx.borrow();
            if let Some(ref origin) = c.origin_widget_action
                && origin.is_day_plan_confirm()
            {
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "widget_ack",
                        "ok": false,
                        "widgetKind": origin.widget_kind,
                        "action": origin.action,
                        "widgetId": origin.widget_id,
                        "error": message,
                    }),
                );
            }
            dispatch_to_js(
                webview,
                &json!({
                    "type": "stream_error",
                    "id": id,
                    "message": message,
                }),
            );
            dispatch_to_js(
                webview,
                &json!({
                    "type": "toast",
                    "kind": "error",
                    "message": message,
                }),
            );
            dispatch_history_refresh(state, webview, String::new(), false);
        }
        StreamUiEvent::AttachUnavailable {
            conversation_id,
            message,
            ..
        } => {
            clear_stream_slot_if_current(state, seq);
            let target_turn_id = state.latest_turn_id.get().unwrap_or(conversation_id);
            let local_dir = state.local_store_dir().map(Path::to_path_buf);
            let transport = state.effective_transport();
            if local_dir.is_none() && transport.is_none() {
                state.active_conversation_id.set(None);
                dispatch_to_js(
                    webview,
                    &json!({
                        "type": "stream_attach_ended",
                        "conversationId": conversation_id,
                        "message": message,
                    }),
                );
                return;
            }
            let drop_cap = state.cli.drop_cap;
            let wv = webview.clone();
            let state_clone = Rc::clone(state);
            glib::spawn_future_local(async move {
                let outcome = gio::spawn_blocking(move || {
                    let loaded = loader::load_thread_for_turn_with_transport(
                        local_dir.as_deref(),
                        transport.as_ref(),
                        target_turn_id,
                        drop_cap,
                    )?;
                    let dates = load_activated_day_plan_dates(local_dir.as_deref());
                    Ok::<_, anyhow::Error>((loaded, dates))
                })
                .await;
                match outcome {
                    Ok(Ok((Some((thread, latest_id)), activated_day_plan_dates)))
                        if thread.active_conversation_id.is_none() =>
                    {
                        seed_hidden_cache_from_thread(&state_clone, &thread);
                        state_clone.latest_turn_id.set(Some(latest_id));
                        state_clone.active_conversation_id.set(None);
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "thread_loaded",
                                "turnId": latest_id,
                                "latestTurnId": latest_id,
                                "thread": &thread,
                                "activatedDayPlanDates": activated_day_plan_dates,
                            }),
                        );
                        *state_clone.active_thread.borrow_mut() = thread;
                        dispatch_history_refresh(&state_clone, &wv, String::new(), false);
                    }
                    _ => {
                        state_clone.active_conversation_id.set(None);
                        dispatch_to_js(
                            &wv,
                            &json!({
                                "type": "stream_attach_ended",
                                "conversationId": conversation_id,
                                "message": message,
                            }),
                        );
                    }
                }
            });
        }
    }
}

fn start_attach_stream(state: &Rc<AppState>, webview: &WebView, conversation_id: u64) {
    if state.cli.snapshot.is_some() {
        return;
    }
    let Some(transport) = state.effective_transport() else {
        return;
    };
    let socket_path = state.socket.clone().unwrap_or_default();

    detach_active_stream(state);

    let (prompt_for_ui, hide_prompt, start_profile, requested_project, status_notes) = {
        let th = state.active_thread.borrow();
        let active_turn = th.turns.iter().rev().find(|t| {
            matches!(
                t.status.as_str(),
                "needs_attention" | "running" | "waiting_coding" | "queued"
            )
        });
        if let Some(turn) = active_turn {
            (
                turn.prompt.clone(),
                turn.hide_prompt,
                (!turn.profile.trim().is_empty()).then(|| turn.profile.clone()),
                turn.project_slug
                    .clone()
                    .or_else(|| th.project_slug.clone()),
                turn.status_notes.clone(),
            )
        } else {
            (
                String::new(),
                true,
                None,
                th.project_slug.clone(),
                Vec::new(),
            )
        }
    };

    let ctx = Rc::new(RefCell::new(StreamTurnContext {
        prompt_for_ui,
        hide_prompt,
        start_profile,
        requested_project,
        origin_widget_action: None,
        status_notes,
    }));

    let wv = webview.clone();
    let state_clone = Rc::clone(state);
    let seq_cell = Rc::new(Cell::new(0u64));
    let seq_for_cb = Rc::clone(&seq_cell);
    let seq = register_stream_handler(move |ev| {
        let ended = matches!(ev, StreamUiEvent::Done { .. } | StreamUiEvent::Error { .. });
        handle_stream_ui_event(seq_for_cb.get(), ev, &state_clone, &wv, &ctx);
        if ended {
            show_cards_as_stored(&state_clone, &wv);
        }
    });
    seq_cell.set(seq);

    state.active_stream_seq.set(seq);
    state.active_conversation_id.set(Some(conversation_id));
    sync_instance_target(state);

    let abort_handle = spawn_attach_stream(
        AttachStreamParams {
            socket: socket_path,
            transport: Some(transport),
            state_dir: state.local_store_dir().map(Path::to_path_buf),
            conversation_id,
        },
        move |ev| {
            deliver_stream_event(seq, ev);
        },
    );
    *state.active_stream_abort.borrow_mut() = abort_handle;
}

fn start_live_stream(
    state: &Rc<AppState>,
    webview: &WebView,
    prompt: String,
    opts: LiveStreamOptions,
) {
    let LiveStreamOptions {
        profile,
        explicit_reply_to,
        new_conversation,
        project,
        emit_optimistic_card,
        hide_prompt,
        origin_widget_action,
        interrupt,
    } = opts;
    let (prompt_for_ui, hide_prompt) = resolve_live_prompt_visibility(&prompt, hide_prompt);

    if emit_optimistic_card {
        let created_at = store::format_local_timestamp(store::unix_timestamp_ms());
        let start_ev = build_live_stream_start_payload(
            None,
            true,
            &prompt_for_ui,
            hide_prompt,
            profile.as_deref(),
            &created_at,
        );
        dispatch_to_js(webview, &start_ev);
    }

    let Some(transport) = state.effective_transport() else {
        let msg = "No daemon transport available (configure [client].api_url or set --socket / XDG_RUNTIME_DIR)";
        if let Some(ref origin) = origin_widget_action
            && origin.is_day_plan_confirm()
        {
            dispatch_to_js(
                webview,
                &json!({
                    "type": "widget_ack",
                    "ok": false,
                    "widgetKind": origin.widget_kind,
                    "action": origin.action,
                    "widgetId": origin.widget_id,
                    "error": msg,
                }),
            );
        }
        dispatch_to_js(webview, &json!({ "type": "stream_error", "message": msg }));
        dispatch_to_js(
            webview,
            &json!({ "type": "toast", "kind": "error", "message": msg }),
        );
        return;
    };
    let socket_path = state.socket.clone().unwrap_or_default();

    detach_active_stream(state);

    let reply_to = if new_conversation {
        None
    } else {
        explicit_reply_to.or_else(|| state.latest_turn_id.get())
    };
    let ctx = Rc::new(RefCell::new(StreamTurnContext {
        prompt_for_ui,
        hide_prompt,
        start_profile: profile.clone(),
        requested_project: project.clone(),
        origin_widget_action,
        status_notes: Vec::new(),
    }));
    let wv = webview.clone();
    let state_clone = Rc::clone(state);
    let seq_cell = Rc::new(Cell::new(0u64));
    let seq_for_cb = Rc::clone(&seq_cell);
    let seq = register_stream_handler(move |ev| {
        handle_stream_ui_event(seq_for_cb.get(), ev, &state_clone, &wv, &ctx);
    });
    seq_cell.set(seq);

    state.active_stream_seq.set(seq);

    let abort_handle = spawn_ask_stream(
        AskStreamParams {
            socket: socket_path,
            transport: Some(transport),
            state_dir: state.local_store_dir().map(Path::to_path_buf),
            prompt,
            profile,
            reply_to,
            interrupt,
            new_conversation,
            project,
        },
        move |ev| {
            deliver_stream_event(seq, ev);
        },
    );
    *state.active_stream_abort.borrow_mut() = abort_handle;
}

#[allow(clippy::too_many_arguments)]
fn serve_hc_scheme_request(
    request: &URISchemeRequest,
    assets_dir: &Path,
    vault_dir: Option<&Path>,
    boot_json: &str,
    force_theme: Option<ForceTheme>,
    fallback_palette: Option<&WallpaperPalette>,
    initial_system_dark: bool,
    glass: bool,
    first_index_load: &Cell<bool>,
    asset_cache: &RefCell<HashMap<String, glib::Bytes>>,
) {
    let uri_str = request.uri().map(|u| u.to_string()).unwrap_or_default();
    if let Some(raw_target) = parse_hc_local_image_uri(&uri_str) {
        serve_local_image_request(request, &raw_target, vault_dir);
        return;
    }

    let raw_path = request
        .path()
        .map(|p| p.to_string())
        .unwrap_or_else(|| "/index.html".to_string());
    let rel = raw_path.trim_start_matches('/');

    if rel.is_empty() || rel == "index.html" {
        let is_first = first_index_load.replace(false);
        let system_dark = if is_first {
            initial_system_dark
        } else {
            detect_system_dark()
        };
        let resolved = if resolve_is_dark(force_theme, system_dark) {
            "dark"
        } else {
            "light"
        };
        let theme_attr = force_theme.map_or("auto", ForceTheme::as_str);
        let live_palette = if is_first {
            None
        } else {
            load_wallpaper_palette()
        };
        let palette = live_palette.as_ref().or(fallback_palette);
        let html = build_shell_html(boot_json, theme_attr, resolved, system_dark, palette, glass);
        finish_bytes(request, html.into_bytes(), "text/html; charset=utf-8");
        return;
    }

    if let Some(cached) = asset_cache.borrow().get(rel).cloned() {
        finish_gbytes(request, &cached, mime_for_path(rel));
        return;
    }

    if let Some(asset_path) = safe_join_asset(assets_dir, rel)
        && let Ok(bytes) = std::fs::read(&asset_path)
    {
        let gbytes = glib::Bytes::from_owned(bytes);
        asset_cache
            .borrow_mut()
            .insert(rel.to_string(), gbytes.clone());
        finish_gbytes(request, &gbytes, mime_for_path(rel));
        return;
    }

    match rel {
        "viewer.css" => finish_bytes(
            request,
            b":root { color-scheme: light dark; }\n".to_vec(),
            "text/css; charset=utf-8",
        ),
        "widgets.js" | "viewer.js" => finish_bytes(
            request,
            b"/* asset fallback */\n".to_vec(),
            "text/javascript; charset=utf-8",
        ),
        _ => {
            let mut err = glib::Error::new(gio::IOErrorEnum::NotFound, "Asset not found");
            request.finish_error(&mut err);
        }
    }
}

fn finish_bytes(request: &URISchemeRequest, bytes: Vec<u8>, content_type: &str) {
    let gbytes = glib::Bytes::from_owned(bytes);
    finish_gbytes(request, &gbytes, content_type);
}

fn finish_gbytes(request: &URISchemeRequest, gbytes: &glib::Bytes, content_type: &str) {
    let len = gbytes.len() as i64;
    let stream = gio::MemoryInputStream::from_bytes(gbytes);
    request.finish(&stream, len, Some(content_type));
}

/// The picture of a card that is in the vault of the daemon, which may be on
/// another machine.
fn serve_card_picture(
    request: &URISchemeRequest,
    wanted: stream::CardPictureRequest,
    transport: Option<hey_computer::transport::Transport>,
    pictures: Arc<stream::CardPictures>,
) {
    let request = request.clone();
    glib::spawn_future_local(async move {
        // Not on one of the few threads for what blocks: it can take minutes.
        let picture = match (stream::viewer_runtime(), transport) {
            (Ok(runtime), Some(transport)) => runtime
                .spawn(async move { pictures.get(&transport, wanted).await })
                .await
                .ok()
                .and_then(Result::ok),
            _ => None,
        };
        match picture {
            Some((mime, bytes)) => finish_gbytes(&request, &glib::Bytes::from_owned(bytes), &mime),
            // The page then draws the card without one.
            None => {
                let mut err = glib::Error::new(gio::IOErrorEnum::NotFound, "No picture");
                request.finish_error(&mut err);
            }
        }
    });
}

fn serve_local_image_request(
    request: &URISchemeRequest,
    raw_target: &str,
    vault_dir: Option<&Path>,
) {
    let home_dir = std::env::var_os("HOME").map(PathBuf::from);
    if let Some((path, mime)) = resolve_local_image_path(raw_target, vault_dir, home_dir.as_deref())
        && let Ok(bytes) = std::fs::read(&path)
    {
        finish_bytes(request, bytes, mime);
        return;
    }
    let mut err = glib::Error::new(
        gio::IOErrorEnum::NotFound,
        "Local image not found or disallowed",
    );
    request.finish_error(&mut err);
}

fn effective_memory_config(state: &AppState) -> Config {
    let mut cfg = state.config.clone();
    if let Some(ref dir) = state.state_dir {
        cfg.state_dir = dir.clone();
    }
    cfg
}

/// What the page gets when the wallpaper's colors change.
fn palette_changed_event(pal: &WallpaperPalette) -> Value {
    json!({
        "type": "palette_changed",
        "primaryHex": pal.primary_hex,
        "primaryLight": pal.primary_light,
        "primaryDark": pal.primary_dark,
        "material": pal.material_roles().into_iter().collect::<HashMap<_, _>>(),
    })
}

fn dispatch_palette_changed(webview: &WebView, pal: &WallpaperPalette) {
    dispatch_to_js(webview, &palette_changed_event(pal));
}

fn setup_live_theme_watcher(webview: &WebView, state: &Rc<AppState>) {
    let force_theme = state.cli.force_theme;
    let glass = state.cli.snapshot.is_none();
    let last_dark = Rc::new(Cell::new(detect_system_dark()));
    let last_palette = Rc::new(RefCell::new(state.initial_palette.clone()));
    let debounce_pending = Rc::new(Cell::new(false));

    let sync_theme_and_palette: Rc<dyn Fn()> = {
        let wv = webview.clone();
        let last_dark = Rc::clone(&last_dark);
        let last_palette = Rc::clone(&last_palette);
        Rc::new(move || {
            let now_dark = detect_system_dark();
            if now_dark != last_dark.get() {
                last_dark.set(now_dark);
                apply_webview_bg(
                    &wv,
                    force_theme,
                    resolve_is_dark(force_theme, now_dark),
                    glass,
                );
                dispatch_to_js(
                    &wv,
                    &json!({ "type": "theme_changed", "systemDark": now_dark }),
                );
            }
            if let Some(pal) = load_wallpaper_palette() {
                let changed = last_palette.borrow().as_ref() != Some(&pal);
                if changed {
                    *last_palette.borrow_mut() = Some(pal.clone());
                    dispatch_palette_changed(&wv, &pal);
                }
            }
        })
    };

    if let Some(gtk_settings) = gtk4::Settings::default() {
        let sync_fn = Rc::clone(&sync_theme_and_palette);
        gtk_settings.connect_gtk_application_prefer_dark_theme_notify(move |_| {
            sync_fn();
        });
    }

    if let Some(home) = dirs::home_dir() {
        let theme_dir = home.join(".theme");
        if let Some(monitor) =
            attach_theme_dir_monitor(&theme_dir, &debounce_pending, &sync_theme_and_palette)
        {
            state.theme_monitors.borrow_mut().push(monitor);
        } else {
            let state_weak = Rc::downgrade(state);
            let debounce = Rc::clone(&debounce_pending);
            let sync_fn = Rc::clone(&sync_theme_and_palette);
            glib::timeout_add_local(Duration::from_millis(2500), move || {
                let Some(st) = state_weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                sync_fn();
                if theme_dir.is_dir()
                    && let Some(mon) = attach_theme_dir_monitor(&theme_dir, &debounce, &sync_fn)
                {
                    st.theme_monitors.borrow_mut().push(mon);
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        }
    }
}

fn attach_theme_dir_monitor(
    theme_dir: &Path,
    debounce_pending: &Rc<Cell<bool>>,
    sync_fn: &Rc<dyn Fn()>,
) -> Option<gio::FileMonitor> {
    if !theme_dir.is_dir() {
        return None;
    }
    let dir_file = gio::File::for_path(theme_dir);
    let monitor = dir_file
        .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        .ok()?;
    let pending = Rc::clone(debounce_pending);
    let sync_cb = Rc::clone(sync_fn);
    monitor.connect_changed(move |_mon, file, other_file, _event| {
        let relevant = [Some(file), other_file].into_iter().flatten().any(|f| {
            f.basename()
                .and_then(|n| n.into_os_string().into_string().ok())
                .is_some_and(|name| {
                    name == "palette.json" || name == "mode" || name.starts_with('.')
                })
        });
        if !relevant || pending.get() {
            return;
        }
        pending.set(true);
        let pending_inner = Rc::clone(&pending);
        let sync_inner = Rc::clone(&sync_cb);
        glib::timeout_add_local_once(Duration::from_millis(60), move || {
            pending_inner.set(false);
            sync_inner();
        });
    });
    Some(monitor)
}

fn resolve_is_dark(force_theme: Option<ForceTheme>, system_dark: bool) -> bool {
    match force_theme {
        Some(ForceTheme::Dark) => true,
        Some(ForceTheme::Light) => false,
        None => system_dark,
    }
}

/// With `glass` the document paints the page (`[data-glass]` in `viewer.css`). This has to be fully
/// clear for that: WebKit replaces any other color with its own opaque grey once a page is dark.
fn apply_webview_bg(
    webview: &WebView,
    force_theme: Option<ForceTheme>,
    is_dark: bool,
    glass: bool,
) {
    let rgba = if glass {
        gdk::RGBA::TRANSPARENT
    } else if resolve_is_dark(force_theme, is_dark) {
        // Flexoki Black (`#100F0F`)
        gdk::RGBA::new(16.0 / 255.0, 15.0 / 255.0, 15.0 / 255.0, 1.0)
    } else {
        // Flexoki Paper (`#F2F0E5`)
        gdk::RGBA::new(242.0 / 255.0, 240.0 / 255.0, 229.0 / 255.0, 1.0)
    };
    webview.set_background_color(&rgba);
}

/// Asks whether to run a snippet, with all of it to read. A window of its own, because
/// `gtk4::AlertDialog` cannot scroll and a long snippet would push its buttons off the screen.
/// Whatever is not a click on "Run" is a no: Escape, closing it, or the viewer going away.
fn ask_to_run_snippet(
    parent: &gtk4::ApplicationWindow,
    heading: &str,
    code: &str,
) -> tokio::sync::oneshot::Receiver<bool> {
    let title = gtk4::Label::builder()
        .label(heading)
        .xalign(0.0)
        .css_classes(["title-4"])
        .build();
    let text = gtk4::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .top_margin(10)
        .bottom_margin(10)
        .left_margin(12)
        .right_margin(12)
        .build();
    text.buffer().set_text(code);
    let scroller = gtk4::ScrolledWindow::builder()
        .child(&text)
        .has_frame(true)
        // A scroll bar that hides itself would hide that there is more to read.
        .overlay_scrolling(false)
        .min_content_height(80)
        .vexpand(true)
        .build();
    let cancel = gtk4::Button::with_label("Cancel");
    let run = gtk4::Button::with_label("Run");
    let buttons = gtk4::Box::builder()
        .spacing(8)
        .halign(gtk4::Align::End)
        .build();
    buttons.append(&cancel);
    buttons.append(&run);
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();
    content.append(&title);
    content.append(&scroller);
    content.append(&buttons);
    let dialog = gtk4::Window::builder()
        .title(heading)
        .transient_for(parent)
        .modal(true)
        .default_width(680)
        // About what the lines take, up to half a screen. The text does not know its height yet.
        .default_height(150 + 19 * code.lines().count().clamp(3, 22) as i32)
        .child(&content)
        .build();
    dialog.set_default_widget(Some(&cancel));
    gtk4::prelude::GtkWindowExt::set_focus(&dialog, Some(&cancel));

    let (sender, answer) = tokio::sync::oneshot::channel();
    // Only the button holds it, so it goes, and the wait ends, when the dialog does.
    let sender = Cell::new(Some(sender));
    let window = dialog.downgrade();
    run.connect_clicked(move |_| {
        if let Some(sender) = sender.take() {
            let _ = sender.send(true);
        }
        if let Some(window) = window.upgrade() {
            window.destroy();
        }
    });
    let window = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(window) = window.upgrade() {
            window.destroy();
        }
    });
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let window = dialog.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key != gdk::Key::Escape {
            return glib::Propagation::Proceed;
        }
        if let Some(window) = window.upgrade() {
            window.destroy();
        }
        glib::Propagation::Stop
    });
    dialog.add_controller(keys);
    // The viewer can be hidden or closed from outside while the question is open.
    parent.connect_closure(
        "unmap",
        false,
        glib::closure_local!(
            #[watch]
            dialog,
            move |_: gtk4::ApplicationWindow| dialog.destroy()
        ),
    );
    dialog.present();
    answer
}

/// Takes the color of the GTK theme off the window, so that only the page covers what is behind.
fn clear_window_bg(window: &gtk4::ApplicationWindow) {
    let provider = gtk4::CssProvider::new();
    provider.load_from_data("window.hc-glass { background: none; }");
    gtk4::style_context_add_provider_for_display(
        &gtk4::prelude::WidgetExt::display(window),
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    window.add_css_class("hc-glass");
}

fn capture_snapshot_and_quit(webview: &WebView, out_path: &Path, app: &gtk4::Application) {
    let out = out_path.to_path_buf();
    let app_clone = app.clone();
    let wv_fallback = webview.clone();

    webview.snapshot(
        SnapshotRegion::Visible,
        SnapshotOptions::NONE,
        gio::Cancellable::NONE,
        move |res| match res {
            Ok(texture) => {
                save_texture_and_quit(&texture, &out, &app_clone);
            }
            Err(_) => {
                let out2 = out.clone();
                let app2 = app_clone.clone();
                wv_fallback.snapshot(
                    SnapshotRegion::FullDocument,
                    SnapshotOptions::NONE,
                    gio::Cancellable::NONE,
                    move |res2| match res2 {
                        Ok(texture) => save_texture_and_quit(&texture, &out2, &app2),
                        Err(err) => {
                            eprintln!("hey-computer-viewer: snapshot failed: {err}");
                            std::process::exit(1);
                        }
                    },
                );
            }
        },
    );
}

fn save_texture_and_quit(texture: &gdk::Texture, out_path: &Path, app: &gtk4::Application) {
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(err) = texture.save_to_png(out_path) {
        eprintln!(
            "hey-computer-viewer: failed to write PNG {}: {err}",
            out_path.display()
        );
        std::process::exit(1);
    }
    app.quit();
}

pub fn dispatch_to_js(webview: &WebView, payload: &Value) {
    if let Ok(serialized) = serde_json::to_string(payload) {
        let safe = escape_json_for_inline_script(&serialized);
        let script = format!("window.__hcDispatch && window.__hcDispatch({safe});");
        webview.evaluate_javascript(&script, None, None, gio::Cancellable::NONE, |_| {});
    }
}

#[cfg(test)]
fn resolve_startup(
    cli: &Cli,
    config: &Config,
    state_dir: Option<&Path>,
    socket: Option<&Path>,
) -> Result<ResolvedStartup> {
    resolve_startup_with_transport(cli, config, state_dir, socket, None)
}

#[cfg(test)]
mod card_tests;

#[cfg(test)]
mod tests {
    use super::actions::{
        DistillHunk, ViewerResumeState, apply_distill_hunks, approve_distill_changes,
        execute_snippet_with_timeout, insert_journal_task_prepend,
        insert_journal_task_prepend_in_section, plan_openhue_commands, sanitize_skill_slug,
        save_skill_files, save_to_vault, toggle_journal_task_line,
    };
    use super::loader::{
        ViewerThread, ViewerTurn, is_morning_brief_turn, load_schedule_detail,
        load_schedule_summaries, parse_answer_filename_turn_id, parse_numeric_turn_arg,
        query_history_entries, resolve_initial_thread,
    };
    use super::stream::normalize_ask_profile;
    use super::{
        AppState, Cli, DEFAULT_APP_ID, ForceTheme, build_available_profiles,
        build_profile_thinking_labels, build_shell_html, escape_json_for_inline_script, gio,
        is_valid_app_id, memory_snapshot_payload, parse_optional_u64, safe_join_asset,
        smartcase_find_options, update_active_widget_data,
    };
    use clap::Parser;
    use hey_computer::config::{Config, History as HistoryConfig};
    use hey_computer::protocol::{FailReason, WidgetSpec};
    use hey_computer::store::{
        FailureDeliver, Lane, NewSchedule, NewTurn, Store, TurnOrigin, TurnStatus, get_turn,
        unix_timestamp_ms,
    };
    use serde_json::json;
    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, HashSet};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;
    use webkit6::FindOptions;

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_test_dir(tag: &str) -> PathBuf {
        let n = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("hc-viewer-test-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn cli_parses_all_production_flags() {
        let cli = Cli::try_parse_from([
            "hey-computer-viewer",
            "/tmp/answer-1764060000000-42.md",
            "--config",
            "/tmp/config.toml",
            "--socket",
            "/tmp/hc.sock",
            "--state-dir",
            "/tmp/state",
            "--turn-id",
            "42",
            "--schedules",
            "--schedule",
            "morning-digest",
            "--history",
            "--recall",
            "transit",
            "--drop-cap",
            "--resume",
            "--memory",
            "--focus-composer",
            "--force-theme",
            "dark",
            "--snapshot",
            "/tmp/out.png",
            "--width",
            "1200",
            "--height",
            "900",
            "--name",
            "hey_computer.custom",
        ])
        .expect("parse production viewer CLI");

        assert_eq!(
            cli.file.as_deref(),
            Some(Path::new("/tmp/answer-1764060000000-42.md"))
        );
        assert_eq!(cli.turn_id, Some(42));
        assert!(cli.schedules);
        assert_eq!(cli.schedule.as_deref(), Some("morning-digest"));
        assert!(cli.history);
        assert_eq!(cli.recall.as_deref(), Some("transit"));
        assert!(cli.drop_cap);
        assert!(cli.resume);
        assert!(cli.memory);
        assert!(cli.focus_composer);
        assert_eq!(cli.force_theme, Some(ForceTheme::Dark));
        assert_eq!(cli.width, 1200);
        assert_eq!(cli.height, 900);
        assert_eq!(cli.name, "hey_computer.custom");
    }

    #[test]
    fn app_id_validation_follows_xdg_desktop_portal() {
        assert!(is_valid_app_id(DEFAULT_APP_ID));
        assert!(is_valid_app_id("hey_computer.custom"));
        assert!(is_valid_app_id("org.example.my-app"));
        // GLib accepts these, xdg-desktop-portal does not.
        assert!(gio::Application::id_is_valid("hey-computer.answer"));
        assert!(!is_valid_app_id("hey-computer.answer"));
        assert!(!is_valid_app_id("org.my-org.app"));
        assert!(!is_valid_app_id("nodot"));
    }

    #[test]
    fn smartcase_find_options_respects_uppercase() {
        let lower = smartcase_find_options("morning brief");
        assert!(lower.contains(FindOptions::WRAP_AROUND));
        assert!(lower.contains(FindOptions::CASE_INSENSITIVE));

        let mixed = smartcase_find_options("Morning");
        assert!(mixed.contains(FindOptions::WRAP_AROUND));
        assert!(!mixed.contains(FindOptions::CASE_INSENSITIVE));
    }

    #[test]
    fn numeric_turn_arg_parses_nonexistent_ids() {
        assert_eq!(parse_numeric_turn_arg(Path::new("42")), Some(42));
        assert_eq!(parse_numeric_turn_arg(Path::new("#42")), Some(42));
        assert_eq!(parse_numeric_turn_arg(Path::new("0")), None);
        assert_eq!(parse_numeric_turn_arg(Path::new("notes.md")), None);
    }

    #[test]
    fn blocks_parent_traversal_and_escapes_script_tags() {
        let base = Path::new("/tmp/assets");
        assert_eq!(
            safe_join_asset(base, "viewer.css").as_deref(),
            Some(Path::new("/tmp/assets/viewer.css"))
        );
        assert_eq!(
            safe_join_asset(base, "fonts/Euler-Math.otf").as_deref(),
            Some(Path::new("/tmp/assets/fonts/Euler-Math.otf"))
        );
        assert_eq!(super::mime_for_path("fonts/Euler-Math.otf"), "font/otf");
        assert!(safe_join_asset(base, "../Cargo.toml").is_none());
        assert!(safe_join_asset(base, "fonts/../../secret").is_none());
        assert!(safe_join_asset(base, "/etc/passwd").is_none());

        let raw = "{\"html\":\"</script><script>alert(1)</script>\",\"sep\":\"\u{2028}\u{2029}\"}";
        let escaped = escape_json_for_inline_script(raw);
        assert!(!escaped.contains("</script>"));
        assert!(escaped.contains("\\u003c/script\\u003e"));
        assert!(escaped.contains("\\u2028\\u2029"));
        assert!(!escaped.contains('\u{2028}'));
        assert!(!escaped.contains('\u{2029}'));
    }

    #[test]
    fn resolve_startup_defers_non_active_lists_except_in_snapshot_mode() {
        let root = temp_test_dir("startup-defer");
        let cfg = Config::default();

        // Normal thread startup defers schedules & projects loading.
        let cli_normal = Cli::try_parse_from(["hey-computer-viewer"]).unwrap();
        let normal = super::resolve_startup(&cli_normal, &cfg, Some(&root), None).unwrap();
        assert!(normal.deferred_schedules);
        assert!(normal.deferred_projects);

        // Snapshot mode keeps eager deterministic loading.
        let cli_snap =
            Cli::try_parse_from(["hey-computer-viewer", "--snapshot", "/tmp/snap.png"]).unwrap();
        let snap = super::resolve_startup(&cli_snap, &cfg, Some(&root), None).unwrap();
        assert!(!snap.deferred_schedules);
        assert!(!snap.deferred_projects);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_answer_filename_turn_ids() {
        assert_eq!(
            parse_answer_filename_turn_id(Path::new("/tmp/answer-1764060000123-77.md")),
            Some(77)
        );
        assert_eq!(
            parse_answer_filename_turn_id(Path::new("answer-999-1.md")),
            Some(1)
        );
        assert_eq!(
            parse_answer_filename_turn_id(Path::new("answer-999-0.md")),
            None
        );
        assert_eq!(
            parse_answer_filename_turn_id(Path::new("answer-bad-12.md")),
            None
        );
        assert_eq!(parse_answer_filename_turn_id(Path::new("notes.md")), None);
    }

    #[test]
    fn detects_morning_brief_drop_cap_turns() {
        assert!(is_morning_brief_turn(
            TurnOrigin::Schedule,
            Some(3),
            "Collect overnight alerts",
            "Overnight Check"
        ));
        assert!(is_morning_brief_turn(
            TurnOrigin::ScheduleScript,
            None,
            "run collector",
            "Collector"
        ));
        assert!(is_morning_brief_turn(
            TurnOrigin::Cli,
            None,
            "Give me my Morning Brief and transit options",
            "Agenda"
        ));
        assert!(is_morning_brief_turn(
            TurnOrigin::Voice,
            None,
            "Run morning-digest",
            "Digest"
        ));
        assert!(!is_morning_brief_turn(
            TurnOrigin::Typed,
            None,
            "Explain Rust lifetimes",
            "Rust Lifetimes"
        ));
    }

    #[test]
    fn prepends_and_toggles_journal_tasks_in_place() {
        let existing_with_tasks = "# 2026-11-25\n\n## Tasks\n- [x] Done item\n- [ ] Second item\n\n## Notes\nMet at noon.\n";
        let updated = insert_journal_task_prepend(existing_with_tasks, "New top task");
        assert_eq!(
            updated,
            "# 2026-11-25\n\n## Tasks\n- [ ] New top task\n- [x] Done item\n- [ ] Second item\n\n## Notes\nMet at noon.\n"
        );

        let heading_only = "# 2026-11-25\n\nQuiet morning notes.\n";
        let after_heading = insert_journal_task_prepend(heading_only, "- [ ] First task");
        assert_eq!(
            after_heading,
            "# 2026-11-25\n\n- [ ] First task\n\nQuiet morning notes.\n"
        );

        let no_heading = "Plain note paragraph.\n";
        let at_top = insert_journal_task_prepend(no_heading, "Top task");
        assert_eq!(at_top, "- [ ] Top task\n\nPlain note paragraph.\n");

        let with_tag = "# Journal\n\n- [ ] Send summary #studio\n";
        let (checked, is_done) =
            toggle_journal_task_line(with_tag, "Send summary", None).expect("toggle on");
        assert!(is_done);
        assert_eq!(checked, "# Journal\n\n- [x] Send summary #studio\n");

        let (unchecked, is_done2) =
            toggle_journal_task_line(&checked, "Send summary", None).expect("toggle off");
        assert!(!is_done2);
        assert_eq!(unchecked, "# Journal\n\n- [ ] Send summary #studio\n");

        let with_nested = "- [ ] Parent task\n\t- [ ] Nested subtask\n\t\t- [ ] Deep subtask\n";
        let (nested_done, is_nested_done) =
            toggle_journal_task_line(with_nested, "Nested subtask", None).expect("toggle nested");
        assert!(is_nested_done);
        assert_eq!(
            nested_done,
            "- [ ] Parent task\n\t- [x] Nested subtask\n\t\t- [ ] Deep subtask\n"
        );
        let (deep_done, is_deep_done) =
            toggle_journal_task_line(&nested_done, "Deep subtask", Some(true))
                .expect("toggle deep");
        assert!(is_deep_done);
        assert_eq!(
            deep_done,
            "- [ ] Parent task\n\t- [x] Nested subtask\n\t\t- [x] Deep subtask\n"
        );

        let dir = temp_test_dir("vault");
        let out = save_to_vault(Some(&dir), "prepend_task", "Journal", "Review MR", None)
            .expect("save task to vault");
        assert!(out.saved);
        assert!(out.path.ends_with(&format!(
            "Journal/{}.md",
            hey_computer::store::local_today_ymd()
        )));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saves_widget_skill_template_with_private_modes_and_prefix() {
        assert_eq!(
            sanitize_skill_slug("../Focus Timer!!", true),
            "widget-focus-timer"
        );
        assert_eq!(
            sanitize_skill_slug("widget-latency-card", true),
            "widget-latency-card"
        );
        assert_eq!(sanitize_skill_slug("ci-log-triage", false), "ci-log-triage");

        let dir = temp_test_dir("skills");
        let skills_root = dir.join("skills");
        let out = save_skill_files(
            Some(&skills_root),
            "pomodoro-timer",
            "---\nname: widget-pomodoro-timer\n---\n# Timer",
            "<div>{{mins}}</div>",
            true,
        )
        .expect("save widget template");
        assert!(out.saved);
        assert_eq!(out.skill_name, "widget-pomodoro-timer");

        let skill_dir = skills_root.join("widget-pomodoro-timer");
        let dir_mode = std::fs::metadata(&skill_dir).unwrap().permissions().mode() & 0o777;
        let md_mode = std::fs::metadata(skill_dir.join("SKILL.md"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let html_mode = std::fs::metadata(skill_dir.join("template.html"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(md_mode, 0o600);
        assert_eq!(html_mode, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn applies_distill_hunks_enforces_vault_boundary_and_memory_budget() {
        let dir = temp_test_dir("distill");
        let vault_dir = dir.join("vault");
        let state_dir = dir.join("state");
        let skills_dir = dir.join("skills");
        std::fs::create_dir_all(&vault_dir).unwrap();
        std::fs::create_dir_all(&state_dir).unwrap();

        let base_mem = dir.join("base-memory.md");
        std::fs::write(&base_mem, "## Base\n- Static NixOS preference.\n").unwrap();

        let target_mem = state_dir.join("memory.md");
        std::fs::write(
            &target_mem,
            "## Commute\n- Old Thursday check.\n\n## Temp\n- Expired bridge note.\n",
        )
        .unwrap();

        let mut cfg = Config {
            state_dir: state_dir.clone(),
            ..Config::default()
        };
        cfg.instructions.vault = vault_dir.clone();
        cfg.instructions.memory_file = base_mem.clone();
        cfg.instructions.memory_files = vec![target_mem.clone()];
        cfg.instructions.memory_max_chars = 500;

        let widget_data = json!({
            "targetFile": target_mem.display().to_string(),
            "memoryHunks": [
                {
                    "id": "h1",
                    "kind": "add",
                    "section": "## Preferences",
                    "before": null,
                    "after": "- Prefer Reforma 1969 serif prose."
                },
                {
                    "id": "h2",
                    "kind": "update",
                    "section": "## Commute",
                    "before": "- Old Thursday check.",
                    "after": "- Wednesday 12:00 check via U3."
                },
                {
                    "id": "h3",
                    "kind": "prune",
                    "section": "## Temp",
                    "before": "- Expired bridge note.",
                    "after": null
                }
            ],
            "skillDraft": {
                "name": "ci-log-triage",
                "path": "skills/ci-log-triage/SKILL.md",
                "previewMarkdown": "---\nname: ci-log-triage\n---\n# CI Log Triage\n"
            }
        });

        let payload = json!({
            "targetFile": target_mem.display().to_string(),
            "acceptedHunks": ["h1", "h2", "h3"],
            "includeSkill": true
        });

        let res = approve_distill_changes(
            &cfg,
            Some(&state_dir),
            Some(&skills_dir),
            &payload,
            Some(&widget_data),
        )
        .expect("approve distill changes");
        assert_eq!(res.applied_hunks, 3);
        let written = std::fs::read_to_string(&target_mem).unwrap();
        assert!(written.contains("- Wednesday 12:00 check via U3."));
        assert!(written.contains("- Prefer Reforma 1969 serif prose."));
        assert!(!written.contains("Old Thursday check"));
        assert!(!written.contains("Expired bridge note"));
        let mem_mode = std::fs::metadata(&target_mem).unwrap().permissions().mode() & 0o777;
        assert_eq!(mem_mode, 0o600);
        assert!(skills_dir.join("ci-log-triage/SKILL.md").is_file());

        let vault_target = vault_dir.join("memory.md");
        let bad_vault = approve_distill_changes(
            &cfg,
            Some(&state_dir),
            Some(&skills_dir),
            &json!({
                "targetFile": vault_target.display().to_string(),
                "acceptedHunks": ["h1"]
            }),
            Some(&widget_data),
        );
        assert!(bad_vault.is_err());

        let sneaky_dir = dir.join("sneaky-link");
        std::os::unix::fs::symlink(&vault_dir, &sneaky_dir).unwrap();
        let symlink_escape = approve_distill_changes(
            &cfg,
            Some(&state_dir),
            Some(&skills_dir),
            &json!({
                "targetFile": sneaky_dir.join("memory.md").display().to_string(),
                "acceptedHunks": ["h1"]
            }),
            Some(&widget_data),
        );
        assert!(symlink_escape.is_err());

        cfg.instructions.memory_max_chars = 60;
        let over_budget = approve_distill_changes(
            &cfg,
            Some(&state_dir),
            Some(&skills_dir),
            &json!({
                "targetFile": target_mem.display().to_string(),
                "hunks": [DistillHunk {
                    id: "big".to_string(),
                    kind: "add".to_string(),
                    section: "## Extra".to_string(),
                    before: None,
                    after: Some("- ".to_string() + &"x".repeat(80)),
                }]
            }),
            None,
        );
        assert!(over_budget.is_err());

        let _ = apply_distill_hunks("", &[]).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn runs_code_languages_and_plans_openhue_commands() {
        let sh_out = execute_snippet_with_timeout("printf 'ok-sh'", "sh", Duration::from_secs(5));
        assert_eq!(sh_out.exit_code, 0);
        assert_eq!(sh_out.stdout, "ok-sh");

        let bash_out = execute_snippet_with_timeout(
            "printf '%s' \"${BASH_VERSION:+bash}\"",
            "bash",
            Duration::from_secs(5),
        );
        assert_eq!(bash_out.exit_code, 0);
        assert_eq!(bash_out.stdout, "bash");

        let timed_out = execute_snippet_with_timeout("sleep 10", "sh", Duration::from_millis(120));
        assert!(timed_out.timed_out);
        assert_eq!(timed_out.exit_code, 124);
        assert!(timed_out.duration_ms < 3_000);

        let plan_b = plan_openhue_commands(
            "set_brightness",
            Some(&json!({ "room": "Study", "on": true, "brightness": 75 })),
        )
        .unwrap();
        assert_eq!(
            plan_b.commands,
            vec![vec![
                "openhue",
                "set",
                "room",
                "Study",
                "--on",
                "--brightness",
                "75"
            ]]
        );

        let plan_t = plan_openhue_commands(
            "set_temp",
            Some(&json!({ "room": "Study", "tempMirek": 250 })),
        )
        .unwrap();
        assert_eq!(
            plan_t.commands,
            vec![vec!["openhue", "set", "room", "Study", "--on", "-t", "250"]]
        );

        let plan_s = plan_openhue_commands(
            "activate_scene",
            Some(&json!({ "room": "Study", "scene": "Focus" })),
        )
        .unwrap();
        assert_eq!(
            plan_s.commands,
            vec![vec!["openhue", "set", "scene", "--room", "Study", "Focus"]]
        );

        assert!(plan_openhue_commands("toggle_room", Some(&json!({ "room": "--evil" }))).is_err());
    }

    #[tokio::test]
    async fn loads_threads_schedules_and_recall_from_store_v4() {
        let dir = temp_test_dir("store");
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).expect("open store");
        let sched = hey_computer::store::create_schedule(
            &dir,
            &NewSchedule {
                name: "morning-digest".to_string(),
                schedule_spec: "daily 07:30".to_string(),
                prompt: "Write the editorial morning brief.".to_string(),
                profile: "deep".to_string(),
                script: "hey-computer-proactive collect-morning-digest".to_string(),
                no_agent: false,
                suppress_token: Some("HEARTBEAT_OK".to_string()),
                failure_deliver: FailureDeliver::Notify,
                max_runs: None,
                expires_at: None,
                next_run_at: 1_764_140_000_000,
            },
            32,
        )
        .expect("create morning-digest schedule");

        store.create_turn(NewTurn {
            id: 1,
            lane: Lane::Thread,
            status: TurnStatus::Queued,
            profile: "deep".to_string(),
            conversation_id: 1,
            created_at_ms: 1_764_060_000_000,
            request: "Morning brief for Harbor Quay".to_string(),
            attachments: Vec::new(),
            origin: TurnOrigin::Schedule,
            schedule_id: Some(sched.id),
            hidden: false,
            caller: None,
            project_slug: None,
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
        });
        store.mark_running(
            1,
            Lane::Thread,
            "s1".to_string(),
            1,
            "deep".to_string(),
            1_764_060_000_100,
        );
        store.finish_completed_with_widgets(
            1,
            "# Morning Brief — Wednesday\n\nTake the **U3** at `11:26`.".to_string(),
            vec!["sudo reboot".to_string()],
            vec![WidgetSpec {
                id: "w-transit".to_string(),
                slot: None,
                view: None,
                rev: None,
                kind: "transit_board".to_string(),
                title: "Live Departures".to_string(),
                data: json!({ "origin": "Westpark", "destination": "Harbor Quay", "routes": [] }),
            }],
            1_764_060_001_600,
        );

        store.create_turn(NewTurn {
            id: 2,
            lane: Lane::Automated,
            status: TurnStatus::Queued,
            profile: "fast".to_string(),
            conversation_id: 2,
            created_at_ms: 1_764_070_000_000,
            request: "Scheduled silent check".to_string(),
            attachments: Vec::new(),
            origin: TurnOrigin::Schedule,
            schedule_id: Some(sched.id),
            hidden: false,
            caller: None,
            project_slug: None,
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
        });
        store.finish_suppressed(2, "HEARTBEAT_OK".to_string(), 1_764_070_000_500);

        store.create_turn(NewTurn {
            id: 3,
            lane: Lane::Automated,
            status: TurnStatus::Queued,
            profile: "deep".to_string(),
            conversation_id: 3,
            created_at_ms: 1_764_080_000_000,
            request: "Scheduled failing check".to_string(),
            attachments: Vec::new(),
            origin: TurnOrigin::Schedule,
            schedule_id: Some(sched.id),
            hidden: false,
            caller: None,
            project_slug: None,
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
        });
        store.finish_failed(
            3,
            FailReason::Timeout,
            "Agent timed out after 120s".to_string(),
            1_764_080_010_000,
        );

        store.flush().await;
        store.shutdown().await;

        let answer_file = dir.join("answer-1764060001600-1.md");
        std::fs::write(&answer_file, "fallback markdown").unwrap();

        let (thread, latest) = resolve_initial_thread(Some(&dir), None, Some(&answer_file), false)
            .expect("resolve answer-<ms>-<id>.md from DB");
        assert_eq!(latest, Some(1));
        assert_eq!(thread.turns.len(), 1);
        assert!(thread.turns[0].is_morning_brief);
        assert_eq!(
            thread.turns[0].schedule_name.as_deref(),
            Some("morning-digest")
        );
        assert_eq!(thread.turns[0].status, "completed");
        assert_eq!(thread.turns[0].duration_ms, Some(1500));
        assert_eq!(thread.turns[0].denied, vec!["sudo reboot"]);
        assert_eq!(thread.turns[0].widgets.len(), 1);
        assert!(thread.turns[0].html.contains("<strong>U3</strong>"));

        // Numeric turn ID fallback (`#3` -> failed turn with error metadata).
        let (failed_thread, failed_latest) =
            resolve_initial_thread(Some(&dir), None, Some(Path::new("#3")), false)
                .expect("resolve numeric #3 from DB");
        assert_eq!(failed_latest, Some(3));
        assert_eq!(failed_thread.turns[0].status, "failed");
        assert_eq!(
            failed_thread.turns[0].error_message.as_deref(),
            Some("Agent timed out after 120s")
        );

        // Schedule overview + inspector loading.
        let summaries = load_schedule_summaries(Some(&dir), &HashSet::new());
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].title, "Morning Brief");
        assert_eq!(summaries[0].latest_turn_id, Some(1));

        let detail = load_schedule_detail(Some(&dir), "morning-digest", &HashSet::new(), false)
            .expect("load schedule detail")
            .expect("morning-digest detail present");
        assert_eq!(detail.recent_runs.len(), 3);
        assert_eq!(detail.latest_turn.as_ref().and_then(|t| t.turn_id), Some(1));
        assert!(detail.latest_turn.as_ref().unwrap().is_morning_brief);

        let hits = query_history_entries(Some(&dir), "Harbor U3", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].turn_id, 1);

        assert_eq!(normalize_ask_profile(Some("auto")), None);
        assert_eq!(normalize_ask_profile(Some("deep")).as_deref(), Some("deep"));
        assert_eq!(parse_optional_u64(Some(&json!("19"))), Some(19));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn formats_day_plan_draft_reply_and_confirm_prompts_filtering_past_checkins() {
        use super::{
            format_day_plan_confirm_prompt, format_day_plan_draft_reply_prompt,
            is_day_plan_confirm_clean, resolve_fast_profile,
        };
        use hey_computer::config::Profile;

        // 1. Fast profile resolution for draft_reply.
        let mut cfg = Config::default();
        assert_eq!(resolve_fast_profile(&cfg), None);
        cfg.profiles.insert("fast".to_string(), Profile::default());
        assert_eq!(resolve_fast_profile(&cfg).as_deref(), Some("fast"));
        cfg.profiles.insert("quick".to_string(), Profile::default());
        cfg.routing.fast_profile = "quick".to_string();
        assert_eq!(resolve_fast_profile(&cfg).as_deref(), Some("quick"));

        // 2. Read-only draft_reply prompt formatting.
        let draft = format_day_plan_draft_reply_prompt(&json!({
            "sender": "Robin",
            "channel": "slack",
            "location": "DM",
            "age": "yesterday",
            "kind": "promised_followup",
            "summary": "Confirm webhook payload backwards compatibility",
            "quote": "Let me check the schema and get back to you"
        }));
        assert!(draft.contains("Robin"), "{draft}");
        assert!(draft.contains("slack (DM)"), "{draft}");
        assert!(draft.contains("Promised follow-up"), "{draft}");
        assert!(draft.contains("Let me check the schema"), "{draft}");
        assert!(draft.contains("do NOT send any message"), "{draft}");
        assert!(
            draft.contains("do NOT emit or activate a `day_plan` widget"),
            "{draft}"
        );

        // 3. Deterministic confirm_plan prompt with toggle filtering & past check-in drop.
        let confirm = format_day_plan_confirm_prompt(
            &json!({
                "date": "2026-11-26",
                "mode": "workday",
                "modeDetail": "09:30–18:00 · Office",
                "roterFaden": "Land the auth refresh fix before lunch.",
                "replyNudges": [
                    { "id": "r1", "channel": "slack", "sender": "Robin", "summary": "Schema reply", "selected": true },
                    { "id": "r2", "channel": "whatsapp", "sender": "Sam", "summary": "Dinner plans", "selected": false }
                ],
                "tasks": [
                    {
                        "id": "t1",
                        "title": "Fix integration test",
                        "ref": "!142",
                        "source": "gitlab",
                        "destination": "vault",
                        "selected": true,
                        "subtasks": ["Reproduce locally", "Push fix"]
                    },
                    {
                        "id": "t2",
                        "title": "Unselected backlog task",
                        "selected": false
                    }
                ],
                "calendarBlocks": [
                    {
                        "id": "b1",
                        "start": "10:30",
                        "end": "12:00",
                        "title": "Focus: Auth Fix",
                        "calendar": "work",
                        "transparency": "opaque",
                        "selected": true
                    },
                    {
                        "id": "b2",
                        "start": "17:00",
                        "end": "17:30",
                        "title": "Skipped block",
                        "calendar": "personal",
                        "selected": false
                    }
                ],
                "dailyNote": {
                    "enabled": true,
                    "path": "Journal/2026-11-26.md",
                    "writeDayPlan": true,
                    "syncTodos": true
                },
                "preDailySync": {
                    "enabled": true,
                    "label": "Anchor StandUp brief"
                },
                "checkins": [
                    { "id": "early", "time": "11:00", "label": "Past Slot", "selected": true },
                    { "id": "now", "time": "13:15", "label": "Exact Now Slot", "selected": true },
                    { "id": "afternoon", "time": "15:45", "label": "Afternoon Pulse", "reason": "After meetings", "selected": true },
                    { "id": "skipped", "time": "16:30", "label": "Unchecked Slot", "selected": false }
                ]
            }),
            ("2026-11-26", 13, 15),
        );
        assert!(confirm.contains("Robin"), "{confirm}");
        assert!(!confirm.contains("Sam"), "{confirm}");
        assert!(confirm.contains("Fix integration test"), "{confirm}");
        assert!(
            confirm.contains("\n\t- [ ] Reproduce locally\n\t- [ ] Push fix\n"),
            "subtasks must be indented with tabs: {confirm}"
        );
        assert!(
            !confirm.contains("\n  - [ ] "),
            "subtasks must not use two-space indentation: {confirm}"
        );
        assert!(!confirm.contains("Unselected backlog task"), "{confirm}");
        assert!(confirm.contains("Focus: Auth Fix"), "{confirm}");
        assert!(!confirm.contains("Skipped block"), "{confirm}");
        // Past (11:00) and equal (13:15) and unchecked (16:30) check-ins are dropped; future (15:45) kept.
        assert!(!confirm.contains("Past Slot"), "{confirm}");
        assert!(!confirm.contains("Exact Now Slot"), "{confirm}");
        assert!(!confirm.contains("Unchecked Slot"), "{confirm}");
        assert!(
            confirm.contains("at 2026-11-26 15:45"),
            "future check-in must use explicit dated spec: {confirm}"
        );
        assert!(confirm.contains("day-plan-2026-11-26.json"), "{confirm}");

        // 4. Scoped confirm ack cleanliness check.
        let activated_widget = WidgetSpec {
            id: "dp-1".to_string(),
            slot: None,
            view: None,
            rev: None,
            kind: "day_plan".to_string(),
            title: "Plan".to_string(),
            data: json!({ "status": "activated", "roterFaden": "Done" }),
        };
        let error_widget = WidgetSpec {
            id: "dp-err".to_string(),
            slot: None,
            view: None,
            rev: None,
            kind: "day_plan".to_string(),
            title: "Plan".to_string(),
            data: json!({ "status": "failed", "roterFaden": "Nope" }),
        };
        assert!(is_day_plan_confirm_clean(
            "Activated.",
            std::slice::from_ref(&activated_widget),
            &[]
        ));
        assert!(is_day_plan_confirm_clean(
            "",
            std::slice::from_ref(&activated_widget),
            &[]
        ));
        assert!(!is_day_plan_confirm_clean("", &[], &[]));
        assert!(!is_day_plan_confirm_clean(
            "Activated.",
            std::slice::from_ref(&activated_widget),
            &["sudo rm".to_string()]
        ));
        assert!(!is_day_plan_confirm_clean(
            "Failed.",
            std::slice::from_ref(&error_widget),
            &[]
        ));
    }

    #[test]
    fn copy_to_clipboard_persistent_handles_forked_owner_errors_and_timeouts() {
        use super::actions::copy_to_clipboard_persistent;

        let dir = std::env::temp_dir().join(format!(
            "hc-viewer-clipboard-{}-{}",
            std::process::id(),
            super::NEXT_ID.fetch_add(1, super::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let captured = dir.join("captured.txt");

        // 1. Mimic `wl-copy`: read stdin verbatim, fork a background holder, and exit 0.
        let ok_cmd = vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            format!("cat > '{}' ; (sleep 1 &) ; exit 0", captured.display()),
        ];
        let started = std::time::Instant::now();
        copy_to_clipboard_persistent(
            &ok_cmd,
            "  indented line\nsecond line  ",
            Duration::from_secs(2),
        )
        .expect("persistent clipboard copy succeeds without waiting on forked owner");
        assert!(
            started.elapsed() < Duration::from_millis(800),
            "blocked on forked background clipboard owner"
        );
        assert_eq!(
            std::fs::read_to_string(&captured).unwrap(),
            "  indented line\nsecond line  "
        );

        // 2. Empty command returns an error so the viewer falls back to GTK clipboard.
        assert!(copy_to_clipboard_persistent(&[], "hello", Duration::from_secs(1)).is_err());

        // 3. Non-zero exit returns an error.
        let fail_cmd = vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            "exit 3".to_string(),
        ];
        assert!(copy_to_clipboard_persistent(&fail_cmd, "hello", Duration::from_secs(1)).is_err());

        // 4. Hanging clipboard program times out cleanly.
        let hang_cmd = vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            "sleep 5".to_string(),
        ];
        let err = copy_to_clipboard_persistent(&hang_cmd, "hello", Duration::from_millis(120))
            .unwrap_err();
        assert!(
            err.to_string().contains("timed out"),
            "unexpected timeout error: {err:#}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn persists_and_resolves_viewer_resume_state() {
        use super::actions::{
            ViewerResumeState, load_viewer_resume_state, save_viewer_resume_state,
            viewer_resume_state_path,
        };
        use super::resolve_startup;
        use hey_computer::config::History;
        use hey_computer::store::{Lane, NewTurn, Store, TurnOrigin, TurnStatus};

        let dir = temp_test_dir("resume");
        let (store, _) = Store::open(&dir, &History::default()).expect("open store");
        store.create_turn(NewTurn {
            id: 10,
            lane: Lane::Thread,
            status: TurnStatus::Queued,
            profile: "fast".to_string(),
            conversation_id: 10,
            created_at_ms: 1_764_060_000_000,
            request: "First topic".to_string(),
            attachments: Vec::new(),
            origin: TurnOrigin::Cli,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: None,
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
        });
        store.finish_completed(
            10,
            "# First Topic\n\nLong answer body.".to_string(),
            Vec::new(),
            1_764_060_001_000,
        );
        store.create_turn(NewTurn {
            id: 20,
            lane: Lane::Thread,
            status: TurnStatus::Queued,
            profile: "fast".to_string(),
            conversation_id: 20,
            created_at_ms: 1_764_060_100_000,
            request: "Second topic".to_string(),
            attachments: Vec::new(),
            origin: TurnOrigin::Cli,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: None,
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
        });
        store.finish_completed(
            20,
            "# Second Topic\n\nNewer answer.".to_string(),
            Vec::new(),
            1_764_060_101_000,
        );
        store.flush().await;
        store.shutdown().await;

        // 1. Save older thread (#10) with an exact scroll offset; verify 0600 permissions.
        let cfg = Config::default();
        save_viewer_resume_state(
            Some(&dir),
            &ViewerResumeState {
                view_mode: "thread".to_string(),
                turn_id: Some(10),
                file: None,
                schedule_target: None,
                project_slug: None,
                scroll_y: 432.6,
            },
        )
        .expect("save resume state");
        let state_file = viewer_resume_state_path(&dir);
        let mode = std::fs::metadata(&state_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let loaded = load_viewer_resume_state(Some(&dir)).expect("load resume state");
        assert_eq!(loaded.view_mode, "thread");
        assert_eq!(loaded.turn_id, Some(10));
        assert_eq!(loaded.scroll_y, 433.0);

        // 2. `--resume` reopens turn #10 (not newer #20) at scroll_y = 433.
        let cli_resume = Cli::try_parse_from(["hey-computer-viewer", "--resume"]).unwrap();
        let resumed =
            resolve_startup(&cli_resume, &cfg, Some(&dir), None).expect("resolve --resume");
        assert_eq!(resumed.initial_view, "thread");
        assert_eq!(resumed.latest_turn_id, Some(10));
        assert_eq!(resumed.initial_scroll_y, 433.0);

        // 2b. Stale `--resume` turn ID falls back to the latest thread (#20) at scroll 0.
        save_viewer_resume_state(
            Some(&dir),
            &ViewerResumeState {
                view_mode: "thread".to_string(),
                turn_id: Some(999_999),
                file: None,
                schedule_target: None,
                project_slug: None,
                scroll_y: 420.0,
            },
        )
        .expect("save stale resume state");
        let resumed_stale = resolve_startup(&cli_resume, &cfg, Some(&dir), None)
            .expect("resolve stale --resume fallback");
        assert_eq!(resumed_stale.initial_view, "thread");
        assert_eq!(resumed_stale.latest_turn_id, Some(20));
        assert_eq!(resumed_stale.initial_scroll_y, 0.0);

        // 3. Explicit `--turn-id` overrides `--resume` and starts at scroll 0.
        let cli_explicit =
            Cli::try_parse_from(["hey-computer-viewer", "--resume", "--turn-id", "20"]).unwrap();
        let explicit =
            resolve_startup(&cli_explicit, &cfg, Some(&dir), None).expect("resolve explicit");
        assert_eq!(explicit.latest_turn_id, Some(20));
        assert_eq!(explicit.initial_scroll_y, 0.0);

        // 4. Saved schedules_overview restores view + scroll offset.
        save_viewer_resume_state(
            Some(&dir),
            &ViewerResumeState {
                view_mode: "schedules_overview".to_string(),
                turn_id: None,
                file: None,
                schedule_target: None,
                project_slug: None,
                scroll_y: 180.0,
            },
        )
        .unwrap();
        let resumed_sched = resolve_startup(&cli_resume, &cfg, Some(&dir), None)
            .expect("resolve schedules overview");
        assert_eq!(resumed_sched.initial_view, "schedules_overview");
        assert_eq!(resumed_sched.initial_scroll_y, 180.0);

        // 5. Missing/pruned turn falls back cleanly with scroll reset to 0.
        save_viewer_resume_state(
            Some(&dir),
            &ViewerResumeState {
                view_mode: "thread".to_string(),
                turn_id: Some(9999),
                file: None,
                schedule_target: None,
                project_slug: None,
                scroll_y: 500.0,
            },
        )
        .unwrap();
        let pruned =
            resolve_startup(&cli_resume, &cfg, Some(&dir), None).expect("resolve pruned turn");
        assert_eq!(pruned.initial_scroll_y, 0.0);

        // 6. Negative / NaN scroll offsets clamp safely to 0.
        save_viewer_resume_state(
            Some(&dir),
            &ViewerResumeState {
                view_mode: "thread".to_string(),
                turn_id: Some(20),
                file: None,
                schedule_target: None,
                project_slug: None,
                scroll_y: -42.0,
            },
        )
        .unwrap();
        let clamped = load_viewer_resume_state(Some(&dir)).unwrap();
        assert_eq!(clamped.scroll_y, 0.0);

        // 7. Relative viewer file targets normalize to absolute paths for `--resume`.
        let rel = super::absolutize_path(PathBuf::from("sub/../notes.md"));
        assert!(rel.is_absolute());
        assert!(rel.ends_with("notes.md"));
        assert_eq!(
            super::absolutize_path(PathBuf::from("/tmp/notes.md")),
            PathBuf::from("/tmp/notes.md")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hides_live_widget_action_prompts_while_keeping_user_followups_visible() {
        use super::{
            IncomingMessage, LiveCompletedTurnInput, build_live_completed_turn,
            build_live_stream_start_payload, format_day_plan_confirm_prompt,
            format_day_plan_draft_reply_prompt, resolve_live_prompt_visibility,
        };

        // 1. `day_plan` `confirm_plan` and `draft_reply` prompts hide both live and on reload.
        let confirm_prompt = format_day_plan_confirm_prompt(
            &json!({
                "date": "2026-11-26",
                "mode": "workday",
                "roterFaden": "Ship the viewer fix."
            }),
            ("2026-11-26", 9, 0),
        );
        let (confirm_ui, confirm_hidden) = resolve_live_prompt_visibility(&confirm_prompt, true);
        assert!(confirm_hidden);
        assert!(super::loader::is_synthetic_system_prompt(&confirm_prompt));

        let opt_ev = build_live_stream_start_payload(
            None,
            true,
            &confirm_ui,
            confirm_hidden,
            None,
            "2026-11-26 09:00",
        );
        assert_eq!(opt_ev["type"], "stream_start");
        assert_eq!(opt_ev["optimistic"], true);
        assert_eq!(opt_ev["hidePrompt"], true);

        let started_ev = build_live_stream_start_payload(
            Some(55),
            false,
            &confirm_ui,
            confirm_hidden,
            None,
            "2026-11-26 09:00",
        );
        assert_eq!(started_ev["turnId"], 55);
        assert_eq!(started_ev["hidePrompt"], true);

        let (confirm_turn, confirm_done_ev) = build_live_completed_turn(&LiveCompletedTurnInput {
            id: 55,
            conversation_id: 50,
            prompt_for_ui: &confirm_ui,
            hide_prompt: confirm_hidden,
            markdown: "Plan activated.",
            html: "<p>Plan activated.</p>",
            segments: None,
            widgets: &[],
            denied: &[],
            profile: None,
            project_slug: None,
            status_notes: &[],
            duration_ms: 1200,
            created_at: "2026-11-26 09:00",
            drop_cap: false,
            is_morning_brief: false,
            activated_day_plan_dates: &["2026-11-26".to_string()],
        });
        assert!(confirm_turn.hide_prompt);
        assert_eq!(confirm_done_ev["hidePrompt"], true);

        let draft_prompt = format_day_plan_draft_reply_prompt(&json!({
            "sender": "Robin",
            "channel": "slack",
            "summary": "Check schema"
        }));
        let (_, draft_hidden) = resolve_live_prompt_visibility(&draft_prompt, false);
        assert!(
            draft_hidden,
            "draft_reply must auto-hide even without explicit hide flag"
        );

        // 2. Hue fallback and arbitrary widget-triggered `send_prompt` with `hidePrompt: true`.
        let hue_plan = plan_openhue_commands(
            "activate_scene",
            Some(&json!({ "room": "Study", "scene": "Focus" })),
        )
        .unwrap();
        assert!(resolve_live_prompt_visibility(&hue_plan.fallback_prompt, false).1);

        let incoming_hidden: IncomingMessage = serde_json::from_value(json!({
            "type": "send_prompt",
            "prompt": "Fetch details for custom widget button",
            "hidePrompt": true
        }))
        .expect("deserialize send_prompt with hidePrompt");
        assert!(incoming_hidden.hide_prompt);
        assert!(
            resolve_live_prompt_visibility(
                incoming_hidden.prompt.as_deref().unwrap(),
                incoming_hidden.hide_prompt
            )
            .1
        );

        // 3. Genuine user follow-up stays visible and strips `[Live Day Plan UI selections: ...]`.
        let incoming_user: IncomingMessage = serde_json::from_value(json!({
            "type": "send_prompt",
            "prompt": "Shift the afternoon block by 30 minutes\n\n[Live Day Plan UI selections: unchecked: task \"Docs\"]"
        }))
        .expect("deserialize user send_prompt");
        assert!(!incoming_user.hide_prompt);
        let (user_ui, user_hidden) = resolve_live_prompt_visibility(
            incoming_user.prompt.as_deref().unwrap(),
            incoming_user.hide_prompt,
        );
        assert!(!user_hidden);
        assert_eq!(user_ui, "Shift the afternoon block by 30 minutes");

        let (user_turn, user_done_ev) = build_live_completed_turn(&LiveCompletedTurnInput {
            id: 56,
            conversation_id: 50,
            prompt_for_ui: &user_ui,
            hide_prompt: user_hidden,
            markdown: "Shifted to 14:30.",
            html: "<p>Shifted to 14:30.</p>",
            segments: None,
            widgets: &[],
            denied: &[],
            profile: Some("fast"),
            project_slug: Some("meetovo-mcp"),
            status_notes: &[],
            duration_ms: 800,
            created_at: "2026-11-26 09:02",
            drop_cap: false,
            is_morning_brief: false,
            activated_day_plan_dates: &[],
        });
        assert!(!user_turn.hide_prompt);
        assert_eq!(user_turn.prompt, "Shift the afternoon block by 30 minutes");
        assert_eq!(user_done_ev["hidePrompt"], false);
        assert_eq!(
            user_done_ev["prompt"],
            "Shift the afternoon block by 30 minutes"
        );
    }

    #[test]
    fn builds_viewer_profile_metadata_and_memory_payload() {
        use hey_computer::config::Profile;

        let mut cfg = Config::default();
        cfg.profiles
            .insert("research".to_string(), Profile::default());
        cfg.profiles
            .insert("carbon".to_string(), Profile::default());
        cfg.profiles.insert(
            "deep".to_string(),
            Profile {
                thinking_label: Some("Custom Deep…".to_string()),
                ..Profile::default()
            },
        );
        cfg.profiles.insert("fast".to_string(), Profile::default());
        cfg.profiles
            .insert("notify-triage".to_string(), Profile::default());

        assert_eq!(
            build_available_profiles(&cfg),
            vec!["fast", "deep", "carbon", "research"]
        );

        let labels = build_profile_thinking_labels(&cfg);
        assert_eq!(
            labels.get("carbon").map(String::as_str),
            Some("Diving deep into this rabbit hole…")
        );
        assert_eq!(labels.get("deep").map(String::as_str), Some("Custom Deep…"));

        let default_labels = build_profile_thinking_labels(&Config::default());
        assert_eq!(
            default_labels.get("carbon").map(String::as_str),
            Some("Diving deep into this rabbit hole…")
        );
        assert_eq!(
            default_labels.get("deep").map(String::as_str),
            Some("Pondering hard…")
        );

        let snap = hey_computer::memory::MemorySnapshot {
            read_only: vec![hey_computer::memory::ReadOnlyMemoryFile {
                path: PathBuf::from("/etc/mem.md"),
                content: "- Read only".to_string(),
                chars: 11,
            }],
            target_file: PathBuf::from("/tmp/mem.md"),
            target_content: "- Mutable".to_string(),
            target_used_chars: 9,
            target_max_chars: 100,
            combined_used_chars: 22,
            max_chars: 113,
        };
        let payload = memory_snapshot_payload(&snap);
        assert_eq!(payload["type"], "memory_loaded");
        assert_eq!(payload["targetFile"], "/tmp/mem.md");
        assert_eq!(payload["targetContent"], "- Mutable");
        assert_eq!(payload["targetUsedChars"], 9);
        assert_eq!(payload["targetMaxChars"], 100);
        assert_eq!(payload["combinedUsedChars"], 22);
        assert_eq!(payload["maxChars"], 113);
        assert_eq!(payload["readOnly"][0]["chars"], 11);
    }

    #[test]
    fn updates_active_widget_data_in_memory_and_store() {
        let dir = temp_test_dir("aotd");
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let (s, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
            let now = unix_timestamp_ms();
            s.create_turn(NewTurn {
                id: 1,
                lane: Lane::Thread,
                status: TurnStatus::Running,
                profile: "deep".to_string(),
                conversation_id: 1,
                created_at_ms: now,
                request: "brief".to_string(),
                attachments: vec![],
                origin: TurnOrigin::Typed,
                schedule_id: None,
                hidden: false,
                caller: None,
                project_slug: None,
                thread_hop: 0,
                origin_device_id: None,
                origin_host: None,
                origin_platform: None,
                origin_location: None,
                started_by_action: None,
                asked_by_person: false,
            });
            let init_widget = WidgetSpec {
                id: "aotd-1".to_string(),
                slot: None,
                view: None,
                rev: None,
                kind: "album_of_the_day".to_string(),
                title: "Album of the Day".to_string(),
                data: json!({"artist": "Old Artist", "album": "Old Album"}),
            };
            s.finish_completed_with_widgets(
                1,
                "Morning".to_string(),
                vec![],
                vec![init_widget.clone()],
                now + 10,
            );
            s.flush().await;
            s.shutdown().await;
        });

        let cfg = Config {
            state_dir: dir.clone(),
            ..Config::default()
        };
        let state = AppState {
            cli: Cli {
                file: None,
                config: None,
                socket: None,
                state_dir: Some(dir.clone()),
                turn_id: None,
                schedules: false,
                schedule: None,
                projects: false,
                project: None,
                history: false,
                recall: None,
                drop_cap: false,
                resume: false,
                memory: false,
                focus_composer: false,
                force_theme: None,
                initial_find: None,
                snapshot: None,
                width: 1000,
                height: 1100,
                name: DEFAULT_APP_ID.to_string(),
            },
            config: cfg,
            state_dir: Some(dir.clone()),
            socket: None,
            transport: None,
            vault: None,
            skills_dir: None,
            assets_dir: dir.clone(),
            active_thread: RefCell::new(ViewerThread {
                id: "t1".to_string(),
                title: "Morning Brief".to_string(),
                badge: "bg".to_string(),
                created_at: "2026-12-01".to_string(),
                project_slug: None,
                active_conversation_id: None,
                drop_cap_hint: false,
                turns: vec![ViewerTurn {
                    id: "1".to_string(),
                    turn_id: Some(1),
                    conversation_id: Some(1),
                    prompt: "brief".to_string(),
                    hide_prompt: false,
                    badge: String::new(),
                    profile: "deep".to_string(),
                    lane: "automated".to_string(),
                    origin: "schedule_script".to_string(),
                    status: "completed".to_string(),
                    error_message: None,
                    fail_reason: None,
                    suppressed_token: None,
                    schedule_id: None,
                    schedule_name: None,
                    project_slug: None,
                    duration_ms: Some(120),
                    reading_time: "1 min".to_string(),
                    word_count: 10,
                    denied: vec![],
                    widgets: vec![WidgetSpec {
                        id: "aotd-1".to_string(),
                        slot: None,
                        view: None,
                        rev: None,
                        kind: "album_of_the_day".to_string(),
                        title: "Album of the Day".to_string(),
                        data: json!({"artist": "Old Artist", "album": "Old Album"}),
                    }],
                    status_notes: vec![],
                    pending_question: None,
                    tool_icons: vec![],
                    markdown: "Morning".to_string(),
                    html: "<p>Morning</p>".to_string(),
                    segments: None,
                    is_morning_brief: true,
                    drop_cap_hint: false,
                    hidden: false,
                    created_at: "2026-12-01".to_string(),
                }],
            }),
            latest_turn_id: Cell::new(Some(1)),
            active_conversation_id: Cell::new(None),
            active_stream_abort: RefCell::new(None),
            active_stream_seq: Cell::new(0),
            active_schedule_target: RefCell::new(None),
            active_project_slug: RefCell::new(None),
            last_view_state: RefCell::new(ViewerResumeState::default()),
            hidden_turn_cache: RefCell::new(HashMap::new()),
            last_persisted_state: RefCell::new(None),
            pending_persist: RefCell::new(None),
            persist_in_flight: Cell::new(false),
            history_search_gen: Cell::new(0),
            thread_load_gen: Cell::new(0),
            startup_deferred_schedules: false,
            startup_deferred_projects: false,
            startup_deferred_history: false,
            initial_system_dark: false,
            boot_json: "{}".to_string(),
            initial_palette: None,
            theme_monitors: RefCell::new(vec![]),
            tts_cancel: RefCell::new(None),
            tts_gen: Cell::new(0),
            clipboard_workers: RefCell::new(vec![]),
            active_print_op: RefCell::new(None),
            exported_paths: RefCell::new(HashSet::new()),
            exported_dirs: RefCell::new(HashSet::new()),
            exported_text_cache: RefCell::new(HashMap::new()),
            app_id: super::DEFAULT_APP_ID.to_string(),
            external_editor_active: Cell::new(false),
            instance_handle: None,
            focus_rx: RefCell::new(None),
        };

        let next_data = json!({"artist": "New Artist", "album": "New Album"});
        update_active_widget_data(&state, "album_of_the_day", Some("aotd-1"), &next_data).unwrap();
        assert_eq!(
            state.active_thread.borrow().turns[0].widgets[0].data,
            next_data
        );

        let persisted = get_turn(&dir, 1).unwrap().unwrap();
        assert_eq!(persisted.widgets[0].data, next_data);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_project_flags_parse_and_enforce_mutual_exclusion() {
        let cli_overview =
            Cli::try_parse_from(["hey-computer-viewer", "--projects"]).expect("parse --projects");
        assert!(cli_overview.projects);
        assert!(cli_overview.project.is_none());

        let cli_detail = Cli::try_parse_from(["hey-computer-viewer", "--project", "meetovo-mcp"])
            .expect("parse --project");
        assert_eq!(cli_detail.project.as_deref(), Some("meetovo-mcp"));
        assert!(!cli_detail.projects);

        for bad in [
            vec!["hey-computer-viewer", "--projects", "--project", "foo"],
            vec!["hey-computer-viewer", "--projects", "--turn-id", "12"],
            vec!["hey-computer-viewer", "--projects", "--schedules"],
            vec!["hey-computer-viewer", "--projects", "--schedule", "daily"],
            vec!["hey-computer-viewer", "--projects", "--resume"],
            vec!["hey-computer-viewer", "--project", "foo", "--turn-id", "12"],
            vec!["hey-computer-viewer", "--project", "foo", "--schedules"],
            vec![
                "hey-computer-viewer",
                "--project",
                "foo",
                "--schedule",
                "daily",
            ],
            vec!["hey-computer-viewer", "--project", "foo", "--resume"],
        ] {
            assert!(
                Cli::try_parse_from(&bad).is_err(),
                "expected CLI conflict for {bad:?}"
            );
        }
    }

    #[test]
    fn builds_safe_obsidian_uris_and_blocks_traversal() {
        use super::actions::build_obsidian_open_uri;

        let vault = Path::new("/home/mn/Documents/Marius' Remote Vault");
        let uri = build_obsidian_open_uri(vault, "Projects/Meetovo MCP/Meetovo MCP.md")
            .expect("valid obsidian URI");
        assert!(uri.starts_with("obsidian://open?vault="));
        assert!(uri.contains("Marius%27%20Remote%20Vault"));
        assert!(uri.contains("Projects%2FMeetovo%20MCP%2FMeetovo%20MCP.md"));

        assert!(build_obsidian_open_uri(vault, "../secret.md").is_err());
        assert!(build_obsidian_open_uri(vault, "/etc/passwd").is_err());
        assert!(build_obsidian_open_uri(vault, "").is_err());
        assert!(build_obsidian_open_uri(Path::new(""), "note.md").is_err());
    }

    #[test]
    fn loads_project_views_previews_subpages_and_blocks_traversal() {
        use super::loader::{load_project_detail, load_project_summaries, preview_project_subpage};
        use super::resolve_startup;
        use hey_computer::projects::{CreateProjectOpts, ProjectStatus, create_project};
        use hey_computer::store::{
            CodingSessionOwner, CodingSessionRecord, CodingSessionStatus, upsert_coding_session,
        };

        let root = temp_test_dir("projects-view");
        let vault = root.join("vault");
        let state_dir = root.join("state");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(&state_dir).unwrap();

        let mut cfg = Config::default();
        cfg.instructions.vault = vault.clone();
        cfg.state_dir = state_dir.clone();

        let created = create_project(
            &cfg,
            &state_dir,
            CreateProjectOpts {
                title: "Meetovo MCP".to_string(),
                slug: Some("meetovo-mcp".to_string()),
                status: ProjectStatus::Active,
                repos: vec!["meetovo/meetovo".to_string()],
                tags: vec!["mcp".to_string()],
                ..CreateProjectOpts::default()
            },
        )
        .expect("create project");

        // Add a linked sub-page inside project_dir and a sibling file outside project_dir.
        let subpage_path = created.project_dir.join("Architecture.md");
        std::fs::write(&subpage_path, "# Architecture\n\nDetails here.\n").unwrap();
        std::fs::write(vault.join("Outside.md"), "# Secret Outside\n").unwrap();

        // Add a doc inside `<state_dir>/projects/meetovo-mcp/docs/`.
        let docs_dir = hey_computer::projects::project_docs_dir(&state_dir, "meetovo-mcp").unwrap();
        std::fs::write(docs_dir.join("api-spec.md"), "spec").unwrap();

        // Record a project-scoped turn + a hidden turn + a coding session.
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let (s, _) = Store::open(&state_dir, &HistoryConfig::default()).unwrap();
            let now = unix_timestamp_ms();
            s.create_turn(NewTurn {
                id: 1,
                lane: Lane::Thread,
                status: TurnStatus::Queued,
                profile: "fast".to_string(),
                conversation_id: 1,
                created_at_ms: now,
                request: "Check MCP auth".to_string(),
                attachments: vec![],
                origin: TurnOrigin::Typed,
                schedule_id: None,
                hidden: false,
                caller: None,
                project_slug: Some("meetovo-mcp".to_string()),
                thread_hop: 0,
                origin_device_id: None,
                origin_host: None,
                origin_platform: None,
                origin_location: None,
                started_by_action: None,
                asked_by_person: false,
            });
            s.finish_completed(1, "Auth looks good.".to_string(), vec![], now + 50);

            s.create_turn(NewTurn {
                id: 2,
                lane: Lane::Caller,
                status: TurnStatus::Queued,
                profile: "fast".to_string(),
                conversation_id: 2,
                created_at_ms: now + 100,
                request: "Hidden caller ask".to_string(),
                attachments: vec![],
                origin: TurnOrigin::Cli,
                schedule_id: None,
                hidden: true,
                caller: Some("claude".to_string()),
                project_slug: Some("meetovo-mcp".to_string()),
                thread_hop: 0,
                origin_device_id: None,
                origin_host: None,
                origin_platform: None,
                origin_location: None,
                started_by_action: None,
                asked_by_person: false,
            });
            s.finish_completed(2, "Hidden answer.".to_string(), vec![], now + 150);
            s.flush().await;
            s.shutdown().await;
        });

        upsert_coding_session(
            &state_dir,
            &CodingSessionRecord {
                id: "sess-1".to_string(),
                cli: "claude".to_string(),
                conv_id: Some("uuid-1".to_string()),
                project_slug: Some("meetovo-mcp".to_string()),
                cwd: "/tmp/repo".to_string(),
                title: "Refactor auth".to_string(),
                model: String::new(),
                owner: CodingSessionOwner::Orchestrator,
                status: CodingSessionStatus::Running,
                tmux_pane: Some("%11".to_string()),
                tmux_window: Some("@11".to_string()),
                handback_requested: false,
                created_at_ms: 1000,
                updated_at_ms: 2000,
                handed_off_at_ms: None,
                last_summary: "Running tests".to_string(),
                last_error: None,
                parent_turn_id: None,
                pending_question: None,
                last_output_path: None,
                target_host: String::new(),
                sandbox_id: None,
            },
        )
        .unwrap();

        let summaries = load_project_summaries(&cfg, Some(&state_dir));
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].summary.slug, "meetovo-mcp");
        assert_eq!(summaries[0].thread_count, 1);
        assert_eq!(summaries[0].active_coding_count, 1);

        let detail = load_project_detail(&cfg, Some(&state_dir), "meetovo-mcp")
            .unwrap()
            .expect("detail loaded");
        assert!(detail.hub_html.contains("Meetovo MCP"));
        assert_eq!(detail.subpages.len(), 1);
        assert_eq!(detail.docs, vec!["api-spec.md".to_string()]);
        assert_eq!(detail.threads.len(), 1);
        assert_eq!(
            detail.threads[0].project_slug.as_deref(),
            Some("meetovo-mcp")
        );
        assert_eq!(detail.coding_sessions.len(), 1);
        assert_eq!(detail.coding_sessions[0].id, "sess-1");

        // Sub-page preview succeeds inside project_dir and rejects escapes outside project_dir.
        let prev = preview_project_subpage(
            &cfg,
            &state_dir,
            "meetovo-mcp",
            &detail.subpages[0].rel_path,
        )
        .expect("preview valid subpage");
        assert_eq!(prev.title, "Architecture");
        assert!(prev.html.contains("Details here."));

        assert!(
            preview_project_subpage(&cfg, &state_dir, "meetovo-mcp", "Outside.md").is_err(),
            "must reject vault note outside project_dir"
        );
        assert!(
            preview_project_subpage(&cfg, &state_dir, "meetovo-mcp", "../Outside.md").is_err(),
            "must reject parent traversal"
        );

        // `--project` startup and `--resume` project restoration.
        let cli_proj =
            Cli::try_parse_from(["hey-computer-viewer", "--project", "meetovo-mcp"]).unwrap();
        let startup = resolve_startup(&cli_proj, &cfg, Some(&state_dir), None).unwrap();
        assert_eq!(startup.initial_view, "project_detail");
        assert_eq!(startup.initial_project_slug.as_deref(), Some("meetovo-mcp"));
        assert_eq!(
            startup.resume_state.project_slug.as_deref(),
            Some("meetovo-mcp")
        );

        super::actions::save_viewer_resume_state(
            Some(&state_dir),
            &ViewerResumeState {
                view_mode: "project_detail".to_string(),
                turn_id: None,
                file: None,
                schedule_target: None,
                project_slug: Some("meetovo-mcp".to_string()),
                scroll_y: 240.0,
            },
        )
        .unwrap();
        let cli_resume = Cli::try_parse_from(["hey-computer-viewer", "--resume"]).unwrap();
        let resumed = resolve_startup(&cli_resume, &cfg, Some(&state_dir), None).unwrap();
        assert_eq!(resumed.initial_view, "project_detail");
        assert_eq!(resumed.initial_project_slug.as_deref(), Some("meetovo-mcp"));
        assert_eq!(resumed.initial_scroll_y, 240.0);

        // `persist_view_state` must NOT overwrite `viewer_last.json` with a hidden turn.
        let app_state = AppState {
            cli: cli_resume,
            config: cfg.clone(),
            state_dir: Some(state_dir.clone()),
            socket: None,
            transport: None,
            vault: Some(vault.clone()),
            skills_dir: None,
            assets_dir: root.clone(),
            active_thread: RefCell::new(super::loader::empty_thread(false)),
            latest_turn_id: Cell::new(Some(2)),
            active_conversation_id: Cell::new(None),
            active_stream_abort: RefCell::new(None),
            active_stream_seq: Cell::new(0),
            active_schedule_target: RefCell::new(None),
            active_project_slug: RefCell::new(None),
            last_view_state: RefCell::new(ViewerResumeState {
                view_mode: "thread".to_string(),
                turn_id: Some(2),
                file: None,
                schedule_target: None,
                project_slug: None,
                scroll_y: 50.0,
            }),
            hidden_turn_cache: RefCell::new(HashMap::new()),
            last_persisted_state: RefCell::new(None),
            pending_persist: RefCell::new(None),
            persist_in_flight: Cell::new(false),
            history_search_gen: Cell::new(0),
            thread_load_gen: Cell::new(0),
            startup_deferred_schedules: false,
            startup_deferred_projects: false,
            startup_deferred_history: false,
            initial_system_dark: false,
            boot_json: "{}".to_string(),
            initial_palette: None,
            theme_monitors: RefCell::new(vec![]),
            tts_cancel: RefCell::new(None),
            tts_gen: Cell::new(0),
            clipboard_workers: RefCell::new(vec![]),
            active_print_op: RefCell::new(None),
            exported_paths: RefCell::new(HashSet::new()),
            exported_dirs: RefCell::new(HashSet::new()),
            exported_text_cache: RefCell::new(HashMap::new()),
            app_id: super::DEFAULT_APP_ID.to_string(),
            external_editor_active: Cell::new(false),
            instance_handle: None,
            focus_rx: RefCell::new(None),
        };
        super::persist_view_state(&app_state);
        let after_hidden = super::actions::load_viewer_resume_state(Some(&state_dir)).unwrap();
        assert_eq!(after_hidden.view_mode, "project_detail");
        assert_eq!(after_hidden.project_slug.as_deref(), Some("meetovo-mcp"));

        // `approve_distill_changes` accepts validated `<state_dir>/projects/<slug>/memory.md`
        // with independent project budget and rejects invalid slugs.
        let proj_mem_path =
            hey_computer::projects::project_memory_path(&state_dir, "meetovo-mcp").unwrap();
        let outcome = approve_distill_changes(
            &cfg,
            Some(&state_dir),
            None,
            &json!({
                "targetFile": proj_mem_path,
                "hunks": [
                    {
                        "id": "h1",
                        "kind": "add",
                        "section": "## Decisions",
                        "after": "- Use OAuth PKCE for MCP server"
                    }
                ]
            }),
            None,
        )
        .expect("approve project memory distill");
        assert_eq!(outcome.project_slug.as_deref(), Some("meetovo-mcp"));
        assert_eq!(outcome.applied_hunks, 1);
        let mem_disk = std::fs::read_to_string(&proj_mem_path).unwrap();
        assert!(mem_disk.contains("Use OAuth PKCE for MCP server"));

        let bad_slug_path = state_dir
            .join("projects")
            .join("BAD_SLUG!")
            .join("memory.md");
        assert!(
            approve_distill_changes(
                &cfg,
                Some(&state_dir),
                None,
                &json!({
                    "targetFile": bad_slug_path,
                    "hunks": [{"id": "h1", "kind": "add", "section": "## Notes", "after": "- nope"}]
                }),
                None,
            )
            .is_err(),
            "must reject invalid project slug in distill targetFile"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_live_thread_control_ipc_messages_and_serializes_status_notes() {
        use super::{IncomingMessage, LiveCompletedTurnInput, build_live_completed_turn};
        use hey_computer::protocol::{StatusNote, StatusNoteKind};

        let cancel_msg: IncomingMessage = serde_json::from_value(json!({
            "type": "cancel_thread",
            "conversation_id": 42
        }))
        .unwrap();
        assert_eq!(cancel_msg.msg_type, "cancel_thread");
        assert_eq!(
            parse_optional_u64(cancel_msg.conversation_id.as_ref()),
            Some(42)
        );

        let answer_msg: IncomingMessage = serde_json::from_value(json!({
            "type": "answer_question",
            "conversation_id": 42,
            "answer": "Yes"
        }))
        .unwrap();
        assert_eq!(answer_msg.msg_type, "answer_question");
        assert_eq!(answer_msg.answer.as_deref(), Some("Yes"));

        let queue_msg: IncomingMessage = serde_json::from_value(json!({
            "type": "queue_prompt",
            "conversation_id": 42,
            "text": "Also check logs",
            "profile": "deep"
        }))
        .unwrap();
        assert_eq!(queue_msg.msg_type, "queue_prompt");
        assert_eq!(queue_msg.text.as_deref(), Some("Also check logs"));

        let steer_msg: IncomingMessage = serde_json::from_value(json!({
            "type": "steer_prompt",
            "conversation_id": 42,
            "text": "Stop that and focus on unit tests",
            "interrupt": true
        }))
        .unwrap();
        assert_eq!(steer_msg.msg_type, "steer_prompt");
        assert!(steer_msg.interrupt);

        let notes = vec![
            StatusNote {
                at_ms: 1_700_000_000_000,
                kind: StatusNoteKind::Status,
                text: "Ran cargo test".to_string(),
                answer: None,
            },
            StatusNote {
                at_ms: 1_700_000_005_000,
                kind: StatusNoteKind::Question,
                text: "Proceed?".to_string(),
                answer: Some("Yes".to_string()),
            },
        ];
        let (turn, ev) = build_live_completed_turn(&LiveCompletedTurnInput {
            id: 77,
            conversation_id: 42,
            prompt_for_ui: "Check tests",
            hide_prompt: false,
            markdown: "All passing.",
            html: "<p>All passing.</p>",
            segments: None,
            widgets: &[],
            denied: &[],
            profile: Some("deep"),
            project_slug: None,
            status_notes: &notes,
            duration_ms: 1500,
            created_at: "2026-12-06 10:00",
            drop_cap: false,
            is_morning_brief: false,
            activated_day_plan_dates: &[],
        });
        assert_eq!(turn.lane, "thread");
        assert_eq!(turn.status_notes.len(), 2);
        assert_eq!(ev["statusNotes"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn incoming_export_answer_parses_and_builds_scoped_document() {
        let raw = json!({
            "type": "export_answer",
            "format": "html",
            "scope": "current",
            "turnIndex": 1,
            "title": "Export Verification",
            "turns": [
                {
                    "prompt": "First prompt",
                    "hidePrompt": false,
                    "createdAt": "10:00",
                    "profile": "fast",
                    "lane": "thread",
                    "markdown": "First answer.",
                    "widgetHtml": null
                },
                {
                    "prompt": "Second prompt",
                    "hidePrompt": false,
                    "createdAt": "10:05",
                    "profile": "deep",
                    "lane": "thread",
                    "markdown": "## Focused Turn\n\nSecond answer.",
                    "widgetHtml": "<div class=\"w-card\">Summary</div>"
                }
            ]
        });
        let msg: super::IncomingMessage = serde_json::from_value(raw).expect("parse export_answer");
        assert_eq!(msg.msg_type, "export_answer");
        assert_eq!(msg.format.as_deref(), Some("html"));
        assert_eq!(msg.scope.as_deref(), Some("current"));
        assert_eq!(msg.turn_index, Some(1));

        let app_state = AppState {
            cli: Cli::try_parse_from(["hey-computer-viewer"]).unwrap(),
            config: Config::default(),
            state_dir: None,
            socket: None,
            transport: None,
            vault: None,
            skills_dir: None,
            assets_dir: PathBuf::new(),
            active_thread: RefCell::new(ViewerThread {
                id: "t1".to_string(),
                title: "Fallback Thread".to_string(),
                badge: "deep".to_string(),
                created_at: "2026-12-06".to_string(),
                project_slug: Some("demo".to_string()),
                active_conversation_id: None,
                drop_cap_hint: false,
                turns: vec![],
            }),
            latest_turn_id: Cell::new(None),
            active_conversation_id: Cell::new(None),
            active_stream_abort: RefCell::new(None),
            active_stream_seq: Cell::new(0),
            active_schedule_target: RefCell::new(None),
            active_project_slug: RefCell::new(None),
            last_view_state: RefCell::new(ViewerResumeState::default()),
            hidden_turn_cache: RefCell::new(HashMap::new()),
            last_persisted_state: RefCell::new(None),
            pending_persist: RefCell::new(None),
            persist_in_flight: Cell::new(false),
            history_search_gen: Cell::new(0),
            thread_load_gen: Cell::new(0),
            startup_deferred_schedules: false,
            startup_deferred_projects: false,
            startup_deferred_history: false,
            initial_system_dark: false,
            boot_json: "{}".to_string(),
            initial_palette: None,
            theme_monitors: RefCell::new(vec![]),
            tts_cancel: RefCell::new(None),
            tts_gen: Cell::new(0),
            clipboard_workers: RefCell::new(vec![]),
            active_print_op: RefCell::new(None),
            exported_paths: RefCell::new(super::HashSet::new()),
            exported_dirs: RefCell::new(super::HashSet::new()),
            exported_text_cache: RefCell::new(HashMap::new()),
            app_id: super::DEFAULT_APP_ID.to_string(),
            external_editor_active: Cell::new(false),
            instance_handle: None,
            focus_rx: RefCell::new(None),
        };

        let cur_doc =
            super::build_export_document_from_msg(&msg, &app_state, super::ExportScope::Current);
        assert_eq!(cur_doc.turns.len(), 1);
        assert_eq!(cur_doc.title, "Focused Turn");
        assert!(cur_doc.turns[0].markdown.contains("Second answer."));
        assert_eq!(
            cur_doc.turns[0].widget_html.as_deref(),
            Some("<div class=\"w-card\">Summary</div>")
        );

        let full_doc =
            super::build_export_document_from_msg(&msg, &app_state, super::ExportScope::Thread);
        assert_eq!(full_doc.turns.len(), 2);
        assert_eq!(full_doc.title, "Export Verification");
        assert_eq!(full_doc.project_slug.as_deref(), Some("demo"));
    }

    /// A conversation of these turns, each with a card `plan`, as the page
    /// tells it.
    fn thread_with_plans(turns: &[u64]) -> super::ViewerThread {
        let turns: Vec<_> = turns
            .iter()
            .map(|id| {
                json!({
                    "id": id.to_string(), "turnId": id, "prompt": "", "badge": "", "profile": "",
                    "lane": "", "origin": "", "createdAt": "", "readingTime": "", "wordCount": 0,
                    "markdown": "", "html": "",
                    "widgets": [{ "id": "plan", "kind": "day_plan", "title": "Old", "data": {} }],
                })
            })
            .collect();
        let mut thread = serde_json::to_value(super::loader::empty_thread(false)).unwrap();
        thread["turns"] = json!(turns);
        serde_json::from_value(thread).expect("a thread")
    }

    #[test]
    fn a_turn_of_a_card_takes_over_no_other_stream() {
        let shown = thread_with_plans(&[6, 7]);
        assert!(super::may_follow_card_turn(0, &shown, 7));
        // A prompt was sent before the daemon had accepted the action.
        assert!(!super::may_follow_card_turn(3, &shown, 7));
        // Another conversation is shown, or a new one. Their ids are the same.
        let other = thread_with_plans(&[8]);
        let new = super::loader::empty_thread(false);
        assert_eq!((&shown.id, &shown.id), (&other.id, &new.id));
        assert!(!super::may_follow_card_turn(0, &other, 7));
        assert!(!super::may_follow_card_turn(0, &new, 7));
    }

    #[test]
    fn a_changed_card_takes_the_place_of_its_own_only() {
        let mut thread = thread_with_plans(&[6, 7]);
        let changed = |turn_id: u64, id: &str| super::TurnWidget {
            turn_id,
            widget: serde_json::from_value(
                json!({ "id": id, "kind": "day_plan", "title": "New", "data": {} }),
            )
            .unwrap(),
        };
        super::put_in_place(
            &mut thread,
            &[changed(7, "plan"), changed(6, "lights"), changed(5, "plan")],
        );
        let titles: Vec<_> = thread
            .turns
            .iter()
            .flat_map(|turn| turn.widgets.iter().map(|widget| widget.title.as_str()))
            .collect();
        assert_eq!(titles, ["Old", "New"]);
    }

    #[test]
    fn only_a_card_that_was_shown_otherwise_is_shown_again() {
        let shown = thread_with_plans(&[6, 7]);
        let mut stored = thread_with_plans(&[6, 7, 8]);
        assert!(super::changed_cards(&shown, &stored).is_empty());
        stored.turns[0].widgets[0].view = Some(json!({ "state": "done" }));
        stored.turns[2].widgets[0].view = Some(json!({ "state": "done" }));
        let changed = super::changed_cards(&shown, &stored);
        let turns: Vec<_> = changed.iter().map(|card| card.turn_id).collect();
        assert_eq!(turns, [6]);
        assert_eq!(changed[0].widget, stored.turns[0].widgets[0]);
    }

    #[test]
    fn detach_active_stream_aborts_reader_and_unregisters_handler_for_any_stream() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let join = rt.spawn(async move {
            let _keep = tx;
            std::future::pending::<()>().await;
        });
        let seq = super::register_stream_handler(|_| {});
        let app_state = AppState {
            cli: Cli::try_parse_from(["hey-computer-viewer"]).unwrap(),
            config: Config::default(),
            state_dir: None,
            socket: None,
            transport: None,
            vault: None,
            skills_dir: None,
            assets_dir: PathBuf::new(),
            active_thread: RefCell::new(super::loader::empty_thread(false)),
            latest_turn_id: Cell::new(Some(42)),
            active_conversation_id: Cell::new(Some(42)),
            active_stream_abort: RefCell::new(Some(join.abort_handle())),
            active_stream_seq: Cell::new(seq),
            active_schedule_target: RefCell::new(None),
            active_project_slug: RefCell::new(None),
            last_view_state: RefCell::new(ViewerResumeState::default()),
            hidden_turn_cache: RefCell::new(HashMap::new()),
            last_persisted_state: RefCell::new(None),
            pending_persist: RefCell::new(None),
            persist_in_flight: Cell::new(false),
            history_search_gen: Cell::new(0),
            thread_load_gen: Cell::new(0),
            startup_deferred_schedules: false,
            startup_deferred_projects: false,
            startup_deferred_history: false,
            initial_system_dark: false,
            boot_json: "{}".to_string(),
            initial_palette: None,
            theme_monitors: RefCell::new(vec![]),
            tts_cancel: RefCell::new(None),
            tts_gen: Cell::new(0),
            clipboard_workers: RefCell::new(vec![]),
            active_print_op: RefCell::new(None),
            exported_paths: RefCell::new(super::HashSet::new()),
            exported_dirs: RefCell::new(super::HashSet::new()),
            exported_text_cache: RefCell::new(HashMap::new()),
            app_id: super::DEFAULT_APP_ID.to_string(),
            external_editor_active: Cell::new(false),
            instance_handle: None,
            focus_rx: RefCell::new(None),
        };

        super::detach_active_stream(&app_state);
        assert!(app_state.active_stream_abort.borrow().is_none());
        assert_eq!(app_state.active_stream_seq.get(), 0);
        // Handler was unregistered from thread-local map.
        super::STREAM_HANDLERS.with(|map| {
            assert!(!map.borrow().contains_key(&seq));
        });
        // Aborted task dropped its resources (closing any underlying socket without sending Cancel).
        rt.block_on(async {
            let err = join.await.unwrap_err();
            assert!(err.is_cancelled());
            assert!(rx.await.is_err());
        });
    }

    #[test]
    fn viewer_js_escape_handler_never_cancels_threads() {
        let js = include_str!("../../assets/viewer.js");
        let esc_start = js
            .find("if (ev.key === \"Escape\")")
            .expect("global Escape handler present");
        let global_esc = &js[esc_start..];
        let esc_block_start = global_esc
            .find("/* Exact 5-step Escape precedence chain */")
            .expect("5-step Escape precedence block present");
        let esc_section = &global_esc[esc_block_start..];
        let next_key_check = esc_section
            .find("const lowerKey =")
            .expect("end of Escape handler");
        let escape_body = &esc_section[..next_key_check];
        assert!(
            escape_body.contains("hostCloseWindow()"),
            "Step 5 of Escape must close the window"
        );
        assert!(
            !escape_body.contains("hostCancelThread") && !escape_body.contains("cancel_thread"),
            "Escape handler must NEVER send cancel_thread"
        );
    }

    #[test]
    fn incoming_send_to_remarkable_parses_snake_and_camel_request_ids() {
        let snake = json!({
            "type": "send_to_remarkable",
            "url": "https://example.org/weekend-essay",
            "title": "Weekend Essay",
            "request_id": "rm-1"
        });
        let msg_snake: super::IncomingMessage =
            serde_json::from_value(snake).expect("parse snake_case send_to_remarkable");
        assert_eq!(msg_snake.msg_type, "send_to_remarkable");
        assert_eq!(
            msg_snake.url.as_deref(),
            Some("https://example.org/weekend-essay")
        );
        assert_eq!(msg_snake.title.as_deref(), Some("Weekend Essay"));
        assert_eq!(msg_snake.request_id.as_deref(), Some("rm-1"));

        let camel = json!({
            "type": "send_to_remarkable",
            "url": "https://example.org/news-item",
            "requestId": "rm-2"
        });
        let msg_camel: super::IncomingMessage =
            serde_json::from_value(camel).expect("parse camelCase send_to_remarkable");
        assert_eq!(msg_camel.msg_type, "send_to_remarkable");
        assert_eq!(
            msg_camel.url.as_deref(),
            Some("https://example.org/news-item")
        );
        assert_eq!(msg_camel.title, None);
        assert_eq!(msg_camel.request_id.as_deref(), Some("rm-2"));
    }

    #[test]
    fn resolves_local_images_strictly_and_blocks_non_images_and_traversals() {
        let root = temp_test_dir("local-images");
        let home = root.join("home");
        let vault = root.join("vault");
        let attachments = vault.join("attachments");
        std::fs::create_dir_all(home.join("Pictures")).unwrap();
        std::fs::create_dir_all(&attachments).unwrap();

        let abs_png = root.join("my chart.png");
        let home_svg = home.join("Pictures/diag.svg");
        let vault_webp = attachments.join("shot.webp");
        let secret_txt = root.join("secret.txt");
        std::fs::write(&abs_png, b"\x89PNG\r\n\x1a\n").unwrap();
        std::fs::write(&home_svg, b"<svg/>").unwrap();
        std::fs::write(&vault_webp, b"RIFF").unwrap();
        std::fs::write(&secret_txt, b"top-secret").unwrap();

        // Symlink pretending to be a PNG pointing to a non-image file.
        let evil_link = root.join("evil.png");
        let _ = std::os::unix::fs::symlink(&secret_txt, &evil_link);

        // URI parsing (percent-encoded query parameter & spaces/Unicode).
        assert_eq!(
            super::parse_hc_local_image_uri("hc://local/file?path=%2Ftmp%2Fmy%20chart.png")
                .as_deref(),
            Some("/tmp/my chart.png")
        );
        assert_eq!(
            super::parse_hc_local_image_uri("hc://local/file?path=~%2FPictures%2F%CF%80.svg")
                .as_deref(),
            Some("~/Pictures/π.svg")
        );
        assert!(super::parse_hc_local_image_uri("hc://app/viewer.css").is_none());

        // Absolute path.
        let (p_abs, m_abs) =
            super::resolve_local_image_path(abs_png.to_str().unwrap(), Some(&vault), Some(&home))
                .expect("abs png");
        assert_eq!(p_abs, std::fs::canonicalize(&abs_png).unwrap());
        assert_eq!(m_abs, "image/png");

        // `file://` URI with percent-encoded space.
        let file_uri = format!("file://{}", abs_png.to_str().unwrap().replace(' ', "%20"));
        let (p_file, m_file) =
            super::resolve_local_image_path(&file_uri, Some(&vault), Some(&home))
                .expect("file:// png");
        assert_eq!(p_file, std::fs::canonicalize(&abs_png).unwrap());
        assert_eq!(m_file, "image/png");

        // Tilde path `~/...`.
        let (p_home, m_home) =
            super::resolve_local_image_path("~/Pictures/diag.svg", Some(&vault), Some(&home))
                .expect("home svg");
        assert_eq!(p_home, std::fs::canonicalize(&home_svg).unwrap());
        assert_eq!(m_home, "image/svg+xml");

        // Relative path inside vault.
        let (p_rel, m_rel) =
            super::resolve_local_image_path("attachments/shot.webp", Some(&vault), Some(&home))
                .expect("vault webp");
        assert_eq!(p_rel, std::fs::canonicalize(&vault_webp).unwrap());
        assert_eq!(m_rel, "image/webp");

        // Reject non-image files, symlinks to non-images, and `..` traversal out of vault.
        assert!(
            super::resolve_local_image_path(
                secret_txt.to_str().unwrap(),
                Some(&vault),
                Some(&home)
            )
            .is_none()
        );
        assert!(
            super::resolve_local_image_path("/etc/passwd", Some(&vault), Some(&home)).is_none()
        );
        assert!(
            super::resolve_local_image_path(evil_link.to_str().unwrap(), Some(&vault), Some(&home))
                .is_none()
        );
        assert!(
            super::resolve_local_image_path("../my chart.png", Some(&vault), Some(&home)).is_none()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shell_html_sets_strict_csp_nonced_scripts_and_json_boot_block() {
        let html = hey_computer::viewer_core::build_shell_html_with_nonce(
            r#"{"theme":"auto"}"#,
            "auto",
            "dark",
            true,
            None,
            false,
            "deadbeef01234567",
        );
        assert!(html.contains(r#"<meta http-equiv="Content-Security-Policy""#));
        assert!(html.contains("default-src 'none'"));
        assert!(html.contains("script-src 'self' hc://app 'nonce-deadbeef01234567'"));
        assert!(html.contains("img-src 'self' hc://app hc://local data: https: http:"));
        assert!(html.contains("connect-src 'none'"));
        assert!(html.contains("object-src 'none'"));
        assert!(html.contains("base-uri 'none'"));
        assert!(html.contains("form-action 'none'"));
        assert!(html.contains("frame-src about: data:"));
        // Extract script-src directive and ensure `'unsafe-inline'` is absent.
        let script_src_start = html.find("script-src ").expect("script-src directive");
        let script_src_end = html[script_src_start..]
            .find(';')
            .map(|i| script_src_start + i)
            .expect("script-src terminator");
        assert!(
            !html[script_src_start..script_src_end].contains("'unsafe-inline'"),
            "script-src must never allow unsafe-inline"
        );
        assert!(
            html.contains(
                r#"<script type="application/json" id="hc-boot-data">{"theme":"auto"}</script>"#
            ),
            "boot JSON must live in non-executable application/json script block"
        );
        assert!(
            html.contains("<title>Hey Computer</title>"),
            "shell HTML title must use canonical Hey Computer brand"
        );
        assert!(
            html.contains(r#"<script type="application/json" id="hc-copy">"#),
            "shared copy JSON must be embedded alongside boot JSON"
        );
        assert!(
            !html.contains("window.__HC_BOOT__ ="),
            "must not emit executable inline boot script"
        );

        let a = build_shell_html("{}", "auto", "light", false, None, false);
        let b = build_shell_html("{}", "auto", "light", false, None, false);
        assert_ne!(a, b, "each shell load should generate a fresh random nonce");
    }

    #[test]
    fn ipc_bridge_requires_valid_per_session_token_and_top_frame_only() {
        let token = super::generate_random_hex_token(32);
        assert_eq!(token.len(), 64);

        let bridge = super::build_start_bridge_js(&token);
        assert!(bridge.contains(&token));
        assert!(!bridge.contains("__HC_IPC_TOKEN__"));

        let valid_envelope = json!({
            "token": token,
            "payload": { "type": "copy", "text": "hello" }
        })
        .to_string();
        let msg = super::verify_ipc_envelope(&valid_envelope, &token).expect("accept valid token");
        assert_eq!(msg.msg_type, "copy");
        assert_eq!(msg.text.as_deref(), Some("hello"));

        // Direct raw payload from an iframe without the top-frame bridge token is rejected.
        let forged_raw = json!({ "type": "run_code", "code": "id", "lang": "sh" }).to_string();
        assert_eq!(
            super::verify_ipc_envelope(&forged_raw, &token).unwrap_err(),
            super::IpcEnvelopeError::InvalidEnvelopeOrToken
        );

        // Wrong token or empty expected token is rejected.
        let wrong_token = json!({
            "token": "0".repeat(64),
            "payload": { "type": "run_code", "code": "id", "lang": "sh" }
        })
        .to_string();
        assert_eq!(
            super::verify_ipc_envelope(&wrong_token, &token).unwrap_err(),
            super::IpcEnvelopeError::InvalidEnvelopeOrToken
        );
        assert_eq!(
            super::verify_ipc_envelope(&valid_envelope, "").unwrap_err(),
            super::IpcEnvelopeError::InvalidEnvelopeOrToken
        );

        // Static check: bridge injection is strictly TopFrame and custom_html uses sandboxed iframe.
        let mod_src = include_str!("mod.rs");
        let prod_src = mod_src
            .split_once("#[cfg(test)]")
            .map(|(head, _)| head)
            .unwrap_or(mod_src);
        assert!(prod_src.contains("UserContentInjectedFrames::TopFrame"));
        assert!(!prod_src.contains("UserContentInjectedFrames::AllFrames"));

        let widgets_js = include_str!("../../assets/widgets.js");
        let viewer_js = include_str!("../../assets/viewer.js");
        assert!(
            !widgets_js.contains("function activateEmbeddedScripts"),
            "custom_html must not execute embedded scripts in top document"
        );
        assert!(
            !widgets_js.contains("host.innerHTML = data.html"),
            "custom_html must not inject raw HTML into top document"
        );
        assert!(
            widgets_js.contains(r#"iframe.setAttribute("sandbox", "allow-scripts")"#),
            "custom_html iframe must be sandboxed with allow-scripts only"
        );
        // Ensure no quoted sandbox token ever grants allow-same-origin.
        assert!(
            !widgets_js.contains(r#""allow-same-origin""#)
                && !widgets_js.contains("allow-scripts allow-same-origin")
                && !widgets_js.contains("allow-same-origin allow-scripts"),
            "custom_html iframe must never grant allow-same-origin"
        );
        assert!(widgets_js.contains(r#"if (ev.origin !== "null") return;"#));
        assert!(widgets_js.contains("if (ev.source !== entry.iframe.contentWindow) continue;"));

        // Verify all viewer JS scripts (and the generated srcdoc bridge shim)
        // parse cleanly in JavaScriptCore without executing them.
        let jsc_ctx = webkit6::javascriptcore::Context::new();
        for (name, src) in [
            ("start_bridge.js", bridge.as_str()),
            ("widgets.js", widgets_js),
            ("viewer.js", viewer_js),
        ] {
            let quoted = serde_json::to_string(src).expect("quote JS source");
            let _ = jsc_ctx.evaluate(&format!("new Function({quoted});"));
            let exc = jsc_ctx.exception();
            assert!(
                exc.is_none(),
                "{name} failed JSC syntax check: {:?}",
                exc.and_then(|e| e.message())
            );
        }
        let bridge_fn_start = widgets_js
            .find("function buildCustomWidgetBridgeScript()")
            .expect("buildCustomWidgetBridgeScript present");
        let bridge_fn_end = widgets_js[bridge_fn_start..]
            .find("function buildCustomWidgetSrcdoc(")
            .map(|i| bridge_fn_start + i)
            .expect("end of buildCustomWidgetBridgeScript");
        let bridge_eval = format!(
            "const CUSTOM_WIDGET_MIN_HEIGHT = 48, CUSTOM_WIDGET_MAX_HEIGHT = 2400, CUSTOM_WIDGET_MAX_PROMPT_CHARS = 8192;\n{}\nnew Function(buildCustomWidgetBridgeScript());",
            &widgets_js[bridge_fn_start..bridge_fn_end]
        );
        let _ = jsc_ctx.evaluate(&bridge_eval);
        let exc = jsc_ctx.exception();
        assert!(
            exc.is_none(),
            "generated srcdoc bridge script failed JSC syntax check: {:?}",
            exc.and_then(|e| e.message())
        );
    }

    /// The function of `viewer.js` itself, on a root element that only has a style.
    #[test]
    fn a_new_wallpaper_replaces_the_material_roles_and_nothing_else() {
        use serde_json::Value;

        let viewer_js = include_str!("../../assets/viewer.js");
        let start = viewer_js
            .find("function applyMaterialRoles(")
            .expect("applyMaterialRoles is in viewer.js");
        let end = start
            + viewer_js[start..]
                .find("\n  function ")
                .expect("a function after it");
        let palette = |json: &str| super::palette::parse_palette_json(json).expect("a palette");
        let before = palette(r##"{"primary_hex":"#205EA6"}"##);
        let after = palette(r##"{"primary_hex":"#AF3029"}"##);

        let ctx = webkit6::javascriptcore::Context::new();
        let run = |code: &str| {
            let value = ctx.evaluate(code);
            let failed = ctx.exception().map(|e| e.message());
            assert!(failed.is_none(), "{failed:?} in {code}");
            value
                .and_then(|value| value.to_json(0))
                .map(|json| serde_json::from_str::<Value>(&json).expect("JSON"))
        };
        run("const set = new Map([['--primary-light', '1, 2, 3']]);
             const style = {
               [Symbol.iterator]: () => set.keys(),
               setProperty: (name, value) => { set.set(name, value); },
               removeProperty: (name) => { set.delete(name); },
             };
             const document = { documentElement: { style } };");
        run(&viewer_js[start..end]);
        let apply = |material: Value| {
            run(&format!("applyMaterialRoles({material});"));
            run("Object.fromEntries(set)").expect("the style")
        };

        let roles = |pal: &super::WallpaperPalette| {
            let mut event = super::palette_changed_event(pal);
            assert_eq!(event["type"], "palette_changed");
            let material = event["material"].take();
            let mut expected: serde_json::Map<String, Value> = pal
                .material_roles()
                .into_iter()
                .map(|(name, value)| (name.to_string(), value.into()))
                .collect();
            assert_eq!(material, Value::Object(expected.clone()));
            expected.insert("--primary-light".into(), "1, 2, 3".into());
            (material, Value::Object(expected))
        };
        for pal in [&before, &after] {
            let (material, expected) = roles(pal);
            assert_eq!(apply(material), expected);
        }

        // A role that an event leaves out must not stay from the wallpaper before it, and what
        // is no role is not taken.
        let left = json!({ "--primary-light": "1, 2, 3" });
        assert_eq!(apply(json!({ "color": "red" })), left);
        apply(roles(&before).0);
        assert_eq!(apply(Value::Null), left);
    }

    #[test]
    fn snippet_runner_enforces_deny_list_preview_and_no_new_privs() {
        let deny = vec![
            "sudo".to_string(),
            "nixos-rebuild".to_string(),
            "systemd-run".to_string(),
        ];
        assert_eq!(
            super::check_snippet_denied(&deny, "sudo id", "sh").as_deref(),
            Some("sudo")
        );
        assert_eq!(
            super::check_snippet_denied(&deny, "echo hi\nenv FOO=1 sudo whoami", "bash").as_deref(),
            Some("sudo")
        );
        assert_eq!(
            super::check_snippet_denied(&deny, "echo $(nixos-rebuild switch)", "sh").as_deref(),
            Some("nixos-rebuild")
        );
        assert_eq!(
            super::check_snippet_denied(&deny, "systemd-run --user id", "sh").as_deref(),
            Some("systemd-run")
        );
        assert_eq!(
            super::check_snippet_denied(&["python3".to_string()], "print(1)", "python").as_deref(),
            Some("python3")
        );
        assert!(super::check_snippet_denied(&deny, "printf 'safe'", "sh").is_none());

        let (heading, detail) =
            super::format_snippet_confirm_preview("echo hello\necho world", "bash");
        assert_eq!(heading, "Run bash snippet?");
        assert_eq!(detail, "echo hello\necho world");

        let long_code = (0..30)
            .map(|i| format!("echo line-{i} {}", "x".repeat(200)))
            .collect::<Vec<_>>()
            .join("\n");
        let (_, whole) = super::format_snippet_confirm_preview(&long_code, "sh");
        assert_eq!(whole, long_code);

        // Verify PR_SET_NO_NEW_PRIVS is active inside the spawned child process.
        let nnp = execute_snippet_with_timeout(
            "grep '^NoNewPrivs:' /proc/self/status",
            "sh",
            Duration::from_secs(5),
        );
        assert_eq!(nnp.exit_code, 0, "stderr: {}", nnp.stderr);
        assert!(
            nnp.stdout.trim().ends_with('1'),
            "expected NoNewPrivs: 1, got: {:?}",
            nnp.stdout
        );
    }

    #[test]
    fn approve_distill_changes_strictly_allowlists_configured_memory_paths() {
        let dir = temp_test_dir("distill-allowlist");
        let vault_dir = dir.join("vault");
        let state_dir = dir.join("state");
        let outside_dir = dir.join("outside");
        std::fs::create_dir_all(&vault_dir).unwrap();
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();

        let primary_mem = dir.join("primary-memory.md");
        let extra_mem = dir.join("extra-memory.md");
        let default_state_mem = state_dir.join("memory.md");
        let arbitrary_file = outside_dir.join(".bashrc");
        std::fs::write(&arbitrary_file, "# original\n").unwrap();

        let mut cfg = Config {
            state_dir: state_dir.clone(),
            ..Config::default()
        };
        cfg.instructions.vault = vault_dir.clone();
        cfg.instructions.memory_file = primary_mem.clone();
        cfg.instructions.memory_files = vec![extra_mem.clone()];
        cfg.instructions.memory_max_chars = 2000;

        let hunk = json!([{
            "id": "h1",
            "kind": "add",
            "section": "## Notes",
            "after": "- verified entry"
        }]);

        // 1. Rejects arbitrary user files outside configured memory paths.
        for forbidden in [
            arbitrary_file.clone(),
            outside_dir.join(".ssh").join("authorized_keys"),
            state_dir.join("other.md"),
            state_dir
                .join("projects")
                .join("demo-proj")
                .join("agent.toml"),
            state_dir
                .join("projects")
                .join("demo-proj")
                .join("..")
                .join("..")
                .join("outside")
                .join(".bashrc"),
        ] {
            let err = approve_distill_changes(
                &cfg,
                Some(&state_dir),
                None,
                &json!({ "targetFile": forbidden, "hunks": hunk }),
                None,
            );
            assert!(
                err.is_err(),
                "must reject non-allowlisted target {}",
                forbidden.display()
            );
        }
        assert_eq!(
            std::fs::read_to_string(&arbitrary_file).unwrap(),
            "# original\n",
            "arbitrary file must remain untouched"
        );

        // 2. Rejects symlinked memory file pointing outside allowlist.
        let symlink_mem = state_dir.join("memory.md");
        std::os::unix::fs::symlink(&arbitrary_file, &symlink_mem).unwrap();
        assert!(
            approve_distill_changes(
                &cfg,
                Some(&state_dir),
                None,
                &json!({ "targetFile": symlink_mem, "hunks": hunk }),
                None,
            )
            .is_err(),
            "must refuse symlink at <state_dir>/memory.md"
        );
        std::fs::remove_file(&symlink_mem).unwrap();

        // 3. Rejects symlinked project directory escaping <state_dir>/projects/.
        let projects_dir = state_dir.join("projects");
        std::fs::create_dir_all(&projects_dir).unwrap();
        let symlink_proj = projects_dir.join("evil-proj");
        std::os::unix::fs::symlink(&outside_dir, &symlink_proj).unwrap();
        assert!(
            approve_distill_changes(
                &cfg,
                Some(&state_dir),
                None,
                &json!({ "targetFile": symlink_proj.join("memory.md"), "hunks": hunk }),
                None,
            )
            .is_err(),
            "must refuse symlinked project directory"
        );

        // 4. Rejects read-only store/secret paths even if configured.
        let mut ro_cfg = cfg.clone();
        ro_cfg.instructions.memory_file = PathBuf::from("/nix/store/fake-memory.md");
        assert!(
            approve_distill_changes(
                &ro_cfg,
                Some(&state_dir),
                None,
                &json!({ "targetFile": "/nix/store/fake-memory.md", "hunks": hunk }),
                None,
            )
            .is_err()
        );

        // 5. Fails closed when no memory files are configured and state_dir is None.
        let empty_cfg = Config::default();
        assert!(
            approve_distill_changes(
                &empty_cfg,
                None,
                None,
                &json!({ "targetFile": arbitrary_file, "hunks": hunk }),
                None,
            )
            .is_err()
        );

        // 6. Accepts all four allowlisted targets: memory_file, memory_files,
        //    <state_dir>/memory.md, and <state_dir>/projects/<slug>/memory.md.
        for allowed in [
            primary_mem.clone(),
            extra_mem.clone(),
            default_state_mem.clone(),
            state_dir
                .join("projects")
                .join("valid-proj")
                .join("memory.md"),
        ] {
            let res = approve_distill_changes(
                &cfg,
                Some(&state_dir),
                None,
                &json!({ "targetFile": allowed, "hunks": hunk }),
                None,
            );
            assert!(
                res.is_ok(),
                "expected allowlisted path {} to succeed: {:?}",
                allowed.display(),
                res
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn journal_task_prepend_preserves_yaml_frontmatter_and_targets_personal_or_requested_section() {
        // 1. Frontmatter-only note (with YAML comment that looks like `# ` heading).
        let fm_only = "---\njournal: Journal\n# comment inside yaml\ndate: 2026-12-07\n---\n";
        assert_eq!(
            insert_journal_task_prepend(fm_only, "Buy coffee beans"),
            "---\njournal: Journal\n# comment inside yaml\ndate: 2026-12-07\n---\n\n- [ ] Buy coffee beans\n"
        );

        // Frontmatter without trailing newline.
        let fm_no_nl = "---\njournal: Journal\n---";
        assert_eq!(
            insert_journal_task_prepend(fm_no_nl, "Water plants"),
            "---\njournal: Journal\n---\n\n- [ ] Water plants\n"
        );

        // 2. Frontmatter + plain prose (no heading, no tasks yet).
        let fm_prose = "---\njournal: Journal\n---\n\nQuiet morning reflection.\n";
        assert_eq!(
            insert_journal_task_prepend(fm_prose, "Book dentist"),
            "---\njournal: Journal\n---\n\n- [ ] Book dentist\n\nQuiet morning reflection.\n"
        );

        // 3. Frontmatter + `# ` heading (no tasks yet).
        let fm_heading = "---\njournal: Journal\n---\n\n# 2026-12-07\n\nMorning notes.\n";
        assert_eq!(
            insert_journal_task_prepend(fm_heading, "Stretch"),
            "---\njournal: Journal\n---\n\n# 2026-12-07\n\n- [ ] Stretch\n\nMorning notes.\n"
        );

        // 4. 6-section layout where `## Work (MCP)` and `## Personal` are populated:
        // default prepend targets `## Personal`, NOT `## Work (MCP)`.
        let six_section_populated = "\
---
journal: Journal
date: 2026-12-07
---

## Work (MCP)
- [ ] Review MR !101

## Work (Other)
- [ ] Sync with design

## Personal
- [ ] Call pharmacy

## Side Projects

## Errands

## Reading
- [ ] Finish essay
";
        let updated_personal =
            insert_journal_task_prepend(six_section_populated, "Renew library card");
        assert_eq!(
            updated_personal,
            "\
---
journal: Journal
date: 2026-12-07
---

## Work (MCP)
- [ ] Review MR !101

## Work (Other)
- [ ] Sync with design

## Personal
- [ ] Renew library card
- [ ] Call pharmacy

## Side Projects

## Errands

## Reading
- [ ] Finish essay
"
        );

        // 5. 6-section layout where `## Personal` is empty (followed by another section).
        let six_section_empty_personal = "\
---
journal: Journal
---

## Work (MCP)
- [ ] Review MR !101

## Personal

## Reading
- [ ] Finish essay
";
        assert_eq!(
            insert_journal_task_prepend(six_section_empty_personal, "Pick up parcel"),
            "\
---
journal: Journal
---

## Work (MCP)
- [ ] Review MR !101

## Personal
- [ ] Pick up parcel

## Reading
- [ ] Finish essay
"
        );

        // Empty `## Personal` at EOF.
        let empty_personal_eof =
            "---\njournal: Journal\n---\n\n## Work (MCP)\n- [ ] Ship fix\n\n## Personal\n";
        assert_eq!(
            insert_journal_task_prepend(empty_personal_eof, "Cook dinner"),
            "---\njournal: Journal\n---\n\n## Work (MCP)\n- [ ] Ship fix\n\n## Personal\n- [ ] Cook dinner\n"
        );

        // 6. Caller-specified section overrides default `## Personal`.
        assert_eq!(
            insert_journal_task_prepend_in_section(
                six_section_populated,
                "Check CI flake",
                Some("Work (MCP)"),
            ),
            "\
---
journal: Journal
date: 2026-12-07
---

## Work (MCP)
- [ ] Check CI flake
- [ ] Review MR !101

## Work (Other)
- [ ] Sync with design

## Personal
- [ ] Call pharmacy

## Side Projects

## Errands

## Reading
- [ ] Finish essay
"
        );
        assert_eq!(
            insert_journal_task_prepend_in_section(
                six_section_populated,
                "Audit flake inputs",
                Some("## Side Projects"),
            ),
            "\
---
journal: Journal
date: 2026-12-07
---

## Work (MCP)
- [ ] Review MR !101

## Work (Other)
- [ ] Sync with design

## Personal
- [ ] Call pharmacy

## Side Projects
- [ ] Audit flake inputs

## Errands

## Reading
- [ ] Finish essay
"
        );

        // 7. End-to-end `save_to_vault` writes into the target section on disk.
        let dir = temp_test_dir("vault-sections");
        let journal_dir = dir.join("Journal");
        std::fs::create_dir_all(&journal_dir).unwrap();
        let note_path = journal_dir.join(format!("{}.md", hey_computer::store::local_today_ymd()));
        std::fs::write(&note_path, six_section_empty_personal).unwrap();

        let out = save_to_vault(Some(&dir), "prepend_task", "Journal", "Order tea", None)
            .expect("save task to personal section");
        assert!(out.saved);
        let disk = std::fs::read_to_string(&note_path).unwrap();
        assert!(disk.starts_with("---\njournal: Journal\n---\n"));
        assert!(disk.contains("## Personal\n- [ ] Order tea\n"));
        assert!(!disk.contains("## Work (MCP)\n- [ ] Order tea"));

        let out_work = save_to_vault(
            Some(&dir),
            "prepend_task",
            "Journal",
            "Triage alert",
            Some("Work (MCP)"),
        )
        .expect("save task to explicit Work (MCP) section");
        assert!(out_work.saved);
        let disk2 = std::fs::read_to_string(&note_path).unwrap();
        assert!(disk2.contains("## Work (MCP)\n- [ ] Triage alert\n- [ ] Review MR !101\n"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overlay_live_active_thread_statuses_applies_waiting_coding_and_preserves_queued() {
        use super::loader::{ViewerActiveThread, ViewerHistoryFeed};
        use hey_computer::protocol::{
            ActiveThreadSummary, PendingQuestion, QuestionKind, ThreadRunState,
        };
        use hey_computer::viewer_core::overlay_live_active_thread_statuses;

        let make_entry = |turn_id: u64, conversation_id: u64, status: &str| ViewerActiveThread {
            id: format!("turn-{turn_id}"),
            turn_id,
            conversation_id,
            lane: "thread".to_string(),
            status: status.to_string(),
            profile: "deep".to_string(),
            project_slug: None,
            elapsed_secs: 12,
            title: format!("Turn {turn_id}"),
            request: format!("Request {turn_id}"),
            latest_status: None,
            pending_question: None,
            created_at: "2026-12-07 15:00".to_string(),
            is_stt: false,
        };

        let mut feed = ViewerHistoryFeed {
            active_threads: vec![
                make_entry(10, 10, "running"),
                make_entry(11, 10, "queued"),
                make_entry(20, 20, "running"),
            ],
            items: Vec::new(),
        };

        let live = vec![
            ActiveThreadSummary {
                conversation_id: 10,
                turn_id: 10,
                status: ThreadRunState::WaitingCoding,
                profile: Some("deep".to_string()),
                project_slug: None,
                title: "Turn 10".to_string(),
                latest_status: Some("Waiting for coding session s-1…".to_string()),
                pending_question: None,
                elapsed_secs: 15.0,
                queued_followups: 1,
            },
            ActiveThreadSummary {
                conversation_id: 20,
                turn_id: 999,
                status: ThreadRunState::NeedsAttention,
                profile: Some("deep".to_string()),
                project_slug: None,
                title: "Turn 20".to_string(),
                latest_status: Some("Needs your input".to_string()),
                pending_question: Some(PendingQuestion {
                    question: "Ship it?".to_string(),
                    kind: QuestionKind::YesNo,
                    asked_at_ms: 1_700_000_000_000,
                }),
                elapsed_secs: 5.0,
                queued_followups: 0,
            },
        ];

        overlay_live_active_thread_statuses(&mut feed, &live);

        assert_eq!(feed.active_threads.len(), 3);
        assert_eq!(feed.active_threads[0].turn_id, 20);
        assert_eq!(feed.active_threads[0].status, "needs_attention");
        assert_eq!(
            feed.active_threads[0]
                .pending_question
                .as_ref()
                .map(|q| q.question.as_str()),
            Some("Ship it?")
        );
        assert_eq!(feed.active_threads[1].turn_id, 10);
        assert_eq!(feed.active_threads[1].status, "waiting_coding");
        assert_eq!(
            feed.active_threads[1].latest_status.as_deref(),
            Some("Waiting for coding session s-1…")
        );
        assert_eq!(feed.active_threads[2].turn_id, 11);
        assert_eq!(feed.active_threads[2].status, "queued");
    }

    #[test]
    fn query_live_active_threads_reads_daemon_status_and_handles_offline_socket() {
        use hey_computer::protocol::{
            ActiveThreadSummary, AgentState, Reply, Request, Status, ThreadRunState,
        };
        use hey_computer::viewer_core::query_live_active_threads;
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;

        let dir = temp_test_dir("live-status");
        let missing = dir.join("does-not-exist.sock");
        assert!(query_live_active_threads(Some(&missing)).is_empty());
        assert!(query_live_active_threads(None).is_empty());

        let sock = dir.join("daemon.sock");
        let listener = UnixListener::bind(&sock).expect("bind mock daemon socket");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept viewer status query");
            let mut req_line = String::new();
            {
                let mut reader = BufReader::new(&stream);
                reader.read_line(&mut req_line).expect("read request line");
            }
            let req: Request = serde_json::from_str(req_line.trim()).expect("parse Request");
            assert_eq!(req, Request::Status);

            let reply = Reply::Status(Status {
                agent: AgentState::Ready,
                active_threads: vec![ActiveThreadSummary {
                    conversation_id: 42,
                    turn_id: 42,
                    status: ThreadRunState::WaitingCoding,
                    profile: Some("deep".to_string()),
                    project_slug: Some("demo".to_string()),
                    title: "Refactor auth".to_string(),
                    latest_status: Some("Waiting for coding session c-1…".to_string()),
                    pending_question: None,
                    elapsed_secs: 30.0,
                    queued_followups: 0,
                }],
                queued_threads: 0,
                needs_attention_count: 0,
                handled: 3,
                speak: false,
                speaking: false,
                speaking_turn_id: None,
                running_schedules: Vec::new(),
                mcp_oauth_warnings: Vec::new(),
            });
            let mut out = hey_computer::protocol::encode(&reply);
            out.push('\n');
            stream
                .write_all(out.as_bytes())
                .expect("write status reply");
        });

        let active = query_live_active_threads(Some(&sock));
        server.join().expect("join mock daemon thread");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(active.len(), 1);
        assert_eq!(active[0].turn_id, 42);
        assert_eq!(active[0].status, ThreadRunState::WaitingCoding);
    }

    #[test]
    fn verify_ipc_envelope_separates_token_auth_from_payload_errors() {
        use super::{IpcEnvelopeError, verify_ipc_envelope};

        let token = "tok_test_abc123";

        // Invalid token + malformed payload must fail at TokenProbe (never InvalidPayload).
        let bad_token_bad_payload = json!({
            "token": "wrong-token",
            "payload": { "type": "export_answer", "turnIndex": "not-a-number" }
        })
        .to_string();
        assert_eq!(
            verify_ipc_envelope(&bad_token_bad_payload, token).unwrap_err(),
            IpcEnvelopeError::InvalidEnvelopeOrToken
        );

        // Valid token with JSON-escaped characters works with TokenProbe Cow<'a, str>.
        let escaped_token = "tok\"quote\\slash";
        let escaped_env = r#"{"token":"tok\"quote\\slash","payload":{"type":"copy","text":"ok"}}"#;
        let msg = verify_ipc_envelope(escaped_env, escaped_token)
            .expect("escaped token should authenticate cleanly");
        assert_eq!(msg.msg_type, "copy");
        assert_eq!(msg.text.as_deref(), Some("ok"));

        // Valid token + missing payload key -> InvalidPayload with msg_type: None.
        let missing_payload = json!({ "token": token }).to_string();
        match verify_ipc_envelope(&missing_payload, token).unwrap_err() {
            IpcEnvelopeError::InvalidPayload(ctx) => {
                assert_eq!(ctx.msg_type, None);
                assert_eq!(ctx.request_id, None);
                assert_eq!(ctx.url, None);
                assert!(!ctx.error.is_empty());
            }
            other => panic!("expected InvalidPayload, got {other:?}"),
        }

        // Valid token + non-object payload (null, 123, []) -> InvalidPayload with msg_type: None.
        for bad_payload in [json!(null), json!(123), json!([])] {
            let env = json!({ "token": token, "payload": bad_payload }).to_string();
            match verify_ipc_envelope(&env, token).unwrap_err() {
                IpcEnvelopeError::InvalidPayload(ctx) => {
                    assert_eq!(ctx.msg_type, None);
                    assert_eq!(ctx.request_id, None);
                    assert_eq!(ctx.url, None);
                }
                other => panic!("expected InvalidPayload for {bad_payload}, got {other:?}"),
            }
        }

        // Valid token + wrong field type preserves msg_type, request_id, and url.
        let bad_export = json!({
            "token": token,
            "payload": { "type": "export_answer", "turnIndex": "bad" }
        })
        .to_string();
        match verify_ipc_envelope(&bad_export, token).unwrap_err() {
            IpcEnvelopeError::InvalidPayload(ctx) => {
                assert_eq!(ctx.msg_type.as_deref(), Some("export_answer"));
                assert_eq!(ctx.request_id, None);
                assert_eq!(ctx.url, None);
            }
            other => panic!("expected InvalidPayload, got {other:?}"),
        }

        let bad_rm = json!({
            "token": token,
            "payload": {
                "type": "send_to_remarkable",
                "requestId": "rm-9",
                "url": "https://example.org",
                "turnIndex": "bad"
            }
        })
        .to_string();
        match verify_ipc_envelope(&bad_rm, token).unwrap_err() {
            IpcEnvelopeError::InvalidPayload(ctx) => {
                assert_eq!(ctx.msg_type.as_deref(), Some("send_to_remarkable"));
                assert_eq!(ctx.request_id.as_deref(), Some("rm-9"));
                assert_eq!(ctx.url.as_deref(), Some("https://example.org"));
            }
            other => panic!("expected InvalidPayload, got {other:?}"),
        }
    }

    #[test]
    fn invalid_ipc_payload_events_routes_every_action_safely() {
        use super::{InvalidPayloadContext, invalid_ipc_payload_events};

        // send_to_remarkable -> 1 event (no double toast), preserves requestId & url.
        let rm_events = invalid_ipc_payload_events(&InvalidPayloadContext {
            msg_type: Some("send_to_remarkable".to_string()),
            request_id: Some("rm-7".to_string()),
            url: Some("https://example.org/a".to_string()),
            error: "serde err".to_string(),
        });
        assert_eq!(rm_events.len(), 1);
        assert_eq!(rm_events[0]["type"], "remarkable_result");
        assert_eq!(rm_events[0]["requestId"], "rm-7");
        assert_eq!(rm_events[0]["ok"], false);
        assert_eq!(rm_events[0]["url"], "https://example.org/a");
        assert!(
            rm_events[0]["message"]
                .as_str()
                .unwrap()
                .contains("(send_to_remarkable)")
        );

        // queue_prompt -> queue_prompt_error + error toast.
        let qp = invalid_ipc_payload_events(&InvalidPayloadContext {
            msg_type: Some("queue_prompt".to_string()),
            request_id: None,
            url: None,
            error: "err".to_string(),
        });
        assert_eq!(qp.len(), 2);
        assert_eq!(qp[0]["type"], "queue_prompt_error");
        assert_eq!(qp[1]["type"], "toast");
        assert_eq!(qp[1]["kind"], "error");

        // answer_question -> question_answer_error + error toast.
        let aq = invalid_ipc_payload_events(&InvalidPayloadContext {
            msg_type: Some("answer_question".to_string()),
            request_id: None,
            url: None,
            error: "err".to_string(),
        });
        assert_eq!(aq.len(), 2);
        assert_eq!(aq[0]["type"], "question_answer_error");
        assert_eq!(aq[1]["type"], "toast");

        // cancel_thread -> cancel_thread_error + error toast.
        let ct = invalid_ipc_payload_events(&InvalidPayloadContext {
            msg_type: Some("cancel_thread".to_string()),
            request_id: None,
            url: None,
            error: "err".to_string(),
        });
        assert_eq!(ct.len(), 2);
        assert_eq!(ct[0]["type"], "cancel_thread_error");
        assert_eq!(ct[1]["type"], "toast");

        // steer_prompt & send_prompt -> stream_error { optimisticOnly: true } + error toast.
        for ty in ["steer_prompt", "send_prompt"] {
            let evs = invalid_ipc_payload_events(&InvalidPayloadContext {
                msg_type: Some(ty.to_string()),
                request_id: None,
                url: None,
                error: "err".to_string(),
            });
            assert_eq!(evs.len(), 2);
            assert_eq!(evs[0]["type"], "stream_error");
            assert_eq!(evs[0]["optimisticOnly"], true);
            assert_eq!(evs[1]["type"], "toast");
        }

        // export_answer -> 1 event (export_failed, no double toast).
        let ex = invalid_ipc_payload_events(&InvalidPayloadContext {
            msg_type: Some("export_answer".to_string()),
            request_id: None,
            url: None,
            error: "err".to_string(),
        });
        assert_eq!(ex.len(), 1);
        assert_eq!(ex[0]["type"], "export_failed");

        // save_memory & load_memory -> memory_error + toast.
        for ty in ["save_memory", "load_memory"] {
            let evs = invalid_ipc_payload_events(&InvalidPayloadContext {
                msg_type: Some(ty.to_string()),
                request_id: None,
                url: None,
                error: "err".to_string(),
            });
            assert_eq!(evs.len(), 2);
            assert_eq!(evs[0]["type"], "memory_error");
            assert_eq!(evs[1]["type"], "toast");
        }

        // save_project_memory -> project_memory_error + toast.
        let pm = invalid_ipc_payload_events(&InvalidPayloadContext {
            msg_type: Some("save_project_memory".to_string()),
            request_id: None,
            url: None,
            error: "err".to_string(),
        });
        assert_eq!(pm.len(), 2);
        assert_eq!(pm[0]["type"], "project_memory_error");
        assert_eq!(pm[1]["type"], "toast");

        // Unknown type -> single error toast.
        let unk = invalid_ipc_payload_events(&InvalidPayloadContext {
            msg_type: Some("mystery_action".to_string()),
            request_id: None,
            url: None,
            error: "err".to_string(),
        });
        assert_eq!(unk.len(), 1);
        assert_eq!(unk[0]["type"], "toast");
        assert_eq!(
            unk[0]["message"],
            "Action failed (mystery_action): malformed IPC payload"
        );

        // None / empty / control-char-only msg_type omits parentheses cleanly.
        for raw_ty in [None, Some(""), Some("  \n\t\r  ")] {
            let evs = invalid_ipc_payload_events(&InvalidPayloadContext {
                msg_type: raw_ty.map(ToString::to_string),
                request_id: None,
                url: None,
                error: "err".to_string(),
            });
            assert_eq!(evs.len(), 1);
            assert_eq!(evs[0]["message"], "Action failed: malformed IPC payload");
        }

        // Control chars stripped and multi-byte UTF-8 truncated safely without panic.
        let long_utf8 = format!("héllo\n\x07{}", "🚀".repeat(60));
        let utf8_evs = invalid_ipc_payload_events(&InvalidPayloadContext {
            msg_type: Some(long_utf8),
            request_id: None,
            url: None,
            error: "err".to_string(),
        });
        let msg = utf8_evs[0]["message"].as_str().unwrap();
        assert!(!msg.contains('\n'));
        assert!(!msg.contains('\x07'));
        assert!(msg.starts_with("Action failed (héllo"));
    }

    #[test]
    fn verify_ipc_envelope_handles_duplicate_camel_and_snake_aliases() {
        use super::verify_ipc_envelope;

        let token = "tok_alias_test";
        let wrap = |payload: serde_json::Value| {
            json!({
                "token": token,
                "payload": payload,
            })
            .to_string()
        };

        // send_to_remarkable variations.
        for (payload, expected_req) in [
            (
                json!({ "type": "send_to_remarkable", "url": "https://a.org", "requestId": "rm-1" }),
                "rm-1",
            ),
            (
                json!({ "type": "send_to_remarkable", "url": "https://a.org", "request_id": "rm-2" }),
                "rm-2",
            ),
            (
                json!({ "type": "send_to_remarkable", "url": "https://a.org", "requestId": "rm-both", "request_id": "rm-both" }),
                "rm-both",
            ),
            (
                json!({ "type": "send_to_remarkable", "url": "https://a.org", "requestId": "", "request_id": "rm-3" }),
                "rm-3",
            ),
            (
                json!({ "type": "send_to_remarkable", "url": "https://a.org", "requestId": null, "request_id": "rm-4" }),
                "rm-4",
            ),
        ] {
            let msg = verify_ipc_envelope(&wrap(payload), token)
                .expect("send_to_remarkable should deserialize");
            assert_eq!(msg.msg_type, "send_to_remarkable");
            assert_eq!(msg.request_id.as_deref(), Some(expected_req));
        }

        // cancel_thread, answer_question, queue_prompt, steer_prompt variations.
        for ty in [
            "cancel_thread",
            "answer_question",
            "queue_prompt",
            "steer_prompt",
        ] {
            for payload in [
                json!({ "type": ty, "conversationId": 42 }),
                json!({ "type": ty, "conversation_id": 42 }),
                json!({ "type": ty, "conversationId": 42, "conversation_id": 42 }),
            ] {
                let msg = verify_ipc_envelope(&wrap(payload), token)
                    .unwrap_or_else(|e| panic!("{ty} should deserialize: {e:?}"));
                assert_eq!(msg.msg_type, ty);
                assert_eq!(msg.conversation_id, Some(json!(42)));
            }
        }

        // All 14 aliased fields on IncomingMessage present in both camelCase and snake_case.
        let all_aliases = json!({
            "type": "sync_active_thread",
            "turnId": 10,
            "turn_id": 99,
            "latestTurnId": 11,
            "latest_turn_id": 99,
            "replyTo": 12,
            "reply_to": 99,
            "hidePrompt": false,
            "hide_prompt": true,
            "viewMode": "thread",
            "view_mode": "legacy",
            "scheduleTarget": "morning",
            "schedule_target": "evening",
            "scrollY": 123.5,
            "scroll_y": 999.0,
            "includeAll": true,
            "include_all": false,
            "projectSlug": "alpha",
            "project_slug": "beta",
            "relPath": "docs/a.md",
            "rel_path": "docs/b.md",
            "conversationId": 77,
            "conversation_id": 88,
            "turnIndex": "",
            "turn_index": 2,
            "widgetHtmlByTurn": ["<div>a</div>", null],
            "widget_html_by_turn": ["<div>b</div>"],
            "requestId": "req-1",
            "request_id": "req-2"
        });
        let msg = verify_ipc_envelope(&wrap(all_aliases), token)
            .expect("all 14 duplicate aliases should deserialize");
        assert_eq!(msg.turn_id, Some(json!(10)));
        assert_eq!(msg.latest_turn_id, Some(json!(11)));
        assert_eq!(msg.reply_to, Some(json!(12)));
        assert!(
            !msg.hide_prompt,
            "explicit camel false must beat snake true"
        );
        assert_eq!(msg.view_mode.as_deref(), Some("thread"));
        assert_eq!(msg.schedule_target.as_deref(), Some("morning"));
        assert_eq!(msg.scroll_y, Some(123.5));
        assert!(msg.include_all);
        assert_eq!(msg.project_slug.as_deref(), Some("alpha"));
        assert_eq!(msg.rel_path.as_deref(), Some("docs/a.md"));
        assert_eq!(msg.conversation_id, Some(json!(77)));
        assert_eq!(msg.turn_index, Some(2));
        assert_eq!(
            msg.widget_html_by_turn,
            Some(vec![Some("<div>a</div>".to_string()), None])
        );
        assert_eq!(msg.request_id.as_deref(), Some("req-1"));

        // Both-null on bool fields defaults cleanly to false.
        let both_null_bools = json!({
            "type": "send_prompt",
            "hidePrompt": null,
            "hide_prompt": null,
            "includeAll": null,
            "include_all": null
        });
        let msg = verify_ipc_envelope(&wrap(both_null_bools), token)
            .expect("both-null bool aliases should use #[serde(default)]");
        assert!(!msg.hide_prompt);
        assert!(!msg.include_all);
    }

    #[test]
    fn js_ipc_emitters_never_send_duplicate_camel_and_snake_keys() {
        #[derive(Debug, Clone, PartialEq, Eq)]
        enum JsTok {
            Ident(String),
            Str(String),
            Num,
            Punct(char),
            Spread,
        }

        fn is_ident_start(b: u8) -> bool {
            b.is_ascii_alphabetic() || b == b'_' || b == b'$'
        }
        fn is_ident_cont(b: u8) -> bool {
            b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
        }

        fn prev_allows_regex(prev: Option<&JsTok>) -> bool {
            match prev {
                None => true,
                Some(JsTok::Punct(c)) => matches!(
                    c,
                    '(' | '['
                        | '{'
                        | ','
                        | ';'
                        | ':'
                        | '='
                        | '!'
                        | '?'
                        | '&'
                        | '|'
                        | '^'
                        | '~'
                        | '+'
                        | '-'
                        | '*'
                        | '%'
                        | '<'
                        | '>'
                ),
                Some(JsTok::Ident(kw)) => matches!(
                    kw.as_str(),
                    "return"
                        | "typeof"
                        | "in"
                        | "of"
                        | "case"
                        | "void"
                        | "delete"
                        | "throw"
                        | "new"
                        | "yield"
                        | "await"
                        | "else"
                        | "do"
                ),
                Some(JsTok::Spread) => true,
                Some(JsTok::Str(_)) | Some(JsTok::Num) => false,
            }
        }

        fn lex_js(src: &str) -> Vec<JsTok> {
            let bytes = src.as_bytes();
            let mut i = 0usize;
            let mut toks = Vec::new();
            // Stack of brace depths for active `${ ... }` template interpolations.
            let mut tpl_braces: Vec<usize> = Vec::new();
            let mut brace_depth = 0usize;

            let scan_template_tail =
                |i: &mut usize, tpl_braces: &mut Vec<usize>, brace_depth: usize| {
                    while *i < bytes.len() {
                        match bytes[*i] {
                            b'\\' => {
                                *i = (*i + 2).min(bytes.len());
                            }
                            b'`' => {
                                *i += 1;
                                break;
                            }
                            b'$' if *i + 1 < bytes.len() && bytes[*i + 1] == b'{' => {
                                *i += 2;
                                tpl_braces.push(brace_depth);
                                break;
                            }
                            _ => *i += 1,
                        }
                    }
                };

            while i < bytes.len() {
                let b = bytes[i];
                if b.is_ascii_whitespace() {
                    i += 1;
                    continue;
                }
                // Line comment.
                if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    i += 2;
                    while i < bytes.len() && bytes[i] != b'\n' {
                        i += 1;
                    }
                    continue;
                }
                // Block comment.
                if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    i += 2;
                    while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                        i += 1;
                    }
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                // Regex literal vs division operator.
                if b == b'/' && prev_allows_regex(toks.last()) {
                    i += 1;
                    let mut in_class = false;
                    while i < bytes.len() {
                        match bytes[i] {
                            b'\\' => i = (i + 2).min(bytes.len()),
                            b'[' => {
                                in_class = true;
                                i += 1;
                            }
                            b']' => {
                                in_class = false;
                                i += 1;
                            }
                            b'/' if !in_class => {
                                i += 1;
                                while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                                    i += 1;
                                }
                                break;
                            }
                            b'\n' => break,
                            _ => i += 1,
                        }
                    }
                    toks.push(JsTok::Num); // regex literal is an expression value
                    continue;
                }
                // Single or double quoted string.
                if b == b'"' || b == b'\'' {
                    let quote = b;
                    i += 1;
                    let mut val = String::new();
                    while i < bytes.len() {
                        if bytes[i] == b'\\' && i + 1 < bytes.len() {
                            val.push(bytes[i + 1] as char);
                            i += 2;
                        } else if bytes[i] == quote {
                            i += 1;
                            break;
                        } else {
                            let ch = src[i..].chars().next().unwrap();
                            val.push(ch);
                            i += ch.len_utf8();
                        }
                    }
                    toks.push(JsTok::Str(val));
                    continue;
                }
                // Template literal start.
                if b == b'`' {
                    i += 1;
                    scan_template_tail(&mut i, &mut tpl_braces, brace_depth);
                    toks.push(JsTok::Str(String::new()));
                    continue;
                }
                // Template interpolation closing brace.
                if b == b'}' && tpl_braces.last().copied() == Some(brace_depth) {
                    tpl_braces.pop();
                    i += 1;
                    scan_template_tail(&mut i, &mut tpl_braces, brace_depth);
                    continue;
                }
                // Spread operator `...`.
                if b == b'.' && i + 2 < bytes.len() && bytes[i + 1] == b'.' && bytes[i + 2] == b'.'
                {
                    toks.push(JsTok::Spread);
                    i += 3;
                    continue;
                }
                // Identifier.
                if is_ident_start(b) {
                    let start = i;
                    i += 1;
                    while i < bytes.len() && is_ident_cont(bytes[i]) {
                        i += 1;
                    }
                    toks.push(JsTok::Ident(src[start..i].to_string()));
                    continue;
                }
                // Number literal.
                if b.is_ascii_digit() {
                    i += 1;
                    while i < bytes.len()
                        && (bytes[i].is_ascii_alphanumeric()
                            || bytes[i] == b'.'
                            || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    toks.push(JsTok::Num);
                    continue;
                }
                let ch = src[i..].chars().next().unwrap();
                if ch == '{' {
                    brace_depth += 1;
                } else if ch == '}' {
                    brace_depth = brace_depth.saturating_sub(1);
                }
                toks.push(JsTok::Punct(ch));
                i += ch.len_utf8();
            }
            toks
        }

        fn snake_to_camel(key: &str) -> Option<String> {
            if !key.contains('_')
                || key.starts_with('_')
                || key.ends_with('_')
                || key.contains("__")
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                return None;
            }
            let mut out = String::with_capacity(key.len());
            let mut upper = false;
            for ch in key.chars() {
                if ch == '_' {
                    upper = true;
                } else if upper {
                    out.push(ch.to_ascii_uppercase());
                    upper = false;
                } else {
                    out.push(ch);
                }
            }
            (out != key).then_some(out)
        }

        struct ScannedCall {
            callee: String,
            msg_type: Option<String>,
            keys: Vec<String>,
            collisions: Vec<(String, String)>,
        }

        fn extract_object_keys(
            toks: &[JsTok],
            open_brace: usize,
        ) -> (Vec<String>, Option<String>, usize) {
            let mut keys = Vec::new();
            let mut msg_type = None;
            let mut i = open_brace + 1;
            let mut depth = 0usize;
            let mut expect_key = true;

            while i < toks.len() {
                match &toks[i] {
                    JsTok::Punct('{') | JsTok::Punct('[') | JsTok::Punct('(') => {
                        depth += 1;
                        expect_key = false;
                    }
                    JsTok::Punct('}') if depth == 0 => {
                        return (keys, msg_type, i);
                    }
                    JsTok::Punct('}') | JsTok::Punct(']') | JsTok::Punct(')') => {
                        depth = depth.saturating_sub(1);
                    }
                    JsTok::Punct(',') if depth == 0 => {
                        expect_key = true;
                    }
                    JsTok::Spread if depth == 0 && expect_key => {
                        expect_key = false;
                    }
                    JsTok::Ident(k) | JsTok::Str(k) if depth == 0 && expect_key => {
                        let next = toks.get(i + 1);
                        if matches!(
                            next,
                            Some(JsTok::Punct(':'))
                                | Some(JsTok::Punct(','))
                                | Some(JsTok::Punct('}'))
                        ) {
                            keys.push(k.clone());
                            if k == "type"
                                && matches!(next, Some(JsTok::Punct(':')))
                                && let Some(JsTok::Str(v)) = toks.get(i + 2)
                            {
                                msg_type = Some(v.clone());
                            }
                            expect_key = false;
                        }
                    }
                    _ if depth == 0 && expect_key => {
                        expect_key = false;
                    }
                    _ => {}
                }
                i += 1;
            }
            (keys, msg_type, i)
        }

        fn scan_ipc_calls(src: &str, include_bare_post: bool) -> Vec<ScannedCall> {
            let toks = lex_js(src);
            let mut results = Vec::new();
            let direct_fns = [
                "hostPost",
                "hostSendToRemarkable",
                "hostQueuePrompt",
                "hostSteerPrompt",
                "hostUpdateProjectMeta",
            ];

            for idx in 0..toks.len() {
                if toks[idx] != JsTok::Punct('(') {
                    continue;
                }
                let callee = if idx >= 1
                    && let JsTok::Ident(ref name) = toks[idx - 1]
                {
                    let prev_is_decl =
                        idx >= 2 && matches!(&toks[idx - 2], JsTok::Ident(kw) if kw == "function");
                    let prev_is_dot = idx >= 2 && toks[idx - 2] == JsTok::Punct('.');
                    if prev_is_decl {
                        None
                    } else if !prev_is_dot
                        && (direct_fns.contains(&name.as_str())
                            || (include_bare_post && name == "post"))
                    {
                        Some(name.clone())
                    } else if idx >= 3
                        && toks[idx - 2] == JsTok::Punct('.')
                        && let JsTok::Ident(ref obj) = toks[idx - 3]
                        && (obj == "rawHost" || obj == "hc")
                        && !(idx >= 4 && toks[idx - 4] == JsTok::Punct('.'))
                    {
                        Some(format!("{obj}.{name}"))
                    } else if idx >= 5
                        && toks[idx - 2] == JsTok::Punct('.')
                        && toks[idx - 3] == JsTok::Ident("heyComputer".to_string())
                        && toks[idx - 4] == JsTok::Punct('.')
                        && toks[idx - 5] == JsTok::Ident("window".to_string())
                    {
                        Some(format!("window.heyComputer.{name}"))
                    } else {
                        None
                    }
                } else {
                    None
                };

                let Some(callee) = callee else {
                    continue;
                };

                // Scan top-level `{ ... }` object literal arguments inside `(...)`.
                let mut i = idx + 1;
                let mut paren_depth = 0usize;
                let mut bracket_depth = 0usize;
                let mut brace_depth = 0usize;
                while i < toks.len() {
                    match toks[i] {
                        JsTok::Punct('(') => paren_depth += 1,
                        JsTok::Punct(')') if paren_depth == 0 => break,
                        JsTok::Punct(')') => paren_depth -= 1,
                        JsTok::Punct('[') => bracket_depth += 1,
                        JsTok::Punct(']') => bracket_depth = bracket_depth.saturating_sub(1),
                        JsTok::Punct('{')
                            if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 =>
                        {
                            let (keys, msg_type, end_brace) = extract_object_keys(&toks, i);
                            let mut collisions = Vec::new();
                            for k in &keys {
                                if let Some(camel) = snake_to_camel(k)
                                    && keys.iter().any(|other| other == &camel)
                                {
                                    collisions.push((camel, k.clone()));
                                }
                            }
                            results.push(ScannedCall {
                                callee: callee.clone(),
                                msg_type,
                                keys,
                                collisions,
                            });
                            i = end_brace;
                        }
                        JsTok::Punct('{') => brace_depth += 1,
                        JsTok::Punct('}') => brace_depth = brace_depth.saturating_sub(1),
                        _ => {}
                    }
                    i += 1;
                }
            }
            results
        }

        // Negative self-test: synthetic JS with tricky regexes, templates, and a deliberate collision.
        let synthetic_bad = r#"
            const re1 = /"/g;
            const re2 = /`([^`]+)`/g;
            const tpl = `prefix ${foo({ a: 1 })} suffix`;
            hostSendToRemarkable({ url: "https://example.org", requestId: "x", request_id: "x" });
        "#;
        let synthetic_hits = scan_ipc_calls(synthetic_bad, false);
        assert_eq!(
            synthetic_hits.len(),
            1,
            "self-test must find the call after regex/template literals"
        );
        assert_eq!(
            synthetic_hits[0].collisions,
            vec![("requestId".to_string(), "request_id".to_string())],
            "self-test must catch deliberate camel/snake key collision"
        );

        let viewer_calls = scan_ipc_calls(include_str!("../../assets/viewer.js"), false);
        let widgets_calls = scan_ipc_calls(include_str!("../../assets/widgets.js"), false);
        let bridge_calls = scan_ipc_calls(hey_computer::viewer_core::START_BRIDGE_JS, true);

        // Non-vacuous minimum scan counts per file.
        assert!(
            viewer_calls.len() >= 25,
            "expected >= 25 scanned IPC object literals in viewer.js, got {}",
            viewer_calls.len()
        );
        assert!(
            widgets_calls.len() >= 2,
            "expected >= 2 scanned IPC object literals in widgets.js, got {}",
            widgets_calls.len()
        );
        assert!(
            bridge_calls.len() >= 20,
            "expected >= 20 scanned IPC object literals in START_BRIDGE_JS, got {}",
            bridge_calls.len()
        );

        // Verify all 5 previously broken emitters were actually visited and checked.
        assert!(
            viewer_calls
                .iter()
                .any(|c| c.msg_type.as_deref() == Some("cancel_thread")
                    && c.keys.iter().any(|k| k == "conversationId")),
            "cancel_thread emitter in viewer.js must be scanned"
        );
        assert!(
            viewer_calls
                .iter()
                .any(|c| c.msg_type.as_deref() == Some("answer_question")
                    && c.keys.iter().any(|k| k == "conversationId")),
            "answer_question emitter in viewer.js must be scanned"
        );
        assert!(
            viewer_calls
                .iter()
                .any(|c| c.callee == "hostSendToRemarkable"
                    && c.keys.iter().any(|k| k == "requestId")),
            "hostSendToRemarkable emitter in viewer.js must be scanned"
        );
        assert!(
            viewer_calls
                .iter()
                .any(|c| c.callee == "hostQueuePrompt"
                    && c.keys.iter().any(|k| k == "conversationId")),
            "hostQueuePrompt emitter in viewer.js must be scanned"
        );
        assert!(
            viewer_calls
                .iter()
                .any(|c| c.callee == "hostSteerPrompt"
                    && c.keys.iter().any(|k| k == "conversationId")),
            "hostSteerPrompt emitter in viewer.js must be scanned"
        );

        for (file, calls) in [
            ("assets/viewer.js", viewer_calls),
            ("assets/widgets.js", widgets_calls),
            ("START_BRIDGE_JS", bridge_calls),
        ] {
            for call in calls {
                assert!(
                    call.collisions.is_empty(),
                    "{file}: IPC call `{}` (type={:?}) emits duplicate camelCase/snake_case keys: {:?}",
                    call.callee,
                    call.msg_type,
                    call.collisions
                );
            }
        }
    }

    #[test]
    fn hyprland_swallow_regex_merge_and_escape_works() {
        assert_eq!(
            super::escape_regex_literal("hey_computer.answer"),
            r"hey_computer\.answer"
        );
        assert_eq!(
            super::escape_regex_literal("a.b+c(d)[e]{f}^$"),
            r"a\.b\+c\(d\)\[e\]\{f\}\^\$"
        );

        // Merges cleanly with existing Ghostty regex.
        assert_eq!(
            super::merge_hyprland_swallow_regex(r"^ghostty\.(.+)$", "hey_computer.answer"),
            Some(r"(^ghostty\.(.+)$)|^hey_computer\.answer$".to_string())
        );

        // Handles empty or Hyprland [[EMPTY]] sentinel.
        assert_eq!(
            super::merge_hyprland_swallow_regex("", "hey_computer.answer"),
            Some(r"^hey_computer\.answer$".to_string())
        );
        assert_eq!(
            super::merge_hyprland_swallow_regex("[[EMPTY]]", "hey_computer.answer"),
            Some(r"^hey_computer\.answer$".to_string())
        );

        // Idempotent when already included.
        assert_eq!(
            super::merge_hyprland_swallow_regex(
                r"(^ghostty\.(.+)$)|^hey_computer\.answer$",
                "hey_computer.answer"
            ),
            None
        );
        assert_eq!(
            super::merge_hyprland_swallow_regex(r"^hey_computer\.answer$", "hey_computer.answer"),
            None
        );
        assert_eq!(
            super::merge_hyprland_swallow_regex(r"^ghostty\.(.+)$", ""),
            None
        );
        assert_eq!(
            super::escape_lua_string(r"(^ghostty\.(.+)$)|^hey_computer\.answer$"),
            r"(^ghostty\\.(.+)$)|^hey_computer\\.answer$"
        );
    }

    #[test]
    fn parse_hyprctl_swallow_options_handles_plain_and_json() {
        assert!(super::parse_hyprctl_enable_swallow(
            "bool: true\nset: true\n"
        ));
        assert!(!super::parse_hyprctl_enable_swallow(
            "bool: false\nset: true\n"
        ));
        assert!(super::parse_hyprctl_enable_swallow("int: 1\nset: true\n"));
        assert!(!super::parse_hyprctl_enable_swallow("int: 0\nset: false\n"));
        assert!(super::parse_hyprctl_enable_swallow(
            r#"{"option": "misc:enable_swallow", "bool": true, "set": true }"#
        ));
        assert!(super::parse_hyprctl_enable_swallow(
            r#"{"option": "misc:enable_swallow", "int": 1, "set": true }"#
        ));

        assert_eq!(
            super::parse_hyprctl_swallow_regex("str: ^ghostty\\.(.+)$\nset: true\n"),
            Some(r"^ghostty\.(.+)$".to_string())
        );
        assert_eq!(
            super::parse_hyprctl_swallow_regex("str: [[EMPTY]]\nset: false\n"),
            Some(String::new())
        );
        assert_eq!(
            super::parse_hyprctl_swallow_regex(
                r#"{"option": "misc:swallow_regex", "str": "[[EMPTY]]", "set": false}"#
            ),
            Some(String::new())
        );
    }

    #[test]
    fn find_hyprland_window_class_matches_pid() {
        let clients = r#"[
            {"pid": 1001, "class": "helium", "initialClass": "helium"},
            {"pid": 2002, "class": "hey_computer.answer", "initialClass": "hey_computer.answer", "floating": true, "at": [320, -1200], "size": [1050, 980], "monitor": 1, "workspace": {"name": "special:hey_computer"}},
            {"pid": 3003, "class": "", "initialClass": "fallback.cls"}
        ]"#;
        let monitors = r#"[
            {"id": 0, "name": "eDP-1", "x": 0, "y": 0},
            {"id": 1, "name": "DP-2", "x": 0, "y": -1440}
        ]"#;
        assert_eq!(
            super::find_hyprland_window_class(clients, 2002),
            Some("hey_computer.answer".to_string())
        );
        assert_eq!(
            super::find_hyprland_window_class(clients, 3003),
            Some("fallback.cls".to_string())
        );
        assert_eq!(super::find_hyprland_window_class(clients, 9999), None);

        let info =
            super::find_hyprland_window_info(clients, Some(monitors), 2002).expect("window info");
        assert!(info.floating);
        assert_eq!(info.monitor_rel_at, Some((320, 240)));
        assert_eq!(info.size, Some((1050, 980)));
        assert_eq!(info.monitor_name.as_deref(), Some("DP-2"));
        assert_eq!(info.workspace_name.as_deref(), Some("special:hey_computer"));

        let lua = super::build_hyprland_editor_overlay_lua(
            super::EXTERNAL_EDITOR_WINDOW_CLASS,
            &info,
            2002,
            42,
        )
        .expect("overlay lua");
        assert!(lua.contains("float = true"), "{lua}");
        assert!(lua.contains("move = { 320, 240 }"), "{lua}");
        assert!(lua.contains("size = { 1050, 980 }"), "{lua}");
        assert!(lua.contains("monitor = \"DP-2\""), "{lua}");
        assert!(
            lua.contains("workspace = \"special:hey_computer\""),
            "{lua}"
        );
        assert!(lua.contains("^hey_computer\\\\.editor$"), "{lua}");
        assert!(lua.contains("vw.pid == 2002"), "{lua}");
        assert!(lua.contains("hl.on('window.close'"), "{lua}");
        assert!(
            lua.contains(
                "hl.dsp.window.move({ window = w, x = 320, y = -1200, relative = false })"
            ),
            "{lua}"
        );
    }

    #[test]
    fn private_prompt_tempfile_creates_0600_and_cleans_up_on_drop() {
        let guard = super::create_private_prompt_tempfile("hello neovim\nline 2")
            .expect("create private prompt tempfile");
        let path = guard.path().to_path_buf();
        assert!(path.exists());
        assert_eq!(
            std::fs::read_to_string(&path).expect("read temp prompt"),
            "hello neovim\nline 2"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "temp prompt file must be mode 0600");
        }
        drop(guard);
        assert!(!path.exists(), "temp prompt file must be removed on Drop");
    }

    #[test]
    fn build_terminal_editor_args_sets_ghostty_single_instance_false() {
        let editor = vec!["/usr/bin/nvim".to_string()];
        let file = Path::new("/tmp/hey-computer-prompt-1-1.md");
        let ghostty_args = super::build_terminal_editor_args(
            super::ExternalTerminalKind::Ghostty,
            &editor,
            file,
            Some("hey_computer.answer"),
            Some(12.0),
        );
        assert_eq!(
            ghostty_args,
            vec![
                "--gtk-single-instance=false",
                "--class=hey_computer.answer",
                "--font-size=12",
                "--title=Edit Prompt — Neovim",
                "-e",
                "/usr/bin/nvim",
                "-c",
                super::NVIM_ZEN_MODE_LUA,
                "/tmp/hey-computer-prompt-1-1.md",
            ]
        );
        assert_eq!(
            super::parse_ghostty_font_size("# font-size = 8\nfont-size = 10\n"),
            Some(10.0)
        );
        assert_eq!(super::format_font_size_pt(12.0), "12");
        assert_eq!(super::format_font_size_pt(12.5), "12.5");
    }

    #[test]
    fn edit_prompt_external_ipc_parses_and_routes_invalid_payload() {
        let token = "deadbeef";
        let valid = json!({
            "token": token,
            "payload": {
                "type": "edit_prompt_external",
                "text": "draft line 1\ndraft line 2"
            }
        })
        .to_string();
        let parsed = super::verify_ipc_envelope(&valid, token).expect("valid edit_prompt_external");
        assert_eq!(parsed.msg_type, "edit_prompt_external");
        assert_eq!(parsed.text.as_deref(), Some("draft line 1\ndraft line 2"));

        let evs = super::invalid_ipc_payload_events(&super::InvalidPayloadContext {
            msg_type: Some("edit_prompt_external".to_string()),
            request_id: None,
            url: None,
            error: "bad text field".to_string(),
        });
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0]["type"], "external_prompt_edited");
        assert_eq!(evs[0]["cancelled"], true);
        assert!(
            evs[0]["error"]
                .as_str()
                .unwrap()
                .contains("edit_prompt_external")
        );
    }

    #[test]
    fn viewer_remote_mode_never_reads_stale_local_history_db() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        use hey_computer::config::History as HistoryConfig;
        use hey_computer::protocol::{AgentState, Reply, Request, Status};
        use hey_computer::store::{
            FailureDeliver, HistoryItem, Lane, NewSchedule, NewTurn, ScheduleRecord, Store,
            TurnOrigin, TurnRecord, TurnStatus,
        };
        use hey_computer::transport::Transport;

        let root = std::env::temp_dir().join(format!(
            "hc-viewer-remote-regression-{}-{}",
            std::process::id(),
            super::NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let stale_state = root.join("stale-state");
        std::fs::create_dir_all(&stale_state).unwrap();

        // 1. Populate a stale local history.db with turn #1 and a stale local schedule.
        let now_ms = hey_computer::store::unix_timestamp_ms();
        {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                let (st, _) = Store::open(&stale_state, &HistoryConfig::default()).unwrap();
                st.create_turn(NewTurn {
                    id: 1,
                    lane: Lane::Thread,
                    status: TurnStatus::Queued,
                    profile: "default".to_string(),
                    conversation_id: 1,
                    created_at_ms: now_ms - 60_000,
                    request: "stale local question".to_string(),
                    attachments: Vec::new(),
                    origin: TurnOrigin::Typed,
                    schedule_id: None,
                    hidden: false,
                    caller: None,
                    project_slug: None,
                    thread_hop: 0,
                    origin_device_id: None,
                    origin_host: None,
                    origin_platform: None,
                    origin_location: None,
                    started_by_action: None,
                    asked_by_person: false,
                });
                st.mark_running(
                    1,
                    Lane::Thread,
                    "s1".to_string(),
                    1,
                    "default".to_string(),
                    now_ms - 60_000,
                );
                st.finish_completed_with_widgets(
                    1,
                    "# STALE LOCAL TURN\nThis old local answer must NEVER be loaded.".to_string(),
                    Vec::new(),
                    Vec::new(),
                    now_ms - 59_000,
                );
                st.flush().await;
            });
            hey_computer::store::create_schedule(
                &stale_state,
                &NewSchedule {
                    name: "local-stale-schedule".to_string(),
                    schedule_spec: "every 24h".to_string(),
                    prompt: "stale".to_string(),
                    profile: String::new(),
                    script: String::new(),
                    no_agent: false,
                    suppress_token: None,
                    failure_deliver: FailureDeliver::Notify,
                    max_runs: None,
                    expires_at: None,
                    next_run_at: now_ms + 3_600_000,
                },
                32,
            )
            .unwrap();
        }

        // 2. Start a mock Host Node compatibility proxy socket returning REMOTE turn #1,
        //    active follow-up turn #2, and a remote schedule.
        let proxy_sock = root.join("node-proxy.sock");
        let listener = UnixListener::bind(&proxy_sock).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        let remote_turn_1 = TurnRecord {
            id: 1,
            lane: Lane::Thread,
            status: TurnStatus::Completed,
            profile: "deep".to_string(),
            session_id: None,
            conversation_id: 1,
            created_at_ms: now_ms - 5_000,
            started_at_ms: Some(now_ms - 5_000),
            finished_at_ms: Some(now_ms - 4_000),
            request: "remote server question".to_string(),
            answer: "# REMOTE SERVER TURN\nFresh thread fetched via RPC.".to_string(),
            denied: Vec::new(),
            attachments: Vec::new(),
            fail_reason: None,
            error_message: None,
            suppressed_token: None,
            widgets: Vec::new(),
            origin: TurnOrigin::Typed,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: None,
            status_notes: Vec::new(),
            pending_question: None,
            tool_icons: Vec::new(),
            thread_hop: 0,
            origin_device_id: None,
            origin_host: Some("remote-node".to_string()),
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
            widget_states: Default::default(),
        };
        let remote_turn_2 = TurnRecord {
            id: 2,
            status: TurnStatus::Running,
            conversation_id: 1,
            created_at_ms: now_ms - 1_000,
            started_at_ms: Some(now_ms - 1_000),
            finished_at_ms: None,
            request: "remote live follow-up".to_string(),
            answer: String::new(),
            ..remote_turn_1.clone()
        };
        let remote_sched = ScheduleRecord {
            id: 77,
            name: "remote-morning-brief".to_string(),
            enabled: true,
            managed: false,
            schedule_spec: "every 24h".to_string(),
            prompt: "remote brief".to_string(),
            profile: "deep".to_string(),
            script: String::new(),
            no_agent: false,
            suppress_token: None,
            failure_deliver: FailureDeliver::Notify,
            max_runs: None,
            expires_at: None,
            run_count: 3,
            consecutive_failures: 0,
            next_run_at: Some(now_ms + 3_600_000),
            last_run_at: Some(now_ms - 10_000),
            last_status: Some("completed".to_string()),
            last_error: None,
            created_at: now_ms - 100_000,
            updated_at: now_ms - 10_000,
        };

        let t1_bg = remote_turn_1.clone();
        let t2_bg = remote_turn_2.clone();
        let sched_bg = remote_sched.clone();
        let server_thread = std::thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_bg.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    continue;
                };
                let mut line = String::new();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                    continue;
                }
                let Ok(req) = serde_json::from_str::<Request>(line.trim()) else {
                    continue;
                };
                let reply = match req {
                    Request::TurnGet { id: 1 } => Reply::Turn {
                        turn: Some(Box::new(t1_bg.clone())),
                    },
                    Request::TurnGet { id: 2 } => Reply::Turn {
                        turn: Some(Box::new(t2_bg.clone())),
                    },
                    Request::TurnGet { .. } => Reply::Turn { turn: None },
                    Request::ConversationGet { id: 1 | 2, .. } => Reply::Conversation {
                        // Mirrors `store::conversation_turns`, which returns completed turns only.
                        turns: vec![t1_bg.clone()],
                        has_more: false,
                    },
                    Request::ConversationGet { .. } => Reply::Conversation {
                        turns: Vec::new(),
                        has_more: false,
                    },
                    Request::HistoryFeed { .. } => Reply::HistoryFeed {
                        now_ms,
                        items: vec![HistoryItem {
                            id: 1,
                            conversation_id: 1,
                            turn_count: 1,
                            lane: Lane::Thread,
                            status: TurnStatus::Completed,
                            origin: TurnOrigin::Typed,
                            root_origin: None,
                            profile: "deep".to_string(),
                            schedule_id: None,
                            schedule_name: None,
                            created_at_ms: now_ms - 5_000,
                            created_local: "2026-12-21 12:00".to_string(),
                            created_date: "2026-12-21".to_string(),
                            relative_time: "just now".to_string(),
                            title: "REMOTE SERVER TURN".to_string(),
                            request_preview: "remote server question".to_string(),
                            answer_preview: "Fresh thread fetched via RPC.".to_string(),
                            widget_count: 0,
                            has_answer: true,
                            error_preview: None,
                            project_slug: None,
                        }],
                        active_threads: Vec::new(),
                    },
                    Request::ScheduleList { .. } => Reply::ScheduleList {
                        schedules: vec![sched_bg.clone()],
                    },
                    Request::ScheduleGet { ref target, .. }
                        if target == "remote-morning-brief" || target == "77" =>
                    {
                        Reply::ScheduleDetail {
                            schedule: Some(sched_bg.clone()),
                            recent_turns: vec![t1_bg.clone()],
                        }
                    }
                    Request::ScheduleGet { .. } => Reply::ScheduleDetail {
                        schedule: None,
                        recent_turns: Vec::new(),
                    },
                    Request::Status => Reply::Status(Status {
                        agent: AgentState::Ready,
                        active_threads: Vec::new(),
                        queued_threads: 0,
                        needs_attention_count: 0,
                        handled: 1,
                        speak: false,
                        speaking: false,
                        speaking_turn_id: None,
                        running_schedules: Vec::new(),
                        mcp_oauth_warnings: Vec::new(),
                    }),
                    other => Reply::Error {
                        message: format!("unexpected mock request: {other:?}"),
                    },
                };
                let encoded = format!("{}\n", serde_json::to_string(&reply).unwrap());
                let _ = stream.write_all(encoded.as_bytes());
                let _ = stream.flush();
            }
        });

        let mut cfg = Config {
            state_dir: stale_state.clone(),
            ..Config::default()
        };
        cfg.client.api_url = "https://api.hc.example.com".to_string();
        cfg.client.prefer_local_socket = true;
        cfg.node.enabled = true;
        cfg.node.socket = proxy_sock.clone();

        // A. Transport::resolve selects NodeProxySocket and reports is_remote() == true.
        let transport = Transport::resolve(&cfg, None, false).expect("resolve proxy transport");
        assert!(matches!(transport, Transport::NodeProxySocket(_)));
        assert!(transport.is_remote());

        // B. Startup with `--turn-id 1` loads REMOTE turn #1, never stale local turn #1.
        let cli_turn1 = Cli::try_parse_from(["hey-computer-viewer", "--turn-id", "1"]).unwrap();
        let startup1 = super::resolve_startup_with_transport(
            &cli_turn1,
            &cfg,
            Some(&stale_state),
            Some(&proxy_sock),
            Some(&transport),
        )
        .unwrap();
        assert_eq!(startup1.thread.title, "REMOTE SERVER TURN");
        assert_eq!(startup1.latest_turn_id, Some(1));
        assert!(
            startup1.thread.turns[0]
                .markdown
                .contains("REMOTE SERVER TURN")
        );
        assert!(
            !startup1.thread.turns[0]
                .markdown
                .contains("STALE LOCAL TURN")
        );

        // C. Startup without `--turn-id` (latest thread) loads REMOTE turn #1 via RPC.
        let cli_latest = Cli::try_parse_from(["hey-computer-viewer"]).unwrap();
        let startup_latest = super::resolve_startup_with_transport(
            &cli_latest,
            &cfg,
            Some(&stale_state),
            Some(&proxy_sock),
            Some(&transport),
        )
        .unwrap();
        assert_eq!(startup_latest.thread.title, "REMOTE SERVER TURN");
        assert_eq!(startup_latest.latest_turn_id, Some(1));

        // D. Startup with `--turn-id 2` (active follow-up) keeps prior completed turn #1 AND active turn #2.
        let cli_turn2 = Cli::try_parse_from(["hey-computer-viewer", "--turn-id", "2"]).unwrap();
        let startup2 = super::resolve_startup_with_transport(
            &cli_turn2,
            &cfg,
            Some(&stale_state),
            Some(&proxy_sock),
            Some(&transport),
        )
        .unwrap();
        assert_eq!(startup2.thread.turns.len(), 2);
        assert_eq!(startup2.thread.turns[0].turn_id, Some(1));
        assert_eq!(startup2.thread.turns[1].turn_id, Some(2));
        assert_eq!(startup2.thread.active_conversation_id, Some(1));
        assert_eq!(startup2.latest_turn_id, Some(2));

        // E. History feed and schedules load from RPC, never stale local history.db.
        let feed = super::loader::query_history_feed_with_transport(
            Some(&stale_state),
            Some(&transport),
            "",
            20,
        );
        assert_eq!(feed.items.len(), 1);
        assert_eq!(feed.items[0].title, "REMOTE SERVER TURN");

        let cli_scheds = Cli::try_parse_from(["hey-computer-viewer", "--schedules"]).unwrap();
        let startup_scheds = super::resolve_startup_with_transport(
            &cli_scheds,
            &cfg,
            Some(&stale_state),
            Some(&proxy_sock),
            Some(&transport),
        )
        .unwrap();
        assert_eq!(startup_scheds.schedules.len(), 1);
        assert_eq!(startup_scheds.schedules[0].name, "remote-morning-brief");

        // F. Even with a live LocalSocket (no client.api_url), loader prefers the live socket over stale local DB.
        let local_sock_t = Transport::LocalSocket(proxy_sock.clone());
        let (local_sock_thread, _) = super::loader::load_thread_for_turn_with_transport(
            Some(&stale_state),
            Some(&local_sock_t),
            1,
            false,
        )
        .unwrap()
        .expect("live socket must return remote turn");
        assert_eq!(local_sock_thread.title, "REMOTE SERVER TURN");

        // G. When remote proxy is offline (or transport failed to initialize) in remote mode,
        //    viewer MUST NOT fall back to stale local history.db!
        let dead_proxy = Transport::NodeProxySocket(root.join("missing.sock"));
        assert!(
            super::loader::load_thread_for_turn_with_transport(
                Some(&stale_state),
                Some(&dead_proxy),
                1,
                false,
            )
            .is_err(),
            "remote mode must return RPC error rather than falling back to stale local DB"
        );
        let offline_startup =
            super::resolve_startup_with_transport(&cli_turn1, &cfg, Some(&stale_state), None, None)
                .unwrap();
        assert!(
            offline_startup.thread.turns.is_empty(),
            "remote mode with no transport must render empty thread, never STALE LOCAL TURN"
        );

        stop.store(true, Ordering::Release);
        let _ = std::os::unix::net::UnixStream::connect(&proxy_sock);
        let _ = server_thread.join();
        let _ = std::fs::remove_dir_all(&root);
    }
}
