//! Markdown as the plain text of a `.txt` export: tables stay aligned columns,
//! links keep their address. [`crate::plain`] is the shorter text of a
//! notification.

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

use crate::pieces::{CalloutKind, OPTIONS, parse_widget_slot};

/// Convert raw Markdown into clean, readable plain text via `pulldown_cmark`
/// (stripping raw `**`/`#`/backtick clutter while preserving paragraphs,
/// headings, links, lists, tables, blockquotes/callouts, and code block lines).
pub fn markdown_to_plain_text(markdown: &str) -> String {
    let normalized = markdown.replace("\r\n", "\n");
    if normalized.trim().is_empty() {
        return String::new();
    }

    let events: Vec<Event<'_>> = Parser::new_ext(&normalized, OPTIONS).collect();
    let mut renderer = PlainTextRenderer::default();
    renderer.render_events(&events);
    renderer.finish()
}

#[derive(Debug, Clone)]
enum PlainListKind {
    Unordered,
    Ordered(u64),
}

#[derive(Debug, Default)]
struct PlainLinkFrame {
    dest_url: String,
    buf: String,
}

#[derive(Debug, Default)]
struct PlainTableState {
    rows: Vec<Vec<String>>,
    current_row: Vec<String>,
    current_cell: String,
    has_header: bool,
    in_head: bool,
}

#[derive(Debug, Default)]
struct PlainBlockquoteFrame {
    callout: Option<CalloutKind>,
    first_text_seen: bool,
    buf: String,
}

#[derive(Debug, Default)]
struct PlainTextRenderer {
    out: String,
    list_stack: Vec<PlainListKind>,
    item_has_content_stack: Vec<bool>,
    link_stack: Vec<PlainLinkFrame>,
    blockquote_stack: Vec<PlainBlockquoteFrame>,
    table: Option<PlainTableState>,
    in_code_block: bool,
    code_buf: String,
}

impl PlainTextRenderer {
    fn active_buf(&mut self) -> &mut String {
        if let Some(link) = self.link_stack.last_mut() {
            return &mut link.buf;
        }
        if let Some(ref mut table) = self.table {
            return &mut table.current_cell;
        }
        if let Some(bq) = self.blockquote_stack.last_mut() {
            return &mut bq.buf;
        }
        &mut self.out
    }

    fn push_str(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if let Some(bq) = self.blockquote_stack.last_mut()
            && !bq.first_text_seen
            && self.link_stack.is_empty()
            && self.table.is_none()
        {
            bq.first_text_seen = true;
            if bq.callout.is_none()
                && let Some((kind, strip_len)) = CalloutKind::parse_tag(s)
            {
                bq.callout = Some(kind);
                bq.buf.push_str(kind.title());
                bq.buf.push_str(": ");
                let rest = &s[strip_len.min(s.len())..];
                bq.buf.push_str(rest);
                return;
            }
        }
        self.active_buf().push_str(s);
    }

    fn push_char(&mut self, c: char) {
        self.active_buf().push(c);
    }

    fn ensure_blank_line(&mut self) {
        let buf = self.active_buf();
        if buf.is_empty() {
            return;
        }
        if buf.ends_with("\n\n") {
            return;
        }
        if buf.ends_with('\n') {
            buf.push('\n');
        } else {
            buf.push_str("\n\n");
        }
    }

    fn ensure_newline(&mut self) {
        let buf = self.active_buf();
        if !buf.is_empty() && !buf.ends_with('\n') {
            buf.push('\n');
        }
    }

