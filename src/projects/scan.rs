//! Marker-based Obsidian vault scanner with `(mtime_ns, len)` index cache,
//! deterministic `project_dir` resolution, visibility filtering, and doctor
//! diagnostics.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::config::{Config, normalize_lexical};
use crate::memory::atomic_write_0600;
use crate::projects::frontmatter::{
    MAX_FRONTMATTER_BYTES, ProjectFrontmatter, ProjectStatus, file_fingerprint, parse_frontmatter,
    slugify, starts_with_frontmatter, validate_slug, ymd_to_day_number,
};

const CACHE_SCHEMA_VERSION: u32 = 1;
const CACHE_FILENAME: &str = "projects_index_cache.json";
const SKIP_DIRS: &[&str] = &[".obsidian", ".trash", ".git", "Templates", "Journal"];

/// Summary metadata for a discovered Obsidian project hub note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProjectSummary {
    pub slug: String,
    pub title: String,
    pub status: ProjectStatus,
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<bool>,
    pub hub_path: PathBuf,
    pub hub_rel_path: String,
    pub project_dir: PathBuf,
    pub project_dir_rel: String,
    pub linear_project: Vec<String>,
    pub linear_issues: Vec<String>,
    pub repos: Vec<String>,
    pub paths: Vec<String>,
    pub expanded_paths: Vec<PathBuf>,
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
    pub fingerprint: (u64, u64),
    pub mtime_ms: i64,
}

impl ProjectSummary {
    /// Whether this project should appear in the default unscoped Active
    /// Projects Index for `today_ymd` (`YYYY-MM-DD`).
    ///
    /// - `Planning | Active` => `true`
    /// - `Archived` => `false`
    /// - `Done` => `true` if `pinned == true`, or if `completed_at` is a valid
    ///   `YYYY-MM-DD` within `done_visible_days` of `today_ymd`; `false` if
    ///   `completed_at` is missing or older than `done_visible_days`.
    pub fn is_visible_in_default_context(&self, today_ymd: &str, done_visible_days: u32) -> bool {
        match self.status {
            ProjectStatus::Planning | ProjectStatus::Active => true,
            ProjectStatus::Archived => false,
            ProjectStatus::Done => {
                if self.pinned {
                    return true;
                }
                let Some(completed) = self.completed_at.as_deref() else {
                    return false;
                };
                let (Some(today_days), Some(done_days)) =
                    (ymd_to_day_number(today_ymd), ymd_to_day_number(completed))
                else {
                    return false;
                };
                today_days.saturating_sub(done_days) <= i64::from(done_visible_days)
            }
        }
    }

    /// Whether this project should appear in the default Rofi project picker
    /// (`Planning | Active`).
    pub fn is_visible_in_rofi_default(&self) -> bool {
        matches!(self.status, ProjectStatus::Planning | ProjectStatus::Active)
    }
}

/// Duplicate slug reported by [`doctor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateSlugIssue {
    pub slug: String,
    pub hub_rel_paths: Vec<String>,
}

/// Frontmatter parse error reported by [`doctor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParseErrorIssue {
    pub rel_path: String,
    pub error: String,
}

/// Invalid frontmatter `folder:` value reported by [`doctor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderIssue {
    pub slug: String,
    pub hub_rel_path: String,
    pub folder: String,
    pub reason: String,
}

/// Orphaned `<state_dir>/projects/<slug>/` directory with no matching vault note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrphanedStateDir {
    pub slug: String,
    pub path: PathBuf,
}

/// Diagnostic report produced by [`doctor`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectDoctorReport {
    pub project_count: usize,
    pub duplicate_slugs: Vec<DuplicateSlugIssue>,
    pub parse_errors: Vec<ParseErrorIssue>,
    pub missing_completed_at: Vec<String>,
    pub invalid_folders: Vec<FolderIssue>,
    pub orphaned_state_dirs: Vec<OrphanedStateDir>,
    pub warnings: Vec<String>,
}

impl ProjectDoctorReport {
    pub fn is_clean(&self) -> bool {
        self.duplicate_slugs.is_empty()
            && self.parse_errors.is_empty()
            && self.missing_completed_at.is_empty()
            && self.invalid_folders.is_empty()
            && self.orphaned_state_dirs.is_empty()
            && self.warnings.is_empty()
    }
}

