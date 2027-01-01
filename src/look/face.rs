//! The living face: a soft shape in one tone with the eyes and brows of the
//! app's icon in another.
//!
//! It has a mood, looks somewhere, reacts, and has a little life of its own, all
//! on springs. What it looks at comes in this order: a pointer on it, its own
//! reaction, a pointer anywhere, what it was told to look at, and only then its
//! pastime.

use std::f64::consts::TAU;

use super::data::{self, Beat, Mood, MoodLook, Shape};
use super::motion::{Chance, Kind, Spring, Tween, lerp, linear, standard};
use super::path::{Affine, Path, Piece, Point};
use super::{Pace, Rgba};

// How far each thing moves it: parts of its width, units of the glyph for the
// brows, and degrees.

/// See [`direction`].
const LOOK_EASE: f64 = 0.45;
const LOOK_EASE_NEAR: f64 = 0.16;
const LEAN_EASE: f64 = 0.6;
const LEAN_BODY: f64 = 0.018;
const LEAN_EYES: f64 = 0.05;
const LEAN_TURN: f64 = 3.5;
const BROW_SIDEWAYS: f64 = 24.0;
const BROW_DOWN: f64 = 55.0;
/// The brow on the side it looks to goes higher, and turns.
const BROW_RAISE: f64 = 50.0;
const BROW_RAISE_TURN: f64 = 7.0;
const BROW_LOWER_TURN: f64 = 5.0;
/// It grows by so much with the loudest voice.
const VOICE_GROWS: f64 = 0.07;

/// As far from its middle it can be touched.
const TOUCH: f64 = 0.5;
/// A press is felt slightly below where it is, so that a finger right on the
/// middle pushes the face down.
const PRESS_BELOW: f64 = 0.12;
const PRESS_AWAY: f64 = 0.035;
const PRESS_FLAT: f64 = 0.13;
const PRESS_WIDE: f64 = 0.07;
const DENT: f64 = 0.09;
const DENT_WIDTH: f64 = 0.5;

/// Pokes that follow each other within this are one row, and so many of them
/// offend it.
const POKES_MS: f64 = 2200.0;
const OFFENDED_AT: u32 = 3;
/// How long it looks at where a finger or the pointer was.
const FINGER_MS: f64 = 700.0;
const POINTER_MS: f64 = 1500.0;

const BLINK_TO: f64 = 0.06;
const BLINK_TWICE_ONE_IN: usize = 5;
/// So many times longer it waits for its next glance while it rests.
const REST_GLANCES: f64 = 4.0;
const REST_PONDERS: f64 = 2.0;
const TURN_EASE_MS: f64 = 350.0;
const COLOR_MS: f64 = 150.0;

const DRIFT: [Shape; 3] = [Shape::Cookie9, Shape::Cookie12, Shape::Cookie7];
const POKED: [Shape; 3] = [Shape::Cookie6, Shape::Sunny, Shape::Pentagon];

/// What to fill for one picture of the face.
#[derive(Debug, Clone)]
pub struct Drawn {
    pub body: Path,
    /// Eyes and brows are one outline in one color.
    pub eyes: Path,
}

/// The direction to a point, 1 long at most: it gets there slowly, so that near
/// things still make a difference.
fn direction([x, y]: Point, ease: f64) -> Point {
    let far = (x * x + y * y + ease * ease).sqrt();
    [x / far, y / far]
}

/// From one outline to another, over a round one: two rhythms of lobes at once
/// would cancel each other out here and there, and look like a dent. `progress`
/// goes a little beyond 1, as a spring does.
fn morph(from: &[f64], to: &[f64], progress: f64) -> Vec<f64> {
    const ROUND: f64 = 0.46;
    let old = (1.0 - progress * 1.8).clamp(0.0, 1.0);
    let new = ((progress - 0.25) / 0.75).clamp(0.0, 1.4);
    from.iter()
        .zip(to)
        .map(|(from, to)| (ROUND + old * (from - ROUND) + new * (to - ROUND)).clamp(0.3, 0.6))
        .collect()
}

/// What it is told to look at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Look {
    /// A place, in the coordinates of its owner.
    At(f64, f64),
    /// From its own middle, in units of its width.
    Toward(f64, f64),
}

