//! Toolkit-agnostic viewer core shared between the Linux GTK4 viewer
//! (`hey-computer-viewer`) and the macOS native viewer bridge (`viewer-bridge`).
//!
//! Contains zero `gtk4` or `glib` dependencies (aside from the
//! `#[cfg(feature = "viewer")]` GTK dark-theme fallback in [`palette`]).

pub mod actions;
pub mod loader;
pub mod palette;
pub mod segments;
pub mod speaker;
pub mod stream;
pub mod voice;

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use subtle::ConstantTimeEq;

use crate::config::Config;
use crate::protocol::{ActiveThreadSummary, StatusNote, ThreadRunState, WidgetSpec};
use crate::store;

static TOKEN_FALLBACK_SEQ: AtomicU64 = AtomicU64::new(1);

/// Maximum local image file size served over `hc://local/...` (50 MiB).
pub const MAX_LOCAL_IMAGE_BYTES: u64 = 50 * 1024 * 1024;

pub fn generate_random_hex_token(num_bytes: usize) -> String {
    let mut buf = vec![0u8; num_bytes];
    let filled = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut buf))
        .is_ok();
    if !filled {
        let mut seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
            ^ (u64::from(std::process::id()) << 32)
            ^ TOKEN_FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed);
        for b in &mut buf {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            *b = (seed & 0xff) as u8;
        }
    }
    let mut hex = String::with_capacity(num_bytes * 2);
    for b in buf {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.ct_eq(b).into()
}

pub fn format_window_title(subtitle: &str) -> String {
    crate::copy::shared().window_title(subtitle)
}

/* --------------------------------------------------------------------------
Live Active-Thread Status Overlay & Live Streaming Turn Formatting
-------------------------------------------------------------------------- */

pub fn thread_run_state_as_str(state: ThreadRunState) -> &'static str {
    match state {
        ThreadRunState::NeedsAttention => "needs_attention",
        ThreadRunState::Running => "running",
        ThreadRunState::WaitingCoding => "waiting_coding",
        ThreadRunState::Queued => "queued",
    }
}

/// Overlay live daemon `ThreadRunState` onto SQLite-backed `ViewerHistoryFeed`
/// active threads so transient in-memory states like `waiting_coding` (which
/// intentionally keep SQLite `turns.status = 'running'`) appear accurately in
/// the History Drawer.
pub fn overlay_live_active_thread_statuses(
    feed: &mut loader::ViewerHistoryFeed,
    live: &[ActiveThreadSummary],
) {
    if feed.active_threads.is_empty() || live.is_empty() {
        return;
    }

    for entry in &mut feed.active_threads {
        let matched = live
            .iter()
            .find(|s| s.turn_id == entry.turn_id)
            .or_else(|| {
                if entry.status == "queued" {
                    None
                } else {
                    live.iter().find(|s| {
                        s.conversation_id == entry.conversation_id
                            && s.status != ThreadRunState::Queued
                    })
                }
            });

        let Some(summary) = matched else {
            continue;
        };

        entry.status = thread_run_state_as_str(summary.status).to_string();
        if let Some(ref latest) = summary.latest_status
            && !latest.trim().is_empty()
        {
            entry.latest_status = Some(latest.clone());
        }
        if summary.status == ThreadRunState::NeedsAttention {
            if summary.pending_question.is_some() {
                entry.pending_question = summary.pending_question.clone();
            }
        } else {
            entry.pending_question = None;
        }
    }

    feed.active_threads
        .sort_by_key(|entry| match entry.status.as_str() {
            "needs_attention" => 0u8,
            "running" | "waiting_coding" => 1u8,
            _ => 2u8,
        });
}

pub fn query_history_feed_with_live_status_transport(
    state_dir: Option<&Path>,
    transport: Option<&crate::transport::Transport>,
    query: &str,
    limit: usize,
) -> loader::ViewerHistoryFeed {
    let mut feed = loader::query_history_feed_with_transport(state_dir, transport, query, limit);
    if !feed.active_threads.is_empty() {
        let live = stream::query_live_active_threads_with_transport(transport);
        overlay_live_active_thread_statuses(&mut feed, &live);
    }
    feed
}

