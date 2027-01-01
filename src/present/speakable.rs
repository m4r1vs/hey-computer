//! What of an answer is read aloud, for an app that speaks with the voices of its own system: the
//! Mac app, which has no speech command that the daemon could run.
//!
//! The rules are those of the daemon's own speech (`run_speech_actor`), so that an answer sounds the
//! same wherever it is spoken. They are a function of the text and nothing else. An app calls it again
//! while an answer grows, and speaks what is new: as long as an answer only grows, the sentences that
//! were there stay as they are.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    Limits, SentenceAccumulator, detect_document_lang, detect_speech_lang, extract_spoken_lead,
    is_short, normalize_for_speech, prepare_document_for_speech, strip_speech_markdown,
};

/// How much of an answer is wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// All of it, which somebody asked to hear.
    All,
    /// As an answer to a spoken request: whole if it is short, else its first two sentences. The
    /// rest is on the screen.
    Spoken,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Speakable {
    /// `de` or `en`.
    pub lang: &'static str,
    pub sentences: Vec<String>,
}

/// `is_over` is false while the answer is being written. Then the sentence at its end is held back,
/// because more of it may come.
pub fn speakable(
    text: &str,
    part: Part,
    is_over: bool,
    has_cards: bool,
    limits: Limits,
    pronunciations: &BTreeMap<String, String>,
) -> Speakable {
    let text = if is_over { text } else { settled(text) };
    let (sentences, lang) = match part {
        Part::All => {
            let mut all = prepare_document_for_speech(text);
            if !is_over {
                all.pop();
            }
            let lang = detect_document_lang(&all);
            (all, lang)
        }
        Part::Spoken => {
            let some = spoken(text, is_over, has_cards, limits);
            // Of the first sentence, as the daemon does it. Speech has begun before the rest is there.
            let lang = some.first().map_or("en", |first| detect_speech_lang(first));
            (some, lang)
        }
    };
    let sentences = sentences
        .iter()
        .map(|sentence| normalize_for_speech(sentence, lang, pronunciations))
        .filter(|sentence| !sentence.trim().is_empty())
        .collect();
    Speakable { lang, sentences }
}

/// A text that grows, without the word at its end. Whether `z.` ends a sentence is known only when
/// the whole next word is there: `z. B.` does not.
fn settled(text: &str) -> &str {
    text.rfind(char::is_whitespace)
        .map_or("", |at| text[..at].trim_end())
}

fn spoken(text: &str, is_over: bool, has_cards: bool, limits: Limits) -> Vec<String> {
    let mut sentences = SentenceAccumulator::default();
    let mut ready = sentences.push_delta(text);
    let is_long = if is_over {
        has_cards || !is_short(text, limits)
    } else {
        sentences.should_cutoff(limits)
    };
    if is_long {
        return extract_spoken_lead(text, limits.max_chars);
    }
    if is_over {
        ready.extend(sentences.flush_remaining());
    }
    ready.iter().map(|raw| strip_speech_markdown(raw)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        max_chars: 300,
        max_lines: 6,
    };

    fn sentences(text: &str, part: Part, is_over: bool, has_cards: bool) -> Vec<String> {
        speakable(text, part, is_over, has_cards, LIMITS, &BTreeMap::new()).sentences
    }

    #[test]
    fn a_short_answer_is_spoken_whole_and_without_its_markdown() {
        assert_eq!(
            sentences(
                "Take an **umbrella**. It rains from [noon](https://example.com)",
                Part::Spoken,
                true,
                false
            ),
            ["Take an umbrella.", "It rains from noon"]
        );
    }

    #[test]
    fn of_a_long_answer_or_one_with_a_card_only_the_lead_is_spoken() {
        let long = format!(
            "First this. Then that. {}",
            "And there is more to say. ".repeat(20)
        );
        let lead = ["First this.", "Then that."];
        assert_eq!(sentences(&long, Part::Spoken, true, false), lead);
        assert_eq!(
            sentences(
                "First this. Then that. And so on.",
                Part::Spoken,
                true,
                true
            ),
            lead
        );
        assert!(sentences(&long, Part::All, true, false).len() > 20);
    }

    #[test]
    fn the_sentence_that_is_being_written_is_held_back() {
        assert_eq!(
            sentences("It rains. Take an umbrella and", Part::Spoken, false, false),
            ["It rains."]
        );
        assert_eq!(
            sentences("It rains. Take an umbrella and", Part::All, false, false),
            ["It rains."]
        );
    }

    /// An app counts what it has spoken. Were a sentence to change or move as the answer grows, one
    /// would be spoken twice or not at all.
    #[test]
    fn what_was_said_stays_as_it_is_while_the_answer_grows() {
        let texts = [
            "Ja, z. B. um 9:30 Uhr. Nimm einen **Schirm** mit! Mehr weiß ich nicht.",
            "Three things.\n\n- Milk\n- Bread and butter\n- Eggs, e.g. six\n\nThat is all.",
            "# Ferry\n\nIt leaves at nine. It is slow.\n\n```sh\nls -la\n```\n\nDone. And done.",
        ];
        for text in texts {
            for part in [Part::All, Part::Spoken] {
                let whole = sentences(text, part, true, false);
                let mut before = 0;
                for (end, _) in text.char_indices() {
                    let now = sentences(&text[..end], part, false, false);
                    // A lead is never longer than two, so a long text can have fewer than before.
                    for (index, sentence) in now.iter().enumerate() {
                        assert_eq!(
                            whole.get(index),
                            Some(sentence),
                            "{part:?} {end} of {text:?}"
                        );
                    }
                    before = before.max(now.len());
                }
                assert!(before <= whole.len().max(2), "{part:?} of {text:?}");
            }
        }
    }

    #[test]
    fn the_language_is_that_of_the_answer() {
        let lang = |text| speakable(text, Part::Spoken, true, false, LIMITS, &BTreeMap::new()).lang;
        assert_eq!(lang("Heute wird es nicht regnen."), "de");
        assert_eq!(lang("It will not rain today."), "en");
    }

    #[test]
    fn nothing_to_say_is_no_sentence() {
        assert!(sentences("", Part::Spoken, true, false).is_empty());
        assert!(sentences("```\ncode\n```", Part::All, true, false).is_empty());
        assert!(sentences("```\ncode\n```", Part::Spoken, true, false).is_empty());
    }
}
