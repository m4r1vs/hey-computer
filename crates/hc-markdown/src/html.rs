//! The desktop's HTML: native MathML, callouts, and interactive
//! Shiki/Flexoki code blocks.
//!
//! An answer is written once, also when it is wanted in segments: code blocks
//! and footnotes are numbered across the whole of it. The segments are cut out
//! of that one text at the widget slots, and where a part has become long
//! (`split`).

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;
use std::ops::Range;

use pulldown_cmark::{CowStr, Event, LinkType, Tag, TagEnd};

use crate::highlight::{escape_html, highlight_code, strip_final_newline};
use crate::mathml::mathml;
use crate::pieces::{
    CalloutKind, ImageTarget, Piece, pieces, pieces_without_references, prepare,
    prepare_without_references,
};
use crate::plain::unfolded_text;
use crate::split::{self, BlockKind, OpenHeading};
use crate::tree::{Block, build_pieces};

/// Cache of already-highlighted code blocks keyed by `(lang, raw_code)` so
/// streaming re-renders don't re-run `syntect` on unchanged blocks.
pub type CodeHighlightCache = HashMap<(String, String), String>;

const CONTENT_START: &str = "<div class=\"markdown-content\">";
const CONTENT_END: &str = "</div>";

/// Whether a fenced code block language supports click-to-run in the viewer.
fn is_runnable_lang(lang: &str) -> bool {
    matches!(lang, "sh" | "bash" | "zsh" | "shell" | "python" | "py")
}

/// Convert raw Markdown into `<div class="markdown-content">…</div>` after
/// disarming untrusted HTML and images that are neither on the web
/// nor a local image file.
pub fn render_markdown(markdown: &str) -> String {
    render_markdown_cached(markdown, None)
}

/// Like [`render_markdown`], omitting interactive viewer buttons (`Copy`,
/// `▶ Run`) so exported standalone HTML stays static and print-clean.
pub fn render_markdown_for_export(markdown: &str) -> String {
    let safe_md = prepare(markdown);
    write_html(pieces(&safe_md), &[], None, false).html
}

/// Like [`render_markdown`], optionally reusing highlighted code-block HTML
/// across repeated streaming renders.
pub fn render_markdown_cached(
    markdown: &str,
    code_cache: Option<&mut CodeHighlightCache>,
) -> String {
    let safe_md = prepare(markdown);
    write_html(pieces(&safe_md), &[], code_cache, true).html
}

/// An answer as one HTML text, and the same in segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedAnswer {
    /// What [`render_markdown_cached`] returns.
    pub html: String,
    pub segments: Vec<Segment>,
}

/// A part of an answer, in the order of the source.
///
/// The `id` is unique within the answer and says where a segment stands:
/// `m<slots before it>` or `s<number of the slot>`, both from 0. What stands
/// between two slots and is long comes in parts, whose ids go on as `m0.1`,
/// `m0.2`. So the ids of what is already there stay when the answer grows, and
/// so do the parts, as a cut depends only on what is before it.
///
/// **The same id does not mean the same content**: the definition of a footnote
/// or a link changes text far above it, and a slot that turns out to be
/// something else (`::widget[a]` with `---` or `[a]: …` below) shifts the ids
/// after it. Compare `html`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Never blank: between two slots in a row there is none.
    ///
    /// The parts of a run have to look like one text. All but the `first` have
    /// `markdown-content-cont` around them, and `after` says what space is lost
    /// at the cut.
    Markdown {
        id: String,
        /// Without the `<div class="markdown-content">` that belongs around it.
        /// A link to a footnote may point into another segment.
        html: String,
        /// As [`crate::plain_text`], but with every details block unfolded.
        text: String,
        /// The first one with Markdown, also if a slot stands before it.
        first: bool,
        /// The last block of the part before, if there is no slot between: its
        /// margin and that of the first block here collapse into one.
        after: Option<BlockKind>,
        /// The headings above it whose sections it goes on with, outermost
        /// first, also from before a slot. Without those that its own first
        /// block ends, if that is a heading.
        headings: Vec<OpenHeading>,
    },
    Slot {
        id: String,
        target: String,
    },
}

