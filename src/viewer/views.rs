//! Centered M3 Expressive views for `hey-computer-viewer`:
//!
//! - [`ClampBin`]: responsive centered container (`max-width: 760px`)
//! - Thread View (empty state, project breadcrumb, turn cards, live streaming,
//!   auto-collapsing activity log, pending question card, status banners, queued inbox)
//! - Schedules Overview & Schedule Inspector (6-cell meta grid, collapsible
//!   prompt/script expanders, recent runs, latest output turn card)
//! - Projects Overview & Project Detail (status dropdown, pin, Obsidian link,
//!   Hub Note Markdown, expandable Linked Page Previews, Project Memory editor,
//!   Agent Config strip, Coding Sessions with Takeover/Handback, Project Conversations)

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use gtk4::{glib, pango, prelude::*, subclass::prelude::*};
use hey_computer::copy;
use hey_computer::projects::ProjectStatus;
use hey_computer::protocol::{
    InboxMessage, PendingQuestion, QuestionKind, StatusNote, StatusNoteKind, WidgetSpec,
};
use hey_computer::store::{CodingSessionOwner, CodingSessionStatus};
use markdown_reformed_gtk4::{FindMatch, RenderSession};

use super::cards::CardCallbacks;
use super::loader::{
    ViewerProjectDetail, ViewerProjectSummary, ViewerScheduleDetail, ViewerScheduleSummary,
    ViewerTurn,
};
use super::markdown_view::{
    CardStateMap, MarkdownTurnContext, MarkdownViewCallbacks, PlainMarkdownContext,
    RemarkableButtonRegistry, clear_box, render_plain_markdown, render_turn_markdown_and_cards,
};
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
    }
}

