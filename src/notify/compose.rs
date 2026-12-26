//! Turns an event into a finished notification. Pure: no I/O, no clock.

use crate::config::ToolIcons;
use crate::notify::{APP_NAME, Notification};
use crate::present::{self, Presentation};
use crate::protocol::{
    FailReason, NodePresentation, NodePresentationKind as Kind, NodeUrgency as Urgency,
    NotificationAction, NotificationActionId as Action, NotificationPersistence as Persistence,
    QuestionKind,
};

const COMPLETION_TITLE_TARGET_CHARS: usize = 120;
const COMPLETION_TITLE_WIGGLE_CHARS: usize = 40;
const COMPLETION_TITLE_MIN_OMITTED_WORDS: usize = 5;
/// Longest title made from a request.
const REQUEST_TITLE_MAX_CHARS: usize = 60;
/// Status is replaced by the next one. This only bounds a popup whose daemon died.
const PROGRESS_EXPIRE_MS: u32 = 120_000;
const NOTICE_EXPIRE_MS: u32 = 8_000;
const MINOR_NOTICE_EXPIRE_MS: u32 = 4_000;
const CANCELLED_EXPIRE_MS: u32 = 2_000;
const OPENED_EXPIRE_MS: u32 = 1_500;
const DISMISSED_EXPIRE_MS: u32 = 1_000;

/// The kind of device a notification is composed for.
#[derive(Debug, Clone, Copy)]
pub enum Target<'a> {
    /// Tool icons are Nerd Font glyphs, which only a Linux desktop can draw.
    Linux(&'a ToolIcons),
    Mac,
    Phone,
}

impl<'a> Target<'a> {
    /// From the platform a device reported when it was paired.
    pub fn for_platform(platform: &str, icons: &'a ToolIcons) -> Self {
        let platform = platform.to_ascii_lowercase();
        if platform.contains("mac") || platform.contains("darwin") {
            Self::Mac
        } else if platform.contains("android") {
            Self::Phone
        } else {
            Self::Linux(icons)
        }
    }

    fn icons(self, icons: &[String]) -> &[String] {
        match self {
            Self::Linux(config) if config.enabled => icons,
            Self::Linux(_) | Self::Mac | Self::Phone => &[],
        }
    }

    fn with_icons(self, base: &str, icons: &[String]) -> String {
        let max = match self {
            Self::Linux(config) => config.max_icons,
            Self::Mac | Self::Phone => 0,
        };
        present::format_summary_with_icons(base, self.icons(icons), max)
    }
}

fn actions(ids: &[Action]) -> Vec<NotificationAction> {
    let turn_copy = &crate::copy::shared().turn;
    ids.iter()
        .map(|&id| NotificationAction {
            id,
            label: match id {
                Action::Yes => turn_copy.yes.as_str(),
                Action::No => turn_copy.no.as_str(),
                Action::Details => "Details",
                Action::Reply => "Reply",
                Action::Copy => "Copy",
                Action::Open => "Open",
                Action::Edit => "Edit",
                Action::Dismiss => "Dismiss",
            }
            .to_string(),
        })
        .collect()
}

/// The project a thread belongs to, or else its profile if that says something.
fn context_tag<'a>(project_slug: Option<&'a str>, profile: Option<&'a str>) -> Option<&'a str> {
    let clean = |s: Option<&'a str>| s.map(str::trim).filter(|s| !s.is_empty());
    clean(project_slug).or_else(|| clean(profile).filter(|p| *p != "default"))
}

fn tagged(base: &str, tag: Option<&str>) -> String {
    match tag {
        Some(tag) => format!("{base} · {tag}"),
        None => base.to_string(),
    }
}

