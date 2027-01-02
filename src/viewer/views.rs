//! Centered M3 Expressive views for `hey-computer-viewer`:
//!
//! - [`ClampBin`]: responsive centered container (`max-width: 760px`)
//! - The conversation: what was asked on the right, the steps, a question with
//!   its answers, the answer, and the messages that still wait

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use crate::protocol::{
    InboxMessage, PendingQuestion, QuestionKind, StatusNote, StatusNoteKind, WidgetSpec,
};
use crate::{copy, store};
use gtk4::{glib, pango, prelude::*, subclass::prelude::*};
use markdown_reformed_gtk4::{FindMatch, RenderSession};

use super::cards::CardCallbacks;
use super::icons::{Sign, SignIcon};
use super::loader::ViewerTurn;
use super::markdown_view::{
    CardStateMap, MarkdownTurnContext, MarkdownViewCallbacks, RemarkableButtonRegistry, clear_box,
    render_turn_markdown_and_cards,
};
use super::motion::{self, Spring, lerp};
use super::palette::WallpaperPalette;
use super::state::ViewerUiState;
use super::stream::StreamUiEvent;
use crate::viewer_core::{LiveCompletedTurnInput, build_live_completed_turn};

/* --------------------------------------------------------------------------
Responsive Centered Reading-Column ClampBin (max-width: 760px)
-------------------------------------------------------------------------- */

mod clamp_imp {
    use super::*;

    type OnHeight = Rc<dyn Fn(i32)>;

