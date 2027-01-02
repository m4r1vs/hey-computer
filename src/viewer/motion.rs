//! Damped springs for everything that moves in the window.
//!
//! The mathematics is that of `marius-wayland-shell` (`daemon/src/spring.rs`),
//! so that a panel of the shell and a panel of the app move alike. A spring can
//! get a new target at any time and keeps its speed. Without animations in the
//! settings of the desktop ([`animated`]) everything is at its target at once.

use std::cell::Cell;

use crate::look::motion::Kind;
use gtk4::{glib, prelude::*};

/// Everything that is over soon runs so many times faster than its numbers, as on
/// a phone that is set to half the duration of animations.
pub const SPEED: f64 = 2.0;

/// What a widget of GTK or a timer takes for a motion of so many milliseconds.
pub const fn sped_up(ms: u32) -> u32 {
    (ms as f64 / SPEED) as u32
}

/// Material 3, expressive: small things, larger ones, and fades, which never
/// go too far.
pub const FAST: Kind = kind(0.6, 800.0);
pub const DEFAULT: Kind = kind(0.8, 380.0);
pub const EFFECTS: Kind = kind(1.0, 1600.0);
pub const SCROLL: Kind = kind(1.0, 800.0);

const fn kind(damping: f64, stiffness: f64) -> Kind {
    Kind { damping, stiffness }
}

pub fn animated() -> bool {
    gtk4::Settings::default().is_none_or(|settings| settings.is_gtk_enable_animations())
}

#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub value: f64,
    target: f64,
    speed: f64,
    kind: Kind,
}

impl Spring {
    pub fn new(value: f64, kind: Kind) -> Self {
        Self {
            value,
            target: value,
            speed: 0.0,
            kind,
        }
    }

    pub fn target(&self) -> f64 {
        self.target
    }

    pub fn jump(&mut self, to: f64) {
        *self = Self::new(to, self.kind);
    }

    /// Moves it and its target alike.
    pub fn shift(&mut self, by: f64) {
        self.value += by;
        self.target += by;
    }

    /// Goes to `to`, at once where the desktop has no animations.
    pub fn go(&mut self, to: f64) {
        if animated() {
            self.target = to;
        } else {
            self.jump(to);
        }
    }

    /// The exact solution, so that a late frame does not change the curve.
    /// Says whether it still moves.
    pub fn step(&mut self, dt: f64) -> bool {
        let dt = dt * SPEED;
        let (d, v) = self.kind.step(self.value - self.target, self.speed, dt);
        if d.abs() < 0.001 && v.abs() < 0.01 {
            self.jump(self.target);
            return false;
        }
        (self.value, self.speed) = (self.target + d, v);
        true
    }
}

/// Calls `frame` with the seconds since the last frame until it says that
/// nothing moves any more. `running` keeps a second call from a second loop.
pub fn animate<W: IsA<gtk4::Widget>>(
    widget: &W,
    running: &Cell<bool>,
    frame: impl Fn(&W, f64) -> bool + 'static,
) {
    if running.replace(true) {
        return;
    }
    let last = Cell::new(0i64);
    widget.add_tick_callback(move |widget, clock| {
        let now = clock.frame_time();
        let before = last.replace(now);
        let dt = if before == 0 {
            0.0
        } else {
            (now - before) as f64 / 1e6
        };
        if frame(widget, dt) {
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    });
}

pub fn lerp(from: f64, to: f64, t: f64) -> f64 {
    from + (to - from) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far it goes past its target in percent, and the seconds it takes.
    fn run(kind: Kind) -> (f64, f64) {
        let mut spring = Spring::new(0.0, kind);
        spring.target = 100.0;
        let mut most = 0.0f64;
        for frame in 1..2000 {
            let going = spring.step(0.001);
            most = most.max(spring.value - 100.0);
            if !going {
                return (most, f64::from(frame) / 1000.0);
            }
        }
        panic!("a spring that never ends");
    }

    #[test]
    fn springs_end_and_only_those_for_movement_go_too_far() {
        assert_eq!(run(EFFECTS).0, 0.0);
        assert_eq!(run(SCROLL).0, 0.0);
        for kind in [FAST, DEFAULT] {
            let (most, seconds) = run(kind);
            assert!(most > 0.5 && most < 12.0, "{kind:?}: {most}");
            assert!(seconds < 1.0, "{kind:?}: {seconds}");
        }
    }
}
