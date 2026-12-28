//! Durable user memory inspection, validation, and atomic editing.
//!
//! Reuses [`crate::distill`] path resolution, vault-boundary checks, and
//! two-tier read-only + mutable budget accounting so `hey-computer memory`,
//! `hey-computer distill`, the Memory editor of the desktop apps, and
//! `AGENTS.md` generation share one source of truth.
//!
//! Memory contents are personal user data and must NEVER be logged at any
//! tracing level (`trace` included).

use std::fs::{OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::distill::{
    MemoryResolution, ensure_outside_vault, is_memory_path_writable, read_regular_utf8_trimmed,
    resolve_memory,
};

/// Maximum normalized byte size accepted when writing mutable memory.
pub const MAX_MEMORY_WRITE_BYTES: usize = 256 * 1024;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// One read-only memory source inspected alongside the mutable target file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ReadOnlyMemoryFile {
    pub path: PathBuf,
    pub content: String,
    pub chars: usize,
}

/// Resolved read-only sources, mutable target file, and exact character budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MemorySnapshot {
    pub read_only: Vec<ReadOnlyMemoryFile>,
    pub target_file: PathBuf,
    pub target_content: String,
    pub target_used_chars: usize,
    pub target_max_chars: usize,
    pub combined_used_chars: usize,
    pub max_chars: usize,
}

/// Result of writing or appending to the mutable memory file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryWriteOutcome {
    pub target_file: PathBuf,
    pub target_content: String,
    pub target_used_chars: usize,
    pub target_max_chars: usize,
    pub combined_used_chars: usize,
    pub max_chars: usize,
    pub changed: bool,
    pub deduplicated: bool,
}

impl From<MemoryResolution> for MemorySnapshot {
    fn from(res: MemoryResolution) -> Self {
        let read_only = res
            .read_only
            .into_iter()
            .map(|entry| ReadOnlyMemoryFile {
                path: entry.path,
                content: entry.content,
                chars: entry.chars,
            })
            .collect();
        Self {
            read_only,
            target_file: res.target_file,
            target_content: res.target_content,
            target_used_chars: res.target_used_chars,
            target_max_chars: res.target_max_chars,
            combined_used_chars: res.combined_used_chars,
            max_chars: res.max_chars,
        }
    }
}

/// Inspect an explicit mutable memory `target` alongside optional `read_only`
/// sources within `max_chars`, enforcing absolute paths and the `vault`
/// boundary. Pass an empty `read_only` slice for targets with an independent
/// budget (such as per-project `<state_dir>/projects/<slug>/memory.md`).
pub fn inspect_memory_target(
    target: &Path,
    read_only: &[PathBuf],
    max_chars: usize,
    vault: &Path,
) -> Result<MemorySnapshot> {
    if !target.is_absolute() {
        bail!("memory file {} must be an absolute path", target.display());
    }
    ensure_outside_vault(target, vault)?;

    let mut ro_files = Vec::with_capacity(read_only.len());
    for path in read_only {
        if path.as_os_str().is_empty() {
            continue;
        }
        if !path.is_absolute() {
            bail!("memory file {} must be an absolute path", path.display());
        }
        ensure_outside_vault(path, vault)?;
        let content = read_regular_utf8_trimmed(path, MAX_MEMORY_WRITE_BYTES)?;
        let chars = content.chars().count();
        ro_files.push(ReadOnlyMemoryFile {
            path: path.clone(),
            content,
            chars,
        });
    }

    let target_content = read_regular_utf8_trimmed(target, MAX_MEMORY_WRITE_BYTES)?;
    let target_used_chars = target_content.chars().count();
    let (ro_joined_chars, sep_for_target) = read_only_overhead(&ro_files);
    let target_max_chars = max_chars.saturating_sub(ro_joined_chars + sep_for_target);
    let combined_used_chars = if target_used_chars > 0 {
        ro_joined_chars + sep_for_target + target_used_chars
    } else {
        ro_joined_chars
    };

    Ok(MemorySnapshot {
        read_only: ro_files,
        target_file: target.to_path_buf(),
        target_content,
        target_used_chars,
        target_max_chars,
        combined_used_chars,
        max_chars,
    })
}

