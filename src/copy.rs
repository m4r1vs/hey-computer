//! Shared user-facing copy loaded from `assets/copy.json`.
//!
//! `assets/copy.json` is the single source of truth for branding and recurring
//! user-facing wording across the Rust daemon/CLI/notifications, the Linux and
//! macOS apps, and the Android app. Branding invariants:
//!
//! - The app on every host is **Hey Computer**.
//! - The AI itself is **Computer** (so prompts say **Ask Computer…**, never
//!   "Ask Hey Computer" or "Ask the Computer").
//! - "Viewer" is internal development terminology and never appears in
//!   user-facing copy.

use std::sync::OnceLock;

use serde::Deserialize;

/// Raw JSON contents of `assets/copy.json`, embedded at compile time so the
/// Linux shell and Rust callers never depend on a disk read for core wording.
pub const RAW_JSON: &str = include_str!("../assets/copy.json");

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedCopy {
    pub brand: BrandCopy,
    pub ask: AskCopy,
    pub sections: SectionsCopy,
    pub list: ListCopy,
    pub schedules: SchedulesCopy,
    pub thinking: ThinkingCopy,
    pub turn: TurnCopy,
    pub composer: ComposerCopy,
    pub action: ActionCopy,
    pub time: TimeCopy,
    pub fail: FailCopy,
    pub status: StatusCopy,
    pub empty: EmptyCopy,
    pub coding: CodingCopy,
    pub menus: MenusCopy,
    pub export_sheet: ExportSheetCopy,
    pub shortcuts: ShortcutsCopy,
    pub card: CardCopy,
}

/// What the desktop apps say where an answer is written to a file.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSheetCopy {
    pub hint: String,
    pub this_answer: String,
    pub whole_conversation: String,
    pub markdown: String,
    pub web_page: String,
    pub plain_text: String,
}

