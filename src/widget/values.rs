//! What the inputs of a card hold, and what a client may send for them.
//!
//! A client sends the value of every named input together with the name of
//! the control that was used. [`check_values`] holds them to the daemon's own
//! expansion of the card before anything is done with them: a level outside
//! the slider's range or an option the card does not offer is refused, not
//! clamped, because it means the client and the daemon see different cards.
//!
//! [`count_text`] and [`visible_texts`] are here as the reference for the
//! hosts, which each have their own. The shared fixtures hold all of them to
//! the same answers.

use super::tree::{Card, CardState, InputValue, Node, Values};
use super::validate::{Rejection, first_segment};

/// An input of a card and what it holds there.
enum Input<'a> {
    Tick(bool),
    Level {
        min: i32,
        max: i32,
        step: u32,
        value: i32,
    },
    Choice {
        options: Vec<&'a str>,
        value: Option<&'a str>,
    },
    Text(&'a str),
}

fn input(node: &Node) -> Option<(&str, Input<'_>)> {
    match node {
        Node::Item {
            name: Some(name),
            checked: Some(checked),
            ..
        } => Some((name, Input::Tick(*checked))),
        Node::Toggle { name, checked, .. } => Some((name, Input::Tick(*checked))),
        Node::Slider {
            name,
            min,
            max,
            step,
            value,
            ..
        } => Some((
            name,
            Input::Level {
                min: *min,
                max: *max,
                step: *step,
                value: *value,
            },
        )),
        Node::Stepper {
            name,
            min,
            max,
            value,
            ..
        } => Some((
            name,
            Input::Level {
                min: *min,
                max: *max,
                step: 1,
                value: *value,
            },
        )),
        Node::Choice {
            name,
            value,
            children,
            ..
        } => Some((
            name,
            Input::Choice {
                options: children
                    .iter()
                    .filter_map(|child| match child {
                        Node::Opt { value, .. } => Some(value.as_str()),
                        _ => None,
                    })
                    .collect(),
                value: value.as_deref(),
            },
        )),
        Node::Field { name, value, .. } => {
            Some((name, Input::Text(value.as_deref().unwrap_or(""))))
        }
        _ => None,
    }
}

/// What every input of the card holds as the card shows it: what a client
/// sends when nothing was touched. A choice with nothing chosen has no entry.
pub fn initial_values(card: &Card) -> Values {
    let mut values = Values::new();
    card.walk(&mut |node| {
        let Some((name, input)) = input(node) else {
            return;
        };
        let value = match input {
            Input::Tick(checked) => InputValue::Bool(checked),
            Input::Level { value, .. } => InputValue::Int(value.into()),
            Input::Choice {
                value: Some(value), ..
            } => InputValue::Text(value.to_string()),
            Input::Choice { value: None, .. } => return,
            Input::Text(text) => InputValue::Text(text.to_string()),
        };
        values.insert(name.to_string(), value);
    });
    values
}

