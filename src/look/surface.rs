//! The matter of the wave: how far it has run, and its surface as a row of
//! columns joined by springs, which carries every splash to the walls.

use std::f64::consts::PI;

use super::data;
use super::motion::{bell, lerp};

/// The ribbon between drifting and running. Its speed and how much it is stirred
/// up glide to their targets, so it keeps its place when they change.
#[derive(Debug, Clone)]
pub struct Clock {
    now: f64,
    since: f64,
    phase: f64,
    energy: [f64; 2],
    speed: [f64; 2],
    step: Option<(f64, f64)>,
    pub reduced: bool,
}

/// The ribbon at one moment, in the lengths of its box.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    pub time: f64,
    /// Where the wave is highest and the ribbon widest.
    pub crest: f64,
    /// How far a step lifts it there.
    pub lift: f64,
    pub since: Option<f64>,
    /// 0 when it drifts, 1 when it runs.
    pub energy: f64,
}

impl Clock {
    pub fn new(reduced: bool) -> Self {
        let drifting = data::turn().ribbon.flow.drifting;
        Self {
            now: 0.0,
            since: 0.0,
            phase: 0.0,
            energy: [0.0; 2],
            speed: [drifting; 2],
            step: None,
            reduced,
        }
    }

    pub fn now(&self) -> f64 {
        self.now
    }

    pub fn pass(&mut self, dt: f64) {
        self.now += dt;
    }

    fn glide(&self, [from, to]: [f64; 2]) -> f64 {
        let glide = data::turn().ribbon.flow.glide;
        to + (from - to) * (-(self.now - self.since) / glide).exp()
    }

    fn phase(&self) -> f64 {
        let glide = data::turn().ribbon.flow.glide;
        let passed = self.now - self.since;
        let [from, to] = self.speed;
        self.phase + to * passed + (from - to) * glide * (1.0 - (-passed / glide).exp())
    }

    fn head(&mut self, energy: f64, speed: f64) {
        if self.energy[1] == energy && self.speed[1] == speed {
            return;
        }
        self.phase = self.phase();
        self.energy = [self.glide(self.energy), energy];
        self.speed = [self.glide(self.speed), speed];
        self.since = self.now;
    }

    pub fn run(&mut self) {
        self.head(1.0, data::turn().ribbon.flow.running);
    }

    pub fn drift(&mut self) {
        self.head(0.0, data::turn().ribbon.flow.drifting);
    }

    /// Glides to a stop.
    pub fn rest(&mut self) {
        self.head(0.0, 0.0);
    }

    fn lift(&self) -> f64 {
        let jump = &data::turn().wave.jump;
        self.step.map_or(0.0, |(at, start)| {
            let seconds = self.now - at;
            let pull = jump.stiffness.sqrt();
            let decay = jump.damping * pull;
            let pace = pull * (1.0 - jump.damping * jump.damping).sqrt();
            let push = (jump.velocity + decay * start) / pace;
            let (sin, cos) = (pace * seconds).sin_cos();
            (-decay * seconds).exp() * (start * cos + push * sin)
        })
    }

    /// The crest jumps from where it is, and a swell runs out to both sides.
    pub fn step(&mut self) {
        self.step = Some((self.now, self.lift()));
    }

    fn settled(&self) -> bool {
        self.now - self.since > data::turn().ribbon.flow.glide * 4.0
    }

    /// Whether it runs, comes to an end of running, or jumps.
    pub fn lively(&self) -> bool {
        self.energy[1] > 0.0
            || (self.energy[0] > 0.0 && !self.settled())
            || self.step.is_some_and(|(at, _)| self.now - at < 3.0)
    }

    /// Whether it stands.
    pub fn still(&self) -> bool {
        self.speed[1] == 0.0 && self.settled() && !self.lively()
    }

    /// Without motion there is one still picture for rest and one for work.
    pub fn moment(&self) -> Moment {
        let turn = data::turn();
        let time = turn.wave.start_ms / 1000.0 + if self.reduced { 0.0 } else { self.phase() };
        let crossing = (1.0 - (PI * time * 1000.0 / turn.wave.crossing_ms).cos()) / 2.0;
        let (width, margin) = (turn.ribbon.room[0], turn.ribbon.margin);
        Moment {
            time,
            crest: margin + (width - 2.0 * margin) * crossing,
            lift: if self.reduced {
                0.0
            } else {
                self.lift() * turn.wave.jump.height
            },
            since: self
                .step
                .filter(|_| !self.reduced)
                .map(|(at, _)| self.now - at),
            energy: if self.reduced {
                self.energy[1]
            } else {
                self.glide(self.energy)
            },
        }
    }
}

impl Moment {
    /// 1 at the crest and 0 far from it.
    fn near(&self, x: f64) -> f64 {
        bell(x - self.crest, data::turn().ribbon.near)
    }

    /// How far the middle line is below the middle of the box.
    pub fn middle(&self, x: f64) -> f64 {
        let ribbon = &data::turn().ribbon;
        let near = self.near(x);
        let wave: f64 = ribbon
            .waves
            .iter()
            .map(|wave| wave.height * (x / wave.length + self.time * wave.speed).sin())
            .sum();
        (ribbon.far + (1.0 - ribbon.far) * near) * wave * (1.0 + ribbon.stir * self.energy)
            - self.lift * near
    }

