//! The composer at the bottom of a conversation: the text, and one button that
//! always does what fits. With nothing typed it dictates, or stops the work;
//! with text it sends, queues, or answers. `Enter` does what the button shows.
//!
//! The bar is the vessel of the wave, and Computer's face sits behind its edge
//! ([`WaveBar`]): what the two do says what the conversation is at ([`state`]).
//!
//! [`job`] decides what the button does, without a display. Dictation is the work of
//! `npu-dictate`, which types into the field that has the focus.

use std::cell::Cell;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

use crate::copy;
use crate::look::bar::{State, Tones};
use crate::look::face::Look;
use gtk4::{gio, glib, graphene, prelude::*};

use super::icons::{Sign, SignIcon};
use super::markdown_view::clear_box;
use super::motion::{self, Spring};
use super::shape::{Blob, COOKIE4, COOKIE9, Form, SOFT_BURST};
use super::wave::{Fitting, Pushed, WaveBar};

const DICTATE: &str = "npu-dictate";

/// Of the button.
const SIZE: i32 = 48;
pub const LARGE: i32 = 64;

/// Puts a single line into the middle of the bar.
const LINE_TOP: i32 = 13;

const FITTING: Fitting = Fitting {
    radius: 40.0,
    face: 52.0,
    seat: 68.0,
    button: 40.0,
};

/// Where a question or the end of an answer stands, seen from the corner of the
/// bar: in the column above it.
const ABOVE: Look = Look::At(300.0, -104.0);

/// How far the button turns with each new job.
const JOB_TURN: f64 = std::f64::consts::FRAC_PI_2;

/// It turns on while it stops something, once in nine seconds.
const TURN_EVERY: Duration = Duration::from_millis(40);
const TURN: f64 = std::f64::consts::TAU / 9.0 * 0.04;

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
    /// The first words of the answer are there.
    pub answering: bool,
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
        _ => Job::Send,
    }
}

/// What the wave and the face show. `ended` is how the work ended that was seen
/// here: [`State::Answer`], [`State::Stopped`], or [`State::Rest`] for none.
fn state(phase: Phase, has_text: bool, hearing: bool, ended: State) -> State {
    match (phase.asked, phase.working, has_text) {
        _ if hearing => State::Listening,
        (true, _, false) => State::Question,
        (false, true, _) if phase.answering => State::Answering,
        (false, true, _) => State::Thinking,
        (_, _, true) => State::Typing,
        (false, false, false) => ended,
    }
}