/// What it does by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idle {
    /// It blinks, looks around, turns slowly and changes its shape.
    Alive,
    /// The same behind the edge of a bar, where a new shape would hardly be seen.
    Seated,
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pastime {
    None,
    Glance,
    Ponder,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum PastimeStep {
    Wait,
    Hold,
    Ponder(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum BlinkStep {
    Open,
    Closing { again: bool },
    Opening { again: bool },
}

/// When something is due, in the seconds of the clock of this face.
type Due = Option<f64>;

fn is_due(due: &mut Due, now: f64) -> bool {
    due.take_if(|at| *at <= now + 0.0005).is_some()
}

/// A face that lives. The owner steps it with [`Face::advance`], tells it where
/// it is ([`Face::set_place`]) and paints what [`Face::draw`] gives.
#[derive(Debug, Clone)]
pub struct Face {
    now: f64,
    chance: Chance,
    reduced: bool,
    place: [f64; 3],

    mood: Mood,
    level: f64,
    idle: Idle,
    attention: Option<Look>,
    finger: Option<Point>,
    pressed: bool,
    press_point: Point,
    reaction: Option<(&'static [Beat], usize)>,
    glance: Point,
    resting: bool,
    pokes: u32,
    last_poke: f64,

    shape: Shape,
    from: Vec<f64>,
    to: Vec<f64>,
    turned: f64,
    speed: f64,

    pupils: Spring<2>,
    brows: Spring<2>,
    lean: Spring<2>,
    near: Spring,
    lifts: Spring<2>,
    frown: Spring,
    open: Spring,
    tilt: Spring,
    press: Spring,
    loud: Spring,
    way: Spring,
    blink: Tween,
    blinking: BlinkStep,
    colors: Option<[Tween<4>; 2]>,

    blink_due: Due,
    shape_due: Due,
    pastime_due: Due,
    pastime_step: PastimeStep,
    reaction_due: Due,
    rest_due: Due,
    forget_due: Due,
}

impl Face {
    /// A calm face that looks at you. The same `seed` blinks at the same times.
    pub fn new(seed: u32, idle: Idle, reduced: bool) -> Self {
        let look = data::face();
        let springs = &look.springs;
        let outline = &look.outlines[&Shape::Cookie9];
        let mut face = Self {
            now: 0.0,
            chance: Chance::new(seed),
            reduced,
            place: [0.0, 0.0, 1.0],
            mood: Mood::Calm,
            level: 0.0,
            idle,
            attention: None,
            finger: None,
            pressed: false,
            press_point: [0.0; 2],
            reaction: None,
            glance: [0.0; 2],
            resting: false,
            pokes: 0,
            last_poke: f64::NEG_INFINITY,
            shape: Shape::Cookie9,
            from: outline.clone(),
            to: outline.clone(),
            turned: 0.0,
            speed: 0.0,
            pupils: Spring::new([0.0; 2], springs.pupils, 0.002),
            brows: Spring::new([0.0; 2], springs.brows, 0.002),
            lean: Spring::new([0.0; 2], springs.lean, 0.004),
            near: Spring::new([0.0], springs.near, 0.002),
            lifts: Spring::new([0.0; 2], springs.mood, 0.1),
            frown: Spring::new([0.0], springs.mood, 0.05),
            open: Spring::new([1.0], springs.quick, 0.002),
            tilt: Spring::new([0.0], springs.lean, 0.02),
            press: Spring::new([0.0], springs.quick, 0.002),
            loud: Spring::new([0.0], springs.quick, 0.002),
            way: Spring::new([1.0], springs.mood, 0.002),
            blink: Tween::new([1.0], standard),
            blinking: BlinkStep::Open,
            colors: None,
            blink_due: None,
            shape_due: None,
            pastime_due: None,
            pastime_step: PastimeStep::Wait,
            reaction_due: None,
            rest_due: None,
            forget_due: None,
        };
        face.live();
        face
    }

    // ---- What its owner says -------------------------------------------------

    /// Its middle and its width, in the coordinates in which its owner says
    /// where things are.
    pub fn set_place(&mut self, x: f64, y: f64, size: f64) {
        self.place = [x, y, size];
    }

    pub fn mood(&self) -> Mood {
        self.mood
    }

    pub fn set_mood(&mut self, mood: Mood) {
        let pastime = self.pastime();
        let was = std::mem::replace(&mut self.mood, mood);
        if self.pastime() != pastime {
            self.live();
        } else if was != mood {
            self.wake();
        }
        self.aim();
    }

    /// How loud the voice is, from 0 to 1. Only some moods show it.
    pub fn set_level(&mut self, level: f64) {
        self.level = level.clamp(0.0, 1.0);
        self.aim();
    }

    pub fn set_idle(&mut self, idle: Idle) {
        if self.idle != idle {
            self.idle = idle;
            self.live();
            self.aim();
        }
    }

    /// `None` is "at you", from where it glances around.
    pub fn look_at(&mut self, at: Option<Look>) {
        self.attention = at;
        self.wake();
        self.aim();
    }

    /// Without motion everything is at its target at once, and it has no life
    /// of its own.
    pub fn set_reduced(&mut self, reduced: bool) {
        if self.reduced == reduced {
            return;
        }
        self.reduced = reduced;
        if reduced {
            self.each_spring(|spring| spring.settle());
            self.speed = 0.0;
        }
        self.live();
        self.aim();
    }

    /// The pointer is somewhere, or has gone. It looks there for a while after
    /// the last move, unless it holds still.
    pub fn pointer(&mut self, at: Option<Point>) {
        let at = at.filter(|_| self.pressed || self.idle != Idle::Nothing);
        if self.pressed {
            if let Some(at) = at {
                self.finger = Some(at);
                let point = self.in_units(at);
                if point[0].hypot(point[1]) < TOUCH {
                    self.press_point = point;
                } else {
                    self.pressed = false;
                }
            }
        } else {
            self.finger = at;
            self.forget_due = at.map(|_| self.now + POINTER_MS / 1000.0);
        }
        self.wake();
        self.aim();
    }

    /// A press on it pushes it in. Says whether it was on it.
    pub fn press(&mut self, at: Point) -> bool {
        let point = self.in_units(at);
        self.pressed = point[0].hypot(point[1]) < TOUCH;
        if self.pressed {
            self.finger = Some(at);
            self.forget_due = None;
            self.press_point = point;
            self.wake();
            self.aim();
        }
        self.pressed
    }

    /// One poke is a surprise, several in a row are an offence.
    pub fn release(&mut self) {
        if !self.pressed {
            return;
        }
        self.pressed = false;
        let soon = self.now - self.last_poke < POKES_MS / 1000.0;
        self.pokes = if soon { self.pokes + 1 } else { 1 };
        self.last_poke = self.now;
        if self.idle == Idle::Alive {
            self.change_shape(&POKED, data::face().springs.mood);
        }
        let reactions = &data::face().reactions;
        self.react(if self.pokes < OFFENDED_AT {
            &reactions.surprise
        } else {
            &reactions.offence
        });
        self.forget_due = Some(self.now + FINGER_MS / 1000.0);
    }

    pub fn nod(&mut self) {
        self.react(&data::face().reactions.nod);
    }

    // ---- Life ----------------------------------------------------------------

    fn lives(&self) -> bool {
        !self.reduced && self.idle != Idle::Nothing
    }

    /// Only a calm face looks around. All other moods have something to do.
    fn pastime(&self) -> Pastime {
        match self.mood {
            Mood::Calm if self.lives() => Pastime::Glance,
            Mood::Thinking if self.lives() => Pastime::Ponder,
            _ => Pastime::None,
        }
    }

    /// Starts what goes on without an end, after a change of what it may do.
    fn live(&mut self) {
        let life = &data::face().life;
        self.blink_due = None;
        if self.lives() {
            self.plan_blink();
        } else {
            self.blink.jump([1.0]);
            self.blinking = BlinkStep::Open;
        }
        let drifts = self.lives() && self.idle == Idle::Alive;
        self.shape_due = drifts.then(|| self.now + life.shape_ms / 1000.0);
        self.glance = [0.0; 2];
        self.pastime_due = None;
        match self.pastime() {
            Pastime::Glance => self.plan_glance(),
            Pastime::Ponder => {
                let first = self.chance.below(life.ponders.len());
                self.ponder(first);
            }
            Pastime::None => {}
        }
        self.wake();
        self.aim();
    }

    fn plan_blink(&mut self) {
        let every = data::face().life.blink_every_ms;
        self.blink_due = Some(self.now + self.chance.between(every) / 1000.0);
    }

    fn start_blink(&mut self, again: bool) {
        let ms = data::face().life.blink_close_ms;
        self.blink.go([BLINK_TO], ms, self.reduced);
        self.blinking = BlinkStep::Closing { again };
    }

    fn blink_on(&mut self) {
        if self.blink.moving() {
            return;
        }
        match self.blinking {
            BlinkStep::Open => {}
            BlinkStep::Closing { again } => {
                let ms = data::face().life.blink_open_ms;
                self.blink.go([1.0], ms, self.reduced);
                self.blinking = BlinkStep::Opening { again };
            }
            BlinkStep::Opening { again: true } => self.start_blink(false),
            BlinkStep::Opening { again: false } => {
                self.blinking = BlinkStep::Open;
                if self.blink_due.is_none() {
                    self.plan_blink();
                }
            }
        }
    }

    fn plan_glance(&mut self) {
        let rarely = if self.resting { REST_GLANCES } else { 1.0 };
        let wait = self.chance.between(data::face().life.glance_wait_ms) * rarely;
        self.pastime_due = Some(self.now + wait / 1000.0);
        self.pastime_step = PastimeStep::Wait;
    }

    fn ponder(&mut self, index: usize) {
        let life = &data::face().life;
        self.glance = life.ponders[index % life.ponders.len()];
        self.pastime_step = PastimeStep::Ponder(index + 1 + self.chance.below(2));
        let slower = if self.resting { REST_PONDERS } else { 1.0 };
        let wait = self.chance.between(life.ponder_ms) * slower;
        self.pastime_due = Some(self.now + wait / 1000.0);
    }

    fn pass_time(&mut self) {
        let life = &data::face().life;
        match self.pastime_step {
            PastimeStep::Wait => {
                self.glance = life.glances[self.chance.below(life.glances.len())];
                let hold = self.chance.between(life.glance_hold_ms);
                self.pastime_due = Some(self.now + hold / 1000.0);
                self.pastime_step = PastimeStep::Hold;
            }
            PastimeStep::Hold => {
                self.glance = [0.0; 2];
                self.plan_glance();
            }
            PastimeStep::Ponder(index) => self.ponder(index),
        }
        self.aim();
    }

    /// Something happened. After a while without that it rests: it still blinks
    /// and has a look now and then, but in between it is quite still.
    fn wake(&mut self) {
        self.resting = false;
        let after = data::face().life.rest_after_ms / 1000.0;
        self.rest_due = self.lives().then_some(self.now + after);
    }

    fn react(&mut self, beats: &'static [Beat]) {
        self.reaction = Some((beats, 0));
        self.beat_on();
    }

    /// Shows the beat it is at, or goes back to what it was up to.
    fn beat_on(&mut self) {
        self.reaction = self.reaction.filter(|(beats, at)| *at < beats.len());
        self.reaction_due = self
            .reaction
            .map(|(beats, at)| self.now + beats[at].ms / 1000.0);
        self.wake();
        self.aim();
    }

    /// Goes to the one of `shapes` that comes after its own.
    fn change_shape(&mut self, shapes: &[Shape], kind: Kind) {
        let at = shapes.iter().position(|shape| *shape == self.shape);
        self.shape = shapes[at.map_or(0, |at| at + 1) % shapes.len()];
        self.from = self.radii();
        self.to = data::face().outlines[&self.shape].clone();
        self.way.jump([0.0]);
        self.way.kind = kind;
        self.way.go([1.0], self.reduced);
    }

    fn radii(&self) -> Vec<f64> {
        morph(&self.from, &self.to, self.way.now())
    }

    // ---- Springs -------------------------------------------------------------

    /// The mood that shows.
    pub fn shown_mood(&self) -> Mood {
        match self.reaction {
            _ if self.pressed => Mood::Braced,
            Some((beats, at)) => beats[at].mood,
            None => self.mood,
        }
    }

    fn in_units(&self, [x, y]: Point) -> Point {
        let [own_x, own_y, size] = self.place;
        [(x - own_x) / size, (y - own_y) / size]
    }

    /// Where it looks, and from 0 to 1 how close that is.
    fn gaze(&self) -> (Point, f64) {
        if let Some(finger) = self.finger
            && (self.pressed || self.reaction.is_none())
        {
            let point = self.in_units(finger);
            let far = point[0].hypot(point[1]);
            return (point, (1.7 - 2.0 * far).clamp(0.0, 1.0));
        }
        if let Some((beats, at)) = self.reaction {
            return (beats[at].look, 0.0);
        }
        let point = match self.attention {
            Some(Look::At(x, y)) => self.in_units([x, y]),
            Some(Look::Toward(x, y)) => [x, y],
            None => self.glance,
        };
        (point, 0.0)
    }

    /// Sends every spring to where the state says it belongs.
    fn aim(&mut self) {
        let look = mood(self.shown_mood());
        let (point, near) = self.gaze();
        let reduced = self.reduced;
        self.lifts.go(look.lifts, reduced);
        self.frown.go([look.frown], reduced);
        self.open.go([look.open], reduced);
        self.tilt.go([look.tilt], reduced);
        self.press.go([f64::from(u8::from(self.pressed))], reduced);
        let level = if look.voice > 0.0 { self.level } else { 0.0 };
        self.loud.go([level], reduced);
        self.pupils.go(point, reduced);
        self.brows.go(point, reduced);
        self.lean.go(point, reduced);
        self.near.go([near], reduced);
    }

    fn each_spring(&mut self, mut each: impl FnMut(&mut dyn Moves)) {
        each(&mut self.pupils);
        each(&mut self.brows);
        each(&mut self.lean);
        each(&mut self.near);
        each(&mut self.lifts);
        each(&mut self.frown);
        each(&mut self.open);
        each(&mut self.tilt);
        each(&mut self.press);
        each(&mut self.loud);
        each(&mut self.way);
        each(&mut self.blink);
        if let Some([body, eyes]) = &mut self.colors {
            each(body);
            each(eyes);
        }
    }

    /// Whether a spring moves, apart from two that do not need every frame: the
    /// change of the shape that it does by itself is slow, and a voice moves it
    /// by a pixel or two.
    fn hurries(&self) -> bool {
        let drifts = self.way.kind == data::face().springs.drift;
        self.pupils.moving()
            || self.brows.moving()
            || self.lean.moving()
            || self.near.moving()
            || self.lifts.moving()
            || self.frown.moving()
            || self.open.moving()
            || self.tilt.moving()
            || self.press.moving()
            || (self.way.moving() && !drifts)
            || self.blink.moving()
            || self.blinking != BlinkStep::Open
            || self
                .colors
                .is_some_and(|[body, eyes]| body.moving() || eyes.moving())
    }

    fn turns(&self) -> bool {
        (self.lives() && !self.resting) || self.speed > 0.02
    }

    fn next_due(&self) -> Option<f64> {
        [
            self.blink_due,
            self.shape_due,
            self.pastime_due,
            self.reaction_due,
            self.rest_due,
            self.forget_due,
        ]
        .into_iter()
        .flatten()
        .reduce(f64::min)
        .map(|due| (due - self.now).max(0.0))
    }

    pub fn pace(&self) -> Pace {
        let wait = self.next_due().map_or(Pace::Never, Pace::After);
        if self.hurries() {
            Pace::EveryFrame
        } else if self.turns() || self.way.moving() || self.loud.moving() {
            Pace::OFTEN.or(wait)
        } else {
            wait
        }
    }

    /// The seconds in which nothing but its clock runs.
    pub(super) fn quiet_for(&self) -> Option<f64> {
        let moves = self.hurries() || self.way.moving() || self.loud.moving() || self.turns();
        (!moves).then(|| self.next_due().unwrap_or(f64::INFINITY))
    }

    /// Lets `seconds` pass.
    pub fn advance(&mut self, seconds: f64) {
        super::advance(self, seconds, Self::quiet_for, Self::step);
    }

    pub(super) fn step(&mut self, dt: f64) {
        self.now += dt;
        let now = self.now;
        if is_due(&mut self.rest_due, now) {
            self.resting = true;
        }
        if is_due(&mut self.forget_due, now) {
            self.finger = None;
            self.aim();
        }
        if is_due(&mut self.reaction_due, now) {
            if let Some((_, at)) = &mut self.reaction {
                *at += 1;
            }
            self.beat_on();
        }
        if is_due(&mut self.blink_due, now) {
            let again = self.chance.below(BLINK_TWICE_ONE_IN) == 0;
            self.start_blink(again);
        }
        if is_due(&mut self.shape_due, now) {
            let look = data::face();
            if !self.resting && self.reaction.is_none() && !self.pressed {
                self.change_shape(&DRIFT, look.springs.drift);
            }
            self.shape_due = Some(now + look.life.shape_ms / 1000.0);
        }
        if is_due(&mut self.pastime_due, now) {
            self.pass_time();
        }
        self.each_spring(|spring| spring.pass(dt));
        self.blink_on();
        if self.turns() {
            // It comes to a stop and gets going again so slowly that neither
            // catches the eye
            let wanted = f64::from(u8::from(self.lives() && !self.resting));
            let ms = (dt * 1000.0).min(50.0);
            self.speed += (wanted - self.speed) * (1.0 - (-ms / TURN_EASE_MS).exp());
            self.turned = (self.turned + self.speed * ms / data::face().life.turn_ms) % 1.0;
        }
    }

    // ---- Pictures ------------------------------------------------------------

    /// The colors of the body and of the eyes. They glide to new ones.
    pub fn set_colors(&mut self, body: Rgba, eyes: Rgba) {
        let new = [body.0, eyes.0];
        match &mut self.colors {
            None => self.colors = Some(new.map(|color| Tween::new(color, linear))),
            Some(colors) => {
                for (own, new) in colors.iter_mut().zip(new) {
                    if own.target() != new {
                        own.go(new, COLOR_MS, self.reduced);
                    }
                }
            }
        }
    }

    /// Body and eyes at this moment, or nothing before [`Face::set_colors`].
    pub fn colors(&self) -> Option<[Rgba; 2]> {
        self.colors
            .map(|colors| colors.map(|color| Rgba(color.all())))
    }

    /// How it looks now, where `m` puts a face that is 1 wide around 0, 0.
    pub fn draw(&self, m: Affine) -> Drawn {
        let scale = 1.0 + VOICE_GROWS * self.loud.now();
        let [x, y] = self.press_point;
        let pushed = [x, y - PRESS_BELOW];
        let by = -PRESS_AWAY * self.press.now() / pushed[0].hypot(pushed[1]).max(0.01);
        let [lean_x, lean_y] = direction(self.lean.all(), LEAN_EASE);
        let m = m.scale(scale, scale).shift(pushed[0] * by, pushed[1] * by);
        Drawn {
            body: self.body(
                m.shift(lean_x * LEAN_BODY, lean_y * LEAN_BODY),
                pushed[1].atan2(pushed[0]),
            ),
            // The face lies in front of the body, so it goes further
            eyes: self.eyes(
                m.shift(lean_x * LEAN_EYES, lean_y * LEAN_EYES)
                    .turn((self.tilt.now() + lean_x * LEAN_TURN).to_radians()),
            ),
        }
    }

    /// The outline of the body. `pushed` is the direction from where it is
    /// pressed.
    fn body(&self, m: Affine, pushed: f64) -> Path {
        let (press, spin) = (self.press.now(), self.turned * TAU);
        let m = m
            .turn(pushed)
            .scale(1.0 - PRESS_FLAT * press, 1.0 + PRESS_WIDE * press)
            .turn(spin - pushed);
        let [x, y] = self.press_point;
        let dent = DENT * press * (x.hypot(y) * 2.0).clamp(0.0, 1.0);
        let radii = self.radii();
        let count = radii.len();
        let points: Vec<Point> = radii
            .into_iter()
            .enumerate()
            .map(|(index, mut radius)| {
                let (sin, cos) = (index as f64 * TAU / count as f64).sin_cos();
                if dent != 0.0 {
                    let off = index as f64 * TAU / count as f64 - (pushed - spin);
                    let off = off.sin().atan2(off.cos()) / DENT_WIDTH;
                    radius -= dent * (-off * off).exp();
                }
                m.at([cos * radius, sin * radius])
            })
            .collect();
        let middle = |a: Point, b: Point| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let mut path = vec![Piece::Move(middle(points[count - 1], points[0]))];
        for (i, here) in points.iter().enumerate() {
            path.push(Piece::Quad(*here, middle(*here, points[(i + 1) % count])));
        }
        path.push(Piece::Close);
        Path(path)
    }

    /// The eyes and brows are the app's icon: they are moved, never bent.
    fn eyes(&self, m: Affine) -> Path {
        let glyph = &data::face().glyph;
        let unit = glyph.part / glyph.width;
        let m = m
            .scale(unit, unit)
            .shift(-glyph.middle[0], -glyph.middle[1]);
        let near = self.near.now().clamp(0.0, 1.0);
        let wide = (self.open.now() * self.blink.now()).clamp(0.05, 1.1);
        let [brow_x, brow_y] = direction(self.brows.all(), LOOK_EASE);
        let pupils = self.pupils.all();
        // What is left of a voice when the mood has changed already is that of
        // somebody who listened
        let voice = match mood(self.shown_mood()).voice {
            voice if voice > 0.0 => voice,
            _ => mood(Mood::Listening).voice,
        };
        let mut path = Path::default();
        for (eye, shape) in [&glyph.left_brow, &glyph.right_brow]
            .into_iter()
            .enumerate()
        {
            let [x, y] = glyph.eyes[eye];
            let outwards = if eye == 0 { -1.0 } else { 1.0 };
            let raised = (brow_x * outwards).max(0.0);
            let turned =
                raised * BROW_RAISE_TURN - brow_y.max(0.0) * BROW_LOWER_TURN - self.frown.now();
            let lift = self.lifts.all()[eye] + voice * self.loud.now();
            let brow = m
                .shift(
                    brow_x * BROW_SIDEWAYS,
                    brow_y * BROW_DOWN - raised * BROW_RAISE - lift,
                )
                .shift(x, glyph.brow_height)
                .turn((outwards * turned).to_radians())
                .shift(-x, -glyph.brow_height);
            path.add(shape, brow);
            // From the middle of the face for what is far away, so that the eyes
            // are parallel; from the eye itself for a finger right in front of it
            let from = |own: f64, middle: f64| (own - middle) * unit * near;
            let [pupil_x, pupil_y] = direction(
                [
                    pupils[0] - from(x, glyph.middle[0]),
                    pupils[1] - from(y, glyph.middle[1]),
                ],
                lerp(LOOK_EASE, LOOK_EASE_NEAR, near),
            );
            let ring = m.shift(x, y);
            let half = glyph.ring_width / 2.0;
            path.circle(ring, glyph.ring_radius + half, false);
            path.circle(ring, glyph.ring_radius - half, true);
            let pupil = ring
                .shift(pupil_x * glyph.pupil_reach, pupil_y * glyph.pupil_reach)
                .scale(1.0, wide);
            path.circle(pupil, glyph.pupil_radius, false);
        }
        path
    }
}

fn mood(mood: Mood) -> &'static MoodLook {
    &data::face().moods[&mood]
}

/// Springs and tweens of any size.
trait Moves {
    fn pass(&mut self, dt: f64);
    /// Is at its target at once.
    fn settle(&mut self);
}

impl<const N: usize> Moves for Spring<N> {
    fn pass(&mut self, dt: f64) {
        self.step(dt);
    }

    fn settle(&mut self) {
        self.jump(self.target());
    }
}

impl<const N: usize> Moves for Tween<N> {
    fn pass(&mut self, dt: f64) {
        self.step(dt);
    }

    fn settle(&mut self) {
        self.jump(self.target());
    }
}
