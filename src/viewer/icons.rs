//! The signs on the app's own buttons: paths of the Material icons, drawn in
//! the CSS `color`. An icon theme or an icon font would have to be installed,
//! and looks different on every desktop.

use std::cell::Cell;

use gtk4::{glib, graphene, gsk, prelude::*, subclass::prelude::*};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sign {
    #[default]
    Chat,
    Search,
    More,
    Volume,
    Stop,
}

impl Sign {
    /// In a square of 24.
    fn path(self) -> &'static str {
        match self {
            Self::Chat => {
                "M20 2H4c-1.1 0-2 .9-2 2v18l4-4h14c1.1 0 2-.9 2-2V4c0-1.1-.9-2-2-2zm0 14H5.17L4 17.17V4h16v12z"
            }
            Self::Search => {
                "M15.5 14h-.79l-.28-.27C15.41 12.59 16 11.11 16 9.5 16 5.91 13.09 3 9.5 3S3 5.91 3 9.5 5.91 16 9.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z"
            }
            Self::More => {
                "M12 8c1.1 0 2-.9 2-2s-.9-2-2-2-2 .9-2 2 .9 2 2 2zm0 2c-1.1 0-2 .9-2 2s.9 2 2 2 2-.9 2-2-.9-2-2-2zm0 6c-1.1 0-2 .9-2 2s.9 2 2 2 2-.9 2-2-.9-2-2-2z"
            }
            Self::Volume => {
                "M3 9v6h4l5 5V4L7 9H3zm13.5 3c0-1.77-1.02-3.29-2.5-4.03v8.05c1.48-.73 2.5-2.25 2.5-4.02zM14 3.23v2.06c2.89.86 5 3.54 5 6.71s-2.11 5.85-5 6.71v2.06c4.01-.91 7-4.49 7-8.77s-2.99-7.86-7-8.77z"
            }
            Self::Stop => {
                "M8 6h8c1.1 0 2 .9 2 2v8c0 1.1-.9 2-2 2H8c-1.1 0-2-.9-2-2V8c0-1.1.9-2 2-2z"
            }
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SignIcon {
        pub sign: Cell<Sign>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SignIcon {
        const NAME: &'static str = "HeyComputerSign";
        type Type = super::SignIcon;
        type ParentType = gtk4::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("sign");
        }
    }

    impl ObjectImpl for SignIcon {}

    impl WidgetImpl for SignIcon {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let Ok(path) = gsk::Path::parse(self.sign.get().path()) else {
                return;
            };
            let (wide, high) = (widget.width() as f32, widget.height() as f32);
            let side = wide.min(high);
            snapshot.translate(&graphene::Point::new(
                (wide - side) / 2.0,
                (high - side) / 2.0,
            ));
            snapshot.scale(side / 24.0, side / 24.0);
            snapshot.append_fill(&path, gsk::FillRule::Winding, &widget.color());
        }
    }
}

glib::wrapper! {
    pub struct SignIcon(ObjectSubclass<imp::SignIcon>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl SignIcon {
    pub fn new(sign: Sign, size: i32) -> Self {
        let icon: Self = glib::Object::new();
        icon.imp().sign.set(sign);
        icon.set_size_request(size, size);
        icon.set_halign(gtk4::Align::Center);
        icon.set_valign(gtk4::Align::Center);
        icon.set_can_target(false);
        icon
    }

    pub fn set_sign(&self, sign: Sign) {
        if self.imp().sign.replace(sign) != sign {
            self.queue_draw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sign_is_a_path() {
        for sign in [
            Sign::Chat,
            Sign::Search,
            Sign::More,
            Sign::Volume,
            Sign::Stop,
        ] {
            assert!(gsk::Path::parse(sign.path()).is_ok(), "{sign:?}");
        }
    }
}