    #[derive(Default)]
    pub struct ClampBin {
        pub(super) max_width: Cell<i32>,
        pub(super) child: RefCell<Option<gtk4::Widget>>,
        /// How far the content has come in.
        pub(super) slide: Cell<Option<Spring>>,
        pub(super) running: Cell<bool>,
        /// It is on its way out of the window, or gone.
        pub(super) leaves: Cell<bool>,
        /// From where it slides.
        pub(super) from: Cell<f64>,
        pub(super) height: Cell<i32>,
        pub(super) on_height: RefCell<Option<OnHeight>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClampBin {
        const NAME: &'static str = "HeyComputerClampBin";
        type Type = super::ClampBin;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for ClampBin {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for ClampBin {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.child.borrow().clone() else {
                return (0, 0, -1, -1);
            };
            let max_w = self.max_width.get().max(120);
            match orientation {
                gtk4::Orientation::Horizontal => {
                    let (min, nat, _, _) = child.measure(orientation, for_size);
                    let clamped_min = min.min(max_w);
                    let clamped_nat = nat.min(max_w).max(clamped_min);
                    (clamped_min, clamped_nat, -1, -1)
                }
                _ => {
                    let avail = if for_size < 0 {
                        max_w
                    } else {
                        for_size.min(max_w)
                    };
                    child.measure(orientation, avail)
                }
            }
        }

        /// What is beside the content is no part of it, so that the pointer gets to
        /// what lies behind.
        fn contains(&self, _: f64, _: f64) -> bool {
            false
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let Some(child) = self.child.borrow().clone() else {
                return;
            };
            if self.height.replace(height) != height
                && let Some(then) = self.on_height.borrow().clone()
            {
                // Nothing may ask for another size in the middle of this
                glib::idle_add_local_once(move || then(height));
            }
            let max_w = self.max_width.get().max(120);
            let cw = width.min(max_w).max(0);
            let x = ((width - cw) / 2).max(0);
            child.size_allocate(&gtk4::Allocation::new(x, 0, cw, height), baseline);
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let Some(child) = self.child.borrow().clone() else {
                return;
            };
            let way = self.slide.get().map_or(1.0, |spring| spring.value);
            if way != 1.0 {
                let off = lerp(self.from.get(), 0.0, way) as f32;
                snapshot.translate(&gtk4::graphene::Point::new(0.0, off));
            }
            self.obj().snapshot_child(&child, snapshot);
        }
    }
}

glib::wrapper! {
    pub struct ClampBin(ObjectSubclass<clamp_imp::ClampBin>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

/// How far new content is from its place when it starts.
const SLIDE: f64 = 24.0;

impl ClampBin {
    /// Lets new content slide into its place. That it also fades in is up to
    /// the stack the pages are in.
    pub fn enter(&self) {
        let imp = self.imp();
        let mut spring = Spring::new(0.0, motion::DEFAULT);
        spring.go(1.0);
        imp.slide.set(Some(spring));
        imp.from.set(SLIDE);
        self.slide();
    }

    /// Slides the content out of the window over its lower edge, or back in. Its
    /// place stays until it is gone. `above` is how much it paints above itself.
    pub fn set_present(&self, present: bool, above: f64) {
        let imp = self.imp();
        if imp.leaves.replace(!present) != present {
            return;
        }
        if !self.root().is_some_and(|window| window.is_mapped()) {
            self.set_visible(present);
            return;
        }
        let (from, kind) = if present {
            (0.0, motion::DEFAULT)
        } else {
            (1.0, motion::EFFECTS)
        };
        let now = imp.slide.get().filter(|_| imp.running.get());
        let mut spring = Spring::new(now.map_or(from, |spring| spring.value), kind);
        spring.go(f64::from(u8::from(present)));
        imp.slide.set(Some(spring));
        imp.from.set(f64::from(self.height().max(1)) + above);
        self.set_visible(true);
        self.slide();
    }

    fn slide(&self) {
        let imp = self.imp();
        self.queue_draw();
        motion::animate(self, &imp.running, |bin, dt| {
            let imp = bin.imp();
            let moving = imp.slide.get().is_some_and(|mut spring| {
                let moving = spring.step(dt);
                imp.slide.set(Some(spring));
                moving
            });
            imp.running.set(moving);
            if !moving && imp.leaves.get() {
                bin.set_visible(false);
            }
            bin.queue_draw();
            moving
        });
    }

    pub fn new(max_width: i32) -> Self {
        let bin: Self = glib::Object::new();
        bin.imp().max_width.set(max_width);
        bin.set_hexpand(true);
        bin
    }

    /// Tells how high it is, whenever that changes.
    pub fn connect_height(&self, then: impl Fn(i32) + 'static) {
        self.imp().on_height.replace(Some(Rc::new(then)));
    }

    pub fn set_child(&self, child: Option<&impl IsA<gtk4::Widget>>) {
        if let Some(prev) = self.imp().child.borrow_mut().take() {
            prev.unparent();
        }
        if let Some(next) = child {
            let widget = next.upcast_ref::<gtk4::Widget>().clone();
            widget.set_parent(self);
            *self.imp().child.borrow_mut() = Some(widget);
        }
    }
}

/* --------------------------------------------------------------------------
Shared View Types & Callbacks
-------------------------------------------------------------------------- */

/// Active streaming turn state overlaid onto the Thread view before completion.
#[derive(Clone, Default)]
pub struct LiveTurnView {
    pub turn_id: Option<u64>,
    pub conversation_id: Option<u64>,
    pub prompt: String,
    pub hide_prompt: bool,
    pub profile: String,
    pub project_slug: Option<String>,
    pub status: String,
    pub progress: Option<String>,
    pub markdown: String,
    pub widgets: Vec<WidgetSpec>,
    pub status_notes: Vec<StatusNote>,
    pub pending_question: Option<PendingQuestion>,
    pub queued_messages: Vec<InboxMessage>,
    pub created_at: String,
    /// When the work began, if that is known.
    pub started_ms: Option<i64>,
}

impl LiveTurnView {
    /// One that begins now.
    pub fn begin(prompt: String, hide_prompt: bool) -> Self {
        let now = store::unix_timestamp_ms();
        Self {
            prompt,
            hide_prompt,
            profile: "default".to_string(),
            status: "running".to_string(),
            progress: Some(copy::shared().turn.thinking.clone()),
            created_at: store::format_local_timestamp(now),
            started_ms: Some(now),
            ..Self::default()
        }
    }

    /// The answer has begun.
    pub fn has_words(&self) -> bool {
        !self.markdown.trim().is_empty() || !self.widgets.is_empty()
    }

    /// Takes in what its stream says, and returns whether that was news. What a
    /// snapshot and the end mean is for who shows the turn.
    pub fn take(&mut self, event: &StreamUiEvent) -> bool {
        match event {
            StreamUiEvent::Started { id } => self.turn_id = Some(*id),
            StreamUiEvent::Progress { status, .. } => {
                // The daemon repeats the step that it is at
                return self.progress.replace(status.clone()).as_ref() != Some(status);
            }
            StreamUiEvent::StatusNote { note, .. } => {
                if self.status_notes.last() == Some(note) {
                    return false;
                }
                // An answered question is no step
                if note.kind != StatusNoteKind::Question {
                    self.progress = Some(note.text.clone());
                }
                self.status_notes.push(note.clone());
            }
            StreamUiEvent::Question {
                id,
                conversation_id,
                question,
            } => {
                self.turn_id = Some(*id);
                self.conversation_id = Some(*conversation_id);
                self.ask(Some(question.clone()));
            }
            StreamUiEvent::QuestionCleared { .. } => {
                self.ask(None);
            }
            StreamUiEvent::InboxQueued { message, .. } => {
                self.queued_messages.push(message.clone())
            }
            StreamUiEvent::InboxRemoved { turn_id, .. } => self.remove_waiting(*turn_id),
            StreamUiEvent::Chunk { delta, .. } => self.markdown.push_str(delta),
            StreamUiEvent::Widget { widgets, .. } => self.widgets.clone_from(widgets),
            StreamUiEvent::Reset { id } => {
                self.turn_id = Some(*id);
                self.markdown.clear();
                self.widgets.clear();
            }
            StreamUiEvent::CardAction(_)
            | StreamUiEvent::Snapshot { .. }
            | StreamUiEvent::Done { .. }
            | StreamUiEvent::Error { .. }
            | StreamUiEvent::AttachUnavailable { .. } => return false,
        }
        true
    }

    /// The turn that its [`StreamUiEvent::Done`] says it has become.
    pub fn into_done(
        self,
        done: &StreamUiEvent,
        drop_cap: bool,
        is_morning_brief: bool,
    ) -> Option<ViewerTurn> {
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
        } = done
        else {
            return None;
        };
        let (turn, _) = build_live_completed_turn(&LiveCompletedTurnInput {
            id: *id,
            conversation_id: *conversation_id,
            prompt_for_ui: &self.prompt,
            hide_prompt: self.hide_prompt,
            markdown,
            html,
            segments: None,
            widgets,
            denied,
            profile: profile.as_deref(),
            project_slug: project_slug.as_deref().or(self.project_slug.as_deref()),
            status_notes: if status_notes.is_empty() {
                &self.status_notes
            } else {
                status_notes
            },
            duration_ms: *duration_ms,
            created_at: &store::format_local_timestamp(store::unix_timestamp_ms()),
            drop_cap,
            is_morning_brief,
            activated_day_plan_dates,
        });
        Some(turn)
    }

    /// It waits for an answer, or goes on. Returns what it asked before.
    pub fn ask(&mut self, question: Option<PendingQuestion>) -> Option<PendingQuestion> {
        let asks = question.is_some();
        self.status = if asks { "needs_attention" } else { "running" }.to_string();
        std::mem::replace(&mut self.pending_question, question)
    }

    /// The message that the event says this turn has taken in: it is in the
    /// conversation now, as the store has it too. To be asked before [`Self::take`].
    pub fn taken_in(&self, event: &StreamUiEvent) -> Option<ViewerTurn> {
        let StreamUiEvent::InboxRemoved {
            turn_id,
            taken_in: true,
            ..
        } = event
        else {
            return None;
        };
        let mut waiting = self.queued_messages.iter();
        let message = waiting.find(|message| message.turn_id == Some(*turn_id))?;
        let turn = Self {
            turn_id: Some(*turn_id),
            conversation_id: self.conversation_id,
            status: "completed".to_string(),
            ..Self::begin(message.text.clone(), false)
        };
        Some(live_turn_to_viewer_turn(&turn, None, false))
    }

    pub fn remove_waiting(&mut self, turn: u64) {
        self.queued_messages
            .retain(|message| message.turn_id != Some(turn));
    }
}

/// Widgets and metadata collected across a rendered view for Find, Footnotes,
/// text selection copy (`y`) and jump-to-turn.
#[derive(Default)]
pub struct ViewRenderResult {
    pub find_matches: Vec<FindMatch>,
    pub footnote_targets: HashMap<String, gtk4::Widget>,
    pub selectable_labels: Vec<gtk4::Label>,
    pub turn_widgets: Vec<(Option<u64>, gtk4::Widget)>,
}

impl ViewRenderResult {
    fn absorb_session(&mut self, session: RenderSession) {
        self.find_matches.extend(session.find_matches);
        self.footnote_targets.extend(session.footnote_targets);
        self.selectable_labels.extend(session.selectable_labels);
    }

    /// Return the currently selected text across rendered Markdown labels, if any.
    pub fn selected_text(&self) -> Option<String> {
        for label in &self.selectable_labels {
            if let Some((start, end)) = label.selection_bounds() {
                let text = label.text();
                let chars: Vec<char> = text.chars().collect();
                let s = (start.min(end).max(0) as usize).min(chars.len());
                let e = (start.max(end).max(0) as usize).min(chars.len());
                if s < e {
                    let picked: String = chars[s..e]
                        .iter()
                        .copied()
                        .filter(|&c| c != '\u{00AD}' && c != '\u{FFFC}' && c != '\u{2009}')
                        .collect();
                    if !picked.trim().is_empty() {
                        return Some(picked);
                    }
                }
            }
        }
        None
    }
}

#[derive(Clone)]
pub struct ViewCallbacks {
    pub on_copy_answer: Rc<dyn Fn(String)>,
    pub on_answer_question: Rc<dyn Fn(u64, String)>,
    /// What waits is asked at once, or not at all.
    pub on_nudge_waiting: Rc<dyn Fn(u64)>,
    pub on_remove_waiting: Rc<dyn Fn(u64)>,
    pub on_activity_toggled: Rc<dyn Fn(String, bool, bool)>,
    pub card_callbacks: CardCallbacks,
    pub md_callbacks: MarkdownViewCallbacks,
}

pub struct ViewRenderEnv<'a> {
    pub ui: &'a ViewerUiState,
    pub live_turn: Option<&'a LiveTurnView>,
    /// Nothing is asked that the next message would answer.
    pub can_nudge: bool,
    pub palette: Option<&'a WallpaperPalette>,
    pub assets_dir: &'a Path,
    pub vault_dir: Option<&'a Path>,
    pub remarkable_available: bool,
    pub remarkable_buttons: RemarkableButtonRegistry,
    pub card_states: CardStateMap,
    pub callbacks: &'a ViewCallbacks,
}

/* --------------------------------------------------------------------------
Thread View
-------------------------------------------------------------------------- */

/// Where a turn goes that is not in the conversation yet: above the messages that
/// it has taken in, which are newer.
fn place_of(turns: &[ViewerTurn], turn_id: Option<u64>) -> usize {
    let newer = |turn: &ViewerTurn| turn_id.is_some() && turn.turn_id > turn_id;
    turns.iter().position(newer).unwrap_or(turns.len())
}

/// Puts the turn into the conversation, over what was there of it.
pub fn put_turn(turns: &mut Vec<ViewerTurn>, turn: ViewerTurn) {
    let known = |other: &ViewerTurn| turn.turn_id.is_some() && other.turn_id == turn.turn_id;
    match turns.iter().position(known) {
        Some(at) => turns[at] = turn,
        None => turns.insert(place_of(turns, turn.turn_id), turn),
    }
}

pub fn render_thread_view(container: &gtk4::Box, env: &ViewRenderEnv<'_>) -> ViewRenderResult {
    clear_box(container);
    let mut result = ViewRenderResult::default();
    let thread = &env.ui.thread;

    // Build effective turns list, replacing a stale in-progress turn with live stream state.
    let mut display_turns: Vec<(ViewerTurn, bool, Option<&LiveTurnView>)> = Vec::new();
    let mut live_consumed = false;
    for turn in &thread.turns {
        if let Some(live) = env.live_turn
            && live.turn_id.is_some()
            && turn.turn_id == live.turn_id
        {
            live_consumed = true;
            display_turns.push((
                live_turn_to_viewer_turn(live, Some(turn), env.ui.drop_cap_enabled),
                true,
                Some(live),
            ));
        } else {
            display_turns.push((turn.clone(), turn.is_active(), None));
        }
    }
    if let Some(live) = env.live_turn
        && !live_consumed
    {
        let at = place_of(&thread.turns, live.turn_id);
        let turn = live_turn_to_viewer_turn(live, None, env.ui.drop_cap_enabled);
        display_turns.insert(at, (turn, true, Some(live)));
    }

    let plain_turns: Vec<ViewerTurn> = display_turns.iter().map(|(t, _, _)| t.clone()).collect();
    let superseded = super::state::superseded_card_keys(&plain_turns);
    let mut find_offset = 0usize;

    for (idx, (turn, is_live, live)) in display_turns.iter().enumerate() {
        let drop_cap = idx == 0 && (turn.is_morning_brief || env.ui.drop_cap_enabled);
        let (card, session) = render_turn_card(
            turn,
            *is_live,
            *live,
            drop_cap,
            &superseded,
            find_offset,
            env,
        );
        find_offset = session.find_count;
        result.absorb_session(session);
        result
            .turn_widgets
            .push((turn.turn_id, card.clone().upcast()));
        container.append(&card);
    }
    for message in env.live_turn.iter().flat_map(|live| &live.queued_messages) {
        container.append(&build_waiting(message, env.can_nudge, env.callbacks));
    }

    result
}

/// Puts more text into the running turn, and leaves all others alone. False if the
/// view has to be rendered as a whole.
pub fn render_live_turn(
    container: &gtk4::Box,
    env: &ViewRenderEnv<'_>,
    result: &mut ViewRenderResult,
) -> bool {
    let Some(live) = env.live_turn else {
        return false;
    };
    // The matches are counted through the whole conversation
    if env.ui.find.active_query().is_some() {
        return false;
    }
    let shown = result
        .turn_widgets
        .iter_mut()
        .find(|(id, _)| *id == live.turn_id);
    let Some((_, before)) = shown.filter(|(id, _)| id.is_some()) else {
        return false;
    };
    let mut turns = env.ui.thread.turns.iter();
    let stored = turns.find(|turn| turn.turn_id == live.turn_id);
    let turn = live_turn_to_viewer_turn(live, stored, env.ui.drop_cap_enabled);
    let is_first = before.prev_sibling().is_none();
    let drop_cap = is_first && (turn.is_morning_brief || env.ui.drop_cap_enabled);
    // Nothing comes after it that could replace its cards
    let superseded = HashSet::new();
    let (card, session) = render_turn_card(&turn, true, Some(live), drop_cap, &superseded, 0, env);
    container.insert_child_after(&card, Some(before));
    container.remove(before);
    *before = card.upcast();
    result
        .selectable_labels
        .retain(|label| label.is_ancestor(container));
    result.absorb_session(session);
    true
}

#[allow(clippy::too_many_arguments)]
fn render_turn_card(
    turn: &ViewerTurn,
    is_live: bool,
    live: Option<&LiveTurnView>,
    drop_cap: bool,
    superseded: &HashSet<(String, String)>,
    find_offset: usize,
    env: &ViewRenderEnv<'_>,
) -> (gtk4::Box, RenderSession) {
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(0)
        .css_classes(["hc-turn-card"])
        .build();

    let runtime = env.ui.turns_runtime.get(&turn.id);
    let details_state = runtime
        .map(|rt| Rc::clone(&rt.details_state))
        .unwrap_or_else(|| Rc::new(RefCell::new(HashMap::new())));
    let empty_outputs = HashMap::new();
    let code_outputs = runtime.map(|rt| &rt.code_outputs).unwrap_or(&empty_outputs);

    if !turn.hide_prompt && !turn.prompt.trim().is_empty() {
        card.append(&build_bubble(turn.prompt.trim()));
    }
    if env.ui.show_turn_info {
        card.append(
            &gtk4::Label::builder()
                .label(turn_info(turn))
                .xalign(0.0)
                .wrap(true)
                .selectable(true)
                .css_classes(["hc-turn-info"])
                .build(),
        );
    }

    let asked = turn
        .pending_question
        .as_ref()
        .filter(|_| is_live || turn.status == "needs_attention");
    if let Some(steps) = build_steps(turn, is_live && asked.is_none(), live, env) {
        card.append(&steps);
    }
    if let Some(asked) = asked {
        let conversation = turn
            .conversation_id
            .or(turn.turn_id)
            .or(env.ui.thread.active_conversation_id)
            .unwrap_or(0);
        card.append(&build_pending_question_card(
            asked,
            conversation,
            env.callbacks,
        ));
    }

    let body_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(0)
        .css_classes(["md"])
        .build();

    let session = render_turn_markdown_and_cards(
        &body_box,
        MarkdownTurnContext {
            turn_key: &turn.id,
            turn_id: turn.turn_id,
            markdown: &turn.markdown,
            streaming: is_live,
            widgets: &turn.widgets,
            superseded_cards: superseded,
            answering: is_live,
            drop_cap,
            dark: env.ui.dark_mode,
            palette: env.palette,
            assets_dir: env.assets_dir,
            vault_dir: env.vault_dir,
            find_query: env.ui.find.active_query(),
            active_find_match: env.ui.find.active_query().map(|_| env.ui.find.active_index),
            find_offset,
            remarkable_available: env.remarkable_available,
            remarkable_states: &env.ui.remarkable_states,
            remarkable_buttons: Rc::clone(&env.remarkable_buttons),
            details_state,
            code_outputs,
            card_states: Rc::clone(&env.card_states),
            card_callbacks: env.callbacks.card_callbacks.clone(),
            md_callbacks: env.callbacks.md_callbacks.clone(),
        },
    );
    if body_box.first_child().is_some() {
        card.append(&body_box);
    }

    append_turn_status_banners(&card, turn);

    if !is_live && !turn.markdown.trim().is_empty() {
        card.append(&build_turn_foot(turn, env.callbacks));
    }

    (card, session)
}

/// What the reader wrote, on the right.
fn build_bubble(text: &str) -> gtk4::Box {
    let bubble = gtk4::Box::builder()
        .halign(gtk4::Align::End)
        .css_classes(["hc-bubble"])
        .build();
    bubble.append(
        &gtk4::Label::builder()
            .label(text)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .max_width_chars(BUBBLE_CHARS)
            .selectable(true)
            .build(),
    );
    bubble
}

/// About 560 pixels.
const BUBBLE_CHARS: i32 = 62;

/// A follow-up that is asked after the running answer, and below it what can be
/// done with it until then.
fn build_waiting(message: &InboxMessage, can_nudge: bool, callbacks: &ViewCallbacks) -> gtk4::Box {
    let words = &copy::shared().composer;
    let queued = &copy::shared().list.queued;
    let waiting = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["hc-waiting"])
        .build();
    let bubble = build_bubble(&message.text);
    bubble.add_css_class("hc-waits");
    bubble.set_tooltip_text(Some(queued));
    let clock = SignIcon::new(Sign::Clock, 20);
    clock.set_valign(gtk4::Align::Start);
    clock.update_property(&[gtk4::accessible::Property::Label(queued)]);
    bubble.prepend(&clock);
    waiting.append(&bubble);
    // Without one it came from another conversation, and stays
    let Some(turn) = message.turn_id else {
        return waiting;
    };
    let buttons = gtk4::Box::builder()
        .spacing(4)
        .halign(gtk4::Align::End)
        .build();
    let button = |label: &str, class: &str, act: &Rc<dyn Fn(u64)>| {
        let button = gtk4::Button::builder()
            .label(label)
            .focusable(false)
            .css_classes(["hc-small-button", class])
            .build();
        let act = Rc::clone(act);
        button.connect_clicked(move |_| act(turn));
        button
    };
    buttons.append(&button(
        &words.remove,
        "hc-quiet",
        &callbacks.on_remove_waiting,
    ));
    if can_nudge {
        let nudge = button(&words.nudge_now, "hc-tonal", &callbacks.on_nudge_waiting);
        nudge.set_tooltip_text(Some(&words.nudge_hint));
        buttons.append(&nudge);
    }
    waiting.append(&buttons);
    waiting
}

/// What Computer does now, or how many steps it took: a small pill that grows into
/// a card with all of them.
fn build_steps(
    turn: &ViewerTurn,
    is_working: bool,
    live: Option<&LiveTurnView>,
    env: &ViewRenderEnv<'_>,
) -> Option<gtk4::Box> {
    let words = &copy::shared().turn;
    let notes = &turn.status_notes;
    if !is_working && notes.is_empty() {
        return None;
    }
    let what = if is_working {
        let doing = live.and_then(|live| live.progress.as_deref());
        match turn.status.as_str() {
            "queued" => words.queued.clone(),
            "waiting_coding" => words.waiting_for_coding.clone(),
            _ => doing
                .or(notes.last().map(|note| note.text.as_str()))
                .map(str::trim)
                .filter(|doing| !doing.is_empty())
                .unwrap_or(&words.thinking)
                .to_string(),
        }
    } else if notes.len() == 1 {
        words.one_step.clone()
    } else {
        words.steps.replace("{n}", &notes.len().to_string())
    };

    let pill = gtk4::Box::builder().spacing(4).build();
    pill.append(
        &gtk4::Label::builder()
            .label(&what)
            .ellipsize(pango::EllipsizeMode::End)
            .max_width_chars(60)
            .xalign(0.0)
            .build(),
    );
    if is_working && let Some(since) = live.and_then(|live| live.started_ms) {
        pill.append(&build_clock(since));
    }

    // All of them while there is nothing else to read
    let has_prose = !turn.markdown.trim().is_empty();
    let chosen = env.ui.turns_runtime.get(&turn.id);
    let chosen = chosen.and_then(|runtime| runtime.activity_override);
    let open = chosen
        .filter(|(phase, _)| *phase == has_prose)
        .is_some_and(|(_, open)| open);

    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .overflow(gtk4::Overflow::Hidden)
        .css_classes(["hc-steps"])
        .build();
    if is_working {
        root.add_css_class("hc-working");
    }
    let head = gtk4::Button::builder()
        .child(&pill)
        .focusable(false)
        .css_classes(["hc-steps-pill"])
        .build();
    root.append(&head);
    if notes.is_empty() {
        head.set_can_target(false);
        root.set_halign(gtk4::Align::Start);
        return Some(root);
    }
    let arrow = SignIcon::new(Sign::Down, 16);
    arrow.add_css_class("hc-steps-arrow");
    pill.append(&arrow);
    let list = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .css_classes(["hc-steps-list"])
        .build();
    for note in notes {
        list.append(&build_step(note));
    }
    let body = gtk4::Revealer::builder()
        .child(&list)
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .transition_duration(motion::sped_up(200))
        .reveal_child(open)
        .build();
    root.append(&body);
    // What is closed would still ask for the width of its text
    let fit = {
        let root = root.downgrade();
        move |body: &gtk4::Revealer| {
            let Some(root) = root.upgrade() else { return };
            let open = body.reveals_child() || body.is_child_revealed();
            body.set_visible(open);
            root.set_halign(if open {
                gtk4::Align::Fill
            } else {
                gtk4::Align::Start
            });
        }
    };
    fit(&body);
    body.connect_child_revealed_notify(fit.clone());
    let show = {
        let root = root.downgrade();
        move |head: &gtk4::Button, open: bool| {
            head.set_tooltip_text(Some(if open {
                &words.hide_steps
            } else {
                &words.show_steps
            }));
            match root.upgrade() {
                Some(root) if open => root.add_css_class("hc-open"),
                Some(root) => root.remove_css_class("hc-open"),
                None => {}
            }
        }
    };
    show(&head, open);
    let turn_key = turn.id.clone();
    let on_toggled = Rc::clone(&env.callbacks.on_activity_toggled);
    head.connect_clicked(move |head| {
        let open = !body.reveals_child();
        // A revealer that cannot be seen opens without a motion
        body.set_visible(true);
        body.set_reveal_child(open);
        fit(&body);
        show(head, open);
        on_toggled(turn_key.clone(), has_prose, open);
    });
    Some(root)
}

/// What was done, or a question with its answer.
fn build_step(note: &StatusNote) -> gtk4::Box {
    let words = &copy::shared().turn;
    let answer = note.answer.as_deref().map(str::trim);
    let answer = answer.filter(|answer| !answer.is_empty());
    let row = gtk4::Box::builder().spacing(8).build();
    let mark: gtk4::Widget = if answer.is_some() {
        SignIcon::new(Sign::Check, 12).upcast()
    } else {
        let dot = gtk4::Box::builder().halign(gtk4::Align::Center);
        dot.css_classes(["hc-step-dot"]).build().upcast()
    };
    mark.set_valign(gtk4::Align::Start);
    row.append(&mark);
    let label = gtk4::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .selectable(true)
        .build();
    if let Some(answer) = answer {
        let answer = match answer {
            "yes" => &words.yes,
            "no" => &words.no,
            other => other,
        };
        label.set_markup(&format!(
            "{} <b>{}</b>",
            glib::markup_escape_text(&note.text),
            glib::markup_escape_text(answer)
        ));
    } else {
        label.set_label(&note.text);
    }
    row.append(&label);
    row
}

/// How long the work has gone on, which goes on counting.
fn build_clock(since_ms: i64) -> gtk4::Label {
    let text = move || {
        let secs = (store::unix_timestamp_ms() - since_ms).max(0) / 1000;
        copy::shared().time.elapsed(secs as u64)
    };
    let clock = gtk4::Label::builder()
        .label(text())
        .css_classes(["hc-steps-clock"])
        .build();
    let weak = clock.downgrade();
    glib::timeout_add_seconds_local(1, move || {
        let Some(clock) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        clock.set_label(&text());
        glib::ControlFlow::Continue
    });
    clock
}

/// A question of more letters is set smaller.
const LONG_QUESTION: usize = 110;

pub fn question_classes(class: &'static str, question: &str) -> Vec<&'static str> {
    let is_long = question.chars().count() > LONG_QUESTION;
    if is_long {
        vec![class, "hc-long"]
    } else {
        vec![class]
    }
}

fn build_pending_question_card(
    asked: &PendingQuestion,
    conversation: u64,
    callbacks: &ViewCallbacks,
) -> gtk4::Box {
    let words = &copy::shared().turn;
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["hc-question-card"])
        .build();
    card.append(
        &gtk4::Label::builder()
            .label(&words.needs_input)
            .xalign(0.0)
            .css_classes(["hc-question-label"])
            .build(),
    );
    card.append(
        &gtk4::Label::builder()
            .label(&asked.question)
            .xalign(0.0)
            .wrap(true)
            .selectable(true)
            .css_classes(question_classes("hc-question-text", &asked.question))
            .build(),
    );
    // Any other answer is typed below, where the composer says so
    if asked.kind == QuestionKind::YesNo {
        let on_answer = Rc::clone(&callbacks.on_answer_question);
        let (both, _) = build_yes_no(true, move |answer| on_answer(conversation, answer));
        both.add_css_class("hc-question-answers");
        card.append(&both);
    }
    card
}

/// Yes with two parts of the room and no with one. `large` also has the keys on
/// them, which answer the conversation that is open.
pub fn build_yes_no(
    large: bool,
    on_answer: impl Fn(String) + 'static,
) -> (gtk4::Grid, Vec<gtk4::Button>) {
    let words = &copy::shared().turn;
    let on_answer = Rc::new(on_answer);
    let both = gtk4::Grid::builder()
        .column_spacing(8)
        .column_homogeneous(true)
        .build();
    let mut buttons = Vec::new();
    for (column, wide, answer, key, class) in [
        (0, 2, &words.yes, "Alt+1", "hc-yes"),
        (2, 1, &words.no, "Alt+2", "hc-no"),
    ] {
        let line = gtk4::Box::builder()
            .spacing(10)
            .halign(gtk4::Align::Center)
            .build();
        line.append(&gtk4::Label::new(Some(answer)));
        if large {
            line.append(
                &gtk4::Label::builder()
                    .label(key)
                    .valign(gtk4::Align::Center)
                    .css_classes(["hc-answer-key"])
                    .build(),
            );
        }
        let button = gtk4::Button::builder()
            .child(&line)
            .focusable(false)
            .hexpand(true)
            .css_classes(["hc-answer", class])
            .build();
        if large {
            button.add_css_class("hc-answer-wide");
        }
        let (on_answer, answer) = (Rc::clone(&on_answer), answer.clone());
        button.connect_clicked(move |_| on_answer(answer.clone()));
        both.attach(&button, column, 0, wide, 1);
        buttons.push(button);
    }
    (both, buttons)
}

/// A way to take the answer along.
fn build_turn_foot(turn: &ViewerTurn, callbacks: &ViewCallbacks) -> gtk4::Box {
    let words = &copy::shared().action;
    let foot = gtk4::Box::builder().css_classes(["hc-turn-foot"]).build();
    let copy = gtk4::Button::builder()
        .child(&SignIcon::new(Sign::Copy, 20))
        .focusable(false)
        .tooltip_text(&words.copy)
        .css_classes(["hc-round"])
        .build();
    copy.update_property(&[gtk4::accessible::Property::Label(&words.copy)]);
    let (on_copy, answer) = (Rc::clone(&callbacks.on_copy_answer), turn.markdown.clone());
    copy.connect_clicked(move |_| on_copy(answer.clone()));
    foot.append(&copy);
    foot
}

/// `14:05` for today, and the day before it for any other.
fn short_time(at: &str, today: &str) -> String {
    let at = at.trim();
    let Some((date, time)) = at.split_once(' ') else {
        return at.to_string();
    };
    let time = time.get(..5).unwrap_or(time);
    if date == today {
        return time.to_string();
    }
    format!("{} · {time}", copy::shared().time.day(date, today))
}

/// Of a turn, for the curious.
fn turn_info(turn: &ViewerTurn) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.extend(turn.turn_id.map(|id| format!("#{id}")));
    let now = store::format_local_timestamp(store::unix_timestamp_ms());
    let today = now.get(..10).unwrap_or_default();
    parts.push(short_time(&turn.created_at, today));
    for part in [&turn.profile, &turn.lane, &turn.origin, &turn.status] {
        parts.push(part.trim().replace('_', " "));
    }
    parts.extend(turn.duration_ms.map(format_duration_ms));
    if turn.word_count > 0 {
        parts.push(format!("{} words", turn.word_count));
    }
    parts.retain(|part| !part.is_empty());
    parts.join(" · ")
}

