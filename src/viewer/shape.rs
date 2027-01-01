//! The shapes of Material 3 that the app draws itself: the mark of a
//! conversation that waits, the one of a conversation that works, and the
//! button of the composer.
//!
//! A [`Blob`] is one filled path around the middle of the widget. It knows its
//! distance from the middle for every angle, so any shape can become any other.
//! Its color is the CSS `color`, so the style sheet decides about colors.

use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::time::Duration;

use gtk4::{glib, gsk, prelude::*, subclass::prelude::*};
use hey_computer::copy;

use super::motion::{self, Spring};

const POINTS: usize = 144;

/// How long the mark of a conversation that works keeps one shape.
const BEAT: Duration = Duration::from_millis(1800);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Form {
    Circle,
    /// Lobes, and how deep the waves between them are.
    Lobes(u32, f64),
    /// A polygon with round corners.
    Corners(u32),
    /// A bar with round ends, this many times as wide as it is high.
    Pill(f64),
}

/// Of the button that sends.
pub const COOKIE4: Form = Form::Lobes(4, 0.09);
pub const COOKIE9: Form = Form::Lobes(9, 0.07);
pub const SOFT_BURST: Form = Form::Lobes(10, 0.1);

/// What the mark of a running conversation goes through.
const DANCE: [Form; 7] = [
    SOFT_BURST,
    COOKIE9,
    Form::Corners(5),
    Form::Lobes(8, 0.12),
    Form::Lobes(12, 0.06),
    Form::Lobes(4, 0.15),
    Form::Lobes(7, 0.08),
];

impl Form {
    /// The distance from the middle at an angle from the top, where half the
    /// height of the shape is 1.
    fn radius(self, angle: f64) -> f64 {
        match self {
            Self::Circle => 1.0,
            Self::Lobes(lobes, depth) => 1.0 - depth + depth * (f64::from(lobes) * angle).cos(),
            Self::Corners(corners) => {
                let part = TAU / f64::from(corners);
                let off = (angle + part / 2.0).rem_euclid(part) - part / 2.0;
                let edge = (part / 2.0).cos() / (part / 2.0 - off.abs()).cos();
                // Between the polygon and the circle that touches its corners
                0.5 * edge + 0.44 + 0.06 * (f64::from(corners) * angle).cos()
            }
            Self::Pill(wide) => {
                let (sin, cos) = angle.sin_cos();
                let middle = (wide - 1.0).max(0.0);
                let top = 1.0 / cos.abs().max(1e-6);
                if top * sin.abs() <= middle {
                    return top;
                }
                let along = middle * sin.abs();
                along + (along * along - middle * middle + 1.0).max(0.0).sqrt()
            }
        }
    }

    fn sample(self) -> Vec<f64> {
        (0..POINTS)
            .map(|i| self.radius(TAU * i as f64 / POINTS as f64))
            .collect()
    }
}

mod imp {
    use super::*;

    pub struct Blob {
        pub from: RefCell<Vec<f64>>,
        pub to: RefCell<Vec<f64>>,
        pub form: Cell<Form>,
        pub way: Cell<Spring>,
        pub turn: Cell<Spring>,
        pub running: Cell<bool>,
    }

