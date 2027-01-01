//! Production native GTK4 Material Design 3 Expressive desktop app (`hey-computer-viewer`).
//!
//! Renders editorial Markdown and interactive cards natively in GTK4 via
//! `markdown-reformed-gtk4` and [`self::cards`], enforces the exact 5-step
//! `Escape` chain and the Vim keys ([`self::keys`]), shows all conversations and
//! a switcher between them ([`self::nav`]),
//! syncs `$HOME/.theme/mode`, GTK `prefer-dark-theme`, and
//! `$HOME/.theme/palette.json` live via GIO `FileMonitor` into dynamic M3
//! Expressive GTK4 CSS ([`self::theme`]), streams live turns and card actions
//! over `hey-computer.sock` or a remote [`hey_computer::transport::Transport`],
//! streams on-demand TTS (`ReadAloud` + offline local fallback), and supports
//! deterministic native GTK4 `--snapshot` rendering via `WidgetPaintable`.

pub mod actions;
pub mod cards;
pub mod composer;
pub mod external_editor;
pub mod icons;
pub mod instance;
pub mod keys;
pub mod loader;
pub mod markdown_view;
pub mod motion;
pub mod nav;
pub mod overlays;
pub mod palette;
pub mod shape;
pub mod state;
pub mod stream;
pub mod theme;
pub mod views;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::{Parser, ValueEnum};
use gtk4::{gdk, gio, glib, graphene, prelude::*};
use hey_computer::config::Config;
use hey_computer::copy;
use hey_computer::ipc;
use hey_computer::protocol::{
    InboxMessage, PendingQuestion, QuestionKind, StatusNote, TurnWidget, WidgetSpec,
};
use hey_computer::render::{ExportDocument, ExportFormat, ExportScope, ExportTurn};
use hey_computer::store;
use hey_computer::viewer_core::{
    LiveCompletedTurnInput, build_available_profiles, build_live_completed_turn,
    format_window_title, generate_random_hex_token, query_history_feed_with_live_status_transport,
    resolve_assets_dir, resolve_live_prompt_visibility, safe_join_asset, thread_run_state_as_str,
};
use hey_computer::widget::static_html::render_card_static_html;
use hey_computer::widget::tree::Values;
use markdown_reformed::without_slots;

use self::actions::{
    REMARKABLE_SEND_TIMEOUT, SnippetOutcome, ViewerResumeState, check_snippet_denied,
    copy_to_clipboard_persistent, execute_snippet_with_timeout, export_text_document_to_dir,
    format_snippet_confirm_preview, is_remarkable_available, load_viewer_resume_state,
    normalize_lexical, open_path_with_xdg, resolve_downloads_dir, save_to_vault,
    save_viewer_resume_state, send_url_to_remarkable, validate_remarkable_url,
};
use self::cards::CardCallbacks;
use self::composer::{
    ComposerCallbacks, ComposerWidgets, Goes, Phase, WaitingList, goes, parse_composer_slash_prefix,
};
use self::external_editor::{ExternalEditOutcome, launch_external_editor};
use self::instance::{
    FocusRequest, ViewerInstanceHandle, ViewerTarget, focus_hyprland_window_by_pid,
    normalize_state_dir, resolve_thread_target, try_focus_existing,
};
use self::keys::{KeyDispatcher, install_key_controller};
use self::loader::{ViewerHistoryFeed, ViewerThread, is_live_morning_brief};
use self::markdown_view::{
    CardStateMap, MarkdownViewCallbacks, RemarkableButtonRegistry, clear_box, parse_widget_card,
    render_code_output_box, update_remarkable_buttons,
};
use self::motion::Spring;
use self::nav::{ListPage, Pill, RowCallbacks, Switcher, ToolCallbacks, Tools};
use self::overlays::{
    ExportToastCallbacks, FindCallbacks, FindPillWidgets, ModalOverlayWidgets, ToastKind,
    ToastStackWidgets,
};
use self::palette::{WallpaperPalette, detect_system_dark, load_wallpaper_palette};
use self::state::{
    CodeRunOutput, CodeRunStatus, FindState, JumpEntry, JumpList, RemarkableState, ViewMode,
    ViewerUiState, append_unsent_changes_to_prompt, collect_unsent_card_changes,
};
use self::stream::{
    AskStreamParams, AttachStreamParams, CardActionReply, CardActionResult, CardPictureRequest,
    CardPictures, CardPress, StartedTurn, StreamUiEvent, TtsUiEvent, normalize_ask_profile,
    spawn_ask_stream, spawn_attach_stream, spawn_tts_stream,
};
use self::theme::{DesktopTheme, app_roles, build_css, switcher_colors};
use self::views::{
    ClampBin, LiveTurnView, ViewCallbacks, ViewRenderEnv, ViewRenderResult,
    live_turn_to_viewer_turn, render_thread_view,
};

/// No `-` outside the last element: see [`is_valid_app_id`].
const DEFAULT_APP_ID: &str = "hey_computer.answer";

/// Maximum size for a remote card picture fetch (15 MiB).
const MAX_REMOTE_CARD_PICTURE_BYTES: usize = 15 * 1024 * 1024;

/// As many conversations as one call gives.
const FEED_LIMIT: usize = 50;

/// How often a list in sight is read again. Nothing tells an app that an answer
/// was seen or a question asked somewhere else.
const FEED_POLL: Duration = Duration::from_secs(3);

/// Between two tries to follow an answer that cannot be followed.
const ATTACH_PAUSE: Duration = Duration::from_secs(3);

/// Every so many of those while no list is in sight, for the count in the pill.
const QUIET_POLLS: u32 = 4;

/// GLib accepts `-` in every element of an application ID, xdg-desktop-portal
/// only in the last one.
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

#[derive(Debug, Parser)]
#[command(
    name = "hey-computer-viewer",
    version,
    about = "Hey Computer desktop app (native GTK4)"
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

    /// Open the latest conversation of a schedule (ID or name).
    #[arg(long, value_name = "TARGET")]
    pub schedule: Option<String>,

    /// Open all conversations.
    #[arg(long)]
    pub history: bool,

    /// Open all conversations with this in the search field.
    #[arg(long, value_name = "QUERY")]
    pub recall: Option<String>,

    /// Had pages of their own. Launchers that still ask for one get all
    /// conversations.
    #[arg(long, hide = true)]
    pub schedules: bool,
    #[arg(long, hide = true)]
    pub projects: bool,
    #[arg(long, hide = true, value_name = "SLUG")]
    pub project: Option<String>,
    #[arg(long, hide = true)]
    pub memory: bool,

    /// Enable editorial drop caps initially (`D` toggles interactively).
    #[arg(long)]
    pub drop_cap: bool,

    /// Reopen the last viewed conversation at its saved scroll position.
    #[arg(long)]
    pub resume: bool,

    /// Auto-focus the bottom "Ask Computer" composer on load.
    #[arg(long)]
    pub focus_composer: bool,

    /// Hidden theme override used strictly for deterministic headless `--snapshot` runs.
    #[arg(long, hide = true, value_enum, value_name = "MODE")]
    pub force_theme: Option<ForceTheme>,

    /// Hidden search query pre-opened on load strictly for deterministic `--snapshot` runs.
    #[arg(long, hide = true, value_name = "QUERY")]
    pub initial_find: Option<String>,

    /// Headless screenshot mode: wait for map + 250ms settle, save PNG, and exit 0.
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
    assets_dir: PathBuf,
    active_thread: RefCell<ViewerThread>,
    latest_turn_id: Cell<Option<u64>>,
    active_conversation_id: Cell<Option<u64>>,
    active_stream_abort: RefCell<Option<tokio::task::AbortHandle>>,
    active_stream_seq: Cell<u64>,
    last_view_state: RefCell<ViewerResumeState>,
    hidden_turn_cache: RefCell<HashMap<u64, bool>>,
    last_persisted_state: RefCell<Option<ViewerResumeState>>,
    pending_persist: RefCell<Option<ViewerResumeState>>,
    persist_in_flight: Cell<bool>,
    history_search_gen: Cell<u64>,
    thread_load_gen: Cell<u64>,
    /// When a running answer could last not be followed.
    attach_failed_at: Cell<Option<Instant>>,
    /// Starts with all conversations.
    initial_list: bool,
    initial_scroll_y: f64,
    /// Already loaded where the window is only a picture.
    initial_feed: RefCell<Option<ViewerHistoryFeed>>,
    initial_system_dark: bool,
    initial_palette: Option<WallpaperPalette>,
    theme_monitors: RefCell<Vec<gio::FileMonitor>>,
    tts_cancel: RefCell<Option<tokio::sync::watch::Sender<bool>>>,
    tts_gen: Cell<u64>,
    clipboard_workers: RefCell<Vec<std::thread::JoinHandle<()>>>,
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

struct ResolvedStartup {
    thread: ViewerThread,
    latest_turn_id: Option<u64>,
    /// No conversation was asked for, or there is none.
    list: bool,
    initial_scroll_y: f64,
    resume_state: ViewerResumeState,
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

    let mut turn_id = cli.turn_id;
    let mut file = cli.file.clone();
    let mut scroll_y = 0.0;
    let explicit = turn_id.is_some() || file.is_some();
    if !explicit && let Some(ref target) = cli.schedule {
        turn_id = loader::load_schedule_detail_with_transport(
            local_db_dir,
            effective_transport,
            target,
            &HashSet::new(),
            cli.drop_cap,
        )?
        .and_then(|detail| detail.latest_turn)
        .and_then(|turn| turn.turn_id);
    } else if !explicit
        && cli.resume
        && let Some(saved) = load_viewer_resume_state(state_dir)
        // Another one is from a page that is gone
        && saved.view_mode == "thread"
    {
        turn_id = saved.turn_id;
        file = saved.file.filter(|path| path.exists());
        scroll_y = saved.scroll_y;
    }

    let (thread, latest_turn_id) = if turn_id.is_some() || file.is_some() {
        loader::resolve_initial_thread_with_transport(
            local_db_dir,
            effective_transport,
            turn_id,
            file.as_deref(),
            cli.drop_cap,
        )?
    } else {
        (loader::empty_thread(cli.drop_cap), None)
    };
    let list = thread.turns.is_empty();
    if list {
        scroll_y = 0.0;
    }

    let resume_state = ViewerResumeState {
        view_mode: "thread".to_string(),
        turn_id: latest_turn_id,
        file: if list || latest_turn_id.is_some() {
            None
        } else {
            file.filter(|path| path.exists()).map(absolutize_path)
        },
        scroll_y,
        ..ViewerResumeState::default()
    }
    .normalized();

