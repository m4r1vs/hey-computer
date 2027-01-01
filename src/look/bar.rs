//! The bar of a composer as a vessel: the wave fills its lower quarter, hits
//! its walls and comes back, and the walls give way a little. Behind its upper
//! edge sits the face. While Computer works it is under the surface.
//!
//! The face is always somewhere: on its seat behind the edge, on its way in or
//! out, or under the surface ([`Phase`]). It finishes the jump it is in before
//! it turns round, so nothing ever snaps.
//!
//! The bar knows nothing about the window it is in. All places are pixels from
//! the upper left corner of the bar, and the colors come from outside
//! ([`Tones`]). [`Bar::picture`] is everything to paint, from back to front.

use std::f64::consts::TAU;

use super::data::{self, Mood};
use super::face::{Cue, Drawn, Face, Idle, Look, Pastime};
use super::motion::{Spring, Tween, bell, lerp, smooth, standard};
use super::path::{Affine, Path, Point};
use super::surface::{Clock, Moment, Surface};
use super::{Pace, Rgba};

/// What the conversation of this bar is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Rest,
    Typing,
    Listening,
    Thinking,
    Question,
    Answer,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Seat,
    Dive,
    Under,
    Rise,
}

/// The place of the bar and of what is in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub width: f64,
    pub height: f64,
    /// Of its corners. Never more than half the height.
    pub radius: f64,
    /// The width of the face, and the place of its middle from the left.
    pub face: f64,
    pub seat: f64,
    /// From the right edge to the middle of the button with the microphone,
    /// where the voice comes from.
    pub button: f64,
}

/// The colors of one bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tones {
    pub bar: Rgba,
    /// The wave at rest and at work.
    pub rest: Rgba,
    pub work: Rgba,
    pub body: Rgba,
    pub eyes: Rgba,
}

impl Tones {
    /// On `surface-container-highest`, as the composer of a conversation.
    /// `role` gives the color of a Material role by its name.
    pub fn neutral(role: impl Fn(&str) -> Rgba) -> Self {
        Self {
            bar: role("surface-container-highest"),
            rest: role("surface-container-high"),
            work: role("primary-container"),
            body: role("primary-container"),
            eyes: role("on-primary-container"),
        }
    }

    /// On `primary-container`, as a field that stands on the desktop.
    pub fn colored(role: impl Fn(&str) -> Rgba) -> Self {
        let look = &data::turn().tones.colored;
        let (bar, primary) = (role("primary-container"), role("primary"));
        Self {
            bar,
            rest: bar.mix(primary, look.rest),
            work: bar.mix(primary, look.work),
            body: bar,
            eyes: role("on-primary-container"),
        }
    }
}

/// The outline of the bar: a rounded rectangle whose ends have given way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Walls {
    pub width: f64,
    pub height: f64,
    pub radius: f64,
    /// How far each end reaches out.
    pub left: f64,
    pub right: f64,
}

impl Walls {
    /// How far the corner takes the outline in from the top and the bottom at
    /// `x`, or nothing where the bar has ended.
    fn inset(&self, x: f64) -> Option<f64> {
        let corner = |past: f64, give: f64| {
            let part = past / (self.radius + give);
            (part <= 1.0 + 1e-9).then(|| self.radius * (1.0 - (1.0 - part * part).max(0.0).sqrt()))
        };
        if x < self.radius {
            corner(self.radius - x, self.left)
        } else if x > self.width - self.radius {
            corner(x - self.width + self.radius, self.right)
        } else {
            Some(0.0)
        }
    }

    /// Places along the bar that are close enough to each other for a smooth
    /// outline, and closer where its corners are.
    fn places(&self) -> Vec<f64> {
        const GAP: f64 = 3.0;
        const CORNER: usize = 14;
        let corner = |i: usize| (i as f64 / CORNER as f64 * TAU / 4.0).cos();
        let (left, right) = (self.radius, self.width - self.radius);
        let mut places = Vec::with_capacity((self.width / GAP) as usize + 2 * CORNER + 2);
        places.extend((0..CORNER).map(|i| left - corner(i) * (self.radius + self.left)));
        let count = ((right - left) / GAP).ceil().max(1.0) as usize;
        places.extend((0..=count).map(|i| lerp(left, right, i as f64 / count as f64)));
        places.extend(
            (0..CORNER)
                .rev()
                .map(|i| right + corner(i) * (self.radius + self.right)),
        );
        places
    }
}

