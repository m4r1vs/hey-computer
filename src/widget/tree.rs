//! The elements of a card, as they are on the wire.
//!
//! Decoding is forgiving, because a client may be older than the daemon that
//! made the tree: an element it does not know (or cannot read) becomes
//! [`Node::Unknown`] and keeps its children, an unknown tone, icon or role
//! becomes the plain one, an unknown action [`Action::Unknown`]. What Computer
//! writes is not decoded this way but checked by [`super::validate`].

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

/// One card. The root of a tree, and never inside one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Card {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Of the cards of one group in a conversation only the newest is live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Anything but the word `active` reads as `done`, also no state at all:
    /// see [`CardState`].
    #[serde(default = "CardState::unknown", deserialize_with = "state")]
    pub state: CardState,
    #[serde(default, deserialize_with = "children")]
    pub children: Vec<Node>,
}

/// `done`: what the card was for has happened. Its inputs are read-only, and a
/// button works if, and only if, it still has an action.
///
/// A state this program does not know reads as `done`: whatever it means, it
/// is safer not to let the inputs of such a card be used. That holds for
/// another word, for something that is no word (`null`, a number) and for a
/// card that says nothing about its state, and none of them fails the card.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CardState {
    #[default]
    Active,
    #[serde(other)]
    Done,
}

impl CardState {
    /// What a card that does not say its state reads as.
    fn unknown() -> Self {
        CardState::Done
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Node {
    /// A part of the card with a heading of its own.
    Section {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, deserialize_with = "children")]
        children: Vec<Node>,
    },
    /// Side by side, wrapping when there is no room.
    Row {
        #[serde(default, deserialize_with = "children")]
        children: Vec<Node>,
    },
    /// Cells of equal width.
    Grid {
        #[serde(default, deserialize_with = "children")]
        children: Vec<Node>,
    },
    /// Rows below each other, usually of `item`.
    List {
        /// The rows are steps: a host puts 1, 2, 3 in front of them.
        #[serde(default, skip_serializing_if = "is_false")]
        numbered: bool,
        #[serde(default, deserialize_with = "children")]
        children: Vec<Node>,
    },
    /// One row. With `name` and `checked` it can be ticked.
    Item {
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<String>,
        /// Short and set apart: a time, a reference, a count.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        meta: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<Icon>,
        #[serde(default, skip_serializing_if = "Tone::is_neutral")]
        tone: Tone,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checked: Option<bool>,
        /// How much of it, for each value of a stepper. It stands in front of
        /// the title, and `meta` says the same for a host that does not know
        /// it: whoever draws this leaves out `meta`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        portion: Option<Portion>,
        /// Runs when the tick changes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<Action>,
        #[serde(
            default,
            deserialize_with = "children",
            skip_serializing_if = "Vec::is_empty"
        )]
        children: Vec<Node>,
    },
    /// Folded away until asked for.
    Disclosure {
        title: String,
        #[serde(default, skip_serializing_if = "is_false")]
        open: bool,
        #[serde(default, deserialize_with = "children")]
        children: Vec<Node>,
    },
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "TextRole::is_body")]
        role: TextRole,
        #[serde(default, skip_serializing_if = "Tone::is_neutral")]
        tone: Tone,
    },
    Badge {
        text: String,
        #[serde(default, skip_serializing_if = "Tone::is_neutral")]
        tone: Tone,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<Icon>,
    },
    /// `text` is what Computer writes. A view has `lines` in its place.
    Code {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<Vec<Run>>,
    },
    /// `before` and `after` are what Computer writes. A view has `lines` in
    /// their place: what goes, then what comes.
    Diff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        before: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        after: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<DiffLine>,
    },
    Progress {
        value: u32,
        max: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Image {
        url: String,
        #[serde(default)]
        alt: String,
        #[serde(default, skip_serializing_if = "Aspect::is_square")]
        aspect: Aspect,
    },
    Divider {},
    /// How many of the controls that can be ticked and whose name starts with
    /// the segment `of` are ticked. Every host prints `<ticked>/<all> <label>`.
    Count {
        of: String,
        label: String,
    },
    Button {
        name: String,
        label: String,
        #[serde(default, skip_serializing_if = "Tone::is_neutral")]
        tone: Tone,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<Icon>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<Action>,
    },
    Toggle {
        name: String,
        label: String,
        #[serde(default)]
        checked: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<Action>,
    },
    Slider {
        name: String,
        label: String,
        min: i32,
        max: i32,
        step: u32,
        value: i32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<Action>,
    },
    /// One of its `option` children. `value` is the chosen one's.
    Choice {
        name: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<Action>,
        #[serde(default, deserialize_with = "children")]
        children: Vec<Node>,
    },
    #[serde(rename = "option")]
    Opt {
        value: String,
        label: String,
    },
    /// A line of text to type. Its action runs when the line is sent.
    Field {
        name: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<Action>,
    },
    /// The head of a card: a picture with a few words, and figures below it.
    /// If it is the first child, a host does not draw the card's own `title`
    /// and `subtitle`. Only the built-in kinds make it, and the three below.
    ///
    /// `children` of this one, of `course` and of `stepper` say the same with
    /// older elements, for a host that does not know these. One that does
    /// leaves them out: see [`Node::fallback`].
    Cover {
        #[serde(flatten)]
        cover: Cover,
        #[serde(
            default,
            deserialize_with = "children",
            skip_serializing_if = "Vec::is_empty"
        )]
        children: Vec<Node>,
    },
    /// Values over time, from left to right: a sky, a temperature, a bar for
    /// `amount` and a plain `extra` for each point. A row for which no point
    /// has a value is left out.
    ///
    /// If any point has a `low`, the temperatures are ranges, and a point with
    /// only one of the two shows that number alone. Otherwise they are a line
    /// through `high`, with a gap where it is missing.
    Course {
        /// What the bars are, with their unit. There if a point has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        amount_label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extra_label: Option<String>,
        /// The point that the card's cover is about. It is marked, and has no
        /// `cover` of its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<u32>,
        points: Vec<Point>,
        #[serde(
            default,
            deserialize_with = "children",
            skip_serializing_if = "Vec::is_empty"
        )]
        children: Vec<Node>,
    },
    /// Two parts, the narrow one first: side by side where there is room, else
    /// below each other.
    Split {
        #[serde(default, deserialize_with = "children")]
        children: Vec<Node>,
    },
    /// A whole number that goes up and down by one. `texts` has what it shows
    /// for each value from `min` to `max`.
    Stepper {
        name: String,
        label: String,
        value: i32,
        min: i32,
        max: i32,
        texts: Vec<String>,
        #[serde(
            default,
            deserialize_with = "children",
            skip_serializing_if = "Vec::is_empty"
        )]
        children: Vec<Node>,
    },
    /// An element this program does not know, or could not read. A host draws
    /// its children. Never made here, so not in the schema either.
    #[serde(untagged)]
    #[schemars(skip)]
    Unknown {
        #[serde(default, deserialize_with = "children")]
        children: Vec<Node>,
    },
}

