//! What the desktop apps do on their machine: bounded code execution, vault
//! saves, exports, sending to a reMarkable and the resume state.
//!
//! The controls of a card run in the daemon (`crate::card_actions`), which
//! takes the journal and memory writes from here. The functions for lights,
//! albums, journal ticks and skill templates are left for the cards of a daemon
//! that sends no `view`, which only the Linux app still draws.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::config::{Config, DEFAULT_REMARKABLE_DIR, Present};
use crate::policy::Policy;
use crate::protocol::{Reply, Request};
use crate::render::{
    ExportDocument, ExportFormat, render_export_html, render_export_markdown,
    render_export_plain_text,
};
use crate::store;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct SnippetOutcome {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub duration_ms: u64,
    pub timed_out: bool,
}

/// Check whether a runnable code snippet uses any command blocked by
/// `permissions.deny` (checking both the selected interpreter and the snippet body).
pub fn check_snippet_denied(deny: &[String], code: &str, lang: &str) -> Option<String> {
    let policy = Policy::new(deny);
    let norm_lang = lang.trim().to_ascii_lowercase();
    let runner = match norm_lang.as_str() {
        "bash" => "bash",
        "zsh" => "zsh",
        "python" | "py" => "python3",
        _ => "sh",
    };
    if let Some(word) = policy.denied_word(runner) {
        return Some(word);
    }
    policy.denied_word(code)
}

/// The title of the question before a snippet runs, and the snippet as the
/// question shows it. It is never cut: what runs has to be there to read, so
/// a host puts it where it can scroll.
pub fn format_snippet_confirm_preview(code: &str, lang: &str) -> (String, String) {
    let display_lang = match lang.trim() {
        "" => "sh",
        other => other,
    };
    let heading = format!("Run {display_lang} snippet?");
    // GTK shows nothing at all of a text with a NUL in it.
    let code = code.replace("\r\n", "\n").replace('\0', "\u{2400}");
    let preview = if code.is_empty() {
        "(empty snippet)".to_string()
    } else {
        code
    };
    (heading, preview)
}

/// Execute a runnable snippet (`bash`, `zsh`, `python`/`py`, or `sh`/`shell`)
/// in its own process group with `PR_SET_NO_NEW_PRIVS`, a wall-clock timeout,
/// and 64 KiB output caps.
pub fn execute_snippet_with_timeout(code: &str, lang: &str, timeout: Duration) -> SnippetOutcome {
    let started = Instant::now();
    let norm_lang = lang.trim().to_ascii_lowercase();
    let mut cmd = match norm_lang.as_str() {
        "bash" => {
            let mut c = Command::new("bash");
            c.arg("-c").arg(code);
            c
        }
        "zsh" => {
            let mut c = Command::new("zsh");
            c.arg("-c").arg(code);
            c
        }
        "python" | "py" => {
            let mut c = Command::new("python3");
            c.arg("-c").arg(code);
            c
        }
        _ => {
            let mut c = Command::new("sh");
            c.arg("-c").arg(code);
            c
        }
    };

    cmd.process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Prevent setuid privilege escalation on Linux even when the viewer was
    // launched from the compositor/launcher instead of `hey-computer.service`.
    // SAFETY: `prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)` is async-signal-safe and
    // applies only to the forked child before exec.
    #[cfg(target_os = "linux")]
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            return SnippetOutcome {
                stdout: String::new(),
                stderr: format!("Failed to spawn `{norm_lang}` runner: {err}"),
                exit_code: 127,
                duration_ms: started.elapsed().as_millis() as u64,
                timed_out: false,
            };
        }
    };

    let pid = child.id() as i32;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_handle = std::thread::spawn(move || read_bounded_pipe(stdout_pipe, 64 * 1024));
    let err_handle = std::thread::spawn(move || read_bounded_pipe(stderr_pipe, 64 * 1024));

    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if started.elapsed() >= timeout {
                    timed_out = true;
                    if pid > 0 {
                        // SAFETY: child was spawned in its own process group (`process_group(0)`),
                        // so `-pid` targets only the snippet and its descendants.
                        unsafe {
                            libc::kill(-pid, libc::SIGKILL);
                        }
                    }
                    let _ = child.kill();
                    break child.wait().ok();
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break None,
        }
    };

    let stdout = out_handle.join().unwrap_or_default();
    let mut stderr = err_handle.join().unwrap_or_default();
    if timed_out {
        if !stderr.is_empty() && !stderr.ends_with('\n') {
            stderr.push('\n');
        }
        stderr.push_str(&format!(
            "[{}] Timed out after {:.1}s.",
            crate::copy::shared().brand.app,
            timeout.as_secs_f64()
        ));
    }
    let exit_code = if timed_out {
        124
    } else {
        status.and_then(|s| s.code()).unwrap_or(-1)
    };

    SnippetOutcome {
        stdout,
        stderr,
        exit_code,
        duration_ms: started.elapsed().as_millis() as u64,
        timed_out,
    }
}

fn read_bounded_pipe<R: Read>(pipe: Option<R>, cap: usize) -> String {
    let Some(pipe) = pipe else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = pipe.take((cap + 1) as u64).read_to_end(&mut buf);
    bounded_text(buf, cap)
}

fn bounded_text(mut buf: Vec<u8>, cap: usize) -> String {
    let truncated = buf.len() > cap;
    if truncated {
        buf.truncate(cap);
    }
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if truncated {
        text.push_str("\n… [output truncated at 64 KiB]");
    }
    text
}

/* --------------------------------------------------------------------------
Vault Journal Appends, Task Prepending & Checkbox Toggling (Local Date)
-------------------------------------------------------------------------- */

#[derive(Debug, Clone)]
pub struct VaultSaveOutcome {
    pub saved: bool,
    pub preview_only: bool,
    pub quiet: bool,
    pub path: String,
    pub preview: String,
    pub message: String,
}

fn normalize_task_line(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("- [ ] ")
        || trimmed.starts_with("- [x] ")
        || trimmed.starts_with("- [X] ")
    {
        trimmed.to_string()
    } else if let Some(rest) = trimmed.strip_prefix("- ") {
        format!("- [ ] {}", rest.trim())
    } else {
        format!("- [ ] {trimmed}")
    }
}

fn is_markdown_task_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(after_dash) = trimmed.strip_prefix("- [") else {
        return false;
    };
    let mut chars = after_dash.chars();
    let Some(mark) = chars.next() else {
        return false;
    };
    matches!(mark, ' ' | 'x' | 'X') && chars.next() == Some(']')
}

/// If `normalized` (LF-normalized) begins with valid YAML frontmatter
/// (`---\n...\n---`), return the byte offset immediately after the closing
/// delimiter line; otherwise return `0`.
fn yaml_frontmatter_end(normalized: &str) -> usize {
    let mut lines = normalized.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return 0;
    };
    if first.trim_end_matches('\n').trim_end_matches([' ', '\t']) != "---" {
        return 0;
    }
    let mut offset = first.len();
    for line in lines {
        offset += line.len();
        let trimmed = line.trim_end_matches('\n').trim_end_matches([' ', '\t']);
        if trimmed == "---" || trimmed == "..." {
            return offset;
        }
    }
    0
}

fn parse_atx_heading(line: &str) -> Option<(usize, &str)> {
    let no_nl = line.trim_end_matches('\n');
    let trimmed = no_nl.trim_start();
    let level = trimmed.bytes().take_while(|&b| b == b'#').count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = &trimmed[level..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    Some((level, title))
}

fn update_fence_state(line: &str, fence: &mut Option<(char, usize)>) {
    let trimmed = line.trim_end_matches('\n').trim_start();
    let Some(first) = trimmed.chars().next() else {
        return;
    };
    if first != '`' && first != '~' {
        return;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return;
    }
    match *fence {
        Some((ch, len)) if ch == first && count >= len && trimmed[count..].trim().is_empty() => {
            *fence = None;
        }
        None => {
            *fence = Some((first, count));
        }
        _ => {}
    }
}

/// Find a Markdown heading section matching `target_section` inside `body`,
/// returning `(heading_end, section_end)` byte offsets relative to `body`.
///
/// `target_section` may include leading `#` markers (e.g. `"## Personal"`) or
/// just the heading title (e.g. `"Personal"`, `"Work (MCP)"`).
fn find_markdown_section(body: &str, target_section: &str) -> Option<(usize, usize)> {
    let want_raw = target_section.trim();
    if want_raw.is_empty() {
        return None;
    }
    let (want_level, want_title) = if let Some((lvl, title)) = parse_atx_heading(want_raw) {
        (Some(lvl), title)
    } else {
        (None, want_raw)
    };
    if want_title.is_empty() {
        return None;
    }

    let mut offset = 0usize;
    let mut fence: Option<(char, usize)> = None;
    let mut matched: Option<(usize, usize)> = None; // (matched_level, heading_end)

    for line in body.split_inclusive('\n') {
        let line_start = offset;
        let line_end = offset + line.len();
        let was_in_fence = fence.is_some();
        update_fence_state(line, &mut fence);
        if !was_in_fence
            && fence.is_none()
            && let Some((level, title)) = parse_atx_heading(line)
        {
            if let Some((matched_level, heading_end)) = matched {
                if level <= matched_level {
                    return Some((heading_end, line_start));
                }
            } else {
                let level_ok = want_level.is_none_or(|w| w == level);
                if level_ok && title.eq_ignore_ascii_case(want_title) {
                    matched = Some((level, line_end));
                }
            }
        }
        offset = line_end;
    }

    matched.map(|(_, heading_end)| (heading_end, body.len()))
}

fn insert_task_into_section(
    normalized: &str,
    abs_heading_end: usize,
    abs_section_end: usize,
    clean: &str,
) -> String {
    let section_slice = &normalized[abs_heading_end..abs_section_end];

    // 1. If the section already has a `- [` task line, prepend right before it.
    let mut rel_offset = 0usize;
    for line in section_slice.split_inclusive('\n') {
        if is_markdown_task_line(line) {
            let abs_pos = abs_heading_end + rel_offset;
            let indent_len = line.len() - line.trim_start().len();
            let indent = &line[..indent_len];
            let mut out = String::with_capacity(normalized.len() + clean.len() + indent_len + 2);
            out.push_str(&normalized[..abs_pos]);
            out.push_str(indent);
            out.push_str(clean);
            out.push('\n');
            out.push_str(&normalized[abs_pos..]);
            if !out.ends_with('\n') {
                out.push('\n');
            }
            return out;
        }
        rel_offset += line.len();
    }

    // 2. Otherwise insert immediately below the section heading.
    let before = normalized[..abs_heading_end].trim_end_matches('\n');
    let after_section = &normalized[abs_section_end..];
    if section_slice.trim().is_empty() {
        if after_section.trim().is_empty() {
            format!("{before}\n{clean}\n")
        } else {
            format!(
                "{before}\n{clean}\n\n{}",
                ensure_trailing_newline(after_section.trim_start_matches('\n'))
            )
        }
    } else {
        let rest = normalized[abs_heading_end..].trim_start_matches('\n');
        format!("{before}\n{clean}\n\n{}", ensure_trailing_newline(rest))
    }
}

/// Insert a `- [ ] ...` task line into a Journal note while preserving YAML
/// frontmatter and respecting the section-grouped TODO layout (`## Personal`)
/// when present.
pub fn insert_journal_task_prepend(existing: &str, task_line: &str) -> String {
    insert_journal_task_prepend_in_section(existing, task_line, None)
}

/// Insert a `- [ ] ...` task line into a Journal note, optionally targeting a
/// specific Markdown heading `section` (e.g. `"Personal"` or `"## Work (MCP)"`).
///
/// Precedence (always strictly after any YAML frontmatter `--- ... ---`):
/// 1. Explicit `section` heading if specified and present in the note.
/// 2. `## Personal` heading when no explicit section is given and that section
///    exists (preventing tasks from landing in `## Work (MCP)` on 6-section notes).
/// 3. Before the first `- [` task line in the body.
/// 4. Immediately after the top `# ...` heading in the body.
/// 5. Immediately after YAML frontmatter (or top of file when none exists).
pub fn insert_journal_task_prepend_in_section(
    existing: &str,
    task_line: &str,
    section: Option<&str>,
) -> String {
    let updated = insert_task_line(&existing.replace("\r\n", "\n"), task_line, section);
    if existing.contains("\r\n") {
        updated.replace('\n', "\r\n")
    } else {
        updated
    }
}

/// [`insert_journal_task_prepend_in_section`] for a note with the line ends
/// `\n`.
fn insert_task_line(normalized: &str, task_line: &str, section: Option<&str>) -> String {
    let clean = normalize_task_line(task_line);
    if normalized.trim().is_empty() {
        return format!("{clean}\n");
    }

    let fm_end = yaml_frontmatter_end(normalized);
    let body = &normalized[fm_end..];

    // 1. Caller-specified section (when present in the body).
    if let Some(target_sec) = section.map(str::trim).filter(|s| !s.is_empty())
        && let Some((h_end, s_end)) = find_markdown_section(body, target_sec)
    {
        return insert_task_into_section(normalized, fm_end + h_end, fm_end + s_end, &clean);
    }

    // 2. Default to `## Personal` when the section-grouped TODO layout is present.
    if let Some((h_end, s_end)) = find_markdown_section(body, "## Personal") {
        return insert_task_into_section(normalized, fm_end + h_end, fm_end + s_end, &clean);
    }

    // 3. Before the first `- [` task line in the body (after frontmatter).
    let mut byte_offset = fm_end;
    for line in body.split_inclusive('\n') {
        if is_markdown_task_line(line) {
            let indent_len = line.len() - line.trim_start().len();
            let indent = &line[..indent_len];
            let mut out = String::with_capacity(normalized.len() + clean.len() + indent_len + 2);
            out.push_str(&normalized[..byte_offset]);
            out.push_str(indent);
            out.push_str(&clean);
            out.push('\n');
            out.push_str(&normalized[byte_offset..]);
            if !out.ends_with('\n') {
                out.push('\n');
            }
            return out;
        }
        byte_offset += line.len();
    }

    // 4. Immediately after the top `# ...` heading in the body when no tasks exist yet.
    byte_offset = fm_end;
    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("# ") || trimmed == "#" {
            let end_of_heading = byte_offset + line.len();
            let head = normalized[..end_of_heading].trim_end_matches('\n');
            let rest = normalized[end_of_heading..].trim_start_matches('\n');
            return if rest.is_empty() {
                format!("{head}\n\n{clean}\n")
            } else {
                format!("{head}\n\n{clean}\n\n{}", ensure_trailing_newline(rest))
            };
        }
        byte_offset += line.len();
    }

    // 5. After YAML frontmatter (if any), otherwise top of file.
    if fm_end > 0 {
        let fm = normalized[..fm_end].trim_end_matches('\n');
        let rest = body.trim_start_matches('\n');
        if rest.is_empty() {
            format!("{fm}\n\n{clean}\n")
        } else {
            format!("{fm}\n\n{clean}\n\n{}", ensure_trailing_newline(rest))
        }
    } else {
        format!(
            "{clean}\n\n{}",
            ensure_trailing_newline(normalized.trim_start_matches('\n'))
        )
    }
}

