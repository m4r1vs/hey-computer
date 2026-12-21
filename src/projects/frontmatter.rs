//! Zero-dependency Obsidian YAML frontmatter parser, slug validator, and
//! surgical raw-span patcher with Obsidian-Sync-safe atomic writes.

use std::fmt;
use std::fs::{OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Maximum number of leading bytes inspected for YAML frontmatter (8 KiB).
pub const MAX_FRONTMATTER_BYTES: usize = 8 * 1024;

static PATCH_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Lifecycle status of an Obsidian project hub note.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    Planning,
    #[default]
    Active,
    Done,
    Archived,
}

impl ProjectStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planning => "planning",
            Self::Active => "active",
            Self::Done => "done",
            Self::Archived => "archived",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "planning" => Some(Self::Planning),
            "active" => Some(Self::Active),
            "done" => Some(Self::Done),
            "archived" => Some(Self::Archived),
            _ => None,
        }
    }

    pub fn sort_rank(self) -> u8 {
        match self {
            Self::Active => 0,
            Self::Planning => 1,
            Self::Done => 2,
            Self::Archived => 3,
        }
    }
}

impl fmt::Display for ProjectStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProjectStatus {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s).ok_or_else(|| {
            anyhow::anyhow!(
                "invalid project status {:?}; expected planning, active, done, or archived",
                s.trim()
            )
        })
    }
}

/// Parsed Obsidian Properties frontmatter for a Markdown note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectFrontmatter {
    /// True when `type: project` (case-insensitive) or `hc_project: true`.
    pub is_project: bool,
    pub slug: Option<String>,
    pub title: Option<String>,
    pub status: ProjectStatus,
    pub pinned: bool,
    pub completed_at: Option<String>,
    pub folder: Option<String>,
    pub linear_project: Vec<String>,
    pub linear_issues: Vec<String>,
    pub repos: Vec<String>,
    pub paths: Vec<String>,
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
    pub work: Option<bool>,
}

impl Default for ProjectFrontmatter {
    fn default() -> Self {
        Self {
            is_project: false,
            slug: None,
            title: None,
            status: ProjectStatus::Active,
            pinned: false,
            completed_at: None,
            folder: None,
            linear_project: Vec::new(),
            linear_issues: Vec::new(),
            repos: Vec::new(),
            paths: Vec::new(),
            tags: Vec::new(),
            aliases: Vec::new(),
            work: None,
        }
    }
}

/// Typed value written by [`patch_frontmatter_file`] / [`patch_frontmatter_str`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrontmatterValue {
    String(String),
    Bool(bool),
    List(Vec<String>),
    /// Clear the key to an empty YAML null (`key:`).
    Null,
    /// Remove the key (and any block-list lines belonging to it) completely.
    Remove,
}

/// Byte offsets of a YAML frontmatter block inside a Markdown document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrontmatterSpan {
    /// Byte offset right after the opening `---` line.
    pub fm_start: usize,
    /// Byte offset of the start of the closing `---` / `...` line.
    pub fm_end: usize,
    /// Byte offset right after the closing delimiter line (start of Markdown body).
    pub body_start: usize,
    /// Whether the opening delimiter used `\r\n`.
    pub crlf: bool,
}

/// Convert any human title into a valid kebab-case project slug (`[a-z0-9-]`,
/// capped at 64 chars). Returns an empty string if `input` has no ASCII
/// alphanumeric characters.
pub fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len().min(64));
    let mut prev_dash = true;
    for ch in input.chars() {
        let mapped = match ch {
            'A'..='Z' => Some(ch.to_ascii_lowercase()),
            'a'..='z' | '0'..='9' => Some(ch),
            'ä' | 'Ä' => Some('a'),
            'ö' | 'Ö' => Some('o'),
            'ü' | 'Ü' => Some('u'),
            'ß' => Some('s'),
            _ => None,
        };
        if let Some(c) = mapped {
            if out.len() >= 64 {
                break;
            }
            out.push(c);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() && out.len() < 64 {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') || out.ends_with('_') {
        out.pop();
    }
    out
}

/// Strictly validate a project slug (`[a-z0-9][a-z0-9_-]{0,63}`), preventing
/// path traversal and filesystem-unsafe identifiers.
pub fn validate_slug(slug: &str) -> Result<()> {
    if slug.is_empty() {
        bail!("project slug must not be empty");
    }
    if slug.len() > 64 {
        bail!("project slug {slug:?} exceeds 64 characters");
    }
    let bytes = slug.as_bytes();
    if !matches!(bytes[0], b'a'..=b'z' | b'0'..=b'9') {
        bail!(
            "project slug {slug:?} must start with a lowercase ASCII letter or digit ([a-z0-9][a-z0-9_-]{{0,63}})"
        );
    }
    for &b in &bytes[1..] {
        if !matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-') {
            bail!(
                "project slug {slug:?} contains invalid character {:?} (allowed: [a-z0-9_-])",
                b as char
            );
        }
    }
    Ok(())
}

