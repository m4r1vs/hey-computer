//! Checks a tree that Computer wrote, and says what is wrong with it in words
//! that Computer can act on.
//!
//! It walks the JSON itself instead of decoding it, for two reasons. Decoding
//! is forgiving on purpose (see [`super::tree`]) and would turn a misspelt
//! element into an empty one without a word. And a reason is only useful with
//! the place it is about and with what to write instead.
//!
//! Refused here, whatever the tree says: an action that the daemon runs
//! itself (those exist only in cards it builds), `hint` on `compose`, `lines`
//! of code (they are computed) and any link that is not https.

use std::collections::BTreeSet;
use std::fmt;

use serde::Serialize;
use serde_json::{Map, Value};

use super::data::{dense, line, para, unseen, unseen_reason};
use super::limits::*;
use super::tree::{Action, Aspect, Card, CardState, Icon, Node, TextRole, Tone};

/// One thing that is wrong, and where: `children[2].action`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: String,
    pub reason: String,
}

/// Why a tree, or the values for one, were refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    /// The first [`PROBLEMS`].
    pub problems: Vec<Problem>,
    /// How many more there were.
    pub more: usize,
}

impl Rejection {
    pub(super) fn one(path: &str, reason: impl Into<String>) -> Self {
        Rejection {
            problems: vec![Problem {
                path: path.to_string(),
                reason: reason.into(),
            }],
            more: 0,
        }
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, problem) in self.problems.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            if problem.path.is_empty() {
                f.write_str(&problem.reason)?;
            } else {
                write!(f, "{}: {}", problem.path, problem.reason)?;
            }
        }
        if self.more > 0 {
            write!(f, "\n(and {} more)", self.more)?;
        }
        Ok(())
    }
}

impl std::error::Error for Rejection {}

/// Every element with every field it takes. `super::reference` tells them to
/// Computer.
pub(super) const ELEMENTS: &[(&str, &[&str])] = &[
    ("section", &["title", "children"]),
    ("row", &["children"]),
    ("grid", &["children"]),
    ("list", &["children"]),
    (
        "item",
        &[
            "title", "subtitle", "meta", "icon", "tone", "url", "name", "checked", "children",
        ],
    ),
    ("disclosure", &["title", "open", "children"]),
    ("text", &["text", "role", "tone"]),
    ("badge", &["text", "tone", "icon"]),
    ("code", &["lang", "text"]),
    ("diff", &["lang", "before", "after"]),
    ("progress", &["value", "max", "label"]),
    ("image", &["url", "alt", "aspect"]),
    ("divider", &[]),
    ("count", &["of", "label"]),
    ("button", &["name", "label", "tone", "icon", "action"]),
    ("toggle", &["name", "label", "checked"]),
    (
        "slider",
        &["name", "label", "min", "max", "step", "value", "unit"],
    ),
    ("choice", &["name", "label", "value", "children"]),
    ("option", &["value", "label"]),
    ("field", &["name", "label", "value"]),
];

/// What Computer is told of. `submit` is taken as well, for a call that guesses
/// it: it reads as `compose` ([`super::sight`]).
pub(super) const AUTHORED_ACTIONS: &str = "prompt, compose and url";

/// The card that `data` describes, with `title` as its title, or what is
/// wrong with it. `data` is `{"subtitle"?, "group"?, "children": [...]}`.
///
/// The card comes back as Computer wrote it: `code` and `diff` still hold
/// their text. [`super::expand`] turns that into lines.
pub fn validate(title: &str, data: &Value) -> Result<Card, Rejection> {
    let mut check = Check::default();
    let card = check.card(title, data);
    if check.problems.is_empty() && check.more == 0 {
        Ok(card)
    } else {
        Err(Rejection {
            problems: check.problems,
            more: check.more,
        })
    }
}

#[derive(Default)]
struct Check {
    problems: Vec<Problem>,
    more: usize,
    nodes: usize,
    code_lines: usize,
    names: BTreeSet<String>,
    /// First segments of the names of what can be ticked.
    ticked: BTreeSet<String>,
    /// Path and `of` of each `count`.
    counts: Vec<(String, String)>,
}

