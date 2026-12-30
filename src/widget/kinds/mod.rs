//! The built-in kinds: a card for each, made from the data Computer gave.
//!
//! Each kind reads its data into rows of the text it is going to show, and
//! then makes both the elements and the arguments of its host actions from
//! those rows. That order is what keeps a card from doing more than it shows.
//!
//! Text that names something that exists (a file, a room, a task to find, a
//! section of memory) is acted on only if the card shows it as the data has
//! it. Cut, with its white space made less or with characters taken out it
//! would name something else, so such a row is shown and has no action. Text
//! for something that is yet to be made (the title of a calendar block) may
//! be acted on as it is shown, cut or not.
//!
//! A row of the data that is not an object is no row: it is not shown, not
//! counted and in no action. Only `recipe` reads text as a row, where it is
//! clear what it says.
//!
//! Names are positional: `task.3` is the fourth of the data's `tasks`, also
//! when an earlier one is not shown. A name therefore means the same row for
//! as long as the stored data is the same, whatever ids the data carries (or
//! lacks, or repeats).

mod album_of_the_day;
pub mod calendar;
mod calendar_agenda;
pub(super) mod day_plan;
mod dev_triage;
pub(super) mod distill_diff;
mod hue_rooms;
mod merge_request;
pub mod recipe;
pub mod tasks_journal;
mod transit_board;
mod weather;
mod when;
mod words;

use std::collections::BTreeMap;

use serde_json::Value;

use super::data::{Obj, join, line, some};
use super::host::HostAction;
use super::limits;
use super::reading::{Notes, Row};
use super::tree::{
    Action, Card, CardState, Cover, Figure, Icon, Node, Portion, Run, TextRole, Token, Tone,
};
use super::validate::Rejection;

/// What a kind builds into.
pub(super) struct Build {
    /// What the card is called, for a kind that shows it in a cover.
    pub title: String,
    pub subtitle: Option<String>,
    pub group: Option<String>,
    /// As it is stored. A kind whose data says that the card is done with
    /// sets it to that.
    pub state: CardState,
    pub children: Vec<Node>,
    pub host: BTreeMap<String, HostAction>,
    /// How much code the card can still take.
    code_lines: usize,
    code_chars: usize,
}

impl Build {
    /// The action of a control that the daemon runs itself. The arguments
    /// stay here, under the control's name.
    pub fn host(&mut self, name: &str, action: HostAction) -> Option<Action> {
        let marker = Action::Host {
            id: action.id().to_string(),
            sends: action.starts_turn(),
        };
        self.host.insert(name.to_string(), action);
        Some(marker)
    }

    pub fn done(&self) -> bool {
        self.state == CardState::Done
    }

    pub fn push(&mut self, node: Node) {
        self.children.push(node);
    }

    /// Whether the card can still take all of `code`, which then counts as
    /// taken. A card takes each piece whole or not at all, so that nothing is
    /// acted on that was shown in part.
    pub fn takes(&mut self, code: &[&str]) -> bool {
        let lines: usize = code.iter().map(|code| code.split('\n').count()).sum();
        let chars: usize = code.iter().map(|code| code.chars().count()).sum();
        if lines > self.code_lines || chars > self.code_chars {
            return false;
        }
        self.code_lines -= lines;
        self.code_chars -= chars;
        true
    }
}

/// The card of a built-in kind, or `None` if `kind` is none.
pub(super) fn build(
    kind: &str,
    title: &str,
    data: &Value,
    state: CardState,
) -> Option<(Card, BTreeMap<String, HostAction>)> {
    let fill: fn(&mut Build, Obj<'_>) = match kind {
        "calendar_agenda" => calendar_agenda::fill,
        "transit_board" => transit_board::fill,
        "tasks_journal" => tasks_journal::fill,
        "dev_triage" => dev_triage::fill,
        "hue_rooms" => hue_rooms::fill,
        "distill_diff" => distill_diff::fill,
        "day_plan" => day_plan::fill,
        "album_of_the_day" => album_of_the_day::fill,
        "weather" => weather::fill,
        "recipe" => recipe::fill,
        "calendar" => calendar::fill,
        "merge_request" => merge_request::fill,
        _ => return None,
    };
    let mut build = Build {
        title: line(title, limits::TITLE_CHARS),
        subtitle: None,
        group: None,
        state,
        children: Vec::new(),
        host: BTreeMap::new(),
        code_lines: limits::EXPANDED_CODE_LINES,
        code_chars: limits::EXPANDED_CODE_CHARS,
    };
    fill(&mut build, Obj::of(data));
    if build.children.is_empty() {
        build.push(note("Nothing to show."));
    }
    let card = Card {
        title: String::new(),
        subtitle: build.subtitle,
        group: build.group,
        state: build.state,
        children: build.children,
    };
    Some((card, build.host))
}

