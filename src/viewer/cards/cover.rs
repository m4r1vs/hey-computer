//! Material Design 3 Expressive [`Cover`] hero renderer for GTK4 widget cards.
//!
//! Supports bundled `assets/scenes/*.webp` weather/time backdrops, async remote
//! HTTPS images, async daemon-stored vault photos, graceful M3 `primary-container`
//! fallback, dark readability scrims, embedded [`Track`] and [`Hours`] vector
//! charts, and bottom key/value figure grids.

use std::rc::Rc;

use gtk4::gdk;
use gtk4::pango;
use gtk4::prelude::*;
use hey_computer::widget::tree::Cover;

use super::{CardEnv, charts, is_safe_image_url, scene_filename};

/// Build a native GTK4 [`Cover`] hero widget (with optional bottom `figures` strip).
pub(crate) fn build_cover(
    env: &Rc<CardEnv>,
    cover: &Cover,
    is_first_in_card: bool,
) -> gtk4::Widget {
    let outer = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .hexpand(true)
        .build();

    let is_track = cover.track.is_some();
    let is_hours = cover.hours.is_some();
    let is_drawn = is_track || is_hours;

    let hero_overlay = gtk4::Overlay::new();
    hero_overlay.add_css_class("hc-card-cover-hero");
    hero_overlay.set_overflow(gtk4::Overflow::Hidden);
    hero_overlay.set_hexpand(true);
    if !is_first_in_card {
        hero_overlay.set_margin_bottom(4);
    }

    let picture = gtk4::Picture::new();
    picture.set_content_fit(gtk4::ContentFit::Cover);
    picture.set_can_shrink(true);
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    picture.set_halign(gtk4::Align::Fill);
    picture.set_valign(gtk4::Align::Fill);
    if !cover.alt.is_empty() {
        picture.set_alternative_text(Some(&cover.alt));
    }

    // Load bundled scene synchronously if present (when no track/hours replaces the photo).
    let mut has_photo = false;
    if !is_drawn && let Some(filename) = cover.scene.and_then(scene_filename) {
        let path = env.assets_dir.join("scenes").join(filename);
        if let Ok(tex) = gdk::Texture::from_filename(&path) {
            picture.set_paintable(Some(&tex));
            has_photo = true;
        }
    }

    let wants_photo = !is_drawn && (has_photo || cover.url.is_some() || cover.stored);
    if wants_photo {
        hero_overlay.add_css_class("hc-cover-has-photo");
    } else if !is_drawn && cover.figure.is_none() {
        hero_overlay.add_css_class("hc-cover-bare");
    }

    // Base child has zero intrinsic size so high-res photos never inflate the
    // hero beyond the content height (and CSS min-height when photo-backed).
    let backdrop = gtk4::Box::builder().hexpand(true).vexpand(true).build();
    hero_overlay.set_child(Some(&backdrop));
    hero_overlay.add_overlay(&picture);

    // Text and embedded visual overlay box — measured by `hero_overlay` so text
    // and embedded `Hours`/`Track` charts are never clipped.
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .hexpand(true)
        .vexpand(true)
        .valign(gtk4::Align::Fill)
        .build();

    let text_stack = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .valign(gtk4::Align::Start)
        .vexpand(false)
        .build();

    let mut photo_labels: Vec<gtk4::Label> = Vec::new();

    if let Some(over) = cover.over.as_deref().filter(|s| !s.is_empty()) {
        let lbl = gtk4::Label::builder()
            .label(over)
            .css_classes(["hc-card-cover-over"])
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .selectable(true)
            .build();
        text_stack.append(&lbl);
        photo_labels.push(lbl);
    }
    if let Some(over_note) = cover.over_note.as_deref().filter(|s| !s.is_empty()) {
        let lbl = gtk4::Label::builder()
            .label(over_note)
            .css_classes(["hc-card-text-note"])
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .selectable(true)
            .build();
        text_stack.append(&lbl);
        photo_labels.push(lbl);
    }
    // One thing is large: the figure, or the title where there is none. Above a
    // drawing they stand side by side, as it needs the height.
    let figure = cover.figure.as_deref().filter(|s| !s.is_empty());
    let beside = gtk4::Box::builder().spacing(16).build();
    let words = if is_drawn && figure.is_some() {
        text_stack.append(&beside);
        gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(3)
            .valign(gtk4::Align::End)
            .margin_bottom(8)
            .build()
    } else {
        text_stack.clone()
    };
    if let Some(figure) = figure {
        let lbl = gtk4::Label::builder()
            .label(figure)
            .css_classes(["hc-card-cover-figure"])
            .xalign(0.0)
            .selectable(true)
            .build();
        if is_drawn {
            beside.append(&lbl);
            beside.append(&words);
        } else {
            text_stack.append(&lbl);
        }
        photo_labels.push(lbl);
    }
    if let Some(title) = cover.title.as_deref().filter(|s| !s.is_empty()) {
        let lbl = gtk4::Label::builder()
            .label(title)
            .css_classes([if figure.is_some() {
                "hc-card-cover-title"
            } else {
                "hc-card-cover-name"
            }])
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .selectable(true)
            .build();
        words.append(&lbl);
        photo_labels.push(lbl);
    }
    if let Some(note) = cover.note.as_deref().filter(|s| !s.is_empty()) {
        let lbl = gtk4::Label::builder()
            .label(note)
            .css_classes(["hc-card-text-body"])
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .selectable(true)
            .build();
        words.append(&lbl);
        photo_labels.push(lbl);
    }

    content.append(&text_stack);

    if let Some(track) = &cover.track {
        let track_widget = charts::build_track(env, track);
        track_widget.set_margin_top(10);
        content.append(&track_widget);
    } else if let Some(hours) = &cover.hours {
        let hours_widget = charts::build_hours(env, hours);
        hours_widget.set_margin_top(10);
        content.append(&hours_widget);
    }

    apply_photo_scrim(&content, &photo_labels, has_photo);
    hero_overlay.add_overlay(&content);
    hero_overlay.set_measure_overlay(&content, true);

    // Kick off async remote or vault-stored photo load when applicable.
    if !is_drawn {
        if let Some(url) = cover.url.as_deref().filter(|u| is_safe_image_url(u)) {
            let pic_c = picture.clone();
            let content_c = content.clone();
            let labels_c = photo_labels.clone();
            (env.callbacks.load_remote_picture)(
                url.to_string(),
                Box::new(move |tex| {
                    if let Some(texture) = tex {
                        pic_c.set_paintable(Some(&texture));
                        apply_photo_scrim(&content_c, &labels_c, true);
                    }
                }),
            );
        } else if cover.stored
            && let Some(turn_id) = env.turn_id
        {
            let pic_c = picture.clone();
            let content_c = content.clone();
            let labels_c = photo_labels.clone();
            (env.callbacks.load_stored_picture)(
                turn_id,
                env.widget_id.clone(),
                env.widget_rev.clone(),
                Box::new(move |tex| {
                    if let Some(texture) = tex {
                        pic_c.set_paintable(Some(&texture));
                        apply_photo_scrim(&content_c, &labels_c, true);
                    }
                }),
            );
        }
    }

    outer.append(&hero_overlay);

    if !cover.figures.is_empty() {
        let cols = cover.figures.len().clamp(1, 4);
        let grid = gtk4::Grid::builder()
            .css_classes(["hc-card-cover-figures"])
            .column_homogeneous(true)
            .column_spacing(14)
            .row_spacing(10)
            .hexpand(true)
            .build();
        for (idx, fig) in cover.figures.iter().enumerate() {
            let cell = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(2)
                .hexpand(true)
                .build();
            cell.append(
                &gtk4::Label::builder()
                    .label(&fig.label)
                    .css_classes(["hc-card-fig-lbl"])
                    .xalign(0.0)
                    .ellipsize(pango::EllipsizeMode::End)
                    .build(),
            );
            let val_row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(4)
                .build();
            val_row.append(
                &gtk4::Label::builder()
                    .label(&fig.value)
                    .css_classes(["hc-card-fig-val"])
                    .xalign(0.0)
                    .selectable(true)
                    .build(),
            );
            if let Some(unit) = fig.unit.as_deref().filter(|u| !u.is_empty()) {
                val_row.append(
                    &gtk4::Label::builder()
                        .label(unit)
                        .css_classes(["hc-card-fig-lbl"])
                        .valign(gtk4::Align::End)
                        .margin_bottom(2)
                        .build(),
                );
            }
            cell.append(&val_row);
            grid.attach(&cell, (idx % cols) as i32, (idx / cols) as i32, 1, 1);
        }
        outer.append(&grid);
    }

    outer.upcast()
}

fn apply_photo_scrim(content: &gtk4::Box, labels: &[gtk4::Label], on_photo: bool) {
    if on_photo {
        content.remove_css_class("hc-card-cover-plain");
        content.add_css_class("hc-card-cover-scrim");
        content.add_css_class("hc-card-cover-on-photo");
        for lbl in labels {
            lbl.add_css_class("hc-card-cover-on-photo");
        }
    } else {
        content.remove_css_class("hc-card-cover-scrim");
        content.remove_css_class("hc-card-cover-on-photo");
        content.add_css_class("hc-card-cover-plain");
        for lbl in labels {
            lbl.remove_css_class("hc-card-cover-on-photo");
        }
    }
}
