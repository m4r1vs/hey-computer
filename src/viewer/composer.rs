//! The composer at the bottom of a conversation: the text, and one button that
//! always does what fits. With nothing typed it dictates, or stops the work;
//! with text it sends, queues, or answers. `Enter` does what the button shows.
//!
//! [`job`] decides what that is, without a display. Dictation is the work of
//! `npu-dictate`, which types into the field that has the focus.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

use gtk4::{gio, glib, prelude::*};
use hey_computer::copy;
use hey_computer::protocol::InboxMessage;

use super::icons::{Sign, SignIcon};
use super::markdown_view::clear_box;
use super::motion::{self, Spring};
use super::shape::{Blob, COOKIE4, Form, SOFT_BURST};

const DICTATE: &str = "npu-dictate";

/// Puts a single line into the middle of the bar.
const LINE_TOP: i32 = 13;

/// What the button does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Job {
    Dictate,
    /// Ends the dictation.
    Hear,
    #[default]
    Send,
    Queue,
    Stop,
    Answer,
}

/// What the composer knows about its conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Phase {
    pub working: bool,
    pub asked: bool,
}

pub fn job(phase: Phase, has_text: bool, can_dictate: bool, hearing: bool) -> Job {
    match (phase.asked, phase.working, has_text) {
        _ if hearing => Job::Hear,
        (true, _, true) => Job::Answer,
        (false, true, true) => Job::Queue,
        (false, true, false) => Job::Stop,
        (false, false, true) => Job::Send,
        (_, _, false) if can_dictate => Job::Dictate,
        (true, _, false) => Job::Answer,
        (false, false, false) => Job::Send,
    }
}

/// Where a written message goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goes {
    Answer,
    /// To the running answer, which it interrupts.
    Nudge,
    Queue,
    Send,
}

/// `nudge` is the wish to interrupt. The daemon takes whatever comes to a
/// conversation with an open question as the answer, so there is no nudge then.
pub fn goes(phase: Phase, nudge: bool) -> Goes {
    match (phase.asked, nudge, phase.working) {
        (true, _, _) => Goes::Answer,
        (false, true, _) => Goes::Nudge,
        (false, false, true) => Goes::Queue,
        (false, false, false) => Goes::Send,
    }
}

impl Job {
    /// The shape, how wide the button is for it, and the sign. An answer has its
    /// words instead, since what it does is not what the button mostly does.
    fn look(self) -> (Form, i32, Option<Sign>) {
        match self {
            Self::Dictate | Self::Hear => (Form::Circle, 48, Some(Sign::Mic)),
            Self::Send => (COOKIE4, 48, Some(Sign::Up)),
            Self::Queue => (Form::Pill(64.0 / 48.0), 64, Some(Sign::Clock)),
            Self::Stop => (SOFT_BURST, 48, Some(Sign::Stop)),
            Self::Answer => (Form::Pill(126.0 / 48.0), 126, None),
        }
    }

    fn says(self) -> &'static str {
        let words = copy::shared();
        match self {
            Self::Dictate => &words.composer.dictate,
            Self::Hear => &words.composer.stop_dictating,
            Self::Send => &words.composer.send,
            Self::Queue => &words.composer.queue,
            Self::Stop => &words.composer.stop,
            Self::Answer => &words.turn.send_answer,
        }
    }
}

struct Motion {
    wide: Cell<Spring>,
    clear: Cell<Spring>,
    running: Cell<bool>,
}

/// The one button. Its shape becomes that of the next job.
#[derive(Clone)]
struct ActButton {
    root: gtk4::Button,
    blob: Blob,
    sign: SignIcon,
    words: gtk4::Label,
    job: Rc<Cell<Option<Job>>>,
    motion: Rc<Motion>,
}

