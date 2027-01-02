//! How one gets to a conversation: the pill with the title at the top left, the
//! switcher that grows out of it into the middle of the window, and the page
//! with all conversations, which is also what the app shows with nothing open.
//!
//! All three read one feed. [`items`] brings it into the order every host has:
//! what needs the reader, what runs, what waits, what nobody has seen yet, and
//! then the days. Nothing here starts a conversation; that is what the overlays
//! of the desktop are for.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::copy;
use crate::protocol::QuestionKind;
use gtk4::{gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};

use super::icons::{Sign, SignIcon};
use super::loader::{FeedProblem, HistoryEntry, ViewerActiveThread, ViewerHistoryFeed};
use super::markdown_view::clear_box;
use super::motion::{self, Spring, lerp};
use super::shape;
use super::views::{ClampBin, build_yes_no, question_classes};

/* --------------------------------------------------------------------------
What a list shows
-------------------------------------------------------------------------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Question,
    Running,
    Queued,
    Failed,
    Done,
}

/// One conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub turn_id: u64,
    pub conversation_id: u64,
    pub title: String,
    /// The question, the step, or the beginning of the answer.
    pub line: String,
    pub time: String,
    pub mark: Mark,
    pub unseen: bool,
    /// The question can be answered with a button.
    pub yes_no: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Head(String),
    Entry(Entry),
}

/// Text that fits into one line.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn titled(title: &str, request: &str) -> String {
    [title, request]
        .into_iter()
        .map(one_line)
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| copy::shared().menus.row.untitled.clone())
}

fn active_entry(thread: &ViewerActiveThread) -> Entry {
    let words = copy::shared();
    let question = thread.pending_question.as_ref();
    let (mark, line) = match thread.status.as_str() {
        "needs_attention" => (
            Mark::Question,
            question.map_or_else(
                || words.turn.needs_input.clone(),
                |asked| one_line(&asked.question),
            ),
        ),
        "queued" => (Mark::Queued, words.list.queued.clone()),
        _ => {
            let step = one_line(thread.latest_status.as_deref().unwrap_or_default());
            let line = if step.is_empty() {
                words.list.running.clone()
            } else {
                step
            };
            (Mark::Running, line)
        }
    };
    Entry {
        turn_id: thread.turn_id,
        conversation_id: thread.conversation_id,
        title: titled(&thread.title, &thread.request),
        line,
        time: words.time.elapsed(thread.elapsed_secs),
        mark,
        unseen: false,
        yes_no: question.is_some_and(|asked| asked.kind == QuestionKind::YesNo),
    }
}

fn past_entry(entry: &HistoryEntry, now_ms: i64, today: &str) -> Entry {
    let words = copy::shared();
    let (mark, line) = match entry.status.as_str() {
        "failed" => (Mark::Failed, words.turn.failed.clone()),
        "cancelled" => (Mark::Done, words.turn.cancelled.clone()),
        _ => (Mark::Done, one_line(&entry.answer_snippet)),
    };
    Entry {
        turn_id: entry.turn_id,
        conversation_id: entry.conversation_id,
        title: titled(&entry.title, &entry.request),
        line,
        time: words
            .time
            .ago(entry.created_at_ms, now_ms, &entry.created_date, today),
        mark,
        unseen: entry.unseen,
        yes_no: false,
    }
}

/// The feed in the order of every host. `heads` puts the name of a group above
/// it. What was searched for stays in the order of the search.
pub fn items(
    feed: &ViewerHistoryFeed,
    searched: bool,
    heads: bool,
    now_ms: i64,
    today: &str,
) -> Vec<Item> {
    let words = copy::shared();
    let mut out = Vec::new();
    let mut last = String::new();
    let mut push = |head: &str, entry: Entry| {
        if heads && !searched && last != head {
            last = head.to_string();
            out.push(Item::Head(last.clone()));
        }
        out.push(Item::Entry(entry));
    };
    for thread in &feed.active_threads {
        // They come first and have a mark, so they need no name
        push("", active_entry(thread));
    }
    let entry = |past: &HistoryEntry| past_entry(past, now_ms, today);
    if searched {
        for past in &feed.items {
            push("", entry(past));
        }
        return out;
    }
    for past in feed.items.iter().filter(|past| past.unseen) {
        push(&words.list.unseen, entry(past));
    }
    for past in feed.items.iter().filter(|past| !past.unseen) {
        push(&words.time.day(&past.created_date, today), entry(past));
    }
    out
}

/// How many conversations wait for the reader.
pub fn waiting(feed: &ViewerHistoryFeed) -> usize {
    feed.active_threads
        .iter()
        .filter(|thread| thread.status == "needs_attention")
        .count()
}

/* --------------------------------------------------------------------------
Rows
-------------------------------------------------------------------------- */

#[derive(Clone)]
pub struct RowCallbacks {
    pub on_open: Rc<dyn Fn(u64)>,
    /// The conversation and what it was answered.
    pub on_answer: Rc<dyn Fn(u64, String)>,
}

struct Shown {
    entry: Entry,
    widget: gtk4::Button,
    time: gtk4::Label,
    answers: Vec<gtk4::Button>,
}

struct RowsInner {
    root: gtk4::Box,
    items: RefCell<Vec<Item>>,
    shown: RefCell<Vec<Shown>>,
    selected: Cell<Option<usize>>,
    /// Left and Right go to one of the answers of a question.
    answer: Cell<Option<usize>>,
    /// Without the daemon nothing can be answered.
    reachable: Cell<bool>,
    callbacks: RowCallbacks,
}

/// The rows of the switcher and of the page.
#[derive(Clone)]
pub struct Rows(Rc<RowsInner>);

/// Whether two lists differ in nothing but how long ago something was.
fn same_but_time(a: &[Item], b: &[Item]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|pair| match pair {
            (Item::Head(a), Item::Head(b)) => a == b,
            (Item::Entry(a), Item::Entry(b)) => {
                Entry {
                    time: b.time.clone(),
                    ..a.clone()
                } == *b
            }
            _ => false,
        })
}

