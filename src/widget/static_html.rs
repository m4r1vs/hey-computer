//! Pure-Rust static `Card -> HTML` renderer for standalone `.html` exports.
//!
//! Renders declarative [`Card`] trees into self-contained, JavaScript-free HTML
//! with strict HTML escaping (never interpolating raw markup or untrusted URLs).

use std::fmt::Write as _;

use markdown_reformed::highlight::escape_html;

use crate::widget::tree::{
    Card, Cover, DiffOp, Entry, Node, PeopleGroup, Point, Portion, Run, TextRole, Token, Tone,
};

/// Render a [`Card`] to a static HTML `<section class="hc-card hc-card-static">` block.
pub fn render_card_static_html(card: &Card) -> String {
    let mut out = String::with_capacity(512);
    out.push_str("<section class=\"hc-card hc-card-static\">");
    let has_cover_first = matches!(card.children.first(), Some(Node::Cover { .. }));
    if !has_cover_first {
        out.push_str("<header class=\"hc-card-head\">");
        let _ = write!(
            out,
            "<div class=\"hc-card-title\">{}</div>",
            escape_html(&card.title)
        );
        if let Some(sub) = card.subtitle.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                "<div class=\"hc-card-subtitle\">{}</div>",
                escape_html(sub)
            );
        }
        out.push_str("</header>");
    }
    out.push_str("<div class=\"hc-card-body\">");
    for child in &card.children {
        write_node(&mut out, child);
    }
    out.push_str("</div></section>\n");
    out
}

fn tone_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Neutral => "hc-tone-neutral",
        Tone::Accent => "hc-tone-accent",
        Tone::Good => "hc-tone-good",
        Tone::Warn => "hc-tone-warn",
        Tone::Bad => "hc-tone-bad",
    }
}

fn token_class(token: Token) -> &'static str {
    match token {
        Token::Fg => "tk-fg",
        Token::Comment => "tk-comment",
        Token::Kw => "tk-kw",
        Token::Decl => "tk-decl",
        Token::Num => "tk-num",
        Token::Op => "tk-op",
        Token::Type => "tk-type",
        Token::Prim => "tk-prim",
        Token::Str => "tk-str",
        Token::Fn => "tk-fn",
        Token::Const => "tk-const",
        Token::Meta => "tk-meta",
        Token::Module => "tk-module",
        Token::Del => "tk-del",
        Token::Title => "tk-title",
        Token::Strong => "tk-strong",
        Token::Em => "tk-em",
    }
}

fn is_safe_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:")
}

fn format_portion_default(p: &Portion) -> Option<String> {
    let amt = p.amounts.first()?;
    let unit = p.units.first().map(String::as_str).unwrap_or("");
    if unit.is_empty() {
        Some(amt.clone())
    } else {
        Some(format!("{amt} {unit}"))
    }
}

fn write_runs(out: &mut String, runs: &[Run]) {
    for run in runs {
        let _ = write!(
            out,
            "<span class=\"{}\">{}</span>",
            token_class(run.token),
            escape_html(&run.text)
        );
    }
}

fn write_cover(out: &mut String, cover: &Cover) {
    out.push_str("<div class=\"hc-cover\">");
    if let Some(over) = cover.over.as_deref() {
        let _ = write!(
            out,
            "<div class=\"hc-cover-over\">{}</div>",
            escape_html(over)
        );
    }
    if let Some(over_note) = cover.over_note.as_deref() {
        let _ = write!(
            out,
            "<div class=\"hc-cover-over-note\">{}</div>",
            escape_html(over_note)
        );
    }
    if let Some(fig) = cover.figure.as_deref() {
        let _ = write!(
            out,
            "<div class=\"hc-cover-figure\">{}</div>",
            escape_html(fig)
        );
    }
    if let Some(title) = cover.title.as_deref() {
        let _ = write!(
            out,
            "<div class=\"hc-cover-title\">{}</div>",
            escape_html(title)
        );
    }
    if let Some(note) = cover.note.as_deref() {
        let _ = write!(
            out,
            "<div class=\"hc-cover-note\">{}</div>",
            escape_html(note)
        );
    }
    if let Some(track) = &cover.track {
        out.push_str("<div class=\"hc-track\">");
        for stop in &track.stops {
            let _ = write!(out, "<span class=\"hc-badge\">{}", escape_html(&stop.label));
            if let Some(v) = stop.value.as_deref() {
                let _ = write!(out, ": {}", escape_html(v));
            }
            out.push_str("</span>");
        }
        out.push_str("</div>");
    }
    if !cover.figures.is_empty() {
        out.push_str("<dl class=\"hc-cover-figures\">");
        for f in &cover.figures {
            let _ = write!(
                out,
                "<div><dt>{}</dt><dd>{}{}</dd></div>",
                escape_html(&f.label),
                escape_html(&f.value),
                f.unit
                    .as_deref()
                    .map(|u| format!(" {}", escape_html(u)))
                    .unwrap_or_default()
            );
        }
        out.push_str("</dl>");
    }
    out.push_str("</div>");
}

