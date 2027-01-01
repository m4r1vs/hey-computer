//! Damped springs for everything that moves in the window.
//!
//! The mathematics is that of `marius-wayland-shell` (`daemon/src/spring.rs`),
//! so that a panel of the shell and a panel of the app move alike. A spring can
//! get a new target at any time and keeps its speed. Without animations in the
//! settings of the desktop ([`animated`]) everything is at its target at once.

use std::cell::Cell;

use gtk4::{glib, prelude::*};

/// Stiffness and damping ratio.
pub type Kind = (f64, f64);

/// Material 3, expressive: small things, larger ones, and fades, which never
/// go too far.
pub const FAST: Kind = (800.0, 0.6);
pub const DEFAULT: Kind = (380.0, 0.8);
pub const EFFECTS: Kind = (1600.0, 1.0);
pub const SCROLL: Kind = (800.0, 1.0);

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
        let (stiffness, ratio) = self.kind;
        let w = stiffness.sqrt();
        let (d, v) = (self.value - self.target, self.speed);
        let e = (-ratio * w * dt).exp();
        let (d2, v2) = if ratio < 1.0 {
            let wd = w * (1.0 - ratio * ratio).sqrt();
            let b = (v + ratio * w * d) / wd;
            let (sin, cos) = (wd * dt).sin_cos();
            let x = e * (d * cos + b * sin);
            (x, e * (b * wd * cos - d * wd * sin) - ratio * w * x)
        } else {
            let b = v + w * d;
            (e * (d + b * dt), e * (b - w * (d + b * dt)))
        };
        if d2.abs() < 0.001 && v2.abs() < 0.01 {
            self.jump(self.target);
            return false;
        }
        (self.value, self.speed) = (self.target + d2, v2);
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

    #[test]
    fn a_late_frame_does_not_change_the_curve() {
        let mut often = Spring::new(0.0, DEFAULT);
        often.target = 1.0;
        let mut once = often;
        for _ in 0..10 {
            often.step(0.01);
        }
        once.step(0.1);
        assert!((often.value - once.value).abs() < 1e-9);
    }
}
