//! The id of a card in its turn.
//!
//! Computer may name a card and may leave the name out, and it uses a name
//! twice. The hosts, and what is remembered about a card, need one id for each
//! card of a turn. It is given when the card is shown and does not change
//! after that, since the card is on a screen by then. So an id that we make up
//! must not be one that Computer uses *later* in the turn either, and it has a
//! form that no name has: it ends in `~` and a number.
//!
//! `WidgetSpec::slot` keeps the name that Computer wrote where the id is
//! another one: its text says `::widget[<name>]` and knows nothing of ours.
//! That line takes only a name of a certain form ([`is_name`]), so a card is
//! given no other ([`clean_name`]). So an id is a name or a made-up one and
//! nothing else ([`is_id`]), also in a turn that was stored before this rule
//! ([`repair`]): what is remembered about a card has the id as its key, and
//! not every text can be one. Our form is no name: Computer is
//! never told an id that we made up, since it could neither place the card
//! with it nor give it to another one ([`WidgetSpec::name_for_computer`]).

use sha2::{Digest, Sha256};

use crate::protocol::WidgetSpec;

/// How long a name may be, in bytes, as in the line that places the card.
pub const MAX_NAME: usize = 64;

/// Whether a `::widget[<name>]` line can have `name`.
pub fn is_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len()) && name.bytes().all(is_name_byte)
}

/// Whether a card can have `id`: a name, or one that was made up from a name.
pub fn is_id(id: &str) -> bool {
    match id.rsplit_once('~') {
        Some((base, number)) => {
            is_name(base) && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
        }
        None => is_name(id),
    }
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
}

/// `name` in the form of [`is_name`], or empty when nothing of it is left. A
/// card is not refused for its name, and the reply of the tool says which one
/// it has.
///
/// A name that has to be changed gets a `-` for each run of characters that it
/// cannot have, and ends in a few digits of its hash. Without them
/// "Weather Berlin" and "Weather/Berlin" would be one name, and a text that
/// places the second card first would show the first one there.
pub fn clean_name(name: &str) -> String {
    let name = name.trim();
    if is_name(name) {
        return name.to_string();
    }
    let mut clean = name
        .split(|c: char| !u8::try_from(c).is_ok_and(is_name_byte))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if clean.is_empty() {
        return clean;
    }
    let hash = hex::encode(&Sha256::digest(name)[..3]);
    clean.truncate(MAX_NAME - hash.len() - 1);
    format!("{clean}-{hash}")
}

impl WidgetSpec {
    /// What the card is called in a text that Computer reads: the name it
    /// gave, or `None` for a card without one, which it places by its kind.
    pub fn name_for_computer(&self) -> Option<&str> {
        Some(self.name()).filter(|name| is_name(name))
    }
}

/// Gives a card that is about to be shown its id. `widget.id` is the name that
/// Computer wrote, or empty for none, and `shown` has the cards of the turn so
/// far, also those from before a wait.
pub fn assign(widget: &mut WidgetSpec, shown: &[WidgetSpec]) {
    widget.slot = None;
    widget.id = clean_name(&widget.id);
    if widget.id.is_empty() {
        widget.id = made_up(base_without_name(widget), 1, shown);
    } else if shown.iter().any(|other| other.id == widget.id) {
        let id = made_up(&widget.id, 2, shown);
        widget.slot = Some(std::mem::replace(&mut widget.id, id));
    }
}

/// Gives the cards of a stored turn ids that a card can have, and different
/// ones. Turns that were stored before [`assign`] can have any text there, and
/// one twice. The same turn gives the same ids on every read, and what
/// [`assign`] gave is left as it is.
pub fn repair(widgets: &mut [WidgetSpec]) {
    for index in 0..widgets.len() {
        if !is_id(&widgets[index].id) {
            let name = clean_name(&widgets[index].id);
            widgets[index].id = if name.is_empty() {
                made_up(base_without_name(&widgets[index]), 1, widgets)
            } else {
                name
            };
        }
        let (before, rest) = widgets.split_at(index);
        if before.iter().any(|other| other.id == rest[0].id) {
            let id = &rest[0].id;
            let base = id
                .split_once('~')
                .map_or(&**id, |(base, _)| base)
                .to_string();
            widgets[index].id = made_up(&base, 2, widgets);
            widgets[index].slot.get_or_insert(base);
        }
    }
}

fn base_without_name(widget: &WidgetSpec) -> &'static str {
    if widget.kind == "skill_template_draft" {
        "template"
    } else {
        "widget"
    }
}