/// Toggle `- [ ]` <-> `- [x]` on the matching task line inside a Journal note.
pub fn toggle_journal_task_line(
    existing: &str,
    task_text: &str,
    desired_done: Option<bool>,
) -> Option<(String, bool)> {
    let target = task_text.trim();
    if target.is_empty() {
        return None;
    }

    let normalized = existing.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();

    let find_match = |exact: bool| -> Option<(usize, bool, String)> {
        for (idx, &line) in lines.iter().enumerate() {
            let indent_len = line.len() - line.trim_start().len();
            let indent = &line[..indent_len];
            let trimmed = &line[indent_len..];
            let (was_done, body) = if let Some(rest) = trimmed.strip_prefix("- [ ]") {
                (false, rest.trim())
            } else if let Some(rest) = trimmed
                .strip_prefix("- [x]")
                .or_else(|| trimmed.strip_prefix("- [X]"))
            {
                (true, rest.trim())
            } else {
                continue;
            };

            let body_no_tag = strip_trailing_hashtag(body);
            let matched = if exact {
                body == target || body_no_tag == target
            } else {
                body.eq_ignore_ascii_case(target)
                    || body_no_tag.eq_ignore_ascii_case(target)
                    || body.contains(target)
            };
            if matched {
                let next_done = desired_done.unwrap_or(!was_done);
                let mark = if next_done { "x" } else { " " };
                let replaced = format!("{indent}- [{mark}] {body}");
                return Some((idx, next_done, replaced));
            }
        }
        None
    };

    let (line_idx, next_done, replaced_line) = find_match(true).or_else(|| find_match(false))?;

    let mut out_lines: Vec<String> = lines.into_iter().map(String::from).collect();
    out_lines[line_idx] = replaced_line;
    let mut joined = out_lines.join("\n");
    joined.push('\n');
    Some((joined, next_done))
}

fn strip_trailing_hashtag(s: &str) -> &str {
    let trimmed = s.trim_end();
    if let Some((before, last_word)) = trimmed.rsplit_once(char::is_whitespace)
        && last_word.starts_with('#')
        && last_word.len() > 1
    {
        return before.trim_end();
    }
    trimmed
}

pub fn save_to_vault(
    vault_dir: Option<&Path>,
    mode: &str,
    title: &str,
    markdown: &str,
    section: Option<&str>,
) -> Result<VaultSaveOutcome> {
    let date = store::local_today_ymd();
    let rel_note = format!("Journal/{date}.md");
    let is_prepend = mode == "prepend_task";
    let preview_entry = if is_prepend {
        format!("{}\n", normalize_task_line(markdown))
    } else {
        format!(
            "\n## {} · {title}\n\n{}\n",
            crate::copy::shared().brand.app,
            markdown.trim()
        )
    };

    let Some(vault_root) = vault_dir.filter(|p| !p.as_os_str().is_empty()) else {
        let preview_path = format!("<vault>/{rel_note}");
        let msg = format!("Safe preview (configure a vault path to write): {rel_note}");
        return Ok(VaultSaveOutcome {
            saved: false,
            preview_only: true,
            quiet: false,
            path: preview_path,
            preview: preview_entry.trim_start().to_string(),
            message: msg,
        });
    };

    let journal_dir = vault_root.join("Journal");
    std::fs::create_dir_all(&journal_dir)
        .with_context(|| format!("creating {}", journal_dir.display()))?;
    let target = journal_dir.join(format!("{date}.md"));

    if is_prepend {
        let existing = match std::fs::read_to_string(&target) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", target.display())),
        };
        let updated = match section {
            Some(sec) => insert_journal_task_prepend_in_section(&existing, markdown, Some(sec)),
            None => insert_journal_task_prepend(&existing, markdown),
        };
        atomic_write_preserving_mode(&target, updated.as_bytes(), None)?;
        let msg = format!("Added task to {}", target.display());
        Ok(VaultSaveOutcome {
            saved: true,
            preview_only: false,
            quiet: true,
            path: target.display().to_string(),
            preview: preview_entry.trim_start().to_string(),
            message: msg,
        })
    } else {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&target)
            .with_context(|| format!("opening {}", target.display()))?;
        f.write_all(preview_entry.as_bytes())
            .with_context(|| format!("appending to {}", target.display()))?;
        f.flush()?;
        let msg = format!("Appended answer to {}", target.display());
        Ok(VaultSaveOutcome {
            saved: true,
            preview_only: false,
            quiet: false,
            path: target.display().to_string(),
            preview: preview_entry.trim_start().to_string(),
            message: msg,
        })
    }
}

pub fn toggle_vault_journal_task(
    vault_dir: Option<&Path>,
    task_text: &str,
    desired_done: Option<bool>,
) -> Result<(PathBuf, bool)> {
    let Some(vault_root) = vault_dir.filter(|p| !p.as_os_str().is_empty()) else {
        bail!("Vault path is not configured");
    };
    let date = store::local_today_ymd();
    let target = vault_root.join("Journal").join(format!("{date}.md"));
    let existing = std::fs::read_to_string(&target)
        .with_context(|| format!("reading {}", target.display()))?;
    let Some((updated, new_done)) = toggle_journal_task_line(&existing, task_text, desired_done)
    else {
        bail!(
            "task `{}` not found in {}",
            task_text.trim(),
            target.display()
        );
    };
    atomic_write_preserving_mode(&target, updated.as_bytes(), None)?;
    Ok((target, new_done))
}

/* --------------------------------------------------------------------------
Skill Template & Distilled Skill Writing (`0700` dir, `0600` files)
-------------------------------------------------------------------------- */

#[derive(Debug, Clone)]
pub struct SkillSaveOutcome {
    pub saved: bool,
    pub preview_only: bool,
    pub skill_name: String,
    pub path: String,
    pub message: String,
}

/// Sanitize a skill directory slug to lowercase ASCII letters, digits, and `-`.
/// When `ensure_widget_prefix` is true (widget template saves), prefixes
/// `widget-` if not already `widget-*`.
pub fn sanitize_skill_slug(raw: &str, ensure_widget_prefix: bool) -> String {
    let base = raw
        .trim()
        .trim_end_matches("/SKILL.md")
        .rsplit('/')
        .next()
        .unwrap_or(raw.trim());
    let mut slug = String::with_capacity(base.len());
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if matches!(ch, '-' | '_' | ' ') && !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let cleaned = slug.trim_matches('-');
    if cleaned.is_empty() {
        return if ensure_widget_prefix {
            "widget-custom".to_string()
        } else {
            "distilled-skill".to_string()
        };
    }
    if ensure_widget_prefix && !cleaned.starts_with("widget-") {
        if cleaned == "widget" {
            "widget-custom".to_string()
        } else {
            format!("widget-{cleaned}")
        }
    } else {
        cleaned.to_string()
    }
}

pub fn save_skill_files(
    skills_dir: Option<&Path>,
    raw_name: &str,
    skill_markdown: &str,
    template_html: &str,
    ensure_widget_prefix: bool,
) -> Result<SkillSaveOutcome> {
    let skill_name = sanitize_skill_slug(raw_name, ensure_widget_prefix);
    let Some(root) = skills_dir.filter(|p| !p.as_os_str().is_empty()) else {
        let preview_path = format!("$XDG_CONFIG_HOME/hey-computer/skills/{skill_name}/SKILL.md");
        let msg = format!("Safe preview (configure a skills directory to write): {preview_path}");
        return Ok(SkillSaveOutcome {
            saved: false,
            preview_only: true,
            skill_name,
            path: preview_path,
            message: msg,
        });
    };

    ensure_private_dir_0700(root)?;
    let dir = root.join(&skill_name);
    ensure_private_dir_0700(&dir)?;

    let skill_md_path = dir.join("SKILL.md");
    let clean_md = ensure_trailing_newline(skill_markdown.trim_end());
    atomic_write_private_0600(&skill_md_path, clean_md.as_bytes())?;

    if !template_html.trim().is_empty() {
        let clean_html = ensure_trailing_newline(template_html.trim_end());
        atomic_write_private_0600(&dir.join("template.html"), clean_html.as_bytes())?;
    }

    let path_str = skill_md_path.display().to_string();
    let msg = format!("Saved skill to {path_str}");
    Ok(SkillSaveOutcome {
        saved: true,
        preview_only: false,
        skill_name,
        path: path_str,
        message: msg,
    })
}

/* --------------------------------------------------------------------------
Distillation Review (`distill_diff` -> `approve_changes`)
-------------------------------------------------------------------------- */

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DistillHunk {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillDraftInput {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default, alias = "preview_markdown")]
    pub preview_markdown: String,
}

#[derive(Debug, Clone)]
pub struct DistillApproveOutcome {
    pub target_file: PathBuf,
    pub applied_hunks: usize,
    pub combined_chars: usize,
    pub max_chars: usize,
    pub skill_saved_path: Option<PathBuf>,
    pub project_slug: Option<String>,
    pub message: String,
}

/// Apply accepted distillation hunks (`add`, `update`, `remove`, `prune`) to an
/// existing `memory.md` body: all of them, or none and an error.
///
/// Old text is whole lines of the section that the hunk names, and it has to
/// stand there exactly once. A part of a line is another entry (`- Likes tea`
/// in `- Likes teapots`), and so is the same line in another section. What no
/// hunk names stays as it is. A hunk that would change nothing, because its
/// text is there already or not there any more, is an error too: whoever
/// approved it was shown a change.
///
/// The errors are shown and may be logged, so they say nothing of the memory.
pub fn apply_distill_hunks(existing: &str, hunks: &[DistillHunk]) -> Result<String> {
    let crlf = existing.contains("\r\n");
    let mut content = existing.replace("\r\n", "\n");
    for (i, hunk) in hunks.iter().enumerate() {
        content = apply_distill_hunk(&content, hunk).with_context(|| {
            format!(
                "change {} of the {} selected ones cannot be made, so none was",
                i + 1,
                hunks.len()
            )
        })?;
    }
    Ok(if crlf {
        content.replace('\n', "\r\n")
    } else {
        content
    })
}

/// The text of one side of a hunk, without empty lines around it.
fn hunk_text(side: Option<&str>) -> String {
    let side = side.unwrap_or("").replace("\r\n", "\n");
    side.trim_end().trim_start_matches('\n').to_string()
}

fn apply_distill_hunk(content: &str, hunk: &DistillHunk) -> Result<String> {
    let before = hunk_text(hunk.before.as_deref());
    let after = hunk_text(hunk.after.as_deref());
    match hunk.kind.trim().to_ascii_lowercase().as_str() {
        "add" if !before.is_empty() => bail!("it adds something and also takes something away"),
        "add" | "update" if before.is_empty() => {
            if after.is_empty() {
                bail!("it says nothing");
            }
            append_under_section(content, &hunk.section, &after)
        }
        "remove" | "prune" if before.is_empty() => bail!("it does not say what to take away"),
        "update" | "remove" | "prune" => replace_lines(content, &hunk.section, &before, &after),
        _ => bail!("it is of no kind that is known here"),
    }
}

fn normalize_section_heading(section: &str) -> String {
    let trimmed = section.trim();
    if trimmed.is_empty() {
        "## Memory".to_string()
    } else if trimmed.starts_with('#') {
        trimmed.to_string()
    } else {
        format!("## {trimmed}")
    }
}

/// The headings of `lines` that are not in a block of code: where, how deep,
/// and what they say.
fn markdown_headings<'a>(lines: &[&'a str]) -> Vec<(usize, usize, &'a str)> {
    let mut fenced = false;
    let mut found = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
        }
        let title = line.trim_start_matches('#');
        let level = line.len() - title.len();
        if !fenced
            && (1..=6).contains(&level)
            && (title.is_empty() || title.starts_with([' ', '\t']))
        {
            found.push((i, level, title.trim()));
        }
    }
    found
}

/// The lines of the section that `heading` names, its heading first, or `None`
/// if there is none. One of the same level goes before one that only has the
/// same title. A section ends where one begins that is not part of it.
fn section_lines(lines: &[&str], heading: &str) -> Result<Option<std::ops::Range<usize>>> {
    let title = heading.trim_start_matches('#');
    let level = heading.len() - title.len();
    let headings = markdown_headings(lines);
    let mut named: Vec<_> = headings
        .iter()
        .filter(|(_, _, t)| t.eq_ignore_ascii_case(title.trim()))
        .collect();
    if named.iter().any(|(_, l, _)| *l == level) {
        named.retain(|(_, l, _)| *l == level);
    }
    match named[..] {
        [] => Ok(None),
        [&(start, level, _)] => {
            let end = headings
                .iter()
                .find(|(i, l, _)| *i > start && *l <= level.max(2))
                .map_or(lines.len(), |(i, _, _)| *i);
            Ok(Some(start..end))
        }
        _ => bail!("the memory file has more than one section of this name"),
    }
}

fn append_under_section(content: &str, section: &str, entry: &str) -> Result<String> {
    let heading = normalize_section_heading(section);
    if content.trim().is_empty() {
        return Ok(format!("{heading}\n\n{entry}\n"));
    }
    let lines: Vec<&str> = content.lines().collect();
    let Some(found) = section_lines(&lines, &heading)? else {
        return Ok(format!("{}\n\n{heading}\n\n{entry}\n", content.trim_end()));
    };
    let new: Vec<&str> = entry.lines().collect();
    if found
        .clone()
        .any(|at| stand_at(&new, &lines[..found.end], at))
    {
        bail!("what it adds is in that section already");
    }
    // Trim trailing blank lines inside the section so the new bullet sits cleanly with its peers.
    let mut before_part = lines[..found.end].to_vec();
    while before_part.last().is_some_and(|l| l.trim().is_empty()) {
        before_part.pop();
    }
    let after_part = &lines[found.end..];
    let mut out = before_part.join("\n");
    if before_part.len() == found.start + 1 {
        out.push_str("\n\n");
    } else {
        out.push('\n');
    }
    out.push_str(entry);
    out.push('\n');
    if !after_part.is_empty() {
        out.push('\n');
        out.push_str(&after_part.join("\n"));
        out.push('\n');
    }
    Ok(out)
}

/// Whether the lines of an entry stand at `at`. How far it is indented is
/// often left out where it begins, and nobody sees what is behind a line.
fn stand_at(entry: &[&str], lines: &[&str], at: usize) -> bool {
    let Some(there) = lines.get(at..at + entry.len()) else {
        return false;
    };
    entry.iter().zip(there).enumerate().all(|(i, (a, b))| {
        if i == 0 {
            a.trim() == b.trim()
        } else {
            a.trim_end() == b.trim_end()
        }
    })
}

