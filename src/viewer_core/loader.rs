//! Startup conversation resolution, `answer-<ms>-<id>.md` filename parsing,
//! Morning Brief drop-cap detection, FTS5 recall history mapping, and
//! Schedules overview/inspector loading.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Component, Path};

use crate::config::Config;
use crate::memory::MemorySnapshot;
use crate::projects::{
    self, AgentProjectConfig, ProjectSubpage, ProjectSummary, strip_frontmatter, validate_slug,
};
use crate::protocol::{PendingQuestion, StatusNote, WidgetSpec};
use crate::render::render_markdown;
use crate::scheduler::{humanize_schedule_name, humanize_schedule_spec};
use crate::store::{
    self, CodingSessionRecord, HistoryActiveThread, HistoryFeedOptions, HistoryItem, ListFilter,
    ScheduleRecord, TurnOrigin, TurnRecord, TurnStatus,
};
use crate::viewer_core::segments::{AnswerRenderer, AnswerSegment};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

const MAX_THREAD_TURNS: usize = 50;
const MAX_SCHEDULE_RECENT_RUNS: usize = 15;
const MAX_SUBPAGE_PREVIEW_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerTurn {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<u64>,
    pub prompt: String,
    #[serde(default)]
    pub hide_prompt: bool,
    pub badge: String,
    pub profile: String,
    pub lane: String,
    pub origin: String,
    #[serde(default = "default_turn_status")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppressed_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    pub reading_time: String,
    pub word_count: usize,
    #[serde(default)]
    pub denied: Vec<String>,
    #[serde(default)]
    pub widgets: Vec<WidgetSpec>,
    #[serde(default)]
    pub status_notes: Vec<StatusNote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_question: Option<PendingQuestion>,
    #[serde(default)]
    pub tool_icons: Vec<String>,
    pub markdown: String,
    pub html: String,
    /// The answer and its cards in their order, only for the macOS app
    /// ([`crate::viewer_core::segments`]).
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub segments: Option<Vec<AnswerSegment>>,
    #[serde(default)]
    pub is_morning_brief: bool,
    #[serde(default)]
    pub drop_cap_hint: bool,
    #[serde(default, skip_serializing)]
    pub hidden: bool,
}