/// The finished notification for an event, or `None` if the event shows none.
pub fn compose(event: &Presentation, target: Target<'_>) -> Option<Notification> {
    match event {
        Presentation::ThreadStatus {
            conversation_id,
            turn_id,
            profile,
            project_slug,
            status,
            icons,
        } => (!status.trim().is_empty() || !target.icons(icons).is_empty()).then(|| {
            NodePresentation {
                title: target.with_icons(
                    &tagged(
                        APP_NAME,
                        context_tag(project_slug.as_deref(), profile.as_deref()),
                    ),
                    icons,
                ),
                body: status.clone(),
                urgency: Urgency::Low,
                expire_ms: PROGRESS_EXPIRE_MS,
                conversation_id: Some(*conversation_id),
                turn_id: Some(*turn_id),
                ..Default::default()
            }
            .into()
        }),
        Presentation::ThreadQuestion {
            conversation_id,
            turn_id,
            profile: _,
            project_slug,
            question,
            kind,
        } => Some(
            NodePresentation {
                title: tagged(
                    crate::copy::shared().turn.needs_input.as_str(),
                    context_tag(project_slug.as_deref(), None),
                ),
                body: question.clone(),
                actions: actions(match kind {
                    QuestionKind::YesNo => &[Action::Yes, Action::No, Action::Details],
                    QuestionKind::Open => &[Action::Reply, Action::Open],
                }),
                persistence: Persistence::Persistent,
                conversation_id: Some(*conversation_id),
                turn_id: Some(*turn_id),
                kind: Kind::Question,
                ..Default::default()
            }
            .into(),
        ),
        Presentation::ThreadComplete {
            conversation_id,
            turn_id,
            request,
            text,
            denied,
            profile,
            project_slug,
            widgets,
            icons,
            is_voice,
            schedule,
            ..
        } => {
            let answer = text.trim();
            let refused = (!denied.is_empty()).then(|| format!("Refused: {}", denied.join(", ")));
            let on_phone = matches!(target, Target::Phone);
            let (title, body) = if on_phone || schedule.is_some() {
                // A phone shows these in a list, where the answer needs its question.
                let title = match schedule {
                    Some(name) => name.clone(),
                    None => request_title(request),
                };
                // A brief can be pages long, which would cover a desktop.
                let shown = if on_phone {
                    answer.to_string()
                } else {
                    answer_title(answer)
                };
                let body = [Some(shown), refused].into_iter().flatten();
                (
                    title,
                    body.filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                )
            } else {
                let mut title = answer_title(answer);
                if title.is_empty() {
                    title = present::thread_complete_headline(answer, widgets, request);
                }
                let tag = context_tag(project_slug.as_deref(), profile.as_deref());
                let context = target.with_icons(tag.unwrap_or_default(), icons);
                let body = [refused, Some(context.trim().to_string())]
                    .into_iter()
                    .flatten();
                (
                    title,
                    body.filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n"),
                )
            };
            Some(
                NodePresentation {
                    text: if body == answer {
                        String::new()
                    } else {
                        answer.to_string()
                    },
                    title,
                    body,
                    actions: actions(&[Action::Reply, Action::Copy, Action::Open]),
                    conversation_id: Some(*conversation_id),
                    turn_id: Some(*turn_id),
                    kind: Kind::Completion,
                    speak: *is_voice,
                    ..Default::default()
                }
                .into(),
            )
        }
        Presentation::ScheduleNotice { name, body, failed } => {
            let notice = if *failed {
                error(&format!("Schedule failed: {name}"), body)
            } else {
                NodePresentation {
                    title: name.clone(),
                    body: body.clone(),
                    actions: actions(&[Action::Copy]),
                    ..Default::default()
                }
                .into()
            };
            Some(notice)
        }
        Presentation::Failure {
            conversation_id,
            turn_id,
            reason,
            message,
            profile,
            icons,
        } => {
            let ids = (Some(*conversation_id), Some(*turn_id));
            if *reason == FailReason::Cancelled {
                return Some(ending(reason.headline(), "", CANCELLED_EXPIRE_MS, ids));
            }
            let title = tagged(reason.headline(), context_tag(None, profile.as_deref()));
            let mut failure = error(&target.with_icons(&title, icons), message);
            failure.item.actions = actions(&[Action::Open]);
            (failure.item.conversation_id, failure.item.turn_id) = ids;
            Some(failure)
        }
        Presentation::Notice {
            summary,
            body,
            urgency,
            replaces_id,
        } => {
            let mut notice = notice(summary, body, *urgency);
            notice.item.conversation_id = *replaces_id;
            Some(notice)
        }
        Presentation::Error {
            summary,
            body,
            replaces_id,
        } => {
            let mut notice = error(summary, body);
            notice.item.conversation_id = *replaces_id;
            Some(notice)
        }
        Presentation::DraftReady {
            id: _,
            turn_id,
            token,
            channel,
            sender,
            context_note,
            draft_text,
            readonly: _,
        } => {
            let (context, draft) = (context_note.trim(), draft_text.trim());
            let mut body = Vec::new();
            if !context.is_empty() {
                body.push(format!("✦ {context}"));
            }
            if !draft.is_empty() {
                body.push(draft.to_string());
            }
            // Never a button that sends: the messenger bridges are read-only.
            let mut ids = Vec::with_capacity(3);
            if !draft.is_empty() {
                ids.push(Action::Copy);
            }
            if turn_id.is_some() {
                ids.push(Action::Edit);
            }
            ids.push(Action::Dismiss);
            let channel_label = crate::notify_filter::pretty_notification_app_label(channel, "");
            let mut notification = Notification::from(NodePresentation {
                title: format!("Draft ({channel_label}): {sender}"),
                body: body.join("\n"),
                text: draft.to_string(),
                actions: actions(&ids),
                turn_id: *turn_id,
                kind: Kind::Draft,
                ..Default::default()
            });
            notification.draft_token = Some(token.clone());
            Some(notification)
        }
        Presentation::DismissThreadQuestion { conversation_id } => {
            Some(dismissal(*conversation_id, None))
        }
        Presentation::ThreadSilentComplete {
            conversation_id,
            turn_id,
        } => Some(dismissal(*conversation_id, Some(*turn_id))),
        Presentation::SpeechStart { .. }
        | Presentation::SpeechChunk { .. }
        | Presentation::SpeechFinish { .. } => None,
    }
}