/// How a turn ended, if not with an answer.
fn append_turn_status_banners(card: &gtk4::Box, turn: &ViewerTurn) {
    let words = &copy::shared().turn;
    match turn.status.as_str() {
        "failed" => {
            let why = turn
                .error_message
                .as_deref()
                .or(turn.fail_reason.as_deref())
                .unwrap_or(&words.failed_detail);
            append_ending(card, &words.failed, why);
        }
        "cancelled" => append_ending(card, &words.cancelled, ""),
        "suppressed" => {
            let token = turn.suppressed_token.as_deref().unwrap_or_default();
            append_ending(card, &format!("Suppressed {token}"), "");
        }
        _ => {}
    }
    if !turn.denied.is_empty() {
        append_ending(card, &words.refused, &turn.denied.join("\n"));
    }
}

/// `how` in the place of an answer, and below it what went wrong.
fn append_ending(card: &gtk4::Box, how: &str, problem: &str) {
    for (line, class) in [(how, "hc-ending"), (problem, "hc-problem")] {
        if !line.trim().is_empty() {
            card.append(
                &gtk4::Label::builder()
                    .label(line.trim())
                    .xalign(0.0)
                    .wrap(true)
                    .wrap_mode(pango::WrapMode::WordChar)
                    .selectable(true)
                    .css_classes([class])
                    .build(),
            );
        }
    }
}

