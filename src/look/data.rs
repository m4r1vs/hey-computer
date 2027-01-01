//! What `assets/face.json` and `assets/turn.json` say, as types. Lengths of the
//! face are parts of its width, or units of the glyph where the name says so.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Deserialize;
use serde::de::{DeserializeOwned, Error as _};

use super::Rgba;
use super::motion::Kind;
use super::path::Path;

/// The outline of a body: distances from the middle, clockwise from the right.
pub const STEPS: usize = 240;

static FACE: LazyLock<FaceLook> =
    LazyLock::new(|| read(include_str!("../../assets/face.json"), "face.json"));
static TURN: LazyLock<TurnLook> =
    LazyLock::new(|| read(include_str!("../../assets/turn.json"), "turn.json"));

fn read<T: DeserializeOwned>(text: &str, name: &str) -> T {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("assets/{name}: {error}"))
}

/// The face: `assets/face.json`.
pub fn face() -> &'static FaceLook {
    &FACE
}

/// The wave, and the color of "Needs your input": `assets/turn.json`.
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
#[serde(rename_all = "camelCase")]
pub struct FaceLook {
    pub glyph: Glyph,
    pub pose: PoseLook,
    pub moods: HashMap<Mood, MoodLook>,
    pub reactions: Reactions,
    pub springs: FaceSprings,
    pub life: Life,
    pub seat: Seat,
    pub dive: Dive,
    pub rise: Rise,
    pub shapes: Shapes,
    pub morph: MorphLook,
    #[serde(deserialize_with = "outlines")]
    pub outlines: HashMap<Shape, [f64; STEPS]>,
}

/// The eyes and brows of the app's icon (`icons/menubar.svg`), in its units.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Glyph {
    pub middle: [f64; 2],
    pub width: f64,
    pub eyes: [[f64; 2]; 2],
    pub ring_radius: f64,
    pub ring_width: f64,
    pub pupil_radius: f64,
    pub pupil_reach: f64,
    pub brow_height: f64,
    /// Where the pupils of the still icon are, from the middle of each eye.
    pub still_pupil: [f64; 2],
    #[serde(deserialize_with = "svg")]
    pub left_brow: Path,
    #[serde(deserialize_with = "svg")]
    pub right_brow: Path,
}

/// How much each thing that happens to the face moves it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoseLook {
    pub eyes_width: f64,
    pub look: LookEase,
    pub lean: Lean,
    pub brows: Brows,
    pub pop: Pop,
    pub voice: Grow,
    pub press: Press,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookEase {
    pub ease: f64,
    pub near_ease: f64,
    /// A point this close turns the eyes inwards: `near[0] - near[1] * distance`.
    pub near: [f64; 2],
}

