//! `<details>` with a `<summary>`, the only HTML an answer may use.
//!
//! The parser gives an HTML block as raw text, and
//! [`crate::disarm::disarm_html`] leaves no tag to find. So [`mark`] first
//! turns the tags into paragraphs that start with a character no text holds,
//! and [`pair`] turns those into pieces. No tag of the author reaches a web
//! view: the desktop writes its own.

use std::borrow::Cow;

use pulldown_cmark::{Event, Tag, TagEnd};

use crate::disarm::{FenceState, find_closing_backticks};
use crate::pieces::Piece;

// Unicode keeps these for internal use, so no font and no language has them.
const CLOSED: char = '\u{FDD0}';
const OPEN: char = '\u{FDD1}';
const END: char = '\u{FDD2}';
const MARKS: [(char, &str); 3] = [
    (CLOSED, "<details>"),
    (OPEN, "<details open>"),
    (END, "</details>"),
];

/// What people put around a summary to make it bold, which it is anyway.
const SUMMARY_TAGS: [&str; 6] = ["b", "strong", "i", "em", "u", "code"];

/// `markdown` with every details block as marked paragraphs of its own.
pub(crate) fn mark(markdown: &str) -> Cow<'_, str> {
    let is_mark = |c| MARKS.iter().any(|(mark, _)| *mark == c);
    if !markdown.contains("<details") && !markdown.contains(is_mark) {
        return Cow::Borrowed(markdown);
    }
    let source = markdown.replace(is_mark, "");
    let mut rest = source.as_str();
    let mut out = String::with_capacity(rest.len() + 64);
    let mut fence = FenceState::default();
    let mut depth = 0usize;
    while !rest.is_empty() {
        let line_end = rest.find('\n').map_or(rest.len(), |i| i + 1);
        let prefix_len = container_prefix(&rest[..line_end]);
        let (prefix, text) = rest.split_at(prefix_len);
        if fence.step(&text[..line_end - prefix_len], false)
            || (depth == 0 && details_start(text).is_none())
        {
            out.push_str(&rest[..line_end]);
            rest = &rest[line_end..];
            continue;
        }
        // The same quote and list item on the next line.
        let inside: String = prefix
            .chars()
            .map(|c| if c == '>' { '>' } else { ' ' })
            .collect();
        let blank = format!("{}\n", inside.trim_end());
        if prefix == inside && details_start(text).is_some() {
            out.push_str(&blank);
        }
        out.push_str(prefix);
        rest = mark_line(text, &inside, &blank, &mut depth, &mut out);
    }
    Cow::Owned(out)
}

/// Mark the tags up to the end of the line and return what follows. A summary
/// may take it further than that line.
fn mark_line<'a>(
    mut rest: &'a str,
    inside: &str,
    blank: &str,
    depth: &mut usize,
    out: &mut String,
) -> &'a str {
    let mut at_start = true;
    loop {
        if at_start && let Some((mark, summary, after)) = details_start(rest) {
            *depth += 1;
            out.push(mark);
            out.push_str(&summary);
            out.push('\n');
            out.push_str(blank);
            out.push_str(inside);
            rest = after.trim_start_matches([' ', '\t']);
            continue;
        }
        if *depth > 0
            && let Some(after) = rest.strip_prefix("</details>")
        {
            *depth -= 1;
            out.push('\n');
            out.push_str(blank);
            out.push_str(inside);
            out.push(END);
            out.push('\n');
            out.push_str(blank);
            out.push_str(inside);
            rest = after.trim_start_matches([' ', '\t']);
            at_start = true;
            continue;
        }
        let Some(c) = rest.chars().next() else {
            return rest;
        };
        let len = match c {
            '`' => {
                let run = rest.bytes().take_while(|&b| b == b'`').count();
                let line = rest.lines().next().unwrap_or(rest);
                find_closing_backticks(&line.as_bytes()[run..], run).map_or(run, |end| run + end)
            }
            '\\' if rest[1..].starts_with(['<', '`', '\\']) => 2,
            _ => c.len_utf8(),
        };
        out.push_str(&rest[..len]);
        rest = &rest[len..];
        if c == '\n' {
            return rest;
        }
        at_start = false;
    }
}

