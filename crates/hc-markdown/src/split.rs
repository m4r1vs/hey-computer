//! Where a long run of Markdown is cut into several segments.
//!
//! The macOS app draws each segment in a web view of its own, and WebKit paints
//! the whole of a view, however little of it is visible: some 28 MB for 1,000
//! points. So a long answer has to come in parts.
//!
//! A cut depends only on the blocks before it. While an answer is written, the
//! parts that are complete therefore stay as they are, and only the last one is
//! drawn again. That needs heights that a later definition of a link or footnote
//! does not change, so they are taken from a reading without references
//! ([`crate::pieces::pieces_without_references`]). They also depend on nothing
//! that only the client knows, like the width of the window: they are estimates
//! for a column of 720 points in the style of `assets/viewer.css`.

use pulldown_cmark::Event;

use crate::pieces::Piece;
use crate::plain::inline_text;
use crate::tree::{Block, Inline};

/// From here on the next heading starts a new part.
const CUT_AT_HEADING: usize = 2_000;
/// From here on any block does. Neither cuts right behind a heading.
const CUT_AT_BLOCK: usize = 3_000;

/// Characters in a line of text, and its height.
const COLUMNS: usize = 100;
const LINE: usize = 30;
/// The space below a paragraph.
const GAP: usize = 16;

/// Characters of a heading that [`OpenHeading`] keeps. Every part below has it.
const HEADING_TEXT: usize = 200;

/// What kind of block stands somewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Heading,
    Paragraph,
    Rule,
    List,
    Quote,
    Callout,
    Details,
    Code,
    Table,
    Math,
    Footnote,
}

/// A heading whose section is not over yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenHeading {
    pub level: u8,
    /// Its first 200 characters.
    pub text: String,
}

/// The blocks of `source` at the top level, by index, that start a new part.
/// `measured` are the same blocks without references.
pub(crate) fn cuts(source: &str, blocks: &[Block], measured: &[Block]) -> Vec<usize> {
    // Both read the same source. Heights that may change are better than those
    // of other blocks.
    debug_assert_eq!(blocks.len(), measured.len());
    let measured = if measured.len() == blocks.len() {
        measured
    } else {
        blocks
    };
    let mut cuts = Vec::new();
    let mut height = 0;
    let mut after_heading = false;
    for (index, block) in blocks.iter().enumerate() {
        let Some(kind) = kind(block) else {
            // A slot ends the part anyway.
            height = 0;
            after_heading = false;
            continue;
        };
        let is_heading = kind == BlockKind::Heading;
        let may_change = index + 1 == blocks.len() && may_change(block, source);
        let enough = match kind {
            // Which it may turn out not to be.
            BlockKind::Heading if !may_change => CUT_AT_HEADING,
            BlockKind::Paragraph if may_change => usize::MAX,
            _ => CUT_AT_BLOCK,
        };
        if height >= enough && !after_heading {
            cuts.push(index);
            height = 0;
        }
        height += block_height(&measured[index], COLUMNS);
        after_heading = is_heading;
    }
    cuts
}

/// Whether the last line of `source` may make the last block another one with its
/// next characters. A cut before that block would come and go.
///
/// `-` below a paragraph makes it a heading, until more follows and it is a list
/// or a table, and `#` is a heading until it is `#1`. `|` goes on with a table and
/// `12` with a list. `[1]:` is about to be a definition, whose address may stand on
/// the next line.
fn may_change(block: &Block, source: &str) -> bool {
    let source = source.strip_suffix('\n').unwrap_or(source);
    let line = source.rsplit('\n').next().unwrap_or("").trim();
    let is_only = |of: fn(char) -> bool| !line.is_empty() && line.chars().all(of);
    match block {
        Block::Heading { .. } => is_only(|c| matches!(c, '-' | '=' | '#')),
        Block::Paragraph { content } => {
            // The line can be a definition behind it, which is no block.
            let text = inline_text(content);
            let label = line.split_inclusive(']').next().unwrap_or("");
            let rest = &line[label.len()..];
            // Defined before, it is a link already.
            let shown = match content.first() {
                Some(Inline::Link { .. }) => label.trim_matches(['[', ']']),
                _ => label,
            };
            let is_label = label.starts_with('[')
                && text.starts_with(shown)
                && (rest.is_empty() || rest.starts_with(':'));
            let is_row_or_item =
                is_only(|c| c == '|' || c == ' ') || is_only(|c| c.is_ascii_digit());
            is_label || is_row_or_item && text == line
        }
        _ => false,
    }
}

/// `None` for a widget slot.
pub(crate) fn kind(block: &Block) -> Option<BlockKind> {
    Some(match block {
        Block::Heading { .. } => BlockKind::Heading,
        Block::Paragraph { .. } => BlockKind::Paragraph,
        Block::Rule => BlockKind::Rule,
        Block::List { .. } => BlockKind::List,
        Block::Quote { .. } => BlockKind::Quote,
        Block::Callout { .. } => BlockKind::Callout,
        Block::Details { .. } => BlockKind::Details,
        Block::Code { .. } => BlockKind::Code,
        Block::Table { .. } => BlockKind::Table,
        Block::Math { .. } => BlockKind::Math,
        Block::Footnote { .. } => BlockKind::Footnote,
        Block::WidgetSlot { .. } => return None,
    })
}

/// Goes on to the next block: which headings are open after `block`.
pub(crate) fn pass(open: &mut Vec<OpenHeading>, block: &Block) {
    if let Block::Heading { level, content } = block {
        open.retain(|heading| heading.level < *level);
        open.push(OpenHeading {
            level: *level,
            text: inline_text(content).chars().take(HEADING_TEXT).collect(),
        });
    }
}