/// See [`super::sky_words`].
pub(super) fn sky_words() -> String {
    let words: Vec<&str> = weather::SKIES.iter().map(|(word, _)| *word).collect();
    words.join(", ")
}

/// See [`super::check_data`].
pub(super) fn check(kind: &str, data: &Value) -> Result<(), Rejection> {
    let notes = Notes::default();
    let top = Row::top(Obj::of(data), &notes);
    match kind {
        "weather" => weather::check(&top),
        "recipe" => recipe::check(&top),
        "calendar" => calendar::check(&top),
        "merge_request" => merge_request::check(&top),
        _ => {}
    }
    notes.result()
}

/// The rows of `list` that a card shows, each with its place in the data,
/// and how many it leaves out.
pub(super) fn shown(list: &[Value], most: usize) -> (impl Iterator<Item = (usize, &Value)>, usize) {
    let rows = list.iter().filter(|row| row.is_object()).count();
    (
        list.iter()
            .enumerate()
            .filter(|(_, row)| row.is_object())
            .take(most),
        rows.saturating_sub(most),
    )
}

/// Says that rows were left out. Nothing acts on those.
pub(super) fn more(hidden: usize) -> Option<Node> {
    (hidden > 0).then(|| note(format!("+{hidden} more not shown")))
}

/// Rows below each other.
pub(super) fn list(children: Vec<Node>) -> Node {
    Node::List {
        numbered: false,
        children,
    }
}

pub(super) fn text(text: impl Into<String>) -> Node {
    Node::Text {
        text: text.into(),
        role: TextRole::Body,
        tone: Tone::Neutral,
    }
}

pub(super) fn note(text: impl Into<String>) -> Node {
    Node::Text {
        text: text.into(),
        role: TextRole::Note,
        tone: Tone::Neutral,
    }
}

pub(super) fn badge(text: impl Into<String>, tone: Tone) -> Node {
    Node::Badge {
        text: text.into(),
        tone,
        icon: None,
    }
}

/// A state of a row that matters, in one or two words. A row has one at most:
/// whatever else there is to say about it belongs into its texts.
pub(super) fn status(text: impl Into<String>, tone: Tone) -> Node {
    badge(text, tone)
}

pub(super) fn icon_button(
    name: impl Into<String>,
    label: &str,
    icon: Icon,
    action: Option<Action>,
) -> Node {
    Node::Button {
        name: name.into(),
        label: label.to_string(),
        tone: Tone::Neutral,
        icon: Some(icon),
        action,
    }
}

pub(super) fn section(title: &str, children: Vec<Node>) -> Node {
    Node::Section {
        title: Some(title.to_string()),
        children,
    }
}

pub(super) fn button(name: impl Into<String>, label: &str, action: Option<Action>) -> Node {
    Node::Button {
        name: name.into(),
        label: label.to_string(),
        tone: Tone::Neutral,
        icon: None,
        action,
    }
}

/// A button that stands out and may carry an icon.
pub(super) fn main_button(
    name: impl Into<String>,
    label: &str,
    icon: Option<Icon>,
    action: Option<Action>,
) -> Node {
    Node::Button {
        name: name.into(),
        label: label.to_string(),
        tone: Tone::Accent,
        icon,
        action,
    }
}

pub(super) fn prompt(text: String) -> Option<Action> {
    Some(Action::Prompt { text })
}

/// `word` with a capital letter in front, for a word of the data that stands
/// alone.
pub(super) fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// `text` in quotes that it cannot end. A prompt is read by Computer, and
/// what stands in the data must not be able to pass for the rest of it.
pub(super) fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "'"))
}