impl ActButton {
    fn new() -> Self {
        let blob = Blob::new(Form::Circle, 48, 48);
        let sign = SignIcon::new(Sign::Up, 24);
        let layers = gtk4::Overlay::builder().child(&blob).build();
        layers.add_overlay(&sign);
        let words = gtk4::Label::builder()
            .label(&copy::shared().turn.send_answer)
            .visible(false)
            .build();
        layers.add_overlay(&words);
        let root = gtk4::Button::builder()
            .child(&layers)
            .focusable(false)
            .valign(gtk4::Align::End)
            .width_request(48)
            .height_request(48)
            .css_classes(["hc-act"])
            .build();
        Self {
            root,
            blob,
            sign,
            words,
            job: Rc::default(),
            motion: Rc::new(Motion {
                wide: Cell::new(Spring::new(48.0, motion::FAST)),
                clear: Cell::new(Spring::new(1.0, motion::EFFECTS)),
                running: Cell::new(false),
            }),
        }
    }

    fn show(&self, job: Job, enabled: bool) {
        self.root.set_sensitive(enabled);
        let before = self.job.replace(Some(job));
        if before == Some(job) {
            return;
        }
        let (form, wide, sign) = job.look();
        set_css_flag(&self.root, "hc-hears", job == Job::Hear);
        self.root.set_tooltip_text(Some(job.says()));
        self.root
            .update_property(&[gtk4::accessible::Property::Label(job.says())]);
        self.blob.become_form(form, 0.0);
        let (mut width, mut clear) = (self.motion.wide.get(), self.motion.clear.get());
        width.go(f64::from(wide));
        if before.is_some_and(|before| before.look().2 != sign) {
            clear.jump(0.0);
            clear.go(1.0);
        }
        if let Some(sign) = sign {
            self.sign.set_sign(sign);
        }
        self.sign.set_visible(sign.is_some());
        self.words.set_visible(sign.is_none());
        self.motion.wide.set(width);
        self.motion.clear.set(clear);
        let (sign, words) = (self.sign.clone(), self.words.clone());
        let motion = Rc::clone(&self.motion);
        motion::animate(&self.root, &self.motion.running, move |root, dt| {
            let (mut width, mut clear) = (motion.wide.get(), motion.clear.get());
            let moving = width.step(dt) | clear.step(dt);
            motion.wide.set(width);
            motion.clear.set(clear);
            root.set_width_request(width.value.round() as i32);
            sign.set_opacity(clear.value.clamp(0.0, 1.0));
            words.set_opacity(clear.value.clamp(0.0, 1.0));
            motion.running.set(moving);
            moving
        });
    }
}

#[derive(Clone)]
pub struct ComposerCallbacks {
    pub on_send: Rc<dyn Fn()>,
    pub on_stop: Rc<dyn Fn()>,
    pub on_cycle_profile: Rc<dyn Fn()>,
    pub on_clear_card_changes: Rc<dyn Fn()>,
    /// Dictation did not start, with what the program said.
    pub on_dictation_failed: Rc<dyn Fn(String)>,
}

#[derive(Clone)]
pub struct ComposerWidgets {
    pub root: gtk4::Box,
    pub text_view: gtk4::TextView,
    changes_box: gtk4::Box,
    changes_summary: gtk4::Button,
    changes_detail: gtk4::Box,
    placeholder: gtk4::Label,
    profile: gtk4::Button,
    chips: gtk4::Revealer,
    button: ActButton,
    phase: Rc<Cell<Phase>>,
    /// The program for it is there.
    can_dictate: bool,
    hearing: Rc<Cell<bool>>,
    on_dictation_failed: Rc<dyn Fn(String)>,
    has_profile: Rc<Cell<bool>>,
}

impl ComposerWidgets {
    pub fn build(callbacks: ComposerCallbacks) -> Self {
        let words = copy::shared();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["hc-composer-wrap"])
            .build();

