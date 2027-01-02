//! What happens: from the key to the answer and back.
//!
//! [`Flow`] is the only one who knows what is going on ([`At`]). It hears the voice (`feed`), other
//! programs (`door`), the daemon and the hands of the user, and tells the field, the answer and the
//! `stage` what to show.
//!
//! - **One conversation at a time.** A new question leaves the running turn to the daemon, which then
//!   tells its answer in a notification, as with every turn that nobody watches. So does closing.
//! - **Spoken words go where the user looks** ([`Destination`]): a question is answered, the app's
//!   window with the focus goes on, and everything else is new. The places are asked when the key goes
//!   down, because the field takes the focus away.
//! - **The button is a key of the field, and so is Space below an answer while the field is empty.** What is
//!   said with them is for the conversation here, like what is typed.
//! - **Who speaks gets a spoken answer.** It is read from the stream, so the stream stays until the end.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use gtk4::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use markdown_reformed::without_slots;
use tokio::sync::mpsc::UnboundedSender;
use wayland_shell_daemon::protocol::{self, FromShell};
use wayland_shell_daemon::theme;

use super::answer::Answer;
use super::door::{Caller, Subject};
use super::feed::{self, Feed};
use super::field::Field;
use super::sounds::{Sound, Sounds};
use super::stage::{Moment, Parts, Stage, role};
use crate::config::Config;
use crate::copy;
use crate::look::bar::{Phase as FacePhase, State, Tones};
use crate::look::motion::{SPEED, sped_up};
use crate::menus::context::{self, Context, Places};
use crate::menus::daemon::Daemon;
use crate::menus::settings::Settings;
use crate::protocol::{AttachmentKind, InputSource, QuestionKind, WidgetActionOutcome};
use crate::transport::Transport;
use crate::viewer::cards::CardCallbacks;
use crate::viewer::composer::{Job, Phase, job, look_at_caret, parse_composer_slash_prefix};
use crate::viewer::instance::{self, OpenWindow};
use crate::viewer::markdown_view::MarkdownViewCallbacks;
use crate::viewer::pictures;
use crate::viewer::stream::{
    self, AskStreamParams, CardActionReply, CardPictureRequest, CardPictures, CardPress,
    StartedTurn, StreamUiEvent,
};
use crate::viewer::theme::{DesktopTheme, app_roles, build_css};
use crate::viewer::views::ViewCallbacks;
use crate::viewer_core::palette::load_wallpaper_palette;
use crate::viewer_core::speaker::Speaker;
use crate::viewer_core::voice::{Destination, Failure, HoldEvent, Place, Verdict, What};

/// A shorter press is a tap.
const TAP: Duration = Duration::from_millis(300);
/// A short word is seen for so long.
const WORD_MS: u64 = 1600;
/// How long a question waits for the files that it is about.
const PATIENCE: Duration = Duration::from_secs(2);
/// The answer never waits longer for the face.
const FACE_MS: u64 = sped_up(420);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Away,
    /// The key is down, and there is only the drop.
    Hold,
    /// The words are not written down yet. They go to the app's window, and nothing is left here.
    Handing,
    Writing,
    /// A field to type in.
    Open,
    Thinking,
    /// There is an answer, or a question, and maybe more of it to come.
    Reading,
    /// A short word, and then it leaves.
    Leaving,
}

/// The field listens itself.
struct Listening {
    from: At,
    draft: String,
    /// It began in the field, with Space or the button, and not with the key that works everywhere.
    here: bool,
}

/// What was typed while an answer came. It is asked already, and its own answer is next.
struct Waiting {
    number: u64,
    text: String,
    stream: Option<tokio::task::AbortHandle>,
    early: Vec<StreamUiEvent>,
}

/// What was sent, until the daemon has it.
struct Sent {
    text: String,
    source: InputSource,
    subject: Subject,
}

enum News {
    Feed(Feed),
    App(u64, Option<OpenWindow>),
    Caller(Caller),
    Context(u64, Option<Context>),
    Stream(u64, StreamUiEvent),
    /// By its number, also when it does not wait any more.
    Waiting(u64, StreamUiEvent),
}

pub struct Flow {
    config: Arc<Config>,
    settings: Arc<Settings>,
    daemon: Daemon,
    window: gtk4::Window,
    stage: Stage,
    field: Field,
    answer: Answer,
    css: gtk4::CssProvider,
    speaker: Speaker,
    sounds: Sounds,
    pictures: Arc<CardPictures>,
    news: UnboundedSender<News>,

    at: Cell<At>,
    /// Somebody listens to the key, so the microphone can be used.
    hears: Cell<bool>,
    hold: Cell<u64>,
    pressed: Cell<Instant>,
    /// The next hold is one that began in the field.
    here: Cell<bool>,
    /// Space is down, and a hold began with it.
    space: Cell<bool>,
    listening: RefCell<Option<Listening>>,
    /// The words that came while the key was down.
    heard: Cell<bool>,
    /// The window of the app that was asked when the key went down.
    app: RefCell<Option<OpenWindow>>,
    subject: RefCell<Subject>,
    /// Of the field that is open: what belongs to an older one is ignored.
    round: Cell<u64>,
    looking: Cell<bool>,
    context: RefCell<Option<Context>>,
    sent: RefCell<Option<Sent>>,
    closed: RefCell<Option<mpsc::Sender<bool>>>,
    stream: RefCell<Option<tokio::task::AbortHandle>>,
    waiting: RefCell<Vec<Waiting>>,
    /// The number of the last one that waited, and of the one whose turn it is now.
    numbers: Cell<u64>,
    follows: Cell<Option<u64>>,
    began: Cell<Instant>,
    clock: RefCell<Option<glib::SourceId>>,
    step: RefCell<String>,
    /// The answer waits for the face.
    opens: Cell<bool>,
    tier: Cell<usize>,
    /// The size of what is typed changes without a glide.
    colors: Cell<u64>,
}