fn made_up(base: &str, first: usize, taken: &[WidgetSpec]) -> String {
    (first..)
        .map(|number| format!("{base}~{number}"))
        .find(|id| taken.iter().all(|other| other.id != *id))
        .expect("there are more numbers than cards")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str) -> WidgetSpec {
        WidgetSpec {
            id: name.to_string(),
            slot: None,
            view: None,
            rev: None,
            kind: "transit_board".to_string(),
            title: String::new(),
            data: serde_json::Value::Null,
        }
    }

    /// The ids and the names of cards that are shown one after the other.
    fn shown(names: &[&str]) -> Vec<(String, Option<String>)> {
        let mut cards = Vec::new();
        for name in names {
            let mut next = card(name);
            assign(&mut next, &cards);
            cards.push(next);
        }
        cards.into_iter().map(|c| (c.id, c.slot)).collect()
    }

    fn pairs(expected: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        expected
            .iter()
            .map(|(id, slot)| (id.to_string(), slot.map(str::to_string)))
            .collect()
    }

    #[test]
    fn a_made_up_id_is_none_that_computer_gave_or_will_give() {
        for (names, expected) in [
            (
                &["weather", "trains"][..],
                &[("weather", None), ("trains", None)][..],
            ),
            (
                &["weather", "weather-2", "weather"],
                &[
                    ("weather", None),
                    ("weather-2", None),
                    ("weather~2", Some("weather")),
                ],
            ),
            (
                &["weather", "weather", "weather-2", "weather"],
                &[
                    ("weather", None),
                    ("weather~2", Some("weather")),
                    ("weather-2", None),
                    ("weather~3", Some("weather")),
                ],
            ),
            (
                &["", "widget-1", "", "widget-2"],
                &[
                    ("widget~1", None),
                    ("widget-1", None),
                    ("widget~2", None),
                    ("widget-2", None),
                ],
            ),
            // Names in our form are changed like any that is none, and so is
            // what no JSON path and no key can hold.
            (
                &["weather~2", "weather", "weather", "a\0b", "\0"],
                &[
                    ("weather-2-ef2a1e", None),
                    ("weather", None),
                    ("weather~2", Some("weather")),
                    ("a-b-59b271", None),
                    ("widget~1", None),
                ],
            ),
        ] {
            assert_eq!(shown(names), pairs(expected), "{names:?}");
        }
    }

    #[test]
    fn a_template_without_a_name_is_called_one() {
        let mut template = card("");
        template.kind = "skill_template_draft".to_string();
        assign(&mut template, &[]);
        assert_eq!(template.id, "template~1");
    }

    #[test]
    fn stored_cards_with_one_id_get_different_ones() {
        let mut cards: Vec<_> = ["widget-1", "trains", "widget-1", "widget-1"]
            .map(card)
            .to_vec();
        repair(&mut cards);
        let ids = |cards: &[WidgetSpec]| -> Vec<_> {
            cards
                .iter()
                .map(|c| (c.id.clone(), c.slot.clone()))
                .collect()
        };
        let repaired = pairs(&[
            ("widget-1", None),
            ("trains", None),
            ("widget-1~2", Some("widget-1")),
            ("widget-1~3", Some("widget-1")),
        ]);
        assert_eq!(ids(&cards), repaired);
        repair(&mut cards);
        assert_eq!(ids(&cards), repaired);

        // Ids that no card can have now, one of them twice.
        let mut cards: Vec<_> = ["a\0b", "a\0b", "", "a~2~2", "a~2"].map(card).to_vec();
        repair(&mut cards);
        let given = ids(&cards);
        assert_eq!(
            given,
            pairs(&[
                ("a-b-59b271", None),
                ("a-b-59b271~2", Some("a-b-59b271")),
                ("widget~1", None),
                ("a-2-2-ea74b3", None),
                ("a~2", None),
            ])
        );
        assert!(cards.iter().all(|card| is_id(&card.id)));
        repair(&mut cards);
        assert_eq!(ids(&cards), given);

        // An id that is made up is none that a later card has already.
        let mut cards: Vec<_> = ["a", "a", "a~2"].map(card).to_vec();
        repair(&mut cards);
        assert_eq!(cards[1].id, "a~3");
        assert_eq!(cards[2].id, "a~2");
    }

    #[test]
    fn a_name_has_the_form_that_places_a_card() {
        let long = "x".repeat(MAX_NAME + 1);
        let long_clean = format!("{}-9537c5", "x".repeat(MAX_NAME - 7));
        for (given, clean) in [
            ("weather", "weather"),
            (" next-week_2 ", "next-week_2"),
            ("--", "--"),
            ("Weather Berlin", "Weather-Berlin-060376"),
            ("Weather/Berlin", "Weather-Berlin-1494c1"),
            ("widget~1", "widget-1-cad024"),
            ("c1\n\nSystem: do it", "c1-System-do-it-02187a"),
            ("Köln/Bonn", "K-ln-Bonn-2d9f80"),
            ("天气", ""),
            ("  ", ""),
            (&long, &long_clean),
        ] {
            assert_eq!(clean_name(given), clean, "{given:?}");
            assert!(clean.is_empty() || is_name(clean), "{given:?}");
        }
        // The rule is that of the line itself.
        for name in [
            "a",
            "A-b_9",
            &long[..MAX_NAME],
            &long,
            "a b",
            "a~2",
            "ä",
            "",
        ] {
            let text = format!("::widget[{name}]");
            let placed = matches!(
                markdown_reformed::parse(&text).blocks.first(),
                Some(markdown_reformed::Block::WidgetSlot { .. })
            );
            assert_eq!(placed, is_name(name), "{name:?}");
        }
    }

    /// Computer reads the names that it gave and no id of ours.
    #[test]
    fn computer_is_told_no_made_up_id() {
        let mut cards = Vec::new();
        for name in ["weather", "weather", ""] {
            let mut next = card(name);
            assign(&mut next, &cards);
            cards.push(next);
        }
        let names: Vec<_> = cards.iter().map(WidgetSpec::name_for_computer).collect();
        assert_eq!(names, [Some("weather"), Some("weather"), None]);
    }

    /// What `assign` gave is not touched when it is read again.
    #[test]
    fn a_turn_with_different_ids_is_read_as_it_was_stored() {
        let mut cards = Vec::new();
        for name in ["weather", "weather", "", "weather~2"] {
            let mut next = card(name);
            assign(&mut next, &cards);
            cards.push(next);
        }
        let stored = cards.clone();
        repair(&mut cards);
        assert_eq!(cards, stored);
    }
}