glib::wrapper! {
    pub struct ClampBin(ObjectSubclass<clamp_imp::ClampBin>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl ClampBin {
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
/// text selection copy (`y`), jump-to-turn, and Project Memory `Ctrl+S`.
#[derive(Default)]
pub struct ViewRenderResult {
    pub find_matches: Vec<FindMatch>,
    pub footnote_targets: HashMap<String, gtk4::Widget>,
    pub selectable_labels: Vec<gtk4::Label>,
    pub turn_widgets: Vec<(Option<u64>, gtk4::Widget)>,
    pub project_memory_editor: Option<(String, gtk4::TextView)>,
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

pub type ProjectMetaCallback = Rc<dyn Fn(String, Option<ProjectStatus>, Option<bool>)>;

#[derive(Clone)]
pub struct ViewCallbacks {
    pub on_open_project: Rc<dyn Fn(String)>,
    pub on_untag_project: Rc<dyn Fn()>,
    pub on_open_projects_overview: Rc<dyn Fn()>,
    pub on_toggle_projects_scope: Rc<dyn Fn()>,
    pub on_refresh_projects: Rc<dyn Fn()>,
    pub on_update_project_meta: ProjectMetaCallback,
    pub on_open_obsidian: Rc<dyn Fn(String)>,
    pub on_toggle_subpage_preview: Rc<dyn Fn(String, String)>,
    pub on_save_project_memory: Rc<dyn Fn(String, String)>,
    pub on_ask_in_project: Rc<dyn Fn(String)>,
    pub on_coding_takeover: Rc<dyn Fn(String)>,
    pub on_coding_handback: Rc<dyn Fn(String)>,
    pub on_open_schedules_overview: Rc<dyn Fn()>,
    pub on_open_schedule: Rc<dyn Fn(String)>,
    pub on_refresh_schedules: Rc<dyn Fn()>,
    pub on_schedule_action: Rc<dyn Fn(String, String)>,
    pub on_back_to_chat: Rc<dyn Fn()>,
    pub on_open_turn: Rc<dyn Fn(u64)>,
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

    // Project breadcrumb banner
    if let Some(slug) = thread
        .project_slug
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        let banner = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["hc-project-banner"])
            .build();
        let proj_btn = gtk4::Button::builder()
            .label(format!("← Project: {slug}"))
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .build();
        {
            let cb = Rc::clone(&env.callbacks.on_open_project);
            let s = slug.to_string();
            proj_btn.connect_clicked(move |_| cb(s.clone()));
        }
        let spacer = gtk4::Box::builder().hexpand(true).build();
        let untag_btn = gtk4::Button::builder()
            .label("Untag")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .build();
        {
            let cb = Rc::clone(&env.callbacks.on_untag_project);
            untag_btn.connect_clicked(move |_| cb());
        }
        banner.append(&proj_btn);
        banner.append(&spacer);
        banner.append(&untag_btn);
        container.append(&banner);
    }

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

    if display_turns.is_empty() {
        let empty = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .halign(gtk4::Align::Center)
            .css_classes(["hc-empty-state"])
            .build();
        let c = copy::shared();
        empty.append(
            &gtk4::Label::builder()
                .label(&c.brand.app)
                .css_classes(["hc-empty-title"])
                .build(),
        );
        empty.append(
            &gtk4::Label::builder()
                .label(&c.ask.empty_subtitle)
                .css_classes(["hc-empty-sub"])
                .build(),
        );
        container.append(&empty);
        return result;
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

    if let Some(ref sname) = turn.schedule_name
        && !sname.trim().is_empty()
    {
        let sched_btn = gtk4::Button::builder()
            .label(format!("⟳ {sname}"))
            .css_classes(["hc-id-chip"])
            .focusable(false)
            .tooltip_text("Open Schedule Inspector")
            .build();
        let cb = Rc::clone(&env.callbacks.on_open_schedule);
        let target = sname.clone();
        sched_btn.connect_clicked(move |_| cb(target.clone()));
        meta.append(&sched_btn);
    }

    if let Some(ref pslug) = turn.project_slug
        && !pslug.trim().is_empty()
    {
        let proj_btn = gtk4::Button::builder()
            .label(format!("[{pslug}]"))
            .css_classes(["hc-id-chip"])
            .focusable(false)
            .tooltip_text("Open Project")
            .build();
        let cb = Rc::clone(&env.callbacks.on_open_project);
        let slug = pslug.clone();
        proj_btn.connect_clicked(move |_| cb(slug.clone()));
        meta.append(&proj_btn);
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
                .focusable(false)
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

/* --------------------------------------------------------------------------
Schedules Overview & Schedule Inspector
-------------------------------------------------------------------------- */

pub fn render_schedules_overview(
    container: &gtk4::Box,
    schedules: &[ViewerScheduleSummary],
    callbacks: &ViewCallbacks,
) -> ViewRenderResult {
    clear_box(container);
    let total = schedules.len();
    let active = schedules.iter().filter(|s| s.enabled).count();
    let running = schedules.iter().filter(|s| s.running).count();

    let head = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .margin_bottom(14)
        .build();
    head.append(
        &gtk4::Label::builder()
            .label(&copy::shared().sections.schedules)
            .css_classes(["hc-overview-title"])
            .build(),
    );
    head.append(
        &gtk4::Label::builder()
            .label(format!(
                "{total} total · {active} active · {running} running"
            ))
            .css_classes(["hc-meta-text"])
            .hexpand(true)
            .xalign(0.0)
            .build(),
    );
    let refresh_btn = gtk4::Button::builder()
        .label("↻ Refresh")
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&callbacks.on_refresh_schedules);
        refresh_btn.connect_clicked(move |_| cb());
    }
    let back_btn = gtk4::Button::builder()
        .label("Back to Chat")
        .css_classes(["hc-pill-btn", "hc-accent"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&callbacks.on_back_to_chat);
        back_btn.connect_clicked(move |_| cb());
    }
    head.append(&refresh_btn);
    head.append(&back_btn);
    container.append(&head);

    if schedules.is_empty() {
        container.append(
            &gtk4::Label::builder()
                .label(&copy::shared().empty.schedules)
                .margin_top(36)
                .css_classes(["hc-empty-sub"])
                .build(),
        );
        return ViewRenderResult::default();
    }

    for sched in schedules {
        container.append(&build_schedule_overview_card(sched, callbacks));
    }
    ViewRenderResult::default()
}

fn build_schedule_overview_card(
    sched: &ViewerScheduleSummary,
    callbacks: &ViewCallbacks,
) -> gtk4::Box {
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .css_classes(["hc-overview-card"])
        .build();

    let top = gtk4::Box::builder().spacing(8).build();
    top.append(
        &gtk4::Label::builder()
            .label(&sched.title)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["hc-overview-title"])
            .build(),
    );
    top.append(
        &gtk4::Label::builder()
            .label(&sched.name)
            .css_classes(["hc-id-chip"])
            .build(),
    );
    top.append(
        &gtk4::Label::builder()
            .label(&sched.status)
            .css_classes(["hc-card-badge", schedule_tone(&sched.status)])
            .build(),
    );
    if sched.managed {
        top.append(
            &gtk4::Label::builder()
                .label("managed")
                .css_classes(["hc-card-badge"])
                .build(),
        );
    }
    card.append(&top);

    // 4-cell meta grid
    let grid = gtk4::Grid::builder()
        .column_spacing(8)
        .row_spacing(8)
        .column_homogeneous(true)
        .build();
    grid.attach(
        &meta_cell(
            "SCHEDULE",
            &format!("{} ({})", sched.human_schedule, sched.schedule_spec),
        ),
        0,
        0,
        1,
        1,
    );
    grid.attach(
        &meta_cell("NEXT RUN", sched.next_run_local.as_deref().unwrap_or("—")),
        1,
        0,
        1,
        1,
    );
    let last_run_str = match (&sched.last_run_local, &sched.last_status) {
        (Some(ts), Some(st)) => format!("{ts} ({st})"),
        (Some(ts), None) => ts.clone(),
        _ => "Never".to_string(),
    };
    grid.attach(&meta_cell("LAST RUN", &last_run_str), 0, 1, 1, 1);
    let prof = if sched.profile.trim().is_empty() {
        "default"
    } else {
        sched.profile.as_str()
    };
    grid.attach(
        &meta_cell(
            "MODE & RUNS",
            &format!("{} · {} · {} runs", sched.mode, prof, sched.run_count),
        ),
        1,
        1,
        1,
        1,
    );
    card.append(&grid);

    if let Some(ref err) = sched.last_error
        && !err.trim().is_empty()
    {
        card.append(&status_banner(err, true));
    }

    // Actions row
    let actions = gtk4::Box::builder().spacing(8).build();
    let inspect_btn = gtk4::Button::builder()
        .label("Inspect")
        .css_classes(["hc-pill-btn", "hc-primary-filled"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&callbacks.on_open_schedule);
        let name = sched.name.clone();
        inspect_btn.connect_clicked(move |_| cb(name.clone()));
    }
    let run_btn = gtk4::Button::builder()
        .label("▶ Run Now")
        .css_classes(["hc-pill-btn", "hc-accent"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&callbacks.on_schedule_action);
        let name = sched.name.clone();
        run_btn.connect_clicked(move |_| cb("run".to_string(), name.clone()));
    }
    let toggle_label = if sched.enabled {
        "⏸ Pause"
    } else {
        "▶ Resume"
    };
    let toggle_action = if sched.enabled { "pause" } else { "resume" };
    let toggle_btn = gtk4::Button::builder()
        .label(toggle_label)
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&callbacks.on_schedule_action);
        let name = sched.name.clone();
        let act = toggle_action.to_string();
        toggle_btn.connect_clicked(move |_| cb(act.clone(), name.clone()));
    }
    actions.append(&inspect_btn);
    actions.append(&run_btn);
    actions.append(&toggle_btn);

    if !sched.managed {
        let spacer = gtk4::Box::builder().hexpand(true).build();
        actions.append(&spacer);
        let del_btn = gtk4::Button::builder()
            .label(&copy::shared().schedules.delete)
            .css_classes(["hc-pill-btn", "hc-danger"])
            .focusable(false)
            .build();
        let cb = Rc::clone(&callbacks.on_schedule_action);
        let name = sched.name.clone();
        del_btn.connect_clicked(move |_| cb("delete".to_string(), name.clone()));
        actions.append(&del_btn);
    }

    card.append(&actions);
    card
}