/// Puts `after`, or nothing, in the place of the lines `before` of `section`,
/// or of the whole file if the hunk names no section.
fn replace_lines(content: &str, section: &str, before: &str, after: &str) -> Result<String> {
    let lines: Vec<&str> = content.lines().collect();
    let within = if section.trim().is_empty() {
        0..lines.len()
    } else {
        section_lines(&lines, &normalize_section_heading(section))?
            .context("the memory file has no section of this name")?
    };
    let old: Vec<&str> = before.lines().collect();
    let within_end = &lines[..within.end];
    let mut found = within.filter(|at| stand_at(&old, within_end, *at));
    let at = found
        .next()
        .context("the text it takes away is not in that section as whole lines")?;
    if found.next().is_some() {
        bail!("the text it takes away stands in that section more than once");
    }
    let mut end = at + old.len();
    let mut new: Vec<String> = after.lines().map(str::to_string).collect();
    if let Some(first) = new.first_mut() {
        let indented = |text: &str| text.starts_with([' ', '\t']);
        if !indented(first) && !indented(before) {
            let indent = &lines[at][..lines[at].len() - lines[at].trim_start().len()];
            first.insert_str(0, indent);
        }
    } else {
        // Not two empty lines where the entry was, and none at the top.
        let empty = |i: usize| lines.get(i).is_some_and(|line| line.trim().is_empty());
        if empty(end) && (at == 0 || empty(at - 1)) {
            end += 1;
        }
    }
    let mut out = String::with_capacity(content.len() + after.len());
    let kept = lines[..at].iter().copied();
    let rest = lines[end..].iter().copied();
    for line in kept.chain(new.iter().map(String::as_str)).chain(rest) {
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

pub fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn expand_target_memory_path(raw: &str, state_dir: Option<&Path>) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("$HEY_COMPUTER_STATE_DIR/")
        && let Some(sd) = state_dir
    {
        return sd.join(rest);
    }
    if let Some(rest) = trimmed.strip_prefix("$XDG_STATE_HOME/hey-computer/")
        && let Some(sd) = state_dir
    {
        return sd.join(rest);
    }
    if let Some(rest) = trimmed.strip_prefix("$XDG_STATE_HOME/")
        && let Some(xdg) = dirs::state_dir()
    {
        return xdg.join(rest);
    }
    PathBuf::from(trimmed)
}

/// Verify `target_path` is an absolute path outside `config.instructions.vault`
/// (checking both lexical normalization and symlink canonicalization), is not a
/// symlink or read-only secret/store mount, and strictly resolves to one of the
/// explicitly allowlisted memory paths:
/// - `config.instructions.memory_file` (when non-empty)
/// - any entry in `config.instructions.memory_files`
/// - `<state_dir>/memory.md` (when `state_dir` is `Some`)
/// - `<state_dir>/projects/<slug>/memory.md` (with a valid project slug, when `state_dir` is `Some`)
pub fn validate_memory_target_path(
    target_path: &Path,
    config: &Config,
    state_dir: Option<&Path>,
) -> Result<PathBuf> {
    if target_path.as_os_str().is_empty() || !target_path.is_absolute() {
        bail!(
            "target memory file `{}` must be an absolute path",
            target_path.display()
        );
    }
    let lexical = normalize_lexical(target_path);
    let resolved_target = canonicalize_with_missing_tail(&lexical);
    for ro_prefix in ["/nix/store", "/run/agenix", "/run/secrets"] {
        if lexical.starts_with(ro_prefix) || resolved_target.starts_with(ro_prefix) {
            bail!(
                "target memory file `{}` is inside read-only path `{ro_prefix}`",
                target_path.display()
            );
        }
    }

    // Refuse writing through a symlink at `target_path` itself (or its lexically
    // normalized form) so atomic rename never clobbers a symlink or escapes via
    // a symlink target.
    for candidate in [target_path, lexical.as_path()] {
        if let Ok(meta) = std::fs::symlink_metadata(candidate)
            && meta.file_type().is_symlink()
        {
            bail!(
                "refusing to overwrite symlinked memory file `{}`",
                target_path.display()
            );
        }
    }

    let vault = &config.instructions.vault;
    if !vault.as_os_str().is_empty() {
        let norm_vault = normalize_lexical(vault);
        if lexical.starts_with(&norm_vault) {
            bail!(
                "target memory file `{}` must not be inside instructions.vault (`{}`)",
                target_path.display(),
                vault.display()
            );
        }

        let canon_vault = std::fs::canonicalize(vault).unwrap_or_else(|_| norm_vault.clone());
        if resolved_target.starts_with(&canon_vault) {
            bail!(
                "target memory file `{}` resolves inside instructions.vault (`{}`)",
                target_path.display(),
                vault.display()
            );
        }
    }

    // Strict allowlist: target must resolve to an explicitly configured memory
    // path, `<state_dir>/memory.md`, or `<state_dir>/projects/<slug>/memory.md`.
    let mut allowed_exact: Vec<PathBuf> = Vec::new();
    if !config.instructions.memory_file.as_os_str().is_empty()
        && config.instructions.memory_file.is_absolute()
    {
        allowed_exact.push(canonicalize_with_missing_tail(&normalize_lexical(
            &config.instructions.memory_file,
        )));
    }
    for extra in &config.instructions.memory_files {
        if !extra.as_os_str().is_empty() && extra.is_absolute() {
            allowed_exact.push(canonicalize_with_missing_tail(&normalize_lexical(extra)));
        }
    }
    if let Some(sd) = state_dir.filter(|p| !p.as_os_str().is_empty()) {
        allowed_exact.push(canonicalize_with_missing_tail(&normalize_lexical(
            &sd.join("memory.md"),
        )));
    }

    if allowed_exact.iter().any(|a| a == &resolved_target) {
        return Ok(resolved_target);
    }

    if detect_project_memory_slug(state_dir, &lexical)?.is_some() {
        return Ok(resolved_target);
    }

    bail!(
        "target memory file `{}` is not an allowlisted memory path",
        target_path.display()
    );
}

fn canonicalize_with_missing_tail(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut cur = path;
    let mut tail = Vec::new();
    while let Some(parent) = cur.parent() {
        if let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
        }
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            let mut out = canon_parent;
            for part in tail.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        cur = parent;
    }
    normalize_lexical(path)
}

fn compute_combined_memory_chars(
    config: &Config,
    target_path: &Path,
    new_target_content: &str,
) -> usize {
    let norm_target = canonicalize_with_missing_tail(target_path);
    let mut paths: Vec<PathBuf> = Vec::new();
    if !config.instructions.memory_file.as_os_str().is_empty() {
        paths.push(config.instructions.memory_file.clone());
    }
    for extra in &config.instructions.memory_files {
        if !extra.as_os_str().is_empty() && !paths.contains(extra) {
            paths.push(extra.clone());
        }
    }
    let target_listed = paths
        .iter()
        .any(|p| canonicalize_with_missing_tail(p) == norm_target);
    if !target_listed {
        paths.push(target_path.to_path_buf());
    }

    let mut chunks: Vec<String> = Vec::new();
    for p in &paths {
        if canonicalize_with_missing_tail(p) == norm_target {
            let trimmed = new_target_content.trim();
            if !trimmed.is_empty() {
                chunks.push(trimmed.to_string());
            }
        } else if let Ok(raw) = std::fs::read_to_string(p) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                chunks.push(trimmed.to_string());
            }
        }
    }
    chunks.join("\n\n").chars().count()
}

/// Detect whether `target_file` targets a per-project scoped memory file
/// `<state_dir>/projects/<slug>/memory.md`, validating `<slug>` with
/// [`crate::projects::validate_slug`] and refusing symlinked project dirs.
fn detect_project_memory_slug(
    state_dir: Option<&Path>,
    target_file: &Path,
) -> Result<Option<String>> {
    let Some(sd) = state_dir.filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(None);
    };
    let projects_root_lex = normalize_lexical(&sd.join("projects"));
    let projects_root_canon = canonicalize_with_missing_tail(&projects_root_lex);
    let target_canon = canonicalize_with_missing_tail(&normalize_lexical(target_file));

    let Ok(rel) = target_canon.strip_prefix(&projects_root_canon) else {
        return Ok(None);
    };

    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();

    if parts.len() == 2 && parts[1] == "memory.md" {
        crate::projects::validate_slug(&parts[0])?;
        let slug_dir = projects_root_canon.join(&parts[0]);
        if let Ok(meta) = std::fs::symlink_metadata(&slug_dir)
            && meta.file_type().is_symlink()
        {
            bail!(
                "refusing to write through symlinked project directory `{}`",
                slug_dir.display()
            );
        }
        return Ok(Some(parts[0].clone()));
    }

    bail!(
        "target memory file `{}` inside projects state directory must be `<state_dir>/projects/<slug>/memory.md`",
        target_file.display()
    );
}

/// The skill of an approval that can be saved.
struct NewSkill {
    root: PathBuf,
    name: String,
    markdown: String,
    /// An earlier try has saved this very skill.
    saved: bool,
}

impl NewSkill {
    fn path(&self) -> PathBuf {
        self.root.join(&self.name).join("SKILL.md")
    }
}

/// The skill draft of an approval, if it has one. The card calls it new, so
/// one that would take the place of another skill is refused.
fn new_skill(
    skills_dir: Option<&Path>,
    payload: &Value,
    fallback_widget_data: Option<&Value>,
) -> Result<Option<NewSkill>> {
    let Some(draft) = resolve_skill_draft(payload, fallback_widget_data)
        .filter(|draft| !draft.preview_markdown.trim().is_empty())
    else {
        return Ok(None);
    };
    let raw_name = if !draft.name.trim().is_empty() {
        draft.name.as_str()
    } else {
        draft.path.as_str()
    };
    let Some(root) = skills_dir.filter(|p| !p.as_os_str().is_empty()) else {
        bail!("no user skills directory configured for saving distilled SKILL.md");
    };
    let mut skill = NewSkill {
        root: root.to_path_buf(),
        name: sanitize_skill_slug(raw_name, false),
        markdown: ensure_trailing_newline(draft.preview_markdown.trim_end()),
        saved: false,
    };
    match std::fs::read(skill.path()) {
        Ok(there) if there == skill.markdown.as_bytes() => skill.saved = true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) | Err(_) => bail!(
            "there is a skill `{}` already, so nothing was approved: take the tick off the skill, or ask Computer to propose it under another name",
            skill.name
        ),
    }
    Ok(Some(skill))
}

fn read_global_memory(target: &Path) -> Result<String> {
    match std::fs::read_to_string(target) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", target.display())),
    }
}

fn write_global_memory(target: &Path, state_dir: Option<&Path>, content: &str) -> Result<()> {
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        if state_dir.is_some_and(|sd| parent.starts_with(sd)) {
            ensure_private_dir_0700(parent)?;
        } else {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
    }
    atomic_write_private_0600(target, content.as_bytes())
}