fn write_course(out: &mut String, points: &[Point]) {
    if points.is_empty() {
        return;
    }
    out.push_str("<div class=\"hc-course\">");
    for pt in points {
        out.push_str("<div class=\"hc-course-point\">");
        let _ = write!(
            out,
            "<span class=\"hc-course-label\">{}</span>",
            escape_html(&pt.label)
        );
        match (pt.low, pt.high) {
            (Some(lo), Some(hi)) => {
                let _ = write!(out, "<span class=\"hc-course-temp\">{lo}°–{hi}°</span>");
            }
            (None, Some(hi)) | (Some(hi), None) => {
                let _ = write!(out, "<span class=\"hc-course-temp\">{hi}°</span>");
            }
            (None, None) => {}
        }
        if let Some(amt) = pt.amount_text.as_deref() {
            let _ = write!(
                out,
                "<span class=\"hc-course-amt\">{}</span>",
                escape_html(amt)
            );
        }
        if let Some(extra) = pt.extra.as_deref() {
            let _ = write!(
                out,
                "<span class=\"hc-course-extra {}\">{}</span>",
                tone_class(pt.tone),
                escape_html(extra)
            );
        }
        out.push_str("</div>");
    }
    out.push_str("</div>");
}

fn write_agenda(out: &mut String, entries: &[Entry]) {
    out.push_str("<div class=\"hc-agenda\">");
    for entry in entries {
        out.push_str("<div class=\"hc-agenda-entry\">");
        if let Some(when) = entry.when.as_deref() {
            let _ = write!(
                out,
                "<span class=\"hc-agenda-when\">{}</span>",
                escape_html(when)
            );
        }
        let _ = write!(
            out,
            "<span class=\"hc-agenda-title\">{}</span>",
            escape_html(&entry.title)
        );
        if let Some(sub) = entry.subtitle.as_deref() {
            let _ = write!(
                out,
                "<span class=\"hc-agenda-sub\">{}</span>",
                escape_html(sub)
            );
        }
        for note in &entry.notes {
            let _ = write!(
                out,
                "<span class=\"hc-badge {}\">{}</span>",
                tone_class(note.tone),
                escape_html(&note.text)
            );
        }
        out.push_str("</div>");
    }
    out.push_str("</div>");
}

fn write_people(out: &mut String, groups: &[PeopleGroup]) {
    out.push_str("<div class=\"hc-people\">");
    for group in groups {
        out.push_str("<div class=\"hc-people-group\">");
        let _ = write!(
            out,
            "<div class=\"hc-people-label\">{}</div>",
            escape_html(&group.label)
        );
        for person in &group.people {
            let _ = write!(
                out,
                "<span class=\"hc-badge\">{}</span>",
                escape_html(&person.name)
            );
        }
        if let Some(more) = group.more.as_deref() {
            let _ = write!(out, "<span class=\"hc-note\">{}</span>", escape_html(more));
        }
        out.push_str("</div>");
    }
    out.push_str("</div>");
}