pub fn render_schedule_inspector(
    container: &gtk4::Box,
    detail: &ViewerScheduleDetail,
    env: &ViewRenderEnv<'_>,
) -> ViewRenderResult {
    clear_box(container);
    let mut result = ViewRenderResult::default();
    let sched = &detail.summary;

    // Navigation bar
    let nav = gtk4::Box::builder().spacing(8).margin_bottom(12).build();
    let all_btn = gtk4::Button::builder()
        .label("← All Schedules")
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&env.callbacks.on_open_schedules_overview);
        all_btn.connect_clicked(move |_| cb());
    }
    let chat_btn = gtk4::Button::builder()
        .label("Back to Chat")
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&env.callbacks.on_back_to_chat);
        chat_btn.connect_clicked(move |_| cb());
    }
    let spacer = gtk4::Box::builder().hexpand(true).build();
    let refresh_btn = gtk4::Button::builder()
        .label("↻ Refresh")
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&env.callbacks.on_open_schedule);
        let target = sched.name.clone();
        refresh_btn.connect_clicked(move |_| cb(target.clone()));
    }
    nav.append(&all_btn);
    nav.append(&chat_btn);
    nav.append(&spacer);
    nav.append(&refresh_btn);
    container.append(&nav);

    // Header & 6-cell meta card
    let header_card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(12)
        .css_classes(["hc-overview-card"])
        .build();

    let top = gtk4::Box::builder().spacing(8).build();
    top.append(
        &gtk4::Label::builder()
            .label(&sched.title)
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["hc-overview-title"])
            .build(),
    );
    top.append(
        &gtk4::Label::builder()
            .label(&sched.name)
            .css_classes(["hc-id-chip"])
            .build(),
    );
    top.append(
        &gtk4::Label::builder()
            .label(&sched.status)
            .css_classes(["hc-card-badge", schedule_tone(&sched.status)])
            .build(),
    );
    if sched.managed {
        top.append(
            &gtk4::Label::builder()
                .label("managed")
                .css_classes(["hc-card-badge"])
                .build(),
        );
    }
    header_card.append(&top);

    let grid = gtk4::Grid::builder()
        .column_spacing(8)
        .row_spacing(8)
        .column_homogeneous(true)
        .build();
    grid.attach(
        &meta_cell(
            "SCHEDULE",
            &format!("{} ({})", sched.human_schedule, sched.schedule_spec),
        ),
        0,
        0,
        1,
        1,
    );
    grid.attach(&meta_cell("MODE", &sched.mode), 1, 0, 1, 1);
    grid.attach(
        &meta_cell(
            "PROFILE",
            if sched.profile.trim().is_empty() {
                "default"
            } else {
                &sched.profile
            },
        ),
        2,
        0,
        1,
        1,
    );
    grid.attach(
        &meta_cell("NEXT RUN", sched.next_run_local.as_deref().unwrap_or("—")),
        0,
        1,
        1,
        1,
    );
    grid.attach(
        &meta_cell(
            "LAST RUN",
            sched.last_run_local.as_deref().unwrap_or("Never"),
        ),
        1,
        1,
        1,
        1,
    );
    let runs_str = format!(
        "{} runs · {} fails{}",
        sched.run_count,
        sched.consecutive_failures,
        detail
            .max_runs
            .map(|m| format!(" (max {m})"))
            .unwrap_or_default()
    );
    grid.attach(&meta_cell("RUNS", &runs_str), 2, 1, 1, 1);
    header_card.append(&grid);

    if let Some(ref err) = sched.last_error
        && !err.trim().is_empty()
    {
        header_card.append(&status_banner(err, true));
    }

    // Actions
    let actions = gtk4::Box::builder().spacing(8).build();
    let run_btn = gtk4::Button::builder()
        .label("▶ Run Now")
        .css_classes(["hc-pill-btn", "hc-primary-filled"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&env.callbacks.on_schedule_action);
        let name = sched.name.clone();
        run_btn.connect_clicked(move |_| cb("run".to_string(), name.clone()));
    }
    let toggle_btn = gtk4::Button::builder()
        .label(if sched.enabled {
            "⏸ Pause"
        } else {
            "▶ Resume"
        })
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&env.callbacks.on_schedule_action);
        let name = sched.name.clone();
        let act = if sched.enabled { "pause" } else { "resume" }.to_string();
        toggle_btn.connect_clicked(move |_| cb(act.clone(), name.clone()));
    }
    actions.append(&run_btn);
    actions.append(&toggle_btn);
    if !sched.managed {
        let sp = gtk4::Box::builder().hexpand(true).build();
        actions.append(&sp);
        let del_btn = gtk4::Button::builder()
            .label(&copy::shared().schedules.delete)
            .css_classes(["hc-pill-btn", "hc-danger"])
            .focusable(false)
            .build();
        let cb = Rc::clone(&env.callbacks.on_schedule_action);
        let name = sched.name.clone();
        del_btn.connect_clicked(move |_| cb("delete".to_string(), name.clone()));
        actions.append(&del_btn);
    }
    header_card.append(&actions);

    if !detail.prompt.trim().is_empty() {
        header_card.append(&collapsible_code_expander("Prompt", &detail.prompt));
    }
    if !detail.script.trim().is_empty() {
        header_card.append(&collapsible_code_expander(
            "Pre-collector Script",
            &detail.script,
        ));
    }

    container.append(&header_card);

    // Recent runs list
    if !detail.recent_runs.is_empty() {
        let runs_card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .css_classes(["hc-overview-card"])
            .build();
        runs_card.append(
            &gtk4::Label::builder()
                .label("RECENT RUNS")
                .xalign(0.0)
                .css_classes(["hc-card-section-title"])
                .build(),
        );
        let len = detail.recent_runs.len();
        for (idx, run) in detail.recent_runs.iter().enumerate() {
            let row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(8)
                .css_classes(["hc-drawer-row"])
                .build();
            if idx == 0 {
                row.add_css_class("hc-row-first");
            }
            if idx + 1 == len {
                row.add_css_class("hc-row-last");
            }
            row.set_cursor_from_name(Some("pointer"));
            row.append(
                &gtk4::Label::builder()
                    .label(format!("#{}", run.turn_id))
                    .css_classes(["hc-id-chip"])
                    .build(),
            );
            row.append(
                &gtk4::Label::builder()
                    .label(&run.status)
                    .css_classes(["hc-card-badge", run_status_tone(&run.status)])
                    .build(),
            );
            row.append(
                &gtk4::Label::builder()
                    .label(&run.headline)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(pango::EllipsizeMode::End)
                    .css_classes(["hc-card-item-title"])
                    .build(),
            );
            if let Some(ms) = run.duration_ms {
                row.append(
                    &gtk4::Label::builder()
                        .label(format_duration_ms(ms))
                        .css_classes(["hc-meta-text"])
                        .build(),
                );
            }
            row.append(
                &gtk4::Label::builder()
                    .label(&run.created_at)
                    .css_classes(["hc-meta-text"])
                    .build(),
            );
            let click = gtk4::GestureClick::new();
            let cb = Rc::clone(&env.callbacks.on_open_turn);
            let tid = run.turn_id;
            click.connect_released(move |_, _, _, _| cb(tid));
            row.add_controller(click);
            runs_card.append(&row);
        }
        container.append(&runs_card);
    }

    // Latest output rendered as a full turn card
    if let Some(ref latest) = detail.latest_turn {
        container.append(
            &gtk4::Label::builder()
                .label("LATEST OUTPUT")
                .xalign(0.0)
                .margin_top(12)
                .margin_bottom(6)
                .css_classes(["hc-card-section-title"])
                .build(),
        );
        let drop_cap = latest.is_morning_brief || env.ui.drop_cap_enabled;
        let superseded = HashSet::new();
        let (turn_card, session) =
            render_turn_card(latest, false, None, &[], drop_cap, &superseded, 0, env);
        result.absorb_session(session);
        result
            .turn_widgets
            .push((latest.turn_id, turn_card.clone().upcast()));
        container.append(&turn_card);
    }

    result
}