/// Compute an optimistic concurrency fingerprint `(mtime_ns, len)` from file
/// metadata.
pub fn file_fingerprint(meta: &std::fs::Metadata) -> (u64, u64) {
    let ns = (meta.mtime() as i128)
        .saturating_mul(1_000_000_000)
        .saturating_add(meta.mtime_nsec() as i128);
    (ns.max(0) as u64, meta.len())
}

/// Check whether `bytes` begins with a YAML frontmatter opening `---` line
/// (after an optional UTF-8 BOM).
pub fn starts_with_frontmatter(bytes: &[u8]) -> bool {
    let rest = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let Some(after) = rest.strip_prefix(b"---") else {
        return false;
    };
    let mut i = 0;
    while i < after.len() && matches!(after[i], b' ' | b'\t') {
        i += 1;
    }
    i < after.len()
        && (after[i] == b'\n' || (after[i] == b'\r' && after.get(i + 1) == Some(&b'\n')))
}

/// Locate the YAML frontmatter span at byte 0 (after optional UTF-8 BOM),
/// bounded to the first [`MAX_FRONTMATTER_BYTES`].
///
/// Returns `Ok(None)` if the document does not start with `---`, or `Err` if
/// an opening `---` delimiter is never closed within 8 KiB.
pub fn find_frontmatter_span(content: &str) -> Result<Option<FrontmatterSpan>> {
    let bom_len = if content.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let after_bom = &content[bom_len..];
    let Some(after_dashes) = after_bom.strip_prefix("---") else {
        return Ok(None);
    };

    // Opening line must only contain optional horizontal whitespace before EOL.
    let mut idx = 0usize;
    let bytes = after_dashes.as_bytes();
    while idx < bytes.len() && matches!(bytes[idx], b' ' | b'\t') {
        idx += 1;
    }
    let (open_eol_len, crlf) = if bytes.get(idx) == Some(&b'\n') {
        (1, false)
    } else if bytes.get(idx) == Some(&b'\r') && bytes.get(idx + 1) == Some(&b'\n') {
        (2, true)
    } else {
        return Ok(None);
    };

    let fm_start = bom_len + 3 + idx + open_eol_len;
    let mut scan_limit = content.len().min(MAX_FRONTMATTER_BYTES);
    while scan_limit > fm_start && !content.is_char_boundary(scan_limit) {
        scan_limit -= 1;
    }
    if fm_start > scan_limit {
        bail!("YAML frontmatter opening exceeds {MAX_FRONTMATTER_BYTES} bytes");
    }

    let mut pos = fm_start;
    while pos < scan_limit {
        let line_start = pos;
        let rel_nl = content[pos..scan_limit].find('\n');
        let (line_end, next_pos) = match rel_nl {
            Some(off) => (pos + off, pos + off + 1),
            None => (scan_limit, scan_limit),
        };
        let raw_line = &content[line_start..line_end];
        let clean = raw_line
            .strip_suffix('\r')
            .unwrap_or(raw_line)
            .trim_end_matches([' ', '\t']);
        if clean == "---" || clean == "..." {
            // Ensure a delimiter at EOF wasn't truncated mid-line at `scan_limit`.
            if rel_nl.is_none() && scan_limit < content.len() {
                let next_byte = content.as_bytes()[scan_limit];
                if !matches!(next_byte, b'\n' | b'\r' | b' ' | b'\t') {
                    bail!("unclosed YAML frontmatter within first {MAX_FRONTMATTER_BYTES} bytes");
                }
            }
            let body_start = if rel_nl.is_some() { next_pos } else { line_end };
            return Ok(Some(FrontmatterSpan {
                fm_start,
                fm_end: line_start,
                body_start,
                crlf,
            }));
        }
        pos = next_pos;
    }

    bail!("unclosed YAML frontmatter within first {MAX_FRONTMATTER_BYTES} bytes")
}

/// Return the Markdown body after stripping any valid YAML frontmatter block.
/// If frontmatter is absent or malformed, returns the original content without
/// leading BOM.
pub fn strip_frontmatter(content: &str) -> &str {
    match find_frontmatter_span(content) {
        Ok(Some(span)) => &content[span.body_start..],
        _ => content.strip_prefix('\u{feff}').unwrap_or(content),
    }
}