impl Check {
    fn problem(&mut self, path: &str, reason: impl Into<String>) {
        if self.problems.len() < PROBLEMS {
            self.problems.push(Problem {
                path: path.to_string(),
                reason: reason.into(),
            });
        } else {
            self.more += 1;
        }
    }

    fn card(&mut self, title: &str, data: &Value) -> Card {
        let mut card = Card {
            title: line(title, usize::MAX),
            subtitle: None,
            group: None,
            state: CardState::Active,
            children: Vec::new(),
        };
        if let Some(ch) = title.split_whitespace().find_map(unseen) {
            self.problem("title", unseen_reason(ch));
        } else if card.title.is_empty() {
            self.problem("title", "must not be empty");
        } else if card.title.chars().count() > TITLE_CHARS {
            self.problem("title", too_long(card.title.chars().count(), TITLE_CHARS));
        }
        let Some(map) = data.as_object() else {
            self.problem(
                "",
                "the card must be an object with \"children\", a list of elements",
            );
            return card;
        };
        let bytes = serde_json::to_string(data).map_or(0, |json| json.len());
        if bytes > AUTHORED_BYTES {
            self.problem(
                "",
                format!("the card is {bytes} bytes of JSON; at most {AUTHORED_BYTES}"),
            );
            return card;
        }
        for key in map.keys() {
            match key.as_str() {
                "subtitle" | "group" | "children" => {}
                "type" if map[key] == "card" => {}
                "title" => self.problem(
                    "title",
                    "the card's title is the widget's own \"title\"; leave it out here",
                ),
                other => self.problem(
                    "",
                    format!("unknown field \"{other}\"; a card takes subtitle, group, children"),
                ),
            }
        }
        card.subtitle = self.string(map, "", "subtitle", SUBTITLE_CHARS, false);
        card.group = self.string(map, "", "group", GROUP_CHARS, false);
        // A newer card of a group locks the older ones. A tree must not be
        // able to do that to a card that the daemon built.
        if let Some(group) = &card.group
            && super::BUILT_IN_KINDS.contains(&group.as_str())
        {
            self.problem(
                "group",
                format!("\"{group}\" is the group of cards that Hey Computer builds itself; use another name"),
            );
        }
        card.children = self.children(map, "", 1, "card");
        if card.children.is_empty() && self.problems.is_empty() {
            self.problem("", "needs \"children\": a list with at least one element");
        }
        if self.nodes > AUTHORED_NODES {
            self.problem("", format!("more than {AUTHORED_NODES} elements"));
        }
        if self.code_lines > AUTHORED_CODE_LINES {
            self.problem(
                "",
                format!(
                    "{} lines of code and diff together; at most {AUTHORED_CODE_LINES}",
                    self.code_lines
                ),
            );
        }
        if self.names.len() > AUTHORED_NAMED {
            self.problem(
                "",
                format!(
                    "{} named controls; at most {AUTHORED_NAMED}",
                    self.names.len()
                ),
            );
        }
        for (path, of) in std::mem::take(&mut self.counts) {
            if !self.ticked.contains(&of) {
                self.problem(
                    &path,
                    format!(
                        "nothing to count: no toggle and no item with \"name\" and \"checked\" has a name that starts with \"{of}.\" or is \"{of}\""
                    ),
                );
            }
        }
        card
    }

    fn children(
        &mut self,
        map: &Map<String, Value>,
        path: &str,
        depth: usize,
        within: &str,
    ) -> Vec<Node> {
        let at = field(path, "children");
        let list = match map.get("children") {
            None | Some(Value::Null) => return Vec::new(),
            Some(Value::Array(list)) => list,
            Some(_) => {
                self.problem(&at, "must be a list of elements");
                return Vec::new();
            }
        };
        if depth > DEPTH {
            if !list.is_empty() {
                self.problem(&at, format!("nested deeper than {DEPTH} levels"));
            }
            return Vec::new();
        }
        let mut out = Vec::with_capacity(list.len());
        for (i, value) in list.iter().enumerate() {
            // Past the limit a tree is refused anyway. Stop before a huge one
            // costs time.
            if self.nodes > AUTHORED_NODES {
                break;
            }
            self.nodes += 1;
            let at = format!("{at}[{i}]");
            if let Some(node) = self.node(value, &at, depth, within) {
                out.push(node);
            }
        }
        out
    }

