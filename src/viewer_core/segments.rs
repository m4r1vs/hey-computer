//! An answer in the order in which it is read: its Markdown in parts, and its
//! cards where their `::widget[…]` lines stand. A host that draws cards with
//! its own controls shows this list from the top to the bottom. The web views
//! take the whole HTML and mount the cards into it themselves.
//!
//! Only the bridge of the macOS app makes segments ([`switch_on`]): they are
//! sent next to the whole HTML, which costs time and twice the bytes for a host
//! that does not draw them. Where they are off, no message has the field.
//!
//! Every message has the full list, because a definition at the end of an
//! answer changes text far above it, and a card moves when its line arrives.
//! The ids stay (`hc_markdown::Segment`), so that the app can tell what changed.

use std::sync::atomic::{AtomicBool, Ordering};

use hc_markdown::{BlockKind, Segment, claim_slots, render_answer, without_unfinished_slot};
use serde::Serialize;
use serde_json::{Value, json};

use crate::protocol::WidgetSpec;
use crate::render::{CodeHighlightCache, render_markdown_cached};

static ON: AtomicBool = AtomicBool::new(false);

/// For this process, before it renders anything. The Linux viewer never calls
/// this.
pub fn switch_on() {
    ON.store(true, Ordering::Relaxed);
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AnswerSegment {
    /// See [`Segment::Markdown`] for the fields. The `html` is without the
    /// element that belongs around it, and `after` is `null` at the start of
    /// an answer and behind a card.
    Markdown {
        id: String,
        html: String,
        text: String,
        first: bool,
        after: Option<&'static str>,
        headings: Vec<OpenHeading>,
    },
    /// The card of `widgets` with this id. Each card is in the list once, and
    /// the ones that no line places come last. A line without a card, because
    /// it is still to come or never will, is left out.
    Card { id: String, widget_id: String },
}

/// A heading above, whose section goes on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenHeading {
    pub level: u8,
    pub text: String,
}

/// The names of `MarkdownPart.BlockKind` in the macOS app.
fn block_name(kind: BlockKind) -> &'static str {
    match kind {
        BlockKind::Heading => "heading",
        BlockKind::Paragraph => "paragraph",
        BlockKind::Rule => "rule",
        BlockKind::List => "list",
        BlockKind::Quote => "quote",
        BlockKind::Callout => "callout",
        BlockKind::Details => "details",
        BlockKind::Code => "code",
        BlockKind::Table => "table",
        BlockKind::Math => "math",
        BlockKind::Footnote => "footnote",
    }
}

/// Renders the text of one answer, again and again while it is written.
#[derive(Default)]
pub struct AnswerRenderer {
    code_cache: CodeHighlightCache,
    /// Of the last text, with segments switched on.
    parts: Option<Vec<Segment>>,
}

impl AnswerRenderer {
    pub fn new() -> Self {
        Self::with_segments(ON.load(Ordering::Relaxed))
    }

    fn with_segments(on: bool) -> Self {
        Self {
            code_cache: CodeHighlightCache::new(),
            parts: on.then(Vec::new),
        }
    }

    /// The HTML of an answer that is still written, without the line of a card
    /// that is not complete yet.
    pub fn render_growing(&mut self, markdown: &str) -> String {
        self.render(without_unfinished_slot(markdown))
    }

    /// The whole HTML of `markdown`, which is complete: nothing is held back.
    pub fn render(&mut self, markdown: &str) -> String {
        let Some(parts) = &mut self.parts else {
            return render_markdown_cached(markdown, Some(&mut self.code_cache));
        };
        let answer = render_answer(markdown, Some(&mut self.code_cache));
        *parts = answer.segments;
        answer.html
    }

    /// The text rendered last with `widgets` in it, or `None` when segments are
    /// off. A card may come between two renderings.
    pub fn segments(&self, widgets: &[WidgetSpec]) -> Option<Vec<AnswerSegment>> {
        self.parts.as_deref().map(|parts| place(parts, widgets))
    }

    /// The answer starts again from nothing.
    pub fn clear(&mut self) {
        self.code_cache.clear();
        if let Some(parts) = &mut self.parts {
            parts.clear();
        }
    }
}