/// `code` in a fence that it cannot end: one that is longer than every row of
/// backticks in it. `None` if that would take a fence of more than
/// [`FENCE`] of them, which no real code does.
pub(super) fn fenced(code: &str) -> Option<String> {
    let mut longest = 0;
    let mut row = 0;
    for ch in code.chars() {
        row = if ch == '`' { row + 1 } else { 0 };
        longest = longest.max(row);
    }
    let fence = "`".repeat(longest.max(2) + 1);
    (fence.len() <= FENCE).then(|| format!("{fence}\n{code}\n{fence}"))
}

const FENCE: usize = 16;

pub(super) fn link(url: String) -> Option<Action> {
    Some(Action::Url { url })
}

/// An `item`, to be filled in field by field.
#[derive(Default)]
pub(super) struct Item {
    pub title: String,
    pub subtitle: Option<String>,
    pub meta: Option<String>,
    pub icon: Option<Icon>,
    pub tone: Tone,
    pub url: Option<String>,
    pub name: Option<String>,
    pub checked: Option<bool>,
    pub portion: Option<Portion>,
    pub action: Option<Action>,
    pub children: Vec<Node>,
}

impl Item {
    pub fn titled(title: impl Into<String>) -> Self {
        Item {
            title: title.into(),
            ..Item::default()
        }
    }

    /// Makes it one that can be ticked.
    pub fn tick(mut self, name: impl Into<String>, checked: bool) -> Self {
        self.name = Some(name.into());
        self.checked = Some(checked);
        self
    }

    pub fn node(self) -> Node {
        Node::Item {
            title: self.title,
            subtitle: self.subtitle,
            meta: self.meta,
            icon: self.icon,
            tone: self.tone,
            url: self.url,
            name: self.name,
            checked: self.checked,
            portion: self.portion,
            action: self.action,
            children: self.children,
        }
    }
}

/// The first `most` figures that the data names itself.
fn facts(data: &Row<'_>, most: usize, lang: words::Lang) -> Vec<Figure> {
    let like = "{\"label\", \"value\", \"unit\"?}";
    let (rows, _) = data.rows("facts", most, false, like);
    rows.into_iter()
        .filter_map(|fact| {
            let value = match fact.obj.get("value") {
                // With the decimal sign of the language.
                Some(Value::Number(_)) => lang.decimal(fact.obj.num("value")?, 2),
                _ => fact.line(&["value"], limits::LABEL_CHARS),
            };
            let label = fact.line(&["label"], limits::LABEL_CHARS);
            if label.is_empty() || value.is_empty() {
                fact.problem("", "needs \"label\" and \"value\"");
                return None;
            }
            Some(Figure {
                label,
                value,
                unit: some(fact.line(&["unit"], limits::LABEL_CHARS)),
            })
        })
        .collect()
}

/// What the figures that `weather` makes itself are called by others.
const SAME: &[&[&str]] = &[
    &[
        "regen",
        "regenmenge",
        "niederschlag",
        "niederschlagsmenge",
        "rain",
        "rainfall",
        "precipitation",
    ],
    &[
        "regenrisiko",
        "regenwahrscheinlichkeit",
        "niederschlagswahrscheinlichkeit",
        "chance of rain",
        "rain chance",
        "precipitation probability",
    ],
    &["wind", "windgeschwindigkeit", "wind speed"],
    &["böen", "windböen", "gusts", "wind gusts"],
    &[
        "luftfeuchte",
        "luftfeuchtigkeit",
        "humidity",
        "relative humidity",
    ],
    &["gefühlt", "gefühlte temperatur", "feels like"],
];

/// Whether one of `figures` says the same as a fact, be it rounded or one of
/// two: `Gusts max. 42.6 km/h` beside `Wind and gusts 20 / 43 km/h`. Number,
/// unit and meaning have to be the same. In doubt it is said twice.
pub(super) fn repeats(figures: &[Figure], label: &str, value: &str, unit: &str) -> bool {
    let meaning = |label: &str| {
        let label = label.trim().to_lowercase();
        let label = ["max.", "max", "maximal"]
            .iter()
            .find_map(|word| label.strip_suffix(word))
            .unwrap_or(&label)
            .trim_end();
        SAME.iter().position(|names| names.contains(&label))
    };
    let Some(means) = meaning(label) else {
        return false;
    };
    let read = |text: &str| text.trim().replace(',', ".").parse::<f64>().ok();
    let Some(value) = read(value) else {
        return false;
    };
    let two = [words::WIND_AND_GUSTS.0, words::WIND_AND_GUSTS.1];
    figures
        .iter()
        .filter(|figure| figure.unit.as_deref().unwrap_or_default() == unit)
        .filter_map(|figure| match two.contains(&figure.label.as_str()) {
            // Of the two the one that is meant.
            true => {
                let (wind, gusts) = figure.value.split_once('/')?;
                match means {
                    means if Some(means) == meaning("wind") => read(wind),
                    means if Some(means) == meaning("gusts") => read(gusts),
                    _ => None,
                }
            }
            false => read(&figure.value).filter(|_| meaning(&figure.label) == Some(means)),
        })
        .any(|shown| shown == value || (shown != 0.0 && shown == value.round()))
}