/// Validate and normalize an ISO `YYYY-MM-DD` date (or RFC3339 timestamp prefix)
/// to `YYYY-MM-DD`.
pub fn normalize_iso_date(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.len() < 10 {
        bail!("invalid ISO date {trimmed:?}; expected YYYY-MM-DD");
    }
    let prefix = &trimmed[..10];
    let bytes = prefix.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' {
        bail!("invalid ISO date {trimmed:?}; expected YYYY-MM-DD");
    }
    if trimmed.len() > 10 && !matches!(trimmed.as_bytes()[10], b'T' | b't' | b' ') {
        bail!("invalid ISO date {trimmed:?}; expected YYYY-MM-DD or RFC3339");
    }
    if ymd_to_day_number(prefix).is_none() {
        bail!("invalid calendar date {prefix:?}");
    }
    Ok(prefix.to_string())
}

/// Convert a valid `YYYY-MM-DD` date into a proleptic Gregorian day number
/// (days since 1970-01-01) using exact integer calendar arithmetic.
pub fn ymd_to_day_number(ymd: &str) -> Option<i64> {
    if ymd.len() != 10 {
        return None;
    }
    let bytes = ymd.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = ymd[0..4].parse().ok()?;
    let month: u32 = ymd[5..7].parse().ok()?;
    let day: u32 = ymd[8..10].parse().ok()?;
    if !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    let is_leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap {
                29
            } else {
                28
            }
        }
        _ => return None,
    };
    if day > max_day {
        return None;
    }
    // Howard Hinnant's civil-to-days algorithm (exact for all proleptic dates).
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + (doe as i64) - 719_468)
}

#[derive(Debug, Clone)]
enum YamlVal {
    Null,
    Scalar(String),
    List(Vec<String>),
}

/// Parse YAML frontmatter from a Markdown document (bounded to the first 8 KiB).
///
/// Returns `Ok(None)` when the document has no frontmatter at byte 0,
/// `Ok(Some(fm))` when valid frontmatter is present, or `Err` on malformed YAML.
pub fn parse_frontmatter(content: &str) -> Result<Option<ProjectFrontmatter>> {
    let Some(span) = find_frontmatter_span(content)? else {
        return Ok(None);
    };
    let yaml = &content[span.fm_start..span.fm_end];
    let entries = parse_yaml_mapping(yaml)?;

    let mut fm = ProjectFrontmatter::default();
    let mut raw_status: Option<String> = None;
    let mut raw_completed_at: Option<String> = None;
    let mut raw_pinned: Option<String> = None;
    let mut raw_work: Option<String> = None;

    for (key, val) in entries {
        match key.as_str() {
            "type" => {
                if let Some(s) = val_as_single_string(&val)
                    && s.eq_ignore_ascii_case("project")
                {
                    fm.is_project = true;
                }
            }
            "hc_project" => {
                if let Some(s) = val_as_single_string(&val)
                    && parse_yaml_bool(&s) == Some(true)
                {
                    fm.is_project = true;
                }
            }
            "slug" => {
                fm.slug = val_as_single_string(&val).filter(|s| !s.is_empty());
            }
            "title" => {
                fm.title = val_as_single_string(&val).filter(|s| !s.is_empty());
            }
            "status" => {
                raw_status = val_as_single_string(&val).filter(|s| !s.is_empty());
            }
            "pinned" => {
                raw_pinned = val_as_single_string(&val).filter(|s| !s.is_empty());
            }
            "completed_at" => {
                raw_completed_at = val_as_single_string(&val).filter(|s| !s.is_empty());
            }
            "folder" => {
                fm.folder = val_as_single_string(&val).filter(|s| !s.is_empty());
            }
            "linear_project" => {
                fm.linear_project = val_as_string_list(val);
            }
            "linear_issues" => {
                fm.linear_issues = val_as_string_list(val);
            }
            "repos" => {
                fm.repos = val_as_string_list(val);
            }
            "paths" => {
                fm.paths = val_as_string_list(val);
            }
            "tags" => {
                fm.tags = val_as_string_list(val);
            }
            "aliases" => {
                fm.aliases = val_as_string_list(val);
            }
            "work" => {
                raw_work = val_as_single_string(&val).filter(|s| !s.is_empty());
            }
            _ => {}
        }
    }

    if fm.is_project {
        if let Some(s) = raw_status {
            fm.status = ProjectStatus::from_str(&s)?;
        }
        if let Some(p) = raw_pinned {
            fm.pinned = parse_yaml_bool(&p)
                .ok_or_else(|| anyhow::anyhow!("invalid boolean for pinned: {p:?}"))?;
        }
        if let Some(w) = raw_work {
            fm.work = Some(
                parse_yaml_bool(&w)
                    .ok_or_else(|| anyhow::anyhow!("invalid boolean for work: {w:?}"))?,
            );
        }
        if let Some(date) = raw_completed_at {
            fm.completed_at = Some(normalize_iso_date(&date)?);
        }
    } else {
        // Best-effort population for non-project notes without failing on
        // unrelated user frontmatter conventions.
        if let Some(s) = raw_status
            && let Some(parsed) = ProjectStatus::parse(&s)
        {
            fm.status = parsed;
        }
        if let Some(p) = raw_pinned
            && let Some(b) = parse_yaml_bool(&p)
        {
            fm.pinned = b;
        }
        if let Some(w) = raw_work
            && let Some(b) = parse_yaml_bool(&w)
        {
            fm.work = Some(b);
        }
        if let Some(date) = raw_completed_at
            && let Ok(norm) = normalize_iso_date(&date)
        {
            fm.completed_at = Some(norm);
        }
    }

    Ok(Some(fm))
}