fn place(parts: &[Segment], widgets: &[WidgetSpec]) -> Vec<AnswerSegment> {
    let targets: Vec<&str> = parts
        .iter()
        .filter_map(|part| match part {
            Segment::Slot { target, .. } => Some(target.as_str()),
            Segment::Markdown { .. } => None,
        })
        .collect();
    let named: Vec<(&str, &str)> = widgets
        .iter()
        .map(|widget| (widget.name(), widget.kind.as_str()))
        .collect();
    let claims = claim_slots(&targets, &named);
    let card = |index: usize| {
        let widget_id = widgets[index].id.clone();
        AnswerSegment::Card {
            id: format!("c:{widget_id}"),
            widget_id,
        }
    };
    let mut slots = claims.slots.into_iter();
    let mut segments: Vec<AnswerSegment> = parts
        .iter()
        .filter_map(|part| match part {
            Segment::Slot { .. } => slots.next().flatten().map(card),
            Segment::Markdown {
                id,
                html,
                text,
                first,
                after,
                headings,
            } => Some(AnswerSegment::Markdown {
                id: id.clone(),
                html: html.clone(),
                text: text.clone(),
                first: *first,
                after: after.map(block_name),
                headings: headings
                    .iter()
                    .map(|heading| OpenHeading {
                        level: heading.level,
                        text: heading.text.clone(),
                    })
                    .collect(),
            }),
        })
        .collect();
    segments.extend(claims.unplaced.into_iter().map(card));
    segments
}