/// The headings whose sections a part goes on with that starts with `block`: a
/// heading ends those of its level and below.
pub(crate) fn open_at(open: &[OpenHeading], block: Option<&Block>) -> Vec<OpenHeading> {
    let level = match block {
        Some(Block::Heading { level, .. }) => *level,
        _ => u8::MAX,
    };
    let goes_on = open.iter().filter(|heading| heading.level < level);
    goes_on.cloned().collect()
}

/// The piece each block of the top level starts with.
pub(crate) fn block_starts(pieces: &[Piece<'_>]) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut depth = 0usize;
    for (index, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Event(Event::Start(_))
            | Piece::CalloutStart(_)
            | Piece::DetailsStart { .. }
            | Piece::ImageStart { .. } => {
                if depth == 0 {
                    starts.push(index);
                }
                depth += 1;
            }
            Piece::Event(Event::End(_)) | Piece::CalloutEnd | Piece::DetailsEnd => {
                depth = depth.saturating_sub(1);
            }
            Piece::Event(Event::Rule) | Piece::Code { .. } | Piece::WidgetSlot { .. }
                if depth == 0 =>
            {
                starts.push(index);
            }
            _ => {}
        }
    }
    starts
}

fn blocks_height(blocks: &[Block], columns: usize) -> usize {
    blocks
        .iter()
        .map(|block| block_height(block, columns))
        .sum()
}

fn block_height(block: &Block, columns: usize) -> usize {
    match block {
        Block::Heading { level, content } => {
            let (line, space, columns) = match level {
                1 => (32, 48, columns * 5 / 8),
                2 => (25, 38, columns * 4 / 5),
                _ => (21, 30, columns),
            };
            lines(&all_text(content), columns) * line + space
        }
        Block::Paragraph { content } => text_height(content, columns) + GAP,
        Block::Rule => 60,
        Block::List { items, .. } => {
            let item_height = |blocks: &[Block]| {
                let height = blocks_height(blocks, columns.saturating_sub(4));
                height.saturating_sub(GAP).max(LINE) + 6
            };
            let items = items.iter().map(|item| item_height(&item.blocks));
            items.sum::<usize>() + GAP
        }
        Block::Quote { blocks } => blocks_height(blocks, columns.saturating_sub(5)) + 20,
        Block::Callout { blocks, .. } => blocks_height(blocks, columns) * 5 / 6 + 55,
        Block::Details { open, blocks, .. } => {
            let inside = if *open {
                blocks_height(blocks, columns.saturating_sub(5))
            } else {
                0
            };
            inside + 70
        }
        Block::Code { raw, .. } => raw.lines().count().max(1) * 22 + 50,
        Block::Table { header, rows, .. } => {
            // Its columns are as wide as they need to be.
            let columns = (columns * 8 / 7).saturating_sub(header.len() * 4);
            let row_height = |row: &Vec<Vec<Inline>>| {
                let text: String = row.iter().map(|cell| all_text(cell)).collect();
                lines(&text, columns) * 22 + 17
            };
            rows.iter().map(row_height).sum::<usize>() + 75
        }
        Block::Math { tex } => math_height(tex),
        Block::Footnote { blocks, .. } => blocks_height(blocks, columns) + LINE,
        Block::WidgetSlot { .. } => 0,
    }
}

fn math_height(tex: &str) -> usize {
    tex.matches("\\\\").count() * 24 + 90
}

/// The lines of a paragraph, with the images and the display math in it, which
/// stand on lines of their own.
fn text_height(content: &[Inline], columns: usize) -> usize {
    let mut text = String::new();
    let mut height = 0;
    add_text(content, columns, &mut text, &mut height);
    if !text.trim().is_empty() || height == 0 {
        height += lines(&text, columns) * LINE;
    }
    height
}

/// What stands in one line anyway.
fn all_text(content: &[Inline]) -> String {
    let mut text = String::new();
    add_text(content, usize::MAX, &mut text, &mut 0);
    text
}

fn add_text(content: &[Inline], columns: usize, text: &mut String, height: &mut usize) {
    for inline in content {
        match inline {
            Inline::Text { text: more } | Inline::Code { text: more } => text.push_str(more),
            Inline::Math { tex } => text.push_str(tex),
            Inline::SoftBreak => text.push(' '),
            Inline::HardBreak => text.push('\n'),
            Inline::DisplayMath { tex } => {
                if !text.trim().is_empty() {
                    *height += lines(text, columns) * LINE;
                }
                text.clear();
                *height += math_height(tex);
            }
            Inline::Strong { content }
            | Inline::Emphasis { content }
            | Inline::Strike { content }
            | Inline::Link { content, .. } => add_text(content, columns, text, height),
            Inline::Image { alt, .. } => {
                text.push_str(alt);
                *height += 400;
            }
            // As wide as it is while the note is not defined yet.
            Inline::FootnoteRef { label, .. } => {
                text.push_str("[^");
                text.push_str(label);
                text.push(']');
            }
        }
    }
}

fn lines(text: &str, columns: usize) -> usize {
    let columns = columns.max(8);
    text.split('\n')
        .map(|line| {
            line.chars()
                .map(width)
                .sum::<usize>()
                .div_ceil(columns)
                .max(1)
        })
        .sum()
}

/// In columns: Chinese, Japanese, Korean and emoji are about twice as wide.
fn width(c: char) -> usize {
    match c as u32 {
        0x1100..=0x115F
        | 0x2E80..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60
        | 0x1F300..=0x1FAFF
        | 0x20000..=0x3FFFF => 2,
        _ => 1,
    }
}