pub struct LiveCompletedTurnInput<'a> {
    pub id: u64,
    pub conversation_id: u64,
    pub prompt_for_ui: &'a str,
    pub hide_prompt: bool,
    pub markdown: &'a str,
    pub html: &'a str,
    pub segments: Option<&'a [segments::AnswerSegment]>,
    pub widgets: &'a [WidgetSpec],
    pub denied: &'a [String],
    pub profile: Option<&'a str>,
    pub project_slug: Option<&'a str>,
    pub status_notes: &'a [StatusNote],
    pub duration_ms: u64,
    pub created_at: &'a str,
    pub drop_cap: bool,
    pub is_morning_brief: bool,
    pub activated_day_plan_dates: &'a [String],
}

/// Resolve display text and prompt-box visibility for a live-streamed turn.
/// Synthetic/system prompts stay hidden both during optimistic streaming and
/// once appended to `active_thread`; genuine user prompts have internal UI
/// wrappers (e.g. `[Live Day Plan UI selections: …]`) stripped for display.
pub fn resolve_live_prompt_visibility(prompt: &str, explicit_hide: bool) -> (String, bool) {
    let is_synthetic = explicit_hide || loader::is_synthetic_system_prompt(prompt);
    if is_synthetic {
        return (prompt.to_string(), true);
    }
    let cleaned = loader::clean_display_prompt(prompt);
    let hide = cleaned.trim().is_empty();
    (cleaned, hide)
}

pub fn build_live_stream_start_payload(
    turn_id: Option<u64>,
    optimistic: bool,
    prompt_for_ui: &str,
    hide_prompt: bool,
    profile: Option<&str>,
    created_at: &str,
) -> Value {
    if optimistic {
        json!({
            "type": "stream_start",
            "optimistic": true,
            "prompt": prompt_for_ui,
            "hidePrompt": hide_prompt,
            "profile": profile.unwrap_or("default"),
            "createdAt": created_at,
        })
    } else {
        json!({
            "type": "stream_start",
            "id": turn_id,
            "turnId": turn_id,
            "prompt": prompt_for_ui,
            "hidePrompt": hide_prompt,
            "createdAt": created_at,
        })
    }
}

pub fn build_live_completed_turn(
    input: &LiveCompletedTurnInput<'_>,
) -> (loader::ViewerTurn, Value) {
    let word_count = input.markdown.split_whitespace().count();
    let reading_time = if word_count > 0 {
        format!("{} min read", word_count.div_ceil(210).max(1))
    } else {
        String::new()
    };
    let prof_str = input.profile.unwrap_or_default().to_string();
    let badge = if prof_str.is_empty() {
        "default".to_string()
    } else {
        prof_str.clone()
    };

    let viewer_turn = loader::ViewerTurn {
        id: input.id.to_string(),
        turn_id: Some(input.id),
        conversation_id: Some(input.conversation_id),
        prompt: input.prompt_for_ui.to_string(),
        hide_prompt: input.hide_prompt,
        badge: badge.clone(),
        profile: prof_str,
        lane: "thread".to_string(),
        origin: "typed".to_string(),
        status: "completed".to_string(),
        error_message: None,
        fail_reason: None,
        suppressed_token: None,
        schedule_id: None,
        schedule_name: None,
        project_slug: input.project_slug.map(ToString::to_string),
        created_at: input.created_at.to_string(),
        duration_ms: Some(input.duration_ms),
        reading_time,
        word_count,
        denied: input.denied.to_vec(),
        widgets: input.widgets.to_vec(),
        status_notes: input.status_notes.to_vec(),
        pending_question: None,
        tool_icons: Vec::new(),
        markdown: input.markdown.to_string(),
        html: input.html.to_string(),
        segments: input.segments.map(<[_]>::to_vec),
        is_morning_brief: input.is_morning_brief,
        drop_cap_hint: input.drop_cap,
        hidden: false,
    };

    let mut event = json!({
        "type": "stream_done",
        "id": input.id,
        "turnId": input.id,
        "conversationId": input.conversation_id,
        "prompt": input.prompt_for_ui,
        "hidePrompt": input.hide_prompt,
        "markdown": input.markdown,
        "html": input.html,
        "widgets": input.widgets,
        "denied": input.denied,
        "profile": input.profile,
        "projectSlug": input.project_slug,
        "statusNotes": input.status_notes,
        "badge": badge,
        "durationMs": input.duration_ms,
        "wordCount": word_count,
        "isMorningBrief": input.is_morning_brief,
        "createdAt": input.created_at,
        "activatedDayPlanDates": input.activated_day_plan_dates,
    });
    segments::insert_into(&mut event, input.segments);

    (viewer_turn, event)
}