/// The mark, the summary on one line, and what follows, if a details block
/// starts here. A sentence that starts with the word `<details>` is none.
fn details_start(text: &str) -> Option<(char, String, &str)> {
    let (mark, after) = [CLOSED, OPEN].iter().find_map(|&mark| {
        let tag = MARKS.iter().find(|(m, _)| *m == mark)?.1;
        Some((mark, text.strip_prefix(tag)?))
    })?;
    let next = after.trim_start_matches(|c: char| c.is_whitespace() || c == '>');
    let Some(summary) = next.strip_prefix("<summary>") else {
        let line = after.lines().next().unwrap_or("");
        return line.trim().is_empty().then(|| (mark, String::new(), after));
    };
    let (summary, after) = summary.split_once("</summary>").unwrap_or_else(|| {
        // Still being written.
        summary.split_at(summary.find('\n').unwrap_or(summary.len()))
    });
    let mut line = summary
        .lines()
        .map(|line| line.trim_start_matches([' ', '\t', '>']).trim_end())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    for tag in SUMMARY_TAGS {
        line = line
            .replace(&format!("<{tag}>"), "")
            .replace(&format!("</{tag}>"), "");
    }
    Some((mark, line, after))
}

/// How much of `line` only says which quote or list item it is in.
fn container_prefix(line: &str) -> usize {
    let mut len = 0;
    loop {
        let rest = &line[len..];
        let blanks = rest.len() - rest.trim_start_matches([' ', '\t', '>']).len();
        len += blanks;
        let rest = &line[len..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let marker = match rest.as_bytes().get(digits) {
            Some(b'.' | b')') if (1..=9).contains(&digits) => digits + 1,
            Some(b'-' | b'*' | b'+') if digits == 0 => 1,
            _ => return len,
        };
        if !rest[marker..].starts_with([' ', '\t']) {
            return len;
        }
        len += marker;
    }
}

enum Container {
    Summary,
    Details,
    Other,
}

/// Turn the marked paragraphs into pieces, each start with its end in the same
/// quote or list item: whoever reads the pieces counts on that.
pub(crate) fn pair(pieces: Vec<Piece<'_>>) -> Vec<Piece<'_>> {
    let mut out = Vec::with_capacity(pieces.len());
    let mut open: Vec<Container> = Vec::new();
    let mut pieces = pieces.into_iter().peekable();
    while let Some(piece) = pieces.next() {
        match piece {
            Piece::Event(Event::Start(Tag::Paragraph)) => {
                let first = match pieces.peek() {
                    Some(Piece::Event(Event::Text(text))) => text.chars().next(),
                    _ => None,
                };
                match first {
                    Some(mark @ (CLOSED | OPEN)) => {
                        out.push(Piece::DetailsStart { open: mark == OPEN });
                        open.push(Container::Summary);
                        if let Some(Piece::Event(Event::Text(text))) = pieces.next() {
                            let text = text[mark.len_utf8()..].to_string();
                            let empty = text.is_empty()
                                && matches!(pieces.peek(), Some(Piece::Event(Event::End(_))));
                            let text = if empty { "Details".into() } else { text };
                            out.push(Piece::Event(Event::Text(text.into())));
                        }
                    }
                    Some(END) => {
                        // Its text and its end.
                        pieces.nth(1);
                        if matches!(open.last(), Some(Container::Details)) {
                            open.pop();
                            out.push(Piece::DetailsEnd);
                        }
                    }
                    _ => {
                        open.push(Container::Other);
                        out.push(piece);
                    }
                }
            }
            Piece::Event(Event::Start(_)) | Piece::CalloutStart(_) | Piece::ImageStart { .. } => {
                open.push(Container::Other);
                out.push(piece);
            }
            Piece::Event(Event::End(TagEnd::Paragraph))
                if matches!(open.last(), Some(Container::Summary)) =>
            {
                open.pop();
                open.push(Container::Details);
                out.push(Piece::SummaryEnd);
            }
            Piece::Event(Event::End(_)) | Piece::CalloutEnd => {
                while matches!(open.pop(), Some(Container::Details)) {
                    out.push(Piece::DetailsEnd);
                }
                out.push(piece);
            }
            // Marks that made no paragraph, as in indented code.
            Piece::Event(Event::Text(text)) => {
                out.push(Piece::Event(Event::Text(
                    unmark(&text).map_or(text, Into::into),
                )));
            }
            Piece::Code { lang, raw } => out.push(Piece::Code {
                lang,
                raw: unmark(&raw).unwrap_or(raw),
            }),
            // Widget slots are only valid at the top level, never inside `<details>`.
            Piece::WidgetSlot { target, .. } if !open.is_empty() => {
                out.push(Piece::Event(Event::Start(Tag::Paragraph)));
                out.push(Piece::Event(Event::Text(
                    format!("::widget[{target}]").into(),
                )));
                out.push(Piece::Event(Event::End(TagEnd::Paragraph)));
            }
            other => out.push(other),
        }
    }
    // Not closed yet while the answer is being written.
    for container in open {
        if matches!(container, Container::Details) {
            out.push(Piece::DetailsEnd);
        }
    }
    out
}

fn unmark(text: &str) -> Option<String> {
    text.contains(|c| MARKS.iter().any(|(mark, _)| *mark == c))
        .then(|| {
            MARKS.iter().fold(text.to_string(), |text, (mark, tag)| {
                text.replace(*mark, tag)
            })
        })
}

#[cfg(test)]
mod tests {
    use crate::html::render_markdown;
    use crate::plain::plain_text;
    use crate::tree::{Block, parse};

    fn html(md: &str) -> String {
        let html = render_markdown(md);
        assert_eq!(
            html.matches("<details").count(),
            html.matches("</details>").count(),
            "{html}"
        );
        assert!(
            !html.contains(['\u{FDD0}', '\u{FDD1}', '\u{FDD2}']),
            "{html}"
        );
        html
    }

    const ONE: &str = "<details class=\"md-details\"><summary>";

    #[test]
    fn details_on_one_line_or_several() {
        let one = html(
            "Before.\n<details><summary>Click to expand details</summary>Hidden content inside a `<details>` block.</details>\nAfter.",
        );
        assert!(
            one.contains(&format!("{ONE}Click to expand details</summary><div class=\"details-body\">\n<p>Hidden content inside a <code>&lt;details&gt;</code> block.</p>\n</div></details>")),
            "{one}"
        );
        assert!(
            one.contains("<p>Before.</p>") && one.contains("<p>After.</p>"),
            "{one}"
        );

        let long = html(
            "<details open>\n<summary>\n  <b>All</b> `x`\n</summary>\n\n- a\n- b\n\n```html\n</details>\n```\n\n<details>\n<summary>Inner</summary>\nDeep\n</details>\n\n</details>\n\n# After",
        );
        assert!(
            long.contains(
                "<details class=\"md-details\" open><summary>All <code>x</code></summary>"
            ),
            "{long}"
        );
        assert!(long.contains("<li>a</li>") && long.contains(ONE), "{long}");
        assert!(
            long.ends_with("</div></details>\n<h1>After</h1>\n</div>"),
            "{long}"
        );
    }

    #[test]
    fn details_stay_in_their_quote_or_item() {
        for md in [
            "> <details><summary>S</summary>\n>\n> Text\n>\n> </details>\n\nAfter",
            "- <details><summary>S</summary>\n\n  Text\n\n  </details>\n- After",
            "1. Item\n\n    <details>\n    <summary>S</summary>\n\n    Text\n\n    </details>\n\nAfter",
            // Closed in the wrong place, or not at all.
            "> <details><summary>S</summary>\n>\n> Text\n\n</details>\n\nAfter",
            "- <details><summary>S</summary>\n\n  Text\n\nAfter",
            "<details><summary>S</summary>\n\n> Text\n> </details>\n\nAfter",
        ] {
            let html = html(md);
            assert!(html.contains(&format!("{ONE}S</summary>")), "{md}\n{html}");
            assert!(
                html.contains("Text") && html.contains("After"),
                "{md}\n{html}"
            );
            parse(md);
        }
    }

    #[test]
    fn every_beginning_of_a_details_block_renders() {
        let md = "Hi\n\n<details><summary>**S** 1</summary>\n\n- a\n\n  > b\n\n</details>\n\nBye";
        for (end, _) in md.char_indices() {
            html(&md[..end]);
            parse(&md[..end]);
        }
    }

    #[test]
    fn everything_else_stays_text() {
        for md in [
            "<details> is a tag of HTML.",
            "The <details> tag.",
            "</details>",
            "`<details>`",
            "```\n<details>\n<summary>S</summary>\n</details>\n```",
            "> ```\n> <details>\n> ```",
            "- ```\n  <details>\n  ```",
            "    <details>\n    <summary>S</summary>",
            "<details onclick=\"x()\"><summary>S</summary>",
            "\u{FDD0}S\n\n\u{FDD2}",
        ] {
            assert!(!html(md).contains("<details"), "{md}");
        }
        let html = html(
            "<details><summary><img src=x onerror=y()></summary><script>z()</script></details>",
        );
        assert!(
            !html.contains("<img") && !html.contains("<script"),
            "{html}"
        );
        assert!(html.contains("&lt;script&gt;"), "{html}");
    }

    #[test]
    fn tree_and_plain_text() {
        let md = "<details><summary>More *here*</summary>\n\nText\n\n</details>\n\n<details open>\n\nShown\n\n</details>";
        match &parse(md).blocks[..] {
            [
                Block::Details {
                    open: false,
                    summary,
                    blocks,
                },
                Block::Details {
                    open: true,
                    blocks: shown,
                    ..
                },
            ] => {
                assert_eq!(summary.len(), 2);
                assert_eq!((blocks.len(), shown.len()), (1, 1));
            }
            other => panic!("{other:?}"),
        }
        // What is folded away in the app is not in the notification either.
        assert_eq!(plain_text(md), "▸ More here\n▾ Details\nShown");
    }
}