pub fn approve_distill_changes(
    config: &Config,
    state_dir: Option<&Path>,
    skills_dir: Option<&Path>,
    payload: &Value,
    fallback_widget_data: Option<&Value>,
) -> Result<DistillApproveOutcome> {
    let raw_target = payload
        .get("targetFile")
        .or_else(|| payload.get("target_file"))
        .and_then(Value::as_str)
        .or_else(|| {
            fallback_widget_data
                .and_then(|d| d.get("targetFile").or_else(|| d.get("target_file")))
                .and_then(Value::as_str)
        })
        .unwrap_or("");
    if raw_target.trim().is_empty() {
        bail!("distill_diff is missing targetFile");
    }

    let expanded_target = expand_target_memory_path(raw_target, state_dir);
    let target_file = validate_memory_target_path(&expanded_target, config, state_dir)?;
    let project_slug = detect_project_memory_slug(state_dir, &target_file)?;

    let accepted_hunks = resolve_accepted_hunks(payload, fallback_widget_data)?;
    let include_skill = payload
        .get("includeSkill")
        .or_else(|| payload.get("include_skill"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let skill = if include_skill {
        new_skill(skills_dir, payload, fallback_widget_data)?
    } else {
        None
    };

    // Everything is checked before anything is written: an approval is carried
    // out whole or not at all.
    let project = project_slug.as_deref().zip(state_dir);
    let updated_memory = match project {
        _ if accepted_hunks.is_empty() => None,
        Some((slug, sd)) => {
            let snapshot = crate::projects::inspect_project_memory(config, sd, slug)?;
            let updated = apply_distill_hunks(&snapshot.target_content, &accepted_hunks)?;
            crate::projects::check_project_memory(config, sd, slug, &updated)?;
            Some(updated)
        }
        None => Some(apply_distill_hunks(
            &read_global_memory(&target_file)?,
            &accepted_hunks,
        )?),
    };
    let (mut target_file, mut combined_chars, mut max_chars) = match project {
        Some((slug, sd)) => {
            let snapshot = crate::projects::inspect_project_memory(config, sd, slug)?;
            (
                snapshot.target_file,
                snapshot.combined_used_chars,
                snapshot.max_chars,
            )
        }
        None => {
            let max_chars = config.instructions.memory_max_chars;
            let combined_chars = match &updated_memory {
                Some(updated) => compute_combined_memory_chars(config, &target_file, updated),
                None => compute_combined_memory_chars(
                    config,
                    &target_file,
                    &read_global_memory(&target_file)?,
                ),
            };
            if updated_memory.is_some() && combined_chars > max_chars {
                bail!(
                    "approved memory changes ({combined_chars} chars) exceed instructions.memory_max_chars ({max_chars}); skip or prune hunks first"
                );
            }
            (target_file, combined_chars, max_chars)
        }
    };

    // The skill goes first: a second try finds it as it is and goes on, while
    // changes to memory that were made could not be made again.
    if let Some(skill) = skill.as_ref().filter(|skill| !skill.saved) {
        save_skill_files(Some(&skill.root), &skill.name, &skill.markdown, "", false)?;
    }
    if let Some(updated) = &updated_memory {
        let written = match project {
            Some((slug, sd)) => {
                crate::projects::write_project_memory(config, sd, slug, updated, true).map(|out| {
                    target_file = out.target_file;
                    combined_chars = out.combined_used_chars;
                    max_chars = out.max_chars;
                })
            }
            None => write_global_memory(&target_file, state_dir, updated),
        };
        if let Err(e) = written {
            if let Some(skill) = skill.filter(|skill| !skill.saved) {
                // The folder goes only if nothing else is in it.
                let path = skill.path();
                let _ = std::fs::remove_file(&path);
                let _ = path.parent().map(std::fs::remove_dir);
            }
            return Err(e);
        }
    }
    let skill_saved_path = skill.map(|skill| skill.path());

    let mut summary_parts = Vec::new();
    if !accepted_hunks.is_empty() {
        summary_parts.push(format!(
            "Applied {} hunk(s) to {} ({combined_chars}/{max_chars} chars)",
            accepted_hunks.len(),
            target_file.display()
        ));
    }
    if let Some(ref sp) = skill_saved_path {
        summary_parts.push(format!("saved {}", sp.display()));
    }
    if summary_parts.is_empty() {
        summary_parts.push("No distillation changes selected".to_string());
    }

    Ok(DistillApproveOutcome {
        target_file,
        applied_hunks: accepted_hunks.len(),
        combined_chars,
        max_chars,
        skill_saved_path,
        project_slug,
        message: summary_parts.join("; "),
    })
}

/// [`approve_distill_changes`] when the memory is on the central server: the
/// server reads and writes the file, and `rpc` sends it a request. The server
/// only writes its own memory files, so a target that is none of them is refused
/// here with a reason.
pub fn approve_distill_changes_remote(
    rpc: impl Fn(&Request) -> Result<Reply>,
    payload: &Value,
    fallback_widget_data: Option<&Value>,
) -> Result<DistillApproveOutcome> {
    let field = |camel: &str, snake: &str| {
        [Some(payload), fallback_widget_data]
            .into_iter()
            .flatten()
            .find_map(|v| v.get(camel).or_else(|| v.get(snake)))
    };
    let raw_target = field("targetFile", "target_file")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .context("distill_diff is missing targetFile")?;
    let accepted_hunks = resolve_accepted_hunks(payload, fallback_widget_data)?;

    let inspect_global = || match rpc(&Request::MemoryInspect)? {
        Reply::MemorySnapshot { snapshot } => Ok(snapshot),
        Reply::Error { message } => bail!("{message}"),
        other => bail!("unexpected memory reply: {other:?}"),
    };
    let inspect_project = |slug: &str| {
        let request = Request::ProjectGet {
            slug: slug.to_string(),
        };
        match rpc(&request)? {
            Reply::ProjectDetail { detail: Some(d) } => Ok(d.memory),
            Reply::ProjectDetail { detail: None } => bail!("project `{slug}` not found"),
            Reply::Error { message } => bail!("{message}"),
            other => bail!("unexpected project reply: {other:?}"),
        }
    };

    let project_slug = project_slug_of_memory_path(raw_target);
    let snapshot = match project_slug.as_deref() {
        Some(slug) => inspect_project(slug)?,
        None => inspect_global()?,
    };
    if !is_server_path(raw_target, &snapshot.target_file) {
        bail!("`{raw_target}` is not a memory file that the server can change");
    }

    let (mut combined_chars, mut max_chars) = (snapshot.combined_used_chars, snapshot.max_chars);
    if !accepted_hunks.is_empty() {
        let content = apply_distill_hunks(&snapshot.target_content, &accepted_hunks)?;
        let request = match project_slug.clone() {
            Some(slug) => Request::ProjectMemoryWrite { slug, content },
            None => Request::MemoryWrite { content },
        };
        match rpc(&request)? {
            Reply::MemoryWritten {
                total_chars,
                max_chars: max,
                ..
            } => (combined_chars, max_chars) = (total_chars, max),
            Reply::Error { message } => bail!("{message}"),
            other => bail!("unexpected memory write reply: {other:?}"),
        }
    }

    let mut message = if accepted_hunks.is_empty() {
        "No distillation changes selected".to_string()
    } else {
        format!(
            "Applied {} hunk(s) to {} on the server ({combined_chars}/{max_chars} chars)",
            accepted_hunks.len(),
            snapshot.target_file.display()
        )
    };
    let include_skill = payload
        .get("includeSkill")
        .or_else(|| payload.get("include_skill"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if include_skill && resolve_skill_draft(payload, fallback_widget_data).is_some() {
        message.push_str("; the skill draft was not saved, the server takes none from here");
    }
    Ok(DistillApproveOutcome {
        target_file: snapshot.target_file,
        applied_hunks: accepted_hunks.len(),
        combined_chars,
        max_chars,
        skill_saved_path: None,
        project_slug,
        message,
    })
}

/// The project of a `…/projects/<slug>/memory.md`, going by the text alone: the
/// file is on another machine.
pub(crate) fn project_slug_of_memory_path(raw: &str) -> Option<String> {
    let dir = raw.strip_suffix("/memory.md")?;
    let (parent, slug) = dir.rsplit_once('/')?;
    (parent.ends_with("/projects") && crate::projects::validate_slug(slug).is_ok())
        .then(|| slug.to_string())
}

/// Whether `raw`, as the agent on the server wrote it, is the server's `target`.
fn is_server_path(raw: &str, target: &Path) -> bool {
    ["$HEY_COMPUTER_STATE_DIR/", "$XDG_STATE_HOME/hey-computer/"]
        .iter()
        .find_map(|prefix| raw.strip_prefix(prefix))
        .map_or_else(|| Path::new(raw) == target, |rest| target.ends_with(rest))
}

fn resolve_accepted_hunks(
    payload: &Value,
    fallback_widget_data: Option<&Value>,
) -> Result<Vec<DistillHunk>> {
    // 1. Direct hunk objects in `payload.hunks`.
    if let Some(arr) = payload.get("hunks").and_then(Value::as_array) {
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            if item.is_object() {
                out.push(serde_json::from_value::<DistillHunk>(item.clone())?);
            }
        }
        if !out.is_empty() || payload.get("acceptedHunks").is_none() {
            return Ok(out);
        }
    }

    let Some(accepted_val) = payload
        .get("acceptedHunks")
        .or_else(|| payload.get("accepted_hunks"))
        .and_then(Value::as_array)
    else {
        return Ok(Vec::new());
    };

    if accepted_val.is_empty() {
        return Ok(Vec::new());
    }

    // 2. `acceptedHunks` passed directly as objects.
    if accepted_val.first().is_some_and(Value::is_object) {
        let mut out = Vec::with_capacity(accepted_val.len());
        for item in accepted_val {
            out.push(serde_json::from_value::<DistillHunk>(item.clone())?);
        }
        return Ok(out);
    }

    // 3. `acceptedHunks` passed as string IDs, resolved against `memoryHunks`.
    let accepted_ids: Vec<&str> = accepted_val.iter().filter_map(Value::as_str).collect();
    let pool = payload
        .get("memoryHunks")
        .or_else(|| payload.get("memory_hunks"))
        .and_then(Value::as_array)
        .or_else(|| {
            fallback_widget_data.and_then(|d| {
                d.get("memoryHunks")
                    .or_else(|| d.get("memory_hunks"))
                    .and_then(Value::as_array)
            })
        });

    let Some(pool) = pool else {
        bail!("distill_diff payload is missing memoryHunks definitions");
    };

    let mut out = Vec::new();
    for (idx, item) in pool.iter().enumerate() {
        let mut hunk: DistillHunk = serde_json::from_value(item.clone())?;
        if hunk.id.is_empty() {
            hunk.id = format!("hunk-{idx}");
        }
        if accepted_ids.iter().any(|&id| id == hunk.id) {
            out.push(hunk);
        }
    }
    Ok(out)
}

/// Convert a strict lowercase ASCII `snake_case` identifier (only `a-z`, `0-9`,
/// `_`; no leading/trailing `_` or `__`) to its `camelCase` twin, returning
/// `None` if not a valid `snake_case` identifier or unchanged.
fn snake_to_camel_key(key: &str) -> Option<String> {
    if !key.contains('_')
        || key.starts_with('_')
        || key.ends_with('_')
        || key.contains("__")
        || !key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return None;
    }
    let mut out = String::with_capacity(key.len());
    let mut upper_next = false;
    for ch in key.chars() {
        if ch == '_' {
            upper_next = true;
        } else if upper_next {
            out.push(ch.to_ascii_uppercase());
            upper_next = false;
        } else {
            out.push(ch);
        }
    }
    (out != key).then_some(out)
}

/// Deduplicate top-level `snake_case` / `camelCase` twin keys on a JSON object
/// before Serde deserialization into `#[serde(rename_all = "camelCase")]`
/// structs with `#[serde(alias = "...")]` fields.
///
/// Resolution rules when both `camel` and `snake` exist:
/// - Both `Null` -> remove **both** so `#[serde(default)]` works for non-`Option`
///   fields (`bool`, `String`) as well as `Option<T>`.
/// - `camel` is `Null` and `snake` is non-`Null` -> promote `snake` into `camel`.
/// - `camel` is `""` (empty string) and `snake` is non-`Null` and not `""` ->
///   promote `snake` into `camel` (handles both non-empty strings and typed
///   values like numbers).
/// - Otherwise (including explicit `Bool(false)`) -> drop `snake`, keep `camel`.
/// - If `camel` was already removed by an earlier multi-key collision, leave
///   `snake` untouched instead of deleting it.
pub fn dedupe_camel_snake_keys(val: &mut Value) {
    let Some(map) = val.as_object_mut() else {
        return;
    };
    let collisions: Vec<(String, String)> = map
        .keys()
        .filter_map(|snake| {
            let camel = snake_to_camel_key(snake)?;
            map.contains_key(&camel).then(|| (camel, snake.clone()))
        })
        .collect();

    for (camel, snake) in collisions {
        match (map.get(&camel), map.get(&snake)) {
            (Some(Value::Null), Some(Value::Null)) => {
                map.remove(&camel);
                map.remove(&snake);
            }
            (Some(Value::Null), Some(_)) => {
                if let Some(v) = map.remove(&snake) {
                    map.insert(camel, v);
                }
            }
            (Some(Value::String(c)), Some(s))
                if c.is_empty()
                    && !s.is_null()
                    && !matches!(s, Value::String(sv) if sv.is_empty()) =>
            {
                if let Some(v) = map.remove(&snake) {
                    map.insert(camel, v);
                }
            }
            (Some(_), Some(_)) => {
                map.remove(&snake);
            }
            _ => {}
        }
    }
}

fn resolve_skill_draft(
    payload: &Value,
    fallback_widget_data: Option<&Value>,
) -> Option<SkillDraftInput> {
    let raw = payload
        .get("skillDraft")
        .filter(|v| !v.is_null())
        .or_else(|| payload.get("skill_draft").filter(|v| !v.is_null()))
        .or_else(|| {
            fallback_widget_data.and_then(|d| {
                d.get("skillDraft")
                    .filter(|v| !v.is_null())
                    .or_else(|| d.get("skill_draft").filter(|v| !v.is_null()))
            })
        })?;
    let mut normalized = raw.clone();
    dedupe_camel_snake_keys(&mut normalized);
    serde_json::from_value::<SkillDraftInput>(normalized).ok()
}

/* --------------------------------------------------------------------------
Philips Hue (`openhue` CLI) Execution + Safe Fallback Prompt
-------------------------------------------------------------------------- */

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HueCommandPlan {
    pub commands: Vec<Vec<String>>,
    pub summary: String,
    pub fallback_prompt: String,
}

fn clean_cli_arg<'a>(val: Option<&'a str>, label: &str) -> Result<&'a str> {
    let s = val.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("");
    if s.is_empty() {
        bail!("missing {label}");
    }
    if s.starts_with('-') {
        bail!("invalid {label} `{s}`");
    }
    Ok(s)
}

pub fn plan_openhue_commands(action: &str, payload: Option<&Value>) -> Result<HueCommandPlan> {
    let empty = Value::Null;
    let p = payload.unwrap_or(&empty);
    let room_opt = p
        .get("room")
        .or_else(|| p.get("roomName"))
        .or_else(|| p.get("roomId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match action {
        "toggle_room" => {
            let room = clean_cli_arg(room_opt, "room")?;
            let on = p.get("on").and_then(Value::as_bool).unwrap_or(true);
            let brightness = p.get("brightness").and_then(Value::as_u64);
            let cmd = if on {
                if let Some(b) = brightness.filter(|&b| b > 0) {
                    let clamped = b.clamp(1, 100);
                    vec![
                        "openhue".to_string(),
                        "set".to_string(),
                        "room".to_string(),
                        room.to_string(),
                        "--on".to_string(),
                        "--brightness".to_string(),
                        clamped.to_string(),
                    ]
                } else {
                    vec![
                        "openhue".to_string(),
                        "set".to_string(),
                        "room".to_string(),
                        room.to_string(),
                        "--on".to_string(),
                    ]
                }
            } else {
                vec![
                    "openhue".to_string(),
                    "set".to_string(),
                    "room".to_string(),
                    room.to_string(),
                    "--off".to_string(),
                ]
            };
            let state_word = if on { "on" } else { "off" };
            Ok(HueCommandPlan {
                commands: vec![cmd],
                summary: format!("Hue · {room} {state_word}"),
                fallback_prompt: format!("Turn the \"{room}\" Hue lights {state_word}."),
            })
        }
        "set_brightness" => {
            let room = clean_cli_arg(room_opt, "room")?;
            let brightness = p
                .get("brightness")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(100);
            let on = p
                .get("on")
                .and_then(Value::as_bool)
                .unwrap_or(brightness > 0);
            let cmd = if !on || brightness == 0 {
                vec![
                    "openhue".to_string(),
                    "set".to_string(),
                    "room".to_string(),
                    room.to_string(),
                    "--off".to_string(),
                ]
            } else {
                vec![
                    "openhue".to_string(),
                    "set".to_string(),
                    "room".to_string(),
                    room.to_string(),
                    "--on".to_string(),
                    "--brightness".to_string(),
                    brightness.clamp(1, 100).to_string(),
                ]
            };
            let summary = if !on || brightness == 0 {
                format!("Hue · {room} off")
            } else {
                format!("Hue · {room} {brightness}%")
            };
            let fallback_prompt = if !on || brightness == 0 {
                format!("Turn off the \"{room}\" Hue room lights.")
            } else {
                format!("Set \"{room}\" Hue room brightness to {brightness}%.")
            };
            Ok(HueCommandPlan {
                commands: vec![cmd],
                summary,
                fallback_prompt,
            })
        }
        "set_temp" => {
            let room = clean_cli_arg(room_opt, "room")?;
            let mirek = p
                .get("tempMirek")
                .or_else(|| p.get("temp_mirek"))
                .and_then(Value::as_u64)
                .unwrap_or(320)
                .clamp(153, 500);
            let cmd = vec![
                "openhue".to_string(),
                "set".to_string(),
                "room".to_string(),
                room.to_string(),
                "--on".to_string(),
                "-t".to_string(),
                mirek.to_string(),
            ];
            Ok(HueCommandPlan {
                commands: vec![cmd],
                summary: format!("Hue · {room} {mirek} mirek"),
                fallback_prompt: format!(
                    "Set \"{room}\" Hue room color temperature to {mirek} mirek."
                ),
            })
        }
        "activate_scene" => {
            let scene = clean_cli_arg(p.get("scene").and_then(Value::as_str), "scene")?;
            if scene.eq_ignore_ascii_case("all off") {
                let rooms: Vec<&str> = p
                    .get("rooms")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|r| !r.is_empty() && !r.starts_with('-'))
                            .collect()
                    })
                    .unwrap_or_default();
                if !rooms.is_empty() {
                    let cmds = rooms
                        .iter()
                        .map(|r| {
                            vec![
                                "openhue".to_string(),
                                "set".to_string(),
                                "room".to_string(),
                                (*r).to_string(),
                                "--off".to_string(),
                            ]
                        })
                        .collect();
                    return Ok(HueCommandPlan {
                        commands: cmds,
                        summary: "Hue · All rooms off".to_string(),
                        fallback_prompt: "Turn off all Hue room lights.".to_string(),
                    });
                }
            }

            let cmd = if let Some(room) = room_opt.filter(|r| !r.starts_with('-')) {
                vec![
                    "openhue".to_string(),
                    "set".to_string(),
                    "scene".to_string(),
                    "--room".to_string(),
                    room.to_string(),
                    scene.to_string(),
                ]
            } else {
                vec![
                    "openhue".to_string(),
                    "set".to_string(),
                    "scene".to_string(),
                    scene.to_string(),
                ]
            };
            Ok(HueCommandPlan {
                commands: vec![cmd],
                summary: format!("Hue scene · {scene}"),
                fallback_prompt: format!("Activate the \"{scene}\" Philips Hue lighting scene."),
            })
        }
        other => bail!("unsupported hue_rooms action `{other}`"),
    }
}

pub fn run_openhue_plan(plan: &HueCommandPlan, timeout: Duration) -> Result<()> {
    for argv in &plan.commands {
        let Some((prog, args)) = argv.split_first() else {
            continue;
        };
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let _ = run_command_with_timeout(prog, &arg_refs, timeout, 0)?;
    }
    Ok(())
}