    Ok(ResolvedStartup {
        thread,
        latest_turn_id,
        list,
        initial_scroll_y: scroll_y,
        resume_state,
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

fn persist_view_state(state: &AppState) {
    if state.cli.snapshot.is_some() {
        return;
    }
    let current = state.last_view_state.borrow().normalized();
    if state.last_persisted_state.borrow().as_ref() == Some(&current) {
        return;
    }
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
    let mut target = resolve_thread_target(&thread, last.file.as_deref());
    if matches!(target, ViewerTarget::Empty)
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

fn resolve_is_dark(force_theme: Option<ForceTheme>, system_dark: bool) -> bool {
    match force_theme {
        Some(ForceTheme::Dark) => true,
        Some(ForceTheme::Light) => false,
        None => system_dark,
    }
}

fn detach_active_stream(state: &AppState) {
    if let Some(handle) = state.active_stream_abort.borrow_mut().take() {
        handle.abort();
    }
    let old_seq = state.active_stream_seq.replace(0);
    unregister_stream_handler(old_seq);
}

fn clear_stream_slot_if_current(state: &AppState, seq: u64) {
    if state.active_stream_seq.get() == seq {
        state.active_stream_abort.borrow_mut().take();
        state.active_stream_seq.set(0);
    }
}

fn may_follow_card_turn(following: u64, shown: &ViewerThread, card_turn: u64) -> bool {
    following == 0
        && shown
            .turns
            .iter()
            .any(|turn| turn.turn_id == Some(card_turn))
}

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

fn copy_text_to_clipboard(
    state: &AppState,
    toasts: &ToastStackWidgets,
    text: &str,
    label: Option<&str>,
    silent: bool,
) {
    let clipboard_cmd = state.config.present.clipboard.clone();
    if !clipboard_cmd.is_empty() {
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
            .unwrap_or(&copy::shared().action.copied);
        toasts.show(toast_label, ToastKind::Ok);
    }
}

fn build_turn_widget_static_html(widgets: &[WidgetSpec]) -> Option<String> {
    let mut out = String::new();
    for w in widgets {
        let card = parse_widget_card(w);
        out.push_str(&render_card_static_html(&card));
    }
    (!out.trim().is_empty()).then_some(out)
}

fn build_export_document_for_thread(
    thread: &ViewerThread,
    scope: ExportScope,
    turn_index: Option<usize>,
) -> ExportDocument {
    let all_turns: Vec<ExportTurn> = thread
        .turns
        .iter()
        .map(|turn| ExportTurn {
            prompt: turn.prompt.clone(),
            hide_prompt: turn.hide_prompt,
            created_at: turn.created_at.clone(),
            profile: turn.profile.clone(),
            lane: turn.lane.clone(),
            markdown: without_slots(&turn.markdown),
            widget_html: build_turn_widget_static_html(&turn.widgets),
        })
        .collect();
    ExportDocument::from_turns(
        &thread.title,
        &thread.created_at,
        thread.project_slug.clone(),
        &all_turns,
        scope,
        turn_index,
    )
}

/* --------------------------------------------------------------------------
Interactive Snippet Confirmation Dialog
-------------------------------------------------------------------------- */

fn ask_to_run_snippet(
    parent: &gtk4::ApplicationWindow,
    heading: &str,
    code: &str,
) -> tokio::sync::oneshot::Receiver<bool> {
    let title = gtk4::Label::builder()
        .label(heading)
        .xalign(0.0)
        .css_classes(["hc-card-title"])
        .build();
    let text = gtk4::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .top_margin(10)
        .bottom_margin(10)
        .left_margin(12)
        .right_margin(12)
        .css_classes(["hc-plain-text"])
        .build();
    text.buffer().set_text(code);
    let scroller = gtk4::ScrolledWindow::builder()
        .child(&text)
        .has_frame(true)
        .overlay_scrolling(false)
        .min_content_height(80)
        .vexpand(true)
        .build();
    let cancel = gtk4::Button::builder()
        .label(&copy::shared().action.cancel)
        .css_classes(["hc-pill-btn"])
        .build();
    let run = gtk4::Button::builder()
        .label("Run")
        .css_classes(["hc-pill-btn", "hc-primary-filled"])
        .build();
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
        .default_height(150 + 19 * code.lines().count().clamp(3, 22) as i32)
        .child(&content)
        .css_classes(["hc-window"])
        .build();
    dialog.set_default_widget(Some(&cancel));
    gtk4::prelude::GtkWindowExt::set_focus(&dialog, Some(&cancel));

    let (sender, answer) = tokio::sync::oneshot::channel();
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

/* --------------------------------------------------------------------------
Entrypoint
-------------------------------------------------------------------------- */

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
    let assets_dir = resolve_assets_dir();

    // Warm up syntax highlighter in the background while loading startup state.
    markdown_reformed_gtk4::warm_up();

    let startup = resolve_startup_with_transport(
        &cli,
        &config,
        state_dir.as_deref(),
        socket.as_deref(),
        transport.as_ref(),
    )?;
    let initial_thread = startup.thread;
    let latest_turn_id = startup.latest_turn_id;
    let initial_scroll_y = startup.initial_scroll_y;
    let initial_resume_state = startup.resume_state;

    let initial_feed = cli.snapshot.is_some().then(|| {
        query_history_feed_with_live_status_transport(
            local_store_dir,
            None,
            transport.as_ref(),
            "",
            FEED_LIMIT,
        )
    });

    let system_dark = detect_system_dark();
    let initial_palette = load_wallpaper_palette();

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

    let initial_target = resolve_thread_target(&initial_thread, cli.file.as_deref());

    let (instance_handle, focus_rx) = if cli.snapshot.is_none() {
        let focus_req = FocusRequest {
            state_dir: normalize_state_dir(state_dir.as_deref()),
            target: initial_target.clone(),
            turn_id: latest_turn_id,
            focus_composer: cli.focus_composer,
            open_history: cli.history || cli.recall.is_some(),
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
        assets_dir,
        active_thread: RefCell::new(initial_thread),
        latest_turn_id: Cell::new(latest_turn_id),
        active_conversation_id: Cell::new(initial_active_conv),
        active_stream_abort: RefCell::new(None),
        active_stream_seq: Cell::new(0),
        last_view_state: RefCell::new(initial_resume_state),
        hidden_turn_cache: RefCell::new(HashMap::new()),
        last_persisted_state: RefCell::new(None),
        pending_persist: RefCell::new(None),
        persist_in_flight: Cell::new(false),
        history_search_gen: Cell::new(0),
        thread_load_gen: Cell::new(0),
        attach_failed_at: Cell::new(None),
        initial_list: startup.list,
        initial_scroll_y,
        initial_feed: RefCell::new(initial_feed),
        initial_system_dark: system_dark,
        initial_palette,
        theme_monitors: RefCell::new(Vec::new()),
        tts_cancel: RefCell::new(None),
        tts_gen: Cell::new(0),
        clipboard_workers: RefCell::new(Vec::new()),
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

/* --------------------------------------------------------------------------
Live GTK4 Controller
-------------------------------------------------------------------------- */

#[derive(Default)]
struct LiveStreamOptions {
    profile: Option<String>,
    explicit_reply_to: Option<u64>,
    hide_prompt: bool,
    interrupt: bool,
}

struct StreamTurnContext {
    prompt_for_ui: String,
    hide_prompt: bool,
    start_profile: Option<String>,
    requested_project: Option<String>,
    status_notes: Vec<StatusNote>,
}

struct ViewerController {
    app: gtk4::Application,
    state: Rc<AppState>,
    window: gtk4::ApplicationWindow,
    root_overlay: gtk4::Overlay,
    css_provider: gtk4::CssProvider,
    main_scroll: gtk4::ScrolledWindow,
    column_box: gtk4::Box,
    column_clamp: ClampBin,
    /// The conversation, and all of them.
    pages: gtk4::Stack,
    tools: Tools,
    switcher: Switcher,
    list_page: ListPage,
    composer_clamp: ClampBin,
    composer: ComposerWidgets,
    find_pill: FindPillWidgets,
    modal: ModalOverlayWidgets,
    toasts: ToastStackWidgets,
    ui: RefCell<ViewerUiState>,
    live_turn: RefCell<Option<LiveTurnView>>,
    live_card_states: CardStateMap,
    remarkable_buttons: RemarkableButtonRegistry,
    last_render: RefCell<ViewRenderResult>,
    current_palette: RefCell<Option<WallpaperPalette>>,
    desktop_theme: RefCell<Option<DesktopTheme>>,
    scroll_spring: Cell<Option<Spring>>,
    scroll_running: Cell<bool>,
    scroll_save_debounce: RefCell<Option<glib::SourceId>>,
    suppress_scroll_follow_check: Cell<bool>,
    card_pictures: Arc<CardPictures>,
    remarkable_available: bool,
    /// The turn that was last reported as seen, and whether it was still running.
    seen: Cell<Option<(u64, bool)>>,
    /// The follow-ups of this window.
    waiting: WaitingList,
}

fn build_ui(app: &gtk4::Application, state: &Rc<AppState>) {
    // A label that gets the focus would otherwise select all of its text: on
    // opening a view, after a re-render, and with Tab.
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_label_select_on_focus(false);
    }
    let initial_dark = resolve_is_dark(state.cli.force_theme, state.initial_system_dark);
    let initial_mode = if state.initial_list {
        ViewMode::List
    } else {
        ViewMode::Thread
    };

    let available_profiles = build_available_profiles(&state.config);
    let initial_thread = state.active_thread.borrow().clone();
    let mut initial_find = FindState::default();
    if let Some(ref fq) = state.cli.initial_find
        && !fq.is_empty()
    {
        initial_find.open = true;
        initial_find.query = fq.clone();
    }

    let ui_state = ViewerUiState {
        view_mode: initial_mode,
        thread: initial_thread,
        feed: state.initial_feed.borrow_mut().take(),
        search: None,
        drop_cap_enabled: state.cli.drop_cap,
        show_turn_info: false,
        selected_profile: "auto".to_string(),
        available_profiles,
        streaming_follow: true,
        is_streaming: false,
        tts_playing: false,
        dark_mode: initial_dark,
        find: initial_find,
        jump_list: JumpList::default(),
        turns_runtime: HashMap::new(),
        card_states: HashMap::new(),
        remarkable_states: HashMap::new(),
        active_card_day_key: None,
    };

    // Late-bound weak controller cell so widgets can be constructed first and
    // wired cleanly to `Rc<ViewerController>`.
    let ctrl_slot: Rc<RefCell<Option<std::rc::Weak<ViewerController>>>> =
        Rc::new(RefCell::new(None));
    fn with_ctrl<F>(
        slot: &Rc<RefCell<Option<std::rc::Weak<ViewerController>>>>,
        f: F,
    ) -> Rc<dyn Fn()>
    where
        F: Fn(&Rc<ViewerController>) + 'static,
    {
        let s = Rc::clone(slot);
        Rc::new(move || {
            if let Some(weak) = s.borrow().as_ref()
                && let Some(c) = weak.upgrade()
            {
                f(&c);
            }
        })
    }

    fn with_ctrl_arg<T: 'static>(
        slot: &Rc<RefCell<Option<std::rc::Weak<ViewerController>>>>,
        f: impl Fn(&Rc<ViewerController>, T) + 'static,
    ) -> Rc<dyn Fn(T)> {
        let s = Rc::clone(slot);
        Rc::new(move |arg| {
            if let Some(c) = s.borrow().as_ref().and_then(std::rc::Weak::upgrade) {
                f(&c, arg);
            }
        })
    }

    let pill = Pill::new(with_ctrl(&ctrl_slot, |c| c.toggle_switcher()));
    let tools = Tools::new(ToolCallbacks {
        on_stop: with_ctrl(&ctrl_slot, |c| c.stop()),
        on_speak: with_ctrl(&ctrl_slot, |c| c.toggle_speak()),
        on_copy: with_ctrl(&ctrl_slot, |c| c.copy_full_markdown()),
        on_find: with_ctrl(&ctrl_slot, |c| c.open_find(None)),
        on_export: with_ctrl(&ctrl_slot, |c| c.open_export_modal()),
        on_info: with_ctrl(&ctrl_slot, |c| c.toggle_turn_info()),
        on_shortcuts: with_ctrl(&ctrl_slot, |c| c.toggle_shortcuts_modal()),
    });
    let row_callbacks = RowCallbacks {
        on_open: with_ctrl_arg(&ctrl_slot, |c, turn_id| {
            c.close_switcher();
            c.push_jump_point();
            c.open_turn(turn_id);
        }),
        on_answer: {
            let s = Rc::clone(&ctrl_slot);
            Rc::new(move |conversation, answer| {
                if let Some(c) = s.borrow().as_ref().and_then(std::rc::Weak::upgrade) {
                    c.answer_pending_question(conversation, answer);
                }
            })
        },
    };
    let on_search = with_ctrl_arg(&ctrl_slot, |c, query: String| c.search(query));
    let switcher = Switcher::new(
        &pill,
        row_callbacks.clone(),
        Rc::clone(&on_search),
        with_ctrl(&ctrl_slot, |c| {
            c.close_switcher();
            c.push_jump_point();
            c.open_list();
        }),
        with_ctrl(&ctrl_slot, |c| c.close_switcher()),
    );
    let list_page = ListPage::new(row_callbacks, on_search);

    let composer = ComposerWidgets::build(ComposerCallbacks {
        on_send: with_ctrl(&ctrl_slot, |c| c.send_from_composer(false)),
        on_stop: with_ctrl(&ctrl_slot, |c| c.stop()),
        on_cycle_profile: with_ctrl(&ctrl_slot, |c| c.cycle_profile()),
        on_clear_card_changes: with_ctrl(&ctrl_slot, |c| c.clear_unsent_card_changes()),
        on_dictation_failed: with_ctrl_arg(&ctrl_slot, |c, said: String| {
            let said = Some(said).filter(|said| !said.is_empty());
            let nothing = &copy::shared().composer.nothing_heard;
            c.toasts
                .show(said.as_ref().unwrap_or(nothing), ToastKind::Error);
        }),
    });

    let find_pill = FindPillWidgets::build(FindCallbacks {
        on_query_changed: {
            let s = Rc::clone(&ctrl_slot);
            Rc::new(move |q| {
                if let Some(c) = s.borrow().as_ref().and_then(std::rc::Weak::upgrade) {
                    c.set_find_query(q);
                }
            })
        },
        on_next: with_ctrl(&ctrl_slot, |c| c.find_step(true)),
        on_prev: with_ctrl(&ctrl_slot, |c| c.find_step(false)),
        on_close: with_ctrl(&ctrl_slot, |c| c.close_find()),
    });

    let modal = ModalOverlayWidgets::build();
    let toasts = ToastStackWidgets::build();

    let column_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(0)
        .css_classes(["hc-column"])
        .build();
    let column_clamp = ClampBin::new(760);
    column_clamp.set_child(Some(&column_box));

    let main_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .child(&column_clamp)
        .build();

    // What was there fades while the new one slides into its place
    let pages = gtk4::Stack::builder()
        .transition_type(gtk4::StackTransitionType::Crossfade)
        .transition_duration(150)
        .hhomogeneous(true)
        .vhomogeneous(true)
        .vexpand(true)
        .build();
    pages.add_named(&main_scroll, Some(ViewMode::Thread.page()));
    pages.add_named(&list_page.root, Some(ViewMode::List.page()));

    let composer_clamp = ClampBin::new(760);
    composer_clamp.set_child(Some(&composer.root));

    let root_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(0)
        .hexpand(true)
        .vexpand(true)
        .css_classes(["hc-root"])
        .build();
    let faded = gtk4::Overlay::builder().child(&pages).build();
    for (class, side) in [
        ("hc-fade-top", gtk4::Align::Start),
        ("hc-fade-bottom", gtk4::Align::End),
    ] {
        faded.add_overlay(
            &gtk4::Box::builder()
                .valign(side)
                .can_target(false)
                .css_classes([class])
                .build(),
        );
    }
    root_box.append(&faded);
    root_box.append(&composer_clamp);

    let root_overlay = gtk4::Overlay::new();
    root_overlay.set_child(Some(&root_box));
    root_overlay.add_overlay(&pill.root);
    root_overlay.add_overlay(&tools.root);
    root_overlay.add_overlay(&find_pill.root);
    root_overlay.add_overlay(&switcher.root);
    root_overlay.add_overlay(&modal.scrim);
    root_overlay.add_overlay(&modal.card_holder);
    root_overlay.add_overlay(&toasts.root);

    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title(format_window_title(&ui_state.thread.title))
        .default_width(state.cli.width)
        .default_height(state.cli.height)
        .child(&root_overlay)
        .css_classes(["hc-window"])
        .build();

    let css_provider = gtk4::CssProvider::new();
    gtk4::style_context_add_provider_for_display(
        &gtk4::prelude::WidgetExt::display(&window),
        &css_provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let remarkable_available = is_remarkable_available(&state.config.present);

    let controller = Rc::new(ViewerController {
        app: app.clone(),
        state: Rc::clone(state),
        window: window.clone(),
        root_overlay: root_overlay.clone(),
        css_provider,
        main_scroll: main_scroll.clone(),
        column_box,
        column_clamp,
        pages,
        tools,
        switcher,
        list_page,
        composer_clamp,
        composer,
        find_pill,
        modal,
        toasts,
        ui: RefCell::new(ui_state),
        live_turn: RefCell::new(None),
        live_card_states: Rc::new(RefCell::new(HashMap::new())),
        remarkable_buttons: Rc::new(RefCell::new(HashMap::new())),
        last_render: RefCell::new(ViewRenderResult::default()),
        current_palette: RefCell::new(state.initial_palette.clone()),
        desktop_theme: RefCell::new(DesktopTheme::load()),
        scroll_spring: Cell::new(None),
        scroll_running: Cell::new(false),
        scroll_save_debounce: RefCell::new(None),
        suppress_scroll_follow_check: Cell::new(false),
        card_pictures: Arc::new(CardPictures::default()),
        remarkable_available,
        seen: Cell::new(None),
        waiting: WaitingList::default(),
    });

    *ctrl_slot.borrow_mut() = Some(Rc::downgrade(&controller));

    // Apply initial Material Design 3 Expressive stylesheet.
    controller.apply_theme_css();

    // Install centralized keyboard controller (`docs/VIEWER_SHORTCUTS.md`).
    controller.install_keys();

    // Track scroll offset for debounced resume persistence & streaming auto-follow.
    {
        let ctrl_weak = Rc::downgrade(&controller);
        main_scroll.vadjustment().connect_value_changed(move |adj| {
            let Some(c) = ctrl_weak.upgrade() else {
                return;
            };
            let val = adj.value();
            let max_v = (adj.upper() - adj.page_size()).max(0.0);
            if !c.suppress_scroll_follow_check.get() {
                c.ui.borrow_mut().streaming_follow = (max_v - val) <= 48.0;
            }
            c.schedule_scroll_persist(val);
        });
    }

    // Clean shutdown hook: persist view state, stop TTS, passively detach active stream.
    {
        let ctrl_weak = Rc::downgrade(&controller);
        window.connect_close_request(move |_| {
            if let Some(c) = ctrl_weak.upgrade() {
                c.state.last_view_state.borrow_mut().scroll_y =
                    c.main_scroll.vadjustment().value().max(0.0).round();
                persist_view_state(&c.state);
                c.stop_tts();
                detach_active_stream(&c.state);
            }
            glib::Propagation::Proceed
        });
    }

    // Live theme & wallpaper palette watcher.
    setup_live_theme_watcher(&controller);

    // An answer that came while another window was in front is seen now.
    {
        let ctrl_weak = Rc::downgrade(&controller);
        window.connect_is_active_notify(move |_| {
            if let Some(c) = ctrl_weak.upgrade() {
                c.mark_seen();
            }
        });
    }

    // Initial UI sync & render.
    if let Some(ref fq) = state.cli.initial_find
        && !fq.is_empty()
    {
        controller.find_pill.open(Some(fq));
    }

    controller.pages.set_visible_child_name(initial_mode.page());
    controller.render_current_view();
    if state.cli.history || state.cli.recall.is_some() {
        controller.show_history(state.cli.recall.as_deref());
    }

    // Restore saved scroll offset after layout settles.
    if state.initial_scroll_y > 0.0 {
        let c = Rc::clone(&controller);
        let target_y = state.initial_scroll_y;
        glib::idle_add_local_once(move || {
            c.scroll_to_immediate(target_y);
        });
    }

    // Focus composer if requested via `--focus-composer`.
    if state.cli.focus_composer && !state.initial_list {
        let c = Rc::clone(&controller);
        glib::idle_add_local_once(move || {
            c.composer.focus_end();
        });
    }

    // Deferred background warmup + auto-attach active stream on startup.
    if state.cli.snapshot.is_none() {
        let c = Rc::clone(&controller);
        glib::idle_add_local_once(move || {
            c.refresh_feed();
            c.poll_feed();
            let is_thread = c.ui.borrow().view_mode == ViewMode::Thread;
            if is_thread && let Some(conv_id) = c.state.active_conversation_id.get() {
                c.start_attach_stream(conv_id);
            }
        });
    }

    // Single-instance focus deduplication listener.
    if let Some(mut focus_rx) = state.focus_rx.borrow_mut().take() {
        let c = Rc::clone(&controller);
        glib::spawn_future_local(async move {
            while let Some(req) = focus_rx.recv().await {
                c.handle_focus_request(req);
            }
        });
    }

    // Native GTK4 `--snapshot <OUT.png>` capture via WidgetPaintable + GskRenderer.
    if let Some(snapshot_out) = state.cli.snapshot.clone() {
        let captured = Rc::new(Cell::new(false));
        let c = Rc::clone(&controller);
        window.connect_map(move |_| {
            if captured.replace(true) {
                return;
            }
            let c_inner = Rc::clone(&c);
            let out = snapshot_out.clone();
            glib::timeout_add_local_once(Duration::from_millis(250), move || {
                c_inner.capture_native_snapshot_and_quit(&out);
            });
        });
    }

    window.present();
    controller.drop_label_focus();
    if state.initial_list && state.cli.recall.is_none() {
        // The keys of the list come first, and `/` is the way into its search
        gtk4::prelude::GtkWindowExt::set_focus(&window, gtk4::Widget::NONE);
    }
}

impl ViewerController {
    /// GTK gives the focus to the first label of a view, which then shows a
    /// caret in its text.
    fn drop_label_focus(&self) {
        let focus = gtk4::prelude::GtkWindowExt::focus(&self.window);
        if focus.is_some_and(|w| w.is::<gtk4::Label>()) {
            gtk4::prelude::GtkWindowExt::set_focus(&self.window, gtk4::Widget::NONE);
        }
    }

    fn apply_theme_css(&self) {
        let dark = self.ui.borrow().dark_mode;
        let pal = self.current_palette.borrow();
        let roles = app_roles(self.desktop_theme.borrow().as_ref(), pal.as_ref(), dark);
        self.css_provider
            .load_from_string(&build_css(&roles, pal.as_ref(), dark));
        self.switcher.set_colors(switcher_colors(&roles));
    }

    fn install_keys(self: &Rc<Self>) {
        let c = Rc::clone(self);
        let dispatcher = Rc::new(KeyDispatcher {
            window: self.window.clone(),
            find_entry: self.find_pill.entry.clone(),
            switcher_entry: self.switcher.entry.clone(),
            list_entry: self.list_page.entry.clone(),
            composer_view: self.composer.text_view.clone(),
            is_switcher_open: {
                let c = Rc::clone(&c);
                Rc::new(move || c.switcher.is_open())
            },
            is_on_list: {
                let c = Rc::clone(&c);
                Rc::new(move || c.ui.borrow().view_mode == ViewMode::List)
            },
            has_way_back: {
                let c = Rc::clone(&c);
                Rc::new(move || c.ui.borrow().jump_list.has_past())
            },
            is_menu_open: {
                let c = Rc::clone(&c);
                Rc::new(move || c.tools.is_menu_open())
            },
            is_find_open: {
                let c = Rc::clone(&c);
                Rc::new(move || c.ui.borrow().find.open)
            },
            modal_kind: {
                let c = Rc::clone(&c);
                Rc::new(move || c.modal.active_kind())
            },
            has_card_day_selected: {
                let c = Rc::clone(&c);
                Rc::new(move || c.ui.borrow().active_card_day_key.is_some())
            },
            on_reset_card_day: {
                let c = Rc::clone(&c);
                Rc::new(move || {
                    c.ui.borrow_mut().active_card_day_key = None;
                    c.render_current_view();
                })
            },
            on_close_modal: {
                let c = Rc::clone(&c);
                Rc::new(move || c.modal.close())
            },
            on_close_menu: {
                let c = Rc::clone(&c);
                Rc::new(move || c.tools.close_menu())
            },
            on_close_switcher: {
                let c = Rc::clone(&c);
                // What was typed goes first
                Rc::new(move || {
                    if !c.switcher.clear() {
                        c.close_switcher();
                    }
                })
            },
            on_clear_list_search: {
                let c = Rc::clone(&c);
                Rc::new(move || {
                    if !c.list_page.clear() {
                        gtk4::prelude::GtkWindowExt::set_focus(&c.window, gtk4::Widget::NONE);
                    }
                })
            },
            on_close_find: {
                let c = Rc::clone(&c);
                Rc::new(move || c.close_find())
            },
            on_close_window: {
                let c = Rc::clone(&c);
                Rc::new(move || c.window.close())
            },
            on_scroll_step: {
                let c = Rc::clone(&c);
                Rc::new(move |delta| c.scroll_by_smooth(delta))
            },
            on_scroll_half_page: {
                let c = Rc::clone(&c);
                Rc::new(move |down| {
                    let half = (c.main_scroll.vadjustment().page_size() * 0.5).max(160.0);
                    c.scroll_by_smooth(if down { half } else { -half });
                })
            },
            on_jump_top: {
                let c = Rc::clone(&c);
                Rc::new(move || {
                    c.push_jump_point();
                    c.scroll_to_smooth(0.0);
                })
            },
            on_jump_bottom: {
                let c = Rc::clone(&c);
                Rc::new(move || {
                    c.push_jump_point();
                    let vadj = c.main_scroll.vadjustment();
                    let max_v = (vadj.upper() - vadj.page_size()).max(0.0);
                    c.scroll_to_smooth(max_v);
                })
            },
            on_jump_back: {
                let c = Rc::clone(&c);
                Rc::new(move || c.jump_back())
            },
            on_jump_forward: {
                let c = Rc::clone(&c);
                Rc::new(move || c.jump_forward())
            },
            on_open_find: {
                let c = Rc::clone(&c);
                Rc::new(move || c.open_find(None))
            },
            on_find_next: {
                let c = Rc::clone(&c);
                Rc::new(move || c.find_step(true))
            },
            on_find_prev: {
                let c = Rc::clone(&c);
                Rc::new(move || c.find_step(false))
            },
            on_focus_composer: {
                let c = Rc::clone(&c);
                Rc::new(move || c.composer.focus_end())
            },
            on_copy_selection_or_md: {
                let c = Rc::clone(&c);
                Rc::new(move || c.copy_selection_or_markdown())
            },
            on_copy_full_md: {
                let c = Rc::clone(&c);
                Rc::new(move || c.copy_full_markdown())
            },
            on_copy_id: {
                let c = Rc::clone(&c);
                Rc::new(move || c.copy_active_id())
            },
            on_save_vault: {
                let c = Rc::clone(&c);
                Rc::new(move || c.save_conversation_to_vault())
            },
            on_open_export: {
                let c = Rc::clone(&c);
                Rc::new(move || c.open_export_modal())
            },
            on_toggle_speak: {
                let c = Rc::clone(&c);
                Rc::new(move || c.toggle_speak())
            },
            on_toggle_info: {
                let c = Rc::clone(&c);
                Rc::new(move || c.toggle_turn_info())
            },
            on_toggle_drop_cap: {
                let c = Rc::clone(&c);
                Rc::new(move || c.toggle_drop_cap())
            },
            on_toggle_shortcuts: {
                let c = Rc::clone(&c);
                Rc::new(move || c.toggle_shortcuts_modal())
            },
            on_toggle_switcher: {
                let c = Rc::clone(&c);
                Rc::new(move || c.toggle_switcher())
            },
            on_open_list: {
                let c = Rc::clone(&c);
                Rc::new(move || {
                    c.push_jump_point();
                    c.open_list();
                })
            },
            on_list_move: {
                let c = Rc::clone(&c);
                Rc::new(move |by| {
                    if c.switcher.is_open() {
                        c.switcher.step(by);
                    } else {
                        c.list_page.step(by);
                    }
                })
            },
            on_list_answer: {
                let c = Rc::clone(&c);
                Rc::new(move |by| {
                    if c.switcher.is_open() {
                        c.switcher.step_answer(by)
                    } else {
                        c.list_page.step_answer(by)
                    }
                })
            },
            on_list_activate: {
                let c = Rc::clone(&c);
                Rc::new(move || {
                    if c.switcher.is_open() {
                        c.switcher.activate();
                    } else {
                        c.list_page.activate();
                    }
                })
            },
            on_composer_send: {
                let c = Rc::clone(&c);
                Rc::new(move || c.send_from_composer(false))
            },
            on_composer_nudge: {
                let c = Rc::clone(&c);
                Rc::new(move || c.send_from_composer(true))
            },
            on_composer_external_edit: {
                let c = Rc::clone(&c);
                Rc::new(move || c.launch_composer_external_editor())
            },
            on_answer: {
                let c = Rc::clone(&c);
                Rc::new(move |yes| c.answer_yes_no(yes))
            },
        });

        install_key_controller(dispatcher);
    }

    fn build_view_callbacks(self: &Rc<Self>) -> ViewCallbacks {
        let c = Rc::clone(self);
        let card_callbacks = CardCallbacks {
            on_prompt: {
                let c = Rc::clone(&c);
                Rc::new(move |prompt| {
                    c.start_live_stream(
                        prompt,
                        LiveStreamOptions {
                            hide_prompt: true,
                            ..LiveStreamOptions::default()
                        },
                    );
                })
            },
            on_compose: {
                let c = Rc::clone(&c);
                Rc::new(move |text, profile| {
                    if let Some(prof) = profile.filter(|p| !p.trim().is_empty()) {
                        c.ui.borrow_mut().selected_profile = prof;
                    }
                    c.composer.set_text(&text);
                    c.refresh_composer_state();
                    c.composer.focus_end();
                })
            },
            on_open_url: {
                let c = Rc::clone(&c);
                Rc::new(move |url| c.open_external_url(&url))
            },
            on_host_action: {
                let c = Rc::clone(&c);
                Rc::new(move |turn_id, widget_id, rev, control, sends, values| {
                    c.handle_card_host_action(turn_id, widget_id, rev, control, sends, values);
                })
            },
            on_local_change: {
                let c = Rc::clone(&c);
                Rc::new(move || c.refresh_composer_state())
            },
            on_day_selected: {
                let c = Rc::clone(&c);
                Rc::new(move |day| {
                    c.ui.borrow_mut().active_card_day_key = day;
                })
            },
            load_stored_picture: {
                let c = Rc::clone(&c);
                Rc::new(move |turn_id, widget_id, rev, cb| {
                    c.load_stored_card_picture(turn_id, widget_id, rev, cb);
                })
            },
            load_remote_picture: {
                let c = Rc::clone(&c);
                Rc::new(move |url, cb| {
                    c.load_remote_card_picture(url, cb);
                })
            },
        };

        let md_callbacks = MarkdownViewCallbacks {
            on_open_url: {
                let c = Rc::clone(&c);
                Rc::new(move |url| c.open_external_url(&url))
            },
            on_copy_code: {
                let c = Rc::clone(&c);
                Rc::new(move |code| {
                    copy_text_to_clipboard(&c.state, &c.toasts, &code, None, false);
                })
            },
            on_run_code: {
                let c = Rc::clone(&c);
                Rc::new(move |scope_key, code_index, lang, code, output_box| {
                    c.handle_run_code(scope_key, code_index, lang, code, output_box);
                })
            },
            on_code_followup: {
                let c = Rc::clone(&c);
                Rc::new(move |prompt| {
                    c.start_live_stream(
                        prompt,
                        LiveStreamOptions {
                            hide_prompt: true,
                            ..LiveStreamOptions::default()
                        },
                    );
                })
            },
            on_code_dismiss: {
                let c = Rc::clone(&c);
                Rc::new(move |scope_key, code_index| {
                    if let Some(rt) = c.ui.borrow_mut().turns_runtime.get_mut(&scope_key) {
                        rt.code_outputs.remove(&code_index);
                    }
                })
            },
            on_footnote: {
                let c = Rc::clone(&c);
                Rc::new(move |label| c.jump_to_footnote(&label))
            },
            on_send_remarkable: {
                let c = Rc::clone(&c);
                Rc::new(move |url, title| c.handle_send_remarkable(url, title))
            },
        };

        ViewCallbacks {
            on_copy_answer: {
                let c = Rc::clone(&c);
                Rc::new(move |answer| {
                    let copied = &copy::shared().action.copied;
                    copy_text_to_clipboard(&c.state, &c.toasts, &answer, Some(copied), false);
                })
            },
            on_nudge_waiting: {
                let c = Rc::clone(&c);
                Rc::new(move |turn| c.take_back(turn, true))
            },
            on_remove_waiting: {
                let c = Rc::clone(&c);
                Rc::new(move |turn| c.take_back(turn, false))
            },
            on_answer_question: {
                let c = Rc::clone(&c);
                Rc::new(move |conv_id, answer| c.answer_pending_question(conv_id, answer))
            },
            on_activity_toggled: {
                let c = Rc::clone(&c);
                Rc::new(move |turn_key, has_prose, expanded| {
                    c.ui.borrow_mut().turn_runtime(&turn_key).activity_override =
                        Some((has_prose, expanded));
                })
            },
            card_callbacks,
            md_callbacks,
        }
    }

    fn render_current_view(self: &Rc<Self>) {
        self.drop_label_focus();
        self.remarkable_buttons.borrow_mut().clear();
        let callbacks = self.build_view_callbacks();
        let pal_guard = self.current_palette.borrow();
        let live_guard = self.live_turn.borrow();
        let ui_guard = self.ui.borrow();

        let told = live_guard.as_ref().map(|lt| lt.queued_messages.as_slice());
        let waiting = self
            .resolve_active_conversation_id()
            .map(|id| self.waiting.lines(id, told.unwrap_or_default()))
            .unwrap_or_default();
        let env = ViewRenderEnv {
            ui: &ui_guard,
            live_turn: live_guard.as_ref(),
            waiting: &waiting,
            can_nudge: goes(self.phase(), true) == Goes::Nudge,
            palette: pal_guard.as_ref(),
            assets_dir: &self.state.assets_dir,
            vault_dir: self.state.vault.as_deref(),
            remarkable_available: self.remarkable_available,
            remarkable_buttons: Rc::clone(&self.remarkable_buttons),
            card_states: Rc::clone(&self.live_card_states),
            callbacks: &callbacks,
        };

        let rendered = render_thread_view(&self.column_box, &env);

        let total_matches = rendered.find_matches.len();
        drop(ui_guard);
        drop(live_guard);
        drop(pal_guard);

        *self.last_render.borrow_mut() = rendered;

        {
            let mut ui = self.ui.borrow_mut();
            ui.find.total = total_matches;
            if total_matches == 0 || ui.find.active_index >= total_matches {
                ui.find.active_index = 0;
            }
            let status = ui.find.status_text();
            self.find_pill.set_status(&status);
        }

        self.refresh_chrome_state();
    }

    fn refresh_chrome_state(&self) {
        let ui = self.ui.borrow();
        let on_list = ui.view_mode == ViewMode::List;
        let title = if on_list {
            copy::shared().list.all.clone()
        } else {
            ui.thread.title.clone()
        };
        let waiting = ui.feed.as_ref().map_or(0, nav::waiting);
        let speaking = ui.tts_playing;
        drop(ui);

        self.window.set_title(Some(&format_window_title(&title)));
        self.switcher.set_title(&title, waiting);
        let working = self.ui.borrow().is_streaming;
        self.tools.update(on_list, speaking, working);
        // A file has nobody to go on talking with
        self.composer_clamp
            .set_visible(!on_list && self.resolve_active_conversation_id().is_some());
        self.refresh_composer_state();
    }

    fn active_id_chip(&self, ui: &ViewerUiState) -> Option<String> {
        let last = ui.thread.turns.last();
        let cid = self
            .state
            .active_conversation_id
            .get()
            .or_else(|| last.and_then(|t| t.conversation_id));
        let tid = self
            .state
            .latest_turn_id
            .get()
            .or_else(|| last.and_then(|t| t.turn_id));
        let text = format_id_ref(cid, tid);
        (!text.is_empty()).then_some(text)
    }

    fn sync_card_states_to_ui(&self) {
        let live = self.live_card_states.borrow();
        let mut ui = self.ui.borrow_mut();
        for (key, cell) in live.iter() {
            ui.card_states.insert(key.clone(), cell.borrow().clone());
        }
    }

    fn refresh_composer_state(&self) {
        self.sync_card_states_to_ui();
        let ui = self.ui.borrow();
        let changes = collect_unsent_card_changes(&ui.thread, &ui.card_states);
        self.composer
            .update_state(&ui.selected_profile, self.phase(), &changes);
    }

    fn phase(&self) -> Phase {
        Phase {
            working: self.ui.borrow().is_streaming,
            asked: self.open_question().is_some(),
        }
    }

    fn clear_unsent_card_changes(self: &Rc<Self>) {
        for cell in self.live_card_states.borrow().values() {
            cell.borrow_mut().clear_unsent();
        }
        self.ui.borrow_mut().clear_all_unsent_card_changes();
        self.render_current_view();
    }

    /* ----- Scrolling & Jump List ----- */

    fn current_jump_entry(&self) -> JumpEntry {
        let ui = self.ui.borrow();
        JumpEntry {
            mode: ui.view_mode,
            turn_id: self.state.latest_turn_id.get(),
            scroll_y: self.main_scroll.vadjustment().value(),
        }
    }

    fn push_jump_point(&self) {
        let entry = self.current_jump_entry();
        self.ui.borrow_mut().jump_list.push(entry);
    }

    fn jump_back(self: &Rc<Self>) {
        let cur = self.current_jump_entry();
        let target = self.ui.borrow_mut().jump_list.back(cur);
        if let Some(entry) = target {
            self.apply_jump_entry(entry);
        }
    }

    fn jump_forward(self: &Rc<Self>) {
        let target = self.ui.borrow_mut().jump_list.forward();
        if let Some(entry) = target {
            self.apply_jump_entry(entry);
        }
    }

    fn apply_jump_entry(self: &Rc<Self>, entry: JumpEntry) {
        let same_mode = self.ui.borrow().view_mode == entry.mode
            && self.state.latest_turn_id.get() == entry.turn_id;
        if same_mode {
            self.scroll_to_smooth(entry.scroll_y);
            return;
        }
        match (entry.mode, entry.turn_id) {
            (ViewMode::Thread, Some(turn_id)) => self.open_turn_at_scroll(turn_id, entry.scroll_y),
            (ViewMode::Thread, None) | (ViewMode::List, _) => self.open_list(),
        }
    }

    fn scroll_to_immediate(&self, target_y: f64) {
        self.scroll_spring.set(None);
        let vadj = self.main_scroll.vadjustment();
        let max_v = (vadj.upper() - vadj.page_size()).max(0.0);
        self.suppress_scroll_follow_check.set(true);
        vadj.set_value(target_y.clamp(0.0, max_v));
        self.suppress_scroll_follow_check.set(false);
    }

    fn scroll_by_smooth(self: &Rc<Self>, delta: f64) {
        let vadj = self.main_scroll.vadjustment();
        let max_v = (vadj.upper() - vadj.page_size()).max(0.0);
        let target = (vadj.value() + delta).clamp(0.0, max_v);
        self.scroll_to_smooth(target);
    }

    fn scroll_to_smooth(self: &Rc<Self>, target_y: f64) {
        let vadj = self.main_scroll.vadjustment();
        let start_y = vadj.value();
        let max_v = (vadj.upper() - vadj.page_size()).max(0.0);
        let end_y = target_y.clamp(0.0, max_v);
        if (end_y - start_y).abs() < 1.0 {
            vadj.set_value(end_y);
            return;
        }
        // A second key moves the target of the same spring, which keeps its speed
        let mut spring = self
            .scroll_spring
            .get()
            .unwrap_or_else(|| Spring::new(start_y, motion::SCROLL));
        spring.go(end_y);
        self.scroll_spring.set(Some(spring));
        let c = Rc::downgrade(self);
        motion::animate(
            &self.main_scroll,
            &self.scroll_running,
            move |scroll, dt| {
                let Some(c) = c.upgrade() else {
                    return false;
                };
                let mut moving = false;
                // None after a jump, or when the hand took over
                if let Some(mut spring) = c.scroll_spring.get()
                    && (scroll.vadjustment().value() - spring.value).abs() < 2.0
                {
                    moving = spring.step(dt);
                    let vadj = scroll.vadjustment();
                    let max_now = (vadj.upper() - vadj.page_size()).max(0.0);
                    vadj.set_value(spring.value.clamp(0.0, max_now));
                    c.scroll_spring.set(moving.then_some(spring));
                } else {
                    c.scroll_spring.set(None);
                }
                c.scroll_running.set(moving);
                moving
            },
        );
    }

    fn scroll_to_widget(self: &Rc<Self>, widget: &gtk4::Widget) {
        if let Some(pt) = widget.compute_point(&self.column_box, &graphene::Point::zero()) {
            let y = (f64::from(pt.y()) - 40.0).max(0.0);
            self.scroll_to_smooth(y);
        }
    }

    fn scroll_to_bottom_if_following(&self) {
        if !self.ui.borrow().streaming_follow {
            return;
        }
        let scroll = self.main_scroll.clone();
        glib::idle_add_local_once(move || {
            let vadj = scroll.vadjustment();
            let max_v = (vadj.upper() - vadj.page_size()).max(0.0);
            vadj.set_value(max_v);
        });
    }

    fn schedule_scroll_persist(self: &Rc<Self>, scroll_y: f64) {
        if let Some(prev) = self.scroll_save_debounce.borrow_mut().take() {
            prev.remove();
        }
        let c = Rc::clone(self);
        let sid = glib::timeout_add_local_once(Duration::from_millis(250), move || {
            c.scroll_save_debounce.borrow_mut().take();
            c.state.last_view_state.borrow_mut().scroll_y = scroll_y.max(0.0).round();
            persist_view_state_async(&c.state);
        });
        *self.scroll_save_debounce.borrow_mut() = Some(sid);
    }

    fn jump_to_footnote(self: &Rc<Self>, label: &str) {
        let target = self
            .last_render
            .borrow()
            .footnote_targets
            .get(label)
            .cloned();
        if let Some(widget) = target {
            self.push_jump_point();
            self.scroll_to_widget(&widget);
        }
    }

    /* ----- Find in Page ----- */

    fn open_find(self: &Rc<Self>, initial: Option<&str>) {
        {
            let mut ui = self.ui.borrow_mut();
            ui.find.open = true;
            if let Some(q) = initial {
                ui.find.set_query(q.to_string());
            }
        }
        let q = self.ui.borrow().find.query.clone();
        self.find_pill.open((!q.is_empty()).then_some(q.as_str()));
        if !q.is_empty() {
            self.render_current_view();
            self.scroll_to_active_find_match();
        }
    }

    fn close_find(self: &Rc<Self>) {
        let was_active = {
            let mut ui = self.ui.borrow_mut();
            let had_q = !ui.find.query.is_empty();
            ui.find.close();
            had_q
        };
        self.find_pill.close();
        gtk4::prelude::GtkWindowExt::set_focus(&self.window, gtk4::Widget::NONE);
        if was_active {
            self.render_current_view();
        }
    }

    fn set_find_query(self: &Rc<Self>, query: String) {
        self.ui.borrow_mut().find.set_query(query);
        self.render_current_view();
        self.scroll_to_active_find_match();
    }

    fn find_step(self: &Rc<Self>, forward: bool) {
        let stepped = {
            let mut ui = self.ui.borrow_mut();
            if !ui.find.open || ui.find.query.is_empty() {
                return;
            }
            if forward {
                ui.find.next()
            } else {
                ui.find.prev()
            }
        };
        if stepped.is_some() {
            self.render_current_view();
            self.scroll_to_active_find_match();
        }
    }

    fn scroll_to_active_find_match(self: &Rc<Self>) {
        let active_idx = self.ui.borrow().find.active_index;
        let target = self
            .last_render
            .borrow()
            .find_matches
            .iter()
            .find(|m| m.index == active_idx)
            .map(|m| m.widget.clone());
        if let Some(widget) = target {
            self.scroll_to_widget(&widget);
        }
    }

    /* ----- From one conversation to another ----- */

    fn toggle_switcher(self: &Rc<Self>) {
        if self.switcher.is_open() {
            self.close_switcher();
        } else {
            self.open_switcher();
        }
    }

    fn open_switcher(self: &Rc<Self>) {
        self.switcher.clear();
        self.show_feed();
        self.switcher.open();
        self.refresh_feed();
    }

    fn close_switcher(self: &Rc<Self>) {
        if !self.switcher.is_open() {
            return;
        }
        self.switcher.close();
        self.switcher.clear();
        gtk4::prelude::GtkWindowExt::set_focus(&self.window, gtk4::Widget::NONE);
    }

    /// The page with all conversations, which nothing is open on.
    fn open_list(self: &Rc<Self>) {
        let left = self.state.latest_turn_id.get();
        self.stop_tts();
        detach_active_stream(&self.state);
        self.state
            .thread_load_gen
            .set(self.state.thread_load_gen.get().wrapping_add(1));
        *self.live_turn.borrow_mut() = None;
        self.state.latest_turn_id.set(None);
        self.state.active_conversation_id.set(None);
        let empty = loader::empty_thread(self.ui.borrow().drop_cap_enabled);
        *self.state.active_thread.borrow_mut() = empty.clone();
        self.live_card_states.borrow_mut().clear();
        {
            let mut ui = self.ui.borrow_mut();
            ui.view_mode = ViewMode::List;
            ui.thread = empty;
            ui.is_streaming = false;
            ui.card_states.clear();
            ui.active_card_day_key = None;
        }
        *self.state.last_view_state.borrow_mut() = ViewerResumeState::default();
        persist_view_state_async(&self.state);
        self.list_page.clear();
        self.show_page(ViewMode::List);
        self.refresh_chrome_state();
        self.show_feed();
        if let Some(turn_id) = left {
            self.list_page.select_turn(turn_id);
        }
        gtk4::prelude::GtkWindowExt::set_focus(&self.window, gtk4::Widget::NONE);
        self.refresh_feed();
    }

    /// Slides a page in, also if it is another conversation on the same one.
    fn show_page(&self, mode: ViewMode) {
        self.pages.set_visible_child_name(mode.page());
        match mode {
            ViewMode::Thread => self.column_clamp.enter(),
            ViewMode::List => self.list_page.clamp.enter(),
        }
    }

    /// What `--history` and `--recall` ask for.
    fn show_history(self: &Rc<Self>, query: Option<&str>) {
        let entry = if self.ui.borrow().view_mode == ViewMode::List {
            &self.list_page.entry
        } else {
            self.open_switcher();
            &self.switcher.entry
        };
        entry.set_text(query.unwrap_or_default());
        entry.grab_focus_without_selecting();
        entry.set_position(-1);
    }

    fn search(self: &Rc<Self>, query: String) {
        let next = self.state.history_search_gen.get().wrapping_add(1);
        self.state.history_search_gen.set(next);
        if query.trim().is_empty() {
            self.ui.borrow_mut().search = None;
            self.show_feed();
            return;
        }
        let c = Rc::clone(self);
        self.load_feed(query.clone(), move |feed| {
            if c.state.history_search_gen.get() == next {
                c.ui.borrow_mut().search = Some((query, feed));
                c.show_feed();
            }
        });
    }

    fn load_feed(&self, query: String, then: impl FnOnce(ViewerHistoryFeed) + 'static) {
        let local_dir = self.state.local_store_dir().map(Path::to_path_buf);
        let transport = self.state.effective_transport();
        let load = move || {
            query_history_feed_with_live_status_transport(
                local_dir.as_deref(),
                None,
                transport.as_ref(),
                &query,
                FEED_LIMIT,
            )
        };
        if self.state.cli.snapshot.is_some() {
            // A picture is of what is stored, and needs no daemon
            then(ViewerHistoryFeed {
                problem: None,
                ..load()
            });
            return;
        }
        glib::spawn_future_local(async move {
            then(gio::spawn_blocking(load).await.unwrap_or_default());
        });
    }

    /// The stream may be there before the list, which knows when the work began.
    fn fill_in_start(self: &Rc<Self>) {
        let missing = self
            .live_turn
            .borrow()
            .as_ref()
            .filter(|lt| lt.started_ms.is_none())
            .and_then(|lt| lt.turn_id);
        let Some(started_ms) = missing.and_then(|turn| self.work_began(turn)) else {
            return;
        };
        if let Some(lt) = self.live_turn.borrow_mut().as_mut() {
            lt.started_ms = Some(started_ms);
        }
        self.render_current_view();
    }

    fn refresh_feed(self: &Rc<Self>) {
        let c = Rc::clone(self);
        self.load_feed(String::new(), move |mut feed| {
            {
                let mut ui = c.ui.borrow_mut();
                // What was loaded before is still good to open and to read
                if feed.problem.is_some()
                    && feed.active_threads.is_empty()
                    && feed.items.is_empty()
                    && let Some(before) = ui.feed.take()
                {
                    feed = ViewerHistoryFeed {
                        problem: feed.problem,
                        ..before
                    };
                }
                ui.feed = Some(feed);
            }
            c.fill_in_start();
            c.show_feed();
            c.refresh_chrome_state();
        });
    }

    fn poll_feed(self: &Rc<Self>) {
        let c = Rc::downgrade(self);
        let round = Cell::new(0u32);
        glib::timeout_add_local(FEED_POLL, move || {
            let Some(c) = c.upgrade() else {
                return glib::ControlFlow::Break;
            };
            round.set(round.get().wrapping_add(1));
            let in_sight = c.window.is_active()
                && (c.switcher.is_open() || c.ui.borrow().view_mode == ViewMode::List);
            if in_sight || round.get().is_multiple_of(QUIET_POLLS) {
                c.refresh_feed();
            }
            glib::ControlFlow::Continue
        });
    }

    fn show_feed(&self) {
        let ui = self.ui.borrow();
        let (now_ms, today) = (store::unix_timestamp_ms(), store::local_today_ymd());
        let loading = ui.feed.is_none();
        let empty = ViewerHistoryFeed::default();
        let searched = ui.search.is_some();
        let feed = match (&ui.search, &ui.feed) {
            (Some((_, found)), _) => found,
            (None, Some(feed)) => feed,
            (None, None) => &empty,
        };
        if self.switcher.is_open() || !searched {
            self.switcher.show(feed, searched, now_ms, &today);
        }
        if ui.view_mode == ViewMode::List {
            self.list_page.show(feed, loading, searched, now_ms, &today);
        }
    }

    /// Tells the daemon that the newest answer on the screen was seen, so that
    /// its mark goes away on every device. Only with the window in front: a
    /// stream in the background is read by nobody.
    fn mark_seen(&self) {
        let ui = self.ui.borrow();
        if self.state.cli.snapshot.is_some()
            || ui.view_mode != ViewMode::Thread
            || !self.window.is_active()
        {
            return;
        }
        let Some(turn_id) = self.state.latest_turn_id.get() else {
            return;
        };
        let now = (turn_id, ui.is_streaming);
        if self.seen.get() == Some(now) {
            return;
        }
        if let Some(transport) = self.state.effective_transport() {
            self.seen.set(Some(now));
            stream::send_turn_seen(transport, turn_id);
        }
    }

    /* ----- View Transitions & Actions ----- */

    fn toggle_turn_info(self: &Rc<Self>) {
        {
            let mut ui = self.ui.borrow_mut();
            ui.show_turn_info = !ui.show_turn_info;
        }
        self.render_current_view();
    }

    fn toggle_drop_cap(self: &Rc<Self>) {
        let next = {
            let mut ui = self.ui.borrow_mut();
            ui.drop_cap_enabled = !ui.drop_cap_enabled;
            ui.drop_cap_enabled
        };
        self.toasts.show(
            if next {
                "Drop caps enabled"
            } else {
                "Drop caps disabled"
            },
            ToastKind::Info,
        );
        self.render_current_view();
    }

    fn toggle_shortcuts_modal(self: &Rc<Self>) {
        if self.modal.active_kind() == overlays::ModalKind::Shortcuts {
            self.modal.close();
        } else {
            self.modal.show_shortcuts();
        }
    }

    fn cycle_profile(&self) {
        let mut ui = self.ui.borrow_mut();
        let mut choices = vec!["auto".to_string()];
        for p in &ui.available_profiles {
            if !choices.iter().any(|c| c == p) {
                choices.push(p.clone());
            }
        }
        let pos = choices
            .iter()
            .position(|c| c == &ui.selected_profile)
            .unwrap_or(0);
        ui.selected_profile = choices[(pos + 1) % choices.len()].clone();
        drop(ui);
        self.refresh_composer_state();
    }

    fn open_external_url(&self, url: &str) {
        if self.state.cli.snapshot.is_some() {
            return;
        }
        let trimmed = url.trim();
        if !(trimmed.starts_with("https://")
            || trimmed.starts_with("http://")
            || trimmed.starts_with("mailto:"))
        {
            return;
        }
        let _ = gio::AppInfo::launch_default_for_uri(trimmed, gio::AppLaunchContext::NONE);
        self.toasts
            .show(&format!("Opened external link: {trimmed}"), ToastKind::Info);
    }

    /* ----- Copy, Vault & Export ----- */

    fn full_thread_markdown(&self) -> String {
        let ui = self.ui.borrow();
        let mut parts = Vec::new();
        for turn in &ui.thread.turns {
            let clean = without_slots(&turn.markdown);
            if !clean.trim().is_empty() {
                parts.push(clean.trim().to_string());
            }
        }
        if let Some(ref live) = *self.live_turn.borrow() {
            let clean = without_slots(&live.markdown);
            if !clean.trim().is_empty()
                && !ui
                    .thread
                    .turns
                    .iter()
                    .any(|t| t.turn_id == live.turn_id && live.turn_id.is_some())
            {
                parts.push(clean.trim().to_string());
            }
        }
        parts.join("\n\n---\n\n")
    }

    fn copy_selection_or_markdown(&self) {
        if let Some(selected) = self.last_render.borrow().selected_text() {
            copy_text_to_clipboard(&self.state, &self.toasts, &selected, None, false);
            return;
        }
        self.copy_full_markdown();
    }

    fn copy_full_markdown(&self) {
        let md = self.full_thread_markdown();
        if md.trim().is_empty() {
            self.toasts
                .show(&copy::shared().action.nothing_to_copy, ToastKind::Info);
            return;
        }
        copy_text_to_clipboard(&self.state, &self.toasts, &md, None, false);
    }

    fn copy_active_id(&self) {
        let chip = {
            let ui = self.ui.borrow();
            self.active_id_chip(&ui)
        };
        let Some(text) = chip else {
            self.toasts
                .show(&copy::shared().action.nothing_to_copy, ToastKind::Info);
            return;
        };
        copy_text_to_clipboard(
            &self.state,
            &self.toasts,
            &text,
            Some(&format!("Copied {text}")),
            false,
        );
    }

    fn save_conversation_to_vault(self: &Rc<Self>) {
        let md = self.full_thread_markdown();
        if md.trim().is_empty() {
            self.toasts
                .show("Nothing to save to vault yet", ToastKind::Info);
            return;
        }
        let title = self.ui.borrow().thread.title.clone();
        let vault = self.state.vault.clone();
        let c = Rc::clone(self);
        glib::spawn_future_local(async move {
            let outcome = gio::spawn_blocking(move || {
                save_to_vault(vault.as_deref(), "append", &title, &md, None)
            })
            .await;
            match outcome {
                Ok(Ok(out)) => {
                    if out.preview_only {
                        let c_copy = Rc::clone(&c);
                        c.modal.show_preview(
                            "Vault Journal Preview",
                            &out.message,
                            &out.preview,
                            Rc::new(move |text| {
                                copy_text_to_clipboard(
                                    &c_copy.state,
                                    &c_copy.toasts,
                                    &text,
                                    Some("Copied preview"),
                                    false,
                                );
                            }),
                        );
                    }
                    c.toasts.show(
                        &out.message,
                        if out.saved {
                            ToastKind::Ok
                        } else {
                            ToastKind::Info
                        },
                    );
                }
                Ok(Err(err)) => {
                    c.toasts
                        .show(&format!("Vault write failed: {err:#}"), ToastKind::Error);
                }
                Err(_) => {}
            }
        });
    }

    fn open_export_modal(self: &Rc<Self>) {
        let turn_count = self.ui.borrow().thread.turns.len();
        if turn_count == 0 {
            self.toasts
                .show(&copy::shared().action.nothing_to_export, ToastKind::Info);
            return;
        }
        let c = Rc::clone(self);
        self.modal.show_export(
            ExportScope::Current,
            turn_count,
            Rc::new(move |format, scope| {
                c.handle_export(format, scope);
            }),
        );
    }

    fn handle_export(self: &Rc<Self>, format: ExportFormat, scope: ExportScope) {
        let thread = self.ui.borrow().thread.clone();
        let current_idx = self.current_visible_turn_index();
        let doc = build_export_document_for_thread(&thread, scope, current_idx);
        if doc.is_empty() {
            self.toasts
                .show(&copy::shared().action.nothing_to_export, ToastKind::Warn);
            return;
        }

        let today = store::local_today_ymd();
        let extra_css =
            if format == ExportFormat::Html && doc.turns.iter().any(|t| t.widget_html.is_some()) {
                safe_join_asset(&self.state.assets_dir, "viewer.css")
                    .and_then(|p| std::fs::read_to_string(p).ok())
            } else {
                None
            };

        let c = Rc::clone(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                let dir = resolve_downloads_dir()?;
                export_text_document_to_dir(&dir, &today, &doc, format, extra_css.as_deref())
            })
            .await;

            match result {
                Ok(Ok(outcome)) => {
                    c.state
                        .exported_paths
                        .borrow_mut()
                        .insert(outcome.path.clone());
                    c.state
                        .exported_dirs
                        .borrow_mut()
                        .insert(outcome.dir.clone());
                    if let Some(content) = outcome.content {
                        let mut cache = c.state.exported_text_cache.borrow_mut();
                        if cache.len() >= 8 {
                            cache.clear();
                        }
                        cache.insert(outcome.path.clone(), content);
                    }
                    let c1 = Rc::clone(&c);
                    let c2 = Rc::clone(&c);
                    let c3 = Rc::clone(&c);
                    let c4 = Rc::clone(&c);
                    c.toasts.show_export(
                        &outcome.filename,
                        outcome.path,
                        outcome.dir,
                        ExportToastCallbacks {
                            on_copy_path: Rc::new(move |p| {
                                let s = p.display().to_string();
                                copy_text_to_clipboard(
                                    &c1.state,
                                    &c1.toasts,
                                    &s,
                                    Some("Copied file path"),
                                    false,
                                );
                            }),
                            on_open_file: Rc::new(move |p| c2.open_exported_path(p)),
                            on_open_folder: Rc::new(move |d| c3.open_exported_path(d)),
                            on_copy_content: Rc::new(move |p| {
                                if let Some(content) =
                                    c4.state.exported_text_cache.borrow().get(&p).cloned()
                                {
                                    copy_text_to_clipboard(
                                        &c4.state,
                                        &c4.toasts,
                                        &content,
                                        Some("Copied exported content"),
                                        false,
                                    );
                                }
                            }),
                        },
                    );
                }
                Ok(Err(err)) => {
                    c.toasts
                        .show(&format!("Export failed: {err:#}"), ToastKind::Error);
                }
                Err(_) => {
                    c.toasts
                        .show("Export worker exited unexpectedly", ToastKind::Error);
                }
            }
        });
    }

    fn open_exported_path(self: &Rc<Self>, target: PathBuf) {
        let allowed = self.state.exported_paths.borrow().contains(&target)
            || self.state.exported_dirs.borrow().contains(&target);
        if !allowed {
            self.toasts.show(
                "Refused to open path outside this session's exports",
                ToastKind::Error,
            );
            return;
        }
        let c = Rc::clone(self);
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || open_path_with_xdg(&target)).await;
            if let Ok(Err(err)) = res {
                c.toasts.show(
                    &format!("Could not open exported item: {err:#}"),
                    ToastKind::Error,
                );
            }
        });
    }

