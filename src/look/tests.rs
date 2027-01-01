//! Compares with `assets/face-check.json`, which the prototype wrote. Its
//! numbers are rounded, so a tolerance is mostly that rounding.

use serde::Deserialize;

use super::bar::{Bar, Phase, Shape as BarShape, State, Tones};
use super::data::{self, Mood, Shape};
use super::face::{Cue, Face, Idle, Look, Pastime, Pose, morph};
use super::motion::{Kind, Spring, smooth, standard};
use super::path::{Affine, Point};
use super::{Pace, Rgba};

#[derive(Deserialize)]
struct Check {
    springs: std::collections::HashMap<String, Vec<[f64; 2]>>,
    morphs: Vec<Morph>,
    poses: Vec<Posed>,
    alone: Alone,
    bars: Vec<Film>,
}

#[derive(Deserialize)]
struct Morph {
    from: Shape,
    to: Shape,
    progress: f64,
    radii: [f64; 8],
}

#[derive(Deserialize)]
struct Posed {
    pose: Given,
    face: Marks,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Given {
    mood: Mood,
    #[serde(default)]
    look: Point,
    blink: Option<f64>,
    #[serde(default)]
    level: f64,
    shape: Option<Shape>,
    #[serde(default)]
    press: f64,
    #[serde(default)]
    press_point: Point,
    #[serde(default)]
    near: f64,
    #[serde(default)]
    pop: f64,
    #[serde(default)]
    spin: f64,
    lid: Option<f64>,
    body_scale: Option<f64>,
}

#[derive(Deserialize)]
struct Marks {
    body: Vec<Point>,
    eyes: [EyeMarks; 2],
}

#[derive(Deserialize)]
struct EyeMarks {
    brow: [f64; 4],
    ring: [f64; 4],
    pupil: [f64; 4],
}

#[derive(Deserialize)]
struct Alone {
    size: f64,
    told: Vec<Told>,
    samples: Vec<Sample>,
}

#[derive(Deserialize)]
struct Told {
    at: f64,
    mood: Option<Mood>,
    look: Option<Point>,
    level: Option<f64>,
    cue: Option<String>,
}

#[derive(Deserialize)]
struct Sample {
    at: f64,
    face: Marks,
}

#[derive(Deserialize)]
struct Film {
    width: f64,
    height: f64,
    face: f64,
    seat: f64,
    button: f64,
    seed: u32,
    script: Vec<Event>,
    xs: Vec<f64>,
    shots: Vec<Shot>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    at: f64,
    state: Option<String>,
    step: Option<bool>,
    level: Option<f64>,
    line: Option<f64>,
}

#[derive(Deserialize)]
struct Shot {
    at: f64,
    phase: String,
    face: [f64; 6],
    surface: Vec<f64>,
    give: [f64; 2],
}

fn check() -> Check {
    serde_json::from_str(include_str!("../../assets/face-check.json")).expect("the check file")
}

#[track_caller]
fn close(what: &str, own: &[f64], wanted: &[f64], within: f64) {
    assert_eq!(own.len(), wanted.len(), "{what}");
    for (a, b) in own.iter().zip(wanted) {
        assert!(
            (a - b).abs() <= within,
            "{what}: {own:.4?} instead of {wanted:?}"
        );
    }
}

fn compare(what: &str, (body, eyes): (Vec<Point>, [[f64; 12]; 2]), wanted: &Marks, within: f64) {
    close(
        what,
        body.as_flattened(),
        wanted.body.as_flattened(),
        within,
    );
    for (own, eye) in eyes.iter().zip(&wanted.eyes) {
        let wanted = [eye.brow, eye.ring, eye.pupil].concat();
        close(what, own, &wanted, within);
    }
}

#[test]
fn springs_move_as_in_the_prototype() {
    let springs = &data::face().springs;
    let kind = |name: &str| -> Kind {
        match name {
            "pupils" => springs.pupils,
            "brows" => springs.brows,
            "lean" => springs.lean,
            "tilt" => springs.tilt,
            "lifts" => springs.lifts,
            "frown" => springs.frown,
            "pop" => springs.pop,
            "open" => springs.open,
            "press" => springs.press,
            "loudness" => springs.loudness,
            "near" => springs.near,
            "shapeUrgent" => springs.shape_urgent,
            "shapeDrift" => springs.shape_drift,
            "eyesOpening" => springs.eyes_opening,
            other => panic!("{other} is new"),
        }
    };
    for (name, samples) in &check().springs {
        for [at, value] in samples {
            // In one step and in many: the frame rate makes no difference
            for steps in [1, 48] {
                let mut spring = Spring::new([0.0], kind(name), 1e-9);
                spring.go([1.0], false);
                for _ in 0..steps {
                    spring.step(at / f64::from(steps));
                }
                close(name, &[spring.now()], &[*value], 1e-5);
            }
        }
    }
}

#[test]
fn outlines_change_over_a_round_one() {
    for Morph {
        from,
        to,
        progress,
        radii,
    } in check().morphs
    {
        let outlines = &data::face().outlines;
        let own = morph(&outlines[&from], &outlines[&to], progress);
        let own: Vec<f64> = own.iter().step_by(30).copied().collect();
        close(&format!("{from:?} to {to:?}"), &own, &radii, 1e-4);
    }
}

#[test]
fn poses_are_those_of_the_prototype() {
    for Posed { pose: given, face } in check().poses {
        let shape = given.shape.unwrap_or(Shape::Cookie9);
        let pose = Pose {
            body: Some(&data::face().outlines[&shape]),
            body_scale: given.body_scale.unwrap_or(1.0),
            pupils: given.look,
            brows: given.look,
            lean: given.look,
            near: given.near,
            look: data::face().moods[&given.mood],
            blink: given.blink.unwrap_or(1.0),
            lid: given.lid.unwrap_or(1.0),
            level: given.level,
            pop: given.pop,
            press: given.press,
            press_point: given.press_point,
            spin: given.spin,
        };
        let what = format!("{:?}", given.mood);
        compare(&what, pose.marks(Affine::IDENTITY), &face, 2e-4);
    }
}

#[test]
fn a_face_goes_from_mood_to_mood_as_in_the_prototype() {
    let Alone {
        size,
        told,
        samples,
    } = check().alone;
    let mut face = Face::new(11, Idle::NONE, false);
    let mut now = 0.0;
    for sample in samples {
        face.advance(sample.at - now);
        now = sample.at;
        let place = Affine::IDENTITY.scale(size, size);
        let marks = face.with_pose(|pose| pose.marks(place));
        compare(&format!("after {now} s"), marks, &sample.face, 0.02);
        for told in told.iter().filter(|told| told.at == now) {
            if let Some(mood) = told.mood {
                face.set_mood(mood, Pastime::Auto);
            }
            if let Some(level) = told.level {
                face.set_level(level);
            }
            if let Some([x, y]) = told.look {
                face.look_at(Some(Look::Toward(x, y)));
            }
            match told.cue.as_deref() {
                Some("nod") => face.cue(Cue::Nod),
                Some("cheer") => face.cue(Cue::Cheer),
                Some(other) => panic!("{other} is new"),
                None => {}
            }
        }
    }
}

fn state(name: &str) -> State {
    match name {
        "rest" => State::Rest,
        "typing" => State::Typing,
        "listening" => State::Listening,
        "thinking" => State::Thinking,
        "question" => State::Question,
        "answer" => State::Answer,
        "stopped" => State::Stopped,
        other => panic!("{other} is new"),
    }
}

#[test]
fn the_wave_and_the_dive_are_those_of_the_prototype() {
    for film in check().bars {
        let shape = BarShape {
            width: film.width,
            height: film.height,
            radius: film.height / 2.0,
            face: film.face,
            seat: film.seat,
            button: film.width - film.button,
        };
        let mut bar = Bar::new(shape, film.seed, false);
        bar.set_tones(tones());
        let (mut level, mut passed) = (0.0, 0);
        let mut until = |bar: &mut Bar, at: f64, level: f64| {
            let steps = (at * 120.0).round() as usize;
            while passed < steps {
                if bar.state() == State::Listening || level > 0.0 {
                    bar.hear(level);
                }
                bar.advance(1.0 / 120.0);
                passed += 1;
            }
        };
        let mut events = film.script.iter().peekable();
        for shot in &film.shots {
            while let Some(event) = events.next_if(|event| event.at < shot.at) {
                until(&mut bar, event.at, level);
                if let Some(line) = event.line {
                    bar.set_line(line, line);
                }
                if let Some(name) = &event.state {
                    bar.set_state(state(name));
                }
                if event.step == Some(true) {
                    bar.step();
                }
                level = event.level.unwrap_or(level);
            }
            until(&mut bar, shot.at, level);
            let what = format!("{}x{} after {} s", film.width, film.height, shot.at);
            let phase = match bar.phase() {
                Phase::Seat => "seat",
                Phase::Dive => "dive",
                Phase::Under => "under",
                Phase::Rise => "rise",
            };
            assert_eq!(phase, shot.phase, "{what}");
            let surface: Vec<f64> = film.xs.iter().map(|x| bar.surface_at(*x)).collect();
            close(&what, &surface, &shot.surface, 0.06);
            close(&what, &bar.given(), &shot.give, 0.06);
            if phase != "under" {
                close(&what, &bar.face_place(), &shot.face, 0.12);
            }
        }
    }
}

fn tones() -> Tones {
    Tones::neutral(|name| {
        let value = name.len() as f64 / 40.0;
        Rgba([value, value, value, 1.0])
    })
}

fn bar() -> Bar {
    let mut bar = Bar::new(
        BarShape {
            width: 760.0,
            height: 80.0,
            radius: 40.0,
            face: 52.0,
            seat: 68.0,
            button: 40.0,
        },
        11,
        false,
    );
    bar.set_tones(tones());
    bar
}

/// What is painted in `seconds`, by somebody who follows [`Pace`].
fn pictures(bar: &mut Bar, seconds: f64) -> u32 {
    let (mut passed, mut count) = (0.0, 0);
    loop {
        passed += match bar.pace() {
            Pace::EveryFrame => 1.0 / 60.0,
            Pace::After(wait) => wait.max(1.0 / 60.0),
            Pace::Never => f64::INFINITY,
        };
        if passed > seconds {
            return count;
        }
        bar.advance(match bar.pace() {
            Pace::EveryFrame => 1.0 / 60.0,
            Pace::After(wait) => wait.max(1.0 / 60.0),
            Pace::Never => 0.0,
        });
        count += 1;
    }
}

#[test]
fn rest_costs_next_to_nothing() {
    let mut bar = bar();
    bar.advance(15.0);
    // A blink every few seconds and a rare glance, and nothing in between
    let count = pictures(&mut bar, 60.0);
    assert!(count < 900, "{count} pictures in a minute of rest");

    bar.face.set_idle(Idle::NONE);
    bar.advance(1.0);
    assert_eq!(bar.pace(), Pace::Never);
}

#[test]
fn work_is_painted_thirty_times_a_second() {
    let mut bar = bar();
    bar.set_state(State::Thinking);
    bar.advance(6.0);
    let count = pictures(&mut bar, 10.0);
    assert!((300..=330).contains(&count), "{count} pictures in 10 s");
}

#[test]
fn without_motion_it_stays_on_its_seat_and_says_it_with_its_mood() {
    let mut bar = bar();
    bar.set_reduced(true);
    bar.set_state(State::Thinking);
    bar.step();
    assert_eq!(
        (bar.phase(), bar.face.mood()),
        (Phase::Seat, Mood::Thinking)
    );
    assert_eq!(bar.pace(), Pace::Never);
    bar.set_state(State::Stopped);
    assert_eq!(bar.face.mood(), Mood::Puzzled);
    bar.advance(1.5);
    assert_eq!((bar.face.mood(), bar.pace()), (Mood::Calm, Pace::Never));
}

#[test]
fn motion_that_is_switched_off_halfway_ends_on_the_seat() {
    let mut bar = bar();
    bar.set_state(State::Thinking);
    bar.advance(0.4);
    assert_eq!(bar.phase(), Phase::Dive);
    bar.set_reduced(true);
    let seated = bar.face_place();
    assert_eq!(bar.phase(), Phase::Seat);
    close("seat", &seated, &[68.0, -14.04, 1.0, 0.0, 0.0, 1.0], 1e-6);
}

#[test]
fn it_ends_the_jump_it_is_in_before_it_turns_round() {
    let mut bar = bar();
    bar.set_state(State::Thinking);
    bar.advance(0.3);
    bar.set_state(State::Rest);
    // Where it is, if it is seen
    let place = |bar: &Bar| {
        let seen = bar.picture().expect("it has its tones").face.is_some();
        seen.then(|| bar.face_place())
    };
    let mut before = place(&bar);
    let mut seen = vec![bar.phase()];
    for _ in 0..360 {
        bar.advance(1.0 / 120.0);
        let after = place(&bar);
        if let (Some(before), Some(after)) = (before, after) {
            let far = (after[0] - before[0]).hypot(after[1] - before[1]);
            assert!(far < 14.0, "it jumps {far} px at once");
        }
        before = after;
        if seen.last() != Some(&bar.phase()) {
            seen.push(bar.phase());
        }
    }
    use Phase::{Dive, Rise, Seat, Under};
    assert_eq!(seen, [Dive, Under, Rise, Seat]);
    assert!(bar.take_out());
    assert!(!bar.take_out());
}

#[test]
fn any_width_and_height_gives_a_picture() {
    for (width, height) in [(160.0, 44.0), (388.0, 80.0), (760.0, 88.0), (1600.0, 320.0)] {
        let mut bar = bar();
        bar.set_shape(BarShape {
            width,
            height,
            radius: 40.0,
            ..bar.shape()
        });
        bar.set_state(State::Thinking);
        for _ in 0..60 {
            bar.advance(0.05);
            let picture = bar.picture().expect("it has its tones");
            for (path, _) in &picture.matter {
                for piece in &path.0 {
                    let (super::path::Piece::Move([x, y]) | super::path::Piece::Line([x, y])) =
                        *piece
                    else {
                        continue;
                    };
                    assert!((-10.0..=width + 10.0).contains(&x));
                    assert!((-0.01..=height + 0.01).contains(&y));
                }
            }
            // A field with many lines is not filled any higher
            assert!(bar.surface_at(width / 2.0) > height - 70.0);
        }
    }
}

#[test]
fn several_pokes_offend_it() {
    let mut face = Face::new(3, Idle::ALL, false);
    face.set_place(0.0, 0.0, 40.0);
    assert!(!face.press([30.0, 0.0]));
    for mood in [Mood::Surprised, Mood::Surprised, Mood::Offended] {
        assert!(face.press([4.0, 2.0]));
        assert_eq!(face.shown_mood(), Mood::Braced);
        face.advance(0.1);
        face.release();
        assert_eq!(face.shown_mood(), mood);
        face.advance(0.2);
    }
    face.advance(4.0);
    assert_eq!(face.shown_mood(), Mood::Calm);
}

#[test]
fn a_mood_that_is_not_in_the_file_is_noticed() {
    use Mood::*;
    for mood in [
        Asleep, Calm, Reading, Listening, Asking, Braced, Surprised, Happy, Beaming, Offended,
        Sulking, Puzzled, Rueful, Thinking, Speaking,
    ] {
        assert!(data::face().moods.contains_key(&mood), "{mood:?}");
    }
    assert!(data::turn().needs_you.colors(true).fill != data::turn().needs_you.colors(false).fill);
}

#[test]
fn curves_start_and_end_where_they_should() {
    close(
        "standard",
        &[standard(0.0), standard(1.0)],
        &[0.0, 1.0],
        0.0,
    );
    close("standard", &[standard(0.5)], &[0.7756], 1e-3);
    close("smooth", &[smooth(2.0, 4.0, 3.0)], &[0.5], 1e-12);
}
