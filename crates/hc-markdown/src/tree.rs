//! An answer as a tree of nodes, for a client that draws it with its own
//! widgets. The Android app reads it as JSON, so a field renamed here must be
//! renamed in its Kotlin models. The golden file in the app's test resources is
//! what both sides test against:
//!
//! ```sh
//! UPDATE_GOLDEN=1 cargo test -p hc-markdown golden
//! ```

use std::collections::HashMap;

use pulldown_cmark::{CowStr, Event, Tag, TagEnd};
use serde::Serialize;

use crate::highlight::{TokenRun, highlight_lines_cached, strip_final_newline};
use crate::pieces::{CalloutKind, Piece, pieces, prepare};
use crate::plain::inline_text;

/// What is nested deeper keeps its text but not its containers. The parser has
/// no limit, and whoever walks the tree does so by recursion: a line of a
/// thousand `>` would overflow the stack, which nothing can catch.
const MAX_DEPTH: usize = 32;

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
    Details {
        /// Whether it starts unfolded.
        open: bool,
        summary: Vec<Inline>,
        blocks: Vec<Block>,
    },
    Code {
        lang: String,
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
    /// The place for a widget, only ever at the top level. [`crate::claim_slots`]
    /// says which one goes there.
    WidgetSlot {
        target: String,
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
        /// Only for `https`, since the app loads nothing else. A local file is
        /// on the machine that answered.
        url: Option<String>,
        alt: String,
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
    build_pieces(pieces(&prepare(markdown)), highlight)
}

pub(crate) fn build_pieces(pieces: Vec<Piece<'_>>, highlight: Highlight) -> Document {
    let mut builder = Builder {
        pieces: pieces.into_iter(),
        open: Vec::new(),
        footnotes: HashMap::new(),
        highlight,
    };
    Document {
        blocks: builder.blocks().0,
    }
}

struct Builder<'a> {
    pieces: std::vec::IntoIter<Piece<'a>>,
    /// The containers around the current piece, and whether each is kept.
    open: Vec<bool>,
    footnotes: HashMap<CowStr<'a>, usize>,
    highlight: Highlight,
}