        // What was changed on cards goes along with the next message
        let changes_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .visible(false)
            .halign(gtk4::Align::Start)
            .css_classes(["hc-changes-chip"])
            .build();
        let changes_head = gtk4::Box::builder().spacing(4).build();
        let changes_summary = gtk4::Button::builder()
            .focusable(false)
            .css_classes(["hc-changes-text"])
            .build();
        let remove = &words.card.changes_remove;
        let changes_clear = gtk4::Button::builder()
            .child(&SignIcon::new(Sign::Close, 16))
            .focusable(false)
            .tooltip_text(remove)
            .css_classes(["hc-changes-clear"])
            .build();
        changes_clear.update_property(&[gtk4::accessible::Property::Label(remove)]);
        let changes_detail = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .visible(false)
            .css_classes(["hc-changes-lines"])
            .build();
        {
            let details = changes_detail.clone();
            changes_summary.connect_clicked(move |_| details.set_visible(!details.is_visible()));
        }
        {
            let clear = Rc::clone(&callbacks.on_clear_card_changes);
            changes_clear.connect_clicked(move |_| clear());
        }
        changes_head.append(&changes_summary);
        changes_head.append(&changes_clear);
        changes_box.append(&changes_head);
        changes_box.append(&changes_detail);
        root.append(&changes_box);

        let bar = gtk4::Box::builder().css_classes(["hc-composer"]).build();

        let profile = gtk4::Button::builder()
            .focusable(false)
            .tooltip_text("/fast · /deep · /carbon")
            .valign(gtk4::Align::End)
            .css_classes(["hc-profile"])
            .build();
        {
            let cycle = Rc::clone(&callbacks.on_cycle_profile);
            profile.connect_clicked(move |_| cycle());
        }
        let chips = gtk4::Revealer::builder()
            .child(&profile)
            .transition_type(gtk4::RevealerTransitionType::SlideRight)
            .transition_duration(200)
            .valign(gtk4::Align::End)
            .build();
        bar.append(&chips);

        let text_view = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .accepts_tab(false)
            .top_margin(LINE_TOP)
            .bottom_margin(LINE_TOP)
            .css_classes(["hc-composer-input"])
            .build();
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .max_content_height(130 + 2 * LINE_TOP)
            .propagate_natural_height(true)
            .child(&text_view)
            .build();
        let placeholder = gtk4::Label::builder()
            .label(&words.ask.placeholder)
            .halign(gtk4::Align::Start)
            .valign(gtk4::Align::Start)
            .margin_top(LINE_TOP)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .can_target(false)
            .css_classes(["hc-composer-hint"])
            .build();
        let input = gtk4::Overlay::builder()
            .child(&scroll)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .css_classes(["hc-composer-text"])
            .build();
        input.add_overlay(&placeholder);
        bar.append(&input);

        let button = ActButton::new();
        bar.append(&button.root);
        root.append(&bar);