/// Figures as rows, for a host that has no cover.
fn plain_figures(figures: &[Figure]) -> Vec<Node> {
    figures
        .iter()
        .map(|figure| {
            let unit = figure.unit.as_deref().unwrap_or_default();
            Item {
                meta: join(&[&figure.value, unit], " ")
                    .map(|text| line(&text, limits::LABEL_CHARS)),
                ..Item::titled(figure.label.clone())
            }
            .node()
        })
        .collect()
}

/// The same as a cover with older elements, but for what stands over its
/// picture: that is in the card's subtitle.
fn plain_cover(cover: &Cover) -> Vec<Node> {
    let head = [&cover.figure, &cover.title].map(|part| part.as_deref().unwrap_or_default());
    let mut nodes: Vec<Node> = join(&head, " · ").map(text).into_iter().collect();
    nodes.extend(cover.note.clone().map(note));
    if !cover.figures.is_empty() {
        nodes.push(list(plain_figures(&cover.figures)));
    }
    nodes
}

/// Code with the line ends it has in a card, and without the one that only
/// ends its last line. Nothing else of it is changed: memory is matched
/// against a file.
pub(super) fn tidy(code: &str) -> String {
    let code = code.replace("\r\n", "\n");
    code.strip_suffix('\n').unwrap_or(&code).to_string()
}

/// The first lines of `code` that fit, without what nobody would see, and
/// whether that is all of it.
pub(super) fn cut_code(code: &str, most_lines: usize, most_chars: usize) -> (String, bool) {
    let code = tidy(code).replace('\r', "\n");
    let code = super::data::seen(&code);
    let (mut out, mut chars) = (String::new(), 0);
    for (i, line) in code.split('\n').enumerate() {
        chars += line.chars().count() + 1;
        if i >= most_lines || chars > most_chars {
            return (out, false);
        }
        if i > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    (out, true)
}

/// Text as it stands in the data. Code and memory are matched line by line,
/// so nothing inside them is trimmed away.
pub(super) fn raw(obj: Obj<'_>, key: &str) -> String {
    match obj.get(key) {
        Some(Value::String(text)) => text.clone(),
        _ => String::new(),
    }
}

/// The lines of `code`, colored for `lang`.
pub(super) fn lines(code: &str, lang: &str) -> Vec<Vec<Run>> {
    markdown_reformed::highlight::highlight_lines(code, lang)
        .into_iter()
        .map(|line| {
            line.into_iter()
                .map(|run| Run {
                    token: Token::from(run.token),
                    text: run.text,
                })
                .collect()
        })
        .collect()
}

/// What is left for the colors of the code of one card.
pub(super) struct Paint {
    runs: usize,
    work: usize,
}

impl Paint {
    pub(super) fn new() -> Self {
        Self {
            runs: limits::CODE_RUNS,
            work: limits::CODE_WORK,
        }
    }

    /// [`lines`], as long as there is enough left, which is then taken.
    /// Otherwise the lines without color: code can be written so that a
    /// grammar takes seconds for it or makes every character a run of its
    /// own, and a card is made and sent each time it is read.
    pub(super) fn lines(&mut self, code: &str, lang: &str) -> Vec<Vec<Run>> {
        let work = code
            .lines()
            .map(|line| line.len().saturating_pow(2))
            .fold(0, usize::saturating_add);
        if work > self.work {
            return lines(code, "");
        }
        self.work -= work;
        let colored = lines(code, lang);
        let runs: usize = colored.iter().map(Vec::len).sum();
        if runs > self.runs {
            return lines(code, "");
        }
        self.runs -= runs;
        colored
    }
}

/// Says that what stands above it is not all of it.
pub(super) fn cut_note(whole: bool) -> Option<Node> {
    (!whole).then(|| note("Too long to show in full."))
}