pub fn live_turn_to_viewer_turn(
    live: &LiveTurnView,
    base: Option<&ViewerTurn>,
    drop_cap: bool,
) -> ViewerTurn {
    let id = live
        .turn_id
        .map(|n| n.to_string())
        .or_else(|| base.map(|b| b.id.clone()))
        .unwrap_or_else(|| "live".to_string());
    let word_count = live.markdown.split_whitespace().count();
    ViewerTurn {
        id,
        turn_id: live.turn_id.or_else(|| base.and_then(|b| b.turn_id)),
        conversation_id: live
            .conversation_id
            .or_else(|| base.and_then(|b| b.conversation_id)),
        prompt: if !live.prompt.is_empty() {
            live.prompt.clone()
        } else {
            base.map(|b| b.prompt.clone()).unwrap_or_default()
        },
        hide_prompt: live.hide_prompt,
        badge: if !live.profile.is_empty() {
            live.profile.clone()
        } else {
            "default".to_string()
        },
        profile: live.profile.clone(),
        lane: base
            .map(|b| b.lane.clone())
            .unwrap_or_else(|| "thread".to_string()),
        origin: base
            .map(|b| b.origin.clone())
            .unwrap_or_else(|| "typed".to_string()),
        status: if live.status.is_empty() {
            "running".to_string()
        } else {
            live.status.clone()
        },
        error_message: None,
        fail_reason: None,
        suppressed_token: None,
        schedule_id: base.and_then(|b| b.schedule_id),
        schedule_name: base.and_then(|b| b.schedule_name.clone()),
        project_slug: live
            .project_slug
            .clone()
            .or_else(|| base.and_then(|b| b.project_slug.clone())),
        created_at: if !live.created_at.is_empty() {
            live.created_at.clone()
        } else {
            base.map(|b| b.created_at.clone()).unwrap_or_default()
        },
        duration_ms: None,
        reading_time: String::new(),
        word_count,
        denied: Vec::new(),
        widgets: live.widgets.clone(),
        status_notes: live.status_notes.clone(),
        pending_question: live.pending_question.clone(),
        tool_icons: Vec::new(),
        markdown: live.markdown.clone(),
        html: String::new(),
        segments: None,
        is_morning_brief: base.is_some_and(|b| b.is_morning_brief),
        drop_cap_hint: drop_cap,
        hidden: false,
    }
}