/* --------------------------------------------------------------------------
Day Plan Interactive Prompt Formatters
-------------------------------------------------------------------------- */

pub fn local_now_ymd_hm() -> (String, u32, u32) {
    unsafe extern "C" {
        fn tzset();
    }
    let secs = store::unix_timestamp_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        tzset();
        !libc::localtime_r(&secs, &mut tm).is_null()
    };
    if !ok {
        return (store::local_today_ymd(), 0, 0);
    }
    let ymd = format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    );
    (
        ymd,
        u32::try_from(tm.tm_hour).unwrap_or(0),
        u32::try_from(tm.tm_min).unwrap_or(0),
    )
}

/* --------------------------------------------------------------------------
Shell HTML, Assets, Local Images, Profiles & Memory Snapshot Helpers
-------------------------------------------------------------------------- */

/// The theme color of a wallpaper, for the `style` of the page's root element.
pub fn palette_style(p: &palette::WallpaperPalette) -> String {
    let mut style = format!(
        "--primary-light: {}; --primary-dark: {};",
        p.primary_light, p.primary_dark
    );
    for (name, value) in p.material_roles() {
        style.push_str(&format!(" {name}: {value};"));
    }
    style
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_uri_component(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = hex_nibble(*bytes.get(i + 1)?)?;
            let lo = hex_nibble(*bytes.get(i + 2)?)?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn parse_hc_local_image_uri(uri: &str) -> Option<String> {
    let prefix = uri.get(..11)?;
    if !prefix.eq_ignore_ascii_case("hc://local/") {
        return None;
    }
    let rest = &uri[11..];
    if let Some((path_part, query)) = rest.split_once('?') {
        if path_part.is_empty() || path_part == "file" {
            for pair in query.split('&') {
                if let Some(encoded) = pair.strip_prefix("path=") {
                    return percent_decode_uri_component(encoded);
                }
            }
        }
        return None;
    }
    if rest.is_empty() {
        return None;
    }
    percent_decode_uri_component(rest)
}

pub fn local_image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        "avif" => Some("image/avif"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        _ => None,
    }
}

pub fn resolve_local_image_path(
    raw_target: &str,
    vault_dir: Option<&Path>,
    home_dir: Option<&Path>,
) -> Option<(PathBuf, &'static str)> {
    let trimmed = raw_target.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }

    let candidate: PathBuf = if trimmed
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("file://"))
    {
        let mut after_scheme = &trimmed[7..];
        if after_scheme
            .get(..10)
            .is_some_and(|p| p.eq_ignore_ascii_case("localhost/"))
        {
            after_scheme = &after_scheme[9..];
        }
        let no_frag = after_scheme.split('#').next().unwrap_or(after_scheme);
        let no_query = no_frag.split('?').next().unwrap_or(no_frag);
        let decoded = percent_decode_uri_component(no_query)?;
        if !decoded.starts_with('/') || decoded.contains('\0') {
            return None;
        }
        PathBuf::from(decoded)
    } else if let Some(after_tilde) = trimmed.strip_prefix("~/") {
        let home = home_dir?;
        let cleaned = after_tilde
            .split('#')
            .next()
            .unwrap_or(after_tilde)
            .split('?')
            .next()
            .unwrap_or(after_tilde);
        let lit = home.join(after_tilde);
        if lit.exists() {
            lit
        } else {
            let clean_path = home.join(cleaned);
            if clean_path.exists() {
                clean_path
            } else if let Some(decoded) = percent_decode_uri_component(cleaned)
                && !decoded.contains('\0')
            {
                home.join(decoded)
            } else {
                clean_path
            }
        }
    } else if trimmed.starts_with('/') {
        let cleaned = trimmed
            .split('#')
            .next()
            .unwrap_or(trimmed)
            .split('?')
            .next()
            .unwrap_or(trimmed);
        let lit = PathBuf::from(trimmed);
        if lit.exists() {
            lit
        } else {
            let clean_path = PathBuf::from(cleaned);
            if clean_path.exists() {
                clean_path
            } else if let Some(decoded) = percent_decode_uri_component(cleaned)
                && decoded.starts_with('/')
                && !decoded.contains('\0')
            {
                PathBuf::from(decoded)
            } else {
                clean_path
            }
        }
    } else {
        let cleaned = trimmed
            .split('#')
            .next()
            .unwrap_or(trimmed)
            .split('?')
            .next()
            .unwrap_or(trimmed);
        let base_dir: PathBuf = match vault_dir {
            Some(v) => v.to_path_buf(),
            None => std::env::current_dir().ok()?,
        };
        let base_norm = actions::normalize_lexical(&base_dir);
        let joined = actions::normalize_lexical(&base_norm.join(cleaned));
        let resolved_rel = if joined.exists() {
            joined
        } else if let Some(decoded) = percent_decode_uri_component(cleaned)
            && !decoded.contains('\0')
        {
            actions::normalize_lexical(&base_norm.join(decoded))
        } else {
            joined
        };
        if !resolved_rel.starts_with(&base_norm) {
            return None;
        }
        resolved_rel
    };

    // Enforce image extension on the requested path before resolving symlinks.
    let _ = local_image_mime(&candidate)?;

    let canonical = std::fs::canonicalize(&candidate).ok()?;
    // Re-check extension on canonical target to block symlinks to non-images
    // (e.g., `evil.png -> /etc/passwd`).
    let mime = local_image_mime(&canonical)?;

    let meta = std::fs::metadata(&canonical).ok()?;
    if !meta.is_file() || meta.len() > MAX_LOCAL_IMAGE_BYTES {
        return None;
    }

    Some((canonical, mime))
}