impl Rows {
    fn new(callbacks: RowCallbacks) -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .build();
        Self(Rc::new(RowsInner {
            root,
            items: RefCell::new(Vec::new()),
            shown: RefCell::new(Vec::new()),
            selected: Cell::new(None),
            answer: Cell::new(None),
            reachable: Cell::new(true),
            callbacks,
        }))
    }

    fn set_reachable(&self, reachable: bool) {
        if self.0.reachable.replace(reachable) == reachable {
            return;
        }
        self.0.answer.set(None);
        for button in self.0.shown.borrow().iter().flat_map(|row| &row.answers) {
            button.remove_css_class("hc-chosen");
            if let Some(grid) = button.parent() {
                grid.set_sensitive(reachable);
            }
        }
    }

    /// Only the times move while nothing else has changed, so a row stays under
    /// the pointer while something runs.
    fn set_items(&self, items: Vec<Item>) {
        let inner = &self.0;
        let same = same_but_time(&inner.items.borrow(), &items);
        if same {
            let entries = items.iter().filter_map(|item| match item {
                Item::Entry(entry) => Some(entry),
                Item::Head(_) => None,
            });
            for (shown, entry) in inner.shown.borrow().iter().zip(entries) {
                shown.time.set_label(&entry.time);
            }
        } else {
            let held = self.selected().map(|entry| entry.conversation_id);
            self.build(&items);
            let at = held.and_then(|id| {
                let shown = inner.shown.borrow();
                shown.iter().position(|row| row.entry.conversation_id == id)
            });
            self.select(at);
        }
        *inner.items.borrow_mut() = items;
    }

    fn build(&self, items: &[Item]) {
        let inner = &self.0;
        clear_box(&inner.root);
        let mut shown = Vec::new();
        for (i, item) in items.iter().enumerate() {
            match item {
                Item::Head(text) => inner.root.append(
                    &gtk4::Label::builder()
                        .label(text)
                        .xalign(0.0)
                        .css_classes(["hc-list-head"])
                        .build(),
                ),
                Item::Entry(entry) => {
                    // What asks is a card of its own between the others
                    let asks = |entry: &Entry| entry.mark == Mark::Question;
                    let beside = |item: Option<&Item>| {
                        !asks(entry) && matches!(item, Some(Item::Entry(other)) if !asks(other))
                    };
                    let first = i == 0 || !beside(items.get(i - 1));
                    let last = !beside(items.get(i + 1));
                    let row = self.row(entry, first, last);
                    inner.root.append(&row.widget);
                    shown.push(row);
                }
            }
        }
        *inner.shown.borrow_mut() = shown;
    }

    fn row(&self, entry: &Entry, first: bool, last: bool) -> Shown {
        let asks = entry.mark == Mark::Question;
        let line_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(12)
            .build();
        let mark = match entry.mark {
            Mark::Question => Some(shape::question_mark(42)),
            Mark::Running => Some(shape::running_mark(32)),
            Mark::Queued => Some(shape::queued_mark()),
            Mark::Failed | Mark::Done => None,
        };
        let done = mark.is_none();
        if let Some(mark) = mark {
            let seat = gtk4::Box::builder().width_request(40).build();
            // Only the box may say that it wants no more room than that
            mark.set_hexpand(true);
            seat.append(&mark);
            seat.set_hexpand(false);
            line_box.append(&seat);
        }
        let words = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .build();
        let top = gtk4::Box::builder().spacing(12).build();
        top.append(
            &gtk4::Label::builder()
                .label(&entry.title)
                .xalign(0.0)
                .hexpand(true)
                .valign(gtk4::Align::BaselineFill)
                .ellipsize(pango::EllipsizeMode::End)
                .css_classes(["hc-row-title"])
                .build(),
        );
        let time = gtk4::Label::builder()
            .label(&entry.time)
            .valign(gtk4::Align::BaselineFill)
            .css_classes(["hc-row-time"])
            .build();
        top.append(&time);
        words.append(&top);
        let second = if asks {
            copy::shared().turn.needs_input.as_str()
        } else {
            entry.line.as_str()
        };
        let line = gtk4::Box::builder()
            .spacing(4)
            .css_classes(["hc-row-line"])
            .build();
        if entry.mark == Mark::Failed {
            line.add_css_class("hc-row-failed");
            line.append(&gtk4::Label::new(Some("!")));
        }
        line.append(
            &gtk4::Label::builder()
                .label(second)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .build(),
        );
        if entry.unseen {
            line.append(
                &gtk4::Box::builder()
                    .valign(gtk4::Align::Center)
                    .css_classes(["hc-unseen-dot"])
                    .tooltip_text(&copy::shared().list.unseen)
                    .build(),
            );
        }
        words.append(&line);
        line_box.append(&words);

        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        line_box.set_vexpand(true);
        content.append(&line_box);
        let mut answers = Vec::new();
        if asks {
            content.append(
                &gtk4::Label::builder()
                    .label(&entry.line)
                    .xalign(0.0)
                    .wrap(true)
                    .wrap_mode(pango::WrapMode::WordChar)
                    .css_classes(question_classes("hc-row-question", &entry.line))
                    .build(),
            );
            if entry.yes_no {
                let on_answer = Rc::clone(&self.0.callbacks.on_answer);
                let conversation = entry.conversation_id;
                let grid;
                (grid, answers) = build_yes_no(false, move |text| on_answer(conversation, text));
                grid.add_css_class("hc-row-answers");
                grid.set_sensitive(self.0.reachable.get());
                content.append(&grid);
            }
        }

        let widget = gtk4::Button::builder()
            .child(&content)
            .focusable(false)
            .css_classes(["hc-row"])
            .build();
        for (wanted, class) in [
            (first, "hc-row-first"),
            (last, "hc-row-last"),
            (asks, "hc-row-asks"),
            (done, "hc-row-done"),
            (entry.unseen, "hc-row-unseen"),
        ] {
            if wanted {
                widget.add_css_class(class);
            }
        }
        let (on_open, turn_id) = (Rc::clone(&self.0.callbacks.on_open), entry.turn_id);
        widget.connect_clicked(move |_| on_open(turn_id));
        Shown {
            entry: entry.clone(),
            widget,
            time,
            answers,
        }
    }

    fn selected(&self) -> Option<Entry> {
        let shown = self.0.shown.borrow();
        let at = self.0.selected.get()?;
        shown.get(at).map(|row| row.entry.clone())
    }

    fn select(&self, at: Option<usize>) {
        let inner = &self.0;
        inner.selected.set(at);
        inner.answer.set(None);
        for (i, row) in inner.shown.borrow().iter().enumerate() {
            if Some(i) == at {
                row.widget.add_css_class("hc-row-selected");
            } else {
                row.widget.remove_css_class("hc-row-selected");
            }
            for button in &row.answers {
                button.remove_css_class("hc-chosen");
            }
        }
    }

    /// The first row without a question, so that Return opens and never answers.
    fn select_first(&self) {
        let shown = self.0.shown.borrow();
        let calm = shown
            .iter()
            .position(|row| row.entry.mark != Mark::Question);
        let at = calm.or((!shown.is_empty()).then_some(0));
        drop(shown);
        self.select(at);
    }

    fn select_turn(&self, turn_id: u64) {
        let shown = self.0.shown.borrow();
        let at = shown.iter().position(|row| row.entry.turn_id == turn_id);
        drop(shown);
        self.select(at);
    }

    fn step(&self, by: isize) -> Option<gtk4::Button> {
        let count = self.0.shown.borrow().len();
        if count == 0 {
            return None;
        }
        let at = match self.0.selected.get() {
            Some(at) => at.saturating_add_signed(by).min(count - 1),
            None => 0,
        };
        self.select(Some(at));
        self.0.shown.borrow().get(at).map(|row| row.widget.clone())
    }

    /// Goes to an answer of the question that is selected. False if there is none.
    fn step_answer(&self, by: isize) -> bool {
        let shown = self.0.shown.borrow();
        let Some(row) = self.0.selected.get().and_then(|at| shown.get(at)) else {
            return false;
        };
        if row.answers.is_empty() || !self.0.reachable.get() {
            return false;
        }
        let at = match self.0.answer.get() {
            Some(at) => at.saturating_add_signed(by).min(row.answers.len() - 1),
            None => usize::from(by < 0),
        };
        self.0.answer.set(Some(at));
        for (i, button) in row.answers.iter().enumerate() {
            if i == at {
                button.add_css_class("hc-chosen");
            } else {
                button.remove_css_class("hc-chosen");
            }
        }
        true
    }

    fn activate(&self) {
        let shown = self.0.shown.borrow();
        let Some(row) = self.0.selected.get().and_then(|at| shown.get(at)) else {
            return;
        };
        let button = self
            .0
            .answer
            .get()
            .and_then(|at| row.answers.get(at))
            .unwrap_or(&row.widget)
            .clone();
        drop(shown);
        button.emit_clicked();
    }

    fn is_empty(&self) -> bool {
        self.0.shown.borrow().is_empty()
    }
}

