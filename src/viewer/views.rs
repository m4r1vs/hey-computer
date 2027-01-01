//! Centered M3 Expressive views for `hey-computer-viewer`:
//!
//! - [`ClampBin`]: responsive centered container (`max-width: 760px`)
//! - Thread View (turn cards, live streaming, auto-collapsing activity log,
//!   pending question card, status banners, queued inbox)

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use gtk4::{glib, pango, prelude::*, subclass::prelude::*};
use hey_computer::copy;
use hey_computer::protocol::{
    InboxMessage, PendingQuestion, QuestionKind, StatusNote, StatusNoteKind, WidgetSpec,
};
use markdown_reformed_gtk4::{FindMatch, RenderSession};

use super::cards::CardCallbacks;
use super::loader::ViewerTurn;
use super::markdown_view::{
    CardStateMap, MarkdownTurnContext, MarkdownViewCallbacks, RemarkableButtonRegistry, clear_box,
    render_turn_markdown_and_cards,
};
use super::motion::{self, Spring, lerp};
use super::palette::WallpaperPalette;
use super::state::ViewerUiState;

/* --------------------------------------------------------------------------
Responsive Centered Reading-Column ClampBin (max-width: 760px)
-------------------------------------------------------------------------- */

mod clamp_imp {
    use super::*;

