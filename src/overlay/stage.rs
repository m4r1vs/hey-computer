//! The one window of the overlay: where each piece is at any moment, and how one becomes the other.
//!
//! The field is as wide as a menu of the shell and stands where that stands. Before it is there, its
//! matter is a drop that hangs at the upper edge of the screen. The answer grows between the
//! field and that place, so the field goes down, and the request stands above the answer.
//!
//! All of it is one widget as large as the monitor. It places its children itself, from springs, and
//! paints what is no widget: the drop, the shadows, the words that are heard and the request. It knows
//! nothing of the conversation; `flow` says what happens. At rest it has no clock.

use std::cell::{Cell, OnceCell, RefCell};
use std::f64::consts::TAU;
use std::time::Duration;

use gtk4::{gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};
use wayland_shell_daemon::theme;

use super::edge::{self, BALL, Drop, TEAR_MS, TEARS_AT};
use crate::look::Rgba;
use crate::look::bar::{Carried, Phase};
use crate::look::motion::{Kind, SPEED, Spring, Tween, lerp, smooth, sped_up};
use crate::look::path::Path;
use crate::viewer::composer::LARGE;
use crate::viewer::motion::animated;
use crate::viewer::paint::{self, Pose, rgba};
use crate::viewer::wave::WaveBar;

/// The field with one line, as a menu of the shell.
pub const WIDE: f64 = 760.0;
pub const HIGH: f64 = 88.0;
pub const ROUND: f64 = 44.0;
/// Between two pieces.
pub const GAP: f64 = 12.0;
/// Of the face on its seat, and where that is.
pub const FACE: f64 = 60.0;
pub const SEAT: f64 = 84.0;
const BUTTON: f64 = LARGE as f64;
/// Of everything that the answer can take, in the middle of the monitor.
const COLUMN: f64 = 736.0;
/// The request above the answer has to fit.
const ROOF: f64 = 72.0;
/// The words in the field: from the left, and how wide they can be.
const LEFT: f64 = 36.0;
const WORDS: f64 = 620.0;
/// Above and below more than one line.
const PAD: f64 = 22.0;
/// A line below the words.
const HINT: f64 = 20.0;
/// The size of the words, the height of a line, and how many of those there can be. The first one that
/// has room for the text is taken.
pub const SIZES: [(f64, f64, i32); 3] = [(28.0, 36.0, 1), (22.0, 30.0, 3), (18.0, 26.0, 8)];
/// As high the words in the field can get. More than that scrolls.
const MOST: f64 = SIZES[2].1 * SIZES[2].2 as f64;
/// Words in the drop and in the request.
const SMALL: f64 = 18.0;
/// The face in the drop.
const IN_DROP: f64 = 50.0;
/// The body widens late, so it is a drop for most of its way.
const WIDEN: f64 = 1.7;
/// From the part of the face that is above an edge to its middle.
const SUNK: f64 = 0.27;

const SHELL: Kind = kind(0.9, 700.0);
const OUT: Kind = kind(0.62, 120.0);
const WITHDRAW: Kind = kind(1.0, 210.0);
const FLOW: Kind = kind(0.86, 330.0);
const QUICK: Kind = kind(0.9, 620.0);
const PACK: Kind = kind(1.0, 300.0);
const HARD: Kind = kind(1.0, 900.0);

const fn kind(damping: f64, stiffness: f64) -> Kind {
    Kind { damping, stiffness }
}

/// A text at the size that fits.
#[derive(Debug, Clone)]
pub struct Words {
    layout: pango::Layout,
    pub tier: usize,
    wide: f64,
    high: f64,
}

impl Words {
    fn field(&self, hint: f64) -> f64 {
        HIGH.max(self.high + 2.0 * PAD) + hint
    }

    /// Typed ones scroll when there are too many.
    fn typed_field(&self, hint: f64) -> f64 {
        self.field(hint).min(MOST + 2.0 * PAD + hint)
    }
}

/// The request on its way from the field to its place.
struct Asked {
    words: Words,
    /// How much smaller it is there.
    scale: f64,
    /// Of the field that it left.
    field: f64,
}

/// One that makes room for the next, and slides down behind the answer.
struct Past {
    asked: Asked,
    at: [f64; 2],
}

/// The face is thrown from the drop to its seat, or back.
struct Flight {
    out: bool,
    passed: f64,
    time: f64,
    high: f64,
    from: [f64; 2],
    sizes: [f64; 2],
    lean: f64,
}

struct Motion {
    out: Spring,
    torn: Tween,
    /// What hung on the edge when the body left.
    left: Spring,
    wide: Spring,
    tall: Spring,
    /// From the drop to the field.
    flow: Spring,
    /// How high the answer is. Less than nothing closes the gap.
    open: Spring,
    grow: Spring,
    sent: Spring,
    past: Spring,
    size: Spring,
}

impl Motion {
    fn new() -> Self {
        let fine = |value: f64, kind| Spring::new([value], kind, 0.001);
        let pixels = |value: f64, kind| Spring::new([value], kind, 0.05);
        Self {
            out: fine(0.0, OUT),
            torn: Tween::new([0.0], |x| 1.0 - (1.0 - x).powi(3)),
            left: fine(0.0, kind(1.0, 420.0)),
            wide: pixels(0.0, kind(0.82, 300.0)),
            tall: pixels(2.0 * BALL, kind(0.82, 300.0)),
            flow: fine(0.0, FLOW),
            open: pixels(-GAP, SHELL),
            grow: pixels(0.0, SHELL),
            sent: fine(0.0, kind(0.86, 320.0)),
            past: fine(0.0, kind(1.0, 520.0)),
            size: fine(1.0, kind(0.9, 420.0)),
        }
    }