/// Says above the rows that they are not what the daemon has now.
fn problem_line() -> gtk4::Label {
    gtk4::Label::builder()
        .xalign(0.0)
        .visible(false)
        .css_classes(["hc-list-problem"])
        .build()
}

fn show_problem(line: &gtk4::Label, rows: &Rows, problem: Option<FeedProblem>) {
    rows.set_reachable(problem.is_none());
    line.set_visible(problem.is_some());
    let words = copy::shared();
    line.set_label(match problem {
        Some(FeedProblem::Offline) => &words.status.offline,
        Some(FeedProblem::Failed) => &words.list.not_loaded,
        None => "",
    });
}

/* --------------------------------------------------------------------------
The pill and the tools at the top
-------------------------------------------------------------------------- */

/// What the pill says: an icon, the title and how many conversations wait.
#[derive(Clone)]
struct PillContent {
    root: gtk4::Box,
    title: gtk4::Label,
    count: gtk4::Label,
}

impl PillContent {
    fn new() -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["hc-pill-content"])
            .build();
        let title = gtk4::Label::builder()
            .ellipsize(pango::EllipsizeMode::End)
            .max_width_chars(34)
            .xalign(0.0)
            .css_classes(["hc-pill-title"])
            .build();
        let count = gtk4::Label::builder()
            .visible(false)
            .valign(gtk4::Align::Center)
            .css_classes(["hc-count"])
            .build();
        root.append(&SignIcon::new(Sign::Chat, 18));
        root.append(&title);
        root.append(&count);
        Self { root, title, count }
    }

    fn set(&self, title: &str, waiting: usize) {
        self.title.set_label(title);
        self.count.set_label(&waiting.to_string());
        self.count.set_visible(waiting > 0);
        self.count
            .set_tooltip_text(Some(&copy::shared().list.waiting(waiting)));
    }
}

#[derive(Clone)]
pub struct Pill {
    pub root: gtk4::Button,
    content: PillContent,
}

impl Pill {
    pub fn new(on_open: Rc<dyn Fn()>) -> Self {
        let content = PillContent::new();
        let root = gtk4::Button::builder()
            .child(&content.root)
            .focusable(false)
            .halign(gtk4::Align::Start)
            .valign(gtk4::Align::Start)
            .margin_start(16)
            .margin_top(16)
            .css_classes(["hc-title-pill"])
            .build();
        root.connect_clicked(move |_| on_open());
        Self { root, content }
    }
}

pub struct ToolCallbacks {
    pub on_stop: Rc<dyn Fn()>,
    pub on_speak: Rc<dyn Fn()>,
    pub on_copy: Rc<dyn Fn()>,
    pub on_find: Rc<dyn Fn()>,
    pub on_export: Rc<dyn Fn()>,
    pub on_info: Rc<dyn Fn()>,
    pub on_shortcuts: Rc<dyn Fn()>,
}