/// Play an Album of the Day on Spotify via `random-album-of-the-day`.
pub fn run_album_play(spotify_id: Option<&str>, timeout: Duration) -> Result<String> {
    let trimmed_id = spotify_id.map(str::trim).filter(|s| !s.is_empty());
    let stdout = match trimmed_id {
        Some(id) => {
            if !is_valid_spotify_id(id) {
                bail!("invalid Spotify album ID `{id}`");
            }
            run_command_with_timeout("random-album-of-the-day", &["--play-id", id], timeout, 4096)?
        }
        None => run_command_with_timeout(
            "random-album-of-the-day",
            &["--play-current"],
            timeout,
            4096,
        )?,
    };

    let trimmed = stdout.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(msg) = val
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return Ok(msg.to_string());
    }
    if let Some(first_line) = trimmed.lines().map(str::trim).find(|line| !line.is_empty()) {
        return Ok(first_line.to_string());
    }
    Ok("Playing Album of the Day on Spotify".to_string())
}

/// Spin another unseen Bandcamp Album of the Day via `random-album-of-the-day --spin --json`.
pub fn run_album_spin(timeout: Duration) -> Result<Value> {
    let stdout = run_command_with_timeout(
        "random-album-of-the-day",
        &["--spin", "--json"],
        timeout,
        32 * 1024,
    )?;
    parse_album_spin_json(&stdout)
}

fn is_valid_spotify_id(id: &str) -> bool {
    (15..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn parse_album_spin_json(raw: &str) -> Result<Value> {
    let parsed: Value = serde_json::from_str(raw.trim())
        .context("parsing JSON output from `random-album-of-the-day --spin --json`")?;
    let Some(obj) = parsed.as_object() else {
        bail!("expected JSON object from `random-album-of-the-day --spin --json`");
    };
    let has_artist = obj
        .get("artist")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    let has_album = obj
        .get("album")
        .or_else(|| obj.get("title"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if !has_artist || !has_album {
        bail!("`random-album-of-the-day --spin --json` omitted required `artist` or `album`");
    }
    Ok(parsed)
}

fn run_command_with_timeout(
    prog: &str,
    args: &[&str],
    timeout: Duration,
    stdout_cap: usize,
) -> Result<String> {
    let ended = run_command(prog, args, timeout, stdout_cap)?;
    if !ended.status.success() {
        let detail = ended.stderr.trim();
        if detail.is_empty() {
            bail!("`{prog}` exited with {}", ended.status);
        }
        bail!("`{prog}` failed: {detail}");
    }
    Ok(ended.stdout)
}

/// A program that ended by itself, well or not.
pub(crate) struct CommandEnd {
    pub status: std::process::ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

/// What a program writes, for as long as anybody can write it. Something that
/// the program left running in the background may hold the pipe for hours, so
/// nobody waits for the end of it. What is over `cap` is read and dropped: a
/// closed pipe would end whoever writes to it.
struct Output {
    read: Arc<Mutex<Vec<u8>>>,
    ended: mpsc::Receiver<()>,
    cap: usize,
}

impl Output {
    /// For what a program wrote just before it ended.
    const REST: Duration = Duration::from_millis(300);

    fn of(pipe: Option<impl Read + Send + 'static>, cap: usize) -> Self {
        let read = Arc::new(Mutex::new(Vec::new()));
        let (tx, ended) = mpsc::channel();
        if let Some(mut pipe) = pipe {
            let read = Arc::clone(&read);
            std::thread::spawn(move || {
                let _tx = tx;
                let mut chunk = [0; 4096];
                loop {
                    let n = match pipe.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    };
                    let mut read = read.lock().expect("output mutex poisoned");
                    // One more than fits, to know that something is missing.
                    let room = (cap + 1).saturating_sub(read.len());
                    read.extend_from_slice(&chunk[..n.min(room)]);
                }
            });
        }
        Self { read, ended, cap }
    }

    /// Once the program has ended.
    fn text(self) -> String {
        let _ = self.ended.recv_timeout(Self::REST);
        let read = std::mem::take(&mut *self.read.lock().expect("output mutex poisoned"));
        bounded_text(read, self.cap)
    }
}

/// Fails if the program does not start or has to be killed at `timeout`.
pub(crate) fn run_command(
    prog: &str,
    args: &[&str],
    timeout: Duration,
    stdout_cap: usize,
) -> Result<CommandEnd> {
    let mut child = Command::new(prog)
        .args(args)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(if stdout_cap > 0 {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("spawning `{prog}`"))?;

    let pid = child.id() as i32;
    let stdout = Output::of(child.stdout.take(), stdout_cap);
    let stderr = Output::of(child.stderr.take(), 4096);

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    if pid > 0 {
                        unsafe {
                            libc::kill(-pid, libc::SIGKILL);
                        }
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    bail!("`{prog}` timed out");
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => return Err(e).with_context(|| format!("waiting for `{prog}`")),
        }
    };
    Ok(CommandEnd {
        status,
        stdout: stdout.text(),
        stderr: stderr.text(),
    })
}

/* --------------------------------------------------------------------------
Persistent Clipboard Copy (`present.clipboard`, e.g. `wl-copy`)
-------------------------------------------------------------------------- */

/// Pipe `text` verbatim to `clipboard_cmd` (e.g. `wl-copy`) without inheriting
/// open pipes into a forked Wayland clipboard owner, so copied text survives
/// closing `hey-computer-viewer`.
pub fn copy_to_clipboard_persistent(
    clipboard_cmd: &[String],
    text: &str,
    timeout: Duration,
) -> Result<()> {
    let Some((program, args)) = clipboard_cmd.split_first() else {
        bail!("no clipboard program configured");
    };
    if program.trim().is_empty() {
        bail!("present.clipboard program is empty");
    }

    let mut child = Command::new(program)
        .args(args)
        .process_group(0)
        .stdin(Stdio::piped())
        // Never pipe stdout/stderr: Wayland clipboard owners like `wl-copy`
        // fork a background process that inherits open FDs and would block
        // readers or die from SIGPIPE when the viewer exits.
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("spawning `{program}`"))?;

    let pid = child.id() as i32;
    let stdin_pipe = child.stdin.take();
    let payload = text.as_bytes().to_vec();
    let writer_handle = std::thread::spawn(move || -> std::io::Result<()> {
        if let Some(mut stdin) = stdin_pipe {
            if let Err(err) = stdin.write_all(&payload)
                && err.kind() != std::io::ErrorKind::BrokenPipe
            {
                return Err(err);
            }
            let _ = stdin.flush();
        }
        Ok(())
    });

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    if pid > 0 {
                        unsafe {
                            libc::kill(-pid, libc::SIGKILL);
                        }
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = writer_handle.join();
                    bail!("`{program}` timed out after {timeout:?}");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => {
                let _ = writer_handle.join();
                return Err(err).with_context(|| format!("waiting for `{program}`"));
            }
        }
    };

    if let Ok(Err(err)) = writer_handle.join() {
        return Err(err).with_context(|| format!("writing to `{program}`"));
    }

    if !status.success() {
        bail!("`{program}` exited with {status}");
    }
    Ok(())
}

/* --------------------------------------------------------------------------
Obsidian Deep-Link Launcher (`obsidian://open?vault=...&file=...`)
-------------------------------------------------------------------------- */

fn percent_encode_query_value(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3 / 2);
    for byte in input.as_bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Validate `rel_path` stays inside `vault` and construct an `obsidian://open`
/// URI targeting that note.
pub fn build_obsidian_open_uri(vault: &Path, rel_path: &str) -> Result<String> {
    if vault.as_os_str().is_empty() {
        bail!("Vault path is not configured");
    }
    let vault_name = vault
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "cannot determine Obsidian vault name from {}",
                vault.display()
            )
        })?;

    let trimmed = rel_path.trim();
    if trimmed.is_empty() {
        bail!("Obsidian note relative path is empty");
    }
    if trimmed.chars().any(|c| c.is_control()) {
        bail!("Obsidian note path contains invalid control characters");
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute() {
        bail!("Obsidian note path must be vault-relative");
    }
    let mut clean_parts = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => clean_parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("Obsidian note path `{trimmed}` escapes vault root");
            }
        }
    }
    if clean_parts.is_empty() {
        bail!("Obsidian note relative path is empty");
    }
    let clean_rel = clean_parts.join("/");
    let norm_vault = std::fs::canonicalize(vault).unwrap_or_else(|_| normalize_lexical(vault));
    let candidate = normalize_lexical(&norm_vault.join(&clean_rel));
    if !candidate.starts_with(&norm_vault) {
        bail!("Obsidian note path `{trimmed}` escapes vault root");
    }
    if candidate.exists() {
        let canon = std::fs::canonicalize(&candidate)
            .with_context(|| format!("canonicalizing {}", candidate.display()))?;
        if !canon.starts_with(&norm_vault) {
            bail!("Obsidian note path `{trimmed}` resolves outside vault root");
        }
    }

    Ok(format!(
        "obsidian://open?vault={}&file={}",
        percent_encode_query_value(vault_name),
        percent_encode_query_value(&clean_rel)
    ))
}

/// Launch `obsidian://open?vault=<vault_name>&file=<relPath>` via detached
/// `/usr/bin/open` (macOS) or `xdg-open` (Linux).
pub fn open_obsidian_note(vault: Option<&Path>, rel_path: &str) -> Result<String> {
    let Some(vault_dir) = vault.filter(|p| !p.as_os_str().is_empty()) else {
        bail!("Vault path is not configured");
    };
    let uri = build_obsidian_open_uri(vault_dir, rel_path)?;
    #[cfg(target_os = "macos")]
    let opener = "/usr/bin/open";
    #[cfg(not(target_os = "macos"))]
    let opener = "xdg-open";
    Command::new(opener)
        .arg(&uri)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("spawning {opener} for {uri}"))?;
    Ok(uri)
}

/* --------------------------------------------------------------------------
Viewer Resume State (`<state_dir>/viewer_last.json`, mode `0600`)
-------------------------------------------------------------------------- */

/// Persisted last-opened viewer target and exact reading scroll offset so
/// `hey-computer view --resume` can reopen where the user left off.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerResumeState {
    #[serde(default)]
    pub view_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    #[serde(default)]
    pub scroll_y: f64,
}

impl ViewerResumeState {
    pub fn has_target(&self) -> bool {
        match self.view_mode.as_str() {
            "schedules_overview" | "projects_overview" => true,
            "schedule_inspector" => self
                .schedule_target
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            "project_detail" => self
                .project_slug
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            _ => {
                self.turn_id.is_some_and(|id| id > 0)
                    || self
                        .file
                        .as_ref()
                        .is_some_and(|p| !p.as_os_str().is_empty())
            }
        }
    }

    pub fn normalized(&self) -> Self {
        let view_mode = match self.view_mode.as_str() {
            "schedules_overview" | "schedule_inspector" | "projects_overview"
            | "project_detail" => self.view_mode.clone(),
            _ => "thread".to_string(),
        };
        let scroll_y = if self.scroll_y.is_finite() && self.scroll_y > 0.0 {
            self.scroll_y.round()
        } else {
            0.0
        };
        let turn_id = self.turn_id.filter(|&id| id > 0);
        let schedule_target = self
            .schedule_target
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let project_slug = self
            .project_slug
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let file = if view_mode == "thread" && turn_id.is_none() {
            self.file
                .as_ref()
                .filter(|p| !p.as_os_str().is_empty())
                .cloned()
        } else {
            None
        };
        Self {
            view_mode,
            turn_id,
            file,
            schedule_target,
            project_slug,
            scroll_y,
        }
    }
}

pub fn viewer_resume_state_path(state_dir: &Path) -> PathBuf {
    state_dir.join("viewer_last.json")
}

pub fn load_viewer_resume_state(state_dir: Option<&Path>) -> Option<ViewerResumeState> {
    let dir = state_dir?;
    let path = viewer_resume_state_path(dir);
    let raw = std::fs::read_to_string(&path).ok()?;
    let parsed: ViewerResumeState = serde_json::from_str(&raw).ok()?;
    let norm = parsed.normalized();
    norm.has_target().then_some(norm)
}

pub fn save_viewer_resume_state(
    state_dir: Option<&Path>,
    resume: &ViewerResumeState,
) -> Result<()> {
    let Some(dir) = state_dir.filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(());
    };
    let norm = resume.normalized();
    if !norm.has_target() {
        return Ok(());
    }
    ensure_private_dir_0700(dir)?;
    let path = viewer_resume_state_path(dir);
    let json = serde_json::to_string(&norm).context("serializing viewer resume state")?;
    atomic_write_private_0600(&path, json.as_bytes())
}

/* --------------------------------------------------------------------------
Atomic Filesystem Helpers
-------------------------------------------------------------------------- */

fn ensure_trailing_newline(s: &str) -> String {
    if s.is_empty() {
        String::new()
    } else if s.ends_with('\n') {
        s.to_string()
    } else {
        format!("{s}\n")
    }
}

fn ensure_private_dir_0700(dir: &Path) -> Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("creating {}", dir.display()))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .with_context(|| format!("restricting {}", dir.display()))?;
    Ok(())
}

fn atomic_write_private_0600(target: &Path, bytes: &[u8]) -> Result<()> {
    atomic_write_preserving_mode(target, bytes, Some(0o600))
}

pub(crate) fn atomic_write_preserving_mode(
    target: &Path,
    bytes: &[u8],
    forced_mode: Option<u32>,
) -> Result<()> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{file_name}.hc-{}-{seq}.tmp", std::process::id()));

    let existing_mode = forced_mode.or_else(|| {
        std::fs::metadata(target)
            .ok()
            .map(|m| m.permissions().mode() & 0o777)
    });
    let create_mode = existing_mode.unwrap_or(0o600);

    let write_res = (|| -> Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(create_mode)
            .open(&tmp)
            .with_context(|| format!("creating {}", tmp.display()))?;
        if let Some(m) = forced_mode.or(existing_mode) {
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(m))
                .with_context(|| format!("setting permissions on {}", tmp.display()))?;
        }
        f.write_all(bytes)
            .with_context(|| format!("writing {}", tmp.display()))?;
        // On the disk before it takes the place of the file.
        f.sync_all()
            .with_context(|| format!("syncing {}", tmp.display()))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err).with_context(|| format!("replacing {}", target.display()));
    }
    Ok(())
}

/* --------------------------------------------------------------------------
Answer Export to ~/Downloads (Collision-Safe Filenames & xdg-open Handoff)
-------------------------------------------------------------------------- */

const EXPORT_SLUG_MAX_LEN: usize = 60;
const EXPORT_COLLISION_LIMIT: usize = 9999;

#[derive(Debug, Clone)]
pub struct ExportFileOutcome {
    pub path: PathBuf,
    pub dir: PathBuf,
    pub filename: String,
    pub format: ExportFormat,
    pub content: Option<String>,
}

/// Resolve the user's Downloads directory (`dirs::download_dir()`, falling back
/// to `dirs::home_dir()/Downloads`), creating it if it does not yet exist.
pub fn resolve_downloads_dir() -> Result<PathBuf> {
    let dir = dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .ok_or_else(|| anyhow::anyhow!("cannot determine Downloads or home directory"))?;
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("creating downloads directory {}", dir.display()))?;
    Ok(dir)
}

/// Turn an arbitrary answer title into a readable, filesystem-safe lowercase
/// ASCII slug (`a-z`, `0-9`, `-`) bounded to [`EXPORT_SLUG_MAX_LEN`] chars.
pub fn sanitize_export_slug(title: &str) -> String {
    let mut slug = String::with_capacity(title.len().min(EXPORT_SLUG_MAX_LEN + 8));
    for ch in title.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        return "answer".to_string();
    }
    if trimmed.len() <= EXPORT_SLUG_MAX_LEN {
        return trimmed.to_string();
    }
    let clipped = &trimmed[..EXPORT_SLUG_MAX_LEN];
    // Prefer breaking cleanly on a hyphen boundary when it keeps a meaningful prefix.
    if let Some(last_dash) = clipped.rfind('-')
        && last_dash >= 20
    {
        return clipped[..last_dash].trim_matches('-').to_string();
    }
    clipped.trim_matches('-').to_string()
}