    fn current_visible_turn_index(&self) -> Option<usize> {
        let turns = &self.last_render.borrow().turn_widgets;
        if turns.is_empty() {
            return None;
        }
        let scroll_y = self.main_scroll.vadjustment().value();
        let mut best = turns.len() - 1;
        for (idx, (_, widget)) in turns.iter().enumerate() {
            if let Some(pt) = widget.compute_point(&self.column_box, &graphene::Point::zero())
                && f64::from(pt.y()) <= scroll_y + 120.0
            {
                best = idx;
            }
        }
        Some(best)
    }

    /* ----- TTS Speak / Stop ----- */

    fn stop_tts(&self) {
        let next_gen = self.state.tts_gen.get().wrapping_add(1);
        self.state.tts_gen.set(next_gen);
        if let Some(tx) = self.state.tts_cancel.borrow_mut().take() {
            let _ = tx.send(true);
        }
        self.ui.borrow_mut().tts_playing = false;
        self.refresh_chrome_state();
    }

    fn toggle_speak(self: &Rc<Self>) {
        let playing = self.ui.borrow().tts_playing;
        if playing {
            self.stop_tts();
            return;
        }
        let text = {
            let ui = self.ui.borrow();
            ui.thread
                .turns
                .last()
                .map(|t| without_slots(&t.markdown))
                .unwrap_or_default()
        };
        if text.trim().is_empty() {
            self.toasts
                .show(&copy::shared().action.nothing_to_read, ToastKind::Info);
            return;
        }

        self.stop_tts();
        let generation = self.state.tts_gen.get().wrapping_add(1);
        self.state.tts_gen.set(generation);
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        *self.state.tts_cancel.borrow_mut() = Some(cancel_tx);
        self.ui.borrow_mut().tts_playing = true;
        self.refresh_chrome_state();

        let c = Rc::clone(self);
        let seq = register_tts_handler(move |ev| {
            if c.state.tts_gen.get() != generation {
                return;
            }
            match ev {
                TtsUiEvent::Started => {
                    c.ui.borrow_mut().tts_playing = true;
                    c.refresh_chrome_state();
                }
                TtsUiEvent::Finished => {
                    let _ = c.state.tts_cancel.borrow_mut().take();
                    c.ui.borrow_mut().tts_playing = false;
                    c.refresh_chrome_state();
                }
                TtsUiEvent::Error(err_msg) => {
                    let _ = c.state.tts_cancel.borrow_mut().take();
                    c.ui.borrow_mut().tts_playing = false;
                    c.refresh_chrome_state();
                    c.toasts.show(&err_msg, ToastKind::Warn);
                }
            }
        });

        spawn_tts_stream(
            self.state.socket.clone(),
            self.state.config.present.speak.clone(),
            text,
            cancel_rx,
            move |ev| deliver_tts_event(seq, ev),
        );
    }