/// Puts `segments` into a message for the app, if there are any to put.
pub fn insert_into(message: &mut Value, segments: Option<&[AnswerSegment]>) {
    if let Some(segments) = segments {
        message["segments"] = json!(segments);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, slot: Option<&str>, kind: &str) -> WidgetSpec {
        WidgetSpec {
            id: id.to_string(),
            slot: slot.map(str::to_string),
            view: None,
            rev: None,
            kind: kind.to_string(),
            title: String::new(),
            data: Value::Null,
        }
    }

    fn ids(segments: &[AnswerSegment]) -> Vec<&str> {
        segments
            .iter()
            .map(|segment| match segment {
                AnswerSegment::Markdown { id, .. } | AnswerSegment::Card { id, .. } => id.as_str(),
            })
            .collect()
    }

    const ANSWER: &str = "Before.\n\n::widget[agenda]\n\nBetween.\n\n::widget[agenda]\n\n::widget[nothing]\n\nAfter.";

    /// Cards stand where their lines are, also two that Computer gave one
    /// name. One without a line comes last, and a line without a card is gone.
    #[test]
    fn cards_stand_where_their_lines_are() {
        let mut renderer = AnswerRenderer::with_segments(true);
        renderer.render(ANSWER);
        let mut widgets = vec![card("agenda", None, "calendar_agenda")];
        let segments = |widgets: &[WidgetSpec]| renderer.segments(widgets).unwrap();
        assert_eq!(ids(&segments(&[])), ["m0", "m1", "m3"]);
        assert_eq!(ids(&segments(&widgets)), ["m0", "c:agenda", "m1", "m3"]);
        widgets.push(card("trains", None, "transit_board"));
        widgets.push(card("agenda~2", Some("agenda"), "calendar_agenda"));
        assert_eq!(
            ids(&segments(&widgets)),
            ["m0", "c:agenda", "m1", "c:agenda~2", "m3", "c:trains"]
        );
    }

    /// For every step of an answer: no letter of a line for a card is seen, the
    /// ids stay, and the last step is what the complete answer is.
    #[test]
    fn the_line_of_a_card_is_never_seen_while_it_is_written() {
        for on in [false, true] {
            let mut growing = AnswerRenderer::with_segments(on);
            let mut ids_so_far: Vec<String> = Vec::new();
            for end in 1..=ANSWER.len() {
                let html = growing.render_growing(&ANSWER[..end]);
                // An empty one would have the web view show the raw text.
                assert!(html.starts_with("<div"), "{html}");
                assert!(!html.contains(':'), "{end}: {html}");
                let Some(segments) = growing.segments(&[]) else {
                    continue;
                };
                assert!(!json!(segments).to_string().contains("::"), "{end}");
                let now: Vec<String> = ids(&segments).into_iter().map(String::from).collect();
                assert!(
                    now.starts_with(&ids_so_far),
                    "{end}: {ids_so_far:?} {now:?}"
                );
                ids_so_far = now;
            }
            let mut complete = AnswerRenderer::with_segments(on);
            assert_eq!(growing.render_growing(ANSWER), complete.render(ANSWER));
            assert_eq!(growing.segments(&[]), complete.segments(&[]));
        }
        // Complete, it is what was written.
        let mut renderer = AnswerRenderer::with_segments(true);
        assert!(renderer.render("Text.\n\n::wid").contains("::wid"));
        assert!(!renderer.render_growing("Text.\n\n::wid").contains("::wid"));
        assert!(renderer.render_growing("```\n::wid").contains("::wid"));
    }

    #[test]
    fn an_answer_without_text_has_only_its_cards() {
        let mut renderer = AnswerRenderer::with_segments(true);
        let widgets = [card("a", None, "transit_board")];
        assert_eq!(ids(&renderer.segments(&widgets).unwrap()), ["c:a"]);
        renderer.render("Text.");
        assert_eq!(ids(&renderer.segments(&widgets).unwrap()), ["m0", "c:a"]);
        renderer.clear();
        assert_eq!(renderer.segments(&[]), Some(Vec::new()));
    }

    /// The keys and values are those that the app decodes. The answer is the
    /// one that its own tests read, cut into parts.
    #[test]
    fn segments_are_written_as_the_app_reads_them() {
        let answer = include_str!("../../crates/hc-markdown/tests/parts.md");
        let golden: Value =
            serde_json::from_str(include_str!("../../crates/hc-markdown/tests/parts.json"))
                .unwrap();
        let mut renderer = AnswerRenderer::with_segments(true);
        assert_eq!(renderer.render(answer), golden["html"]);
        let widgets = [card("w", None, "transit_board")];
        let sent = json!(renderer.segments(&widgets).unwrap());
        let (last, parts) = sent.as_array().unwrap().split_last().unwrap();
        assert_eq!(*last, json!({"type": "card", "id": "c:w", "widgetId": "w"}));
        let golden = golden["segments"].as_array().unwrap();
        assert_eq!(parts.len(), golden.len());
        assert!(parts.len() > 1);
        for (part, golden) in parts.iter().zip(golden) {
            assert_eq!(part["type"], "markdown");
            assert!(part["text"].is_string() && part["id"].is_string());
            for key in ["html", "first", "after", "headings"] {
                assert_eq!(part[key], golden[key], "{key}");
            }
        }
        assert!(parts.iter().any(|part| part["after"].is_string()));
        assert!(
            parts
                .iter()
                .any(|part| part["headings"][0]["level"].is_u64())
        );
    }

    #[test]
    fn without_the_switch_there_are_none() {
        let mut off = AnswerRenderer::new();
        let mut on = AnswerRenderer::with_segments(true);
        assert_eq!(off.render(ANSWER), on.render(ANSWER));
        assert_eq!(off.segments(&[]), None);
        let mut message = json!({"type": "stream_chunk"});
        insert_into(&mut message, None);
        assert_eq!(message, json!({"type": "stream_chunk"}));
    }

    /// `cargo test --release segments::tests::timing -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement, not a check"]
    fn timing() {
        let once = include_str!("../../crates/hc-markdown/tests/parts.md");
        let mut answer = String::new();
        while answer.len() < 28 * 1024 {
            answer.push_str(once);
            answer.push('\n');
        }
        let mut cut = 28 * 1024;
        while !answer.is_char_boundary(cut) {
            cut -= 1;
        }
        answer.truncate(cut);
        for on in [false, true] {
            let mut renderer = AnswerRenderer::with_segments(on);
            renderer.render(&answer);
            let mut render = Vec::new();
            let mut message = Vec::new();
            let mut bytes = 0;
            for _ in 0..200 {
                let start = std::time::Instant::now();
                let html = renderer.render(&answer);
                let segments = renderer.segments(&[]);
                render.push(start.elapsed());
                let start = std::time::Instant::now();
                let mut chunk = json!({"type": "stream_chunk", "html": html});
                insert_into(&mut chunk, segments.as_deref());
                bytes = chunk.to_string().len();
                message.push(start.elapsed());
            }
            render.sort();
            message.sort();
            println!(
                "segments {on}: {} bytes of Markdown, render {:?} (p95 {:?}), JSON {:?}, {bytes} bytes, {} parts",
                answer.len(),
                render[100],
                render[190],
                message[100],
                renderer.parts.as_ref().map_or(0, Vec::len),
            );
        }
    }
}