impl Node {
    /// What says the same as this element with older ones, for a host that
    /// does not know it. No part of the card for anybody else, so
    /// [`Node::children`] and [`Card::walk`] leave it out, and it holds no
    /// control: that would be there twice.
    pub fn fallback(&self) -> &[Node] {
        match self {
            Node::Cover { children, .. }
            | Node::Course { children, .. }
            | Node::Stepper { children, .. } => children,
            _ => &[],
        }
    }

    pub fn children(&self) -> &[Node] {
        match self {
            Node::Section { children, .. }
            | Node::Row { children }
            | Node::Grid { children }
            | Node::List { children, .. }
            | Node::Split { children }
            | Node::Item { children, .. }
            | Node::Disclosure { children, .. }
            | Node::Choice { children, .. }
            | Node::Unknown { children } => children,
            Node::Text { .. }
            | Node::Badge { .. }
            | Node::Code { .. }
            | Node::Diff { .. }
            | Node::Progress { .. }
            | Node::Image { .. }
            | Node::Divider {}
            | Node::Count { .. }
            | Node::Button { .. }
            | Node::Toggle { .. }
            | Node::Slider { .. }
            | Node::Opt { .. }
            | Node::Field { .. }
            | Node::Cover { .. }
            | Node::Course { .. }
            | Node::Stepper { .. } => &[],
        }
    }