fn normalize_export_date(date_ymd: &str) -> String {
    let trimmed = date_ymd.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return trimmed.to_string();
    }
    store::local_today_ymd()
}

fn build_export_stem(date_ymd: &str, title: &str) -> String {
    let date = normalize_export_date(date_ymd);
    let slug = sanitize_export_slug(title);
    format!("{date}-{slug}")
}

/// Pick a collision-safe target path inside `dir` (`YYYY-MM-DD-<slug>.<ext>`,
/// appending `-2`, `-3`, … if earlier files already exist).
pub fn allocate_unique_export_path(
    dir: &Path,
    date_ymd: &str,
    title: &str,
    ext: &str,
) -> Result<PathBuf> {
    let clean_ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if clean_ext.is_empty() || !clean_ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        bail!("invalid export extension `{ext}`");
    }
    let stem = build_export_stem(date_ymd, title);
    for idx in 1..=EXPORT_COLLISION_LIMIT {
        let candidate_name = if idx == 1 {
            format!("{stem}.{clean_ext}")
        } else {
            format!("{stem}-{idx}.{clean_ext}")
        };
        let candidate = dir.join(candidate_name);
        if !candidate.exists() && std::fs::symlink_metadata(&candidate).is_err() {
            return Ok(candidate);
        }
    }
    bail!(
        "exhausted collision-safe filenames for `{stem}.{clean_ext}` in {}",
        dir.display()
    )
}

/// Atomically create and write a collision-safe file inside `dir` (`create_new`
/// retries `-2`, `-3`, … on `AlreadyExists` so existing files are never overwritten).
pub fn write_export_file_unique(
    dir: &Path,
    date_ymd: &str,
    title: &str,
    ext: &str,
    bytes: &[u8],
) -> Result<PathBuf> {
    let clean_ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if clean_ext.is_empty() || !clean_ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        bail!("invalid export extension `{ext}`");
    }
    std::fs::create_dir_all(dir)
        .with_context(|| format!("creating export directory {}", dir.display()))?;
    let stem = build_export_stem(date_ymd, title);

    for idx in 1..=EXPORT_COLLISION_LIMIT {
        let candidate_name = if idx == 1 {
            format!("{stem}.{clean_ext}")
        } else {
            format!("{stem}-{idx}.{clean_ext}")
        };
        let candidate = dir.join(candidate_name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&candidate)
        {
            Ok(mut file) => {
                if let Err(err) = file.write_all(bytes).and_then(|()| file.flush()) {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(err).with_context(|| format!("writing {}", candidate.display()));
                }
                return Ok(candidate);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(err).with_context(|| format!("creating {}", candidate.display()));
            }
        }
    }
    bail!(
        "exhausted collision-safe filenames for `{stem}.{clean_ext}` in {}",
        dir.display()
    )
}

/// `css`, and behind it the theme color of the wallpaper, if there is one.
pub fn with_theme_color(css: Option<&str>) -> Option<String> {
    match super::palette::load_wallpaper_palette() {
        Some(palette) => Some(format!(
            "{}\n:root {{ {} }}",
            css.unwrap_or_default(),
            super::palette_style(&palette)
        )),
        None => css.map(str::to_string),
    }
}

/// Export an [`ExportDocument`] in `.md`, `.txt`, or `.html` format to `dir`
/// with collision-safe naming (`YYYY-MM-DD-<slug>.<ext>`).
pub fn export_text_document_to_dir(
    dir: &Path,
    date_ymd: &str,
    doc: &ExportDocument,
    format: ExportFormat,
    extra_css: Option<&str>,
) -> Result<ExportFileOutcome> {
    if doc.is_empty() {
        bail!("Nothing to export yet");
    }
    let rendered = match format {
        ExportFormat::Markdown => render_export_markdown(doc),
        ExportFormat::Text => render_export_plain_text(doc),
        ExportFormat::Html => render_export_html(doc, with_theme_color(extra_css).as_deref()),
        ExportFormat::Pdf => bail!("PDF export must be rendered via WebKitGTK PrintOperation"),
    };
    let path = write_export_file_unique(
        dir,
        date_ymd,
        &doc.title,
        format.extension(),
        rendered.as_bytes(),
    )?;
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("export")
        .to_string();
    Ok(ExportFileOutcome {
        path,
        dir: dir.to_path_buf(),
        filename,
        format,
        content: Some(rendered),
    })
}

/// Launch a file or folder in the user's desktop environment via detached
/// `/usr/bin/open` (macOS) or `xdg-open` (Linux).
pub fn open_path_with_xdg(path: &Path) -> Result<()> {
    if !path.exists() {
        bail!("path no longer exists: {}", path.display());
    }
    #[cfg(target_os = "macos")]
    let opener = "/usr/bin/open";
    #[cfg(not(target_os = "macos"))]
    let opener = "xdg-open";
    Command::new(opener)
        .arg(path)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("spawning {opener} for {}", path.display()))?;
    Ok(())
}

/* --------------------------------------------------------------------------
Read on reMarkable (`remarkable-ctl send-url` / `present.remarkable_command`)
-------------------------------------------------------------------------- */

pub const DEFAULT_REMARKABLE_PROGRAM: &str = "remarkable-ctl";
pub const REMARKABLE_SEND_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_REMARKABLE_URL_BYTES: usize = 4096;
const MAX_REMARKABLE_TITLE_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemarkableSendOutcome {
    pub title: Option<String>,
    pub remote_path: Option<String>,
    pub remote_dir: Option<String>,
    pub message: String,
}

fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
}

/// Resolve `program` either as an explicit path (containing `/`) or against
/// `path_env` (Unix `PATH`), returning the first executable regular file (following symlinks).
pub fn find_executable_in_path(program: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let trimmed = program.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    if trimmed.contains('/') {
        let candidate = PathBuf::from(trimmed);
        return is_executable_file(&candidate).then_some(candidate);
    }
    let path_var = path_env?;
    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(trimmed);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Return whether a reMarkable article-sending command is configured and
/// executable, or `remarkable-ctl` is executable on `path_env`.
pub fn is_remarkable_available_with_path(present: &Present, path_env: Option<&OsStr>) -> bool {
    let program = present
        .remarkable_command
        .first()
        .map(String::as_str)
        .unwrap_or(DEFAULT_REMARKABLE_PROGRAM);
    find_executable_in_path(program, path_env).is_some()
}

/// Startup availability check using the process's current `PATH`.
pub fn is_remarkable_available(present: &Present) -> bool {
    is_remarkable_available_with_path(present, std::env::var_os("PATH").as_deref())
}

/// Validate that `raw` is a clean `http://` or `https://` URL with a non-empty
/// host/authority and no whitespace, control characters, or flag-injection prefix.
pub fn validate_remarkable_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Article URL is empty");
    }
    if trimmed.len() > MAX_REMARKABLE_URL_BYTES {
        bail!("Article URL exceeds maximum supported length");
    }
    if trimmed.starts_with('-') {
        bail!("Article URL must not start with `-`");
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("Article URL contains invalid whitespace or control characters");
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        bail!("Article URL must start with http:// or https://");
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        bail!("Only http:// and https:// URLs can be sent to reMarkable");
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty()
        || authority.starts_with('-')
        || !authority.chars().any(|c| c.is_ascii_alphanumeric())
    {
        bail!("Article URL is missing a valid host");
    }
    Ok(format!("{}://{rest}", scheme.to_ascii_lowercase()))
}

fn sanitize_optional_title(title: Option<&str>) -> Option<String> {
    let raw = title?.trim();
    if raw.is_empty() {
        return None;
    }
    let mut cleaned = String::with_capacity(raw.len().min(MAX_REMARKABLE_TITLE_CHARS));
    let mut prev_space = false;
    for ch in raw.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !prev_space && !cleaned.is_empty() {
                cleaned.push(' ');
                prev_space = true;
            }
        } else {
            cleaned.push(ch);
            prev_space = false;
        }
        if cleaned.chars().count() >= MAX_REMARKABLE_TITLE_CHARS {
            break;
        }
    }
    let final_title = cleaned.trim();
    (!final_title.is_empty()).then(|| final_title.to_string())
}

fn resolved_remarkable_dir(present: &Present) -> Result<String> {
    let dir = present.remarkable_dir.trim();
    let effective = if dir.is_empty() {
        DEFAULT_REMARKABLE_DIR
    } else {
        dir
    };
    if effective.chars().any(char::is_control) {
        bail!("present.remarkable_dir contains control characters");
    }
    Ok(effective.to_string())
}

/// Build direct argv `(program, args)` for sending an article URL to reMarkable.
/// Never invokes a shell; rejects non-HTTP(S) URLs and control characters.
pub fn build_remarkable_argv(
    present: &Present,
    url: &str,
    title: Option<&str>,
) -> Result<(String, Vec<String>)> {
    let clean_url = validate_remarkable_url(url)?;
    let remote_dir = resolved_remarkable_dir(present)?;
    let clean_title = sanitize_optional_title(title);

    if present.remarkable_command.is_empty() {
        return Ok((
            DEFAULT_REMARKABLE_PROGRAM.to_string(),
            vec![
                "send-url".to_string(),
                "--dir".to_string(),
                remote_dir,
                "--json".to_string(),
                "--".to_string(),
                clean_url,
            ],
        ));
    }

    let program = present.remarkable_command[0].trim();
    if program.is_empty() || program.chars().any(char::is_control) {
        bail!("present.remarkable_command must name a valid program");
    }

    let title_str = clean_title.as_deref().unwrap_or("");
    let mut url_substituted = false;
    let mut args = Vec::with_capacity(present.remarkable_command.len());
    for raw_arg in &present.remarkable_command[1..] {
        if raw_arg.contains("{url}") {
            url_substituted = true;
        }
        let expanded = raw_arg
            .replace("{url}", &clean_url)
            .replace("{dir}", &remote_dir)
            .replace("{title}", title_str);
        args.push(expanded);
    }
    if !url_substituted {
        args.push(clean_url);
    }
    Ok((program.to_string(), args))
}

fn compact_text(input: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    let mut count = 0usize;
    let mut truncated = false;
    for ch in input.trim().chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !prev_space && !out.is_empty() {
                if count + 1 >= max_chars {
                    truncated = true;
                    break;
                }
                out.push(' ');
                count += 1;
                prev_space = true;
            }
        } else {
            if count + 1 >= max_chars {
                truncated = true;
                break;
            }
            out.push(ch);
            count += 1;
            prev_space = false;
        }
    }
    let trimmed = out.trim_end();
    if truncated {
        format!("{trimmed}…")
    } else {
        trimmed.to_string()
    }
}

fn first_meaningful_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| {
            line.strip_prefix("remarkable-ctl:")
                .map(str::trim)
                .unwrap_or(line)
                .to_string()
        })
        .filter(|s| !s.is_empty())
}

/// Parse stdout/stderr and exit code from `remarkable-ctl send-url` (JSON or plain text)
/// or a custom `present.remarkable_command`.
pub fn parse_remarkable_output(
    exit_code: Option<i32>,
    stdout: &str,
    stderr: &str,
    fallback_title: Option<&str>,
    fallback_dir: &str,
) -> Result<RemarkableSendOutcome> {
    let parsed_json = serde_json::from_str::<Value>(stdout.trim())
        .ok()
        .and_then(|v| v.as_object().cloned());
    let clean_fallback_title = sanitize_optional_title(fallback_title);
    let clean_fallback_dir = fallback_dir.trim();

    if exit_code == Some(0) {
        if let Some(obj) = parsed_json {
            if obj.get("ok").and_then(Value::as_bool) == Some(false) {
                let err = obj
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("reMarkable upload failed");
                let hint = obj
                    .get("hint")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let combined = match hint {
                    Some(h) if !err.contains(h) => format!("{err} ({h})"),
                    _ => err.to_string(),
                };
                bail!("{}", compact_text(&combined, 240));
            }
            let title = obj
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .or(clean_fallback_title);
            let remote_path = obj
                .get("remote_path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let remote_dir = obj
                .get("remote_dir")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .or_else(|| {
                    (!clean_fallback_dir.is_empty()).then(|| clean_fallback_dir.to_string())
                });

            let message = match (&title, &remote_dir, &remote_path) {
                (Some(t), Some(d), _) => {
                    format!("Sent \"{}\" to {d}", compact_text(t, 80))
                }
                (Some(t), None, Some(p)) => {
                    format!("Sent \"{}\" -> {p}", compact_text(t, 80))
                }
                (None, _, Some(p)) => format!("Sent to {p}"),
                (Some(t), None, None) => format!("Sent \"{}\" to reMarkable", compact_text(t, 80)),
                (None, Some(d), None) => format!("Sent to {d}"),
                (None, None, None) => "Sent to reMarkable".to_string(),
            };
            return Ok(RemarkableSendOutcome {
                title,
                remote_path,
                remote_dir,
                message,
            });
        }

        let message = if let Some(first_line) = first_meaningful_line(stdout) {
            compact_text(&first_line, 200)
        } else if let Some(t) = clean_fallback_title.as_deref() {
            if !clean_fallback_dir.is_empty() {
                format!("Sent \"{}\" to {clean_fallback_dir}", compact_text(t, 80))
            } else {
                format!("Sent \"{}\" to reMarkable", compact_text(t, 80))
            }
        } else {
            "Sent to reMarkable".to_string()
        };
        return Ok(RemarkableSendOutcome {
            title: clean_fallback_title,
            remote_path: None,
            remote_dir: (!clean_fallback_dir.is_empty()).then(|| clean_fallback_dir.to_string()),
            message,
        });
    }

    if let Some(obj) = parsed_json
        && let Some(err) = obj
            .get("error")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let hint = obj
            .get("hint")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let combined = match hint {
            Some(h) if !err.contains(h) => format!("{err} — {h}"),
            _ => err.to_string(),
        };
        bail!("{}", compact_text(&combined, 240));
    }

    if let Some(line) = first_meaningful_line(stderr) {
        bail!("{}", compact_text(&line, 240));
    }
    if let Some(line) = first_meaningful_line(stdout) {
        bail!("{}", compact_text(&line, 240));
    }
    match exit_code {
        Some(code) => bail!("reMarkable command exited with status {code}"),
        None => bail!("reMarkable command was terminated by signal"),
    }
}

