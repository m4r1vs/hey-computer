//! Raw HTML and unsafe images made harmless before anything parses the answer.
//!
//! This exists for the web views: the desktop viewers show the Markdown as
//! HTML, where a quoted `<script>` would run. Android draws native text and
//! has nothing to protect here, but goes through the same step so that both
//! show the same answer. It is not a security boundary there.

use std::collections::HashMap;

/// Byte offset immediately after the first run of exactly `run` backticks in
/// `bytes`, or `None` when the backtick run is unclosed.
pub fn find_closing_backticks(bytes: &[u8], run: usize) -> Option<usize> {
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let n = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            if n == run {
                return Some(i + n);
            }
            i += n;
        } else {
            i += 1;
        }
    }
    None
}

/// Tracks whether the current line sits inside a CommonMark fenced code block.
#[derive(Default)]
pub struct FenceState {
    open: Option<String>,
}

impl FenceState {
    /// Advance by one line. Returns `true` for a fence delimiter or a line
    /// inside an open fence.
    pub fn step(&mut self, line: &str, in_math: bool) -> bool {
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        let marker: String = trimmed
            .chars()
            .take_while(|&c| c == '`' || c == '~')
            .collect();
        let is_fence = !in_math
            && indent <= 3
            && marker.len() >= 3
            && marker
                .chars()
                .all(|c| c == marker.chars().next().unwrap_or('`'));
        match &self.open {
            Some(open) => {
                if is_fence
                    && marker.starts_with(open.as_str())
                    && trimmed[marker.len()..].trim().is_empty()
                {
                    self.open = None;
                }
                true
            }
            None if is_fence => {
                // CommonMark §4.5: backtick code fences cannot contain backticks
                // in their info string (` ```code``` ` is an inline code span).
                if marker.starts_with('`') && trimmed[marker.len()..].contains('`') {
                    return false;
                }
                self.open = Some(marker);
                true
            }
            None => false,
        }
    }
}

/// The answer with raw HTML made harmless for the viewer: no `<` is left
/// outside code.
///
/// The model's answer can quote a web page or a note, and the viewer renders
/// Markdown in a web view: a `<script>` would run there and an `<img>` would
/// be fetched, outside the daemon and with nobody asking. So every `<` in
/// text becomes `&lt;` (a Markdown renderer shows it as `<`), and every `<`
/// in math becomes `\lt ` (KaTeX typesets it as `<`; Marker shows math
/// verbatim, so `&lt;` would appear there as it is). Code spans, fenced
/// blocks and autolinks such as `<https://example.org>` are left alone: they
/// are shown literally anyway.
pub fn disarm_html(markdown: &str) -> String {
    disarm(markdown, &collect_ref_defs(markdown))
}

/// The same as if no reference were defined. Only to measure: an image that is
/// defined with an unsafe target is not disarmed.
pub(crate) fn disarm_html_without_references(markdown: &str) -> String {
    disarm(markdown, &HashMap::new())
}

fn disarm(markdown: &str, refs: &HashMap<String, bool>) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut fence = FenceState::default();
    let mut in_math = false;
    let mut paragraph = String::new();
    let flush_paragraph = |paragraph: &mut String, out: &mut String, in_math: &mut bool| {
        if !paragraph.is_empty() {
            out.push_str(&disarm_paragraph(paragraph, in_math, refs));
            paragraph.clear();
        }
    };
    for line in markdown.split_inclusive('\n') {
        if fence.step(line, in_math) || line.trim().is_empty() {
            flush_paragraph(&mut paragraph, &mut out, &mut in_math);
            out.push_str(line);
        } else {
            paragraph.push_str(line);
        }
    }
    flush_paragraph(&mut paragraph, &mut out, &mut in_math);
    out
}

