//! The one reading of an answer that every output shares.
//!
//! [`pieces`] turns the parser's events into [`Piece`]s: which quotes are
//! callouts, what a code block's language is, which images may be shown.
//! [`crate::html`] writes them for the desktop and [`crate::tree`] builds the
//! nodes for Android, so the two cannot come to disagree about what an answer
//! means. A new rule belongs here, not in either of them.

use std::ops::Range;

use pulldown_cmark::{
    BlockQuoteKind, BrokenLink, CodeBlockKind, CowStr, Event, LinkType, Options, Parser, Tag,
    TagEnd,
};
use serde::Serialize;

use crate::details;
use crate::disarm::{disarm_html, disarm_html_without_references, is_allowed_image_extension};

pub(crate) const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_FOOTNOTES)
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_MATH)
    .union(Options::ENABLE_GFM);

#[derive(Clone)]
pub(crate) enum Piece<'a> {
    /// Anything that needs no decision. Never a code block, math, raw HTML,
    /// the start of an image, or a quote that is a callout.
    Event(Event<'a>),
    CalloutStart(CalloutKind),
    CalloutEnd,
    /// The summary follows, up to `SummaryEnd`, then the blocks.
    DetailsStart {
        open: bool,
    },
    SummaryEnd,
    DetailsEnd,
    /// `raw` is what the parser gave, with its final newline.
    Code {
        lang: String,
        raw: String,
    },
    Math {
        tex: CowStr<'a>,
        display: bool,
    },
    /// An image that may not be shown.
    RefusedImage {
        alt: String,
    },
    /// Closed by an `Event(End(TagEnd::Image))`, with the alt text between.
    ImageStart {
        target: ImageTarget,
        title: CowStr<'a>,
    },
    /// Standalone top-level `::widget[<id-or-kind>]` slot for inline widget mounting.
    WidgetSlot {
        target: String,
        /// The index of the event that starts it.
        event: usize,
    },
}

const SLOT_START: &str = "::widget[";

/// Recognize a standalone `::widget[<target>]` placeholder line.
/// `<target>` matches a widget `id` or `kind` (`1..=64` ASCII `[A-Za-z0-9_-]`).
pub(crate) fn parse_widget_slot(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let inner = trimmed.strip_prefix(SLOT_START)?.strip_suffix(']')?.trim();
    if inner.is_empty()
        || inner.len() > 64
        || !inner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return None;
    }
    Some(inner.to_string())
}

/// An answer that is still written, without its last line for as long as that
/// can become a slot, which nobody should read. If it turns out to be something
/// else, it is there with the next letter. Not for an answer that is complete.
pub fn without_unfinished_slot(markdown: &str) -> &str {
    let start = markdown.rfind(['\n', '\r']).map_or(0, |at| at + 1);
    let (before, line) = markdown.split_at(start);
    let begun = line.trim_start();
    // The shortest way to a slot from here.
    let end = match begun.strip_prefix(SLOT_START) {
        Some(target) if target.trim().is_empty() => "a]",
        Some(_) => "]",
        None if !begun.is_empty() && SLOT_START.starts_with(begun) => {
            &format!("{}a]", &SLOT_START[begun.len()..])
        }
        None => return markdown,
    };
    if parse_widget_slot(&format!("{line}{end}")).is_none() {
        return markdown;
    }
    // Whether there can be one here, only the parser knows: not in code, in a
    // list, or in a paragraph that goes on.
    let safe_md = prepare(&format!("{before}{line}{end}"));
    let is_slot = slot_ranges(&safe_md)
        .last()
        .is_some_and(|slot| slot.end == safe_md.trim_end().len());
    if is_slot { before } else { markdown }
}

#[derive(Clone)]
pub(crate) struct ImageTarget {
    pub url: String,
    pub remote: bool,
}

/// `markdown` as [`pieces`] reads it.
pub(crate) fn prepare(markdown: &str) -> String {
    disarm_html(&details::mark(markdown))
}

/// `markdown` as [`pieces_without_references`] reads it, never to be shown.
pub(crate) fn prepare_without_references(markdown: &str) -> String {
    disarm_html_without_references(&details::mark(markdown))
}

/// Read `safe_md`, which has been through [`prepare`].
pub(crate) fn pieces(safe_md: &str) -> Vec<Piece<'_>> {
    read(Parser::new_ext(safe_md, OPTIONS).collect())
}