#[derive(Debug, Deserialize)]
pub struct Lean {
    pub ease: f64,
    pub body: f64,
    pub face: f64,
    pub turn: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Brows {
    pub sideways: f64,
    pub down: f64,
    pub raise: f64,
    pub raise_turn: f64,
    pub lower_turn: f64,
}

#[derive(Debug, Deserialize)]
pub struct Pop {
    pub grow: f64,
    pub up: f64,
    pub push: f64,
}

#[derive(Debug, Deserialize)]
pub struct Grow {
    pub grow: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Press {
    pub radius: f64,
    pub below: f64,
    pub away: f64,
    pub flat: f64,
    pub wide: f64,
    pub dent: f64,
    pub dent_width: f64,
}

/// The brows go up by units of the glyph, `frown` turns their inner ends down
/// and `tilt` the whole face, both in degrees. `open` is the height of the
/// pupils. With a `voice` the brows go up by so much more at the loudest.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default)]
pub struct MoodLook {
    pub lifts: [f64; 2],
    pub frown: f64,
    pub open: f64,
    pub tilt: f64,
    pub voice: f64,
}

impl Default for MoodLook {
    fn default() -> Self {
        Self {
            lifts: [0.0; 2],
            frown: 0.0,
            open: 1.0,
            tilt: 0.0,
            voice: 0.0,
        }
    }
}

/// For so long it looks like that, and then goes on to the next one.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Beat {
    pub mood: Mood,
    pub ms: f64,
    #[serde(default)]
    pub look: [f64; 2],
}

#[derive(Debug, Deserialize)]
pub struct Reactions {
    pub greeting: Vec<Beat>,
    pub cheer: Vec<Beat>,
    pub nod: Vec<Beat>,
    pub nudged: Vec<Beat>,
    pub surprise: Vec<Beat>,
    pub rattled: Vec<Beat>,
    pub offence: Vec<Beat>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FaceSprings {
    pub pupils: Kind,
    pub brows: Kind,
    pub lean: Kind,
    pub tilt: Kind,
    pub lifts: Kind,
    pub frown: Kind,
    pub pop: Kind,
    pub open: Kind,
    pub press: Kind,
    pub loudness: Kind,
    pub near: Kind,
    pub body: Kind,
    pub shape_urgent: Kind,
    pub shape_drift: Kind,
    pub eyes_opening: Kind,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Life {
    pub blink: Blink,
    pub glance: Glance,
    pub ponder: Ponder,
    pub read: Read,
    pub rest: Rest,
    pub turn: Turning,
    pub drift: Drift,
    pub poke: Poke,
    pub eyes_close_ms: f64,
    pub color_ms: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Blink {
    pub every_ms: [f64; 2],
    pub close_ms: f64,
    pub open_ms: f64,
    pub to: f64,
    pub twice_one_in: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Glance {
    pub wait_ms: [f64; 2],
    pub hold_ms: [f64; 2],
    pub at: Vec<[f64; 2]>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ponder {
    pub wait_ms: [f64; 2],
    pub at: Vec<[f64; 2]>,
}

/// Line by line, as if a list was read again, and then up: really nothing.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Read {
    pub word_ms: f64,
    pub pause_ms: f64,
    pub resting_ms: f64,
    pub words: Vec<f64>,
    pub lines: Vec<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rest {
    pub after_ms: f64,
    /// So many times longer it waits for its next glance while it rests.
    pub rarely: f64,
}

/// One slow turn of the body.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Turning {
    pub ms: f64,
    pub ease_ms: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Drift {
    pub every_ms: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Poke {
    pub forget_ms: f64,
    pub offended_at: u32,
    pub finger_ms: f64,
    pub pointer_ms: f64,
    pub bump_ms: f64,
}

/// Behind the upper edge of the bar: `above` is how far its middle is over that
/// edge, `body` how wide the body is, and at `gone` nothing of it is left above.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Seat {
    pub above: f64,
    pub body: f64,
    pub gone: f64,
    pub hop: Hop,
    pub land: Land,
    /// So long it looks at a new answer, and wonders why it was stopped.
    pub answer_ms: f64,
    pub puzzled_ms: f64,
}

#[derive(Debug, Deserialize)]
pub struct Hop {
    #[serde(flatten)]
    pub kind: Kind,
    /// Pixels per second.
    pub push: f64,
}

#[derive(Debug, Deserialize)]
pub struct Land {
    pub bounce: f64,
    pub most: f64,
    pub squash: f64,
    pub widen: f64,
}

/// The way into the wave. Lengths are pixels, or parts of the face where the
/// comment says so.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dive {
    pub gravity: f64,
    /// How high it gets above the edge.
    pub clear: f64,
    /// Parts of the face: how far beside its seat it goes in, and how deep its
    /// middle is under the surface at the end.
    pub entry: f64,
    pub deep: f64,
    pub crouch: Crouch,
    /// Degrees, from this part of the way on.
    pub turn: f64,
    pub turn_from: f64,
    /// Parts of the face: below its middle, where the surface feels it, and
    /// where all of it is above the edge.
    pub wet: f64,
    pub above: f64,
    pub stretch: Stretch,
    pub mood: Mood,
    pub mood_after_ms: f64,
    pub mood_after: Mood,
    pub look: [f64; 2],
}

#[derive(Debug, Deserialize)]
pub struct Crouch {
    pub ms: f64,
    pub down: f64,
    pub flat: f64,
    pub wide: f64,
}

/// At speed it gets longer and thinner.
#[derive(Debug, Deserialize)]
pub struct Stretch {
    pub long: f64,
    pub thin: f64,
    pub speed: [f64; 2],
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rise {
    /// The surface swells for so long before it comes out.
    pub wait_ms: f64,
    /// Degrees: into the jump, or a whole turn when there is an answer.
    pub lean: f64,
    pub cheer: f64,
    pub cheer_from: f64,
    pub cheer_to: f64,
    /// Parts of the face: above its middle, where it breaks the surface, and
    /// where all of it is above the edge.
    pub out: f64,
    pub above: f64,
    pub stretch: Stretch,
    pub mood: Mood,
    pub look: [f64; 2],
}

/// What the body goes through by itself, along with a beat, when poked, and
/// when something worked out.
#[derive(Debug, Deserialize)]
pub struct Shapes {
    pub calm: Vec<Shape>,
    pub lively: Vec<Shape>,
    pub poked: Vec<Shape>,
    pub happy: Vec<Shape>,
}

/// From one outline over a round one to the next: two rhythms of lobes at once
/// would cancel each other out here and there, and look like a dent.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MorphLook {
    pub middle: f64,
    pub old_gone: f64,
    pub new_from: f64,
    pub new_most: f64,
    pub radii: [f64; 2],
}

/// The wave of a running turn. Only what this crate draws: the rest of the
/// `wave` is for the apps that draw the wave of before.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnLook {
    pub wave: WaveLook,
    pub ribbon: Ribbon,
    pub vessel: Vessel,
    pub splash: Splashes,
    pub swell: Step,
    pub voice: Voice,
    pub tones: ToneLook,
    pub needs_you: NeedsYou,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveLook {
    /// Not at the edge, for the one still picture there is without motion.
    pub start_ms: f64,
    pub crossing_ms: f64,
    pub jump: Jump,
}

#[derive(Debug, Deserialize)]
pub struct Jump {
    pub height: f64,
    pub velocity: f64,
    pub damping: f64,
    pub stiffness: f64,
}

/// A ribbon that turns over as it runs along, as the Mac app draws it in glass.
/// In a flat bar it is the surface of the matter, in one color.
/// Its lengths are those of the `box`, into which every bar is measured.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ribbon {
    #[serde(rename = "box")]
    pub room: [f64; 2],
    pub margin: f64,
    pub flow: Flow,
    pub waves: [Sine; 2],
    pub near: f64,
    pub far: f64,
    pub stir: f64,
    pub turn: RibbonTurn,
    pub half: Half,
    pub swell: Swell,
}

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

#[derive(Debug, Deserialize)]
pub struct Sine {
    pub height: f64,
    pub length: f64,
    pub speed: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RibbonTurn {
    pub length: f64,
    pub speed: f64,
    pub sway: f64,
    pub sway_length: f64,
    pub sway_speed: f64,
}

/// Half its thickness.
#[derive(Debug, Deserialize)]
pub struct Half {
    pub least: f64,
    pub near: f64,
    pub energy: f64,
    pub edge: f64,
    pub hair: f64,
    /// What the flat tone needs on top of the glass.
    pub body: f64,
}

/// What a step sends out to both sides.
#[derive(Debug, Deserialize)]
pub struct Swell {
    pub height: f64,
    pub speed: f64,
    pub width: f64,
    pub seconds: f64,
}

/// The bar is a vessel: everything under the surface is matter too.
#[derive(Debug, Deserialize)]
pub struct Vessel {
    /// From the top of the bar down to the surface, as a part of its height.
    pub level: f64,
    /// A bar that is higher is filled no higher than one of this height.
    pub tallest: f64,
    /// How the matter follows a column that is up: its middle goes up and it
    /// gets thicker.
    pub rise: f64,
    pub fat: f64,
    pub columns: Columns,
    pub walls: Walls,
}

#[derive(Debug, Deserialize)]
pub struct Columns {
    pub count: usize,
    pub speed: f64,
    pub pull: f64,
    pub damping: f64,
    /// The damping after the work was stopped.
    pub stopped: f64,
    pub smooth: f64,
    /// Lower than this they rest.
    pub still: f64,
}

/// A wall gives way by the height of the wave at it times `give`, and gets
/// harder the further it is pushed.
#[derive(Debug, Deserialize)]
pub struct Walls {
    pub give: f64,
    pub most: f64,
    pub least: f64,
    /// A voice is not a blow: while it listens they only tremble.
    pub listening: f64,
    #[serde(flatten)]
    pub kind: Kind,
}

#[derive(Debug, Deserialize)]
pub struct Splashes {
    #[serde(rename = "in")]
    pub dive: Splash,
    /// Before the face comes out.
    pub swell: Splash,
    pub out: Splash,
    pub catch: Catch,
    pub drop: Drops,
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

/// The matter comes to meet the face.
#[derive(Debug, Deserialize)]
pub struct Catch {
    pub height: f64,
    pub width: f64,
    /// The part of it by which the middle of the matter goes up.
    pub sink: f64,
    #[serde(flatten)]
    pub kind: Kind,
}

#[derive(Debug, Deserialize)]
pub struct Drops {
    pub gravity: f64,
    pub from: [f64; 2],
    pub wide: [f64; 2],
    pub aside: [f64; 2],
    pub up: [f64; 2],
    pub radius: [f64; 2],
    /// Where one falls back in: the width of its ring, and the height of that
    /// for each pixel of its radius.
    pub ring: [f64; 2],
}

#[derive(Debug, Deserialize)]
pub struct Step {
    pub height: f64,
    pub width: f64,
}

/// Each sound lifts the matter at the microphone, and it runs along the bar.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Voice {
    pub loud: f64,
    pub ripple_ms: f64,
    pub steady: f64,
    pub width: f64,
    pub reach: f64,
    /// How fast the wave follows the level, in 1/s.
    pub follow: f64,
    pub energy: [f64; 2],
    /// The color of the voice runs out of the button, and back.
    pub flood_ms: f64,
    pub ebb_ms: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToneLook {
    pub work_ms: f64,
    pub rest_ms: f64,
    pub colored: ColoredTones,
}

/// On `primary-container`: how much of `primary` is in it.
#[derive(Debug, Deserialize)]
pub struct ColoredTones {
    pub rest: f64,
    pub work: f64,
}

/// The color of "Needs your input": violet, the same on every wallpaper.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeedsYou {
    pub light: SignalColors,
    pub dark: SignalColors,
    /// For a dot on a menu bar, which takes its tone from the wallpaper.
    pub dot_on_dark: Rgba,
    pub dot_on_light: Rgba,
}

/// `fill` with `ink` is a card, `mark` with `mark_ink` what stands on it (the
/// mark and "Yes"), `sign` with `sign_ink` a mark on any other surface. `tint`
/// and `row` are seen through, for glass. `paper` is the quiet one.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalColors {
    pub fill: Rgba,
    pub ink: Rgba,
    pub mark: Rgba,
    pub mark_ink: Rgba,
    pub sign: Rgba,
    pub sign_ink: Rgba,
    pub tint: Rgba,
    pub row: Rgba,
    pub paper: Rgba,
    pub paper_ink: Rgba,
}

impl NeedsYou {
    pub fn colors(&self, dark: bool) -> &SignalColors {
        if dark { &self.dark } else { &self.light }
    }
}

fn svg<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Path, D::Error> {
    let text = String::deserialize(from)?;
    Path::from_svg(&text).ok_or_else(|| D::Error::custom("not an outline of M and C"))
}

/// Serde reads arrays of up to 32 numbers by itself.
fn outlines<'de, D: serde::Deserializer<'de>>(
    from: D,
) -> Result<HashMap<Shape, [f64; STEPS]>, D::Error> {
    HashMap::<Shape, Vec<f64>>::deserialize(from)?
        .into_iter()
        .map(|(shape, radii)| match radii.try_into() {
            Ok(radii) => Ok((shape, radii)),
            Err(_) => Err(D::Error::custom(format!("{shape:?} needs {STEPS} radii"))),
        })
        .collect()
}
