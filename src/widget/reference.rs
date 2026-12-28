//! What Computer has to know to write a card of its own (kind `card`), as the
//! description of `show_widget` says it.
//!
//! It stands there and not in the standing instructions, because those are
//! paid for in every request: they say when a card is worth it, and send
//! Computer here for the rest. agy reads the description of a tool when it is
//! about to use it.
//!
//! What can be made from the code is: the tones, icons and limits. The lines
//! about the elements are written by hand, and the tests below hold their
//! names and fields to what [`super::validate`] takes, and the example too.

use serde::Serialize;
use serde_json::Value;

use super::limits::*;
use super::tree::{Aspect, Icon, TextRole, Tone};

/// Name, fields (`?`: may be left out), and what it is for.
const ELEMENTS: &[(&str, &str, &str)] = &[
    ("section", "title?, children", "a part with a heading"),
    (
        "row",
        "children",
        "side by side: badges, or two or three buttons",
    ),
    (
        "grid",
        "children",
        "tiles of equal width, for two to four short facts (`item`)",
    ),
    ("list", "children", "rows below each other (`item`)"),
    (
        "item",
        "title, subtitle?, meta?, icon?, tone?, url?, name?, checked?, children?",
        "a row. `meta` is short and set apart (a time, a price). With `name` and `checked` it can be ticked. `children` are details of the row",
    ),
    (
        "disclosure",
        "title, open?, children",
        "folded away until it is opened",
    ),
    ("text", "text, role?, tone?", "a paragraph"),
    (
        "badge",
        "text, tone?, icon?",
        "one or two words about a state",
    ),
    ("code", "lang?, text", "code"),
    (
        "diff",
        "lang?, before?, after?",
        "the lines that go and the lines that come",
    ),
    ("progress", "value, max, label?", "whole numbers"),
    (
        "image",
        "url, alt, aspect?",
        "only with an https address that you have seen",
    ),
    ("divider", "", "a line"),
    (
        "count",
        "of, label",
        "how many are ticked of the items and toggles whose name starts with `of`: \"2/5 packed\"",
    ),
    (
        "button",
        "name, label, tone?, icon?, action",
        "`tone: \"accent\"` for the main one, at most one in a card",
    ),
    ("toggle", "name, label, checked?", "on or off"),
    (
        "slider",
        "name, label, min, max, step?, value?, unit?",
        "whole numbers",
    ),
    (
        "choice",
        "name, label, value?, children",
        "one of its `option` children; `value` is that of the chosen one",
    ),
    ("option", "value, label", "only in a `choice`"),
    ("field", "name, label, value?", "one line to type"),
];

const EXAMPLE: &str = r#"{"id": "lund", "kind": "card", "title": "Weekend in Lund", "data": {"subtitle": "Friday to Sunday · 2 people", "group": "lund", "children": [
{"type": "section", "title": "To pack", "children": [{"type": "count", "of": "pack", "label": "packed"}, {"type": "list", "children": [{"type": "item", "name": "pack.0", "checked": true, "title": "Tickets"}, {"type": "item", "name": "pack.1", "checked": false, "title": "Rain jackets", "meta": "2"}]}]},
{"type": "choice", "name": "room", "label": "Room", "value": "twin", "children": [{"type": "option", "value": "twin", "label": "Twin beds"}, {"type": "option", "value": "double", "label": "Double bed"}]},
{"type": "button", "name": "book", "label": "Book the room", "tone": "accent", "action": {"type": "compose", "text": "Book the room in Lund."}}, {"type": "button", "name": "weather", "label": "Weather in Lund", "action": {"type": "prompt", "text": "Weather in Lund?"}}]}}"#;

