//! The bar of a composer as a widget: [`crate::look::bar`] with its wave
//! and the face that sits behind its edge.
//!
//! It is the lowest layer of a `gtk4::Overlay`, and the text and the buttons lie
//! on top of it. It paints outside of itself: the face and the drops go about
//! one face and a half above its upper edge. So nothing around it may clip
//! (`overflow: hidden`), and what follows it in the same box must not cover it.

use std::cell::{Cell, OnceCell, RefCell};

use crate::look::Pace;
use crate::look::bar::{Bar, Carried, Phase, Shape, State, Tones};
use crate::look::face::Look;
use gtk4::{glib, prelude::*, subclass::prelude::*};

use super::paint::{self, Pose};
use super::pulse::{self, Lives, Pulse};

/// What of its [`Shape`] does not follow from the size of the widget.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fitting {
    /// Of the corners. Never more than half the height.
    pub radius: f64,
    /// The width of the face.
    pub face: f64,
    /// From the left edge to its middle.
    pub seat: f64,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct WaveBar {
        pub bar: OnceCell<RefCell<Bar>>,
        pub pulse: Pulse,
        pub pose: Cell<Pose>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for WaveBar {
        const NAME: &'static str = "HeyComputerWaveBar";
        type Type = super::WaveBar;
        type ParentType = gtk4::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("wavebar");
            class.set_accessible_role(gtk4::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for WaveBar {
        fn dispose(&self) {
            pulse::stop(&*self.obj());
        }
    }

    impl WidgetImpl for WaveBar {
        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let widget = self.obj();
            let mut bar = widget.bar().borrow_mut();
            let shape = Shape {
                width: f64::from(width.max(1)),
                height: f64::from(height.max(1)),
                ..bar.shape()
            };
            bar.set_shape(shape);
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
            if let Some(picture) = self.obj().bar().borrow().picture() {
                paint::bar(snapshot, &picture, &self.pose.get());
            }
        }
    }
}

glib::wrapper! {
    /// See the head of this file.
    pub struct WaveBar(ObjectSubclass<imp::WaveBar>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Lives for WaveBar {
    fn pulse(&self) -> &Pulse {
        &self.imp().pulse
    }

    fn live(&self, seconds: f64) {
        self.bar().borrow_mut().advance(seconds);
    }

    fn pace(&self) -> Pace {
        self.bar().borrow().pace()
    }
}

impl WaveBar {
    /// It takes the size it is given. Bars with different seeds do not blink at
    /// the same time.
    pub fn new(fitting: Fitting, seed: u32) -> Self {
        let widget: Self = glib::Object::new();
        let shape = Shape {
            width: 400.0,
            height: 80.0,
            radius: fitting.radius,
            face: fitting.face,
            seat: fitting.seat,
        };
        let bar = Bar::new(shape, seed, reduced(&widget));
        let _ = widget.imp().bar.set(RefCell::new(bar));
        on_reduced(&widget, |widget, reduced| {
            widget.change(|bar| bar.set_reduced(reduced));
        });
        widget
    }

    fn bar(&self) -> &RefCell<Bar> {
        self.imp().bar.get().expect("made in `new`")
    }

    fn change<T>(&self, change: impl FnOnce(&mut Bar) -> T) -> T {
        pulse::change(self, |widget| change(&mut widget.bar().borrow_mut()))
    }

    pub fn set_tones(&self, tones: Tones) {
        self.change(|bar| bar.set_tones(tones));
    }

    pub fn set_state(&self, state: State) {
        if self.bar().borrow().state() == state {
            return;
        }
        self.change(|bar| bar.set_state(state));
    }

    /// While its window does not have the focus, a face at rest holds still.
    pub fn set_away(&self, away: bool) {
        self.change(|bar| bar.set_away(away));
    }

    /// A step of the running turn.
    pub fn step(&self) {
        self.change(Bar::step);
    }

    /// What the face looks at in the states typing, question and answer.
    pub fn look_at(&self, state: State, look: Option<Look>) {
        self.change(|bar| bar.set_look(state, look));
    }

    /// Something else moves the face, or `None` leaves it to the bar again.
    pub fn carry(&self, carried: Option<Carried>) {
        self.change(|bar| bar.carry(carried));
    }

    /// The face comes down on its seat, from a place relative to it and with a
    /// speed in pixels per second.
    pub fn land(&self, above: f64, speed: f64) {
        self.change(|bar| bar.land(above, speed));
    }

    /// For an owner that moves the bar itself and knows when it has to be painted.
    pub fn set_pose(&self, pose: Pose) {
        self.imp().pose.set(pose);
        self.queue_draw();
    }

    pub fn phase(&self) -> Phase {
        self.bar().borrow().phase()
    }

    /// The face looks at the pointer while that is on `area`, and can be poked
    /// there. The area must reach above the bar, where the face is.
    pub fn follow(&self, area: &impl IsA<gtk4::Widget>) {
        follow(self, area, |widget, what| {
            widget.change(|bar| match what {
                Pointer::At(at) => bar.face.pointer(at),
                Pointer::Press(at) => {
                    bar.face.press(at);
                }
                Pointer::Release => bar.face.release(),
            });
        });
    }
}

/// Whether the desktop wants no motion.
fn reduced(widget: &impl IsA<gtk4::Widget>) -> bool {
    !widget.settings().is_gtk_enable_animations()
}

/// Tells when that changes.
fn on_reduced<W: IsA<gtk4::Widget>>(widget: &W, then: impl Fn(&W, bool) + 'static) {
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
enum Pointer {
    At(Option<[f64; 2]>),
    Press([f64; 2]),
    Release,
}

/// Reports the pointer on `area` in the coordinates of `widget`.
fn follow<W: IsA<gtk4::Widget>>(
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