fn val_as_single_string(val: &YamlVal) -> Option<String> {
    match val {
        YamlVal::Null => None,
        YamlVal::Scalar(s) => Some(s.clone()),
        YamlVal::List(items) => items.first().cloned(),
    }
}

fn val_as_string_list(val: YamlVal) -> Vec<String> {
    match val {
        YamlVal::Null => Vec::new(),
        YamlVal::Scalar(s) => {
            if s.is_empty() {
                Vec::new()
            } else {
                vec![s]
            }
        }
        YamlVal::List(items) => items.into_iter().filter(|s| !s.is_empty()).collect(),
    }
}

fn parse_yaml_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn is_yaml_null(raw: &str) -> bool {
    matches!(raw.trim(), "" | "null" | "Null" | "NULL" | "~")
}

fn parse_yaml_mapping(yaml: &str) -> Result<Vec<(String, YamlVal)>> {
    let lines: Vec<&str> = yaml
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            bail!(
                "unexpected indented YAML line {}: {:?}",
                i + 1,
                line.trim_end()
            );
        }

        let Some((raw_key, raw_val)) = split_top_level_key_val(line) else {
            bail!("malformed YAML line {}: expected `key: value`", i + 1);
        };
        let key = raw_key.trim().to_string();
        if key.is_empty() {
            bail!("empty YAML key on line {}", i + 1);
        }
        let val_str = raw_val.trim();
        i += 1;

        if val_str.is_empty() || val_str.starts_with('#') {
            // Could be null, a block list (indented or column-0 `- item`), or
            // an indented nested mapping / continuation for an unrelated key.
            let mut list_items: Option<Vec<String>> = None;
            while i < lines.len() {
                let next = lines[i];
                let next_trimmed = next.trim();
                if next_trimmed.is_empty() || next_trimmed.starts_with('#') {
                    // Only consume blank/comment lines if followed by a list item
                    // or indented continuation.
                    if let Some(peek) = peek_next_nonempty(&lines, i + 1)
                        && (is_block_list_line(peek)
                            || (peek.starts_with(' ') || peek.starts_with('\t')))
                    {
                        i += 1;
                        continue;
                    }
                    break;
                }
                if let Some(item_raw) = strip_block_list_marker(next) {
                    let parsed = parse_scalar_or_wikilink(item_raw.trim())?;
                    let items = list_items.get_or_insert_with(Vec::new);
                    if let Some(s) = parsed {
                        items.push(s);
                    }
                    i += 1;
                    continue;
                }
                if next.starts_with(' ') || next.starts_with('\t') {
                    i += 1;
                    continue;
                }
                break;
            }
            let val = match list_items {
                Some(items) => YamlVal::List(items),
                None => YamlVal::Null,
            };
            out.push((key, val));
        } else if matches!(val_str, "|" | "|-" | "|+" | ">" | ">-" | ">+") {
            // Multiline block scalar.
            let folded = val_str.starts_with('>');
            let mut block_lines = Vec::new();
            let mut base_indent: Option<usize> = None;
            while i < lines.len() {
                let next = lines[i];
                if next.trim().is_empty() {
                    if let Some(peek) = peek_next_nonempty(&lines, i + 1)
                        && (peek.starts_with(' ') || peek.starts_with('\t'))
                    {
                        block_lines.push("");
                        i += 1;
                        continue;
                    }
                    break;
                }
                let indent = next.chars().take_while(|c| *c == ' ' || *c == '\t').count();
                if indent == 0 {
                    break;
                }
                let strip = *base_indent.get_or_insert(indent);
                let content_part = next.get(strip.min(next.len())..).unwrap_or("");
                block_lines.push(content_part);
                i += 1;
            }
            let joined = if folded {
                block_lines
                    .iter()
                    .map(|l| l.trim())
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                block_lines.join("\n").trim_end().to_string()
            };
            out.push((key, YamlVal::Scalar(joined)));
        } else {
            let parsed = parse_inline_value(val_str)?;
            out.push((key, parsed));
        }
    }

    Ok(out)
}