    #[derive(Default)]
    pub struct ClampBin {
        pub(super) max_width: Cell<i32>,
        pub(super) child: RefCell<Option<gtk4::Widget>>,
        /// How far the content has come in.
        pub(super) slide: Cell<Option<Spring>>,
        pub(super) running: Cell<bool>,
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

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let Some(child) = self.child.borrow().clone() else {
                return;
            };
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
                let off = lerp(SLIDE, 0.0, way) as f32;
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
        self.queue_draw();
        motion::animate(self, &imp.running, |bin, dt| {
            let imp = bin.imp();
            let moving = imp.slide.get().is_some_and(|mut spring| {
                let moving = spring.step(dt);
                imp.slide.set(Some(spring));
                moving
            });
            imp.running.set(moving);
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
    pub on_copy_turn_id: Rc<dyn Fn(Option<u64>, Option<u64>)>,
    pub on_cancel_thread: Rc<dyn Fn(u64)>,
    pub on_answer_question: Rc<dyn Fn(u64, String)>,
    pub on_focus_composer: Rc<dyn Fn()>,
    pub on_activity_toggled: Rc<dyn Fn(String, bool, bool)>,
    pub card_callbacks: CardCallbacks,
    pub md_callbacks: MarkdownViewCallbacks,
}

pub struct ViewRenderEnv<'a> {
    pub ui: &'a ViewerUiState,
    pub live_turn: Option<&'a LiveTurnView>,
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

pub fn render_thread_view(container: &gtk4::Box, env: &ViewRenderEnv<'_>) -> ViewRenderResult {
    clear_box(container);
    let mut result = ViewRenderResult::default();
    let thread = &env.ui.thread;

    // Build effective turns list, replacing a stale in-progress turn with live stream state.
    let mut display_turns: Vec<(ViewerTurn, bool, Option<String>, Vec<InboxMessage>)> = Vec::new();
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
                live.progress.clone(),
                live.queued_messages.clone(),
            ));
        } else {
            let is_active = matches!(
                turn.status.as_str(),
                "running" | "queued" | "needs_attention" | "waiting_coding"
            );
            display_turns.push((turn.clone(), is_active, None, Vec::new()));
        }
    }
    if let Some(live) = env.live_turn
        && !live_consumed
    {
        display_turns.push((
            live_turn_to_viewer_turn(live, None, env.ui.drop_cap_enabled),
            true,
            live.progress.clone(),
            live.queued_messages.clone(),
        ));
    }

    let plain_turns: Vec<ViewerTurn> = display_turns.iter().map(|(t, _, _, _)| t.clone()).collect();
    let superseded = super::state::superseded_card_keys(&plain_turns);
    let mut find_offset = 0usize;

    for (idx, (turn, is_live, progress, queued_inbox)) in display_turns.iter().enumerate() {
        let drop_cap = idx == 0 && (turn.is_morning_brief || env.ui.drop_cap_enabled);
        let (card, session) = render_turn_card(
            turn,
            *is_live,
            progress.as_deref(),
            queued_inbox,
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

    result
}

#[allow(clippy::too_many_arguments)]
fn render_turn_card(
    turn: &ViewerTurn,
    is_live: bool,
    progress_text: Option<&str>,
    queued_inbox: &[InboxMessage],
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
    let queued_opt: &[String] = runtime
        .map(|rt| rt.queued_optimistic.as_slice())
        .unwrap_or(&[]);

    // 1. Meta header
    let meta = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .css_classes(["hc-turn-meta"])
        .build();

    if !turn.created_at.trim().is_empty() {
        meta.append(
            &gtk4::Label::builder()
                .label(&turn.created_at)
                .css_classes(["hc-meta-text"])
                .build(),
        );
    }

    if let Some(tid) = turn.turn_id {
        let cid = turn.conversation_id;
        let id_btn = gtk4::Button::builder()
            .label(format!("#{tid}"))
            .css_classes(["hc-id-chip"])
            .focusable(false)
            .tooltip_text("Copy turn reference")
            .build();
        let cb = Rc::clone(&env.callbacks.on_copy_turn_id);
        id_btn.connect_clicked(move |_| cb(cid, Some(tid)));
        meta.append(&id_btn);
    }

    let meta_spacer = gtk4::Box::builder().hexpand(true).build();
    meta.append(&meta_spacer);

    if is_live {
        meta.append(
            &gtk4::Label::builder()
                .label("●")
                .css_classes(["hc-stream-dot"])
                .build(),
        );
        let status_lbl = progress_text
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| live_status_copy(&turn.status));
        meta.append(
            &gtk4::Label::builder()
                .label(&status_lbl)
                .ellipsize(pango::EllipsizeMode::End)
                .max_width_chars(34)
                .css_classes(["hc-meta-text"])
                .build(),
        );
        if let Some(conv_id) = turn
            .conversation_id
            .or(turn.turn_id)
            .or(env.ui.thread.active_conversation_id)
        {
            let cancel_btn = gtk4::Button::builder()
                .label("Cancel")
                .css_classes(["hc-pill-btn", "hc-danger"])
                .focusable(false)
                .tooltip_text("Cancel running request (Esc never cancels)")
                .build();
            let cb = Rc::clone(&env.callbacks.on_cancel_thread);
            cancel_btn.connect_clicked(move |_| cb(conv_id));
            meta.append(&cancel_btn);
        }
    }

    card.append(&meta);

    // 2. Prompt pill
    if !turn.hide_prompt && !turn.prompt.trim().is_empty() {
        let prompt_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["hc-turn-prompt"])
            .build();
        prompt_box.append(
            &gtk4::Label::builder()
                .label(turn.prompt.trim())
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .selectable(true)
                .build(),
        );
        card.append(&prompt_box);
    }

    // 3. Toggleable Turn Info strip (`I`)
    if env.ui.show_turn_info {
        let mut parts = Vec::new();
        if !turn.profile.trim().is_empty() {
            parts.push(format!("profile={}", turn.profile));
        }
        if !turn.lane.trim().is_empty() {
            parts.push(format!("lane={}", turn.lane));
        }
        if !turn.origin.trim().is_empty() {
            parts.push(format!("origin={}", turn.origin));
        }
        parts.push(format!("status={}", turn.status));
        if let Some(ms) = turn.duration_ms {
            parts.push(format!("duration={}", format_duration_ms(ms)));
        }
        if turn.word_count > 0 {
            if !turn.reading_time.is_empty() {
                parts.push(format!("{} ({} words)", turn.reading_time, turn.word_count));
            } else {
                parts.push(format!("{} words", turn.word_count));
            }
        }
        if !turn.denied.is_empty() {
            parts.push(format!("denied=[{}]", turn.denied.join(", ")));
        }
        if let Some(pal) = env.palette {
            parts.push(format!("wallpaper={}", pal.primary_hex));
        }
        let strip = gtk4::Label::builder()
            .label(parts.join(" · "))
            .xalign(0.0)
            .wrap(true)
            .selectable(true)
            .css_classes(["hc-turn-info-strip"])
            .build();
        card.append(&strip);
    }

    // 4. Auto-collapsing Activity Log (`turn-activity-log`)
    let has_activity = !turn.status_notes.is_empty()
        || (is_live && progress_text.is_some_and(|p| !p.trim().is_empty()));
    if has_activity {
        let has_prose = !turn.markdown.trim().is_empty();
        let default_open = is_live && !has_prose;
        let expanded = runtime
            .and_then(|rt| rt.activity_override)
            .and_then(|(phase, user_open)| (phase == has_prose).then_some(user_open))
            .unwrap_or(default_open);

        let step_count = turn.status_notes.len();
        let c = &copy::shared().turn;
        let count_lbl = if step_count == 1 {
            c.one_step.clone()
        } else if step_count > 1 {
            c.steps.replace("{n}", &step_count.to_string())
        } else {
            c.thinking.clone()
        };
        let latest_text = turn
            .status_notes
            .last()
            .map(|n| n.text.as_str())
            .or(progress_text)
            .unwrap_or("");
        let header_text = if latest_text.trim().is_empty() {
            count_lbl
        } else {
            format!("{count_lbl} · {}", latest_text.trim())
        };

        let log_body = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(3)
            .margin_top(6)
            .build();
        for note in &turn.status_notes {
            log_body.append(&build_activity_note_row(note));
        }
        if turn.status_notes.is_empty()
            && let Some(prog) = progress_text.filter(|s| !s.trim().is_empty())
        {
            log_body.append(
                &gtk4::Label::builder()
                    .label(format!("• {prog}"))
                    .xalign(0.0)
                    .wrap(true)
                    .css_classes(["hc-activity-item"])
                    .build(),
            );
        }

        let head_lbl = gtk4::Label::builder()
            .label(&header_text)
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["hc-activity-head"])
            .build();
        let expander = gtk4::Expander::builder()
            .label_widget(&head_lbl)
            .child(&log_body)
            .expanded(expanded)
            .css_classes(["hc-activity-log"])
            .build();

        let turn_key = turn.id.clone();
        let on_toggled = Rc::clone(&env.callbacks.on_activity_toggled);
        expander.connect_expanded_notify(move |exp| {
            on_toggled(turn_key.clone(), has_prose, exp.is_expanded());
        });
        card.append(&expander);
    }

    // 5. Pending Question Card
    if let Some(ref pq) = turn.pending_question
        && (is_live || turn.status == "needs_attention")
    {
        let conv_id = turn
            .conversation_id
            .or(turn.turn_id)
            .or(env.ui.thread.active_conversation_id)
            .unwrap_or(0);
        card.append(&build_pending_question_card(pq, conv_id, env.callbacks));
    }

    // 6. Markdown + Inline Cards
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

    // 7. Status callout banners
    append_turn_status_banners(&card, turn);

    // 8. Queued follow-up inbox
    if !queued_inbox.is_empty() || !queued_opt.is_empty() {
        let qbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .css_classes(["hc-queued-box"])
            .build();
        qbox.append(
            &gtk4::Label::builder()
                .label("QUEUED FOLLOW-UPS")
                .xalign(0.0)
                .css_classes(["hc-card-section-title"])
                .build(),
        );
        for msg in queued_inbox {
            qbox.append(
                &gtk4::Label::builder()
                    .label(format!("• [{}] {}", msg.from, msg.text))
                    .xalign(0.0)
                    .wrap(true)
                    .build(),
            );
        }
        for text in queued_opt {
            qbox.append(
                &gtk4::Label::builder()
                    .label(format!("• {text}"))
                    .xalign(0.0)
                    .wrap(true)
                    .build(),
            );
        }
        card.append(&qbox);
    }

    (card, session)
}