/// The face in a picture of a bar.
#[derive(Debug, Clone)]
pub struct FacePicture {
    /// Nothing of it is seen below this.
    pub until: f64,
    pub drawn: Drawn,
    pub body: Rgba,
    pub eyes: Rgba,
}

/// Everything to paint, in this order.
#[derive(Debug, Clone)]
pub struct Picture {
    pub walls: Walls,
    pub bar: Rgba,
    pub drops: Path,
    pub drop: Rgba,
    pub face: Option<FacePicture>,
    /// The wave. It hides what is under its surface, so it comes last.
    pub matter: Vec<(Path, Rgba)>,
}

/// Where the face is while something else carries it: an overlay that takes it
/// out of a drop, for example. Nothing is cut off then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Carried {
    pub x: f64,
    pub y: f64,
    pub size: f64,
    /// Degrees.
    pub angle: f64,
    pub scale: [f64; 2],
}

#[derive(Debug, Clone, Copy)]
struct Drop {
    at: Point,
    speed: Point,
    radius: f64,
}

/// A jump on the way that something thrown takes.
#[derive(Debug, Clone, Copy)]
struct Flight {
    from: f64,
    speed: f64,
    time: f64,
    /// All of it has been above the edge.
    clear: bool,
    out: bool,
}

/// Where the middle of the face is, and how it is turned and pressed.
#[derive(Debug, Clone, Copy)]
struct Place {
    x: f64,
    y: f64,
    angle: f64,
    scale: [f64; 2],
    until: Until,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Until {
    /// The edge that it looks over.
    Edge,
    /// The surface that it dives through.
    Surface,
    Nothing,
}

/// The bar. See the head of this file.
#[derive(Debug, Clone)]
pub struct Bar {
    shape: Shape,
    tones: Option<Tones>,
    state: State,
    reduced: bool,
    looks: [Option<Look>; 3],

    clock: Clock,
    surface: Surface,
    give: Spring<2>,
    pushed: [f64; 2],
    shoved: bool,
    caught: Spring,
    flood: Tween,
    tint: Tween,
    drops: Vec<Drop>,
    salt: u32,
    loudness: f64,
    heard: f64,
    told: (f64, f64),

    /// Under the edge lies the upper edge of the bar, or of a sheet above it:
    /// where it is now, and where it will be. Up is less.
    line: [f64; 2],
    phase: Phase,
    began: f64,
    flight: Option<Flight>,
    wet: bool,
    cheers: bool,
    hop: Spring,
    squash: Spring,
    place: Place,
    carried: Option<Carried>,
    left_wave: bool,
    later: Option<(f64, Later)>,
    still_due: Option<f64>,

    pub face: Face,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Later {
    LookUp,
    CalmDown,
    Brace,
}

impl Bar {
    pub fn new(shape: Shape, seed: u32, reduced: bool) -> Self {
        let turn = data::turn();
        let (walls, catch) = (&turn.vessel.walls, &turn.splash.catch);
        let hop = data::face().seat.hop.kind;
        let mut bar = Self {
            shape,
            tones: None,
            state: State::Rest,
            reduced,
            looks: [None; 3],
            clock: Clock::new(reduced),
            surface: Surface::new(),
            give: Spring::new([0.0; 2], walls.kind, 0.02),
            pushed: [0.0; 2],
            shoved: false,
            caught: Spring::new([0.0], catch.kind, 0.02),
            flood: Tween::new([0.0], standard),
            tint: Tween::new([0.0], standard),
            drops: Vec::new(),
            salt: seed * 7919 + 13,
            loudness: 0.0,
            heard: 0.0,
            told: (0.0, 0.0),
            line: [0.0; 2],
            phase: Phase::Seat,
            began: 0.0,
            flight: None,
            wet: false,
            cheers: false,
            hop: Spring::new([0.0], hop, 0.02),
            squash: Spring::new([0.0], hop, 0.001),
            place: Place {
                x: shape.seat,
                y: 0.0,
                angle: 0.0,
                scale: [1.0; 2],
                until: Until::Edge,
            },
            carried: None,
            left_wave: false,
            later: None,
            still_due: None,
            face: Face::new(seed, Idle::SEATED, reduced),
        };
        bar.express();
        bar.stir();
        bar.settle();
        bar
    }

    // ---- What its owner says -------------------------------------------------