        let composer = Self {
            root,
            text_view,
            changes_box,
            changes_summary,
            changes_detail,
            placeholder,
            profile,
            chips,
            button,
            phase: Rc::default(),
            can_dictate: on_path(DICTATE),
            hearing: Rc::default(),
            on_dictation_failed: callbacks.on_dictation_failed,
            has_profile: Rc::default(),
        };
        composer.paint();
        {
            let c = composer.clone();
            composer
                .text_view
                .buffer()
                .connect_changed(move |_| c.paint());
        }
        {
            let c = composer.clone();
            composer
                .text_view
                .connect_has_focus_notify(move |_| c.show_chips());
        }
        {
            let c = composer.clone();
            let (send, stop) = (callbacks.on_send, callbacks.on_stop);
            composer
                .button
                .root
                .connect_clicked(move |_| match c.job() {
                    Job::Dictate | Job::Hear => c.toggle_dictation(),
                    Job::Stop => stop(),
                    Job::Send | Job::Queue | Job::Answer => send(),
                });
        }
        {
            // The space around the text is a part of the field
            let click = gtk4::GestureClick::new();
            let text = composer.text_view.clone();
            click.connect_released(move |_, _, _, _| {
                text.grab_focus();
            });
            bar.add_controller(click);
        }
        composer
    }

    pub fn text(&self) -> String {
        let buf = self.text_view.buffer();
        buf.text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string()
    }

    pub fn set_text(&self, value: &str) {
        self.text_view.buffer().set_text(value);
    }

    /// Something that was not sent comes back, in front of what was typed since.
    pub fn give_back(&self, text: &str) {
        self.set_text(&both(text, &self.text()));
    }

    pub fn clear(&self) {
        self.set_text("");
    }

    pub fn focus_end(&self) {
        self.text_view.grab_focus();
        let buf = self.text_view.buffer();
        let end = buf.end_iter();
        buf.place_cursor(&end);
    }

    fn job(&self) -> Job {
        job(
            self.phase.get(),
            !self.text().trim().is_empty(),
            self.can_dictate,
            self.hearing.get(),
        )
    }

    fn paint(&self) {
        let words = copy::shared();
        let (job, phase) = (self.job(), self.phase.get());
        let empty = self.text_view.buffer().char_count() == 0;
        self.placeholder.set_visible(empty);
        self.placeholder.set_label(if job == Job::Hear {
            &words.composer.listening
        } else if phase.asked {
            &words.turn.answer_hint
        } else if phase.working {
            &words.ask.queue_placeholder
        } else {
            &words.ask.placeholder
        });
        let needs_text = matches!(job, Job::Send | Job::Queue | Job::Answer);
        let blank = self.text().trim().is_empty();
        self.button.show(job, !(needs_text && blank));
    }

    fn show_chips(&self) {
        let shown = self.text_view.has_focus() || self.has_profile.get();
        self.chips.set_reveal_child(shown);
    }

    /// Starts `npu-dictate`, or ends it. It has no way to say on its own that it
    /// is done, so it is asked for as long as it listens.
    fn toggle_dictation(&self) {
        self.focus_end();
        let ends = self.hearing.get();
        self.hearing.set(!ends);
        self.paint();
        let c = self.clone();
        glib::spawn_future_local(async move {
            let started = gio::spawn_blocking(|| dictate(&["toggle"])).await;
            let failure = match started {
                Ok(Ok(_)) => None,
                Ok(Err(said)) => Some(said),
                Err(_) => Some(String::new()),
            };
            if let Some(said) = failure {
                c.hearing.set(false);
                c.paint();
                (c.on_dictation_failed)(said);
                return;
            }
            // The first look may be too early
            let mut idle = 0;
            while !ends && c.hearing.get() && idle < 2 {
                glib::timeout_future(Duration::from_millis(400)).await;
                let state = gio::spawn_blocking(|| dictate(&["status"])).await;
                let listens = matches!(&state, Ok(Ok(said)) if said.contains("recording"));
                idle = if listens { 0 } else { idle + 1 };
            }
            if !ends {
                c.hearing.set(false);
                c.paint();
            }
        });
    }

    pub fn update_state(&self, profile: &str, phase: Phase, unsent_changes: &[(String, String)]) {
        let profile = Some(profile.trim()).filter(|p| !p.is_empty());
        let profile = profile.unwrap_or("auto");
        self.profile.set_label(profile);
        let chosen = profile != "auto";
        set_css_flag(&self.profile, "hc-chosen", chosen);
        self.has_profile.set(chosen);
        self.show_chips();
        self.phase.set(phase);
        self.paint();

        clear_box(&self.changes_detail);
        self.changes_box.set_visible(!unsent_changes.is_empty());
        let words = &copy::shared().card;
        self.changes_summary.set_label(&match unsent_changes.len() {
            0 | 1 => words.changes_chip_one.clone(),
            n => words.changes_chip_many.replace("{n}", &n.to_string()),
        });
        for (title, line) in unsent_changes {
            self.changes_detail.append(
                &gtk4::Label::builder()
                    .label(format!("{title}: {line}"))
                    .xalign(0.0)
                    .wrap(true)
                    .build(),
            );
        }
    }
}

fn both(first: &str, then: &str) -> String {
    if then.trim().is_empty() {
        return first.to_string();
    }
    format!("{first}\n\n{then}")
}

fn on_path(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            dir.join(program)
                .metadata()
                .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
        })
    })
}