    /// 1 where the ribbon faces you, 0 where you see its edge.
    fn facing(&self, x: f64) -> f64 {
        let turn = &data::turn().ribbon.turn;
        (x / turn.length
            + self.time * turn.speed
            + turn.sway * (x / turn.sway_length + self.time * turn.sway_speed).sin())
        .cos()
    }

    /// Half its thickness.
    pub fn half(&self, x: f64) -> f64 {
        let ribbon = &data::turn().ribbon;
        let facing = self.facing(x);
        let (half, swell) = (&ribbon.half, &ribbon.swell);
        let edge = (half.edge + (1.0 - half.edge) * facing * facing).sqrt();
        let out = match self.since {
            Some(since) if since < swell.seconds => {
                let front = (x - self.crest).abs() - swell.speed * since;
                swell.height * bell(front, swell.width) * (1.0 - since / swell.seconds)
            }
            _ => 0.0,
        };
        let wide = half.least + (half.near + half.energy * self.energy) * self.near(x) + out;
        half.hair + (wide + half.body) * edge
    }
}

/// The columns. Heights are pixels above rest, places are those of the box. They
/// are stepped in fixed parts of a second and sleep when calm.
#[derive(Debug, Clone)]
pub struct Surface {
    height: Vec<f64>,
    speed: Vec<f64>,
    gap: f64,
    spare: f64,
    pub awake: bool,
    pub damping: f64,
}

const DT: f64 = 1.0 / 240.0;

impl Surface {
    pub fn new() -> Self {
        let turn = data::turn();
        let columns = &turn.vessel.columns;
        Self {
            height: vec![0.0; columns.count],
            speed: vec![0.0; columns.count],
            gap: turn.ribbon.room[0] / (columns.count - 1) as f64,
            spare: 0.0,
            awake: false,
            damping: columns.damping,
        }
    }

    pub fn step(&mut self, dt: f64) {
        if !self.awake {
            self.spare = 0.0;
            return;
        }
        // The steps of a clock do not add up exactly
        self.spare += dt + 1e-9;
        while self.spare >= DT {
            self.part();
            self.spare -= DT;
        }
        let most = self
            .height
            .iter()
            .zip(&self.speed)
            .fold(0.0f64, |most, (h, v)| most.max(h.abs()).max(v.abs() / 30.0));
        if most < data::turn().vessel.columns.still {
            self.calm();
        }
    }

    fn part(&mut self) {
        let look = &data::turn().vessel.columns;
        let pull = look.pull * look.pull;
        let joined = (look.speed / self.gap).powi(2);
        let (h, v) = (&mut self.height, &mut self.speed);
        let last = h.len() - 1;
        let mut before = h[1];
        for i in 0..=last {
            let here = h[i];
            // The ends are walls, which send every wave back
            let after = if i < last { h[i + 1] } else { h[last - 1] };
            v[i] +=
                (joined * (before + after - 2.0 * here) - pull * here - 2.0 * self.damping * v[i])
                    * DT;
            before = here;
        }
        // A little of each column's speed goes to its neighbours, or a saw of
        // single columns would stay
        let mut left = v[0];
        for i in 1..last {
            let own = v[i];
            v[i] += look.smooth * (left + v[i + 1] - 2.0 * own);
            left = own;
        }
        for (h, v) in h.iter_mut().zip(v) {
            *h += *v * DT;
        }
    }

    fn near(&self, x: f64, reach: f64) -> std::ops::RangeInclusive<usize> {
        let last = self.height.len() - 1;
        let from = ((x - reach) / self.gap).floor().max(0.0) as usize;
        let to = ((x + reach) / self.gap).ceil().max(0.0) as usize;
        from.min(last)..=to.min(last)
    }

    /// Adds a bump at once. It splits and runs out to both sides.
    pub fn lift(&mut self, x: f64, width: f64, height: f64) {
        for i in self.near(x, 3.0 * width) {
            self.height[i] += height * bell(i as f64 * self.gap - x, width);
        }
        self.awake = true;
    }

    /// Adds speed: the place bobs up and the wave follows.
    pub fn push(&mut self, x: f64, width: f64, speed: f64) {
        for i in self.near(x, 3.0 * width) {
            self.speed[i] += speed * bell(i as f64 * self.gap - x, width);
        }
        self.awake = true;
    }

    /// Holds a place at a height, for a voice that makes waves.
    pub fn drive(&mut self, x: f64, height: f64) {
        let voice = &data::turn().voice;
        for i in self.near(x, voice.reach) {
            let part = bell(i as f64 * self.gap - x, voice.width);
            self.height[i] = lerp(self.height[i], height, part);
            self.speed[i] *= 1.0 - part;
        }
        self.awake = true;
    }

    pub fn calm(&mut self) {
        self.height.fill(0.0);
        self.speed.fill(0.0);
        self.awake = false;
    }

    pub fn at(&self, x: f64) -> f64 {
        if !self.awake {
            return 0.0;
        }
        let last = self.height.len() - 1;
        let place = (x / self.gap).clamp(0.0, last as f64);
        let i = (place as usize).min(last - 1);
        lerp(self.height[i], self.height[i + 1], place - i as f64)
    }

    /// At the left and at the right wall.
    pub fn ends(&self) -> [f64; 2] {
        [self.height[0], self.height[self.height.len() - 1]]
    }
}
