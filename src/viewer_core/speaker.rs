//! Reads aloud on Linux: the answer to a spoken request while it comes, or an answer that somebody
//! wants to hear. The app and the overlay have one each.
//!
//! The daemon speaks no answer that goes to a stream, and sends one that outlives its stream without
//! a voice. So who asks with [`InputSource::Voice`](crate::protocol::InputSource::Voice) has to read
//! the answer, and nobody else does.
//!
//! It goes by turns and not by streams: [`Speaker::start`] says which turn is for the ear, and
//! [`Speaker::take`] gets every event of every stream. Speech is that of the daemon
//! ([`crate::present`]), with its rules for what of an answer is said: all of a short one, else its
//! first two sentences, because the rest is on the screen.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use anyhow::Result;
use tokio::sync::watch;

use crate::config::{Present, Speak};
use crate::present::{Limits, Speech, prepare_document_for_speech};
use crate::viewer_core::stream::{StreamUiEvent, viewer_runtime};

/// Music that was turned down comes back before the program ends.
const LAST_WORK: Duration = Duration::from_secs(1);

pub struct Speaker {
    speech: Speech,
    turn: Mutex<Option<Turn>>,
}

/// The one that is for the ear.
struct Turn {
    id: u64,
    /// All of the answer that has come.
    text: String,
    /// What of it need not be said any more: it was there before the turn became ours, or went to
    /// `Speech`. Unknown until the stream of a turn that took our request shows what it has.
    heard: Option<String>,
    /// Where in `text` begins what is said in one go. Computer says something, asks, and goes on.
    begin: usize,
    is_speaking: bool,
    has_cards: bool,
}

impl Speaker {
    pub fn new(config: &Present) -> Result<Self> {
        let _runtime = viewer_runtime()?.enter();
        // The sounds are for a daemon that nobody sees.
        let speak = Speak {
            earcon_start: Vec::new(),
            earcon_done: Vec::new(),
            earcon_cancel: Vec::new(),
            ..config.speak.clone()
        };
        Ok(Self {
            speech: Speech::spawn(&speak, Limits::from(config)),
            turn: Mutex::new(None),
        })
    }

    /// What this turn says from now on is for the ear, and what was spoken before ends. `so_far` is
    /// what the answer has already: nothing for a new request, the text before the question if a
    /// spoken answer lets the turn go on.
    pub fn start(&self, turn: u64, so_far: &str) {
        self.become_ours(turn, Some(so_far.to_string()));
    }

    fn become_ours(&self, id: u64, heard: Option<String>) {
        self.stop();
        let text = heard.clone().unwrap_or_default();
        *self.turn() = Some(Turn {
            id,
            begin: text.len(),
            text,
            heard,
            is_speaking: false,
            has_cards: false,
        });
    }

    /// Silent at once, and for good: what still comes of the answer is not read either.
    pub fn stop(&self) {
        *self.turn() = None;
        self.speech.stop(None);
    }

    /// All of an answer, whoever asked for it. False if there is nothing in it to say.
    pub fn read_aloud(&self, text: &str) -> std::result::Result<bool, String> {
        self.stop();
        if prepare_document_for_speech(text).is_empty() {
            return Ok(false);
        }
        self.speech.read_aloud(text).map(|_| true)
    }

    /// Something is being said, or its first sentence is not complete yet.
    pub fn is_reading(&self) -> bool {
        self.speech.active_turn().is_some()
    }

    /// Changes when something was said to its end, which [`Speaker::is_reading`] then shows.
    pub fn said(&self) -> watch::Receiver<()> {
        self.speech.said()
    }

    /// Before the program ends.
    pub fn close(&self) {
        self.stop();
        if let Ok(runtime) = viewer_runtime() {
            let _ = runtime
                .block_on(async { tokio::time::timeout(LAST_WORK, self.speech.finish()).await });
        }
    }