/// Something went wrong outside a turn, or in a way that has no turn to name.
pub fn error(title: &str, body: &str) -> Notification {
    NodePresentation {
        title: title.to_string(),
        body: body.to_string(),
        persistence: Persistence::Error,
        expire_ms: NOTICE_EXPIRE_MS,
        ..Default::default()
    }
    .into()
}

/// A short notice outside a turn.
pub fn notice(title: &str, body: &str, urgency: Urgency) -> Notification {
    NodePresentation {
        title: title.to_string(),
        body: body.to_string(),
        urgency,
        expire_ms: match urgency {
            Urgency::Low => MINOR_NOTICE_EXPIRE_MS,
            Urgency::Normal => NOTICE_EXPIRE_MS,
        },
        ..Default::default()
    }
    .into()
}

/// The agent's own words from the tool `host_present`, unchanged.
pub fn message(
    title: String,
    body: String,
    conversation_id: u64,
    turn_id: u64,
    speak: bool,
) -> NodePresentation {
    NodePresentation {
        title,
        body,
        actions: actions(&[Action::Open]),
        conversation_id: Some(conversation_id),
        turn_id: Some(turn_id),
        speak,
        ..Default::default()
    }
}

/// The answer opened in the viewer, which ends the status popup of its turn.
pub fn opened(headline: &str, conversation_id: u64, turn_id: u64) -> Notification {
    let ids = (Some(conversation_id), Some(turn_id));
    ending("Answer opened", headline, OPENED_EXPIRE_MS, ids)
}

/// Takes down what is up for a conversation: its question was answered
/// elsewhere, or (with a turn) the turn ended without anything to say.
pub fn dismissal(conversation_id: u64, turn_id: Option<u64>) -> Notification {
    let title = match turn_id {
        Some(_) => "Done",
        None => "Reply received",
    };
    ending(
        title,
        "",
        DISMISSED_EXPIRE_MS,
        (Some(conversation_id), turn_id),
    )
}