    fn node(&mut self, value: &Value, path: &str, depth: usize, within: &str) -> Option<Node> {
        let in_choice = within == "choice";
        let Some(map) = value.as_object() else {
            self.problem(
                path,
                "must be an element: an object with \"type\", like {\"type\": \"text\", \"text\": \"...\"}",
            );
            return None;
        };
        let kind = match map.get("type") {
            Some(Value::String(kind)) => kind.as_str(),
            // Computer leaves it out where only one element is meant, and is
            // understood there: the quick model did so in three of four cards.
            None if in_choice => "option",
            None if matches!(within, "list" | "grid") && map.contains_key("title") => "item",
            _ => {
                self.problem(path, format!("needs \"type\": one of {}", element_names()));
                return None;
            }
        };
        let Some((_, fields)) = ELEMENTS.iter().find(|(name, _)| *name == kind) else {
            self.problem(path, unknown_element(kind));
            return None;
        };
        if in_choice != (kind == "option") {
            self.problem(
                path,
                if in_choice {
                    format!("only \"option\" can be inside \"choice\", not \"{kind}\"")
                } else {
                    "\"option\" belongs inside \"choice\"".to_string()
                },
            );
            return None;
        }
        for key in map.keys() {
            if key == "type" || fields.contains(&key.as_str()) {
                continue;
            }
            let reason = match (kind, key.as_str()) {
                ("code", "lines") => {
                    "\"lines\" is worked out for you; give the code as \"text\"".to_string()
                }
                ("diff", "lines") => {
                    "\"lines\" is worked out for you; give \"before\" and \"after\"".to_string()
                }
                ("item", "action") => {
                    "only a button has an \"action\"; for a link give the item \"url\", and what is ticked goes along with the next message by itself".to_string()
                }
                ("toggle" | "slider" | "choice" | "field", "action") => {
                    "only a button has an \"action\"; leave it out, as what this holds goes along with the next message by itself".to_string()
                }
                _ if fields.is_empty() => {
                    format!("unknown field \"{key}\"; \"{kind}\" takes no fields")
                }
                _ => format!(
                    "unknown field \"{key}\"; \"{kind}\" takes {}",
                    fields.join(", ")
                ),
            };
            self.problem(path, reason);
        }

        let before = self.problems.len() + self.more;
        let node = self.element(kind, map, path, depth);
        (self.problems.len() + self.more == before).then_some(node)
    }