    pub fn take(&self, event: &StreamUiEvent) {
        let mut ours = self.turn();
        let Some(turn) = ours.as_mut() else {
            return;
        };
        match event {
            StreamUiEvent::Snapshot {
                turn_id,
                markdown,
                widgets,
                ..
            } if *turn_id == turn.id => {
                turn.text.clone_from(markdown);
                turn.has_cards = !widgets.is_empty();
                if turn.heard.is_none() {
                    turn.heard = Some(markdown.clone());
                    turn.begin = markdown.len();
                }
                turn.say(&self.speech);
            }
            StreamUiEvent::Chunk { id, delta, .. } if *id == turn.id => {
                turn.text.push_str(delta);
                turn.say(&self.speech);
            }
            StreamUiEvent::Widget { id, .. } if *id == turn.id => turn.has_cards = true,
            StreamUiEvent::Reset { id } if *id == turn.id => {
                turn.text.clear();
                turn.has_cards = false;
            }
            // It waits, so the sentence at the end will not grow.
            StreamUiEvent::Question { id, .. } if *id == turn.id => {
                turn.end_utterance(&self.speech, true);
            }
            StreamUiEvent::Done {
                id,
                markdown,
                widgets,
                ..
            } if *id == turn.id => {
                let is_known = turn
                    .heard
                    .as_deref()
                    .is_some_and(|h| markdown.starts_with(h));
                if is_known {
                    turn.text.clone_from(markdown);
                }
                turn.has_cards |= !widgets.is_empty();
                turn.say(&self.speech);
                turn.end_utterance(&self.speech, false);
                *ours = None;
            }
            StreamUiEvent::Error { id, .. } if id.is_none_or(|id| id == turn.id) => {
                drop(ours);
                self.stop();
            }
            // The answer comes as that of another turn.
            StreamUiEvent::Progress {
                id,
                taken: Some(taken),
                ..
            } if *id == turn.id => {
                drop(ours);
                self.become_ours(taken.turn_id, None);
            }
            _ => {}
        }
    }

    fn turn(&self) -> std::sync::MutexGuard<'_, Option<Turn>> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Turn {
    fn say(&mut self, speech: &Speech) {
        let heard = self.heard.get_or_insert_default();
        let new = match self.text.strip_prefix(heard.as_str()) {
            Some(new) => new,
            // The answer starts over, and what was said can come again.
            None if heard.starts_with(&self.text) => return,
            None => {
                speech.stop(Some(self.id));
                (self.begin, self.is_speaking) = (0, false);
                &self.text
            }
        };
        if new.is_empty() {
            return;
        }
        if !self.is_speaking {
            speech.start(self.id, true);
            self.is_speaking = true;
        }
        speech.push(self.id, new.to_string());
        heard.clone_from(&self.text);
    }

