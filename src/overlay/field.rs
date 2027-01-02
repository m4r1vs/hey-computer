//! What is in the field: the text, the line behind it, and the one button.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::{gdk, glib, pango, prelude::*};
use wayland_shell_daemon::theme::SCOPE;

use super::stage::{FACE, ROUND, SEAT, SIZES};
use crate::copy;
use crate::look::motion::sped_up;
use crate::viewer::composer::ActButton;
use crate::viewer::wave::{Fitting, WaveBar};

/// How long a line rolls.
const ROLL_MS: u32 = sped_up(300) as u32;

#[derive(Clone)]
pub struct Field {
    pub bar: WaveBar,
    pub text: gtk4::TextView,
    pub scroll: gtk4::ScrolledWindow,
    pub line: gtk4::Stack,
    pub hint: gtk4::Label,
    pub button: ActButton,
    says: Rc<RefCell<String>>,
}

impl Field {
    pub fn new() -> Self {
        let bar = WaveBar::new(
            Fitting {
                radius: ROUND,
                face: FACE,
                seat: SEAT,
                button: ROUND,
            },
            7,
        );
        let text = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .accepts_tab(false)
            .css_classes(["hc-ask-text", "hc-size-0"])
            .build();
        text.update_property(&[gtk4::accessible::Property::Label(
            &copy::shared().ask.action,
        )]);
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::External)
            .propagate_natural_height(true)
            .css_classes([SCOPE, "hc-ask"])
            .child(&text)
            .build();
        let line = gtk4::Stack::builder()
            .transition_duration(ROLL_MS)
            .can_target(false)
            .css_classes([SCOPE, "hc-ask"])
            .build();
        let hint = gtk4::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .can_target(false)
            .css_classes([SCOPE, "hc-ask", "hc-ask-hint"])
            .build();
        Self {
            bar,
            text,
            scroll,
            line,
            hint,
            button: ActButton::new(true),
            says: Rc::default(),
        }
    }

    pub fn typed(&self) -> String {
        let buffer = self.text.buffer();
        let (from, to) = buffer.bounds();
        buffer.text(&from, &to, false).to_string()
    }

    pub fn set_text(&self, text: &str) {
        let buffer = self.text.buffer();
        buffer.set_text(text);
        buffer.place_cursor(&buffer.end_iter());
    }

    /// The size of what is typed, of [`SIZES`]. The view adds its own lines up, so what is missing to the
    /// height of a line is put around each.
    pub fn set_size(&self, size: usize) {
        for other in 0..SIZES.len() {
            self.text.remove_css_class(&format!("hc-size-{other}"));
        }
        self.text.add_css_class(&format!("hc-size-{size}"));
        let layout = self.text.create_pango_layout(Some("x"));
        let mut font = layout.context().font_description().unwrap_or_default();
        font.set_absolute_size(SIZES[size].0 * f64::from(pango::SCALE));
        layout.set_font_description(Some(&font));
        let missing = (SIZES[size].1 as i32 - layout.pixel_size().1).max(0);
        self.text.set_pixels_above_lines(missing / 2);
        self.text.set_pixels_below_lines(missing - missing / 2);
        self.text.set_pixels_inside_wrap(missing);
    }

    /// What the line says. `small` is for what happens, and that rolls in.
    pub fn say(&self, words: &str, small: bool) {
        let rolls = small || self.line.has_css_class("hc-small");
        let last = self.says.replace(words.to_string());
        if last == words && small == self.line.has_css_class("hc-small") {
            return;
        }
        // Only the seconds have changed
        let same = |text: &str| text.split(" · ").next().unwrap_or_default().to_string();
        if small
            && same(&last) == same(words)
            && let Some(label) = self.line.visible_child().and_downcast::<gtk4::Label>()
        {
            label.set_label(words);
            return;
        }
        let classes: &[&str] = if small { &["hc-step"] } else { &["hc-quiet"] };
        let label = gtk4::Label::builder()
            .label(words)
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(classes)
            .build();
        if small {
            self.line.add_css_class("hc-small");
        } else {
            self.line.remove_css_class("hc-small");
        }
        let before = self.line.visible_child();
        self.line.add_child(&label);
        self.line.set_transition_type(if rolls {
            gtk4::StackTransitionType::SlideUp
        } else {
            gtk4::StackTransitionType::None
        });
        self.line.set_visible_child(&label);
        // The one that leaves is still seen for as long as they roll
        if let Some(before) = before {
            let line = self.line.clone();
            let gone = std::time::Duration::from_millis(u64::from(ROLL_MS) + 50);
            glib::timeout_add_local_once(gone, move || {
                if before.parent().as_ref() == Some(line.upcast_ref()) {
                    line.remove(&before);
                }
            });
        }
    }

    /// Enter sends. With Shift it is a new line.
    pub fn connect_enter(&self, send: impl Fn() + 'static) {
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, with| {
            let enters = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter);
            if enters && !with.contains(gdk::ModifierType::SHIFT_MASK) {
                send();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.text.add_controller(keys);
    }
}