    /// The element, built from whatever could be read. The caller drops it if
    /// reading it left a problem.
    fn element(&mut self, kind: &str, map: &Map<String, Value>, path: &str, depth: usize) -> Node {
        match kind {
            "section" => Node::Section {
                title: self.string(map, path, "title", TITLE_CHARS, false),
                children: self.children(map, path, depth + 1, kind),
            },
            "row" => Node::Row {
                children: self.children(map, path, depth + 1, kind),
            },
            "grid" => Node::Grid {
                children: self.children(map, path, depth + 1, kind),
            },
            "list" => Node::List {
                numbered: false,
                children: self.children(map, path, depth + 1, kind),
            },
            "item" => {
                let name = self.name(map, path, false);
                let checked = self.boolean(map, path, "checked");
                match (&name, checked) {
                    (Some(_), None) => self.problem(
                        path,
                        "an item with \"name\" can be ticked and needs \"checked\": true or false",
                    ),
                    (None, Some(_)) => self.problem(
                        path,
                        "\"checked\" needs a \"name\", so that the tick can be told apart",
                    ),
                    _ => {}
                }
                if let (Some(name), Some(_)) = (&name, checked) {
                    self.ticked.insert(first_segment(name).to_string());
                }
                Node::Item {
                    title: self
                        .string(map, path, "title", TITLE_CHARS, true)
                        .unwrap_or_default(),
                    subtitle: self.string(map, path, "subtitle", SUBTITLE_CHARS, false),
                    meta: self.string(map, path, "meta", LABEL_CHARS, false),
                    icon: self.icon(map, path),
                    tone: self.tone(map, path),
                    url: self.url(map, path, false),
                    name,
                    checked,
                    portion: None,
                    action: None,
                    children: self.children(map, path, depth + 1, kind),
                }
            }
            "disclosure" => Node::Disclosure {
                title: self
                    .string(map, path, "title", TITLE_CHARS, true)
                    .unwrap_or_default(),
                open: self.boolean(map, path, "open").unwrap_or(false),
                children: self.children(map, path, depth + 1, kind),
            },
            "text" => Node::Text {
                text: self.text(map, path, "text", TEXT_CHARS, true),
                role: self
                    .named(map, path, "role", TextRole::ALL)
                    .unwrap_or_default(),
                tone: self.tone(map, path),
            },
            "badge" => Node::Badge {
                text: self
                    .string(map, path, "text", LABEL_CHARS, true)
                    .unwrap_or_default(),
                tone: self.tone(map, path),
                icon: self.icon(map, path),
            },
            "code" => Node::Code {
                lang: self.string(map, path, "lang", LANG_CHARS, false),
                text: self.code(map, path, "text", true),
                lines: Vec::new(),
            },
            "diff" => {
                let before = self.code(map, path, "before", false);
                let after = self.code(map, path, "after", false);
                if before.is_empty() && after.is_empty() {
                    self.problem(path, "needs \"before\", \"after\" or both");
                }
                Node::Diff {
                    lang: self.string(map, path, "lang", LANG_CHARS, false),
                    before,
                    after,
                    lines: Vec::new(),
                }
            }
            "progress" => {
                let value = self.int(map, path, "value", true).unwrap_or(0);
                let max = self.int(map, path, "max", true).unwrap_or(1);
                let fits = |n: i64| u32::try_from(n).ok();
                let (value, max) = match (fits(value), fits(max).filter(|max| *max > 0)) {
                    (Some(value), Some(max)) if value <= max => (value, max),
                    _ => {
                        self.problem(
                            path,
                            "needs whole numbers with \"max\" at least 1 and \"value\" from 0 to \"max\"",
                        );
                        (0, 1)
                    }
                };
                Node::Progress {
                    value,
                    max,
                    label: self.string(map, path, "label", LABEL_CHARS, false),
                }
            }
            "image" => Node::Image {
                url: self.url(map, path, true).unwrap_or_default(),
                alt: self
                    .string(map, path, "alt", TEXT_CHARS, true)
                    .unwrap_or_default(),
                aspect: self
                    .named(map, path, "aspect", Aspect::ALL)
                    .unwrap_or_default(),
            },
            "divider" => Node::Divider {},
            "count" => {
                let of = self
                    .string(map, path, "of", NAME_SEGMENT_CHARS, true)
                    .unwrap_or_default();
                if !of.is_empty() && !is_segment(&of) {
                    self.problem(
                        &field(path, "of"),
                        "must be the first segment of the names to count: a-z, 0-9 and \"_\"",
                    );
                }
                self.counts.push((path.to_string(), of.clone()));
                Node::Count {
                    of,
                    label: self
                        .string(map, path, "label", LABEL_CHARS, true)
                        .unwrap_or_default(),
                }
            }
            "button" => {
                if map.get("action").is_none_or(Value::is_null) {
                    self.problem(
                        path,
                        format!("a button needs an \"action\": one of {AUTHORED_ACTIONS}"),
                    );
                }
                Node::Button {
                    name: self.name(map, path, true).unwrap_or_default(),
                    label: self.label(map, path),
                    tone: self.tone(map, path),
                    icon: self.icon(map, path),
                    action: self.action(map, path),
                }
            }
            "toggle" => {
                let name = self.name(map, path, true).unwrap_or_default();
                self.ticked.insert(first_segment(&name).to_string());
                Node::Toggle {
                    name,
                    label: self.label(map, path),
                    checked: self.boolean(map, path, "checked").unwrap_or(false),
                    action: None,
                }
            }
            "slider" => self.slider(map, path),
            "choice" => self.choice(map, path, depth),
            "option" => Node::Opt {
                value: self
                    .string(map, path, "value", LABEL_CHARS, true)
                    .unwrap_or_default(),
                label: self.label(map, path),
            },
            "field" => Node::Field {
                name: self.name(map, path, true).unwrap_or_default(),
                label: self.label(map, path),
                // One line, as `check_values` wants it back.
                value: self.string(map, path, "value", TEXT_CHARS, false),
                action: None,
            },
            // `ELEMENTS` has no other name.
            _ => Node::Unknown {
                children: Vec::new(),
            },
        }
    }