    fn springs(&mut self) -> [&mut Spring; 10] {
        [
            &mut self.out,
            &mut self.left,
            &mut self.wide,
            &mut self.tall,
            &mut self.flow,
            &mut self.open,
            &mut self.grow,
            &mut self.sent,
            &mut self.past,
            &mut self.size,
        ]
    }

    fn step(&mut self, dt: f64) {
        self.torn.step(dt);
        for spring in self.springs() {
            spring.step(dt);
        }
    }

    fn moving(&mut self) -> bool {
        self.torn.moving() || self.springs().iter().any(|spring| spring.moving())
    }
}

fn go(spring: &mut Spring, to: f64) {
    spring.go([to], !animated());
}

fn go_as(spring: &mut Spring, to: f64, kind: Kind) {
    spring.kind = kind;
    go(spring, to);
}

/// A box with round corners.
#[derive(Debug, Clone, Copy)]
struct Body {
    x: f64,
    y: f64,
    wide: f64,
    high: f64,
    round: f64,
}

impl Body {
    fn outline(&self, [x, y]: [f64; 2]) -> gsk::RoundedRect {
        let rect = graphene::Rect::new(
            (self.x - x) as f32,
            (self.y - y) as f32,
            self.wide.max(0.0) as f32,
            self.high.max(0.0) as f32,
        );
        gsk::RoundedRect::from_rect(rect, self.round as f32)
    }
}

/// The widgets in it.
pub struct Parts {
    pub bar: WaveBar,
    /// What is typed.
    pub text: gtk4::Widget,
    /// What the field says: a placeholder, or what Computer does.
    pub line: gtk4::Widget,
    /// What the question is about.
    pub hint: gtk4::Label,
    pub button: gtk4::Widget,
    pub panel: gtk4::Widget,
}

impl Parts {
    fn all(&self) -> [&gtk4::Widget; 6] {
        [
            self.panel.upcast_ref(),
            self.bar.upcast_ref(),
            &self.line,
            &self.text,
            self.hint.upcast_ref(),
            &self.button,
        ]
    }
}

/// What somebody waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// The face sits on its edge.
    Seated,
    /// The words of the request are in the field again.
    Back,
    /// Nothing is left on the screen.
    Gone,
}