    /* ----- Code Snippet Runner & reMarkable ----- */

    fn mount_code_output(
        self: &Rc<Self>,
        scope_key: &str,
        code_index: usize,
        output_box: &gtk4::Box,
        out: CodeRunOutput,
    ) {
        self.ui
            .borrow_mut()
            .turn_runtime(scope_key)
            .code_outputs
            .insert(code_index, out.clone());
        let c_follow = Rc::clone(self);
        let c_dismiss = Rc::clone(self);
        let key_d = scope_key.to_string();
        let ob_d = output_box.clone();
        render_code_output_box(
            output_box,
            &out,
            Rc::new(move |prompt| {
                c_follow.start_live_stream(
                    prompt,
                    LiveStreamOptions {
                        hide_prompt: true,
                        ..LiveStreamOptions::default()
                    },
                );
            }),
            Rc::new(move || {
                clear_box(&ob_d);
                ob_d.set_visible(false);
                if let Some(rt) = c_dismiss.ui.borrow_mut().turns_runtime.get_mut(&key_d) {
                    rt.code_outputs.remove(&code_index);
                }
            }),
        );
    }

    fn handle_run_code(
        self: &Rc<Self>,
        scope_key: String,
        code_index: usize,
        lang: String,
        code: String,
        output_box: gtk4::Box,
    ) {
        let norm_lang = if lang.trim().is_empty() {
            "sh".to_string()
        } else {
            lang.to_ascii_lowercase()
        };

        if let Some(denied) =
            check_snippet_denied(&self.state.config.permissions.deny, &code, &norm_lang)
        {
            let app = &copy::shared().brand.app;
            self.mount_code_output(
                &scope_key,
                code_index,
                &output_box,
                CodeRunOutput {
                    lang: norm_lang,
                    status: CodeRunStatus::Denied,
                    duration_ms: Some(0),
                    stdout: String::new(),
                    stderr: format!(
                        "[{app}] Refused to execute snippet: `{denied}` is blocked by safety policy."
                    ),
                    note: None,
                },
            );
            self.toasts.show(
                &format!("Blocked snippet containing denied command `{denied}`"),
                ToastKind::Warn,
            );
            return;
        }

        if self.state.cli.snapshot.is_some() || !self.window.is_visible() {
            let app = &copy::shared().brand.app;
            self.mount_code_output(
                &scope_key,
                code_index,
                &output_box,
                CodeRunOutput {
                    lang: norm_lang,
                    status: CodeRunStatus::Cancelled,
                    duration_ms: Some(0),
                    stdout: String::new(),
                    stderr: format!("[{app}] Snippet execution requires interactive confirmation."),
                    note: None,
                },
            );
            return;
        }

        let (heading, preview) = format_snippet_confirm_preview(&code, &norm_lang);
        let answer = ask_to_run_snippet(&self.window, &heading, &preview);

        let c = Rc::clone(self);
        glib::spawn_future_local(async move {
            if !answer.await.unwrap_or(false) {
                c.mount_code_output(
                    &scope_key,
                    code_index,
                    &output_box,
                    CodeRunOutput {
                        lang: norm_lang,
                        status: CodeRunStatus::Cancelled,
                        duration_ms: Some(0),
                        stdout: String::new(),
                        stderr: format!(
                            "[{}] Snippet execution cancelled by user.",
                            copy::shared().brand.app
                        ),
                        note: None,
                    },
                );
                return;
            }

            c.mount_code_output(
                &scope_key,
                code_index,
                &output_box,
                CodeRunOutput {
                    lang: norm_lang.clone(),
                    status: CodeRunStatus::Running,
                    duration_ms: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    note: None,
                },
            );

            let lang_for_run = norm_lang.clone();
            let outcome = gio::spawn_blocking(move || {
                execute_snippet_with_timeout(&code, &lang_for_run, Duration::from_secs(15))
            })
            .await
            .unwrap_or_else(|_| SnippetOutcome {
                stdout: String::new(),
                stderr: "Snippet worker thread panicked".to_string(),
                exit_code: -1,
                duration_ms: 0,
                timed_out: false,
            });

            let status = if outcome.timed_out {
                CodeRunStatus::TimedOut
            } else if outcome.exit_code < 0 {
                CodeRunStatus::Failed
            } else {
                CodeRunStatus::Exited(outcome.exit_code)
            };

            c.mount_code_output(
                &scope_key,
                code_index,
                &output_box,
                CodeRunOutput {
                    lang: norm_lang,
                    status,
                    duration_ms: Some(outcome.duration_ms),
                    stdout: outcome.stdout,
                    stderr: outcome.stderr,
                    note: None,
                },
            );
        });
    }

