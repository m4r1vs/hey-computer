//! Fills the outlines of [`crate::look`] with their colors.

use crate::look::Rgba;
use crate::look::bar::{Picture, Walls};
use crate::look::face::Drawn;
use crate::look::path::{Path, Piece};
use gtk4::{gdk, graphene, gsk, prelude::*};

/// More than any face or drop is away from its bar.
const FAR: f32 = 4000.0;

/// How a bar is seen that is not at rest in its window.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pose {
    /// Only so much of it is there yet, as it grows out of something else.
    pub body: Option<gsk::RoundedRect>,
    /// A face that is carried goes behind the bar, not in front of it.
    pub behind: bool,
    /// The edge that the face looks over is so far below where the bar was told
    /// it is, because that edge moves.
    pub shift: f64,
}

pub fn rgba(color: Rgba) -> gdk::RGBA {
    let [red, green, blue, alpha] = color.0.map(|part| part as f32);
    gdk::RGBA::new(red, green, blue, alpha)
}

pub fn fill(snapshot: &gtk4::Snapshot, path: &Path, color: Rgba) {
    if path.is_empty() {
        return;
    }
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
    snapshot.append_fill(&builder.to_path(), gsk::FillRule::Winding, &rgba(color));
}

pub fn face(snapshot: &gtk4::Snapshot, drawn: &Drawn, body: Rgba, eyes: Rgba) {
    fill(snapshot, &drawn.body, body);
    fill(snapshot, &drawn.eyes, eyes);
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
pub fn bar(snapshot: &gtk4::Snapshot, picture: &Picture, pose: &Pose) {
    let outline = pose.body.unwrap_or_else(|| walls(&picture.walls));
    let seen = |snapshot: &gtk4::Snapshot| {
        snapshot.save();
        snapshot.translate(&graphene::Point::new(0.0, pose.shift as f32));
        face_of(snapshot, picture);
        snapshot.restore();
    };
    if pose.behind {
        seen(snapshot);
    }
    snapshot.push_rounded_clip(&outline);
    snapshot.append_color(&rgba(picture.bar), outline.bounds());
    snapshot.pop();
    fill(snapshot, &picture.drops, picture.drop);
    if !pose.behind {
        seen(snapshot);
    }
    snapshot.push_rounded_clip(&outline);
    fill(snapshot, &picture.wave, picture.tone);
    if let Some(flood) = picture.flood {
        let ([x, y], radius) = (flood.middle.map(|at| at as f32), flood.radius as f32);
        let around = graphene::Rect::new(x - radius, y - radius, 2.0 * radius, 2.0 * radius);
        snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(around, radius));
        fill(snapshot, &picture.wave, flood.tone);
        snapshot.pop();
    }
    snapshot.pop();
}

fn face_of(snapshot: &gtk4::Snapshot, picture: &Picture) {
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
}
