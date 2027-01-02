//! Speaking to Computer on Linux: what the live feed of `npu-dictate` says of a hold of the key, and
//! where the words go. `overlay::flow` shows the hold. What Computer says to the words is read aloud by
//! [`crate::viewer_core::speaker`].
//!
//! The feed has one [`HoldEvent`] per line, as JSON. The Mac has the same in
//! `Sources/Voice/{Hold,Destination}.swift`, and `tests/fixtures/voice.json` checks both.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HoldEvent {
    /// Counts up with every hold, and from the beginning when `npu-dictate` starts again.
    #[serde(default)]
    pub id: u64,
    #[serde(flatten)]
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum What {
    /// The key is down.
    Down,
    /// The microphone really runs.
    Open,
    /// What will not change any more, and the word that may.
    Words {
        #[serde(rename = "final")]
        finished: String,
        live: String,
    },
    /// The key is up.
    Up {
        verdict: Verdict,
    },
    /// After speech. Empty if nothing was understood.
    Text {
        text: String,
    },
    Cancelled,
    Failed {
        reason: Failure,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Too short, or nobody spoke: the text field opens.
    Tap,
    Speech,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Failure {
    Microphone,
    Transcription,
    Busy,
}

/// What one of the two places for conversations shows: the overlay, or the window of the app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Place {
    /// The conversation whose question is open and on the screen.
    pub question: Option<u64>,
    /// The newest turn of the conversation that is open.
    pub turn: Option<u64>,
    pub has_focus: bool,
}

/// Where a spoken request goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    /// It answers the question of this conversation. `in_window` says in which of the two it is.
    Answer {
        conversation: u64,
        in_window: bool,
    },
    /// On with the conversation that the window shows.
    Conversation {
        turn: u64,
    },
    New,
}

impl Destination {
    /// The overlay is above the window. `None` is what is not on the screen. Ask when the key goes
    /// down: a person answers what they saw when they began to speak.
    pub fn of(overlay: Option<Place>, window: Option<Place>) -> Self {
        let in_overlay = overlay.and_then(|place| place.question);
        let window = window.unwrap_or_default();
        if let Some(conversation) = window.question
            && (window.has_focus || in_overlay.is_none())
        {
            Self::Answer {
                conversation,
                in_window: true,
            }
        } else if let Some(conversation) = in_overlay {
            Self::Answer {
                conversation,
                in_window: false,
            }
        } else if let Some(turn) = window.turn
            && window.has_focus
        {
            Self::Conversation { turn }
        } else {
            Self::New
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// The Mac app reads the same file (`HoldTests.swift`).
    fn fixture() -> Value {
        serde_json::from_str(include_str!("../../tests/fixtures/voice.json")).unwrap()
    }

    #[test]
    fn every_line_of_the_feed_is_understood() {
        for step in fixture()["feed"].as_array().unwrap() {
            let event: HoldEvent = serde_json::from_value(step["event"].clone()).unwrap();
            // Nobody needs the level any more, but an older `npu-dictate` still tells it
            let is_new = ["something new", "level"].map(Value::from);
            let is_new = is_new.contains(&step["event"]["event"]);
            assert_eq!(event.what == What::Unknown, is_new, "{}", step["event"]);
        }
    }

    #[test]
    fn the_words_go_to_what_is_on_the_screen() {
        for case in fixture()["destinations"].as_array().unwrap() {
            let place = |name: &str| serde_json::from_value(case[name].clone()).unwrap();
            let goes = match Destination::of(place("overlay"), place("window")) {
                Destination::Answer {
                    conversation,
                    in_window,
                } => json!({ "answer": conversation, "inWindow": in_window }),
                Destination::Conversation { turn } => json!({ "turn": turn }),
                Destination::New => json!("new"),
            };
            assert_eq!(goes, case["goes"], "{}", case["why"]);
        }
    }
}
