//! The living face: a soft shape in one tone with the eyes and brows of the
//! app's icon in another.
//!
//! [`Pose::draw`] says where everything is for one pose. [`Face`] gets from
//! pose to pose: it has a mood, looks somewhere, reacts, and has a little life
//! of its own, all on springs. What it looks at comes in this order: a pointer
//! on it, its own reaction, a pointer anywhere, what it was told to look at, and
//! only then its pastime.

use std::f64::consts::TAU;

use super::data::{self, Beat, Glyph, Mood, MoodLook, STEPS, Shape};
use super::motion::{Chance, Spring, Tween, lerp, linear, standard};
use super::path::{Affine, Path, Piece, Point};
use super::{Pace, Rgba};

/// Everything that decides how one picture of the face looks. Lengths and
/// places are in units of its width, from its middle.
#[derive(Debug, Clone, Copy)]
pub struct Pose<'a> {
    /// Without one there are only the eyes.
    pub body: Option<&'a [f64; STEPS]>,
    pub body_scale: f64,
    pub pupils: Point,
    pub brows: Point,
    pub lean: Point,
    /// From 0 to 1: the eyes turn inwards for something close.
    pub near: f64,
    pub look: MoodLook,
    pub blink: f64,
    /// At 0 there is no face, only the body.
    pub lid: f64,
    pub level: f64,
    pub pop: f64,
    pub press: f64,
    pub press_point: Point,
    /// Turns of the body.
    pub spin: f64,
}

/// What to fill for one picture of the face.
#[derive(Debug, Clone, Default)]
pub struct Drawn {
    pub body: Path,
    /// Eyes and brows are one outline in one color.
    pub eyes: Path,
    /// Only closing eyes are less than fully there.
    pub eyes_shown: f64,
}

/// Where the parts of one eye are, in the units of the glyph.
struct Eye {
    brow: Affine,
    ring: Affine,
    pupil: Affine,
}

/// The direction to a point, 1 long at most: it gets there slowly, so that near
/// things still make a difference.
fn direction([x, y]: Point, ease: f64) -> Point {
    let far = (x * x + y * y + ease * ease).sqrt();
    [x / far, y / far]
}

impl Default for Pose<'_> {
    fn default() -> Self {
        Self {
            body: Some(&data::face().outlines[&Shape::Cookie9]),
            body_scale: 1.0,
            pupils: [0.0; 2],
            brows: [0.0; 2],
            lean: [0.0; 2],
            near: 0.0,
            look: MoodLook::default(),
            blink: 1.0,
            lid: 1.0,
            level: 0.0,
            pop: 0.0,
            press: 0.0,
            press_point: [0.0; 2],
            spin: 0.0,
        }
    }
}