/// The values of every input of `card` after a client sent `sent`: the card's
/// own, with the sent ones in their place.
///
/// Refused: a name that is no input of this card, a value of the wrong kind,
/// a level off the slider's range or steps, an option that the choice does
/// not have, text that is longer than a field takes or not one line.
///
/// The inputs of a card that is not active are read-only. A client sends
/// what they hold all the same, with a button that still works there, so
/// only a value that differs from the card's own is refused.
pub fn check_values(card: &Card, sent: &Values) -> Result<Values, Rejection> {
    let mut values = initial_values(card);
    let locked = card.state != CardState::Active;
    for (name, value) in sent {
        let found = card.control(name).and_then(input);
        let Some((_, input)) = found else {
            return Err(Rejection::one(name, "this card has no input of that name"));
        };
        let fine = match (&input, value) {
            (Input::Tick(_), InputValue::Bool(_)) => Ok(()),
            (Input::Tick(_), _) => Err("must be true or false".to_string()),
            (Input::Level { min, max, step, .. }, InputValue::Int(level)) => {
                let (min, max, step) = (i64::from(*min), i64::from(*max), i64::from(*step));
                if *level < min || *level > max || (step > 0 && (*level - min) % step != 0) {
                    Err(format!("must be from {min} to {max} in steps of {step}"))
                } else {
                    Ok(())
                }
            }
            (Input::Level { .. }, _) => Err("must be a whole number".to_string()),
            (Input::Choice { options, .. }, InputValue::Text(chosen)) => {
                if options.contains(&chosen.as_str()) {
                    Ok(())
                } else {
                    Err("is not one of the options".to_string())
                }
            }
            (Input::Choice { .. }, _) => Err("must be the value of an option".to_string()),
            (Input::Text(_), InputValue::Text(text)) => {
                // A field is one line. What it holds may be written into a
                // file as one, where a line break would start another.
                let breaks = |ch: char| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}');
                if text.chars().count() > super::limits::TEXT_CHARS {
                    Err(format!("at most {} characters", super::limits::TEXT_CHARS))
                } else if text.contains(breaks) {
                    Err("must be one line without control characters".to_string())
                } else {
                    Ok(())
                }
            }
            (Input::Text(_), _) => Err("must be text".to_string()),
        };
        if let Err(reason) = fine {
            return Err(Rejection::one(name, reason));
        }
        if locked && values.get(name) != Some(value) {
            return Err(Rejection::one(
                name,
                "this card is done, and what it holds can no longer be changed",
            ));
        }
        values.insert(name.clone(), value.clone());
    }
    Ok(values)
}

/// What a `count` of `of` shows when the inputs hold `values`:
/// `<ticked>/<all> <label>`. Counted is what can be ticked (a toggle, an item
/// with `name` and `checked`) and whose name has `of` as its first segment.
pub fn count_text(card: &Card, of: &str, label: &str, values: &Values) -> String {
    let (mut ticked, mut all) = (0, 0);
    card.walk(&mut |node| {
        if let Some((name, Input::Tick(shown))) = input(node)
            && first_segment(name) == of
        {
            all += 1;
            let now = match values.get(name) {
                Some(InputValue::Bool(now)) => *now,
                _ => shown,
            };
            ticked += usize::from(now);
        }
    });
    format!("{ticked}/{all} {label}")
}

/// The text of every `count` of the card, in the order they stand in.
pub fn count_texts(card: &Card, values: &Values) -> Vec<String> {
    let mut texts = Vec::new();
    card.walk(&mut |node| {
        if let Node::Count { of, label } = node {
            texts.push(count_text(card, of, label, values));
        }
    });
    texts
}

