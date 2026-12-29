//! Reading the data of a kind that also says what is wrong with it.
//!
//! The same code reads the data for the card and for the check before it is
//! shown (`kinds::check`), so the two cannot come to different answers: what
//! the check has no word about is on the card. A card is made from what could
//! be read, and the notes about the rest go nowhere then.
//!
//! What is clear is read, however it is written: a number as text, with its
//! unit behind it, under a name that is as usual. What is not is noted and
//! never guessed: `45 °F` is not 45 degrees.

use std::cell::RefCell;

use serde_json::Value;

use super::data::{Obj, line, link, number};
use super::limits::PROBLEMS;
use super::validate::{Problem, Rejection};

/// What was found wrong so far.
#[derive(Default)]
pub(super) struct Notes(RefCell<Vec<Problem>>);

impl Notes {
    pub fn add(&self, path: &str, reason: impl Into<String>) {
        self.0.borrow_mut().push(Problem {
            path: path.to_string(),
            reason: reason.into(),
        });
    }

    pub fn result(self) -> Result<(), Rejection> {
        let mut problems = self.0.into_inner();
        if problems.is_empty() {
            return Ok(());
        }
        let more = problems.len().saturating_sub(PROBLEMS);
        problems.truncate(PROBLEMS);
        Err(Rejection { problems, more })
    }
}

/// An object of the data and where it stands: `days[2]`.
#[derive(Clone)]
pub(super) struct Row<'a> {
    pub obj: Obj<'a>,
    /// For a row that is text in the place of an object.
    pub words: Option<&'a str>,
    /// Its place in its list.
    pub index: usize,
    path: String,
    notes: &'a Notes,
}

/// What a number counts, and between which values it can be true.
pub(super) struct Scale {
    pub unit: &'static str,
    /// What may stand behind the number in text, in small letters.
    pub written: &'static [&'static str],
    pub least: f64,
    pub most: f64,
}

impl<'a> Row<'a> {
    pub fn top(data: Obj<'a>, notes: &'a Notes) -> Self {
        Row {
            obj: data,
            words: None,
            index: 0,
            path: String::new(),
            notes,
        }
    }

    fn at(&self, key: &str) -> String {
        match self.path.as_str() {
            "" => key.to_string(),
            path => format!("{path}.{key}"),
        }
    }

    /// Notes what is wrong with the row, or with its field `key`.
    pub fn problem(&self, key: &str, reason: impl Into<String>) {
        let at = match key {
            "" => self.path.clone(),
            key => self.at(key),
        };
        self.notes.add(&at, reason);
    }

    /// Whether there is something under `name`, be it wrong.
    pub fn gives(&self, name: &str) -> bool {
        self.obj
            .get(name)
            .is_some_and(|value| value.as_array().is_none_or(|list| !list.is_empty()))
    }

