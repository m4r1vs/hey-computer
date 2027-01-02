//! What would be noticed in the apps: what it costs, and that the face never
//! jumps from one place to another.

use super::bar::{Bar, Phase, Shape as BarShape, State, Tones};
use super::data::{self, Mood};
use super::face::{Face, Idle};
use super::motion::SPEED;
use super::path::{Piece, Point};
use super::{Pace, Rgba};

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
        },
        11,
        false,
    );
    bar.set_tones(tones());
    bar
}

/// The middle of the face, if anything of it is seen.
fn middle(bar: &Bar) -> Option<Point> {
    let body = bar.picture().expect("it has its tones").face?.drawn.body;
    let (mut sum, mut count) = ([0.0; 2], 0.0);
    for piece in &body.0 {
        if let Piece::Quad([x, y], _) = piece {
            sum = [sum[0] + x, sum[1] + y];
            count += 1.0;
        }
    }
    Some(sum.map(|sum| sum / count))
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

    bar.face.set_idle(Idle::Nothing);
    bar.advance(1.0);
    assert_eq!(bar.pace(), Pace::Never);
}

#[test]
fn without_the_focus_it_holds_still_until_there_is_work() {
    let mut bar = bar();
    bar.set_away(true);
    bar.advance(15.0);
    assert_eq!(pictures(&mut bar, 60.0), 0);
    bar.face.pointer(Some([300.0, 0.0]));
    assert_eq!(pictures(&mut bar, 60.0), 0);

    bar.set_state(State::Thinking);
    assert!(pictures(&mut bar, 10.0) >= 300);
    bar.set_state(State::Answering);
    assert!(pictures(&mut bar, 10.0) >= 300);
    bar.set_state(State::Answer);
    bar.advance(15.0);
    assert_eq!(pictures(&mut bar, 60.0), 0);

    bar.set_away(false);
    assert!(pictures(&mut bar, 60.0) > 0);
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
    bar.advance(0.4 / SPEED);
    assert_eq!(bar.phase(), Phase::Dive);
    bar.set_reduced(true);
    let [x, y] = middle(&bar).expect("it is on its seat");
    assert_eq!(bar.phase(), Phase::Seat);
    assert!((x - 68.0).hypot(y + 14.0) < 2.0, "{x} {y}");
}

#[test]
fn it_ends_the_jump_it_is_in_before_it_turns_round() {
    let mut bar = bar();
    bar.set_state(State::Thinking);
    bar.advance(0.3 / SPEED);
    bar.set_state(State::Rest);
    let mut before = middle(&bar);
    let mut seen = vec![bar.phase()];
    for _ in 0..360 {
        bar.advance(1.0 / 120.0 / SPEED);
        let after = middle(&bar);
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
}

#[test]
fn it_comes_up_with_the_first_words_and_stays_up() {
    let mut bar = bar();
    bar.set_state(State::Thinking);
    bar.advance(3.0);
    assert_eq!(bar.phase(), Phase::Under);
    bar.set_state(State::Answering);
    bar.advance(3.0);
    for _ in 0..50 {
        bar.step();
        bar.advance(0.2);
        assert_eq!(bar.phase(), Phase::Seat);
    }
    // The wave still works
    let count = pictures(&mut bar, 10.0);
    assert!(count >= 300, "{count} pictures in 10 s");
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
            for piece in &picture.wave.0 {
                let (Piece::Move([x, y]) | Piece::Line([x, y])) = *piece else {
                    continue;
                };
                assert!((-10.0..=width + 10.0).contains(&x));
                assert!((0.0..=height).contains(&y));
            }
            // A field with many lines is not filled any higher
            assert!(bar.surface_at(width / 2.0) > height - 70.0);
        }
    }
}

#[test]
fn several_pokes_offend_it() {
    let mut face = Face::new(3, Idle::Alive, false);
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

/// Behind the bar too, where it keeps its shape otherwise.
#[test]
fn it_has_another_shape_with_every_beat_of_listening() {
    let mut face = Face::new(3, Idle::Seated, false);
    let outline = |face: &Face| format!("{:?}", face.radii());
    let usual = outline(&face);
    face.advance(20.0);
    assert_eq!(outline(&face), usual);
    face.set_mood(Mood::Listening);
    let mut before = usual.clone();
    for _ in 0..12 {
        face.advance(0.65);
        let now = outline(&face);
        assert_ne!(now, before);
        before = now;
    }
    face.set_mood(Mood::Reading);
    face.advance(2.0);
    assert_eq!(outline(&face), usual);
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
fn the_bar_is_brighter_than_its_wave_in_light_and_in_dark() {
    for (container, highest) in [(0.94, 0.9), (0.12, 0.22)] {
        let tones = Tones::neutral(|name| {
            let value = if name == "surface-container" {
                container
            } else {
                highest
            };
            Rgba([value, value, value, 1.0])
        });
        assert!(tones.bar.0[0] > tones.rest.0[0] && tones.rest == tones.work);
    }
}
