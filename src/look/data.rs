//! What all apps share: `assets/face.json` and `assets/turn.json`, as types.
//! Numbers that only one drawing needs are constants where they are used.
//! Lengths of the face are parts of its width, units of the glyph where it says
//! so, and all others are pixels. Angles are degrees.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::Rgba;
use super::motion::Kind;
use super::path::{Path, Point};

static FACE: LazyLock<FaceLook> =
    LazyLock::new(|| read(include_str!("../../assets/face.json"), "face.json"));
static TURN: LazyLock<TurnLook> =
    LazyLock::new(|| read(include_str!("../../assets/turn.json"), "turn.json"));

fn read<T: DeserializeOwned>(text: &str, name: &str) -> T {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("assets/{name}: {error}"))
}

pub fn face() -> &'static FaceLook {
    &FACE
}

/// The wave, and the color of "Needs your input".
pub fn turn() -> &'static TurnLook {
    &TURN
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mood {
    Asleep,
    Calm,
    Reading,
    Listening,
    Asking,
    Braced,
    Surprised,
    Happy,
    Beaming,
    Offended,
    Sulking,
    Puzzled,
    Rueful,
    Thinking,
    Speaking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    Cookie6,
    Cookie7,
    Cookie9,
    Cookie12,
    Pentagon,
    Sunny,
}

#[derive(Debug, Deserialize)]
pub struct FaceLook {
    pub glyph: Glyph,
    pub moods: HashMap<Mood, MoodLook>,
    pub reactions: Reactions,
    pub springs: Springs,
    pub life: Life,
    pub jump: Jump,
    /// Distances from the middle, clockwise from the right.
    pub outlines: HashMap<Shape, Vec<f64>>,
}

/// The eyes and brows of the app's icon (`icons/menubar.svg`), in its units.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Glyph {
    pub middle: Point,
    pub width: f64,
    /// The part of the face that is as wide as `width`.
    pub part: f64,
    pub eyes: [Point; 2],
    pub ring_radius: f64,
    pub ring_width: f64,
    pub pupil_radius: f64,
    /// How far a pupil gets from the middle of its eye.
    pub pupil_reach: f64,
    pub brow_height: f64,
    pub left_brow: Path,
    pub right_brow: Path,
}

/// The brows go up by units of the glyph, `frown` turns their inner ends down
/// and `tilt` the whole face. `open` is the height of the pupils. With a `voice`
/// the brows go up by so much more at the loudest.
#[derive(Debug, Deserialize)]
pub struct MoodLook {
    pub lifts: [f64; 2],
    pub frown: f64,
    pub open: f64,
    pub tilt: f64,
    pub voice: f64,
}

/// For so long it looks like that, and then goes on to the next one.
#[derive(Debug, Deserialize)]
pub struct Beat {
    pub mood: Mood,
    pub ms: f64,
    pub look: Point,
}

#[derive(Debug, Deserialize)]
pub struct Reactions {
    pub nod: Vec<Beat>,
    pub surprise: Vec<Beat>,
    pub offence: Vec<Beat>,
}

#[derive(Debug, Deserialize)]
pub struct Springs {
    pub pupils: Kind,
    pub brows: Kind,
    /// The whole face, when it leans and tilts.
    pub lean: Kind,
    /// The brows of a mood, and a new shape.
    pub mood: Kind,
    /// Pupils that open, a press, a voice, a hop, a wall of the bar.
    pub quick: Kind,
    /// The eyes turn inwards.
    pub near: Kind,
    /// A new shape that nothing was the reason for.
    pub drift: Kind,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Life {
    pub blink_every_ms: [f64; 2],
    pub blink_close_ms: f64,
    pub blink_open_ms: f64,
    pub glance_wait_ms: [f64; 2],
    pub glance_hold_ms: [f64; 2],
    pub glances: Vec<Point>,
    pub ponder_ms: [f64; 2],
    pub ponders: Vec<Point>,
    /// So long after the last thing that happened it is almost still.
    pub rest_after_ms: f64,
    /// One slow turn of the body.
    pub turn_ms: f64,
    /// How long the body keeps a shape.
    pub shape_ms: f64,
    /// How long it looks at a new answer, and wonders why it was stopped.
    pub answer_ms: f64,
    pub puzzled_ms: f64,
}

/// The way into the wave and out of it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Jump {
    pub gravity: f64,
    /// How high it gets above the edge.
    pub clear: f64,
    /// How far beside its seat it goes in, and how deep under the surface its
    /// middle is at the end.
    pub beside: f64,
    pub deep: f64,
    pub crouch_ms: f64,
    /// How far it turns over on its way in.
    pub turn: f64,
    /// How long the surface swells before it comes out, and how far it leans on
    /// that way.
    pub swell_ms: f64,
    pub lean: f64,
    /// The speed of a small hop on its seat.
    pub hop: f64,
}