    fn handle_send_remarkable(self: &Rc<Self>, raw_url: String, title: Option<String>) {
        let clean_url = match validate_remarkable_url(&raw_url) {
            Ok(u) => u,
            Err(err) => {
                self.toasts.show(&format!("{err:#}"), ToastKind::Error);
                return;
            }
        };
        if !self.remarkable_available {
            self.toasts.show(
                "reMarkable sender command is not available",
                ToastKind::Warn,
            );
            return;
        }

        self.ui
            .borrow_mut()
            .remarkable_states
            .insert(clean_url.clone(), RemarkableState::Sending);
        update_remarkable_buttons(
            &self.remarkable_buttons,
            &clean_url,
            RemarkableState::Sending,
        );

        let present = self.state.config.present.clone();
        let c = Rc::clone(self);
        glib::spawn_future_local(async move {
            let url_bg = clean_url.clone();
            let res = gio::spawn_blocking(move || {
                send_url_to_remarkable(&present, &url_bg, title.as_deref(), REMARKABLE_SEND_TIMEOUT)
            })
            .await;

            match res {
                Ok(Ok(outcome)) => {
                    c.ui.borrow_mut()
                        .remarkable_states
                        .insert(clean_url.clone(), RemarkableState::Sent);
                    update_remarkable_buttons(
                        &c.remarkable_buttons,
                        &clean_url,
                        RemarkableState::Sent,
                    );
                    c.toasts.show(&outcome.message, ToastKind::Ok);
                }
                Ok(Err(err)) => {
                    c.ui.borrow_mut()
                        .remarkable_states
                        .insert(clean_url.clone(), RemarkableState::Error);
                    update_remarkable_buttons(
                        &c.remarkable_buttons,
                        &clean_url,
                        RemarkableState::Error,
                    );
                    c.toasts.show(
                        &format!("reMarkable send failed: {err:#}"),
                        ToastKind::Error,
                    );
                }
                Err(_) => {
                    c.ui.borrow_mut()
                        .remarkable_states
                        .insert(clean_url.clone(), RemarkableState::Error);
                    update_remarkable_buttons(
                        &c.remarkable_buttons,
                        &clean_url,
                        RemarkableState::Error,
                    );
                }
            }
        });
    }

    /* ----- Composer, Streaming, Questions, Queueing, Cards ----- */

    fn launch_composer_external_editor(self: &Rc<Self>) {
        if self.state.external_editor_active.get() {
            return;
        }
        self.state.external_editor_active.set(true);
        let initial_text = self.composer.text();
        let app_id = self.state.app_id.clone();
        let window = self.window.clone();
        let c = Rc::clone(self);
        launch_external_editor(initial_text, app_id, window, move |outcome| {
            c.state.external_editor_active.set(false);
            match outcome {
                ExternalEditOutcome::Saved(text) => {
                    c.composer.set_text(&text);
                    c.composer.focus_end();
                }
                ExternalEditOutcome::Cancelled => {
                    c.composer.focus_end();
                }
                ExternalEditOutcome::Error(err) => {
                    c.toasts.show(&err, ToastKind::Error);
                    c.composer.focus_end();
                }
            }
        });
    }

    /// What `Enter` does, or with `nudge` a word to the running answer.
    fn send_from_composer(self: &Rc<Self>, nudge: bool) {
        let raw_text = self.composer.text();
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            return;
        }

        let (slash_profile, body_text) = {
            let ui = self.ui.borrow();
            parse_composer_slash_prefix(trimmed, &ui.available_profiles)
        };
        if body_text.trim().is_empty() {
            return;
        }

        self.sync_card_states_to_ui();
        let unsent_changes = {
            let ui = self.ui.borrow();
            collect_unsent_card_changes(&ui.thread, &ui.card_states)
        };

        let goes = goes(self.phase(), nudge);
        if goes == Goes::Answer
            && let Some(conv_id) = self.asking_conversation()
        {
            self.composer.clear();
            self.answer_pending_question(conv_id, body_text);
            return;
        }

        let prompt = append_unsent_changes_to_prompt(&body_text, &unsent_changes);
        if !unsent_changes.is_empty() {
            for cell in self.live_card_states.borrow().values() {
                cell.borrow_mut().clear_unsent();
            }
            self.ui.borrow_mut().clear_all_unsent_card_changes();
        }

        let selected_profile = self.ui.borrow().selected_profile.clone();
        let profile = slash_profile.or_else(|| normalize_ask_profile(Some(&selected_profile)));

        let active_conv = self.resolve_active_conversation_id();

        self.composer.clear();