fn peek_next_nonempty<'a>(lines: &[&'a str], mut idx: usize) -> Option<&'a str> {
    while idx < lines.len() {
        let t = lines[idx].trim();
        if !t.is_empty() && !t.starts_with('#') {
            return Some(lines[idx]);
        }
        idx += 1;
    }
    None
}

fn is_block_list_line(line: &str) -> bool {
    strip_block_list_marker(line).is_some()
}

fn strip_block_list_marker(line: &str) -> Option<&str> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    if let Some(rest) = trimmed.strip_prefix("- ") {
        Some(rest)
    } else if trimmed == "-" {
        Some("")
    } else {
        None
    }
}

fn split_top_level_key_val(line: &str) -> Option<(&str, &str)> {
    // Allow quoted or plain keys; locate the first `:` that ends the key.
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double {
            if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            continue;
        }
        match b {
            b'"' if idx == 0 => in_double = true,
            b'\'' if idx == 0 => in_single = true,
            b':' => {
                // Key separator must be at EOL or followed by space/tab.
                let next = bytes.get(idx + 1).copied();
                if next.is_none() || matches!(next, Some(b' ' | b'\t')) {
                    let key = &line[..idx];
                    let val = &line[idx + 1..];
                    return Some((key, val));
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_inline_value(raw: &str) -> Result<YamlVal> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(YamlVal::Null);
    }

    // Handle single unquoted Obsidian wikilink `[[Target]]` (which naive YAML
    // parsers mistake for a nested flow sequence `[["Target"]]`).
    if is_single_wikilink(trimmed) {
        return Ok(YamlVal::Scalar(normalize_wikilink(trimmed)));
    }

    // Flow list `[...]`
    if trimmed.starts_with('[') {
        let items = parse_flow_list(trimmed)?;
        return Ok(YamlVal::List(items));
    }

    // Inline flow map `{...}` (e.g. from unrelated Obsidian plugins): accept cleanly.
    if trimmed.starts_with('{') {
        if !trimmed.ends_with('}') {
            bail!("unclosed flow mapping: {trimmed:?}");
        }
        return Ok(YamlVal::Scalar(trimmed.to_string()));
    }

    match parse_scalar_or_wikilink(trimmed)? {
        Some(s) => Ok(YamlVal::Scalar(s)),
        None => Ok(YamlVal::Null),
    }
}

/// Detect whether `s` is a single unquoted Obsidian wikilink like `[[Page]]` or
/// `[[Page|Alias]]` (and NOT a flow list of two items like `[[a], [b]]`).
fn is_single_wikilink(s: &str) -> bool {
    let stripped = strip_inline_comment(s).trim();
    if !(stripped.starts_with("[[") && stripped.ends_with("]]")) {
        return false;
    }
    let inner = &stripped[2..stripped.len() - 2];
    !inner.is_empty() && !inner.contains('[') && !inner.contains(']')
}

fn normalize_wikilink(s: &str) -> String {
    let stripped = strip_inline_comment(s).trim();
    if stripped.starts_with("[[") && stripped.ends_with("]]") {
        let inner = stripped[2..stripped.len() - 2].trim();
        format!("[[{inner}]]")
    } else {
        stripped.to_string()
    }
}

fn parse_flow_list(raw: &str) -> Result<Vec<String>> {
    let stripped = strip_inline_comment(raw).trim();
    if !stripped.starts_with('[') || !stripped.ends_with(']') {
        bail!("unclosed flow list: {raw:?}");
    }
    let inner = stripped[1..stripped.len() - 1].trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }

    let mut items = Vec::new();
    let mut cur = String::new();
    let mut chars = inner.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut bracket_depth = 0usize;

    while let Some(c) = chars.next() {
        if escaped {
            cur.push(c);
            escaped = false;
            continue;
        }
        if in_double {
            cur.push(c);
            if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            cur.push(c);
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    cur.push(chars.next().unwrap());
                } else {
                    in_single = false;
                }
            }
            continue;
        }

        match c {
            '"' => {
                in_double = true;
                cur.push(c);
            }
            '\'' => {
                in_single = true;
                cur.push(c);
            }
            '[' => {
                bracket_depth += 1;
                cur.push(c);
            }
            ']' => {
                if bracket_depth == 0 {
                    bail!("unexpected `]` in flow list: {raw:?}");
                }
                bracket_depth -= 1;
                cur.push(c);
            }
            ',' if bracket_depth == 0 => {
                let piece = cur.trim();
                if !piece.is_empty()
                    && let Some(val) = parse_scalar_or_wikilink(piece)?
                {
                    items.push(val);
                }
                cur.clear();
            }
            _ => cur.push(c),
        }
    }

    if in_single || in_double || bracket_depth != 0 {
        bail!("unterminated token in flow list: {raw:?}");
    }
    let tail = cur.trim();
    if !tail.is_empty()
        && let Some(val) = parse_scalar_or_wikilink(tail)?
    {
        items.push(val);
    }
    Ok(items)
}