/// Runs the program, and returns what it said, or the last line of its complaint.
fn dictate(args: &[&str]) -> Result<String, String> {
    let done = Command::new(DICTATE)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| err.to_string())?;
    if done.status.success() {
        return Ok(String::from_utf8_lossy(&done.stdout).trim().to_string());
    }
    let said = String::from_utf8_lossy(&done.stderr);
    Err(said.trim().lines().last().unwrap_or_default().to_string())
}

/* --------------------------------------------------------------------------
What waits for its turn
-------------------------------------------------------------------------- */

/// A follow-up of this window that was not asked yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// Of this window, as the daemon gives its number only later.
    pub key: u64,
    pub conversation: u64,
    pub text: String,
    pub profile: Option<String>,
    /// The number of its turn, once the daemon has it.
    pub turn: Option<u64>,
}

/// A message below the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingLine {
    pub text: String,
    /// The turn it will be. Without one nobody can take it back yet.
    pub turn: Option<u64>,
}

#[derive(Debug, Default)]
pub struct WaitingList {
    sent: RefCell<Vec<Waiting>>,
    /// Turns that were taken back. The daemon still has them in its list.
    taken_back: RefCell<HashSet<u64>>,
    next: Cell<u64>,
}

/// Whether this is what the daemon tells.
fn is_told(waiting: &Waiting, told: &InboxMessage) -> bool {
    match (waiting.turn, told.turn_id) {
        (Some(own), Some(turn)) => own == turn,
        // An older daemon does not tell the turn, and a younger one may be faster
        // than its reply
        _ => waiting.text == told.text,
    }
}

impl WaitingList {
    pub fn add(&self, conversation: u64, text: String, profile: Option<String>) -> u64 {
        let key = self.next.get();
        self.next.set(key + 1);
        self.sent.borrow_mut().push(Waiting {
            key,
            conversation,
            text,
            profile,
            turn: None,
        });
        key
    }

    pub fn taken(&self, key: u64, turn: u64) {
        for waiting in self.sent.borrow_mut().iter_mut() {
            if waiting.key == key {
                waiting.turn = Some(turn);
            }
        }
    }

    /// The one that gets this turn, if this window has sent it.
    pub fn of_turn(&self, turn: u64) -> Option<Waiting> {
        let sent = self.sent.borrow();
        sent.iter().find(|w| w.turn == Some(turn)).cloned()
    }

    /// The daemon never had it.
    pub fn drop_it(&self, key: u64) {
        self.sent.borrow_mut().retain(|waiting| waiting.key != key);
    }

    pub fn take_back(&self, turn: u64) {
        self.taken_back.borrow_mut().insert(turn);
    }

    /// That did not work, so it waits again.
    pub fn put_back(&self, turn: u64) {
        self.taken_back.borrow_mut().remove(&turn);
    }

    /// A turn began. `told` are the messages that wait behind it.
    pub fn began(&self, conversation: u64, turn: u64, told: &[InboxMessage]) {
        self.sent.borrow_mut().retain(|waiting| {
            waiting.conversation != conversation
                || waiting.turn.is_none()
                || waiting.turn != Some(turn) && told.iter().any(|told| is_told(waiting, told))
        });
    }

    /// Nothing of the conversation runs any more.
    pub fn ended(&self, conversation: u64) {
        self.sent
            .borrow_mut()
            .retain(|waiting| waiting.conversation != conversation || waiting.turn.is_none());
    }

    /// Those of the daemon in its order, then what it does not have yet.
    pub fn lines(&self, conversation: u64, told: &[InboxMessage]) -> Vec<WaitingLine> {
        let (sent, taken_back) = (self.sent.borrow(), self.taken_back.borrow());
        let mut left: Vec<&Waiting> = sent
            .iter()
            .filter(|waiting| waiting.conversation == conversation)
            .collect();
        let mut lines = Vec::new();
        for told in told {
            let own = left.iter().position(|waiting| is_told(waiting, told));
            let own = own.map(|at| left.remove(at));
            lines.push(WaitingLine {
                text: told.text.clone(),
                turn: told.turn_id.or(own.and_then(|waiting| waiting.turn)),
            });
        }
        lines.extend(left.into_iter().map(|waiting| WaitingLine {
            text: waiting.text.clone(),
            turn: waiting.turn,
        }));
        lines.retain(|line| line.turn.is_none_or(|turn| !taken_back.contains(&turn)));
        lines
    }
}