/// The list of keys of the desktop apps. The keys differ, what they do has the same words.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutsCopy {
    pub hint: String,
    pub scrolling: String,
    pub this_conversation: String,
    pub composer: String,
    pub scroll: String,
    pub half_page: String,
    pub line_up: String,
    pub ends: String,
    pub history: String,
    pub go_to: String,
    pub choose: String,
    pub choose_answer: String,
    pub find: String,
    pub next_match: String,
    pub copy: String,
    pub copy_number: String,
    pub save_to_vault: String,
    pub export: String,
    pub read_aloud: String,
    pub info: String,
    pub drop_caps: String,
    pub close_window: String,
    pub write: String,
    pub answer: String,
    pub send: String,
    pub new_line: String,
    pub nudge: String,
    pub editor: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrandCopy {
    pub app: String,
    pub ai: String,
    pub window_title_with: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskCopy {
    pub action: String,
    pub placeholder: String,
    pub queue_placeholder: String,
    pub empty_subtitle: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionsCopy {
    pub conversations: String,
    pub active_conversations: String,
    pub projects: String,
    pub schedules: String,
    pub memory: String,
    pub coding: String,
    pub coding_sessions: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchedulesCopy {
    pub pause: String,
    pub paused: String,
    pub resume: String,
    pub resumed: String,
    pub delete: String,
    pub deleted: String,
    pub managed_pause_hint: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThinkingCopy {
    pub deep: String,
    pub carbon: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnCopy {
    pub thinking: String,
    pub streaming: String,
    pub queued: String,
    pub resuming: String,
    pub taken_in: String,
    pub retrying: String,
    pub waiting_for_input: String,
    pub waiting_for_coding: String,
    pub one_step: String,
    pub steps: String,
    pub show_steps: String,
    pub hide_steps: String,
    pub needs_input: String,
    pub needs_input_short: String,
    pub question: String,
    pub yes: String,
    pub no: String,
    pub answer_hint: String,
    pub other_answer_hint: String,
    pub send_answer: String,
    pub copy_answer: String,
    pub cancelled: String,
    pub failed: String,
    pub failed_detail: String,
    pub refused: String,
    pub no_output: String,
}

/// The list of conversations. In the order: questions, running, queued, finished and not seen, then
/// by day ([`TimeCopy::day`]).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListCopy {
    pub all: String,
    pub search: String,
    pub clear_search: String,
    pub searching: String,
    pub loading: String,
    pub no_matches: String,
    pub no_matches_hint: String,
    pub running: String,
    pub queued: String,
    pub more_queued: String,
    /// For whoever cannot see the mark of `HistoryItem::unseen`.
    pub unseen: String,
    /// How many conversations wait for the reader: one, or `{n}` with `need_input`.
    pub needs_input: String,
    pub need_input: String,
    /// For whoever cannot see the mark of a conversation that began with the voice.
    pub spoken: String,
    pub one_turn: String,
    pub turns: String,
    pub open: String,
    pub not_loaded: String,
    pub only_this_device: String,
}

/// The one button of the composer, and a message that waits for the running turn.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerCopy {
    pub send: String,
    pub stop: String,
    pub dictate: String,
    pub stop_dictating: String,
    pub listening: String,
    pub nothing_heard: String,
    pub queue: String,
    /// Above the messages that wait.
    pub waiting: String,
    pub nudge: String,
    pub nudge_now: String,
    pub nudge_hint: String,
    pub remove: String,
    pub edit: String,
    pub attach: String,
    pub remove_attachment: String,
    pub not_attached: String,
    pub not_sent: String,
    pub not_queued: String,
    pub not_nudged: String,
    pub not_removed: String,
    pub not_stopped: String,
    pub answer_not_sent: String,
}

/// What a button, a menu or a key does, by the same word everywhere.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionCopy {
    pub copy: String,
    pub copied: String,
    pub copy_code: String,
    pub nothing_to_copy: String,
    pub read_aloud: String,
    pub stop_reading: String,
    pub nothing_to_read: String,
    pub info: String,
    pub export: String,
    pub nothing_to_export: String,
    pub refresh: String,
    pub reply: String,
    pub answer: String,
    pub open: String,
    pub open_in_app: String,
    pub more: String,
    pub less: String,
    pub expanded: String,
    pub collapsed: String,
    pub back: String,
    pub close: String,
    pub cancel: String,
    pub done: String,
    pub save: String,
    pub find: String,
    pub shortcuts: String,
    pub not_opened: String,
}

/// Days and times of day, as [`TimeCopy::day`], [`TimeCopy::ago`] and [`TimeCopy::elapsed`] write
/// them. `tests/fixtures/copy-times.json` has the cases that all hosts follow.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeCopy {
    pub today: String,
    pub yesterday: String,
    pub day: String,
    pub day_of_year: String,
    pub just_now: String,
    pub minutes_ago: String,
    pub hours_ago: String,
    pub days_ago: String,
    pub seconds: String,
    pub minutes: String,
    pub hours: String,
    /// From Monday.
    pub weekdays: Vec<String>,
    pub months: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailCopy {
    pub cancelled: String,
    pub timeout: String,
    pub limit_reached: String,
    pub agent_down: String,
    pub keyring_locked: String,
    pub agent_error: String,
    pub denied: String,
    pub empty: String,
    pub network_error: String,
    /// The connection broke off before anything said whether a message was taken.
    pub may_have_arrived: String,
    pub unknown: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusCopy {
    pub connected: String,
    pub connecting: String,
    pub offline: String,
    pub revoked: String,
    pub error: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptyCopy {
    pub conversations: String,
    pub projects: String,
    pub schedules: String,
    pub coding_sessions: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodingCopy {
    pub takeover: String,
    pub handback: String,
}

/// The menus of the launcher (`src/menus/`). `{name}` and the like are filled in there.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenusCopy {
    pub failure: MenuFailureCopy,
    pub ask: MenuAskCopy,
    pub row: MenuRowCopy,
    pub history: MenuHistoryCopy,
    pub projects: MenuProjectsCopy,
    pub schedules: MenuSchedulesCopy,
    pub coding: MenuCodingCopy,
}

/// Why a request came to nothing, besides [`FailCopy`].
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuFailureCopy {
    pub offline: String,
    pub locked: String,
    pub unanswered: String,
    pub not_opened: String,
    pub not_copied: String,
    pub refused: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuAskCopy {
    pub about: String,
    pub about_one: String,
    pub about_many: String,
    pub about_files: String,
    pub about_items: String,
    pub reply: String,
    pub nudge: String,
    pub commands: String,
    pub commands_reply: String,
    pub locked: String,
    pub starting: String,
    pub project: String,
    pub active: String,
    pub spoken: String,
    pub overview: String,
    pub sending: String,
    pub too_many: String,
    pub too_large: String,
    pub no_conversation: String,
    pub speech_not_switched: String,
}

/// What several menus call the same.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuRowCopy {
    pub untitled: String,
    pub open: String,
    pub more: String,
    pub copy: String,
    pub copy_id: String,
    pub reply: String,
    pub ask: String,
    pub stop: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuHistoryCopy {
    pub placeholder: String,
    pub actions: String,
    pub schedules: String,
    pub one_widget: String,
    pub widgets: String,
    pub conversation: String,
    pub turn: String,
    pub open_live: String,
    pub follow_up: String,
    pub follow_up_hint: String,
    pub reply_hint: String,
    pub quick_reply: String,
    pub cancel: String,
    pub cancel_confirm: String,
    pub nothing_to_cancel: String,
    pub copy_answer: String,
    pub copy_prompt: String,
    pub copy_id: String,
    pub no_answer: String,
    pub no_prompt: String,
    pub copied_answer: String,
    pub copied_prompt: String,
    pub copied_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuProjectsCopy {
    pub placeholder: String,
    pub actions: String,
    pub empty_hint: String,
    pub active: String,
    pub planning: String,
    pub done: String,
    pub archived: String,
    pub other: String,
    pub ask: String,
    pub open_note: String,
    pub note: String,
    pub no_note: String,
    pub note_opened: String,
    pub note_not_opened: String,
    pub pin: String,
    pub unpin: String,
    pub pinned: String,
    pub unpinned: String,
    pub set_planning: String,
    pub set_active: String,
    pub set_done: String,
    pub set_archived: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuSchedulesCopy {
    pub placeholder: String,
    pub actions: String,
    pub running: String,
    pub active: String,
    pub failed: String,
    pub failing: String,
    pub last: String,
    pub all: String,
    pub all_value: String,
    pub all_hint: String,
    pub open_hint: String,
    pub run: String,
    pub triggered: String,
    pub pause: String,
    pub resume: String,
    pub latest_turn: String,
    pub delete: String,
    pub delete_confirm: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuCodingCopy {
    pub placeholder: String,
    pub actions: String,
    pub empty_hint: String,
    pub no_results: String,
    pub search_all: String,
    pub results: String,
    pub live: String,
    pub live_computer: String,
    pub live_background: String,
    pub live_taken_over: String,
    pub elsewhere: String,
    /// As a `host` of `elsewhere`.
    pub server: String,
    pub sandbox: String,
    pub open_in_tmux: String,
    pub copy_resume: String,
    pub no_id: String,
    pub no_metadata: String,
    pub stop: String,
    pub stop_confirm: String,
    pub stopped: String,
    pub handback_confirm: String,
    pub handed_back: String,
}

/// What a host says on a card besides the card's own text.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardCopy {
    pub done: String,
    /// On a card whose group has a newer one.
    pub superseded: String,
    /// The tones, for whoever cannot see their icon.
    pub good: String,
    pub warn: String,
    pub bad: String,
    /// The button of a field.
    pub send: String,
    /// Before the changes that a person made on a card and takes to the composer.
    pub changes: String,
    /// Above a message that these changes will go along with.
    pub changes_chip_one: String,
    pub changes_chip_many: String,
    pub changes_remove: String,
    pub cut: String,
    /// Below the title of a card that a host has nothing to draw of.
    pub unavailable: String,
}

/// Days since 1970-01-01 of a date like `2026-12-29`.
fn days(date: &str) -> Option<(i64, i64, usize, i64)> {
    let mut parts = date.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let shifted = if month > 2 { year } else { year - 1 };
    let era = shifted.div_euclid(400);
    let year_of_era = shifted.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let number = era * 146_097 + day_of_era - 719_468;
    Some((number, year, month as usize - 1, day))
}

impl TimeCopy {
    /// The heading of a day: `Today`, `Yesterday`, `Tue 29 December`, and with
    /// the year if it is another one. Both dates are local, as `2026-12-29`.
    /// What is no date is given back.
    pub fn day(&self, date: &str, today: &str) -> String {
        let (Some((number, year, month, day)), Some((now, this_year, ..))) =
            (days(date), days(today))
        else {
            return date.to_string();
        };
        match now - number {
            0 => return self.today.clone(),
            1 => return self.yesterday.clone(),
            _ => {}
        }
        let form = if year == this_year {
            &self.day
        } else {
            &self.day_of_year
        };
        // 1970-01-01 was a Thursday.
        let weekday = &self.weekdays[(number + 3).rem_euclid(7) as usize];
        form.replace("{weekday}", weekday)
            .replace("{day}", &day.to_string())
            .replace("{month}", &self.months[month])
            .replace("{year}", &year.to_string())
    }

    /// How long ago something was, and after a week its day. `date` is the
    /// local date of `at_ms`.
    pub fn ago(&self, at_ms: i64, now_ms: i64, date: &str, today: &str) -> String {
        let fill = |form: &str, n: i64| form.replace("{n}", &n.to_string());
        let minutes = (now_ms - at_ms).max(0) / 60_000;
        match minutes {
            0 => self.just_now.clone(),
            1..60 => fill(&self.minutes_ago, minutes),
            60..1440 => fill(&self.hours_ago, minutes / 60),
            _ => match (days(date), days(today)) {
                (Some((number, ..)), Some((now, ..))) if (2..7).contains(&(now - number)) => {
                    fill(&self.days_ago, now - number)
                }
                _ => self.day(date, today),
            },
        }
    }

    /// How long something has been running: `48s`, `1m 12s`, `2h 5m`.
    pub fn elapsed(&self, secs: u64) -> String {
        let (hours, minutes) = (secs / 3600, secs / 60 % 60);
        let fill = |form: &str| {
            form.replace("{h}", &hours.to_string())
                .replace("{m}", &minutes.to_string())
                .replace("{s}", &(secs % 60).to_string())
                .replace("{n}", &secs.to_string())
        };
        match secs {
            0..60 => fill(&self.seconds),
            60..3600 => fill(&self.minutes),
            _ => fill(&self.hours),
        }
    }
}

impl ListCopy {
    /// How many conversations wait for the reader. Nothing for none.
    pub fn waiting(&self, count: usize) -> String {
        match count {
            0 => String::new(),
            1 => self.needs_input.clone(),
            n => self.need_input.replace("{n}", &n.to_string()),
        }
    }

    /// Nothing for a conversation of one turn.
    pub fn turns(&self, count: usize) -> String {
        match count {
            0 | 1 => String::new(),
            n => self.turns.replace("{n}", &n.to_string()),
        }
    }
}

impl SharedCopy {
    /// Format a desktop window title: `"Hey Computer"` when `title` is empty or
    /// repeats the app name, otherwise `"Hey Computer — {title}"`.
    pub fn window_title(&self, title: &str) -> String {
        let trimmed = title.trim();
        if trimmed.is_empty() || trimmed == self.brand.app {
            self.brand.app.clone()
        } else {
            self.brand.window_title_with.replace("{title}", trimmed)
        }
    }
}

/// Process-wide parsed instance of `assets/copy.json`.
pub fn shared() -> &'static SharedCopy {
    static COPY: OnceLock<SharedCopy> = OnceLock::new();
    COPY.get_or_init(|| {
        serde_json::from_str(RAW_JSON).expect("assets/copy.json must match SharedCopy schema")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_strings(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(arr) => {
                for item in arr {
                    collect_strings(item, out);
                }
            }
            serde_json::Value::Object(map) => {
                for v in map.values() {
                    collect_strings(v, out);
                }
            }
            _ => {}
        }
    }

    /// A key that this reader does not have would be missing on one host only.
    #[test]
    fn every_key_of_the_file_has_a_field() {
        fn keys(value: &serde_json::Value, path: &str, out: &mut Vec<String>) {
            if let serde_json::Value::Object(map) = value {
                for (key, inner) in map {
                    keys(inner, &format!("{path}.{key}"), out);
                }
            } else {
                out.push(path.to_string());
            }
        }
        let source = include_str!("copy.rs");
        let raw: serde_json::Value = serde_json::from_str(RAW_JSON).unwrap();
        let mut all = Vec::new();
        keys(&raw, "", &mut all);
        for path in all {
            let key = path.rsplit('.').next().unwrap();
            let mut field = String::new();
            for letter in key.chars() {
                if letter.is_ascii_uppercase() {
                    field.push('_');
                }
                field.push(letter.to_ascii_lowercase());
            }
            assert!(source.contains(&format!("pub {field}: ")), "{path}");
        }
    }

    #[test]
    fn days_and_times_are_written_as_on_the_other_hosts() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/copy-times.json")).unwrap();
        let time = &shared().time;
        let text = |case: &serde_json::Value, key: &str| case[key].as_str().unwrap().to_string();
        let list = |key: &str| cases[key].as_array().unwrap();
        for case in list("day") {
            let said = time.day(&text(case, "date"), &text(case, "today"));
            assert_eq!(said, text(case, "says"), "{case}");
        }
        for case in list("ago") {
            let now = 1_798_560_000_000;
            let at = now - case["minutes"].as_i64().unwrap() * 60_000;
            let said = time.ago(at, now, &text(case, "date"), &text(case, "today"));
            assert_eq!(said, text(case, "says"), "{case}");
        }
        for case in list("elapsed") {
            let said = time.elapsed(case["secs"].as_u64().unwrap());
            assert_eq!(said, text(case, "says"), "{case}");
        }
    }

    #[test]
    fn counts_have_their_own_words_for_one() {
        let list = &shared().list;
        assert_eq!(list.waiting(0), "");
        assert_eq!(list.waiting(1), "1 needs your input");
        assert_eq!(list.waiting(3), "3 need your input");
        assert_eq!(
            (list.turns(1), list.turns(6)),
            (String::new(), "6 turns".to_string())
        );
    }

    #[test]
    fn shared_copy_parses_and_enforces_branding_invariants() {
        let copy = shared();
        assert_eq!(copy.brand.app, "Hey Computer");
        assert_eq!(copy.brand.ai, "Computer");
        assert_eq!(copy.ask.action, "Ask Computer");
        assert_eq!(copy.ask.placeholder, "Ask Computer…");
        assert_eq!(copy.sections.conversations, "Conversations");
        assert_eq!(copy.turn.needs_input, "Needs your input");
        assert_eq!(copy.schedules.pause, "Pause");
        assert_eq!(copy.schedules.resume, "Resume");
        assert_eq!(copy.schedules.delete, "Delete");

        assert_eq!(copy.window_title(""), "Hey Computer");
        assert_eq!(copy.window_title("Hey Computer"), "Hey Computer");
        assert_eq!(
            copy.window_title("Morning Brief"),
            "Hey Computer — Morning Brief"
        );

        let raw: serde_json::Value = serde_json::from_str(RAW_JSON).unwrap();
        let mut strings = Vec::new();
        collect_strings(&raw, &mut strings);
        for s in &strings {
            let lower = s.to_lowercase();
            assert!(
                !lower.contains("ask hey computer"),
                "forbidden phrase in copy.json: {s:?}"
            );
            assert!(
                !lower.contains("ask the computer"),
                "forbidden phrase in copy.json: {s:?}"
            );
            assert!(
                !lower.contains("viewer"),
                "internal term 'viewer' leaked into copy.json: {s:?}"
            );
            assert!(
                !lower.contains("assistant"),
                "generic term 'assistant' leaked into copy.json: {s:?}"
            );
            assert!(
                !s.contains("..."),
                "use Unicode ellipsis '…' instead of '...' in copy.json: {s:?}"
            );
            assert!(
                !lower.contains("steer"),
                "the word is Nudge, in copy.json: {s:?}"
            );
        }
    }
}
