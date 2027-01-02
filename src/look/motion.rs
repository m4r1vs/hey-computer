//! Springs, fixed times and chance: what everything in [`super`] moves with.
//!
//! A spring is solved exactly, so its curve is the same at any frame rate. It
//! can get a new target while it moves and keeps its speed.

use serde::Deserialize;

/// Everything but the wave runs so many times faster than its numbers, as on a phone that is set to half
/// the duration of animations.
pub const SPEED: f64 = 2.0;

/// How long something takes that would take `ms`, for those who wait for it.
pub const fn sped_up(ms: u32) -> u32 {
    (ms as f64 / SPEED) as u32
}

/// Damping ratio (1 does not bounce) and stiffness in 1/s², with a mass of 1.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Kind {
    pub damping: f64,
    pub stiffness: f64,
}

impl Kind {
    /// Where a spring is `dt` seconds later, from its distance to the target
    /// and its speed.
    pub fn step(self, distance: f64, speed: f64, dt: f64) -> (f64, f64) {
        let Self { damping, stiffness } = self;
        let w = stiffness.sqrt();
        let fade = (-damping * w * dt).exp();
        if damping < 1.0 {
            let pace = w * (1.0 - damping * damping).sqrt();
            let push = (speed + damping * w * distance) / pace;
            let (sin, cos) = (pace * dt).sin_cos();
            let now = fade * (distance * cos + push * sin);
            (
                now,
                fade * pace * (push * cos - distance * sin) - damping * w * now,
            )
        } else {
            let push = speed + w * distance;
            (
                fade * (distance + push * dt),
                fade * (push - w * (distance + push * dt)),
            )
        }
    }
}

/// One or several values on a spring. Speeds are those before [`SPEED`].
#[derive(Debug, Clone, Copy)]
pub struct Spring<const N: usize = 1> {
    value: [f64; N],
    target: [f64; N],
    speed: [f64; N],
    pub kind: Kind,
    /// Closer than this, and slower than ten times this, it rests.
    precision: f64,
    moving: bool,
}

impl<const N: usize> Spring<N> {
    pub fn new(value: [f64; N], kind: Kind, precision: f64) -> Self {
        Self {
            value,
            target: value,
            speed: [0.0; N],
            kind,
            precision,
            moving: false,
        }
    }

    pub fn all(&self) -> [f64; N] {
        self.value
    }

    pub fn target(&self) -> [f64; N] {
        self.target
    }

    pub fn moving(&self) -> bool {
        self.moving
    }

    pub fn jump(&mut self, to: [f64; N]) {
        *self = Self::new(to, self.kind, self.precision);
    }

    /// Goes there, or is there at once with `reduced` motion.
    pub fn go(&mut self, to: [f64; N], reduced: bool) {
        if reduced {
            self.jump(to);
        } else if to != self.target {
            self.target = to;
            self.moving = true;
        }
    }

    /// Comes to its target from a place beside it, with a speed.
    pub fn set_off(&mut self, from: [f64; N], speed: [f64; N], reduced: bool) {
        if !reduced {
            self.value = from;
            self.speed = speed;
            self.moving = true;
        }
    }

    /// Adds speed. It comes back to its target by itself.
    pub fn kick(&mut self, speed: [f64; N], reduced: bool) {
        if !reduced {
            for (own, more) in self.speed.iter_mut().zip(speed) {
                *own += more;
            }
            self.moving = true;
        }
    }

    pub fn step(&mut self, dt: f64) {
        if !self.moving {
            return;
        }
        let dt = dt * SPEED;
        let mut moving = false;
        for i in 0..N {
            let distance = self.value[i] - self.target[i];
            let (distance, speed) = self.kind.step(distance, self.speed[i], dt);
            if distance.abs() < self.precision && speed.abs() < self.precision * 10.0 {
                (self.value[i], self.speed[i]) = (self.target[i], 0.0);
            } else {
                (self.value[i], self.speed[i]) = (self.target[i] + distance, speed);
                moving = true;
            }
        }
        self.moving = moving;
    }
}

impl Spring {
    pub fn now(&self) -> f64 {
        self.value[0]
    }
}

/// Values that reach their target after a fixed time (see [`SPEED`]) and never go too far.
#[derive(Debug, Clone, Copy)]
pub struct Tween<const N: usize = 1> {
    from: [f64; N],
    value: [f64; N],
    target: [f64; N],
    passed: f64,
    time: f64,
    ease: fn(f64) -> f64,
}

impl<const N: usize> Tween<N> {
    pub fn new(value: [f64; N], ease: fn(f64) -> f64) -> Self {
        Self {
            from: value,
            value,
            target: value,
            passed: 0.0,
            time: 0.0,
            ease,
        }
    }

    pub fn all(&self) -> [f64; N] {
        self.value
    }

    pub fn target(&self) -> [f64; N] {
        self.target
    }

    pub fn moving(&self) -> bool {
        self.passed < self.time
    }

    pub fn jump(&mut self, to: [f64; N]) {
        *self = Self::new(to, self.ease);
    }

    pub fn go(&mut self, to: [f64; N], ms: f64, reduced: bool) {
        if reduced {
            self.jump(to);
            return;
        }
        self.from = self.value;
        self.target = to;
        self.passed = 0.0;
        self.time = ms / 1000.0;
    }

    pub fn step(&mut self, dt: f64) {
        if !self.moving() {
            return;
        }
        // The steps of a clock do not add up exactly
        self.passed = (self.passed + dt * SPEED + 1e-9).min(self.time);
        let part = (self.ease)(self.passed / self.time);
        for i in 0..N {
            self.value[i] = lerp(self.from[i], self.target[i], part);
        }
    }
}

impl Tween {
    pub fn now(&self) -> f64 {
        self.value[0]
    }
}

pub fn linear(x: f64) -> f64 {
    x
}

/// Material's standard curve, `cubic-bezier(0.4, 0, 0.2, 1)`.
pub fn standard(x: f64) -> f64 {
    let curve = |t: f64, a: f64, b: f64| {
        let s = 1.0 - t;
        3.0 * s * s * t * a + 3.0 * s * t * t * b + t * t * t
    };
    if x <= 0.0 || x >= 1.0 {
        return x.clamp(0.0, 1.0);
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let t = (low + high) / 2.0;
        if curve(t, 0.4, 0.2) < x {
            low = t;
        } else {
            high = t;
        }
    }
    curve((low + high) / 2.0, 0.0, 1.0)
}

pub fn lerp(from: f64, to: f64, t: f64) -> f64 {
    from + (to - from) * t
}

/// From 0 to 1 between two places, slow at both.
pub fn smooth(from: f64, to: f64, x: f64) -> f64 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn bell(x: f64, width: f64) -> f64 {
    (-(x / width) * (x / width)).exp()
}

/// Chance that is the same on every run with the same seed (mulberry32), so that
/// a picture can be repeated.
#[derive(Debug, Clone)]
pub struct Chance(u32);

impl Chance {
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }

    /// From 0 to 1, without the 1.
    pub fn part(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let mut t = (self.0 ^ (self.0 >> 15)).wrapping_mul(1 | self.0);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }

    pub fn between(&mut self, [low, high]: [f64; 2]) -> f64 {
        low + self.part() * (high - low)
    }

    pub fn below(&mut self, count: usize) -> usize {
        (self.part() * count as f64) as usize
    }
}
