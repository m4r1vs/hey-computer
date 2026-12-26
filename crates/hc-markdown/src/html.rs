//! The desktop's HTML: native MathML, callouts, and interactive
//! Shiki/Flexoki code blocks.

use std::collections::HashMap;

use pulldown_cmark::{CowStr, Event, LinkType, Tag, TagEnd};

use crate::highlight::{escape_html, highlight_code, strip_final_newline};
use crate::mathml::mathml;
use crate::pieces::{CalloutKind, ImageTarget, Piece, pieces, prepare};

/// Cache of already-highlighted code blocks keyed by `(lang, raw_code)` so
/// streaming re-renders don't re-run `syntect` on unchanged blocks.
pub type CodeHighlightCache = HashMap<(String, String), String>;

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
    render_markdown_inner(markdown, None, false)
}

/// Like [`render_markdown`], optionally reusing highlighted code-block HTML
/// across repeated streaming renders.
pub fn render_markdown_cached(
    markdown: &str,
    code_cache: Option<&mut CodeHighlightCache>,
) -> String {
    render_markdown_inner(markdown, code_cache, true)
}

fn render_markdown_inner(
    markdown: &str,
    mut code_cache: Option<&mut CodeHighlightCache>,
    interactive: bool,
) -> String {
    let safe_md = prepare(markdown);
    let mut code_index = 0usize;
    let events = pieces(&safe_md).into_iter().map(|piece| match piece {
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
        Piece::WidgetSlot { target } => {
            if interactive {
                // Close `.markdown-content` around the slot so mounted widgets
                // never inherit editorial prose typography, and mark subsequent
                // chunks with `markdown-content-cont` so drop-cap stays on the
                // first prose block only.
                Event::Html(
                    format!(
                        "</div><div class=\"widget-slot\" data-widget-slot=\"{}\"></div><div class=\"markdown-content markdown-content-cont\">",
                        escape_html(&target)
                    )
                    .into(),
                )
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

    let mut out = String::with_capacity(safe_md.len() * 2 + 64);
    out.push_str("<div class=\"markdown-content\">");
    pulldown_cmark::html::push_html(&mut out, events.flatten());
    out.push_str("</div>");
    out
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
    use super::{render_markdown, render_markdown_for_export};
    use crate::export_text::markdown_to_plain_text;
    use crate::plain::plain_text;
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

        // Static exports, plain notifications, and Android tree strip the slot cleanly.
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
        assert_eq!(doc.blocks.len(), 3);
        assert!(matches!(doc.blocks[0], Block::Heading { .. }));
        assert!(matches!(doc.blocks[1], Block::Paragraph { .. }));
        assert!(matches!(doc.blocks[2], Block::Paragraph { .. }));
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