/// Render an answer whole and in segments, in one pass.
pub fn render_answer(
    markdown: &str,
    code_cache: Option<&mut CodeHighlightCache>,
) -> RenderedAnswer {
    let safe_md = prepare(markdown);
    let pieces = pieces(&safe_md);
    // The colours are in the HTML.
    let blocks_of = |pieces| build_pieces(pieces, |_, _| Vec::new()).blocks;
    let blocks = blocks_of(pieces.clone());
    let starts = split::block_starts(&pieces);
    // Both read the same pieces. If they ever disagree, better no cut than a
    // wrong one.
    debug_assert_eq!(starts.len(), blocks.len());
    let block_cuts = if starts.len() == blocks.len() {
        split::cuts(
            markdown,
            &blocks,
            &blocks_of(pieces_without_references(&prepare_without_references(
                markdown,
            ))),
        )
    } else {
        Vec::new()
    };
    let piece_cuts: Vec<usize> = block_cuts.iter().map(|&block| starts[block]).collect();
    let Written { html, slots, cuts } = write_html(pieces, &piece_cuts, code_cache, true);

    let mut segments = Vec::with_capacity(slots.len() * 2 + cuts.len() + 1);
    let mut slots = slots.into_iter();
    let mut cuts = block_cuts.into_iter().zip(cuts).peekable();
    let mut open_headings = Vec::new();
    let mut run = 0;
    let mut part = Part::new(0, CONTENT_START.len());
    let mut first = true;
    let mut push = |segments: &mut Vec<Segment>, part: Part, run: usize, blocks_end, html_end| {
        let html = &html[part.html_start..html_end];
        if !html.trim().is_empty() {
            segments.push(Segment::Markdown {
                id: match part.number {
                    0 => format!("m{run}"),
                    number => format!("m{run}.{number}"),
                },
                html: html.to_string(),
                text: unfolded_text(&blocks[part.blocks_start..blocks_end]),
                first: std::mem::take(&mut first),
                after: part.after,
                headings: part.headings,
            });
        }
    };
    for (index, block) in blocks.iter().enumerate() {
        if let Block::WidgetSlot { .. } = block
            && let Some(slot) = slots.next()
        {
            push(&mut segments, part, run, index, slot.html.start);
            segments.push(Segment::Slot {
                id: format!("s{run}"),
                target: slot.target,
            });
            run += 1;
            part = Part::new(index + 1, slot.html.end);
            part.headings = split::open_at(&open_headings, blocks.get(index + 1));
        } else if let Some((_, html_start)) = cuts.next_if(|&(cut, _)| cut == index) {
            let next = Part {
                number: part.number + 1,
                after: split::kind(&blocks[index - 1]),
                headings: split::open_at(&open_headings, Some(block)),
                ..Part::new(index, html_start)
            };
            push(&mut segments, part, run, index, html_start);
            part = next;
        }
        split::pass(&mut open_headings, block);
    }
    let html_end = html.len() - CONTENT_END.len();
    push(&mut segments, part, run, blocks.len(), html_end);
    RenderedAnswer { html, segments }
}

/// A Markdown segment whose end is not found yet.
struct Part {
    /// Within its run, from 0.
    number: usize,
    blocks_start: usize,
    html_start: usize,
    after: Option<BlockKind>,
    headings: Vec<OpenHeading>,
}

impl Part {
    fn new(blocks_start: usize, html_start: usize) -> Self {
        Self {
            number: 0,
            blocks_start,
            html_start,
            after: None,
            headings: Vec::new(),
        }
    }
}

struct Written {
    html: String,
    slots: Vec<WrittenSlot>,
    /// Where the asked for pieces begin in `html`.
    cuts: Vec<usize>,
}

struct WrittenSlot {
    target: String,
    /// Its element, with the end and the start of the Markdown around it.
    html: Range<usize>,
}

/// Tells how much has been written, while the writer holds the text.
struct Counted<'a> {
    out: &'a mut String,
    len: &'a Cell<usize>,
}

impl fmt::Write for Counted<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.out.push_str(s);
        self.len.set(self.out.len());
        Ok(())
    }
}