fn parse_scalar_or_wikilink(raw: &str) -> Result<Option<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.starts_with('"') {
        return Ok(Some(parse_double_quoted(trimmed)?));
    }
    if trimmed.starts_with('\'') {
        return Ok(Some(parse_single_quoted(trimmed)?));
    }
    if is_single_wikilink(trimmed) {
        return Ok(Some(normalize_wikilink(trimmed)));
    }
    let clean = strip_inline_comment(trimmed).trim();
    if is_yaml_null(clean) {
        return Ok(None);
    }
    Ok(Some(clean.to_string()))
}

fn parse_double_quoted(raw: &str) -> Result<String> {
    let mut chars = raw.chars();
    let first = chars.next();
    debug_assert_eq!(first, Some('"'));
    let mut out = String::new();
    let mut closed = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                closed = true;
                break;
            }
            '\\' => {
                let Some(esc) = chars.next() else {
                    bail!("unterminated escape sequence in YAML string: {raw:?}");
                };
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    '0' => out.push('\0'),
                    'u' => {
                        let hex: String = chars.by_ref().take(4).collect();
                        if hex.len() != 4 {
                            bail!("invalid \\u escape in YAML string: {raw:?}");
                        }
                        let code = u32::from_str_radix(&hex, 16)
                            .with_context(|| format!("invalid \\u{hex} escape"))?;
                        let ch = char::from_u32(code)
                            .ok_or_else(|| anyhow::anyhow!("invalid unicode scalar U+{hex}"))?;
                        out.push(ch);
                    }
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                }
            }
            _ => out.push(c),
        }
    }
    if !closed {
        bail!("unclosed double-quoted YAML string: {raw:?}");
    }
    let trailing = chars.as_str().trim();
    if !trailing.is_empty() && !trailing.starts_with('#') {
        bail!("unexpected trailing characters after quoted string: {trailing:?}");
    }
    Ok(out)
}

fn parse_single_quoted(raw: &str) -> Result<String> {
    let mut chars = raw.chars().peekable();
    let first = chars.next();
    debug_assert_eq!(first, Some('\''));
    let mut out = String::new();
    let mut closed = false;
    while let Some(c) = chars.next() {
        if c == '\'' {
            if chars.peek() == Some(&'\'') {
                chars.next();
                out.push('\'');
            } else {
                closed = true;
                break;
            }
        } else {
            out.push(c);
        }
    }
    if !closed {
        bail!("unclosed single-quoted YAML string: {raw:?}");
    }
    let rest: String = chars.collect();
    let trailing = rest.trim();
    if !trailing.is_empty() && !trailing.starts_with('#') {
        bail!("unexpected trailing characters after single-quoted string: {trailing:?}");
    }
    Ok(out)
}

fn strip_inline_comment(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double {
            if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            continue;
        }
        match b {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'#' if idx == 0 || matches!(bytes[idx - 1], b' ' | b'\t') => {
                return &s[..idx];
            }
            _ => {}
        }
    }
    s
}