/// One non-blank paragraph outside fenced blocks. Operating on the whole
/// paragraph lets inline code spans cross single newlines when closed while
/// still disarming `<` and `![…]` after unclosed backticks. `in_math` carries
/// a `$$` display block over across lines/paragraphs.
fn disarm_paragraph(paragraph: &str, in_math: &mut bool, refs: &HashMap<String, bool>) -> String {
    let mut out = String::with_capacity(paragraph.len());
    let mut rest = paragraph;
    while !rest.is_empty() {
        if *in_math {
            match rest.find("$$") {
                Some(end) => {
                    out.push_str(&math(&rest[..end + 2], refs));
                    rest = &rest[end + 2..];
                    *in_math = false;
                }
                None => {
                    out.push_str(&math(rest, refs));
                    return out;
                }
            }
            continue;
        }
        let Some(i) = rest.find(['`', '<', '$', '\\', '!']) else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let span = |open: &str, close: &str| {
            rest.strip_prefix(open)
                .and_then(|inner| inner.find(close))
                .map(|end| open.len() + end + close.len())
        };
        if rest.starts_with('`') {
            // CommonMark §6.1: a code span closes only with an exact run of
            // `run` backticks within the same paragraph.
            let run = rest.len() - rest.trim_start_matches('`').len();
            let end = find_closing_backticks(&rest.as_bytes()[run..], run)
                .map(|close| run + close)
                .unwrap_or(run);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if rest.starts_with("$$") {
            match span("$$", "$$") {
                Some(end) => {
                    out.push_str(&math(&rest[..end], refs));
                    rest = &rest[end..];
                }
                None => {
                    *in_math = true;
                    out.push_str(&math(rest, refs));
                    return out;
                }
            }
        } else if let Some(end) = find_inline_dollar_math(rest)
            .or_else(|| span("\\(", "\\)"))
            .or_else(|| span("\\[", "\\]"))
        {
            out.push_str(&math(&rest[..end], refs));
            rest = &rest[end..];
        } else if rest.starts_with("![") && is_disarmed_image(rest, refs) {
            // Shown as a link: the web view would fetch or render it at once.
            out.push_str("[image: ");
            rest = &rest[2..];
        } else if rest.starts_with("\\<") {
            // Markdown's own escape for a `<` shown as it is.
            out.push_str("&lt;");
            rest = &rest[2..];
        } else if rest.starts_with("\\\\")
            || rest.starts_with("\\`")
            || rest.starts_with("\\$")
            || rest.starts_with("\\!")
        {
            out.push_str(&rest[..2]);
            rest = &rest[2..];
        } else if rest.starts_with('<') && is_autolink(rest) {
            let end = rest.find('>').map_or(rest.len(), |e| e + 1);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if rest.starts_with('<') {
            out.push_str("&lt;");
            rest = &rest[1..];
        } else {
            // A lone `$`, `\` or `!`.
            let c = rest.chars().next().map_or(1, char::len_utf8);
            out.push_str(&rest[..c]);
            rest = &rest[c..];
        }
    }
    out
}

/// Byte length of a single-line `$…$` inline math span starting at `rest`, if
/// it has non-whitespace inner boundaries, contains no unescaped backticks, and
/// is not followed by an alphanumeric currency/identifier continuation.
fn find_inline_dollar_math(rest: &str) -> Option<usize> {
    if !rest.starts_with('$') || rest.starts_with("$$") {
        return None;
    }
    let line = rest.split('\n').next().unwrap_or(rest);
    let after_open = line.get(1..)?.chars().next()?;
    if after_open.is_whitespace() {
        return None;
    }
    let bytes = line.as_bytes();
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += if i + 1 < bytes.len() { 2 } else { 1 };
            }
            b'`' => return None,
            b'$' => {
                let run = bytes[i..].iter().take_while(|&&b| b == b'$').count();
                if run > 1 {
                    return None;
                }
                let before = line[1..i].chars().next_back();
                let after = line[i + 1..].chars().next();
                let valid_close = before.is_some_and(|c| !c.is_whitespace())
                    && after.is_none_or(|c| !c.is_alphanumeric() && c != '{' && c != '\\');
                if valid_close {
                    return Some(i + 1);
                }
                return None;
            }
            _ => i += 1,
        }
    }
    None
}