fn build_activity_note_row(note: &StatusNote) -> gtk4::Box {
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(2)
        .css_classes(["hc-activity-item"])
        .build();
    let prefix = match note.kind {
        StatusNoteKind::Status => "•",
        StatusNoteKind::Narration => "›",
        StatusNoteKind::Question => "?",
    };
    row.append(
        &gtk4::Label::builder()
            .label(format!("{prefix} {}", note.text))
            .xalign(0.0)
            .wrap(true)
            .selectable(true)
            .build(),
    );
    if let Some(ref ans) = note.answer
        && !ans.trim().is_empty()
    {
        row.append(
            &gtk4::Label::builder()
                .label(format!("  ↳ {ans}"))
                .xalign(0.0)
                .wrap(true)
                .css_classes(["hc-meta-text"])
                .build(),
        );
    }
    row
}

fn build_pending_question_card(
    pq: &PendingQuestion,
    conv_id: u64,
    callbacks: &ViewCallbacks,
) -> gtk4::Box {
    let c = &copy::shared().turn;
    let qcard = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .css_classes(["hc-question-card"])
        .build();
    qcard.append(
        &gtk4::Label::builder()
            .label(&c.needs_input)
            .xalign(0.0)
            .css_classes(["hc-question-kicker"])
            .build(),
    );
    qcard.append(
        &gtk4::Label::builder()
            .label(&pq.question)
            .xalign(0.0)
            .wrap(true)
            .selectable(true)
            .css_classes(["hc-question-text"])
            .build(),
    );

    let actions = gtk4::Box::builder().spacing(8).margin_top(4).build();
    match pq.kind {
        QuestionKind::YesNo => {
            let yes_btn = gtk4::Button::builder()
                .label(&c.yes)
                .css_classes(["hc-pill-btn", "hc-primary-filled"])
                .focusable(false)
                .build();
            {
                let cb = Rc::clone(&callbacks.on_answer_question);
                let ans = c.yes.clone();
                yes_btn.connect_clicked(move |_| cb(conv_id, ans.clone()));
            }
            let no_btn = gtk4::Button::builder()
                .label(&c.no)
                .css_classes(["hc-pill-btn"])
                .focusable(false)
                .build();
            {
                let cb = Rc::clone(&callbacks.on_answer_question);
                let ans = c.no.clone();
                no_btn.connect_clicked(move |_| cb(conv_id, ans.clone()));
            }
            actions.append(&yes_btn);
            actions.append(&no_btn);
            actions.append(
                &gtk4::Label::builder()
                    .label(&c.other_answer_hint)
                    .css_classes(["hc-meta-text"])
                    .build(),
            );
        }
        QuestionKind::Open => {
            let reply_btn = gtk4::Button::builder()
                .label(&c.answer_hint)
                .css_classes(["hc-pill-btn", "hc-primary-filled"])
                .focusable(false)
                .build();
            let cb = Rc::clone(&callbacks.on_focus_composer);
            reply_btn.connect_clicked(move |_| cb());
            actions.append(&reply_btn);
        }
    }
    qcard.append(&actions);
    qcard
}

