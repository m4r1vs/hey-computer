//! Exporting answers (.md, .txt, .html, .pdf). How Markdown itself is read and
//! rendered is [`hc_markdown`]'s part, re-exported here.

pub use hc_markdown::{
    CodeHighlightCache, markdown_to_plain_text, render_markdown, render_markdown_cached,
    render_markdown_for_export,
};

use hc_markdown::collapse_plain_text;

use crate::highlight::escape_html;

/* --------------------------------------------------------------------------
Multi-Format Answer Export Engine (.md, .txt, .html, .pdf)
-------------------------------------------------------------------------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Markdown,
    Text,
    Html,
    Pdf,
}

impl ExportFormat {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "md" | "markdown" => Some(Self::Markdown),
            "txt" | "text" | "plain" => Some(Self::Text),
            "html" | "htm" => Some(Self::Html),
            "pdf" => Some(Self::Pdf),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Text => "txt",
            Self::Html => "html",
            Self::Pdf => "pdf",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::Text => "Plain Text",
            Self::Html => "Standalone HTML",
            Self::Pdf => "PDF",
        }
    }

    pub fn is_text(self) -> bool {
        !matches!(self, Self::Pdf)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportScope {
    Current,
    Thread,
}

impl ExportScope {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "thread" | "all" | "full" | "full_thread" => Self::Thread,
            _ => Self::Current,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportTurn {
    pub prompt: String,
    pub hide_prompt: bool,
    pub created_at: String,
    pub profile: String,
    pub lane: String,
    pub markdown: String,
    pub widget_html: Option<String>,
}

impl ExportTurn {
    pub fn has_content(&self) -> bool {
        !self.markdown.trim().is_empty()
            || self
                .widget_html
                .as_deref()
                .is_some_and(|w| !w.trim().is_empty())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportDocument {
    pub title: String,
    pub created_at: String,
    pub project_slug: Option<String>,
    pub turns: Vec<ExportTurn>,
}

impl ExportDocument {
    /// Assemble an exportable document from a thread's turns according to
    /// `scope` (`Current` focuses a single turn; `Thread` includes all turns).
    pub fn from_turns(
        thread_title: &str,
        created_at: &str,
        project_slug: Option<String>,
        all_turns: &[ExportTurn],
        scope: ExportScope,
        current_index: Option<usize>,
    ) -> Self {
        let selected: Vec<ExportTurn> = match scope {
            ExportScope::Current => {
                if all_turns.is_empty() {
                    Vec::new()
                } else {
                    let idx = current_index
                        .unwrap_or_else(|| all_turns.len().saturating_sub(1))
                        .min(all_turns.len().saturating_sub(1));
                    let chosen = &all_turns[idx];
                    if chosen.has_content() {
                        vec![chosen.clone()]
                    } else if let Some(fallback) = all_turns.iter().rev().find(|t| t.has_content())
                    {
                        vec![fallback.clone()]
                    } else {
                        Vec::new()
                    }
                }
            }
            ExportScope::Thread => all_turns
                .iter()
                .filter(|t| t.has_content())
                .cloned()
                .collect(),
        };

        let resolved_title = resolve_export_title(thread_title, &selected, scope);
        let resolved_created = if !created_at.trim().is_empty() {
            created_at.trim().to_string()
        } else {
            selected
                .first()
                .map(|t| t.created_at.trim().to_string())
                .unwrap_or_default()
        };

        Self {
            title: resolved_title,
            created_at: resolved_created,
            project_slug: project_slug.filter(|s| !s.trim().is_empty()),
            turns: selected,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.turns.is_empty() || !self.turns.iter().any(ExportTurn::has_content)
    }
}

fn resolve_export_title(thread_title: &str, turns: &[ExportTurn], scope: ExportScope) -> String {
    let app_name = crate::copy::shared().brand.app.as_str();
    let trimmed_thread = thread_title.trim();
    let generic_thread = trimmed_thread.is_empty()
        || trimmed_thread.eq_ignore_ascii_case(app_name)
        || trimmed_thread.eq_ignore_ascii_case("ask computer")
        || trimmed_thread.eq_ignore_ascii_case("answer");

    if scope == ExportScope::Current
        && let Some(turn) = turns.first()
    {
        if let Some(heading) = extract_first_markdown_heading(&turn.markdown) {
            return heading;
        }
        if !turn.hide_prompt
            && !turn.prompt.trim().is_empty()
            && (generic_thread || turns.len() == 1)
        {
            if !generic_thread {
                return trimmed_thread.to_string();
            }
            return compact_single_line(&turn.prompt, 84);
        }
    }

    if !generic_thread {
        return trimmed_thread.to_string();
    }

    for turn in turns {
        if let Some(heading) = extract_first_markdown_heading(&turn.markdown) {
            return heading;
        }
        if !turn.hide_prompt && !turn.prompt.trim().is_empty() {
            return compact_single_line(&turn.prompt, 84);
        }
    }

    app_name.to_string()
}

fn extract_first_markdown_heading(md: &str) -> Option<String> {
    md.lines()
        .map(str::trim)
        .find(|line| line.starts_with('#'))
        .map(|line| line.trim_start_matches('#').trim().to_string())
        .filter(|s| !s.is_empty())
}

fn compact_single_line(s: &str, max_chars: usize) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match joined.char_indices().nth(max_chars) {
        Some((idx, _)) => format!("{}…", joined[..idx].trim_end()),
        None => joined,
    }
}

fn format_doc_metadata_parts(doc: &ExportDocument) -> Vec<String> {
    let mut parts = vec![crate::copy::shared().brand.app.clone()];
    if !doc.created_at.trim().is_empty() {
        parts.push(doc.created_at.trim().to_string());
    }
    if let Some(ref slug) = doc.project_slug {
        parts.push(format!("Project: {slug}"));
    }
    if doc.turns.len() > 1 {
        parts.push(format!("{} turns", doc.turns.len()));
    } else if let Some(turn) = doc.turns.first()
        && !turn.profile.trim().is_empty()
    {
        parts.push(format!("profile: {}", turn.profile.trim()));
    }
    parts
}

/// Render an [`ExportDocument`] as a clean Markdown document (`.md`) with a
/// title/metadata header and raw answer Markdown (or separated turns for full
/// threads).
pub fn render_export_markdown(doc: &ExportDocument) -> String {
    let mut out = String::new();
    let title = if doc.title.trim().is_empty() {
        crate::copy::shared().brand.app.as_str()
    } else {
        doc.title.trim()
    };
    out.push_str("# ");
    out.push_str(title);
    out.push_str("\n\n*");
    out.push_str(&format_doc_metadata_parts(doc).join(" · "));
    out.push_str("*\n\n---\n\n");

    let multi = doc.turns.len() > 1;
    for (idx, turn) in doc.turns.iter().enumerate() {
        if idx > 0 {
            out.push_str("\n\n---\n\n");
        }
        if multi {
            out.push_str(&format!("## Turn {}", idx + 1));
            if !turn.created_at.trim().is_empty() {
                out.push_str(" · ");
                out.push_str(turn.created_at.trim());
            }
            out.push_str("\n\n");
        }
        if !turn.hide_prompt && !turn.prompt.trim().is_empty() {
            let prompt_lines: Vec<String> = turn
                .prompt
                .trim()
                .lines()
                .enumerate()
                .map(|(line_i, line)| {
                    if line_i == 0 {
                        format!("> **Prompt:** {}", line.trim())
                    } else {
                        format!("> {}", line.trim())
                    }
                })
                .collect();
            out.push_str(&prompt_lines.join("\n"));
            out.push_str("\n\n");
        }
        let body = turn.markdown.trim();
        if !body.is_empty() {
            out.push_str(body);
        } else if let Some(ref w_html) = turn.widget_html {
            let plain = strip_html_tags_to_text(w_html);
            if !plain.is_empty() {
                out.push_str(&plain);
            }
        }
    }

    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn strip_html_tags_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !out.ends_with([' ', '\n']) {
                    out.push(' ');
                }
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    collapse_plain_text(&out)
}

/// Render an [`ExportDocument`] as clean, readable plain text (`.txt`).
pub fn render_export_plain_text(doc: &ExportDocument) -> String {
    let mut out = String::new();
    let title = if doc.title.trim().is_empty() {
        crate::copy::shared().brand.app.as_str()
    } else {
        doc.title.trim()
    };
    out.push_str(title);
    out.push('\n');
    out.push_str(&format_doc_metadata_parts(doc).join(" · "));
    out.push_str("\n---\n\n");

    let multi = doc.turns.len() > 1;
    for (idx, turn) in doc.turns.iter().enumerate() {
        if idx > 0 {
            out.push_str("\n\n---\n\n");
        }
        if multi {
            out.push_str(&format!("Turn {}", idx + 1));
            if !turn.created_at.trim().is_empty() {
                out.push_str(" (");
                out.push_str(turn.created_at.trim());
                out.push(')');
            }
            out.push_str("\n\n");
        }
        if !turn.hide_prompt && !turn.prompt.trim().is_empty() {
            out.push_str("Prompt: ");
            out.push_str(turn.prompt.trim());
            out.push_str("\n\n");
        }
        let body = markdown_to_plain_text(&turn.markdown);
        if !body.is_empty() {
            out.push_str(&body);
        } else if let Some(ref w_html) = turn.widget_html {
            let plain = strip_html_tags_to_text(w_html);
            if !plain.is_empty() {
                out.push_str(&plain);
            }
        }
    }

    let final_text = collapse_plain_text(&out);
    if final_text.is_empty() {
        String::new()
    } else {
        format!("{final_text}\n")
    }
}

/// Sanitize captured widget HTML for static offline HTML export: removes active
/// `<script>` / `<iframe>` / `<object>` / `<embed>` elements, strips inline
/// `on*=` event handler attributes and `javascript:` URIs, and eliminates any
/// `hc://` URI references.
pub fn sanitize_export_widget_html(raw: &str) -> String {
    let mut cleaned = strip_tag_blocks_ci(raw, "script");
    cleaned = strip_tag_blocks_ci(&cleaned, "iframe");
    cleaned = strip_tag_blocks_ci(&cleaned, "object");
    cleaned = strip_tag_blocks_ci(&cleaned, "embed");
    cleaned = strip_inline_event_handlers(&cleaned);
    strip_hc_uris(&cleaned)
}

fn strip_tag_blocks_ci(input: &str, tag: &str) -> String {
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}");
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;

    while cursor < input.len() {
        let rest = &input[cursor..];
        let rest_lower = rest.to_ascii_lowercase();
        let Some(rel_start) = rest_lower.find(&open_pat) else {
            out.push_str(rest);
            break;
        };
        let after_name = rel_start + open_pat.len();
        let valid_boundary = rest_lower
            .as_bytes()
            .get(after_name)
            .is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'));
        if !valid_boundary {
            out.push_str(&rest[..after_name]);
            cursor += after_name;
            continue;
        }
        out.push_str(&rest[..rel_start]);
        let tail = &rest[rel_start..];
        let tail_lower = &rest_lower[rel_start..];
        if let Some(close_rel) = tail_lower.find(&close_pat) {
            if let Some(close_end) = tail[close_rel..].find('>') {
                cursor += rel_start + close_rel + close_end + 1;
            } else {
                break;
            }
        } else if let Some(open_end) = tail.find('>') {
            cursor += rel_start + open_end + 1;
        } else {
            break;
        }
    }
    out
}

fn strip_inline_event_handlers(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut i = 0usize;
    let bytes = html.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<'
            && let Some(rel_end) = html[i..].find('>')
        {
            let tag_slice = &html[i..=i + rel_end];
            out.push_str(&sanitize_html_tag_attrs(tag_slice));
            i += rel_end + 1;
            continue;
        }
        let ch = html[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn sanitize_html_tag_attrs(tag: &str) -> String {
    if tag.starts_with("</") || tag.starts_with("<!") || tag.starts_with("<?") {
        return tag.to_string();
    }
    let self_closing = tag.ends_with("/>");
    let inner = tag
        .strip_prefix('<')
        .unwrap_or(tag)
        .strip_suffix(if self_closing { "/>" } else { ">" })
        .unwrap_or(tag);

    let mut parts_iter = inner.splitn(2, char::is_whitespace);
    let Some(tag_name) = parts_iter.next() else {
        return tag.to_string();
    };
    let Some(attrs_raw) = parts_iter.next() else {
        return tag.to_string();
    };

    let mut out = String::with_capacity(tag.len());
    out.push('<');
    out.push_str(tag_name);

    let bytes = attrs_raw.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() {
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx >= bytes.len() {
            break;
        }
        let name_start = idx;
        while idx < bytes.len()
            && !bytes[idx].is_ascii_whitespace()
            && bytes[idx] != b'='
            && bytes[idx] != b'>'
        {
            idx += 1;
        }
        let attr_name = &attrs_raw[name_start..idx];
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        let mut attr_val: Option<&str> = None;
        if idx < bytes.len() && bytes[idx] == b'=' {
            idx += 1;
            while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
                idx += 1;
            }
            if idx < bytes.len() && (bytes[idx] == b'"' || bytes[idx] == b'\'') {
                let quote = bytes[idx];
                idx += 1;
                let val_start = idx;
                while idx < bytes.len() && bytes[idx] != quote {
                    idx += 1;
                }
                attr_val = Some(&attrs_raw[val_start..idx]);
                if idx < bytes.len() {
                    idx += 1;
                }
            } else {
                let val_start = idx;
                while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() {
                    idx += 1;
                }
                attr_val = Some(&attrs_raw[val_start..idx]);
            }
        }

        let name_lower = attr_name.to_ascii_lowercase();
        let is_event_handler = name_lower.starts_with("on") && name_lower.len() > 2;
        let is_unsafe_uri = attr_val.is_some_and(|v| {
            let vl = v.trim().to_ascii_lowercase();
            vl.starts_with("javascript:") || vl.starts_with("hc://")
        });
        if is_event_handler || is_unsafe_uri {
            continue;
        }

        out.push(' ');
        out.push_str(attr_name);
        if let Some(val) = attr_val {
            out.push_str("=\"");
            out.push_str(&escape_html(val));
            out.push('"');
        }
    }

    if self_closing {
        out.push_str("/>");
    } else {
        out.push('>');
    }
    out
}

/// Remove any `hc://` internal viewer scheme references so exported standalone
/// HTML contains zero broken viewer-internal URIs.
pub fn strip_hc_uris(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while cursor < input.len() {
        let rest = &input[cursor..];
        let rest_lower = rest.to_ascii_lowercase();
        let Some(pos) = rest_lower.find("hc://") else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 5..];
        let skip = after
            .bytes()
            .take_while(|b| {
                !b.is_ascii_whitespace() && !matches!(b, b'"' | b'\'' | b'<' | b'>' | b')' | b'`')
            })
            .count();
        cursor += pos + 5 + skip;
    }
    out
}

/// Render an [`ExportDocument`] as a self-contained single-file HTML5 document
/// (`.html`) with inlined editorial CSS, Flexoki syntax highlighting, native
/// MathML, sanitized answer HTML, optional widget markup, zero `hc://` URIs,
/// and light-mode `@media print` rules.
pub fn render_export_html(doc: &ExportDocument, extra_css: Option<&str>) -> String {
    let title = if doc.title.trim().is_empty() {
        crate::copy::shared().brand.app.as_str()
    } else {
        doc.title.trim()
    };
    let escaped_title = escape_html(title);
    let meta_line = escape_html(&format_doc_metadata_parts(doc).join(" · "));

    let mut combined_css =
        String::with_capacity(STANDALONE_EXPORT_CSS.len() + extra_css.map_or(0, str::len) + 64);
    if let Some(css) = extra_css.filter(|s| !s.trim().is_empty()) {
        // Prevent any literal `</style` in inlined stylesheets from closing the style block.
        let safe_extra = strip_hc_uris(css).replace("</style", "<\\/style");
        combined_css.push_str(&safe_extra);
        combined_css.push('\n');
    }
    combined_css.push_str(STANDALONE_EXPORT_CSS);

    let mut turns_html = String::new();
    let multi = doc.turns.len() > 1;
    for (idx, turn) in doc.turns.iter().enumerate() {
        turns_html.push_str("      <article class=\"export-turn\">\n");
        if multi || (!turn.hide_prompt && !turn.prompt.trim().is_empty()) {
            turns_html.push_str("        <header class=\"export-turn-header\">\n");
            if multi {
                let ts = turn.created_at.trim();
                turns_html.push_str("          <div class=\"export-turn-meta\">");
                turns_html.push_str(&format!("Turn {}", idx + 1));
                if !ts.is_empty() {
                    turns_html.push_str(" · ");
                    turns_html.push_str(&escape_html(ts));
                }
                turns_html.push_str("</div>\n");
            }
            if !turn.hide_prompt && !turn.prompt.trim().is_empty() {
                turns_html.push_str("          <div class=\"export-prompt\">");
                turns_html.push_str(&escape_html(turn.prompt.trim()));
                turns_html.push_str("</div>\n");
            }
            turns_html.push_str("        </header>\n");
        }
        if !turn.markdown.trim().is_empty() {
            let rendered = strip_hc_uris(&render_markdown_for_export(&turn.markdown));
            turns_html.push_str("        <div class=\"export-turn-body\">\n");
            turns_html.push_str(&rendered);
            turns_html.push_str("\n        </div>\n");
        }
        if let Some(ref w_html) = turn.widget_html {
            let safe_widget = sanitize_export_widget_html(w_html);
            if !safe_widget.trim().is_empty() {
                turns_html.push_str("        <div class=\"turn-widgets export-widgets\">\n");
                turns_html.push_str(&safe_widget);
                turns_html.push_str("\n        </div>\n");
            }
        }
        turns_html.push_str("      </article>\n");
    }

    format!(
        "<!doctype html>\n\
<html lang=\"en\" data-theme=\"light\">\n\
<head>\n\
  <meta charset=\"utf-8\">\n\
  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
  <title>{escaped_title}</title>\n\
  <style>\n\
{combined_css}\n\
  </style>\n\
</head>\n\
<body class=\"hc-export-doc\">\n\
  <main class=\"export-shell\">\n\
    <header class=\"export-doc-header\">\n\
      <h1 class=\"export-doc-title\">{escaped_title}</h1>\n\
      <p class=\"export-doc-meta\">{meta_line}</p>\n\
    </header>\n\
    <section class=\"export-turns\">\n\
{turns_html}\
    </section>\n\
  </main>\n\
</body>\n\
</html>\n"
    )
}

/// Self-contained Flexoki Warm Paper editorial CSS for standalone HTML exports,
/// including Flexoki `.tk-*` syntax highlighting, MathML styling, callouts,
/// tables, and light-mode `@media print` pagination rules.
pub const STANDALONE_EXPORT_CSS: &str = r#"
:root,
[data-theme="light"] {
  color-scheme: light;
  --bg-color: 242, 240, 229;
  --secondary-bg-color: 255, 252, 240;
  --tertiary-bg-color: 230, 228, 217;
  --primary-text-color: 16, 15, 15;
  --secondary-text-color: 92, 96, 102;
  --muted-text-color: 111, 110, 105;
  --primary-color: 115, 132, 50;
  --secondary-color: 32, 94, 166;
  --on-primary-color: #FFFCF0;
  --fx-red: #AF3029;
  --fx-orange: #BC5215;
  --fx-yellow: #AD8301;
  --fx-green: #66800B;
  --fx-cyan: #24837B;
  --fx-blue: #205EA6;
  --fx-purple: #5E409D;
  --fx-magenta: #A02F6F;
  --tk-fg: #100F0F;
  --tk-comment: #6F6E69;
  --tk-doc: #878580;
  --tk-kw: #66800B;
  --tk-op: #AF3029;
  --tk-str: #24837B;
  --tk-fn: #BC5215;
  --tk-entity: #BC5215;
  --tk-type: #AD8301;
  --tk-prop: #205EA6;
  --tk-num: #5E409D;
  --tk-meta: #A02F6F;
  --hairline-border: rgba(16, 15, 15, 0.12);
  --card-border: rgba(115, 132, 50, 0.22);
}

*, *::before, *::after { box-sizing: border-box; }

html, body.hc-export-doc {
  margin: 0;
  padding: 0;
  background-color: #F2F0E5;
  color: #100F0F;
  font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, "Times New Roman", serif;
  font-feature-settings: "liga", "dlig", "salt", "ss07";
  font-size: 17px;
  line-height: 1.66;
  -webkit-font-smoothing: antialiased;
}

.export-shell {
  max-width: 780px;
  margin: 2.2rem auto 3.2rem auto;
  padding: 2.4rem 2.8rem;
  background-color: #FFFCF0;
  border: 1px solid rgba(16, 15, 15, 0.1);
  border-radius: 12px;
  box-shadow: 0 2px 14px rgba(16, 15, 15, 0.04);
}

.export-doc-header {
  padding-bottom: 1.1rem;
  margin-bottom: 1.5rem;
  border-bottom: 1px solid var(--hairline-border);
}

.export-doc-title {
  margin: 0 0 0.35rem 0;
  font-size: 1.9rem;
  line-height: 1.22;
  letter-spacing: -0.015em;
  color: #100F0F;
}

.export-doc-meta {
  margin: 0;
  font-family: "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 0.78rem;
  color: #6F6E69;
}

.export-turn + .export-turn {
  margin-top: 2rem;
  padding-top: 1.6rem;
  border-top: 1px solid var(--hairline-border);
}

.export-turn-meta {
  font-family: "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 0.75rem;
  font-weight: 600;
  color: #6F6E69;
  margin-bottom: 0.5rem;
}

.export-prompt {
  margin: 0 0 1rem 0;
  padding: 0.65rem 0.9rem;
  border-left: 3px solid #738432;
  background-color: #F2F0E5;
  border-radius: 0 6px 6px 0;
  font-size: 0.95rem;
  color: #100F0F;
  white-space: pre-wrap;
}

.markdown-content h1,
.markdown-content h2,
.markdown-content h3,
.markdown-content h4 {
  color: #100F0F;
  line-height: 1.28;
  margin: 1.45em 0 0.55em 0;
}

.markdown-content h1 { font-size: 1.55rem; }
.markdown-content h2 { font-size: 1.3rem; }
.markdown-content h3 { font-size: 1.12rem; }
.markdown-content p { margin: 0 0 0.95em 0; }
.markdown-content ul, .markdown-content ol { margin: 0 0 1em 0; padding-left: 1.55rem; }
.markdown-content li { margin: 0.24em 0; }

.markdown-content a {
  color: #205EA6;
  text-decoration: underline;
  text-underline-offset: 2px;
}

.markdown-content blockquote {
  margin: 1rem 0;
  padding: 0.45rem 1rem;
  border-left: 3px solid #B7B5AC;
  color: #403E3C;
  background-color: rgba(242, 240, 229, 0.55);
  text-align: left;
}

.markdown-content blockquote p {
  text-align: left;
}

.markdown-content img {
  max-width: 100%;
  height: auto;
  display: block;
  margin: 1.2rem auto;
  border-radius: 10px;
  border: 1px solid var(--hairline-border);
}

.markdown-content li img {
  margin: 0.75rem 0;
}

.markdown-content code {
  font-family: "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 0.84em;
  background-color: #F2F0E5;
  padding: 0.12em 0.34em;
  border-radius: 4px;
}

.markdown-content .code-block {
  margin: 1.1rem 0;
  border: 1px solid var(--hairline-border);
  border-radius: 8px;
  overflow: hidden;
  background-color: #F7F5EB;
}

.markdown-content .code-toolbar,
.markdown-content .code-lang {
  display: none;
}

.markdown-content .code-btn { display: none !important; }

.markdown-content pre.shiki-flexoki {
  margin: 0;
  padding: 0.82rem 0.95rem;
  overflow-x: auto;
  overflow-y: hidden;
  font-family: "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 0.82rem;
  line-height: 1.52;
  background: transparent;
}

.markdown-content pre.shiki-flexoki code {
  background: transparent;
  padding: 0;
  border-radius: 0;
  font-size: inherit;
  counter-reset: hc-line;
}

.markdown-content pre.shiki-flexoki .line {
  display: inline-block;
  min-width: 100%;
}

.tk-fg      { color: var(--tk-fg); }
.tk-comment { color: var(--tk-comment); font-style: italic; }
.tk-doc     { color: var(--tk-doc); font-style: italic; }
.tk-kw      { color: var(--tk-kw); }
.tk-op      { color: var(--tk-op); }
.tk-str     { color: var(--tk-str); }
.tk-fn      { color: var(--tk-fn); font-weight: 700; }
.tk-entity  { color: var(--tk-entity); }
.tk-type    { color: var(--tk-type); }
.tk-prop    { color: var(--tk-prop); }
.tk-num     { color: var(--tk-num); }
.tk-meta    { color: var(--tk-meta); }

.markdown-content .table-scroll {
  margin: 1.1rem 0;
  overflow-x: auto;
}

.markdown-content table {
  width: 100%;
  border-collapse: collapse;
  font-size: 0.92rem;
}

.markdown-content th,
.markdown-content td {
  padding: 0.48rem 0.7rem;
  border: 1px solid var(--hairline-border);
  text-align: left;
  vertical-align: top;
}

.markdown-content th {
  background-color: #F2F0E5;
  font-weight: 600;
}

.markdown-content .callout {
  margin: 1rem 0;
  padding: 0.72rem 0.95rem;
  border-radius: 8px;
  border: 1px solid var(--hairline-border);
  border-left: 3px solid var(--fx-blue);
  background-color: #F7F5EB;
}

.markdown-content .md-details {
  margin: 1rem 0;
  padding: 0.55rem 0.95rem;
  border: 1px solid var(--hairline-border);
  border-radius: 8px;
}

.markdown-content .md-details > summary { font-weight: 600; }
.markdown-content .details-body > :last-child { margin-bottom: 0; }

.markdown-content .callout-tip { border-left-color: var(--fx-green); }
.markdown-content .callout-important { border-left-color: var(--fx-purple); }
.markdown-content .callout-warning { border-left-color: var(--fx-orange); }
.markdown-content .callout-caution { border-left-color: var(--fx-red); }

.markdown-content .callout-title {
  font-family: "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 0.76rem;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  margin-bottom: 0.35rem;
}

.markdown-content .callout-body > :last-child { margin-bottom: 0; }

math,
math * {
  font-family: "Euler Math", "Euler-Math", "DejaVu Math TeX Gyre", "STIX Two Math", "Latin Modern Math", math;
  font-feature-settings: normal;
}

.markdown-content .math-inline {
  display: inline-block;
  padding: 0 0.08rem;
}

.markdown-content del .math-inline,
.markdown-content s .math-inline {
  position: relative;
}

.markdown-content del .math-inline::after,
.markdown-content s .math-inline::after {
  content: "";
  position: absolute;
  left: 0;
  right: 0;
  top: 52%;
  height: 0.08em;
  background-color: currentColor;
  pointer-events: none;
}

.markdown-content .math-display {
  margin: 1rem 0;
  overflow-x: auto;
  text-align: center;
}

.markdown-content mtable.menv-alignlike mtd {
  padding-top: 0.22em;
  padding-bottom: 0.22em;
}

.markdown-content mtable.menv-alignlike mtd:nth-child(odd) {
  text-align: right;
  text-align: -webkit-right;
  justify-items: end;
  padding-left: 1.2em;
  padding-right: 0;
}

.markdown-content mtable.menv-alignlike mtd:first-child {
  padding-left: 0;
}

.markdown-content mtable.menv-alignlike mtd:nth-child(even) {
  text-align: left;
  text-align: -webkit-left;
  justify-items: start;
  padding-left: 0;
  padding-right: 0;
}

.markdown-content mtable.menv-cells-left mtd {
  text-align: left;
  text-align: -webkit-left;
  justify-items: start;
  padding: 0.2em 0.5em;
}

.markdown-content mtable.menv-arraylike mtd {
  text-align: center;
  text-align: -webkit-center;
  justify-items: center;
  padding: 0.22em 0.5em;
}

.markdown-content hr {
  border: 0;
  height: 1.5px;
  width: 120px;
  max-width: 30%;
  background-color: #6F6E69;
  margin: 3.4em auto;
}

.export-widgets { margin-top: 1rem; }

@page {
  margin: 16mm 14mm;
}

@media print {
  :root, html, body.hc-export-doc {
    background: #FFFFFF !important;
    color: #100F0F !important;
    font-size: 11pt;
    -webkit-print-color-adjust: exact;
    print-color-adjust: exact;
  }

  .export-shell {
    max-width: none;
    margin: 0;
    padding: 0;
    border: none;
    border-radius: 0;
    box-shadow: none;
    background: #FFFFFF !important;
  }

  h1, h2, h3, h4, .export-turn-header {
    break-after: avoid;
    page-break-after: avoid;
  }

  pre, .code-block, blockquote, .callout, table, tr, .math-display {
    break-inside: avoid;
    page-break-inside: avoid;
  }

  thead { display: table-header-group; }
  .markdown-content .table-scroll { overflow: visible; }
  p, li { orphans: 3; widows: 3; }

  .markdown-content pre.shiki-flexoki {
    white-space: pre-wrap;
    word-break: break-word;
    overflow: visible;
  }
}
"#;

#[cfg(test)]
mod tests {
    use super::{
        CodeHighlightCache, ExportDocument, ExportFormat, ExportScope, ExportTurn,
        markdown_to_plain_text, render_export_html, render_export_markdown,
        render_export_plain_text, render_markdown, render_markdown_cached,
        sanitize_export_widget_html,
    };

    #[test]
    fn renders_inline_and_display_mathml_and_falls_back_on_error() {
        let md = "Inline $E = mc^2$ and bound $a < b$.\n\n$$\\int_{-\\infty}^{\\infty} e^{-x^2}\\,dx = \\sqrt{\\pi}$$\n\nBroken: $\\unknownmacro{x}$\n";
        let html = render_markdown(md);
        assert!(
            html.starts_with("<div class=\"markdown-content\">"),
            "{html}"
        );
        assert!(html.contains("<span class=\"math-inline\"><math"), "{html}");
        assert!(
            html.contains("<div class=\"math-display\"><math display=\"block\""),
            "{html}"
        );
        assert!(html.contains("&lt;"), "{html}");
        assert!(
            html.contains("<span class=\"math-inline\"><code>\\unknownmacro{x}</code></span>"),
            "{html}"
        );
    }

    #[test]
    fn renders_nix_rust_and_runnable_bash_code_blocks() {
        let md = "```nix\n{ pkgs }: pkgs.hello\n```\n\n```rust\nfn main() {}\n```\n\n```bash\nuname -srm\n```\n";
        let html = render_markdown(md);
        assert!(html.contains("data-code-index=\"0\" data-lang=\"nix\" data-runnable=\"false\""));
        assert!(html.contains("data-code-index=\"1\" data-lang=\"rust\" data-runnable=\"false\""));
        assert!(html.contains("data-code-index=\"2\" data-lang=\"bash\" data-runnable=\"true\""));
        assert!(html.contains("data-action=\"run-code\""));
        assert!(html.contains("<div class=\"code-body\">"));
        assert!(
            html.contains("<div class=\"code-gutter\" aria-hidden=\"true\"><span>1</span></div>")
        );
        assert!(html.contains("<pre class=\"shiki-flexoki\"><code><span class=\"line\">"));
    }

    #[test]
    fn renders_multiline_code_gutter_outside_selectable_code_element() {
        let md = "```rust\nlet a = 1;\nlet b = 2;\nlet c = a + b;\n```\n";
        let html = render_markdown(md);
        assert!(
            html.contains(
                "<div class=\"code-gutter\" aria-hidden=\"true\"><span>1</span><span>2</span><span>3</span></div>"
            ),
            "{html}"
        );
        let code_start = html.find("<code>").expect("code open");
        let code_end = html.find("</code>").expect("code close");
        let code_inner = &html[code_start..code_end];
        assert!(!code_inner.contains("code-gutter"), "{code_inner}");
        assert_eq!(code_inner.matches("<span class=\"line\">").count(), 3);
    }

    #[test]
    fn renders_gfm_callouts_tables_and_embedded_images_while_blocking_unsafe_schemes() {
        let md = "> [!TIP]\n> Prefer warm spare sessions.\n\n> [!WARNING]\n> Token cap approaching.\n\n| Mode | Cold | Warm |\n|---|---:|---:|\n| ACP | 940 ms | 32 ms |\n\n![Graph](https://example.org/plot.png)\n![Local](/tmp/my%20chart.png)\n![Home](~/Pictures/diagram.svg)\n![FileUri](file:///tmp/photo.webp)\n![Rel](attachments/shot.jpg)\n![BadJs](javascript:alert(1))\n![BadData](data:text/html,<script>evil()</script>)\n![BadFile](file:///etc/passwd)\n![BadLocal](/etc/passwd)\n<script>evil()</script>\n";
        let html = render_markdown(md);
        assert!(html.contains("<aside class=\"callout callout-tip\"><div class=\"callout-title\">Tip</div><div class=\"callout-body\">"));
        assert!(html.contains("<aside class=\"callout callout-warning\"><div class=\"callout-title\">Warning</div><div class=\"callout-body\">"));
        assert!(html.contains("<div class=\"table-scroll\"><table>"));
        assert!(html.contains("</table>\n</div>"));
        assert!(html.contains("940 ms"));
        // Remote web image renders directly as <img>.
        assert!(
            html.contains("<img src=\"https://example.org/plot.png\" alt=\"Graph\""),
            "{html}"
        );
        // Local images route through hc://local/file?path=<percent-encoded>.
        assert!(
            html.contains("src=\"hc://local/file?path=%2Ftmp%2Fmy%2520chart.png\""),
            "{html}"
        );
        assert!(
            html.contains("src=\"hc://local/file?path=~%2FPictures%2Fdiagram.svg\""),
            "{html}"
        );
        assert!(
            html.contains("src=\"hc://local/file?path=file%3A%2F%2F%2Ftmp%2Fphoto.webp\""),
            "{html}"
        );
        assert!(
            html.contains("src=\"hc://local/file?path=attachments%2Fshot.jpg\""),
            "{html}"
        );
        // Dangerous schemes and non-image local files never emit <img>.
        assert!(!html.contains("<img src=\"javascript:"), "{html}");
        assert!(!html.contains("<img src=\"data:"), "{html}");
        assert!(!html.contains("/etc/passwd\" alt=\"BadFile"), "{html}");
        assert!(!html.contains("%2Fetc%2Fpasswd"), "{html}");
        assert!(!html.contains("<script>"), "{html}");
    }

    #[test]
    fn renders_tab_indented_nested_task_lists() {
        let md = "- [ ] Parent task\n\t- [ ] Child subtask\n\t\t- [x] Deep subtask\n\t- [x] Done child\n- [ ] Sibling task\n";
        let html = render_markdown(md);
        // Tab-indented sub-checkboxes must parse as nested <ul> task lists, never indented code blocks.
        assert!(
            !html.contains("<pre"),
            "tab indent became code block: {html}"
        );
        assert_eq!(
            html.matches("<ul>").count(),
            3,
            "expected 3 nested <ul> levels (parent, child, deep): {html}"
        );
        assert_eq!(
            html,
            "<div class=\"markdown-content\"><ul>\n\
             <li><input disabled=\"\" type=\"checkbox\"/>\nParent task\n\
             <ul>\n\
             <li><input disabled=\"\" type=\"checkbox\"/>\nChild subtask\n\
             <ul>\n\
             <li><input disabled=\"\" type=\"checkbox\" checked=\"\"/>\nDeep subtask</li>\n\
             </ul>\n\
             </li>\n\
             <li><input disabled=\"\" type=\"checkbox\" checked=\"\"/>\nDone child</li>\n\
             </ul>\n\
             </li>\n\
             <li><input disabled=\"\" type=\"checkbox\"/>\nSibling task</li>\n\
             </ul>\n\
             </div>"
        );
    }

    #[test]
    fn render_markdown_cached_matches_uncached_and_reuses_code_blocks() {
        let md_v1 = "Intro\n\n```rust\nfn main() { println!(\"hi\"); }\n```\n";
        let md_v2 = "Intro\n\n```rust\nfn main() { println!(\"hi\"); }\n```\n\nMore prose.\n\n```nix\n{ pkgs }: pkgs.hello\n```\n";
        let mut cache = CodeHighlightCache::new();

        let h1 = render_markdown_cached(md_v1, Some(&mut cache));
        assert_eq!(h1, render_markdown(md_v1));
        assert_eq!(cache.len(), 1);

        let h2 = render_markdown_cached(md_v2, Some(&mut cache));
        assert_eq!(h2, render_markdown(md_v2));
        assert_eq!(cache.len(), 2);

        // Re-rendering the same markdown hits the cache without adding entries.
        let h2_again = render_markdown_cached(md_v2, Some(&mut cache));
        assert_eq!(h2_again, h2);
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn markdown_to_plain_text_strips_clutter_and_preserves_structure() {
        let md = "\
# Release Summary

This has **bold**, *italic*, ~~old~~, and `inline_code`.
Check [the docs](https://example.org/docs) and <https://example.org/raw>.

- [x] Shipped export engine
- [ ] Write changelog
  - Nested bullet item

1. First step
2. Second step

> [!TIP]
> Keep exports self-contained.

| Format | Extension | Notes |
| --- | --- | --- |
| Markdown | .md | Raw source |
| HTML | .html | Single file |

```rust
fn main() {
    println!(\"hello\");
}
```
";
        let txt = markdown_to_plain_text(md);
        assert!(!txt.contains('#'), "raw heading hashes leaked:\n{txt}");
        assert!(!txt.contains("**"), "raw bold markers leaked:\n{txt}");
        assert!(!txt.contains("~~"), "raw strikethrough leaked:\n{txt}");
        assert!(!txt.contains('`'), "raw backticks leaked:\n{txt}");
        assert!(txt.contains("Release Summary"), "{txt}");
        assert!(
            txt.contains("This has bold, italic, old, and inline_code."),
            "{txt}"
        );
        assert!(txt.contains("the docs (https://example.org/docs)"), "{txt}");
        assert!(txt.contains("https://example.org/raw"), "{txt}");
        assert!(
            !txt.contains("https://example.org/raw (https://example.org/raw)"),
            "autolink duplicated url:\n{txt}"
        );
        assert!(txt.contains("- [x] Shipped export engine"), "{txt}");
        assert!(txt.contains("- [ ] Write changelog"), "{txt}");
        assert!(txt.contains("  - Nested bullet item"), "{txt}");
        assert!(txt.contains("1. First step"), "{txt}");
        assert!(txt.contains("2. Second step"), "{txt}");
        assert!(txt.contains("> Tip: Keep exports self-contained."), "{txt}");
        assert!(txt.contains("Format   | Extension | Notes"), "{txt}");
        assert!(txt.contains("---------+-----------+------------"), "{txt}");
        assert!(txt.contains("HTML     | .html     | Single file"), "{txt}");
        assert!(txt.contains("fn main() {"), "{txt}");
        assert!(txt.contains("    println!(\"hello\");"), "{txt}");
    }

    #[test]
    fn standalone_html_export_is_self_contained_escaped_and_hc_free() {
        let doc = ExportDocument {
            title: "Plan <A & B>".to_string(),
            created_at: "2026-12-06 14:00".to_string(),
            project_slug: Some("demo-proj".to_string()),
            turns: vec![ExportTurn {
                prompt: "Show `code` & math <fast>".to_string(),
                hide_prompt: false,
                created_at: "2026-12-06 14:00".to_string(),
                profile: "fast".to_string(),
                lane: "thread".to_string(),
                markdown: "Inline $E = mc^2$.\n\n![Local](/tmp/plot.png)\n\n```rust\nlet x = 1;\n```\n\n<script>alert(1)</script>".to_string(),
                widget_html: Some(
                    "<div class=\"w-card\" onclick=\"evil()\"><img src=\"hc://app/icon.png\"><a href=\"hc://app/index.html\">link</a><script>bad()</script><span>Widget OK</span></div>".to_string(),
                ),
            }],
        };

        let html = render_export_html(
            &doc,
            Some("/* hc://app/viewer.css */\n.w-card { padding: 8px; }"),
        );
        assert!(html.starts_with("<!doctype html>"), "{html}");
        assert!(
            html.contains("<title>Plan &lt;A &amp; B&gt;</title>"),
            "{html}"
        );
        assert!(html.contains("<style>"), "{html}");
        assert!(html.contains("@media print"), "{html}");
        assert!(
            html.contains("tk-kw"),
            "missing syntax highlighting:\n{html}"
        );
        assert!(html.contains("<math"), "missing MathML:\n{html}");
        assert!(html.contains("Widget OK"), "{html}");
        assert!(!html.contains("hc://"), "hc:// URI leaked:\n{html}");
        assert!(!html.contains("<script>"), "script leaked:\n{html}");
        assert!(!html.contains("onclick="), "event handler leaked:\n{html}");
        assert!(
            !html.contains("data-action=\"copy-code\""),
            "interactive copy button leaked:\n{html}"
        );
        assert!(
            !html.contains("data-action=\"run-code\""),
            "interactive run button leaked:\n{html}"
        );
    }

    #[test]
    fn current_turn_vs_full_thread_document_assembly() {
        let turns = vec![
            ExportTurn {
                prompt: "First question".to_string(),
                hide_prompt: false,
                created_at: "10:00".to_string(),
                profile: "fast".to_string(),
                lane: "thread".to_string(),
                markdown: "# First Heading\n\nFirst answer body.".to_string(),
                widget_html: None,
            },
            ExportTurn {
                prompt: "Second question".to_string(),
                hide_prompt: false,
                created_at: "10:05".to_string(),
                profile: "deep".to_string(),
                lane: "thread".to_string(),
                markdown: "# Second Heading\n\nSecond answer body.".to_string(),
                widget_html: None,
            },
        ];

        let cur = ExportDocument::from_turns(
            "Thread Title",
            "2026-12-06",
            Some("proj".to_string()),
            &turns,
            ExportScope::Current,
            Some(0),
        );
        assert_eq!(cur.turns.len(), 1);
        assert_eq!(cur.title, "First Heading");
        let cur_md = render_export_markdown(&cur);
        assert!(cur_md.contains("First answer body."));
        assert!(!cur_md.contains("Second answer body."));
        assert!(!cur_md.contains("## Turn 1"));

        let full = ExportDocument::from_turns(
            "Thread Title",
            "2026-12-06",
            Some("proj".to_string()),
            &turns,
            ExportScope::Thread,
            Some(0),
        );
        assert_eq!(full.turns.len(), 2);
        assert_eq!(full.title, "Thread Title");
        let full_md = render_export_markdown(&full);
        assert!(full_md.contains("## Turn 1 · 10:00"), "{full_md}");
        assert!(full_md.contains("## Turn 2 · 10:05"), "{full_md}");
        assert!(full_md.contains("First question"));
        assert!(full_md.contains("Second answer body."));

        let full_txt = render_export_plain_text(&full);
        assert!(full_txt.contains("Turn 1 (10:00)"), "{full_txt}");
        assert!(full_txt.contains("Turn 2 (10:05)"), "{full_txt}");
        assert!(full_txt.contains("Prompt: Second question"), "{full_txt}");
        assert!(!full_txt.contains("## "));
    }

    #[test]
    fn export_format_and_widget_sanitizer_cover_edge_cases() {
        assert_eq!(ExportFormat::parse("md"), Some(ExportFormat::Markdown));
        assert_eq!(ExportFormat::parse("HTML"), Some(ExportFormat::Html));
        assert_eq!(ExportFormat::parse("txt"), Some(ExportFormat::Text));
        assert_eq!(ExportFormat::parse("pdf"), Some(ExportFormat::Pdf));
        assert_eq!(ExportFormat::parse("docx"), None);
        assert!(ExportFormat::Markdown.is_text());
        assert!(!ExportFormat::Pdf.is_text());

        let sanitized = sanitize_export_widget_html(
            "<div onload=\"x()\"><a href=\"javascript:alert(1)\">click</a><iframe src=\"hc://app/x\"></iframe><p>safe</p></div>",
        );
        assert!(!sanitized.contains("onload"));
        assert!(!sanitized.contains("javascript:"));
        assert!(!sanitized.contains("<iframe"));
        assert!(!sanitized.contains("hc://"));
        assert!(sanitized.contains("<p>safe</p>"));
    }
}