impl Job {
    /// The shape, how wide the button is for it, and the sign. In the app an answer
    /// has its words instead, since what it does is not what the button mostly does.
    /// The large one of the overlay keeps its width.
    fn look(self, large: bool) -> (Form, i32, Option<Sign>) {
        let size = if large { LARGE } else { SIZE };
        match self {
            Self::Dictate if large => (COOKIE9, size, Some(Sign::Mic)),
            Self::Dictate => (Form::Circle, size, Some(Sign::Mic)),
            Self::Send => (COOKIE4, size, Some(Sign::Up)),
            Self::Queue if large => (COOKIE4, size, Some(Sign::Clock)),
            Self::Queue => (Form::Pill(64.0 / 48.0), 64, Some(Sign::Clock)),
            Self::Hear | Self::Stop => (SOFT_BURST, size, Some(Sign::Stop)),
            Self::Answer if large => (COOKIE4, size, Some(Sign::Check)),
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

/// The one button, here and in the overlay. Its shape becomes that of the next job.
#[derive(Clone)]
pub struct ActButton {
    pub root: gtk4::Button,
    large: bool,
    blob: Blob,
    sign: SignIcon,
    words: gtk4::Label,
    job: Rc<Cell<Option<Job>>>,
    angle: Rc<Cell<f64>>,
    turning: Rc<Cell<bool>>,
    motion: Rc<Motion>,
}

impl ActButton {
    pub fn new(large: bool) -> Self {
        let (form, size, _) = Job::Dictate.look(large);
        let blob = Blob::new(form, size, size);
        let sign = SignIcon::new(Sign::Up, if large { 30 } else { 24 });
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
            .width_request(size)
            .height_request(size)
            .css_classes(["hc-act"])
            .build();
        let button = Self {
            root,
            large,
            blob,
            sign,
            words,
            job: Rc::default(),
            angle: Rc::default(),
            turning: Rc::default(),
            motion: Rc::new(Motion {
                wide: Cell::new(Spring::new(f64::from(size), motion::FAST)),
                clear: Cell::new(Spring::new(1.0, motion::EFFECTS)),
                running: Cell::new(false),
            }),
        };
        let shown = button.clone();
        button.blob.connect_map(move |_| shown.turn_on());
        button
    }

    /// While it stops something and can be seen.
    fn turn_on(&self) {
        if !self.turns() || self.turning.replace(true) {
            return;
        }
        let button = self.clone();
        glib::timeout_add_local(TURN_EVERY, move || {
            if !button.turns() {
                button.turning.set(false);
                return glib::ControlFlow::Break;
            }
            if motion::animated() {
                button.angle.set(button.angle.get() + TURN);
                button.blob.turn_by(TURN);
            }
            glib::ControlFlow::Continue
        });
    }

    fn turns(&self) -> bool {
        self.blob.is_mapped() && matches!(self.job.get(), Some(Job::Hear | Job::Stop))
    }

    /// What it did the last time it was shown.
    pub fn job(&self) -> Option<Job> {
        self.job.get()
    }

    pub fn show(&self, job: Job, enabled: bool) {
        self.root.set_sensitive(enabled);
        let before = self.job.replace(Some(job));
        if before == Some(job) {
            return;
        }
        let (form, wide, sign) = job.look(self.large);
        set_css_flag(&self.root, "hc-dictates", job == Job::Dictate);
        self.root.set_tooltip_text(Some(job.says()));
        self.root
            .update_property(&[gtk4::accessible::Property::Label(job.says())]);
        self.angle.set(self.angle.get() + JOB_TURN);
        self.blob.become_form(form, self.angle.get());
        self.turn_on();
        let (mut width, mut clear) = (self.motion.wide.get(), self.motion.clear.get());
        width.go(f64::from(wide));
        if before.is_some_and(|before| before.look(self.large).2 != sign) {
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
    wave: WaveBar,
    button: ActButton,
    phase: Rc<Cell<Phase>>,
    /// The program for it is there.
    can_dictate: bool,
    hearing: Rc<Cell<bool>>,
    ended: Rc<Cell<State>>,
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

        let wave = WaveBar::new(FITTING, 11);
        wave.look_at(State::Question, Some(ABOVE));
        wave.look_at(State::Answer, Some(ABOVE));
        let bar = gtk4::Box::builder()
            .css_classes(["hc-composer-row"])
            .build();

        let profile = gtk4::Button::builder()
            .focusable(false)
            .tooltip_text("/fast · /deep")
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

        let button = ActButton::new(false);
        // At the wall of the vessel, and it goes along when that gives way
        let pushed = Pushed::by_right_wall(&wave, &button.root);
        pushed.set_valign(gtk4::Align::End);
        bar.append(&pushed);
        let field = gtk4::Overlay::builder()
            .child(&wave)
            .css_classes(["hc-composer"])
            .build();
        field.add_overlay(&bar);
        // The text says how high it is
        field.set_measure_overlay(&bar, true);
        root.append(&field);

        let composer = Self {
            root,
            text_view,
            changes_box,
            changes_summary,
            changes_detail,
            placeholder,
            profile,
            chips,
            wave,
            button,
            phase: Rc::default(),
            can_dictate: on_path(DICTATE),
            hearing: Rc::default(),
            ended: Rc::new(Cell::new(State::Rest)),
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
                .buffer()
                .connect_cursor_position_notify(move |_| {
                    // Once the text has its new lines
                    let c = c.clone();
                    glib::idle_add_local_once(move || look_at_caret(&c.text_view, &c.wave));
                });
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

    /// The colors of the wave and the face, which the style sheet does not reach.
    pub fn set_tones(&self, tones: Tones) {
        self.wave.set_tones(tones);
    }

    /// The face looks at the pointer on `area`.
    pub fn follow(&self, area: &impl IsA<gtk4::Widget>) {
        self.wave.follow(area);
    }

    /// The window does not have the focus.
    pub fn set_away(&self, away: bool) {
        self.wave.set_away(away);
    }

    /// The work goes on with its next step.
    pub fn step(&self) {
        self.wave.step();
    }

    /// How the work ended that was seen here, for the next paint. See [`state`].
    pub fn ended(&self, how: State) {
        self.ended.set(how);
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
        let typed = self.text();
        self.set_text(format!("{text}\n\n{typed}").trim_end());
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
        if !blank || phase.working {
            self.ended.set(State::Rest);
        }
        let state = state(phase, !blank, self.hearing.get(), self.ended.get());
        self.wave.set_state(state);
        // The grey of a hint is too weak on the darker wave
        let is_dark = matches!(state, State::Thinking | State::Answering | State::Listening);
        set_css_flag(&self.placeholder, "hc-on-wave", is_dark);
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

    /// For what changes while an answer grows.
    pub fn set_phase(&self, phase: Phase) {
        if self.phase.replace(phase) != phase {
            self.paint();
        }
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

/// Where the face looks while somebody types.
pub fn look_at_caret(text: &gtk4::TextView, wave: &WaveBar) {
    let (caret, _) = text.cursor_locations(None);
    let (x, y) = text.buffer_to_window_coords(
        gtk4::TextWindowType::Widget,
        caret.x(),
        caret.y() + caret.height() / 2,
    );
    let at = text.compute_point(wave, &graphene::Point::new(x as f32, y as f32));
    let at = at.map(|at| Look::At(f64::from(at.x()), f64::from(at.y())));
    wave.look_at(State::Typing, at);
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

/// Parse an optional leading slash profile command (`/fast`, `/deep`, `/d`, or
/// `/<configured-profile>`) from composer text, returning `(profile, rest)`.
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
        answering: false,
        asked: false,
    };
    const WORK: Phase = Phase {
        working: true,
        ..REST
    };
    const WORDS: Phase = Phase {
        answering: true,
        ..WORK
    };
    const ASKED: Phase = Phase {
        asked: true,
        ..WORDS
    };

    #[test]
    fn the_button_does_what_fits() {
        for (phase, empty, typed) in [
            (REST, Job::Dictate, Job::Send),
            (WORK, Job::Stop, Job::Queue),
            (WORDS, Job::Stop, Job::Queue),
            (ASKED, Job::Dictate, Job::Answer),
        ] {
            assert_eq!(job(phase, false, true, false), empty, "{phase:?}");
            assert_eq!(job(phase, true, true, false), typed, "{phase:?}");
            assert_eq!(job(phase, true, true, true), Job::Hear, "{phase:?}");
        }
    }

    #[test]
    fn the_wave_shows_what_the_conversation_is_at() {
        for (phase, ended, empty, typed) in [
            (REST, State::Rest, State::Rest, State::Typing),
            (REST, State::Answer, State::Answer, State::Typing),
            (WORK, State::Rest, State::Thinking, State::Thinking),
            (WORDS, State::Rest, State::Answering, State::Answering),
            (ASKED, State::Rest, State::Question, State::Typing),
        ] {
            assert_eq!(state(phase, false, false, ended), empty, "{phase:?}");
            assert_eq!(state(phase, true, false, ended), typed, "{phase:?}");
            assert_eq!(state(phase, true, true, ended), State::Listening);
        }
    }

    #[test]
    fn without_the_program_nothing_offers_to_dictate() {
        for (phase, empty) in [(REST, Job::Send), (ASKED, Job::Send), (WORK, Job::Stop)] {
            assert_eq!(job(phase, false, false, false), empty, "{phase:?}");
        }
    }

    #[test]
    fn parses_slash_profile_prefixes_cleanly() {
        let profiles = vec![
            "fast".to_string(),
            "deep".to_string(),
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