/// Math with `<` spelt as KaTeX's `\lt` and any remote/scheme `![…]` images
/// disarmed in case the viewer rejects the math span and falls back to Markdown.
fn math(text: &str, refs: &HashMap<String, bool>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(['<', '!']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with('<') {
            out.push_str("\\lt ");
            rest = &rest[1..];
        } else if rest.starts_with("![") && is_disarmed_image(rest, refs) {
            out.push_str("[image: ");
            rest = &rest[2..];
        } else {
            out.push('!');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Whether `![…]` (at the start of `text`) is an image whose target is remote
/// or carries a URI scheme such as `data:` (including CommonMark full,
/// collapsed, and shortcut reference images). Local file paths stay images.
fn is_disarmed_image(text: &str, refs: &HashMap<String, bool>) -> bool {
    let Some(alt_end) = find_closing_bracket(&text[2..]) else {
        return false;
    };
    let alt = &text[2..2 + alt_end];
    let after = &text[2 + alt_end + 1..];

    if let Some(after_paren) = after.strip_prefix('(') {
        let trimmed = after_paren.trim_start();
        if trimmed.is_empty() {
            // Multi-line destination (`![alt](\nhttps://…)`): fail closed.
            return true;
        }
        if trimmed.starts_with(')') {
            return false;
        }
        return is_disarmed_target(trimmed);
    }

    if let Some(after_bracket) = after.strip_prefix('[')
        && let Some(ref_end) = find_ref_label_end(after_bracket)
    {
        let ref_inner = &after_bracket[..ref_end];
        if ref_inner.is_empty() {
            // Collapsed reference image `![ref][]`.
            let key = normalize_ref_label(alt);
            return refs.get(&key).copied().unwrap_or(true);
        }
        let key = normalize_ref_label(ref_inner);
        if !key.is_empty() {
            // Full reference image `![alt][ref]`; fail closed when undefined.
            return refs.get(&key).copied().unwrap_or(true);
        }
    }

    // Shortcut reference image `![ref]`, disarmed only when a matching
    // definition exists in the document with a disarmed target.
    let key = normalize_ref_label(alt);
    !key.is_empty() && refs.get(&key).copied().unwrap_or(false)
}

/// Byte offset of the `]` matching an opening `[`, respecting backslash
/// escapes, nested brackets, and inline code spans.
pub fn find_closing_bracket(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1;
                if i < bytes.len() {
                    i += s[i..].chars().next().map_or(1, char::len_utf8);
                }
            }
            b'`' => {
                let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                if let Some(end) = find_closing_backticks(&bytes[i + run..], run) {
                    i += run + end;
                } else {
                    i += run;
                }
            }
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
                i += 1;
            }
            _ => i += s[i..].chars().next().map_or(1, char::len_utf8),
        }
    }
    None
}

/// Byte offset of the closing `]` of a CommonMark link label (which cannot
/// contain unescaped `[`).
fn find_ref_label_end(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1;
                if i < bytes.len() {
                    i += s[i..].chars().next().map_or(1, char::len_utf8);
                }
            }
            b'[' => return None,
            b']' => return Some(i),
            _ => i += s[i..].chars().next().map_or(1, char::len_utf8),
        }
    }
    None
}

fn normalize_ref_label(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether `path` ends with an image file extension allowed for local
/// embedded viewer images (ignoring optional `?query` and `#fragment`).
pub fn is_allowed_image_extension(path: &str) -> bool {
    let trimmed = path.trim();
    let without_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let without_query = without_frag.split('?').next().unwrap_or(without_frag);
    let file_name = without_query.rsplit(['/', '\\']).next().unwrap_or("");
    let Some((_, ext)) = file_name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif" | "bmp" | "ico"
    )
}