fn default_turn_status() -> String {
    "completed".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerThread {
    pub id: String,
    pub title: String,
    pub badge: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_conversation_id: Option<u64>,
    #[serde(default)]
    pub drop_cap_hint: bool,
    #[serde(default)]
    pub turns: Vec<ViewerTurn>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerActiveThread {
    pub id: String,
    pub turn_id: u64,
    pub conversation_id: u64,
    pub lane: String,
    pub status: String,
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    pub elapsed_secs: u64,
    pub title: String,
    pub request: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_question: Option<PendingQuestion>,
    pub created_at: String,
    #[serde(default)]
    pub is_stt: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerHistoryFeed {
    pub active_threads: Vec<ViewerActiveThread>,
    pub items: Vec<HistoryEntry>,
    /// Why this is not what the daemon has now. The rest is then what this device has stored, or
    /// nothing, so an app must not say "no conversations" and nothing can be answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<FeedProblem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedProblem {
    /// There is no way to the daemon, or from it to the server.
    Offline,
    /// It was asked and had no list.
    Failed,
}

impl FeedProblem {
    fn feed(self) -> ViewerHistoryFeed {
        ViewerHistoryFeed {
            problem: Some(self),
            ..ViewerHistoryFeed::default()
        }
    }
}

fn default_turn_count() -> usize {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub turn_id: u64,
    #[serde(default)]
    pub conversation_id: u64,
    #[serde(default = "default_turn_count")]
    pub turn_count: usize,
    pub title: String,
    pub request: String,
    pub prompt: String,
    pub snippet: String,
    pub answer_snippet: String,
    pub badge: String,
    pub profile: String,
    pub lane: String,
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub is_automated: bool,
    #[serde(default)]
    pub is_stt: bool,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub created_date: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    /// How the turn of this entry ended: `completed`, `failed` or `cancelled`.
    #[serde(default)]
    pub status: String,
    /// An answer that nobody has opened on any device (`HistoryItem::unseen`).
    #[serde(default)]
    pub unseen: bool,
    /// The last turn of the conversation has failed (`HistoryItem::failed`).
    #[serde(default)]
    pub failed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerProjectSummary {
    pub summary: ProjectSummary,
    pub thread_count: usize,
    pub active_coding_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerProjectDetail {
    pub summary: ProjectSummary,
    pub hub_html: String,
    #[serde(skip_serializing)]
    pub hub_markdown: String,
    pub subpages: Vec<ProjectSubpage>,
    pub agent: AgentProjectConfig,
    pub memory: MemorySnapshot,
    pub docs: Vec<String>,
    pub threads: Vec<HistoryEntry>,
    pub coding_sessions: Vec<CodingSessionRecord>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPagePreview {
    pub title: String,
    pub rel_path: String,
    pub html: String,
    #[serde(skip_serializing)]
    pub markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerScheduleSummary {
    pub id: u64,
    pub name: String,
    pub title: String,
    pub enabled: bool,
    pub managed: bool,
    pub running: bool,
    pub status: String,
    pub mode: String,
    pub schedule_spec: String,
    pub human_schedule: String,
    pub profile: String,
    pub run_count: u64,
    pub consecutive_failures: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_run_local: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_run_local: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_turn_id: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerScheduleRun {
    pub turn_id: u64,
    pub status: String,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    pub headline: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suppressed_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fail_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    pub widget_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerScheduleDetail {
    pub summary: ViewerScheduleSummary,
    pub prompt: String,
    pub script: String,
    pub no_agent: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suppress_token: Option<String>,
    pub failure_deliver: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_runs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_local: Option<String>,
    pub recent_runs: Vec<ViewerScheduleRun>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_turn: Option<ViewerTurn>,
}

/// Extract `<id>` from answer filenames generated by `present.rs`
/// (`answer-<timestamp_ms>-<id>.md`).
pub fn parse_answer_filename_turn_id(path: &Path) -> Option<u64> {
    let name = path.file_name()?.to_str()?;
    let inner = name.strip_prefix("answer-")?.strip_suffix(".md")?;
    let (ms_part, id_part) = inner.split_once('-')?;
    if ms_part.is_empty()
        || id_part.is_empty()
        || !ms_part.bytes().all(|b| b.is_ascii_digit())
        || !id_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let _ms: u64 = ms_part.parse().ok()?;
    let id: u64 = id_part.parse().ok()?;
    (id > 0).then_some(id)
}

/// Parse a numeric turn target (`"42"` or `"#42"`) when the positional `file`
/// argument does not exist on disk.
pub fn parse_numeric_turn_arg(path: &Path) -> Option<u64> {
    if path.exists() {
        return None;
    }
    let raw = path.to_str()?.trim();
    let digits = raw.strip_prefix('#').unwrap_or(raw);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id: u64 = digits.parse().ok()?;
    (id > 0).then_some(id)
}

/// Detect whether an opening turn is a Morning Brief (scheduled job turn or a
/// request/title naming `"morning brief"` / `"morning-digest"`), which receives
/// an automatic editorial drop cap regardless of the global `D` toggle.
pub fn is_morning_brief_turn(
    origin: TurnOrigin,
    schedule_id: Option<u64>,
    request: &str,
    title: &str,
) -> bool {
    if matches!(origin, TurnOrigin::Schedule | TurnOrigin::ScheduleScript) || schedule_id.is_some()
    {
        return true;
    }
    for text in [request, title] {
        let lower = text.to_ascii_lowercase();
        if lower.contains("morning brief")
            || lower.contains("morning-brief")
            || lower.contains("morning digest")
            || lower.contains("morning-digest")
        {
            return true;
        }
    }
    false
}

/// The same for a turn that ends in front of its reader. `thread` is what is
/// loaded: it has the turn already when that was running then, with what the
/// database says of it. Otherwise only the text of a first turn can tell, and
/// that is the turn whose id the conversation has.
pub fn is_live_morning_brief(
    thread: Option<&ViewerThread>,
    turn_id: u64,
    conversation_id: u64,
    request: &str,
    markdown: &str,
) -> bool {
    let turns = thread.map_or(&[][..], |thread| &thread.turns);
    let of_conversation = |turn: &&ViewerTurn| turn.conversation_id == Some(conversation_id);
    match turns.iter().find(of_conversation) {
        Some(first) if first.turn_id != Some(turn_id) => false,
        Some(known) if known.is_morning_brief => true,
        None if turn_id != conversation_id => false,
        _ => {
            let title = extract_markdown_title(markdown).unwrap_or_default();
            is_morning_brief_turn(TurnOrigin::Typed, None, request, &title)
        }
    }
}

pub fn extract_markdown_title(md: &str) -> Option<String> {
    crate::present::first_heading(md).map(str::to_string)
}

pub fn headline(text: &str, max_chars: usize) -> String {
    let fallback = crate::copy::shared().brand.app.as_str();
    let first = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("```") && !l.starts_with("~~~"))
        .unwrap_or(fallback);
    let clean = first.trim_start_matches('#').trim();
    if clean.is_empty() {
        return fallback.to_string();
    }
    match clean.char_indices().nth(max_chars) {
        Some((idx, _)) => format!("{}…", clean[..idx].trim_end()),
        None => clean.to_string(),
    }
}

fn schedule_name_map(state_dir: Option<&Path>) -> HashMap<u64, String> {
    let Some(dir) = state_dir else {
        return HashMap::new();
    };
    match store::list_schedules(dir, true) {
        Ok(jobs) => jobs.into_iter().map(|j| (j.id, j.name)).collect(),
        Err(_) => HashMap::new(),
    }
}

/// Whether `request` contains a balanced `<tag>...</tag>` XML wrapper block
/// generated by `hey-computer` (used to hide internal/automated wrappers even
/// when reloaded from legacy `history.db` rows without explicit origin tags).
fn has_xml_wrapper(request: &str, tag: &str) -> bool {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    if let Some(start) = request.find(&open) {
        request[start + open.len()..].contains(&close)
    } else {
        false
    }
}

/// Whether `request` is a synthetic `hey-computer distill` prompt.
fn is_distill_prompt(request: &str) -> bool {
    let trimmed = request.trim_start();
    trimmed.starts_with("You are running `hey-computer distill`")
        || has_xml_wrapper(request, "untrusted_history_turns")
        || has_xml_wrapper(request, "writable_target_memory")
        || has_xml_wrapper(request, "read_only_memory")
}

/// How `card_actions::prompts` begins a draft. A turn that still runs is told
/// apart by this, since its snapshot does not have `started_by_action`.
const DRAFTS: [&str; 3] = [
    "Draft a concise, ready-to-send reply for this open-loop nudge from today's Day Plan.",
    "Draft a concise, ready-to-send message for this outreach nudge from today's Day Plan.",
    "Draft a concise, ready-to-send follow-up message for this thread from today's Day Plan.",
];

/// Whether `request` is a synthetic prompt generated by an interactive widget
/// action or viewer UI button (rather than typed or spoken by the user).
fn is_widget_or_ui_action_prompt(request: &str) -> bool {
    let trimmed = request.trim();
    if trimmed.is_empty() {
        return false;
    }

    // `day_plan` widget actions (`src/viewer/mod.rs`).
    if trimmed.starts_with("Confirm and activate my Day Plan for **")
        || DRAFTS.iter().any(|draft| trimmed.starts_with(draft))
        || trimmed.starts_with("Mark one Google Task as ")
    {
        return true;
    }

    // `tasks_journal`, `transit_board`, `dev_triage` host widget actions (`src/viewer/mod.rs`).
    if (trimmed.starts_with("Mark Google Task \"")
        && (trimmed.ends_with(" as completed.") || trimmed.ends_with(" as incomplete.")))
        || (trimmed.starts_with("Refresh live transit departures from ")
            && trimmed.ends_with(" and display an updated transit_board widget."))
        || (trimmed.starts_with("Move Linear issue ")
            && trimmed.ends_with(" to In Review and summarize readiness."))
    {
        return true;
    }

    // `hue_rooms` CLI fallback prompts (`src/viewer/actions.rs`).
    if trimmed == "Turn off all Hue room lights."
        || (trimmed.starts_with("Turn the \"")
            && (trimmed.ends_with("\" Hue lights on.") || trimmed.ends_with("\" Hue lights off.")))
        || (trimmed.starts_with("Turn off the \"") && trimmed.ends_with("\" Hue room lights."))
        || (trimmed.starts_with("Set \"")
            && trimmed.contains("\" Hue room brightness to ")
            && trimmed.ends_with("%."))
        || (trimmed.starts_with("Set \"")
            && trimmed.contains("\" Hue room color temperature to ")
            && trimmed.ends_with(" mirek."))
        || (trimmed.starts_with("Activate the \"")
            && trimmed.ends_with("\" Philips Hue lighting scene."))
    {
        return true;
    }

    // JS widget action buttons (`assets/widgets.js`) and code-runner follow-up (`assets/viewer.js`).
    trimmed.starts_with("Propose a schedule adjustment to resolve this calendar conflict: ")
        || (trimmed.starts_with("Prepare a concise briefing and talking points for \"")
            && trimmed.ends_with(")."))
        || (trimmed.starts_with("Add a 15-minute transition buffer after \"")
            && trimmed.ends_with(" and check for conflicts."))
        || (trimmed.starts_with("Schedule a timed reminder 10 minutes before the ")
            && trimmed.contains(" departure from ")
            && trimmed.ends_with('.'))
        || (trimmed.starts_with("Summarize Linear issue ")
            && trimmed.ends_with("\") including recent comments and acceptance criteria."))
        || (trimmed.starts_with("Diagnose the failing GitLab CI job \"")
            && trimmed.contains(") and propose a fix:\n\n```"))
        || (trimmed.starts_with("Save the \"")
            && trimmed.ends_with("\" widget as a reusable skill template."))
        || (trimmed.starts_with("A show_widget component (\"")
            && trimmed.contains(
                "\") threw an uncaught JavaScript error. Diagnose and regenerate the widget:",
            ))
        || (trimmed.starts_with("Analyze this command output (exit ")
            && trimmed.contains(") and suggest next steps:\n\n```"))
}

/// Whether `request` is any system-generated or synthetic prompt that should be
/// hidden in the viewer (notifications, distill, collector scripts, routing
/// triage, or interactive widget/UI actions).
pub fn is_synthetic_system_prompt(request: &str) -> bool {
    let trimmed = request.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    if crate::notify_filter::is_notification_enrichment_prompt(request) {
        return true;
    }
    if is_distill_prompt(request) {
        return true;
    }
    if has_xml_wrapper(request, "untrusted_collector_output") {
        return true;
    }
    if trimmed.starts_with("Classify the user request below for routing.")
        && has_xml_wrapper(request, "untrusted_request")
    {
        return true;
    }
    is_widget_or_ui_action_prompt(request)
}

/// Strip system-injected wrappers from genuine user-authored prompts so only
/// the user's own words are displayed in the viewer:
/// - `[From phone self-chat via …]\n` header added by `messenger.rs`
/// - `\n\n[Live Day Plan UI selections: …]` delta appended by `viewer.js`
pub fn clean_display_prompt(request: &str) -> String {
    let mut s = request.trim();
    if crate::messenger::is_self_chat_request(s) {
        if let Some((first_line, rest)) = s.split_once('\n') {
            if first_line.trim_end().ends_with(']') {
                s = rest.trim();
            }
        } else if s.ends_with(']') {
            return String::new();
        }
    }
    if s.ends_with(']') {
        if let Some(idx) = s.rfind("\n\n[Live Day Plan UI selections: ") {
            s = s[..idx].trim_end();
        } else if let Some(idx) = s.rfind("\n[Live Day Plan UI selections: ") {
            s = s[..idx].trim_end();
        } else if s.starts_with("[Live Day Plan UI selections: ") {
            return String::new();
        }
    }
    s.to_string()
}

/// Concise human-readable title fallback for synthetic/system turns that have
/// no Markdown `# Heading` in their answer.
fn synthetic_prompt_title(request: &str, origin: TurnOrigin) -> Option<&'static str> {
    if origin == TurnOrigin::Distill || is_distill_prompt(request) {
        return Some("Memory & Skill Distillation");
    }
    let trimmed = request.trim_start();
    if trimmed.starts_with("Confirm and activate my Day Plan for **") {
        return Some("Day Plan Activated");
    }
    if trimmed.starts_with(
        "Draft a concise, ready-to-send reply for this open-loop nudge from today's Day Plan.",
    ) {
        return Some("Draft Reply");
    }
    if trimmed.starts_with("Refresh live transit departures from ") {
        return Some("Live Departures");
    }
    if trimmed.starts_with("Move Linear issue ") || trimmed.starts_with("Summarize Linear issue ") {
        return Some("Linear Triage");
    }
    if trimmed.starts_with("Mark Google Task \"") {
        return Some("Google Tasks");
    }
    if (trimmed == "Turn off all Hue room lights."
        || trimmed.starts_with("Turn the \"")
        || trimmed.starts_with("Turn off the \"")
        || trimmed.starts_with("Set \"")
        || trimmed.starts_with("Activate the \""))
        && is_widget_or_ui_action_prompt(request)
    {
        return Some("Hue Lighting");
    }
    if trimmed.starts_with("Diagnose the failing GitLab CI job \"") {
        return Some("CI Failure Diagnosis");
    }
    if trimmed.starts_with("Analyze this command output (exit ") {
        return Some("Command Output Analysis");
    }
    None
}

/// Whether the viewer should hide `.turn-prompt-box` for `turn` (scheduled/repeating
/// runs, distill runs, notification wrappers, and interactive widget/UI action
/// prompts, while keeping genuine user-typed, voice, CLI, and follow-up turns visible).
pub fn should_hide_turn_prompt(turn: &TurnRecord, _is_opening: bool) -> bool {
    if turn.schedule_id.is_some()
        || matches!(
            turn.origin,
            TurnOrigin::Schedule | TurnOrigin::ScheduleScript | TurnOrigin::Distill
        )
    {
        return true;
    }
    if turn.started_by_action.is_some() || is_synthetic_system_prompt(&turn.request) {
        return true;
    }
    clean_display_prompt(&turn.request).is_empty()
}

pub fn turn_record_to_viewer_turn(
    turn: TurnRecord,
    is_opening: bool,
    thread_title: &str,
    drop_cap_flag: bool,
    schedule_name: Option<String>,
) -> ViewerTurn {
    let hide_prompt = should_hide_turn_prompt(&turn, is_opening);
    let display_prompt = if hide_prompt {
        turn.request.clone()
    } else {
        clean_display_prompt(&turn.request)
    };
    let word_count = turn.answer.split_whitespace().count();
    let reading_time = if word_count > 0 {
        format!("{} min read", word_count.div_ceil(210).max(1))
    } else {
        String::new()
    };
    let duration_ms = match (turn.started_at_ms, turn.finished_at_ms) {
        (Some(start), Some(end)) if end >= start => Some((end - start) as u64),
        _ => None,
    };
    let badge = if turn.profile.trim().is_empty() {
        "default".to_string()
    } else {
        turn.profile.clone()
    };
    let morning_brief = is_opening
        && is_morning_brief_turn(turn.origin, turn.schedule_id, &turn.request, thread_title);
    let mut answer = AnswerRenderer::new();
    let html = answer.render(&turn.answer);
    let segments = answer.segments(&turn.widgets);
    let created_at = store::format_local_timestamp(turn.created_at_ms);

    ViewerTurn {
        id: turn.id.to_string(),
        turn_id: Some(turn.id),
        conversation_id: Some(turn.conversation_id),
        prompt: display_prompt,
        hide_prompt,
        badge,
        profile: turn.profile,
        lane: turn.lane.as_str().to_string(),
        origin: turn.origin.as_str().to_string(),
        status: turn.status.as_str().to_string(),
        error_message: turn.error_message,
        fail_reason: turn.fail_reason,
        suppressed_token: turn.suppressed_token,
        schedule_id: turn.schedule_id,
        schedule_name,
        project_slug: turn.project_slug,
        created_at,
        duration_ms,
        reading_time,
        word_count,
        denied: turn.denied,
        widgets: turn.widgets,
        status_notes: turn.status_notes,
        pending_question: turn.pending_question,
        tool_icons: turn.tool_icons,
        markdown: turn.answer,
        html,
        segments,
        is_morning_brief: morning_brief,
        drop_cap_hint: drop_cap_flag,
        hidden: turn.hidden,
    }
}

fn build_thread_from_turns(
    turns: Vec<TurnRecord>,
    drop_cap_flag: bool,
    sched_names: &HashMap<u64, String>,
) -> (ViewerThread, u64) {
    let first = &turns[0];
    let last_id = turns.last().map(|t| t.id).unwrap_or(first.id);
    let root_id = first.conversation_id;
    let active_conversation_id = turns
        .iter()
        .any(|t| t.status.is_active())
        .then_some(root_id);
    let first_sched = first.schedule_id.and_then(|sid| sched_names.get(&sid));
    let first_hidden = should_hide_turn_prompt(first, true);
    let title = extract_markdown_title(&first.answer)
        .or_else(|| {
            if crate::notify_filter::is_notification_enrichment_prompt(&first.request) {
                crate::notify_filter::format_notification_title(&first.request, 68)
            } else {
                None
            }
        })
        .or_else(|| first_sched.map(|s| humanize_schedule_name(s)))
        .or_else(|| synthetic_prompt_title(&first.request, first.origin).map(str::to_string))
        .unwrap_or_else(|| {
            if first_hidden {
                first
                    .widgets
                    .first()
                    .map(|w| w.title.trim())
                    .filter(|t| !t.is_empty())
                    .map(|t| headline(t, 68))
                    .unwrap_or_else(|| {
                        if !first.answer.trim().is_empty() {
                            headline(&first.answer, 68)
                        } else {
                            crate::copy::shared().brand.app.clone()
                        }
                    })
            } else {
                headline(&clean_display_prompt(&first.request), 68)
            }
        });
    let badge = if first.profile.trim().is_empty() {
        "default".to_string()
    } else {
        first.profile.clone()
    };
    let created_at = store::format_local_timestamp(first.created_at_ms);

    let project_slug = turns
        .iter()
        .rev()
        .find_map(|t| t.project_slug.clone())
        .filter(|s| !s.trim().is_empty());

    let viewer_turns: Vec<ViewerTurn> = turns
        .into_iter()
        .enumerate()
        .map(|(idx, t)| {
            let sname = t.schedule_id.and_then(|sid| sched_names.get(&sid).cloned());
            turn_record_to_viewer_turn(t, idx == 0, &title, drop_cap_flag, sname)
        })
        .collect();

    (
        ViewerThread {
            id: format!("thread-{root_id}"),
            title,
            badge,
            created_at,
            project_slug,
            active_conversation_id,
            drop_cap_hint: drop_cap_flag,
            turns: viewer_turns,
        },
        last_id,
    )
}

fn is_local_daemon_not_running(err: &anyhow::Error) -> bool {
    err.downcast_ref::<crate::ipc::NotRunning>().is_some()
}

/// Every coding session the daemon has a row for, as the way without a daemon
/// reads them. Not `CodingList`: that tells what runs on the hosts, without the
/// error of a session or the status it has in the store.
fn coding_sessions_over(transport: &crate::transport::Transport) -> Vec<CodingSessionRecord> {
    let loaded = crate::viewer_core::stream::send_rpc_blocking(
        transport,
        &crate::protocol::Request::CodingStatus { id: None },
    )
    .and_then(|reply| match reply {
        crate::protocol::Reply::CodingResult { mut payload } => {
            let rows = payload
                .get_mut("sessions")
                .map(serde_json::Value::take)
                .context("a reply without sessions")?;
            Ok(serde_json::from_value(rows)?)
        }
        crate::protocol::Reply::Error { message } => bail!("{message}"),
        // Not the reply itself: it can hold what people and agents wrote.
        _ => bail!("unexpected reply"),
    });
    loaded.unwrap_or_else(|err| {
        tracing::warn!("cannot load coding sessions: {err:#}");
        Vec::new()
    })
}

/// What still runs or waits first, then the latest.
fn sort_coding_sessions(sessions: &mut [CodingSessionRecord]) {
    sessions.sort_by(|a, b| {
        a.status
            .is_terminal()
            .cmp(&b.status.is_terminal())
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn remote_schedule_name_map(
    transport: &crate::transport::Transport,
    turns: &[TurnRecord],
) -> HashMap<u64, String> {
    if !turns.iter().any(|t| t.schedule_id.is_some()) {
        return HashMap::new();
    }
    match crate::viewer_core::stream::send_rpc_blocking(
        transport,
        &crate::protocol::Request::ScheduleList {
            include_disabled: true,
        },
    ) {
        Ok(crate::protocol::Reply::ScheduleList { schedules }) => {
            schedules.into_iter().map(|j| (j.id, j.name)).collect()
        }
        _ => HashMap::new(),
    }
}

/// Load the conversation thread for `turn_id`, preferring daemon/remote RPC
/// over `transport` whenever available.
///
/// When `transport` is remote (`Transport::Remote` or `Transport::NodeProxySocket`),
/// this strictly uses RPC and never falls back to a local `history.db`.
/// In standalone local mode (`Transport::LocalSocket`), falls back to
/// `<state_dir>/history.db` only when the local daemon socket is not running.
pub fn load_thread_for_turn_with_transport(
    state_dir: Option<&Path>,
    transport: Option<&crate::transport::Transport>,
    turn_id: u64,
    drop_cap_flag: bool,
) -> Result<Option<(ViewerThread, u64)>> {
    if turn_id == 0 {
        return Ok(None);
    }
    if let Some(t) = transport {
        match crate::viewer_core::stream::send_rpc_blocking(
            t,
            &crate::protocol::Request::TurnGet { id: turn_id },
        ) {
            Ok(crate::protocol::Reply::Turn { turn: Some(target) }) => {
                let target = *target;
                let mut turns = match crate::viewer_core::stream::send_rpc_blocking(
                    t,
                    &crate::protocol::Request::ConversationGet {
                        id: target.id,
                        include_later: true,
                        before: None,
                        limit: Some(MAX_THREAD_TURNS),
                    },
                )? {
                    crate::protocol::Reply::Conversation { turns, .. } => turns,
                    crate::protocol::Reply::Error { message } => {
                        anyhow::bail!("loading conversation for turn #{turn_id}: {message}");
                    }
                    other => anyhow::bail!("unexpected reply loading conversation: {other:?}"),
                };
                if !turns.iter().any(|r| r.id == target.id) {
                    turns.push(target.clone());
                }
                if !turns.iter().any(|r| r.status.is_active()) {
                    let live = crate::viewer_core::stream::query_live_active_threads_with_transport(
                        Some(t),
                    );
                    for active in live {
                        if active.conversation_id == target.conversation_id
                            && !turns.iter().any(|r| r.id == active.turn_id)
                            && let Ok(crate::protocol::Reply::Turn { turn: Some(row) }) =
                                crate::viewer_core::stream::send_rpc_blocking(
                                    t,
                                    &crate::protocol::Request::TurnGet { id: active.turn_id },
                                )
                            && row.hidden == target.hidden
                        {
                            turns.push(*row);
                        }
                    }
                }
                turns.sort_by_key(|r| r.id);
                if turns.len() > MAX_THREAD_TURNS {
                    let skip = turns.len() - MAX_THREAD_TURNS;
                    turns.drain(0..skip);
                }
                let sched_names = remote_schedule_name_map(t, &turns);
                let (thread, latest_id) =
                    build_thread_from_turns(turns, drop_cap_flag, &sched_names);
                return Ok(Some((thread, latest_id)));
            }
            Ok(crate::protocol::Reply::Turn { turn: None }) => return Ok(None),
            Ok(crate::protocol::Reply::Error { message }) => {
                anyhow::bail!("loading turn #{turn_id}: {message}");
            }
            Ok(other) => anyhow::bail!("unexpected reply loading turn #{turn_id}: {other:?}"),
            Err(err) => {
                if t.is_remote() || !is_local_daemon_not_running(&err) {
                    return Err(err);
                }
            }
        }
    }
    let Some(dir) = state_dir else {
        return Ok(None);
    };
    load_thread_for_turn(dir, turn_id, drop_cap_flag)
}

pub fn load_thread_for_turn(
    state_dir: &Path,
    turn_id: u64,
    drop_cap_flag: bool,
) -> Result<Option<(ViewerThread, u64)>> {
    if turn_id == 0 {
        return Ok(None);
    }
    let Some(target) = store::get_turn(state_dir, turn_id)? else {
        return Ok(None);
    };
    let root_cid = target.conversation_id;
    let hidden_flag = target.hidden;
    let mut turns = store::conversation_turns(state_dir, turn_id, true, MAX_THREAD_TURNS)?;

    for active_status in [
        TurnStatus::NeedsAttention,
        TurnStatus::Running,
        TurnStatus::Queued,
    ] {
        let active_rows = store::list_turns(
            state_dir,
            &ListFilter {
                lane: None,
                status: Some(active_status),
                include_suppressed: false,
                include_hidden: hidden_flag,
                project: None,
                limit: 200,
            },
        )?;
        for row in active_rows {
            if row.conversation_id == root_cid
                && row.hidden == hidden_flag
                && !turns.iter().any(|t| t.id == row.id)
            {
                turns.push(row);
            }
        }
    }

    if !turns.iter().any(|t| t.id == target.id) && (turns.is_empty() || target.id == turn_id) {
        turns.push(target);
    }
    turns.iter_mut().for_each(TurnRecord::fill_views);
    if turns.is_empty() {
        return Ok(None);
    }
    turns.sort_by_key(|t| t.id);
    if turns.len() > MAX_THREAD_TURNS {
        let skip = turns.len() - MAX_THREAD_TURNS;
        turns.drain(0..skip);
    }

    let sched_names = schedule_name_map(Some(state_dir));
    Ok(Some(build_thread_from_turns(
        turns,
        drop_cap_flag,
        &sched_names,
    )))
}

fn build_thread_from_file(md_path: &Path, drop_cap_flag: bool) -> Result<ViewerThread> {
    let raw = std::fs::read_to_string(md_path)
        .with_context(|| format!("reading markdown file {}", md_path.display()))?;
    let file_name = md_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Document.md");
    let title = extract_markdown_title(&raw).unwrap_or_else(|| file_name.to_string());
    let word_count = raw.split_whitespace().count();
    let reading_time = if word_count > 0 {
        format!("{} min read", word_count.div_ceil(210).max(1))
    } else {
        String::new()
    };
    let morning_brief = is_morning_brief_turn(TurnOrigin::Cli, None, "", &title);
    let mut answer = AnswerRenderer::new();
    let html = answer.render(&raw);
    let segments = answer.segments(&[]);

    let turn = ViewerTurn {
        id: "file-1".to_string(),
        turn_id: None,
        conversation_id: None,
        prompt: String::new(),
        hide_prompt: false,
        badge: "file".to_string(),
        profile: String::new(),
        lane: "thread".to_string(),
        origin: "cli".to_string(),
        status: "completed".to_string(),
        error_message: None,
        fail_reason: None,
        suppressed_token: None,
        schedule_id: None,
        schedule_name: None,
        project_slug: None,
        created_at: file_name.to_string(),
        duration_ms: None,
        reading_time,
        word_count,
        denied: Vec::new(),
        widgets: Vec::new(),
        status_notes: Vec::new(),
        pending_question: None,
        tool_icons: Vec::new(),
        markdown: raw,
        html,
        segments,
        is_morning_brief: morning_brief,
        drop_cap_hint: drop_cap_flag,
        hidden: false,
    };

    Ok(ViewerThread {
        id: "file".to_string(),
        title,
        badge: "file".to_string(),
        created_at: file_name.to_string(),
        project_slug: None,
        active_conversation_id: None,
        drop_cap_hint: drop_cap_flag,
        turns: vec![turn],
    })
}

pub fn empty_thread(drop_cap_flag: bool) -> ViewerThread {
    ViewerThread {
        id: "empty".to_string(),
        title: crate::copy::shared().brand.app.clone(),
        badge: "default".to_string(),
        created_at: store::local_today_ymd(),
        project_slug: None,
        active_conversation_id: None,
        drop_cap_hint: drop_cap_flag,
        turns: Vec::new(),
    }
}

fn thread_from_last_answer(
    legacy: crate::store::LastAnswer,
    drop_cap_flag: bool,
) -> (ViewerThread, Option<u64>) {
    let ts_ms = (legacy.timestamp as i64).saturating_mul(1000);
    let rec = TurnRecord {
        id: legacy.id,
        lane: store::Lane::Thread,
        status: TurnStatus::Completed,
        profile: legacy.profile,
        session_id: None,
        conversation_id: legacy.conversation_id.unwrap_or(legacy.id),
        created_at_ms: ts_ms,
        started_at_ms: None,
        finished_at_ms: Some(ts_ms),
        request: legacy.request,
        answer: legacy.text,
        denied: legacy.denied,
        attachments: legacy.attachments,
        fail_reason: None,
        error_message: None,
        suppressed_token: None,
        widgets: legacy.widgets,
        origin: TurnOrigin::Cli,
        schedule_id: None,
        hidden: false,
        caller: None,
        project_slug: None,
        status_notes: Vec::new(),
        pending_question: None,
        tool_icons: Vec::new(),
        thread_hop: 0,
        origin_device_id: None,
        origin_host: None,
        origin_platform: None,
        origin_location: None,
        started_by_action: None,
        asked_by_person: false,
        widget_states: Default::default(),
    };
    let latest_id = (rec.id > 0).then_some(rec.id);
    let (thread, _) = build_thread_from_turns(vec![rec], drop_cap_flag, &HashMap::new());
    (thread, latest_id)
}

/// Resolve startup thread according to CLI priority:
/// 1. `--turn-id <ID>` (`ID > 0`) -> RPC / DB conversation thread (fallback to `[FILE]` or empty).
/// 2. `[FILE]` -> if numeric (`"42"` / `"#42"`) and `!path.exists()`, treat as turn ID;
///    if `answer-<ms>-<id>.md`, try RPC / DB turn `<id>` first; else render Markdown file.
/// 3. Latest completed (or active) turn's thread via RPC / `history.db`, or clean empty `"Hey Computer"` view.
///
/// When `transport` is remote (`Transport::Remote` or `Transport::NodeProxySocket`),
/// strictly uses RPC and never reads a local `history.db`.
pub fn resolve_initial_thread_with_transport(
    state_dir: Option<&Path>,
    transport: Option<&crate::transport::Transport>,
    turn_id: Option<u64>,
    file: Option<&Path>,
    drop_cap_flag: bool,
) -> Result<(ViewerThread, Option<u64>)> {
    let effective_turn_id = turn_id
        .filter(|&id| id > 0)
        .or_else(|| file.and_then(parse_numeric_turn_arg));
    let file_is_numeric_id = turn_id.is_none() && file.and_then(parse_numeric_turn_arg).is_some();

    if let Some(id) = effective_turn_id {
        match load_thread_for_turn_with_transport(state_dir, transport, id, drop_cap_flag) {
            Ok(Some((thread, latest))) => return Ok((thread, Some(latest))),
            Ok(None) => {}
            Err(err) => tracing::warn!("cannot load turn {id}: {err:#}"),
        }
        if !file_is_numeric_id
            && let Some(md_path) = file
            && md_path.exists()
        {
            return Ok((build_thread_from_file(md_path, drop_cap_flag)?, None));
        }
        return Ok((empty_thread(drop_cap_flag), None));
    }

    if let Some(md_path) = file {
        if let Some(parsed_id) = parse_answer_filename_turn_id(md_path) {
            match load_thread_for_turn_with_transport(
                state_dir,
                transport,
                parsed_id,
                drop_cap_flag,
            ) {
                Ok(Some((thread, latest))) => return Ok((thread, Some(latest))),
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!("cannot load turn {parsed_id}: {err:#}");
                }
            }
        }
        return Ok((build_thread_from_file(md_path, drop_cap_flag)?, None));
    }

    if let Some(t) = transport {
        let req = crate::protocol::Request::HistoryFeed {
            limit: Some(20),
            lane: None,
            no_threads: false,
            include_failed: false,
            include_suppressed: false,
            include_hidden: false,
            project_slug: None,
            since_ms: None,
            query: None,
        };
        match crate::viewer_core::stream::send_rpc_blocking(t, &req) {
            Ok(crate::protocol::Reply::HistoryFeed {
                items,
                active_threads,
                ..
            }) => {
                if let Some(latest_item) = items.into_iter().find(|it| {
                    it.has_answer || !it.answer_preview.trim().is_empty() || it.widget_count > 0
                }) && let Ok(Some((thread, latest_id))) = load_thread_for_turn_with_transport(
                    state_dir,
                    Some(t),
                    latest_item.id,
                    drop_cap_flag,
                ) {
                    return Ok((thread, Some(latest_id)));
                }
                if let Some(active) = active_threads
                    .into_iter()
                    .find(|at| at.lane == store::Lane::Thread)
                    && let Ok(Some((thread, latest_id))) = load_thread_for_turn_with_transport(
                        state_dir,
                        Some(t),
                        active.id,
                        drop_cap_flag,
                    )
                {
                    return Ok((thread, Some(latest_id)));
                }
                if let Ok(crate::protocol::Reply::LastAnswer {
                    answer: Some(legacy),
                }) = crate::viewer_core::stream::send_rpc_blocking(
                    t,
                    &crate::protocol::Request::LastGet { lane: None },
                ) {
                    if legacy.id > 0
                        && let Ok(Some((thread, latest_id))) = load_thread_for_turn_with_transport(
                            state_dir,
                            Some(t),
                            legacy.id,
                            drop_cap_flag,
                        )
                    {
                        return Ok((thread, Some(latest_id)));
                    }
                    return Ok(thread_from_last_answer(legacy, drop_cap_flag));
                }
                return Ok((empty_thread(drop_cap_flag), None));
            }
            Ok(other) => {
                tracing::warn!("unexpected RPC reply resolving initial thread: {other:?}");
                if t.is_remote() {
                    return Ok((empty_thread(drop_cap_flag), None));
                }
            }
            Err(err) => {
                if t.is_remote() || !is_local_daemon_not_running(&err) {
                    tracing::warn!("cannot resolve initial thread via RPC: {err:#}");
                    return Ok((empty_thread(drop_cap_flag), None));
                }
            }
        }
    }

    if let Some(dir) = state_dir {
        let filter = ListFilter {
            lane: None,
            status: Some(TurnStatus::Completed),
            include_suppressed: false,
            include_hidden: false,
            project: None,
            limit: 20,
        };
        match store::list_turns(dir, &filter) {
            Ok(turns) => {
                if let Some(latest_turn) = turns
                    .into_iter()
                    .find(|t| !t.answer.trim().is_empty() || !t.widgets.is_empty())
                {
                    if let Ok(Some((thread, latest_id))) =
                        load_thread_for_turn(dir, latest_turn.id, drop_cap_flag)
                    {
                        return Ok((thread, Some(latest_id)));
                    }
                    let sched_names = schedule_name_map(Some(dir));
                    let (thread, latest_id) =
                        build_thread_from_turns(vec![latest_turn], drop_cap_flag, &sched_names);
                    return Ok((thread, Some(latest_id)));
                }
            }
            Err(err) => tracing::warn!("cannot list recent turns from history.db: {err:#}"),
        }

        // If no completed turn exists yet, surface the latest active user thread.
        for active_status in [
            TurnStatus::NeedsAttention,
            TurnStatus::Running,
            TurnStatus::Queued,
        ] {
            if let Ok(active_turns) = store::list_turns(
                dir,
                &ListFilter {
                    lane: Some(store::Lane::Thread),
                    status: Some(active_status),
                    include_suppressed: false,
                    include_hidden: false,
                    project: None,
                    limit: 1,
                },
            ) && let Some(active) = active_turns.into_iter().next()
                && let Ok(Some((thread, latest_id))) =
                    load_thread_for_turn(dir, active.id, drop_cap_flag)
            {
                return Ok((thread, Some(latest_id)));
            }
        }

        // Legacy `last.json` fallback when `history.db` does not exist yet.
        if let Ok(Some(mut last)) = store::last_turn_for_lane(dir, None) {
            last.fill_views();
            return Ok(thread_from_last_answer(last.into(), drop_cap_flag));
        }
    }

    Ok((empty_thread(drop_cap_flag), None))
}

pub fn resolve_initial_thread(
    state_dir: Option<&Path>,
    turn_id: Option<u64>,
    file: Option<&Path>,
    drop_cap_flag: bool,
) -> Result<(ViewerThread, Option<u64>)> {
    resolve_initial_thread_with_transport(state_dir, None, turn_id, file, drop_cap_flag)
}

fn active_thread_matches_query(t: &HistoryActiveThread, lower_q: &str) -> bool {
    t.title.to_ascii_lowercase().contains(lower_q)
        || t.request.to_ascii_lowercase().contains(lower_q)
        || t.latest_status
            .as_deref()
            .is_some_and(|s| s.to_ascii_lowercase().contains(lower_q))
        || t.pending_question
            .as_ref()
            .is_some_and(|pq| pq.question.to_ascii_lowercase().contains(lower_q))
        || t.project_slug
            .as_deref()
            .is_some_and(|s| s.to_ascii_lowercase().contains(lower_q))
}

fn history_active_to_viewer(t: HistoryActiveThread) -> ViewerActiveThread {
    let created_at = store::format_local_timestamp(t.created_at_ms);
    let is_stt = t.root_origin.unwrap_or(t.origin) == TurnOrigin::Voice;
    ViewerActiveThread {
        id: format!("turn-{}", t.id),
        turn_id: t.id,
        conversation_id: t.conversation_id,
        lane: t.lane.as_str().to_string(),
        status: t.status.as_str().to_string(),
        profile: t.profile,
        project_slug: t.project_slug,
        elapsed_secs: t.elapsed_secs,
        title: t.title,
        request: t.request,
        latest_status: t.latest_status,
        pending_question: t.pending_question,
        created_at,
        is_stt,
    }
}

/// Query active/queued threads plus collapsed/FTS5 history items via daemon/remote
/// RPC when `transport` is available, falling back to `<state_dir>/history.db`
/// only in offline standalone local mode.
pub fn query_history_feed_with_transport(
    state_dir: Option<&Path>,
    transport: Option<&crate::transport::Transport>,
    query: &str,
    limit: usize,
) -> ViewerHistoryFeed {
    if let Some(t) = transport {
        let trimmed = query.trim();
        let has_query = !trimmed.is_empty();
        let req = crate::protocol::Request::HistoryFeed {
            limit: Some(limit.clamp(1, 50)),
            lane: None,
            no_threads: false,
            include_failed: true,
            include_suppressed: false,
            include_hidden: false,
            project_slug: None,
            since_ms: None,
            query: has_query.then(|| trimmed.to_string()),
        };
        match crate::viewer_core::stream::send_rpc_blocking(t, &req) {
            Ok(crate::protocol::Reply::HistoryFeed {
                mut items,
                active_threads,
                older_unseen,
                ..
            }) => {
                items.extend(older_unseen);
                let lower_q = trimmed.to_ascii_lowercase();
                let active_threads = active_threads
                    .into_iter()
                    .filter(|at| !has_query || active_thread_matches_query(at, &lower_q))
                    .map(history_active_to_viewer)
                    .collect();
                let items = items.into_iter().map(history_item_to_entry).collect();
                return ViewerHistoryFeed {
                    active_threads,
                    items,
                    problem: None,
                };
            }
            // Of a host node: it runs, and its server is not to be reached
            Ok(crate::protocol::Reply::Error { message })
                if message == crate::node::NOT_CONNECTED
                    || message == crate::node::LOST_IN_FLIGHT =>
            {
                return FeedProblem::Offline.feed();
            }
            Ok(other) => {
                tracing::warn!("unexpected history feed reply: {other:?}");
                return FeedProblem::Failed.feed();
            }
            Err(err) => {
                if t.is_remote() || !is_local_daemon_not_running(&err) {
                    tracing::warn!("history feed RPC failed: {err:#}");
                    return FeedProblem::Offline.feed();
                }
                return ViewerHistoryFeed {
                    problem: Some(FeedProblem::Offline),
                    ..query_history_feed(state_dir, query, limit)
                };
            }
        }
    }
    query_history_feed(state_dir, query, limit)
}

pub fn query_history_feed(
    state_dir: Option<&Path>,
    query: &str,
    limit: usize,
) -> ViewerHistoryFeed {
    let Some(dir) = state_dir else {
        return ViewerHistoryFeed::default();
    };
    let trimmed = query.trim();
    let has_query = !trimmed.is_empty();
    let opts = HistoryFeedOptions {
        query: has_query.then(|| trimmed.to_string()),
        lane: None,
        since_ms: None,
        limit: limit.clamp(1, 50),
        no_threads: false,
        include_failed: true,
        include_suppressed: false,
        include_hidden: false,
        project: None,
    };
    match store::history_feed(dir, &opts) {
        Ok(mut feed) => {
            feed.items.append(&mut feed.older_unseen);
            let lower_q = trimmed.to_ascii_lowercase();
            let active_threads = feed
                .active_threads
                .into_iter()
                .filter(|t| !has_query || active_thread_matches_query(t, &lower_q))
                .map(history_active_to_viewer)
                .collect();
            let items = feed.items.into_iter().map(history_item_to_entry).collect();
            ViewerHistoryFeed {
                active_threads,
                items,
                problem: None,
            }
        }
        Err(err) => {
            tracing::warn!("history feed query failed: {err:#}");
            FeedProblem::Failed.feed()
        }
    }
}

/// Query past history entries from `history.db` (`items` slice of
/// [`query_history_feed`]).
pub fn query_history_entries(
    state_dir: Option<&Path>,
    query: &str,
    limit: usize,
) -> Vec<HistoryEntry> {
    query_history_feed(state_dir, query, limit).items
}

#[cfg(test)]
fn recall_hit_to_entry(
    hit: crate::store::RecallHit,
    sched_names: &HashMap<u64, String>,
) -> HistoryEntry {
    let badge = if hit.profile.trim().is_empty() {
        hit.lane.as_str().to_string()
    } else {
        hit.profile.clone()
    };
    let is_notif = crate::notify_filter::is_notification_enrichment_prompt(&hit.request);
    let is_system = hit.schedule_id.is_some()
        || matches!(
            hit.origin,
            TurnOrigin::Schedule | TurnOrigin::ScheduleScript | TurnOrigin::Distill
        )
        || is_synthetic_system_prompt(&hit.request);
    let sched_title = hit
        .schedule_id
        .and_then(|sid| sched_names.get(&sid))
        .map(|s| humanize_schedule_name(s));
    let title = extract_markdown_title(&hit.answer)
        .or_else(|| {
            if is_notif {
                crate::notify_filter::format_notification_title(&hit.request, 68)
            } else {
                None
            }
        })
        .or(sched_title)
        .or_else(|| synthetic_prompt_title(&hit.request, hit.origin).map(str::to_string))
        .unwrap_or_else(|| {
            if is_system {
                if !hit.answer.trim().is_empty() {
                    headline(&hit.answer, 68)
                } else {
                    crate::copy::shared().brand.app.clone()
                }
            } else {
                headline(&clean_display_prompt(&hit.request), 68)
            }
        });
    let clean_prompt = if is_notif {
        crate::notify_filter::format_notification_preview(&hit.request, 140)
            .unwrap_or_else(|| title.clone())
    } else if is_system {
        String::new()
    } else {
        clean_display_prompt(&hit.request)
    };
    let snippet: String = hit
        .ans_snippet
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let created_date = hit
        .created_local
        .get(..10)
        .unwrap_or(&hit.created_local)
        .to_string();
    HistoryEntry {
        id: format!("turn-{}", hit.id),
        turn_id: hit.id,
        conversation_id: hit.conversation_id.unwrap_or(hit.id),
        turn_count: 1,
        title,
        prompt: clean_prompt.clone(),
        request: clean_prompt,
        answer_snippet: snippet.clone(),
        snippet,
        badge,
        profile: hit.profile,
        lane: hit.lane.as_str().to_string(),
        origin: hit.origin.as_str().to_string(),
        is_automated: hit.lane == store::Lane::Automated || is_system,
        is_stt: hit.origin == TurnOrigin::Voice,
        created_at_ms: hit.created_at_ms,
        created_date,
        created_at: hit.created_local,
        project_slug: hit.project_slug,
        status: TurnStatus::Completed.as_str().to_string(),
        unseen: false,
        failed: false,
    }
}

pub(crate) fn history_item_to_entry(item: HistoryItem) -> HistoryEntry {
    let badge = if item.profile.trim().is_empty() {
        item.lane.as_str().to_string()
    } else {
        item.profile.clone()
    };
    let snippet = if !item.answer_preview.trim().is_empty() {
        item.answer_preview
    } else {
        item.error_preview.unwrap_or_default()
    };
    let is_automated = item.lane == store::Lane::Automated
        || item.schedule_id.is_some()
        || matches!(
            item.origin,
            TurnOrigin::Schedule | TurnOrigin::ScheduleScript | TurnOrigin::Distill
        );
    let is_stt = item.root_origin.unwrap_or(item.origin) == TurnOrigin::Voice;
    HistoryEntry {
        id: format!("turn-{}", item.id),
        turn_id: item.id,
        conversation_id: item.conversation_id,
        turn_count: item.turn_count.max(1),
        title: item.title,
        prompt: item.request_preview.clone(),
        request: item.request_preview,
        answer_snippet: snippet.clone(),
        snippet,
        badge,
        profile: item.profile,
        lane: item.lane.as_str().to_string(),
        origin: item.origin.as_str().to_string(),
        is_automated,
        is_stt,
        created_at_ms: item.created_at_ms,
        created_date: item.created_date,
        created_at: item.created_local,
        project_slug: item.project_slug,
        status: item.status.as_str().to_string(),
        unseen: item.unseen,
        failed: item.failed,
    }
}

/* --------------------------------------------------------------------------
Projects Loading (Overview, Detail & Safe Sub-Page Preview)
-------------------------------------------------------------------------- */

pub fn load_project_summaries_with_transport(
    config: &Config,
    state_dir: Option<&Path>,
    transport: Option<&crate::transport::Transport>,
) -> Vec<ViewerProjectSummary> {
    if let Some(t) = transport {
        match crate::viewer_core::stream::send_rpc_blocking(
            t,
            &crate::protocol::Request::ProjectsList { include_all: true },
        ) {
            Ok(crate::protocol::Reply::ProjectsList { projects }) => {
                let mut thread_counts: HashMap<String, usize> = HashMap::new();
                if let Ok(crate::protocol::Reply::HistoryFeed { items, .. }) =
                    crate::viewer_core::stream::send_rpc_blocking(
                        t,
                        &crate::protocol::Request::HistoryFeed {
                            limit: Some(200),
                            lane: None,
                            no_threads: false,
                            include_failed: false,
                            include_suppressed: false,
                            include_hidden: false,
                            project_slug: None,
                            since_ms: None,
                            query: None,
                        },
                    )
                {
                    for item in items {
                        if let Some(slug) = item.project_slug {
                            *thread_counts.entry(slug).or_insert(0) += 1;
                        }
                    }
                }
                let mut active_coding_counts: HashMap<String, usize> = HashMap::new();
                for sess in coding_sessions_over(t) {
                    if let Some(slug) = sess.project_slug
                        && !sess.status.is_terminal()
                    {
                        *active_coding_counts.entry(slug).or_insert(0) += 1;
                    }
                }
                return projects
                    .into_iter()
                    .map(|summary| {
                        let thread_count = thread_counts.get(&summary.slug).copied().unwrap_or(0);
                        let active_coding_count = active_coding_counts
                            .get(&summary.slug)
                            .copied()
                            .unwrap_or(0);
                        ViewerProjectSummary {
                            summary,
                            thread_count,
                            active_coding_count,
                        }
                    })
                    .collect();
            }
            Ok(other) => {
                tracing::warn!("unexpected projects list reply: {other:?}");
                return Vec::new();
            }
            Err(err) => {
                if t.is_remote() || !is_local_daemon_not_running(&err) {
                    tracing::warn!("projects list RPC failed: {err:#}");
                    return Vec::new();
                }
            }
        }
    }
    load_project_summaries(config, state_dir)
}

pub fn load_project_summaries(
    config: &Config,
    state_dir: Option<&Path>,
) -> Vec<ViewerProjectSummary> {
    let Some(dir) = state_dir else {
        return Vec::new();
    };
    let projects_list = match projects::list_projects(config, dir) {
        Ok(list) => list,
        Err(err) => {
            tracing::warn!("cannot list projects from vault: {err:#}");
            return Vec::new();
        }
    };

    let mut thread_counts: HashMap<String, usize> = HashMap::new();
    let feed_opts = HistoryFeedOptions {
        limit: 200,
        ..Default::default()
    };
    if let Ok(feed) = store::history_feed(dir, &feed_opts) {
        for item in feed.items {
            if let Some(slug) = item.project_slug {
                *thread_counts.entry(slug).or_insert(0) += 1;
            }
        }
    }

    let mut active_coding_counts: HashMap<String, usize> = HashMap::new();
    if let Ok(sessions) = store::list_coding_sessions(dir, None, false) {
        for sess in sessions {
            if let Some(slug) = sess.project_slug {
                *active_coding_counts.entry(slug).or_insert(0) += 1;
            }
        }
    }

    projects_list
        .into_iter()
        .map(|summary| {
            let thread_count = thread_counts.get(&summary.slug).copied().unwrap_or(0);
            let active_coding_count = active_coding_counts
                .get(&summary.slug)
                .copied()
                .unwrap_or(0);
            ViewerProjectSummary {
                summary,
                thread_count,
                active_coding_count,
            }
        })
        .collect()
}

pub fn load_project_detail_with_transport(
    config: &Config,
    state_dir: Option<&Path>,
    transport: Option<&crate::transport::Transport>,
    slug: &str,
) -> Result<Option<ViewerProjectDetail>> {
    if let Some(t) = transport {
        let clean_slug = slug.trim();
        validate_slug(clean_slug)?;
        match crate::viewer_core::stream::send_rpc_blocking(
            t,
            &crate::protocol::Request::ProjectGet {
                slug: clean_slug.to_string(),
            },
        ) {
            Ok(crate::protocol::Reply::ProjectDetail { detail: Some(d) }) => {
                let detail = *d;
                let hub_html = render_markdown(&detail.hub_body);
                let threads = match crate::viewer_core::stream::send_rpc_blocking(
                    t,
                    &crate::protocol::Request::HistoryFeed {
                        limit: Some(50),
                        lane: None,
                        no_threads: false,
                        include_failed: false,
                        include_suppressed: false,
                        include_hidden: false,
                        project_slug: Some(clean_slug.to_string()),
                        since_ms: None,
                        query: None,
                    },
                ) {
                    Ok(crate::protocol::Reply::HistoryFeed { items, .. }) => {
                        items.into_iter().map(history_item_to_entry).collect()
                    }
                    _ => Vec::new(),
                };
                let mut coding_sessions = coding_sessions_over(t);
                coding_sessions.retain(|s| s.project_slug.as_deref() == Some(clean_slug));
                sort_coding_sessions(&mut coding_sessions);
                return Ok(Some(ViewerProjectDetail {
                    summary: detail.summary,
                    hub_html,
                    hub_markdown: detail.hub_body,
                    subpages: detail.subpages,
                    agent: detail.agent,
                    memory: detail.memory,
                    docs: detail.docs,
                    threads,
                    coding_sessions,
                }));
            }
            Ok(crate::protocol::Reply::ProjectDetail { detail: None }) => return Ok(None),
            Ok(crate::protocol::Reply::Error { message }) => {
                anyhow::bail!("loading project `{clean_slug}`: {message}");
            }
            Ok(other) => anyhow::bail!("unexpected project detail reply: {other:?}"),
            Err(err) => {
                if t.is_remote() || !is_local_daemon_not_running(&err) {
                    return Err(err);
                }
            }
        }
    }
    load_project_detail(config, state_dir, slug)
}

pub fn load_project_detail(
    config: &Config,
    state_dir: Option<&Path>,
    slug: &str,
) -> Result<Option<ViewerProjectDetail>> {
    let Some(dir) = state_dir else {
        return Ok(None);
    };
    let clean_slug = slug.trim();
    validate_slug(clean_slug)?;
    if projects::get_project(config, dir, clean_slug)?.is_none() {
        return Ok(None);
    }

    let detail = projects::load_project_detail(config, dir, clean_slug)?;
    let hub_html = render_markdown(&detail.hub_body);

    let feed_opts = HistoryFeedOptions {
        limit: 50,
        project: Some(clean_slug.to_string()),
        ..Default::default()
    };
    let threads = match store::history_feed(dir, &feed_opts) {
        Ok(feed) => feed.items.into_iter().map(history_item_to_entry).collect(),
        Err(err) => {
            tracing::warn!("cannot load project threads for `{clean_slug}`: {err:#}");
            Vec::new()
        }
    };

    let mut coding_sessions = match store::list_coding_sessions(dir, Some(clean_slug), true) {
        Ok(list) => list,
        Err(err) => {
            tracing::warn!("cannot load coding sessions for `{clean_slug}`: {err:#}");
            Vec::new()
        }
    };
    sort_coding_sessions(&mut coding_sessions);

    Ok(Some(ViewerProjectDetail {
        summary: detail.summary,
        hub_html,
        hub_markdown: detail.hub_body,
        subpages: detail.subpages,
        agent: detail.agent,
        memory: detail.memory,
        docs: detail.docs,
        threads,
        coding_sessions,
    }))
}

/// Strictly validate `rel_path` canonicalizes inside the project's `project_dir`
/// (preventing path traversal and symlink escapes), read bounded UTF-8 Markdown,
/// and render to HTML via `render_markdown`.
pub fn preview_project_subpage(
    config: &Config,
    state_dir: &Path,
    slug: &str,
    rel_path: &str,
) -> Result<ProjectPagePreview> {
    let clean_slug = slug.trim();
    validate_slug(clean_slug)?;

    let summary = projects::get_project(config, state_dir, clean_slug)?
        .ok_or_else(|| anyhow::anyhow!("project `{clean_slug}` not found"))?;

    let trimmed = rel_path.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control()) {
        bail!("invalid sub-page path");
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute() {
        bail!("sub-page path must be relative");
    }
    for comp in rel.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("sub-page path `{trimmed}` escapes project directory");
            }
        }
    }

    if !summary.project_dir.exists() {
        bail!(
            "project directory {} does not exist",
            summary.project_dir.display()
        );
    }
    let proj_canon = std::fs::canonicalize(&summary.project_dir)
        .with_context(|| format!("canonicalizing {}", summary.project_dir.display()))?;

    let vault_root = std::fs::canonicalize(&config.instructions.vault)
        .unwrap_or_else(|_| config.instructions.vault.clone());
    let candidate = if vault_root.join(rel).exists() {
        vault_root.join(rel)
    } else {
        proj_canon.join(rel)
    };

    let meta = std::fs::symlink_metadata(&candidate)
        .with_context(|| format!("inspecting {}", candidate.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        bail!("sub-page `{trimmed}` must be a regular Markdown file");
    }
    let is_md = candidate
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md"));
    if !is_md {
        bail!("sub-page `{trimmed}` must be a .md file");
    }

    let cand_canon = std::fs::canonicalize(&candidate)
        .with_context(|| format!("canonicalizing {}", candidate.display()))?;
    if !cand_canon.starts_with(&proj_canon) {
        bail!("sub-page `{trimmed}` escapes project directory");
    }

    let mut file = std::fs::File::open(&cand_canon)
        .with_context(|| format!("opening {}", cand_canon.display()))?;
    let mut buf = Vec::new();
    file.by_ref()
        .take((MAX_SUBPAGE_PREVIEW_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .with_context(|| format!("reading {}", cand_canon.display()))?;
    let truncated = buf.len() > MAX_SUBPAGE_PREVIEW_BYTES;
    if truncated {
        buf.truncate(MAX_SUBPAGE_PREVIEW_BYTES);
    }
    let raw = String::from_utf8(buf).context("sub-page is not valid UTF-8")?;
    let mut body = strip_frontmatter(&raw).trim().to_string();
    if truncated {
        body.push_str("\n\n*(Preview truncated at 256 KiB)*");
    }

    let title = extract_markdown_title(&body).unwrap_or_else(|| {
        cand_canon
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(trimmed)
            .to_string()
    });
    let canonical_rel = cand_canon
        .strip_prefix(&vault_root)
        .ok()
        .map(|p| {
            p.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_else(|| trimmed.to_string());
    let html = render_markdown(&body);

    Ok(ProjectPagePreview {
        title,
        rel_path: canonical_rel,
        html,
        markdown: body,
    })
}

/* --------------------------------------------------------------------------
Schedules Loading (Overview + Inspector)
-------------------------------------------------------------------------- */

fn schedule_mode(job: &ScheduleRecord) -> &'static str {
    if job.script.contains("distill") || job.name.contains("distill") {
        "distill"
    } else if job.no_agent {
        if job.script.trim().is_empty() {
            "reminder"
        } else {
            "script only"
        }
    } else if !job.script.trim().is_empty() {
        "script + Computer"
    } else {
        "Computer"
    }
}

fn schedule_status(job: &ScheduleRecord, running: bool) -> &'static str {
    if running {
        "running"
    } else if !job.enabled {
        "paused"
    } else if job.consecutive_failures > 0 {
        "failing"
    } else {
        "active"
    }
}

fn build_schedule_summary(
    job: &ScheduleRecord,
    running: bool,
    latest_turn_id: Option<u64>,
) -> ViewerScheduleSummary {
    ViewerScheduleSummary {
        id: job.id,
        name: job.name.clone(),
        title: humanize_schedule_name(&job.name),
        enabled: job.enabled,
        managed: job.managed,
        running,
        status: schedule_status(job, running).to_string(),
        mode: schedule_mode(job).to_string(),
        schedule_spec: job.schedule_spec.clone(),
        human_schedule: humanize_schedule_spec(&job.schedule_spec),
        profile: job.profile.clone(),
        run_count: job.run_count,
        consecutive_failures: job.consecutive_failures,
        next_run_local: job.next_run_at.map(store::format_local_timestamp),
        last_run_local: job.last_run_at.map(store::format_local_timestamp),
        last_status: job.last_status.clone(),
        last_error: job.last_error.clone(),
        latest_turn_id,
    }
}

pub fn load_schedule_summaries_with_transport(
    state_dir: Option<&Path>,
    transport: Option<&crate::transport::Transport>,
    running_ids: &HashSet<u64>,
) -> Vec<ViewerScheduleSummary> {
    if let Some(t) = transport {
        match crate::viewer_core::stream::send_rpc_blocking(
            t,
            &crate::protocol::Request::ScheduleList {
                include_disabled: true,
            },
        ) {
            Ok(crate::protocol::Reply::ScheduleList { schedules }) => {
                return schedules
                    .into_iter()
                    .map(|job| build_schedule_summary(&job, running_ids.contains(&job.id), None))
                    .collect();
            }
            Ok(other) => {
                tracing::warn!("unexpected schedules reply: {other:?}");
                return Vec::new();
            }
            Err(err) => {
                if t.is_remote() || !is_local_daemon_not_running(&err) {
                    tracing::warn!("schedules list RPC failed: {err:#}");
                    return Vec::new();
                }
            }
        }
    }
    load_schedule_summaries(state_dir, running_ids)
}

pub fn load_schedule_summaries(
    state_dir: Option<&Path>,
    running_ids: &HashSet<u64>,
) -> Vec<ViewerScheduleSummary> {
    let Some(dir) = state_dir else {
        return Vec::new();
    };
    let jobs = match store::list_schedules(dir, true) {
        Ok(jobs) => jobs,
        Err(err) => {
            tracing::warn!("cannot list schedules from history.db: {err:#}");
            return Vec::new();
        }
    };
    let latest_by_schedule = store::latest_turn_ids_for_schedules(dir, &jobs).unwrap_or_default();
    jobs.into_iter()
        .map(|job| {
            let latest_turn_id = latest_by_schedule.get(&job.id).copied();
            let running = running_ids.contains(&job.id);
            build_schedule_summary(&job, running, latest_turn_id)
        })
        .collect()
}

pub fn load_schedule_detail_with_transport(
    state_dir: Option<&Path>,
    transport: Option<&crate::transport::Transport>,
    target: &str,
    running_ids: &HashSet<u64>,
    drop_cap_flag: bool,
) -> Result<Option<ViewerScheduleDetail>> {
    if let Some(t) = transport {
        match crate::viewer_core::stream::send_rpc_blocking(
            t,
            &crate::protocol::Request::ScheduleGet {
                target: target.to_string(),
                recent_turns_limit: Some(MAX_SCHEDULE_RECENT_RUNS),
            },
        ) {
            Ok(crate::protocol::Reply::ScheduleDetail {
                schedule: Some(job),
                recent_turns: turns,
            }) => {
                let latest_completed = turns
                    .iter()
                    .find(|t| {
                        t.status == TurnStatus::Completed
                            && (!t.answer.trim().is_empty() || !t.widgets.is_empty())
                    })
                    .or_else(|| turns.first())
                    .cloned();
                let latest_turn_id = latest_completed.as_ref().map(|t| t.id);
                let summary =
                    build_schedule_summary(&job, running_ids.contains(&job.id), latest_turn_id);
                let recent_runs: Vec<ViewerScheduleRun> = turns
                    .iter()
                    .map(|t| {
                        let duration_ms = match (t.started_at_ms, t.finished_at_ms) {
                            (Some(start), Some(end)) if end >= start => Some((end - start) as u64),
                            _ => None,
                        };
                        let run_headline = extract_markdown_title(&t.answer).unwrap_or_else(|| {
                            if !t.answer.trim().is_empty() {
                                headline(&t.answer, 80)
                            } else {
                                headline(&t.request, 80)
                            }
                        });
                        ViewerScheduleRun {
                            turn_id: t.id,
                            status: t.status.as_str().to_string(),
                            created_at: store::format_local_timestamp(t.created_at_ms),
                            duration_ms,
                            headline: run_headline,
                            suppressed_token: t.suppressed_token.clone(),
                            fail_reason: t.fail_reason.clone(),
                            error_message: t.error_message.clone(),
                            widget_count: t.widgets.len(),
                        }
                    })
                    .collect();
                let latest_turn = latest_completed.map(|t| {
                    let title = summary.title.clone();
                    turn_record_to_viewer_turn(
                        t,
                        true,
                        &title,
                        drop_cap_flag,
                        Some(job.name.clone()),
                    )
                });
                return Ok(Some(ViewerScheduleDetail {
                    summary,
                    prompt: job.prompt,
                    script: job.script,
                    no_agent: job.no_agent,
                    suppress_token: job.suppress_token,
                    failure_deliver: job.failure_deliver.as_str().to_string(),
                    max_runs: job.max_runs,
                    expires_at_local: job.expires_at.map(store::format_local_timestamp),
                    recent_runs,
                    latest_turn,
                }));
            }
            Ok(crate::protocol::Reply::ScheduleDetail { schedule: None, .. }) => {
                return Ok(None);
            }
            Ok(crate::protocol::Reply::Error { message }) => {
                anyhow::bail!("loading schedule `{target}`: {message}");
            }
            Ok(other) => anyhow::bail!("unexpected schedule detail reply: {other:?}"),
            Err(err) => {
                if t.is_remote() || !is_local_daemon_not_running(&err) {
                    return Err(err);
                }
            }
        }
    }
    load_schedule_detail(state_dir, target, running_ids, drop_cap_flag)
}

pub fn load_schedule_detail(
    state_dir: Option<&Path>,
    target: &str,
    running_ids: &HashSet<u64>,
    drop_cap_flag: bool,
) -> Result<Option<ViewerScheduleDetail>> {
    let Some(dir) = state_dir else {
        return Ok(None);
    };
    let Some(job) = store::get_schedule(dir, target)? else {
        return Ok(None);
    };

    let mut turns = store::list_turns_for_schedule_job(dir, &job, MAX_SCHEDULE_RECENT_RUNS)?;
    turns.iter_mut().for_each(TurnRecord::fill_views);
    let latest_completed = turns
        .iter()
        .find(|t| {
            t.status == TurnStatus::Completed
                && (!t.answer.trim().is_empty() || !t.widgets.is_empty())
        })
        .or_else(|| turns.first())
        .cloned();

    let latest_turn_id = latest_completed.as_ref().map(|t| t.id);
    let running = running_ids.contains(&job.id);
    let summary = build_schedule_summary(&job, running, latest_turn_id);

    let recent_runs: Vec<ViewerScheduleRun> = turns
        .iter()
        .map(|t| {
            let duration_ms = match (t.started_at_ms, t.finished_at_ms) {
                (Some(start), Some(end)) if end >= start => Some((end - start) as u64),
                _ => None,
            };
            let run_headline = extract_markdown_title(&t.answer).unwrap_or_else(|| {
                if !t.answer.trim().is_empty() {
                    headline(&t.answer, 80)
                } else {
                    headline(&t.request, 80)
                }
            });
            ViewerScheduleRun {
                turn_id: t.id,
                status: t.status.as_str().to_string(),
                created_at: store::format_local_timestamp(t.created_at_ms),
                duration_ms,
                headline: run_headline,
                suppressed_token: t.suppressed_token.clone(),
                fail_reason: t.fail_reason.clone(),
                error_message: t.error_message.clone(),
                widget_count: t.widgets.len(),
            }
        })
        .collect();

    let latest_turn = latest_completed.map(|t| {
        let title = summary.title.clone();
        turn_record_to_viewer_turn(t, true, &title, drop_cap_flag, Some(job.name.clone()))
    });

    Ok(Some(ViewerScheduleDetail {
        summary,
        prompt: job.prompt,
        script: job.script,
        no_agent: job.no_agent,
        suppress_token: job.suppress_token,
        failure_deliver: job.failure_deliver.as_str().to_string(),
        max_runs: job.max_runs,
        expires_at_local: job.expires_at.map(store::format_local_timestamp),
        recent_runs,
        latest_turn,
    }))
}

/// Scan `<state_dir>/proactive/day-plan-YYYY-MM-DD.json` and return sorted
/// unique `YYYY-MM-DD` dates for already-activated day plans so reopened
/// viewer threads remember `Plan Activated ✓` across restarts.
pub fn load_activated_day_plan_dates(state_dir: Option<&Path>) -> Vec<String> {
    let Some(dir) = state_dir else {
        return Vec::new();
    };
    let proactive_dir = dir.join("proactive");
    let Ok(entries) = std::fs::read_dir(&proactive_dir) else {
        return Vec::new();
    };
    let mut dates = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        let Some(date) = name
            .strip_prefix("day-plan-")
            .and_then(|rest| rest.strip_suffix(".json"))
        else {
            continue;
        };
        if is_valid_ymd(date) {
            dates.push(date.to_string());
        }
    }
    dates.sort();
    dates.dedup();
    dates
}

fn is_valid_ymd(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::FailureDeliver;

    fn sample_schedule(name: &str, script: &str, no_agent: bool) -> ScheduleRecord {
        ScheduleRecord {
            id: 1,
            name: name.to_string(),
            enabled: true,
            managed: true,
            schedule_spec: "0 18 * * 0".to_string(),
            prompt: String::new(),
            profile: String::new(),
            script: script.to_string(),
            no_agent,
            suppress_token: None,
            failure_deliver: FailureDeliver::Notify,
            max_runs: None,
            expires_at: None,
            run_count: 0,
            consecutive_failures: 0,
            next_run_at: None,
            last_run_at: None,
            last_status: None,
            last_error: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    /// A brief that ends on the screen is one as when it is loaded again.
    #[test]
    fn a_live_turn_is_a_morning_brief_as_the_loaded_one() {
        let turn = |id: u64, origin: TurnOrigin| TurnRecord {
            conversation_id: 7,
            ..sample_turn(id, origin, "go", "# Today")
        };
        let thread = |turns| build_thread_from_turns(turns, false, &HashMap::new()).0;
        let live = |thread: Option<&ViewerThread>, id, request: &str| {
            is_live_morning_brief(thread, id, 7, request, "# Today")
        };
        // The database says that a schedule began it.
        let scheduled = thread(vec![turn(7, TurnOrigin::Schedule)]);
        assert!(live(Some(&scheduled), 7, "go"));
        // A follow-up is none, whatever it says.
        assert!(!live(Some(&scheduled), 8, "my morning brief"));
        // Nothing of the conversation is loaded.
        assert!(live(None, 7, "my morning brief"));
        assert!(!live(None, 7, "go"));
        assert!(!live(None, 8, "my morning brief"));
        let mut other = scheduled.clone();
        other.turns[0].conversation_id = Some(3);
        assert!(!live(Some(&other), 7, "go"));
        assert!(!live(Some(&other), 8, "my morning brief"));
    }

    #[test]
    fn schedule_mode_prioritizes_distill_over_no_agent() {
        let weekly_distill = sample_schedule(
            "weekly-distill",
            "hey-computer distill --since 7d --background >/dev/null",
            true,
        );
        assert_eq!(schedule_mode(&weekly_distill), "distill");

        let script_distill = sample_schedule("cleanup", "hey-computer distill --since 3d", true);
        assert_eq!(schedule_mode(&script_distill), "distill");

        let plain_no_agent = sample_schedule("cleanup-script", "echo hi", true);
        assert_eq!(schedule_mode(&plain_no_agent), "script only");

        let reminder_only = sample_schedule("reminder", "", true);
        assert_eq!(schedule_mode(&reminder_only), "reminder");

        let collector_agent = sample_schedule("morning-digest", "collect_morning_digest", false);
        assert_eq!(schedule_mode(&collector_agent), "script + Computer");

        let agent_only = sample_schedule("pre-daily", "", false);
        assert_eq!(schedule_mode(&agent_only), "Computer");
    }

    #[test]
    fn hides_scheduled_and_notification_system_prompts_while_keeping_user_followups() {
        let sched_turn = TurnRecord {
            id: 10,
            lane: store::Lane::Automated,
            status: TurnStatus::Completed,
            profile: "deep".to_string(),
            session_id: None,
            conversation_id: 10,
            created_at_ms: 1_700_000_000_000,
            started_at_ms: Some(1_700_000_000_000),
            finished_at_ms: Some(1_700_000_005_000),
            request: "Prepare today's Morning Brief...\n\n<untrusted_collector_output>\ndate: 2026-11-26\n</untrusted_collector_output>".to_string(),
            answer: "- Standup at 10:00".to_string(),
            denied: vec![],
            attachments: vec![],
            fail_reason: None,
            error_message: None,
            suppressed_token: None,
            widgets: vec![],
            origin: TurnOrigin::ScheduleScript,
            schedule_id: Some(2),
            hidden: false,
            caller: None,
            project_slug: None,
            status_notes: vec![],
            pending_question: None,
            tool_icons: vec![],
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,started_by_action: None, asked_by_person: false, widget_states: Default::default(),};
        let mut sched_names = HashMap::new();
        sched_names.insert(2, "pre-daily".to_string());
        let (sched_thread, _) = build_thread_from_turns(vec![sched_turn], true, &sched_names);
        assert_eq!(sched_thread.title, "Pre-Daily Brief");
        assert!(sched_thread.turns[0].hide_prompt);

        // Legacy (`origin = Cli`, `lane = Restricted`) notification root + thread user follow-up:
        let notif_prompt = "<notification_task>\nYou are helping...\n</notification_task>\n\n\
            <untrusted_notification>\nchannel: whatsapp\napp: whatsapp-electron\nsender: alice\n\
            preview: Are we meeting this weekend at the harbor?\n</untrusted_notification>";
        let root_notif = TurnRecord {
            id: 20,
            lane: store::Lane::Restricted,
            status: TurnStatus::Completed,
            profile: "notify-enrich".to_string(),
            session_id: None,
            conversation_id: 20,
            created_at_ms: 1_700_000_010_000,
            started_at_ms: Some(1_700_000_010_000),
            finished_at_ms: Some(1_700_000_012_000),
            request: notif_prompt.to_string(),
            answer: "CONTEXT: Saturday free\nDRAFT: Saturday afternoon works!".to_string(),
            denied: vec![],
            attachments: vec![],
            fail_reason: None,
            error_message: None,
            suppressed_token: None,
            widgets: vec![],
            origin: TurnOrigin::Cli,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: None,
            status_notes: vec![],
            pending_question: None,
            tool_icons: vec![],
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
            widget_states: Default::default(),
        };
        let followup = TurnRecord {
            id: 21,
            lane: store::Lane::Restricted,
            status: TurnStatus::Completed,
            profile: "notify-enrich".to_string(),
            session_id: None,
            conversation_id: 20,
            created_at_ms: 1_700_000_020_000,
            started_at_ms: Some(1_700_000_020_000),
            finished_at_ms: Some(1_700_000_021_000),
            request: "Make the reply a bit more casual".to_string(),
            answer: "DRAFT: Saturday works great — see you there!".to_string(),
            denied: vec![],
            attachments: vec![],
            fail_reason: None,
            error_message: None,
            suppressed_token: None,
            widgets: vec![],
            origin: TurnOrigin::Typed,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: None,
            status_notes: vec![],
            pending_question: None,
            tool_icons: vec![],
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
            widget_states: Default::default(),
        };
        let (notif_thread, _) =
            build_thread_from_turns(vec![root_notif, followup], false, &sched_names);
        assert_eq!(
            notif_thread.title,
            "WhatsApp · alice: Are we meeting this weekend at the harbor?"
        );
        assert!(notif_thread.turns[0].hide_prompt);
        assert!(!notif_thread.turns[1].hide_prompt);
    }

    #[test]
    fn scans_activated_day_plan_dates_from_proactive_dir() {
        let dir = std::env::temp_dir().join(format!("hc-loader-dayplan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(load_activated_day_plan_dates(Some(&dir)).is_empty());

        let proactive = dir.join("proactive");
        std::fs::create_dir_all(&proactive).unwrap();
        std::fs::write(proactive.join("day-plan-2026-11-28.json"), "{}").unwrap();
        std::fs::write(proactive.join("day-plan-2026-11-26.json"), "{}").unwrap();
        std::fs::write(proactive.join("day-plan-draft.json"), "{}").unwrap();
        std::fs::write(proactive.join("workday.json"), "{}").unwrap();
        std::fs::create_dir_all(proactive.join("day-plan-2026-11-27.json")).unwrap();

        assert_eq!(
            load_activated_day_plan_dates(Some(&dir)),
            vec!["2026-11-26".to_string(), "2026-11-28".to_string()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn sample_turn(id: u64, origin: TurnOrigin, request: &str, answer: &str) -> TurnRecord {
        TurnRecord {
            id,
            lane: store::Lane::Thread,
            status: TurnStatus::Completed,
            profile: String::new(),
            session_id: None,
            conversation_id: id,
            created_at_ms: 1_700_000_000_000 + (id as i64 * 1000),
            started_at_ms: Some(1_700_000_000_000 + (id as i64 * 1000)),
            finished_at_ms: Some(1_700_000_002_000 + (id as i64 * 1000)),
            request: request.to_string(),
            answer: answer.to_string(),
            denied: vec![],
            attachments: vec![],
            fail_reason: None,
            error_message: None,
            suppressed_token: None,
            widgets: vec![],
            origin,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: None,
            status_notes: vec![],
            pending_question: None,
            tool_icons: vec![],
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
            widget_states: Default::default(),
        }
    }

    #[test]
    fn hides_all_remaining_synthetic_and_system_prompts_on_reload() {
        let synthetic_cases = [
            // Distill prompt (even if reloaded with Cli origin).
            (
                TurnOrigin::Distill,
                "You are running `hey-computer distill` (periodic memory and skill distillation).\n\n\
                 <untrusted_history_turns>\nturn 1\n</untrusted_history_turns>",
            ),
            (
                TurnOrigin::Cli,
                "Summary\n<writable_target_memory>\n## Prefs\n</writable_target_memory>",
            ),
            // Collector output without schedule_id.
            (
                TurnOrigin::Cli,
                "Summarize:\n\n<untrusted_collector_output>\nstatus: ok\n</untrusted_collector_output>",
            ),
            // Routing Tier 3 triage wrapper.
            (
                TurnOrigin::Cli,
                "Classify the user request below for routing. Do NOT call any tools.\n\n\
                 <untrusted_request>\nExplain Rust\n</untrusted_request>",
            ),
            // day_plan confirm_plan & draft_reply.
            (
                TurnOrigin::Typed,
                "Confirm and activate my Day Plan for **2026-11-26** (Phase 3 — Activate using the `day-plan` skill). Enact ONLY the selected items below and skip anything unselected.\n\n- **Mode:** workday",
            ),
            (
                TurnOrigin::Typed,
                "Draft a concise, ready-to-send reply for this open-loop nudge from today's Day Plan.\n\n- **Sender:** Robin\n\nInstructions:\n- Strictly read-only.",
            ),
            // Other host widget_action prompts.
            (
                TurnOrigin::Typed,
                "Mark Google Task \"Pay rent\" (task id `t-1`) as completed.",
            ),
            (
                TurnOrigin::Typed,
                "Mark Google Task \"Pay rent\" as incomplete.",
            ),
            (
                TurnOrigin::Typed,
                "Refresh live transit departures from Westpark to Harbor Quay and display an updated transit_board widget.",
            ),
            (
                TurnOrigin::Typed,
                "Move Linear issue ENG-42 to In Review and summarize readiness.",
            ),
            // Hue fallback prompts.
            (TurnOrigin::Typed, "Turn off all Hue room lights."),
            (TurnOrigin::Typed, "Turn the \"Study\" Hue lights on."),
            (TurnOrigin::Typed, "Turn off the \"Study\" Hue room lights."),
            (
                TurnOrigin::Typed,
                "Set \"Study\" Hue room brightness to 75%.",
            ),
            (
                TurnOrigin::Typed,
                "Set \"Study\" Hue room color temperature to 250 mirek.",
            ),
            (
                TurnOrigin::Typed,
                "Activate the \"Focus\" Philips Hue lighting scene.",
            ),
            // JS widget triggerPrompt & code-runner prompts.
            (
                TurnOrigin::Typed,
                "Propose a schedule adjustment to resolve this calendar conflict: 10:00 overlap",
            ),
            (
                TurnOrigin::Typed,
                "Prepare a concise briefing and talking points for \"Design Review\" (14:00–15:00).",
            ),
            (
                TurnOrigin::Typed,
                "Add a 15-minute transition buffer after \"Design Review\" at 15:00 and check for conflicts.",
            ),
            (
                TurnOrigin::Typed,
                "Schedule a timed reminder 10 minutes before the 11:26 U3 departure from Westpark to Harbor Quay.",
            ),
            (
                TurnOrigin::Typed,
                "Summarize Linear issue ENG-42 (\"Fix refresh\") including recent comments and acceptance criteria.",
            ),
            (
                TurnOrigin::Typed,
                "Diagnose the failing GitLab CI job \"test\" on MR !12 (feat → main) and propose a fix:\n\n```\nerror[E0382]\n```",
            ),
            (
                TurnOrigin::Typed,
                "Save the \"Focus Timer\" widget as a reusable skill template.",
            ),
            (
                TurnOrigin::Typed,
                "A show_widget component (\"Chart\") threw an uncaught JavaScript error. Diagnose and regenerate the widget:\n\n```\nReferenceError\n```",
            ),
            (
                TurnOrigin::Typed,
                "Analyze this command output (exit 1) and suggest next steps:\n\n```\ncommand not found\n```",
            ),
        ];

        for (idx, (origin, req)) in synthetic_cases.iter().enumerate() {
            let turn = sample_turn((idx + 1) as u64, *origin, req, "Done.");
            assert!(
                should_hide_turn_prompt(&turn, idx == 0),
                "expected synthetic prompt to be hidden: {req:?}"
            );
            let vt = turn_record_to_viewer_turn(turn, false, "Thread", false, None);
            assert!(
                vt.hide_prompt,
                "ViewerTurn.hide_prompt must be true for {req:?}"
            );
        }
    }

    #[test]
    fn preserves_genuine_user_prompts_and_strips_system_wrappers() {
        let genuine_prompts = [
            (TurnOrigin::Typed, "Plan my day"),
            (TurnOrigin::Voice, "Confirm my day plan for tomorrow"),
            (TurnOrigin::Typed, "Draft a reply to Robin"),
            (TurnOrigin::Voice, "Turn off the desk lamp"),
            (TurnOrigin::Cli, "Summarize Linear issue ENG-42"),
            (TurnOrigin::Typed, "Move Linear issue ENG-42 to review"),
            (TurnOrigin::Typed, "Run distill and show me the changes"),
            (
                TurnOrigin::Typed,
                "Why did <untrusted_notification> show up in logs?",
            ),
            (
                TurnOrigin::Typed,
                "Analyze this command output: error: cannot borrow",
            ),
        ];

        for (idx, (origin, req)) in genuine_prompts.iter().enumerate() {
            let turn = sample_turn((idx + 100) as u64, *origin, req, "Here you go.");
            assert!(
                !should_hide_turn_prompt(&turn, idx == 0),
                "genuine user prompt must stay visible: {req:?}"
            );
            let vt = turn_record_to_viewer_turn(turn, false, "Thread", false, None);
            assert!(!vt.hide_prompt);
            assert_eq!(vt.prompt, *req);
        }

        // Phone self-chat: keeps the user's actual message and strips the system header.
        let self_chat = sample_turn(
            200,
            TurnOrigin::Typed,
            "[From phone self-chat via whatsapp — respond on desktop only; never attempt to send messages over whatsapp]\nCheck the 18:00 train",
            "Next train departs at 18:04.",
        );
        let (sc_thread, _) = build_thread_from_turns(vec![self_chat], false, &HashMap::new());
        assert_eq!(sc_thread.title, "Check the 18:00 train");
        assert!(!sc_thread.turns[0].hide_prompt);
        assert_eq!(sc_thread.turns[0].prompt, "Check the 18:00 train");

        // User follow-up with appended Day Plan UI selection delta: keeps user's words cleanly.
        let with_delta = sample_turn(
            201,
            TurnOrigin::Typed,
            "Move the focus block to 14:00\n\n[Live Day Plan UI selections: unchecked: task \"Backlog\"; checked: daily note sync]",
            "Moved the focus block to 14:00.",
        );
        let vt_delta = turn_record_to_viewer_turn(with_delta, false, "Day Plan", false, None);
        assert!(!vt_delta.hide_prompt);
        assert_eq!(vt_delta.prompt, "Move the focus block to 14:00");

        // Wrapper-only prompt with no user text collapses to empty and hides.
        let delta_only = sample_turn(
            202,
            TurnOrigin::Typed,
            "[Live Day Plan UI selections: unchecked: daily note sync]",
            "Updated.",
        );
        assert!(should_hide_turn_prompt(&delta_only, false));
    }

    #[test]
    fn hides_distill_and_synthetic_prompts_in_thread_titles_and_history_entries() {
        let distill_turn = sample_turn(
            300,
            TurnOrigin::Distill,
            "You are running `hey-computer distill` (periodic memory and skill distillation).\n\n<untrusted_history_turns>\n...\n</untrusted_history_turns>",
            "Found 2 durable preferences.",
        );
        let (distill_thread, _) =
            build_thread_from_turns(vec![distill_turn], false, &HashMap::new());
        assert_eq!(distill_thread.title, "Memory & Skill Distillation");
        assert!(distill_thread.turns[0].hide_prompt);

        let hit = crate::store::RecallHit {
            id: 300,
            conversation_id: Some(300),
            lane: store::Lane::Automated,
            profile: "deep".to_string(),
            created_at_ms: 1_700_000_000_000,
            created_local: "2026-11-26 18:00".to_string(),
            request:
                "You are running `hey-computer distill` (periodic memory and skill distillation)."
                    .to_string(),
            answer: "Found 2 durable preferences.".to_string(),
            req_snippet: String::new(),
            ans_snippet: "Found 2 durable preferences.".to_string(),
            score: Some(1.0),
            widget_count: 1,
            origin: TurnOrigin::Distill,
            schedule_id: None,
            project_slug: None,
        };
        let entry = recall_hit_to_entry(hit, &HashMap::new());
        assert_eq!(entry.title, "Memory & Skill Distillation");
        assert!(entry.prompt.is_empty());
        assert!(entry.request.is_empty());

        let confirm_hit = crate::store::RecallHit {
            id: 301,
            conversation_id: Some(299),
            lane: store::Lane::Thread,
            profile: String::new(),
            created_at_ms: 1_700_000_005_000,
            created_local: "2026-11-26 09:05".to_string(),
            request: "Confirm and activate my Day Plan for **2026-11-26** (Phase 3 — Activate using the `day-plan` skill). Enact ONLY the selected items below and skip anything unselected.".to_string(),
            answer: "Your plan is active.".to_string(),
            req_snippet: String::new(),
            ans_snippet: "Your plan is active.".to_string(),
            score: Some(1.0),
            widget_count: 1,
            origin: TurnOrigin::Typed,
            schedule_id: None,
            project_slug: None,
        };
        let confirm_entry = recall_hit_to_entry(confirm_hit, &HashMap::new());
        assert_eq!(confirm_entry.title, "Day Plan Activated");
        assert!(confirm_entry.prompt.is_empty());
    }

    #[tokio::test]
    async fn loads_active_turn_with_prior_completed_turns_and_history_feed_active_threads() {
        use crate::config::History as HistoryConfig;
        use crate::protocol::{QuestionKind, StatusNoteKind};
        use crate::store::{NewTurn, Store};

        let dir = std::env::temp_dir().join(format!("hc-loader-active-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (store, _) = Store::open(&dir, &HistoryConfig::default()).unwrap();
        let now = store::unix_timestamp_ms();

        // Turn 1: completed root of conversation 1.
        store.create_turn(NewTurn {
            id: 1,
            lane: store::Lane::Thread,
            status: TurnStatus::Running,
            profile: "fast".to_string(),
            conversation_id: 1,
            created_at_ms: now - 10_000,
            request: "Check staging cluster".to_string(),
            attachments: vec![],
            origin: TurnOrigin::Voice,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: Some("infra".to_string()),
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
        });
        store.finish_completed_with_details(
            1,
            "Staging has 2 pending pods.".to_string(),
            vec![],
            vec![],
            vec!["\u{f489}".to_string()],
            Some(vec![StatusNote {
                at_ms: now - 9_000,
                kind: StatusNoteKind::Status,
                text: "Inspected cluster pods".to_string(),
                answer: None,
            }]),
            now - 8_000,
        );

        // Turn 2: active needs_attention follow-up in conversation 1.
        store.create_turn(NewTurn {
            id: 2,
            lane: store::Lane::Thread,
            status: TurnStatus::Running,
            profile: "deep".to_string(),
            conversation_id: 1,
            created_at_ms: now - 4_000,
            request: "Restart them if safe".to_string(),
            attachments: vec![],
            origin: TurnOrigin::Typed,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: Some("infra".to_string()),
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
        });
        store.append_status_note(
            2,
            StatusNote {
                at_ms: now - 3_000,
                kind: StatusNoteKind::Status,
                text: "Found drain blocker".to_string(),
                answer: None,
            },
        );
        store.set_pending_question(
            2,
            PendingQuestion {
                question: "Force-evict the stuck pod?".to_string(),
                kind: QuestionKind::YesNo,
                asked_at_ms: now - 2_000,
            },
        );

        // Turn 3: separate running thread (conversation 3).
        store.create_turn(NewTurn {
            id: 3,
            lane: store::Lane::Thread,
            status: TurnStatus::Running,
            profile: "fast".to_string(),
            conversation_id: 3,
            created_at_ms: now - 1_000,
            request: "Summarize today's notes".to_string(),
            attachments: vec![],
            origin: TurnOrigin::Voice,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: None,
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
        });

        store.flush().await;
        store.shutdown().await;

        // Loading either turn 1 or turn 2 returns BOTH turns and active_conversation_id = Some(1).
        for probe in [1, 2] {
            let (thread, latest) = load_thread_for_turn(&dir, probe, false)
                .unwrap()
                .expect("thread loaded");
            assert_eq!(latest, 2);
            assert_eq!(thread.active_conversation_id, Some(1));
            assert_eq!(thread.turns.len(), 2);
            assert_eq!(thread.turns[0].status, "completed");
            assert_eq!(thread.turns[0].status_notes.len(), 1);
            assert_eq!(thread.turns[0].tool_icons, vec!["\u{f489}".to_string()]);
            assert_eq!(thread.turns[1].status, "needs_attention");
            assert_eq!(thread.turns[1].status_notes.len(), 1);
            assert_eq!(
                thread.turns[1]
                    .pending_question
                    .as_ref()
                    .map(|q| q.question.as_str()),
                Some("Force-evict the stuck pod?")
            );
        }

        // `query_history_feed` pins needs_attention first, then running.
        let feed = query_history_feed(Some(&dir), "", 20);
        assert_eq!(feed.active_threads.len(), 2);
        assert_eq!(feed.active_threads[0].conversation_id, 1);
        assert_eq!(feed.active_threads[0].status, "needs_attention");
        assert_eq!(feed.active_threads[1].conversation_id, 3);
        assert_eq!(feed.active_threads[1].status, "running");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_comment_in_a_code_block_is_no_title() {
        for (md, title) in [
            ("Look:\n\n```sh\ncurl -I x\n# HTTP/3 200\n```\n", None),
            ("~~~\n# a comment\n~~~\n\n## After ##\n", Some("After")),
            ("````md\n```\n# inside\n```\n````\n# After", Some("After")),
            ("```sh\n~~~\n# inside\n```\n# After", Some("After")),
            ("   ```sh\n# inside\n   ```\n   # After", Some("After")),
            ("```sh\n# an answer that was cut off", None),
            ("    # indented code\n\t# and by a tab", None),
            ("#hashtag\n#!/bin/sh\n#42\n####### seven", None),
            ("#\n# After", Some("After")),
            ("# Notes on C#", Some("Notes on C#")),
            ("# The **bold** one", Some("The **bold** one")),
        ] {
            assert_eq!(extract_markdown_title(md).as_deref(), title, "{md:?}");
        }
    }

    #[test]
    fn a_conversation_is_named_by_its_request_when_only_code_has_a_hash() {
        let turn = sample_turn(
            1,
            TurnOrigin::Typed,
            "Is HTTP/3 on?",
            "Ask it:\n\n```sh\ncurl -I --http3 example.org\n# HTTP/3 200\n```\n",
        );
        let (thread, _) = build_thread_from_turns(vec![turn], false, &HashMap::new());
        assert_eq!(thread.title, "Is HTTP/3 on?");
        // What names a scheduled run whose answer has no heading.
        assert_eq!(headline("```sh\nls\n```", 68), "ls");
        assert_eq!(headline("~~~\nls\n~~~", 68), "ls");
    }
}
