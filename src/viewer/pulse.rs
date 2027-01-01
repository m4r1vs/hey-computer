//! Time for widgets that live: a picture when one is due and nothing between.
//!
//! While something small or fast moves, a widget hangs on the frame clock. For
//! all else one timer wakes it when [`Pace`] says so, and at rest there is
//! neither. A widget that is not mapped stands still, and goes on from there.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use gtk4::{glib, prelude::*};
use hey_computer::look::Pace;

/// So much longer than planned a pause may have been. What was asleep for an
/// hour does not go through that hour again.
const LATE: f64 = 0.25;

/// What a widget needs to have a [`Pulse`].
pub trait Lives: IsA<gtk4::Widget> {
    fn pulse(&self) -> &Pulse;
    /// Lets `seconds` pass.
    fn live(&self, seconds: f64);
    fn pace(&self) -> Pace;
}

#[derive(Debug, Default)]
pub struct Pulse {
    last: Cell<i64>,
    planned: Cell<f64>,
    timer: RefCell<Option<glib::SourceId>>,
    frames: RefCell<Option<gtk4::TickCallbackId>>,
    /// Somebody steps the time by hand.
    by_hand: Cell<bool>,
}

/// Catches up with the time that has passed, lets `change` happen, and plans
/// the next picture.
pub fn change<W: Lives, T>(widget: &W, change: impl FnOnce(&W) -> T) -> T {
    catch_up(widget, glib::monotonic_time());
    let out = change(widget);
    plan(widget);
    out
}

/// Whether the next picture is on its way already.
pub fn is_planned<W: Lives>(widget: &W) -> bool {
    let pulse = widget.pulse();
    pulse.timer.borrow().is_some() || pulse.frames.borrow().is_some()
}

/// For `map`.
pub fn start<W: Lives>(widget: &W) {
    let pulse = widget.pulse();
    pulse.last.set(glib::monotonic_time());
    pulse.planned.set(0.0);
    plan(widget);
}

/// For `unmap`.
pub fn stop<W: Lives>(widget: &W) {
    let pulse = widget.pulse();
    if let Some(timer) = pulse.timer.take() {
        timer.remove();
    }
    if let Some(frames) = pulse.frames.take() {
        frames.remove();
    }
}

/// From now on time passes only in [`step`], for pictures that can be repeated.
pub fn by_hand<W: Lives>(widget: &W) {
    widget.pulse().by_hand.set(true);
    stop(widget);
}

pub fn step<W: Lives>(widget: &W, seconds: f64) {
    widget.live(seconds);
    widget.queue_draw();
}

fn catch_up<W: Lives>(widget: &W, now: i64) {
    let pulse = widget.pulse();
    if pulse.by_hand.get() || !widget.is_mapped() {
        return;
    }
    let passed = (now - pulse.last.get()) as f64 / 1e6;
    // The time of a frame is a little before the one a timer sees
    if passed > 0.0 {
        pulse.last.set(now);
        widget.live(passed.min(pulse.planned.get() + LATE));
    }
}

fn plan<W: Lives>(widget: &W) {
    widget.queue_draw();
    let pulse = widget.pulse();
    if pulse.by_hand.get() || !widget.is_mapped() {
        return;
    }
    if let Some(timer) = pulse.timer.take() {
        timer.remove();
    }
    let pace = widget.pace();
    if pace != Pace::EveryFrame
        && let Some(frames) = pulse.frames.take()
    {
        frames.remove();
    }
    match pace {
        Pace::EveryFrame => {
            pulse.planned.set(0.0);
            if pulse.frames.borrow().is_some() {
                return;
            }
            let frames = widget.add_tick_callback(|widget, clock| {
                catch_up(widget, clock.frame_time());
                if widget.pace() == Pace::EveryFrame {
                    widget.queue_draw();
                } else {
                    plan(widget);
                }
                glib::ControlFlow::Continue
            });
            pulse.frames.replace(Some(frames));
        }
        Pace::After(seconds) => {
            let seconds = seconds.max(0.004);
            pulse.planned.set(seconds);
            let weak = widget.downgrade();
            let timer = glib::timeout_add_local_once(Duration::from_secs_f64(seconds), move || {
                if let Some(widget) = weak.upgrade() {
                    widget.pulse().timer.take();
                    catch_up(&widget, glib::monotonic_time());
                    plan(&widget);
                }
            });
            pulse.timer.replace(Some(timer));
        }
        Pace::Never => pulse.planned.set(0.0),
    }
}
