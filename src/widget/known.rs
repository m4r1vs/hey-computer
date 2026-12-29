//! The keys that each built-in kind reads, to tell Computer of the others.
//!
//! A kind reads its data leniently, so a key that it does not know changed
//! nothing and was gone without a word: `joinUrl` for `meetUrl`, and the link
//! to a meeting was in neither the card nor the text. The card is shown all
//! the same, and the answer of the tool says what is not on it.
//!
//! The lists are written by hand. A test holds them to what the kinds ask
//! their data for.

use serde_json::Value;

use super::data::{Obj, line, snake};
use super::limits::LABEL_CHARS;
use super::tree::Node;
use super::{CardState, Ctx, expand, kinds};

/// How many keys a note lists.
const LISTED: usize = 8;

/// For each kind the objects in its data, by their place, and their keys.
type Objects = &'static [(&'static str, &'static [&'static str])];

const KNOWN: &[(&str, Objects)] = &[
    (
        "calendar_agenda",
        &[
            ("", &["timezone", "conflictNote", "events"]),
            (
                "events[]",
                &[
                    "title",
                    "start",
                    "end",
                    "calendar",
                    "location",
                    "attendees",
                    "meetUrl",
                    "status",
                    "travelNote",
                ],
            ),
            ("events[].attendees[]", &["name", "email"]),
        ],
    ),
    (
        "transit_board",
        &[
            ("", &["origin", "destination", "updatedAt", "routes"]),
            (
                "routes[]",
                &[
                    "line",
                    "category",
                    "direction",
                    "departure",
                    "arrival",
                    "duration",
                    "platform",
                    "delayMins",
                    "statusNote",
                    "stops",
                ],
            ),
            ("routes[].stops[]", &["name", "time"]),
        ],
    ),
    (
        "tasks_journal",
        &[
            ("", &["journalPath", "journalTasks", "datedTasks"]),
            ("journalTasks[]", &["text", "tag", "done"]),
            ("datedTasks[]", &["id", "text", "due", "done"]),
        ],
    ),
    (
        "dev_triage",
        &[
            ("", &["issues", "mergeRequests"]),
            (
                "issues[]",
                &[
                    "identifier",
                    "id",
                    "title",
                    "url",
                    "priority",
                    "project",
                    "assignee",
                    "status",
                ],
            ),
            (
                "mergeRequests[]",
                &[
                    "iid",
                    "id",
                    "title",
                    "url",
                    "repo",
                    "sourceBranch",
                    "targetBranch",
                    "approvals",
                    "pipeline",
                ],
            ),
            ("mergeRequests[].pipeline", &["stages", "failedJob"]),
            ("mergeRequests[].pipeline.stages[]", &["name", "status"]),
            ("mergeRequests[].pipeline.failedJob", &["name", "snippet"]),
        ],
    ),
    (
        "hue_rooms",
        &[
            ("", &["rooms", "scenes", "room", "activeScene"]),
            ("rooms[]", &["name", "on", "brightness", "tempMirek"]),
        ],
    ),
    (
        "distill_diff",
        &[
            (
                "",
                &[
                    "targetFile",
                    "skippedScheduledTurns",
                    "memoryUsedChars",
                    "memoryMaxChars",
                    "memoryHunks",
                    "skillDraft",
                ],
            ),
            (
                "memoryHunks[]",
                &[
                    "id", "kind", "section", "before", "after", "reason", "accepted",
                ],
            ),
            (
                "skillDraft",
                &[
                    "name",
                    "path",
                    "occurrences",
                    "summary",
                    "previewMarkdown",
                    "accepted",
                ],
            ),
        ],
    ),
    (
        "day_plan",
        &[
            (
                "",
                &[
                    "date",
                    "mode",
                    "modeDetail",
                    "status",
                    "roterFaden",
                    "replyNudges",
                    "tasks",
                    "calendarBlocks",
                    "dailyNote",
                    "preDailySync",
                    "checkins",
                ],
            ),
            (
                "replyNudges[]",
                &[
                    "id", "channel", "sender", "location", "age", "kind", "summary", "quote",
                    "selected",
                ],
            ),
            (
                "tasks[]",
                &[
                    "id",
                    "title",
                    "source",
                    "ref",
                    "priority",
                    "destination",
                    "due",
                    "selected",
                    "subtasks",
                ],
            ),
            (
                "calendarBlocks[]",
                &[
                    "id",
                    "start",
                    "end",
                    "title",
                    "calendar",
                    "transparency",
                    "taskRef",
                    "note",
                    "selected",
                ],
            ),
            (
                "dailyNote",
                &["enabled", "path", "writeDayPlan", "syncTodos"],
            ),
            ("preDailySync", &["enabled", "label"]),
            ("checkins[]", &["id", "time", "label", "reason", "selected"]),
        ],
    ),
    (
        "album_of_the_day",
        &[(
            "",
            &[
                "artist",
                "album",
                "title",
                "genre",
                "location",
                "pitch",
                "bandcampUrl",
                "reviewUrl",
                "artUrl",
                "spotifyStatus",
                "spotifyId",
                "spotifyUrl",
            ],
        )],
    ),
    (
        "weather",
        &[
            (
                "",
                &[
                    "lang", "place", "now", "facts", "warning", "days", "hours", "source", "url",
                ],
            ),
            (
                "now",
                &[
                    "time",
                    "timestamp",
                    "temp",
                    "temperature",
                    "feels",
                    "feelsLike",
                    "sky",
                    "icon",
                    "condition",
                    "text",
                    "note",
                    "rain",
                    "precipitation",
                    "chance",
                    "precipitationProbability",
                    "wind",
                    "windSpeed",
                    "windSpeedKmh",
                    "gust",
                    "gusts",
                    "windGustSpeed",
                    "windGustKmh",
                    "humidity",
                    "relativeHumidity",
                    "sunrise",
                    "sunset",
                ],
            ),
            ("facts[]", &["label", "value", "unit"]),
            ("warning", &["title", "text", "level"]),
            (
                "days[]",
                &[
                    "date",
                    "label",
                    "sky",
                    "icon",
                    "condition",
                    "min",
                    "low",
                    "max",
                    "high",
                    "temp",
                    "temperature",
                    "rain",
                    "precipitation",
                    "chance",
                    "precipitationProbability",
                    "wind",
                    "windSpeed",
                    "windSpeedKmh",
                    "gust",
                    "gusts",
                    "windGustSpeed",
                    "windGustKmh",
                    "text",
                    "sunrise",
                    "sunset",
                ],
            ),
            (
                "hours[]",
                &[
                    "time",
                    "timestamp",
                    "sky",
                    "icon",
                    "condition",
                    "temp",
                    "temperature",
                    "rain",
                    "precipitation",
                    "chance",
                    "precipitationProbability",
                    "wind",
                    "windSpeed",
                    "windSpeedKmh",
                    "gust",
                    "gusts",
                    "windGustSpeed",
                    "windGustKmh",
                    "text",
                ],
            ),
        ],
    ),
    (
        "recipe",
        &[
            (
                "",
                &[
                    "lang",
                    "title",
                    "subtitle",
                    "category",
                    "image",
                    "url",
                    "servings",
                    "facts",
                    "ingredients",
                    "steps",
                ],
            ),
            ("servings", &["count", "unit", "units"]),
            ("facts[]", &["label", "value", "unit"]),
            (
                "ingredients[]",
                &[
                    "amount",
                    "quantity",
                    "unit",
                    "name",
                    "ingredient",
                    "note",
                    "group",
                ],
            ),
            ("steps[]", &["title", "text", "time"]),
        ],
    ),
    (
        "calendar",
        &[
            (
                "",
                &[
                    "lang", "zone", "now", "date", "week", "entry", "entries", "text", "url",
                ],
            ),
            ("entry", ENTRY),
            ("entry.start", WHEN),
            ("entry.end", WHEN),
            ("entry.travel", TRAVEL),
            ("entry.people[]", GUEST),
            ("entry.attendees[]", GUEST),
            ("entries[]", ENTRY),
            ("entries[].start", WHEN),
            ("entries[].end", WHEN),
            ("entries[].travel", TRAVEL),
            ("entries[].people[]", GUEST),
            ("entries[].attendees[]", GUEST),
        ],
    ),
    (
        "merge_request",
        &[
            (
                "",
                &[
                    "lang",
                    "zone",
                    "now",
                    "title",
                    "number",
                    "repo",
                    "url",
                    "state",
                    "draft",
                    "author",
                    "source",
                    "target",
                    "created",
                    "merged",
                    "added",
                    "removed",
                    "files",
                    "commits",
                    "pipeline",
                    "approvals",
                    "reviewers",
                    "changesRequested",
                    "threadsOpen",
                    "conflicts",
                    "turn",
                    "ticket",
                    "tickets",
                ],
            ),
            ("merged", &["at", "by"]),
            ("pipeline", &["state", "total", "passed", "failed", "at"]),
            ("pipeline.failed[]", &["name", "allowed", "at", "url"]),
            ("approvals", &["given", "needed", "by"]),
            ("approvals.by[]", &["name"]),
            ("reviewers[]", &["name"]),
            ("changesRequested[]", &["name"]),
            ("ticket", TICKET),
            ("tickets[]", TICKET),
        ],
    ),
];

