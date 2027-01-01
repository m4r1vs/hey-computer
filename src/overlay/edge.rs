//! The drop that comes out of an edge of the screen: until it tears off, a neck holds it.
//!
//! The outline follows two circles that touch both the edge and the ball, as the drop of Android's
//! voice input does (`EdgeMorph.kt`). Here it hangs on the upper edge.

use std::f64::consts::{PI, TAU};

use crate::look::motion::lerp;
use crate::look::path::{Path, Point};

/// Half of the drop.
pub const BALL: f64 = 30.0;
/// From the edge to its middle, when it is out.
pub const REST: f64 = 72.0;
/// From here on the neck does not hold it.
pub const TEARS_AT: f64 = 0.94;
/// How long it takes until the neck is gone.
pub const TEAR_MS: f64 = 280.0;
/// It trembles in a circle that takes so many seconds.
pub const FLOAT: f64 = 3.2;

const TIP: f64 = 0.6;

#[derive(Debug, Clone, Copy, Default)]
pub struct Drop {
    /// How far it has come out, from 0 to 1 and a little beyond.
    pub out: f64,
    /// How far it has torn off.
    pub torn: f64,
    /// Loudness: the ball trembles and grows with it.
    pub level: f64,
    /// Of the trembling, in radians.
    pub phase: f64,
    /// Its middle, from the left of the screen.
    pub at: f64,
}

/// How deep the middle of the ball is below the edge.
pub fn depth(out: f64) -> f64 {
    lerp(-BALL, REST, out)
}

fn within(value: f64, from: f64, to: f64) -> f64 {
    ((value - from) / (to - from)).clamp(0.0, 1.0)
}

impl Drop {
    /// Adds its outline to a path.
    pub fn draw(&self, to: &mut Path) {
        let hangs = self.torn == 0.0;
        let middle = depth(if hangs {
            self.out.min(TEARS_AT)
        } else {
            self.out
        });
        let tears = depth(TEARS_AT);
        let last = (tears + BALL) - (2.0 * BALL * (tears + BALL)).sqrt();
        let part = ((middle + BALL) / (tears + BALL)).clamp(0.0, 1.0);
        let neck = lerp(BALL * 1.4, last, part);
        let mut add = |points: Vec<Point>| {
            let placed = points
                .into_iter()
                .map(|[beside, deep]| [self.at + beside, deep]);
            to.0.extend(Path::polygon(placed).0);
        };
        if hangs {
            if middle > 0.01 - BALL {
                add(hanging(middle, neck));
            }
            return;
        }
        // The end of the neck that stays behind draws back into the edge
        let left = 1.0 - within(self.torn, 0.0, 0.8);
        if left > 0.0 {
            let half = last * (0.5 + 0.5 * left);
            let steps = || (0..=12).map(|i| f64::from(i) / 12.0);
            let down = steps().map(|t| {
                let s = 1.0 - t;
                [-half * (s * s + 0.4 * s * t), t * t * last * left]
            });
            let up = steps().skip(1).map(|t| {
                let s = 1.0 - t;
                [half * (0.4 * s * t + t * t), s * s * last * left]
            });
            add(down.chain(up).collect());
        }
        let (torn, level, phase) = (self.torn, self.level, self.phase);
        let ball = (0..160).map(|i| {
            let angle = TAU * f64::from(i) / 160.0;
            let ripple = (2.0 * angle + phase * 2.0).sin() * (0.012 + 0.035 * level)
                + (3.0 * angle - phase * 3.0).sin() * (0.008 + 0.03 * level);
            let from_tip = angle.min(TAU - angle) / TIP;
            let tip = if from_tip < 1.0 {
                (1.0 - from_tip).powi(2) * (1.0 - within(torn, 0.0, 0.9))
            } else {
                0.0
            };
            let reach = BALL * (1.0 + torn * (ripple + 0.14 * level)) + tip * (tears - BALL - last);
            [-reach * angle.sin(), middle - reach * angle.cos()]
        });
        add(ball.collect());
    }
}

/// The ball with its neck, as points beside the middle and below the edge.
fn hanging(middle: f64, neck: f64) -> Vec<Point> {
    let apart = ((BALL + neck).powi(2) - (middle - neck).powi(2))
        .max(0.0)
        .sqrt();
    let angle = apart.atan2(middle - neck);
    let mut points = vec![[-apart, 0.0]];
    for ([beside, deep], radius, from, to) in [
        ([-apart, neck], neck, PI, angle),
        ([0.0, middle], BALL, angle - PI, PI - angle),
        ([apart, neck], neck, -angle, -PI),
    ] {
        points.extend((0..=40).map(|i| {
            let a = lerp(from, to, f64::from(i) / 40.0);
            [beside + radius * a.sin(), deep + radius * a.cos()]
        }));
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::path::Piece;

    fn deepest(drop: Drop) -> f64 {
        let mut path = Path::default();
        drop.draw(&mut path);
        let deep = path.0.iter().filter_map(|piece| match piece {
            Piece::Move([_, y]) | Piece::Line([_, y]) => Some(*y),
            _ => None,
        });
        deep.fold(0.0, f64::max)
    }

    #[test]
    fn it_comes_out_and_tears_off_without_a_jump() {
        let mut last = 0.0;
        for step in 0..=94 {
            let out = f64::from(step) / 100.0;
            let now = deepest(Drop {
                out,
                ..Drop::default()
            });
            assert!(now >= last && now - last < 2.0, "{out}: {last} {now}");
            last = now;
        }
        let torn = deepest(Drop {
            out: TEARS_AT,
            torn: 0.001,
            ..Drop::default()
        });
        assert!((torn - last).abs() < 0.5, "{last} {torn}");
    }
}