/// The bytes of `safe_md`, which has been through [`prepare`], that each of its
/// slots takes, without the space around it.
pub(crate) fn slot_ranges(safe_md: &str) -> Vec<Range<usize>> {
    let (events, ranges): (Vec<_>, Vec<_>) =
        Parser::new_ext(safe_md, OPTIONS).into_offset_iter().unzip();
    read(events)
        .iter()
        .filter_map(|piece| match piece {
            Piece::WidgetSlot { event, .. } => {
                let range = &ranges[*event];
                let text = &safe_md[range.clone()];
                let start = range.start + (text.len() - text.trim_start().len());
                Some(start..start + text.trim().len())
            }
            _ => None,
        })
        .collect()
}

/// The same blocks, but `[text][label]`, `[label]` and `![alt][label]` are only
/// their text, whether or not the label is defined. So nothing in here changes
/// when a definition arrives further down. An image is text here even if it is
/// shown, as only the definition tells. Slots are plain paragraphs. `md` has
/// been through [`prepare_without_references`].
pub(crate) fn pieces_without_references(md: &str) -> Vec<Piece<'_>> {
    let resolve = |link: BrokenLink<'_>| {
        // `[!NOTE] text` is a callout, which is looked for later.
        let is_callout = link.reference.starts_with('!');
        (!is_callout).then_some((CowStr::Borrowed(""), CowStr::Borrowed("")))
    };
    let parser = Parser::new_with_broken_link_callback(md, OPTIONS, Some(resolve));
    let mut is_reference = Vec::new();
    let events = parser.filter(|event| match event {
        Event::Start(Tag::Link { link_type, .. } | Tag::Image { link_type, .. }) => {
            is_reference.push(matches!(
                link_type,
                LinkType::Reference
                    | LinkType::ReferenceUnknown
                    | LinkType::Collapsed
                    | LinkType::CollapsedUnknown
                    | LinkType::Shortcut
                    | LinkType::ShortcutUnknown
            ));
            is_reference.last() != Some(&true)
        }
        Event::End(TagEnd::Link | TagEnd::Image) => is_reference.pop() != Some(true),
        _ => true,
    });
    read(events.collect())
}