    pub(super) fn children_mut(&mut self) -> Option<&mut Vec<Node>> {
        match self {
            Node::Section { children, .. }
            | Node::Row { children }
            | Node::Grid { children }
            | Node::List { children, .. }
            | Node::Split { children }
            | Node::Item { children, .. }
            | Node::Disclosure { children, .. }
            | Node::Choice { children, .. }
            | Node::Unknown { children } => Some(children),
            Node::Text { .. }
            | Node::Badge { .. }
            | Node::Code { .. }
            | Node::Diff { .. }
            | Node::Progress { .. }
            | Node::Image { .. }
            | Node::Divider {}
            | Node::Count { .. }
            | Node::Button { .. }
            | Node::Toggle { .. }
            | Node::Slider { .. }
            | Node::Opt { .. }
            | Node::Field { .. }
            | Node::Cover { .. }
            | Node::Course { .. }
            | Node::Stepper { .. } => None,
        }
    }

    /// The name of a control, also of an item that can be ticked.
    pub fn name(&self) -> Option<&str> {
        match self {
            Node::Item { name, .. } => name.as_deref(),
            Node::Button { name, .. }
            | Node::Toggle { name, .. }
            | Node::Slider { name, .. }
            | Node::Stepper { name, .. }
            | Node::Choice { name, .. }
            | Node::Field { name, .. } => Some(name),
            _ => None,
        }
    }

    /// What an input is called on the card.
    pub fn label(&self) -> Option<&str> {
        match self {
            Node::Item { title, .. } => Some(title),
            Node::Button { label, .. }
            | Node::Toggle { label, .. }
            | Node::Slider { label, .. }
            | Node::Stepper { label, .. }
            | Node::Choice { label, .. }
            | Node::Field { label, .. } => Some(label),
            _ => None,
        }
    }

    pub fn action(&self) -> Option<&Action> {
        match self {
            Node::Item { action, .. }
            | Node::Button { action, .. }
            | Node::Toggle { action, .. }
            | Node::Slider { action, .. }
            | Node::Choice { action, .. }
            | Node::Field { action, .. } => action.as_ref(),
            _ => None,
        }
    }

    pub(super) fn action_mut(&mut self) -> Option<&mut Option<Action>> {
        match self {
            Node::Item { action, .. }
            | Node::Button { action, .. }
            | Node::Toggle { action, .. }
            | Node::Slider { action, .. }
            | Node::Choice { action, .. }
            | Node::Field { action, .. } => Some(action),
            _ => None,
        }
    }
}

impl Card {
    /// Every element below the card, parents before their children.
    pub fn walk(&self, visit: &mut impl FnMut(&Node)) {
        fn go(nodes: &[Node], visit: &mut impl FnMut(&Node)) {
            for node in nodes {
                visit(node);
                go(node.children(), visit);
            }
        }
        go(&self.children, visit);
    }

    pub(super) fn walk_mut(&mut self, visit: &mut impl FnMut(&mut Node)) {
        fn go(nodes: &mut [Node], visit: &mut impl FnMut(&mut Node)) {
            for node in nodes {
                visit(node);
                if let Some(children) = node.children_mut() {
                    go(children, visit);
                }
            }
        }
        go(&mut self.children, visit);
    }

    /// The control with this name.
    pub fn control(&self, name: &str) -> Option<&Node> {
        fn go<'a>(nodes: &'a [Node], name: &str) -> Option<&'a Node> {
            nodes.iter().find_map(|node| {
                if node.name() == Some(name) {
                    Some(node)
                } else {
                    go(node.children(), name)
                }
            })
        }
        go(&self.children, name)
    }
}

/// A picture and what stands on it or below it. Everything may be missing.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Cover {
    /// Shown if there is no `url`, or if that picture does not load. Without
    /// either the head has the color of the theme.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<Scene>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// What the picture of `url` shows.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub alt: String,
    /// Small and first: where, or what sort of thing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<String>,
    /// Below `over`: when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over_note: Option<String>,
    /// The one large number, with its sign.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub figure: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Below the picture.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub figures: Vec<Figure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Figure {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

