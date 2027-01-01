//! Computer's face and the wave it dives into, without a toolkit: the numbers
//! that all apps share, everything that moves, and where each outline is at one
//! moment. Whoever paints it (`src/viewer/face.rs` and `wave.rs`) only fills
//! those outlines.
//!
//! - [`data`]: `assets/face.json` and `assets/turn.json`.
//! - [`face`]: the living face alone. It blinks, glances, follows a point and
//!   changes its mood.
//! - [`bar`]: the vessel of a composer with the wave in it, and the face that
//!   sits behind its edge, dives in and jumps out.
//!
//! Nothing here reads a clock. The owner calls `advance` with the seconds that
//! have passed and asks [`Pace`] when the next picture is worth painting, so a
//! picture can be repeated, and nothing runs while nothing moves. The face never
//! fades and never appears or vanishes: it is seen, or behind an edge, or under
//! the surface.
//!
//! The prototype that this was made from is the truth for the feel.
//! `assets/face-check.json` holds what it does at chosen moments
//! (`scripts/look/make.mjs` writes it), and the tests compare.

pub mod bar;
pub mod data;
pub mod face;
pub mod motion;
pub mod path;
mod surface;
#[cfg(test)]
mod tests;

use serde::Deserialize;

pub use data::{Mood, Shape, turn};

/// A color with red, green, blue and alpha from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub struct Rgba(pub [f64; 4]);

impl Rgba {
    /// `#rrggbb` or `#rrggbbaa`.
    pub fn from_hex(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if !digits.is_ascii() || !matches!(digits.len(), 6 | 8) {
            return None;
        }
        let mut color = [1.0; 4];
        for (i, part) in color.iter_mut().take(digits.len() / 2).enumerate() {
            let value = u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).ok()?;
            *part = f64::from(value) / 255.0;
        }
        Some(Self(color))
    }

    pub fn mix(self, to: Self, part: f64) -> Self {
        let mut color = self.0;
        for (own, other) in color.iter_mut().zip(to.0) {
            *own = motion::lerp(*own, other, part);
        }
        Self(color)
    }
}

impl TryFrom<String> for Rgba {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        Self::from_hex(&text).ok_or_else(|| format!("{text:?} is not a color"))
    }
}

/// When the next picture is worth painting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pace {
    /// Something small or fast moves.
    EveryFrame,
    /// After so many seconds: something slow moves, or something is about to
    /// happen.
    After(f64),
    /// Not before somebody asks for something.
    Never,
}

impl Pace {
    /// Large and slow things: thirty pictures a second show them as well.
    pub const OFTEN: Self = Self::After(1.0 / 32.0);
    /// The wave while it only drifts.
    pub const SLOWLY: Self = Self::After(0.1);

    /// The one that comes first.
    pub fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::EveryFrame, _) | (_, Self::EveryFrame) => Self::EveryFrame,
            (Self::After(a), Self::After(b)) => Self::After(a.min(b)),
            (Self::Never, other) | (other, Self::Never) => other,
        }
    }
}

/// Everything that moves is stepped in parts of this, so that it does not
/// matter how long a picture took.
const STEP: f64 = 1.0 / 120.0;

/// Calls `step` until `seconds` have passed. Where nothing but a clock runs
/// until the next thing happens (`idle`), that is one step.
fn advance<T>(it: &mut T, seconds: f64, idle: fn(&T) -> Option<f64>, step: fn(&mut T, f64)) {
    let mut left = seconds;
    while left > 1e-9 {
        let dt = match idle(it) {
            Some(until) => until.max(STEP),
            None => STEP,
        };
        let dt = dt.min(left);
        step(it, dt);
        left -= dt;
    }
}