fn read(events: Vec<Event<'_>>) -> Vec<Piece<'_>> {
    let mut out: Vec<Piece<'_>> = Vec::with_capacity(events.len());
    let mut quote_is_callout: Vec<bool> = Vec::new();
    let mut container_depth: usize = 0;

    let mut i = 0usize;
    while i < events.len() {
        match &events[i] {
            Event::Start(Tag::Paragraph) if container_depth == 0 => {
                // Only match a standalone top-level paragraph containing pure text
                // (never inline code, links, emphasis, or nested containers).
                let mut j = i + 1;
                let mut text_buf = String::new();
                let mut text_only = true;
                while j < events.len() {
                    match &events[j] {
                        Event::End(TagEnd::Paragraph) => break,
                        Event::Text(t) => text_buf.push_str(t),
                        _ => {
                            text_only = false;
                            break;
                        }
                    }
                    j += 1;
                }
                if text_only
                    && matches!(events.get(j), Some(Event::End(TagEnd::Paragraph)))
                    && let Some(target) = parse_widget_slot(&text_buf)
                {
                    out.push(Piece::WidgetSlot { target, event: i });
                    i = j + 1;
                    continue;
                }
                out.push(Piece::Event(events[i].clone()));
            }
            Event::Start(Tag::BlockQuote(gfm_kind)) => {
                container_depth += 1;
                i += 1;
                // Fallback for `[!NOTE]` written on the same line as body text.
                let manual = match gfm_kind {
                    Some(_) => None,
                    None => detect_manual_callout(&events[i..]),
                };
                let callout = gfm_kind
                    .map(CalloutKind::from_gfm)
                    .or(manual.map(|(kind, _)| kind));
                quote_is_callout.push(callout.is_some());
                out.push(match callout {
                    Some(kind) => Piece::CalloutStart(kind),
                    None => Piece::Event(Event::Start(Tag::BlockQuote(None))),
                });
                if let Some((_, strip_len)) = manual {
                    strip_callout_marker_from_first_paragraph(&events, &mut i, strip_len, &mut out);
                }
                continue;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                container_depth = container_depth.saturating_sub(1);
                out.push(if quote_is_callout.pop().unwrap_or(false) {
                    Piece::CalloutEnd
                } else {
                    Piece::Event(Event::End(TagEnd::BlockQuote(None)))
                });
            }
            Event::Start(Tag::List(_) | Tag::Item | Tag::Table(_) | Tag::FootnoteDefinition(_)) => {
                container_depth += 1;
                out.push(Piece::Event(events[i].clone()));
            }
            Event::End(
                TagEnd::List(_) | TagEnd::Item | TagEnd::Table | TagEnd::FootnoteDefinition,
            ) => {
                container_depth = container_depth.saturating_sub(1);
                out.push(Piece::Event(events[i].clone()));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info.split_whitespace().next(),
                    CodeBlockKind::Indented => None,
                };
                let lang = lang.unwrap_or("text").to_ascii_lowercase();
                let mut raw = String::new();
                i += 1;
                while i < events.len() {
                    match &events[i] {
                        Event::End(TagEnd::CodeBlock) => break,
                        Event::Text(t) | Event::Code(t) => raw.push_str(t),
                        Event::SoftBreak | Event::HardBreak => raw.push('\n'),
                        _ => {}
                    }
                    i += 1;
                }
                out.push(Piece::Code { lang, raw });
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                if let Some(target) = image_target(dest_url) {
                    out.push(Piece::ImageStart {
                        target,
                        title: title.clone(),
                    });
                } else {
                    // Defense in depth: non-image local paths or disallowed schemes
                    // never become an image.
                    let mut alt = String::new();
                    let mut depth = 1usize;
                    i += 1;
                    while i < events.len() {
                        match &events[i] {
                            Event::Start(Tag::Image { .. }) => depth += 1,
                            Event::End(TagEnd::Image) => depth -= 1,
                            Event::Text(t) | Event::Code(t) => alt.push_str(t),
                            Event::SoftBreak | Event::HardBreak => alt.push(' '),
                            _ => {}
                        }
                        if depth == 0 {
                            break;
                        }
                        i += 1;
                    }
                    out.push(Piece::RefusedImage {
                        alt: alt.trim().to_string(),
                    });
                }
            }
            Event::InlineMath(tex) => out.push(Piece::Math {
                tex: tex.clone(),
                display: false,
            }),
            Event::DisplayMath(tex) => out.push(Piece::Math {
                tex: tex.clone(),
                display: true,
            }),
            // Defense in depth: any raw HTML event from Markdown is shown as text.
            Event::Html(raw) | Event::InlineHtml(raw) => {
                out.push(Piece::Event(Event::Text(raw.clone())));
            }
            other => out.push(Piece::Event(other.clone())),
        }
        i += 1;
    }
    details::pair(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    pub(crate) fn from_gfm(kind: BlockQuoteKind) -> Self {
        match kind {
            BlockQuoteKind::Note => Self::Note,
            BlockQuoteKind::Tip => Self::Tip,
            BlockQuoteKind::Important => Self::Important,
            BlockQuoteKind::Warning => Self::Warning,
            BlockQuoteKind::Caution => Self::Caution,
        }
    }

    pub(crate) fn parse_tag(s: &str) -> Option<(Self, usize)> {
        let candidates = [
            ("[!NOTE]", Self::Note),
            ("[!TIP]", Self::Tip),
            ("[!IMPORTANT]", Self::Important),
            ("[!WARNING]", Self::Warning),
            ("[!CAUTION]", Self::Caution),
        ];
        let trimmed = s.trim_start();
        let lead = s.len() - trimmed.len();
        for (tag, kind) in candidates {
            if trimmed
                .get(..tag.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(tag))
            {
                let after = &trimmed[tag.len()..];
                if after.is_empty() || after.starts_with(char::is_whitespace) {
                    let ws = after
                        .bytes()
                        .take_while(|&b| b == b' ' || b == b'\t')
                        .count();
                    return Some((kind, lead + tag.len() + ws));
                }
            }
        }
        None
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }
}

fn detect_manual_callout(events: &[Event<'_>]) -> Option<(CalloutKind, usize)> {
    match (events.first(), events.get(1)) {
        (Some(Event::Start(Tag::Paragraph)), Some(Event::Text(text))) => {
            CalloutKind::parse_tag(text)
        }
        _ => None,
    }
}

fn strip_callout_marker_from_first_paragraph<'a>(
    events: &[Event<'a>],
    idx: &mut usize,
    strip_len: usize,
    out: &mut Vec<Piece<'a>>,
) {
    if let (Some(Event::Start(Tag::Paragraph)), Some(Event::Text(first_text))) =
        (events.get(*idx), events.get(*idx + 1))
    {
        let remainder = &first_text[strip_len.min(first_text.len())..];
        out.push(Piece::Event(Event::Start(Tag::Paragraph)));
        *idx += 2;
        if !remainder.is_empty() {
            out.push(Piece::Event(Event::Text(remainder.to_string().into())));
        } else if matches!(events.get(*idx), Some(Event::SoftBreak | Event::HardBreak)) {
            *idx += 1;
        }
    }
}

/// Where an image points, or `None` if it may not be shown: other schemes than
/// `http(s)://` and `file://` (`javascript:`, `data:`, `hc:`, …),
/// protocol-relative `//`, and local paths without an image extension.
fn image_target(dest_url: &str) -> Option<ImageTarget> {
    let url = dest_url.trim();
    if url.is_empty() || url.starts_with("//") || url.contains('\0') {
        return None;
    }
    let remote = match extract_uri_scheme(url) {
        Some((scheme, rest)) if rest.starts_with("//") => match scheme.as_str() {
            "http" | "https" => true,
            "file" => false,
            _ => return None,
        },
        Some(_) => return None,
        None => false,
    };
    (remote || is_allowed_image_extension(url)).then(|| ImageTarget {
        url: url.to_string(),
        remote,
    })
}

/// Extract an RFC 3986 URI scheme if `s` starts with `<scheme>:`.
fn extract_uri_scheme(s: &str) -> Option<(String, &str)> {
    let mut chars = s.char_indices();
    let (_, first) = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    for (idx, c) in chars {
        if c == ':' {
            return Some((s[..idx].to_ascii_lowercase(), &s[idx + 1..]));
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_is_not_read_while_it_is_written() {
        for before in [
            "",
            "It stays wet.\n\n",
            "It stays wet.\r\n\r\n",
            "# Rain\n",
            "```\ncode\n```\n",
            "::widget[weather-1]\n\n",
            "<details>\n<summary>More</summary>\n\nText.\n\n</details>\n\n",
        ] {
            for slot in ["::widget[weather-1]", "  ::widget[ Rain_2 ]"] {
                let begun = slot.len() - slot.trim_start().len();
                for end in begun + 1..slot.len() {
                    let markdown = format!("{before}{}", &slot[..end]);
                    assert_eq!(without_unfinished_slot(&markdown), before, "{markdown:?}");
                }
                let whole = format!("{before}{slot}");
                assert_eq!(without_unfinished_slot(&whole), whole);
                assert_eq!(slot_ranges(&prepare(&whole)).last().map(|of| of.end), {
                    Some(prepare(&whole).trim_end().len())
                });
            }
        }
        let longest = format!("::widget[{}", "a".repeat(64));
        assert_eq!(without_unfinished_slot(&longest), "");
        // Behind a list, and not in it.
        assert_eq!(without_unfinished_slot("- a\n\n::wid"), "- a\n\n");
    }

    #[test]
    fn what_only_looks_like_a_slot_is_read_at_once() {
        for markdown in [
            "",
            "Dry",
            "It stays wet.\n\n",
            "It is 7:",
            "Text ::wid",
            "- ::wid",
            "1. ::wid",
            "> ::wid",
            "- a\n\n  ::wid",
            "::warning",
            "::Widget[",
            ":::",
            ": ",
            "::widget [",
            "::widget[a b",
            "::widget[a.b",
            "::widget[ä",
            "::widget[]",
            "::widget[a] Good",
            "::widget[a]\n",
            "::widget[a]\n\nTake a coat",
            // A card has no place in there.
            "<details>\n<summary>More</summary>\n\n::wid",
            // It belongs to the paragraph above.
            "It stays wet.\n::wid",
            "::widget[a]\n::wid",
            "| a |\n|---|\n::wid",
        ] {
            assert_eq!(without_unfinished_slot(markdown), markdown, "{markdown:?}");
        }
        let too_long = format!("::widget[{}", "a".repeat(65));
        assert_eq!(without_unfinished_slot(&too_long), too_long);
    }

    #[test]
    fn in_code_a_slot_is_text_from_its_first_letter() {
        let slot = "::widget[weather-1]";
        for before in [
            "```\n",
            "```md\nA card:\n\n",
            "~~~\n",
            "Text.\n\n    ",
            "\t",
            "- a\n\n  ```\n  ",
            "$$\n",
        ] {
            for end in 1..=slot.len() {
                let markdown = format!("{before}{}", &slot[..end]);
                assert_eq!(without_unfinished_slot(&markdown), markdown, "{markdown:?}");
            }
        }
    }
}