/* --------------------------------------------------------------------------
Projects Overview & Project Detail
-------------------------------------------------------------------------- */

pub fn render_projects_overview(
    container: &gtk4::Box,
    projects: &[ViewerProjectSummary],
    show_all: bool,
    callbacks: &ViewCallbacks,
) -> ViewRenderResult {
    clear_box(container);

    let head = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .margin_bottom(14)
        .build();
    head.append(
        &gtk4::Label::builder()
            .label(&copy::shared().sections.projects)
            .css_classes(["hc-overview-title"])
            .hexpand(true)
            .xalign(0.0)
            .build(),
    );
    let scope_btn = gtk4::Button::builder()
        .label(if show_all {
            "Showing all"
        } else {
            "Active & planning"
        })
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&callbacks.on_toggle_projects_scope);
        scope_btn.connect_clicked(move |_| cb());
    }
    let refresh_btn = gtk4::Button::builder()
        .label("↻ Refresh")
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&callbacks.on_refresh_projects);
        refresh_btn.connect_clicked(move |_| cb());
    }
    let back_btn = gtk4::Button::builder()
        .label("Back to Chat")
        .css_classes(["hc-pill-btn", "hc-accent"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&callbacks.on_back_to_chat);
        back_btn.connect_clicked(move |_| cb());
    }
    head.append(&scope_btn);
    head.append(&refresh_btn);
    head.append(&back_btn);
    container.append(&head);

    let visible: Vec<&ViewerProjectSummary> = projects
        .iter()
        .filter(|p| {
            show_all
                || matches!(
                    p.summary.status,
                    ProjectStatus::Active | ProjectStatus::Planning
                )
        })
        .collect();

    if visible.is_empty() {
        container.append(
            &gtk4::Label::builder()
                .label(&copy::shared().empty.projects)
                .margin_top(36)
                .css_classes(["hc-empty-sub"])
                .build(),
        );
        return ViewRenderResult::default();
    }

    for proj in visible {
        container.append(&build_project_overview_card(proj, callbacks));
    }
    ViewRenderResult::default()
}

fn build_project_overview_card(
    proj: &ViewerProjectSummary,
    callbacks: &ViewCallbacks,
) -> gtk4::Box {
    let s = &proj.summary;
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .css_classes(["hc-overview-card"])
        .build();

    let top = gtk4::Box::builder().spacing(8).build();
    let title = if s.pinned {
        format!("★ {}", s.title)
    } else {
        s.title.clone()
    };
    top.append(
        &gtk4::Label::builder()
            .label(&title)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["hc-overview-title"])
            .build(),
    );
    top.append(
        &gtk4::Label::builder()
            .label(s.status.as_str())
            .css_classes(["hc-card-badge", project_tone(s.status)])
            .build(),
    );
    card.append(&top);

    // Metadata chips
    let chips = build_project_meta_chips(s);
    if chips.first_child().is_some() {
        card.append(&chips);
    }

    let bottom = gtk4::Box::builder().spacing(8).build();
    let counts = format!(
        "{} threads{}",
        proj.thread_count,
        if proj.active_coding_count > 0 {
            format!(" · {} active coding", proj.active_coding_count)
        } else {
            String::new()
        }
    );
    bottom.append(
        &gtk4::Label::builder()
            .label(&counts)
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["hc-meta-text"])
            .build(),
    );

    let open_btn = gtk4::Button::builder()
        .label("Open")
        .css_classes(["hc-pill-btn", "hc-primary-filled"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&callbacks.on_open_project);
        let slug = s.slug.clone();
        open_btn.connect_clicked(move |_| cb(slug.clone()));
    }
    let pin_btn = gtk4::Button::builder()
        .label(if s.pinned { "Unpin" } else { "Pin" })
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&callbacks.on_update_project_meta);
        let slug = s.slug.clone();
        let next_pin = !s.pinned;
        pin_btn.connect_clicked(move |_| cb(slug.clone(), None, Some(next_pin)));
    }
    let obs_btn = gtk4::Button::builder()
        .label("Obsidian ↗")
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&callbacks.on_open_obsidian);
        let rel = s.hub_rel_path.clone();
        obs_btn.connect_clicked(move |_| cb(rel.clone()));
    }
    bottom.append(&open_btn);
    bottom.append(&pin_btn);
    bottom.append(&obs_btn);
    card.append(&bottom);
    card
}