/// Parse an optional leading slash profile command (`/fast`, `/deep`, `/d`, `/carbon`,
/// `/c`, or `/<configured-profile>`) from composer text, returning `(profile, rest)`.
pub fn parse_composer_slash_prefix(
    raw: &str,
    available_profiles: &[String],
) -> (Option<String>, String) {
    let trimmed = raw.trim();
    let Some(after_slash) = trimmed.strip_prefix('/') else {
        return (None, trimmed.to_string());
    };
    let Some(ws_idx) = after_slash.find(char::is_whitespace) else {
        return (None, trimmed.to_string());
    };
    let cmd = after_slash[..ws_idx].to_ascii_lowercase();
    let rest = after_slash[ws_idx..].trim();
    if rest.is_empty() {
        return (None, trimmed.to_string());
    }
    let resolved = match cmd.as_str() {
        "fast" | "f" => Some("fast".to_string()),
        "deep" | "d" => Some("deep".to_string()),
        "carbon" | "c" => Some("carbon".to_string()),
        other => available_profiles
            .iter()
            .find(|p| p.eq_ignore_ascii_case(other))
            .cloned(),
    };
    match resolved {
        Some(profile) => (Some(profile), rest.to_string()),
        None => (None, trimmed.to_string()),
    }
}

fn set_css_flag(widget: &impl IsA<gtk4::Widget>, class: &str, enabled: bool) {
    if enabled {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST: Phase = Phase {
        working: false,
        asked: false,
    };
    const WORK: Phase = Phase {
        working: true,
        asked: false,
    };
    const ASKED: Phase = Phase {
        working: true,
        asked: true,
    };

    #[test]
    fn the_button_does_what_fits() {
        for (phase, empty, typed) in [
            (REST, Job::Dictate, Job::Send),
            (WORK, Job::Stop, Job::Queue),
            (ASKED, Job::Dictate, Job::Answer),
        ] {
            assert_eq!(job(phase, false, true, false), empty, "{phase:?}");
            assert_eq!(job(phase, true, true, false), typed, "{phase:?}");
            assert_eq!(job(phase, true, true, true), Job::Hear, "{phase:?}");
        }
    }

    #[test]
    fn without_the_program_nothing_offers_to_dictate() {
        assert_eq!(job(REST, false, false, false), Job::Send);
        assert_eq!(job(ASKED, false, false, false), Job::Answer);
        assert_eq!(job(WORK, false, false, false), Job::Stop);
    }

    #[test]
    fn nothing_nudges_while_a_question_is_open() {
        for nudge in [false, true] {
            assert_eq!(goes(ASKED, nudge), Goes::Answer);
        }
        assert_eq!(goes(WORK, true), Goes::Nudge);
        assert_eq!(goes(WORK, false), Goes::Queue);
        assert_eq!(goes(REST, false), Goes::Send);
    }

    #[test]
    fn what_comes_back_does_not_replace_what_was_typed() {
        assert_eq!(both("and tomorrow?", " \n"), "and tomorrow?");
        assert_eq!(both("and tomorrow?", "new"), "and tomorrow?\n\nnew");
    }

    fn line(text: &str, turn: Option<u64>) -> WaitingLine {
        WaitingLine {
            text: text.to_string(),
            turn,
        }
    }

    fn told(text: &str, turn_id: Option<u64>) -> InboxMessage {
        InboxMessage {
            at_ms: 0,
            from: "user".to_string(),
            text: text.to_string(),
            turn_id,
        }
    }

    #[test]
    fn a_message_can_be_taken_back_once_its_turn_is_known() {
        let list = WaitingList::default();
        let key = list.add(7, "and tomorrow?".to_string(), Some("deep".to_string()));
        list.add(8, "somewhere else".to_string(), None);
        assert_eq!(list.lines(7, &[]), [line("and tomorrow?", None)]);
        // The daemon may tell it before it has answered
        assert_eq!(
            list.lines(7, &[told("and tomorrow?", Some(12))]),
            [line("and tomorrow?", Some(12))]
        );
        list.taken(key, 12);
        assert_eq!(list.of_turn(12).unwrap().profile.as_deref(), Some("deep"));
        let both = [
            told("from the phone", Some(11)),
            told("and tomorrow?", Some(12)),
        ];
        let phone = line("from the phone", Some(11));
        assert_eq!(
            list.lines(7, &both),
            [phone.clone(), line("and tomorrow?", Some(12))]
        );
        // The daemon goes on telling it, but it is gone
        list.take_back(12);
        assert_eq!(list.lines(7, &both), [phone]);
        list.take_back(11);
        assert_eq!(list.lines(7, &both), []);
        list.put_back(12);
        assert_eq!(list.lines(7, &both), [line("and tomorrow?", Some(12))]);
    }

    /// Its list has no turns, so only the one who sent a message knows it.
    #[test]
    fn with_an_older_daemon_only_the_own_messages_can_be_taken_back() {
        let list = WaitingList::default();
        let key = list.add(7, "and tomorrow?".to_string(), None);
        list.taken(key, 12);
        let both = [told("from the phone", None), told("and tomorrow?", None)];
        assert_eq!(
            list.lines(7, &both),
            [
                line("from the phone", None),
                line("and tomorrow?", Some(12))
            ]
        );
        list.take_back(12);
        assert_eq!(list.lines(7, &both), [line("from the phone", None)]);
    }

    #[test]
    fn two_messages_with_the_same_words_are_two() {
        let list = WaitingList::default();
        for turn in [12, 13] {
            let key = list.add(7, "go on".to_string(), None);
            list.taken(key, turn);
        }
        list.take_back(12);
        let both = [told("go on", Some(12)), told("go on", Some(13))];
        assert_eq!(list.lines(7, &both), [line("go on", Some(13))]);
    }

    #[test]
    fn a_message_whose_turn_began_waits_no_more() {
        let list = WaitingList::default();
        let add = |text: &str| list.add(7, text.to_string(), None);
        let (first, second) = (add("one"), add("two"));
        list.taken(first, 12);
        list.taken(second, 13);
        add("three");
        let behind = [told("two", Some(13))];
        list.began(7, 12, &behind);
        assert_eq!(list.of_turn(12), None);
        assert_eq!(list.lines(7, &behind).len(), 2);
        list.ended(7);
        assert_eq!(list.of_turn(13), None);
        assert_eq!(
            list.lines(7, &[]),
            [line("three", None)],
            "it is still on its way"
        );
    }

    #[test]
    fn parses_slash_profile_prefixes_cleanly() {
        let profiles = vec![
            "fast".to_string(),
            "deep".to_string(),
            "carbon".to_string(),
            "research".to_string(),
        ];
        assert_eq!(
            parse_composer_slash_prefix("/fast summarize this", &profiles),
            (Some("fast".into()), "summarize this".into())
        );
        assert_eq!(
            parse_composer_slash_prefix("/d compare architectures", &profiles),
            (Some("deep".into()), "compare architectures".into())
        );
        assert_eq!(
            parse_composer_slash_prefix("/c deep dive", &profiles),
            (Some("carbon".into()), "deep dive".into())
        );
        assert_eq!(
            parse_composer_slash_prefix("/research check paper", &profiles),
            (Some("research".into()), "check paper".into())
        );
        assert_eq!(
            parse_composer_slash_prefix("/unknown hello", &profiles),
            (None, "/unknown hello".into())
        );
        assert_eq!(
            parse_composer_slash_prefix("/deep", &profiles),
            (None, "/deep".into())
        );
    }
}