/// Every piece of text that the card shows, in the order it stands in: the
/// card's title and subtitle, unless a cover comes first, then for each element
/// its title, subtitle and meta, or its text, or its label. A portion comes
/// before the title of its item and takes the place of `meta`. Code and counts
/// are left out. An unknown element gives nothing itself, but its children do.
///
/// Of a cover: `over`, `over_note`, `figure`, `title`, `note`, then of its
/// track `into`, and label and value of each stop, then label, value and unit
/// of each figure. Its `hours` give nothing: they are a drawing of what stands
/// below them in words. Of a course: its two labels, then for each
/// point `label`, `high`, `low`, `amount_text` and `extra`. Of a stepper: its
/// label, and the text of its value. Of each entry of an agenda: `when`,
/// `when_note`, `title`, `subtitle`, its notes and the label of its button. Of
/// each group of people: `label`, then name and note of each, then `more`. Of
/// pages: what is on each of them, also of those not shown.
pub fn visible_texts(card: &Card) -> Vec<String> {
    let mut texts = Vec::new();
    if !matches!(card.children.first(), Some(Node::Cover { .. })) {
        texts.push(card.title.clone());
        texts.extend(card.subtitle.clone());
    }
    let steps = |of: &str| match card.control(of) {
        Some(Node::Stepper { value, min, .. }) => usize::try_from(value - min).unwrap_or(0),
        _ => 0,
    };
    let mut of_node = |node: &Node| match node {
        Node::Section { title, .. } => texts.extend(title.clone()),
        Node::Item {
            title,
            subtitle,
            meta,
            portion,
            ..
        } => {
            if let Some(portion) = portion {
                let at = portion.of.as_deref().map_or(0, steps);
                texts.extend(portion.amounts.get(at).cloned());
                texts.extend(portion.units.get(at).cloned());
            }
            texts.push(title.clone());
            texts.extend(subtitle.clone());
            if portion.is_none() {
                texts.extend(meta.clone());
            }
        }
        Node::Cover { cover, .. } => {
            for text in [
                &cover.over,
                &cover.over_note,
                &cover.figure,
                &cover.title,
                &cover.note,
            ] {
                texts.extend(text.clone());
            }
            if let Some(track) = &cover.track {
                texts.extend(track.into.clone());
                for stop in &track.stops {
                    texts.push(stop.label.clone());
                    texts.extend(stop.value.clone());
                }
            }
            for figure in &cover.figures {
                texts.extend([figure.label.clone(), figure.value.clone()]);
                texts.extend(figure.unit.clone());
            }
        }
        Node::Course {
            amount_label,
            extra_label,
            points,
            ..
        } => {
            texts.extend(amount_label.clone());
            texts.extend(extra_label.clone());
            let degrees = |value: i32| format!("{value}°").replace('-', "−");
            for point in points {
                texts.push(point.label.clone());
                texts.extend(point.high.map(degrees));
                texts.extend(point.low.map(degrees));
                texts.extend(point.amount_text.clone());
                texts.extend(point.extra.clone());
            }
        }
        Node::Stepper {
            label,
            value,
            min,
            texts: shown,
            ..
        } => {
            texts.push(label.clone());
            let at = usize::try_from(value - min).unwrap_or(0);
            texts.extend(shown.get(at).cloned());
        }
        Node::Agenda { entries, .. } => {
            for entry in entries {
                texts.extend(entry.when.clone());
                texts.extend(entry.when_note.clone());
                texts.push(entry.title.clone());
                texts.extend(entry.subtitle.clone());
                texts.extend(entry.notes.iter().map(|note| note.text.clone()));
                let button = entry.button.as_ref().and_then(Node::label);
                texts.extend(button.map(str::to_string));
            }
        }
        Node::People { groups, .. } => {
            for group in groups {
                texts.push(group.label.clone());
                for person in &group.people {
                    texts.push(person.name.clone());
                    texts.extend(person.note.clone());
                }
                texts.extend(group.more.clone());
            }
        }
        Node::Disclosure { title, .. } => texts.push(title.clone()),
        Node::Text { text, .. } | Node::Badge { text, .. } => texts.push(text.clone()),
        Node::Progress { label, .. } => texts.extend(label.clone()),
        Node::Image { alt, .. } => texts.push(alt.clone()),
        Node::Button { label, .. }
        | Node::Toggle { label, .. }
        | Node::Slider { label, .. }
        | Node::Choice { label, .. }
        | Node::Opt { label, .. }
        | Node::Field { label, .. } => texts.push(label.clone()),
        Node::Row { .. }
        | Node::Grid { .. }
        | Node::Split { .. }
        | Node::List { .. }
        | Node::Code { .. }
        | Node::Diff { .. }
        | Node::Divider {}
        | Node::Count { .. }
        | Node::Pages { .. }
        | Node::Unknown { .. } => {}
    };
    fn go(node: &Node, visit: &mut impl FnMut(&Node)) {
        visit(node);
        // The buttons of an agenda stand among its other texts.
        if !matches!(node, Node::Agenda { .. }) {
            for node in node.within() {
                go(node, visit);
            }
        }
    }
    for node in &card.children {
        go(node, &mut of_node);
    }
    texts
}

/// The names of the controls that cannot be used because their action is one
/// this program does not know.
pub fn disabled_controls(card: &Card) -> Vec<String> {
    let mut names = Vec::new();
    card.walk(&mut |node| {
        if let (Some(name), Some(super::tree::Action::Unknown)) = (node.name(), node.action()) {
            names.push(name.to_string());
        }
    });
    names
}
