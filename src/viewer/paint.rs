//! Fills the outlines of [`crate::look`] with their colors.

use std::cell::RefCell;

use crate::look::Rgba;
use crate::look::bar::{Picture, Walls};
use crate::look::face::Drawn;
use crate::look::path::{Path, Piece};
use gtk4::{gdk, graphene, gsk, prelude::*};

/// More than any face or drop is away from its bar.
const FAR: f32 = 4000.0;

pub fn rgba(color: Rgba) -> gdk::RGBA {
    let [red, green, blue, alpha] = color.0.map(|part| part as f32);
    gdk::RGBA::new(red, green, blue, alpha)
}

fn outline(path: &Path) -> gsk::Path {
    let builder = gsk::PathBuilder::new();
    for piece in &path.0 {
        match piece.map(|part| part as f32) {
            Piece::Move([x, y]) => builder.move_to(x, y),
            Piece::Line([x, y]) => builder.line_to(x, y),
            Piece::Quad([x1, y1], [x2, y2]) => builder.quad_to(x1, y1, x2, y2),
            Piece::Cubic([x1, y1], [x2, y2], [x3, y3]) => {
                builder.cubic_to(x1, y1, x2, y2, x3, y3);
            }
            Piece::Close => builder.close(),
        }
    }
    builder.to_path()
}

fn fill(snapshot: &gtk4::Snapshot, path: &gsk::Path, color: Rgba) {
    if !path.is_empty() {
        snapshot.append_fill(path, gsk::FillRule::Winding, &rgba(color));
    }
}

/// The last outline of the wave. GTK paints nothing again where it gets the same
/// one, and mostly only the face moves.
#[derive(Debug, Default)]
pub struct Kept(RefCell<Option<(Path, gsk::Path)>>);

impl Kept {
    fn outline(&self, path: &Path) -> gsk::Path {
        let mut kept = self.0.borrow_mut();
        if kept.as_ref().is_none_or(|(before, _)| before != path) {
            *kept = Some((path.clone(), outline(path)));
        }
        let (_, outline) = kept.as_ref().expect("just made");
        outline.clone()
    }
}

pub fn face(snapshot: &gtk4::Snapshot, drawn: &Drawn, body: Rgba, eyes: Rgba) {
    fill(snapshot, &outline(&drawn.body), body);
    fill(snapshot, &outline(&drawn.eyes), eyes);
}

/// The outline of a bar. Where an end has given way, its corners reach out.
pub fn walls(walls: &Walls) -> gsk::RoundedRect {
    let Walls {
        width,
        height,
        radius,
        left,
        right,
    } = *walls;
    let corner = |give: f64| graphene::Size::new((radius + give) as f32, radius as f32);
    let bounds = graphene::Rect::new(
        -left as f32,
        0.0,
        (width + left + right) as f32,
        height as f32,
    );
    let (left, right) = (corner(left), corner(right));
    gsk::RoundedRect::new(bounds, left, right, right, left)
}

/// A bar with its wave and its face, from back to front.
pub fn bar(snapshot: &gtk4::Snapshot, picture: &Picture, kept: &Kept) {
    let walls = walls(&picture.walls);
    let wave = kept.outline(&picture.wave);
    snapshot.push_rounded_clip(&walls);
    snapshot.append_color(&rgba(picture.bar), walls.bounds());
    snapshot.pop();
    fill(snapshot, &outline(&picture.drops), picture.drop);
    if let Some(seen) = &picture.face {
        let cut = seen.until.is_finite();
        if cut {
            let until = seen.until as f32;
            snapshot.push_clip(&graphene::Rect::new(-FAR, until - FAR, 3.0 * FAR, FAR));
        }
        face(snapshot, &seen.drawn, seen.body, seen.eyes);
        if cut {
            snapshot.pop();
        }
    }
    snapshot.push_rounded_clip(&walls);
    fill(snapshot, &wave, picture.tone);
    if let Some(flood) = picture.flood {
        let ([x, y], radius) = (flood.middle.map(|at| at as f32), flood.radius as f32);
        let around = graphene::Rect::new(x - radius, y - radius, 2.0 * radius, 2.0 * radius);
        snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(around, radius));
        fill(snapshot, &wave, flood.tone);
        snapshot.pop();
    }
    snapshot.pop();
}