/// The round buttons at the top right.
#[derive(Clone)]
pub struct Tools {
    pub root: gtk4::Box,
    speak: gtk4::Button,
    speak_sign: SignIcon,
    menu: gtk4::Popover,
    /// Those that need a conversation.
    of_thread: Vec<gtk4::Button>,
}

impl Tools {
    pub fn new(callbacks: ToolCallbacks) -> Self {
        let words = &copy::shared().action;
        let root = gtk4::Box::builder()
            .spacing(4)
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::Start)
            .margin_end(16)
            .margin_top(20)
            .build();
        let round = |sign: &SignIcon, says: &str| {
            let button = gtk4::Button::builder()
                .child(sign)
                .focusable(false)
                .tooltip_text(says)
                .css_classes(["hc-round"])
                .build();
            button.update_property(&[gtk4::accessible::Property::Label(says)]);
            button
        };
        let speak_sign = SignIcon::new(Sign::Volume, 20);
        let speak = round(&speak_sign, &words.read_aloud);
        speak.connect_clicked(move |_| (callbacks.on_speak)());
        root.append(&speak);

        let list = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .build();
        let menu = gtk4::Popover::builder()
            .child(&list)
            .has_arrow(false)
            .halign(gtk4::Align::End)
            .css_classes(["hc-menu"])
            .build();
        let mut of_thread = Vec::new();
        for (text, key, needs_thread, act) in [
            (&copy::shared().composer.stop, "", true, callbacks.on_stop),
            (&words.copy, "Y", true, callbacks.on_copy),
            (&words.find, "/", true, callbacks.on_find),
            (&words.export, "Ctrl+E", true, callbacks.on_export),
            (&words.info, "I", true, callbacks.on_info),
            (&words.shortcuts, "?", false, callbacks.on_shortcuts),
        ] {
            let line = gtk4::Box::builder().spacing(28).build();
            line.append(
                &gtk4::Label::builder()
                    .label(text)
                    .xalign(0.0)
                    .hexpand(true)
                    .build(),
            );
            if !key.is_empty() {
                line.append(
                    &gtk4::Label::builder()
                        .label(key)
                        .valign(gtk4::Align::Center)
                        .css_classes(["hc-key"])
                        .build(),
                );
            }
            let button = gtk4::Button::builder()
                .child(&line)
                .focusable(false)
                .css_classes(["hc-menu-row"])
                .build();
            let menu = menu.clone();
            button.connect_clicked(move |_| {
                menu.popdown();
                act();
            });
            list.append(&button);
            if needs_thread {
                of_thread.push(button);
            }
        }
        let more = round(&SignIcon::new(Sign::More, 20), &words.more);
        menu.set_parent(&more);
        {
            let menu = menu.clone();
            more.connect_clicked(move |_| menu.popup());
        }
        {
            let menu = menu.clone();
            more.connect_destroy(move |_| menu.unparent());
        }
        root.append(&more);
        Self {
            root,
            speak,
            speak_sign,
            menu,
            of_thread,
        }
    }

    pub fn is_menu_open(&self) -> bool {
        self.menu.is_visible()
    }

    pub fn close_menu(&self) {
        self.menu.popdown();
    }

    pub fn update(&self, on_list: bool, speaking: bool, working: bool) {
        let words = &copy::shared().action;
        self.speak.set_visible(!on_list);
        for button in &self.of_thread {
            button.set_visible(!on_list);
        }
        // The button of the composer answers while a question is open
        if let Some(stop) = self.of_thread.first() {
            stop.set_visible(!on_list && working);
        }
        let (sign, says) = if speaking {
            (Sign::Stop, &words.stop_reading)
        } else {
            (Sign::Volume, &words.read_aloud)
        };
        self.speak_sign.set_sign(sign);
        self.speak.set_tooltip_text(Some(says));
        self.speak
            .update_property(&[gtk4::accessible::Property::Label(says)]);
        if speaking {
            self.speak.add_css_class("hc-on");
        } else {
            self.speak.remove_css_class("hc-on");
        }
    }
}

/* --------------------------------------------------------------------------
The switcher
-------------------------------------------------------------------------- */

const FIELD_TOP: f64 = 96.0;
const FIELD_HEIGHT: f64 = 64.0;
const FIELD_WIDTH: f64 = 760.0;
const PANEL_TOP: f64 = FIELD_TOP + FIELD_HEIGHT + 12.0;
/// Above the composer.
const PANEL_BOTTOM: f64 = 116.0;
const PANEL_PADDING: i32 = 12;
const ROW_STEP: i32 = 68;
/// Rows without anything typed. More are on the page with all of them.
const SHORT: usize = 9;

/// The colors that move between two values, which CSS has no say in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwitcherColors {
    pub pill: gdk::RGBA,
    pub field: gdk::RGBA,
    pub panel: gdk::RGBA,
}

impl Default for SwitcherColors {
    fn default() -> Self {
        Self {
            pill: gdk::RGBA::WHITE,
            field: gdk::RGBA::WHITE,
            panel: gdk::RGBA::WHITE,
        }
    }
}