/// Replace an explicit mutable memory `target` atomically (`0600`), normalizing
/// line endings and outer blank lines, enforcing vault boundaries, symlink
/// refusal, byte caps, and optionally `max_chars` (shared with `read_only`).
pub fn write_memory_target(
    target: &Path,
    read_only: &[PathBuf],
    max_chars: usize,
    vault: &Path,
    content: &str,
    enforce_budget: bool,
) -> Result<MemoryWriteOutcome> {
    let (disk_content, outcome) =
        check_memory_target(target, read_only, max_chars, vault, content, enforce_budget)?;
    atomic_write_0600(target, disk_content.as_bytes())?;
    Ok(outcome)
}

/// All that [`write_memory_target`] checks, without writing: what would be in
/// the file, and what it would answer.
pub fn check_memory_target(
    target: &Path,
    read_only: &[PathBuf],
    max_chars: usize,
    vault: &Path,
    content: &str,
    enforce_budget: bool,
) -> Result<(String, MemoryWriteOutcome)> {
    if !target.is_absolute() {
        bail!("memory file {} must be an absolute path", target.display());
    }
    ensure_outside_vault(target, vault)?;
    if let Ok(meta) = std::fs::symlink_metadata(target)
        && meta.file_type().is_symlink()
    {
        bail!(
            "refusing to write memory through symlink {}",
            target.display()
        );
    }
    if !is_memory_path_writable(target) {
        bail!("memory target {} is not writable", target.display());
    }

    let snap = inspect_memory_target(target, read_only, max_chars, vault)?;

    let (disk_content, trimmed_content) = normalize_memory_content(content);
    if disk_content.len() > MAX_MEMORY_WRITE_BYTES {
        bail!(
            "memory content is {} bytes, exceeding the {MAX_MEMORY_WRITE_BYTES} byte limit",
            disk_content.len()
        );
    }

    let new_target_used_chars = trimmed_content.chars().count();
    let (ro_joined_chars, sep_for_target) = read_only_overhead(&snap.read_only);
    let combined_used_chars = if new_target_used_chars > 0 {
        ro_joined_chars + sep_for_target + new_target_used_chars
    } else {
        ro_joined_chars
    };

    if enforce_budget
        && combined_used_chars > snap.max_chars
        && (new_target_used_chars > 0 || snap.combined_used_chars <= snap.max_chars)
    {
        let over = combined_used_chars - snap.max_chars;
        if snap.read_only.is_empty() {
            bail!(
                "memory uses {combined_used_chars} characters, exceeding memory_max_chars ({}) \
                 by {over} characters — trim at least {over} chars before retrying",
                snap.max_chars
            );
        } else {
            bail!(
                "memory uses {combined_used_chars} combined characters (writable target: {}/{} chars), \
                 exceeding memory_max_chars ({}) by {over} characters — trim at least {over} chars before retrying",
                new_target_used_chars,
                snap.target_max_chars,
                snap.max_chars
            );
        }
    }

    let existing_bytes = std::fs::read(target).ok();
    let changed = existing_bytes.as_deref() != Some(disk_content.as_bytes());
    let outcome = MemoryWriteOutcome {
        target_file: snap.target_file,
        target_content: trimmed_content,
        target_used_chars: new_target_used_chars,
        target_max_chars: snap.target_max_chars,
        combined_used_chars,
        max_chars: snap.max_chars,
        changed,
        deduplicated: false,
    };
    Ok((disk_content, outcome))
}

/// Append a single-line bullet entry to an explicit mutable memory `target`,
/// deduplicating against both `read_only` and `target`.
pub fn append_memory_target(
    target: &Path,
    read_only: &[PathBuf],
    max_chars: usize,
    vault: &Path,
    entry: &str,
    enforce_budget: bool,
) -> Result<MemoryWriteOutcome> {
    append_memory_target_section(
        target,
        read_only,
        max_chars,
        vault,
        None,
        entry,
        enforce_budget,
    )
}