fn ending(
    title: &str,
    body: &str,
    expire_ms: u32,
    (conversation_id, turn_id): (Option<u64>, Option<u64>),
) -> Notification {
    let mut notification = Notification::from(NodePresentation {
        title: title.to_string(),
        body: body.to_string(),
        urgency: Urgency::Low,
        persistence: Persistence::Brief,
        expire_ms,
        conversation_id,
        turn_id,
        ..Default::default()
    });
    notification.only_replace = true;
    notification
}

/// Fill in what a server older than this node leaves out: it sends an answer as
/// `body` without a title, and never any buttons. Needed whenever the nodes are
/// updated first, which they have to be, and after a rollback of the server.
pub fn complete_legacy(mut item: NodePresentation) -> NodePresentation {
    let from_old_server = item.actions.is_empty()
        && item.text.is_empty()
        && item.persistence == Persistence::Default
        && item.expire_ms == 0;
    if !from_old_server || item.is_progress() {
        return item;
    }
    if item.kind == Kind::Completion && item.title.trim().is_empty() {
        item.title = answer_title(&item.body);
        item.text = std::mem::take(&mut item.body);
    }
    item.actions = actions(match (item.kind, item.turn_id) {
        (_, None) => &[],
        (Kind::Completion, Some(_)) => &[Action::Reply, Action::Copy, Action::Open],
        (Kind::Notification | Kind::Question | Kind::Draft, Some(_)) => &[Action::Open],
    });
    item
}

fn request_title(request: &str) -> String {
    let compact = request.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return APP_NAME.to_string();
    }
    present::truncate(&compact, REQUEST_TITLE_MAX_CHARS)
}

fn strip_atx_heading(line: &str) -> &str {
    let trimmed = line.trim_start_matches(' ');
    let indent = line.len() - trimmed.len();
    if indent > 3 {
        return line;
    }
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return line;
    }
    let after = &trimmed[hashes..];
    if after.is_empty() {
        return "";
    }
    if !after.starts_with([' ', '\t']) {
        return line;
    }
    let inner = after.trim();
    let without_trailing_hashes = inner.trim_end_matches('#');
    if without_trailing_hashes.is_empty() {
        ""
    } else if without_trailing_hashes.len() < inner.len()
        && without_trailing_hashes.ends_with([' ', '\t'])
    {
        without_trailing_hashes.trim_end()
    } else {
        inner
    }
}

fn parse_fence_delimiter(line: &str) -> Option<(u8, usize, bool)> {
    let trimmed = line.trim_start_matches(' ');
    let indent = line.len() - trimmed.len();
    if indent > 3 {
        return None;
    }
    let first = match trimmed.as_bytes().first() {
        Some(&b'`') => b'`',
        Some(&b'~') => b'~',
        _ => return None,
    };
    let run = trimmed.bytes().take_while(|&b| b == first).count();
    if run < 3 {
        return None;
    }
    let rest = &trimmed[run..];
    // CommonMark §4.5: backtick code fences cannot contain backticks in the info string.
    if first == b'`' && rest.contains('`') {
        return None;
    }
    Some((first, run, rest.trim().is_empty()))
}

fn normalize_completion_text(raw_text: &str) -> String {
    let mut flattened = String::with_capacity(raw_text.len());
    let mut open_fence: Option<(u8, usize)> = None;

    for raw_line in raw_text.lines() {
        if let Some((marker, run, empty_info)) = parse_fence_delimiter(raw_line) {
            match open_fence {
                Some((open_marker, open_run)) => {
                    if marker == open_marker && run >= open_run && empty_info {
                        open_fence = None;
                        continue;
                    }
                }
                None => {
                    open_fence = Some((marker, run));
                    continue;
                }
            }
        }
        let cleaned = if open_fence.is_some() {
            raw_line
        } else {
            strip_atx_heading(raw_line)
        };
        if cleaned.trim().is_empty() {
            continue;
        }
        if !flattened.is_empty() {
            flattened.push(' ');
        }
        for ch in cleaned.chars() {
            if !ch.is_control() || ch.is_whitespace() {
                flattened.push(ch);
            }
        }
    }

    present::strip_speech_markdown(&flattened)
}