/// Run the configured (or auto-detected `remarkable-ctl`) command directly via
/// argv execution with a wall-clock timeout and bounded output pipes.
pub fn send_url_to_remarkable(
    present: &Present,
    url: &str,
    title: Option<&str>,
    timeout: Duration,
) -> Result<RemarkableSendOutcome> {
    let fallback_dir = resolved_remarkable_dir(present)?;
    let (program, args) = build_remarkable_argv(present, url, title)?;

    let mut child = Command::new(&program)
        .args(&args)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("spawning `{program}`"))?;

    let pid = child.id() as i32;
    let out_pipe = child.stdout.take();
    let err_pipe = child.stderr.take();
    let out_handle = std::thread::spawn(move || read_bounded_pipe(out_pipe, 64 * 1024));
    let err_handle = std::thread::spawn(move || read_bounded_pipe(err_pipe, 16 * 1024));

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    if pid > 0 {
                        // SAFETY: child was spawned in its own process group (`process_group(0)`),
                        // so `-pid` targets only the reMarkable command and its descendants.
                        unsafe {
                            libc::kill(-pid, libc::SIGKILL);
                        }
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    bail!("`{program}` timed out after {}s", timeout.as_secs().max(1));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(err) => {
                let _ = out_handle.join();
                let _ = err_handle.join();
                return Err(err).with_context(|| format!("waiting for `{program}`"));
            }
        }
    };

    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    parse_remarkable_output(status.code(), &stdout, &stderr, title, &fallback_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::ExportTurn;

    #[test]
    fn a_program_is_over_when_it_ends_and_not_what_it_started() {
        let run = |script: &str, limit| run_command("sh", &["-c", script], limit, 8);
        let started = Instant::now();
        let end = run(
            "echo out; echo err >&2; sleep 20 &",
            Duration::from_secs(15),
        )
        .unwrap();
        assert!(end.status.success());
        assert_eq!(
            (end.stdout.as_str(), end.stderr.as_str()),
            ("out\n", "err\n")
        );
        assert!(run("sleep 20 & sleep 20", Duration::from_millis(200)).is_err());
        assert!(started.elapsed() < Duration::from_secs(10));

        let long = run("printf 123456789; exit 3", Duration::from_secs(15)).unwrap();
        assert_eq!(long.status.code(), Some(3));
        assert!(long.stdout.starts_with("12345678\n"), "{}", long.stdout);
    }

    fn make_temp_dir(tag: &str) -> PathBuf {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("hc-export-test-{tag}-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn hunk(kind: &str, section: &str, before: &str, after: &str) -> DistillHunk {
        DistillHunk {
            id: String::new(),
            kind: kind.to_string(),
            section: section.to_string(),
            before: Some(before.to_string()),
            after: Some(after.to_string()),
        }
    }

    #[test]
    fn a_hunk_changes_whole_lines_of_its_section_and_nothing_else() {
        let memory = "# About me\n\n## Work\n- Never share: keys\n- Likes teapots\n\n\n## Home  \n\
                      - Likes tea\n- Never share: keys\n  - Not even one\n\n### Pets\n- A cat\n\n\
                      ```\n## Home\n```\n";
        let done = |h: DistillHunk| apply_distill_hunks(memory, &[h]).unwrap();
        assert_eq!(
            done(hunk(
                "update",
                "## Home",
                "- Never share: keys",
                "- Share: keys"
            )),
            memory.replacen(
                "- Likes tea\n- Never share: keys",
                "- Likes tea\n- Share: keys",
                1
            )
        );
        assert_eq!(
            done(hunk("remove", "home", "- Likes tea", "")),
            memory.replacen("- Likes tea\n", "", 1)
        );
        // The indentation is the file's if the hunk has none.
        assert_eq!(
            done(hunk("update", "## Home", "- Not even one", "- Not two")),
            memory.replacen("  - Not even one", "  - Not two", 1)
        );
        assert_eq!(
            done(hunk(
                "prune",
                "## Home",
                "- Never share: keys\n  - Not even one",
                ""
            )),
            memory.replacen(
                "- Likes tea\n- Never share: keys\n  - Not even one\n",
                "- Likes tea\n",
                1
            )
        );
        for (section, text) in [
            ("## Work", "- Likes tea"),
            ("## Work", "- Not even one"),
            ("## Home", "Likes tea"),
            ("## Garden", "- Likes tea"),
            // Without a section it is any line, and there are two.
            ("", "- Never share: keys"),
        ] {
            for kind in ["update", "remove", "prune"] {
                let one = hunk(kind, section, text, "- x");
                assert!(
                    apply_distill_hunks(memory, &[one]).is_err(),
                    "{section} {text}"
                );
            }
        }
        let twice = "## A\n- x\n- x\n\n## B\n- y\n\n## B\n- z\n";
        for (section, text) in [("## A", "- x"), ("## B", "- y")] {
            let one = hunk("remove", section, text, "");
            assert!(apply_distill_hunks(twice, &[one]).is_err(), "{section}");
        }
        // One that cannot be made keeps the others from being made.
        let both = [
            hunk("remove", "## Home", "- Likes tea", ""),
            hunk("remove", "## Home", "- Likes coffee", ""),
        ];
        let error = apply_distill_hunks(memory, &both).unwrap_err();
        assert!(!format!("{error:#}").contains("Likes"), "{error:#}");
    }

    #[test]
    fn a_hunk_that_would_not_do_what_it_shows_is_refused() {
        let memory = "## Home\n- Likes tea and cake\n- Likes tea\n";
        for (kind, before, after) in [
            ("add", "", "- Likes tea"),
            ("add", "- Likes tea", "- Likes milk"),
            ("add", "", ""),
            ("update", "", "- Likes tea"),
            ("update", "- Gone", "- Likes tea"),
            ("remove", "- Gone", ""),
            ("remove", "", "- Likes milk"),
            ("prune", "", ""),
            ("replace", "- Likes tea", "- Likes milk"),
        ] {
            let one = hunk(kind, "## Home", before, after);
            assert!(
                apply_distill_hunks(memory, &[one]).is_err(),
                "{kind} {before} {after}"
            );
        }
        // Part of another line, or in another section, is not there yet.
        for (section, text) in [("## Home", "- Likes tea and"), ("## Work", "- Likes tea")] {
            let one = hunk("add", section, "", text);
            let updated = apply_distill_hunks(memory, &[one]).unwrap();
            assert!(updated.starts_with(memory), "{updated}");
            assert!(updated.ends_with(&format!("{text}\n")), "{updated}");
        }
        // The line ends are the file's.
        let one = hunk("add", "## Home", "", "- A\n- B");
        assert_eq!(
            apply_distill_hunks("## Home\r\n- C\r\n", &[one]).unwrap(),
            "## Home\r\n- C\r\n- A\r\n- B\r\n"
        );
    }

    #[test]
    fn an_approval_is_carried_out_whole_or_not_at_all() {
        let dir = make_temp_dir("approve-whole");
        let (state, skills) = (dir.join("state"), dir.join("skills"));
        let project = state.join("projects/demo/memory.md");
        let global = dir.join("notes/memory.md");
        for file in [&project, &global] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        }
        let mut config = Config {
            state_dir: state.clone(),
            ..Config::default()
        };
        config.instructions.memory_max_chars = 80;
        config.instructions.memory_file = global.clone();
        let skill = skills.join("log-triage/SKILL.md");
        let memory = "## Home\n- Likes tea\n";
        for target in [&global, &project] {
            let approve = |after: &str| {
                let payload = serde_json::json!({
                    "targetFile": target,
                    "hunks": [
                        {"kind": "remove", "section": "## Home", "before": "- Likes tea"},
                        {"kind": "add", "section": "## Home", "after": after}
                    ],
                    "includeSkill": true,
                    "skillDraft": {"name": "Log Triage", "previewMarkdown": "# New"}
                });
                approve_distill_changes(&config, Some(&state), Some(&skills), &payload, None)
            };
            let read = |path: &Path| std::fs::read_to_string(path).unwrap();
            std::fs::write(target, memory).unwrap();

            // Memory that is too long keeps the skill from being saved.
            assert!(approve(&"x".repeat(20_000)).is_err());
            assert!(!skill.exists());
            assert_eq!(read(target), memory);

            // A skill that is there keeps memory from being changed.
            std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
            std::fs::write(&skill, "# Mine\n").unwrap();
            let error = approve("- Likes milk").unwrap_err().to_string();
            assert!(error.contains("a skill `log-triage` already"), "{error}");
            assert_eq!(
                (read(&skill), read(target)),
                ("# Mine\n".into(), memory.into())
            );
            std::fs::remove_dir_all(&skills).unwrap();

            // Memory that cannot be written takes the skill back.
            if target == &global {
                let folder = global.parent().unwrap();
                let mode = |m| std::fs::set_permissions(folder, std::fs::Permissions::from_mode(m));
                mode(0o500).unwrap();
                // Root, as in a container, may write there all the same.
                let probe = folder.join("probe");
                let is_root = std::fs::write(&probe, "").is_ok();
                let refused = is_root || approve("- Likes milk").is_err();
                mode(0o700).unwrap();
                let _ = std::fs::remove_file(&probe);
                assert!(refused);
                assert!(!skill.parent().unwrap().exists());
                assert_eq!(read(target), memory);
            }

            // A skill that an interrupted try has left is the same one.
            std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
            std::fs::write(&skill, "# New\n").unwrap();
            approve("- Likes milk").unwrap();
            assert_eq!(read(target).trim(), "## Home\n\n- Likes milk");
            // And once more is refused, and does no harm.
            assert!(approve("- Likes milk").is_err());
            assert_eq!(read(target).trim(), "## Home\n\n- Likes milk");
            std::fs::remove_dir_all(&skills).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_task_keeps_the_line_ends_of_the_note() {
        let note = "# Day\n\n## Personal\n- [ ] Cook\n\nText\n";
        let added = insert_journal_task_prepend(note, "Read");
        assert_eq!(added, note.replace("- [ ] Cook", "- [ ] Read\n- [ ] Cook"));
        assert_eq!(
            insert_journal_task_prepend(&note.replace('\n', "\r\n"), "Read"),
            added.replace('\n', "\r\n")
        );
    }

    #[test]
    fn a_remote_distill_approval_changes_only_the_servers_memory_files() {
        use std::cell::RefCell;
        let snapshot = |file: &str| crate::memory::MemorySnapshot {
            read_only: Vec::new(),
            target_file: PathBuf::from(file),
            target_content: "## Notes\n- old\n".to_string(),
            target_used_chars: 15,
            target_max_chars: 100,
            combined_used_chars: 15,
            max_chars: 100,
        };
        let written = RefCell::new(Vec::new());
        let rpc = |request: &Request| {
            Ok(match request {
                Request::MemoryInspect => Reply::MemorySnapshot {
                    snapshot: snapshot("/srv/state/memory.md"),
                },
                Request::MemoryWrite { content } => {
                    written.borrow_mut().push(content.clone());
                    Reply::MemoryWritten {
                        bytes_written: content.len(),
                        total_chars: 22,
                        max_chars: 100,
                    }
                }
                other => Reply::Error {
                    message: format!("unexpected {other:?}"),
                },
            })
        };
        let hunks = serde_json::json!([
            {"id": "h1", "kind": "add", "section": "## Notes", "after": "- new"}
        ]);
        let payload = |target: &str| serde_json::json!({"targetFile": target, "hunks": hunks});

        for target in ["/srv/state/memory.md", "$HEY_COMPUTER_STATE_DIR/memory.md"] {
            let out = approve_distill_changes_remote(rpc, &payload(target), None).unwrap();
            assert_eq!((out.applied_hunks, out.combined_chars), (1, 22));
            let content = written.borrow_mut().pop().unwrap();
            assert!(
                content.contains("- old") && content.contains("- new"),
                "{content}"
            );
        }
        for target in ["/etc/passwd", "/srv/state/projects/demo/memory.md", ""] {
            assert!(
                approve_distill_changes_remote(rpc, &payload(target), None).is_err(),
                "{target}"
            );
        }
        assert!(written.borrow().is_empty());
    }

    #[test]
    fn validates_spotify_id_and_spin_json_payload() {
        assert!(is_valid_spotify_id("3sXyvRkyrON3827PuRu5lP"));
        assert!(!is_valid_spotify_id(""));
        assert!(!is_valid_spotify_id("too-short"));
        assert!(!is_valid_spotify_id("bad/id/traversal/1234"));

        let ok = parse_album_spin_json(
            r#"{"artist":"Anton Anishchanka","album":"IMŠARA","spotify_status":"matched","spotify_id":"3sXyvRkyrON3827PuRu5lP"}"#,
        )
        .unwrap();
        assert_eq!(ok["artist"], "Anton Anishchanka");
        assert_eq!(ok["album"], "IMŠARA");

        assert!(parse_album_spin_json("not json").is_err());
        assert!(parse_album_spin_json(r#"{"artist":"Only Artist"}"#).is_err());
        assert!(parse_album_spin_json(r#"{"artist":" ","album":"Album"}"#).is_err());
    }

    #[test]
    fn export_slug_sanitizes_and_bounds_length() {
        assert_eq!(
            sanitize_export_slug("NixOS Flake: Cache & Rebuild (2026)!"),
            "nixos-flake-cache-rebuild-2026"
        );
        assert_eq!(sanitize_export_slug("   ---   "), "answer");
        assert_eq!(sanitize_export_slug("日本語のみ"), "answer");

        let long_title = "this is a very long answer title that exceeds sixty characters and should truncate cleanly on a word boundary";
        let slug = sanitize_export_slug(long_title);
        assert!(slug.len() <= EXPORT_SLUG_MAX_LEN, "slug too long: {slug}");
        assert!(!slug.ends_with('-'));
        assert!(slug.starts_with("this-is-a-very-long-answer-title"));
    }

    #[test]
    fn collision_safe_export_paths_increment_suffixes() {
        let dir = make_temp_dir("collisions");
        let p1 = write_export_file_unique(&dir, "2026-12-06", "Weekly Plan", "md", b"one").unwrap();
        let p2 = write_export_file_unique(&dir, "2026-12-06", "Weekly Plan", "md", b"two").unwrap();
        let p3 =
            write_export_file_unique(&dir, "2026-12-06", "Weekly Plan", "md", b"three").unwrap();

        assert_eq!(
            p1.file_name().and_then(|n| n.to_str()),
            Some("2026-12-06-weekly-plan.md")
        );
        assert_eq!(
            p2.file_name().and_then(|n| n.to_str()),
            Some("2026-12-06-weekly-plan-2.md")
        );
        assert_eq!(
            p3.file_name().and_then(|n| n.to_str()),
            Some("2026-12-06-weekly-plan-3.md")
        );
        assert_eq!(std::fs::read_to_string(&p1).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(&p2).unwrap(), "two");
        assert_eq!(std::fs::read_to_string(&p3).unwrap(), "three");

        // allocate_unique_export_path respects existing files for PDF too.
        let p4 = allocate_unique_export_path(&dir, "2026-12-06", "Weekly Plan", "md").unwrap();
        assert_eq!(
            p4.file_name().and_then(|n| n.to_str()),
            Some("2026-12-06-weekly-plan-4.md")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exports_valid_md_txt_and_html_files_to_temp_dir() {
        let dir = make_temp_dir("formats");
        let doc = ExportDocument {
            title: "Architecture Notes".to_string(),
            created_at: "2026-12-06 18:30".to_string(),
            project_slug: Some("demo".to_string()),
            turns: vec![ExportTurn {
                prompt: "Summarize the module split".to_string(),
                hide_prompt: false,
                created_at: "2026-12-06 18:30".to_string(),
                profile: "deep".to_string(),
                lane: "thread".to_string(),
                markdown: "## Overview\n\nUse **pure Rust** for `render.rs` and [docs](https://example.org).\n\n```rust\npub fn ok() -> bool { true }\n```\n".to_string(),
                widget_html: None,
            }],
        };

        let md_out =
            export_text_document_to_dir(&dir, "2026-12-06", &doc, ExportFormat::Markdown, None)
                .unwrap();
        assert_eq!(md_out.filename, "2026-12-06-architecture-notes.md");
        let md_disk = std::fs::read_to_string(&md_out.path).unwrap();
        assert!(md_disk.contains("# Architecture Notes"));
        assert!(md_disk.contains("Use **pure Rust**"));

        let txt_out =
            export_text_document_to_dir(&dir, "2026-12-06", &doc, ExportFormat::Text, None)
                .unwrap();
        assert_eq!(txt_out.filename, "2026-12-06-architecture-notes.txt");
        let txt_disk = std::fs::read_to_string(&txt_out.path).unwrap();
        assert!(txt_disk.contains("Use pure Rust for render.rs and docs (https://example.org)."));
        assert!(!txt_disk.contains("**"));
        assert!(!txt_disk.contains("## "));

        let html_out =
            export_text_document_to_dir(&dir, "2026-12-06", &doc, ExportFormat::Html, None)
                .unwrap();
        assert_eq!(html_out.filename, "2026-12-06-architecture-notes.html");
        let html_disk = std::fs::read_to_string(&html_out.path).unwrap();
        assert!(html_disk.starts_with("<!doctype html>"));
        assert!(html_disk.contains("<style>"));
        assert!(html_disk.contains("tk-kw"));
        assert!(!html_disk.contains("hc://"));

        // Empty document must fail cleanly rather than writing an empty file.
        let empty = ExportDocument::default();
        assert!(
            export_text_document_to_dir(&dir, "2026-12-06", &empty, ExportFormat::Markdown, None)
                .is_err()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_remarkable_urls_strictly() {
        assert_eq!(
            validate_remarkable_url("  https://example.org/news/story?a=1&b=2#top  ").unwrap(),
            "https://example.org/news/story?a=1&b=2#top"
        );
        assert_eq!(
            validate_remarkable_url("HTTP://Example.Com/Article").unwrap(),
            "http://Example.Com/Article"
        );

        for bad in [
            "",
            "   ",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "hc://app/index.html",
            "data:text/html,<h1>x</h1>",
            "mailto:reader@example.org",
            "--dir=/tmp",
            "-v",
            "https://",
            "https:///etc/passwd",
            "https://--flag/article",
            "https://example.org/has space",
            "https://example.org/has\nnewline",
            "https://example.org/has\0nul",
        ] {
            assert!(
                validate_remarkable_url(bad).is_err(),
                "expected URL `{bad:?}` to be rejected"
            );
        }

        let too_long = format!(
            "https://example.org/{}",
            "a".repeat(MAX_REMARKABLE_URL_BYTES)
        );
        assert!(validate_remarkable_url(&too_long).is_err());
    }

    #[test]
    fn builds_remarkable_argv_for_default_and_custom_commands() {
        let mut present = Present::default();
        let (prog, args) =
            build_remarkable_argv(&present, "https://example.org/essay", Some("Essay")).unwrap();
        assert_eq!(prog, "remarkable-ctl");
        assert_eq!(
            args,
            vec![
                "send-url",
                "--dir",
                "/Reading/Morning Brief",
                "--json",
                "--",
                "https://example.org/essay",
            ]
        );

        present.remarkable_dir = "/Reading/Weekend".to_string();
        let (prog, args) =
            build_remarkable_argv(&present, "https://example.org/essay", None).unwrap();
        assert_eq!(prog, "remarkable-ctl");
        assert_eq!(args[2], "/Reading/Weekend");

        // Custom command without `{url}` appends validated URL at the end.
        present.remarkable_command = vec![
            "/usr/local/bin/custom-rm".to_string(),
            "send".to_string(),
            "--dir".to_string(),
            "{dir}".to_string(),
        ];
        let (prog, args) =
            build_remarkable_argv(&present, "https://example.org/piece", Some("My Piece")).unwrap();
        assert_eq!(prog, "/usr/local/bin/custom-rm");
        assert_eq!(
            args,
            vec![
                "send",
                "--dir",
                "/Reading/Weekend",
                "https://example.org/piece",
            ]
        );

        // Custom command with explicit `{url}` and `{title}` placeholders.
        present.remarkable_command = vec![
            "my-rm".to_string(),
            "--title".to_string(),
            "{title}".to_string(),
            "--target".to_string(),
            "{dir}".to_string(),
            "{url}".to_string(),
        ];
        let (prog, args) = build_remarkable_argv(
            &present,
            "https://example.org/piece",
            Some("Line 1\nLine 2"),
        )
        .unwrap();
        assert_eq!(prog, "my-rm");
        assert_eq!(
            args,
            vec![
                "--title",
                "Line 1 Line 2",
                "--target",
                "/Reading/Weekend",
                "https://example.org/piece",
            ]
        );

        // Invalid URL is always rejected.
        assert!(build_remarkable_argv(&present, "javascript:alert(1)", None).is_err());
    }

    #[test]
    fn detects_remarkable_command_availability_from_path_and_explicit_paths() {
        let dir = make_temp_dir("remarkable-avail");
        let empty_path = std::ffi::OsString::new();
        let present = Present::default();
        assert!(!is_remarkable_available_with_path(&present, None));
        assert!(!is_remarkable_available_with_path(
            &present,
            Some(empty_path.as_os_str())
        ));
        assert!(!is_remarkable_available_with_path(
            &present,
            Some(dir.as_os_str())
        ));

        // Non-executable file with matching name must not count as available.
        let bin_path = dir.join("remarkable-ctl");
        std::fs::write(&bin_path, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!is_remarkable_available_with_path(
            &present,
            Some(dir.as_os_str())
        ));

        // Executable file on PATH counts as available.
        std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_remarkable_available_with_path(
            &present,
            Some(dir.as_os_str())
        ));

        // Explicit configured path works even without PATH.
        let mut explicit = Present {
            remarkable_command: vec![bin_path.display().to_string(), "send-url".to_string()],
            ..Default::default()
        };
        assert!(is_remarkable_available_with_path(&explicit, None));

        // Explicit missing path reports unavailable.
        explicit.remarkable_command = vec![dir.join("does-not-exist").display().to_string()];
        assert!(!is_remarkable_available_with_path(
            &explicit,
            Some(dir.as_os_str())
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_remarkable_ctl_json_and_plain_outputs() {
        let json_ok = r#"{
            "ok": true,
            "title": "Systems Essay",
            "remote_dir": "/Reading/Morning Brief",
            "remote_path": "/Reading/Morning Brief/Systems Essay"
        }"#;
        let out =
            parse_remarkable_output(Some(0), json_ok, "", None, "/Reading/Morning Brief").unwrap();
        assert_eq!(out.title.as_deref(), Some("Systems Essay"));
        assert_eq!(out.remote_dir.as_deref(), Some("/Reading/Morning Brief"));
        assert_eq!(
            out.remote_path.as_deref(),
            Some("/Reading/Morning Brief/Systems Essay")
        );
        assert_eq!(
            out.message,
            "Sent \"Systems Essay\" to /Reading/Morning Brief"
        );

        let json_auth_err = r#"{
            "ok": false,
            "error": "reMarkable Cloud is not authenticated yet.",
            "hint": "Run 'remarkable-ctl auth' to pair."
        }"#;
        let err =
            parse_remarkable_output(Some(2), json_auth_err, "", None, "/Reading/Morning Brief")
                .unwrap_err();
        assert!(err.to_string().contains("not authenticated"));
        assert!(err.to_string().contains("remarkable-ctl auth"));

        let plain_ok = parse_remarkable_output(
            Some(0),
            "Sent 'Local News' -> /Reading/Morning Brief/Local News\nSource: https://example.org\n",
            "",
            None,
            "/Reading/Morning Brief",
        )
        .unwrap();
        assert_eq!(
            plain_ok.message,
            "Sent 'Local News' -> /Reading/Morning Brief/Local News"
        );

        let stderr_err = parse_remarkable_output(
            Some(1),
            "",
            "remarkable-ctl: defuddle failed to parse https://example.org\nHint: try again\n",
            None,
            "/Reading/Morning Brief",
        )
        .unwrap_err();
        assert_eq!(
            stderr_err.to_string(),
            "defuddle failed to parse https://example.org"
        );
    }

    #[test]
    fn executes_remarkable_command_directly_without_shell_interpolation() {
        let dir = make_temp_dir("remarkable-exec");
        let args_log = dir.join("args.txt");
        let script = dir.join("mock-remarkable-ctl");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\nprintf '{{\"ok\":true,\"title\":\"Mock Article\",\"remote_dir\":\"/Reading/Morning Brief\",\"remote_path\":\"/Reading/Morning Brief/Mock Article\"}}\\n'\n",
                args_log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut present = Present {
            remarkable_command: vec![
                script.display().to_string(),
                "send-url".to_string(),
                "--dir".to_string(),
                "{dir}".to_string(),
                "--json".to_string(),
                "--".to_string(),
            ],
            ..Default::default()
        };

        // URL with shell metacharacters (& and $) must be passed verbatim via argv.
        let url = "https://example.org/news?a=1&b=$HOME";
        let outcome =
            send_url_to_remarkable(&present, url, Some("Headline"), Duration::from_secs(10))
                .unwrap();
        assert_eq!(outcome.title.as_deref(), Some("Mock Article"));
        assert_eq!(
            outcome.message,
            "Sent \"Mock Article\" to /Reading/Morning Brief"
        );
        let recorded = std::fs::read_to_string(&args_log).unwrap();
        let recorded_lines: Vec<&str> = recorded.lines().collect();
        assert_eq!(
            recorded_lines,
            vec![
                "send-url",
                "--dir",
                "/Reading/Morning Brief",
                "--json",
                "--",
                url,
            ]
        );

        // Failing script surfaces structured error cleanly.
        let fail_script = dir.join("mock-remarkable-fail");
        std::fs::write(
            &fail_script,
            "#!/bin/sh\nprintf '{\"ok\":false,\"error\":\"upload rejected\",\"hint\":\"check auth\"}\\n'\nexit 2\n",
        )
        .unwrap();
        std::fs::set_permissions(&fail_script, std::fs::Permissions::from_mode(0o755)).unwrap();
        present.remarkable_command = vec![fail_script.display().to_string()];
        let err = send_url_to_remarkable(&present, url, None, Duration::from_secs(10)).unwrap_err();
        assert!(err.to_string().contains("upload rejected"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dedupe_camel_snake_keys_handles_all_collision_rules() {
        // Both null -> remove both so #[serde(default)] works for bool/String/Option.
        let mut both_null = serde_json::json!({
            "hidePrompt": null,
            "hide_prompt": null,
            "keep": true
        });
        dedupe_camel_snake_keys(&mut both_null);
        assert_eq!(both_null, serde_json::json!({ "keep": true }));

        // camel: null + snake: value -> promote snake into camel.
        let mut camel_null = serde_json::json!({
            "requestId": null,
            "request_id": "rm-42"
        });
        dedupe_camel_snake_keys(&mut camel_null);
        assert_eq!(camel_null, serde_json::json!({ "requestId": "rm-42" }));

        // camel: "" + snake: non-empty string -> promote snake into camel.
        let mut empty_str = serde_json::json!({
            "requestId": "",
            "request_id": "rm-99"
        });
        dedupe_camel_snake_keys(&mut empty_str);
        assert_eq!(empty_str, serde_json::json!({ "requestId": "rm-99" }));

        // camel: "" + snake: non-string typed value -> promote snake into camel.
        let mut empty_vs_num = serde_json::json!({
            "turnIndex": "",
            "turn_index": 42
        });
        dedupe_camel_snake_keys(&mut empty_vs_num);
        assert_eq!(empty_vs_num, serde_json::json!({ "turnIndex": 42 }));

        // Explicit camel: false beats snake: true.
        let mut explicit_false = serde_json::json!({
            "hidePrompt": false,
            "hide_prompt": true
        });
        dedupe_camel_snake_keys(&mut explicit_false);
        assert_eq!(explicit_false, serde_json::json!({ "hidePrompt": false }));

        // Multi-key collision where first pair removes camel leaves subsequent snake untouched.
        let mut multi = serde_json::json!({
            "a1B": null,
            "a1_b": null,
            "a_1_b": "keep"
        });
        dedupe_camel_snake_keys(&mut multi);
        assert_eq!(multi, serde_json::json!({ "a_1_b": "keep" }));

        // Non-aliased field promotion into camelCase works generically.
        let mut non_aliased = serde_json::json!({
            "skillName": "",
            "skill_name": "foo"
        });
        dedupe_camel_snake_keys(&mut non_aliased);
        assert_eq!(non_aliased, serde_json::json!({ "skillName": "foo" }));

        // Mixed-case, uppercase, leading/trailing/double underscores are ignored.
        let mut ignored = serde_json::json!({
            "requestId": "a",
            "request_Id": "b",
            "REQUEST_ID": "c",
            "_optimistic": true,
            "optimistic": false,
            "foo_": 1,
            "foo__bar": 2
        });
        let expected_ignored = ignored.clone();
        dedupe_camel_snake_keys(&mut ignored);
        assert_eq!(ignored, expected_ignored);
    }

    #[test]
    fn resolve_skill_draft_dedupes_aliases_and_skips_null_shadowing() {
        // Both previewMarkdown and preview_markdown present -> succeeds.
        let both = serde_json::json!({
            "skillDraft": {
                "name": "daily-brief",
                "path": "daily-brief/SKILL.md",
                "previewMarkdown": "# Canonical",
                "preview_markdown": "# Legacy"
            }
        });
        let draft = resolve_skill_draft(&both, None).expect("resolve with duplicate aliases");
        assert_eq!(draft.name, "daily-brief");
        assert_eq!(draft.preview_markdown, "# Canonical");

        // Empty camel + populated snake -> promotes snake.
        let empty_camel = serde_json::json!({
            "skillDraft": {
                "name": "daily-brief",
                "path": "daily-brief/SKILL.md",
                "previewMarkdown": "",
                "preview_markdown": "# From Snake"
            }
        });
        let draft = resolve_skill_draft(&empty_camel, None).expect("promote non-empty snake");
        assert_eq!(draft.preview_markdown, "# From Snake");

        // Both previewMarkdown and preview_markdown null -> defaults to empty string.
        let both_null = serde_json::json!({
            "skillDraft": {
                "name": "daily-brief",
                "path": "daily-brief/SKILL.md",
                "previewMarkdown": null,
                "preview_markdown": null
            }
        });
        let draft = resolve_skill_draft(&both_null, None).expect("both null falls back to default");
        assert_eq!(draft.preview_markdown, "");

        // skillDraft: null must not short-circuit skill_draft fallback.
        let null_shadow = serde_json::json!({
            "skillDraft": null,
            "skill_draft": {
                "name": "fallback-skill",
                "path": "fallback-skill/SKILL.md",
                "preview_markdown": "# Recovered"
            }
        });
        let draft =
            resolve_skill_draft(&null_shadow, None).expect("skip null skillDraft to skill_draft");
        assert_eq!(draft.name, "fallback-skill");
        assert_eq!(draft.preview_markdown, "# Recovered");

        // Same null-shadowing protection on fallback_widget_data.
        let empty_payload = serde_json::json!({});
        let draft = resolve_skill_draft(&empty_payload, Some(&null_shadow))
            .expect("skip null skillDraft in fallback widget data");
        assert_eq!(draft.name, "fallback-skill");
        assert_eq!(draft.preview_markdown, "# Recovered");
    }
}
