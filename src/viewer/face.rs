//! Computer's face on its own: beside a card, in an empty view, in a drop.
//!
//! It paints the living face of [`hey_computer::look::face`] as large as the
//! widget is high or wide, whichever is less. Its colors are the CSS variables
//! that [`FaceView::set_colors`] is given as colors, because they glide from one
//! to the next and a style sheet cannot do that here.

use std::cell::{OnceCell, RefCell};

use gtk4::{glib, prelude::*, subclass::prelude::*};
use hey_computer::look::face::{Cue, Face, Idle, Look, Pastime};
use hey_computer::look::path::Affine;
use hey_computer::look::{Mood, Pace, Rgba};

use super::paint;
use super::pulse::{self, Lives, Pulse};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct FaceView {
        pub face: OnceCell<RefCell<Face>>,
        pub pulse: Pulse,
        pub size: std::cell::Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FaceView {
        const NAME: &'static str = "HeyComputerFace";
        type Type = super::FaceView;
        type ParentType = gtk4::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("face");
            class.set_accessible_role(gtk4::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for FaceView {
        fn dispose(&self) {
            pulse::stop(&*self.obj());
        }
    }

    impl WidgetImpl for FaceView {
        fn measure(&self, _: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (self.size.get(), self.size.get(), -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let (width, height) = (f64::from(width), f64::from(height));
            let size = width.min(height).max(1.0);
            self.obj()
                .face()
                .borrow_mut()
                .set_place(width / 2.0, height / 2.0, size);
        }

        fn map(&self) {
            self.parent_map();
            pulse::start(&*self.obj());
        }

        fn unmap(&self) {
            pulse::stop(&*self.obj());
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let face = widget.face().borrow();
            let Some([body, eyes]) = face.colors() else {
                return;
            };
            let (width, height) = (f64::from(widget.width()), f64::from(widget.height()));
            let size = width.min(height);
            let place = Affine::IDENTITY
                .shift(width / 2.0, height / 2.0)
                .scale(size, size);
            paint::face(snapshot, &face.draw(place), body, eyes);
        }
    }
}

glib::wrapper! {
    /// See the head of this file.
    pub struct FaceView(ObjectSubclass<imp::FaceView>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Lives for FaceView {
    fn pulse(&self) -> &Pulse {
        &self.imp().pulse
    }

    fn live(&self, seconds: f64) {
        self.face().borrow_mut().advance(seconds);
    }

    fn pace(&self) -> Pace {
        self.face().borrow().pace()
    }
}

impl FaceView {
    /// `size` pixels wide at least. Faces with different seeds do not blink at
    /// the same time.
    pub fn new(size: i32, seed: u32) -> Self {
        let view: Self = glib::Object::new();
        let face = Face::new(seed, Idle::ALL, reduced(&view));
        let _ = view.imp().face.set(RefCell::new(face));
        view.imp().size.set(size);
        on_reduced(&view, |view, reduced| {
            view.change(|face| face.set_reduced(reduced));
        });
        view
    }

    fn face(&self) -> &RefCell<Face> {
        self.imp().face.get().expect("made in `new`")
    }

    fn change<T>(&self, change: impl FnOnce(&mut Face) -> T) -> T {
        pulse::change(self, |view| change(&mut view.face().borrow_mut()))
    }

    pub fn set_colors(&self, body: Rgba, eyes: Rgba) {
        self.change(|face| face.set_colors(body, eyes));
    }

    pub fn set_mood(&self, mood: Mood) {
        self.change(|face| face.set_mood(mood, Pastime::Auto));
    }

    /// How loud the voice is, from 0 to 1, for a mood that shows it.
    pub fn hear(&self, level: f64) {
        self.change(|face| face.set_level(level));
    }

    /// In the coordinates of this widget. `None` is "at you".
    pub fn look_at(&self, at: Option<Look>) {
        self.change(|face| face.look_at(at));
    }

    /// Without a body there are only its eyes. It grows and shrinks around them.
    pub fn set_body(&self, there: bool) {
        self.change(|face| face.set_body(there));
    }

    pub fn cue(&self, cue: Cue) {
        self.change(|face| face.cue(cue));
    }

    /// It looks at the pointer while that is on `area`, and can be poked there.
    pub fn follow(&self, area: &impl IsA<gtk4::Widget>) {
        follow(self, area, |view, what| {
            view.change(|face| match what {
                Pointer::At(at) => face.pointer(at),
                Pointer::Press(at) => {
                    face.press(at);
                }
                Pointer::Release => face.release(),
            });
        });
    }

    /// Time passes only in [`FaceView::step`] from now on.
    pub fn by_hand(&self) {
        pulse::by_hand(self);
    }

    pub fn step(&self, seconds: f64) {
        pulse::step(self, seconds);
    }
}

/// Whether the desktop wants no motion.
pub fn reduced(widget: &impl IsA<gtk4::Widget>) -> bool {
    !widget.settings().is_gtk_enable_animations()
}

/// Tells when that changes.
pub fn on_reduced<W: IsA<gtk4::Widget>>(widget: &W, then: impl Fn(&W, bool) + 'static) {
    let weak = widget.downgrade();
    let settings = widget.settings();
    let told = settings.connect_gtk_enable_animations_notify(move |settings| {
        if let Some(widget) = weak.upgrade() {
            then(&widget, !settings.is_gtk_enable_animations());
        }
    });
    // The settings live longer than any widget
    let told = RefCell::new(Some(told));
    widget.connect_destroy(move |_| {
        if let Some(told) = told.take() {
            settings.disconnect(told);
        }
    });
}

#[derive(Debug, Clone, Copy)]
pub enum Pointer {
    At(Option<[f64; 2]>),
    Press([f64; 2]),
    Release,
}

/// Reports the pointer on `area` in the coordinates of `widget`.
pub fn follow<W: IsA<gtk4::Widget>>(
    widget: &W,
    area: &impl IsA<gtk4::Widget>,
    tell: impl Fn(&W, Pointer) + Clone + 'static,
) {
    let place = {
        let (weak, area) = (widget.downgrade(), area.downgrade());
        move |x: f64, y: f64| {
            let (widget, area) = (weak.upgrade()?, area.upgrade()?);
            let point = gtk4::graphene::Point::new(x as f32, y as f32);
            let point = area.compute_point(&widget, &point)?;
            Some((widget, [f64::from(point.x()), f64::from(point.y())]))
        }
    };
    let motion = gtk4::EventControllerMotion::new();
    motion.set_propagation_phase(gtk4::PropagationPhase::Capture);
    motion.connect_motion({
        let (place, tell) = (place.clone(), tell.clone());
        move |_, x, y| {
            if let Some((widget, at)) = place(x, y) {
                tell(&widget, Pointer::At(Some(at)));
            }
        }
    });
    motion.connect_leave({
        let (weak, tell) = (widget.downgrade(), tell.clone());
        move |_| {
            if let Some(widget) = weak.upgrade() {
                tell(&widget, Pointer::At(None));
            }
        }
    });
    area.add_controller(motion);
    // It never claims the press: what lies under the face still gets it
    let press = gtk4::GestureClick::new();
    press.connect_pressed({
        let tell = tell.clone();
        move |_, _, x, y| {
            if let Some((widget, at)) = place(x, y) {
                tell(&widget, Pointer::Press(at));
            }
        }
    });
    let weak = widget.downgrade();
    press.connect_end(move |_, _| {
        if let Some(widget) = weak.upgrade() {
            tell(&widget, Pointer::Release);
        }
    });
    area.add_controller(press);
}
