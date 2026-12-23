//! TeX to MathML, for the web views and as the input of [`crate::math`].

use pulldown_latex::config::{DisplayMode, RenderConfig};

/// `None` if `tex` is empty or not understood.
pub(crate) fn mathml(tex: &str, display: bool) -> Option<String> {
    // `disarm_html` rewrites `<` inside math spans to `\lt `, which
    // `pulldown-latex` supports natively.
    let tex = tex.trim();
    if tex.is_empty() {
        return None;
    }
    let storage = pulldown_latex::Storage::new();
    let events = pulldown_latex::Parser::new(tex, &storage)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let config = RenderConfig {
        display_mode: if display {
            DisplayMode::Block
        } else {
            DisplayMode::Inline
        },
        ..RenderConfig::default()
    };
    let mut raw = String::new();
    pulldown_latex::push_mathml(
        &mut raw,
        events.into_iter().map(Ok::<_, std::convert::Infallible>),
        config,
    )
    .ok()?;
    (raw.contains("<math") && !raw.contains("<merror")).then(|| escape_mathml_text_angles(&raw))
}

/// `pulldown-latex` 0.8 writes `<` and `>` raw inside `<mo><</mo>` for
/// `Content::Relation`. Escape any non-tag `<` / `>` in text positions so the
/// resulting MathML is valid, safe HTML5.
fn escape_mathml_text_angles(mathml: &str) -> String {
    let mut out = String::with_capacity(mathml.len() + 8);
    let bytes = mathml.as_bytes();
    let mut in_tag = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_tag {
            if b == b'>' {
                in_tag = false;
            }
            out.push(b as char);
            i += 1;
        } else if b == b'<' {
            let next = bytes.get(i + 1).copied().unwrap_or(0);
            if next == b'/' || next.is_ascii_alphabetic() {
                in_tag = true;
                out.push('<');
            } else {
                out.push_str("&lt;");
            }
            i += 1;
        } else if b == b'>' {
            out.push_str("&gt;");
            i += 1;
        } else {
            let ch = mathml[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}
