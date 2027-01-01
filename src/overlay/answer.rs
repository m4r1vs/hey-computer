//! The answer above the field: the turn that was asked here, drawn as the app draws it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk4::prelude::*;
use wayland_shell_daemon::theme::{self, SCOPE};

use crate::copy;
use crate::protocol::{PendingQuestion, StatusNote};
use crate::store;
use crate::viewer::icons::{Sign, SignIcon};
use crate::viewer::loader::ViewerThread;
use crate::viewer::markdown_view::{CardStateMap, clear_box};
use crate::viewer::state::{
    FindState, JumpList, ViewMode, ViewerUiState, append_unsent_changes_to_prompt,
    collect_unsent_card_changes,
};
use crate::viewer::stream::StreamUiEvent;
use crate::viewer::views::{LiveTurnView, ViewCallbacks, ViewRenderEnv, render_thread_view};
use crate::viewer_core::palette::{WallpaperPalette, load_wallpaper_palette};
use crate::viewer_core::{LiveCompletedTurnInput, build_live_completed_turn};

/// A button below the answer, with its key.
fn chip(words: &str, key: &str) -> gtk4::Button {
    let inside = gtk4::Box::builder().spacing(8).build();
    inside.append(&gtk4::Label::new(Some(words)));
    let key = gtk4::Label::builder()
        .label(key)
        .css_classes(["key"])
        .build();
    inside.append(&key);
    gtk4::Button::builder()
        .child(&inside)
        .focusable(false)
        .css_classes(["chip"])
        .build()
}

pub struct Answer {
    pub panel: gtk4::Box,
    column: gtk4::Box,
    scroll: gtk4::ScrolledWindow,
    foot: gtk4::Box,
    pub copy: gtk4::Button,
    pub open: gtk4::Button,
    ui: RefCell<ViewerUiState>,
    live: RefCell<Option<LiveTurnView>>,
    notes: RefCell<Vec<StatusNote>>,
    pub cards: CardStateMap,
    palette: RefCell<Option<WallpaperPalette>>,
    assets: PathBuf,
    vault: Option<PathBuf>,
    /// The last turn that was shown, which the next question goes on with.
    turn: Cell<Option<u64>>,
    /// Its conversation, as soon as something has said which it is.
    within: Cell<Option<u64>>,
}