fn append_turn_status_banners(card: &gtk4::Box, turn: &ViewerTurn) {
    let c = &copy::shared().turn;
    match turn.status.as_str() {
        "failed" => {
            let detail = turn
                .error_message
                .as_deref()
                .or(turn.fail_reason.as_deref())
                .unwrap_or(&c.failed_detail);
            card.append(&status_banner(&format!("{}: {detail}", c.failed), true));
        }
        "cancelled" => {
            card.append(&status_banner(&c.cancelled, false));
        }
        "suppressed" => {
            let tok = turn.suppressed_token.as_deref().unwrap_or("suppressed");
            card.append(&status_banner(&format!("Suppressed ({tok})"), false));
        }
        "waiting_coding" => {
            card.append(&status_banner(&c.waiting_for_coding, false));
        }
        "queued" => {
            card.append(&status_banner(&c.queued, false));
        }
        _ => {}
    }

    if !turn.denied.is_empty() {
        card.append(&status_banner(
            &format!("{}: {}", c.refused, turn.denied.join(", ")),
            true,
        ));
    }
}

fn status_banner(text: &str, is_error: bool) -> gtk4::Label {
    let classes: &[&str] = if is_error {
        &["hc-status-banner", "hc-error"]
    } else {
        &["hc-status-banner"]
    };
    gtk4::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .selectable(true)
        .css_classes(classes)
        .build()
}

fn live_turn_to_viewer_turn(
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

fn live_status_copy(status: &str) -> String {
    let c = &copy::shared().turn;
    match status {
        "needs_attention" => c.waiting_for_input.clone(),
        "waiting_coding" => c.waiting_for_coding.clone(),
        "queued" => c.queued.clone(),
        _ => c.streaming.clone(),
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