/// Format a YAML scalar, double-quoting wikilinks (`[[...]]`) and strings with
/// colons, special YAML characters, leading/trailing whitespace, or reserved
/// keywords.
pub fn format_yaml_scalar(value: &str) -> String {
    let needs_quote = value.is_empty()
        || value != value.trim()
        || value.contains("[[")
        || value.contains("]]")
        || value.contains(": ")
        || value.ends_with(':')
        || value.contains(" #")
        || value.starts_with('#')
        || value.contains(['\n', '\r', '\t', '"', '\'', '{', '}', '[', ']', ','])
        || value.starts_with([
            '&', '*', '!', '|', '>', '%', '@', '`', '?', '-', '~', ' ', '\t',
        ])
        || matches!(
            value.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "~"
        );
    if !needs_quote {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn format_frontmatter_entry(key: &str, value: &FrontmatterValue, eol: &str) -> Vec<String> {
    match value {
        FrontmatterValue::Remove => Vec::new(),
        FrontmatterValue::Null => vec![format!("{key}:{eol}")],
        FrontmatterValue::Bool(b) => vec![format!("{key}: {b}{eol}")],
        FrontmatterValue::String(s) => {
            if s.is_empty() {
                vec![format!("{key}:{eol}")]
            } else {
                vec![format!("{key}: {}{eol}", format_yaml_scalar(s))]
            }
        }
        FrontmatterValue::List(items) => {
            if items.is_empty() {
                vec![format!("{key}: []{eol}")]
            } else {
                let mut lines = Vec::with_capacity(items.len() + 1);
                lines.push(format!("{key}:{eol}"));
                for item in items {
                    lines.push(format!("  - {}{eol}", format_yaml_scalar(item)));
                }
                lines
            }
        }
    }
}

/// Surgically patch YAML frontmatter keys in `content`, modifying ONLY the raw
/// `[fm_start..fm_end]` byte span while preserving line endings (`\n` vs
/// `\r\n`), comments, key ordering, and every byte of the Markdown body.
pub fn patch_frontmatter_str(
    content: &str,
    updates: &[(String, FrontmatterValue)],
) -> Result<String> {
    if updates.is_empty() {
        return Ok(content.to_string());
    }

    let Some(span) = find_frontmatter_span(content)? else {
        // No frontmatter yet: prepend a fresh block preserving BOM and body verbatim.
        let eol = if content.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let bom_len = if content.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        };
        let bom = &content[..bom_len];
        let body = &content[bom_len..];
        let mut out = String::with_capacity(content.len() + 256);
        out.push_str(bom);
        out.push_str("---");
        out.push_str(eol);
        for (key, val) in updates {
            for line in format_frontmatter_entry(key, val, eol) {
                out.push_str(&line);
            }
        }
        out.push_str("---");
        out.push_str(eol);
        out.push_str(body);
        return Ok(out);
    };

    let eol = if span.crlf { "\r\n" } else { "\n" };
    let fm_raw = &content[span.fm_start..span.fm_end];

    // Split raw frontmatter into exact line slices (preserving original line endings).
    let mut raw_lines: Vec<String> = Vec::new();
    let mut offset = 0usize;
    while offset < fm_raw.len() {
        match fm_raw[offset..].find('\n') {
            Some(rel) => {
                let end = offset + rel + 1;
                raw_lines.push(fm_raw[offset..end].to_string());
                offset = end;
            }
            None => {
                raw_lines.push(fm_raw[offset..].to_string());
                offset = fm_raw.len();
            }
        }
    }

    // Group raw_lines into blocks: either a top-level key block or a standalone
    // comment/blank/other line so comments and untouched keys stay byte-identical.
    #[derive(Debug)]
    struct FmBlock {
        key: Option<String>,
        lines: Vec<String>,
    }

    let mut blocks: Vec<FmBlock> = Vec::new();
    let mut i = 0usize;
    while i < raw_lines.len() {
        let line_clean = raw_lines[i].trim_end_matches(['\r', '\n']);
        let trimmed = line_clean.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            blocks.push(FmBlock {
                key: None,
                lines: vec![raw_lines[i].clone()],
            });
            i += 1;
            continue;
        }
        if !line_clean.starts_with([' ', '\t'])
            && let Some((raw_key, raw_val)) = split_top_level_key_val(line_clean)
        {
            let key = raw_key.trim().to_string();
            let val_trimmed = raw_val.trim();
            let mut block_lines = vec![raw_lines[i].clone()];
            i += 1;

            let can_have_children = val_trimmed.is_empty()
                || val_trimmed.starts_with('#')
                || matches!(val_trimmed, "|" | "|-" | "|+" | ">" | ">-" | ">+");
            if can_have_children {
                // Consume indented continuation lines or block-list `- item` lines
                // belonging to this key, without swallowing trailing comments/blanks
                // that precede the next key.
                while i < raw_lines.len() {
                    let next_clean = raw_lines[i].trim_end_matches(['\r', '\n']);
                    let next_trimmed = next_clean.trim();
                    if next_trimmed.is_empty() || next_trimmed.starts_with('#') {
                        // Look ahead to see if another child line follows.
                        let mut look = i + 1;
                        let mut more_children = false;
                        while look < raw_lines.len() {
                            let lc = raw_lines[look].trim_end_matches(['\r', '\n']);
                            let lt = lc.trim();
                            if lt.is_empty() || lt.starts_with('#') {
                                look += 1;
                                continue;
                            }
                            if lc.starts_with([' ', '\t']) || is_block_list_line(lc) {
                                more_children = true;
                            }
                            break;
                        }
                        if more_children {
                            block_lines.push(raw_lines[i].clone());
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    if next_clean.starts_with([' ', '\t']) || is_block_list_line(next_clean) {
                        block_lines.push(raw_lines[i].clone());
                        i += 1;
                        continue;
                    }
                    break;
                }
            }

            blocks.push(FmBlock {
                key: Some(key),
                lines: block_lines,
            });
            continue;
        }

        blocks.push(FmBlock {
            key: None,
            lines: vec![raw_lines[i].clone()],
        });
        i += 1;
    }

    // Apply updates in order.
    for (key, value) in updates {
        let replacement = format_frontmatter_entry(key, value, eol);
        if let Some(pos) = blocks.iter().position(|b| b.key.as_deref() == Some(key)) {
            if matches!(value, FrontmatterValue::Remove) {
                blocks.remove(pos);
            } else {
                blocks[pos].lines = replacement;
            }
        } else if !matches!(value, FrontmatterValue::Remove) {
            blocks.push(FmBlock {
                key: Some(key.clone()),
                lines: replacement,
            });
        }
    }

    let mut patched_fm = String::with_capacity(fm_raw.len() + 128);
    for block in blocks {
        for line in block.lines {
            patched_fm.push_str(&line);
        }
    }
    if !patched_fm.is_empty() && !patched_fm.ends_with('\n') {
        patched_fm.push_str(eol);
    }

    let mut out = String::with_capacity(content.len() + 128);
    out.push_str(&content[..span.fm_start]);
    out.push_str(&patched_fm);
    out.push_str(&content[span.fm_end..]);
    Ok(out)
}

/// Surgically patch YAML frontmatter in `path` with optional optimistic
/// concurrency `(mtime_ns, len)` check and Obsidian-Sync-safe atomic temp-file
/// rename (same-directory dot-prefixed `.name.hc-<pid>-<seq>.tmp`, preserving
/// file mode and calling `sync_all()`).
pub fn patch_frontmatter_file(
    path: &Path,
    updates: &[(String, FrontmatterValue)],
    expected_fingerprint: Option<(u64, u64)>,
) -> Result<()> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("inspecting {}", path.display()))?;
    if meta.file_type().is_symlink() {
        bail!(
            "refusing to patch frontmatter through symlink {}",
            path.display()
        );
    }
    if !meta.is_file() {
        bail!("{} is not a regular file", path.display());
    }
    let fp = file_fingerprint(&meta);
    if let Some(expected) = expected_fingerprint
        && fp != expected
    {
        bail!(
            "concurrent modification detected for {} (expected fingerprint {:?}, found {:?})",
            path.display(),
            expected,
            fp
        );
    }

    let raw =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let patched = patch_frontmatter_str(&raw, updates)?;
    if patched == raw {
        return Ok(());
    }

    let mode = meta.permissions().mode() & 0o777;
    atomic_write_obsidian_safe(path, patched.as_bytes(), mode, expected_fingerprint)
}