impl Answer {
    pub fn new(assets: &Path, vault: Option<PathBuf>) -> Self {
        let column = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["hc-column", "hc-ask-answer"])
            .build();
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .vexpand(true)
            .child(&column)
            .build();
        // There is more below
        let more = gtk4::Box::builder()
            .valign(gtk4::Align::End)
            .can_target(false)
            .css_classes(["hc-fade-bottom"])
            .visible(false)
            .build();
        let view = gtk4::Overlay::builder().child(&scroll).build();
        view.add_overlay(&more);
        let look = move |place: &gtk4::Adjustment| {
            more.set_visible(place.value() + place.page_size() < place.upper() - 1.0);
        };
        scroll.vadjustment().connect_value_changed(look.clone());
        scroll.vadjustment().connect_changed(look);
        let words = &copy::shared().action;
        let (copy, open) = (
            chip(&words.copy, "Alt+C"),
            chip(&words.open_in_app, "Alt+O"),
        );
        let foot = gtk4::Box::builder()
            .spacing(8)
            .halign(gtk4::Align::End)
            .css_classes([SCOPE, "footer", "hc-ask-foot"])
            .build();
        foot.append(&copy);
        foot.append(&open);
        let panel = theme::panel();
        panel.append(&view);
        panel.append(&foot);
        let ui = ViewerUiState {
            view_mode: ViewMode::Thread,
            thread: nothing(),
            feed: None,
            search: None,
            drop_cap_enabled: false,
            show_turn_info: false,
            selected_profile: String::new(),
            available_profiles: Vec::new(),
            streaming_follow: false,
            is_streaming: false,
            dark_mode: false,
            find: FindState::default(),
            jump_list: JumpList::default(),
            turns_runtime: HashMap::new(),
            card_states: HashMap::new(),
            remarkable_states: HashMap::new(),
            active_card_day_key: None,
        };
        Self {
            panel,
            column,
            scroll,
            foot,
            copy,
            open,
            ui: RefCell::new(ui),
            live: RefCell::default(),
            notes: RefCell::default(),
            cards: CardStateMap::default(),
            palette: RefCell::default(),
            assets: assets.to_path_buf(),
            vault,
            turn: Cell::new(None),
            within: Cell::new(None),
        }
    }

    /// The colors of this moment.
    pub fn dress(&self, dark: bool) {
        self.ui.borrow_mut().dark_mode = dark;
        self.palette.replace(load_wallpaper_palette());
    }

    /// Nothing was asked.
    pub fn clear(&self) {
        self.turn.set(None);
        self.begin(false);
        self.live.take();
        clear_box(&self.column);
    }

    /// A new question. The last answer goes, and the turn that it was stays known.
    pub fn begin(&self, goes_on: bool) {
        if !goes_on {
            self.within.set(None);
        }
        self.notes.borrow_mut().clear();
        self.cards.borrow_mut().clear();
        let mut ui = self.ui.borrow_mut();
        ui.thread = nothing();
        ui.turns_runtime.clear();
        self.live.replace(Some(LiveTurnView {
            // Above the answer already
            hide_prompt: true,
            ..running()
        }));
        self.scroll.vadjustment().set_value(0.0);
    }

    /// The next question of the same conversation, below what is there.
    pub fn go_on(&self, text: &str) {
        self.notes.borrow_mut().clear();
        self.live.replace(Some(LiveTurnView {
            prompt: text.to_string(),
            ..running()
        }));
    }

    pub fn turn(&self) -> Option<u64> {
        self.turn.get()
    }

    /// What runs, to stop it: with the number of the conversation also what waits in it ends.
    pub fn runs(&self) -> Option<u64> {
        self.within.get().or(self.turn.get())
    }

    pub fn is_working(&self) -> bool {
        self.live.borrow().is_some()
    }

    /// The conversation whose question is open.
    pub fn conversation(&self) -> Option<u64> {
        self.live.borrow().as_ref()?.conversation_id
    }

    pub fn question(&self) -> Option<PendingQuestion> {
        self.live.borrow().as_ref()?.pending_question.clone()
    }

    /// What there is of the running answer.
    pub fn so_far(&self) -> String {
        let live = self.live.borrow();
        live.as_ref()
            .map(|live| live.markdown.clone())
            .unwrap_or_default()
    }

    /// There is something to read.
    pub fn has_text(&self) -> bool {
        if !self.ui.borrow().thread.turns.is_empty() {
            return true;
        }
        let live = self.live.borrow();
        live.as_ref().is_none_or(|live| {
            !live.markdown.trim().is_empty()
                || !live.widgets.is_empty()
                || live.pending_question.is_some()
        })
    }

    /// What the running turn does, for a line.
    pub fn step(&self) -> String {
        let live = self.live.borrow();
        let step = live.as_ref().and_then(|live| {
            let note = live.status_notes.last().map(|note| note.text.as_str());
            live.progress.as_deref().or(note)
        });
        let step = step.map(str::trim).filter(|step| !step.is_empty());
        step.unwrap_or(&copy::shared().turn.thinking).to_string()
    }

    /// The whole answer, as it was written.
    pub fn markdown(&self) -> String {
        let ui = self.ui.borrow();
        let turn = ui.thread.turns.last();
        turn.map_or_else(|| self.so_far(), |turn| turn.markdown.clone())
    }

    /// What was changed on a card goes along with the next question.
    pub fn with_changes(&self, text: &str) -> String {
        let mut ui = self.ui.borrow_mut();
        for (key, state) in self.cards.borrow().iter() {
            ui.card_states.insert(key.clone(), state.borrow().clone());
        }
        let changes = collect_unsent_card_changes(&ui.thread, &ui.card_states);
        ui.card_states.clear();
        append_unsent_changes_to_prompt(text, &changes)
    }

    /// A card has changed since.
    pub fn put(&self, widgets: &[crate::protocol::TurnWidget]) {
        for changed in widgets {
            for turn in &mut self.ui.borrow_mut().thread.turns {
                for card in &mut turn.widgets {
                    if turn.turn_id == Some(changed.turn_id) && card.id == changed.widget.id {
                        *card = changed.widget.clone();
                    }
                }
            }
        }
    }

    /// The running turn goes on with an answer to its question.
    pub fn answered(&self) -> Option<PendingQuestion> {
        let mut live = self.live.borrow_mut();
        let live = live.as_mut()?;
        live.status = "running".to_string();
        live.pending_question.take()
    }

    /// The answer to it did not arrive.
    pub fn ask_again(&self, question: Option<PendingQuestion>) {
        if let Some(live) = self.live.borrow_mut().as_mut() {
            live.status = "needs_attention".to_string();
            live.pending_question = question;
        }
    }

    pub fn remove_waiting(&self, turn: u64) {
        if let Some(live) = self.live.borrow_mut().as_mut() {
            live.queued_messages
                .retain(|message| message.turn_id != Some(turn));
        }
    }

    /// Takes an event of the running turn in.
    pub fn take(&self, event: &StreamUiEvent) {
        if let StreamUiEvent::StatusNote { note, .. } = event {
            self.notes.borrow_mut().push(note.clone());
        }
        if let StreamUiEvent::Done { .. } = event {
            self.finish(event);
            return;
        }
        let mut live = self.live.borrow_mut();
        let Some(live) = live.as_mut() else { return };
        match event {
            StreamUiEvent::Started { id } => {
                live.turn_id = Some(*id);
                self.turn.set(Some(*id));
            }
            StreamUiEvent::Progress { status, .. } => live.progress = Some(status.clone()),
            StreamUiEvent::StatusNote { note, .. } => live.status_notes.push(note.clone()),
            StreamUiEvent::Question {
                conversation_id,
                question,
                ..
            } => {
                live.conversation_id = Some(*conversation_id);
                self.within.set(Some(*conversation_id));
                live.status = "needs_attention".to_string();
                live.pending_question = Some(question.clone());
            }
            StreamUiEvent::QuestionCleared { .. } => {
                live.status = "running".to_string();
                live.pending_question = None;
            }
            StreamUiEvent::InboxQueued {
                message,
                conversation_id,
            } => {
                self.within.set(Some(*conversation_id));
                live.queued_messages.push(message.clone());
            }
            StreamUiEvent::InboxRemoved { turn_id, .. } => {
                live.queued_messages
                    .retain(|message| message.turn_id != Some(*turn_id));
            }
            StreamUiEvent::Chunk { delta, .. } => live.markdown.push_str(delta),
            StreamUiEvent::Widget { widgets, .. } => live.widgets.clone_from(widgets),
            StreamUiEvent::Reset { .. } => {
                live.markdown.clear();
                live.widgets.clear();
            }
            StreamUiEvent::CardAction(result) => self.put(&result.widgets),
            StreamUiEvent::Snapshot { .. }
            | StreamUiEvent::Done { .. }
            | StreamUiEvent::Error { .. }
            | StreamUiEvent::AttachUnavailable { .. } => {}
        }
    }

    fn finish(&self, event: &StreamUiEvent) {
        let StreamUiEvent::Done {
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
        } = event
        else {
            return;
        };
        let notes = self.notes.borrow();
        let live = self.live.take().unwrap_or_default();
        let (turn, _) = build_live_completed_turn(&LiveCompletedTurnInput {
            id: *id,
            conversation_id: *conversation_id,
            prompt_for_ui: &live.prompt,
            hide_prompt: live.hide_prompt,
            markdown,
            html,
            segments: None,
            widgets,
            denied,
            profile: profile.as_deref(),
            project_slug: project_slug.as_deref(),
            status_notes: if status_notes.is_empty() {
                &notes
            } else {
                status_notes
            },
            duration_ms: *duration_ms,
            created_at: &store::format_local_timestamp(store::unix_timestamp_ms()),
            drop_cap: false,
            is_morning_brief: false,
            activated_day_plan_dates,
        });
        self.turn.set(Some(*id));
        self.within.set(Some(*conversation_id));
        self.ui.borrow_mut().thread.turns.push(turn);
    }

    /// It ends here, and what there is of it stays.
    pub fn stay(&self) {
        let Some(live) = self.live.take() else { return };
        let (turn, _) = build_live_completed_turn(&LiveCompletedTurnInput {
            id: live.turn_id.unwrap_or_default(),
            conversation_id: live.conversation_id.or(live.turn_id).unwrap_or_default(),
            prompt_for_ui: &live.prompt,
            hide_prompt: live.hide_prompt,
            markdown: &live.markdown,
            html: "",
            segments: None,
            widgets: &live.widgets,
            denied: &[],
            profile: None,
            project_slug: None,
            status_notes: &live.status_notes,
            duration_ms: 0,
            created_at: &live.created_at,
            drop_cap: false,
            is_morning_brief: false,
            activated_day_plan_dates: &[],
        });
        self.ui.borrow_mut().thread.turns.push(turn);
    }

    pub fn draw(&self, callbacks: &ViewCallbacks) {
        let (ui, live) = (self.ui.borrow(), self.live.borrow());
        let palette = self.palette.borrow();
        render_thread_view(
            &self.column,
            &ViewRenderEnv {
                ui: &ui,
                live_turn: live.as_ref(),
                can_nudge: false,
                palette: palette.as_ref(),
                assets_dir: &self.assets,
                vault_dir: self.vault.as_deref(),
                remarkable_available: false,
                remarkable_buttons: Rc::default(),
                card_states: Rc::clone(&self.cards),
                callbacks,
            },
        );
        // The chips below are instead of it
        hide(self.column.upcast_ref(), "hc-turn-foot");
        self.foot.set_visible(live.is_none());
    }

    pub fn keep_open(&self, turn: &str, has_prose: bool, open: bool) {
        self.ui.borrow_mut().turn_runtime(turn).activity_override = Some((has_prose, open));
    }

    /// One row that says what went wrong, with a way to try it again.
    pub fn show_failure(&self, title: &str, detail: &str, again: Option<Box<dyn Fn()>>) {
        clear_box(&self.column);
        self.foot.set_visible(false);
        let row = gtk4::Box::builder()
            .spacing(16)
            .css_classes(["hc-ask-failure"])
            .build();
        let mark = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["hc-ask-mark"])
            .build();
        mark.append(&SignIcon::new(Sign::Alert, 28));
        row.append(&mark);
        let words = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .build();
        for (text, class) in [(title, "hc-ask-title"), (detail, "hc-ask-detail")] {
            if !text.is_empty() {
                let label = gtk4::Label::builder()
                    .label(text)
                    .xalign(0.0)
                    .wrap(true)
                    .css_classes([class])
                    .build();
                words.append(&label);
            }
        }
        row.append(&words);
        if let Some(again) = again {
            let button = gtk4::Button::builder()
                .label(&copy::shared().action.try_again)
                .focusable(false)
                .valign(gtk4::Align::Center)
                .css_classes(["hc-ask-again"])
                .build();
            button.connect_clicked(move |_| again());
            row.append(&button);
        }
        self.column.append(&row);
    }
}

fn hide(widget: &gtk4::Widget, class: &str) {
    if widget.has_css_class(class) {
        widget.set_visible(false);
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        hide(&next, class);
        child = next.next_sibling();
    }
}

fn running() -> LiveTurnView {
    LiveTurnView {
        status: "running".to_string(),
        created_at: store::format_local_timestamp(store::unix_timestamp_ms()),
        started_ms: Some(store::unix_timestamp_ms()),
        ..LiveTurnView::default()
    }
}

fn nothing() -> ViewerThread {
    ViewerThread {
        id: String::new(),
        title: String::new(),
        badge: String::new(),
        created_at: String::new(),
        project_slug: None,
        active_conversation_id: None,
        drop_cap_hint: false,
        turns: Vec::new(),
    }
}