fn write_node(out: &mut String, node: &Node) {
    match node {
        Node::Section { title, children } => {
            out.push_str("<div class=\"hc-section\">");
            if let Some(t) = title.as_deref().filter(|s| !s.is_empty()) {
                let _ = write!(
                    out,
                    "<h4 class=\"hc-section-title\">{}</h4>",
                    escape_html(t)
                );
            }
            for child in children {
                write_node(out, child);
            }
            out.push_str("</div>");
        }
        Node::Row { children } => {
            out.push_str("<div class=\"hc-row\">");
            for child in children {
                write_node(out, child);
            }
            out.push_str("</div>");
        }
        Node::Grid { children } => {
            out.push_str("<div class=\"hc-grid\">");
            for child in children {
                write_node(out, child);
            }
            out.push_str("</div>");
        }
        Node::Split { children } => {
            out.push_str("<div class=\"hc-split\">");
            for child in children {
                write_node(out, child);
            }
            out.push_str("</div>");
        }
        Node::List { numbered, children } => {
            let tag = if *numbered { "ol" } else { "ul" };
            let _ = write!(out, "<{tag} class=\"hc-list\">");
            for child in children {
                out.push_str("<li>");
                write_node(out, child);
                out.push_str("</li>");
            }
            let _ = write!(out, "</{tag}>");
        }
        Node::Item {
            title,
            subtitle,
            meta,
            tone,
            url,
            checked,
            portion,
            children,
            ..
        } => {
            let _ = write!(out, "<div class=\"hc-item {}\">", tone_class(*tone));
            if let Some(done) = checked {
                out.push_str(if *done { "[x] " } else { "[ ] " });
            }
            if let Some(p_text) = portion.as_ref().and_then(format_portion_default) {
                let _ = write!(
                    out,
                    "<span class=\"hc-item-portion\">{}</span> ",
                    escape_html(&p_text)
                );
            }
            if let Some(u) = url.as_deref().filter(|u| is_safe_url(u)) {
                let _ = write!(
                    out,
                    "<a href=\"{}\">{}</a>",
                    escape_html(u),
                    escape_html(title)
                );
            } else {
                let _ = write!(
                    out,
                    "<span class=\"hc-item-title\">{}</span>",
                    escape_html(title)
                );
            }
            if let Some(sub) = subtitle.as_deref().filter(|s| !s.is_empty()) {
                let _ = write!(
                    out,
                    " <span class=\"hc-item-sub\">{}</span>",
                    escape_html(sub)
                );
            }
            if portion.is_none()
                && let Some(m) = meta.as_deref().filter(|s| !s.is_empty())
            {
                let _ = write!(
                    out,
                    " <span class=\"hc-item-meta\">{}</span>",
                    escape_html(m)
                );
            }
            for child in children {
                write_node(out, child);
            }
            out.push_str("</div>");
        }
        Node::Disclosure {
            title, children, ..
        } => {
            let _ = write!(
                out,
                "<details class=\"md-details\" open><summary>{}</summary><div class=\"details-body\">",
                escape_html(title)
            );
            for child in children {
                write_node(out, child);
            }
            out.push_str("</div></details>");
        }
        Node::Text { text, role, tone } => {
            let cls = match role {
                TextRole::Lead => "hc-text-lead",
                TextRole::Note => "hc-text-note",
                TextRole::Quote => "hc-text-quote",
                TextRole::Body => "hc-text-body",
            };
            let _ = write!(
                out,
                "<p class=\"{cls} {}\">{}</p>",
                tone_class(*tone),
                escape_html(text)
            );
        }
        Node::Badge { text, tone, .. } => {
            let _ = write!(
                out,
                "<span class=\"hc-badge {}\">{}</span>",
                tone_class(*tone),
                escape_html(text)
            );
        }
        Node::Code { lang, text, lines } => {
            let _ = write!(
                out,
                "<pre class=\"shiki-flexoki\" data-lang=\"{}\"><code>",
                escape_html(lang.as_deref().unwrap_or("text"))
            );
            if !lines.is_empty() {
                for line in lines {
                    out.push_str("<span class=\"line\">");
                    write_runs(out, line);
                    out.push_str("</span>\n");
                }
            } else {
                out.push_str(&escape_html(text));
            }
            out.push_str("</code></pre>");
        }
        Node::Diff {
            before,
            after,
            lines,
            ..
        } => {
            out.push_str("<pre class=\"shiki-flexoki hc-diff\"><code>");
            if !lines.is_empty() {
                for line in lines {
                    let (cls, sign) = match line.op {
                        DiffOp::Del => ("hc-diff-del", "- "),
                        DiffOp::Add => ("hc-diff-add", "+ "),
                        DiffOp::Same => ("hc-diff-same", "  "),
                    };
                    let _ = write!(out, "<span class=\"line {cls}\">{sign}");
                    write_runs(out, &line.runs);
                    out.push_str("</span>\n");
                }
            } else {
                for l in before.lines() {
                    let _ = writeln!(
                        out,
                        "<span class=\"line hc-diff-del\">- {}</span>",
                        escape_html(l)
                    );
                }
                for l in after.lines() {
                    let _ = writeln!(
                        out,
                        "<span class=\"line hc-diff-add\">+ {}</span>",
                        escape_html(l)
                    );
                }
            }
            out.push_str("</code></pre>");
        }
        Node::Progress { value, max, label } => {
            let pct = if *max == 0 {
                0
            } else {
                ((*value as u64 * 100) / *max as u64).min(100)
            };
            let _ = write!(
                out,
                "<div class=\"hc-progress\">{}: {pct}%</div>",
                escape_html(label.as_deref().unwrap_or("Progress"))
            );
        }
        Node::Image { url, alt, .. } => {
            if is_safe_url(url) {
                let _ = write!(
                    out,
                    "<img src=\"{}\" alt=\"{}\" loading=\"lazy\" />",
                    escape_html(url),
                    escape_html(alt)
                );
            } else if !alt.is_empty() {
                let _ = write!(out, "<span class=\"hc-badge\">{}</span>", escape_html(alt));
            }
        }
        Node::Divider {} => out.push_str("<hr />"),
        Node::Count { label, .. } => {
            let _ = write!(
                out,
                "<span class=\"hc-badge\">{}</span>",
                escape_html(label)
            );
        }
        Node::Toggle { label, checked, .. } => {
            let _ = write!(
                out,
                "<div class=\"hc-item\">{} {}</div>",
                if *checked { "On:" } else { "Off:" },
                escape_html(label)
            );
        }
        Node::Slider {
            label, value, unit, ..
        } => {
            let _ = write!(
                out,
                "<div class=\"hc-item\">{}: {}{}</div>",
                escape_html(label),
                value,
                unit.as_deref().map(escape_html).unwrap_or_default()
            );
        }
        Node::Choice {
            label,
            value,
            children,
            ..
        } => {
            let chosen = value.as_deref().and_then(|v| {
                children.iter().find_map(|c| match c {
                    Node::Opt {
                        value: ov,
                        label: ol,
                    } if ov == v => Some(ol.as_str()),
                    _ => None,
                })
            });
            let _ = write!(
                out,
                "<div class=\"hc-item\">{}: {}</div>",
                escape_html(label),
                escape_html(chosen.or(value.as_deref()).unwrap_or("—"))
            );
        }
        Node::Stepper {
            label,
            value,
            min,
            texts,
            ..
        } => {
            let idx = (value - min).max(0) as usize;
            let shown = texts.get(idx).map(String::as_str);
            let _ = write!(
                out,
                "<div class=\"hc-item\">{}: {}</div>",
                escape_html(label),
                escape_html(shown.unwrap_or(&value.to_string()))
            );
        }
        Node::Cover { cover, .. } => write_cover(out, cover),
        Node::Course { points, .. } => write_course(out, points),
        Node::Agenda { entries, .. } => write_agenda(out, entries),
        Node::People { groups, .. } => write_people(out, groups),
        Node::Pages { current, pages, .. } => {
            if let Some(page) = pages.get(*current as usize).or_else(|| pages.first()) {
                for child in &page.children {
                    write_node(out, child);
                }
            }
        }
        // Interactive-only controls omitted in static export.
        Node::Button { .. } | Node::Field { .. } | Node::Opt { .. } => {}
        Node::Unknown { children } => {
            for child in children {
                write_node(out, child);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::tree::CardState;

    #[test]
    fn static_html_escapes_untrusted_text_and_blocks_javascript_urls() {
        let card = Card {
            title: "<script>alert(1)</script>".into(),
            subtitle: Some("Sub & <b>bold</b>".into()),
            group: None,
            state: CardState::Active,
            children: vec![
                Node::Item {
                    title: "Click".into(),
                    subtitle: None,
                    meta: None,
                    icon: None,
                    tone: Tone::Neutral,
                    url: Some("javascript:alert(1)".into()),
                    name: None,
                    checked: Some(true),
                    portion: None,
                    action: None,
                    children: vec![],
                },
                Node::Image {
                    url: "file:///etc/passwd".into(),
                    alt: "secret".into(),
                    aspect: Default::default(),
                },
            ],
        };
        let html = render_card_static_html(&card);
        assert!(!html.contains("<script>"), "{html}");
        assert!(
            html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
            "{html}"
        );
        assert!(!html.contains("javascript:"), "{html}");
        assert!(!html.contains("file:///etc/passwd"), "{html}");
    }
}
