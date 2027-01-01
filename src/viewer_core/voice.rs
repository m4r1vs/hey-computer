//! Speaking to Computer on Linux: what a hold of the key looks like to somebody who listens to the
//! live feed of `npu-dictate`, and where the words go. What Computer says to them is read aloud by
//! [`crate::viewer_core::speaker`].
//!
//! The feed has one [`HoldEvent`] per line, as JSON. The Mac has the same rules in
//! `Sources/Voice/{Hold,Destination}.swift`, and `tests/fixtures/voice.json` checks both.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HoldEvent {
    /// Counts up with every hold, and from the beginning when `npu-dictate` starts again: who
    /// connects to it again begins with a new [`Hold`].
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
    /// Loudness from 0 to 1, at most 30 times a second.
    Level {
        level: f64,
    },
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    /// The key is down, and the microphone does not run yet.
    Down,
    Open,
    Tap,
    /// Words were heard, and the last of them are being worked out.
    Speech,
    Text(String),
    Cancelled,
    Failed(Failure),
}

/// The newest hold, for whatever shows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hold {
    id: u64,
    pub phase: Phase,
    pub level: f64,
    pub finished: String,
    pub live: String,
}

impl Hold {
    pub fn is_held(&self) -> bool {
        matches!(self.phase, Phase::Down | Phase::Open)
    }

    /// Both parts, as they are read.
    pub fn words(&self) -> String {
        let words = format!("{} {}", self.finished.trim(), self.live.trim());
        words.trim().to_string()
    }

    pub fn take(&mut self, event: HoldEvent) {
        // The text of a hold can come when the next one has begun.
        if event.id < self.id {
            return;
        }
        if event.id > self.id {
            *self = Self {
                id: event.id,
                ..Self::default()
            };
        }
        self.phase = match event.what {
            What::Down => Phase::Down,
            What::Open => Phase::Open,
            What::Level { level } => {
                self.level = level;
                return;
            }
            What::Words { finished, live } => {
                (self.finished, self.live) = (finished, live);
                return;
            }
            What::Up {
                verdict: Verdict::Tap,
            } => Phase::Tap,
            What::Up {
                verdict: Verdict::Speech,
            } => Phase::Speech,
            What::Text { text } => Phase::Text(text),
            What::Cancelled => Phase::Cancelled,
            What::Failed { reason } => Phase::Failed(reason),
            What::Unknown => return,
        };
        if !self.is_held() {
            self.level = 0.0;
        }
    }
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
    fn a_hold_is_what_the_feed_says() {
        let mut hold = Hold::default();
        for step in fixture()["feed"].as_array().unwrap() {
            hold.take(serde_json::from_value(step["event"].clone()).unwrap());
            let phase = match &hold.phase {
                Phase::Text(text) => json!({ "text": text }),
                Phase::Failed(reason) => json!({ "failed": format!("{reason:?}").to_lowercase() }),
                other => json!(format!("{other:?}").to_lowercase()),
            };
            assert_eq!(phase, step["phase"], "after {}", step["event"]);
            assert_eq!(hold.words(), step["words"], "after {}", step["event"]);
            assert_eq!(hold.level, step["level"].as_f64().unwrap_or(0.0));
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