impl<'a> Builder<'a> {
    /// The next piece, or `None` at the end of the container being read.
    fn next(&mut self) -> Option<Piece<'a>> {
        loop {
            let piece = self.pieces.next()?;
            match &piece {
                Piece::Event(Event::Start(_))
                | Piece::CalloutStart(_)
                | Piece::DetailsStart { .. }
                | Piece::ImageStart { .. } => {
                    // A list or table goes together with its items or cells.
                    let levels = match &piece {
                        Piece::Event(Event::Start(Tag::List(_))) => 2,
                        Piece::Event(Event::Start(Tag::Table(_))) => 3,
                        _ => 1,
                    };
                    let kept =
                        self.open.last() != Some(&false) && self.open.len() + levels <= MAX_DEPTH;
                    self.open.push(kept);
                    if kept {
                        return Some(piece);
                    }
                }
                Piece::Event(Event::End(end)) => {
                    if self.open.pop() == Some(true) {
                        return None;
                    }
                    if matches!(end, TagEnd::Paragraph | TagEnd::Item | TagEnd::TableCell) {
                        return Some(Piece::Event(Event::SoftBreak));
                    }
                }
                // The blocks come after it, at the same level.
                Piece::SummaryEnd => {
                    return (self.open.last() != Some(&true))
                        .then_some(Piece::Event(Event::SoftBreak));
                }
                Piece::CalloutEnd | Piece::DetailsEnd => {
                    if self.open.pop() == Some(true) {
                        return None;
                    }
                }
                _ => return Some(piece),
            }
        }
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
                while self.next().is_some() {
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
            Piece::DetailsStart { open } => Block::Details {
                open,
                summary: self.inlines(),
                blocks: self.blocks().0,
            },
            Piece::Code { lang, raw } => Block::Code {
                lines: (self.highlight)(&raw, &lang),
                raw: strip_final_newline(&raw).to_string(),
                lang,
            },
            Piece::Event(Event::Start(Tag::Table(alignments))) => {
                let mut rows = Vec::new();
                while self.next().is_some() {
                    let mut cells = Vec::new();
                    while self.next().is_some() {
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
            Piece::WidgetSlot { target, .. } => Block::WidgetSlot { target },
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
                // `disarm_html` has spelt every `<` as `\lt `, for the web views.
                let tex = tex.trim().replace("\\lt ", "<");
                if display {
                    Inline::DisplayMath { tex }
                } else {
                    Inline::Math { tex }
                }
            }
            // Flattened containers leave many in a row.
            Piece::Event(Event::SoftBreak)
                if matches!(out.last(), None | Some(Inline::SoftBreak)) =>
            {
                return;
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
            Piece::Event(Event::Start(Tag::Link { dest_url, .. })) => {
                let content = self.inlines();
                match refused_image_alt(&dest_url, &content) {
                    Some(alt) => Inline::Image { url: None, alt },
                    None => Inline::Link {
                        url: dest_url.into_string(),
                        content,
                    },
                }
            }
            Piece::ImageStart { target, .. } => Inline::Image {
                url: has_scheme(&target.url, &["https"]).then_some(target.url),
                alt: inline_text(&self.inlines()),
            },
            Piece::RefusedImage { alt } => Inline::Image { url: None, alt },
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

/// `disarm_html` has turned `![alt](javascript:…)` into `[image: alt](…)`, which
/// the desktop shows as that link. Here it is an image that cannot be shown,
/// unless the address is one that opens: then it can be the author's own link.
fn refused_image_alt(url: &str, content: &[Inline]) -> Option<String> {
    if has_scheme(url, &["http", "https", "mailto"]) {
        return None;
    }
    let text = inline_text(content);
    text.strip_prefix("image: ").map(str::to_string)
}

fn has_scheme(url: &str, schemes: &[&str]) -> bool {
    url.split_once(':')
        .is_some_and(|(scheme, _)| schemes.iter().any(|s| scheme.eq_ignore_ascii_case(s)))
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
    use crate::plain::plain_text;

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

    #[test]
    fn only_web_images_keep_their_address() {
        let image = |md: &str| match &parse(md).blocks[..] {
            [Block::Paragraph { content }] => match &content[..] {
                [Inline::Image { url, alt }] => (url.clone(), alt.clone()),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        let web = "https://example.org/a.png";
        assert_eq!(
            image(&format!("![a *b*]({web})")),
            (Some(web.to_string()), "a b".to_string())
        );
        let upper = "HTTPS://example.org/a.png";
        assert_eq!(image(&format!("![a]({upper})")).0, Some(upper.to_string()));
        for refused in [
            "![a](http://example.org/a.png)",
            "![a](/tmp/a.png)",
            "![a](file:///tmp/a.png)",
            "![a](/etc/passwd)",
            "![a](javascript:x)",
            "![a](data:image/png;base64,AA==)",
        ] {
            assert_eq!(image(refused), (None, "a".to_string()), "{refused}");
        }
    }

    #[test]
    fn a_link_that_opens_is_no_refused_image() {
        for url in ["mailto:a@example.org", "HTTPS://example.org", "http://a.b"] {
            let md = format!("[image: x]({url})");
            match &parse(&md).blocks[..] {
                [Block::Paragraph { content }] => {
                    assert!(matches!(&content[..], [Inline::Link { url: u, .. }] if u == url));
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn math_is_the_tex_of_the_author() {
        for (md, tex) in [("$a<b$", "a<b"), ("$a < b$", "a < b")] {
            let content = vec![Inline::Math { tex: tex.into() }];
            assert_eq!(parse(md).blocks, [Block::Paragraph { content }]);
        }
        let block = Block::Math {
            tex: "a\\\\ <b".into(),
        };
        assert_eq!(parse("$$\na\\\\ <b\n$$").blocks, [block]);
    }

    /// An Android thread has about 1 MB, and these are debug builds.
    #[test]
    fn deep_nesting_keeps_the_text_and_the_stack() {
        let run = || {
            let table = format!("{}| cell | other |\n", "> ".repeat(31))
                + &format!("{}|---|---|\n", "> ".repeat(31));
            let nested = |open: &str| format!("{}cell\n", open.repeat(5000));
            for md in [
                nested(">"),
                nested("- "),
                nested("1. "),
                nested("> - "),
                nested("*a "),
                nested("["),
                format!("{}cell{}\n", "*a **b ".repeat(2000), "** *".repeat(2000)),
                table,
            ] {
                let md = md + "\nafter\n";
                let json = serde_json::to_string(&parse(&md)).unwrap();
                assert!(json.contains("cell"), "{json}");
                assert!(json.ends_with(
                    r#"{"type":"paragraph","content":[{"type":"text","text":"after"}]}]}"#
                ));
                // `serde_json` reads at most 128 levels.
                serde_json::from_str::<serde_json::Value>(&json).unwrap();
                let text = plain_text(&md);
                assert!(text.contains("cell") && text.ends_with("after"));
            }
        };
        std::thread::Builder::new()
            .stack_size(1024 * 1024)
            .spawn(run)
            .unwrap()
            .join()
            .unwrap();
    }
}