pub fn safe_join_asset(base: &Path, rel: &str) -> Option<PathBuf> {
    let rel_path = Path::new(rel);
    let mut out = base.to_path_buf();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

pub fn build_available_profiles(config: &Config) -> Vec<String> {
    let mut out = Vec::new();
    for preferred in ["fast", "deep", "carbon"] {
        if config.profiles.contains_key(preferred) && !preferred.starts_with("notify-") {
            out.push(preferred.to_string());
        }
    }
    for name in config.profiles.keys() {
        if name != "default" && !name.starts_with("notify-") && !out.contains(name) {
            out.push(name.clone());
        }
    }
    out
}

pub fn build_profile_thinking_labels(config: &Config) -> BTreeMap<String, String> {
    let mut labels = BTreeMap::new();
    for (name, profile) in &config.profiles {
        if let Some(label) = profile
            .thinking_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            labels.insert(name.clone(), label.to_string());
        }
    }
    let thinking = &crate::copy::shared().thinking;
    labels
        .entry("carbon".to_string())
        .or_insert_with(|| thinking.carbon.clone());
    labels
        .entry("deep".to_string())
        .or_insert_with(|| thinking.deep.clone());
    labels
}

pub fn resolve_assets_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("HC_VIEWER_ASSETS_DIR")
        && !env_dir.is_empty()
    {
        let p = PathBuf::from(env_dir);
        if p.is_dir() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let installed = exe_dir.join("../share/hey-computer/assets");
        if installed.is_dir() {
            return installed;
        }
    }
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/assets"))
}