        if let Some(conv_id) = active_conv.filter(|_| goes == Goes::Queue) {
            self.queue_followup_prompt(conv_id, prompt, profile);
            return;
        }
        if let Some(conv_id) = active_conv.filter(|_| goes == Goes::Nudge) {
            self.nudge(conv_id, prompt, profile);
            return;
        }
        self.start_live_stream(
            prompt,
            LiveStreamOptions {
                profile,
                ..LiveStreamOptions::default()
            },
        );
    }

    /// Interrupts the running answer, which goes on with this.
    fn nudge(self: &Rc<Self>, conv_id: u64, prompt: String, profile: Option<String>) {
        self.start_live_stream(
            prompt,
            LiveStreamOptions {
                profile,
                explicit_reply_to: Some(conv_id),
                interrupt: true,
                ..LiveStreamOptions::default()
            },
        );
    }

    /// What the open conversation asks, if it does.
    fn open_question(&self) -> Option<PendingQuestion> {
        let live = self.live_turn.borrow();
        if let Some(live) = live.as_ref() {
            return live.pending_question.clone();
        }
        let ui = self.ui.borrow();
        let last = ui.thread.turns.last()?;
        (last.status == "needs_attention")
            .then(|| last.pending_question.clone())
            .flatten()
    }

    /// The open conversation, if it asks something.
    fn asking_conversation(&self) -> Option<u64> {
        self.open_question()?;
        let live = self.live_turn.borrow();
        let live = live
            .as_ref()
            .and_then(|lt| lt.conversation_id.or(lt.turn_id));
        live.or_else(|| {
            let ui = self.ui.borrow();
            let last = ui.thread.turns.last()?;
            last.conversation_id.or(last.turn_id)
        })
    }

    /// Presses yes or no. Says whether there was such a button.
    fn answer_yes_no(self: &Rc<Self>, yes: bool) -> bool {
        let words = &copy::shared().turn;
        let asks = self
            .open_question()
            .is_some_and(|asked| asked.kind == QuestionKind::YesNo);
        let Some(conv_id) = self.asking_conversation().filter(|_| asks) else {
            return false;
        };
        let answer = if yes { &words.yes } else { &words.no };
        self.answer_pending_question(conv_id, answer.clone());
        true
    }

    fn resolve_active_conversation_id(&self) -> Option<u64> {
        self.state
            .active_conversation_id
            .get()
            .or_else(|| {
                self.live_turn
                    .borrow()
                    .as_ref()
                    .and_then(|lt| lt.conversation_id.or(lt.turn_id))
            })
            .or_else(|| {
                self.ui
                    .borrow()
                    .thread
                    .turns
                    .first()
                    .and_then(|t| t.conversation_id.or(t.turn_id))
            })
            .or_else(|| self.state.latest_turn_id.get())
    }

    fn queue_followup_prompt(
        self: &Rc<Self>,
        conv_id: u64,
        prompt: String,
        profile: Option<String>,
    ) {
        let words = &copy::shared().composer;
        let Some(transport) = self.state.effective_transport() else {
            self.composer.give_back(&prompt);
            self.toasts.show(&words.not_queued, ToastKind::Error);
            return;
        };
        let key = self.waiting.add(conv_id, prompt.clone(), profile.clone());
        self.render_current_view();
        self.scroll_to_bottom_if_following();

        let project = self.ui.borrow().thread.project_slug.clone();
        let c = Rc::clone(self);
        stream::send_queue_prompt_with_transport(
            transport,
            prompt.clone(),
            conv_id,
            profile,
            project,
            false,
            move |res| match res {
                Ok(turn) => {
                    c.waiting.taken(key, turn);
                    if c.state.active_stream_seq.get() == 0 {
                        c.start_attach_stream(conv_id);
                    }
                    c.render_current_view();
                    c.refresh_feed();
                }
                Err(err) => {
                    tracing::warn!("a follow-up was not queued: {err:#}");
                    c.waiting.drop_it(key);
                    c.composer.give_back(&prompt);
                    c.toasts.show(&words.not_queued, ToastKind::Error);
                    c.render_current_view();
                }
            },
        );
    }

    /// Takes the message back that waits to be this turn. With `nudge` it is asked
    /// at once instead, which interrupts the running answer.
    fn take_back(self: &Rc<Self>, turn: u64, nudge: bool) {
        let words = &copy::shared().composer;
        let failed = if nudge {
            &words.not_nudged
        } else {
            &words.not_removed
        };
        let own = self.waiting.of_turn(turn);
        // Sent from another device, or before this window was opened
        let told = self.live_turn.borrow().as_ref().and_then(|lt| {
            let mut told = lt.queued_messages.iter();
            let message = told.find(|message| message.turn_id == Some(turn))?;
            Some((lt.conversation_id?, message.text.clone(), None))
        });
        let message = own
            .map(|own| (own.conversation, own.text, own.profile))
            .or(told);
        let (Some((conv_id, text, profile)), Some(transport)) =
            (message, self.state.effective_transport())
        else {
            self.toasts.show(failed, ToastKind::Error);
            return;
        };
        self.waiting.take_back(turn);
        self.render_current_view();
        let c = Rc::clone(self);
        // The number of its own turn: that of the conversation would stop the answer
        stream::send_cancel_thread_with_transport(transport, turn, move |res| match res {
            Ok(Some(_)) => {
                if nudge {
                    c.nudge_with_taken_back(conv_id, text, profile);
                }
                c.refresh_feed();
            }
            // Its turn had begun meanwhile
            Ok(None) => c.refresh_feed(),
            Err(err) => {
                tracing::warn!("a follow-up was not taken back: {err:#}");
                c.waiting.put_back(turn);
                c.toasts.show(failed, ToastKind::Error);
                c.render_current_view();
            }
        });
    }

    /// Much can have happened until the daemon gave the message back: a question
    /// may be open, or another conversation.
    fn nudge_with_taken_back(self: &Rc<Self>, conv_id: u64, text: String, profile: Option<String>) {
        let on_screen = self.ui.borrow().view_mode == ViewMode::Thread
            && self.resolve_active_conversation_id() == Some(conv_id);
        let asked = if on_screen {
            self.open_question().is_some()
        } else {
            let ui = self.ui.borrow();
            let mut active = ui.feed.iter().flat_map(|feed| &feed.active_threads);
            active.any(|t| t.conversation_id == conv_id && t.status == "needs_attention")
        };
        let phase = Phase {
            working: true,
            asked,
        };
        let words = &copy::shared().composer;
        if goes(phase, true) != Goes::Nudge {
            self.composer.give_back(&text);
            self.toasts.show(&words.not_nudged, ToastKind::Error);
            return;
        }
        if on_screen {
            self.nudge(conv_id, text, profile);
            return;
        }
        let Some(transport) = self.state.effective_transport() else {
            self.composer.give_back(&text);
            self.toasts.show(&words.not_nudged, ToastKind::Error);
            return;
        };
        let c = Rc::clone(self);
        let prompt = text.clone();
        stream::send_queue_prompt_with_transport(
            transport,
            prompt,
            conv_id,
            profile,
            None,
            true,
            move |res| {
                if let Err(err) = res {
                    tracing::warn!("a follow-up did not interrupt: {err:#}");
                    c.composer.give_back(&text);
                    let words = &copy::shared().composer;
                    c.toasts.show(&words.not_nudged, ToastKind::Error);
                }
                c.refresh_feed();
            },
        );
    }

    fn stop(self: &Rc<Self>) {
        let words = &copy::shared().composer;
        let (Some(conv_id), Some(transport)) = (
            self.resolve_active_conversation_id(),
            self.state.effective_transport(),
        ) else {
            self.toasts.show(&words.not_stopped, ToastKind::Error);
            return;
        };
        let c = Rc::clone(self);
        stream::send_cancel_thread_with_transport(transport, conv_id, move |res| {
            if let Err(err) = res {
                tracing::warn!("the answer was not stopped: {err:#}");
                c.toasts.show(&words.not_stopped, ToastKind::Error);
            }
            c.refresh_feed();
        });
    }

    /// When a running turn began. The stream does not tell it, the list does.
    fn work_began(&self, turn_id: u64) -> Option<i64> {
        let live = self.live_turn.borrow();
        let known = live.as_ref().filter(|lt| lt.turn_id == Some(turn_id));
        known.and_then(|lt| lt.started_ms).or_else(|| {
            let ui = self.ui.borrow();
            let feed = ui.feed.as_ref()?;
            let thread = feed.active_threads.iter().find(|t| t.turn_id == turn_id)?;
            let secs = i64::try_from(thread.elapsed_secs).ok()?;
            Some(store::unix_timestamp_ms() - secs * 1000)
        })
    }

    fn answer_pending_question(self: &Rc<Self>, conv_id: u64, answer: String) {
        let Some(transport) = self.state.effective_transport() else {
            self.toasts
                .show(&copy::shared().composer.answer_not_sent, ToastKind::Error);
            return;
        };
        let here = self.asking_conversation() == Some(conv_id);
        let asked = self.open_question().filter(|_| here);
        if let Some(lt) = self.live_turn.borrow_mut().as_mut().filter(|_| here) {
            lt.pending_question = None;
            lt.status = "running".to_string();
        }
        self.render_current_view();

        let c = Rc::clone(self);
        stream::send_answer_question_with_transport(
            transport,
            conv_id,
            answer.clone(),
            move |res| match res {
                Ok(()) => {
                    if c.state.active_stream_seq.get() == 0 {
                        c.start_attach_stream(conv_id);
                    }
                    c.refresh_feed();
                }
                Err(err) => {
                    tracing::warn!("an answer was not sent: {err:#}");
                    if let Some(lt) = c.live_turn.borrow_mut().as_mut()
                        && asked.is_some()
                        && lt.conversation_id == Some(conv_id)
                    {
                        lt.pending_question = asked;
                        lt.status = "needs_attention".to_string();
                    }
                    let words = copy::shared();
                    if here && answer != words.turn.yes && answer != words.turn.no {
                        c.composer.give_back(&answer);
                    }
                    c.toasts
                        .show(&words.composer.answer_not_sent, ToastKind::Error);
                    c.render_current_view();
                }
            },
        );
    }

    /// The running answer ends here and stays as far as it came. Returns what
    /// waits behind it, which still gets its turn after the one that interrupts.
    fn end_interrupted(&self) -> Vec<InboxMessage> {
        let Some(live) = self.live_turn.borrow_mut().take() else {
            return Vec::new();
        };
        let mut thread = self.state.active_thread.borrow_mut();
        let known = thread.turns.iter().position(|t| t.turn_id == live.turn_id);
        let drop_cap = self.ui.borrow().drop_cap_enabled;
        let mut turn = live_turn_to_viewer_turn(&live, known.map(|at| &thread.turns[at]), drop_cap);
        turn.status = "cancelled".to_string();
        turn.pending_question = None;
        match known {
            Some(at) => thread.turns[at] = turn,
            None => thread.turns.push(turn),
        }
        self.ui.borrow_mut().thread = thread.clone();
        live.queued_messages
    }

    /// Goes on with the open conversation. Without one there is nothing to go on
    /// with: a new conversation starts in the overlays of the desktop.
    fn start_live_stream(self: &Rc<Self>, prompt: String, opts: LiveStreamOptions) {
        let Some(reply_to) = opts
            .explicit_reply_to
            .or_else(|| self.state.latest_turn_id.get())
        else {
            tracing::debug!("no conversation is open to go on with");
            return;
        };
        let project = self.ui.borrow().thread.project_slug.clone();
        let (prompt_for_ui, hide_prompt) =
            resolve_live_prompt_visibility(&prompt, opts.hide_prompt);
        let Some(transport) = self.state.effective_transport() else {
            self.composer.give_back(&prompt);
            self.toasts
                .show(&copy::shared().composer.not_sent, ToastKind::Error);
            return;
        };

        detach_active_stream(&self.state);
        let queued_messages = if opts.interrupt {
            self.end_interrupted()
        } else {
            Vec::new()
        };
        let created_at = store::format_local_timestamp(store::unix_timestamp_ms());

        *self.live_turn.borrow_mut() = Some(LiveTurnView {
            turn_id: None,
            conversation_id: self.state.active_conversation_id.get(),
            prompt: prompt_for_ui.clone(),
            hide_prompt,
            profile: opts
                .profile
                .clone()
                .unwrap_or_else(|| "default".to_string()),
            project_slug: project.clone(),
            status: "running".to_string(),
            progress: Some(copy::shared().turn.thinking.clone()),
            markdown: String::new(),
            widgets: Vec::new(),
            status_notes: Vec::new(),
            pending_question: None,
            queued_messages,
            created_at,
            started_ms: Some(store::unix_timestamp_ms()),
        });
        {
            let mut ui = self.ui.borrow_mut();
            ui.view_mode = ViewMode::Thread;
            ui.is_streaming = true;
            ui.streaming_follow = true;
        }
        self.render_current_view();
        self.scroll_to_bottom_if_following();

        let ctx = Rc::new(RefCell::new(StreamTurnContext {
            prompt_for_ui,
            hide_prompt,
            start_profile: opts.profile.clone(),
            requested_project: project.clone(),
            status_notes: Vec::new(),
        }));

        let c = Rc::clone(self);
        let seq_cell = Rc::new(Cell::new(0u64));
        let seq_for_cb = Rc::clone(&seq_cell);
        let seq = register_stream_handler(move |ev| {
            c.handle_stream_event(seq_for_cb.get(), ev, &ctx);
        });
        seq_cell.set(seq);
        self.state.active_stream_seq.set(seq);

        let socket_path = self.state.socket.clone().unwrap_or_default();
        let abort_handle = spawn_ask_stream(
            AskStreamParams {
                socket: socket_path,
                transport: Some(transport),
                state_dir: self.state.local_store_dir().map(Path::to_path_buf),
                prompt,
                profile: opts.profile,
                reply_to: Some(reply_to),
                interrupt: opts.interrupt,
                new_conversation: false,
                project,
            },
            move |ev| deliver_stream_event(seq, ev),
        );
        *self.state.active_stream_abort.borrow_mut() = abort_handle;
    }

    fn start_attach_stream(self: &Rc<Self>, conversation_id: u64) {
        if self.state.cli.snapshot.is_some() {
            return;
        }
        let Some(transport) = self.state.effective_transport() else {
            return;
        };
        detach_active_stream(&self.state);

        let (prompt_for_ui, hide_prompt, start_profile, requested_project, status_notes) = {
            let th = self.state.active_thread.borrow();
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
            status_notes,
        }));

        let c = Rc::clone(self);
        let seq_cell = Rc::new(Cell::new(0u64));
        let seq_for_cb = Rc::clone(&seq_cell);
        let seq = register_stream_handler(move |ev| {
            let ended = matches!(ev, StreamUiEvent::Done { .. } | StreamUiEvent::Error { .. });
            c.handle_stream_event(seq_for_cb.get(), ev, &ctx);
            if ended {
                c.show_cards_as_stored();
            }
        });
        seq_cell.set(seq);
        self.state.active_stream_seq.set(seq);
        self.state.active_conversation_id.set(Some(conversation_id));
        sync_instance_target(&self.state);

        let socket_path = self.state.socket.clone().unwrap_or_default();
        let abort_handle = spawn_attach_stream(
            AttachStreamParams {
                socket: socket_path,
                transport: Some(transport),
                state_dir: self.state.local_store_dir().map(Path::to_path_buf),
                conversation_id,
            },
            move |ev| deliver_stream_event(seq, ev),
        );
        *self.state.active_stream_abort.borrow_mut() = abort_handle;
    }

    fn follow_card_turn(self: &Rc<Self>, turn: StartedTurn) {
        detach_active_stream(&self.state);
        let ctx = Rc::new(RefCell::new(StreamTurnContext {
            prompt_for_ui: String::new(),
            hide_prompt: true,
            start_profile: None,
            requested_project: None,
            status_notes: Vec::new(),
        }));
        let c = Rc::clone(self);
        let ctx_clone = Rc::clone(&ctx);
        let seq_cell = Rc::new(Cell::new(0u64));
        let seq_for_cb = Rc::clone(&seq_cell);
        let seq = register_stream_handler(move |ev| {
            c.handle_stream_event(seq_for_cb.get(), ev, &ctx_clone);
        });
        seq_cell.set(seq);
        self.state.active_stream_seq.set(seq);
        self.handle_stream_event(seq, StreamUiEvent::Started { id: turn.id }, &ctx);
        let state_dir = self.state.local_store_dir().map(Path::to_path_buf);
        *self.state.active_stream_abort.borrow_mut() =
            stream::follow_started_turn(turn, state_dir, move |ev| deliver_stream_event(seq, ev));
    }

    fn handle_stream_event(
        self: &Rc<Self>,
        seq: u64,
        ev: StreamUiEvent,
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
                progress,
                status_notes,
                widgets,
                pending_question,
                queued_messages,
                ..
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
                self.state.active_conversation_id.set(Some(conversation_id));
                self.state.latest_turn_id.set(Some(turn_id));
                sync_instance_target(&self.state);
                self.waiting
                    .began(conversation_id, turn_id, &queued_messages);
                let started_ms = self.work_began(turn_id);
                *self.live_turn.borrow_mut() = Some(LiveTurnView {
                    turn_id: Some(turn_id),
                    conversation_id: Some(conversation_id),
                    prompt: prompt_for_ui,
                    hide_prompt,
                    profile: profile.unwrap_or_else(|| "default".to_string()),
                    project_slug,
                    status: thread_run_state_as_str(status).to_string(),
                    progress,
                    markdown,
                    widgets,
                    status_notes,
                    pending_question,
                    queued_messages,
                    created_at: store::format_local_timestamp(store::unix_timestamp_ms()),
                    started_ms,
                });
                self.ui.borrow_mut().is_streaming = true;
                self.render_current_view();
                self.scroll_to_bottom_if_following();
            }
            StreamUiEvent::Started { id } => {
                self.state.latest_turn_id.set(Some(id));
                let c = ctx.borrow();
                let mut lt_guard = self.live_turn.borrow_mut();
                if let Some(ref mut lt) = *lt_guard {
                    lt.turn_id = Some(id);
                } else {
                    *lt_guard = Some(LiveTurnView {
                        turn_id: Some(id),
                        conversation_id: self.state.active_conversation_id.get(),
                        prompt: c.prompt_for_ui.clone(),
                        hide_prompt: c.hide_prompt,
                        profile: c
                            .start_profile
                            .clone()
                            .unwrap_or_else(|| "default".to_string()),
                        project_slug: c.requested_project.clone(),
                        status: "running".to_string(),
                        progress: Some(copy::shared().turn.thinking.clone()),
                        created_at: store::format_local_timestamp(store::unix_timestamp_ms()),
                        started_ms: Some(store::unix_timestamp_ms()),
                        ..LiveTurnView::default()
                    });
                }
                drop(lt_guard);
                drop(c);
                self.ui.borrow_mut().is_streaming = true;
                self.render_current_view();
            }
            StreamUiEvent::Progress { id, status, .. } => {
                if let Some(ref mut lt) = *self.live_turn.borrow_mut() {
                    if lt.turn_id.is_none() {
                        lt.turn_id = Some(id);
                    }
                    lt.progress = Some(status);
                }
                self.render_current_view();
            }
            StreamUiEvent::StatusNote { id, note } => {
                {
                    let mut c = ctx.borrow_mut();
                    let dup = c.status_notes.last().is_some_and(|prev| {
                        prev.at_ms == note.at_ms && prev.kind == note.kind && prev.text == note.text
                    });
                    if !dup {
                        c.status_notes.push(note.clone());
                    }
                }
                if let Some(ref mut lt) = *self.live_turn.borrow_mut() {
                    if lt.turn_id.is_none() {
                        lt.turn_id = Some(id);
                    }
                    let dup = lt.status_notes.last().is_some_and(|prev| {
                        prev.at_ms == note.at_ms && prev.kind == note.kind && prev.text == note.text
                    });
                    if !dup {
                        lt.status_notes.push(note);
                    }
                }
                self.render_current_view();
                self.scroll_to_bottom_if_following();
            }
            StreamUiEvent::Question {
                id,
                conversation_id,
                question,
            } => {
                self.state.active_conversation_id.set(Some(conversation_id));
                sync_instance_target(&self.state);
                if let Some(ref mut lt) = *self.live_turn.borrow_mut() {
                    lt.turn_id = Some(id);
                    lt.conversation_id = Some(conversation_id);
                    lt.status = "needs_attention".to_string();
                    lt.pending_question = Some(question);
                }
                self.render_current_view();
                self.scroll_to_bottom_if_following();
            }
            StreamUiEvent::QuestionCleared { .. } => {
                if let Some(ref mut lt) = *self.live_turn.borrow_mut() {
                    lt.pending_question = None;
                    lt.status = "running".to_string();
                }
                self.render_current_view();
            }
            StreamUiEvent::InboxQueued { message, .. } => {
                if let Some(ref mut lt) = *self.live_turn.borrow_mut() {
                    lt.queued_messages.push(message);
                }
                self.render_current_view();
            }
            StreamUiEvent::Chunk { id, delta, .. } => {
                if let Some(ref mut lt) = *self.live_turn.borrow_mut() {
                    if lt.turn_id.is_none() {
                        lt.turn_id = Some(id);
                    }
                    lt.markdown.push_str(&delta);
                }
                self.render_current_view();
                self.scroll_to_bottom_if_following();
            }
            StreamUiEvent::Widget { id, widgets, .. } => {
                if let Some(ref mut lt) = *self.live_turn.borrow_mut() {
                    if lt.turn_id.is_none() {
                        lt.turn_id = Some(id);
                    }
                    lt.widgets = widgets;
                }
                self.render_current_view();
                self.scroll_to_bottom_if_following();
            }
            StreamUiEvent::CardAction(result) => {
                self.apply_card_action_result(&result);
            }
            StreamUiEvent::Reset { id } => {
                if let Some(ref mut lt) = *self.live_turn.borrow_mut() {
                    lt.turn_id = Some(id);
                    lt.markdown.clear();
                    lt.widgets.clear();
                }
                self.render_current_view();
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
                ..
            } => {
                clear_stream_slot_if_current(&self.state, seq);
                self.state.active_conversation_id.set(None);
                self.state.latest_turn_id.set(Some(id));
                self.state.hidden_turn_cache.borrow_mut().insert(id, false);
                let live = self.live_turn.borrow_mut().take();
                let told = live.map(|lt| lt.queued_messages).unwrap_or_default();

                let c = ctx.borrow();
                let resolved_project = project_slug.or_else(|| c.requested_project.clone());
                let final_notes = if status_notes.is_empty() {
                    c.status_notes.clone()
                } else {
                    status_notes
                };
                let created_at = store::format_local_timestamp(store::unix_timestamp_ms());
                let is_morning_brief = is_live_morning_brief(
                    Some(&self.state.active_thread.borrow()),
                    id,
                    conversation_id,
                    &c.prompt_for_ui,
                    &markdown,
                );
                let (viewer_turn, _) = build_live_completed_turn(&LiveCompletedTurnInput {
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
                    drop_cap: self.ui.borrow().drop_cap_enabled,
                    is_morning_brief,
                    activated_day_plan_dates: &activated_day_plan_dates,
                });

                {
                    let mut th = self.state.active_thread.borrow_mut();
                    th.active_conversation_id = None;
                    if let Some(ref slug) = resolved_project {
                        th.project_slug = Some(slug.clone());
                        for existing in &mut th.turns {
                            existing.project_slug = Some(slug.clone());
                        }
                    }
                    if let Some(pos) = th.turns.iter().position(|t| t.turn_id == Some(id)) {
                        th.turns[pos] = viewer_turn.clone();
                    } else {
                        th.turns.push(viewer_turn.clone());
                    }
                }
                {
                    let mut ui = self.ui.borrow_mut();
                    ui.is_streaming = false;
                    ui.thread = self.state.active_thread.borrow().clone();
                }
                {
                    let mut last = self.state.last_view_state.borrow_mut();
                    last.view_mode = "thread".to_string();
                    last.turn_id = Some(id);
                    last.file = None;
                }
                persist_view_state_async(&self.state);
                // What was queued is asked next
                if !self.waiting.lines(conversation_id, &told).is_empty() {
                    self.start_attach_stream(conversation_id);
                }
                self.render_current_view();
                self.scroll_to_bottom_if_following();
                self.mark_seen();
                self.refresh_feed();
            }
            StreamUiEvent::Error { message, .. } => {
                clear_stream_slot_if_current(&self.state, seq);
                let conversation = self.state.active_conversation_id.take();
                self.state.active_thread.borrow_mut().active_conversation_id = None;
                let live = self.live_turn.borrow_mut().take();
                self.ui.borrow_mut().is_streaming = false;
                let turn = live.as_ref().and_then(|lt| lt.turn_id);
                // What is stored says how it ended, in its place, and what goes on
                if let Some(turn) = turn {
                    self.open_turn_at_scroll(turn, self.main_scroll.vadjustment().value());
                } else {
                    self.toasts.show(&message, ToastKind::Error);
                    if let Some(live) = live.filter(|lt| !lt.hide_prompt) {
                        self.composer.give_back(&live.prompt);
                    }
                    // What it was to interrupt may still run
                    if let Some(next) = conversation {
                        self.start_attach_stream(next);
                    }
                    self.render_current_view();
                }
                self.refresh_feed();
            }
            StreamUiEvent::AttachUnavailable {
                conversation_id, ..
            } => {
                clear_stream_slot_if_current(&self.state, seq);
                *self.live_turn.borrow_mut() = None;
                self.ui.borrow_mut().is_streaming = false;
                self.state.active_conversation_id.set(None);
                self.waiting.ended(conversation_id);
                let target_tid = self.state.latest_turn_id.get().unwrap_or(conversation_id);
                let scroll_y = self.main_scroll.vadjustment().value();
                let failed_before = self.state.attach_failed_at.replace(Some(Instant::now()));
                if failed_before.is_none_or(|at| at.elapsed() > ATTACH_PAUSE * 2) {
                    // Mostly it has just ended, and is stored
                    self.open_turn_at_scroll(target_tid, scroll_y);
                    return;
                }
                // Stored as running and not to be followed: the daemon is away.
                // Without the pause the two would follow each other at once.
                let load_gen = self.state.thread_load_gen.get();
                let c = Rc::clone(self);
                glib::timeout_add_local_once(ATTACH_PAUSE, move || {
                    if c.state.thread_load_gen.get() == load_gen
                        && c.state.active_stream_seq.get() == 0
                    {
                        c.open_turn_at_scroll(target_tid, scroll_y);
                    }
                });
            }
        }
    }

    fn handle_card_host_action(
        self: &Rc<Self>,
        turn_id: u64,
        widget_id: String,
        rev: String,
        control: String,
        _sends: bool,
        values: Values,
    ) {
        let Some(transport) = self.state.effective_transport() else {
            let app = &copy::shared().brand.app;
            self.toasts
                .show(&format!("{app} is not running."), ToastKind::Error);
            return;
        };
        let key = (turn_id.to_string(), widget_id.clone());
        if let Some(st) = self.live_card_states.borrow().get(&key) {
            st.borrow_mut().pending = true;
        }
        self.render_current_view();

        let action_id = generate_random_hex_token(8);
        let press = CardPress {
            turn_id,
            widget_id,
            rev,
            control,
            values,
            action_id,
        };
        let c = Rc::clone(self);
        stream::send_card_action(transport, press, move |reply| {
            if let Some(st) = c.live_card_states.borrow().get(&key) {
                st.borrow_mut().pending = false;
            }
            match reply {
                CardActionReply::Ended(result) => {
                    if let Some(st) = c.live_card_states.borrow().get(&key)
                        && !result.message.trim().is_empty()
                    {
                        let is_err = !matches!(
                            result.outcome,
                            hey_computer::protocol::WidgetActionOutcome::Done
                        );
                        st.borrow_mut().note = Some((result.message.clone(), is_err));
                    }
                    c.apply_card_action_result(&result);
                }
                CardActionReply::Started(started_turn) => {
                    let following = c.state.active_stream_seq.get();
                    let can_follow =
                        may_follow_card_turn(following, &c.state.active_thread.borrow(), turn_id);
                    if can_follow {
                        c.follow_card_turn(started_turn);
                    } else {
                        c.render_current_view();
                    }
                }
            }
        });
    }

    fn apply_card_action_result(self: &Rc<Self>, result: &CardActionResult) {
        if !result.widgets.is_empty() {
            put_in_place(&mut self.state.active_thread.borrow_mut(), &result.widgets);
            self.ui.borrow_mut().thread = self.state.active_thread.borrow().clone();
        }
        if !result.message.trim().is_empty() {
            let kind = match result.outcome {
                hey_computer::protocol::WidgetActionOutcome::Done => ToastKind::Ok,
                _ => ToastKind::Warn,
            };
            self.toasts.show(&result.message, kind);
        }
        self.render_current_view();
    }

    fn show_cards_as_stored(self: &Rc<Self>) {
        let Some(turn_id) = self.state.latest_turn_id.get() else {
            return;
        };
        let local_dir = self.state.local_store_dir().map(Path::to_path_buf);
        let transport = self.state.effective_transport();
        let drop_cap = self.ui.borrow().drop_cap_enabled;
        let c = Rc::clone(self);
        glib::spawn_future_local(async move {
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
            if let Ok(Ok(Some((stored, _)))) = read {
                let changed = changed_cards(&c.state.active_thread.borrow(), &stored);
                if !changed.is_empty() {
                    put_in_place(&mut c.state.active_thread.borrow_mut(), &changed);
                    c.ui.borrow_mut().thread = c.state.active_thread.borrow().clone();
                    c.render_current_view();
                }
            }
        });
    }

    /* ----- Async Card Picture Loaders ----- */

    fn load_stored_card_picture(
        &self,
        turn_id: u64,
        widget_id: String,
        rev: String,
        on_loaded: Box<dyn FnOnce(Option<gdk::Texture>)>,
    ) {
        let transport = self.state.effective_transport();
        let pictures = Arc::clone(&self.card_pictures);
        let wanted = CardPictureRequest {
            turn_id,
            widget_id,
            rev,
            etag: None,
        };
        glib::spawn_future_local(async move {
            let bytes_opt = match (stream::viewer_runtime(), transport) {
                (Ok(rt), Some(t)) => rt
                    .spawn(async move { pictures.get(&t, wanted).await })
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .map(|(_, bytes)| bytes),
                _ => None,
            };
            let tex = bytes_opt
                .and_then(|bytes| gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok());
            on_loaded(tex);
        });
    }

    fn load_remote_card_picture(
        &self,
        url: String,
        on_loaded: Box<dyn FnOnce(Option<gdk::Texture>)>,
    ) {
        if self.state.cli.snapshot.is_some()
            || !(url.starts_with("https://") || url.starts_with("http://"))
        {
            on_loaded(None);
            return;
        }
        glib::spawn_future_local(async move {
            let bytes_opt = match stream::viewer_runtime() {
                Ok(rt) => rt
                    .spawn(async move {
                        let client = reqwest::Client::builder()
                            .timeout(Duration::from_secs(15))
                            .build()
                            .ok()?;
                        let resp = client.get(&url).send().await.ok()?;
                        if !resp.status().is_success() {
                            return None;
                        }
                        if resp
                            .content_length()
                            .is_some_and(|len| len as usize > MAX_REMOTE_CARD_PICTURE_BYTES)
                        {
                            return None;
                        }
                        let body = resp.bytes().await.ok()?;
                        (body.len() <= MAX_REMOTE_CARD_PICTURE_BYTES).then(|| body.to_vec())
                    })
                    .await
                    .ok()
                    .flatten(),
                Err(_) => None,
            };
            let tex = bytes_opt
                .and_then(|bytes| gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok());
            on_loaded(tex);
        });
    }

    /* ----- Loading a conversation ----- */

    fn open_turn(self: &Rc<Self>, turn_id: u64) {
        self.open_turn_at_scroll(turn_id, 0.0);
    }

    fn open_turn_at_scroll(self: &Rc<Self>, turn_id: u64, scroll_y: f64) {
        self.stop_tts();
        detach_active_stream(&self.state);
        *self.live_turn.borrow_mut() = None;
        let local_dir = self.state.local_store_dir().map(Path::to_path_buf);
        let transport = self.state.effective_transport();
        if local_dir.is_none() && transport.is_none() {
            return;
        }
        let load_gen = self.state.thread_load_gen.get().wrapping_add(1);
        self.state.thread_load_gen.set(load_gen);
        let drop_cap = self.ui.borrow().drop_cap_enabled;
        let c = Rc::clone(self);

        glib::spawn_future_local(async move {
            let outcome = gio::spawn_blocking(move || {
                loader::load_thread_for_turn_with_transport(
                    local_dir.as_deref(),
                    transport.as_ref(),
                    turn_id,
                    drop_cap,
                )
            })
            .await;

            if c.state.thread_load_gen.get() != load_gen {
                return;
            }

            match outcome {
                Ok(Ok(Some((thread, latest_id)))) => {
                    seed_hidden_cache_from_thread(&c.state, &thread);
                    let active_conv_id = thread.active_conversation_id;
                    c.state.latest_turn_id.set(Some(latest_id));
                    c.state.active_conversation_id.set(active_conv_id);
                    *c.state.active_thread.borrow_mut() = thread.clone();
                    c.live_card_states.borrow_mut().clear();

                    {
                        let mut ui = c.ui.borrow_mut();
                        ui.view_mode = ViewMode::Thread;
                        ui.thread = thread;
                        ui.is_streaming = active_conv_id.is_some();
                        ui.card_states.clear();
                        ui.active_card_day_key = None;
                    }
                    {
                        let mut last = c.state.last_view_state.borrow_mut();
                        last.view_mode = "thread".to_string();
                        last.turn_id = Some(latest_id);
                        last.file = None;
                        last.scroll_y = scroll_y;
                    }
                    persist_view_state_async(&c.state);
                    c.render_current_view();
                    c.show_page(ViewMode::Thread);
                    c.mark_seen();
                    if scroll_y > 0.0 {
                        let c2 = Rc::clone(&c);
                        glib::idle_add_local_once(move || c2.scroll_to_immediate(scroll_y));
                    } else {
                        c.scroll_to_immediate(0.0);
                    }
                    if let Some(conv_id) = active_conv_id {
                        c.start_attach_stream(conv_id);
                    }
                }
                Ok(Ok(None)) => {
                    c.toasts
                        .show(&copy::shared().action.not_opened, ToastKind::Warn);
                }
                Ok(Err(err)) => {
                    c.toasts.show(
                        &format!("Failed loading turn #{turn_id}: {err:#}"),
                        ToastKind::Error,
                    );
                }
                Err(_) => {}
            }
        });
    }

    /* ----- Single-Instance Focus Requests ----- */

    fn handle_focus_request(self: &Rc<Self>, req: FocusRequest) {
        if let ViewerTarget::Thread { conversation_id } = req.target
            && self.state.active_stream_abort.borrow().is_none()
        {
            let target_tid = req.turn_id.unwrap_or(conversation_id);
            if self.state.latest_turn_id.get() != Some(target_tid) {
                self.open_turn(target_tid);
            }
        }
        if req.open_history || req.recall_query.is_some() {
            self.show_history(req.recall_query.as_deref());
        }
        if let Some(ref fq) = req.initial_find
            && !fq.is_empty()
        {
            self.open_find(Some(fq));
        }
        if req.focus_composer {
            self.composer.focus_end();
        }
        self.window.present();
    }

    /* ----- Native GTK4 Snapshot (`--snapshot <OUT.png>`) ----- */

    fn capture_native_snapshot_and_quit(&self, out_path: &Path) {
        let rw = self.root_overlay.width();
        let rh = self.root_overlay.height();
        let w = if rw > 0 {
            rw
        } else {
            self.state.cli.width.max(1)
        } as f64;
        let h = if rh > 0 {
            rh
        } else {
            self.state.cli.height.max(1)
        } as f64;
        let paintable = gtk4::WidgetPaintable::new(Some(&self.root_overlay));
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, w, h);
        let Some(node) = snapshot.to_node() else {
            eprintln!("hey-computer-viewer: native snapshot produced empty render node");
            std::process::exit(1);
        };
        let Some(renderer) = self.window.renderer() else {
            eprintln!("hey-computer-viewer: window has no GSK renderer for snapshot");
            std::process::exit(1);
        };
        let rect = graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
        let texture = renderer.render_texture(&node, Some(&rect));
        save_texture_and_quit(&texture, out_path, &self.app);
    }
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