    pub fn state(&self) -> State {
        self.state
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn set_shape(&mut self, shape: Shape) {
        if self.shape != shape {
            self.shape = shape;
            self.settle();
        }
    }

    pub fn shape(&self) -> Shape {
        self.shape
    }

    pub fn set_tones(&mut self, tones: Tones) {
        self.tones = Some(tones);
        self.face.set_colors(tones.body, tones.eyes);
    }

    pub fn set_reduced(&mut self, reduced: bool) {
        if self.reduced == reduced {
            return;
        }
        self.reduced = reduced;
        self.clock.reduced = reduced;
        self.face.set_reduced(reduced);
        if reduced {
            self.surface.calm();
            self.drops.clear();
            self.give.jump([0.0; 2]);
            self.pushed = [0.0; 2];
            self.caught.jump([0.0]);
            self.tint.jump(self.tint.target());
            self.flood.jump(self.flood.target());
        }
        self.express();
        self.settle();
    }

    pub fn set_state(&mut self, state: State) {
        if self.state == state {
            return;
        }
        let turn = data::turn();
        let from = std::mem::replace(&mut self.state, state);
        self.later = None;
        let (flooded, ms) = match state {
            State::Listening => (1.0, turn.voice.flood_ms),
            _ => (0.0, turn.voice.ebb_ms),
        };
        self.flood.go([flooded], ms, self.reduced);
        self.surface.damping = match state {
            State::Stopped => turn.vessel.columns.stopped,
            _ => turn.vessel.columns.damping,
        };
        let (worked, ms) = match state {
            State::Thinking => (1.0, turn.tones.work_ms),
            _ => (0.0, turn.tones.rest_ms),
        };
        self.tint.go([worked], ms, self.reduced);
        if state != State::Listening {
            self.loudness = 0.0;
        }
        self.stir();
        if !self.dives() {
            self.cheers = state == State::Answer && from == State::Thinking;
        }
        if self.phase == Phase::Seat {
            self.express();
        }
        self.settle();
    }

    /// A step of the work: the crest jumps and throws a swell to both sides.
    pub fn step(&mut self) {
        let swell = &data::turn().swell;
        self.clock.step();
        if !self.reduced {
            self.surface
                .lift(self.clock.moment().crest, swell.width, swell.height);
        }
        if self.phase == Phase::Seat {
            self.hop_up();
        }
        self.stir();
    }

    /// A small hop on its seat.
    pub fn hop_up(&mut self) {
        self.hop.kick([-data::face().seat.hop.push], self.reduced);
    }

    /// The voice, from 0 to 1, as often as there is a level.
    pub fn hear(&mut self, level: f64) {
        self.loudness = level.clamp(0.0, 1.0);
        // Its own springs make fifteen times a second smooth
        let (at, told) = self.told;
        let now = self.clock.now();
        if self.state == State::Listening && now - at > 0.066 && (self.loudness - told).abs() > 0.02
        {
            self.told = (now, self.loudness);
            self.face.set_level(self.loudness);
        }
        self.stir();
    }

    /// What the face looks at in the states typing, question and answer: the
    /// caret, the question, the answer.
    pub fn set_look(&mut self, state: State, look: Option<Look>) {
        let Some(at) = look_index(state) else { return };
        if std::mem::replace(&mut self.looks[at], look) != look
            && self.state == state
            && self.phase == Phase::Seat
            && (state != State::Answer || self.later.is_some())
        {
            self.face.look_at(look);
            self.stir();
        }
    }

    /// Something happens in this bar, so that it does not come to rest.
    pub fn stir(&mut self) {
        if self.state == State::Thinking {
            self.clock.run();
        } else {
            self.clock.drift();
        }
        let after = data::turn().ribbon.flow.still_after_ms / 1000.0;
        let rests = !matches!(self.state, State::Thinking | State::Listening);
        self.still_due = (rests && !self.reduced).then(|| self.clock.now() + after);
    }

    /// The edge that the face looks over is so many pixels above the bar, and
    /// will be at `goal`: the upper edge of a sheet, for example.
    pub fn set_line(&mut self, above: f64, goal: f64) {
        self.line = [-above, -goal];
        self.settle();
    }

    /// Somebody else moves the face from now on, or `None` gives it back to its
    /// seat. Call [`Bar::land`] with it when it comes with some speed.
    pub fn carry(&mut self, carried: Option<Carried>) {
        self.carried = carried;
        self.settle();
    }

    /// The face comes down on its seat from so far above it (less than 0), with
    /// a speed in pixels per second.
    pub fn land(&mut self, above: f64, speed: f64) {
        let look = &data::face().seat.land;
        let bounce = (speed * look.bounce).clamp(-look.most, look.most);
        self.hop.set_off([above], [bounce], self.reduced);
        self.squash.kick([-look.squash], self.reduced);
        self.enter(Phase::Seat);
    }

    /// Whether the face has left the wave and all of it is above the edge: the
    /// moment to let a sheet rise under it. Says so once.
    pub fn take_out(&mut self) -> bool {
        std::mem::take(&mut self.left_wave)
    }

    /// How far each wall has given way now. What stands at a wall goes along.
    pub fn given(&self) -> [f64; 2] {
        self.give.all()
    }

    // ---- The face ------------------------------------------------------------

    /// Whether it should be under the surface.
    fn dives(&self) -> bool {
        self.state == State::Thinking && !self.reduced
    }

    fn express(&mut self) {
        let look = look_index(self.state).and_then(|at| self.looks[at]);
        let seat = &data::face().seat;
        let now = self.clock.now();
        let face = &mut self.face;
        if self.state != State::Listening {
            face.set_level(0.0);
        }
        match self.state {
            State::Rest => {
                face.set_mood(Mood::Calm, Pastime::Auto);
                face.look_at(None);
            }
            State::Typing => {
                face.set_mood(Mood::Reading, Pastime::None);
                face.look_at(look);
            }
            State::Listening => {
                face.set_mood(Mood::Listening, Pastime::None);
                face.look_at(None);
            }
            // Only without motion it is seen while it works
            State::Thinking => {
                if self.reduced {
                    face.set_mood(Mood::Thinking, Pastime::Ponder);
                    face.look_at(None);
                }
            }
            State::Question => {
                face.set_mood(Mood::Asking, Pastime::None);
                face.look_at(look);
            }
            State::Answer => {
                face.set_mood(Mood::Calm, Pastime::Auto);
                face.look_at(look);
                self.later = Some((now + seat.answer_ms / 1000.0, Later::LookUp));
            }
            State::Stopped => {
                face.set_mood(Mood::Puzzled, Pastime::None);
                face.look_at(None);
                self.later = Some((now + seat.puzzled_ms / 1000.0, Later::CalmDown));
            }
        }
    }

    fn enter(&mut self, phase: Phase) {
        let look = data::face();
        self.phase = phase;
        self.began = self.clock.now();
        self.flight = None;
        self.wet = false;
        self.face.set_idle(if phase == Phase::Under {
            Idle::NONE
        } else {
            Idle::SEATED
        });
        let toward = |[x, y]: Point| Some(Look::Toward(x, y));
        match phase {
            Phase::Seat => {
                self.express();
                if self.cheers {
                    self.face.cue(Cue::Nod);
                    self.cheers = false;
                }
            }
            Phase::Dive => {
                self.face.set_level(0.0);
                self.face.set_mood(look.dive.mood, Pastime::None);
                self.face.look_at(toward(look.dive.look));
                self.caught
                    .go([data::turn().splash.catch.height], self.reduced);
                let at = self.began + look.dive.mood_after_ms / 1000.0;
                self.later = Some((at, Later::Brace));
            }
            Phase::Under => self.caught.go([0.0], self.reduced),
            Phase::Rise => {
                self.face.set_mood(look.rise.mood, Pastime::None);
                self.face.look_at(toward(look.rise.look));
            }
        }
    }

    fn seat_y(&self) -> f64 {
        self.line[0] - data::face().seat.above * self.shape.face
    }

    /// Where it goes into the wave and comes out of it.
    fn entry(&self) -> f64 {
        self.shape.seat + data::face().dive.entry * self.shape.face
    }

    fn deep(&self) -> f64 {
        self.surface_at(self.entry()) + data::face().dive.deep * self.shape.face
    }

    /// Puts the face where it belongs at this moment.
    fn settle(&mut self) {
        let look = data::face();
        let size = self.shape.face;
        let t = self.clock.now() - self.began;
        let squash = self.squash.now();
        let seat = Place {
            x: self.shape.seat,
            y: self.seat_y() + self.hop.now(),
            angle: 0.0,
            scale: [1.0 - look.seat.land.widen * squash, 1.0 + squash],
            until: Until::Edge,
        };
        let gone = Place {
            x: self.entry(),
            y: self.deep() + size,
            until: Until::Nothing,
            ..seat
        };
        if self.reduced && self.phase != Phase::Seat {
            self.hop.jump([0.0]);
            self.enter(Phase::Seat);
        }
        self.place = match self.phase {
            Phase::Seat => {
                if self.dives() && self.carried.is_none() {
                    self.enter(Phase::Dive);
                }
                seat
            }
            Phase::Dive => self.dive(t, seat),
            Phase::Under => {
                if !self.dives() {
                    self.enter(Phase::Rise);
                }
                gone
            }
            Phase::Rise => {
                let wait = look.rise.wait_ms / 1000.0;
                if t < wait {
                    // First the surface swells where it will come out
                    if !self.wet {
                        self.wet = true;
                        self.splash(self.entry(), &data::turn().splash.swell);
                    }
                    gone
                } else {
                    self.rise(t - wait, seat)
                }
            }
        };
        let (x, y, size) = match self.carried {
            Some(carried) => (carried.x, carried.y, carried.size),
            None => (self.place.x, self.place.y, size),
        };
        self.face.set_place(x, y, size);
    }

    /// It crouches, jumps, turns over and goes in head first.
    fn dive(&mut self, t: f64, seat: Place) -> Place {
        let look = &data::face().dive;
        let size = self.shape.face;
        let crouch = look.crouch.ms / 1000.0;
        if t < crouch {
            let part = (t / crouch * TAU / 4.0).sin();
            return Place {
                y: seat.y + look.crouch.down * part,
                scale: [1.0 + look.crouch.wide * part, 1.0 - look.crouch.flat * part],
                ..seat
            };
        }
        let mut flight = self.flight.unwrap_or_else(|| {
            let from = self.seat_y() + look.crouch.down;
            let speed = -(2.0 * look.gravity * look.clear).sqrt();
            let fall = self.deep() - from;
            Flight {
                from,
                speed,
                time: (-speed + (speed * speed + 2.0 * look.gravity * fall).max(0.0).sqrt())
                    / look.gravity,
                clear: false,
                out: false,
            }
        });
        let s = (t - crouch).min(flight.time);
        let part = s / flight.time;
        let y = flight.from + flight.speed * s + look.gravity * s * s / 2.0;
        let x = lerp(self.shape.seat, self.entry(), part);
        // It comes up from behind the edge and goes down in front of it: the
        // change is made while all of it is above
        flight.clear |= y + size * look.above < self.line[0];
        self.flight = Some(flight);
        if !self.wet && y + size * look.wet >= self.surface_at(x) {
            self.wet = true;
            self.caught = {
                let mut caught = self.caught;
                caught.kind = data::turn().vessel.walls.kind;
                caught.go([0.0], self.reduced);
                caught
            };
            self.splash(x, &data::turn().splash.dive);
        }
        if s >= flight.time {
            self.enter(Phase::Under);
        }
        Place {
            x,
            y,
            angle: look.turn * smooth(look.turn_from, 1.0, part),
            scale: look.stretch.at(flight.speed + look.gravity * s),
            until: if flight.clear {
                Until::Surface
            } else {
                Until::Edge
            },
        }
    }

    /// It shoots out of the wave and lands on its seat.
    fn rise(&mut self, t: f64, seat: Place) -> Place {
        let (dive, look) = (&data::face().dive, &data::face().rise);
        let size = self.shape.face;
        let to = self.line[1] - data::face().seat.above * size;
        let mut flight = self.flight.unwrap_or_else(|| {
            let from = self.deep();
            let top = to.min(from) - dive.clear;
            let speed = -(2.0 * dive.gravity * (from - top)).sqrt();
            let left = (speed * speed - 2.0 * dive.gravity * (from - to)).max(0.0);
            Flight {
                from,
                speed,
                time: (-speed + left.sqrt()) / dive.gravity,
                clear: false,
                out: false,
            }
        });
        let s = t.min(flight.time);
        let part = s / flight.time;
        let y = flight.from + flight.speed * s + dive.gravity * s * s / 2.0;
        let x = lerp(self.entry(), self.shape.seat, part);
        if !flight.out && y - size * look.out < self.surface_at(x) {
            flight.out = true;
            self.splash(x, &data::turn().splash.out);
        }
        if !flight.clear && y + size * look.above < self.line[0] {
            flight.clear = true;
            self.left_wave = true;
        }
        self.flight = Some(flight);
        let speed = flight.speed + dive.gravity * s;
        let place = Place {
            x,
            y,
            // A whole turn on the way when there is something to cheer about
            angle: if self.cheers {
                -look.cheer * smooth(look.cheer_from, look.cheer_to, part)
            } else {
                -look.lean * (TAU / 2.0 * part).sin()
            },
            scale: look.stretch.at(speed),
            until: if flight.clear {
                Until::Edge
            } else {
                Until::Surface
            },
        };
        if s >= flight.time {
            self.land(y - self.seat_y(), speed);
            return Place {
                angle: 0.0,
                scale: seat.scale,
                ..place
            };
        }
        place
    }

    // ---- The wave ------------------------------------------------------------

    /// A place of the bar on the columns and the ribbon.
    fn in_box(&self, x: f64) -> f64 {
        x * data::turn().ribbon.room[0] / self.shape.width
    }

    fn button(&self) -> f64 {
        self.shape.width - self.shape.button
    }

    /// How high the bar is for the wave: a field with many lines is not filled
    /// any higher.
    fn filled(&self) -> f64 {
        self.shape.height.min(data::turn().vessel.tallest)
    }

    /// The ribbon at this moment, whose lift is measured in pixels of the bar.
    /// While it listens the crest sits at the microphone.
    fn moment(&self) -> Moment {
        let turn = data::turn();
        let mut moment = self.clock.moment();
        let wet = self.flood.now();
        if wet > 0.001 {
            moment.crest = lerp(moment.crest, self.in_box(self.button()), wet);
            let [least, more] = turn.voice.energy;
            moment.energy = moment.energy.max(wet * (least + more * self.heard));
        }
        moment.lift *= turn.ribbon.room[1] / self.filled();
        moment
    }

    fn surface_of(&self, moment: &Moment, x: f64) -> f64 {
        let turn = data::turn();
        let vessel = &turn.vessel;
        let filled = self.filled();
        let (unit, at) = (filled / turn.ribbon.room[1], self.in_box(x));
        let up = self.surface.at(at);
        let caught = self.caught.now();
        let caught = if caught.abs() > 0.05 {
            caught * bell(x - self.entry(), turn.splash.catch.width)
        } else {
            0.0
        };
        let half = moment.half(at) * unit + vessel.fat * up + caught;
        let middle = self.shape.height - filled * (1.0 - vessel.level) + moment.middle(at) * unit
            - vessel.rise * up
            - turn.splash.catch.sink * caught;
        middle - half.max(0.0)
    }

    /// Where the surface of the wave is at a place of the bar.
    pub fn surface_at(&self, x: f64) -> f64 {
        self.surface_of(&self.moment(), x.clamp(0.0, self.shape.width))
    }

    fn splash(&mut self, x: f64, look: &data::Splash) {
        if self.reduced {
            return;
        }
        let at = self.in_box(x);
        // The surface before it, from where the drops come
        let top = self.surface_at(x);
        for [beside, width, height] in &look.lifts {
            self.surface.lift(at + beside, *width, *height);
        }
        let [width, speed] = look.push;
        if width > 0.0 {
            self.surface.push(at, width, speed);
        }
        let drops = &data::turn().splash.drop;
        let between = |[low, high]: [f64; 2], part: f64| lerp(low, high, part);
        for i in 0..look.drops {
            let side = if i % 2 == 1 { 1.0 } else { -1.0 };
            let wide = between(drops.wide, self.chance());
            let from = between(drops.from, self.chance());
            let aside = side * between(drops.aside, wide) * look.power;
            let up = -between(drops.up, self.chance()) * look.power;
            let radius = between(drops.radius, self.chance());
            self.drops.push(Drop {
                at: [x + side * from, top - 2.0],
                speed: [aside, up],
                radius,
            });
        }
    }

    /// The same drops on every run with the same seed.
    fn chance(&mut self) -> f64 {
        self.salt = (self.salt * 9301 + 49297) % 233_280;
        f64::from(self.salt) / 233_280.0
    }

    /// Moves the drops, and says where one falls back in, with its radius.
    fn fall(&mut self, dt: f64) -> Vec<[f64; 2]> {
        let gravity = data::turn().splash.drop.gravity;
        let mut drops = std::mem::take(&mut self.drops);
        let mut hits = Vec::new();
        drops.retain_mut(|drop| {
            drop.speed[1] += gravity * dt;
            drop.at[0] += drop.speed[0] * dt;
            drop.at[1] += drop.speed[1] * dt;
            let [x, y] = drop.at;
            if drop.speed[1] > 0.0 && y > self.surface_at(x) {
                hits.push([x, drop.radius]);
                return false;
            }
            true
        });
        self.drops = drops;
        hits
    }

    /// A wall gives way under the wave that stands at it.
    fn push_walls(&mut self) {
        let look = &data::turn().vessel.walls;
        let soft = if self.state == State::Listening {
            look.listening
        } else {
            1.0
        };
        let want = self
            .surface
            .ends()
            .map(|high| (soft * look.most * (look.give * high / look.most).tanh()).max(look.least));
        let apart = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs().max((a[1] - b[1]).abs());
        // A spring that is told its goal again stays awake
        if apart(want, self.pushed) > 0.02 || (!self.surface.awake && self.pushed != want) {
            self.pushed = want;
            self.give.go(want, self.reduced);
        }
        self.shoved = apart(want, self.give.all()) > 0.4;
    }

    // ---- Time ----------------------------------------------------------------

    fn hurries(&self) -> bool {
        !self.drops.is_empty()
            || self.shoved
            || self.caught.moving()
            || self.flood.moving()
            || matches!(self.phase, Phase::Dive | Phase::Rise)
            || (self.phase == Phase::Under && !self.dives())
            || self.hop.moving()
            || self.squash.moving()
    }

    fn lively(&self) -> bool {
        self.clock.lively()
            || self.surface.awake
            || self.give.moving()
            || self.tint.moving()
            || self.state == State::Listening
    }

    fn next_due(&self) -> Option<f64> {
        let due = [self.later.map(|(at, _)| at), self.still_due];
        let due = due.into_iter().flatten().reduce(f64::min)?;
        Some((due - self.clock.now()).max(0.0))
    }

    pub fn pace(&self) -> Pace {
        let wait = self.next_due().map_or(Pace::Never, Pace::After);
        let own = if self.reduced {
            wait
        } else if self.hurries() {
            Pace::EveryFrame
        } else if self.lively() {
            Pace::OFTEN
        } else if !self.clock.still() {
            Pace::SLOWLY.or(wait)
        } else {
            wait
        };
        if self.phase == Phase::Under && self.carried.is_none() {
            // Nobody sees what it does there
            own
        } else {
            own.or(self.face.pace())
        }
    }

    fn quiet_for(&self) -> Option<f64> {
        if !self.reduced && (self.hurries() || self.lively()) {
            return None;
        }
        let face = self.face.quiet_for()?;
        Some(self.next_due().map_or(face, |own| own.min(face)))
    }

    /// Lets `seconds` pass.
    pub fn advance(&mut self, seconds: f64) {
        super::advance(self, seconds, Self::quiet_for, Self::pass);
    }

    fn pass(&mut self, dt: f64) {
        let hits = self.fall(dt);
        self.clock.pass(dt);
        let now = self.clock.now() + 0.0005;
        if self.still_due.is_some_and(|at| at <= now) {
            self.still_due = None;
            self.clock.rest();
        }
        if let Some((_, what)) = self.later.take_if(|(at, _)| *at <= now) {
            match what {
                Later::LookUp => self.face.look_at(None),
                Later::CalmDown => self.face.set_mood(Mood::Calm, Pastime::Auto),
                Later::Brace => {
                    let mood = data::face().dive.mood_after;
                    self.face.set_mood(mood, Pastime::None);
                }
            }
        }
        for spring in [&mut self.hop, &mut self.squash, &mut self.caught] {
            spring.step(dt);
        }
        self.give.step(dt);
        self.flood.step(dt);
        self.tint.step(dt);
        self.face.step(dt);
        if !self.reduced {
            self.surface.step(dt);
            let voice = &data::turn().voice;
            self.heard += (self.loudness - self.heard) * (dt * voice.follow).min(1.0);
            if self.state == State::Listening {
                // Each sound lifts the matter at the microphone, and the columns
                // carry it along the bar
                let ripple = (TAU * self.clock.now() * 1000.0 / voice.ripple_ms).sin();
                let high = voice.steady + (1.0 - voice.steady) * ripple;
                let at = self.in_box(self.button());
                self.surface.drive(at, voice.loud * self.heard * high);
            }
            let [ring, high] = data::turn().splash.drop.ring;
            for [x, radius] in hits {
                self.surface.lift(self.in_box(x), ring, -high * radius);
            }
            self.push_walls();
        }
        self.settle();
    }

    // ---- Pictures ------------------------------------------------------------

    /// The middle of the face, and where its own x and y axes point to.
    #[cfg(test)]
    pub(super) fn face_place(&self) -> [f64; 6] {
        let (sin, cos) = self.place.angle.to_radians().sin_cos();
        let [wide, high] = self.place.scale;
        [
            self.place.x,
            self.place.y,
            cos * wide,
            sin * wide,
            -sin * high,
            cos * high,
        ]
    }

    /// Everything to paint now, or nothing before [`Bar::set_tones`].
    pub fn picture(&self) -> Option<Picture> {
        let tones = self.tones?;
        let Shape {
            width,
            height,
            radius,
            ..
        } = self.shape;
        let [left, right] = self.give.all();
        let walls = Walls {
            width,
            height,
            radius: radius.min(height / 2.0).min(width / 2.0),
            left,
            right,
        };
        let moment = self.moment();
        let wet = self.flood.now();
        let worked = match self.state {
            State::Thinking => self.clock.moment().energy.max(self.tint.now()),
            _ => self.tint.now(),
        };
        let now = tones.rest.mix(tones.work, worked);
        let mut matter = vec![(self.fill(&walls, &moment, None), now)];
        if wet > 0.001 {
            // The color of the voice runs out of the button
            let x = self.button();
            let far = x.max(width - x).hypot(height) * wet;
            matter.push((self.fill(&walls, &moment, Some((x, far))), tones.work));
        }
        let mut drops = Path::default();
        for drop in &self.drops {
            let m = Affine::IDENTITY.shift(drop.at[0], drop.at[1]);
            drops.circle(m, drop.radius, false);
        }
        Some(Picture {
            walls,
            bar: tones.bar,
            drops,
            drop: now.mix(tones.work, wet),
            face: self.face_picture(),
            matter,
        })
    }

    fn face_picture(&self) -> Option<FacePicture> {
        let (carried, until) = match self.carried {
            Some(carried) => (carried, f64::INFINITY),
            None => {
                let Place {
                    x,
                    y,
                    angle,
                    scale,
                    until,
                } = self.place;
                let until = match until {
                    Until::Edge => self.line[0],
                    Until::Surface => self.shape.height,
                    Until::Nothing => return None,
                };
                let size = self.shape.face;
                let place = Carried {
                    x,
                    y,
                    size,
                    angle,
                    scale,
                };
                (place, until)
            }
        };
        let [body, eyes] = self.face.colors()?;
        let [wide, high] = carried.scale;
        let m = Affine::IDENTITY
            .shift(carried.x, carried.y)
            .turn(carried.angle.to_radians())
            .scale(carried.size * wide, carried.size * high);
        Some(FacePicture {
            until,
            drawn: self.face.draw(m),
            body,
            eyes,
        })
    }

    /// The matter inside of the walls, and inside of a circle around the middle
    /// of the button: its place and its radius.
    fn fill(&self, walls: &Walls, moment: &Moment, circle: Option<(f64, f64)>) -> Path {
        let (mut top, mut floor) = (Vec::new(), Vec::new());
        let mut places = walls.places();
        if let Some((middle, radius)) = circle {
            // Or its edge would be as rough as the places are far apart
            const PARTS: u32 = 16;
            let high = radius.min(walls.height / 2.0);
            for part in 0..=PARTS {
                let y = high * f64::from(part) / f64::from(PARTS);
                let wide = (radius * radius - y * y).max(0.0).sqrt();
                places.extend([middle - wide, middle + wide]);
            }
            places.retain(|x| (-walls.left..=walls.width + walls.right).contains(x));
            places.sort_by(f64::total_cmp);
        }
        for x in places {
            let Some(inset) = walls.inset(x) else {
                continue;
            };
            let (mut high, mut low) = (inset, walls.height - inset);
            if let Some((middle, radius)) = circle {
                let reach = radius * radius - (x - middle) * (x - middle);
                if reach <= 0.0 {
                    continue;
                }
                high = high.max(walls.height / 2.0 - reach.sqrt());
                low = low.min(walls.height / 2.0 + reach.sqrt());
            }
            if high >= low {
                continue;
            }
            let surface = self.surface_of(moment, x.clamp(0.0, walls.width));
            top.push([x, surface.clamp(high, low)]);
            floor.push([x, low]);
        }
        floor.reverse();
        top.extend(floor);
        Path::polygon(top)
    }
}

fn look_index(state: State) -> Option<usize> {
    match state {
        State::Typing => Some(0),
        State::Question => Some(1),
        State::Answer => Some(2),
        State::Rest | State::Listening | State::Thinking | State::Stopped => None,
    }
}

impl data::Stretch {
    fn at(&self, speed: f64) -> [f64; 2] {
        let part = smooth(self.speed[0], self.speed[1], speed.abs());
        [1.0 - self.thin * part, 1.0 + self.long * part]
    }
}