    fn slider(&mut self, map: &Map<String, Value>, path: &str) -> Node {
        let min = self.int(map, path, "min", true).unwrap_or(0);
        let max = self.int(map, path, "max", true).unwrap_or(1);
        let step = self.int(map, path, "step", false).unwrap_or(1);
        let value = self.int(map, path, "value", false).unwrap_or(min);
        let small = |n: i64| i32::try_from(n).is_ok();
        if !(small(min) && small(max) && small(step) && small(value)) {
            self.problem(path, "the numbers of a slider must fit 32 bits");
        } else if min >= max {
            self.problem(path, "\"min\" must be below \"max\"");
        } else if step < 1 {
            self.problem(path, "\"step\" must be at least 1");
        } else if (max - min) / step > SLIDER_STEPS {
            self.problem(
                path,
                format!(
                    "more than {SLIDER_STEPS} steps from \"min\" to \"max\"; use a larger \"step\""
                ),
            );
        } else if value < min || value > max || (value - min) % step != 0 {
            self.problem(
                path,
                "\"value\" must be from \"min\" to \"max\" and a whole number of steps above \"min\"",
            );
        }
        Node::Slider {
            name: self.name(map, path, true).unwrap_or_default(),
            label: self.label(map, path),
            min: i32::try_from(min).unwrap_or(0),
            max: i32::try_from(max).unwrap_or(1),
            step: u32::try_from(step).unwrap_or(1),
            value: i32::try_from(value).unwrap_or(0),
            unit: self.string(map, path, "unit", LABEL_CHARS, false),
            action: None,
        }
    }

    fn choice(&mut self, map: &Map<String, Value>, path: &str, depth: usize) -> Node {
        let children = self.children(map, path, depth + 1, "choice");
        let value = self.string(map, path, "value", LABEL_CHARS, false);
        let mut seen = BTreeSet::new();
        for child in &children {
            if let Node::Opt { value, .. } = child
                && !seen.insert(value.as_str())
            {
                self.problem(path, format!("option value \"{value}\" is used twice"));
            }
        }
        // A bad option has its own problem already.
        let listed = map
            .get("children")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        if listed == 0 {
            self.problem(
                path,
                "needs \"children\": at least one {\"type\": \"option\", \"value\": \"...\", \"label\": \"...\"}",
            );
        } else if listed > OPTIONS {
            self.problem(path, format!("{listed} options; at most {OPTIONS}"));
        }
        if let Some(chosen) = &value
            && listed == children.len()
            && !seen.contains(chosen.as_str())
        {
            self.problem(
                &field(path, "value"),
                format!("\"{chosen}\" is not the \"value\" of one of the options"),
            );
        }
        Node::Choice {
            name: self.name(map, path, true).unwrap_or_default(),
            label: self.label(map, path),
            value,
            action: None,
            children,
        }
    }