fn format_id_ref(cid: Option<u64>, tid: Option<u64>) -> String {
    match (cid, tid) {
        (Some(c), Some(t)) if c > 0 && t > 0 && c != t => format!("#{c}/#{t}"),
        (Some(c), _) if c > 0 => format!("#{c}"),
        (_, Some(t)) if t > 0 => format!("#{t}"),
        _ => String::new(),
    }
}

/* --------------------------------------------------------------------------
Live Theme & Wallpaper Palette Watcher (GIO FileMonitor -> GTK4 CssProvider)
-------------------------------------------------------------------------- */

fn setup_live_theme_watcher(ctrl: &Rc<ViewerController>) {
    let force_theme = ctrl.state.cli.force_theme;
    let last_dark = Rc::new(Cell::new(detect_system_dark()));
    let debounce_pending = Rc::new(Cell::new(false));

    let sync_theme_and_palette: Rc<dyn Fn()> = {
        let ctrl_weak = Rc::downgrade(ctrl);
        let last_dark = Rc::clone(&last_dark);
        Rc::new(move || {
            let Some(c) = ctrl_weak.upgrade() else {
                return;
            };
            let mut changed = false;
            let now_dark = detect_system_dark();
            if now_dark != last_dark.get() {
                last_dark.set(now_dark);
                let resolved = resolve_is_dark(force_theme, now_dark);
                if c.ui.borrow().dark_mode != resolved {
                    c.ui.borrow_mut().dark_mode = resolved;
                    changed = true;
                }
            }
            if let Some(pal) = load_wallpaper_palette()
                && c.current_palette.borrow().as_ref() != Some(&pal)
            {
                *c.current_palette.borrow_mut() = Some(pal);
                changed = true;
            }
            let desktop = DesktopTheme::load();
            if desktop.is_some() && *c.desktop_theme.borrow() != desktop {
                *c.desktop_theme.borrow_mut() = desktop;
                changed = true;
            }
            if changed {
                c.apply_theme_css();
                c.render_current_view();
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
            ctrl.state.theme_monitors.borrow_mut().push(monitor);
        } else {
            let state_weak = Rc::downgrade(&ctrl.state);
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
                    matches!(name.as_str(), "theme.json" | "palette.json" | "mode")
                        || name.starts_with('.')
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
fn update_active_widget_data(
    state: &AppState,
    widget_kind: &str,
    target_id: Option<&str>,
    new_data: &serde_json::Value,
) -> Result<()> {
    let target_id = target_id.map(str::trim).filter(|s| !s.is_empty());
    let updated_turn = {
        let mut thread = state.active_thread.borrow_mut();
        thread.turns.iter_mut().rev().find_map(|turn| {
            let w = turn.widgets.iter_mut().rev().find(|w| {
                w.kind == widget_kind && (target_id.is_none() || target_id == Some(w.id.as_str()))
            })?;
            w.data = new_data.clone();
            w.view = None;
            w.rev = None;
            Some((turn.turn_id, turn.widgets.clone()))
        })
    };
    if let Some((Some(turn_id), widgets)) = updated_turn
        && let Some(ref state_dir) = state.state_dir
        && state_dir.join(store::DB_FILE).exists()
        && let Ok(turn_id_i64) = i64::try_from(turn_id)
    {
        store::update_turn_widgets(state_dir, turn_id_i64, &widgets)?;
    }
    Ok(())
}

#[cfg(test)]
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

#[cfg(test)]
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
                .and_then(serde_json::Value::as_str)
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

#[cfg(test)]
fn build_export_document_from_msg(
    msg: &hey_computer::viewer_core::IncomingMessage,
    state: &AppState,
    scope: ExportScope,
) -> ExportDocument {
    use serde_json::Value;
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
        ViewerHistoryFeed, ViewerThread, ViewerTurn, is_morning_brief_turn, load_schedule_detail,
        load_schedule_summaries, parse_answer_filename_turn_id, parse_numeric_turn_arg,
        query_history_entries, resolve_initial_thread,
    };
    use super::stream::normalize_ask_profile;
    use super::{
        AppState, Cli, DEFAULT_APP_ID, ForceTheme, build_available_profiles,
        build_export_document_for_thread, gio, is_valid_app_id, safe_join_asset,
        update_active_widget_data,
    };
    use clap::Parser;
    use hey_computer::config::{Config, History as HistoryConfig};
    use hey_computer::protocol::{FailReason, WidgetSpec};
    use hey_computer::store::{
        FailureDeliver, Lane, NewSchedule, NewTurn, Store, TurnOrigin, TurnStatus, get_turn,
        unix_timestamp_ms,
    };
    use hey_computer::viewer_core::{
        IncomingMessage, InvalidPayloadContext, IpcEnvelopeError, LiveCompletedTurnInput,
        build_live_completed_turn, build_live_stream_start_payload, build_profile_thinking_labels,
        escape_json_for_inline_script, format_day_plan_confirm_prompt,
        format_day_plan_draft_reply_prompt, invalid_ipc_payload_events, memory_snapshot_payload,
        mime_for_path, parse_hc_local_image_uri, parse_optional_u64,
        resolve_live_prompt_visibility, resolve_local_image_path, verify_ipc_envelope,
    };
    use serde_json::json;
    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, HashSet};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_test_dir(tag: &str) -> PathBuf {
        let n = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("hc-viewer-test-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn make_test_app_state(
        cli: Cli,
        config: Config,
        state_dir: Option<PathBuf>,
        thread: ViewerThread,
    ) -> AppState {
        AppState {
            cli,
            config,
            state_dir,
            socket: None,
            transport: None,
            vault: None,
            assets_dir: PathBuf::new(),
            active_thread: RefCell::new(thread),
            latest_turn_id: Cell::new(None),
            active_conversation_id: Cell::new(None),
            active_stream_abort: RefCell::new(None),
            active_stream_seq: Cell::new(0),
            last_view_state: RefCell::new(ViewerResumeState::default()),
            hidden_turn_cache: RefCell::new(HashMap::new()),
            last_persisted_state: RefCell::new(None),
            pending_persist: RefCell::new(None),
            persist_in_flight: Cell::new(false),
            history_search_gen: Cell::new(0),
            thread_load_gen: Cell::new(0),
            attach_failed_at: Cell::new(None),
            initial_list: false,
            initial_scroll_y: 0.0,
            initial_feed: RefCell::new(None),
            initial_system_dark: false,
            initial_palette: None,
            theme_monitors: RefCell::new(Vec::new()),
            tts_cancel: RefCell::new(None),
            tts_gen: Cell::new(0),
            clipboard_workers: RefCell::new(Vec::new()),
            exported_paths: RefCell::new(HashSet::new()),
            exported_dirs: RefCell::new(HashSet::new()),
            exported_text_cache: RefCell::new(HashMap::new()),
            app_id: DEFAULT_APP_ID.to_string(),
            external_editor_active: Cell::new(false),
            instance_handle: None,
            focus_rx: RefCell::new(None),
        }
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
        assert!(gio::Application::id_is_valid("hey-computer.answer"));
        assert!(!is_valid_app_id("hey-computer.answer"));
        assert!(!is_valid_app_id("org.my-org.app"));
        assert!(!is_valid_app_id("nodot"));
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
        assert_eq!(mime_for_path("fonts/Euler-Math.otf"), "font/otf");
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
    fn what_had_a_page_of_its_own_opens_all_conversations() {
        let root = temp_test_dir("startup-list");
        let cfg = Config::default();
        for flags in [
            &[][..],
            &["--schedules"],
            &["--schedule", "gone"],
            &["--projects"],
            &["--project", "alpha"],
            &["--memory"],
            &["--history"],
            &["--recall", "harbor"],
            &["--resume"],
            // There is no such turn
            &["--turn-id", "4711"],
        ] {
            let args = ["hey-computer-viewer"].iter().chain(flags);
            let cli = Cli::try_parse_from(args).unwrap();
            let startup = super::resolve_startup(&cli, &cfg, Some(&root), None).unwrap();
            assert!(startup.list, "{flags:?}");
            assert!(startup.thread.turns.is_empty(), "{flags:?}");
        }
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

        let (failed_thread, failed_latest) =
            resolve_initial_thread(Some(&dir), None, Some(Path::new("#3")), false)
                .expect("resolve numeric #3 from DB");
        assert_eq!(failed_latest, Some(3));
        assert_eq!(failed_thread.turns[0].status, "failed");
        assert_eq!(
            failed_thread.turns[0].error_message.as_deref(),
            Some("Agent timed out after 120s")
        );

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
        use super::{is_day_plan_confirm_clean, resolve_fast_profile};
        use hey_computer::config::Profile;

        let mut cfg = Config::default();
        assert_eq!(resolve_fast_profile(&cfg), None);
        cfg.profiles.insert("fast".to_string(), Profile::default());
        assert_eq!(resolve_fast_profile(&cfg).as_deref(), Some("fast"));
        cfg.profiles.insert("quick".to_string(), Profile::default());
        cfg.routing.fast_profile = "quick".to_string();
        assert_eq!(resolve_fast_profile(&cfg).as_deref(), Some("quick"));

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
        assert!(confirm.contains("\n\t- [ ] Reproduce locally\n\t- [ ] Push fix\n"));
        assert!(!confirm.contains("\n  - [ ] "));
        assert!(!confirm.contains("Unselected backlog task"), "{confirm}");
        assert!(confirm.contains("Focus: Auth Fix"), "{confirm}");
        assert!(!confirm.contains("Skipped block"), "{confirm}");
        assert!(!confirm.contains("Past Slot"), "{confirm}");
        assert!(!confirm.contains("Exact Now Slot"), "{confirm}");
        assert!(!confirm.contains("Unchecked Slot"), "{confirm}");
        assert!(confirm.contains("at 2026-11-26 15:45"));
        assert!(confirm.contains("day-plan-2026-11-26.json"), "{confirm}");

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
            super::NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let captured = dir.join("captured.txt");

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

        assert!(copy_to_clipboard_persistent(&[], "hello", Duration::from_secs(1)).is_err());

        let fail_cmd = vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            "exit 3".to_string(),
        ];
        assert!(copy_to_clipboard_persistent(&fail_cmd, "hello", Duration::from_secs(1)).is_err());

        let hang_cmd = vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            "sleep 5".to_string(),
        ];
        let err = copy_to_clipboard_persistent(&hang_cmd, "hello", Duration::from_millis(120))
            .unwrap_err();
        assert!(err.to_string().contains("timed out"), "{err:#}");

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

        let cli_resume = Cli::try_parse_from(["hey-computer-viewer", "--resume"]).unwrap();
        let resumed =
            resolve_startup(&cli_resume, &cfg, Some(&dir), None).expect("resolve --resume");
        assert!(!resumed.list);
        assert_eq!(resumed.latest_turn_id, Some(10));
        assert_eq!(resumed.initial_scroll_y, 433.0);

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
        let resumed_stale =
            resolve_startup(&cli_resume, &cfg, Some(&dir), None).expect("resolve stale --resume");
        assert!(resumed_stale.list);
        assert_eq!(resumed_stale.latest_turn_id, None);
        assert_eq!(resumed_stale.initial_scroll_y, 0.0);

        let cli_explicit =
            Cli::try_parse_from(["hey-computer-viewer", "--resume", "--turn-id", "20"]).unwrap();
        let explicit =
            resolve_startup(&cli_explicit, &cfg, Some(&dir), None).expect("resolve explicit");
        assert_eq!(explicit.latest_turn_id, Some(20));
        assert_eq!(explicit.initial_scroll_y, 0.0);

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
            .expect("resolve a page that is gone");
        assert!(resumed_sched.list);
        assert_eq!(resumed_sched.initial_scroll_y, 0.0);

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
        assert!(draft_hidden);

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
                vec![init_widget],
                now + 10,
            );
            s.flush().await;
            s.shutdown().await;
        });

        let cfg = Config {
            state_dir: dir.clone(),
            ..Config::default()
        };
        let thread = ViewerThread {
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
        };
        let cli = Cli::try_parse_from(["hey-computer-viewer"]).unwrap();
        let state = make_test_app_state(cli, cfg, Some(dir.clone()), thread);
        state.latest_turn_id.set(Some(1));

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

        let subpage_path = created.project_dir.join("Architecture.md");
        std::fs::write(&subpage_path, "# Architecture\n\nDetails here.\n").unwrap();
        std::fs::write(vault.join("Outside.md"), "# Secret Outside\n").unwrap();

        let docs_dir = hey_computer::projects::project_docs_dir(&state_dir, "meetovo-mcp").unwrap();
        std::fs::write(docs_dir.join("api-spec.md"), "spec").unwrap();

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

        let prev = preview_project_subpage(
            &cfg,
            &state_dir,
            "meetovo-mcp",
            &detail.subpages[0].rel_path,
        )
        .expect("preview valid subpage");
        assert_eq!(prev.title, "Architecture");
        assert!(prev.html.contains("Details here."));

        assert!(preview_project_subpage(&cfg, &state_dir, "meetovo-mcp", "Outside.md").is_err());
        assert!(preview_project_subpage(&cfg, &state_dir, "meetovo-mcp", "../Outside.md").is_err());

        let app_state = make_test_app_state(
            Cli::try_parse_from(["hey-computer-viewer"]).unwrap(),
            cfg.clone(),
            Some(state_dir.clone()),
            super::loader::empty_thread(false),
        );
        app_state.latest_turn_id.set(Some(2));
        *app_state.last_view_state.borrow_mut() = ViewerResumeState {
            view_mode: "thread".to_string(),
            turn_id: Some(2),
            file: None,
            schedule_target: None,
            project_slug: None,
            scroll_y: 50.0,
        };
        super::persist_view_state(&app_state);
        // A hidden turn is not what the app opens with the next time
        assert!(super::actions::load_viewer_resume_state(Some(&state_dir)).is_none());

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
            .is_err()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_live_thread_control_ipc_messages_and_serializes_status_notes() {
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
        let msg: IncomingMessage = serde_json::from_value(raw).expect("parse export_answer");
        assert_eq!(msg.msg_type, "export_answer");
        assert_eq!(msg.format.as_deref(), Some("html"));
        assert_eq!(msg.scope.as_deref(), Some("current"));
        assert_eq!(msg.turn_index, Some(1));

        let app_state = make_test_app_state(
            Cli::try_parse_from(["hey-computer-viewer"]).unwrap(),
            Config::default(),
            None,
            ViewerThread {
                id: "t1".to_string(),
                title: "Fallback Thread".to_string(),
                badge: "deep".to_string(),
                created_at: "2026-12-06".to_string(),
                project_slug: Some("demo".to_string()),
                active_conversation_id: None,
                drop_cap_hint: false,
                turns: vec![],
            },
        );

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

        // Verify native thread export strips widget slots and renders static HTML cards.
        let mut thread_with_card = thread_with_plans(&[1]);
        thread_with_card.turns[0].markdown = "Intro\n\n::widget[plan]\n\nOutro".into();
        let exported =
            build_export_document_for_thread(&thread_with_card, super::ExportScope::Thread, None);
        assert_eq!(exported.turns.len(), 1);
        assert!(!exported.turns[0].markdown.contains("::widget["));
        assert!(
            exported.turns[0]
                .widget_html
                .as_deref()
                .is_some_and(|h| h.contains("hc-card-static"))
        );
    }

    fn thread_with_plans(turns: &[u64]) -> ViewerThread {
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
        assert!(!super::may_follow_card_turn(3, &shown, 7));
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
        let app_state = make_test_app_state(
            Cli::try_parse_from(["hey-computer-viewer"]).unwrap(),
            Config::default(),
            None,
            super::loader::empty_thread(false),
        );
        app_state.latest_turn_id.set(Some(42));
        app_state.active_conversation_id.set(Some(42));
        *app_state.active_stream_abort.borrow_mut() = Some(join.abort_handle());
        app_state.active_stream_seq.set(seq);

        super::detach_active_stream(&app_state);
        assert!(app_state.active_stream_abort.borrow().is_none());
        assert_eq!(app_state.active_stream_seq.get(), 0);
        super::STREAM_HANDLERS.with(|map| {
            assert!(!map.borrow().contains_key(&seq));
        });
        rt.block_on(async {
            let err = join.await.unwrap_err();
            assert!(err.is_cancelled());
            assert!(rx.await.is_err());
        });
    }

    #[test]
    fn incoming_send_to_remarkable_parses_snake_and_camel_request_ids() {
        let snake = json!({
            "type": "send_to_remarkable",
            "url": "https://example.org/weekend-essay",
            "title": "Weekend Essay",
            "request_id": "rm-1"
        });
        let msg_snake: IncomingMessage =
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
        let msg_camel: IncomingMessage =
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

        let evil_link = root.join("evil.png");
        let _ = std::os::unix::fs::symlink(&secret_txt, &evil_link);

        assert_eq!(
            parse_hc_local_image_uri("hc://local/file?path=%2Ftmp%2Fmy%20chart.png").as_deref(),
            Some("/tmp/my chart.png")
        );
        assert_eq!(
            parse_hc_local_image_uri("hc://local/file?path=~%2FPictures%2F%CF%80.svg").as_deref(),
            Some("~/Pictures/π.svg")
        );
        assert!(parse_hc_local_image_uri("hc://app/viewer.css").is_none());

        let (p_abs, m_abs) =
            resolve_local_image_path(abs_png.to_str().unwrap(), Some(&vault), Some(&home))
                .expect("abs png");
        assert_eq!(p_abs, std::fs::canonicalize(&abs_png).unwrap());
        assert_eq!(m_abs, "image/png");

        let file_uri = format!("file://{}", abs_png.to_str().unwrap().replace(' ', "%20"));
        let (p_file, m_file) =
            resolve_local_image_path(&file_uri, Some(&vault), Some(&home)).expect("file:// png");
        assert_eq!(p_file, std::fs::canonicalize(&abs_png).unwrap());
        assert_eq!(m_file, "image/png");

        let (p_home, m_home) =
            resolve_local_image_path("~/Pictures/diag.svg", Some(&vault), Some(&home))
                .expect("home svg");
        assert_eq!(p_home, std::fs::canonicalize(&home_svg).unwrap());
        assert_eq!(m_home, "image/svg+xml");

        let (p_rel, m_rel) =
            resolve_local_image_path("attachments/shot.webp", Some(&vault), Some(&home))
                .expect("vault webp");
        assert_eq!(p_rel, std::fs::canonicalize(&vault_webp).unwrap());
        assert_eq!(m_rel, "image/webp");

        assert!(
            resolve_local_image_path(secret_txt.to_str().unwrap(), Some(&vault), Some(&home))
                .is_none()
        );
        assert!(resolve_local_image_path("/etc/passwd", Some(&vault), Some(&home)).is_none());
        assert!(
            resolve_local_image_path(evil_link.to_str().unwrap(), Some(&vault), Some(&home))
                .is_none()
        );
        assert!(resolve_local_image_path("../my chart.png", Some(&vault), Some(&home)).is_none());

        let _ = std::fs::remove_dir_all(&root);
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
            assert!(err.is_err());
        }
        assert_eq!(
            std::fs::read_to_string(&arbitrary_file).unwrap(),
            "# original\n"
        );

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
            .is_err()
        );
        std::fs::remove_file(&symlink_mem).unwrap();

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
            .is_err()
        );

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
            assert!(res.is_ok(), "{res:?}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn journal_task_prepend_preserves_yaml_frontmatter_and_targets_personal_or_requested_section() {
        let fm_only = "---\njournal: Journal\n# comment inside yaml\ndate: 2026-12-07\n---\n";
        assert_eq!(
            insert_journal_task_prepend(fm_only, "Buy coffee beans"),
            "---\njournal: Journal\n# comment inside yaml\ndate: 2026-12-07\n---\n\n- [ ] Buy coffee beans\n"
        );

        let fm_no_nl = "---\njournal: Journal\n---";
        assert_eq!(
            insert_journal_task_prepend(fm_no_nl, "Water plants"),
            "---\njournal: Journal\n---\n\n- [ ] Water plants\n"
        );

        let fm_prose = "---\njournal: Journal\n---\n\nQuiet morning reflection.\n";
        assert_eq!(
            insert_journal_task_prepend(fm_prose, "Book dentist"),
            "---\njournal: Journal\n---\n\n- [ ] Book dentist\n\nQuiet morning reflection.\n"
        );

        let fm_heading = "---\njournal: Journal\n---\n\n# 2026-12-07\n\nMorning notes.\n";
        assert_eq!(
            insert_journal_task_prepend(fm_heading, "Stretch"),
            "---\njournal: Journal\n---\n\n# 2026-12-07\n\n- [ ] Stretch\n\nMorning notes.\n"
        );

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
        assert!(
            updated_personal.contains("## Personal\n- [ ] Renew library card\n- [ ] Call pharmacy")
        );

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
        assert!(
            insert_journal_task_prepend(six_section_empty_personal, "Pick up parcel")
                .contains("## Personal\n- [ ] Pick up parcel\n\n## Reading")
        );

        let empty_personal_eof =
            "---\njournal: Journal\n---\n\n## Work (MCP)\n- [ ] Ship fix\n\n## Personal\n";
        assert_eq!(
            insert_journal_task_prepend(empty_personal_eof, "Cook dinner"),
            "---\njournal: Journal\n---\n\n## Work (MCP)\n- [ ] Ship fix\n\n## Personal\n- [ ] Cook dinner\n"
        );

        assert!(
            insert_journal_task_prepend_in_section(
                six_section_populated,
                "Check CI flake",
                Some("Work (MCP)"),
            )
            .contains("## Work (MCP)\n- [ ] Check CI flake\n- [ ] Review MR !101")
        );
        assert!(
            insert_journal_task_prepend_in_section(
                six_section_populated,
                "Audit flake inputs",
                Some("## Side Projects"),
            )
            .contains("## Side Projects\n- [ ] Audit flake inputs")
        );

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
        use super::loader::ViewerActiveThread;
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
            problem: None,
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
        assert_eq!(feed.active_threads[1].turn_id, 10);
        assert_eq!(feed.active_threads[1].status, "waiting_coding");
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
        let token = "tok_test_abc123";

        let bad_token_bad_payload = json!({
            "token": "wrong-token",
            "payload": { "type": "export_answer", "turnIndex": "not-a-number" }
        })
        .to_string();
        assert_eq!(
            verify_ipc_envelope(&bad_token_bad_payload, token).unwrap_err(),
            IpcEnvelopeError::InvalidEnvelopeOrToken
        );

        let escaped_token = "tok\"quote\\slash";
        let escaped_env = r#"{"token":"tok\"quote\\slash","payload":{"type":"copy","text":"ok"}}"#;
        let msg = verify_ipc_envelope(escaped_env, escaped_token)
            .expect("escaped token should authenticate cleanly");
        assert_eq!(msg.msg_type, "copy");
        assert_eq!(msg.text.as_deref(), Some("ok"));

        let missing_payload = json!({ "token": token }).to_string();
        match verify_ipc_envelope(&missing_payload, token).unwrap_err() {
            IpcEnvelopeError::InvalidPayload(ctx) => {
                assert_eq!(ctx.msg_type, None);
                assert!(!ctx.error.is_empty());
            }
            other => panic!("expected InvalidPayload, got {other:?}"),
        }

        for bad_payload in [json!(null), json!(123), json!([])] {
            let env = json!({ "token": token, "payload": bad_payload }).to_string();
            assert!(matches!(
                verify_ipc_envelope(&env, token),
                Err(IpcEnvelopeError::InvalidPayload(_))
            ));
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

        for (ty, expected_ev) in [
            ("queue_prompt", "queue_prompt_error"),
            ("answer_question", "question_answer_error"),
            ("cancel_thread", "cancel_thread_error"),
            ("steer_prompt", "stream_error"),
            ("send_prompt", "stream_error"),
            ("save_memory", "memory_error"),
            ("load_memory", "memory_error"),
            ("save_project_memory", "project_memory_error"),
        ] {
            let evs = invalid_ipc_payload_events(&InvalidPayloadContext {
                msg_type: Some(ty.to_string()),
                request_id: None,
                url: None,
                error: "err".to_string(),
            });
            assert_eq!(evs.len(), 2);
            assert_eq!(evs[0]["type"], expected_ev);
            assert_eq!(evs[1]["type"], "toast");
        }

        let ex = invalid_ipc_payload_events(&InvalidPayloadContext {
            msg_type: Some("export_answer".to_string()),
            request_id: None,
            url: None,
            error: "err".to_string(),
        });
        assert_eq!(ex.len(), 1);
        assert_eq!(ex[0]["type"], "export_failed");
    }

    #[test]
    fn verify_ipc_envelope_handles_duplicate_camel_and_snake_aliases() {
        let token = "tok_alias_test";
        let wrap = |payload: serde_json::Value| {
            json!({
                "token": token,
                "payload": payload,
            })
            .to_string()
        };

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
        assert!(!msg.hide_prompt);
        assert_eq!(msg.view_mode.as_deref(), Some("thread"));
        assert_eq!(msg.schedule_target.as_deref(), Some("morning"));
        assert_eq!(msg.scroll_y, Some(123.5));
        assert!(msg.include_all);
        assert_eq!(msg.project_slug.as_deref(), Some("alpha"));
        assert_eq!(msg.rel_path.as_deref(), Some("docs/a.md"));
        assert_eq!(msg.conversation_id, Some(json!(77)));
        assert_eq!(msg.turn_index, Some(2));
        assert_eq!(msg.request_id.as_deref(), Some("req-1"));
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
        let parsed = verify_ipc_envelope(&valid, token).expect("valid edit_prompt_external");
        assert_eq!(parsed.msg_type, "edit_prompt_external");
        assert_eq!(parsed.text.as_deref(), Some("draft line 1\ndraft line 2"));

        let evs = invalid_ipc_payload_events(&InvalidPayloadContext {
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
                        turns: vec![t1_bg.clone()],
                        has_more: false,
                    },
                    Request::ConversationGet { .. } => Reply::Conversation {
                        turns: Vec::new(),
                        has_more: false,
                    },
                    Request::HistoryFeed { .. } => Reply::HistoryFeed {
                        now_ms,
                        older_unseen: Vec::new(),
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
                            unseen: false,
                            failed: false,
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

        let transport = Transport::resolve(&cfg, None, false).expect("resolve proxy transport");
        assert!(matches!(transport, Transport::NodeProxySocket(_)));
        assert!(transport.is_remote());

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

        let cli_latest = Cli::try_parse_from(["hey-computer-viewer"]).unwrap();
        let startup_latest = super::resolve_startup_with_transport(
            &cli_latest,
            &cfg,
            Some(&stale_state),
            Some(&proxy_sock),
            Some(&transport),
        )
        .unwrap();
        assert!(startup_latest.list);
        assert!(startup_latest.thread.turns.is_empty());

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

        let feed = super::loader::query_history_feed_with_transport(
            Some(&stale_state),
            Some(&transport),
            "",
            20,
        );
        assert_eq!(feed.items.len(), 1);
        assert_eq!(feed.items[0].title, "REMOTE SERVER TURN");

        let cli_sched =
            Cli::try_parse_from(["hey-computer-viewer", "--schedule", "remote-morning-brief"])
                .unwrap();
        let startup_sched = super::resolve_startup_with_transport(
            &cli_sched,
            &cfg,
            Some(&stale_state),
            Some(&proxy_sock),
            Some(&transport),
        )
        .unwrap();
        // The latest conversation of a schedule
        assert_eq!(startup_sched.latest_turn_id, Some(1));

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

        let dead_proxy = Transport::NodeProxySocket(root.join("missing.sock"));
        assert!(
            super::loader::load_thread_for_turn_with_transport(
                Some(&stale_state),
                Some(&dead_proxy),
                1,
                false,
            )
            .is_err()
        );
        let offline_startup =
            super::resolve_startup_with_transport(&cli_turn1, &cfg, Some(&stale_state), None, None)
                .unwrap();
        assert!(offline_startup.thread.turns.is_empty());

        stop.store(true, Ordering::Release);
        let _ = std::os::unix::net::UnixStream::connect(&proxy_sock);
        let _ = server_thread.join();
        let _ = std::fs::remove_dir_all(&root);
    }
}
