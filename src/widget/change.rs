//! What stays of a control that was used: the data of the card says it from
//! then on, on every host and after a restart.

use serde_json::{Map, Value, json};

use super::data::snake;
use super::tree::{InputValue, Values};

/// What an action that was carried out leaves on its card.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CardChange {
    /// What the card was for has happened.
    pub done: bool,
    /// What its inputs held. Only ticks are kept.
    pub ticks: Values,
    /// A task that is new in the journal note of the card.
    pub new_task: Option<NewTask>,
}

/// A task that was added to a journal note, and the position among the tasks
/// of the card that keeps them in the order of the note.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct NewTask {
    pub text: String,
    pub at: usize,
}

/// Where the data of a kind keeps what an input ticks, by the first segment
/// of its name: the key of the list (or of the object, for a name without a
/// position), and the key of the flag.
fn flag_of(kind: &str, first: &str) -> Option<(&'static str, &'static str)> {
    Some(match (kind, first) {
        ("day_plan", "nudge") => ("replyNudges", "selected"),
        ("day_plan", "task") => ("tasks", "selected"),
        ("day_plan", "block") => ("calendarBlocks", "selected"),
        ("day_plan", "checkin") => ("checkins", "selected"),
        ("day_plan", "note") => ("dailyNote", "enabled"),
        ("day_plan", "sync") => ("preDailySync", "enabled"),
        ("tasks_journal", "journal") => ("journalTasks", "done"),
        ("tasks_journal", "dated") => ("datedTasks", "done"),
        ("distill_diff", "hunk") => ("memoryHunks", "accepted"),
        ("distill_diff", "skill") => ("skillDraft", "accepted"),
        _ => return None,
    })
}

/// Under `key` or its snake_case spelling, whichever the kind reads.
fn entry<'a>(data: &'a mut Map<String, Value>, key: &str) -> Option<&'a mut Value> {
    let usable = |value: Option<&Value>| value.is_some_and(|v| v.is_array() || v.is_object());
    let key = if usable(data.get(key)) {
        key.to_string()
    } else {
        snake(key)
    };
    data.get_mut(&key)
}

/// Writes `change` into the data of a card. A new task moves the names of
/// those behind it, which are their positions, and it changes `revision`, so
/// no name is taken for what it was before. Nothing else does either.
pub fn change_data(kind: &str, data: &mut Value, change: &CardChange) {
    let Some(data) = data.as_object_mut() else {
        return;
    };
    for (name, value) in &change.ticks {
        let InputValue::Bool(ticked) = value else {
            continue;
        };
        let mut segments = name.split('.');
        let Some((list, flag)) = segments.next().and_then(|first| flag_of(kind, first)) else {
            continue;
        };
        let position = segments.next().and_then(|n| n.parse::<usize>().ok());
        let row = match (entry(data, list), position) {
            (Some(Value::Array(rows)), Some(at)) => rows.get_mut(at),
            (Some(object @ Value::Object(_)), None) => Some(object),
            _ => None,
        };
        if let Some(Value::Object(row)) = row {
            row.insert(flag.to_string(), json!(ticked));
        }
    }
    if let Some(NewTask { text, at }) = &change.new_task
        && kind == "tasks_journal"
    {
        let task = json!({"text": text, "done": false});
        match entry(data, "journalTasks") {
            Some(Value::Array(rows)) => rows.insert((*at).min(rows.len()), task),
            _ => {
                data.insert("journalTasks".to_string(), json!([task]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CardState, Ctx, expand, initial_values, revision};
    use super::*;

    const CTX: Ctx = Ctx {
        state: CardState::Active,
        automated: false,
        enacts_plan: false,
    };

    /// Every tick of every built-in kind that keeps one comes back from the
    /// data, so no kind reads another key than the one that is written.
    #[test]
    fn a_card_shows_the_ticks_it_was_left_with() {
        let cards = [
            (
                "day_plan",
                json!({"date": "2026-12-27", "reply_nudges": [{"sender": "Ann"}],
                    "tasks": [{"title": "A"}, {"title": ""}, {"title": "B", "selected": false}],
                    "calendarBlocks": [{"start": "09:00", "end": "10:00", "title": "Focus"}],
                    "checkins": [{"time": "12:00"}], "dailyNote": {"path": "Journal/x.md"},
                    "preDailySync": {"label": "Sync"}}),
                7,
            ),
            (
                "tasks_journal",
                json!({"journal_tasks": [{"text": "A"}, {"text": "B", "done": true}],
                    "datedTasks": [{"text": "C"}]}),
                3,
            ),
            (
                "distill_diff",
                json!({"targetFile": "/x/memory.md",
                    "memoryHunks": [{"kind": "add", "after": "- a"}],
                    "skillDraft": {"name": "s", "previewMarkdown": "# S"}}),
                2,
            ),
        ];
        for (kind, mut data, expected) in cards {
            let before = revision(kind, "T", &data);
            let flipped: Values = initial_values(&expand(kind, "T", &data, CTX).card)
                .into_iter()
                .filter_map(|(name, value)| match value {
                    InputValue::Bool(on) => Some((name, InputValue::Bool(!on))),
                    _ => None,
                })
                .collect();
            assert_eq!(flipped.len(), expected, "{kind}: {flipped:?}");
            change_data(
                kind,
                &mut data,
                &CardChange {
                    ticks: flipped.clone(),
                    ..CardChange::default()
                },
            );
            let after = initial_values(&expand(kind, "T", &data, CTX).card);
            for (name, value) in &flipped {
                assert_eq!(after.get(name), Some(value), "{kind} {name}");
            }
            assert_eq!(revision(kind, "T", &data), before, "{kind}");
        }
    }

    #[test]
    fn a_new_task_goes_where_the_note_has_it() {
        let texts = |data: &Value| -> Vec<String> {
            let rows = data["journalTasks"].as_array().unwrap();
            let text = |row: &Value| row["text"].as_str().unwrap().to_string();
            rows.iter().map(text).collect()
        };
        for (at, wanted) in [(0, ["B", "A"]), (1, ["A", "B"]), (9, ["A", "B"])] {
            let mut data = json!({"journalTasks": [{"text": "A"}]});
            let before = revision("tasks_journal", "", &data);
            let new_task = Some(NewTask {
                text: "B".to_string(),
                at,
            });
            let change = CardChange {
                new_task,
                ..CardChange::default()
            };
            change_data("tasks_journal", &mut data, &change);
            assert_eq!(texts(&data), wanted);
            assert_ne!(revision("tasks_journal", "", &data), before);
            let mut none = json!({});
            change_data("tasks_journal", &mut none, &change);
            assert_eq!(texts(&none), ["B"]);
        }
    }
}