/// `cuts` are the pieces, in order, whose place in the HTML is wanted.
fn write_html(
    pieces: Vec<Piece<'_>>,
    cuts: &[usize],
    mut code_cache: Option<&mut CodeHighlightCache>,
    interactive: bool,
) -> Written {
    let mut out = String::from(CONTENT_START);
    let written = Cell::new(out.len());
    let mut slots = Vec::new();
    let mut cuts = cuts.iter().peekable();
    let mut cuts_at = Vec::with_capacity(cuts.len());
    let mut code_index = 0usize;
    // The writer asks for an event when it has written the last one.
    let pieces = pieces.into_iter().enumerate().map(|(index, piece)| {
        if cuts.next_if_eq(&&index).is_some() {
            cuts_at.push(written.get());
        }
        piece
    });
    let events = pieces.map(|piece| match piece {
        Piece::Event(event) => event,
        Piece::CalloutStart(kind) => Event::Html(callout_open(kind).into()),
        Piece::CalloutEnd => Event::Html("</div></aside>\n".into()),
        // Nobody can unfold paper, so an export has it all open.
        Piece::DetailsStart { open } => Event::Html(
            format!(
                "<details class=\"md-details\"{}><summary>",
                if open || !interactive { " open" } else { "" }
            )
            .into(),
        ),
        Piece::SummaryEnd => Event::Html("</summary><div class=\"details-body\">".into()),
        Piece::DetailsEnd => Event::Html("</div></details>\n".into()),
        Piece::Code { lang, raw } => {
            let block = render_code_block(
                code_index,
                lang,
                raw,
                code_cache.as_deref_mut(),
                interactive,
            );
            code_index += 1;
            Event::Html(block.into())
        }
        Piece::Math { tex, display } => Event::Html(render_math(&tex, display).into()),
        Piece::RefusedImage { alt } if alt.is_empty() => Event::Text("[image]".into()),
        Piece::RefusedImage { alt } => Event::Text(format!("[image: {alt}]").into()),
        Piece::ImageStart { target, title } => Event::Start(Tag::Image {
            link_type: LinkType::Inline,
            dest_url: image_src(target, interactive).into(),
            title,
            id: CowStr::Borrowed(""),
        }),
        Piece::WidgetSlot { target, .. } => {
            if interactive {
                // Close `.markdown-content` around the slot so mounted widgets
                // never inherit editorial prose typography, and mark subsequent
                // chunks with `markdown-content-cont` so drop-cap stays on the
                // first prose block only.
                let html = format!(
                    "</div><div class=\"widget-slot\" data-widget-slot=\"{}\"></div><div class=\"markdown-content markdown-content-cont\">",
                    escape_html(&target)
                );
                let start = written.get();
                slots.push(WrittenSlot {
                    target,
                    html: start..start + html.len(),
                });
                Event::Html(html.into())
            } else {
                Event::Html("".into())
            }
        }
    });
    // A table cannot scroll by itself, so one wider than the page needs a box.
    let events = events.flat_map(|event| match event {
        Event::Start(Tag::Table(_)) => [
            Some(Event::Html("<div class=\"table-scroll\">".into())),
            Some(event),
        ],
        Event::End(TagEnd::Table) => [Some(event), Some(Event::Html("</div>\n".into()))],
        _ => [Some(event), None],
    });

    let writer = Counted {
        out: &mut out,
        len: &written,
    };
    pulldown_cmark::html::write_html_fmt(writer, events.flatten())
        .expect("writing to a String does not fail");
    out.push_str(CONTENT_END);
    Written {
        html: out,
        slots,
        cuts: cuts_at,
    }
}

fn callout_open(kind: CalloutKind) -> String {
    let slug = match kind {
        CalloutKind::Note => "callout-note",
        CalloutKind::Tip => "callout-tip",
        CalloutKind::Important => "callout-important",
        CalloutKind::Warning => "callout-warning",
        CalloutKind::Caution => "callout-caution",
    };
    let title = kind.title();
    format!(
        "<aside class=\"callout {slug}\"><div class=\"callout-title\">{title}</div><div class=\"callout-body\">"
    )
}

/// The viewer loads local images through its own `hc://local/file` scheme. An
/// export has no viewer behind it and keeps the path.
fn image_src(target: ImageTarget, interactive: bool) -> String {
    if target.remote || !interactive {
        return target.url;
    }
    format!(
        "hc://local/file?path={}",
        percent_encode_uri_component(&target.url)
    )
}

fn render_math(tex: &str, display: bool) -> String {
    let inner =
        mathml(tex, display).unwrap_or_else(|| format!("<code>{}</code>", escape_html(tex.trim())));
    if display {
        format!("<div class=\"math-display\">{inner}</div>")
    } else {
        format!("<span class=\"math-inline\">{inner}</span>")
    }
}