/// Append a single-line bullet entry under an optional Markdown `section`
/// heading in an explicit mutable memory `target`.
pub fn append_memory_target_section(
    target: &Path,
    read_only: &[PathBuf],
    max_chars: usize,
    vault: &Path,
    section: Option<&str>,
    entry: &str,
    enforce_budget: bool,
) -> Result<MemoryWriteOutcome> {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        bail!("memory entry must not be empty");
    }
    if trimmed.contains('\n') || trimmed.contains('\r') {
        bail!("memory entry must be a single line");
    }

    let bullet = if trimmed.starts_with("- ") || trimmed.starts_with("* ") {
        trimmed.to_string()
    } else {
        format!("- {trimmed}")
    };

    let snapshot = inspect_memory_target(target, read_only, max_chars, vault)?;
    let is_duplicate = snapshot
        .read_only
        .iter()
        .map(|s| s.content.as_str())
        .chain(std::iter::once(snapshot.target_content.as_str()))
        .flat_map(|text| text.lines())
        .any(|line| line.trim() == bullet);
    if is_duplicate {
        return Ok(MemoryWriteOutcome {
            target_file: snapshot.target_file,
            target_content: snapshot.target_content,
            target_used_chars: snapshot.target_used_chars,
            target_max_chars: snapshot.target_max_chars,
            combined_used_chars: snapshot.combined_used_chars,
            max_chars: snapshot.max_chars,
            changed: false,
            deduplicated: true,
        });
    }

    let updated = match section.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sec) => insert_under_section(&snapshot.target_content, sec, &bullet),
        None if snapshot.target_content.trim().is_empty() => bullet,
        None => format!("{}\n{bullet}", snapshot.target_content.trim_end()),
    };

    write_memory_target(
        target,
        read_only,
        max_chars,
        vault,
        &updated,
        enforce_budget,
    )
}

/// Inspect configured memory files (`instructions.memory_file` + `memory_files`)
/// and the mutable target fallback (`<state_dir>/memory.md`).
pub fn inspect_memory(config: &Config) -> Result<MemorySnapshot> {
    let state_dir = config.state_dir()?;
    let resolution = resolve_memory(config, &state_dir)?;
    Ok(MemorySnapshot::from(resolution))
}

/// Replace the mutable memory target file atomically (`0600`), normalizing line
/// endings and outer blank lines, enforcing vault boundaries, size caps, and
/// optionally `instructions.memory_max_chars`.
pub fn write_mutable_memory(
    config: &Config,
    content: &str,
    enforce_budget: bool,
) -> Result<MemoryWriteOutcome> {
    let state_dir = config.state_dir()?;
    let res = resolve_memory(config, &state_dir)?;
    let ro_paths: Vec<PathBuf> = res.read_only.iter().map(|e| e.path.clone()).collect();
    write_memory_target(
        &res.target_file,
        &ro_paths,
        res.max_chars,
        &config.instructions.vault,
        content,
        enforce_budget,
    )
}

/// Append a single-line bullet entry to the mutable memory target file,
/// deduplicating against both read-only and writable sources, and inserting
/// under `section` when provided.
pub fn append_memory_entry(
    config: &Config,
    section: Option<&str>,
    entry: &str,
) -> Result<MemoryWriteOutcome> {
    let state_dir = config.state_dir()?;
    let res = resolve_memory(config, &state_dir)?;
    let ro_paths: Vec<PathBuf> = res.read_only.iter().map(|e| e.path.clone()).collect();
    append_memory_target_section(
        &res.target_file,
        &ro_paths,
        res.max_chars,
        &config.instructions.vault,
        section,
        entry,
        true,
    )
}

fn read_only_overhead(read_only: &[ReadOnlyMemoryFile]) -> (usize, usize) {
    let non_empty: Vec<&ReadOnlyMemoryFile> = read_only.iter().filter(|e| e.chars > 0).collect();
    if non_empty.is_empty() {
        (0, 0)
    } else {
        let joined = non_empty.iter().map(|e| e.chars).sum::<usize>() + (non_empty.len() - 1) * 2;
        (joined, 2)
    }
}