    fn render_events(&mut self, events: &[Event<'_>]) {
        let mut idx = 0usize;
        while idx < events.len() {
            let ev = &events[idx];
            if matches!(ev, Event::Start(Tag::Paragraph))
                && self.list_stack.is_empty()
                && self.blockquote_stack.is_empty()
                && self.table.is_none()
            {
                let mut j = idx + 1;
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
                    && parse_widget_slot(&text_buf).is_some()
                {
                    idx = j + 1;
                    continue;
                }
            }
            match ev {
                Event::Start(Tag::Paragraph) => {
                    if let Some(has_content) = self.item_has_content_stack.last_mut() {
                        if *has_content {
                            self.ensure_newline();
                            let indent = "  ".repeat(self.list_stack.len());
                            self.push_str(&indent);
                        } else {
                            *has_content = true;
                        }
                    } else if self.table.is_none() {
                        let skip_after_callout = self
                            .blockquote_stack
                            .last()
                            .is_some_and(|bq| bq.callout.is_some() && bq.buf.ends_with(": "));
                        if !skip_after_callout {
                            self.ensure_blank_line();
                        }
                    }
                }
                Event::End(TagEnd::Paragraph) => {
                    if self.list_stack.is_empty() && self.table.is_none() {
                        self.ensure_blank_line();
                    } else if self.table.is_none() {
                        self.ensure_newline();
                    }
                }
                Event::Start(Tag::Heading { .. }) => {
                    self.ensure_blank_line();
                }
                Event::End(TagEnd::Heading(_)) => {
                    self.ensure_blank_line();
                }
                Event::Start(Tag::BlockQuote(kind)) => {
                    self.ensure_blank_line();
                    let callout = kind.map(CalloutKind::from_gfm);
                    let mut frame = PlainBlockquoteFrame {
                        callout,
                        first_text_seen: callout.is_some(),
                        buf: String::new(),
                    };
                    if let Some(c) = callout {
                        frame.buf.push_str(c.title());
                        frame.buf.push_str(": ");
                    }
                    self.blockquote_stack.push(frame);
                }
                Event::End(TagEnd::BlockQuote(_)) => {
                    if let Some(frame) = self.blockquote_stack.pop() {
                        let cleaned = collapse_plain_text(&frame.buf);
                        if !cleaned.is_empty() {
                            self.ensure_blank_line();
                            for (i, line) in cleaned.lines().enumerate() {
                                if i > 0 {
                                    self.push_char('\n');
                                }
                                if line.is_empty() {
                                    self.push_char('>');
                                } else {
                                    self.push_str("> ");
                                    self.push_str(line);
                                }
                            }
                            self.ensure_blank_line();
                        }
                    }
                }
                Event::Start(Tag::CodeBlock(_)) => {
                    self.in_code_block = true;
                    self.code_buf.clear();
                }
                Event::End(TagEnd::CodeBlock) => {
                    self.in_code_block = false;
                    let code = self
                        .code_buf
                        .strip_suffix("\r\n")
                        .or_else(|| self.code_buf.strip_suffix('\n'))
                        .unwrap_or(&self.code_buf)
                        .to_string();
                    self.code_buf.clear();
                    if !code.is_empty() {
                        if self.list_stack.is_empty() {
                            self.ensure_blank_line();
                            self.push_str(&code);
                            self.ensure_blank_line();
                        } else {
                            self.ensure_newline();
                            let indent = "  ".repeat(self.list_stack.len());
                            for line in code.lines() {
                                self.push_str(&indent);
                                self.push_str(line);
                                self.push_char('\n');
                            }
                        }
                    }
                }
                Event::Start(Tag::List(start_num)) => {
                    if self.list_stack.is_empty() {
                        self.ensure_blank_line();
                    } else {
                        self.ensure_newline();
                    }
                    let kind = match start_num {
                        Some(n) => PlainListKind::Ordered(*n),
                        None => PlainListKind::Unordered,
                    };
                    self.list_stack.push(kind);
                }
                Event::End(TagEnd::List(_)) => {
                    self.list_stack.pop();
                    if self.list_stack.is_empty() {
                        self.ensure_blank_line();
                    } else {
                        self.ensure_newline();
                    }
                }
                Event::Start(Tag::Item) => {
                    self.ensure_newline();
                    let depth = self.list_stack.len();
                    let indent = "  ".repeat(depth.saturating_sub(1));
                    let marker = match self.list_stack.last_mut() {
                        Some(PlainListKind::Unordered) => "- ".to_string(),
                        Some(PlainListKind::Ordered(n)) => {
                            let cur = *n;
                            *n = n.saturating_add(1);
                            format!("{cur}. ")
                        }
                        None => "- ".to_string(),
                    };
                    self.push_str(&indent);
                    self.push_str(&marker);
                    self.item_has_content_stack.push(false);
                }
                Event::End(TagEnd::Item) => {
                    self.item_has_content_stack.pop();
                    self.ensure_newline();
                }
                Event::TaskListMarker(checked) => {
                    if *checked {
                        self.push_str("[x] ");
                    } else {
                        self.push_str("[ ] ");
                    }
                }
                Event::Start(Tag::Link { dest_url, .. }) => {
                    self.link_stack.push(PlainLinkFrame {
                        dest_url: dest_url.to_string(),
                        buf: String::new(),
                    });
                }
                Event::End(TagEnd::Link) => {
                    if let Some(frame) = self.link_stack.pop() {
                        let label = frame.buf.trim();
                        let url = frame.dest_url.trim();
                        if label.is_empty() {
                            self.push_str(url);
                        } else if url.is_empty() || url.starts_with('#') || label == url {
                            self.push_str(label);
                        } else {
                            self.push_str(&format!("{label} ({url})"));
                        }
                    }
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    self.link_stack.push(PlainLinkFrame {
                        dest_url: dest_url.to_string(),
                        buf: String::new(),
                    });
                }
                Event::End(TagEnd::Image) => {
                    if let Some(frame) = self.link_stack.pop() {
                        let alt = frame.buf.trim();
                        let url = frame.dest_url.trim();
                        if !alt.is_empty() && !url.is_empty() {
                            self.push_str(&format!("{alt} ({url})"));
                        } else if !alt.is_empty() {
                            self.push_str(alt);
                        } else {
                            self.push_str(url);
                        }
                    }
                }
                Event::Start(Tag::Table(_)) => {
                    self.ensure_blank_line();
                    self.table = Some(PlainTableState::default());
                }
                Event::Start(Tag::TableHead) => {
                    if let Some(ref mut t) = self.table {
                        t.in_head = true;
                        t.has_header = true;
                        t.current_row.clear();
                    }
                }
                Event::End(TagEnd::TableHead) => {
                    if let Some(ref mut t) = self.table {
                        if !t.current_row.is_empty() {
                            let row = std::mem::take(&mut t.current_row);
                            t.rows.push(row);
                        }
                        t.in_head = false;
                    }
                }
                Event::Start(Tag::TableRow) => {
                    if let Some(ref mut t) = self.table {
                        t.current_row.clear();
                    }
                }
                Event::End(TagEnd::TableRow) => {
                    if let Some(ref mut t) = self.table {
                        let row = std::mem::take(&mut t.current_row);
                        t.rows.push(row);
                    }
                }
                Event::Start(Tag::TableCell) => {
                    if let Some(ref mut t) = self.table {
                        t.current_cell.clear();
                    }
                }
                Event::End(TagEnd::TableCell) => {
                    if let Some(ref mut t) = self.table {
                        let cell = t
                            .current_cell
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ");
                        t.current_cell.clear();
                        t.current_row.push(cell);
                    }
                }
                Event::End(TagEnd::Table) => {
                    if let Some(table) = self.table.take() {
                        let formatted = format_plain_table(&table.rows, table.has_header);
                        if !formatted.is_empty() {
                            self.ensure_blank_line();
                            self.push_str(&formatted);
                            self.ensure_blank_line();
                        }
                    }
                }
                Event::Text(text) => {
                    if self.in_code_block {
                        self.code_buf.push_str(text);
                    } else {
                        self.push_str(text);
                    }
                }
                Event::Code(code) => {
                    if self.in_code_block {
                        self.code_buf.push_str(code);
                    } else {
                        self.push_str(code);
                    }
                }
                Event::InlineMath(tex) => {
                    self.push_str(tex.trim());
                }
                Event::DisplayMath(tex) => {
                    let trimmed = tex.trim();
                    if !trimmed.is_empty() {
                        self.ensure_blank_line();
                        self.push_str(trimmed);
                        self.ensure_blank_line();
                    }
                }
                Event::SoftBreak => {
                    if self.in_code_block {
                        self.code_buf.push('\n');
                    } else if self.table.is_some() || !self.link_stack.is_empty() {
                        self.push_char(' ');
                    } else {
                        self.push_char('\n');
                    }
                }
                Event::HardBreak => {
                    if self.in_code_block {
                        self.code_buf.push('\n');
                    } else if self.table.is_some() {
                        self.push_char(' ');
                    } else {
                        self.push_char('\n');
                    }
                }
                Event::Rule => {
                    self.ensure_blank_line();
                    self.push_str("---");
                    self.ensure_blank_line();
                }
                Event::FootnoteReference(name) => {
                    self.push_str(&format!("[{name}]"));
                }
                Event::Start(Tag::FootnoteDefinition(name)) => {
                    self.ensure_blank_line();
                    self.push_str(&format!("[{name}]: "));
                }
                Event::End(TagEnd::FootnoteDefinition) => {
                    self.ensure_blank_line();
                }
                Event::Html(raw) | Event::InlineHtml(raw) => {
                    let lower = raw.trim().to_ascii_lowercase();
                    if lower == "<br>" || lower == "<br/>" || lower == "<br />" {
                        self.push_char('\n');
                    }
                }
                _ => {}
            }
            idx += 1;
        }
    }

    fn finish(self) -> String {
        collapse_plain_text(&self.out)
    }
}

fn format_plain_table(rows: &[Vec<String>], has_header: bool) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let col_count = rows.iter().map(Vec::len).max().unwrap_or(0);
    if col_count == 0 {
        return String::new();
    }
    let mut widths = vec![0usize; col_count];
    for row in rows {
        for (c, cell) in row.iter().enumerate() {
            widths[c] = widths[c].max(cell.chars().count());
        }
    }
    for w in &mut widths {
        if *w == 0 {
            *w = 1;
        }
    }

    let mut out = String::new();
    for (r_idx, row) in rows.iter().enumerate() {
        if r_idx > 0 {
            out.push('\n');
        }
        let mut line = String::new();
        for (c, width) in widths.iter().enumerate() {
            if c > 0 {
                line.push_str(" | ");
            }
            let cell = row.get(c).map(String::as_str).unwrap_or("");
            line.push_str(cell);
            let pad = width.saturating_sub(cell.chars().count());
            for _ in 0..pad {
                line.push(' ');
            }
        }
        out.push_str(line.trim_end());

        if r_idx == 0 && has_header && rows.len() > 1 {
            out.push('\n');
            for (c, width) in widths.iter().enumerate() {
                if c > 0 {
                    out.push_str("-+-");
                }
                for _ in 0..*width {
                    out.push('-');
                }
            }
        }
    }
    out
}

/// Trimmed lines, with at most one blank line in a row.
pub fn collapse_plain_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut blank_run = 0usize;
    for line in trimmed.lines() {
        let clean = line.trim_end();
        if clean.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(clean);
        }
    }
    out
}