/// Extract the CommonMark destination token starting at `target` (which has
/// already been trimmed of leading whitespace).
fn extract_markdown_destination(target: &str) -> &str {
    if let Some(after_lt) = target.strip_prefix('<') {
        let end = after_lt.find(['>', '\n', '\r']).unwrap_or(after_lt.len());
        return &after_lt[..end];
    }
    let bytes = target.as_bytes();
    let mut i = 0;
    let mut paren_depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => i += 2,
            b'(' => {
                paren_depth += 1;
                i += 1;
            }
            b')' => {
                if paren_depth == 0 {
                    break;
                }
                paren_depth -= 1;
                i += 1;
            }
            b if b.is_ascii_whitespace() => break,
            _ => i += 1,
        }
    }
    &target[..i]
}

/// Whether a Markdown image destination is disallowed: protocol-relative
/// (`//…`), dangerous/non-web URI schemes (`javascript:`, `vbscript:`, `data:`,
/// `blob:`, `ftp:`, `hc:`, …), or `file:` URIs that do not point to an allowed
/// image extension. `http://`, `https://`, image `file://` URIs, and local
/// paths are allowed to render directly as `<img>`.
fn is_disarmed_target(target: &str) -> bool {
    let target = target.trim_start();
    let dest_raw = extract_markdown_destination(target);
    let prefix = unescape_destination_prefix(dest_raw);
    let clean: String = prefix.chars().filter(|c| !c.is_ascii_control()).collect();
    if clean.starts_with("//") {
        return true;
    }
    let mut chars = clean.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    let mut scheme = String::new();
    scheme.push(first.to_ascii_lowercase());
    let mut colon_pos = None;
    for (idx, c) in clean.char_indices().skip(1) {
        if c == ':' {
            colon_pos = Some(idx);
            break;
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            return false;
        }
        scheme.push(c.to_ascii_lowercase());
    }
    let Some(colon_idx) = colon_pos else {
        return false;
    };
    let after_colon = &clean[colon_idx + 1..];
    match scheme.as_str() {
        "http" | "https" => !after_colon.starts_with("//"),
        "file" => !(after_colon.starts_with("//") && is_allowed_image_extension(dest_raw)),
        _ => true,
    }
}

/// Decode CommonMark backslash-punctuation escapes and common HTML character
/// references in the leading prefix of a destination (capped so large `data:`
/// payloads do not allocate).
fn unescape_destination_prefix(s: &str) -> String {
    const MAX_PREFIX_CHARS: usize = 64;
    let bytes = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut count = 0;
    while i < bytes.len() && count < MAX_PREFIX_CHARS {
        if bytes[i] == b'\\'
            && let Some(&next) = bytes.get(i + 1)
            && next.is_ascii_punctuation()
        {
            out.push(next as char);
            i += 2;
            count += 1;
            continue;
        }
        if bytes[i] == b'&'
            && let Some((ch, len)) = decode_scheme_entity(&s[i..])
        {
            out.push(ch);
            i += len;
            count += 1;
            continue;
        }
        let ch = s[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
        count += 1;
    }
    out
}

/// Decode a numeric HTML character reference (`&#58;`, `&#x3a;`) or `&colon;` /
/// `&sol;` at the start of `s`.
fn decode_scheme_entity(s: &str) -> Option<(char, usize)> {
    let rest = s.strip_prefix('&')?;
    let semi = rest.find(';')?;
    let body = &rest[..semi];
    let total = 1 + semi + 1;
    if let Some(hex) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
        if (1..=6).contains(&hex.len())
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(code) = u32::from_str_radix(hex, 16)
            && code != 0
            && let Some(ch) = char::from_u32(code)
        {
            return Some((ch, total));
        }
        return None;
    }
    if let Some(dec) = body.strip_prefix('#') {
        if (1..=7).contains(&dec.len())
            && dec.bytes().all(|b| b.is_ascii_digit())
            && let Ok(code) = dec.parse::<u32>()
            && code != 0
            && let Some(ch) = char::from_u32(code)
        {
            return Some((ch, total));
        }
        return None;
    }
    if body.eq_ignore_ascii_case("colon") {
        return Some((':', total));
    }
    if body.eq_ignore_ascii_case("sol") {
        return Some(('/', total));
    }
    None
}