impl Flow {
    pub fn start(
        app: &gtk4::Application,
        config: Arc<Config>,
        settings: Settings,
        callers: tokio::sync::mpsc::UnboundedReceiver<Caller>,
    ) -> anyhow::Result<Rc<Self>> {
        let assets = crate::viewer_core::resolve_assets_dir();
        let vault = Some(config.instructions.vault.clone());
        let vault = vault.filter(|vault| !vault.as_os_str().is_empty());
        let field = Field::new();
        let answer = Answer::new(&assets, vault);
        let stage = Stage::new(Parts {
            bar: field.bar.clone(),
            text: field.scroll.clone().upcast(),
            line: field.line.clone().upcast(),
            hint: field.hint.clone(),
            button: field.button.root.clone().upcast(),
            panel: answer.panel.clone().upcast(),
        });
        let window = gtk4::Window::builder()
            .application(app)
            .title(&copy::shared().ask.action)
            .css_classes([theme::SURFACE, "hc-ask-window"])
            .child(&stage)
            .build();
        window.init_layer_shell();
        window.set_namespace(Some("hey-computer"));
        window.set_layer(Layer::Overlay);
        window.set_exclusive_zone(-1);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        let css = gtk4::CssProvider::new();
        gtk4::style_context_add_provider_for_display(
            &gtk4::prelude::WidgetExt::display(&window),
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let (news, mut arriving) = tokio::sync::mpsc::unbounded_channel();
        let flow = Rc::new(Self {
            daemon: Daemon::new(Arc::clone(&config)),
            speaker: Speaker::new(&config.present)?,
            sounds: Sounds::new(config.present.speak.sounds, &assets),
            config,
            settings: Arc::new(settings),
            window,
            stage,
            field,
            answer,
            css,
            pictures: Arc::default(),
            news,
            at: Cell::new(At::Away),
            hears: Cell::new(false),
            hold: Cell::new(0),
            pressed: Cell::new(Instant::now()),
            here: Cell::new(false),
            space: Cell::new(false),
            listening: RefCell::default(),
            heard: Cell::new(false),
            app: RefCell::default(),
            subject: RefCell::default(),
            round: Cell::new(0),
            looking: Cell::new(false),
            context: RefCell::default(),
            sent: RefCell::default(),
            closed: RefCell::default(),
            stream: RefCell::default(),
            waiting: RefCell::default(),
            numbers: Cell::new(0),
            follows: Cell::new(None),
            began: Cell::new(Instant::now()),
            clock: RefCell::default(),
            step: RefCell::default(),
            opens: Cell::new(false),
            tier: Cell::new(0),
            colors: Cell::new(u64::MAX),
        });
        flow.connect();
        flow.forward(callers, News::Caller);
        if let Some(socket) = feed::socket() {
            let (tell, told) = tokio::sync::mpsc::unbounded_channel();
            feed::listen(socket, tell);
            flow.forward(told, News::Feed);
        }
        let this = Rc::clone(&flow);
        glib::spawn_future_local(async move {
            while let Some(news) = arriving.recv().await {
                this.hear(news);
            }
        });
        Ok(flow)
    }

    fn forward<T: 'static>(
        &self,
        mut from: tokio::sync::mpsc::UnboundedReceiver<T>,
        into: fn(T) -> News,
    ) {
        let news = self.news.clone();
        glib::spawn_future_local(async move {
            while let Some(one) = from.recv().await {
                let _ = news.send(into(one));
            }
        });
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let with = move |then: fn(&Rc<Self>)| {
            let weak = weak.clone();
            move || {
                if let Some(flow) = weak.upgrade() {
                    then(&flow);
                }
            }
        };
        let typed = with(Self::typed);
        self.field.text.buffer().connect_changed(move |_| typed());
        let caret = with(Self::look_at_caret);
        self.field
            .text
            .buffer()
            .connect_cursor_position_notify(move |_| caret());
        self.field.connect_enter(with(Self::enter));
        let press = with(Self::press);
        self.field.button.root.connect_clicked(move |_| press());
        let copy = with(Self::copy);
        self.answer.copy.connect_clicked(move |_| copy());
        let open = with(Self::open_in_app);
        self.answer.open.connect_clicked(move |_| open());
        self.field.bar.connect_out(with(|flow| {
            if flow.opens.take() {
                flow.stage.open_sheet();
            }
        }));
        self.field.bar.follow(&self.stage);
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, with| {
            let alt = with.contains(gdk::ModifierType::ALT_MASK);
            let taken = weak.upgrade().is_some_and(|flow| flow.key(key, alt));
            if taken {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        let weak = Rc::downgrade(self);
        keys.connect_key_released(move |_, key, _, _| {
            if let Some(flow) = weak.upgrade()
                && key == gdk::Key::space
                && flow.space.take()
            {
                feed::press("stop");
            }
        });
        self.window.add_controller(keys);
    }

    fn hear(self: &Rc<Self>, news: News) {
        match news {
            News::Feed(Feed::Connected(on)) => {
                self.hears.set(on);
                // Whatever was held is over, and nobody will say so
                let held = self.at.get() == At::Hold || self.listening.borrow().is_some();
                if !on && held {
                    self.throw_away();
                } else if !on && matches!(self.at.get(), At::Writing | At::Handing) {
                    self.say_and_leave(&copy::shared().voice.failed);
                }
                self.paint();
            }
            News::Feed(Feed::Hold(event)) => self.held(event),
            News::App(hold, window) if hold == self.hold.get() => {
                self.app.replace(window);
            }
            News::Caller(caller) => self.called(caller),
            News::Context(round, context) if round == self.round.get() => {
                self.looking.set(false);
                if self.at.get() == At::Open && context.is_some() {
                    self.context.replace(context);
                    self.paint();
                }
            }
            News::Stream(round, event) if round == self.round.get() => self.streamed(event),
            News::Waiting(number, event) if self.follows.get() == Some(number) => {
                self.streamed(event);
            }
            News::Waiting(number, event) => self.waits(number, event),
            News::App(..) | News::Context(..) | News::Stream(..) => {}
        }
    }

    // ---- The window ----------------------------------------------------------

    fn show(&self) {
        if self.window.is_visible() {
            return;
        }
        self.dress();
        self.window.set_keyboard_mode(KeyboardMode::None);
        self.stage.forget_region();
        self.window.present();
    }

    /// The colors can have changed since it was last there.
    fn dress(&self) {
        if self.colors.replace(theme::version()) == theme::version() {
            return;
        }
        let dark = theme::is_dark();
        let palette = load_wallpaper_palette();
        let roles = app_roles(DesktopTheme::load().as_ref(), palette.as_ref(), dark);
        let css = build_css(&roles, palette.as_ref(), dark);
        self.css.load_from_string(&format!(
            "{css}\n.hc-ask-foot {{ --hc-speed: {SPEED}; }}\n{}",
            include_str!("overlay.css")
        ));
        self.field.bar.set_tones(Tones::colored(role));
        self.answer.dress(dark);
    }

    /// The keyboard is ours. Two windows cannot have it, so the menu of the shell goes first.
    fn take_keyboard(self: &Rc<Self>) {
        let flow = Rc::clone(self);
        glib::spawn_future_local(async move {
            let _ = gio::spawn_blocking(close_menu).await;
            if !matches!(flow.at.get(), At::Away | At::Hold | At::Handing) {
                flow.window.set_keyboard_mode(KeyboardMode::Exclusive);
                flow.field.text.grab_focus();
            }
        });
    }

    /// Gone from the screen, when the drop is behind the edge again.
    fn hide_when_gone(self: &Rc<Self>) {
        let flow = Rc::clone(self);
        self.stage.when(Moment::Gone, move || {
            flow.window.set_visible(false);
            flow.field.bar.set_state(State::Rest);
        });
    }

    /// Everything goes, and a turn that still runs belongs to the daemon.
    fn close(self: &Rc<Self>) {
        if self.at.replace(At::Away) == At::Away {
            return;
        }
        self.leave_turn();
        self.speaker.stop();
        self.listening.take();
        self.space.set(false);
        self.tell_caller(false);
        self.subject.take();
        self.context.take();
        self.window.set_keyboard_mode(KeyboardMode::None);
        self.field.say("", false);
        self.field.hint.set_text("");
        self.field.set_text("");
        self.stage.close();
        self.hide_when_gone();
        self.answer.clear();
    }

    fn leave_turn(&self) {
        self.round.set(self.round.get() + 1);
        self.opens.set(false);
        let waiting = self
            .waiting
            .take()
            .into_iter()
            .map(|waiting| waiting.stream);
        for stream in waiting.chain([self.stream.take()]).flatten() {
            stream.abort();
        }
        self.follows.set(None);
        if let Some(clock) = self.clock.take() {
            clock.remove();
        }
        self.sent.take();
    }

    fn tell_caller(&self, asked: bool) {
        if let Some(caller) = self.closed.take() {
            let _ = caller.send(asked);
        }
    }

    // ---- The voice -----------------------------------------------------------

    fn held(self: &Rc<Self>, event: HoldEvent) {
        if event.what == What::Down {
            self.down(event.id);
            return;
        }
        if event.id != self.hold.get() {
            return;
        }
        match event.what {
            What::Open => self.sounds.play(Sound::Listen),
            What::Level { level } => {
                self.stage.hear(level);
                self.field.bar.hear(level);
            }
            What::Words { finished, live } => {
                self.heard
                    .set(!(finished.trim().is_empty() && live.trim().is_empty()));
                self.stage.show_words(&finished, &live);
                self.paint();
            }
            What::Up {
                verdict: Verdict::Tap,
            } => self.tapped(),
            What::Up {
                verdict: Verdict::Speech,
            } => self.spoken(),
            What::Text { text } => self.written(text.trim()),
            What::Cancelled => self.throw_away(),
            What::Failed { reason } => {
                let words = &copy::shared().voice;
                self.say_and_leave(match reason {
                    Failure::Microphone => &words.microphone_title,
                    Failure::Busy | Failure::Transcription => &words.failed,
                });
            }
            What::Down | What::Unknown => {}
        }
    }

    fn down(self: &Rc<Self>, id: u64) {
        // The words of the last hold are still being written
        if matches!(self.at.get(), At::Writing | At::Handing) {
            return;
        }
        let here = self.here.take();
        self.hold.set(id);
        self.pressed.set(Instant::now());
        self.heard.set(false);
        self.speaker.stop();
        self.app.take();
        let news = self.news.clone();
        std::thread::spawn(move || {
            let _ = news.send(News::App(id, instance::hold()));
        });
        let at = self.at.get();
        if matches!(at, At::Away | At::Leaving) {
            self.show();
            self.field.say("", false);
            self.stage.drop_in();
            self.at.set(At::Hold);
        } else {
            self.listening.replace(Some(Listening {
                from: at,
                draft: self.field.typed(),
                here,
            }));
            self.field.set_text("");
            self.stage.show_words("", "");
        }
        self.field.bar.set_state(State::Listening);
        self.paint();
    }

    /// Nobody has spoken.
    fn tapped(self: &Rc<Self>) {
        self.stage.let_go();
        if let Some(listening) = self.listening.take() {
            // As the key of every menu, a tap puts it away
            if self.pressed.get().elapsed() < TAP && !listening.here {
                self.close();
            } else {
                self.listened_in_vain(listening);
            }
            return;
        }
        if self.at.get() == At::Hold {
            let subject = Subject {
                alone: true,
                ..Subject::default()
            };
            self.open(subject);
        }
    }

    fn listened_in_vain(self: &Rc<Self>, listening: Listening) {
        self.at.set(listening.from);
        self.stage.show_words("", "");
        self.put(&listening.draft);
        self.settle();
    }

    fn place(&self) -> Option<Place> {
        let seen = matches!(self.at.get(), At::Reading | At::Thinking);
        seen.then(|| Place {
            question: self.answer.question().and(self.answer.conversation()),
            turn: self.answer.turn(),
            has_focus: true,
        })
    }

    fn is_held_here(&self) -> bool {
        let listening = self.listening.borrow();
        self.here.get() || listening.as_ref().is_some_and(|it| it.here)
    }

    fn hold_here(self: &Rc<Self>) {
        self.here.set(true);
        feed::press("hold");
        // It may be refused, and then no hold begins
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_secs(1), move || {
            if let Some(flow) = weak.upgrade() {
                flow.here.set(false);
            }
        });
    }

    fn goes(&self) -> Destination {
        let app = self.app.borrow();
        let window = app.as_ref().filter(|_| !self.is_held_here());
        Destination::of(self.place(), window.map(|window| window.place))
    }

    fn spoken(self: &Rc<Self>) {
        self.sounds.play(Sound::Sent);
        let to_app = matches!(
            self.goes(),
            Destination::Conversation { .. }
                | Destination::Answer {
                    in_window: true,
                    ..
                }
        );
        if self.at.get() != At::Hold {
            self.stage.let_go();
            self.field.bar.set_state(State::Typing);
            // What was asked is answered when the words are there
            if let Some(listening) = &*self.listening.borrow() {
                self.at.set(listening.from);
            }
            self.paint();
            return;
        }
        if to_app {
            self.at.set(At::Handing);
            self.stage.leave();
            self.hide_when_gone();
            return;
        }
        self.at.set(At::Writing);
        self.stage.become_field(false);
        self.field.bar.set_state(State::Typing);
        self.take_keyboard();
        self.paint();
    }

    fn written(self: &Rc<Self>, text: &str) {
        let (goes, goes_on) = (self.goes(), self.is_held_here());
        let listening = self.listening.take();
        if text.is_empty() {
            match listening {
                Some(listening) => self.listened_in_vain(listening),
                None => self.say_and_leave(&copy::shared().composer.nothing_heard),
            }
            return;
        }
        let question = match goes {
            Destination::Answer {
                conversation,
                in_window: true,
            } => Some(Some(conversation)),
            Destination::Conversation { .. } => Some(None),
            Destination::Answer { .. } | Destination::New => None,
        };
        if let Some(question) = question {
            if let Some(listening) = listening {
                self.at.set(listening.from);
            }
            self.hand_over(text.to_string(), question);
            return;
        }
        if listening.is_none() && self.at.get() != At::Writing {
            return;
        }
        self.at.set(At::Writing);
        self.heard.set(true);
        self.stage.show_words(text, "");
        self.paint();
        let (flow, text) = (Rc::clone(self), text.to_string());
        let (round, later) = (self.round.get(), Rc::clone(self));
        self.stage.when(Moment::Seated, move || {
            later.stage.after(sped_up(140), move || {
                if flow.round.get() != round {
                    return;
                }
                match goes {
                    Destination::Answer { conversation, .. } => {
                        flow.reply(conversation, text, true);
                    }
                    _ => flow.ask(text, InputSource::Voice, None, goes_on),
                }
            });
        });
    }

    /// The app has the words, and the answer is there. If its window is gone, they are not lost.
    fn hand_over(self: &Rc<Self>, text: String, question: Option<u64>) {
        let window = self.app.take();
        let flow = Rc::clone(self);
        glib::spawn_future_local(async move {
            let words = text.clone();
            let taken = gio::spawn_blocking(move || {
                window.is_some_and(|window| window.hand_over(&words, question))
            });
            if taken.await.unwrap_or(false) {
                if flow.at.get() == At::Handing {
                    flow.at.set(At::Away);
                } else {
                    flow.close();
                }
                return;
            }
            flow.open(Subject::default());
            flow.put(&text);
        });
    }

    /// The words of this hold are not wanted.
    fn throw_away(self: &Rc<Self>) {
        self.stage.let_go();
        if let Some(listening) = self.listening.take() {
            self.listened_in_vain(listening);
        } else if self.at.get() == At::Hold {
            self.at.set(At::Away);
            self.stage.calm();
            self.stage.show_words("", "");
            self.stage.leave();
            self.hide_when_gone();
        }
    }

    /// A short word where the eyes are, and then it goes.
    fn say_and_leave(self: &Rc<Self>, words: &str) {
        self.stage.let_go();
        if let Some(listening) = self.listening.take() {
            self.listened_in_vain(listening);
            self.field.say(words, true);
            return;
        }
        let flow = Rc::clone(self);
        match self.at.get() {
            At::Hold => {
                self.at.set(At::Leaving);
                self.field.bar.set_state(State::Stopped);
                self.stage.show_words(words, "");
                self.stage.after(WORD_MS, move || {
                    flow.at.set(At::Away);
                    flow.stage.leave();
                    flow.hide_when_gone();
                });
            }
            At::Writing => {
                self.at.set(At::Leaving);
                self.field.bar.set_state(State::Stopped);
                self.stage.show_words("", "");
                self.paint();
                self.field.say(words, true);
                self.stage.after(WORD_MS, move || flow.close());
            }
            // The app was going to have them, and nothing is seen here any more
            At::Handing => self.at.set(At::Away),
            _ => {}
        }
    }

    // ---- The field -----------------------------------------------------------

    fn called(self: &Rc<Self>, caller: Caller) {
        let plain = caller.subject.alone && caller.subject.problem.is_none();
        if plain && !matches!(self.at.get(), At::Away | At::Leaving) {
            let _ = caller.closed.send(false);
            self.close();
            return;
        }
        self.tell_caller(false);
        self.closed.replace(Some(caller.closed));
        self.open(caller.subject);
    }

    /// A field to type in, out of the drop or in the place of what is there.
    fn open(self: &Rc<Self>, subject: Subject) {
        let was = self.at.replace(At::Open);
        self.show();
        if self.stage.width() == 0 {
            // The first time, nobody knows how large the screen is
            let flow = Rc::clone(self);
            self.at.set(was);
            self.stage.after(8, move || flow.open(subject));
            return;
        }
        self.leave_turn();
        self.speaker.stop();
        self.listening.take();
        self.context.take();
        self.answer.clear();
        let alone = subject.alone;
        let problem = subject.problem.clone();
        self.subject.replace(subject);
        self.field.set_text("");
        self.field.say("", false);
        let inside = matches!(was, At::Open | At::Thinking | At::Reading | At::Writing);
        if inside {
            self.stage.calm();
            self.stage.close_sheet();
            self.stage.forget_request();
        } else if was != At::Hold {
            self.stage.drop_in();
        }
        self.paint();
        if !inside {
            self.stage.become_field(true);
        }
        self.settle();
        self.take_keyboard();
        if let Some(problem) = problem {
            self.fail(&problem, "", false);
        }
        self.looking.set(false);
        if alone {
            self.look_around();
        }
    }

    /// Without anything else, a question is about what a file manager on the screen points at.
    fn look_around(&self) {
        let Ok(places) = Places::here() else { return };
        let Ok(runtime) = stream::viewer_runtime() else {
            return;
        };
        self.looking.set(true);
        let (settings, news) = (Arc::clone(&self.settings), self.news.clone());
        let round = self.round.get();
        runtime.spawn(async move {
            let found = context::find(&settings, &places).await;
            let _ = news.send(News::Context(round, found));
        });
    }

    /// What is going on, for the button.
    fn phase(&self) -> Phase {
        Phase {
            working: self.answer.is_working() && self.at.get() != At::Open,
            answering: self.answer.has_words(),
            asked: self.answer.question().is_some(),
        }
    }

    /// What the running turn is at: once the answer has begun, more work does not take that back.
    fn turn_at(&self) -> At {
        if self.answer.has_words() || self.answer.question().is_some() {
            At::Reading
        } else {
            At::Thinking
        }
    }

    /// The wave and the line for what is going on.
    fn settle(self: &Rc<Self>) {
        let phase = self.phase();
        let state = match self.at.get() {
            _ if phase.asked => State::Question,
            At::Thinking => State::Thinking,
            At::Reading if phase.working => State::Answering,
            At::Reading => State::Answer,
            _ => State::Typing,
        };
        self.field.bar.set_state(state);
        self.paint();
        self.resize(false);
    }

    /// The line, the hint and the button.
    fn paint(&self) {
        let words = copy::shared();
        let typed = self.field.typed();
        let has_text = !typed.trim().is_empty();
        let phase = self.phase();
        let at = self.at.get();
        let listens = self.listening.borrow().is_some();
        let subject = self.subject.borrow();
        let covered = !typed.is_empty() || (self.heard.get() && (listens || at == At::Writing));
        self.field.line.set_opacity(if covered { 0.0 } else { 1.0 });
        let is_writing = at == At::Writing;
        self.field
            .scroll
            .set_opacity(if is_writing || listens { 0.0 } else { 1.0 });
        let can_type = !(is_writing || listens || at == At::Leaving);
        self.field.text.set_editable(can_type);
        // It would stand on the first letter of what Computer does
        let waits = at == At::Thinking && !phase.asked && typed.is_empty();
        self.field.text.set_cursor_visible(can_type && !waits);
        if listens {
            self.field.say(&words.composer.listening, false);
        } else if is_writing {
            let heard = self.heard.get();
            let says = (!heard).then_some(words.composer.writing_down.as_str());
            self.field.say(says.unwrap_or_default(), true);
        } else if phase.asked {
            self.field.say(&words.turn.answer_hint, false);
        } else if at == At::Thinking {
            let seconds = self.began.get().elapsed().as_secs();
            let step = self.step.borrow();
            self.field.say(
                &match seconds {
                    0 => step.clone(),
                    seconds => format!("{step} · {seconds}s"),
                },
                true,
            );
        } else if at == At::Reading && phase.working {
            self.field.say(&words.ask.queue_placeholder, false);
        } else if at == At::Open {
            let context = self.context.borrow();
            let about = context.as_ref().map(|context| context.placeholder.clone());
            self.field
                .say(&about.unwrap_or_else(|| subject.placeholder()), false);
        } else if at == At::Reading {
            self.field.say(&words.ask.placeholder, false);
        }
        let hint = subject.hint.clone().filter(|_| at == At::Open);
        let hint = hint.unwrap_or_default();
        if self.field.hint.text() != hint {
            self.field.hint.set_text(&hint);
        }
        let can_send = has_text || (at == At::Open && subject.default.is_some());
        let job = job(phase, can_send, self.hears.get(), listens);
        let needs_text = matches!(job, Job::Send | Job::Queue | Job::Answer);
        self.field.button.show(job, can_send || !needs_text);
    }

    fn typed(self: &Rc<Self>) {
        self.paint();
        self.resize(true);
        self.look_at_caret();
    }

    /// A text that nobody types. It has its size at once.
    fn put(&self, text: &str) {
        let tier = self.stage.fit_field(text);
        self.tier.set(tier);
        self.field.set_size(tier);
        self.field.set_text(text);
    }

    /// The text and its field have the size that fits.
    fn resize(&self, glides: bool) {
        if self.listening.borrow().is_some()
            || matches!(
                self.at.get(),
                At::Away | At::Hold | At::Writing | At::Handing
            )
        {
            return;
        }
        let tier = self.stage.fit_field(&self.field.typed());
        let before = self.tier.replace(tier);
        if before != tier {
            self.field.set_size(tier);
            if glides {
                self.stage.glide(before, tier);
            }
        }
    }

    fn look_at_caret(self: &Rc<Self>) {
        look_at_caret(&self.field.text, &self.field.bar);
    }

    // ---- Keys and buttons ----------------------------------------------------

    fn key(self: &Rc<Self>, key: gdk::Key, alt: bool) -> bool {
        match key {
            gdk::Key::Escape if self.listening.borrow().is_some() => feed::press("cancel"),
            gdk::Key::Escape => self.close(),
            gdk::Key::c if alt => self.copy(),
            gdk::Key::o if alt => self.open_in_app(),
            gdk::Key::_1 if alt => return self.answer_yes_no(true),
            gdk::Key::_2 if alt => return self.answer_yes_no(false),
            // The keyboard repeats a key that is held
            gdk::Key::space if self.space.get() => {}
            gdk::Key::space
                if self.at.get() == At::Reading
                    && self.field.text.has_focus()
                    && self.field.button.job() == Some(Job::Dictate) =>
            {
                self.space.set(true);
                self.hold_here();
            }
            _ => return false,
        }
        true
    }

    fn answer_yes_no(self: &Rc<Self>, yes: bool) -> bool {
        let words = &copy::shared().turn;
        let asks = self.answer.question();
        let asks = asks.is_some_and(|question| question.kind == QuestionKind::YesNo);
        let Some(conversation) = self.answer.conversation().filter(|_| asks) else {
            return false;
        };
        let answer = if yes { &words.yes } else { &words.no };
        self.reply(conversation, answer.clone(), false);
        true
    }

    fn enter(self: &Rc<Self>) {
        let text = self.field.typed().trim().to_string();
        let phase = self.phase();
        if matches!(self.at.get(), At::Writing | At::Leaving | At::Away) {
            return;
        }
        if text.is_empty() {
            let default = self.subject.borrow().default.clone();
            if let Some(default) = default.filter(|_| self.at.get() == At::Open) {
                self.ask(default, InputSource::Typed, None, false);
            }
        } else if phase.asked {
            if let Some(conversation) = self.answer.conversation() {
                self.reply(conversation, text, false);
            }
        } else if phase.working {
            self.queue(text);
        } else {
            self.ask(text, InputSource::Typed, None, true);
        }
    }

    fn press(self: &Rc<Self>) {
        match self.field.button.job() {
            Some(Job::Dictate) => self.hold_here(),
            Some(Job::Hear) => feed::press("stop"),
            Some(Job::Stop) => self.stop(),
            Some(Job::Send | Job::Queue | Job::Answer) => self.enter(),
            None => {}
        }
    }

    fn copy(self: &Rc<Self>) {
        let text = self.answer.markdown();
        if self.at.get() != At::Reading || text.trim().is_empty() {
            return;
        }
        gtk4::prelude::WidgetExt::display(&self.window)
            .clipboard()
            .set_text(&without_slots(&text));
        let words = &copy::shared().action;
        let label = self
            .answer
            .copy
            .child()
            .and_then(|inside| inside.first_child());
        if let Some(label) = label.and_downcast::<gtk4::Label>() {
            label.set_label(&words.copied);
            glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                label.set_label(&words.copy);
            });
        }
    }

    fn open_in_app(self: &Rc<Self>) {
        let Some(turn) = self.answer.turn() else {
            return;
        };
        let mut command = self.settings.scope.clone();
        command.push(self.settings.program().to_string_lossy().into_owned());
        if let Some(config) = &self.settings.config {
            command.extend([
                "--config".to_string(),
                config.to_string_lossy().into_owned(),
            ]);
        }
        command.extend(["view", "--turn-id"].map(str::to_string));
        command.push(turn.to_string());
        run(command);
        self.close();
    }

    // ---- The question --------------------------------------------------------

    /// Sends it. `shown` is what is seen of it, if that is something else. With `goes_on` it goes on
    /// with the answer that is there, if there is one.
    fn ask(self: &Rc<Self>, text: String, source: InputSource, shown: Option<&str>, goes_on: bool) {
        if let Some(problem) = self.subject.borrow().problem.clone() {
            self.fail(&problem, "", false);
            return;
        }
        let earlier = self.answer.turn().filter(|_| goes_on);
        let text_seen = shown.unwrap_or(&text).to_string();
        let text = if goes_on {
            self.answer.with_changes(&text)
        } else {
            text
        };
        let looking = self.looking.replace(false);
        self.leave_turn();
        self.speaker.stop();
        let mut subject = self.subject.take();
        subject.reply_to = subject.reply_to.or(earlier);
        self.at.set(At::Thinking);
        self.began.set(Instant::now());
        self.step.replace(copy::shared().turn.thinking.clone());
        self.answer.begin(earlier.is_some());
        self.field.hint.set_text("");
        if text_seen.is_empty() {
            self.stage.forget_request();
        } else {
            self.stage.ask(&text_seen);
        }
        self.field.set_text("");
        self.field.set_size(0);
        self.tier.set(0);
        self.stage.close_sheet();
        self.sent.replace(Some(Sent {
            text: text_seen,
            source,
            subject,
        }));
        self.settle();
        self.start_clock();
        let flow = Rc::clone(self);
        glib::spawn_future_local(async move { flow.send(text, looking).await });
    }

    fn start_clock(self: &Rc<Self>) {
        if let Some(clock) = self.clock.take() {
            clock.remove();
        }
        let weak = Rc::downgrade(self);
        let clock = glib::timeout_add_local(Duration::from_secs(1), move || {
            if let Some(flow) = weak.upgrade() {
                flow.paint();
            }
            glib::ControlFlow::Continue
        });
        self.clock.replace(Some(clock));
    }

    async fn send(self: Rc<Self>, text: String, looking: bool) {
        let round = self.round.get();
        if looking {
            self.wait_for_context(round).await;
        }
        if self.round.get() != round {
            return;
        }
        let (files, reply_to, interrupt, source) = {
            let sent = self.sent.borrow();
            let Some(sent) = sent.as_ref() else { return };
            let mut files = sent.subject.files.clone();
            if let Some(context) = &*self.context.borrow() {
                let kinds = [
                    (AttachmentKind::File, &context.files),
                    (AttachmentKind::Image, &context.images),
                ];
                for (kind, paths) in kinds {
                    files.extend(paths.iter().map(|path| (kind, path.clone())));
                }
            }
            let subject = &sent.subject;
            (files, subject.reply_to, subject.interrupt, sent.source)
        };
        let profiles: Vec<String> = self.config.profiles.keys().cloned().collect();
        let (profile, text) = parse_composer_slash_prefix(&text, &profiles);
        let daemon = self.daemon.clone();
        let ready = gio::spawn_blocking(move || {
            let transport = daemon.transport().map_err(|failure| failure.to_string())?;
            let files = stream::for_daemon(files, transport.is_remote());
            Ok::<_, String>((transport, files.map_err(|error| format!("{error:#}"))?))
        });
        let ready = ready.await.unwrap_or_else(|_| Err(String::new()));
        if self.round.get() != round {
            return;
        }
        let (transport, attachments) = match ready {
            Ok(ready) => ready,
            Err(said) => {
                let words = &copy::shared().composer;
                self.fail(&said, &words.words_kept, true);
                return;
            }
        };
        let news = self.news.clone();
        let params = AskStreamParams {
            profile,
            interrupt,
            source,
            attachments,
            ..self.request(transport, text, reply_to)
        };
        let stream = stream::spawn_ask_stream(params, move |event| {
            let _ = news.send(News::Stream(round, event));
        });
        self.stream.replace(stream);
    }

    fn request(
        &self,
        transport: Transport,
        prompt: String,
        reply_to: Option<u64>,
    ) -> AskStreamParams {
        let state_dir = self.config.state_dir().ok();
        AskStreamParams {
            state_dir: state_dir.filter(|_| !transport.is_remote()),
            transport,
            prompt,
            profile: None,
            reply_to,
            interrupt: false,
            new_conversation: reply_to.is_none(),
            project: None,
            source: InputSource::Typed,
            attachments: Vec::new(),
        }
    }

    async fn wait_for_context(self: &Rc<Self>, round: u64) {
        let Ok(places) = Places::here() else { return };
        let Ok(runtime) = stream::viewer_runtime() else {
            return;
        };
        let settings = Arc::clone(&self.settings);
        let found = runtime.spawn(async move {
            let found = context::find(&settings, &places);
            tokio::time::timeout(PATIENCE, found).await.ok().flatten()
        });
        let found = found.await.ok().flatten();
        if self.round.get() == round {
            self.context.replace(found);
        }
    }

    /// What is typed while an answer comes waits behind it.
    fn queue(self: &Rc<Self>, text: String) {
        let turn = self.answer.turn();
        if turn.is_none() {
            return;
        }
        self.field.set_text("");
        let number = self.numbers.get() + 1;
        self.numbers.set(number);
        self.waiting.borrow_mut().push(Waiting {
            number,
            text: text.clone(),
            stream: None,
            early: Vec::new(),
        });
        let flow = Rc::clone(self);
        self.with_transport(move |transport| {
            let params = flow.request(transport, text, turn);
            let news = flow.news.clone();
            let stream = stream::spawn_ask_stream(params, move |event| {
                let _ = news.send(News::Waiting(number, event));
            });
            let mut waiting = flow.waiting.borrow_mut();
            match waiting.iter_mut().find(|other| other.number == number) {
                Some(waiting) => waiting.stream = stream,
                None if flow.follows.get() == Some(number) => {
                    flow.stream.replace(stream);
                }
                None => {}
            }
        });
    }

    /// Its own answer is shown when the one before it is over.
    fn waits(self: &Rc<Self>, number: u64, event: StreamUiEvent) {
        let mut waiting = self.waiting.borrow_mut();
        let Some(at) = waiting.iter().position(|other| other.number == number) else {
            return;
        };
        match event {
            StreamUiEvent::Error { id: None, .. } => {
                let lost = waiting.remove(at);
                drop(waiting);
                self.give_back(&lost.text, &copy::shared().composer.not_queued);
            }
            // Taken back, or the running answer has taken it in
            StreamUiEvent::Error { .. } | StreamUiEvent::Progress { taken: Some(_), .. } => {
                waiting.remove(at);
            }
            event => waiting[at].early.push(event),
        }
    }

    /// Takes the message back that waits to be this turn. With `nudge` it is asked at once instead, which
    /// interrupts the running answer.
    fn take_back(self: &Rc<Self>, turn: u64, nudge: bool) {
        let text = self.answer.waiting(turn).filter(|_| nudge);
        let (flow, round) = (Rc::clone(self), self.round.get());
        let told = move |said: anyhow::Result<Option<u64>>| {
            let Ok(taken) = said else { return };
            if flow.round.get() != round {
                return;
            }
            flow.answer.remove_waiting(turn);
            flow.draw();
            let Some(text) = text.filter(|_| taken.is_some()) else {
                return;
            };
            if flow.answer.question().is_some() {
                // It would be taken as the answer
                flow.give_back(&text, "a question came before the message");
                return;
            }
            let typed = flow.field.typed();
            flow.subject.borrow_mut().interrupt = true;
            flow.ask(text, InputSource::Typed, None, true);
            flow.put(&typed);
        };
        self.with_transport(move |transport| {
            stream::send_cancel_thread_with_transport(transport, turn, told);
        });
    }

    /// The next of those that waited, below the answer that is there.
    fn go_on(self: &Rc<Self>) {
        let mut waiting = self.waiting.borrow_mut();
        if waiting.is_empty() {
            return;
        }
        let next = waiting.remove(0);
        drop(waiting);
        self.follows.set(Some(next.number));
        self.stream.replace(next.stream);
        self.answer.go_on(&next.text);
        self.at.set(At::Thinking);
        self.began.set(Instant::now());
        self.step.replace(copy::shared().turn.thinking.clone());
        self.start_clock();
        for event in next.early {
            self.streamed(event);
        }
    }

    /// Something that did not arrive can be sent again.
    fn give_back(self: &Rc<Self>, text: &str, why: &str) {
        if self.at.get() != At::Away {
            let typed = self.field.typed();
            self.put(format!("{text}\n\n{typed}").trim_end());
            tracing::warn!("{why}");
        }
    }

    fn with_transport(self: &Rc<Self>, then: impl FnOnce(Transport) + 'static) {
        let daemon = self.daemon.clone();
        glib::spawn_future_local(async move {
            match gio::spawn_blocking(move || daemon.transport()).await {
                Ok(Ok(transport)) => then(transport),
                _ => tracing::warn!("there is no way to the daemon"),
            }
        });
    }

    /// Answers what Computer asks.
    fn reply(self: &Rc<Self>, conversation: u64, text: String, spoken: bool) {
        let asked = self.answer.answered();
        let so_far = self.answer.so_far();
        if let Some(turn) = self.answer.turn().filter(|_| spoken) {
            self.speaker.start(turn, &so_far);
        }
        self.stage.show_words("", "");
        self.field.set_text("");
        self.at.set(self.turn_at());
        self.began.set(Instant::now());
        self.step.replace(copy::shared().turn.thinking.clone());
        self.settle();
        self.start_clock();
        self.draw();
        let flow = Rc::clone(self);
        self.with_transport(move |transport| {
            let kept = text.clone();
            let again = Rc::clone(&flow);
            let round = flow.round.get();
            let told = move |said: anyhow::Result<()>| {
                if let Err(error) = said
                    && again.round.get() == round
                {
                    tracing::warn!("an answer was not sent: {error:#}");
                    again.answer.ask_again(asked);
                    again.at.set(At::Reading);
                    again.give_back(&kept, &copy::shared().composer.answer_not_sent);
                    again.settle();
                    again.draw();
                }
            };
            stream::send_answer_question_with_transport(transport, conversation, text, told);
        });
    }

    /// The work ends with all that waits behind it, and the words are in the field again, to be
    /// changed.
    fn stop(self: &Rc<Self>) {
        if let Some(id) = self.answer.runs() {
            self.with_transport(move |transport| {
                stream::send_cancel_thread_with_transport(transport, id, |said| {
                    if let Err(error) = said {
                        tracing::warn!("the answer was not stopped: {error:#}");
                    }
                });
            });
        }
        self.speaker.stop();
        if self.answer.has_text() {
            self.at.set(At::Reading);
            // What there is of the answer stays
            self.leave_turn();
            self.answer.stay();
            self.settle();
            self.draw();
            self.field.bar.set_state(State::Stopped);
            return;
        }
        let sent = self.sent.take();
        self.leave_turn();
        self.answer.clear();
        self.stage.close_sheet();
        self.take_words_back(sent);
    }

    fn take_words_back(self: &Rc<Self>, sent: Option<Sent>) {
        self.at.set(At::Open);
        let (text, subject) = sent.map_or_else(Default::default, |sent| (sent.text, sent.subject));
        self.subject.replace(subject);
        self.stage.take_back();
        self.paint();
        self.field.line.set_opacity(0.0);
        self.field.bar.set_state(State::Stopped);
        let flow = Rc::clone(self);
        self.stage.when(Moment::Back, move || {
            flow.stage.forget_request();
            if flow.at.get() == At::Open {
                flow.put(&(text + &flow.field.typed()));
            }
            flow.paint();
        });
    }

    /// It was not sent. The reason is where the answer would be, and the words are in the field.
    fn fail(self: &Rc<Self>, title: &str, detail: &str, again: bool) {
        let sent = self.sent.take();
        self.leave_turn();
        self.answer.clear();
        let weak = Rc::downgrade(self);
        let retry = move || {
            if let Some(flow) = weak.upgrade() {
                flow.enter();
            }
        };
        let retry: Option<Box<dyn Fn()>> = if again { Some(Box::new(retry)) } else { None };
        self.answer.show_failure(title, detail, retry);
        if sent.is_some() {
            self.take_words_back(sent);
        }
        // It often has just begun to dive
        self.rise(sped_up(1200));
    }

    // ---- The answer ----------------------------------------------------------

    fn streamed(self: &Rc<Self>, event: StreamUiEvent) {
        self.speaker.take(&event);
        if let StreamUiEvent::Error {
            id,
            message,
            connection_lost,
        } = &event
        {
            self.failed(*id, message, *connection_lost);
            return;
        }
        self.answer.take(&event);
        match &event {
            StreamUiEvent::Started { id } => {
                // The daemon has read the files
                let sent = self.sent.borrow();
                if sent
                    .as_ref()
                    .is_some_and(|sent| sent.source == InputSource::Voice)
                {
                    self.speaker.start(*id, "");
                }
                drop(sent);
                self.tell_caller(true);
            }
            StreamUiEvent::Progress { .. } | StreamUiEvent::StatusNote { .. } => {
                let step = self.answer.step();
                if self.step.replace(step.clone()) != step {
                    self.field.bar.step();
                }
            }
            StreamUiEvent::Reset { .. }
            | StreamUiEvent::Chunk { .. }
            | StreamUiEvent::Widget { .. }
            | StreamUiEvent::Question { .. }
            | StreamUiEvent::QuestionCleared { .. } => self.at.set(self.turn_at()),
            StreamUiEvent::Done { id, .. } => {
                self.at.set(At::Reading);
                self.sent.take();
                self.context.take();
                self.stream.take();
                if let Some(clock) = self.clock.take() {
                    clock.remove();
                }
                let id = *id;
                self.with_transport(move |transport| stream::send_turn_seen(transport, id));
                self.go_on();
            }
            _ => {}
        }
        if self.listening.borrow().is_none() {
            self.settle();
        } else if let Some(listening) = self.listening.borrow_mut().as_mut() {
            listening.from = self.at.get();
        }
        self.draw();
        self.show_answer();
    }

    fn failed(self: &Rc<Self>, turn: Option<u64>, message: &str, lost: bool) {
        // Can have parts of a reply in it
        tracing::debug!("the stream ended: {message}");
        let words = copy::shared();
        if turn.is_none() {
            let title = if lost {
                &words.fail.may_have_arrived
            } else {
                &words.composer.not_reached
            };
            self.fail(title, &words.composer.words_kept, true);
            return;
        }
        if self.answer.has_text() {
            self.at.set(At::Reading);
            self.leave_turn();
            self.answer.stay();
            self.settle();
            self.draw();
            self.field.bar.set_state(State::Stopped);
        } else {
            self.fail(&words.turn.failed, message, true);
        }
    }

    /// The answer, as soon as there is something to read.
    fn show_answer(self: &Rc<Self>) {
        if self.answer.has_text() && !self.stage.has_sheet() && !self.opens.get() {
            self.rise(FACE_MS);
        }
    }

    /// The panel rises under the face, which comes out of the wave first, but waits for it no longer
    /// than `patience`.
    fn rise(self: &Rc<Self>, patience: u64) {
        if self.field.bar.phase() == FacePhase::Seat {
            self.stage.open_sheet();
            return;
        }
        self.opens.set(true);
        let flow = Rc::clone(self);
        self.stage.after(patience, move || {
            if flow.opens.take() {
                flow.stage.open_sheet();
            }
        });
    }

    fn draw(self: &Rc<Self>) {
        if self.answer.has_text() || self.stage.has_sheet() {
            self.answer.draw(&self.callbacks());
        }
    }

    fn callbacks(self: &Rc<Self>) -> ViewCallbacks {
        let flow = Rc::clone(self);
        let prompt: Rc<dyn Fn(String)> =
            Rc::new(move |text| flow.ask(text, InputSource::Typed, Some(""), true));
        let flow = Rc::clone(self);
        let open: Rc<dyn Fn(String)> = Rc::new(move |url| {
            if ["https://", "http://", "mailto:"]
                .iter()
                .any(|kind| url.starts_with(kind))
            {
                let _ = gio::AppInfo::launch_default_for_uri(&url, gio::AppLaunchContext::NONE);
                // The page opens below
                flow.close();
            }
        });
        let flow = || Rc::clone(self);
        let card_callbacks = CardCallbacks {
            on_prompt: Rc::clone(&prompt),
            on_compose: {
                let flow = flow();
                Rc::new(move |text, _| flow.field.set_text(&text))
            },
            on_open_url: Rc::clone(&open),
            on_host_action: {
                let flow = flow();
                Rc::new(move |press| flow.press_card(press))
            },
            on_local_change: Rc::new(|| {}),
            on_day_selected: Rc::new(|_| {}),
            load_stored_picture: {
                let flow = flow();
                Rc::new(move |turn_id, widget_id, rev, then| {
                    let wanted = CardPictureRequest {
                        turn_id,
                        widget_id,
                        rev,
                        etag: None,
                    };
                    let pictures = Arc::clone(&flow.pictures);
                    flow.with_transport(move |transport| {
                        pictures::load_stored(pictures, Some(transport), wanted, then);
                    });
                })
            },
            load_remote_picture: Rc::new(pictures::load_remote),
        };
        let md_callbacks = MarkdownViewCallbacks {
            on_open_url: open,
            on_copy_code: {
                let flow = flow();
                Rc::new(move |code| {
                    gtk4::prelude::WidgetExt::display(&flow.window)
                        .clipboard()
                        .set_text(&code);
                })
            },
            // A program is run where one can read what it says, and say no before
            on_run_code: {
                let flow = flow();
                Rc::new(move |_, _, _, _, _| flow.open_in_app())
            },
            on_code_followup: prompt,
            on_code_dismiss: Rc::new(|_, _| {}),
            on_footnote: Rc::new(|_| {}),
            on_send_remarkable: Rc::new(|_, _| {}),
        };
        ViewCallbacks {
            on_copy_answer: {
                let flow = flow();
                Rc::new(move |_| flow.copy())
            },
            on_answer_question: {
                let flow = flow();
                Rc::new(move |conversation, text| flow.reply(conversation, text, false))
            },
            on_nudge_waiting: {
                let flow = flow();
                Rc::new(move |turn| flow.take_back(turn, true))
            },
            on_remove_waiting: {
                let flow = flow();
                Rc::new(move |turn| flow.take_back(turn, false))
            },
            on_activity_toggled: {
                let flow = flow();
                Rc::new(move |turn, has_prose, open| flow.answer.keep_open(&turn, has_prose, open))
            },
            card_callbacks,
            md_callbacks,
        }
    }

    /// A control of a card does something at once.
    fn press_card(self: &Rc<Self>, press: CardPress) {
        let key = (press.turn_id.to_string(), press.widget_id.clone());
        let state = self.answer.cards.borrow().get(&key).cloned();
        if let Some(state) = &state {
            state.borrow_mut().pending = true;
        }
        // The button that was used is drawn anew, and GTK would give its focus to a label
        self.field.text.grab_focus();
        self.draw();
        let (flow, round) = (Rc::clone(self), self.round.get());
        self.with_transport(move |transport| {
            stream::send_card_action(transport, press, move |reply| {
                if let Some(state) = &state {
                    state.borrow_mut().pending = false;
                }
                if flow.round.get() != round {
                    return;
                }
                match reply {
                    CardActionReply::Ended(result) => {
                        let bad = !matches!(result.outcome, WidgetActionOutcome::Done);
                        if let Some(state) = &state
                            && !result.message.trim().is_empty()
                        {
                            state.borrow_mut().note = Some((result.message.clone(), bad));
                        }
                        flow.answer.put(&result.widgets);
                    }
                    CardActionReply::Started(turn) => {
                        flow.follow(turn);
                    }
                }
                flow.draw();
            });
        });
    }

    /// The button of a card asked something, and the answer to that is next.
    fn follow(self: &Rc<Self>, turn: StartedTurn) {
        self.leave_turn();
        self.at.set(At::Thinking);
        self.began.set(Instant::now());
        self.step.replace(copy::shared().turn.thinking.clone());
        self.answer.begin(true);
        self.stage.forget_request();
        self.stage.close_sheet();
        self.settle();
        self.start_clock();
        let (round, news) = (self.round.get(), self.news.clone());
        let _ = self
            .news
            .send(News::Stream(round, StreamUiEvent::Started { id: turn.id }));
        let stream = stream::follow_started_turn(turn, None, move |event| {
            let _ = news.send(News::Stream(round, event));
        });
        self.stream.replace(stream);
    }
}

/// Starts a program and does not wait for it.
fn run(command: Vec<String>) {
    let Some((program, args)) = command.split_first() else {
        return;
    };
    match std::process::Command::new(program).args(args).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(error) => tracing::warn!("{program} did not start: {error}"),
    }
}

/// A shell that does not run or takes too long does not matter.
fn close_menu() {
    let close = protocol::Request::Close(protocol::Empty {});
    let Ok(shell) = protocol::connect(&close) else {
        return;
    };
    let _ = shell.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = protocol::read::<FromShell>(&mut std::io::BufReader::new(shell));
}