    /// One line. `None` if it is missing or empty, which is a problem only if
    /// it is `required`.
    fn string(
        &mut self,
        map: &Map<String, Value>,
        path: &str,
        key: &str,
        max: usize,
        required: bool,
    ) -> Option<String> {
        let text = match map.get(key) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => {
                // White space of any kind becomes a space. What is left and
                // does not show has no business in a line.
                if let Some(ch) = text.split_whitespace().find_map(unseen) {
                    self.problem(&field(path, key), unseen_reason(ch));
                    return None;
                }
                line(text, usize::MAX)
            }
            Some(_) => {
                self.problem(&field(path, key), "must be text");
                return None;
            }
        };
        if text.is_empty() {
            if required {
                self.problem(path, format!("needs \"{key}\""));
            }
            return None;
        }
        let chars = text.chars().count();
        if chars > max {
            self.problem(&field(path, key), too_long(chars, max));
            return None;
        }
        Some(text)
    }

    /// Text that keeps its line breaks.
    fn text(
        &mut self,
        map: &Map<String, Value>,
        path: &str,
        key: &str,
        max: usize,
        required: bool,
    ) -> String {
        let text = match map.get(key) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => {
                if let Some(ch) = unseen(&text.replace("\r\n", "\n")) {
                    self.problem(&field(path, key), unseen_reason(ch));
                    return String::new();
                }
                para(text, usize::MAX)
            }
            Some(_) => {
                self.problem(&field(path, key), "must be text");
                return String::new();
            }
        };
        let chars = text.chars().count();
        if text.is_empty() && required {
            self.problem(path, format!("needs \"{key}\""));
        } else if chars > max {
            self.problem(&field(path, key), too_long(chars, max));
        }
        text
    }

    /// Code, as it was written, without the line break at its very end.
    fn code(&mut self, map: &Map<String, Value>, path: &str, key: &str, required: bool) -> String {
        let text = match map.get(key) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.replace("\r\n", "\n"),
            Some(_) => {
                self.problem(&field(path, key), "must be text");
                return String::new();
            }
        };
        let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
        if let Some(ch) = unseen(&text) {
            self.problem(&field(path, key), unseen_reason(ch));
            return String::new();
        }
        if text.trim().is_empty() {
            if required {
                self.problem(path, format!("needs \"{key}\""));
            }
            return String::new();
        }
        self.code_lines += text.split('\n').count();
        text
    }

    fn label(&mut self, map: &Map<String, Value>, path: &str) -> String {
        self.string(map, path, "label", LABEL_CHARS, true)
            .unwrap_or_default()
    }

    fn boolean(&mut self, map: &Map<String, Value>, path: &str, key: &str) -> Option<bool> {
        match map.get(key) {
            None | Some(Value::Null) => None,
            Some(Value::Bool(flag)) => Some(*flag),
            Some(_) => {
                self.problem(&field(path, key), "must be true or false");
                None
            }
        }
    }

    fn int(
        &mut self,
        map: &Map<String, Value>,
        path: &str,
        key: &str,
        required: bool,
    ) -> Option<i64> {
        let number = match map.get(key) {
            None | Some(Value::Null) => {
                if required {
                    self.problem(path, format!("needs \"{key}\", a whole number"));
                }
                return None;
            }
            Some(Value::Number(number)) => number,
            Some(_) => {
                self.problem(&field(path, key), "must be a whole number");
                return None;
            }
        };
        // `5.0` is a whole number that was written with a point.
        let int = number.as_i64().or_else(|| {
            number
                .as_f64()
                .filter(|float| float.fract() == 0.0 && float.abs() < 1e15)
                .map(|float| float as i64)
        });
        if int.is_none() {
            self.problem(&field(path, key), "must be a whole number");
        }
        int
    }

    fn name(&mut self, map: &Map<String, Value>, path: &str, required: bool) -> Option<String> {
        let name = match map.get("name") {
            None | Some(Value::Null) => {
                if required {
                    self.problem(
                        path,
                        "needs \"name\": what tells this control apart, like \"size\" or \"task.2\"",
                    );
                }
                return None;
            }
            Some(Value::String(name)) => name.as_str(),
            Some(_) => {
                self.problem(&field(path, "name"), "must be text");
                return None;
            }
        };
        if !is_name(name) {
            self.problem(
                &field(path, "name"),
                format!(
                    "\"{}\" is not a name: at most {NAME_SEGMENTS} segments of a-z, 0-9 and \"_\" (each at most {NAME_SEGMENT_CHARS} characters), joined by \".\"",
                    line(name, 40)
                ),
            );
            return None;
        }
        if !self.names.insert(name.to_string()) {
            self.problem(
                &field(path, "name"),
                format!("\"{name}\" is used twice; every name is used once in a card"),
            );
            return None;
        }
        Some(name.to_string())
    }

    fn url(&mut self, map: &Map<String, Value>, path: &str, required: bool) -> Option<String> {
        let raw = match map.get("url") {
            Some(Value::String(raw)) if !raw.trim().is_empty() => raw,
            None | Some(Value::Null | Value::String(_)) => {
                if required {
                    self.problem(path, "needs \"url\"");
                }
                return None;
            }
            Some(_) => {
                self.problem(&field(path, "url"), "must be text");
                return None;
            }
        };
        match super::data::link(raw) {
            Ok(url) => Some(url),
            Err(reason) => {
                self.problem(&field(path, "url"), reason);
                None
            }
        }
    }

    fn tone(&mut self, map: &Map<String, Value>, path: &str) -> Tone {
        self.named(map, path, "tone", Tone::ALL).unwrap_or_default()
    }

    fn icon(&mut self, map: &Map<String, Value>, path: &str) -> Option<Icon> {
        self.named(map, path, "icon", Icon::ALL)
    }

    /// The one of `all` that has the field's text as its name on the wire.
    /// `None` if the field is missing, and with a problem if it names none.
    fn named<T: Serialize + Copy>(
        &mut self,
        map: &Map<String, Value>,
        path: &str,
        key: &str,
        all: &[T],
    ) -> Option<T> {
        let wire = |value: &T| match serde_json::to_value(value) {
            Ok(Value::String(name)) => name,
            _ => String::new(),
        };
        let wanted = match map.get(key) {
            None | Some(Value::Null) => return None,
            Some(Value::String(wanted)) => wanted.trim(),
            Some(_) => "",
        };
        if let Some(found) = all.iter().find(|value| wire(value) == wanted) {
            return Some(*found);
        }
        let names: Vec<String> = all.iter().map(wire).collect();
        self.problem(
            &field(path, key),
            format!(
                "unknown {key} \"{}\"; use one of {}",
                line(wanted, 40),
                names.join(", ")
            ),
        );
        None
    }

    fn action(&mut self, map: &Map<String, Value>, path: &str) -> Option<Action> {
        let at = field(path, "action");
        let action = match map.get("action") {
            None | Some(Value::Null) => return None,
            Some(Value::Object(action)) => action,
            Some(_) => {
                self.problem(
                    &at,
                    "must be an object like {\"type\": \"prompt\", \"text\": \"...\"}",
                );
                return None;
            }
        };
        let kind = match action.get("type") {
            Some(Value::String(kind)) => kind.as_str(),
            _ => {
                self.problem(&at, format!("needs \"type\": one of {AUTHORED_ACTIONS}"));
                return None;
            }
        };
        let fields: &[&str] = match kind {
            "prompt" | "compose" | "submit" => &["text"],
            "url" => &["url"],
            "host" => {
                self.problem(
                    &at,
                    format!(
                        "\"host\" actions exist only in cards that Hey Computer builds itself; a card you write can use {AUTHORED_ACTIONS}"
                    ),
                );
                return None;
            }
            other => {
                self.problem(
                    &at,
                    format!(
                        "unknown action \"{}\"; a card you write can use {AUTHORED_ACTIONS}",
                        line(other, 40)
                    ),
                );
                return None;
            }
        };
        let before = self.problems.len() + self.more;
        for key in action.keys() {
            if key == "type" || fields.contains(&key.as_str()) {
                continue;
            }
            let reason = if kind == "compose" && key == "hint" {
                "\"hint\" exists only in cards that Hey Computer builds itself; give \"text\""
                    .to_string()
            } else {
                format!(
                    "unknown field \"{key}\"; a \"{kind}\" action takes {}",
                    fields.join(", ")
                )
            };
            self.problem(&at, reason);
        }
        let built = match kind {
            "url" => Action::Url {
                url: self.url(action, &at, true).unwrap_or_default(),
            },
            _ => {
                let text = dense(&self.text(action, &at, "text", usize::MAX, true));
                let chars = text.chars().count();
                if chars > AUTHORED_ACTION_CHARS {
                    let reason = too_long(chars, AUTHORED_ACTION_CHARS);
                    self.problem(&field(&at, "text"), reason);
                }
                let lines = text.lines().count();
                if lines > AUTHORED_ACTION_LINES {
                    let reason = format!(
                        "{lines} lines, empty ones included; at most {AUTHORED_ACTION_LINES}"
                    );
                    self.problem(&field(&at, "text"), reason);
                }
                match kind {
                    "prompt" => Action::Prompt { text },
                    "submit" => Action::Submit { text },
                    _ => Action::Compose { text, hint: None },
                }
            }
        };
        (self.problems.len() + self.more == before).then_some(built)
    }
}