/// The names on the wire.
fn names<T: Serialize>(all: &[T]) -> String {
    all.iter()
        .filter_map(|value| match serde_json::to_value(value) {
            Ok(Value::String(name)) => Some(name),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The part of the description of `show_widget` about the kind `card`.
pub fn reference() -> String {
    let mut out = String::from(
        "Kind `card`: a card of your own, only if the person will operate it (tick off, choose, set, fill in, or press something that they will really want next) or asked for a card or widget. Buttons added to justify one do not count. \
         A list to tick off is one: check boxes in Markdown cannot be ticked. The weather and recipes have kinds of their own. \
         All else is Markdown, which has headings, tables, lists, code and callouts: a comparison, an overview, steps, a schedule, facts, a status, an explanation. In doubt, no card.\n\
         \n\
         `data` is `{\"subtitle\"?, \"group\"?, \"children\": [elements]}`. \
         An element is an object with `type`, also in a `grid` or a `list`, and these fields and no others (`?`: may be left out). \
         Text is plain, without Markdown or HTML.\n",
    );
    for (name, fields, about) in ELEMENTS {
        out.push_str(&format!("- `{name}` {{{fields}}}: {about}\n"));
    }
    out.push_str(&format!(
        "`tone`: {tones}. `role`: {roles} (`lead`: the one sentence that the card is about). `aspect`: {aspects}. `icon`: {icons}.\n\
         \n\
         Only a button has an `action`:\n\
         - `{{\"type\": \"compose\", \"text\"}}` puts `text` into the composer, and below it a line for each input that was changed. The person reads, changes and sends it. This is the button of a form. An input without a line was not touched: what stands there is your suggestion and not the person's decision, so ask before you act on it if it matters.\n\
         - `{{\"type\": \"prompt\", \"text\"}}` asks you `text` at once, without the inputs, if `label` says the same in at most {width} characters (\"Show the weather in Lund\"). Else it is a `compose`.\n\
         - `{{\"type\": \"url\", \"url\"}}` opens an https page. The name of its host is added for you, unless the text there has it: to the label of a button, and for the `url` of an item to its `meta`, or to its `subtitle` if `meta` is taken.\n\
         \n\
         `name` tells controls apart, each once in a card: up to {segments} parts of a-z, 0-9 and `_` with a dot between (`pack.0`), each up to {segment} characters. \
         `group`: of the cards with the same one only the newest can be used. Give one to a card that may change, and keep it in the new version.\n\
         \n\
         Limits in characters: `title` {title}; `subtitle` {subtitle}; `label`, `meta`, `unit`, badge, and `value` and `label` of an option {label}; `text`, `alt` and the `value` of a field {text}; `text` of an action {action} in {action_lines} lines; `url` {url}; `group` {group}; `lang` {lang}. \
         In one card: {nodes} elements, {depth} deep; {named} names; {options} options in a choice; {steps} steps on a slider; {lines} lines of code; {bytes} bytes of JSON.\n\
         \n\
         Keep it short, as on a phone: a `subtitle` only where the title needs one, nothing twice (in the subtitle and a tile, in a row and its details), a long list in sections, steps in their order without numbers. \
         The text of the answer does not repeat the rows of the card.\n\
         \n\
         Only facts that you have, no invented links, times, numbers or ratings. If the call is refused, correct what it says once. If it is refused again, answer without the card.\n\
         \n\
         Example: {EXAMPLE}",
        tones = names(Tone::ALL),
        roles = names(TextRole::ALL),
        aspects = names(Aspect::ALL),
        icons = names(Icon::ALL),
        width = ONE_LINE_WIDTH,
        segments = NAME_SEGMENTS,
        segment = NAME_SEGMENT_CHARS,
        title = TITLE_CHARS,
        subtitle = SUBTITLE_CHARS,
        label = LABEL_CHARS,
        text = TEXT_CHARS,
        action = AUTHORED_ACTION_CHARS,
        action_lines = AUTHORED_ACTION_LINES,
        url = URL_CHARS,
        group = GROUP_CHARS,
        lang = LANG_CHARS,
        nodes = AUTHORED_NODES,
        depth = DEPTH,
        named = AUTHORED_NAMED,
        options = OPTIONS,
        steps = SLIDER_STEPS,
        lines = AUTHORED_CODE_LINES,
        bytes = AUTHORED_BYTES,
    ));
    out
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use serde_json::json;

    use super::super::tree::{Action, CardState};
    use super::super::validate::{AUTHORED_ACTIONS, ELEMENTS as TAKEN};
    use super::super::{AUTHORED_KIND, Ctx, expand, validate};
    use super::*;

    /// The fields that a line names, and whether it says that one can be left out.
    fn fields(line: &str) -> BTreeMap<&str, bool> {
        line.split(", ")
            .filter(|field| !field.is_empty())
            .map(|field| match field.strip_suffix('?') {
                Some(field) => (field, true),
                None => (field, false),
            })
            .collect()
    }

    #[test]
    fn the_elements_and_their_fields_are_those_that_are_taken() {
        let told: BTreeMap<&str, BTreeSet<&str>> = ELEMENTS
            .iter()
            .map(|(name, line, _)| (*name, fields(line).into_keys().collect()))
            .collect();
        let taken: BTreeMap<&str, BTreeSet<&str>> = TAKEN
            .iter()
            .map(|(name, fields)| (*name, fields.iter().copied().collect()))
            .collect();
        assert_eq!(told, taken);
        assert_eq!(ELEMENTS.len(), TAKEN.len(), "one is told twice");
    }

    #[test]
    fn a_field_can_be_left_out_if_the_reference_says_so() {
        let value = |element: &str, field: &str| match (element, field) {
            ("choice", "children") => json!([{"type": "option", "value": "a", "label": "A"}]),
            ("choice" | "option", "value") => json!("a"),
            ("diff", "before" | "after") => json!("x"),
            ("field", "value") => json!("typed"),
            ("count", "of") => json!("tick"),
            (_, "children") => json!([{"type": "divider"}]),
            (_, "action") => json!({"type": "prompt", "text": "Go"}),
            (_, "checked" | "open") => json!(true),
            (_, "value" | "step") => json!(1),
            (_, "min") => json!(0),
            (_, "max") => json!(5),
            (_, "tone") => json!("good"),
            (_, "icon") => json!("train"),
            (_, "role") => json!("lead"),
            (_, "aspect") => json!("wide"),
            (_, "name") => json!("own"),
            (_, "url") => json!("https://example.org/a"),
            _ => json!("Words"),
        };
        for (element, line, _) in ELEMENTS {
            let fields = fields(line);
            let takes = |left_out: &dyn Fn(&str) -> bool| {
                let mut node = json!({"type": element});
                for field in fields.keys().filter(|field| !left_out(field)) {
                    node[*field] = value(element, field);
                }
                if *element == "option" {
                    node = json!({"type": "choice", "name": "c", "label": "C", "children": [node]});
                }
                let tick = json!({"type": "toggle", "name": "tick.0", "label": "T"});
                validate("T", &json!({"children": [node, tick]})).map(|_| ())
            };
            assert_eq!(takes(&|_| false), Ok(()), "{element} with all fields");
            // `item` has pairs that go together, and a diff needs one side.
            let least = |field: &str| fields[field] && (*element, field) != ("diff", "after");
            assert_eq!(takes(&least), Ok(()), "{element} without what is optional");
            for (needed, _) in fields.iter().filter(|(_, optional)| !**optional) {
                // An empty part is drawn as nothing, and does no harm.
                if *needed == "children" && *element != "choice" {
                    continue;
                }
                assert!(
                    takes(&|field| field == *needed).is_err(),
                    "{element} is taken without {needed}"
                );
            }
        }
    }

    #[test]
    fn the_actions_are_those_that_are_taken() {
        let text = reference();
        let told: BTreeSet<&str> = text
            .split("{\"type\": \"")
            .skip(1)
            .filter_map(|rest| rest.split_once('"'))
            .filter(|(name, _)| !TAKEN.iter().any(|(element, _)| element == name))
            .map(|(name, _)| name)
            .collect();
        let taken: BTreeSet<&str> = AUTHORED_ACTIONS
            .split([',', ' '])
            .filter(|word| !word.is_empty() && *word != "and")
            .collect();
        assert_eq!(told, taken);
    }

    /// The numbers come from the constants. A new limit has to be told, or
    /// said here to be none of Computer's business.
    #[test]
    fn every_limit_is_told() {
        let own = [
            "CODE_RUNS",
            "CODE_WORK",
            "PROBLEMS",
            "SEEN_HOST_CHARS",
            "SEEN_LABEL_WIDTH",
        ];
        let told = include_str!("reference.rs");
        let (told, _) = told.split_once("#[cfg(test)]").unwrap();
        for name in include_str!("limits.rs")
            .lines()
            .filter_map(|line| line.strip_prefix("pub const "))
            .filter_map(|line| line.split_once(':'))
            .map(|(name, _)| name)
            .filter(|name| !name.starts_with("EXPANDED_") && !own.contains(name))
        {
            assert!(told.contains(&format!("= {name},")), "{name} is not told");
        }
    }

    #[test]
    fn the_example_is_taken_and_sends_what_it_shows() {
        let example: Value = serde_json::from_str(EXAMPLE).unwrap();
        let spec = crate::mcp::parse_show_widget_args(&example).unwrap();
        assert_eq!(spec.kind, AUTHORED_KIND);
        let plain = Ctx {
            state: CardState::Active,
            automated: false,
            enacts_plan: false,
        };
        let card = expand(&spec.kind, &spec.title, &spec.data, plain).card;
        let action = |name: &str| card.control(name).unwrap().action().cloned();
        assert!(matches!(action("book"), Some(Action::Compose { .. })));
        assert!(matches!(action("weather"), Some(Action::Prompt { .. })));
    }
}