    fn end_utterance(&mut self, speech: &Speech, more_follows: bool) {
        if !self.is_speaking {
            return;
        }
        let heard = self.heard.as_deref().unwrap_or_default();
        let said = heard.get(self.begin..).unwrap_or_default().to_string();
        speech.end_utterance(self.id, said, self.has_cards, more_follows);
        (self.begin, self.is_speaking) = (heard.len(), false);
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use super::*;
    use crate::protocol::{PendingQuestion, QuestionKind, Taken, TakenAs};

    const ASKED: u64 = 7;

    /// A speaker whose voice writes down what it says, and where.
    fn speaker(name: &str, voice: &str) -> (Speaker, PathBuf) {
        let dir = std::env::temp_dir().join(format!("hc-speaker-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("said");
        let mut config = Present::default();
        config.speak.command = vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            voice.replace("LOG", &log.to_string_lossy()),
        ];
        (Speaker::new(&config).unwrap(), log)
    }

    const WRITES: &str = "printf '%s\\n' \"$(cat)\" >> 'LOG'";

    fn said(log: &Path) -> Vec<String> {
        let all = std::fs::read_to_string(log).unwrap_or_default();
        all.lines().map(str::to_string).collect()
    }

    #[track_caller]
    fn wait_for(what: &str, is_so: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !is_so() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn chunk(id: u64, delta: &str) -> StreamUiEvent {
        StreamUiEvent::Chunk {
            id,
            delta: delta.to_string(),
            html: String::new(),
            segments: None,
        }
    }

    fn done(id: u64, markdown: &str) -> StreamUiEvent {
        StreamUiEvent::Done {
            id,
            conversation_id: 1,
            markdown: markdown.to_string(),
            html: String::new(),
            segments: None,
            widgets: Vec::new(),
            denied: Vec::new(),
            profile: None,
            project_slug: None,
            status_notes: Vec::new(),
            duration_ms: 1,
            activated_day_plan_dates: Vec::new(),
        }
    }

    #[test]
    fn an_answer_is_read_while_it_comes_and_only_once() {
        let (speaker, log) = speaker("streams", WRITES);
        speaker.start(ASKED, "");
        speaker.take(&chunk(ASKED, "It rains. Take an um"));
        speaker.take(&chunk(8, "Somebody else asked this. And that."));
        wait_for("the first sentence", || said(&log) == ["It rains."]);
        // Computer begins again, with the same words.
        speaker.take(&StreamUiEvent::Reset { id: ASKED });
        speaker.take(&chunk(ASKED, "It rains. Take"));
        speaker.take(&chunk(ASKED, " an umbrella. Until"));
        speaker.take(&chunk(ASKED, " nine\n\n::widget[weather]\n\n"));
        speaker.take(&done(
            ASKED,
            "It rains. Take an umbrella. Until nine\n\n::widget[weather]\n\n",
        ));
        wait_for("the end", || !speaker.is_reading());
        assert_eq!(said(&log), ["It rains.", "Take an umbrella.", "Until nine"]);
        let _ = std::fs::remove_dir_all(log.parent().unwrap());
    }

    #[test]
    fn a_spoken_answer_lets_a_turn_go_on_with_what_is_new() {
        let (speaker, log) = speaker("goes-on", WRITES);
        speaker.start(ASKED, "I found a table. ");
        speaker.take(&chunk(ASKED, "It is at eight"));
        speaker.take(&StreamUiEvent::Question {
            id: ASKED,
            conversation_id: 1,
            question: PendingQuestion {
                question: "Shall I?".to_string(),
                kind: QuestionKind::Open,
                asked_at_ms: 1,
            },
        });
        wait_for("before it waits", || said(&log) == ["It is at eight"]);
        speaker.take(&chunk(ASKED, "\n\nIt is booked."));
        speaker.take(&done(
            ASKED,
            "I found a table. It is at eight\n\nIt is booked.",
        ));
        wait_for("the rest", || {
            said(&log) == ["It is at eight", "It is booked."]
        });
        wait_for("the end", || !speaker.is_reading());

        // A running turn takes the next request in, and has said something before that.
        speaker.start(9, "");
        speaker.take(&StreamUiEvent::Progress {
            id: 9,
            status: String::new(),
            taken: Some(Taken {
                turn_id: 8,
                how: TakenAs::Absorbed,
            }),
        });
        speaker.take(&done(9, "A note for programs."));
        speaker.take(&chunk(8, "And for two. "));
        speaker.take(&done(8, "Said before. And for two."));
        wait_for("the end", || !speaker.is_reading());
        assert_eq!(said(&log)[2..], ["And for two."]);
        let _ = std::fs::remove_dir_all(log.parent().unwrap());
    }

    #[test]
    fn stop_is_at_once_and_for_good() {
        let (speaker, log) = speaker("stops", "echo $$ >> 'LOG'; exec sleep 30");
        speaker.start(ASKED, "");
        speaker.take(&chunk(ASKED, "One. Two. Three."));
        wait_for("it speaks", || said(&log).len() == 1);
        let voice: i32 = said(&log)[0].parse().unwrap();
        speaker.stop();
        assert!(!speaker.is_reading());
        // SAFETY: signal 0 only asks whether the process is there.
        wait_for("the voice is gone", || unsafe { libc::kill(voice, 0) } != 0);
        speaker.take(&chunk(ASKED, " Four. Five."));
        speaker.take(&done(ASKED, "One. Two. Three. Four. Five."));
        speaker.close();
        assert_eq!(said(&log).len(), 1);
        let _ = std::fs::remove_dir_all(log.parent().unwrap());
    }

    #[test]
    fn an_answer_without_words_is_not_read() {
        let (speaker, log) = speaker("silent", WRITES);
        assert_eq!(speaker.read_aloud("```\ncode\n```"), Ok(false));
        assert!(!speaker.is_reading());
        let _ = std::fs::remove_dir_all(log.parent().unwrap());
    }
}