type Then = Box<dyn FnOnce()>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Stage {
        pub(super) parts: OnceCell<Parts>,
        pub(super) motion: RefCell<Option<Motion>>,
        pub(super) flight: RefCell<Option<Flight>>,
        /// The face is not in the hands of the wave.
        pub(super) rides: Cell<bool>,
        /// It comes up in the drop from under the wave.
        pub(super) under: Cell<bool>,
        pub(super) behind: Cell<bool>,
        pub(super) level: Cell<f64>,
        pub(super) float: Cell<f64>,
        pub(super) holds: Cell<bool>,
        pub(super) heard: RefCell<Option<Words>>,
        pub(super) asked: RefCell<Option<Asked>>,
        pub(super) past: RefCell<Option<Past>>,
        pub(super) sheet: Cell<bool>,
        /// How high the answer is laid out, whatever is seen of it.
        pub(super) laid: Cell<f64>,
        /// The edge that the wave knows.
        pub(super) told: Cell<f64>,
        pub(super) waits: RefCell<Vec<(Moment, Then)>>,
        pub(super) run: Cell<u64>,
        pub(super) clock: Cell<bool>,
        pub(super) region: RefCell<Vec<[i32; 4]>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Stage {
        const NAME: &'static str = "HeyComputerStage";
        type Type = super::Stage;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Stage {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Stage {
        fn measure(&self, _: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn size_allocate(&self, _: i32, _: i32, _: i32) {
            self.obj().place();
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.obj().paint(snapshot);
        }
    }
}

glib::wrapper! {
    /// See the head of this file.
    pub struct Stage(ObjectSubclass<imp::Stage>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Stage {
    pub fn new(parts: Parts) -> Self {
        let stage: Self = glib::Object::new();
        for child in parts.all() {
            child.set_parent(&stage);
        }
        let _ = stage.imp().parts.set(parts);
        stage.imp().motion.replace(Some(Motion::new()));
        stage
    }

    fn parts(&self) -> &Parts {
        self.imp().parts.get().expect("made in `new`")
    }

    /// Changes what moves, and lets it move.
    fn change<T>(&self, change: impl FnOnce(&mut Motion) -> T) -> T {
        let out = change(
            self.imp()
                .motion
                .borrow_mut()
                .as_mut()
                .expect("made in `new`"),
        );
        self.wake();
        out
    }

    fn read<T>(&self, read: impl FnOnce(&Motion) -> T) -> T {
        read(self.imp().motion.borrow().as_ref().expect("made in `new`"))
    }

    // ---- Time ----------------------------------------------------------------

    /// Calls `then` later, if nothing else has begun until then.
    pub fn after(&self, ms: u64, then: impl FnOnce() + 'static) {
        let (run, weak) = (self.imp().run.get(), self.downgrade());
        glib::timeout_add_local_once(Duration::from_millis(ms), move || {
            if weak
                .upgrade()
                .is_some_and(|stage| stage.imp().run.get() == run)
            {
                then();
            }
        });
    }

    pub fn when(&self, moment: Moment, then: impl FnOnce() + 'static) {
        self.imp().waits.borrow_mut().push((moment, Box::new(then)));
        self.wake();
    }

    /// Whatever was going to happen does not.
    pub fn calm(&self) {
        self.imp().run.set(self.imp().run.get() + 1);
        self.imp().waits.borrow_mut().clear();
    }

    fn wake(&self) {
        self.queue_allocate();
        if self.imp().clock.replace(true) {
            return;
        }
        let last = Cell::new(None);
        self.add_tick_callback(move |stage, clock| {
            let now = clock.frame_time();
            let passed = last.replace(Some(now)).map_or(0, |last: i64| now - last);
            if stage.frame((passed as f64 / 1e6).min(0.1 / SPEED)) {
                glib::ControlFlow::Continue
            } else {
                stage.imp().clock.set(false);
                glib::ControlFlow::Break
            }
        });
    }

    /// Says whether there is another one.
    fn frame(&self, dt: f64) -> bool {
        let imp = self.imp();
        let moving = {
            let mut motion = imp.motion.borrow_mut();
            let motion = motion.as_mut().expect("made in `new`");
            motion.step(dt);
            if imp.holds.get() && motion.out.now() >= TEARS_AT && motion.torn.target() == [0.0] {
                motion.torn.go([1.0], TEAR_MS, !animated());
            }
            motion.moving()
        };
        if imp.holds.get() {
            imp.float.set(imp.float.get() + dt * TAU / edge::FLOAT);
        }
        let landed = imp.flight.borrow_mut().as_mut().is_some_and(|flight| {
            flight.passed += dt * SPEED;
            flight.passed >= flight.time
        });
        if landed {
            let out = imp.flight.take().is_some_and(|flight| flight.out);
            if out {
                self.seat();
            } else {
                imp.behind.set(false);
            }
        }
        if self.read(|motion| !motion.past.moving()) {
            imp.past.take();
        }
        self.queue_allocate();
        self.queue_draw();
        self.tell();
        moving || imp.holds.get() || imp.flight.borrow().is_some()
    }

    /// Calls those whose moment has come.
    fn tell(&self) {
        let imp = self.imp();
        let (back, gone) = self.read(|motion| {
            (
                motion.sent.target() == [0.0] && motion.sent.now().abs() < 0.002,
                !motion.out.moving() && motion.out.now() == 0.0,
            )
        });
        let seated = !imp.rides.get();
        let mut waits = imp.waits.borrow_mut();
        let come = |moment: &Moment| match moment {
            Moment::Seated => seated,
            Moment::Back => back,
            Moment::Gone => gone,
        };
        let (due, rest) = waits.drain(..).partition(|(moment, _)| come(moment));
        let due: Vec<(Moment, Then)> = due;
        *waits = rest;
        drop(waits);
        for (_, then) in due {
            then();
        }
    }

    // ---- What happens --------------------------------------------------------

    /// The key is down: the drop comes over the edge.
    pub fn drop_in(&self) {
        let imp = self.imp();
        self.calm();
        imp.holds.set(true);
        imp.level.set(0.0);
        imp.asked.take();
        imp.past.take();
        imp.heard.take();
        imp.sheet.set(false);
        imp.flight.take();
        imp.behind.set(false);
        imp.under.set(false);
        imp.rides.set(true);
        self.change(|motion| {
            let out = motion.out.now().max(0.0);
            *motion = Motion::new();
            motion.out.jump([out]);
            go(&mut motion.out, 1.0);
        });
        self.hang(0.0);
    }

    /// The key is up, or the words are thrown away.
    pub fn let_go(&self) {
        self.imp().holds.set(false);
        self.imp().level.set(0.0);
    }

    /// How loud the voice is.
    pub fn hear(&self, level: f64) {
        self.imp().level.set(level);
    }

    /// The words so far. `live` may still change.
    pub fn show_words(&self, finished: &str, live: &str) {
        let text = format!("{} {}", finished.trim(), live.trim());
        let text = text.trim();
        let words = (!text.is_empty()).then(|| {
            let words = self.fit(text);
            if !live.trim().is_empty() {
                let start = text.len() - live.trim().len();
                let mut quiet = pango::AttrInt::new_foreground_alpha(u16::MAX / 100 * 66);
                quiet.set_start_index(start as u32);
                let attributes = words.layout.attributes().unwrap_or_default();
                attributes.insert(quiet);
                words.layout.set_attributes(Some(&attributes));
            }
            words
        });
        let scale = words
            .as_ref()
            .map_or(0.0, |words| SMALL / SIZES[words.tier].0);
        let (wide, high) = words.as_ref().map_or((0.0, 2.0 * BALL), |words| {
            (words.wide * scale + 24.0, words.high * scale + 24.0)
        });
        let hint = self.hint();
        self.change(|motion| {
            go(&mut motion.wide, wide);
            go(&mut motion.tall, high.max(2.0 * BALL));
            if motion.flow.target() == [1.0] {
                let field = words
                    .as_ref()
                    .map_or(HIGH + hint, |words| words.field(hint));
                go(&mut motion.grow, field - HIGH);
            }
        });
        self.imp().heard.replace(words);
    }

    /// The drop becomes the field, and the face jumps to its seat. What hung on the edge draws back.
    pub fn become_field(&self, quick: bool) {
        let imp = self.imp();
        self.let_go();
        let top = self.top();
        let flight = self.read(|motion| {
            let body = self.drop_body(motion);
            let y = body.y + motion.tall.now() / 2.0;
            // Not beyond the edge of the screen: after a tap the drop is hardly out of it
            let high = (y + 0.17 * (top - 16.0 - y) - 34.0) / 0.91;
            Flight {
                out: true,
                passed: 0.0,
                time: 0.46,
                high: high.clamp(10.0, 84.0),
                from: [body.x + BALL, y],
                sizes: [IN_DROP, FACE],
                lean: -10.0,
            }
        });
        imp.under.set(false);
        if animated() {
            imp.flight.replace(Some(flight));
        } else {
            self.seat();
        }
        let hint = self.hint();
        let words = imp.heard.borrow().as_ref().map(|words| words.field(hint));
        self.change(|motion| {
            if motion.torn.target() == [0.0] && motion.out.now() > 0.02 {
                motion.left.jump([motion.out.now().min(TEARS_AT)]);
                go(&mut motion.left, 0.0);
            }
            motion.torn.go([1.0], TEAR_MS, !animated());
            go_as(&mut motion.flow, 1.0, if quick { QUICK } else { FLOW });
            go(&mut motion.grow, words.unwrap_or(HIGH + hint) - HIGH);
        });
    }

    /// The wave has the face again.
    fn seat(&self) {
        let imp = self.imp();
        imp.flight.take();
        imp.rides.set(false);
        imp.behind.set(false);
        self.parts().bar.carry(None);
        self.parts().bar.land(-2.0, 260.0);
    }

    /// How high the field is for what is typed, whose size is returned.
    pub fn fit_field(&self, text: &str) -> usize {
        let words = self.fit(text);
        let high = words.typed_field(self.hint()) - HIGH;
        self.change(|motion| go(&mut motion.grow, high));
        words.tier
    }

    /// The words of another size glide there.
    pub fn glide(&self, from: usize, to: usize) {
        self.change(|motion| {
            motion
                .size
                .jump([motion.size.now() * SIZES[from].0 / SIZES[to].0]);
            go(&mut motion.size, 1.0);
        });
    }

    /// The words lift off the field. They keep their lines, so it is the same picture, only smaller.
    pub fn ask(&self, text: &str) {
        let imp = self.imp();
        self.move_past();
        let words = self.fit(text);
        let most = WIDE - SEAT - FACE / 2.0 - 2.0 * GAP - 2.0 * 2.0 * GAP;
        let scale = (SMALL / SIZES[words.tier].0).min(most / words.wide.max(1.0));
        imp.heard.take();
        let field = HIGH + self.read(|motion| motion.grow.now());
        imp.asked.replace(Some(Asked {
            words,
            scale,
            field,
        }));
        self.change(|motion| {
            motion.sent.jump([0.0]);
            go(&mut motion.sent, 1.0);
            go(&mut motion.grow, 0.0);
            motion.size.jump([1.0]);
        });
    }

    /// The last request makes room.
    fn move_past(&self) {
        let imp = self.imp();
        let Some(asked) = imp.asked.take() else {
            return;
        };
        if animated() {
            let at = self.read(|motion| self.request_place(motion, &asked, 1.0));
            imp.past.replace(Some(Past { asked, at }));
            self.change(|motion| {
                motion.past.jump([0.0]);
                go(&mut motion.past, 1.0);
            });
        }
    }

    /// The request comes back into the field. At [`Moment::Back`] it can be typed in again.
    pub fn take_back(&self) {
        let high = self
            .imp()
            .asked
            .borrow()
            .as_ref()
            .map(|asked| asked.words.typed_field(0.0));
        self.change(|motion| {
            go(&mut motion.sent, 0.0);
            go(&mut motion.grow, high.unwrap_or(HIGH) - HIGH);
        });
    }

    /// It is in the field now.
    pub fn forget_request(&self) {
        self.imp().asked.take();
        self.queue_draw();
    }

    /// The answer opens, or has another height.
    pub fn open_sheet(&self) {
        self.imp().sheet.set(true);
        self.fit_sheet();
    }

    pub fn close_sheet(&self) {
        self.imp().sheet.set(false);
        self.change(|motion| go_as(&mut motion.open, -GAP, SHELL));
    }

    pub fn has_sheet(&self) -> bool {
        self.imp().sheet.get()
    }

    /// Everything goes back the way it came. Look for [`Moment::Gone`].
    pub fn close(&self) {
        let imp = self.imp();
        self.calm();
        imp.holds.set(false);
        let open = imp.sheet.get() || imp.asked.borrow().is_some();
        imp.sheet.set(false);
        self.change(|motion| {
            go_as(&mut motion.open, -GAP, HARD);
            go_as(&mut motion.grow, 0.0, HARD);
        });
        self.move_past();
        if open && animated() {
            let stage = self.clone();
            self.after(sped_up(210), move || stage.pack());
        } else {
            self.pack();
        }
    }

    /// The field closes around the face and is a drop again.
    fn pack(&self) {
        let imp = self.imp();
        imp.heard.take();
        let under = self.parts().bar.phase() != Phase::Seat;
        let y = self.top() - SUNK * FACE;
        imp.under.set(under);
        imp.rides.set(true);
        if !under && animated() {
            imp.behind.set(true);
            imp.flight.replace(Some(Flight {
                out: false,
                passed: 0.0,
                time: 0.31,
                high: 56.0,
                from: [self.left() + SEAT, y],
                sizes: [FACE, IN_DROP],
                lean: 8.0,
            }));
        }
        self.change(|motion| {
            motion.sent.jump([0.0]);
            motion.open.jump([-GAP]);
            motion.wide.jump([0.0]);
            motion.tall.jump([2.0 * BALL]);
            motion.out.jump([1.0]);
            motion.torn.jump([1.0]);
            motion.left.jump([0.0]);
            go_as(&mut motion.flow, 0.0, PACK);
        });
        let stage = self.clone();
        self.after(sped_up(290), move || stage.leave());
    }

    /// The drop goes back over the edge. Look for [`Moment::Gone`].
    pub fn leave(&self) {
        self.let_go();
        self.change(|motion| {
            go(&mut motion.wide, 0.0);
            go(&mut motion.tall, 2.0 * BALL);
            go_as(&mut motion.out, 0.0, WITHDRAW);
        });
    }

    // ---- Where everything is -------------------------------------------------

    fn left(&self) -> f64 {
        (f64::from(self.width()) - WIDE) / 2.0
    }

    /// Of the answer, and of the field without one.
    fn top(&self) -> f64 {
        ((f64::from(self.height()) - COLUMN) / 2.0)
            .max(ROOF)
            .round()
    }

    fn field_top(&self, motion: &Motion) -> f64 {
        self.top() + GAP + motion.open.now()
    }

    fn hint(&self) -> f64 {
        if self.parts().hint.text().is_empty() {
            0.0
        } else {
            HINT
        }
    }

    /// How high the answer can be at this moment.
    fn fit_sheet(&self) {
        if !self.imp().sheet.get() {
            return;
        }
        let grow = self.read(|motion| motion.grow.target()[0]);
        let room = f64::from(self.height()) - 2.0 * self.top() - GAP - HIGH - grow;
        let natural = self
            .parts()
            .panel
            .measure(gtk4::Orientation::Vertical, WIDE as i32);
        let high = f64::from(natural.1).min(room.max(160.0));
        if self.read(|motion| motion.open.target()) != [high] {
            self.change(|motion| go_as(&mut motion.open, high, SHELL));
        }
        self.imp().laid.set(high);
    }

    fn drop_body(&self, motion: &Motion) -> Body {
        let wide = 2.0 * BALL + motion.wide.now().max(0.0);
        Body {
            x: (f64::from(self.width()) - wide) / 2.0,
            y: edge::depth(motion.out.now()) - BALL,
            wide,
            high: motion.tall.now().max(2.0 * BALL),
            round: BALL,
        }
    }

    /// What there is of the field: all of it, or what has come of the drop.
    fn body(&self, motion: &Motion) -> Body {
        let full = Body {
            x: self.left(),
            y: self.field_top(motion),
            wide: WIDE,
            high: HIGH + motion.grow.now(),
            round: ROUND,
        };
        let flow = motion.flow.now();
        let part = flow.clamp(0.0, 1.0);
        if part >= 1.0 && !motion.flow.moving() {
            return full;
        }
        let drop = self.drop_body(motion);
        let (wide, high) = (
            lerp(drop.wide, full.wide, part.powf(WIDEN)),
            lerp(drop.high, full.high, part),
        );
        // Both are in the middle of the screen
        let y = lerp(drop.y + drop.high / 2.0, full.y + full.high / 2.0, flow) - high / 2.0;
        Body {
            x: full.x + (full.wide - wide) / 2.0,
            y,
            wide,
            high,
            round: lerp(drop.round, full.round, part),
        }
    }

    /// The edge that the face looks over is so far above the field.
    fn hang(&self, above: f64) {
        self.imp().told.set(above);
        self.parts().bar.set_line(above, above);
    }

    fn place(&self) {
        let imp = self.imp();
        if self.width() == 0 {
            return;
        }
        self.fit_sheet();
        let motion = imp.motion.borrow();
        let motion = motion.as_ref().expect("made in `new`");
        let parts = self.parts();
        let body = self.body(motion);
        let (left, field) = (self.left(), self.field_top(motion));
        let high = HIGH + motion.grow.now();
        let part = motion.flow.now().clamp(0.0, 1.0);
        let settled = part >= 1.0;
        let corner = [left, field];

        // The face looks over the edge of the answer, which often stands still while the field goes down.
        // When it dives, its goal is in the field
        let above = (motion.open.now() + GAP).max(0.0);
        let follows = match parts.bar.phase() {
            Phase::Seat => !motion.open.moving(),
            Phase::Dive | Phase::Under => true,
            Phase::Rise => false,
        };
        if follows && (above - imp.told.get()).abs() > 0.02 {
            self.hang(above);
        }
        if imp.rides.get() {
            parts.bar.carry(Some(self.carried(motion, body, corner)));
        }
        let gone = gsk::RoundedRect::from_rect(graphene::Rect::zero(), 0.0);
        parts.bar.set_pose(Pose {
            body: if part == 0.0 {
                Some(gone)
            } else {
                (!settled || motion.flow.moving()).then(|| body.outline(corner))
            },
            behind: imp.behind.get(),
            shift: imp.told.get() - above,
        });

        let put = |child: &gtk4::Widget, x: f64, y: f64, wide: f64, high: f64, scale: f64| {
            let middle = graphene::Point::new((wide / 2.0) as f32, (high / 2.0) as f32);
            let mut place =
                gsk::Transform::new().translate(&graphene::Point::new(x as f32, y as f32));
            if scale != 1.0 {
                let back = graphene::Point::new(-middle.x(), -middle.y());
                place = place
                    .translate(&middle)
                    .scale(scale as f32, scale as f32)
                    .translate(&back);
            }
            // Somebody has to ask before it is given its size
            child.measure(gtk4::Orientation::Horizontal, -1);
            child.allocate(wide as i32, high as i32, -1, Some(place));
        };
        put(parts.bar.upcast_ref(), left, field, WIDE, high, 1.0);

        // What is in the field keeps to the walls of the body while that grows
        let cut = if settled {
            0.0
        } else {
            ((WIDE - body.wide) / 2.0).max(0.0)
        };
        let field = if settled {
            field
        } else {
            body.y + (body.high - high) / 2.0
        };
        let below = self.hint();
        let words = parts
            .text
            .measure(gtk4::Orientation::Vertical, WORDS as i32)
            .1;
        let words = f64::from(words).min(MOST);
        let size = motion.size.now();
        // Where they will stand, or the lines would go up with each new one and come down again
        let room = if settled {
            HIGH + motion.grow.target()[0]
        } else {
            high
        };
        let text = (room - below - words) / 2.0;
        // They grow from the left, where they begin, and from their own middle. The view is always as high
        // as it can get: GTK goes to a new line as soon as that is typed, and when the view got higher only
        // after that, the first line would be gone
        let aside = WORDS * (size - 1.0) / 2.0;
        let down = (MOST - words) * (size - 1.0) / 2.0;
        put(
            &parts.text,
            left + LEFT + aside + cut,
            field + text + down,
            WORDS,
            MOST,
            size,
        );
        let line = SIZES[0].1;
        put(
            &parts.line,
            left + LEFT + cut,
            field + (HIGH - line) / 2.0,
            WORDS,
            line,
            1.0,
        );
        let hint = parts.hint.upcast_ref();
        put(
            hint,
            left + LEFT + cut,
            field + high - below - 16.0,
            WORDS,
            HINT,
            1.0,
        );
        let inset = (HIGH - BUTTON) / 2.0;
        put(
            &parts.button,
            left + WIDE - inset - BUTTON - cut,
            field + high - inset - BUTTON,
            BUTTON,
            BUTTON,
            if settled {
                1.0
            } else {
                smooth(0.3, 0.9, part).max(0.01)
            },
        );
        let seen = motion.open.now() > 0.5;
        if seen {
            put(&parts.panel, left, self.top(), WIDE, imp.laid.get(), 1.0);
        }
        for (child, seen) in [
            (&parts.panel, seen),
            (&parts.line, part > 0.0),
            (&parts.text, part > 0.0),
            (&parts.button, part > 0.0),
        ] {
            if child.is_child_visible() != seen {
                child.set_child_visible(seen);
            }
        }
        self.let_through(motion, body);
    }

    /// Clicks reach the windows below everywhere but on the pieces, and on all of it while there is only
    /// a drop.
    fn let_through(&self, motion: &Motion, body: Body) {
        let imp = self.imp();
        let mut pieces = Vec::new();
        if motion.flow.target() == [1.0] {
            let whole = |x: f64, y: f64, wide: f64, high: f64| {
                [x, y, wide, high].map(|value| value.round() as i32)
            };
            pieces.push(whole(body.x, body.y, body.wide, body.high));
            let mut edge = body.y;
            if motion.open.now() > 0.5 {
                edge = self.top();
                pieces.push(whole(self.left(), edge, WIDE, motion.open.now()));
            }
            // The face can be poked
            let (x, high) = (self.left() + SEAT - FACE / 2.0, FACE * (0.5 + SUNK));
            pieces.push(whole(x, edge - high, FACE, high));
        }
        if *imp.region.borrow() == pieces {
            return;
        }
        let Some(surface) = self.native().and_then(|native| native.surface()) else {
            return;
        };
        let region = gtk4::cairo::Region::create();
        for [x, y, wide, high] in &pieces {
            let _ = region.union_rectangle(&gdk::cairo::RectangleInt::new(*x, *y, *wide, *high));
        }
        surface.set_input_region(Some(&region));
        imp.region.replace(pieces);
    }

    /// A new surface takes every click until it is told.
    pub fn forget_region(&self) {
        self.imp().region.replace(vec![[0; 4]]);
        self.queue_allocate();
    }

    /// The face outside of the wave, seen from the corner of the field. The jumps are thrown, not drawn.
    fn carried(&self, motion: &Motion, body: Body, [left, top]: [f64; 2]) -> Carried {
        let imp = self.imp();
        let part = motion.flow.now().clamp(0.0, 1.0);
        let high = if part > 0.0 {
            body.high
        } else {
            motion.tall.now()
        };
        let home = [body.x + BALL, body.y + high / 2.0];
        let mut flight = imp.flight.borrow_mut();
        let Some(flight) = flight.as_mut() else {
            let mut size = IN_DROP * (1.0 + 0.12 * imp.level.get());
            if imp.under.get() {
                size *= (1.0 - smooth(0.05, 0.6, part)).max(0.001);
            }
            return Carried {
                x: home[0] - left,
                y: home[1] - top,
                size,
                angle: 0.0,
                scale: [1.0; 2],
            };
        };
        // From where it was to where its goal is now: the body moves below it in the meantime
        let t = (flight.passed / flight.time).clamp(0.0, 1.0);
        let goal = if flight.out {
            [body.x + SEAT, body.y - SUNK * FACE]
        } else {
            home
        };
        let speed = (1.0 - 2.0 * t) * -4.0 * flight.high / flight.time;
        let fall = t * t * (1.6 - 0.6 * t);
        let y = lerp(flight.from[1], goal[1], fall) - 4.0 * flight.high * t * (1.0 - t);
        let size = lerp(flight.sizes[0], flight.sizes[1], smooth(0.0, 0.8, t));
        let above = t > 0.3 && y + size * 0.5 < body.y + 2.0 || t > 0.62;
        if above {
            // It changes sides while all of it is above
            imp.behind.set(flight.out);
        }
        let squash = 0.1 * smooth(200.0, 900.0, speed.abs());
        Carried {
            x: lerp(flight.from[0], goal[0], t) - left,
            y: y - top,
            size,
            angle: flight.lean * (TAU / 2.0 * t).sin(),
            scale: [1.0 - 0.5 * squash, 1.0 + squash],
        }
    }

    /// The corner of the words of the request, where `t` says how far they have come.
    fn request_place(&self, motion: &Motion, asked: &Asked, t: f64) -> [f64; 2] {
        let high = asked.words.high * asked.scale;
        let case = (high + 26.0).max(48.0);
        let from = [LEFT, (asked.field - asked.words.high) / 2.0];
        let to = [
            WIDE - 2.0 * GAP - asked.words.wide * asked.scale,
            self.top() - self.field_top(motion) - GAP - case + (case - high) / 2.0,
        ];
        [
            self.left() + lerp(from[0], to[0], t),
            self.field_top(motion) + lerp(from[1], to[1], t),
        ]
    }

    // ---- The words -----------------------------------------------------------

    /// A text at the largest size that has room for it.
    fn fit(&self, text: &str) -> Words {
        let mut tier = 0;
        loop {
            let (layout, lines) = self.layout(text, tier);
            if tier + 1 == SIZES.len() || lines <= SIZES[tier].2 {
                let (wide, high) = layout.pixel_size();
                let (wide, high) = (f64::from(wide), f64::from(high));
                return Words {
                    layout,
                    tier,
                    wide,
                    high,
                };
            }
            tier += 1;
        }
    }

    fn layout(&self, text: &str, tier: usize) -> (pango::Layout, i32) {
        let (size, line, _) = SIZES[tier];
        let layout = self.parts().text.create_pango_layout(Some(text));
        let mut font = layout.context().font_description().unwrap_or_default();
        font.set_absolute_size(size * f64::from(pango::SCALE));
        layout.set_font_description(Some(&font));
        layout.set_width(WORDS as i32 * pango::SCALE);
        layout.set_wrap(pango::WrapMode::WordChar);
        let attributes = pango::AttrList::new();
        attributes.insert(pango::AttrInt::new_line_height_absolute(
            line as i32 * pango::SCALE,
        ));
        layout.set_attributes(Some(&attributes));
        let lines = layout.line_count();
        (layout, lines)
    }

    // ---- The picture ---------------------------------------------------------

    fn paint(&self, snapshot: &gtk4::Snapshot) {
        let imp = self.imp();
        let parts = self.parts();
        let motion = imp.motion.borrow();
        let motion = motion.as_ref().expect("made in `new`");
        let body = self.body(motion);
        let part = motion.flow.now().clamp(0.0, 1.0);
        let role = |name: &str| role(name);

        let lift = if part > 0.0 { 1.0 } else { motion.torn.now() };
        if lift > 0.01 && (part > 0.0 || motion.out.now() > 0.001) {
            shadow(snapshot, &body.outline([0.0; 2]), lift);
        }
        if let Some(past) = &*imp.past.borrow() {
            let edge = self.top();
            let clip = graphene::Rect::new(0.0, 0.0, self.width() as f32, edge as f32);
            snapshot.push_clip(&clip);
            let case = (past.asked.words.high * past.asked.scale + 26.0).max(48.0);
            let down = (case + 2.0 * GAP) * motion.past.now();
            let at = [past.at[0], past.at[1] + down];
            shadow(
                snapshot,
                &case_of(&past.asked, at, 1.0).outline([0.0; 2]),
                1.0,
            );
            self.request(snapshot, &past.asked, at, 1.0);
            snapshot.pop();
        }
        // The answer stands as near as the request, so the shadow goes below it
        let asked = imp.asked.borrow();
        let asked = asked.as_ref().map(|asked| {
            let t = motion.sent.now();
            (asked, self.request_place(motion, asked, t), t)
        });
        if let Some((asked, at, t)) = asked {
            let outline = case_of(asked, at, t).outline([0.0; 2]);
            shadow(snapshot, &outline, smooth(0.3, 1.0, t.clamp(0.0, 1.0)));
        }
        if motion.open.now() > 0.5 {
            let seen = Body {
                x: self.left(),
                y: self.top(),
                wide: WIDE,
                high: motion.open.now(),
                round: ROUND.min(motion.open.now() / 2.0),
            };
            let outline = seen.outline([0.0; 2]);
            shadow(snapshot, &outline, 1.0);
            snapshot.push_rounded_clip(&outline);
            snapshot.append_color(&rgba(role("surface")), outline.bounds());
            self.snapshot_child(&parts.panel, snapshot);
            snapshot.pop();
        }

        let mut drop = Path::default();
        if part == 0.0 && motion.out.now() > 0.001 {
            Drop {
                out: motion.out.now().clamp(0.0, 1.3),
                torn: motion.torn.now(),
                level: imp.level.get(),
                phase: imp.float.get(),
                at: body.x + BALL,
            }
            .draw(&mut drop);
        }
        if motion.left.now() > 0.004 {
            Drop {
                out: motion.left.now(),
                at: f64::from(self.width()) / 2.0,
                ..Drop::default()
            }
            .draw(&mut drop);
        }
        paint::fill(snapshot, &drop, role("primary-container"));
        if part == 0.0 && (body.wide > 2.0 * BALL + 1.0 || body.high > 2.0 * BALL + 1.0) {
            snapshot.push_rounded_clip(&body.outline([0.0; 2]));
            let outline = body.outline([0.0; 2]);
            snapshot.append_color(&rgba(role("primary-container")), outline.bounds());
            snapshot.pop();
        }
        self.snapshot_child(&parts.bar, snapshot);

        snapshot.push_rounded_clip(&body.outline([0.0; 2]));
        if part > 0.0 {
            for child in [&parts.line, &parts.text, parts.hint.upcast_ref()] {
                self.snapshot_child(child, snapshot);
            }
        }
        if let Some(words) = &*imp.heard.borrow() {
            let small = SMALL / SIZES[words.tier].0;
            let below = self.hint();
            let y = lerp(
                (body.high - words.high * small) / 2.0,
                (body.high - below - words.high) / 2.0,
                part,
            );
            let x = lerp(2.0 * BALL + 2.0, LEFT, part);
            let ink = role("on-primary-container");
            let at = [body.x + x, body.y + y];
            write(snapshot, &words.layout, at, lerp(small, 1.0, part), ink);
        }
        snapshot.pop();
        if part > 0.0 {
            self.snapshot_child(&parts.button, snapshot);
        }
        if let Some((asked, at, t)) = asked {
            self.request(snapshot, asked, at, t);
        }
    }

    /// The request, `t` of its way from the field to its place above the answer.
    fn request(&self, snapshot: &gtk4::Snapshot, asked: &Asked, at: [f64; 2], t: f64) {
        let part = t.clamp(0.0, 1.0);
        let outline = case_of(asked, at, t).outline([0.0; 2]);
        // In the field it has no body of its own yet, or the wave would show its outline
        let tone = smooth(0.1, 0.8, part);
        let mut fill = role("primary-container").mix(role("surface"), tone);
        fill.0[3] = smooth(0.0, 0.14, part);
        snapshot.push_rounded_clip(&outline);
        snapshot.append_color(&rgba(fill), outline.bounds());
        snapshot.pop();
        let ink = role("on-primary-container").mix(role("on-surface"), tone);
        let scale = lerp(1.0, asked.scale, t);
        write(snapshot, &asked.words.layout, at, scale, ink);
    }
}

/// The body around the words of a request at `x`, `y`.
fn case_of(asked: &Asked, [x, y]: [f64; 2], t: f64) -> Body {
    let part = t.clamp(0.0, 1.0);
    let scale = lerp(1.0, asked.scale, t);
    let small = asked.words.high * asked.scale;
    let case = (small + 26.0).max(48.0);
    let side = lerp(18.0, 2.0 * GAP, part);
    let above = lerp(10.0, (case - small) / 2.0, part);
    let high = asked.words.high * scale + 2.0 * above;
    Body {
        x: x - side,
        y: y - above,
        wide: asked.words.wide * scale + 2.0 * side,
        high,
        round: (2.0 * GAP).min(high / 2.0),
    }
}

/// A color of the shell.
pub fn role(name: &str) -> Rgba {
    Rgba::from_hex(&theme::color(name)).unwrap_or(Rgba([0.5, 0.5, 0.5, 1.0]))
}

/// That of every piece of the shell, as strong as `part`.
fn shadow(snapshot: &gtk4::Snapshot, outline: &gsk::RoundedRect, part: f64) {
    if part > 0.0 {
        let black = gdk::RGBA::new(0.0, 0.0, 0.0, (0.32 * part) as f32);
        snapshot.append_outset_shadow(
            outline,
            &black,
            0.0,
            10.0 * part as f32,
            0.0,
            40.0 * part as f32,
        );
    }
}

fn write(
    snapshot: &gtk4::Snapshot,
    layout: &pango::Layout,
    [x, y]: [f64; 2],
    scale: f64,
    ink: Rgba,
) {
    snapshot.save();
    snapshot.translate(&graphene::Point::new(x as f32, y as f32));
    snapshot.scale(scale as f32, scale as f32);
    snapshot.append_layout(layout, &rgba(ink));
    snapshot.restore();
}