/// Cached per-file scan entry stored in `<state_dir>/projects_index_cache.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectCacheEntry {
    pub mtime_ns: u64,
    pub len: u64,
    pub is_project: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frontmatter: Option<ProjectFrontmatter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parse_error: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ProjectIndexCache {
    schema_version: u32,
    vault_root: String,
    entries: BTreeMap<String, ProjectCacheEntry>,
}

/// Internal result of a vault scan, including diagnostics and cache metrics.
#[derive(Debug, Clone, Default)]
pub(crate) struct VaultScanResult {
    pub projects: Vec<ProjectSummary>,
    pub duplicate_slugs: Vec<DuplicateSlugIssue>,
    pub parse_errors: Vec<ParseErrorIssue>,
    pub invalid_folders: Vec<FolderIssue>,
    pub missing_completed_at: Vec<String>,
    pub parsed_files: usize,
    pub cache_hits: usize,
}

unsafe extern "C" {
    fn tzset();
}

/// Format today's local date as `YYYY-MM-DD`.
pub fn local_today_ymd() -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        let now = libc::time(std::ptr::null_mut());
        tzset();
        !libc::localtime_r(&now, &mut tm).is_null()
    };
    if !ok {
        return "1970-01-01".to_string();
    }
    format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    )
}

/// Expand leading `~` or `~/` using `dirs::home_dir()`.
pub fn expand_tilde_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~"
        && let Some(home) = dirs::home_dir()
    {
        return home;
    }
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return normalize_lexical(&home.join(rest));
    }
    normalize_lexical(Path::new(trimmed))
}

/// Path to the vault index cache file inside `state_dir`.
pub fn index_cache_path(state_dir: &Path) -> PathBuf {
    state_dir.join(CACHE_FILENAME)
}