/// Collect CommonMark link reference definitions (`[label]: destination`)
/// outside fenced and indented code blocks, recording for each normalized label
/// whether any definition for it has a disarmed target.
fn collect_ref_defs(markdown: &str) -> HashMap<String, bool> {
    let mut refs: HashMap<String, bool> = HashMap::new();
    let mut fence = FenceState::default();
    let mut pending_label: Option<String> = None;

    for line in markdown.split_inclusive('\n') {
        if fence.step(line, false) {
            pending_label = None;
            continue;
        }
        let Some(rest) = strip_container_prefixes(line) else {
            pending_label = None;
            continue;
        };
        let trimmed = rest.trim();
        if let Some(label) = pending_label.take()
            && !trimmed.is_empty()
            && parse_ref_def_line(rest).is_none()
        {
            let disarmed = is_disarmed_target(trimmed);
            refs.entry(label)
                .and_modify(|d| *d |= disarmed)
                .or_insert(disarmed);
            continue;
        }
        if let Some((label, dest)) = parse_ref_def_line(rest) {
            if let Some(dest) = dest {
                let disarmed = is_disarmed_target(dest);
                refs.entry(label)
                    .and_modify(|d| *d |= disarmed)
                    .or_insert(disarmed);
            } else {
                pending_label = Some(label);
            }
        }
    }
    refs
}

/// Strip repeatable blockquote markers (`>`) and an optional list marker,
/// returning `None` for 4-space / tab indented code lines.
fn strip_container_prefixes(mut line: &str) -> Option<&str> {
    // Blockquote markers may nest (`> > [ref]: …`).
    loop {
        let spaces = line.bytes().take_while(|&b| b == b' ').count();
        if spaces <= 3
            && let Some(after) = line[spaces..].strip_prefix('>')
        {
            line = after.strip_prefix(' ').unwrap_or(after);
            continue;
        }
        break;
    }
    // Optional unordered (`-`, `*`, `+`) or ordered (`1.`, `1)`) list marker.
    let spaces = line.bytes().take_while(|&b| b == b' ').count();
    if spaces <= 3 {
        let after_spaces = &line[spaces..];
        let bytes = after_spaces.as_bytes();
        if matches!(bytes.first(), Some(b'-' | b'*' | b'+'))
            && matches!(bytes.get(1), Some(b' ' | b'\t'))
        {
            line = &after_spaces[2..];
        } else {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            if (1..=9).contains(&digits)
                && matches!(bytes.get(digits), Some(b'.' | b')'))
                && matches!(bytes.get(digits + 1), Some(b' ' | b'\t'))
            {
                line = &after_spaces[digits + 2..];
            }
        }
    }
    let indent = line.bytes().take_while(|&b| b == b' ').count();
    if indent > 3 || line[indent..].starts_with('\t') {
        return None;
    }
    Some(&line[indent..])
}

/// Parse `[label]: [destination]` at the start of `line`. Returns
/// `Some((normalized_label, Some(dest)))` when a destination is on the same
/// line, or `Some((normalized_label, None))` when the destination may follow on
/// the next line.
fn parse_ref_def_line(line: &str) -> Option<(String, Option<&str>)> {
    let after_open = line.strip_prefix('[')?;
    let end = find_ref_label_end(after_open)?;
    let after_colon = after_open[end + 1..].strip_prefix(':')?;
    let label = normalize_ref_label(&after_open[..end]);
    if label.is_empty() {
        return None;
    }
    let dest = after_colon.trim();
    if dest.is_empty() {
        Some((label, None))
    } else {
        Some((label, Some(dest)))
    }
}

/// `<https://…>`, `<http://…>` or `<mailto:…>`, closed before any space.
fn is_autolink(text: &str) -> bool {
    let inner = &text[1..];
    ["https://", "http://", "mailto:"].iter().any(|scheme| {
        inner
            .get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    }) && inner
        .find(|c: char| c == '>' || c.is_whitespace() || c == '<')
        .is_some_and(|end| inner[end..].starts_with('>'))
}
