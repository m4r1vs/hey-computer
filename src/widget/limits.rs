//! How large a card may be.
//!
//! A tree that Computer writes is refused when it is over a limit, with the
//! reason, so that it can write a smaller one. A built-in kind is expanded
//! from data that is stored already and cannot be refused any more: there the
//! same limits cut. What is cut is said on the card ("+3 more") and is left
//! out of every action, because nobody saw it.

/// A name has at most this many segments, joined by `.`.
pub const NAME_SEGMENTS: usize = 3;
/// Of `a-z`, `0-9` and `_`.
pub const NAME_SEGMENT_CHARS: usize = 24;

/// Labels of controls, `meta`, badges, options, units, a `count`'s label.
pub const LABEL_CHARS: usize = 120;
/// Titles of the card, a section, an item and a disclosure.
pub const TITLE_CHARS: usize = 240;
pub const SUBTITLE_CHARS: usize = 600;
/// `text`, what a field holds, an image's `alt`, the text of an action of a
/// built-in kind.
pub const TEXT_CHARS: usize = 2_000;
pub const URL_CHARS: usize = 2_000;
pub const GROUP_CHARS: usize = 64;
pub const LANG_CHARS: usize = 32;

/// Elements below each other, the card not counted.
pub const DEPTH: usize = 8;
pub const OPTIONS: usize = 12;
/// `(max - min) / step` of a slider.
pub const SLIDER_STEPS: i64 = 1_000;

/// The JSON of a tree that Computer writes.
pub const AUTHORED_BYTES: usize = 24 * 1024;
pub const AUTHORED_NODES: usize = 250;
/// Controls with a name, items that can be ticked included.
pub const AUTHORED_NAMED: usize = 32;
/// Lines of all its `code` and `diff` together. Their characters are held
/// by [`AUTHORED_BYTES`]. Coloring is what reading such a card costs, on
/// every read: 73 µs for a line of Rust when it was measured.
pub const AUTHORED_CODE_LINES: usize = 200;
/// The text of an action. It is read in the composer before it is sent.
pub const AUTHORED_ACTION_CHARS: usize = 600;
/// Its lines, empty ones as well: the composer shows no more at once, and the
/// rest would be out of sight.
pub const AUTHORED_ACTION_LINES: usize = 8;

/// What a built-in kind expands to at most.
pub const EXPANDED_NODES: usize = 1_000;
pub const EXPANDED_NAMED: usize = 160;
/// Of all its code together, which the built-in kinds show uncolored. A
/// change to memory has no limit of its own, and one that the card cannot
/// show cannot be approved. So these take a memory file at the largest size
/// it can be set to, and all of what replaces it: always by characters, and
/// by lines as long as a line has 33 characters or more on average.
pub const EXPANDED_CODE_LINES: usize = 2_000;
pub const EXPANDED_CODE_CHARS: usize = 72_000;
const _: () = assert!(EXPANDED_CODE_CHARS >= 2 * crate::config::MAX_MEMORY_MAX_CHARS);

/// Of the colored runs of all code of a card together. Code that would take
/// more is shown without color: every character can be made a run of its
/// own, and a card is sent whenever it is read. Usual code has five to ten
/// runs a line.
pub const CODE_RUNS: usize = 4_000;

/// Of the work of coloring all code of a card, as the sum of the squares of
/// the lines' lengths. A grammar can take time that grows like that: 20 KB of
/// `[` on one line of Nix took three seconds, and 24 KB of `a` as TSX in
/// lines of 400 two. 200 lines of 70 characters fit.
pub const CODE_WORK: usize = 1_000_000;

/// What every host shows whole on one line, in letters: a button with a shape
/// on a narrow card, `meta` on a phone. In a card that Computer wrote, a wider
/// label does not say for sure what is sent (`super::sight`, which also says
/// how wide a character is).
pub const ONE_LINE_WIDTH: usize = 30;
/// The same for the label of any other button, which takes several lines.
pub const SEEN_LABEL_WIDTH: usize = 80;
/// How much of the name of a link's host is shown.
pub const SEEN_HOST_CHARS: usize = 40;

/// How many problems a refusal lists.
pub const PROBLEMS: usize = 8;