/// Scan `config.instructions.vault` for project hub notes using the persistent
/// `(mtime_ns, len)` cache in `<state_dir>/projects_index_cache.json`.
pub(crate) fn scan_vault(config: &Config, state_dir: &Path) -> Result<VaultScanResult> {
    let vault_cfg = &config.instructions.vault;
    if vault_cfg.as_os_str().is_empty() || !vault_cfg.exists() {
        return Ok(VaultScanResult::default());
    }
    let vault_root =
        std::fs::canonicalize(vault_cfg).unwrap_or_else(|_| normalize_lexical(vault_cfg));
    if !vault_root.is_dir() {
        return Ok(VaultScanResult::default());
    }
    let vault_key = vault_root.to_string_lossy().into_owned();

    let cache_path = index_cache_path(state_dir);
    let mut cache = load_cache(&cache_path, &vault_key);
    let mut seen_rel_paths = BTreeSet::new();
    let mut cache_dirty = false;
    let mut result = VaultScanResult::default();

    let mut md_files: Vec<(String, PathBuf, (u64, u64), i64)> = Vec::new();
    walk_vault_md(&vault_root, &vault_root, &mut md_files)?;
    md_files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut slug_to_paths: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for (rel_path, abs_path, fp, mtime_ms) in md_files {
        seen_rel_paths.insert(rel_path.clone());

        let entry = match cache.entries.get(&rel_path) {
            Some(cached) if cached.mtime_ns == fp.0 && cached.len == fp.1 => {
                result.cache_hits += 1;
                cached.clone()
            }
            _ => {
                result.parsed_files += 1;
                let fresh = inspect_markdown_file(&abs_path, fp);
                cache.entries.insert(rel_path.clone(), fresh.clone());
                cache_dirty = true;
                fresh
            }
        };

        if let Some(err) = &entry.parse_error {
            warn!(rel_path = %rel_path, error = %err, "ignoring malformed project frontmatter");
            result.parse_errors.push(ParseErrorIssue {
                rel_path: rel_path.clone(),
                error: err.clone(),
            });
            continue;
        }

        if !entry.is_project {
            continue;
        }
        let Some(fm) = entry.frontmatter else {
            continue;
        };

        let note_stem = abs_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_string();
        let title = fm
            .title
            .clone()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| note_stem.clone());

        let slug = match &fm.slug {
            Some(explicit) => {
                if let Err(err) = validate_slug(explicit) {
                    result.parse_errors.push(ParseErrorIssue {
                        rel_path: rel_path.clone(),
                        error: format!("invalid frontmatter slug: {err}"),
                    });
                    continue;
                }
                explicit.clone()
            }
            None => {
                let derived = slugify(&title);
                let derived = if derived.is_empty() {
                    slugify(&note_stem)
                } else {
                    derived
                };
                if let Err(err) = validate_slug(&derived) {
                    result.parse_errors.push(ParseErrorIssue {
                        rel_path: rel_path.clone(),
                        error: format!("could not derive valid slug from title {title:?}: {err}"),
                    });
                    continue;
                }
                derived
            }
        };

        slug_to_paths
            .entry(slug.clone())
            .or_default()
            .push(rel_path.clone());

        let (project_dir, folder_issue) = resolve_project_dir(
            &vault_root,
            &abs_path,
            &note_stem,
            fm.folder.as_deref(),
            &slug,
            &rel_path,
        );
        if let Some(issue) = folder_issue {
            result.invalid_folders.push(issue);
        }
        let project_dir_rel = path_to_vault_rel(&vault_root, &project_dir);

        if fm.status == ProjectStatus::Done && fm.completed_at.is_none() {
            result.missing_completed_at.push(slug.clone());
        }

        let expanded_paths = fm.paths.iter().map(|p| expand_tilde_path(p)).collect();

        result.projects.push(ProjectSummary {
            slug,
            title,
            status: fm.status,
            pinned: fm.pinned,
            completed_at: fm.completed_at,
            work: fm.work,
            hub_path: abs_path,
            hub_rel_path: rel_path,
            project_dir,
            project_dir_rel,
            linear_project: fm.linear_project,
            linear_issues: fm.linear_issues,
            repos: fm.repos,
            paths: fm.paths,
            expanded_paths,
            tags: fm.tags,
            aliases: fm.aliases,
            fingerprint: fp,
            mtime_ms,
        });
    }

    let before_len = cache.entries.len();
    cache.entries.retain(|k, _| seen_rel_paths.contains(k));
    if cache.entries.len() != before_len {
        cache_dirty = true;
    }

    if (cache_dirty || !cache_path.exists()) && !state_dir.as_os_str().is_empty() {
        cache.schema_version = CACHE_SCHEMA_VERSION;
        cache.vault_root = vault_key;
        if let Ok(bytes) = serde_json::to_vec(&cache)
            && let Err(err) = atomic_write_0600(&cache_path, &bytes)
        {
            warn!(path = %cache_path.display(), error = %err, "failed to persist projects index cache");
        }
    }

    for (slug, paths) in slug_to_paths {
        if paths.len() > 1 {
            result.duplicate_slugs.push(DuplicateSlugIssue {
                slug,
                hub_rel_paths: paths,
            });
        }
    }

    result.projects.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| a.status.sort_rank().cmp(&b.status.sort_rank()))
            .then_with(|| {
                a.title
                    .to_ascii_lowercase()
                    .cmp(&b.title.to_ascii_lowercase())
            })
            .then_with(|| a.slug.cmp(&b.slug))
            .then_with(|| a.hub_rel_path.cmp(&b.hub_rel_path))
    });

    Ok(result)
}

/// List all valid projects discovered in `config.instructions.vault`.
pub fn list_projects(config: &Config, state_dir: &Path) -> Result<Vec<ProjectSummary>> {
    Ok(scan_vault(config, state_dir)?.projects)
}

/// Look up a single project by immutable `slug`.
pub fn get_project(
    config: &Config,
    state_dir: &Path,
    slug: &str,
) -> Result<Option<ProjectSummary>> {
    validate_slug(slug)?;
    let scan = scan_vault(config, state_dir)?;
    Ok(scan.projects.into_iter().find(|p| p.slug == slug))
}