/// One time of a `course`. What is missing is not known, which is not 0.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Point {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sky: Option<Sky>,
    /// Degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high: Option<i32>,
    /// How high the bar is, in thousandths of a full one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<String>,
    /// Of `extra`: `bad` where it is dangerous.
    #[serde(default, skip_serializing_if = "Tone::is_neutral")]
    pub tone: Tone,
    /// Takes the place of the card's cover while this point is chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<Cover>,
}

/// How much of an item there is, for each value of the stepper `of`:
/// `amounts[value - min]`, and `units` in the same way. Without `of` both have
/// one entry, and it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Portion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
    pub amounts: Vec<String>,
    /// As long as `amounts`, or empty. The unit goes with the amount: 500 g
    /// and 1 kg, 1 Zweig and 2 Zweige.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub units: Vec<String>,
}

/// The pictures of `assets/scenes`, by the names of their files. `none` is
/// what an unknown name decodes to: a head without a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Scene {
    Sun,
    Partly,
    Cloud,
    Fog,
    Rain,
    Storm,
    Snow,
    Dusk,
    Night,
    NightCloud,
    NightRain,
    Citrus,
    Berry,
    Herb,
    Grain,
    Cocoa,
    Sea,
    #[serde(other)]
    None,
}

impl Scene {
    /// Every scene that has a picture.
    pub const ALL: &'static [Scene] = &[
        Scene::Sun,
        Scene::Partly,
        Scene::Cloud,
        Scene::Fog,
        Scene::Rain,
        Scene::Storm,
        Scene::Snow,
        Scene::Dusk,
        Scene::Night,
        Scene::NightCloud,
        Scene::NightRain,
        Scene::Citrus,
        Scene::Berry,
        Scene::Herb,
        Scene::Grain,
        Scene::Cocoa,
        Scene::Sea,
    ];
}

/// The small drawing of a point. `none`, for an unknown name, is no drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sky {
    Sun,
    Partly,
    Cloud,
    Fog,
    Drizzle,
    Rain,
    Downpour,
    Sleet,
    Snow,
    Thunder,
    Wind,
    Night,
    PartlyNight,
    #[serde(other)]
    None,
}

impl Sky {
    pub const ALL: &'static [Sky] = &[
        Sky::Sun,
        Sky::Partly,
        Sky::Cloud,
        Sky::Fog,
        Sky::Drizzle,
        Sky::Rain,
        Sky::Downpour,
        Sky::Sleet,
        Sky::Snow,
        Sky::Thunder,
        Sky::Wind,
        Sky::Night,
        Sky::PartlyNight,
    ];
}

/// What something means, never a color.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    /// Stands out: the main button, the thing to look at.
    Accent,
    Good,
    Warn,
    Bad,
    #[default]
    #[serde(other)]
    Neutral,
}

impl Tone {
    pub const ALL: &'static [Tone] = &[
        Tone::Neutral,
        Tone::Accent,
        Tone::Good,
        Tone::Warn,
        Tone::Bad,
    ];

    pub fn is_neutral(&self) -> bool {
        *self == Tone::Neutral
    }
}

/// Each host has its own drawing for every name. `none` is what an unknown
/// name decodes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Icon {
    Calendar,
    Clock,
    Place,
    Person,
    Chat,
    Mail,
    Video,
    Train,
    Bus,
    Task,
    Check,
    Warning,
    Error,
    Info,
    Light,
    Music,
    Play,
    Link,
    Code,
    Branch,
    Memory,
    Note,
    #[serde(other)]
    None,
}

impl Icon {
    /// Every icon a card can ask for.
    pub const ALL: &'static [Icon] = &[
        Icon::Calendar,
        Icon::Clock,
        Icon::Place,
        Icon::Person,
        Icon::Chat,
        Icon::Mail,
        Icon::Video,
        Icon::Train,
        Icon::Bus,
        Icon::Task,
        Icon::Check,
        Icon::Warning,
        Icon::Error,
        Icon::Info,
        Icon::Light,
        Icon::Music,
        Icon::Play,
        Icon::Link,
        Icon::Code,
        Icon::Branch,
        Icon::Memory,
        Icon::Note,
    ];
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextRole {
    /// The one sentence the card is about.
    Lead,
    /// Beside the point: a remark, a reason, what was left out.
    Note,
    /// Somebody else's words.
    Quote,
    #[default]
    #[serde(other)]
    Body,
}