pub fn render_project_detail(
    container: &gtk4::Box,
    detail: &ViewerProjectDetail,
    env: &ViewRenderEnv<'_>,
) -> ViewRenderResult {
    clear_box(container);
    let mut result = ViewRenderResult::default();
    let s = &detail.summary;
    let mut find_offset = 0usize;

    // 1. Navigation bar
    let nav = gtk4::Box::builder().spacing(8).margin_bottom(12).build();
    let all_btn = gtk4::Button::builder()
        .label("← All Projects")
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&env.callbacks.on_open_projects_overview);
        all_btn.connect_clicked(move |_| cb());
    }
    let chat_btn = gtk4::Button::builder()
        .label("Back to Chat")
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&env.callbacks.on_back_to_chat);
        chat_btn.connect_clicked(move |_| cb());
    }
    let spacer = gtk4::Box::builder().hexpand(true).build();
    let ask_btn = gtk4::Button::builder()
        .label("Ask in Project")
        .css_classes(["hc-pill-btn", "hc-primary-filled"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&env.callbacks.on_ask_in_project);
        let slug = s.slug.clone();
        ask_btn.connect_clicked(move |_| cb(slug.clone()));
    }
    let refresh_btn = gtk4::Button::builder()
        .label("↻ Refresh")
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&env.callbacks.on_open_project);
        let slug = s.slug.clone();
        refresh_btn.connect_clicked(move |_| cb(slug.clone()));
    }
    nav.append(&all_btn);
    nav.append(&chat_btn);
    nav.append(&spacer);
    nav.append(&ask_btn);
    nav.append(&refresh_btn);
    container.append(&nav);

    // 2. Header Card
    let head_card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .css_classes(["hc-overview-card"])
        .build();
    let top = gtk4::Box::builder().spacing(8).build();
    let title = if s.pinned {
        format!("★ {}", s.title)
    } else {
        s.title.clone()
    };
    top.append(
        &gtk4::Label::builder()
            .label(&title)
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["hc-overview-title"])
            .build(),
    );
    top.append(
        &gtk4::Label::builder()
            .label(&s.slug)
            .css_classes(["hc-id-chip"])
            .build(),
    );
    head_card.append(&top);

    let controls = gtk4::Box::builder().spacing(8).build();
    let statuses = ["planning", "active", "done", "archived"];
    let status_dd = gtk4::DropDown::from_strings(&statuses);
    let selected_idx = match s.status {
        ProjectStatus::Planning => 0,
        ProjectStatus::Active => 1,
        ProjectStatus::Done => 2,
        ProjectStatus::Archived => 3,
    };
    status_dd.set_selected(selected_idx);
    {
        let cb = Rc::clone(&env.callbacks.on_update_project_meta);
        let slug = s.slug.clone();
        let initial = selected_idx;
        let last_seen = Cell::new(initial);
        status_dd.connect_selected_notify(move |dd| {
            let sel = dd.selected();
            if sel == last_seen.get() {
                return;
            }
            last_seen.set(sel);
            let next_status = match sel {
                0 => ProjectStatus::Planning,
                1 => ProjectStatus::Active,
                2 => ProjectStatus::Done,
                _ => ProjectStatus::Archived,
            };
            cb(slug.clone(), Some(next_status), None);
        });
    }
    let pin_btn = gtk4::Button::builder()
        .label(if s.pinned { "Unpin" } else { "Pin" })
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&env.callbacks.on_update_project_meta);
        let slug = s.slug.clone();
        let next_pin = !s.pinned;
        pin_btn.connect_clicked(move |_| cb(slug.clone(), None, Some(next_pin)));
    }
    let obs_btn = gtk4::Button::builder()
        .label("Open in Obsidian ↗")
        .css_classes(["hc-pill-btn"])
        .focusable(false)
        .build();
    {
        let cb = Rc::clone(&env.callbacks.on_open_obsidian);
        let rel = s.hub_rel_path.clone();
        obs_btn.connect_clicked(move |_| cb(rel.clone()));
    }
    controls.append(&status_dd);
    controls.append(&pin_btn);
    controls.append(&obs_btn);
    head_card.append(&controls);

    let chips = build_project_meta_chips(s);
    if chips.first_child().is_some() {
        head_card.append(&chips);
    }
    container.append(&head_card);

    // 3. Hub Note Markdown
    if !detail.hub_markdown.trim().is_empty() {
        let hub_card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .css_classes(["hc-overview-card"])
            .build();
        hub_card.append(
            &gtk4::Label::builder()
                .label("HUB NOTE")
                .xalign(0.0)
                .css_classes(["hc-card-section-title"])
                .build(),
        );
        let md_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["md"])
            .build();
        let scope_key = format!("project-hub:{}", s.slug);
        let empty_outputs = HashMap::new();
        let rt_outputs = env
            .ui
            .turns_runtime
            .get(&scope_key)
            .map(|r| &r.code_outputs)
            .unwrap_or(&empty_outputs);
        let details_st = env
            .ui
            .turns_runtime
            .get(&scope_key)
            .map(|r| Rc::clone(&r.details_state))
            .unwrap_or_else(|| Rc::new(RefCell::new(HashMap::new())));

        let session = render_plain_markdown(
            &md_box,
            &detail.hub_markdown,
            PlainMarkdownContext {
                scope_key: &scope_key,
                dark: env.ui.dark_mode,
                palette: env.palette,
                vault_dir: env.vault_dir,
                find_query: env.ui.find.active_query(),
                active_find_match: env.ui.find.active_query().map(|_| env.ui.find.active_index),
                find_offset,
                remarkable_available: env.remarkable_available,
                remarkable_states: &env.ui.remarkable_states,
                remarkable_buttons: Rc::clone(&env.remarkable_buttons),
                details_state: details_st,
                code_outputs: rt_outputs,
                md_callbacks: env.callbacks.md_callbacks.clone(),
            },
        );
        find_offset = session.find_count;
        result.absorb_session(session);
        hub_card.append(&md_box);
        container.append(&hub_card);
    }

    // 4. Linked Pages with inline expandable previews
    if !detail.subpages.is_empty() {
        let pages_card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .css_classes(["hc-overview-card"])
            .build();
        pages_card.append(
            &gtk4::Label::builder()
                .label(format!("LINKED PAGES ({})", detail.subpages.len()))
                .xalign(0.0)
                .css_classes(["hc-card-section-title"])
                .build(),
        );
        for sub in &detail.subpages {
            let expanded_md = env.ui.expanded_subpages.get(&sub.rel_path);
            let row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(6)
                .css_classes(["hc-card-item"])
                .build();
            let top_row = gtk4::Box::builder().spacing(8).build();
            let toggle_btn = gtk4::Button::builder()
                .label(format!(
                    "{} {}",
                    if expanded_md.is_some() { "▾" } else { "▸" },
                    sub.title
                ))
                .css_classes(["hc-drawer-tab"])
                .focusable(false)
                .hexpand(true)
                .halign(gtk4::Align::Start)
                .build();
            {
                let cb = Rc::clone(&env.callbacks.on_toggle_subpage_preview);
                let slug = s.slug.clone();
                let rel = sub.rel_path.clone();
                toggle_btn.connect_clicked(move |_| cb(slug.clone(), rel.clone()));
            }
            let obs_btn = gtk4::Button::builder()
                .label("Obsidian ↗")
                .css_classes(["hc-pill-btn"])
                .focusable(false)
                .build();
            {
                let cb = Rc::clone(&env.callbacks.on_open_obsidian);
                let rel = sub.rel_path.clone();
                obs_btn.connect_clicked(move |_| cb(rel.clone()));
            }
            top_row.append(&toggle_btn);
            top_row.append(&obs_btn);
            row.append(&top_row);

            if let Some(md) = expanded_md {
                let preview_box = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Vertical)
                    .margin_top(6)
                    .css_classes(["md"])
                    .build();
                let scope_key = format!("subpage:{}:{}", s.slug, sub.rel_path);
                let empty_outputs = HashMap::new();
                let rt_outputs = env
                    .ui
                    .turns_runtime
                    .get(&scope_key)
                    .map(|r| &r.code_outputs)
                    .unwrap_or(&empty_outputs);
                let details_st = env
                    .ui
                    .turns_runtime
                    .get(&scope_key)
                    .map(|r| Rc::clone(&r.details_state))
                    .unwrap_or_else(|| Rc::new(RefCell::new(HashMap::new())));

                let session = render_plain_markdown(
                    &preview_box,
                    md,
                    PlainMarkdownContext {
                        scope_key: &scope_key,
                        dark: env.ui.dark_mode,
                        palette: env.palette,
                        vault_dir: env.vault_dir,
                        find_query: env.ui.find.active_query(),
                        active_find_match: env
                            .ui
                            .find
                            .active_query()
                            .map(|_| env.ui.find.active_index),
                        find_offset,
                        remarkable_available: env.remarkable_available,
                        remarkable_states: &env.ui.remarkable_states,
                        remarkable_buttons: Rc::clone(&env.remarkable_buttons),
                        details_state: details_st,
                        code_outputs: rt_outputs,
                        md_callbacks: env.callbacks.md_callbacks.clone(),
                    },
                );
                find_offset = session.find_count;
                result.absorb_session(session);
                row.append(&preview_box);
            }
            pages_card.append(&row);
        }
        container.append(&pages_card);
    }

    // 5. Project Memory Editor
    {
        let mem_card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .css_classes(["hc-overview-card"])
            .build();
        mem_card.append(
            &gtk4::Label::builder()
                .label("PROJECT MEMORY")
                .xalign(0.0)
                .css_classes(["hc-card-section-title"])
                .build(),
        );
        mem_card.append(
            &gtk4::Label::builder()
                .label(detail.memory.target_file.display().to_string())
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::Middle)
                .css_classes(["hc-meta-text"])
                .build(),
        );

        let bar = gtk4::ProgressBar::new();
        let max_chars = detail.memory.target_max_chars.max(1);
        bar.set_fraction(
            (detail.memory.target_used_chars as f64 / max_chars as f64).clamp(0.0, 1.0),
        );
        let budget_lbl = gtk4::Label::builder()
            .label(format!(
                "{} / {} chars",
                detail.memory.target_used_chars, detail.memory.target_max_chars
            ))
            .xalign(0.0)
            .css_classes(["hc-meta-text"])
            .build();
        mem_card.append(&bar);
        mem_card.append(&budget_lbl);

        let tv = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .monospace(true)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(8)
            .right_margin(8)
            .css_classes(["hc-memory-editor"])
            .build();
        tv.buffer().set_text(&detail.memory.target_content);
        {
            let bar_c = bar.clone();
            let lbl_c = budget_lbl.clone();
            let max_c = detail.memory.target_max_chars;
            tv.buffer().connect_changed(move |buf| {
                let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
                let used = text.trim().chars().count();
                if max_c > 0 {
                    bar_c.set_fraction((used as f64 / max_c as f64).clamp(0.0, 1.0));
                    lbl_c.set_label(&format!("{used} / {max_c} chars"));
                    if used > max_c {
                        lbl_c.add_css_class("hc-tone-bad-fg");
                    } else {
                        lbl_c.remove_css_class("hc-tone-bad-fg");
                    }
                }
            });
        }
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .min_content_height(130)
            .max_content_height(260)
            .propagate_natural_height(true)
            .child(&tv)
            .build();
        mem_card.append(&scroll);

        let save_row = gtk4::Box::builder().halign(gtk4::Align::End).build();
        let save_btn = gtk4::Button::builder()
            .label("Save [^S]")
            .css_classes(["hc-pill-btn", "hc-primary-filled"])
            .focusable(false)
            .build();
        {
            let cb = Rc::clone(&env.callbacks.on_save_project_memory);
            let slug = s.slug.clone();
            let tv_c = tv.clone();
            save_btn.connect_clicked(move |_| {
                let buf = tv_c.buffer();
                let content = buf
                    .text(&buf.start_iter(), &buf.end_iter(), false)
                    .to_string();
                cb(slug.clone(), content);
            });
        }
        save_row.append(&save_btn);
        mem_card.append(&save_row);
        container.append(&mem_card);

        result.project_memory_editor = Some((s.slug.clone(), tv));
    }

    // 6. Agent Config Strip
    {
        let ag = &detail.agent;
        let has_agent_info = ag.preferred_cli.is_some()
            || ag.default_cwd.is_some()
            || !ag.routing_tags.is_empty()
            || !detail.docs.is_empty()
            || !ag.workflow_instructions.trim().is_empty();
        if has_agent_info {
            let ag_card = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(8)
                .css_classes(["hc-overview-card"])
                .build();
            ag_card.append(
                &gtk4::Label::builder()
                    .label("AGENT CONFIG")
                    .xalign(0.0)
                    .css_classes(["hc-card-section-title"])
                    .build(),
            );
            let badges = gtk4::FlowBox::builder()
                .selection_mode(gtk4::SelectionMode::None)
                .row_spacing(6)
                .column_spacing(6)
                .build();
            if let Some(ref cli) = ag.preferred_cli {
                badges.insert(
                    &gtk4::Label::builder()
                        .label(format!("CLI: {cli}"))
                        .css_classes(["hc-card-badge", "hc-tone-accent"])
                        .build(),
                    -1,
                );
            }
            if let Some(ref cwd) = ag.default_cwd {
                badges.insert(
                    &gtk4::Label::builder()
                        .label(format!("cwd: {cwd}"))
                        .css_classes(["hc-card-badge"])
                        .build(),
                    -1,
                );
            }
            for tag in &ag.routing_tags {
                badges.insert(
                    &gtk4::Label::builder()
                        .label(format!("#{tag}"))
                        .css_classes(["hc-card-badge"])
                        .build(),
                    -1,
                );
            }
            for doc in &detail.docs {
                badges.insert(
                    &gtk4::Label::builder()
                        .label(format!("doc: {doc}"))
                        .css_classes(["hc-card-badge"])
                        .build(),
                    -1,
                );
            }
            ag_card.append(&badges);

            if !ag.workflow_instructions.trim().is_empty() {
                ag_card.append(&collapsible_code_expander(
                    "Workflow Instructions",
                    &ag.workflow_instructions,
                ));
            }
            container.append(&ag_card);
        }
    }

    // 7. Linked Coding Sessions
    if !detail.coding_sessions.is_empty() {
        let cs_card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .css_classes(["hc-overview-card"])
            .build();
        cs_card.append(
            &gtk4::Label::builder()
                .label(format!(
                    "CODING SESSIONS ({})",
                    detail.coding_sessions.len()
                ))
                .xalign(0.0)
                .css_classes(["hc-card-section-title"])
                .build(),
        );
        for sess in &detail.coding_sessions {
            let item = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(4)
                .css_classes(["hc-card-item"])
                .build();
            let top = gtk4::Box::builder().spacing(8).build();
            let heading = if sess.title.trim().is_empty() {
                sess.id.as_str()
            } else {
                sess.title.as_str()
            };
            top.append(
                &gtk4::Label::builder()
                    .label(heading)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(pango::EllipsizeMode::End)
                    .css_classes(["hc-card-item-title"])
                    .build(),
            );
            top.append(
                &gtk4::Label::builder()
                    .label(&sess.cli)
                    .css_classes(["hc-card-badge", "hc-tone-accent"])
                    .build(),
            );
            top.append(
                &gtk4::Label::builder()
                    .label(sess.status.as_str())
                    .css_classes(["hc-card-badge"])
                    .build(),
            );
            top.append(
                &gtk4::Label::builder()
                    .label(sess.owner.as_str())
                    .css_classes(["hc-card-badge"])
                    .build(),
            );
            item.append(&top);

            if !sess.cwd.trim().is_empty() {
                item.append(
                    &gtk4::Label::builder()
                        .label(&sess.cwd)
                        .xalign(0.0)
                        .ellipsize(pango::EllipsizeMode::Middle)
                        .css_classes(["hc-meta-text"])
                        .build(),
                );
            }
            if !sess.last_summary.trim().is_empty() {
                item.append(
                    &gtk4::Label::builder()
                        .label(&sess.last_summary)
                        .xalign(0.0)
                        .wrap(true)
                        .css_classes(["hc-card-item-sub"])
                        .build(),
                );
            }
            if let Some(ref err) = sess.last_error
                && !err.trim().is_empty()
            {
                item.append(
                    &gtk4::Label::builder()
                        .label(err)
                        .xalign(0.0)
                        .wrap(true)
                        .css_classes(["hc-card-item-sub", "hc-tone-bad-fg"])
                        .build(),
                );
            }

            let is_terminal = matches!(
                sess.status,
                CodingSessionStatus::Exited | CodingSessionStatus::Failed
            );
            if !is_terminal {
                let btns = gtk4::Box::builder().spacing(8).margin_top(4).build();
                if sess.owner == CodingSessionOwner::Orchestrator {
                    let take_btn = gtk4::Button::builder()
                        .label(&copy::shared().coding.takeover)
                        .css_classes(["hc-pill-btn", "hc-accent"])
                        .focusable(false)
                        .build();
                    let cb = Rc::clone(&env.callbacks.on_coding_takeover);
                    let id = sess.id.clone();
                    take_btn.connect_clicked(move |_| cb(id.clone()));
                    btns.append(&take_btn);
                } else if sess.owner == CodingSessionOwner::User
                    || sess.status == CodingSessionStatus::HandedOff
                {
                    let back_btn = gtk4::Button::builder()
                        .label(&copy::shared().coding.handback)
                        .css_classes(["hc-pill-btn", "hc-primary-filled"])
                        .focusable(false)
                        .build();
                    let cb = Rc::clone(&env.callbacks.on_coding_handback);
                    let id = sess.id.clone();
                    back_btn.connect_clicked(move |_| cb(id.clone()));
                    btns.append(&back_btn);
                }
                if btns.first_child().is_some() {
                    item.append(&btns);
                }
            }
            cs_card.append(&item);
        }
        container.append(&cs_card);
    }

    // 8. Project Conversations
    if !detail.threads.is_empty() {
        let th_card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .css_classes(["hc-overview-card"])
            .build();
        th_card.append(
            &gtk4::Label::builder()
                .label(format!("CONVERSATIONS ({})", detail.threads.len()))
                .xalign(0.0)
                .css_classes(["hc-card-section-title"])
                .build(),
        );
        let len = detail.threads.len();
        for (idx, entry) in detail.threads.iter().enumerate() {
            let row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(2)
                .css_classes(["hc-drawer-row"])
                .build();
            if idx == 0 {
                row.add_css_class("hc-row-first");
            }
            if idx + 1 == len {
                row.add_css_class("hc-row-last");
            }
            row.set_cursor_from_name(Some("pointer"));
            let top = gtk4::Box::builder().spacing(8).build();
            top.append(
                &gtk4::Label::builder()
                    .label(&entry.title)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(pango::EllipsizeMode::End)
                    .css_classes(["hc-drawer-row-title"])
                    .build(),
            );
            top.append(
                &gtk4::Label::builder()
                    .label(&entry.created_at)
                    .css_classes(["hc-meta-text"])
                    .build(),
            );
            row.append(&top);
            if !entry.snippet.trim().is_empty() {
                row.append(
                    &gtk4::Label::builder()
                        .label(&entry.snippet)
                        .xalign(0.0)
                        .ellipsize(pango::EllipsizeMode::End)
                        .css_classes(["hc-drawer-row-sub"])
                        .build(),
                );
            }
            let click = gtk4::GestureClick::new();
            let cb = Rc::clone(&env.callbacks.on_open_turn);
            let tid = entry.turn_id;
            click.connect_released(move |_, _, _, _| cb(tid));
            row.add_controller(click);
            th_card.append(&row);
        }
        container.append(&th_card);
    }

    result
}

