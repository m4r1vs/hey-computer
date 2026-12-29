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
    pub schedules: SchedulesCopy,
    pub thinking: ThinkingCopy,
    pub turn: TurnCopy,
    pub fail: FailCopy,
    pub status: StatusCopy,
    pub empty: EmptyCopy,
    pub coding: CodingCopy,
    pub menus: MenusCopy,
    pub card: CardCopy,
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
    pub steer: String,
    pub commands: String,
    pub commands_reply: String,
    pub locked: String,
    pub starting: String,
    pub project: String,
    pub active: String,
    pub needs_input: String,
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
    pub cancel: String,
    pub stop: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuHistoryCopy {
    pub placeholder: String,
    pub actions: String,
    pub schedules: String,
    pub working: String,
    pub queued: String,
    pub failed: String,
    pub turns: String,
    pub one_widget: String,
    pub widgets: String,
    pub conversation: String,
    pub turn: String,
    pub open_live: String,
    pub follow_up: String,
    pub follow_up_hint: String,
    pub reply_hint: String,
    pub quick_reply: String,
    pub steer: String,
    pub steer_hint: String,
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
        }
    }
}