pub fn escape_json_for_inline_script(json_str: &str) -> String {
    let mut out = String::with_capacity(json_str.len());
    let mut last = 0usize;
    for (idx, ch) in json_str.char_indices() {
        let replacement = match ch {
            '<' => "\\u003c",
            '>' => "\\u003e",
            '\u{2028}' => "\\u2028",
            '\u{2029}' => "\\u2029",
            _ => continue,
        };
        out.push_str(&json_str[last..idx]);
        out.push_str(replacement);
        last = idx + ch.len_utf8();
    }
    out.push_str(&json_str[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Profile;
    use crate::protocol::{PendingQuestion, QuestionKind};

    #[test]
    fn local_image_uri_and_asset_path_checks_block_traversal_and_non_images() {
        assert_eq!(
            parse_hc_local_image_uri("hc://local/file?path=%2Ftmp%2Fmy%20chart.png").as_deref(),
            Some("/tmp/my chart.png")
        );
        assert!(parse_hc_local_image_uri("hc://app/viewer.css").is_none());

        let base = Path::new("/tmp/hc-assets");
        assert_eq!(
            safe_join_asset(base, "fonts/Euler-Math.otf").as_deref(),
            Some(Path::new("/tmp/hc-assets/fonts/Euler-Math.otf"))
        );
        assert!(safe_join_asset(base, "../Cargo.toml").is_none());
        assert!(safe_join_asset(base, "/etc/passwd").is_none());

        let dir = std::env::temp_dir().join(format!(
            "hc-viewer-core-img-{}-{}",
            std::process::id(),
            TOKEN_FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let vault = dir.join("vault");
        let att = vault.join("attachments");
        std::fs::create_dir_all(&att).unwrap();
        let img = att.join("shot.png");
        std::fs::write(&img, b"\x89PNG\r\n\x1a\n").unwrap();
        let txt = dir.join("secret.txt");
        std::fs::write(&txt, b"nope").unwrap();
        let evil_link = att.join("evil.png");
        std::os::unix::fs::symlink(&txt, &evil_link).unwrap();

        let (resolved, mime) =
            resolve_local_image_path("attachments/shot.png", Some(&vault), Some(&dir))
                .expect("valid vault image");
        assert_eq!(mime, "image/png");
        assert_eq!(resolved, std::fs::canonicalize(&img).unwrap());
        assert!(
            resolve_local_image_path(evil_link.to_str().unwrap(), Some(&vault), Some(&dir))
                .is_none()
        );
        assert!(resolve_local_image_path("../secret.txt", Some(&vault), Some(&dir)).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn formats_profiles_inline_json_and_live_overlay() {
        let mut cfg = Config::default();
        cfg.profiles.insert("fast".to_string(), Profile::default());
        cfg.profiles
            .insert("notify-email".to_string(), Profile::default());
        let custom = Profile {
            thinking_label: Some("Analyzing...".to_string()),
            ..Default::default()
        };
        cfg.profiles.insert("research".to_string(), custom);

        let profiles = build_available_profiles(&cfg);
        assert!(profiles.contains(&"fast".to_string()));
        assert!(profiles.contains(&"research".to_string()));
        assert!(!profiles.contains(&"notify-email".to_string()));

        let labels = build_profile_thinking_labels(&cfg);
        assert_eq!(
            labels.get("research").map(String::as_str),
            Some("Analyzing...")
        );
        assert_eq!(
            labels.get("deep").map(String::as_str),
            Some("Pondering hard…")
        );
        assert_eq!(
            labels.get("carbon").map(String::as_str),
            Some("Diving deep into this rabbit hole…")
        );
        assert_eq!(format_window_title(""), "Hey Computer");
        assert_eq!(format_window_title("Hey Computer"), "Hey Computer");
        assert_eq!(
            format_window_title("Morning Brief"),
            "Hey Computer — Morning Brief"
        );

        let escaped = escape_json_for_inline_script(r#"{"x":"</script>\u2028"}"#);
        assert!(!escaped.contains("</script>"));
        assert!(escaped.contains("\\u003c/script\\u003e"));

        let mut feed = loader::ViewerHistoryFeed {
            active_threads: vec![
                loader::ViewerActiveThread {
                    id: "turn-10".to_string(),
                    turn_id: 10,
                    conversation_id: 10,
                    lane: "thread".to_string(),
                    status: "running".to_string(),
                    profile: "deep".to_string(),
                    project_slug: None,
                    elapsed_secs: 5,
                    title: "Coding task".to_string(),
                    request: "Fix bug".to_string(),
                    latest_status: None,
                    pending_question: None,
                    created_at: "2026-12-21 10:00".to_string(),
                    is_stt: false,
                },
                loader::ViewerActiveThread {
                    id: "turn-11".to_string(),
                    turn_id: 11,
                    conversation_id: 11,
                    lane: "thread".to_string(),
                    status: "running".to_string(),
                    profile: "fast".to_string(),
                    project_slug: None,
                    elapsed_secs: 2,
                    title: "Question task".to_string(),
                    request: "Deploy?".to_string(),
                    latest_status: None,
                    pending_question: None,
                    created_at: "2026-12-21 10:01".to_string(),
                    is_stt: false,
                },
            ],
            items: Vec::new(),
            problem: None,
        };
        let live = vec![
            ActiveThreadSummary {
                turn_id: 10,
                conversation_id: 10,
                status: ThreadRunState::WaitingCoding,
                latest_status: Some("Waiting on coding session".to_string()),
                pending_question: None,
                profile: Some("deep".to_string()),
                project_slug: None,
                title: "Coding task".to_string(),
                elapsed_secs: 6.0,
                queued_followups: 0,
            },
            ActiveThreadSummary {
                turn_id: 11,
                conversation_id: 11,
                status: ThreadRunState::NeedsAttention,
                latest_status: None,
                pending_question: Some(PendingQuestion {
                    question: "Proceed?".to_string(),
                    kind: QuestionKind::YesNo,
                    asked_at_ms: 1000,
                }),
                profile: Some("fast".to_string()),
                project_slug: None,
                title: "Question task".to_string(),
                elapsed_secs: 3.0,
                queued_followups: 0,
            },
        ];
        overlay_live_active_thread_statuses(&mut feed, &live);
        assert_eq!(feed.active_threads[0].turn_id, 11);
        assert_eq!(feed.active_threads[0].status, "needs_attention");
        assert_eq!(feed.active_threads[1].turn_id, 10);
        assert_eq!(feed.active_threads[1].status, "waiting_coding");

        let (turn, ev) = build_live_completed_turn(&LiveCompletedTurnInput {
            id: 42,
            conversation_id: 40,
            prompt_for_ui: "Hello",
            hide_prompt: false,
            markdown: "World",
            html: "<p>World</p>",
            segments: None,
            widgets: &[],
            denied: &[],
            profile: Some("fast"),
            project_slug: None,
            status_notes: &[],
            duration_ms: 120,
            created_at: "2026-12-21 12:00",
            drop_cap: false,
            is_morning_brief: true,
            activated_day_plan_dates: &[],
        });
        assert!(turn.is_morning_brief);
        assert_eq!(ev["isMorningBrief"], true);
        assert_eq!(ev["wordCount"], 1);
        assert!(ev.get("segments").is_none());
        assert_eq!(turn.turn_id, Some(42));
        assert_eq!(turn.badge, "fast");
        assert_eq!(ev["type"], "stream_done");
        assert_eq!(ev["turnId"], 42);
    }
}
