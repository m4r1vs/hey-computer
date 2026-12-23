//! An answer as a tree of nodes, for a client that draws it with its own
//! widgets. The Android app reads it as JSON, so a field renamed here must be
//! renamed in its Kotlin models. The golden file in the app's test resources is
//! what both sides test against:
//!
//! ```sh
//! UPDATE_GOLDEN=1 cargo test -p hc-markdown golden
//! ```

use std::collections::HashMap;

use pulldown_cmark::{CowStr, Event, Tag};
use serde::Serialize;

use crate::disarm::disarm_html;
use crate::highlight::{TokenRun, highlight_lines_cached, strip_final_newline};
use crate::html::is_runnable_lang;
use crate::pieces::{CalloutKind, Piece, pieces};
use crate::plain::inline_text;

/// Everything nested deeper is shown without its container (and is lost if that
/// is a list or a table without its items). The parser has no limit, and
/// whoever walks the tree does so by recursion: a line of a thousand `>` would
/// overflow the stack, which nothing can catch.
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Document {
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Heading {
        level: u8,
        content: Vec<Inline>,
    },
    Paragraph {
        content: Vec<Inline>,
    },
    Rule,
    List {
        /// The first number, or `None` for bullets.
        start: Option<u64>,
        /// No space between the items.
        tight: bool,
        items: Vec<ListItem>,
    },
    Quote {
        blocks: Vec<Block>,
    },
    Callout {
        kind: CalloutKind,
        title: &'static str,
        blocks: Vec<Block>,
    },
    Code {
        lang: String,
        runnable: bool,
        raw: String,
        lines: Vec<Vec<TokenRun>>,
    },
    Table {
        alignments: Vec<Alignment>,
        header: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    /// Display math that is a paragraph of its own.
    Math {
        tex: String,
    },
    /// Stands where the source has it, which need not be at the end.
    Footnote {
        label: String,
        number: usize,
        blocks: Vec<Block>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListItem {
    /// `None` if this is not a task.
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Alignment {
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Inline {
    Text {
        text: String,
    },
    Code {
        text: String,
    },
    Math {
        tex: String,
    },
    /// `$$…$$` with other text in the same paragraph.
    DisplayMath {
        tex: String,
    },
    SoftBreak,
    HardBreak,
    Strong {
        content: Vec<Inline>,
    },
    Emphasis {
        content: Vec<Inline>,
    },
    Strike {
        content: Vec<Inline>,
    },
    Link {
        url: String,
        content: Vec<Inline>,
    },
    Image {
        url: String,
        alt: String,
        remote: bool,
    },
    FootnoteRef {
        label: String,
        number: usize,
    },
}

pub fn parse(markdown: &str) -> Document {
    build(markdown, highlight_lines_cached)
}

type Highlight = fn(&str, &str) -> Vec<Vec<TokenRun>>;

pub(crate) fn build(markdown: &str, highlight: Highlight) -> Document {
    let safe_md = disarm_html(markdown);
    let mut builder = Builder {
        pieces: pieces(&safe_md).into_iter(),
        depth: 0,
        footnotes: HashMap::new(),
        highlight,
    };
    Document {
        blocks: builder.blocks().0,
    }
}

struct Builder<'a> {
    pieces: std::vec::IntoIter<Piece<'a>>,
    depth: usize,
    footnotes: HashMap<CowStr<'a>, usize>,
    highlight: Highlight,
}

impl<'a> Builder<'a> {
    /// The next piece, or `None` at the end of the container being read.
    fn next(&mut self) -> Option<Piece<'a>> {
        loop {
            let piece = self.pieces.next()?;
            match piece {
                Piece::Event(Event::Start(_))
                | Piece::CalloutStart(_)
                | Piece::ImageStart { .. } => {
                    self.depth += 1;
                    if self.depth <= MAX_DEPTH {
                        return Some(piece);
                    }
                }
                Piece::Event(Event::End(_)) | Piece::CalloutEnd => {
                    self.depth -= 1;
                    if self.depth < MAX_DEPTH {
                        return None;
                    }
                }
                _ => return Some(piece),
            }
        }
    }

    /// Go into the next item, row or cell of a list or table, if there is one.
    fn enter_child(&mut self) -> bool {
        while let Some(piece) = self.next() {
            if matches!(piece, Piece::Event(Event::Start(_))) {
                return true;
            }
        }
        false
    }

    /// The blocks of a container, and whether one was an explicit paragraph:
    /// the parser gives the text of a tight list item without one.
    fn blocks(&mut self) -> (Vec<Block>, bool) {
        let mut blocks = Vec::new();
        let mut explicit_paragraph = false;
        let mut bare = Vec::new();
        while let Some(piece) = self.next() {
            explicit_paragraph |= matches!(piece, Piece::Event(Event::Start(Tag::Paragraph)));
            match self.block(piece) {
                Ok(block) => {
                    if !bare.is_empty() {
                        blocks.push(paragraph(std::mem::take(&mut bare)));
                    }
                    blocks.push(block);
                }
                Err(inline) => self.inline(inline, &mut bare),
            }
        }
        if !bare.is_empty() {
            blocks.push(paragraph(bare));
        }
        (blocks, explicit_paragraph)
    }

    /// The block that starts with `piece`, or `piece` back if it is inline.
    fn block(&mut self, piece: Piece<'a>) -> Result<Block, Piece<'a>> {
        Ok(match piece {
            Piece::Event(Event::Start(Tag::Paragraph | Tag::HtmlBlock)) => {
                paragraph(self.inlines())
            }
            Piece::Event(Event::Start(Tag::Heading { level, .. })) => Block::Heading {
                level: level as u8,
                content: self.inlines(),
            },
            Piece::Event(Event::Rule) => Block::Rule,
            Piece::Event(Event::Start(Tag::List(start))) => {
                let mut items = Vec::new();
                let mut tight = true;
                while self.enter_child() {
                    let checked = self.task_state();
                    let (blocks, explicit_paragraph) = self.blocks();
                    tight &= !explicit_paragraph;
                    items.push(ListItem { checked, blocks });
                }
                Block::List {
                    start,
                    tight,
                    items,
                }
            }
            Piece::Event(Event::Start(Tag::BlockQuote(_))) => Block::Quote {
                blocks: self.blocks().0,
            },
            Piece::CalloutStart(kind) => Block::Callout {
                kind,
                title: kind.title(),
                blocks: self.blocks().0,
            },
            Piece::Code { lang, raw } => Block::Code {
                runnable: is_runnable_lang(&lang),
                lines: (self.highlight)(&raw, &lang),
                raw: strip_final_newline(&raw).to_string(),
                lang,
            },
            Piece::Event(Event::Start(Tag::Table(alignments))) => {
                let mut rows = Vec::new();
                while self.enter_child() {
                    let mut cells = Vec::new();
                    while self.enter_child() {
                        cells.push(self.inlines());
                    }
                    rows.push(cells);
                }
                let header = if rows.is_empty() {
                    Vec::new()
                } else {
                    rows.remove(0)
                };
                Block::Table {
                    alignments: alignments.into_iter().map(Alignment::from).collect(),
                    header,
                    rows,
                }
            }
            Piece::Event(Event::Start(Tag::FootnoteDefinition(label))) => Block::Footnote {
                number: self.footnote_number(&label),
                label: label.into_string(),
                blocks: self.blocks().0,
            },
            other => return Err(other),
        })
    }

    fn inlines(&mut self) -> Vec<Inline> {
        let mut out = Vec::new();
        while let Some(piece) = self.next() {
            self.inline(piece, &mut out);
        }
        out
    }

    fn inline(&mut self, piece: Piece<'a>, out: &mut Vec<Inline>) {
        let inline = match piece {
            Piece::Event(Event::Text(text)) => {
                // The parser splits text at every escape and entity.
                if let Some(Inline::Text { text: last }) = out.last_mut() {
                    last.push_str(&text);
                    return;
                }
                Inline::Text {
                    text: text.into_string(),
                }
            }
            Piece::Event(Event::Code(text)) => Inline::Code {
                text: text.into_string(),
            },
            Piece::Math { tex, display } => {
                let tex = tex.trim().to_string();
                if display {
                    Inline::DisplayMath { tex }
                } else {
                    Inline::Math { tex }
                }
            }
            Piece::Event(Event::SoftBreak) => Inline::SoftBreak,
            Piece::Event(Event::HardBreak) => Inline::HardBreak,
            Piece::Event(Event::Start(Tag::Strong)) => Inline::Strong {
                content: self.inlines(),
            },
            Piece::Event(Event::Start(Tag::Emphasis)) => Inline::Emphasis {
                content: self.inlines(),
            },
            Piece::Event(Event::Start(Tag::Strikethrough)) => Inline::Strike {
                content: self.inlines(),
            },
            Piece::Event(Event::Start(Tag::Link { dest_url, .. })) => Inline::Link {
                url: dest_url.into_string(),
                content: self.inlines(),
            },
            Piece::ImageStart { target, .. } => Inline::Image {
                url: target.url,
                alt: inline_text(&self.inlines()),
                remote: target.remote,
            },
            Piece::Event(Event::FootnoteReference(label)) => Inline::FootnoteRef {
                number: self.footnote_number(&label),
                label: label.into_string(),
            },
            // The task marker, which `task_state` has read.
            _ => return,
        };
        out.push(inline);
    }

    /// Whether the item that starts here is a task, and done. In a loose list
    /// the marker is inside the item's first paragraph.
    fn task_state(&self) -> Option<bool> {
        match self.pieces.as_slice() {
            [Piece::Event(Event::TaskListMarker(done)), ..]
            | [
                Piece::Event(Event::Start(Tag::Paragraph)),
                Piece::Event(Event::TaskListMarker(done)),
                ..,
            ] => Some(*done),
            _ => None,
        }
    }

    /// Numbered by first appearance, reference or definition, as `push_html`
    /// does for the desktop.
    fn footnote_number(&mut self, label: &CowStr<'a>) -> usize {
        let next = self.footnotes.len() + 1;
        *self.footnotes.entry(label.clone()).or_insert(next)
    }
}

fn paragraph(mut content: Vec<Inline>) -> Block {
    match content.as_mut_slice() {
        [Inline::DisplayMath { tex }] => Block::Math {
            tex: std::mem::take(tex),
        },
        _ => Block::Paragraph { content },
    }
}

impl From<pulldown_cmark::Alignment> for Alignment {
    fn from(alignment: pulldown_cmark::Alignment) -> Self {
        match alignment {
            pulldown_cmark::Alignment::None => Self::None,
            pulldown_cmark::Alignment::Left => Self::Left,
            pulldown_cmark::Alignment::Center => Self::Center,
            pulldown_cmark::Alignment::Right => Self::Right,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../android/app/src/test/resources/markdown-golden.json"
    );

    /// The app's models are tested against this file, so it must be what the
    /// current code gives.
    #[test]
    fn golden_file_is_current() {
        let document = parse(include_str!("../tests/golden.md"));
        let json = serde_json::to_string_pretty(&document).unwrap() + "\n";
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(GOLDEN, &json).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(GOLDEN).unwrap(),
            json,
            "run `UPDATE_GOLDEN=1 cargo test -p hc-markdown golden`"
        );
    }

    #[test]
    fn a_list_is_loose_if_any_item_has_a_paragraph() {
        let tight = |md: &str| match &parse(md).blocks[..] {
            [Block::List { tight, .. }] => *tight,
            other => panic!("{other:?}"),
        };
        assert!(tight("- a\n- b\n  - c\n"));
        assert!(tight("- a\n- ```\n  x\n  ```\n"));
        assert!(!tight("- a\n\n- b\n"));
        // Only the inner list is loose.
        assert!(tight("- a\n  - b\n\n  - c\n"));
    }

    #[test]
    fn task_state_is_read_in_tight_and_loose_lists() {
        let checked = |md: &str| match &parse(md).blocks[..] {
            [Block::List { items, .. }] => items.iter().map(|i| i.checked).collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            checked("- [ ] a\n  - [x] b\n- [x] c\n- d\n"),
            [Some(false), Some(true), None]
        );
        assert_eq!(checked("- [x] a\n\n- [ ] b\n"), [Some(true), Some(false)]);
    }

    /// On a stack as small as an Android thread's.
    #[test]
    fn deep_nesting_keeps_the_text_and_the_stack() {
        let run = || {
            for open in [">", "- ", "*a ", "["] {
                let md = format!("{}deep\n\nafter\n", open.repeat(5000));
                let document = parse(&md);
                let json = serde_json::to_string(&document).unwrap();
                assert!(json.contains("deep"), "{open}");
                assert!(json.ends_with(
                    r#"{"type":"paragraph","content":[{"type":"text","text":"after"}]}]}"#
                ));
            }
        };
        std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(run)
            .unwrap()
            .join()
            .unwrap();
    }
}