fn field(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn too_long(chars: usize, max: usize) -> String {
    format!("{chars} characters; at most {max}")
}

fn element_names() -> String {
    ELEMENTS
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// With what to write instead, where a known mistake is behind the name.
fn unknown_element(kind: &str) -> String {
    let instead = match kind {
        "card" => "the card is the widget itself; put its elements into \"children\"",
        "checkbox" | "check" | "task" | "todo" => {
            "for something to tick use \"item\" with \"name\" and \"checked\""
        }
        "switch" => "use \"toggle\"",
        "select" | "dropdown" | "radio" | "segmented" => "use \"choice\" with \"option\" children",
        "input" | "textfield" | "text_field" | "textarea" => "use \"field\"",
        "link" => "use \"button\" with a \"url\" action, or \"url\" on an \"item\"",
        "heading" | "title" | "header" | "paragraph" | "markdown" | "label" => {
            "use \"text\", or the \"title\" of a \"section\""
        }
        "chip" | "tag" | "pill" => "use \"badge\"",
        "column" | "stack" | "group" | "box" | "container" => "use \"section\" or \"list\"",
        "details" | "accordion" | "collapsible" => "use \"disclosure\"",
        "separator" | "hr" | "rule" => "use \"divider\"",
        "meter" | "gauge" => "use \"progress\"",
        "img" | "picture" => "use \"image\"",
        "cover" | "course" | "split" | "stepper" => {
            "only the kinds \"weather\" and \"recipe\" make it: call show_widget with one of them as \"kind\", and with its data"
        }
        "agenda" | "people" | "pages" | "event" | "timeline" | "calendar" => {
            "only the kind \"calendar\" makes it: call show_widget with that as \"kind\", and with its data"
        }
        "track" | "merge_request" | "pull_request" => {
            "only the kind \"merge_request\" makes it: call show_widget with that as \"kind\", and with its data"
        }
        _ => "",
    };
    let kind = line(kind, 40);
    if instead.is_empty() {
        format!(
            "unknown element \"{kind}\"; the elements are {}",
            element_names()
        )
    } else {
        format!("unknown element \"{kind}\"; {instead}")
    }
}

fn is_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= NAME_SEGMENT_CHARS
        && segment
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Whether `name` can name a control.
pub(super) fn is_name(name: &str) -> bool {
    let mut segments = 0;
    name.split('.').all(|segment| {
        segments += 1;
        is_segment(segment)
    }) && segments <= NAME_SEGMENTS
}

pub(super) fn first_segment(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}