/// Percent-encode an arbitrary UTF-8 string for safe inclusion as a query
/// parameter value (`RFC 3986` unreserved characters stay literal).
fn percent_encode_uri_component(input: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(input.len() + 16);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn render_line_gutter(line_count: usize) -> String {
    use std::fmt::Write as _;

    let count = line_count.max(1);
    let mut out = String::with_capacity(count * 16 + 48);
    out.push_str("<div class=\"code-gutter\" aria-hidden=\"true\">");
    for n in 1..=count {
        let _ = write!(out, "<span>{n}</span>");
    }
    out.push_str("</div>");
    out
}

fn render_code_block(
    index: usize,
    lang: String,
    raw_code: String,
    code_cache: Option<&mut CodeHighlightCache>,
    interactive: bool,
) -> String {
    let runnable = is_runnable_lang(&lang);
    let escaped_raw = escape_html(strip_final_newline(&raw_code));
    let escaped_lang = escape_html(&lang);
    let highlighted = if let Some(cache) = code_cache {
        let key = (lang, raw_code);
        if let Some(hit) = cache.get(&key) {
            hit.clone()
        } else {
            let rendered = highlight_code(&key.1, &key.0);
            cache.insert(key, rendered.clone());
            rendered
        }
    } else {
        highlight_code(&raw_code, &lang)
    };
    if !interactive {
        return format!(
            "<div class=\"code-block\" data-code-index=\"{index}\" data-lang=\"{escaped_lang}\">\n  <div class=\"code-toolbar\">\n    <span class=\"code-lang\">{escaped_lang}</span>\n  </div>\n  <pre class=\"shiki-flexoki\"><code>{highlighted}</code></pre>\n</div>\n"
        );
    }
    let line_count = highlighted.matches("<span class=\"line\">").count().max(1);
    let gutter = render_line_gutter(line_count);
    let run_btn = if runnable {
        "\n    <button type=\"button\" class=\"code-btn code-btn-run\" data-action=\"run-code\" title=\"Run snippet\">▶ Run</button>"
    } else {
        ""
    };

    format!(
        "<div class=\"code-block\" data-code-index=\"{index}\" data-lang=\"{escaped_lang}\" data-runnable=\"{runnable}\" data-raw=\"{escaped_raw}\">\n  <div class=\"code-toolbar\">\n    <span class=\"code-lang\">{escaped_lang}</span>\n    <button type=\"button\" class=\"code-btn\" data-action=\"copy-code\" title=\"Copy code\">Copy</button>{run_btn}\n  </div>\n  <div class=\"code-body\">\n    {gutter}\n    <pre class=\"shiki-flexoki\"><code>{highlighted}</code></pre>\n  </div>\n  <div class=\"code-output\" hidden></div>\n</div>\n"
    )
}

#[cfg(test)]
mod tests {
    use super::{Segment, render_answer, render_markdown, render_markdown_for_export};
    use crate::export_text::markdown_to_plain_text;
    use crate::plain::{plain_text, unfolded_text};
    use crate::split::BlockKind;
    use crate::tree::{Block, parse};

    #[test]
    fn inline_widget_slot_splits_html_and_strips_from_plain_and_tree() {
        let md = "# Morning Brief\n\nFirst paragraph.\n\n::widget[album_of_the_day]\n\nSecond paragraph.";
        let html = render_markdown(md);
        assert!(
            html.starts_with("<div class=\"markdown-content\">"),
            "{html}"
        );
        assert!(
            html.contains(
                "</div><div class=\"widget-slot\" data-widget-slot=\"album_of_the_day\"></div><div class=\"markdown-content markdown-content-cont\">"
            ),
            "{html}"
        );
        assert!(!html.contains("::widget["), "{html}");

        // Static exports and plain notifications strip the slot cleanly.
        let exp = render_markdown_for_export(md);
        assert!(
            !exp.contains("widget-slot") && !exp.contains("::widget["),
            "{exp}"
        );
        assert_eq!(
            plain_text(md),
            "Morning Brief\nFirst paragraph.\nSecond paragraph."
        );
        assert_eq!(
            markdown_to_plain_text(md),
            "Morning Brief\n\nFirst paragraph.\n\nSecond paragraph."
        );
        let doc = parse(md);
        assert!(matches!(
            &doc.blocks[..],
            [
                Block::Heading { .. },
                Block::Paragraph { .. },
                Block::WidgetSlot { target },
                Block::Paragraph { .. },
            ] if target == "album_of_the_day"
        ));
    }

    const SLOTS: &str = include_str!("../tests/slots.md");

    fn slot_targets(segments: &[Segment]) -> Vec<&str> {
        segments
            .iter()
            .filter_map(|segment| match segment {
                Segment::Slot { target, .. } => Some(target.as_str()),
                Segment::Markdown { .. } => None,
            })
            .collect()
    }

    /// The whole answer again, as `segments` have it.
    fn joined(segments: &[Segment]) -> String {
        let mut gaps = vec![String::new()];
        let mut parts = 0;
        for segment in segments {
            match segment {
                Segment::Markdown {
                    id, html, after, ..
                } => {
                    let run = gaps.len() - 1;
                    parts = if after.is_some() { parts + 1 } else { 0 };
                    match parts {
                        0 => assert_eq!(*id, format!("m{run}")),
                        part => assert_eq!(*id, format!("m{run}.{part}")),
                    }
                    gaps.last_mut().unwrap().push_str(html);
                }
                Segment::Slot { id, target } => {
                    assert_eq!(*id, format!("s{}", gaps.len() - 1));
                    gaps.last_mut().unwrap().push_str(&format!(
                        "</div><div class=\"widget-slot\" data-widget-slot=\"{target}\"></div><div class=\"markdown-content markdown-content-cont\">"
                    ));
                    gaps.push(String::new());
                }
            }
        }
        format!("<div class=\"markdown-content\">{}</div>", gaps.concat())
    }

    /// `slots.html` was written by the renderer before it knew segments, and the
    /// Linux viewer relies on that form: change them only together.
    #[test]
    fn the_whole_answer_is_what_it_was_without_segments() {
        let answer = render_answer(SLOTS, None);
        assert_eq!(answer.html, include_str!("../tests/slots.html"));
        assert_eq!(answer.html, render_markdown(SLOTS));
        assert_eq!(answer.html, joined(&answer.segments));
    }

    #[test]
    fn segments_share_the_numbers_of_the_answer() {
        let segments = render_answer(SLOTS, None).segments;
        let ids: Vec<_> = segments
            .iter()
            .map(|segment| match segment {
                Segment::Markdown { id, .. } | Segment::Slot { id, .. } => id.as_str(),
            })
            .collect();
        // No `m1` between two slots in a row.
        assert_eq!(ids, ["m0", "s0", "s1", "m2", "s2", "m3", "s3", "m4"]);
        assert_eq!(
            slot_targets(&segments),
            ["transit_board", "Plan-2", "album_of_the_day", "last"]
        );
        let markdown = |wanted: &str| {
            segments
                .iter()
                .find_map(|segment| match segment {
                    Segment::Markdown { id, html, text, .. } if id == wanted => {
                        Some((html.as_str(), text.as_str()))
                    }
                    _ => None,
                })
                .unwrap()
        };
        for (id, index) in [("m0", 0), ("m2", 1), ("m3", 2)] {
            let html = markdown(id).0;
            assert_eq!(html.matches("data-code-index=").count(), 1, "{html}");
            assert!(html.contains(&format!("data-code-index=\"{index}\"")));
        }
        assert!(markdown("m0").0.contains("<a href=\"#late\">1</a>"));
        assert!(markdown("m2").0.contains("<a href=\"#early\">2</a>"));
        assert_eq!(markdown("m4").1, "[1] Defined at the end, again[2].");
    }

    #[test]
    fn the_text_of_a_segment_has_what_is_folded_away() {
        let md = "Hi\n\n::widget[a]\n\n- <details><summary>More *here*</summary>\n\n  In [it](https://example.org)\n\n  <details><summary>Deep</summary>\n\n  Down\n\n  </details>\n\n  </details>";
        let segments = render_answer(md, None).segments;
        assert!(
            matches!(&segments[2], Segment::Markdown { text, .. }
                if text == "• ▾ More here\n  In it\n  ▾ Deep\n  Down"),
            "{segments:?}"
        );
        assert_eq!(plain_text(md), "Hi\n• ▸ More here");
    }

    #[test]
    fn the_first_markdown_may_follow_a_slot() {
        let firsts = |md: &str| -> Vec<(String, bool)> {
            let id_and_first = |segment| match segment {
                Segment::Markdown { id, first, .. } => Some((id, first)),
                Segment::Slot { .. } => None,
            };
            let segments = render_answer(md, None).segments;
            segments.into_iter().filter_map(id_and_first).collect()
        };
        assert_eq!(firsts(""), []);
        assert_eq!(firsts("::widget[a]\n\n::widget[b]"), []);
        assert_eq!(
            firsts("::widget[a]\n\nOne\n\n::widget[b]\n\nTwo"),
            [("m1".into(), true), ("m2".into(), false)]
        );
    }

    #[test]
    fn every_beginning_of_an_answer_has_segments_that_agree() {
        let more =
            "::widget[a]\n- item\n\n::widget[b]\n---\n\n::widget[c]\n\n[c]: https://example.org";
        // Long enough to be cut on both sides of the slot.
        let long = format!("{0}::widget[a]\n\n{0}- end", "***\n".repeat(52));
        let mut cut = 0;
        for md in [SLOTS, more, include_str!("../tests/golden.md"), &long] {
            for (end, _) in md.char_indices() {
                let md = &md[..end];
                let answer = render_answer(md, None);
                assert_eq!(answer.html, joined(&answer.segments), "{md}");
                let tree = parse(md);
                let in_tree: Vec<_> = tree
                    .blocks
                    .iter()
                    .filter_map(|block| match block {
                        Block::WidgetSlot { target } => Some(target.as_str()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(slot_targets(&answer.segments), in_tree, "{md}");
                let parts = answer.segments.iter();
                cut = parts
                    .filter(|part| matches!(part, Segment::Markdown { after: Some(_), .. }))
                    .count();
            }
        }
        assert_eq!(cut, 2);
    }

    #[test]
    fn ids_stay_when_text_is_added() {
        let ids = |md: &str| -> Vec<String> {
            let id = |segment| match segment {
                Segment::Markdown { id, .. } | Segment::Slot { id, .. } => id,
            };
            let segments = render_answer(md, None).segments;
            segments.into_iter().map(id).collect()
        };
        let mut before = Vec::new();
        for end in SLOTS.match_indices("\n\n").map(|(at, _)| at) {
            let now = ids(&SLOTS[..end]);
            assert!(now.starts_with(&before), "{before:?} {now:?}");
            before = now;
        }
        assert_eq!(before.len(), 8 - 1);
    }

    const WORDS: &str = "The keeper counted the swells before breakfast, as she had every morning since the autumn storms. ";

    /// One of each kind of block below every heading, some 1,500 points each.
    fn long_answer(sections: usize) -> String {
        let mut md = String::from("# The lamp\n\n");
        for n in 0..sections {
            let text = WORDS.repeat(4);
            let level = ["##", "###", "###"][n % 3];
            md.push_str(&format!(
                "{level} Section {n}\n\n{text}[^n]\n\n- one\n- two\n\n  loose\n\n> {WORDS}\n\n> [!TIP]\n> {WORDS}\n\n```sh\necho {n}\n```\n\n| a | b |\n|---|---|\n| {n} | 2 |\n\n$$\nx_{n}\n$$\n\n---\n\n<details><summary>More</summary>\n\n## Not a heading of the answer\n\n{text}\n\n</details>\n\n{text}\n\n{text}\n\n"
            ));
        }
        md.push_str("[^n]: A note.\n\n    With two paragraphs.\n");
        md
    }

    /// `(id, text, after, headings)` of the Markdown.
    fn parts_of(md: &str) -> Vec<(String, String, Option<BlockKind>, Vec<String>)> {
        render_answer(md, None)
            .segments
            .into_iter()
            .filter_map(|segment| match segment {
                Segment::Markdown {
                    id,
                    text,
                    after,
                    headings,
                    ..
                } => {
                    let headings = headings.into_iter().map(|h| h.text).collect();
                    Some((id, text, after, headings))
                }
                Segment::Slot { .. } => None,
            })
            .collect()
    }

    #[test]
    fn a_long_answer_is_cut_at_headings() {
        let md = long_answer(6);
        let answer = render_answer(&md, None);
        assert_eq!(answer.html, render_markdown(&md));
        assert_eq!(answer.html, joined(&answer.segments));
        let parts = parts_of(&md);
        let ids: Vec<_> = parts.iter().map(|part| part.0.as_str()).collect();
        assert_eq!(ids, ["m0", "m0.1", "m0.2"]);
        for (part, section) in parts[1..].iter().zip([2, 4]) {
            assert!(part.1.starts_with(&format!("Section {section}\n")));
            assert_eq!(part.2, Some(BlockKind::Paragraph));
        }
        // Without the section that the first heading of the part ends.
        assert_eq!(parts[1].3, ["The lamp", "Section 0"]);
        assert_eq!(parts[2].3, ["The lamp", "Section 3"]);
        let whole: Vec<_> = parts.iter().map(|part| part.1.as_str()).collect();
        assert_eq!(whole.join("\n"), unfolded_text(&parse(&md).blocks));
        // The numbers go on.
        let Segment::Markdown { html, first, .. } = &answer.segments[2] else {
            panic!("a slot from nowhere");
        };
        assert!(!first);
        assert!(html.contains("data-code-index=\"4\""), "{html}");
        assert!(html.contains("<a href=\"#n\">1</a>"), "{html}");
    }

    #[test]
    fn without_headings_a_long_answer_is_cut_between_blocks() {
        let parts = parts_of(&format!("{WORDS}\n\n").repeat(240));
        assert_eq!(parts.len(), 4);
        // Not between two headings, although the first one makes it long enough.
        let text = format!("{WORDS}\n\n").repeat(43);
        let sections = format!("{text}# Here\n\n## There\n\nText");
        assert_eq!(parts_of(&sections).len(), 1);
        // Nor inside a block.
        let code = format!("```\n{}```\n\nAfter", "line\n".repeat(2_000));
        let parts = parts_of(&code);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1].2, Some(BlockKind::Code));
    }

    #[test]
    fn a_slot_starts_the_count_again_and_keeps_the_headings() {
        let text = format!("{WORDS}\n\n").repeat(80);
        let md = format!("## Reading\n\n{text}::widget[a]\n\n{text}::widget[b]\n\nEnd");
        let parts = parts_of(&md);
        let ids: Vec<_> = parts
            .iter()
            .map(|(id, _, after, _)| (id.as_str(), after.is_some()))
            .collect();
        assert_eq!(
            ids,
            [
                ("m0", false),
                ("m0.1", true),
                ("m1", false),
                ("m1.1", true),
                ("m2", false)
            ]
        );
        assert!(parts[0].3.is_empty());
        assert!(parts[1..].iter().all(|part| part.3 == ["Reading"]));
    }

    /// What the tests of the macOS app draw, so it must be what the current code
    /// gives.
    #[test]
    fn golden_parts_are_current() {
        let golden = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/parts.json");
        let answer = render_answer(include_str!("../tests/parts.md"), None);
        assert_eq!(answer.html, joined(&answer.segments));
        let segments = answer.segments.into_iter().map(|segment| match segment {
            Segment::Markdown {
                id,
                html,
                text,
                first,
                after,
                headings,
            } => serde_json::json!({
                "id": id,
                "html": html,
                "text": text,
                "first": first,
                "after": after.map(|kind| format!("{kind:?}").to_lowercase()),
                "headings": headings
                    .into_iter()
                    .map(|h| serde_json::json!({ "level": h.level, "text": h.text }))
                    .collect::<Vec<_>>(),
            }),
            Segment::Slot { id, target } => serde_json::json!({ "id": id, "target": target }),
        });
        let json = serde_json::json!({
            "html": answer.html,
            "segments": segments.collect::<Vec<_>>(),
        });
        let json = serde_json::to_string_pretty(&json).unwrap() + "\n";
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(golden, &json).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(golden).unwrap(),
            json,
            "run `UPDATE_GOLDEN=1 cargo test -p hc-markdown golden`"
        );
    }

    /// Everything that is one thing first and then another while it is written,
    /// high enough with few characters that all of it stands near a cut.
    fn growing_answer() -> String {
        let rules = "---\n\n".repeat(34);
        let table = "| a | b |\n|---|---|\n".to_string() + &"| 1 | 2 |\n".repeat(78);
        let list: String = (1..=62).map(|n| format!("{n}. a\n\n   b\n\n")).collect();
        let code = "x\n".repeat(140);
        let sums = "Then\n$$\nx\n$$\nwhere x [is][1] one.\n\n".repeat(18);
        format!(
            "# One\n\n{rules}## Two\n\n{table}\n{list}*Note* [^harbour-1].\n\n{sums}<details><summary>More</summary>\n\n> [!TIP] Text\n\n</details>\n\n```\n{code}```\n\n[1]: https://example.org \"A title\"\n[2]: https://example.org\n\n[^harbour-1]: A note.\n\n    With two paragraphs.\n"
        )
    }

    /// Or the macOS app would have to draw them again with every word.
    #[test]
    fn complete_parts_stay_when_text_is_added() {
        let md = growing_answer();
        // Far above, only the reference itself changes, with every letter of its
        // definition.
        let html = |segment: &Segment| match segment {
            Segment::Markdown { id, html, .. } => {
                let mut html = html.replace("[is][1]", "is").replace(
                    "<sup class=\"footnote-reference\"><a href=\"#harbour-1\">1</a></sup>",
                    "[^harbour-1]",
                );
                while let Some(end) = html.find("\">is</a>") {
                    let start = html[..end].rfind("<a href=").unwrap();
                    html.replace_range(start..end + "\">is</a>".len(), "is");
                }
                (id.clone(), html)
            }
            Segment::Slot { .. } => unreachable!(),
        };
        let mut before: Vec<(String, String)> = Vec::new();
        for (end, c) in md.char_indices() {
            let end = end + c.len_utf8();
            let answer = render_answer(&md[..end], None);
            assert_eq!(answer.html, joined(&answer.segments));
            let now: Vec<_> = answer.segments.iter().map(html).collect();
            let complete = before.len().saturating_sub(1);
            assert!(
                now.len() >= before.len(),
                "a part vanished: {:?}",
                &md[end.saturating_sub(60)..end]
            );
            assert!(
                now[..complete] == before[..complete],
                "a complete part changed: {:?}",
                &md[end.saturating_sub(60)..end]
            );
            before = now;
        }
        assert!(before.len() >= 6, "{} parts", before.len());
    }

    /// What the end of a text is may change with the next character, and a cut
    /// before it must not come and go.
    #[test]
    fn a_cut_stays_whatever_the_last_line_becomes() {
        let ends = [
            // Whether the end begins with a heading.
            (true, "Title\n---\n\nText"),
            (true, "Title\n===\n[1]: https://example.org"),
            (true, "# Title\n\nText"),
            (false, "Here are the points:\n- first\n- second"),
            (false, "Name | Value\n---|---\na | b"),
            (false, "x\n= y"),
            (false, "#1 is a tag"),
            (false, "| no table"),
            (false, "About\n12 of them\n| and\n[1] more"),
            (false, "42\n\n[1]: https://example.org\n\nText"),
            (
                false,
                "[Aside]\n\n[1]: https://example.org \"A title\"\n\nText",
            ),
            (false, "[Aside]: no address, but text\n\nText"),
            (
                false,
                "[1]: https://example.org\n[1]: https://example.org \"A title\"\n\nText",
            ),
            (false, "[1]:\nhttps://example.org\n\nText"),
        ];
        // High enough for a cut at a heading only, and at any block.
        for (lines, at_any) in [(100, false), (140, true)] {
            let before = format!("```\n{}```\n\n", "x\n".repeat(lines));
            for (is_heading, end) in ends {
                let mut parts = 1;
                for (at, c) in end.char_indices() {
                    let end = &end[..at + c.len_utf8()];
                    let now = render_answer(&format!("{before}{end}"), None);
                    assert!(now.segments.len() >= parts, "{lines} {end:?}");
                    parts = now.segments.len();
                }
                assert_eq!(parts, if is_heading || at_any { 2 } else { 1 }, "{end:?}");
            }
        }
    }

    /// The sources often come at the very end.
    #[test]
    fn a_definition_at_the_end_moves_no_cut() {
        let definitions = "\n[1]: https://example.org\n\n[^1]: A note.\n\n[^harbour-1]: Another.\n";
        for reference in [
            "[^1]",
            "[^harbour-1]",
            "[source 1][1]",
            "[1]",
            "![a picture][1]",
            "[1][]",
        ] {
            for words in 1..60 {
                let text = format!("{}{reference}. ", "word ".repeat(words));
                let md: String = (0..9)
                    .map(|n| format!("## Section {n}\n\n{}\n\n", text.repeat(1_100 / text.len())))
                    .collect();
                let starts = |md: &str| -> Vec<Vec<String>> {
                    parts_of(md)
                        .into_iter()
                        .map(|part| part.1.lines().take(1).map(str::to_string).collect())
                        .collect()
                };
                let before = starts(&md);
                assert!(before.len() > 1);
                assert_eq!(starts(&format!("{md}{definitions}")), before, "{text}");
            }
        }
    }

    #[test]
    fn display_math_and_wide_letters_count() {
        // Some 190 points each in WebKit.
        let sum = "The sum is then\n$$\n\\sum_i x_i\n$$\nwhere n is all.\n\n";
        assert_eq!(parts_of(&sum.repeat(60)).len(), 4);
        // Fifty letters fill a line.
        let wide = format!("{}\n\n", "潮".repeat(500));
        assert_eq!(parts_of(&wide.repeat(20)).len(), 2);
    }

    #[test]
    fn a_long_heading_is_cut_short_in_the_parts_below() {
        let md = format!("# {}\n\n::widget[a]\n\nText", "ä".repeat(5_000));
        let parts = parts_of(&md);
        assert_eq!(parts[1].3, ["ä".repeat(200)]);
        // A heading behind a slot ends the section before it, too.
        assert!(parts_of("# One\n\n::widget[a]\n\n# Two")[1].3.is_empty());
    }

    #[test]
    fn widget_slot_syntax_ignored_in_code_quotes_lists_and_invalid_names() {
        for md in [
            "`::widget[album_of_the_day]`",
            "```\n::widget[album_of_the_day]\n```",
            "> ::widget[album_of_the_day]",
            "- ::widget[album_of_the_day]",
            "<details><summary>S</summary>\n\n::widget[album_of_the_day]\n\n</details>",
            "::widget[bad name]",
            "::widget[<script>]",
            "Before ::widget[album_of_the_day] after",
        ] {
            let html = render_markdown(md);
            assert!(!html.contains("widget-slot"), "{md}\n{html}");
        }
    }
}