impl Pose<'_> {
    fn scale(&self) -> f64 {
        let look = &data::face().pose;
        1.0 + look.pop.grow * self.pop + look.voice.grow * self.level
    }

    /// Slightly below its middle, so that a finger right on it pushes it down.
    fn pushed(&self) -> Point {
        let [x, y] = self.press_point;
        [x, y - data::face().pose.press.below]
    }

    fn away(&self) -> Point {
        let [x, y] = self.pushed();
        let by = -data::face().pose.press.away * self.press / x.hypot(y).max(0.01);
        [x * by, y * by]
    }

    /// The outline of the body where `m` puts a face that is 1 wide around 0, 0.
    fn body_outline(&self, radii: &[f64; STEPS], m: Affine) -> Path {
        let look = &data::face().pose;
        let [lean_x, lean_y] = direction(self.lean, look.lean.ease);
        let [away_x, away_y] = self.away();
        let [push_x, push_y] = self.pushed();
        let pushed = push_y.atan2(push_x);
        let spin = self.spin * TAU;
        let (press, scale) = (self.press, self.scale());
        let m = m
            .shift(
                (lean_x * look.lean.body + away_x) * scale,
                (lean_y * look.lean.body + away_y) * scale,
            )
            .scale(scale * self.body_scale, scale * self.body_scale)
            .turn(pushed)
            .scale(1.0 - look.press.flat * press, 1.0 + look.press.wide * press)
            .turn(spin - pushed);
        let [x, y] = self.press_point;
        let dent = look.press.dent * press * (x.hypot(y) * 2.0).clamp(0.0, 1.0);
        let dent_at = pushed - spin;
        let point = |index: usize| {
            let angle = index as f64 * TAU / STEPS as f64;
            let mut radius = radii[index];
            if dent != 0.0 {
                let off = angle - dent_at;
                let off = off.sin().atan2(off.cos()).abs() / look.press.dent_width;
                radius -= dent * (-off * off).exp();
            }
            m.at([angle.cos() * radius, angle.sin() * radius])
        };
        let middle = |a: Point, b: Point| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let points: Vec<Point> = (0..STEPS).map(point).collect();
        let mut path = Vec::with_capacity(STEPS + 2);
        path.push(Piece::Move(middle(points[STEPS - 1], points[0])));
        for (i, here) in points.iter().enumerate() {
            path.push(Piece::Quad(*here, middle(*here, points[(i + 1) % STEPS])));
        }
        path.push(Piece::Close);
        Path(path)
    }

    /// The face lies in front of the body, so it goes further. It is the app's
    /// icon: it is moved, never bent.
    fn eyes(&self, m: Affine) -> [Eye; 2] {
        let face = data::face();
        let (glyph, look) = (&face.glyph, &face.pose);
        let unit = look.eyes_width / glyph.width;
        let [lean_x, lean_y] = direction(self.lean, look.lean.ease);
        let [away_x, away_y] = self.away();
        let scale = self.scale();
        let m = m
            .scale(scale, scale)
            .shift(
                lean_x * look.lean.face + away_x,
                lean_y * look.lean.face + away_y - self.pop * look.pop.up,
            )
            .turn((self.look.tilt + lean_x * look.lean.turn).to_radians())
            .scale(unit, unit)
            .shift(-glyph.middle[0], -glyph.middle[1]);
        let near = self.near.clamp(0.0, 1.0);
        let wide = (self.look.open * self.blink).clamp(0.05, 1.1);
        let [brow_x, brow_y] = direction(self.brows, look.look.ease);
        let closed = (1.0 - self.lid).clamp(0.0, 1.0);
        [0, 1].map(|eye| {
            let [x, y] = glyph.eyes[eye];
            let outwards = if eye == 0 { -1.0 } else { 1.0 };
            // From the middle of the face for what is far away, so that the eyes
            // are parallel; from the eye itself for a finger right in front of it
            let from = |own: f64, middle: f64| (own - middle) * unit * near;
            let [pupil_x, pupil_y] = direction(
                [
                    self.pupils[0] - from(x, glyph.middle[0]),
                    self.pupils[1] - from(y, glyph.middle[1]),
                ],
                lerp(look.look.ease, look.look.near_ease, near),
            );
            let lift = self.look.lifts[eye] + self.look.voice * self.level;
            // The brow on the side it looks to goes higher
            let raised = (brow_x * outwards).max(0.0);
            let lowered = brow_y.max(0.0);
            let brows = &look.brows;
            let turned = raised * brows.raise_turn - lowered * brows.lower_turn - self.look.frown;
            let brow = m
                .shift(
                    brow_x * brows.sideways,
                    // It lies on the closed eye and is pushed up by it
                    brow_y * brows.down - raised * brows.raise - lift
                        + closed * (y - glyph.brow_height),
                )
                .shift(x, glyph.brow_height)
                .turn((outwards * turned).to_radians())
                .shift(-x, -glyph.brow_height);
            let ring = m.shift(x, y).scale(1.0, self.lid.clamp(0.02, 1.15));
            let pupil = ring
                .shift(pupil_x * glyph.pupil_reach, pupil_y * glyph.pupil_reach)
                .scale(1.0, wide);
            Eye { brow, ring, pupil }
        })
    }

    /// The face where `m` puts one that is 1 wide around 0, 0.
    pub fn draw(&self, m: Affine) -> Drawn {
        let glyph: &Glyph = &data::face().glyph;
        let mut eyes = Path(Vec::with_capacity(64));
        if self.lid > 0.0 {
            for (eye, brow) in self
                .eyes(m)
                .into_iter()
                .zip([&glyph.left_brow, &glyph.right_brow])
            {
                eyes.add(brow, eye.brow);
                let (radius, half) = (glyph.ring_radius, glyph.ring_width / 2.0);
                eyes.circle(eye.ring, radius + half, false);
                eyes.circle(eye.ring, radius - half, true);
                eyes.circle(eye.pupil, glyph.pupil_radius, false);
            }
        }
        Drawn {
            body: match self.body {
                Some(radii) if self.body_scale >= 0.02 => self.body_outline(radii, m),
                _ => Path::default(),
            },
            eyes,
            eyes_shown: (self.lid * 6.0).clamp(0.0, 1.0),
        }
    }

    /// Places that `assets/face-check.json` has as well: eight points of the
    /// body, and for each eye two of the brow, and the middle and both radii of
    /// the ring and of the pupil.
    #[cfg(test)]
    pub(super) fn marks(&self, m: Affine) -> (Vec<Point>, [[f64; 12]; 2]) {
        let glyph = &data::face().glyph;
        let body = match self.draw(m).body.0.get(1..=STEPS) {
            Some(pieces) => pieces
                .iter()
                .step_by(STEPS / 8)
                .map(|piece| match piece {
                    Piece::Quad(point, _) => *point,
                    _ => unreachable!("a body is made of curves"),
                })
                .collect(),
            None => Vec::new(),
        };
        let round = |m: Affine, radius: f64| {
            let [a, b, c, d, x, y] = m.0;
            [x, y, a.hypot(b) * radius, c.hypot(d) * radius]
        };
        let mut at = 0;
        let eyes = self.eyes(m).map(|eye| {
            let x = glyph.eyes[at][0];
            at += 1;
            let from = eye.brow.at([x, glyph.brow_height]);
            let to = eye.brow.at([x + 300.0, glyph.brow_height]);
            let ring = round(eye.ring, glyph.ring_radius);
            let pupil = round(eye.pupil, glyph.pupil_radius);
            [
                from[0], from[1], to[0], to[1], ring[0], ring[1], ring[2], ring[3], pupil[0],
                pupil[1], pupil[2], pupil[3],
            ]
        });
        (body, eyes)
    }
}