fn format_duration_ms(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        let secs = ms / 1000;
        format!("{}m {}s", secs / 60, secs % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(id: u64) -> ViewerTurn {
        let live = LiveTurnView {
            turn_id: Some(id),
            ..LiveTurnView::begin(String::new(), false)
        };
        live_turn_to_viewer_turn(&live, None, false)
    }

    #[test]
    fn a_message_that_the_answer_takes_in_stays_below_it() {
        let live = LiveTurnView {
            turn_id: Some(4),
            queued_messages: vec![InboxMessage {
                at_ms: 0,
                from: "user".to_string(),
                text: "And back?".to_string(),
                turn_id: Some(5),
            }],
            ..LiveTurnView::begin("Trains".to_string(), false)
        };
        let removed = |taken_in| StreamUiEvent::InboxRemoved {
            conversation_id: 1,
            turn_id: 5,
            taken_in,
        };
        assert!(live.taken_in(&removed(false)).is_none());
        let message = live.taken_in(&removed(true)).unwrap();
        assert_eq!(message.prompt, "And back?");
        assert!(!message.is_active());

        let mut turns = vec![turn(1)];
        put_turn(&mut turns, message);
        put_turn(&mut turns, turn(4));
        put_turn(&mut turns, turn(5));
        let ids: Vec<_> = turns.iter().map(|turn| turn.turn_id).collect();
        assert_eq!(ids, [Some(1), Some(4), Some(5)]);
    }
}