/* --------------------------------------------------------------------------
Small Shared UI Helpers
-------------------------------------------------------------------------- */

fn meta_cell(label: &str, value: &str) -> gtk4::Box {
    let cell = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(2)
        .css_classes(["hc-meta-cell"])
        .build();
    cell.append(
        &gtk4::Label::builder()
            .label(label)
            .xalign(0.0)
            .css_classes(["hc-meta-cell-lbl"])
            .build(),
    );
    cell.append(
        &gtk4::Label::builder()
            .label(value)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["hc-meta-cell-val"])
            .build(),
    );
    cell
}

fn collapsible_code_expander(title: &str, text: &str) -> gtk4::Expander {
    let body = gtk4::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .selectable(true)
        .css_classes(["hc-card-code"])
        .margin_top(6)
        .build();
    gtk4::Expander::builder()
        .label(title)
        .child(&body)
        .expanded(false)
        .build()
}

fn build_project_meta_chips(s: &hey_computer::projects::ProjectSummary) -> gtk4::FlowBox {
    let flow = gtk4::FlowBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .row_spacing(6)
        .column_spacing(6)
        .build();
    if s.work == Some(true) {
        flow.insert(
            &gtk4::Label::builder()
                .label("work")
                .css_classes(["hc-card-badge", "hc-tone-accent"])
                .build(),
            -1,
        );
    }
    for repo in &s.repos {
        flow.insert(
            &gtk4::Label::builder()
                .label(format!("repo:{repo}"))
                .css_classes(["hc-card-badge"])
                .build(),
            -1,
        );
    }
    for lp in &s.linear_project {
        flow.insert(
            &gtk4::Label::builder()
                .label(format!("linear:{lp}"))
                .css_classes(["hc-card-badge"])
                .build(),
            -1,
        );
    }
    for li in &s.linear_issues {
        flow.insert(
            &gtk4::Label::builder()
                .label(li)
                .css_classes(["hc-card-badge"])
                .build(),
            -1,
        );
    }
    for tag in &s.tags {
        flow.insert(
            &gtk4::Label::builder()
                .label(format!("#{tag}"))
                .css_classes(["hc-card-badge"])
                .build(),
            -1,
        );
    }
    for p in &s.paths {
        flow.insert(
            &gtk4::Label::builder()
                .label(p)
                .css_classes(["hc-card-badge"])
                .build(),
            -1,
        );
    }
    flow
}

fn schedule_tone(status: &str) -> &'static str {
    match status {
        "running" => "hc-tone-accent",
        "active" => "hc-tone-good",
        "failing" => "hc-tone-bad",
        _ => "hc-tone-neutral",
    }
}

fn run_status_tone(status: &str) -> &'static str {
    match status {
        "completed" => "hc-tone-good",
        "running" | "queued" => "hc-tone-accent",
        "failed" | "cancelled" => "hc-tone-bad",
        _ => "hc-tone-neutral",
    }
}

fn project_tone(status: ProjectStatus) -> &'static str {
    match status {
        ProjectStatus::Active => "hc-tone-good",
        ProjectStatus::Planning => "hc-tone-accent",
        ProjectStatus::Done => "hc-tone-warn",
        ProjectStatus::Archived => "hc-tone-neutral",
    }
}