/// From one outline to another, over a round one. `progress` goes a little
/// beyond 1, as a spring does.
pub fn morph(from: &[f64; STEPS], to: &[f64; STEPS], progress: f64) -> [f64; STEPS] {
    let look = &data::face().morph;
    let old = (1.0 - progress * look.old_gone).clamp(0.0, 1.0);
    let new = ((progress - look.new_from) / (1.0 - look.new_from)).clamp(0.0, look.new_most);
    let [low, high] = look.radii;
    std::array::from_fn(|i| {
        (look.middle + old * (from[i] - look.middle) + new * (to[i] - look.middle)).clamp(low, high)
    })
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
pub struct Idle {
    pub blink: bool,
    /// Its pastime.
    pub glance: bool,
    /// The body slowly changes its shape.
    pub drift: bool,
    /// The body slowly turns.
    pub turn: bool,
}

impl Idle {
    pub const ALL: Self = Self {
        blink: true,
        glance: true,
        drift: true,
        turn: true,
    };
    pub const NONE: Self = Self {
        blink: false,
        glance: false,
        drift: false,
        turn: false,
    };
    /// Behind the edge of a bar, where a new shape would hardly be seen.
    pub const SEATED: Self = Self {
        drift: false,
        ..Self::ALL
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pastime {
    /// What the mood says: [`Mood::Thinking`] ponders, all others glance.
    Auto,
    None,
    Glance,
    Read,
    Ponder,
}

/// Something that happens to it, once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    Blink,
    Greet,
    Cheer,
    Nod,
    /// Pushed from below, where the bar is. Unlike a poke it is no offence.
    Nudge,
    Surprise,
    Rattle,
    Offence,
    /// The next lively shape, along with a beat of something else.
    Beat,
    Pop,
    /// Something happened around it, which it does not show.
    Wake,
    CloseEyes,
    OpenEyes,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Lids {
    Opening,
    Closing,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum BlinkStep {
    Open,
    Closing { again: bool },
    Opening { again: bool },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum PastimeStep {
    Wait,
    Hold,
    Word(usize),
    Ponder(usize),
}

/// When something is due, in the seconds of the clock of this face.
type Due = Option<f64>;

fn is_due(due: &mut Due, now: f64) -> bool {
    match *due {
        Some(at) if at <= now + 0.0005 => {
            *due = None;
            true
        }
        _ => false,
    }
}

/// A face that lives. The owner steps it with [`Face::advance`], tells it where
/// it is ([`Face::set_place`]) and draws its [`Face::pose`].
#[derive(Debug, Clone)]
pub struct Face {
    now: f64,
    chance: Chance,
    reduced: bool,
    place: [f64; 3],

    mood: Mood,
    level: f64,
    idle: Idle,
    pastime: Pastime,
    attention: Option<Look>,
    finger: Option<Point>,
    pressed: bool,
    bumped: bool,
    press_point: Point,
    reaction: Option<(&'static [Beat], usize)>,
    glance: Point,
    resting: bool,
    pokes: u32,
    last_poke: f64,

    shape: Shape,
    /// It goes through shapes by itself.
    lives: bool,
    from: [f64; STEPS],
    to: [f64; STEPS],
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
    pop: Spring,
    way: Spring,
    grown: Spring,
    eyes: Spring,
    lid: Tween,
    lids: Lids,
    blink: Tween,
    blinking: BlinkStep,
    colors: Option<[Tween<4>; 2]>,

    blink_due: Due,
    drift_due: Due,
    pastime_due: Due,
    pastime_step: PastimeStep,
    reaction_due: Due,
    rest_due: Due,
    forget_due: Due,
    bump_due: Due,
}

impl Face {
    /// A calm face that looks at you. The same `seed` blinks at the same times.
    pub fn new(seed: u32, idle: Idle, reduced: bool) -> Self {
        let look = data::face();
        let springs = &look.springs;
        let outline = look.outlines[&Shape::Cookie9];
        let mut face = Self {
            now: 0.0,
            chance: Chance::new(seed),
            reduced,
            place: [0.0, 0.0, 1.0],
            mood: Mood::Calm,
            level: 0.0,
            idle,
            pastime: Pastime::Auto,
            attention: None,
            finger: None,
            pressed: false,
            bumped: false,
            press_point: [0.0; 2],
            reaction: None,
            glance: [0.0; 2],
            resting: false,
            pokes: 0,
            last_poke: f64::NEG_INFINITY,
            shape: Shape::Cookie9,
            lives: idle.drift,
            from: outline,
            to: outline,
            turned: 0.0,
            speed: 0.0,
            pupils: Spring::new([0.0; 2], springs.pupils, 0.002),
            brows: Spring::new([0.0; 2], springs.brows, 0.002),
            lean: Spring::new([0.0; 2], springs.lean, 0.004),
            near: Spring::new([0.0], springs.near, 0.002),
            lifts: Spring::new([0.0; 2], springs.lifts, 0.1),
            frown: Spring::new([0.0], springs.frown, 0.05),
            open: Spring::new([1.0], springs.open, 0.002),
            tilt: Spring::new([0.0], springs.tilt, 0.02),
            press: Spring::new([0.0], springs.press, 0.002),
            loud: Spring::new([0.0], springs.loudness, 0.002),
            pop: Spring::new([0.0], springs.pop, 0.002),
            way: Spring::new([1.0], springs.shape_urgent, 0.002),
            grown: Spring::new([1.0], springs.body, 0.002),
            eyes: Spring::new([1.0], springs.eyes_opening, 0.002),
            lid: Tween::new([1.0], standard),
            lids: Lids::Opening,
            blink: Tween::new([1.0], standard),
            blinking: BlinkStep::Open,
            colors: None,
            blink_due: None,
            drift_due: None,
            pastime_due: None,
            pastime_step: PastimeStep::Wait,
            reaction_due: None,
            rest_due: None,
            forget_due: None,
            bump_due: None,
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

    pub fn set_mood(&mut self, mood: Mood, pastime: Pastime) {
        let passes = self.passes();
        let was = std::mem::replace(&mut self.mood, mood);
        self.pastime = pastime;
        if self.passes() != passes {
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

    /// Without a body it is its eyes alone. It grows and shrinks around them.
    pub fn set_body(&mut self, there: bool) {
        self.grown.go([f64::from(u8::from(there))], self.reduced);
    }

    /// The same, at once: for a face that nobody has seen yet.
    pub fn jump_body(&mut self, there: bool) {
        self.grown.jump([f64::from(u8::from(there))]);
    }

    pub fn set_shape(&mut self, shape: Shape) {
        self.show(shape, true);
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
    /// the last move.
    pub fn pointer(&mut self, at: Option<Point>) {
        if self.pressed {
            if let Some(at) = at {
                self.finger = Some(at);
                let point = self.in_units(at);
                if point[0].hypot(point[1]) < data::face().pose.press.radius {
                    self.press_point = point;
                } else {
                    self.pressed = false;
                }
            }
        } else if let Some(at) = at {
            self.finger = Some(at);
            self.forget_due = Some(self.now + data::face().life.poke.pointer_ms / 1000.0);
        } else {
            self.finger = None;
            self.forget_due = None;
        }
        self.wake();
        self.aim();
    }

    /// A press on it pushes it in. Says whether it was on it.
    pub fn press(&mut self, at: Point) -> bool {
        let point = self.in_units(at);
        self.pressed = point[0].hypot(point[1]) < data::face().pose.press.radius;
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
        let poke = &data::face().life.poke;
        self.pressed = false;
        let soon = self.now - self.last_poke < poke.forget_ms / 1000.0;
        self.pokes = if soon { self.pokes + 1 } else { 1 };
        self.last_poke = self.now;
        self.change_shape(&data::face().shapes.poked);
        let reactions = &data::face().reactions;
        self.react(if self.pokes < poke.offended_at {
            &reactions.surprise
        } else {
            &reactions.offence
        });
        self.forget_due = Some(self.now + poke.finger_ms / 1000.0);
    }

    pub fn cue(&mut self, cue: Cue) {
        let look = data::face();
        let (reactions, shapes) = (&look.reactions, &look.shapes);
        match cue {
            Cue::Blink => self.start_blink(false),
            Cue::Greet => self.react(&reactions.greeting),
            Cue::Cheer => {
                self.pop.kick([look.pose.pop.push], self.reduced);
                self.change_shape(&shapes.happy);
                self.react(&reactions.cheer);
            }
            Cue::Nod => self.react(&reactions.nod),
            Cue::Nudge => {
                self.press_point = [0.0, look.pose.press.radius];
                self.change_shape(&shapes.poked);
                self.bumped = true;
                self.bump_due = Some(self.now + look.life.poke.bump_ms / 1000.0);
                self.react(&reactions.nudged);
            }
            Cue::Surprise => self.react(&reactions.surprise),
            Cue::Rattle => self.react(&reactions.rattled),
            Cue::Offence => self.react(&reactions.offence),
            Cue::Beat => {
                self.change_shape(&shapes.lively);
                self.wake();
            }
            Cue::Pop => {
                self.pop.kick([look.pose.pop.push], self.reduced);
                self.wake();
            }
            Cue::Wake => self.wake(),
            Cue::CloseEyes => {
                self.lid.jump([self.lid_now()]);
                self.lids = Lids::Closing;
                self.lid.go([0.0], look.life.eyes_close_ms, self.reduced);
            }
            Cue::OpenEyes => {
                self.eyes.jump([self.lid_now()]);
                self.lids = Lids::Opening;
                self.eyes.go([1.0], self.reduced);
            }
        }
    }

    // ---- Life ----------------------------------------------------------------

    fn idle(&self) -> Idle {
        if self.reduced { Idle::NONE } else { self.idle }
    }

    fn passes(&self) -> Pastime {
        match self.pastime {
            _ if !self.idle().glance => Pastime::None,
            Pastime::Auto if self.mood == Mood::Thinking => Pastime::Ponder,
            Pastime::Auto => Pastime::Glance,
            other => other,
        }
    }

    /// Starts what goes on without an end, after a change of what it may do.
    fn live(&mut self) {
        let life = &data::face().life;
        let idle = self.idle();
        self.blink_due = None;
        if idle.blink {
            self.plan_blink();
        } else {
            self.blink.jump([1.0]);
            self.blinking = BlinkStep::Open;
        }
        self.drift_due = idle.drift.then(|| self.now + life.drift.every_ms / 1000.0);
        self.glance = [0.0; 2];
        self.pastime_due = None;
        match self.passes() {
            Pastime::Glance => self.plan_glance(),
            Pastime::Read => self.read_on(0),
            Pastime::Ponder => {
                let first = self.chance.below(life.ponder.at.len());
                self.ponder(first);
            }
            Pastime::None | Pastime::Auto => {}
        }
        self.wake();
        self.aim();
    }

    fn plan_blink(&mut self) {
        let every = data::face().life.blink.every_ms;
        self.blink_due = Some(self.now + self.chance.between(every) / 1000.0);
    }

    fn start_blink(&mut self, again: bool) {
        let look = &data::face().life.blink;
        self.blink.go([look.to], look.close_ms, self.reduced);
        self.blinking = BlinkStep::Closing { again };
    }

    fn blink_on(&mut self) {
        if self.blink.moving() {
            return;
        }
        let look = &data::face().life.blink;
        match self.blinking {
            BlinkStep::Open => {}
            BlinkStep::Closing { again } => {
                self.blink.go([1.0], look.open_ms, self.reduced);
                self.blinking = BlinkStep::Opening { again };
            }
            BlinkStep::Opening { again: true } => self.start_blink(false),
            BlinkStep::Opening { again: false } => {
                self.blinking = BlinkStep::Open;
                if self.idle().blink && self.blink_due.is_none() {
                    self.plan_blink();
                }
            }
        }
    }

    fn plan_glance(&mut self) {
        let life = &data::face().life;
        let rarely = if self.resting { life.rest.rarely } else { 1.0 };
        let wait = self.chance.between(life.glance.wait_ms) * rarely;
        self.pastime_due = Some(self.now + wait / 1000.0);
        self.pastime_step = PastimeStep::Wait;
    }

    fn read_on(&mut self, word: usize) {
        let read = &data::face().life.read;
        let width = read.words.len();
        let wait = if word < width * read.lines.len() {
            self.glance = [read.words[word % width], read.lines[word / width]];
            self.pastime_step = PastimeStep::Word(word + 1);
            read.word_ms
        } else {
            self.glance = [0.0; 2];
            self.pastime_step = PastimeStep::Word(0);
            if self.resting {
                read.resting_ms
            } else {
                read.pause_ms
            }
        };
        self.pastime_due = Some(self.now + wait / 1000.0);
    }

    fn ponder(&mut self, index: usize) {
        let ponder = &data::face().life.ponder;
        self.glance = ponder.at[index % ponder.at.len()];
        self.pastime_step = PastimeStep::Ponder(index + 1 + self.chance.below(2));
        let slower = if self.resting { 2.0 } else { 1.0 };
        let wait = self.chance.between(ponder.wait_ms) * slower;
        self.pastime_due = Some(self.now + wait / 1000.0);
    }

    fn pass_time(&mut self) {
        let life = &data::face().life;
        match self.pastime_step {
            PastimeStep::Wait => {
                self.glance = life.glance.at[self.chance.below(life.glance.at.len())];
                let hold = self.chance.between(life.glance.hold_ms);
                self.pastime_due = Some(self.now + hold / 1000.0);
                self.pastime_step = PastimeStep::Hold;
            }
            PastimeStep::Hold => {
                self.glance = [0.0; 2];
                self.plan_glance();
            }
            PastimeStep::Word(word) => self.read_on(word),
            PastimeStep::Ponder(index) => self.ponder(index),
        }
        self.aim();
    }

    /// Something happened. After a while without that it rests: it still blinks
    /// and has a look now and then, but in between it is quite still.
    fn wake(&mut self) {
        self.resting = false;
        let rests = !self.reduced && self.idle != Idle::NONE;
        self.rest_due = rests.then(|| self.now + data::face().life.rest.after_ms / 1000.0);
    }

    fn react(&mut self, beats: &'static [Beat]) {
        self.reaction = Some((beats, 0));
        self.beat_on();
    }

    /// Shows the beat it is at, or goes back to what it was up to.
    fn beat_on(&mut self) {
        match self.reaction {
            Some((beats, at)) if at < beats.len() => {
                self.reaction_due = Some(self.now + beats[at].ms / 1000.0);
            }
            _ => {
                self.reaction = None;
                self.reaction_due = None;
            }
        }
        self.wake();
        self.aim();
    }

    // ---- Shapes --------------------------------------------------------------

    fn radii(&self) -> [f64; STEPS] {
        morph(&self.from, &self.to, self.way.now())
    }

    fn show(&mut self, shape: Shape, urgent: bool) {
        if shape == self.shape {
            return;
        }
        let springs = &data::face().springs;
        self.from = self.radii();
        self.to = data::face().outlines[&shape];
        self.shape = shape;
        self.way.jump([0.0]);
        self.way.kind = if urgent {
            springs.shape_urgent
        } else {
            springs.shape_drift
        };
        self.way.go([1.0], self.reduced);
    }

    fn change_shape(&mut self, shapes: &[Shape]) {
        if self.lives {
            self.show(next(shapes, self.shape), true);
        }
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

    /// Where it looks, and how close that is.
    fn gaze(&self) -> (Point, f64) {
        if let Some(finger) = self.finger
            && (self.pressed || self.reaction.is_none())
        {
            let point = self.in_units(finger);
            let [near, less] = data::face().pose.look.near;
            let far = point[0].hypot(point[1]);
            return (point, (near - less * far).clamp(0.0, 1.0));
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
        let look = data::face().moods[&self.shown_mood()];
        let (point, near) = self.gaze();
        let reduced = self.reduced;
        self.lifts.go(look.lifts, reduced);
        self.frown.go([look.frown], reduced);
        self.open.go([look.open], reduced);
        self.tilt.go([look.tilt], reduced);
        let pressed = self.pressed || self.bumped;
        self.press.go([f64::from(u8::from(pressed))], reduced);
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
        each(&mut self.pop);
        each(&mut self.way);
        each(&mut self.grown);
        each(&mut self.eyes);
        each(&mut self.lid);
        each(&mut self.blink);
        if let Some([body, ink]) = &mut self.colors {
            each(body);
            each(ink);
        }
    }

    /// Whether a spring moves, apart from two that do not need every frame: the
    /// change of the shape that it does by itself is slow, and a voice moves it
    /// by a pixel or two.
    fn hurries(&self) -> bool {
        let drifts = self.way.kind == data::face().springs.shape_drift;
        self.pupils.moving()
            || self.brows.moving()
            || self.lean.moving()
            || self.near.moving()
            || self.lifts.moving()
            || self.frown.moving()
            || self.open.moving()
            || self.tilt.moving()
            || self.press.moving()
            || self.pop.moving()
            || (self.way.moving() && !drifts)
            || self.grown.moving()
            || self.eyes.moving()
            || self.lid.moving()
            || self.blink.moving()
            || self.blinking != BlinkStep::Open
            || self
                .colors
                .is_some_and(|[body, ink]| body.moving() || ink.moving())
    }

    fn turns(&self) -> bool {
        (self.idle().turn && !self.resting) || self.speed > 0.02
    }

    fn next_due(&self) -> Option<f64> {
        [
            self.blink_due,
            self.drift_due,
            self.pastime_due,
            self.reaction_due,
            self.rest_due,
            self.forget_due,
            self.bump_due,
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
        if is_due(&mut self.bump_due, now) {
            self.bumped = false;
            self.aim();
        }
        if is_due(&mut self.reaction_due, now) {
            if let Some((_, at)) = &mut self.reaction {
                *at += 1;
            }
            self.beat_on();
        }
        if is_due(&mut self.blink_due, now) {
            let again = self.chance.below(data::face().life.blink.twice_one_in) == 0;
            self.start_blink(again);
        }
        if is_due(&mut self.drift_due, now) {
            if !self.resting && self.reaction.is_none() && !self.pressed && self.lives {
                self.show(next(&data::face().shapes.calm, self.shape), false);
            }
            self.drift_due = Some(now + data::face().life.drift.every_ms / 1000.0);
        }
        if is_due(&mut self.pastime_due, now) {
            self.pass_time();
        }
        self.each_spring(|spring| spring.pass(dt));
        self.blink_on();
        if self.turns() {
            // It comes to a stop and gets going again so slowly that neither
            // catches the eye
            let turn = &data::face().life.turn;
            let wanted = f64::from(u8::from(self.idle().turn && !self.resting));
            let ms = (dt * 1000.0).min(50.0);
            self.speed += (wanted - self.speed) * (1.0 - (-ms / turn.ease_ms).exp());
            self.turned = (self.turned + self.speed * ms / turn.ms) % 1.0;
        }
    }

    // ---- Pictures ------------------------------------------------------------

    fn lid_now(&self) -> f64 {
        match self.lids {
            Lids::Opening => self.eyes.now(),
            Lids::Closing => self.lid.now(),
        }
    }

    /// The colors of the body and of the eyes. They glide to new ones.
    pub fn set_colors(&mut self, body: Rgba, eyes: Rgba) {
        let (new, ms) = ([body.0, eyes.0], data::face().life.color_ms);
        match &mut self.colors {
            None => self.colors = Some(new.map(|color| Tween::new(color, linear))),
            Some(colors) => {
                for (own, new) in colors.iter_mut().zip(new) {
                    if own.target() != new {
                        own.go(new, ms, self.reduced);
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
        self.with_pose(|pose| pose.draw(m))
    }

    pub(super) fn with_pose<T>(&self, then: impl FnOnce(&Pose) -> T) -> T {
        let radii = self.radii();
        let moods = &data::face().moods;
        let (voice, loudest) = (
            moods[&self.shown_mood()].voice,
            moods[&Mood::Listening].voice,
        );
        then(&Pose {
            body: Some(&radii),
            body_scale: self.grown.now().max(0.0),
            pupils: self.pupils.all(),
            brows: self.brows.all(),
            lean: self.lean.all(),
            near: self.near.now(),
            look: MoodLook {
                lifts: self.lifts.all(),
                frown: self.frown.now(),
                open: self.open.now(),
                tilt: self.tilt.now(),
                // What is left of a voice when the mood has changed already
                voice: if voice > 0.0 { voice } else { loudest },
            },
            blink: self.blink.now(),
            lid: self.lid_now().clamp(0.0, 1.15),
            level: self.loud.now(),
            pop: self.pop.now(),
            press: self.press.now(),
            press_point: self.press_point,
            spin: self.turned,
        })
    }
}

fn next(shapes: &[Shape], now: Shape) -> Shape {
    let at = shapes.iter().position(|shape| *shape == now);
    shapes[at.map_or(0, |at| at + 1) % shapes.len()]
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