/// Run full project diagnostics: parse errors, duplicate slugs, missing
/// `completed_at` on `done` projects, invalid `folder:` escapes, and orphaned
/// `<state_dir>/projects/<slug>/` directories (never auto-deleting anything).
pub fn doctor(config: &Config, state_dir: &Path) -> Result<ProjectDoctorReport> {
    let scan = scan_vault(config, state_dir)?;
    let known_slugs: BTreeSet<String> = scan.projects.iter().map(|p| p.slug.clone()).collect();

    let mut orphaned_state_dirs = Vec::new();
    let projects_root = state_dir.join("projects");
    if let Ok(entries) = std::fs::read_dir(&projects_root) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if !known_slugs.contains(&name) {
                orphaned_state_dirs.push(OrphanedStateDir {
                    slug: name,
                    path: entry.path(),
                });
            }
        }
    }
    orphaned_state_dirs.sort_by(|a, b| a.slug.cmp(&b.slug));

    let mut warnings = Vec::new();
    for dup in &scan.duplicate_slugs {
        warnings.push(format!(
            "duplicate slug {:?} in {}",
            dup.slug,
            dup.hub_rel_paths.join(", ")
        ));
    }
    for err in &scan.parse_errors {
        warnings.push(format!("parse error in {}: {}", err.rel_path, err.error));
    }
    for slug in &scan.missing_completed_at {
        warnings.push(format!(
            "project {slug:?} has status=done without completed_at (hidden from default context)"
        ));
    }
    for folder in &scan.invalid_folders {
        warnings.push(format!(
            "project {:?} ({}) has invalid folder {:?}: {}",
            folder.slug, folder.hub_rel_path, folder.folder, folder.reason
        ));
    }
    for orphan in &orphaned_state_dirs {
        warnings.push(format!(
            "orphaned state dir {:?} at {} (no matching vault project note)",
            orphan.slug,
            orphan.path.display()
        ));
    }

    Ok(ProjectDoctorReport {
        project_count: scan.projects.len(),
        duplicate_slugs: scan.duplicate_slugs,
        parse_errors: scan.parse_errors,
        missing_completed_at: scan.missing_completed_at,
        invalid_folders: scan.invalid_folders,
        orphaned_state_dirs,
        warnings,
    })
}

/// Resolve deterministic `project_dir` for linked sub-pages:
/// 1. Frontmatter `folder` if set (canonicalized inside vault).
/// 2. `<note_parent>/<note_stem>/` if it exists (handles `Meetovo MCP.md` + `Meetovo MCP/`).
/// 3. `note_parent` if `note_parent != vault_root` and `note_parent.file_name() == note_stem` (`Projects/Foo/Foo.md`).
/// 4. Otherwise `<note_parent>/<note_stem>/` (created lazily when writing sub-pages).
pub(crate) fn resolve_project_dir(
    vault_root: &Path,
    hub_path: &Path,
    note_stem: &str,
    fm_folder: Option<&str>,
    slug: &str,
    hub_rel_path: &str,
) -> (PathBuf, Option<FolderIssue>) {
    let mut folder_issue = None;

    if let Some(raw_folder) = fm_folder.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = Path::new(raw_folder);
        if candidate.is_absolute() {
            folder_issue = Some(FolderIssue {
                slug: slug.to_string(),
                hub_rel_path: hub_rel_path.to_string(),
                folder: raw_folder.to_string(),
                reason: "folder must be vault-relative, not absolute".to_string(),
            });
        } else {
            let joined = normalize_lexical(&vault_root.join(candidate));
            if !joined.starts_with(vault_root) {
                folder_issue = Some(FolderIssue {
                    slug: slug.to_string(),
                    hub_rel_path: hub_rel_path.to_string(),
                    folder: raw_folder.to_string(),
                    reason: "folder escapes vault root".to_string(),
                });
            } else if joined.exists() {
                match std::fs::canonicalize(&joined) {
                    Ok(canon) if canon.starts_with(vault_root) => return (canon, None),
                    Ok(_) => {
                        folder_issue = Some(FolderIssue {
                            slug: slug.to_string(),
                            hub_rel_path: hub_rel_path.to_string(),
                            folder: raw_folder.to_string(),
                            reason: "folder resolves outside vault via symlink".to_string(),
                        });
                    }
                    Err(err) => {
                        folder_issue = Some(FolderIssue {
                            slug: slug.to_string(),
                            hub_rel_path: hub_rel_path.to_string(),
                            folder: raw_folder.to_string(),
                            reason: format!("cannot canonicalize folder: {err}"),
                        });
                    }
                }
            } else {
                return (joined, None);
            }
        }
    }

    let note_parent = hub_path.parent().unwrap_or(vault_root);
    let sibling_dir = note_parent.join(note_stem);

    // Rule 2: `<note_parent>/<note_stem>/` if it exists (non-symlink dir inside vault).
    if let Ok(meta) = std::fs::symlink_metadata(&sibling_dir)
        && !meta.file_type().is_symlink()
        && meta.is_dir()
    {
        return (sibling_dir, folder_issue);
    }

    // Rule 3: `note_parent` if `note_parent != vault_root` and `note_parent.file_name() == note_stem`.
    if note_parent != vault_root
        && note_parent
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n == note_stem)
    {
        return (note_parent.to_path_buf(), folder_issue);
    }

    // Rule 4: `<note_parent>/<note_stem>/` (created lazily when writing sub-pages).
    (sibling_dir, folder_issue)
}