fn mix(a: &gdk::RGBA, b: &gdk::RGBA, t: f64) -> gdk::RGBA {
    let part = |a: f32, b: f32| lerp(f64::from(a), f64::from(b), t.clamp(0.0, 1.0)) as f32;
    gdk::RGBA::new(
        part(a.red(), b.red()),
        part(a.green(), b.green()),
        part(a.blue(), b.blue()),
        part(a.alpha(), b.alpha()),
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Place {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Place {
    fn between(self, to: Self, t: f64) -> Self {
        Self {
            x: lerp(self.x, to.x, t),
            y: lerp(self.y, to.y, t),
            w: lerp(self.w, to.w, t).max(1.0),
            h: lerp(self.h, to.h, t).max(1.0),
        }
    }

    fn rounded(self, radius: f64) -> gsk::RoundedRect {
        let rect = graphene::Rect::new(self.x as f32, self.y as f32, self.w as f32, self.h as f32);
        gsk::RoundedRect::from_rect(rect, radius.min(self.h / 2.0) as f32)
    }

    fn holds(self, x: f64, y: f64) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

mod layer_imp {
    use super::*;

    pub struct SwitcherLayer {
        pub ghost: RefCell<Option<gtk4::Widget>>,
        pub field: RefCell<Option<gtk4::Widget>>,
        pub panel: RefCell<Option<gtk4::Widget>>,
        pub pill: RefCell<Option<gtk4::Widget>>,
        /// The rows in the panel, which ends with a whole one.
        pub rows: RefCell<Option<gtk4::Box>>,
        pub colors: Cell<SwitcherColors>,
        pub open: Cell<bool>,
        pub grow: Cell<Spring>,
        pub unroll: Cell<Spring>,
        pub fade: Cell<Spring>,
        /// Seconds until the panel starts, before [`motion::SPEED`].
        pub wait: Cell<f64>,
        pub running: Cell<bool>,
        pub panel_height: Cell<f64>,
    }

    impl Default for SwitcherLayer {
        fn default() -> Self {
            Self {
                ghost: RefCell::default(),
                field: RefCell::default(),
                panel: RefCell::default(),
                pill: RefCell::default(),
                rows: RefCell::default(),
                colors: Cell::default(),
                open: Cell::new(false),
                grow: Cell::new(Spring::new(0.0, motion::DEFAULT)),
                unroll: Cell::new(Spring::new(0.0, motion::DEFAULT)),
                fade: Cell::new(Spring::new(0.0, motion::EFFECTS)),
                wait: Cell::new(0.0),
                running: Cell::new(false),
                panel_height: Cell::new(0.0),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SwitcherLayer {
        const NAME: &'static str = "HeyComputerSwitcher";
        type Type = super::SwitcherLayer;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for SwitcherLayer {
        fn dispose(&self) {
            for child in [&self.ghost, &self.field, &self.panel] {
                if let Some(child) = child.borrow_mut().take() {
                    child.unparent();
                }
            }
        }
    }

    impl SwitcherLayer {
        /// The height of the rows at the end that have to go for the panel to
        /// be this much shorter.
        fn whole_rows(&self, too_much: f64, wide: f64) -> f64 {
            let rows = self.rows.borrow();
            let Some(rows) = rows.as_ref() else {
                return too_much;
            };
            let mut gone = 0.0;
            let mut row = rows.last_child();
            while let Some(widget) = row {
                // The first one stays, and scrolls
                if gone >= too_much || widget.prev_sibling().is_none() {
                    break;
                }
                let (_, high, ..) =
                    widget.measure(gtk4::Orientation::Vertical, wide as i32 - PANEL_PADDING * 2);
                gone += f64::from(high + rows.spacing());
                row = widget.prev_sibling();
            }
            gone.max(too_much)
        }
    }

    impl WidgetImpl for SwitcherLayer {
        fn measure(&self, _: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn size_allocate(&self, _: i32, height: i32, _: i32) {
            let place = self.obj().field_place();
            let at = |x: f64, y: f64, w: f64, h: f64| {
                gtk4::Allocation::new(x as i32, y as i32, w as i32, h as i32)
            };
            // GTK wants every child measured before it gets its size
            if let Some(ghost) = &*self.ghost.borrow() {
                let (_, wide, ..) = ghost.measure(gtk4::Orientation::Horizontal, -1);
                let (_, high, ..) = ghost.measure(gtk4::Orientation::Vertical, wide);
                ghost.size_allocate(&at(0.0, 0.0, f64::from(wide), f64::from(high.max(48))), -1);
            }
            if let Some(field) = &*self.field.borrow() {
                field.measure(gtk4::Orientation::Horizontal, -1);
                field.measure(gtk4::Orientation::Vertical, place.w as i32);
                field.size_allocate(&at(place.x, place.y, place.w, place.h), -1);
            }
            if let Some(panel) = &*self.panel.borrow() {
                let room = (f64::from(height) - PANEL_TOP - PANEL_BOTTOM).max(160.0);
                panel.measure(gtk4::Orientation::Horizontal, -1);
                let (least, wanted, ..) =
                    panel.measure(gtk4::Orientation::Vertical, place.w as i32);
                let too_much = (f64::from(wanted) - room).max(0.0);
                let high =
                    (f64::from(wanted) - self.whole_rows(too_much, place.w)).max(f64::from(least));
                self.panel_height.set(high);
                panel.size_allocate(&at(place.x, PANEL_TOP, place.w, high), -1);
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let layer = self.obj();
            let (wide, high) = (f64::from(layer.width()), f64::from(layer.height()));
            let grow = self.grow.get().value;
            let colors = self.colors.get();
            snapshot.append_color(
                &gdk::RGBA::BLACK.with_alpha((0.32 * grow.clamp(0.0, 1.0)) as f32),
                &graphene::Rect::new(0.0, 0.0, wide as f32, high as f32),
            );
            let shadow = gdk::RGBA::BLACK.with_alpha(0.24);
            let fade = self.fade.get().value.clamp(0.0, 1.0);
            let end = layer.field_place();

            if let Some(panel) = &*self.panel.borrow()
                && fade > 0.0
            {
                let place = Place {
                    y: PANEL_TOP,
                    h: (self.panel_height.get() * self.unroll.get().value).max(1.0),
                    ..end
                };
                let shape = place.rounded(32.0);
                snapshot.push_opacity(fade);
                snapshot.append_outset_shadow(&shape, &shadow, 0.0, 10.0, 0.0, 40.0);
                snapshot.push_rounded_clip(&shape);
                snapshot.append_color(&colors.panel, shape.bounds());
                layer.snapshot_child(panel, snapshot);
                snapshot.pop();
                snapshot.pop();
            }

            let start = layer.pill_place().unwrap_or(end);
            let place = start.between(end, grow);
            let shape = place.rounded(lerp(24.0, 32.0, grow));
            let seen = grow.clamp(0.0, 1.0) as f32;
            snapshot.append_outset_shadow(
                &shape,
                &shadow.with_alpha(0.24 * seen),
                0.0,
                8.0,
                0.0,
                32.0,
            );
            snapshot.push_rounded_clip(&shape);
            snapshot.append_color(&mix(&colors.pill, &colors.field, grow), shape.bounds());
            let draw = |child: &Option<gtk4::Widget>, from: Place, seen: f64| {
                let Some(child) = child else { return };
                if seen <= 0.0 {
                    return;
                }
                snapshot.save();
                snapshot.translate(&graphene::Point::new(
                    (place.x - from.x) as f32,
                    (place.y - from.y + (place.h - from.h) / 2.0) as f32,
                ));
                snapshot.push_opacity(seen.min(1.0));
                layer.snapshot_child(child, snapshot);
                snapshot.pop();
                snapshot.restore();
            };
            draw(
                &self.ghost.borrow(),
                Place {
                    h: 48.0,
                    ..Place::default()
                },
                1.0 - (3.0 * grow).clamp(0.0, 1.0),
            );
            draw(
                &self.field.borrow(),
                end,
                ((grow - 0.2) / 0.4).clamp(0.0, 1.0),
            );
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    /// Over the whole window. It draws the field on its way between the pill
    /// and its place, and uncovers the panel below it, which keeps its size.
    pub struct SwitcherLayer(ObjectSubclass<layer_imp::SwitcherLayer>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl SwitcherLayer {
    fn field_place(&self) -> Place {
        let wide = f64::from(self.width());
        let w = FIELD_WIDTH.min(wide - 32.0).max(1.0);
        Place {
            x: ((wide - w) / 2.0).round(),
            y: FIELD_TOP,
            w,
            h: FIELD_HEIGHT,
        }
    }

    fn pill_place(&self) -> Option<Place> {
        let pill = self.imp().pill.borrow();
        let bounds = pill.as_ref()?.compute_bounds(self)?;
        Some(Place {
            x: f64::from(bounds.x()),
            y: f64::from(bounds.y()),
            w: f64::from(bounds.width()),
            h: f64::from(bounds.height()),
        })
    }

    fn panel_place(&self) -> Place {
        Place {
            y: PANEL_TOP,
            h: self.imp().panel_height.get(),
            ..self.field_place()
        }
    }

    fn go(&self, open: bool) {
        let imp = self.imp();
        imp.open.set(open);
        self.set_visible(true);
        let to = if open { 1.0 } else { 0.0 };
        let (mut grow, mut unroll, mut fade) = (imp.grow.get(), imp.unroll.get(), imp.fade.get());
        grow.go(to);
        fade.go(to);
        imp.grow.set(grow);
        imp.fade.set(fade);
        if open {
            unroll.jump(0.0);
            unroll.go(1.0);
            imp.unroll.set(unroll);
            imp.wait.set(0.07);
        }
        self.frame(0.0);
        motion::animate(self, &imp.running, |layer, dt| {
            let moving = layer.frame(dt);
            layer.imp().running.set(moving);
            moving
        });
    }

    fn frame(&self, dt: f64) -> bool {
        let imp = self.imp();
        let (mut grow, mut unroll, mut fade) = (imp.grow.get(), imp.unroll.get(), imp.fade.get());
        let wait = (imp.wait.get() - dt * motion::SPEED).max(0.0);
        imp.wait.set(wait);
        let mut moving = grow.step(dt);
        // The panel comes a little after the field
        if wait == 0.0 || !imp.open.get() {
            moving |= fade.step(dt) | unroll.step(dt);
        } else {
            moving = true;
        }
        // The pill takes over before the last of the swing
        if !imp.open.get() && grow.value.abs() < 0.004 {
            moving = false;
            grow.jump(0.0);
            fade.jump(0.0);
        }
        imp.grow.set(grow);
        imp.unroll.set(unroll);
        imp.fade.set(fade);
        if !moving && !imp.open.get() {
            self.set_visible(false);
            if let Some(pill) = &*imp.pill.borrow() {
                pill.set_opacity(1.0);
            }
        }
        self.queue_draw();
        moving
    }
}

#[derive(Clone)]
pub struct Switcher {
    pub root: SwitcherLayer,
    pub entry: gtk4::Text,
    ghost: PillContent,
    pill: Pill,
    rows: Rows,
    problem: gtk4::Label,
    empty: gtk4::Label,
    scroll: gtk4::ScrolledWindow,
}

impl Switcher {
    pub fn new(
        pill: &Pill,
        rows: RowCallbacks,
        on_search: Rc<dyn Fn(String)>,
        on_all: Rc<dyn Fn()>,
        on_close: Rc<dyn Fn()>,
    ) -> Self {
        let words = copy::shared();
        let root: SwitcherLayer = glib::Object::new();
        root.set_visible(false);

        let ghost = PillContent::new();
        ghost.root.add_css_class("hc-ghost");
        ghost.root.set_can_target(false);

        let field = gtk4::Box::builder()
            .spacing(14)
            .css_classes(["hc-switcher-field"])
            .build();
        field.append(&SignIcon::new(Sign::Search, 24));
        let entry = gtk4::Text::builder()
            .placeholder_text(&words.list.search)
            .hexpand(true)
            .build();
        field.append(&entry);

        let rows = Rows::new(rows);
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&rows.0.root)
            .overflow(gtk4::Overflow::Hidden)
            .css_classes(["hc-switcher-rows"])
            .build();
        let empty = gtk4::Label::builder()
            .label(&words.list.no_matches)
            .visible(false)
            .css_classes(["hc-list-empty"])
            .build();
        let foot = gtk4::Box::builder().spacing(8).margin_top(12).build();
        foot.append(
            &gtk4::Label::builder()
                .label("Enter")
                .valign(gtk4::Align::Center)
                .css_classes(["hc-key"])
                .build(),
        );
        foot.append(
            &gtk4::Label::builder()
                .label(&words.action.open)
                .hexpand(true)
                .xalign(0.0)
                .css_classes(["hc-row-line"])
                .build(),
        );
        let all = gtk4::Button::builder()
            .label(&words.list.all)
            .focusable(false)
            .css_classes(["hc-button"])
            .build();
        all.connect_clicked(move |_| on_all());
        foot.append(&all);
        let panel = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["hc-switcher-panel"])
            .build();
        let problem = problem_line();
        panel.append(&problem);
        panel.append(&scroll);
        panel.append(&empty);
        panel.append(&foot);

        let imp = root.imp();
        for (slot, child) in [
            (&imp.panel, panel.upcast::<gtk4::Widget>()),
            (&imp.ghost, ghost.root.clone().upcast()),
            (&imp.field, field.upcast()),
        ] {
            child.set_parent(&root);
            *slot.borrow_mut() = Some(child);
        }
        *imp.pill.borrow_mut() = Some(pill.root.clone().upcast());
        *imp.rows.borrow_mut() = Some(rows.0.root.clone());

        entry.connect_changed(move |entry| on_search(entry.text().to_string()));
        let click = gtk4::GestureClick::new();
        click.connect_pressed(move |gesture, _, x, y| {
            let Some(layer) = gesture.widget().and_downcast::<SwitcherLayer>() else {
                return;
            };
            if !layer.field_place().holds(x, y) && !layer.panel_place().holds(x, y) {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                on_close();
            }
        });
        root.add_controller(click);

        Self {
            root,
            entry,
            ghost,
            pill: pill.clone(),
            rows,
            problem,
            empty,
            scroll,
        }
    }

    pub fn set_colors(&self, colors: SwitcherColors) {
        self.root.imp().colors.set(colors);
        self.root.queue_draw();
    }

    pub fn set_title(&self, title: &str, waiting: usize) {
        self.ghost.set(title, waiting);
        self.pill.content.set(title, waiting);
    }

    pub fn is_open(&self) -> bool {
        self.root.imp().open.get()
    }

    pub fn open(&self) {
        self.pill.root.set_opacity(0.0);
        self.root.go(true);
        self.entry.grab_focus();
        self.rows.select_first();
        self.scroll.vadjustment().set_value(0.0);
    }

    pub fn close(&self) {
        if self.is_open() {
            self.root.go(false);
        }
    }

    /// Whether something was typed, which is gone then.
    pub fn clear(&self) -> bool {
        let typed = !self.entry.text().is_empty();
        self.entry.set_text("");
        typed
    }

    pub fn show(&self, feed: &ViewerHistoryFeed, searched: bool, now_ms: i64, today: &str) {
        let mut list = items(feed, searched, false, now_ms, today);
        if !searched {
            list.truncate(SHORT);
        }
        let before = self.rows.0.items.borrow().is_empty();
        self.rows.set_items(list);
        if self.rows.selected().is_none() || (before && !self.rows.is_empty()) {
            self.rows.select_first();
        }
        show_problem(&self.problem, &self.rows, feed.problem);
        self.empty
            .set_visible(self.rows.is_empty() && feed.problem.is_none());
        self.empty.set_label(if searched {
            &copy::shared().list.no_matches
        } else {
            &copy::shared().empty.conversations
        });
        self.scroll.set_visible(!self.rows.is_empty());
        self.root.queue_resize();
    }

    pub fn step(&self, by: isize) {
        if let Some(row) = self.rows.step(by) {
            keep_in_sight(&self.scroll, &row, &self.rows.0.root);
        }
    }

    pub fn step_answer(&self, by: isize) -> bool {
        self.rows.step_answer(by)
    }

    pub fn activate(&self) {
        self.rows.activate();
    }
}

fn keep_in_sight(scroll: &gtk4::ScrolledWindow, row: &gtk4::Button, inside: &gtk4::Box) {
    let Some(bounds) = row.compute_bounds(inside) else {
        return;
    };
    let (top, bottom) = (
        f64::from(bounds.y()),
        f64::from(bounds.y() + bounds.height()),
    );
    let adjustment = scroll.vadjustment();
    let (at, page) = (adjustment.value(), adjustment.page_size());
    let margin = f64::from(ROW_STEP) / 2.0;
    if top - margin < at {
        adjustment.set_value((top - margin).max(0.0));
    } else if bottom + margin > at + page {
        adjustment.set_value(bottom + margin - page);
    }
}

/* --------------------------------------------------------------------------
The page with all conversations
-------------------------------------------------------------------------- */

#[derive(Clone)]
pub struct ListPage {
    pub root: gtk4::Box,
    pub entry: gtk4::Text,
    /// Comes in with the page.
    pub clamp: ClampBin,
    rows: Rows,
    scroll: gtk4::ScrolledWindow,
    problem: gtk4::Label,
    empty: gtk4::Box,
    empty_title: gtk4::Label,
    empty_hint: gtk4::Label,
}

impl ListPage {
    pub fn new(rows: RowCallbacks, on_search: Rc<dyn Fn(String)>) -> Self {
        let words = copy::shared();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .vexpand(true)
            .build();
        let column = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["hc-list-page"])
            .build();
        let field = gtk4::Box::builder()
            .spacing(14)
            .css_classes(["hc-search-field"])
            .build();
        field.append(&SignIcon::new(Sign::Search, 20));
        let entry = gtk4::Text::builder()
            .placeholder_text(&words.list.search)
            .hexpand(true)
            .build();
        field.append(&entry);
        {
            let entry = entry.clone();
            let click = gtk4::GestureClick::new();
            click.connect_pressed(move |_, _, _, _| {
                entry.grab_focus();
            });
            field.add_controller(click);
        }
        column.append(&field);
        let problem = problem_line();
        column.append(&problem);

        let empty = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .visible(false)
            .css_classes(["hc-list-empty"])
            .build();
        let empty_title = gtk4::Label::builder().css_classes(["hc-row-title"]).build();
        let empty_hint = gtk4::Label::builder().css_classes(["hc-row-line"]).build();
        empty.append(&empty_title);
        empty.append(&empty_hint);
        column.append(&empty);

        let rows = Rows::new(rows);
        rows.0.root.add_css_class("hc-list-rows");
        column.append(&rows.0.root);

        let clamp = ClampBin::new(760);
        clamp.set_child(Some(&column));
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();
        root.append(&scroll);
        entry.connect_changed(move |entry| on_search(entry.text().to_string()));
        Self {
            root,
            entry,
            clamp,
            rows,
            scroll,
            problem,
            empty,
            empty_title,
            empty_hint,
        }
    }

    pub fn show(
        &self,
        feed: &ViewerHistoryFeed,
        loading: bool,
        searched: bool,
        now_ms: i64,
        today: &str,
    ) {
        self.rows
            .set_items(items(feed, searched, true, now_ms, today));
        let words = copy::shared();
        let (title, hint) = match (loading, searched) {
            (true, _) => (words.list.loading.as_str(), ""),
            (false, true) => (
                words.list.no_matches.as_str(),
                words.list.no_matches_hint.as_str(),
            ),
            (false, false) => (words.empty.conversations.as_str(), ""),
        };
        self.empty_title.set_label(title);
        self.empty_hint.set_label(hint);
        self.empty_hint.set_visible(!hint.is_empty());
        show_problem(&self.problem, &self.rows, feed.problem);
        self.empty
            .set_visible(self.rows.is_empty() && feed.problem.is_none());
    }

    pub fn select_turn(&self, turn_id: u64) {
        self.rows.select_turn(turn_id);
    }

    pub fn step(&self, by: isize) {
        if let Some(row) = self.rows.step(by) {
            let inside = self.rows.0.root.parent().and_downcast::<gtk4::Box>();
            if let Some(inside) = inside {
                keep_in_sight(&self.scroll, &row, &inside);
            }
        }
    }

    pub fn step_answer(&self, by: isize) -> bool {
        self.rows.step_answer(by)
    }

    pub fn activate(&self) {
        self.rows.activate();
    }

    /// Whether something was typed, which is gone then.
    pub fn clear(&self) -> bool {
        let typed = !self.entry.text().is_empty();
        self.entry.set_text("");
        typed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::PendingQuestion;

    fn active(id: u64, status: &str, question: Option<QuestionKind>) -> ViewerActiveThread {
        ViewerActiveThread {
            id: id.to_string(),
            turn_id: id,
            conversation_id: id,
            lane: "thread".into(),
            status: status.into(),
            profile: "default".into(),
            project_slug: None,
            elapsed_secs: 65,
            title: format!("Talk {id}"),
            request: String::new(),
            latest_status: None,
            pending_question: question.map(|kind| PendingQuestion {
                question: "Book  the\ntable?".into(),
                kind,
                asked_at_ms: 0,
            }),
            created_at: String::new(),
            is_stt: false,
        }
    }

    fn past(id: u64, date: &str, change: impl FnOnce(&mut HistoryEntry)) -> HistoryEntry {
        let mut entry: HistoryEntry = serde_json::from_value(serde_json::json!({
            "id": id.to_string(), "turnId": id, "conversationId": id,
            "title": format!("Talk {id}"), "request": "", "prompt": "", "snippet": "",
            "answerSnippet": "First  line", "badge": "", "profile": "", "lane": "thread",
            "createdDate": date, "createdAt": "", "status": "completed",
        }))
        .unwrap();
        change(&mut entry);
        entry
    }

    fn shown(feed: &ViewerHistoryFeed, searched: bool) -> Vec<String> {
        items(feed, searched, true, 0, "2026-12-30")
            .into_iter()
            .map(|item| match item {
                Item::Head(text) => format!("# {text}"),
                Item::Entry(entry) => {
                    let dot = if entry.unseen { " •" } else { "" };
                    format!("{} {:?}{dot}", entry.turn_id, entry.mark)
                }
            })
            .collect()
    }

    #[test]
    fn what_needs_someone_comes_before_what_nobody_has_seen_and_the_days() {
        let feed = ViewerHistoryFeed {
            problem: None,
            active_threads: vec![
                active(9, "needs_attention", Some(QuestionKind::YesNo)),
                active(8, "running", None),
                active(7, "queued", None),
            ],
            items: vec![
                past(6, "2026-12-30", |_| {}),
                past(5, "2026-12-30", |entry| {
                    entry.status = "failed".into();
                }),
                past(4, "2026-12-29", |entry| entry.unseen = true),
                past(3, "2026-12-29", |_| {}),
            ],
        };
        assert_eq!(
            shown(&feed, false),
            [
                "9 Question",
                "8 Running",
                "7 Queued",
                "# Not seen yet",
                "4 Done •",
                "# Today",
                "6 Done",
                "5 Failed",
                "# Yesterday",
                "3 Done",
            ]
        );
        // A search has its own order, and no days
        assert_eq!(
            shown(&feed, true)[3..],
            ["6 Done", "5 Failed", "4 Done •", "3 Done"]
        );
        assert_eq!(waiting(&feed), 1);
    }

    #[test]
    fn a_row_says_the_question_the_step_or_the_answer() {
        let words = copy::shared();
        let asks = active_entry(&active(1, "needs_attention", Some(QuestionKind::YesNo)));
        assert_eq!((asks.line.as_str(), asks.yes_no), ("Book the table?", true));
        let open = active_entry(&active(1, "needs_attention", Some(QuestionKind::Open)));
        assert!(!open.yes_no);
        let mut runs = active(1, "running", None);
        assert_eq!(active_entry(&runs).line, words.list.running);
        runs.latest_status = Some("Reading two pages".into());
        assert_eq!(active_entry(&runs).line, "Reading two pages");
        assert_eq!(active_entry(&runs).time, words.time.elapsed(65));
        let done = past_entry(&past(1, "2026-12-30", |_| {}), 0, "2026-12-30");
        assert_eq!(done.line, "First line");
    }
}
