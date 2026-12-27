//! What a client says to show which version of a card it has on the screen.

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::AUTHORED_KIND;

/// Whether a thing is ticked, in the words of the built-in kinds. The daemon
/// writes these itself after a tick, and none of them says what a control is
/// about.
const TICKS: [&str; 5] = ["accepted", "done", "enabled", "on", "selected"];

/// A short hash of all that the controls of a card are about. The names of
/// controls are positions in the data, so a name that was read from one
/// version of a card may mean something else in the next. Whoever carries an
/// action out compares the revision that comes with it.
///
/// A tick does not change it: two quick ticks on one card are both right,
/// although the first has changed the data when the second arrives.
pub fn revision(kind: &str, title: &str, data: &Value) -> String {
    let mut hash = Sha256::new();
    text(&mut hash, kind);
    text(&mut hash, title);
    // The names in a tree of Computer's own are words of the tree.
    value(&mut hash, data, kind != AUTHORED_KIND);
    hash.finalize()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn text(hash: &mut Sha256, text: &str) {
    hash.update((text.len() as u64).to_le_bytes());
    hash.update(text.as_bytes());
}

fn value(hash: &mut Sha256, data: &Value, skip_ticks: bool) {
    match data {
        Value::Null => hash.update(b"n"),
        Value::Bool(flag) => hash.update(if *flag { b"t" } else { b"f" }),
        Value::Number(number) => {
            hash.update(b"#");
            text(hash, &number.to_string());
        }
        Value::String(string) => {
            hash.update(b"s");
            text(hash, string);
        }
        Value::Array(list) => {
            hash.update(b"[");
            for item in list {
                value(hash, item, skip_ticks);
            }
            hash.update(b"]");
        }
        Value::Object(map) => {
            hash.update(b"{");
            let mut entries: Vec<_> = map
                .iter()
                .filter(|(key, value)| {
                    !(skip_ticks
                        && TICKS.contains(&key.as_str())
                        && !matches!(value, Value::Array(_) | Value::Object(_)))
                })
                .collect();
            entries.sort_unstable_by_key(|(key, _)| *key);
            for (key, item) in entries {
                text(hash, key);
                value(hash, item, skip_ticks);
            }
            hash.update(b"}");
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_tick_keeps_the_revision_and_every_other_change_ends_it() {
        let of = |data: Value| revision("tasks_journal", "Tasks", &data);
        let card = json!({"journalPath": "Journal/2026-12-27.md",
            "journalTasks": [{"text": "Buy milk"}, {"text": "Call Mum", "done": true}]});
        let before = of(card.clone());
        assert_eq!(before.len(), 16);

        let mut ticked = card.clone();
        ticked["journalTasks"][0]["done"] = json!(true);
        ticked["journalTasks"][1]["done"] = json!(false);
        assert_eq!(of(ticked), before);

        for (pointer, new) in [
            ("/journalPath", json!("Journal/2026-12-26.md")),
            ("/journalTasks/0/text", json!("Buy milk now")),
            ("/journalTasks/0", json!({"text": "Call Mum"})),
            (
                "/journalTasks",
                json!([{"text": "Call Mum", "done": true}, {"text": "Buy milk"}]),
            ),
        ] {
            let mut other = card.clone();
            *other.pointer_mut(pointer).unwrap() = new;
            assert_ne!(of(other), before, "{pointer}");
        }
        assert_ne!(revision("day_plan", "Tasks", &card), before);
        assert_ne!(revision("tasks_journal", "Other", &card), before);
        // In a tree that Computer wrote, `done` is a word like any other.
        let own = |done: bool| revision(AUTHORED_KIND, "T", &json!({"children": [{"done": done}]}));
        assert_ne!(own(true), own(false));
    }
}