impl TextRole {
    pub const ALL: &'static [TextRole] = &[
        TextRole::Body,
        TextRole::Lead,
        TextRole::Note,
        TextRole::Quote,
    ];

    pub fn is_body(&self) -> bool {
        *self == TextRole::Body
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Aspect {
    Wide,
    Tall,
    #[default]
    #[serde(other)]
    Square,
}

impl Aspect {
    pub const ALL: &'static [Aspect] = &[Aspect::Square, Aspect::Wide, Aspect::Tall];

    pub fn is_square(&self) -> bool {
        *self == Aspect::Square
    }
}

/// Neighbouring characters of one line that are colored alike.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    pub token: Token,
    pub text: String,
}

/// The names of [`hc_markdown::highlight::Token`], so that code in a card is
/// colored like code in an answer. How each looks is in `assets/code.json`. One
/// that a client does not know is `fg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Token {
    Comment,
    Kw,
    Decl,
    Num,
    Op,
    Type,
    Prim,
    Str,
    Fn,
    Const,
    Meta,
    Module,
    Del,
    Title,
    Strong,
    Em,
    #[serde(other)]
    Fg,
}

impl From<hc_markdown::highlight::Token> for Token {
    fn from(token: hc_markdown::highlight::Token) -> Self {
        use hc_markdown::highlight::Token as T;
        match token {
            T::Fg => Token::Fg,
            T::Comment => Token::Comment,
            T::Kw => Token::Kw,
            T::Decl => Token::Decl,
            T::Num => Token::Num,
            T::Op => Token::Op,
            T::Type => Token::Type,
            T::Prim => Token::Prim,
            T::Str => Token::Str,
            T::Fn => Token::Fn,
            T::Const => Token::Const,
            T::Meta => Token::Meta,
            T::Module => Token::Module,
            T::Del => Token::Del,
            T::Title => Token::Title,
            T::Strong => Token::Strong,
            T::Em => Token::Em,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DiffLine {
    pub op: DiffOp,
    #[serde(default)]
    pub runs: Vec<Run>,
}

/// `same` is what an unknown one decodes to. It is not made here: a diff
/// lists what goes and then what comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiffOp {
    Del,
    Add,
    #[serde(other)]
    Same,
}

/// What a control does. Computer may write the first three, on a button.
/// Their text is what the person sees happen, so a host shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Asks Computer this.
    Prompt { text: String },
    /// Puts `text` into the composer and sends nothing. `hint` is only the
    /// composer's placeholder, and only a tree made here has one.
    Compose {
        #[serde(default)]
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hint: Option<String>,
    },
    /// Opens the page. Always https.
    Url { url: String },
    /// Asks Computer this, together with what the card's inputs hold. Only an
    /// older daemon sends it: now it is `compose`, so that the person sees
    /// what goes out.
    Submit { text: String },
    /// Something the daemon does itself. A client sends the control's name
    /// and the inputs' values and nothing else: what is done, and with which
    /// arguments, the daemon takes from its own expansion of the card.
    Host {
        id: String,
        /// Whether it starts a turn, as `prompt` and `submit` always do. A
        /// host disables such a control while the conversation is answering.
        #[serde(default, skip_serializing_if = "is_false")]
        sends: bool,
    },
    /// An action this program does not know. The control is disabled.
    #[schemars(skip)]
    #[serde(other)]
    Unknown,
}

/// What an input holds: a tick, a slider's position, or text (a field's, or
/// the `value` of the chosen option).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum InputValue {
    Bool(bool),
    Int(i64),
    Text(String),
}

/// By the name of the input.
pub type Values = BTreeMap<String, InputValue>;

fn is_false(value: &bool) -> bool {
    !*value
}

/// `active` only for that word.
fn state<'de, D: Deserializer<'de>>(deserializer: D) -> Result<CardState, D::Error> {
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::String(word) if word == "active" => CardState::Active,
        _ => CardState::Done,
    })
}

/// Leaves out what is not an element at all, so that one bad child does not
/// cost its siblings.
fn children<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Node>, D::Error> {
    let serde_json::Value::Array(raw) = serde_json::Value::deserialize(deserializer)? else {
        return Ok(Vec::new());
    };
    Ok(raw
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}