fn normalize_memory_content(raw: &str) -> (String, String) {
    let lf = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = lf.split('\n').collect();
    let Some(start) = lines.iter().position(|line| !line.trim().is_empty()) else {
        return (String::new(), String::new());
    };
    let end = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .unwrap_or(start);
    let body = lines[start..=end].join("\n");
    let trimmed = body.trim().to_string();
    let disk = format!("{body}\n");
    (disk, trimmed)
}

fn normalize_section_heading(section: &str) -> String {
    let trimmed = section.trim();
    if trimmed.starts_with('#') {
        let hashes = trimmed.chars().take_while(|&c| c == '#').count();
        let title = trimmed[hashes..].trim();
        if title.is_empty() {
            "## Memory".to_string()
        } else {
            format!("{} {title}", &trimmed[..hashes])
        }
    } else {
        format!("## {trimmed}")
    }
}

fn parse_markdown_heading(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim();
    if !trimmed.starts_with('#') {
        return None;
    }
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    Some((hashes, rest.trim()))
}

fn insert_under_section(existing: &str, section: &str, bullet: &str) -> String {
    let heading = normalize_section_heading(section);
    let (_, heading_title) = parse_markdown_heading(&heading).unwrap_or((2, heading.as_str()));

    if existing.trim().is_empty() {
        return format!("{heading}\n{bullet}");
    }

    let lines: Vec<&str> = existing.lines().collect();
    let mut in_fence = false;
    let mut found: Option<(usize, usize)> = None;

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some((level, title)) = parse_markdown_heading(line)
            && (line.trim().eq_ignore_ascii_case(&heading)
                || (!heading_title.is_empty() && title.eq_ignore_ascii_case(heading_title)))
        {
            found = Some((idx, level));
            break;
        }
    }

    let Some((sec_idx, sec_level)) = found else {
        return format!("{}\n\n{heading}\n{bullet}", existing.trim_end());
    };

    let mut insert_at = lines.len();
    in_fence = false;
    for (idx, line) in lines.iter().enumerate().skip(sec_idx + 1) {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some((level, _)) = parse_markdown_heading(line)
            && level <= sec_level
        {
            insert_at = idx;
            break;
        }
    }

    let mut before_part = lines[..insert_at].to_vec();
    while before_part.last().is_some_and(|l| l.trim().is_empty()) {
        before_part.pop();
    }
    let after_part = &lines[insert_at..];

    let mut out = before_part.join("\n");
    out.push('\n');
    out.push_str(bullet);
    if !after_part.is_empty() {
        out.push_str("\n\n");
        out.push_str(&after_part.join("\n"));
    }
    out
}

/// Ensure the parent directory exists (`0700` if created) and atomically write
/// `bytes` to `target` with `0600` permissions and `sync_all()`.
pub fn ensure_parent_dir_0700(target: &Path) -> Result<()> {
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .with_context(|| format!("creating memory directory {}", parent.display()))?;
        std::fs::set_permissions(parent, Permissions::from_mode(0o700))
            .with_context(|| format!("setting permissions on {}", parent.display()))?;
    }
    Ok(())
}

/// Format character budget usage with remaining headroom and a near-cap hint
/// when utilization is >= 90%.
pub fn format_memory_budget(used: usize, max: usize) -> String {
    let remaining = max.saturating_sub(used);
    let near_cap = max > 0 && used.saturating_mul(10) >= max.saturating_mul(9);
    if near_cap {
        format!(
            "{used}/{max} chars, {remaining} remaining — near cap; prune stale bullets before updating"
        )
    } else {
        format!("{used}/{max} chars, {remaining} remaining")
    }
}

