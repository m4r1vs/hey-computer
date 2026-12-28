//! Reads the assistant's Markdown, once, for every place that shows it: HTML
//! for the desktop viewers and exports, a tree of nodes for the Android app,
//! and plain text for a notification.
//!
//! It is a crate of its own because the main one cannot be built for Android.
//! So: no I/O, no async, and no dependency that compiles C.
//!
//! An answer is first made harmless ([`disarm`]), then read into the pieces
//! that all outputs share (`pieces`), and only then written as HTML (`html`)
//! or built into a [`Document`] (`tree`). Its `::widget[…]` lines are slots,
//! [`claim_slots`] says which widget goes into which, and [`without_slots`]
//! leaves them out. A long answer is cut into several segments (`split`).

mod details;
pub mod disarm;
mod export_text;
pub mod highlight;
mod html;
#[cfg(feature = "math")]
mod math;
mod mathml;
mod pieces;
mod plain;
mod slots;
mod split;
mod tokens;
mod tree;

pub use export_text::{collapse_plain_text, markdown_to_plain_text};
pub use html::{
    CodeHighlightCache, RenderedAnswer, Segment, render_answer, render_markdown,
    render_markdown_cached, render_markdown_for_export,
};
#[cfg(feature = "math")]
pub use math::{MathItem, MathLayout, layout_math};
pub use pieces::{CalloutKind, without_unfinished_slot};
pub use plain::plain_text;
pub use slots::{SlotClaims, claim_slots, without_slots};
pub use split::{BlockKind, OpenHeading};
pub use tree::{Alignment, Block, Document, Inline, ListItem, parse};