/// The answer as a title, shortened at a word.
///
/// - Normalizes inline Markdown clutter (bold, italic, backticks, headings,
///   links) and collapses runs of whitespace/newlines into single spaces.
/// - Stays whole when the normalized text fits within
///   `COMPLETION_TITLE_TARGET_CHARS + COMPLETION_TITLE_WIGGLE_CHARS`, or when
///   cutting it at `COMPLETION_TITLE_TARGET_CHARS` would omit fewer than
///   `COMPLETION_TITLE_MIN_OMITTED_WORDS` words or at most
///   `COMPLETION_TITLE_WIGGLE_CHARS` characters.
/// - Otherwise trims trailing `,`, `;`, `:`, `.` from the prefix and appends `"…"`.
fn answer_title(raw_text: &str) -> String {
    let normalized = normalize_completion_text(raw_text);
    let total_chars = normalized.chars().count();
    if total_chars <= COMPLETION_TITLE_TARGET_CHARS + COMPLETION_TITLE_WIGGLE_CHARS {
        return normalized;
    }

    let words: Vec<&str> = normalized.split_whitespace().collect();
    let mut prefix = String::new();
    let mut prefix_chars = 0usize;
    let mut included_words = 0usize;

    for word in &words {
        let word_chars = word.chars().count();
        let sep_chars = usize::from(included_words > 0);
        if prefix_chars + sep_chars + word_chars <= COMPLETION_TITLE_TARGET_CHARS {
            if included_words > 0 {
                prefix.push(' ');
            }
            prefix.push_str(word);
            prefix_chars += sep_chars + word_chars;
            included_words += 1;
        } else {
            break;
        }
    }

    if included_words == 0 {
        let first_word = words.first().copied().unwrap_or("");
        prefix = first_word
            .chars()
            .take(COMPLETION_TITLE_TARGET_CHARS.saturating_sub(1))
            .collect();
        let omitted_chars = total_chars.saturating_sub(prefix.chars().count());
        if omitted_chars <= COMPLETION_TITLE_WIGGLE_CHARS {
            return normalized;
        }
    } else {
        let omitted_words = words.len().saturating_sub(included_words);
        let omitted_chars = total_chars.saturating_sub(prefix_chars).saturating_sub(1);
        if omitted_words < COMPLETION_TITLE_MIN_OMITTED_WORDS
            || omitted_chars <= COMPLETION_TITLE_WIGGLE_CHARS
        {
            return normalized;
        }
    }

    let trimmed_prefix =
        prefix.trim_end_matches(|c: char| matches!(c, ',' | ';' | ':' | '.') || c.is_whitespace());
    format!("{trimmed_prefix}…")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const ALL_TARGETS: [&str; 3] = ["linux", "macos", "android"];

    fn show(event: &Presentation, platform: &str) -> NodePresentation {
        let icons = ToolIcons {
            enabled: true,
            ..ToolIcons::default()
        };
        compose(event, Target::for_platform(platform, &icons))
            .expect("shows a notification")
            .item
    }

    fn labels(item: &NodePresentation) -> Vec<&str> {
        item.actions.iter().map(|a| a.label.as_str()).collect()
    }

    fn answer(text: &str) -> Presentation {
        Presentation::ThreadComplete {
            conversation_id: 1,
            turn_id: 2,
            request: "What is the\nweather?".to_string(),
            text: text.to_string(),
            denied: Vec::new(),
            profile: Some("fast".to_string()),
            project_slug: Some("home".to_string()),
            widgets: Vec::new(),
            icons: vec!["W".to_string()],
            elapsed: Duration::from_secs(1),
            is_voice: false,
            fast_return_secs: 8.0,
            schedule: None,
        }
    }

    fn status() -> Presentation {
        Presentation::ThreadStatus {
            conversation_id: 1,
            turn_id: 2,
            profile: Some("default".to_string()),
            project_slug: Some("home".to_string()),
            status: "Reading the calendar".to_string(),
            icons: vec!["W".to_string()],
        }
    }

    fn question(kind: QuestionKind) -> Presentation {
        Presentation::ThreadQuestion {
            conversation_id: 1,
            turn_id: 2,
            profile: None,
            project_slug: Some("home".to_string()),
            question: "Restart it?".to_string(),
            kind,
        }
    }

    fn failure(reason: FailReason) -> Presentation {
        Presentation::Failure {
            conversation_id: 1,
            turn_id: 2,
            reason,
            message: "Took longer than 120 s".to_string(),
            profile: None,
            icons: vec!["W".to_string()],
        }
    }

    fn draft(text: &str, turn_id: Option<u64>) -> Presentation {
        Presentation::DraftReady {
            id: 7,
            turn_id,
            token: "token".to_string(),
            channel: "signal".to_string(),
            sender: "Carol".to_string(),
            context_note: "Asks about Friday".to_string(),
            draft_text: text.to_string(),
            readonly: true,
        }
    }

    #[test]
    fn status_names_the_app_and_the_project_and_has_no_buttons() {
        assert_eq!(show(&status(), "linux").title, "Hey Computer · home  W");
        for platform in ["macos", "android"] {
            assert_eq!(show(&status(), platform).title, "Hey Computer · home");
        }
        for platform in ALL_TARGETS {
            let item = show(&status(), platform);
            assert_eq!(item.body, "Reading the calendar");
            assert!(item.actions.is_empty() && item.is_progress());
        }
    }

    #[test]
    fn questions_have_the_same_words_and_buttons_everywhere() {
        for platform in ALL_TARGETS {
            let yes_no = show(&question(QuestionKind::YesNo), platform);
            assert_eq!(yes_no.title, "Needs your input · home");
            assert_eq!(yes_no.body, "Restart it?");
            assert_eq!(labels(&yes_no), ["Yes", "No", "Details"]);
            assert_eq!(yes_no.persistence, Persistence::Persistent);
            let open = show(&question(QuestionKind::Open), platform);
            assert_eq!(open.title, yes_no.title);
            assert_eq!(labels(&open), ["Reply", "Open"]);
        }
    }

    #[test]
    fn an_answer_is_the_title_on_a_desktop_and_the_body_on_a_phone() {
        let event = answer("**Sunny**, 18 degrees.");
        let linux = show(&event, "linux");
        let mac = show(&event, "macos");
        let phone = show(&event, "android");
        assert_eq!(linux.title, "Sunny, 18 degrees.");
        assert_eq!(linux.body, "home  W");
        assert_eq!(
            (mac.title.as_str(), mac.body.as_str()),
            ("Sunny, 18 degrees.", "home")
        );
        assert_eq!(phone.title, "What is the weather?");
        assert_eq!(phone.body, "**Sunny**, 18 degrees.");
        for item in [linux, mac, phone] {
            assert_eq!(labels(&item), ["Reply", "Copy", "Open"]);
            assert_eq!(
                item.full_text(),
                "**Sunny**, 18 degrees.",
                "copied as written"
            );
        }
    }

    #[test]
    fn refused_tools_are_named() {
        let mut event = answer("Done.");
        if let Presentation::ThreadComplete { denied, .. } = &mut event {
            denied.push("rm".to_string());
        }
        for platform in ALL_TARGETS {
            assert!(show(&event, platform).body.contains("Refused: rm"));
        }
    }

    #[test]
    fn a_schedule_is_named_and_only_a_phone_gets_all_of_it() {
        let long = "word ".repeat(200);
        let mut event = answer(&long);
        if let Presentation::ThreadComplete { schedule, .. } = &mut event {
            *schedule = Some("Morning brief".to_string());
        }
        for platform in ALL_TARGETS {
            let item = show(&event, platform);
            assert_eq!(item.title, "Morning brief");
            assert_eq!(item.full_text(), long.trim());
            assert_eq!(item.body.len() < 200, platform != "android");
        }

        let notice = |failed| Presentation::ScheduleNotice {
            name: "Backup".to_string(),
            body: "Disk is full".to_string(),
            failed,
        };
        for platform in ALL_TARGETS {
            assert_eq!(show(&notice(false), platform).title, "Backup");
            let failed = show(&notice(true), platform);
            assert_eq!(failed.title, "Schedule failed: Backup");
            assert_eq!(failed.persistence, Persistence::Error);
        }
    }

    #[test]
    fn a_failure_stays_and_a_cancelled_turn_only_ends_its_popup() {
        for platform in ALL_TARGETS {
            let item = show(&failure(FailReason::Timeout), platform);
            assert!(item.title.starts_with(FailReason::Timeout.headline()));
            assert_eq!(item.body, "Took longer than 120 s");
            assert_eq!(labels(&item), ["Open"]);
            assert_eq!(item.persistence, Persistence::Error);
        }
        let cancelled = compose(&failure(FailReason::Cancelled), Target::Mac).unwrap();
        assert!(cancelled.only_replace && cancelled.item.actions.is_empty());
    }

    #[test]
    fn a_draft_never_offers_to_send() {
        for platform in ALL_TARGETS {
            let item = show(&draft("See you Friday.", Some(2)), platform);
            assert_eq!(item.title, "Draft (Signal): Carol");
            assert_eq!(item.body, "✦ Asks about Friday\nSee you Friday.");
            assert_eq!(item.full_text(), "See you Friday.");
            assert_eq!(labels(&item), ["Copy", "Edit", "Dismiss"]);
            assert_eq!(labels(&show(&draft("", None), platform)), ["Dismiss"]);
        }
    }

    #[test]
    fn speech_shows_nothing() {
        let event = Presentation::SpeechChunk {
            id: 1,
            delta: "Hello".to_string(),
        };
        assert!(compose(&event, Target::Mac).is_none());
    }

    /// A server from before the buttons sends only these fields.
    fn from_an_old_server(kind: Kind, title: &str, body: &str) -> NodePresentation {
        complete_legacy(NodePresentation {
            title: title.to_string(),
            body: body.to_string(),
            kind,
            conversation_id: Some(1),
            turn_id: Some(2),
            ..Default::default()
        })
    }

    #[test]
    fn notifications_of_an_older_server_are_completed() {
        let answer = from_an_old_server(Kind::Completion, "", "All **good**.");
        assert_eq!(
            (answer.title.as_str(), answer.body.as_str()),
            ("All good.", "")
        );
        assert_eq!(answer.full_text(), "All **good**.");
        assert_eq!(labels(&answer), ["Reply", "Copy", "Open"]);

        let titled = from_an_old_server(Kind::Completion, "Morning brief", "Sunny.");
        assert_eq!(
            (titled.title.as_str(), titled.body.as_str()),
            ("Morning brief", "Sunny.")
        );

        let question = from_an_old_server(Kind::Question, "Question", "Restart it?");
        assert_eq!(
            (question.title.as_str(), question.body.as_str()),
            ("Question", "Restart it?")
        );
        assert_eq!(labels(&question), ["Open"]);
    }

    #[test]
    fn a_new_notification_is_not_completed_again() {
        for platform in ALL_TARGETS {
            for event in [
                answer("Done."),
                status(),
                question(QuestionKind::YesNo),
                failure(FailReason::Timeout),
                draft("Hi", Some(2)),
            ] {
                let item = show(&event, platform);
                assert_eq!(complete_legacy(item.clone()), item);
            }
        }
    }

    #[test]
    fn an_answer_is_shortened_at_a_word_and_not_for_a_few_words() {
        // 1. Short plain answer -> title-only, no body.
        assert_eq!(
            answer_title("Paused Spotify on workstation."),
            "Paused Spotify on workstation."
        );

        // 2. Markdown clutter is flattened, raw `<` / `&` stay unescaped, `#42` & `# C#` preserved.
        let md = "# Status Update ##\n\nAll **unit tests** & *checks* passed for `foo_bar` in #42 — see [docs](https://example.com/docs).\n```sh\necho <ok>\n```\n";
        assert_eq!(
            answer_title(md),
            "Status Update All unit tests & checks passed for foo_bar in #42 — see docs. echo <ok>"
        );
        assert_eq!(answer_title("# C#\nReady."), "C# Ready.");

        // 3. Wiggle room: 135-char and 150-char answers where cutting at 120 would chop 3-4 words
        // stay intact as title-only (NOT cut off).
        let borderline_135 = "Completed the background cache refresh across all primary storage nodes and verified checksum consistency for every active partition now.";
        assert!((130..=145).contains(&borderline_135.chars().count()));
        assert_eq!(answer_title(borderline_135), borderline_135);

        let borderline_150 = "Finished syncing the project repositories, rebuilt the local search index from scratch, and verified that all scheduled jobs remain healthy and ready.";
        assert!((145..=160).contains(&borderline_150.chars().count()));
        assert_eq!(answer_title(borderline_150), borderline_150);

        // 4. Wiggle room: > 160 chars total, but cutting at 120 omits fewer than 5 words (< MIN_OMITTED_WORDS).
        let four_long_trailing_words = format!(
            "{} configuration synchronization verification observability",
            "word ".repeat(23).trim()
        );
        assert!(four_long_trailing_words.chars().count() > 160);
        assert_eq!(
            answer_title(&four_long_trailing_words),
            four_long_trailing_words
        );

        // 5. Wiggle room: 161 chars with exact 120-char prefix and 40-char remaining tail
        // (`omitted_chars == 40 <= COMPLETION_TITLE_WIGGLE_CHARS`).
        let exact_wiggle = format!(
            "{} a1 b2 c3 d4 e5 f6 g7 h8 i9 j0 k1 l2 m345",
            "a".repeat(120)
        );
        assert_eq!(exact_wiggle.chars().count(), 161);
        assert_eq!(answer_title(&exact_wiggle), exact_wiggle);

        // 6. Long answer (> 250 chars, 40+ words) with punctuation right at the cut boundary
        // -> clean word-boundary prefix without trailing `....` or `,...`.
        let long_answer = "The overnight backup pipeline finished processing every database snapshot across the primary cluster, and every integrity check succeeded cleanly. \
After verifying the manifest hashes against the archive store, the cleanup job pruned fourteen expired daily snapshots to reclaim forty gigabytes of disk space while preserving all weekly and monthly retention points for audit compliance.";
        assert!(long_answer.chars().count() > 250);
        assert!(long_answer.split_whitespace().count() >= 40);
        let summary = answer_title(long_answer);
        assert!(summary.ends_with('…'), "got summary: {summary:?}");
        assert!(
            !summary.ends_with(".…")
                && !summary.ends_with(",…")
                && !summary.ends_with(";…")
                && !summary.ends_with(":…"),
            "trailing punctuation must be trimmed before ellipsis: {summary:?}"
        );
        let stem = summary.strip_suffix('…').unwrap();
        assert!(stem.chars().count() <= COMPLETION_TITLE_TARGET_CHARS);
        assert!(
            long_answer.starts_with(stem),
            "summary stem must be a clean prefix of normalized text: {stem:?}"
        );

        // Explicit punctuation trim check right at 120 chars.
        let punct_at_cut = format!(
            "{} trailing, {}",
            "alpha ".repeat(18).trim(),
            "more words follow here to push well past the wiggle room threshold easily today"
        );
        let punct_summary = answer_title(&punct_at_cut);
        assert!(
            punct_summary.ends_with("trailing…"),
            "got {punct_summary:?}"
        );

        // 7. Single giant multi-byte UTF-8 first word (> 160 chars) truncates on char boundary.
        let giant_utf8 = format!("{}…", "ä".repeat(175));
        let utf8_summary = answer_title(&giant_utf8);
        assert!(utf8_summary.ends_with('…'));
        assert_eq!(utf8_summary.chars().count(), COMPLETION_TITLE_TARGET_CHARS);
    }
}