pub(crate) fn atomic_write_0600(target: &Path, bytes: &[u8]) -> Result<()> {
    ensure_parent_dir_0700(target)?;
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("memory.md");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{file_name}.hc-{}-{seq}.tmp", std::process::id()));

    let write_res = (|| -> Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .with_context(|| format!("creating {}", tmp.display()))?;
        std::fs::set_permissions(&tmp, Permissions::from_mode(0o600))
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

    if let Err(err) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err)
            .with_context(|| format!("renaming {} to {}", tmp.display(), target.display()));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    fn scratch_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hc-memory-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn read_only_and_mutable_split_respects_budget_and_perms() {
        let dir = scratch_dir("split");
        let state_dir = dir.join("state");
        let ro_file = dir.join("readonly.md");
        let rw_file = dir.join("nested/mutable.md");

        std::fs::write(&ro_file, "## Base\n- Ro fact\n").unwrap();
        std::fs::set_permissions(&ro_file, Permissions::from_mode(0o400)).unwrap();

        let mut cfg = Config::default();
        cfg.state_dir = state_dir;
        cfg.instructions.memory_file = ro_file.clone();
        cfg.instructions.memory_files = vec![rw_file.clone()];
        cfg.instructions.memory_max_chars = 120;

        let snap = inspect_memory(&cfg).unwrap();
        assert_eq!(snap.read_only.len(), 1);
        assert_eq!(snap.read_only[0].path, ro_file);
        assert_eq!(snap.target_file, rw_file);
        assert_eq!(snap.target_used_chars, 0);
        assert_eq!(snap.target_max_chars, 120 - snap.read_only[0].chars - 2);

        let out = write_mutable_memory(&cfg, "\r\n\r\n## Prefs\r\n- Coffee\r\n\r\n", true).unwrap();
        assert!(out.changed);
        assert_eq!(out.target_content, "## Prefs\n- Coffee");
        assert_eq!(
            std::fs::read_to_string(&rw_file).unwrap(),
            "## Prefs\n- Coffee\n"
        );
        let parent_mode = std::fs::metadata(rw_file.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let file_mode = std::fs::metadata(&rw_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(parent_mode, 0o700);
        assert_eq!(file_mode, 0o600);

        // Exceeding combined max_chars is rejected when enforce_budget = true.
        let too_big = "x".repeat(out.target_max_chars + 1);
        let err = write_mutable_memory(&cfg, &too_big, true).unwrap_err();
        assert!(err.to_string().contains("exceeding"), "{err:#}");

        // Existing content stays intact after budget refusal.
        assert_eq!(
            std::fs::read_to_string(&rw_file).unwrap(),
            "## Prefs\n- Coffee\n"
        );

        // enforce_budget = false allows overriding the budget cap.
        let unbudgeted = write_mutable_memory(&cfg, &too_big, false).unwrap();
        assert!(unbudgeted.combined_used_chars > cfg.instructions.memory_max_chars);

        let _ = std::fs::set_permissions(&ro_file, Permissions::from_mode(0o600));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_inserts_into_sections_and_deduplicates_across_tiers() {
        let dir = scratch_dir("append");
        let ro_file = dir.join("readonly.md");
        let rw_file = dir.join("mutable.md");

        std::fs::write(&ro_file, "## Facts\n- Already known\n").unwrap();
        std::fs::set_permissions(&ro_file, Permissions::from_mode(0o400)).unwrap();
        std::fs::write(
            &rw_file,
            "## People\n- Bob likes tea\n\n## Preferences\n- Dark mode\n",
        )
        .unwrap();

        let mut cfg = Config::default();
        cfg.state_dir = dir.join("state");
        cfg.instructions.memory_file = ro_file.clone();
        cfg.instructions.memory_files = vec![rw_file.clone()];
        cfg.instructions.memory_max_chars = 1000;

        // Deduplicates against read-only memory without mutating writable file.
        let dup_ro = append_memory_entry(&cfg, Some("Facts"), "Already known").unwrap();
        assert!(!dup_ro.changed);
        assert!(dup_ro.deduplicated);

        // Deduplicates against writable memory even when caller omits `- `.
        let dup_rw = append_memory_entry(&cfg, Some("Preferences"), "Dark mode").unwrap();
        assert!(!dup_rw.changed);
        assert!(dup_rw.deduplicated);

        // Inserts at the end of matching heading block (case-insensitive, auto `## `).
        let added_people =
            append_memory_entry(&cfg, Some("people"), "Alice prefers filter coffee").unwrap();
        assert!(added_people.changed);
        assert!(!added_people.deduplicated);
        assert_eq!(
            std::fs::read_to_string(&rw_file).unwrap(),
            "## People\n- Bob likes tea\n- Alice prefers filter coffee\n\n## Preferences\n- Dark mode\n"
        );

        // Missing section appends `## <Section>` at EOF.
        let added_new_sec =
            append_memory_entry(&cfg, Some("Work"), "* Uses Rust and NixOS").unwrap();
        assert!(added_new_sec.changed);
        assert_eq!(
            std::fs::read_to_string(&rw_file).unwrap(),
            "## People\n- Bob likes tea\n- Alice prefers filter coffee\n\n## Preferences\n- Dark mode\n\n## Work\n* Uses Rust and NixOS\n"
        );

        // Rejects empty and multi-line entries.
        assert!(append_memory_entry(&cfg, None, "   ").is_err());
        assert!(append_memory_entry(&cfg, None, "line1\nline2").is_err());

        let _ = std::fs::set_permissions(&ro_file, Permissions::from_mode(0o600));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_vault_escape_and_oversized_writes() {
        let dir = scratch_dir("vault");
        let vault = dir.join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let outside_link = dir.join("sneaky.md");
        std::os::unix::fs::symlink(vault.join("inside.md"), &outside_link).unwrap();

        let mut cfg = Config::default();
        cfg.state_dir = dir.join("state");
        cfg.instructions.vault = vault.clone();
        cfg.instructions.memory_file = outside_link;

        let err = write_mutable_memory(&cfg, "secret", true).unwrap_err();
        assert!(err.to_string().contains("instructions.vault"), "{err:#}");

        // Regular symlink outside vault is also refused on write.
        let real_outside = dir.join("real.md");
        std::fs::write(&real_outside, "").unwrap();
        let benign_link = dir.join("link.md");
        std::os::unix::fs::symlink(&real_outside, &benign_link).unwrap();
        cfg.instructions.memory_file = benign_link;
        let sym_err = write_mutable_memory(&cfg, "hello", true).unwrap_err();
        assert!(sym_err.to_string().contains("symlink"), "{sym_err:#}");

        // Over 256 KiB is rejected.
        cfg.instructions.memory_file = dir.join("ok.md");
        let huge = "a".repeat(MAX_MEMORY_WRITE_BYTES + 10);
        let size_err = write_mutable_memory(&cfg, &huge, false).unwrap_err();
        assert!(size_err.to_string().contains("limit"), "{size_err:#}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn independent_target_budget_vault_guard_and_symlink_refusal() {
        let dir = scratch_dir("target-independent");
        let vault = dir.join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let project_mem = dir.join("projects/demo/memory.md");

        // Independent target with empty `read_only` receives its full `max_chars` budget.
        let initial = inspect_memory_target(&project_mem, &[], 6_000, &vault).unwrap();
        assert!(initial.read_only.is_empty());
        assert_eq!(initial.target_file, project_mem);
        assert_eq!(initial.target_used_chars, 0);
        assert_eq!(initial.target_max_chars, 6_000);
        assert_eq!(initial.max_chars, 6_000);

        // Write and append to independent target with 0700 parent / 0600 file perms.
        let wrote = write_memory_target(
            &project_mem,
            &[],
            6_000,
            &vault,
            "## Architecture\n- Uses Rust",
            true,
        )
        .unwrap();
        assert!(wrote.changed);
        assert_eq!(wrote.target_max_chars, 6_000);
        assert_eq!(
            std::fs::metadata(project_mem.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&project_mem)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );

        let appended = append_memory_target(
            &project_mem,
            &[],
            6_000,
            &vault,
            "Zero new crates in Phase 2",
            true,
        )
        .unwrap();
        assert!(appended.changed);
        assert!(!appended.deduplicated);
        assert_eq!(
            std::fs::read_to_string(&project_mem).unwrap(),
            "## Architecture\n- Uses Rust\n- Zero new crates in Phase 2\n"
        );

        // Deduplicates on second append.
        let dup = append_memory_target(
            &project_mem,
            &[],
            6_000,
            &vault,
            "- Zero new crates in Phase 2",
            true,
        )
        .unwrap();
        assert!(!dup.changed);
        assert!(dup.deduplicated);

        // Budget enforcement on independent target reports exact excess.
        let budget_err =
            write_memory_target(&project_mem, &[], 20, &vault, &"x".repeat(25), true).unwrap_err();
        let err_msg = budget_err.to_string();
        assert!(
            err_msg.contains("exceeding memory_max_chars (20)"),
            "{err_msg}"
        );
        assert!(err_msg.contains("by 5 characters"), "{err_msg}");
        assert!(err_msg.contains("trim at least 5 chars"), "{err_msg}");

        // Budget enforcement with read-only source includes writable target breakdown.
        let ro_file = dir.join("ro.md");
        std::fs::write(&ro_file, "1234567890\n").unwrap();
        let combined_err = write_memory_target(
            &project_mem,
            std::slice::from_ref(&ro_file),
            20,
            &vault,
            &"y".repeat(15),
            true,
        )
        .unwrap_err();
        let combined_msg = combined_err.to_string();
        assert!(combined_msg.contains("writable target:"), "{combined_msg}");
        assert!(combined_msg.contains("by 7 characters"), "{combined_msg}");

        // `format_memory_budget` surfaces remaining headroom and triggers near-cap hint at >= 90%.
        assert_eq!(
            format_memory_budget(4_000, 6_000),
            "4000/6000 chars, 2000 remaining"
        );
        assert_eq!(
            format_memory_budget(5_399, 6_000),
            "5399/6000 chars, 601 remaining"
        );
        assert_eq!(
            format_memory_budget(5_400, 6_000),
            "5400/6000 chars, 600 remaining — near cap; prune stale bullets before updating"
        );
        assert_eq!(
            format_memory_budget(5_942, 6_000),
            "5942/6000 chars, 58 remaining — near cap; prune stale bullets before updating"
        );

        // Rejects target inside vault (directly and via symlink).
        let in_vault = vault.join("projects/demo/memory.md");
        let vault_err =
            write_memory_target(&in_vault, &[], 6_000, &vault, "nope", true).unwrap_err();
        assert!(
            vault_err.to_string().contains("instructions.vault"),
            "{vault_err:#}"
        );
        let vault_link = dir.join("vault-escape.md");
        std::os::unix::fs::symlink(vault.join("inside.md"), &vault_link).unwrap();
        let link_vault_err =
            write_memory_target(&vault_link, &[], 6_000, &vault, "nope", true).unwrap_err();
        assert!(
            link_vault_err.to_string().contains("instructions.vault"),
            "{link_vault_err:#}"
        );

        // Refuses writing through a symlink outside the vault (both existing and dangling).
        let real_outside = dir.join("real-proj.md");
        std::fs::write(&real_outside, "").unwrap();
        let sym_outside = dir.join("sym-proj.md");
        std::os::unix::fs::symlink(&real_outside, &sym_outside).unwrap();
        let sym_err =
            write_memory_target(&sym_outside, &[], 6_000, &vault, "nope", true).unwrap_err();
        assert!(sym_err.to_string().contains("symlink"), "{sym_err:#}");

        let dangling_sym = dir.join("dangling-proj.md");
        std::os::unix::fs::symlink(dir.join("does-not-exist.md"), &dangling_sym).unwrap();
        let dangling_err =
            write_memory_target(&dangling_sym, &[], 6_000, &vault, "nope", true).unwrap_err();
        assert!(
            dangling_err.to_string().contains("symlink"),
            "{dangling_err:#}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