    impl Default for Blob {
        fn default() -> Self {
            Self {
                from: RefCell::new(Form::Circle.sample()),
                to: RefCell::new(Form::Circle.sample()),
                form: Cell::new(Form::Circle),
                way: Cell::new(Spring::new(1.0, motion::FAST)),
                turn: Cell::new(Spring::new(0.0, motion::DEFAULT)),
                running: Cell::new(false),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Blob {
        const NAME: &'static str = "HeyComputerBlob";
        type Type = super::Blob;
        type ParentType = gtk4::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("blob");
        }
    }

    impl ObjectImpl for Blob {}

    impl WidgetImpl for Blob {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let (cx, cy) = (
                f64::from(widget.width()) / 2.0,
                f64::from(widget.height()) / 2.0,
            );
            let radii = widget.radii();
            let turn = self.turn.get().value;
            let path = gsk::PathBuilder::new();
            for (i, radius) in radii.iter().enumerate() {
                let (sin, cos) = (TAU * i as f64 / POINTS as f64 + turn).sin_cos();
                let (x, y) = (
                    (cx + cy * radius * sin) as f32,
                    (cy - cy * radius * cos) as f32,
                );
                if i == 0 {
                    path.move_to(x, y);
                } else {
                    path.line_to(x, y);
                }
            }
            path.close();
            snapshot.append_fill(&path.to_path(), gsk::FillRule::Winding, &widget.color());
        }
    }
}

glib::wrapper! {
    pub struct Blob(ObjectSubclass<imp::Blob>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Blob {
    pub fn new(form: Form, width: i32, height: i32) -> Self {
        let blob: Self = glib::Object::new();
        blob.set_size_request(width, height);
        blob.set_halign(gtk4::Align::Center);
        blob.set_valign(gtk4::Align::Center);
        blob.set_can_target(false);
        blob.show(form);
        blob
    }

    fn radii(&self) -> Vec<f64> {
        let imp = self.imp();
        let way = imp.way.get().value;
        let (from, to) = (imp.from.borrow(), imp.to.borrow());
        from.iter()
            .zip(to.iter())
            .map(|(a, b)| motion::lerp(*a, *b, way))
            .collect()
    }

    /// Has this shape at once.
    fn show(&self, form: Form) {
        let imp = self.imp();
        imp.form.set(form);
        *imp.to.borrow_mut() = form.sample();
        let mut way = imp.way.get();
        way.jump(1.0);
        imp.way.set(way);
        self.queue_draw();
    }

    /// Becomes this shape and comes to rest at this angle.
    pub fn become_form(&self, form: Form, angle: f64) {
        let imp = self.imp();
        let mut turn = imp.turn.get();
        if imp.form.get() == form && turn.target() == angle {
            return;
        }
        if imp.form.replace(form) != form {
            let now = self.radii();
            *imp.from.borrow_mut() = now;
            *imp.to.borrow_mut() = form.sample();
            let mut way = imp.way.get();
            way.jump(0.0);
            way.go(1.0);
            imp.way.set(way);
        }
        turn.go(angle);
        imp.turn.set(turn);
        self.queue_draw();
        motion::animate(self, &imp.running, |blob, dt| {
            let imp = blob.imp();
            let (mut way, mut turn) = (imp.way.get(), imp.turn.get());
            let moving = way.step(dt) | turn.step(dt);
            imp.way.set(way);
            imp.turn.set(turn);
            blob.queue_draw();
            imp.running.set(moving);
            moving
        });
    }
}

/// The shape of a running mark at a time, so that one that is built anew goes
/// on where the last one was.
fn dance(at: i64) -> (Form, f64) {
    let beat = at / BEAT.as_micros() as i64;
    (
        DANCE[beat.rem_euclid(DANCE.len() as i64) as usize],
        beat as f64 * 0.7,
    )
}

/// The mark of a conversation that works: it turns and becomes the next shape.
pub fn running_mark(size: i32) -> gtk4::Widget {
    let (form, angle) = dance(glib::monotonic_time());
    let blob = Blob::new(form, size, size);
    let mut turn = blob.imp().turn.get();
    turn.jump(angle);
    blob.imp().turn.set(turn);
    blob.add_css_class("hc-mark-running");
    let weak = blob.downgrade();
    glib::timeout_add_local(BEAT, move || {
        let Some(blob) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if blob.is_mapped() && motion::animated() {
            let (form, angle) = dance(glib::monotonic_time());
            blob.become_form(form, angle);
        }
        glib::ControlFlow::Continue
    });
    blob.update_property(&[gtk4::accessible::Property::Label(
        &copy::shared().list.running,
    )]);
    blob.upcast()
}

fn signed(form: Form, size: i32, sign: &str, class: &str, says: &str) -> gtk4::Widget {
    let mark = gtk4::Overlay::builder()
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .css_classes([class])
        .build();
    mark.set_child(Some(&Blob::new(form, size, size)));
    mark.add_overlay(
        &gtk4::Label::builder()
            .label(sign)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .can_target(false)
            .css_classes(["hc-mark-sign"])
            .build(),
    );
    mark.update_property(&[gtk4::accessible::Property::Label(says)]);
    mark.upcast()
}

/// The mark of a conversation that waits for its reader.
pub fn question_mark(size: i32) -> gtk4::Widget {
    let says = &copy::shared().turn.needs_input;
    signed(COOKIE9, size, "?", "hc-mark-question", says)
}

/// An answer that did not work.
pub fn failed_mark(size: i32) -> gtk4::Widget {
    let says = &copy::shared().turn.failed;
    signed(Form::Circle, size, "!", "hc-mark-failed", says)
}

/// The mark of a conversation that waits until there is room for it.
pub fn queued_mark() -> gtk4::Widget {
    let dot = gtk4::Box::builder()
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .css_classes(["hc-mark-queued"])
        .build();
    dot.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pill_is_as_wide_and_as_high_as_it_says() {
        let pill = Form::Pill(1.5);
        assert!((pill.radius(0.0) - 1.0).abs() < 1e-9);
        assert!((pill.radius(TAU / 4.0) - 1.5).abs() < 1e-9);
        assert!((pill.radius(TAU * 0.75) - 1.5).abs() < 1e-9);
        for angle in Form::Pill(1.0).sample() {
            assert!((angle - 1.0).abs() < 1e-9, "a circle");
        }
    }

    #[test]
    fn no_shape_leaves_its_box() {
        for form in DANCE.into_iter().chain([COOKIE4, Form::Circle]) {
            for radius in form.sample() {
                assert!(radius > 0.6 && radius <= 1.0 + 1e-9, "{form:?}: {radius}");
            }
        }
    }

    #[test]
    fn a_mark_that_is_built_anew_goes_on_where_it_was() {
        let beat = BEAT.as_micros() as i64;
        assert_eq!(dance(beat * 8 + 5), dance(beat * 9 - 1));
        assert_ne!(dance(beat * 8).0, dance(beat * 9).0);
    }
}