fn path_to_vault_rel(vault_root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(vault_root).unwrap_or(path);
    let mut parts = Vec::new();
    for comp in rel.components() {
        let s = comp.as_os_str().to_string_lossy();
        if !s.is_empty() && s != "." {
            parts.push(s.into_owned());
        }
    }
    parts.join("/")
}

fn walk_vault_md(
    vault_root: &Path,
    dir: &Path,
    out: &mut Vec<(String, PathBuf, (u64, u64), i64)>,
) -> Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(err) => {
            warn!(dir = %dir.display(), error = %err, "skipping unreadable vault directory");
            return Ok(());
        }
    };

    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        // Never follow symlinks during vault walk.
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let path = entry.path();

        if ft.is_dir() {
            if SKIP_DIRS.contains(&name_str.as_ref()) {
                continue;
            }
            walk_vault_md(vault_root, &path, out)?;
        } else if ft.is_file() {
            let is_md = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("md"));
            if !is_md {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            let fp = file_fingerprint(&meta);
            let mtime_ms = meta
                .mtime()
                .saturating_mul(1_000)
                .saturating_add(meta.mtime_nsec() / 1_000_000);
            let rel_path = path_to_vault_rel(vault_root, &path);
            out.push((rel_path, path, fp, mtime_ms));
        }
    }

    Ok(())
}

fn inspect_markdown_file(path: &Path, fp: (u64, u64)) -> ProjectCacheEntry {
    let head = match read_head_bytes(path, MAX_FRONTMATTER_BYTES + 256) {
        Ok(bytes) => bytes,
        Err(err) => {
            return ProjectCacheEntry {
                mtime_ns: fp.0,
                len: fp.1,
                is_project: false,
                frontmatter: None,
                parse_error: Some(err.to_string()),
            };
        }
    };

    if !starts_with_frontmatter(&head) {
        return ProjectCacheEntry {
            mtime_ns: fp.0,
            len: fp.1,
            is_project: false,
            frontmatter: None,
            parse_error: None,
        };
    }

    let text = match std::str::from_utf8(&head) {
        Ok(s) => s,
        Err(e) if e.error_len().is_none() => {
            std::str::from_utf8(&head[..e.valid_up_to()]).unwrap_or("")
        }
        Err(_) => {
            return ProjectCacheEntry {
                mtime_ns: fp.0,
                len: fp.1,
                is_project: false,
                frontmatter: None,
                parse_error: Some("invalid UTF-8 in frontmatter".to_string()),
            };
        }
    };

    match parse_frontmatter(text) {
        Ok(Some(fm)) => ProjectCacheEntry {
            mtime_ns: fp.0,
            len: fp.1,
            is_project: fm.is_project,
            frontmatter: Some(fm),
            parse_error: None,
        },
        Ok(None) => ProjectCacheEntry {
            mtime_ns: fp.0,
            len: fp.1,
            is_project: false,
            frontmatter: None,
            parse_error: None,
        },
        Err(err) => ProjectCacheEntry {
            mtime_ns: fp.0,
            len: fp.1,
            is_project: false,
            frontmatter: None,
            parse_error: Some(err.to_string()),
        },
    }
}

fn read_head_bytes(path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    let mut buf = Vec::with_capacity(max_bytes.min(1024));
    file.by_ref()
        .take(max_bytes as u64)
        .read_to_end(&mut buf)
        .with_context(|| format!("reading {}", path.display()))?;
    Ok(buf)
}

fn load_cache(cache_path: &Path, expected_vault_root: &str) -> ProjectIndexCache {
    let Ok(bytes) = std::fs::read(cache_path) else {
        return ProjectIndexCache {
            schema_version: CACHE_SCHEMA_VERSION,
            vault_root: expected_vault_root.to_string(),
            entries: BTreeMap::new(),
        };
    };
    match serde_json::from_slice::<ProjectIndexCache>(&bytes) {
        Ok(cache)
            if cache.schema_version == CACHE_SCHEMA_VERSION
                && cache.vault_root == expected_vault_root =>
        {
            cache
        }
        _ => ProjectIndexCache {
            schema_version: CACHE_SCHEMA_VERSION,
            vault_root: expected_vault_root.to_string(),
            entries: BTreeMap::new(),
        },
    }
}