/// Atomically write `bytes` to a Markdown file in an Obsidian vault using a
/// same-directory dot-prefixed non-`.md` temp file (`.name.hc-<pid>-<seq>.tmp`)
/// so Obsidian Sync ignores it, preserving `mode`, calling `sync_all()`, and
/// re-verifying `expected_fingerprint` immediately prior to `rename`.
pub(crate) fn atomic_write_obsidian_safe(
    target: &Path,
    bytes: &[u8],
    mode: u32,
    expected_fingerprint: Option<(u64, u64)>,
) -> Result<()> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("note.md");
    let seq = PATCH_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{file_name}.hc-{}-{seq}.tmp", std::process::id()));

    let write_res = (|| -> Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)
            .with_context(|| format!("creating temp file {}", tmp.display()))?;
        std::fs::set_permissions(&tmp, Permissions::from_mode(mode))
            .with_context(|| format!("setting permissions on {}", tmp.display()))?;
        f.write_all(bytes)
            .with_context(|| format!("writing {}", tmp.display()))?;
        f.sync_all()
            .with_context(|| format!("syncing {}", tmp.display()))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }

    if let Some(expected) = expected_fingerprint {
        let current_fp = std::fs::symlink_metadata(target)
            .ok()
            .map(|m| file_fingerprint(&m));
        if current_fp != Some(expected) {
            let _ = std::fs::remove_file(&tmp);
            bail!(
                "concurrent modification detected for {} before rename",
                target.display()
            );
        }
    }

    if let Err(err) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err)
            .with_context(|| format!("renaming {} to {}", tmp.display(), target.display()));
    }
    Ok(())
}