/// The wave of a running turn. The rest of its `wave` is for the apps that draw
/// the wave of before.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnLook {
    pub wave: Crest,
    pub flow: Flow,
    pub vessel: Vessel,
    pub splash: Splashes,
    /// What a step throws up at the crest.
    pub step: Bump,
    pub voice: Voice,
    pub tones: Tones,
    pub needs_you: NeedsYou,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Crest {
    /// Not at the edge, for the one still picture there is without motion.
    pub start_ms: f64,
    pub crossing_ms: f64,
    /// What a step does to it.
    pub jump: CrestJump,
}

#[derive(Debug, Deserialize)]
pub struct CrestJump {
    pub height: f64,
    pub velocity: f64,
    #[serde(flatten)]
    pub kind: Kind,
}

/// How fast the wave runs while Computer works, and otherwise.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Flow {
    pub running: f64,
    pub drifting: f64,
    /// Seconds in which most of a change of the speed is done.
    pub glide: f64,
    /// So long after the last thing that happened it stops, and costs nothing.
    pub still_after_ms: f64,
}

/// The bar is filled, and its surface carries every splash to the walls.
#[derive(Debug, Deserialize)]
pub struct Vessel {
    /// From the top of the bar down to the surface, as a part of its height.
    pub level: f64,
    pub speed: f64,
    pub pull: f64,
    pub damping: f64,
    /// The damping after the work was stopped.
    pub stopped: f64,
    /// A wall gives way by the height of the wave at it times `give`, and gets
    /// harder the further it is pushed.
    pub give: f64,
    pub most: f64,
    pub least: f64,
    /// A voice is not a blow: while it listens the walls only tremble.
    pub listening: f64,
}

#[derive(Debug, Deserialize)]
pub struct Splashes {
    #[serde(rename = "in")]
    pub dive: Splash,
    /// Before the face comes out.
    pub swell: Splash,
    pub out: Splash,
    /// The matter comes to meet the face.
    pub catch: Bump,
}

#[derive(Debug, Deserialize)]
pub struct Splash {
    /// Place beside the middle, width and height of each bump.
    pub lifts: Vec<[f64; 3]>,
    /// Width and speed.
    pub push: [f64; 2],
    pub drops: u32,
    pub power: f64,
}

#[derive(Debug, Deserialize)]
pub struct Bump {
    pub height: f64,
    pub width: f64,
}

/// Each sound lifts the matter at the microphone, and it runs along the bar.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Voice {
    pub loud: f64,
    pub ripple_ms: f64,
    /// The part of a lift that does not ripple.
    pub steady: f64,
    /// The color of the voice runs out of the button, and back.
    pub flood_ms: f64,
    pub ebb_ms: f64,
}

/// How long the wave takes to get the color of work, and to lose it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tones {
    pub work_ms: f64,
    pub rest_ms: f64,
}

/// The color of "Needs your input": violet, the same on every wallpaper.
#[derive(Debug, Deserialize)]
pub struct NeedsYou {
    light: NeedsYouColors,
    dark: NeedsYouColors,
}

/// `fill` with `ink` is a card, `mark` with `mark_ink` what stands on it (the
/// mark and "Yes"), `sign` with `sign_ink` a mark on any other surface.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeedsYouColors {
    pub fill: Rgba,
    pub ink: Rgba,
    pub mark: Rgba,
    pub mark_ink: Rgba,
    pub sign: Rgba,
    pub sign_ink: Rgba,
}

impl NeedsYou {
    pub fn colors(&self, dark: bool) -> &NeedsYouColors {
        if dark { &self.dark } else { &self.light }
    }
}