/// An entry of a `calendar`.
const ENTRY: &[&str] = &[
    "title",
    "short",
    "start",
    "end",
    "zone",
    "allDay",
    "calendar",
    "busy",
    "answer",
    "cancelled",
    "journey",
    "matters",
    "place",
    "people",
    "call",
    "url",
    "travel",
    "repeats",
    "description",
    // As Google has them.
    "summary",
    "location",
    "attendees",
    "hangoutLink",
    "htmlLink",
    "status",
    "transparency",
];
const WHEN: &[&str] = &["dateTime", "date", "timeZone"];
const TRAVEL: &[&str] = &["minutes", "by", "text"];
const GUEST: &[&str] = &[
    "name",
    "answer",
    "host",
    "note",
    "displayName",
    "email",
    "responseStatus",
    "organizer",
    "self",
    "resource",
];
const TICKET: &[&str] = &[
    "key", "title", "status", "priority", "assignee", "cycle", "due", "url", "blocks",
];

/// Taken by the check of the tool, though the card does not show it: the day
/// a review came out is no news to Computer.
const SILENT: &[(&str, &str)] = &[
    ("album_of_the_day", "published"),
    // The link says it.
    ("merge_request", "host"),
];

/// The keys of `data` that a card of `kind` does not know, each once and with
/// the first place it stands at. `None` if it knows them all, or if the kind
/// is not built in. Not which ones it does know: that would invite a second
/// call, and a second card.
pub fn ignored(kind: &str, data: &Value) -> Option<String> {
    let (_, objects) = KNOWN.iter().find(|(name, _)| *name == kind)?;
    let facts = facts_without_room(kind, data);
    let photo = (kind == "recipe")
        .then(|| kinds::recipe::stray_photo(Obj::of(data)))
        .flatten();
    let mut found = Found {
        objects,
        ignored: Vec::new(),
    };
    found.look(data, "", "");
    let mut ignored = found.ignored;
    ignored.retain(|key| !(key.place.is_empty() && SILENT.contains(&(kind, key.key.as_str()))));
    let away = match kind {
        "calendar" => kinds::calendar::not_shown(Obj::of(data)),
        _ => Vec::new(),
    };
    let mut keys: Vec<&str> = ignored
        .iter()
        .map(|key| key.at.as_str())
        .chain(facts.iter().map(String::as_str))
        .chain(photo)
        .chain(away.iter().map(String::as_str))
        .collect();
    if keys.is_empty() {
        return None;
    }
    let more = keys.len().saturating_sub(LISTED);
    keys.truncate(LISTED);
    let more = match more {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    Some(format!("{}{more}", keys.join(", ")))
}

/// The facts for which the cover of a card had no room: it shows a few
/// figures, and those that the kind makes itself come first.
fn facts_without_room(kind: &str, data: &Value) -> Vec<String> {
    let facts = Obj::of(data).list("facts");
    if facts.is_empty() || !matches!(kind, "weather" | "recipe") {
        return Vec::new();
    }
    let ctx = Ctx {
        state: CardState::Active,
        automated: false,
        enacts_plan: false,
    };
    let mut shown = Vec::new();
    expand(kind, "", data, ctx).card.walk(&mut |node| {
        if let Node::Cover { cover, .. } = node {
            shown.extend(cover.figures.clone());
        }
    });
    let label = |fact: &Value| line(&Obj::of(fact).text("label"), LABEL_CHARS);
    let is_shown = |fact: &Value| {
        let of = Obj::of(fact);
        shown.iter().any(|figure| figure.label == label(fact))
            || (kind == "weather"
                && kinds::repeats(&shown, &label(fact), &of.text("value"), &of.text("unit")))
    };
    facts
        .iter()
        .enumerate()
        .filter(|(_, fact)| !is_shown(fact))
        .map(|(i, fact)| format!("facts[{i}] ({})", line(&label(fact), 40)))
        .collect()
}

struct Key {
    /// The place of its object, as [`KNOWN`] has it.
    place: String,
    key: String,
    at: String,
}

struct Found {
    objects: Objects,
    ignored: Vec<Key>,
}

impl Found {
    /// `place` is `at` with `[]` for every position.
    fn look(&mut self, value: &Value, at: &str, place: &str) {
        match value {
            Value::Array(rows) => {
                let place = format!("{place}[]");
                for (i, row) in rows.iter().enumerate() {
                    self.look(row, &format!("{at}[{i}]"), &place);
                }
            }
            Value::Object(map) => {
                let Some((_, keys)) = self.objects.iter().find(|(known, _)| *known == place) else {
                    return;
                };
                for (key, value) in map {
                    let below = |path: &str, key: &str| match path {
                        "" => key.to_string(),
                        path => format!("{path}.{key}"),
                    };
                    let known = keys
                        .iter()
                        .find(|known| *known == key || snake(known) == *key);
                    if let Some(known) = known {
                        self.look(value, &below(at, key), &below(place, known));
                    } else if says_something(value)
                        && !self
                            .ignored
                            .iter()
                            .any(|other| other.place == place && other.key == *key)
                    {
                        self.ignored.push(Key {
                            place: place.to_string(),
                            key: key.clone(),
                            at: below(at, &line(key, 40)),
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

fn says_something(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(list) => !list.is_empty(),
        Value::Object(map) => !map.is_empty(),
        Value::Bool(_) | Value::Number(_) => true,
    }
}

/// The names of all keys of `kind`.
#[cfg(test)]
pub(crate) fn keys(kind: &str) -> std::collections::BTreeSet<&'static str> {
    let (_, objects) = KNOWN.iter().find(|(name, _)| *name == kind).unwrap();
    objects
        .iter()
        .flat_map(|(_, keys)| keys.iter().copied())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use serde_json::{Map, json};

    use super::super::data::asked;
    use super::super::{BUILT_IN_KINDS, CardState, Ctx, expand};
    use super::*;

    /// Where each object of `data` stands.
    fn places(data: &Value, place: &str, out: &mut BTreeMap<*const Map<String, Value>, String>) {
        match data {
            Value::Array(rows) => {
                for row in rows {
                    places(row, &format!("{place}[]"), out);
                }
            }
            Value::Object(map) => {
                out.insert(map as *const _, place.to_string());
                for (key, value) in map {
                    let below = match place {
                        "" => key.clone(),
                        place => format!("{place}.{key}"),
                    };
                    places(value, &below, out);
                }
            }
            _ => {}
        }
    }

    /// `data`, and every copy of it without one of its keys: some are only
    /// asked for in the place of another.
    fn variants(data: &Value) -> Vec<Value> {
        fn pointers(value: &Value, at: &str, out: &mut Vec<(String, String)>) {
            match value {
                Value::Object(map) => {
                    for (key, value) in map {
                        out.push((at.to_string(), key.clone()));
                        pointers(value, &format!("{at}/{key}"), out);
                    }
                }
                Value::Array(rows) => {
                    for (i, row) in rows.iter().enumerate() {
                        pointers(row, &format!("{at}/{i}"), out);
                    }
                }
                _ => {}
            }
        }
        let mut keys = Vec::new();
        pointers(data, "", &mut keys);
        let mut all = vec![data.clone()];
        for (at, key) in keys {
            let mut less = data.clone();
            if let Some(Value::Object(map)) = less.pointer_mut(&at) {
                map.remove(&key);
            }
            all.push(less);
        }
        all
    }

    /// Every kind is run on its fixtures, and asks its data for the keys that
    /// are listed and for no others.
    #[test]
    fn the_keys_are_those_that_the_kinds_ask_for() {
        let mut read: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/widgets/expand");
        for file in std::fs::read_dir(folder).unwrap() {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            let fixture: Value = serde_json::from_str(&text).unwrap();
            let kind = fixture["input"]["kind"].as_str().unwrap();
            let ctx = Ctx {
                state: CardState::Active,
                automated: false,
                enacts_plan: false,
            };
            for data in variants(&fixture["input"]["data"]) {
                let mut at = BTreeMap::new();
                places(&data, "", &mut at);
                let (_, asked) = asked(|| expand(kind, "Card", &data, ctx));
                read.entry(kind.to_string())
                    .or_default()
                    .extend(asked.into_iter().map(|(map, key)| (at[&map].clone(), key)));
            }
        }
        assert_eq!(KNOWN.len(), BUILT_IN_KINDS.len());
        for kind in BUILT_IN_KINDS {
            let (_, objects) = KNOWN.iter().find(|(name, _)| *name == kind).expect(kind);
            let listed: BTreeSet<(String, String)> = objects
                .iter()
                .flat_map(|(place, keys)| {
                    keys.iter().map(|key| (place.to_string(), key.to_string()))
                })
                .collect();
            assert_eq!(listed, read[kind], "{kind}");
        }
    }

    #[test]
    fn a_key_that_a_kind_does_not_know_is_named() {
        let data = json!({"date": "2026-12-29", "conflict_note": "Two at ten", "events": [
            {"title": "Standup", "joinUrl": "https://meet.example.org/a", "room": null, "link": ""},
            {"title": "Dentist", "joinUrl": "https://meet.example.org/b", "attendees": ["Ada", {"name": "Bo", "role": "host"}]},
        ]});
        assert_eq!(
            ignored("calendar_agenda", &data).unwrap(),
            "date, events[0].joinUrl, events[1].attendees[1].role"
        );
        let many: Map<String, Value> = (0..20).map(|i| (format!("k{i:02}"), json!(1))).collect();
        let note = ignored("hue_rooms", &Value::Object(many)).unwrap();
        assert!(note.ends_with("k07 and 12 more"), "{note}");
        let album = json!({"artist": "A", "album": "B", "published": "2026-12-01"});
        assert_eq!(ignored("album_of_the_day", &album), None);
        assert_eq!(ignored("card", &json!({"x": 1})), None);
        assert_eq!(ignored("hue_rooms", &json!({"rooms": "none"})), None);
    }
}