    /// The first of `names` that has a value, and the name.
    pub fn first(&self, names: &[&'static str]) -> Option<(&'static str, &'a Value)> {
        names
            .iter()
            .find_map(|name| Some((*name, self.obj.get(name)?)))
    }

    /// One line of text under the first of `names` that has any.
    pub fn line(&self, names: &[&'static str], max: usize) -> String {
        match self.first(names) {
            Some((name, _)) => line(&self.obj.text(name), max),
            None => String::new(),
        }
    }

    pub fn number(&self, names: &[&'static str], scale: &Scale) -> Option<f64> {
        let (name, value) = self.first(names)?;
        let read = match value {
            Value::Number(number) => number.as_f64(),
            Value::String(text) if says_nothing(text) => return None,
            Value::String(text) => number(text.trim()).and_then(|(number, unit)| {
                let unit = unit.trim().to_lowercase();
                (unit.is_empty() || scale.written.contains(&unit.as_str())).then_some(number)
            }),
            _ => None,
        };
        match read {
            Some(number) if (scale.least..=scale.most).contains(&number) => Some(number),
            Some(_) => {
                let Scale {
                    unit, least, most, ..
                } = scale;
                self.problem(name, format!("must be in {unit}, from {least} to {most}"));
                None
            }
            None => {
                self.problem(name, format!("must be one number in {}", scale.unit));
                None
            }
        }
    }

    pub fn flag(&self, names: &[&'static str]) -> Option<bool> {
        let (name, _) = self.first(names)?;
        let read = self.obj.flag(name);
        if read.is_none() {
            self.problem(name, "must be true or false");
        }
        read
    }

    /// The one that the text under the first of `names` stands for in `words`,
    /// however it is written: `Needs-Action` is `needsaction`.
    pub fn word<T: Copy>(&self, names: &[&'static str], words: &[(&str, T)]) -> Option<T> {
        let (name, value) = self.first(names)?;
        let text = value.as_str().unwrap_or_default();
        if value.is_string() && says_nothing(text) {
            return None;
        }
        let plain: String = text
            .to_lowercase()
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .collect();
        let read = words.iter().find(|(word, _)| *word == plain);
        if read.is_none() {
            // The first ones are those that Computer is told of.
            let mut told: Vec<&str> = Vec::new();
            for (word, _) in words.iter().take_while(|(word, _)| *word != OTHERS) {
                told.push(word);
            }
            self.problem(name, format!("must be one of {}", told.join(", ")));
        }
        read.map(|(_, means)| *means)
    }

    /// An https link. Anything else is no link on a card.
    pub fn link(&self, name: &'static str) -> Option<String> {
        let (_, value) = self.first(&[name])?;
        let read = value
            .as_str()
            .ok_or("must be an https:// link")
            .and_then(link);
        read.map_err(|reason| self.problem(name, format!("{reason}; without one leave it out")))
            .ok()
    }

    /// The object under `name`, or an empty one.
    pub fn object(&self, name: &'static str, like: &str) -> Row<'a> {
        let obj = self.obj.obj(name);
        if !obj.is_some() && self.obj.get(name).is_some() {
            self.problem(name, format!("must be an object like {like}"));
        }
        Row {
            obj,
            words: None,
            index: 0,
            path: self.at(name),
            notes: self.notes,
        }
    }

    /// The first `most` rows under `name`, and how many there are besides.
    /// Text is a row too if `text` says so. Any other value that is no object
    /// is no row, as everywhere.
    pub fn rows(
        &self,
        name: &'static str,
        most: usize,
        text: bool,
        like: &str,
    ) -> (Vec<Row<'a>>, usize) {
        let list = match self.obj.get(name) {
            None => return (Vec::new(), 0),
            Some(Value::Array(list)) => list.as_slice(),
            Some(_) => {
                self.problem(name, format!("must be a list of objects like {like}"));
                return (Vec::new(), 0);
            }
        };
        let mut rows = Vec::new();
        let mut hidden = 0;
        for (index, value) in list.iter().enumerate() {
            let path = format!("{}[{index}]", self.at(name));
            let words = value.as_str().filter(|words| text && !says_nothing(words));
            if !value.is_object() && words.is_none() {
                self.notes
                    .add(&path, format!("must be an object like {like}"));
            } else if rows.len() < most {
                rows.push(Row {
                    obj: Obj::of(value),
                    words,
                    index,
                    path,
                    notes: self.notes,
                });
            } else {
                hidden += 1;
            }
        }
        (rows, hidden)
    }
}

/// In a list of words, what stands behind it is taken and not told of. No text
/// of the data can be it.
pub(super) const OTHERS: &str = "|";

/// Text that stands for a value that is not known.
pub(super) fn says_nothing(text: &str) -> bool {
    matches!(
        text.trim().to_lowercase().as_str(),
        "" | "-" | "–" | "—" | "?" | "n/a" | "na" | "null" | "none" | "unknown" | "unbekannt"
    )
}
