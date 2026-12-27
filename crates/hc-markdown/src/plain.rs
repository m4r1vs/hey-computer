//! An answer as the text of a notification: no Markdown markers, no addresses,
//! and no blank lines, because Android collapses them. It walks the tree, so a
//! notification says what the app then shows.

use crate::tree::{Block, Inline, build};

pub fn plain_text(markdown: &str) -> String {
    // The colours of a code block are not worth loading the grammars for.
    let document = build(markdown, |_, _| Vec::new());
    block_lines(&document.blocks, Folded::Hidden).join("\n")
}

/// The same text of `blocks`, with every details block unfolded: what a reader
/// can find in them.
pub(crate) fn unfolded_text(blocks: &[Block]) -> String {
    block_lines(blocks, Folded::Shown).join("\n")
}

/// What becomes of the inside of a details block that starts folded.
#[derive(Clone, Copy, PartialEq)]
enum Folded {
    Hidden,
    Shown,
}

fn block_lines(blocks: &[Block], folded: Folded) -> Vec<String> {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            Block::Heading { content, .. } | Block::Paragraph { content } => {
                push_lines(&mut out, &inline_text(content));
            }
            Block::Rule => {}
            Block::List { start, items, .. } => {
                for (i, item) in items.iter().enumerate() {
                    let marker = match (item.checked, start) {
                        (Some(true), _) => "☑ ".to_string(),
                        (Some(false), _) => "☐ ".to_string(),
                        (None, Some(first)) => format!("{}. ", first + i as u64),
                        (None, None) => "• ".to_string(),
                    };
                    out.extend(prefixed(&marker, "  ", &item.blocks, folded));
                }
            }
            Block::Quote { blocks } => out.extend(block_lines(blocks, folded)),
            Block::Callout { title, blocks, .. } => {
                out.extend(prefixed(&format!("{title}: "), "", blocks, folded));
            }
            Block::Details {
                open,
                summary,
                blocks,
            } => {
                let open = *open || folded == Folded::Shown;
                let marker = if open { "▾" } else { "▸" };
                push_lines(&mut out, &format!("{marker} {}", inline_text(summary)));
                if open {
                    out.extend(block_lines(blocks, folded));
                }
            }
            Block::Code { raw, .. } => push_lines(&mut out, raw),
            Block::Table { header, rows, .. } => {
                for row in std::iter::once(header).chain(rows) {
                    let cells: Vec<String> = row
                        .iter()
                        .map(|cell| inline_text(cell))
                        .filter(|cell| !cell.is_empty())
                        .collect();
                    push_lines(&mut out, &cells.join(" · "));
                }
            }
            Block::Math { tex } => push_lines(&mut out, tex),
            Block::Footnote { number, blocks, .. } => {
                out.extend(prefixed(&format!("[{number}] "), "", blocks, folded));
            }
            Block::WidgetSlot { .. } => {}
        }
    }
    out
}

fn push_lines(out: &mut Vec<String>, text: &str) {
    out.extend(
        text.lines()
            .map(str::trim_end)
            .filter(|line| !line.is_empty())
            .map(str::to_string),
    );
}

/// The lines of `blocks` with `first` before the first one and `rest` before
/// the others.
fn prefixed(first: &str, rest: &str, blocks: &[Block], folded: Folded) -> Vec<String> {
    let mut lines = block_lines(blocks, folded);
    if lines.is_empty() {
        lines.push(String::new());
    }
    for (i, line) in lines.iter_mut().enumerate() {
        line.insert_str(0, if i == 0 { first } else { rest });
    }
    lines
}

pub(crate) fn inline_text(content: &[Inline]) -> String {
    let mut out = String::new();
    for inline in content {
        match inline {
            Inline::Text { text } | Inline::Code { text } => out.push_str(text),
            Inline::Math { tex } | Inline::DisplayMath { tex } => out.push_str(tex),
            Inline::SoftBreak => out.push(' '),
            Inline::HardBreak => out.push('\n'),
            Inline::Strong { content }
            | Inline::Emphasis { content }
            | Inline::Strike { content }
            | Inline::Link { content, .. } => out.push_str(&inline_text(content)),
            Inline::Image { alt, .. } if alt.is_empty() => out.push_str("[image]"),
            Inline::Image { alt, .. } => out.push_str(alt),
            Inline::FootnoteRef { number, .. } => out.push_str(&format!("[{number}]")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::plain_text;

    #[test]
    fn notification_text_has_no_markers_and_no_blank_lines() {
        let md = "\
# Trip *plan*

Take the **train** at `9:41`, see [the map](https://example.org/map),
it is ~~late~~ on time.

- milk
- eggs
  - brown

3. three
4. four

- [x] booked
- [ ] packed

> [!TIP]
> Bring <water>.

> quoted

| Day | Weather |
|---|--:|
| Mon | sun |
| Tue | |

---

$$
a < b
$$

![A chart](https://example.org/c.png) and $x^2$[^1]

```sh
make

make install
```

[^1]: By hand.
";
        assert_eq!(
            plain_text(md),
            "\
Trip plan
Take the train at 9:41, see the map, it is late on time.
• milk
• eggs
  • brown
3. three
4. four
☑ booked
☐ packed
Tip: Bring <water>.
quoted
Day · Weather
Mon · sun
Tue
a < b
A chart and x^2[1]
make
make install
[1] By hand."
        );
        assert_eq!(plain_text(" \n"), "");
        assert_eq!(
            plain_text("a Vec<String> of 5 < 6"),
            "a Vec<String> of 5 < 6"
        );
    }
}
